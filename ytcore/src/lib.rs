//! Ядро плеера: поиск, получение аудиопотока и локальный сервер для него.
mod browse;
mod cache;
mod downloads;
mod lyrics;
mod music;
mod player;
mod reupload;
mod server;
mod solver;
mod traits;
mod uncensored;
pub mod wave;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

pub use cache::CacheInfo;
pub use browse::{Artist, Card, More, Page};
pub use lyrics::Lyrics;
pub use reupload::Version;
pub use server::StreamServer;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub thumb: Option<String>,
    /// Пометка «E»: версия без цензуры.
    #[serde(default)]
    pub explicit: bool,
    /// Исполнители, у которых есть своя страница.
    #[serde(default)]
    pub artists: Vec<Artist>,
    /// Загружено обычным пользователем, а не исполнителем или лейблом.
    #[serde(default)]
    pub ugc: bool,
}

#[derive(Debug, Clone)]
pub struct AudioStream {
    pub url: String,
    pub mime: String,
    pub size: u64,
    pub user_agent: &'static str,
    pub expires: u64,
    /// Насколько трек громче обычного по измерению YouTube, дБ.
    pub loudness: Option<f32>,
    /// Идентификатор загрузки, которая играет на самом деле.
    pub source: String,
}

pub struct YtClient {
    http: reqwest::Client,
    cookies: RwLock<Option<String>>,
    cache_dir: PathBuf,
    downloads: downloads::Downloads,
    cache: cache::AudioCache,
    session: Mutex<Option<Arc<player::Session>>>,
    streams: Mutex<HashMap<String, AudioStream>>,
    uncensored: AtomicBool,
    known: std::sync::Mutex<HashMap<String, Track>>,
    /// Трек -> найденная версия без цензуры, если она есть.
    swaps: std::sync::Mutex<HashMap<String, Option<String>>>,
    /// Выбор пользователя; он важнее автоматического.
    chosen: std::sync::Mutex<HashMap<String, String>>,
    resolving: Mutex<()>,
    /// Настроение песен и есть ли в них слова.
    traits: std::sync::Mutex<traits::Known>,
    /// Треки, ссылки на которые сейчас ищутся.
    pending: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// До этого времени не ищем замены сами: YouTube просил подождать.
    quiet_until: AtomicU64,
}

impl YtClient {
    /// `music_dir` — куда скачивать треки, `index` — файл со списком скачанного.
    pub fn new(cache_dir: PathBuf, music_dir: PathBuf, index: PathBuf) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&cache_dir)?;
        let swaps = std::fs::read(cache_dir.join("versions-2.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let audio = cache_dir.join("audio");
        let traits = std::fs::read(cache_dir.join("traits.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Ok(Arc::new(Self {
            http: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(15))
                .read_timeout(std::time::Duration::from_secs(30))
                .build()?,
            cookies: RwLock::new(None),
            cache_dir,
            downloads: downloads::Downloads::open(music_dir, index),
            cache: cache::AudioCache::new(audio),
            session: Mutex::new(None),
            streams: Mutex::new(HashMap::new()),
            uncensored: AtomicBool::new(true),
            known: Default::default(),
            swaps: std::sync::Mutex::new(swaps),
            chosen: Default::default(),
            resolving: Default::default(),
            traits: std::sync::Mutex::new(traits),
            pending: Default::default(),
            quiet_until: AtomicU64::new(0),
        }))
    }

    /// Задаёт cookies youtube.com в виде `a=b; c=d` (или убирает их при выходе).
    pub async fn set_cookies(&self, cookies: Option<String>) {
        *self.cookies.write().unwrap() = cookies.filter(|c| is_logged_in(c));
        *self.session.lock().await = None;
        self.streams.lock().await.clear();
    }

    pub fn logged_in(&self) -> bool {
        self.cookies.read().unwrap().is_some()
    }

    fn cookies(&self) -> Option<String> {
        self.cookies.read().unwrap().clone()
    }

    async fn post_json(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        // YouTube случайно отклоняет примерно каждый десятый запрос, и второй раз он проходит.
        // Если отказы не прекращаются, это уже настоящее ограничение: отступаем.
        let mut pauses = [400, 1500].into_iter();
        let (resp, status) = loop {
            let again = req.try_clone();
            let resp = again.context("запрос нельзя повторить")?.send().await.context("нет связи с YouTube")?;
            let status = resp.status();
            match pauses.next() {
                Some(ms) if status == 403 => tokio::time::sleep(std::time::Duration::from_millis(ms)).await,
                _ => break (resp, status),
            }
        };
        if matches!(status.as_u16(), 403 | 429) {
            self.quiet_until.store(now() + 15 * 60, Ordering::Relaxed);
            bail!("YouTube временно ограничил запросы с этого адреса. Подождите немного или смените сервер VPN");
        }
        if !status.is_success() {
            bail!("YouTube ответил ошибкой {status}");
        }
        Ok(resp.json().await?)
    }
}

fn cookie<'a>(cookies: &'a str, name: &str) -> Option<&'a str> {
    cookies
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// Те же признаки входа, что использует сам сайт.
pub fn is_logged_in(cookies: &str) -> bool {
    cookie(cookies, "LOGIN_INFO").is_some()
        && ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID"]
            .iter()
            .any(|n| cookie(cookies, n).is_some())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Заголовок Authorization, который веб-клиент YouTube считает из cookies.
fn sid_authorization(cookies: &str, origin: &str, user_session_id: Option<&str>) -> Option<String> {
    let third = cookie(cookies, "__Secure-3PAPISID");
    let parts: Vec<String> = [
        ("SAPISIDHASH", cookie(cookies, "SAPISID").or(third)),
        ("SAPISID1PHASH", cookie(cookies, "__Secure-1PAPISID")),
        ("SAPISID3PHASH", third),
    ]
    .into_iter()
    .filter_map(|(scheme, sid)| Some(sid_hash(scheme, sid?, origin, user_session_id, now())))
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn sid_hash(scheme: &str, sid: &str, origin: &str, user: Option<&str>, ts: u64) -> String {
    let (prefix, suffix) = match user {
        Some(u) => (format!("{u} "), "_u"),
        None => (String::new(), ""),
    };
    let digest = Sha1::digest(format!("{prefix}{ts} {sid} {origin}").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{scheme} {ts}_{hex}{suffix}")
}

/// Идентификатор видео попадает в URL и имена, поэтому формат проверяем строго.
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_detection() {
        assert!(is_logged_in("LOGIN_INFO=x; SAPISID=y"));
        assert!(is_logged_in("a=b; __Secure-3PAPISID=y; LOGIN_INFO=x=="));
        assert!(!is_logged_in("SAPISID=y"));
        assert!(!is_logged_in("LOGIN_INFO=x"));
    }

    #[test]
    fn sid_hash_format() {
        // sha1("1 abc https://www.youtube.com")
        let h = sid_hash("SAPISIDHASH", "abc", "https://www.youtube.com", None, 1);
        assert!(h.starts_with("SAPISIDHASH 1_") && h.len() == "SAPISIDHASH 1_".len() + 40);
        assert!(sid_hash("S", "abc", "o", Some("7"), 1).ends_with("_u"));
    }

    #[test]
    fn video_ids() {
        assert!(valid_video_id("5NV6Rdv1a3I"));
        assert!(!valid_video_id("../../etc/p"));
        assert!(!valid_video_id("short"));
    }
}
