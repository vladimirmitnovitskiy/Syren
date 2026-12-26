//! Скачанные треки: файлы и их список.
use crate::{Track, YtClient};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::io::AsyncWriteExt;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    track: Track,
    file: PathBuf,
    at: u64,
    #[serde(default)]
    loudness: Option<f32>,
}

pub(crate) struct Downloads {
    dir: PathBuf,
    index: PathBuf,
    items: Mutex<HashMap<String, Entry>>,
}

impl Downloads {
    pub fn open(dir: PathBuf, index: PathBuf) -> Self {
        let items = std::fs::read(&index).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { dir, index, items: Mutex::new(items) }
    }

    /// Файл трека, если он скачан и до сих пор на месте.
    pub fn file(&self, id: &str) -> Option<PathBuf> {
        self.items.lock().unwrap().get(id).map(|e| e.file.clone()).filter(|f| f.is_file())
    }

    fn save(&self) -> Result<()> {
        let json = serde_json::to_vec(&*self.items.lock().unwrap())?;
        let tmp = self.index.with_extension("tmp");
        std::fs::write(&tmp, json)?;
        Ok(std::fs::rename(tmp, &self.index)?)
    }
}

/// Имя файла, допустимое во всех системах.
fn file_name(t: &Track) -> String {
    let name: String = format!("{} - {}", t.artist, t.title)
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(110)
        .collect();
    name.trim_matches([' ', '.']).to_owned()
}

fn free_path(dir: &Path, t: &Track, ext: &str) -> PathBuf {
    let name = file_name(t);
    let plain = dir.join(format!("{name}.{ext}"));
    // Чужой файл с таким же именем не трогаем.
    if plain.exists() { dir.join(format!("{name} [{}].{ext}", t.id)) } else { plain }
}

impl YtClient {
    /// Скачивает трек и возвращает путь к файлу.
    pub async fn download(&self, t: &Track) -> Result<PathBuf> {
        if let Some(f) = self.downloads.file(&t.id) {
            return Ok(f);
        }
        // Песня уже целиком в кэше: сеть не нужна.
        let cached = self.cached(&t.id).filter(|e| e.complete());
        let audio = match &cached {
            Some(_) => None,
            None => Some(self.audio(&t.id, false).await?),
        };
        let (loudness, mime) = match (&cached, &audio) {
            (Some(e), _) => (e.loudness(), e.mime()),
            (_, Some(a)) => (a.loudness, a.mime.clone()),
            _ => unreachable!(),
        };
        let ext = if mime.contains("webm") { "webm" } else { "m4a" };
        tokio::fs::create_dir_all(&self.downloads.dir).await.context("нет доступа к папке для музыки")?;
        let part = self.downloads.dir.join(format!(".{}.part", t.id));
        let done = match (&cached, audio) {
            (Some(e), _) => tokio::fs::copy(e.path(), &part).await.map(|_| ()).map_err(Into::into),
            (_, Some(audio)) => self.save_audio(t, audio, &part).await,
            _ => unreachable!(),
        };
        if let Err(e) = done {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        let file = free_path(&self.downloads.dir, t, ext);
        tokio::fs::rename(&part, &file).await?;
        let entry = Entry { track: t.clone(), file: file.clone(), at: crate::now(), loudness };
        self.downloads.items.lock().unwrap().insert(t.id.clone(), entry);
        self.downloads.save()?;
        Ok(file)
    }

    async fn save_audio(&self, t: &Track, mut audio: crate::AudioStream, part: &Path) -> Result<()> {
        let mut out = tokio::fs::File::create(part).await?;
        let (mut pos, mut failures) = (0, 0);
        while pos < audio.size {
            let step = async {
                let mut resp = self.chunk(&audio, pos, audio.size - 1).await?;
                while let Some(bytes) = resp.chunk().await? {
                    out.write_all(&bytes).await?;
                    pos += bytes.len() as u64;
                    failures = 0;
                }
                anyhow::Ok(())
            };
            if let Err(e) = step.await {
                failures += 1;
                if failures > 4 {
                    return Err(e.context("не удалось скачать трек"));
                }
                tokio::time::sleep(Duration::from_secs(failures)).await;
                if let Ok(a) = self.audio(&t.id, true).await {
                    if a.size != audio.size {
                        bail!("YouTube сменил дорожку, попробуйте ещё раз");
                    }
                    audio = a;
                }
            }
        }
        out.sync_all().await?;
        Ok(())
    }

    /// Скачанные треки, новые первыми.
    pub fn downloaded(&self) -> Vec<Track> {
        let items = self.downloads.items.lock().unwrap();
        let mut all: Vec<&Entry> = items.values().filter(|e| e.file.is_file()).collect();
        all.sort_by_key(|e| std::cmp::Reverse(e.at));
        all.into_iter().map(|e| e.track.clone()).collect()
    }

    /// Внешний `None` — трек не скачан.
    pub(crate) fn downloaded_loudness(&self, id: &str) -> Option<Option<f32>> {
        self.downloads.file(id)?;
        self.downloads.items.lock().unwrap().get(id).map(|e| e.loudness)
    }

    pub fn downloaded_file(&self, id: &str) -> Option<PathBuf> {
        self.downloads.file(id)
    }

    pub fn remove_download(&self, id: &str) -> Result<()> {
        let entry = self.downloads.items.lock().unwrap().get(id).cloned();
        if let Some(e) = entry {
            if e.file.is_file() {
                std::fs::remove_file(&e.file).context("не удалось удалить файл")?;
            }
            self.downloads.items.lock().unwrap().remove(id);
            self.downloads.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        let t = |artist: &str, title: &str| Track { artist: artist.into(), title: title.into(), ..Default::default() };
        assert_eq!(file_name(&t("AC/DC", "T.N.T.")), "AC_DC - T.N.T");
        assert_eq!(file_name(&t("..", "../../x")), "- .._.._x".trim_matches([' ', '.']).to_owned());
        assert!(!file_name(&t("a", "b\\c:d\n")).contains(['\\', ':', '\n']));
        assert!(file_name(&t("я", &"ж".repeat(500))).len() < 255);
    }

    #[test]
    fn index_survives_restart_and_missing_files() {
        let dir = std::env::temp_dir().join(format!("ytcore-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (index, file) = (dir.join("i.json"), dir.join("a.m4a"));
        std::fs::write(&file, b"x").unwrap();
        let d = Downloads::open(dir.clone(), index.clone());
        d.items.lock().unwrap().insert("a".into(), Entry { track: Track::default(), file: file.clone(), at: 1, loudness: None });
        d.save().unwrap();
        let d = Downloads::open(dir.clone(), index);
        assert_eq!(d.file("a"), Some(file.clone()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(d.file("a"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
