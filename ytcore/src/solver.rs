//! Решение задач `n` и `sig` из JS-плеера YouTube.
//! Скрипты в `js/` взяты из https://github.com/yt-dlp/ejs (Unlicense, внутри meriyah ISC и astring MIT).
use anyhow::{anyhow, bail, Context as _, Result};
use rquickjs::{CatchResultExt, Context, Runtime};
use serde_json::{json, Value};
use std::collections::HashMap;

const LIB: &str = include_str!("../js/yt.solver.lib.min.js");
const CORE: &str = include_str!("../js/yt.solver.core.min.js");
const GLUE: &str = r#"
function require(name) {
  const result = (lib?.lib ?? lib)[name];
  if (!result) throw new Error("Missing library: " + name);
  return result;
}
if (typeof structuredClone !== "function") {
  globalThis.structuredClone = (x) => JSON.parse(JSON.stringify(x));
}
"#;

pub struct Solved {
    pub n: HashMap<String, String>,
    /// Длина подписи -> порядок символов в расшифрованной.
    pub sig: HashMap<usize, Vec<usize>>,
    pub preprocessed: Option<String>,
}

/// Блокирующая функция: вызывать через `spawn_blocking`.
pub fn solve(player: &str, preprocessed: bool, n: &[String], sig_lens: &[usize]) -> Result<Solved> {
    let probe = |len: usize| (0..len as u32).filter_map(char::from_u32).collect::<String>();
    let requests = json!([
        { "type": "n", "challenges": n },
        { "type": "sig", "challenges": sig_lens.iter().map(|l| probe(*l)).collect::<Vec<_>>() },
    ]);
    let input = if preprocessed {
        json!({ "type": "preprocessed", "preprocessed_player": player, "requests": requests })
    } else {
        json!({ "type": "player", "player": player, "requests": requests, "output_preprocessed": true })
    };

    let rt = Runtime::new()?;
    rt.set_max_stack_size(16 * 1024 * 1024);
    rt.set_memory_limit(1024 * 1024 * 1024);
    let ctx = Context::full(&rt)?;
    let out: String = ctx.with(|ctx| {
        let run = |src: String| {
            let mut opts = rquickjs::context::EvalOptions::default();
            opts.strict = false;
            ctx.eval_with_options::<rquickjs::Value, _>(src, opts)
                .catch(&ctx)
                .map_err(|e| anyhow!("ошибка JS: {e}"))
        };
        run(LIB.into())?;
        run(GLUE.into())?;
        run(CORE.into())?;
        let v = run(format!("JSON.stringify(jsc.default({input}))"))?;
        v.as_string().context("решатель не вернул строку")?.to_string().map_err(anyhow::Error::from)
    })?;

    let out: Value = serde_json::from_str(&out)?;
    if out["type"] == "error" {
        bail!("решатель: {}", out["error"]);
    }
    let data = |i: usize| -> Result<serde_json::Map<String, Value>> {
        let r = &out["responses"][i];
        if r["type"] == "error" {
            bail!("решатель: {}", r["error"]);
        }
        Ok(r["data"].as_object().cloned().unwrap_or_default())
    };
    Ok(Solved {
        n: data(0)?
            .into_iter()
            .filter_map(|(k, v)| Some((k, v.as_str()?.to_owned())))
            .collect(),
        sig: data(1)?
            .into_iter()
            .filter_map(|(k, v)| {
                Some((k.chars().count(), v.as_str()?.chars().map(|c| c as usize).collect()))
            })
            .collect(),
        preprocessed: out["preprocessed_player"].as_str().map(str::to_owned),
    })
}

pub fn apply_sig(s: &str, spec: &[usize]) -> String {
    let chars: Vec<char> = s.chars().collect();
    spec.iter().filter_map(|i| chars.get(*i)).collect()
}
