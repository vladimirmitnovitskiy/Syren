use crate::{text, Res};
use serde_json::{json, Value};
use tauri::{
    plugin::{PluginHandle, TauriPlugin},
    AppHandle, Manager, Wry,
};

struct Native(PluginHandle<Wry>);

/// Команды, которые интерфейсу разрешено передавать плееру.
const COMMANDS: [&str; 7] = ["load", "sync", "jump", "toggle", "seek", "repeat", "state"];

pub fn plugin() -> TauriPlugin<Wry> {
    tauri::plugin::Builder::new("native-player")
        .setup(|app, api| {
            app.manage(Native(api.register_android_plugin("io.ytplayer.music", "NativePlugin")?));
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
