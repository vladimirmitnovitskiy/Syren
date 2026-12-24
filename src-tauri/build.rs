//! Берёт регистрацию приложения в Google из `google-client.json`, если файл есть.
//! Без него плеер собирается как обычно, но без синхронизации.
fn main() {
    let path = "../google-client.json";
    println!("cargo:rerun-if-changed={path}");
    if let Ok(text) = std::fs::read_to_string(path) {
        let v: serde_json::Value = serde_json::from_str(&text).expect("google-client.json повреждён");
        let get = |k: &str| v["installed"][k].as_str().expect("нужен клиент типа Desktop app").to_owned();
        println!("cargo:rustc-env=GOOGLE_CLIENT_ID={}", get("client_id"));
        println!("cargo:rustc-env=GOOGLE_CLIENT_SECRET={}", get("client_secret"));
    }
    tauri_build::build()
}
