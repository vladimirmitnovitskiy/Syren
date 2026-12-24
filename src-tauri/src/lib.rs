#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;
mod store;

#[cfg(target_os = "android")]
use android as platform;
#[cfg(not(target_os = "android"))]
use desktop as platform;

use serde_json::{json, Value};
use std::sync::Arc;
use store::Store;
use tauri::{AppHandle, Manager, State};
use std::collections::HashMap;
use ytcore::{Card, Page, StreamServer, Track, Version, YtClient};

type Res<T> = Result<T, String>;

pub(crate) fn text(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

struct App {
    yt: Arc<YtClient>,
    server: StreamServer,
    store: Store,
}

#[tauri::command]
fn init(app: State<'_, App>) -> Value {
    json!({
        "base": app.server.base,
        "loggedIn": app.yt.logged_in(),
        "android": cfg!(target_os = "android"),
        "library": app.store.library(),
    })
}

#[tauri::command]
async fn search(app: State<'_, App>, query: String, videos: bool) -> Res<Vec<Track>> {
    app.yt.search(&query, videos).await.map_err(text)
}

#[tauri::command]
async fn radio(app: State<'_, App>, id: String) -> Res<Vec<Track>> {
    app.yt.radio(&id).await.map_err(text)
}

/// Заранее находит поток; заодно сообщает настоящую причину, если трек не играет.
#[tauri::command]
async fn prepare(app: State<'_, App>, id: String) -> Res<()> {
    if app.yt.downloaded_file(&id).is_some() {
        return Ok(());
    }
    app.yt.audio(&id, false).await.map(|_| ()).map_err(text)
}

/// Включает подмену цензурных версий.
#[tauri::command]
async fn set_uncensored(app: State<'_, App>, on: bool) -> Res<()> {
    app.yt.set_uncensored(on);
    app.yt.forget_streams().await;
    Ok(())
}

/// Страница исполнителя, альбома или плейлиста.
#[tauri::command]
async fn browse(app: State<'_, App>, id: String) -> Res<Page> {
    app.yt.browse(&id).await.map_err(text)
}

#[tauri::command]
async fn search_artists(app: State<'_, App>, query: String) -> Res<Vec<Card>> {
    app.yt.search_artists(&query).await.map_err(text)
}

/// Скачивает трек; возвращает папку, в которую он сохранён.
#[tauri::command]
async fn download(app: State<'_, App>, track: Track) -> Res<String> {
    let file = app.yt.download(&track).await.map_err(text)?;
    Ok(file.parent().map(|p| p.display().to_string()).unwrap_or_default())
}

#[tauri::command]
fn downloads(app: State<'_, App>) -> Vec<Track> {
    app.yt.downloaded()
}

#[tauri::command]
fn remove_download(app: State<'_, App>, id: String) -> Res<()> {
    app.yt.remove_download(&id).map_err(text)
}

/// Android: копирует скачанный трек в общую папку «Музыка».
#[tauri::command]
async fn export(handle: AppHandle, app: State<'_, App>, id: String) -> Res<()> {
    let file = app.yt.downloaded_file(&id).ok_or("трек не скачан")?;
    platform::export(&handle, &file).await
}

/// Другие загрузки той же песни на YouTube.
#[tauri::command]
async fn versions(app: State<'_, App>, track: Track) -> Res<Vec<Version>> {
    app.yt.versions(&track).await.map_err(text)
}

/// Запоминает версию, выбранную пользователем (`None` — выбирать автоматически).
#[tauri::command]
async fn choose_version(app: State<'_, App>, id: String, version: Option<String>) -> Res<()> {
    app.yt.choose_version(&id, version).await;
    Ok(())
}

/// Заменён ли трек другой версией.
#[tauri::command]
async fn replaced(app: State<'_, App>, id: String) -> Res<bool> {
    Ok(app.yt.uncensored_id(&id).await.is_some())
}

#[tauri::command]
fn save_library(app: State<'_, App>, library: Value) -> Res<()> {
    app.store.save_library(&library).map_err(text)
}

#[tauri::command]
async fn login(handle: AppHandle, app: State<'_, App>) -> Res<bool> {
    let Some(cookies) = platform::login(&handle).await? else {
        return Ok(false);
    };
    app.store.save_cookies(Some(&cookies)).map_err(text)?;
    app.yt.set_cookies(Some(cookies)).await;
    Ok(app.yt.logged_in())
}

#[tauri::command]
async fn logout(handle: AppHandle, app: State<'_, App>) -> Res<()> {
    app.store.save_cookies(None).map_err(text)?;
    app.yt.set_cookies(None).await;
    platform::logout(&handle).await
}

/// Команды системному плееру Android (на ПК играет сам интерфейс).
#[tauri::command]
async fn native(handle: AppHandle, command: String, args: Value) -> Res<Value> {
    platform::native(&handle, &command, args).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(platform::plugin())
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            let store = Store::open(data.clone())?;
            // На ПК — обычная папка «Музыка», на Android — память приложения.
            let music = match app.path().audio_dir() {
                Ok(d) if cfg!(not(target_os = "android")) => d.join("YTplayer"),
                _ => data.join("downloads"),
            };
            let yt = YtClient::new(app.path().app_cache_dir()?, music, data.join("downloads.json"))?;
            let library = store.library();
            yt.set_uncensored(library["uncensored"].as_bool().unwrap_or(true));
            let chosen: HashMap<String, String> =
                serde_json::from_value(library["versions"].clone()).unwrap_or_default();
            let server = tauri::async_runtime::block_on(async {
                for (id, version) in chosen {
                    yt.choose_version(&id, Some(version)).await;
                }
                yt.set_cookies(store.cookies()).await;
                StreamServer::start(yt.clone()).await
            })?;
            app.manage(App { yt, server, store });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            init, search, radio, prepare, set_uncensored, versions, choose_version, replaced, browse,
            search_artists, download, downloads, remove_download, export, save_library, login, logout, native
        ])
        .run(tauri::generate_context!())
        .expect("не удалось запустить приложение");
}
