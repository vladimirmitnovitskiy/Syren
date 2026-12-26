//! Файлы пользователя: медиатека и cookies входа.
use serde_json::Value;
use std::{fs, io, path::{Path, PathBuf}, sync::Mutex};

pub struct Store {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Store {
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, lock: Mutex::new(()) })
    }

    pub fn library(&self) -> Value {
        let path = self.dir.join("library.json");
        let Ok(text) = fs::read_to_string(&path) else { return Value::Null };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            // Повреждённый файл сохраняем: вдруг его можно восстановить вручную.
            let _ = fs::rename(&path, self.dir.join("library.broken.json"));
            Value::Null
        })
    }

    pub fn save_library(&self, v: &Value) -> io::Result<()> {
        self.write("library.json", v.to_string().as_bytes())
    }

    /// Запоминает, что прослушали без открытого плеера: волна узнает об этом при следующем запуске.
    #[cfg(any(target_os = "android", test))]
    pub fn add_heard(&self, track: &Value, kind: &str, at: i64) -> io::Result<()> {
        let mut all = self.heard();
        all.push(serde_json::json!({ "track": track, "kind": kind, "at": at }));
        let skip = all.len().saturating_sub(500);
        self.write("heard.json", Value::from(all.split_off(skip)).to_string().as_bytes())
    }

    pub fn take_heard(&self) -> Vec<Value> {
        let all = self.heard();
        let _ = fs::remove_file(self.dir.join("heard.json"));
        all
    }

    fn heard(&self) -> Vec<Value> {
        fs::read(self.dir.join("heard.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn cookies(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("cookies.txt")).ok()
    }

    pub fn save_cookies(&self, cookies: Option<&str>) -> io::Result<()> {
        match cookies {
            Some(c) => self.write("cookies.txt", c.as_bytes()),
            None => match fs::remove_file(self.dir.join("cookies.txt")) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }

    /// Пишет через временный файл, чтобы сбой не испортил прежние данные.
    fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = self.dir.join(format!("{name}.tmp"));
        write_private(&tmp, data)?;
        fs::rename(tmp, self.dir.join(name))
    }
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use io::Write;
    let _ = fs::remove_file(path);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path)?;
    f.write_all(data)?;
    f.sync_all()
}
