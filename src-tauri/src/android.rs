use crate::{text, Res};
use serde_json::{json, Value};
use tauri::{
    plugin::{PluginHandle, TauriPlugin},
    AppHandle, Manager, Wry,
};

struct Native(PluginHandle<Wry>);

/// Команды, которые интерфейсу разрешено передавать плееру.
const COMMANDS: [&str; 9] = ["adopt", "sound", "load", "sync", "jump", "toggle", "seek", "repeat", "state"];

pub fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("native-player")
        .setup(|app, api| {
            app.manage(Native(api.register_android_plugin("io.syren.music", "NativePlugin")?));
            Ok(())
        })
        .build()
}

async fn call(app: &AppHandle, command: &str, args: Value) -> Res<Value> {
    app.state::<Native>().0.run_mobile_plugin_async(command, args).await.map_err(text)
}

pub async fn login(app: &AppHandle) -> Res<Option<String>> {
    let v = call(app, "login", json!({})).await?;
    Ok(v["cookies"].as_str().map(str::to_owned))
}

pub async fn logout(app: &AppHandle) -> Res<()> {
    call(app, "logout", json!({})).await.map(|_| ())
}

pub async fn native(app: &AppHandle, command: &str, args: Value) -> Res<Value> {
    if !COMMANDS.contains(&command) {
        return Err(format!("неизвестная команда {command}"));
    }
    call(app, command, args).await
}

pub async fn export(app: &AppHandle, file: &std::path::Path) -> Res<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    call(app, "export", json!({ "path": file.to_string_lossy(), "name": name })).await.map(|_| ())
}

/// Google разрешает такой вход только в обычном браузере, не внутри программы.
pub fn open_url(app: &AppHandle, url: String) -> Result<(), ytsync::Error> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { call(&app, "openUrl", json!({ "url": url })).await });
    Ok(())
}

/// Закрывает страницу входа и показывает плеер.
pub fn bring_back(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { call(&app, "bringBack", json!({})).await });
}

/// Имя файла этой системы в описании новой версии.
pub const UPDATE: &str = "android";

pub fn can_update() -> bool {
    true
}

/// Открывает системный установщик; он же сверяет, что подпись приложения прежняя.
pub async fn install(app: &AppHandle, file: &std::path::Path) -> Res<()> {
    call(app, "install", json!({ "path": file.to_string_lossy(), "name": "" })).await.map(|_| ())
}
