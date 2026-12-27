#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(any(target_os = "android", test))]
mod auto;
mod core;
mod store;

#[cfg(target_os = "android")]
use android as platform;
#[cfg(not(target_os = "android"))]
use desktop as platform;

use serde_json::{json, Value};
use std::sync::Mutex;
use crate::core::Core;
use tauri::{AppHandle, Emitter, Manager, State};
use updates::{Update, Updater};
use ytcore::{CacheInfo, Card, Lyrics, More, Page, Track, Version};

use ytsync::{Client, Drive, Pull};

type Res<T> = Result<T, String>;

pub(crate) fn text(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

struct App {
    core: &'static Core,
    /// `None`, если плеер собран без регистрации в Google.
    drive: Option<Drive>,
    updater: Updater,
    /// Последняя найденная новая версия.
    update: Mutex<Option<Update>>,
}

impl std::ops::Deref for App {
    type Target = Core;
    fn deref(&self) -> &Core {
        self.core
    }
}

#[tauri::command]
fn init(app: State<'_, App>) -> Value {
    json!({
        "base": app.server.base,
        "loggedIn": app.yt.logged_in(),
        "version": env!("CARGO_PKG_VERSION"),
        "android": cfg!(target_os = "android"),
        "library": app.store.library(),
        "heard": app.store.take_heard(),
        "drive": app.drive.as_ref().map(Drive::connected),
    })
}

#[tauri::command]
async fn search(app: State<'_, App>, query: String, videos: bool) -> Res<Vec<Track>> {
    app.yt.search(&query, videos).await.map_err(text)
}

#[tauri::command]
async fn radio(app: State<'_, App>, id: String, kind: Option<String>) -> Res<Vec<Track>> {
    app.yt.radio_of(&id, kind.as_deref().unwrap_or_default()).await.map_err(text)
}

/// Заранее находит поток; заодно сообщает настоящую причину, если трек не играет.
#[tauri::command]
async fn prepare(app: State<'_, App>, id: String) -> Res<()> {
    app.yt.prepare(&id).await.map_err(text)
}

/// Включает подмену цензурных версий.
#[tauri::command]
async fn set_uncensored(app: State<'_, App>, on: bool) -> Res<()> {
    app.yt.set_uncensored(on);
    app.yt.forget_streams().await;
    Ok(())
}

/// Громкость трека относительно обычной, дБ.
#[tauri::command]
async fn loudness(app: State<'_, App>, id: String) -> Res<Option<f32>> {
    app.yt.loudness(&id).await.map_err(text)
}

#[tauri::command]
async fn lyrics(app: State<'_, App>, track: Track) -> Res<Option<Lyrics>> {
    app.yt.lyrics(&track).await.map_err(text)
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

/// Настроение песен и есть ли в них слова.
#[tauri::command]
async fn traits(app: State<'_, App>, ids: Vec<String>) -> Res<std::collections::HashMap<String, Vec<String>>> {
    Ok(app.yt.traits(&ids).await)
}

/// Сколько места занимают прослушанные песни.
#[tauri::command]
fn cache_info(app: State<'_, App>) -> CacheInfo {
    app.yt.cache_info()
}

#[tauri::command]
fn set_cache(app: State<'_, App>, mb: u64) -> CacheInfo {
    app.yt.set_cache_limit(mb);
    app.yt.cache_info()
}

#[tauri::command]
fn clear_cache(app: State<'_, App>) -> CacheInfo {
    app.yt.clear_cache();
    app.yt.cache_info()
}

/// Следующая часть длинного плейлиста.
#[tauri::command]
async fn browse_more(app: State<'_, App>, token: String) -> Res<More> {
    app.yt.browse_more(&token).await.map_err(text)
}

#[tauri::command]
async fn search_playlists(app: State<'_, App>, query: String) -> Res<Vec<Card>> {
    app.yt.search_playlists(&query).await.map_err(text)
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

fn drive<'a>(app: &'a State<'_, App>) -> Res<&'a Drive> {
    app.drive.as_ref().ok_or("эта сборка без синхронизации".into())
}

#[tauri::command]
async fn drive_connect(handle: AppHandle, app: State<'_, App>) -> Res<bool> {
    drive(&app)?.connect(|url| platform::open_url(&handle, url), || platform::bring_back(&handle)).await.map_err(text)
}

#[tauri::command]
fn drive_cancel(app: State<'_, App>) -> Res<()> {
    drive(&app)?.cancel();
    Ok(())
}

#[tauri::command]
async fn drive_disconnect(app: State<'_, App>) -> Res<()> {
    drive(&app)?.disconnect().await.map_err(text)
}

#[tauri::command]
async fn drive_pull(app: State<'_, App>, known: String) -> Res<Pull> {
    drive(&app)?.pull(&known).await.map_err(text)
}

#[tauri::command]
async fn drive_push(app: State<'_, App>, doc: String) -> Res<String> {
    drive(&app)?.push(&doc).await.map_err(text)
}

#[tauri::command]
fn drive_connected(app: State<'_, App>) -> bool {
    app.drive.as_ref().is_some_and(Drive::connected)
}

/// Ищет новую версию для этой системы.
#[tauri::command]
async fn check_update(app: State<'_, App>) -> Res<Option<Update>> {
    let found = app.updater.check(env!("CARGO_PKG_VERSION"), platform::UPDATE).await.map_err(text)?;
    *app.update.lock().unwrap() = found.clone();
    Ok(found)
}

/// Скачивает и ставит найденную версию. `false` — открыта страница загрузки: сам плеер здесь обновиться не может.
#[tauri::command]
async fn install_update(handle: AppHandle, app: State<'_, App>) -> Res<bool> {
    let update = app.update.lock().unwrap().clone().ok_or("новой версии нет")?;
    if !platform::can_update() {
        platform::open_url(&handle, Updater::page().into()).map_err(text)?;
        return Ok(false);
    }
    let dir = handle.path().app_cache_dir().map_err(text)?.join("update");
    let file = app.updater.download(&update, &dir, |pct| { let _ = handle.emit("update-progress", pct); }).await.map_err(text)?;
    platform::install(&handle, &file).await?;
    Ok(true)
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
            // На ПК — обычная папка «Музыка», на Android — память приложения.
            let music = match app.path().audio_dir() {
                Ok(d) if cfg!(not(target_os = "android")) => d.join("Syren"),
                _ => data.join("downloads"),
            };
            let core = core::start(data.clone(), app.path().app_cache_dir()?, music)?;
            let drive = match (option_env!("GOOGLE_CLIENT_ID"), option_env!("GOOGLE_CLIENT_SECRET")) {
                (Some(id), Some(secret)) => Some(Drive::new(Client { id, secret }, data.join("google.txt"))?),
                _ => None,
            };
            app.manage(App { core, drive, updater: Updater::new()?, update: Default::default() });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            init, search, radio, prepare, set_uncensored, versions, choose_version, replaced, browse, loudness, lyrics,
            search_artists, browse_more, search_playlists, traits, cache_info, set_cache, clear_cache, download, downloads, remove_download, export, drive_connect, drive_cancel,
            drive_disconnect, drive_pull, drive_push, drive_connected, check_update,
            install_update, save_library, login, logout, native
        ])
        .build(tauri::generate_context!())
        .expect("не удалось запустить приложение")
        .run(|_app, _event| {
            // Android закрывает окно и сам, например при нехватке памяти. Музыка при этом должна играть дальше,
            // а когда плеер откроют снова, новому экрану нужно новое окно.
            #[cfg(target_os = "android")]
            match _event {
                tauri::RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
                tauri::RunEvent::ActivityRequested { activity_id, .. } => {
                    if let Some(w) = _app.get_webview_window("main") {
                        let _ = w.destroy();
                    }
                    let config = _app.config().app.windows[0].clone();
                    let window = tauri::WebviewWindowBuilder::from_config(_app, &config).and_then(|b| b.activity_id(activity_id).build());
                    if let Err(e) = window {
                        eprintln!("окно не открылось: {e}");
                    }
                }
                _ => {}
            }
        });
}
