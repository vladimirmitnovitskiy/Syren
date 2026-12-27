//! Какая песня на самом деле: настроение и есть ли в ней слова.
//! Настроения YouTube сам предлагает на панели радио песни, а вкладка с текстом говорит о словах.
use crate::{music::collect, now, valid_video_id, YtClient};
use anyhow::Result;
use serde_json::{json, Value};
use std::{collections::HashMap, future::Future, sync::atomic::Ordering};

/// Сколько песен узнаём одновременно: на большее YouTube отвечает отказом.
const AT_ONCE: usize = 6;
const KEEP: usize = 8000;

pub(crate) type Known = HashMap<String, Vec<String>>;

/// Настроения и занятия, на которые бывает радио: слово и приставка его плейлиста.
pub(crate) const MOODS: [(&str, &str); 9] = [
    ("calm", "RDATmXv"),
    ("energy", "RDATmYv"),
    ("workout", "RDATmZv"),
    ("focus", "RDATmav"),
    ("happy", "RDATmbv"),
    ("sad", "RDATmcv"),
    ("romance", "RDATmdv"),
    ("party", "RDATmev"),
    ("sleep", "RDATmfv"),
];
pub(crate) const INSTRUMENTAL: &str = "RDATnXv";

/// Признаки из ответа: настроения, `instrumental`, а также `words` или `wordless`.
fn read(id: &str, resp: &Value) -> Option<Vec<String>> {
    let (mut chips, mut tabs) = (vec![], vec![]);
    collect(resp, "chipCloudChipRenderer", &mut chips);
    collect(resp, "tabRenderer", &mut tabs);
    if chips.is_empty() && tabs.is_empty() {
        return None;
    }
    let mut lists = vec![];
    chips.iter().for_each(|c| collect(c, "playlistId", &mut lists));
    let has = |prefix: &str| lists.iter().any(|l| l.as_str().and_then(|l| l.strip_prefix(prefix)) == Some(id));
    let mut out: Vec<String> = MOODS.iter().filter(|(_, p)| has(p)).map(|(k, _)| k.to_string()).collect();
    if has(INSTRUMENTAL) {
        out.push("instrumental".into());
    }
    if !tabs.is_empty() {
        let words = tabs.iter().any(|t| {
            let mut ids = vec![];
            collect(t, "browseId", &mut ids);
            t["unselectable"] != true && ids.iter().any(|i| i.as_str().is_some_and(|i| i.starts_with("MPLY")))
        });
        out.push(if words { "words" } else { "wordless" }.into());
    }
    Some(out)
}

impl YtClient {
    async fn traits_of(&self, id: &str) -> Result<Option<Vec<String>>> {
        let resp = self.music("next", json!({ "videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true })).await?;
        Ok(read(id, &resp))
    }

    /// Признаки песен. О ком узнать не удалось, того в ответе нет.
    pub async fn traits(&self, ids: &[String]) -> Known {
        let mut out = Known::new();
        let mut ask = vec![];
        {
            let known = self.traits.lock().unwrap();
            for id in ids.iter().filter(|id| valid_video_id(id)) {
                match known.get(id) {
                    Some(t) => _ = out.insert(id.clone(), t.clone()),
                    None if !ask.contains(id) => ask.push(id.clone()),
                    None => {}
                }
            }
        }
        if ask.is_empty() {
            return out;
        }
        let queue = std::sync::Mutex::new(ask.into_iter());
        let found = std::sync::Mutex::new(vec![]);
        let worker = || async {
            // Если YouTube просил подождать, не настаиваем.
            while self.quiet_until.load(Ordering::Relaxed) <= now() {
                let Some(id) = queue.lock().unwrap().next() else { break };
                match self.traits_of(&id).await {
                    Ok(Some(t)) => found.lock().unwrap().push((id, t)),
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        };
        // По AT_ONCE запросов разом.
        let mut all: Vec<_> = (0..AT_ONCE).map(|_| Box::pin(worker())).collect();
        std::future::poll_fn(|cx| {
            all.retain_mut(|w| w.as_mut().poll(cx).is_pending());
            if all.is_empty() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
        })
        .await;
        drop(all);
        let found = found.into_inner().unwrap();
        if !found.is_empty() {
            let mut known = self.traits.lock().unwrap();
            if known.len() > KEEP {
                known.clear();
            }
            known.extend(found.iter().cloned());
            let _ = std::fs::write(self.cache_dir.join("traits.json"), json!(*known).to_string());
        }
        out.extend(found);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mood_and_words() {
        let chip = |p: &str| json!({ "chipCloudChipRenderer": { "navigationEndpoint": { "queueUpdateCommand": { "fetchContentsCommand": { "watchEndpoint": { "playlistId": p } } } } } });
        let tab = |off: bool| json!({ "tabRenderer": { "unselectable": off, "endpoint": { "browseEndpoint": { "browseId": "MPLYt_x" } } } });
        let r = |chips: &[&str], off| read("abc", &json!([chips.iter().map(|c| chip(c)).collect::<Vec<_>>(), tab(off)])).unwrap();
        assert_eq!(r(&["RDAMVMabc", "RDATmcvabc", "RDATd0Xvabc"], false), ["sad", "words"]);
        assert_eq!(r(&["RDATnXvabc", "RDATmavabc", "RDATmbvdef"], true), ["focus", "instrumental", "wordless"]);
        assert_eq!(read("abc", &json!({})), None);
    }

    /// Разовый отказ YouTube не мешает, а после нескольких подряд плеер отступает.
    #[tokio::test]
    async fn retries_refusals() {
        use std::sync::atomic::AtomicUsize;
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h2 = hits.clone();
        let app = axum::Router::new()
            .route("/once", axum::routing::get(move || async move {
                let code = if h2.fetch_add(1, Ordering::Relaxed) == 0 { 403 } else { 200 };
                (axum::http::StatusCode::from_u16(code).unwrap(), "{\"a\":1}")
            }))
            .route("/never", axum::routing::get(|| async { axum::http::StatusCode::FORBIDDEN }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let d = std::env::temp_dir().join(format!("ytcore-refuse-{}", std::process::id()));
        let yt = YtClient::new(d.join("cache"), d.join("music"), d.join("i.json")).unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(yt.post_json(http.get(format!("{base}/once"))).await.unwrap()["a"], 1);
        assert_eq!((hits.load(Ordering::Relaxed), yt.quiet_until.load(Ordering::Relaxed)), (2, 0));
        assert!(yt.post_json(http.get(format!("{base}/never"))).await.is_err());
        assert!(yt.quiet_until.load(Ordering::Relaxed) > now());
        std::fs::remove_dir_all(d).unwrap();
    }
}
