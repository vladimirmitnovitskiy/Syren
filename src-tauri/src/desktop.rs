use crate::{text, Res};
use serde_json::Value;
use std::time::Duration;
use tauri::{plugin::TauriPlugin, AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, Wry};

const LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3D%252F";

pub fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("native-player").build()
}

/// Открывает окно Google и ждёт, пока пользователь войдёт или закроет его.
pub async fn login(app: &AppHandle) -> Res<Option<String>> {
    if let Some(w) = app.get_webview_window("login") {
        let _ = w.set_focus();
        return Ok(None);
    }
    WebviewWindowBuilder::new(app, "login", WebviewUrl::External(LOGIN_URL.parse().unwrap()))
        .title("Вход в YouTube")
        .inner_size(520.0, 720.0)
        .build()
        .map_err(text)?;
    let youtube: tauri::Url = "https://www.youtube.com/".parse().unwrap();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(w) = app.get_webview_window("login") else { return Ok(None) };
        let Ok(list) = w.cookies_for_url(youtube.clone()) else { continue };
        let cookies = list
            .iter()
            .map(|c| format!("{}={}", c.name(), c.value()))
            .collect::<Vec<_>>()
            .join("; ");
        if ytcore::is_logged_in(&cookies) {
            let _ = w.close();
            return Ok(Some(cookies));
        }
    }
}

pub async fn logout(app: &AppHandle) -> Res<()> {
    match app.get_webview_window("main") {
        Some(w) => w.clear_all_browsing_data().map_err(text),
        None => Ok(()),
    }
}

pub async fn native(_: &AppHandle, _: &str, _: Value) -> Res<Value> {
    Err("доступно только на Android".into())
}

pub async fn export(_: &AppHandle, _: &std::path::Path) -> Res<()> {
    Err("на ПК файлы уже лежат в папке «Музыка»".into())
}

/// Google разрешает такой вход только в обычном браузере, не внутри программы.
pub fn open_url(_: &AppHandle, url: String) -> Result<(), ytsync::Error> {
    Ok(open::that_detached(url)?)
}

/// Показывает окно плеера после входа в браузере.
pub fn bring_back(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_focus();
    }
}
