//! Кэш прослушанного: всё, что проиграл плеер, остаётся на диске, даже кусками.
//! Когда место кончается, удаляется то, что дольше всего не включали.
use crate::AudioStream;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::SystemTime,
};

/// Сколько копить в памяти, прежде чем писать на диск.
const BLOCK: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Meta {
    size: u64,
    mime: String,
    loudness: Option<f32>,
    /// Какая загрузка на самом деле играла: вместо трека мог быть перезалив.
    source: String,
    /// Что уже есть в файле: непересекающиеся отрезки `[от, до)` по порядку.
    ranges: Vec<(u64, u64)>,
}

/// Один трек в кэше. Им могут пользоваться сразу несколько плееров.
pub(crate) struct Entry {
    path: PathBuf,
    meta: Mutex<Meta>,
    file: Mutex<fs::File>,
    /// Запись заменили или удалили: старый поток ещё доигрывает, но описание больше не пишет.
    retired: Mutex<bool>,
}

/// Добавляет отрезок и склеивает соседние.
fn merge(ranges: &mut Vec<(u64, u64)>, new: (u64, u64)) {
    ranges.push(new);
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for &(a, b) in ranges.iter() {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    *ranges = out;
}

impl Entry {
    pub fn size(&self) -> u64 {
        self.meta.lock().unwrap().size
    }
    pub fn mime(&self) -> String {
        self.meta.lock().unwrap().mime.clone()
    }
    pub fn loudness(&self) -> Option<f32> {
        self.meta.lock().unwrap().loudness
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Докуда подряд есть данные, начиная с `pos`.
    pub fn until(&self, pos: u64) -> Option<u64> {
        self.meta.lock().unwrap().ranges.iter().find(|(a, b)| *a <= pos && pos < *b).map(|r| r.1)
    }

    /// Где начинается следующий готовый кусок после `pos`.
    pub fn next(&self, pos: u64) -> Option<u64> {
        self.meta.lock().unwrap().ranges.iter().map(|r| r.0).find(|a| *a > pos)
    }

    pub fn complete(&self) -> bool {
        let m = self.meta.lock().unwrap();
        m.ranges == [(0, m.size)]
    }

    fn write(&self, at: u64, data: &[u8]) -> io::Result<()> {
        {
            let mut f = self.file.lock().unwrap();
            f.seek(SeekFrom::Start(at))?;
            f.write_all(data)?;
        }
        merge(&mut self.meta.lock().unwrap().ranges, (at, at + data.len() as u64));
        Ok(())
    }

    fn retire(&self) {
        *self.retired.lock().unwrap() = true;
    }

    fn save(&self) -> io::Result<()> {
        // Сначала данные, потом запись о них: после сбоя описание не должно обещать лишнего.
        self.file.lock().unwrap().sync_data()?;
        let json = serde_json::to_vec(&*self.meta.lock().unwrap())?;
        let retired = self.retired.lock().unwrap();
        if *retired {
            return Ok(());
        }
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, self.path.with_extension("json"))
    }
}

/// Записывает поток по мере поступления. Остаток дописывается, даже если плеер оборвал соединение.
pub(crate) struct Writer {
    entry: Arc<Entry>,
    at: u64,
    buf: Vec<u8>,
    broken: bool,
}

impl Writer {
    pub fn new(entry: Arc<Entry>, at: u64) -> Self {
        Self { entry, at, buf: Vec::with_capacity(BLOCK), broken: false }
    }

    pub fn push(&mut self, data: &[u8]) {
        if self.broken {
            return;
        }
        self.buf.extend_from_slice(data);
        if self.buf.len() >= BLOCK {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.buf.is_empty() || self.broken {
            return;
        }
        // Кончилось место на диске: музыка важнее, просто перестаём сохранять.
        self.broken = self.entry.write(self.at, &self.buf).is_err();
        self.at += self.buf.len() as u64;
        self.buf.clear();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.flush();
        let _ = self.entry.save();
    }
}

#[derive(Debug, Serialize)]
pub struct CacheInfo {
    pub bytes: u64,
    pub tracks: usize,
    pub limit: u64,
}

pub(crate) struct AudioCache {
    dir: PathBuf,
    /// Предел в байтах, 0 — кэш выключен.
    limit: AtomicU64,
    open: Mutex<HashMap<String, Arc<Entry>>>,
}

impl AudioCache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, limit: AtomicU64::new(0), open: Default::default() }
    }

    pub fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
        self.trim();
    }

    fn enabled(&self) -> bool {
        self.limit.load(Ordering::Relaxed) > 0
    }

    /// Находит трек. `source` — какая загрузка сейчас нужна; если неизвестно, годится любая.
    pub fn find(&self, id: &str, source: Option<&str>) -> Option<Arc<Entry>> {
        if !self.enabled() {
            return None;
        }
        let mut open = self.open.lock().unwrap();
        let entry = match open.get(id) {
            Some(e) => e.clone(),
            None => {
                let path = self.dir.join(id);
                let meta: Meta = serde_json::from_slice(&fs::read(path.with_extension("json")).ok()?).ok()?;
                let file = fs::OpenOptions::new().write(true).open(&path).ok()?;
                // Файл короче, чем обещает описание: система могла его урезать.
                if file.metadata().ok()?.len() < meta.ranges.last().map_or(0, |r| r.1) {
                    return None;
                }
                let e = Arc::new(Entry { path, meta: Mutex::new(meta), file: Mutex::new(file), retired: Mutex::new(false) });
                open.insert(id.to_owned(), e.clone());
                e
            }
        };
        if source.is_some_and(|s| s != entry.meta.lock().unwrap().source) || !entry.path.exists() {
            entry.retire();
            open.remove(id);
            return None;
        }
        // Время изменения описания — это «когда последний раз слушали».
        if let Ok(f) = fs::OpenOptions::new().append(true).open(entry.path.with_extension("json")) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(entry)
    }

    /// Находит или заводит место для трека, который сейчас пойдёт из сети.
    pub fn open(&self, id: &str, a: &AudioStream) -> Option<Arc<Entry>> {
        if !self.enabled() {
            return None;
        }
        if let Some(e) = self.find(id, Some(&a.source)) {
            let m = e.meta.lock().unwrap();
            if m.size == a.size && m.mime == a.mime {
                drop(m);
                return Some(e);
            }
            drop(m);
            e.retire();
        }
        fs::create_dir_all(&self.dir).ok()?;
        let path = self.dir.join(id);
        let _ = fs::remove_file(path.with_extension("json"));
        // Новый файл, а не очистка старого: прежний ещё может доигрывать.
        let _ = fs::remove_file(&path);
        let file = fs::OpenOptions::new().write(true).create_new(true).open(&path).ok()?;
        let meta = Meta { size: a.size, mime: a.mime.clone(), loudness: a.loudness, source: a.source.clone(), ranges: vec![] };
        let e = Arc::new(Entry { path, meta: Mutex::new(meta), file: Mutex::new(file), retired: Mutex::new(false) });
        self.open.lock().unwrap().insert(id.to_owned(), e.clone());
        self.trim();
        Some(e)
    }

    /// Занятое место: (имя, байты, когда слушали). Недокачанные файлы считаем по факту.
    fn list(&self) -> Vec<(String, u64, SystemTime)> {
        let mut all = vec![];
        for f in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let (path, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
            if path.extension().is_some() {
                continue;
            }
            let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
            let used = time(&path.with_extension("json")).or_else(|| time(&path)).unwrap_or(SystemTime::UNIX_EPOCH);
            all.push((name, f.metadata().map_or(0, |m| m.len()), used));
        }
        all
    }

    /// Удаляет давно не слушанное, пока не уложимся в предел. Играющее сейчас не трогает.
    pub fn trim(&self) {
        let limit = self.limit.load(Ordering::Relaxed);
        let mut open = self.open.lock().unwrap();
        open.retain(|_, e| Arc::strong_count(e) > 1);
        let mut all = self.list();
        all.sort_by_key(|x| x.2);
        let mut total: u64 = all.iter().map(|x| x.1).sum();
        for (id, bytes, _) in all {
            if total <= limit {
                break;
            }
            if !open.contains_key(&id) {
                self.remove(&id);
                total -= bytes;
            }
        }
    }

    fn remove(&self, id: &str) {
        let path = self.dir.join(id);
        let _ = fs::remove_file(path.with_extension("json"));
        let _ = fs::remove_file(path);
    }

    pub fn clear(&self) {
        for (_, e) in self.open.lock().unwrap().drain() {
            e.retire();
        }
        for (id, ..) in self.list() {
            self.remove(&id);
        }
    }

    pub fn info(&self) -> CacheInfo {
        let all = self.list();
        CacheInfo { bytes: all.iter().map(|x| x.1).sum(), tracks: all.len(), limit: self.limit.load(Ordering::Relaxed) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge() {
        let mut r = vec![];
        for x in [(10, 20), (0, 5), (30, 40), (5, 10), (18, 31)] {
            merge(&mut r, x);
        }
        assert_eq!(r, [(0, 40)]);
        merge(&mut r, (50, 60));
        assert_eq!(r, [(0, 40), (50, 60)]);
    }

    fn audio(size: u64, source: &str) -> AudioStream {
        AudioStream { url: String::new(), mime: "audio/mp4".into(), size, user_agent: "", expires: 0, loudness: Some(1.5), source: source.into() }
    }

    #[test]
    fn keeps_limit_and_survives_restart() {
        let dir = std::env::temp_dir().join(format!("ytcore-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let c = AudioCache::new(dir.clone());
        assert!(c.open("a", &audio(100, "a")).is_none(), "выключенный кэш ничего не пишет");
        c.set_limit(1000);
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            let e = c.open(id, &audio(400, id)).unwrap();
            Writer::new(e.clone(), 0).push(&[i as u8; 400]);
            assert!(e.complete());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // «a» послушали ещё раз, поэтому первым уходит «b».
        assert!(c.find("a", None).is_some());
        c.trim();
        assert!(c.find("b", None).is_none() && c.find("a", None).is_some() && c.find("c", None).is_some());
        // После перезапуска всё на месте, а другая версия трека не подходит.
        let c = AudioCache::new(dir.clone());
        c.set_limit(1000);
        let e = c.find("a", Some("a")).unwrap();
        assert!(e.complete() && e.loudness() == Some(1.5) && e.until(5) == Some(400));
        drop(e);
        assert!(c.find("a", Some("другая")).is_none());
        // Обрезанный файл не выдаём за целый.
        fs::OpenOptions::new().write(true).open(dir.join("c")).unwrap().set_len(10).unwrap();
        assert!(c.find("c", None).is_none());
        // Старый поток, закрывшись позже, не портит описание новой записи.
        let mut old = Writer::new(c.open("d", &audio(400, "d")).unwrap(), 0);
        old.push(&[1; 400]);
        let new = c.open("d", &audio(300, "d")).unwrap();
        Writer::new(new, 0).push(&[2; 100]);
        drop(old);
        let again = AudioCache::new(dir.clone());
        again.set_limit(1000);
        let e = again.find("d", None).unwrap();
        assert_eq!((e.size(), e.until(0)), (300, Some(100)));
        c.clear();
        assert_eq!(c.info().tracks, 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
