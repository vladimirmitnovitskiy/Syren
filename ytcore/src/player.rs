//! Получение ссылки на аудиодорожку.
use crate::{now, sid_authorization, solver, valid_video_id, AudioStream, YtClient};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};
use url::Url;

const ORIGIN: &str = "https://www.youtube.com";
const TV_UA: &str = "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version";
const TV_VERSION: &str = "5.20260707";
const VISION_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
/// Варианты JS-плеера с восьмизначной меткой, которую ждёт ТВ-клиент.
const VARIANTS: [&str; 2] = [
    "player_ias_tcl.vflset/en_US/base.js",
    "tv-player-ias-tcl.vflset/tv-player-ias-tcl.js",
];
const SESSION_TTL: u64 = 3 * 3600;

/// Данные вошедшего пользователя и версия JS-плеера.
pub struct Session {
    created: u64,
    visitor: Option<String>,
    session_index: String,
    delegated: Option<String>,
    user: Option<String>,
    player: Player,
}

pub struct Player {
    pub sts: u64,
    code: String,
}

fn capture(re: &str, text: &str) -> Option<String> {
    Regex::new(re).unwrap().captures(text).map(|c| c[1].to_owned()).filter(|s| !s.is_empty())
}

impl YtClient {
    /// Ссылка на аудио. `fresh` заставляет забыть сохранённую (например, после 403).
    pub async fn audio(&self, id: &str, fresh: bool) -> Result<AudioStream> {
        if !valid_video_id(id) {
            bail!("неверный идентификатор трека");
        }
        // Плеер, громкость и предзагрузка спрашивают об одном треке разом: ищем ссылку один раз.
        let lock = {
            let mut pending = self.pending.lock().unwrap();
            pending.retain(|_, l| Arc::strong_count(l) > 1);
            pending.entry(id.to_owned()).or_default().clone()
        };
        let _guard = lock.lock().await;
        if !fresh {
            if let Some(s) = self.streams.lock().await.get(id) {
                if s.expires > now() + 60 {
                    return Ok(s.clone());
                }
            }
        }
        let mut stream = None;
        if let Some(better) = self.uncensored_id(id).await {
            stream = self.find_audio(&better).await.ok();
        }
        let stream = match stream {
            Some(s) => s,
            None => self.find_audio(id).await?,
        };
        let mut streams = self.streams.lock().await;
        streams.retain(|_, s| s.expires > now());
        streams.insert(id.to_owned(), stream.clone());
        Ok(stream)
    }

    /// Забывает найденные ссылки (например, после смены настроек).
    pub async fn forget_streams(&self) {
        self.streams.lock().await.clear();
    }

    async fn find_audio(&self, id: &str) -> Result<AudioStream> {
        let found = match self.cookies() {
            Some(c) => self.audio_signed_in(id, &c).await?,
            None => self.audio_anonymous(id).await?,
        };
        Ok(AudioStream { source: id.to_owned(), ..found })
    }

