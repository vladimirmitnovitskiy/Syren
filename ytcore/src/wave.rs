//! «Моя волна» без интерфейса: тот же `ui/wave.js`, но выполняет его QuickJS.
//! Нужна там, где экрана нет, например в Android Auto.
use crate::{Track, YtClient};
use anyhow::{anyhow, Context as _, Result};
use rquickjs::{CatchResultExt, Context, Runtime};
use serde::Deserialize;
use serde_json::{json, Value};

const WAVE: &str = include_str!("../../ui/wave.js");

#[derive(Deserialize)]
struct Ask {
    id: String,
    kind: String,
}

/// Выполняет выражение, которому доступны `Wave` и `input`.
fn run(expr: &str, input: &Value) -> Result<Value> {
    let rt = Runtime::new()?;
    let ctx = Context::full(&rt)?;
    let out: String = ctx.with(|ctx| {
        let src = format!("{WAVE}\n;(() => {{ const input = {input}; return JSON.stringify({expr}); }})()");
        ctx.eval::<String, _>(src).catch(&ctx).map_err(|e| anyhow!("волна: {e}"))
    })?;
    Ok(serde_json::from_str(&out)?)
}

impl YtClient {
    /// Следующая порция волны. `params` — то же, что получает `Wave.build`.
    pub async fn wave(&self, params: Value) -> Result<Vec<Track>> {
        let input = json!({ "p": params });
        let plan = tokio::task::spawn_blocking(move || run("Wave.plan(input.p)", &input).map(|plan| (plan, input))).await?;
        let (plan, input) = plan?;
        let asks: Vec<Ask> = serde_json::from_value(plan["asks"].clone())?;
        let mut answers = vec![];
        let mut last = None;
        for a in &asks {
            match self.radio_of(&a.id, &a.kind).await {
                Ok(tracks) => answers.push(json!(tracks)),
                Err(e) => {
                    last = Some(e);
                    answers.push(Value::Null);
                }
            }
        }
        if let (true, Some(e)) = (answers.iter().all(Value::is_null), last) {
            return Err(e);
        }
        let input = json!({ "p": input["p"], "plan": plan, "answers": answers });
        let mixed = tokio::task::spawn_blocking(move || run("Wave.mix(input.p, input.plan, input.answers)", &input)).await??;
        serde_json::from_value(mixed).context("волна вернула непонятный ответ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_the_same_script() {
        let t = |i: usize| json!({ "id": format!("t{i}"), "title": format!("Песня {i}"), "artist": format!("Артист {}", i % 9), "duration": 200 });
        let p = json!({ "favs": [t(100)], "lists": [], "stats": {}, "banned": { "tracks": [], "artists": [] }, "start": [], "queue": [], "mode": "mix", "mood": "sad" });
        let plan = run("Wave.plan(input.p)", &json!({ "p": p })).unwrap();
        assert_eq!((plan["asks"][0]["id"].as_str(), plan["asks"][0]["kind"].as_str()), (Some("t100"), Some("sad")));
        let answers: Vec<Value> = plan["asks"].as_array().unwrap().iter().map(|_| (0..30).map(t).collect()).collect();
        let mixed = run("Wave.mix(input.p, input.plan, input.answers)", &json!({ "p": p, "plan": plan, "answers": answers })).unwrap();
        let tracks: Vec<Track> = serde_json::from_value(mixed).unwrap();
        assert_eq!(tracks.len(), 10);
    }
}
