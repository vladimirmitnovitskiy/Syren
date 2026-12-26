//! Музыка без открытого плеера: Android Auto, кнопки на руле, голосовой помощник.
//! Kotlin обращается сюда одной функцией `Core.call`, запрос и ответ — JSON.
use crate::core::{self, Core};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use ytcore::Track;

/// Готовые волны: ключ и что они меняют. Названия те же, что в `ui/app.js`.
const WAVES: [(&str, &str, &str); 13] = [
    ("mix", "Моя волна", "{}"),
    ("known", "Переслушать любимое", r#"{"mode":"known"}"#),
    ("new", "Незнакомое", r#"{"mode":"new"}"#),
    ("popular", "Популярное", r#"{"mode":"popular"}"#),
    ("road", "В дороге", r#"{"activity":"road"}"#),
    ("energy", "Бодрое", r#"{"mood":"energy"}"#),
    ("happy", "Весёлое", r#"{"mood":"happy"}"#),
    ("calm", "Спокойное", r#"{"mood":"calm"}"#),
    ("sad", "Грустное", r#"{"mood":"sad"}"#),
    ("romance", "Романтика", r#"{"mood":"romance"}"#),
    ("party", "Вечеринка", r#"{"activity":"party"}"#),
    ("workout", "Тренировка", r#"{"activity":"workout"}"#),
    ("focus", "Для работы", r#"{"activity":"focus"}"#),
];

fn tracks(v: &Value) -> Vec<Track> {
    v.as_array().into_iter().flatten().filter_map(|t| serde_json::from_value(t.clone()).ok()).collect()
}

fn with_urls(core: &Core, list: Vec<Track>) -> Value {
    let items = list.into_iter().map(|t| {
        json!({ "id": t.id, "title": t.title, "artist": t.artist, "thumb": t.thumb, "duration": t.duration, "url": format!("{}{}", core.server.base, t.id) })
    });
    Value::Array(items.collect())
}

/// Параметры волны из сохранённой медиатеки.
fn wave_params(library: &Value, key: &str, queue: &Value) -> Result<Value> {
    let (_, _, patch) = WAVES.iter().find(|(k, ..)| *k == key).context("нет такой волны")?;
    let patch: Value = serde_json::from_str(patch)?;
    let or = |v: &Value, d: Value| if v.is_null() { d } else { v.clone() };
    let pick = |k: &str, d: &str| patch[k].as_str().unwrap_or(d).to_owned();
    Ok(json!({
        "favs": or(&library["favs"], json!([])), "lists": or(&library["lists"], json!([])),
        "stats": or(&library["stats"], json!({})), "start": or(&library["wave"]["start"], json!([])),
        "banned": or(&library["banned"], json!({ "tracks": [], "artists": [] })),
        "mode": pick("mode", "mix"), "mood": pick("mood", ""), "activity": pick("activity", ""),
        "lang": library["wave"]["lang"].as_str().unwrap_or(""), "queue": or(queue, json!([])),
    }))
}

fn answer(core: &Core, q: &Value) -> Result<Value> {
    let wait = tauri::async_runtime::block_on::<std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Track>>> + Send>>>;
    let arg = |k: &str| q[k].as_str().unwrap_or_default().to_owned();
    let library = core.store.library();
    Ok(match arg("op").as_str() {
        "waves" => json!(WAVES.iter().map(|(k, name, _)| json!({ "id": k, "title": name })).collect::<Vec<_>>()),
        "lists" => {
            let all = library["lists"].as_array().cloned().unwrap_or_default();
            json!(all.iter().map(|l| json!({ "id": l["id"], "title": l["name"], "count": l["tracks"].as_array().map_or(0, Vec::len), "thumb": l["tracks"][0]["thumb"] })).collect::<Vec<_>>())
        }
        "tracks" => {
            let id = arg("list");
            let list = match id.as_str() {
                "favs" => tracks(&library["favs"]),
                "saved" => core.yt.downloaded(),
                _ => {
                    let found = library["lists"].as_array().into_iter().flatten().find(|l| l["id"] == id.as_str());
                    tracks(&found.context("плейлист не найден")?["tracks"])
                }
            };
            with_urls(core, list)
        }
        "wave" => {
            let params = wave_params(&library, &arg("key"), &q["queue"])?;
            let yt = core.yt.clone();
            with_urls(core, wait(Box::pin(async move { yt.wave(params).await }))?)
        }
        "search" => {
            let (yt, query) = (core.yt.clone(), arg("query"));
            with_urls(core, wait(Box::pin(async move { yt.search(&query, false).await }))?)
        }
        // Продолжить с того места, где остановились: кнопка «играть» на руле или наушниках.
        "resume" => json!({ "items": with_urls(core, tracks(&library["queue"])), "index": library["index"].as_i64().unwrap_or(0).max(0) }),
        "heard" => {
            core.store.add_heard(&q["track"], &arg("kind"), q["at"].as_i64().unwrap_or(0))?;
            Value::Null
        }
        op => bail!("неизвестный запрос {op}"),
    })
}

pub fn call(request: &str) -> Value {
    let run = || -> Result<Value> {
        let q: Value = serde_json::from_str(request)?;
        let dir = |k: &str| q[k].as_str().map(PathBuf::from).context("не указана папка");
        let data = dir("data")?;
        let core = core::start(data.clone(), dir("cache")?, data.join("downloads"))?;
        answer(core, &q)
    };
    match run() {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    }
}

/// `io.syren.music.Core.call(String): String`
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_io_syren_music_Core_call<'a>(mut env: jni::JNIEnv<'a>, _: jni::objects::JClass<'a>, request: jni::objects::JString<'a>) -> jni::sys::jstring {
    let text: String = env.get_string(&request).map(Into::into).unwrap_or_default();
    // Паника не должна уходить в Java.
    let out = std::panic::catch_unwind(|| call(&text)).unwrap_or_else(|_| json!({ "error": "внутренняя ошибка" }));
    env.new_string(out.to_string()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_without_window() {
        let d = std::env::temp_dir().join(format!("syren-auto-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let t = |i: &str| json!({ "id": format!("aaaaaaaaaa{i}"), "title": format!("T{i}"), "artist": "A" });
        let lib = json!({ "favs": [t("1"), t("2")], "lists": [{ "id": "7", "name": "В дорогу", "tracks": [t("3")] }], "queue": [t("4"), t("5")], "index": 1 });
        std::fs::write(d.join("library.json"), lib.to_string()).unwrap();
        let ask = |mut q: Value| {
            q["data"] = json!(d);
            q["cache"] = json!(d.join("cache"));
            call(&q.to_string())
        };
        assert_eq!(ask(json!({ "op": "waves" }))["ok"][0]["title"], "Моя волна");
        assert_eq!(ask(json!({ "op": "lists" }))["ok"][0]["count"], 1);
        let favs = ask(json!({ "op": "tracks", "list": "favs" }));
        assert!(favs["ok"][1]["url"].as_str().unwrap().starts_with("http://127.0.0.1:"));
        assert_eq!(ask(json!({ "op": "tracks", "list": "7" }))["ok"][0]["title"], "T3");
        assert!(ask(json!({ "op": "tracks", "list": "нет" }))["error"].is_string());
        assert_eq!(ask(json!({ "op": "resume" }))["ok"]["index"], 1);
        ask(json!({ "op": "heard", "track": t("1"), "kind": "finish", "at": 5 }));
        let core = core::start(d.clone(), d.join("cache"), d.clone()).unwrap();
        let heard = core.store.take_heard();
        assert_eq!((heard.len(), heard[0]["kind"].as_str()), (1, Some("finish")));
        assert!(core.store.take_heard().is_empty());
        // Каждая волна принимается тем же сценарием, что и в окне.
        for (key, ..) in WAVES {
            assert!(wave_params(&core.store.library(), key, &Value::Null).is_ok());
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