    async fn audio_anonymous(&self, id: &str) -> Result<AudioStream> {
        let body = json!({
            "context": { "client": {
                "clientName": "VISIONOS", "clientVersion": "1.02", "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1", "osName": "visionOS", "osVersion": "26.5.23O471",
                "userAgent": VISION_UA, "hl": "ru", "timeZone": "UTC", "utcOffsetMinutes": 0,
            }},
            "videoId": id, "contentCheckOk": true, "racyCheckOk": true,
            "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" }},
        });
        let req = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/player?prettyPrint=false"))
            .header("User-Agent", VISION_UA)
            .header("Origin", ORIGIN)
            .header("X-YouTube-Client-Name", "101")
            .header("X-YouTube-Client-Version", "1.02")
            .json(&body);
        let resp = self.post_json(req).await?;
        check_playable(&resp, false)?;
        let f = pick_audio(&resp)?;
        let url = f["url"].as_str().context("YouTube не прислал ссылку на аудио")?;
        make_stream(Url::parse(url)?, &f, VISION_UA, loudness(&resp, &f))
    }

    async fn audio_signed_in(&self, id: &str, cookies: &str) -> Result<AudioStream> {
        let s = self.session(cookies).await?;
        let mut client = json!({
            "clientName": "TVHTML5", "clientVersion": TV_VERSION, "userAgent": TV_UA,
            "hl": "ru", "timeZone": "UTC", "utcOffsetMinutes": 0,
        });
        if let Some(v) = &s.visitor {
            client["visitorData"] = json!(v);
        }
        let body = json!({
            "context": { "client": client },
            "videoId": id, "contentCheckOk": true, "racyCheckOk": true,
            "playbackContext": { "contentPlaybackContext": {
                "html5Preference": "HTML5_PREF_WANTS", "signatureTimestamp": s.player.sts,
            }},
        });
        let mut req = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/player?prettyPrint=false"))
            .header("User-Agent", TV_UA)
            .header("Origin", ORIGIN)
            .header("X-Origin", ORIGIN)
            .header("Cookie", cookies)
            .header("X-YouTube-Client-Name", "7")
            .header("X-YouTube-Client-Version", TV_VERSION)
            .header("X-Youtube-Bootstrap-Logged-In", "true")
            .header("X-Goog-AuthUser", &s.session_index)
            .json(&body);
        if let Some(a) = sid_authorization(cookies, ORIGIN, s.user.as_deref()) {
            req = req.header("Authorization", a);
        }
        if let Some(d) = &s.delegated {
            req = req.header("X-Goog-PageId", d);
        }
        if let Some(v) = &s.visitor {
            req = req.header("X-Goog-Visitor-Id", v);
        }
        let resp = self.post_json(req).await?;
        check_playable(&resp, true)?;
        let f = pick_audio(&resp)?;
        let url = self.decipher(&f, &s).await?;
        make_stream(url, &f, TV_UA, loudness(&resp, &f))
    }

    async fn decipher(&self, f: &Value, s: &Arc<Session>) -> Result<Url> {
        let (mut url, sig) = match f["url"].as_str() {
            Some(u) => (Url::parse(u)?, None),
            None => {
                let sc = f["signatureCipher"].as_str().context("YouTube не прислал ссылку на аудио")?;
                let q: HashMap<String, String> =
                    url::form_urlencoded::parse(sc.as_bytes()).into_owned().collect();
                let url = Url::parse(q.get("url").context("нет url в signatureCipher")?)?;
                let sig = q.get("s").context("нет подписи")?.clone();
                (url, Some((q.get("sp").cloned().unwrap_or("signature".into()), sig)))
            }
        };
        let n = url.query_pairs().find(|(k, _)| k == "n").map(|(_, v)| v.into_owned());
        if n.is_none() && sig.is_none() {
            return Ok(url);
        }
        let (ns, lens): (Vec<_>, Vec<_>) =
            (n.iter().cloned().collect(), sig.iter().map(|(_, s)| s.chars().count()).collect());
        let session = s.clone();
        let solved =
            blocking(move || solver::solve(&session.player.code, true, &ns, &lens)).await?;
        if let Some((name, value)) = sig {
            let spec = solved.sig.get(&value.chars().count()).context("подпись не расшифрована")?;
            url.query_pairs_mut().append_pair(&name, &solver::apply_sig(&value, spec));
        }
        if let Some(n) = n {
            let new = solved.n.get(&n).context("параметр n не расшифрован")?.clone();
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .map(|(k, v)| (k.to_string(), if k == "n" { new.clone() } else { v.into_owned() }))
                .collect();
            url.query_pairs_mut().clear().extend_pairs(pairs);
        }
        Ok(url)
    }

    async fn session(&self, cookies: &str) -> Result<Arc<Session>> {
        let mut slot = self.session.lock().await;
        if let Some(s) = slot.as_ref().filter(|s| s.created + SESSION_TTL > now()) {
            return Ok(s.clone());
        }
        let html = self
            .http
            .get(format!("{ORIGIN}/tv"))
            .header("User-Agent", TV_UA)
            .header("Cookie", cookies)
            .send()
            .await
            .context("нет связи с YouTube")?
            .text()
            .await?;
        // "delegated||user" у дополнительного канала, "user||" у основного.
        let sync = capture(r#""DATASYNC_ID"\s*:\s*"([^"]*)""#, &html).unwrap_or_default();
        let (delegated, user) = match sync.split_once("||") {
            Some((a, "")) => (None, Some(a.to_owned())),
            Some((a, b)) => (Some(a.to_owned()), Some(b.to_owned())),
            None => (None, Some(sync.clone())),
        };
        let session = Arc::new(Session {
            created: now(),
            visitor: capture(r#""(?:VISITOR_DATA|visitorData)"\s*:\s*"([^"]*)""#, &html)
                .map(|v| v.replace("\\u003d", "=")),
            session_index: capture(r#""SESSION_INDEX"\s*:\s*"?(\d+)"#, &html).unwrap_or("0".into()),
            delegated,
            user: user.filter(|u| !u.is_empty()),
            player: self.player(&html).await?,
        });
        *slot = Some(session.clone());
        Ok(session)
    }

    /// Скачивает JS-плеер и готовит его для решателя; результат хранится на диске.
    async fn player(&self, html: &str) -> Result<Player> {
        const ID: &str = r"/s\\?/player\\?/([a-zA-Z0-9_-]{8,})\\?/";
        let id = match capture(ID, html) {
            Some(id) => id,
            None => {
                let api = self.http.get(format!("{ORIGIN}/iframe_api")).send().await?.text().await?;
                capture(ID, &api).context("не найдена версия плеера YouTube")?
            }
        };
        let path = self.cache_dir.join(format!("player-{id}.js"));
        if let Ok(text) = tokio::fs::read_to_string(&path).await {
            if let Some((sts, code)) = text.split_once('\n') {
                if let Ok(sts) = sts.parse() {
                    return Ok(Player { sts, code: code.to_owned() });
                }
            }
        }
        let mut last = anyhow!("не удалось разобрать плеер YouTube");
        for variant in VARIANTS {
            match self.prepare_player(&id, variant).await {
                Ok(p) => {
                    self.drop_old_players();
                    // Кэш необязателен: без него просто дольше запуск.
                    let _ = tokio::fs::write(&path, format!("{}\n{}", p.sts, p.code)).await;
                    return Ok(p);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    async fn prepare_player(&self, id: &str, variant: &str) -> Result<Player> {
        let code = self
            .http
            .get(format!("{ORIGIN}/s/player/{id}/{variant}"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        let sts = capture(r"(?:signatureTimestamp|sts)\s*:\s*([0-9]{5,8})", &code)
            .context("в плеере нет метки времени")?
            .parse()?;
        let solved =
            blocking(move || solver::solve(&code, false, &["ZdZIqFPQK-Ty8wId".into()], &[])).await?;
        Ok(Player { sts, code: solved.preprocessed.context("решатель не вернул плеер")? })
    }

    fn drop_old_players(&self) {
        for e in std::fs::read_dir(&self.cache_dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("player-") && name.ends_with(".js") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Проверка разбора плеера без входа в аккаунт (для примеров и диагностики).
    #[doc(hidden)]
    pub async fn selftest_solver(&self) -> Result<String> {
        let p = self.player("").await?;
        let n = "ZdZIqFPQK-Ty8wId".to_string();
        let (sts, key) = (p.sts, n.clone());
        let s = blocking(move || solver::solve(&p.code, true, &[n], &[105])).await?;
        Ok(format!("sts={sts} n={:?} sig_len={:?}", s.n.get(&key), s.sig.get(&105).map(Vec::len)))
    }
}

/// Решатель глубоко рекурсивен, поэтому нужен поток с большим стеком.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new().stack_size(32 * 1024 * 1024).spawn(move || {
        let _ = tx.send(f());
    })?;
    rx.await.context("решатель аварийно завершился")?
}

fn check_playable(resp: &Value, signed_in: bool) -> Result<()> {
    let st = &resp["playabilityStatus"];
    match st["status"].as_str() {
        Some("OK") => Ok(()),
        Some("LOGIN_REQUIRED") if !signed_in => bail!("YouTube требует войти в аккаунт"),
        _ => bail!("{}", st["reason"].as_str().unwrap_or("трек недоступен")),
    }
}

fn pick_audio(resp: &Value) -> Result<Value> {
    let formats = resp["streamingData"]["adaptiveFormats"].as_array().cloned().unwrap_or_default();
    // AAC в m4a играют все системные webview и Android; opus — запасной вариант.
    let score = |f: &Value| {
        let mime = f["mimeType"].as_str().unwrap_or("");
        let original = f["audioTrack"].is_null() || f["audioTrack"]["audioIsDefault"] == true;
        (original, f["isDrc"] != true, mime.starts_with("audio/mp4"), f["bitrate"].as_u64().unwrap_or(0))
    };
    formats
        .into_iter()
        .filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/")))
        .filter(|f| f["url"].is_string() || f["signatureCipher"].is_string())
        .max_by_key(score)
        .context("YouTube не отдал аудиодорожку для этого трека")
}

/// Громкость относительно уровня, к которому YouTube приводит все видео.
fn loudness(resp: &Value, f: &Value) -> Option<f32> {
    let audio = &resp["playerConfig"]["audioConfig"];
    let db = [&f["loudnessDb"], &audio["loudnessDb"]].into_iter().find_map(Value::as_f64)?;
    (db.is_finite() && db.abs() < 60.0).then_some(db as f32)
}

fn make_stream(url: Url, f: &Value, user_agent: &'static str, loudness: Option<f32>) -> Result<AudioStream> {
    let host_ok = url.scheme() == "https"
        && url.host_str().is_some_and(|h| h.ends_with(".googlevideo.com"));
    if !host_ok {
        bail!("неожиданный адрес аудиопотока");
    }
    let expires = url
        .query_pairs()
        .find(|(k, _)| k == "expire")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(now() + 3600);
    Ok(AudioStream {
        mime: f["mimeType"].as_str().unwrap_or("audio/mp4").split(';').next().unwrap().to_owned(),
        size: f["contentLength"].as_str().and_then(|s| s.parse().ok()).context("неизвестен размер дорожки")?,
        url: url.into(),
        user_agent,
        expires,
        loudness,
        source: String::new(),
    })
}

impl YtClient {
    /// Громкость трека в дБ относительно обычной; `None`, если YouTube её не сообщил.
    pub async fn loudness(&self, id: &str) -> Result<Option<f32>> {
        match self.downloaded_loudness(id) {
            Some(known) => Ok(known),
            None => match self.cached(id) {
                Some(e) => Ok(e.loudness()),
                None => Ok(self.audio(id, false).await?.loudness),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudness_sources() {
        let resp = json!({ "playerConfig": { "audioConfig": { "loudnessDb": 5.5 } } });
        assert_eq!(loudness(&resp, &json!({ "loudnessDb": -3.0 })), Some(-3.0));
        assert_eq!(loudness(&resp, &json!({})), Some(5.5));
        assert_eq!(loudness(&json!({}), &json!({ "loudnessDb": 900 })), None);
    }
}
