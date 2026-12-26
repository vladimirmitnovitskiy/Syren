//! Общее для окна и фоновой работы: поток, медиатека, вход. Создаётся один раз на процесс.
//! В Android Auto музыку запускают без открытого плеера, поэтому Tauri здесь не нужен.
use crate::store::Store;
use anyhow::Result;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use ytcore::{StreamServer, YtClient};

pub struct Core {
    pub yt: Arc<YtClient>,
    pub server: StreamServer,
    pub store: Store,
}

/// Сколько места отдавать прослушанному, пока пользователь не выбрал сам.
const CACHE_MB: u64 = 1000;

static CORE: OnceLock<Core> = OnceLock::new();
static STARTING: Mutex<()> = Mutex::new(());

/// Возвращает готовое ядро или создаёт его.
pub fn start(data: PathBuf, cache: PathBuf, music: PathBuf) -> Result<&'static Core> {
    let _guard = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = CORE.get() {
        return Ok(c);
    }
    let store = Store::open(data.clone())?;
    let yt = YtClient::new(cache, music, data.join("downloads.json"))?;
    let library = store.library();
    yt.set_uncensored(library["uncensored"].as_bool().unwrap_or(true));
    yt.set_cache_limit(library["cacheMb"].as_u64().unwrap_or(CACHE_MB));
    let chosen: HashMap<String, String> = serde_json::from_value(library["versions"].clone()).unwrap_or_default();
    let server = tauri::async_runtime::block_on(async {
        for (id, version) in chosen {
            yt.choose_version(&id, Some(version)).await;
        }
        yt.set_cookies(store.cookies()).await;
        StreamServer::start(yt.clone()).await
    })?;
    Ok(CORE.get_or_init(|| Core { yt, server, store }))
}
