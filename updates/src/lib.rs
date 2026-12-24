//! Проверка и загрузка новых версий с GitHub.
//! Файл принимается, только если подписан ключом проекта: доступа к GitHub для подмены мало.
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

const RELEASES: &str = "https://github.com/vladimirmitnovitskiy/Syren/releases";
const KEY: &str = include_str!("../update.pub");
const MAX_SIZE: u64 = 300 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    files: HashMap<String, File>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
struct File {
    name: String,
    size: u64,
    signature: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Update {
    pub version: String,
    pub notes: String,
    #[serde(skip)]
    file: File,
}

pub struct Updater {
    http: reqwest::Client,
    base: String,
    key: String,
}

/// `1.2.3` -> `(1, 2, 3)`; всё остальное не принимаем, версия попадает в адрес.
fn parse(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten());
    let r = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(r)
}

/// Ключ и подписи Tauri хранит текстом minisign в base64.
fn text(b64: &str) -> Result<String> {
    Ok(String::from_utf8(STANDARD.decode(b64.trim())?)?)
}

impl Updater {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Syren")
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { http, base: RELEASES.into(), key: KEY.into() })
    }

    pub fn page() -> &'static str {
        concat!("https://github.com/vladimirmitnovitskiy/Syren", "/releases/latest")
    }

    /// Новая версия для системы `platform`, если она вышла.
    pub async fn check(&self, current: &str, platform: &str) -> Result<Option<Update>> {
        let url = format!("{}/latest/download/latest.json", self.base);
        let resp = self.http.get(url).send().await.context("нет связи с GitHub")?;
        if resp.status() == 404 {
            return Ok(None);
        }
        let m: Manifest = resp.error_for_status().context("GitHub не ответил")?.json().await.context("описание версии повреждено")?;
        let new = parse(&m.version).context("непонятный номер версии")?;
        if new <= parse(current).context("непонятный номер версии")? {
            return Ok(None);
        }
        let Some(file) = m.files.get(platform).cloned() else { return Ok(None) };
        let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
        if !file.name.bytes().all(safe) || file.name.starts_with('.') || file.size > MAX_SIZE {
            bail!("описание версии повреждено");
        }
        Ok(Some(Update { version: m.version, notes: m.notes, file }))
    }

    /// Скачивает файл в `dir`, проверяет подпись и возвращает путь. `progress` получает проценты.
    pub async fn download(&self, u: &Update, dir: &Path, progress: impl Fn(u64)) -> Result<PathBuf> {
        // Прежние загрузки больше не нужны.
        let _ = tokio::fs::remove_dir_all(dir).await;
        tokio::fs::create_dir_all(dir).await?;
        let url = format!("{}/download/v{}/{}", self.base, u.version, u.file.name);
        let mut resp = self.http.get(url).send().await.context("нет связи с GitHub")?.error_for_status()?;
        let (mut data, mut shown) = (Vec::with_capacity(u.file.size as usize), 0);
        while let Some(part) = resp.chunk().await.context("загрузка прервалась")? {
            data.extend_from_slice(&part);
            if data.len() as u64 > u.file.size {
                bail!("размер файла не совпал");
            }
            let pct = data.len() as u64 * 100 / u.file.size.max(1);
            if pct > shown {
                shown = pct;
                progress(pct);
            }
        }
        self.verify(&data, &u.file.signature)?;
        let path = dir.join(&u.file.name);
        let mut f = tokio::fs::File::create(&path).await?;
        f.write_all(&data).await?;
        f.sync_all().await?;
        Ok(path)
    }

    /// Сверяет подпись встроенным ключом.
    pub fn verify(&self, data: &[u8], signature: &str) -> Result<()> {
        let key = PublicKey::decode(&text(&self.key)?).context("ключ проекта повреждён")?;
        let ok = text(signature)
            .ok()
            .and_then(|s| Signature::decode(&s).ok())
            .is_some_and(|s| key.verify(data, &s, false).is_ok());
        if !ok {
            bail!("подпись файла не подходит, обновление не установлено");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};

    #[test]
    fn versions() {
        assert!(parse("1.10.0") > parse("1.9.9"));
        for bad in ["1.0", "1.0.0.0", "1.0.x", "1.0.0/../..", "+1.0.0", ""] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(PublicKey::decode(&text(KEY).unwrap()).is_ok());
    }

    #[tokio::test]
    async fn check_and_download() {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let body = b"new version".to_vec();
        let sign = |d: &[u8]| STANDARD.encode(minisign::sign(None, &pair.sk, d, None, None).unwrap().into_string());
        let manifest = |sig: String| {
            serde_json::json!({ "version": "1.2.0", "notes": "n", "files": { "android": { "name": "a.apk", "size": 11, "signature": sig } } }).to_string()
        };
        let (good, bad) = (manifest(sign(&body)), manifest(sign(b"other file!")));
        let app = |m: String| {
            let body = body.clone();
            Router::new()
                .route("/latest/download/latest.json", get(move || async move { m }))
                .route("/download/v1.2.0/a.apk", get(move || async move { body }))
        };
        let dir = std::env::temp_dir().join(format!("syren-upd-{}", std::process::id()));
        for (m, valid) in [(good, true), (bad, false)] {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", l.local_addr().unwrap());
            let app = app(m);
            tokio::spawn(async move { axum::serve(l, app).await });
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            let key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
            let up = Updater { http, base, key };
            assert!(up.check("1.2.0", "android").await.unwrap().is_none());
            assert!(up.check("1.1.9", "windows").await.unwrap().is_none());
            let u = up.check("1.1.9", "android").await.unwrap().unwrap();
            let got = up.download(&u, &dir, |_| {}).await;
            if valid {
                assert_eq!(std::fs::read(got.unwrap()).unwrap(), body);
            } else {
                assert!(got.unwrap_err().to_string().contains("подпись"));
                assert!(!dir.join("a.apk").exists());
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
