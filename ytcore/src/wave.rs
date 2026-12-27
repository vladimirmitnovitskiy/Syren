//! «Моя волна» без интерфейса: тот же `ui/wave.js`, но выполняет его QuickJS.
//! Нужна там, где экрана нет, например в Android Auto.
use crate::{Track, YtClient};
use anyhow::{anyhow, Context as _, Result};
use rquickjs::{CatchResultExt, Context, Runtime};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

const WAVE: &str = include_str!("../../ui/wave.js");

#[derive(Deserialize)]
struct Ask {
    id: String,
    kind: String,
}

/// Один шаг подбора: `Wave.step` над сохранённым состоянием.
fn step(p: &Value, st: &Value) -> Result<Value> {
    let rt = Runtime::new()?;
    let ctx = Context::full(&rt)?;
    let out: String = ctx.with(|ctx| {
        let src = format!("{WAVE}\n;JSON.stringify(Wave.step({p}, {st}))");
        ctx.eval::<String, _>(src).catch(&ctx).map_err(|e| anyhow!("волна: {e}"))
    })?;
    Ok(serde_json::from_str(&out)?)
}

impl YtClient {
    /// Следующая порция волны. `params` — то же, что получает `Wave.build`.
    pub async fn wave(self: &Arc<Self>, params: Value) -> Result<Vec<Track>> {
        let params = Arc::new(params);
        let mut st = json!({});
        loop {
            let p = params.clone();
            st = tokio::task::spawn_blocking(move || step(&p, &st)).await??;
            if let Some(asks) = st["need"].get("radio") {
                let asks: Vec<Ask> = serde_json::from_value(asks.clone())?;
                let jobs: Vec<_> = asks
                    .into_iter()
                    .map(|a| {
                        let yt = self.clone();
                        tokio::spawn(async move { yt.radio_of(&a.id, &a.kind).await })
                    })
                    .collect();
                let mut last = None;
                for job in jobs {
                    let answer = job.await?.map(|t| json!(t)).unwrap_or_else(|e| {
                        last = Some(e);
                        Value::Null
                    });
                    st["answers"].as_array_mut().context("нет ответов")?.push(answer);
                }
                if let (true, Some(e)) = (st["answers"].as_array().unwrap().iter().all(Value::is_null), last) {
                    return Err(e);
                }
            } else if let Some(ids) = st["need"].get("traits") {
                let ids: Vec<String> = serde_json::from_value(ids.clone())?;
                for (id, t) in self.traits(&ids).await {
                    st["traits"][id] = json!(t);
                }
            } else {
                return serde_json::from_value(st["tracks"].take()).context("волна вернула непонятный ответ");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_the_same_script() {
        let t = |i: usize| json!({ "id": format!("t{i}"), "title": format!("Песня {i}"), "artist": format!("Артист {}", i % 9), "duration": 200 });
        let p = json!({ "favs": [t(100)], "lists": [], "stats": {}, "banned": { "tracks": [], "artists": [] }, "start": [], "queue": [], "mode": "mix", "mood": "sad" });
        let mut st = step(&p, &json!({})).unwrap();
        assert_eq!(st["need"]["traits"], json!(["t100"]));
        st["traits"]["t100"] = json!(["sad", "words"]);
        let mut st = step(&p, &st).unwrap();
        assert_eq!((st["need"]["radio"][0]["id"].as_str(), st["need"]["radio"][0]["kind"].as_str()), (Some("t100"), Some("sad")));
        st["answers"] = json!([(0..30).map(t).collect::<Vec<_>>()]);
        let mut st = step(&p, &st).unwrap();
        for id in st["need"]["traits"].as_array().unwrap().clone() {
            st["traits"][id.as_str().unwrap()] = json!(["sad", "words"]);
        }
        let st = step(&p, &st).unwrap();
        let tracks: Vec<Track> = serde_json::from_value(st["tracks"].clone()).unwrap();
        assert_eq!(tracks.len(), 3, "первая порция короткая");
    }
}
