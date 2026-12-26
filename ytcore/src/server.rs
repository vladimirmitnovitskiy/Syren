//! Локальный HTTP-сервер: плеер получает постоянный адрес вида
//! `http://127.0.0.1:PORT/KEY/VIDEO_ID`, а ссылка YouTube находится в момент запроса.
use crate::{AudioStream, YtClient};
use anyhow::Result;
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, Method, Response, StatusCode},
    routing::get,
    Router,
};
use rand::{distr::Alphanumeric, Rng};
use std::sync::Arc;

/// Большие запросы YouTube замедляет, поэтому качаем частями.
const CHUNK: u64 = 2 * 1024 * 1024;
/// Сколько сохранять заранее у следующей песни: этого хватает, чтобы она началась сразу.
const START: u64 = 512 * 1024;

pub struct StreamServer {
    pub base: String,
}

#[derive(Clone)]
struct App {
    yt: Arc<YtClient>,
    key: Arc<str>,
}

impl StreamServer {
    pub async fn start(yt: Arc<YtClient>) -> Result<Self> {
        // Случайный ключ не даёт другим программам и сайтам пользоваться сервером.
        let key: String = rand::rng().sample_iter(Alphanumeric).take(32).map(char::from).collect();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}/{key}/", listener.local_addr()?);
        let app = Router::new().route("/{key}/{id}", get(stream)).route("/{key}/{id}/loudness", get(loudness)).layer(axum::middleware::map_response(allow_origin)).with_state(App { yt, key: key.into() });
        tokio::spawn(async move { axum::serve(listener, app).await });
        Ok(Self { base })
    }
}

fn fail(status: StatusCode, msg: String) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(msg))
        .unwrap()
}

/// Разбирает `bytes=a-b`; `Err` — диапазон вне файла.
fn parse_range(h: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((a, b)) = h.and_then(|h| h.strip_prefix("bytes=")).and_then(|r| r.split_once('-')) else {
        return Ok(None);
    };
    let (start, end) = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => (a, b.min(size.saturating_sub(1))),
        (Ok(a), _) => (a, size.saturating_sub(1)),
        (_, Ok(n)) => (size.saturating_sub(n), size.saturating_sub(1)),
        _ => return Ok(None),
    };
    if start > end || start >= size {
        return Err(());
    }
    Ok(Some((start, end)))
}

/// Громкость трека для системного плеера Android; пустой ответ — неизвестна.
async fn loudness(State(app): State<App>, Path((key, id)): Path<(String, String)>) -> Response<Body> {
    if *key != *app.key {
        return fail(StatusCode::NOT_FOUND, String::new());
    }
    match app.yt.loudness(&id).await {
        Ok(db) => fail(StatusCode::OK, db.map(|d| d.to_string()).unwrap_or_default()),
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

/// Эквалайзер на ПК получает звук только с этим разрешением. Чужие сайты адреса не знают: в нём случайный ключ.
async fn allow_origin(mut r: Response<Body>) -> Response<Body> {
    r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, header::HeaderValue::from_static("*"));
    r
}

/// Отдаёт скачанный файл: интернет для него не нужен.
async fn local(file: &std::path::Path, method: &Method, headers: &HeaderMap) -> std::io::Result<Response<Body>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(file).await?;
    let size = f.metadata().await?.len();
    let range = headers.get(header::RANGE).and_then(|h| h.to_str().ok());
    let Ok(range) = parse_range(range, size) else {
        return Ok(fail(StatusCode::RANGE_NOT_SATISFIABLE, String::new()));
    };
    let (start, end) = range.unwrap_or((0, size.saturating_sub(1)));
    let webm = file.extension().is_some_and(|e| e == "webm");
    let mut resp = Response::builder()
        .header(header::CONTENT_TYPE, if webm { "audio/webm" } else { "audio/mp4" })
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, if size == 0 { 0 } else { end - start + 1 });
    if range.is_some() {
        resp = resp
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
    }
    if *method == Method::HEAD || size == 0 {
        return Ok(resp.body(Body::empty()).unwrap());
    }
    f.seek(std::io::SeekFrom::Start(start)).await?;
    let mut left = end - start + 1;
    let body = async_stream::try_stream! {
        let mut buf = vec![0u8; 64 * 1024];
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = f.read(&mut buf[..want]).await?;
            if n == 0 { break; }
            left -= n as u64;
            yield bytes::Bytes::copy_from_slice(&buf[..n]);
        }
    };
    let body: std::pin::Pin<Box<dyn futures_core::Stream<Item = std::io::Result<bytes::Bytes>> + Send>> = Box::pin(body);
    Ok(resp.body(Body::from_stream(body)).unwrap())
}

async fn stream(
    State(app): State<App>,
    Path((key, id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response<Body> {
    if *key != *app.key {
        return fail(StatusCode::NOT_FOUND, String::new());
    }
    if let Some(file) = app.yt.downloaded_file(&id) {
        return local(&file, &method, &headers).await.unwrap_or_else(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()));
    }
    let failed = |e: anyhow::Error| fail(StatusCode::BAD_GATEWAY, format!("{e:#}"));
    // Адрес на YouTube ищем, только если чего-то нет на диске.
    let mut audio = None;
    let (size, mime, entry) = match app.yt.cached(&id) {
        Some(e) => (e.size(), e.mime(), Some(e)),
        None => match app.yt.audio(&id, false).await {
            Ok(a) => {
                let entry = app.yt.cache.open(&id, &a);
                let out = (a.size, a.mime.clone(), entry);
                audio = Some(a);
                out
            }
            Err(e) => return failed(e),
        },
    };
    let range = headers.get(header::RANGE).and_then(|h| h.to_str().ok());
    let Ok(range) = parse_range(range, size) else {
        return fail(StatusCode::RANGE_NOT_SATISFIABLE, String::new());
    };
    let (start, end) = range.unwrap_or((0, size.saturating_sub(1)));

    let mut resp = Response::builder()
        .header(header::CONTENT_TYPE, &mime)
        // Под тем же адресом может оказаться другая версия трека.
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, end - start + 1);
    if range.is_some() {
        resp = resp
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
    }
    if method == Method::HEAD {
        return resp.body(Body::empty()).unwrap();
    }

    let mut source = Source { yt: app.yt.clone(), id, size, audio, entry, part: None };
    // Первую часть берём до ответа, чтобы ошибка дошла до плеера.
    let mut first = match source.read(start, end).await {
        Ok(b) => Some(b),
        Err(e) => return failed(e),
    };
    let body = async_stream::try_stream! {
        let mut pos = start;
        let mut failures = 0;
        while pos <= end {
            let got = match first.take() {
                Some(b) => Ok(b),
                None => source.read(pos, end).await,
            };
            match got {
                Ok(bytes) => {
                    pos += bytes.len() as u64;
                    failures = 0;
                    yield bytes;
                }
                // Связь оборвалась: продолжаем с того же места.
                Err(e) => {
                    failures += 1;
                    if failures > 5 { Err(std::io::Error::other(format!("{e:#}")))?; }
                    tokio::time::sleep(std::time::Duration::from_secs(failures)).await;
                }
            }
        }
    };
    let body: std::pin::Pin<Box<dyn futures_core::Stream<Item = std::io::Result<bytes::Bytes>> + Send>> =
        Box::pin(body);
    resp.body(Body::from_stream(body)).unwrap()
}

/// Читает трек: что есть — с диска, остальное — с YouTube, попутно сохраняя.
struct Source {
    yt: Arc<YtClient>,
    id: String,
    size: u64,
    audio: Option<AudioStream>,
    entry: Option<Arc<crate::cache::Entry>>,
    part: Option<Part>,
}

/// Незаконченный кусок из сети.
struct Part {
    resp: reqwest::Response,
    writer: Option<crate::cache::Writer>,
    pos: u64,
    stop: u64,
}

impl Source {
    /// Следующие байты с места `pos`, не дальше `end` включительно. Никогда не пусто.
    async fn read(&mut self, pos: u64, end: u64) -> Result<bytes::Bytes> {
        if self.part.as_ref().is_some_and(|p| p.pos != pos) {
            self.part = None;
        }
        if self.part.is_none() {
            if let Some(until) = self.entry.as_ref().and_then(|e| e.until(pos)) {
                match self.from_disk(pos, until.min(end + 1)).await {
                    Ok(b) => return Ok(b),
                    // Файл пропал, например, система очистила кэш: дальше идём из сети.
                    Err(_) => self.entry = None,
                }
            }
            self.part = Some(self.fetch(pos, end).await?);
        }
        let part = self.part.as_mut().unwrap();
        match part.resp.chunk().await {
            Ok(Some(b)) => {
                // Сервер не должен прислать больше, чем просили.
                let b = b.slice(..b.len().min((part.stop + 1 - part.pos) as usize));
                if let Some(w) = &mut part.writer {
                    w.push(&b);
                }
                part.pos += b.len() as u64;
                if part.pos > part.stop {
                    self.part = None;
                }
                anyhow::ensure!(!b.is_empty(), "пустой ответ");
                Ok(b)
            }
            other => {
                self.part = None;
                other?;
                anyhow::bail!("связь оборвалась")
            }
        }
    }

    async fn from_disk(&self, pos: u64, until: u64) -> Result<bytes::Bytes> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let mut f = tokio::fs::File::open(self.entry.as_ref().unwrap().path()).await?;
        f.seek(std::io::SeekFrom::Start(pos)).await?;
        let mut buf = vec![0; (until - pos).min(256 * 1024) as usize];
        f.read_exact(&mut buf).await?;
        Ok(buf.into())
    }

    async fn fetch(&mut self, pos: u64, end: u64) -> Result<Part> {
        let mut fresh = false;
        loop {
            let a = match self.audio.take() {
                Some(a) if !fresh => a,
                _ => self.yt.audio(&self.id, fresh).await?,
            };
            if a.size != self.size {
                // Другая дорожка не продолжит уже отданные байты. Начатую запись заменяем,
                // чтобы при повторном запуске песня пошла с новой дорожки.
                self.yt.cache.open(&self.id, &a);
                anyhow::bail!("YouTube сменил дорожку");
            }
            // Не качаем то, что дальше уже есть на диске.
            let stop = self.entry.as_ref().and_then(|e| e.next(pos)).map_or(end, |n| end.min(n - 1)).min(pos + CHUNK - 1);
            match self.yt.chunk(&a, pos, stop).await {
                Ok(resp) => {
                    self.audio = Some(a);
                    let writer = self.entry.clone().map(|e| crate::cache::Writer::new(e, pos));
                    return Ok(Part { resp, writer, pos, stop });
                }
                Err(e) if fresh => return Err(e),
                // Ссылка могла устареть: пробуем ещё раз с новой.
                Err(_) => fresh = true,
            }
        }
    }
}

impl YtClient {
    /// Трек из кэша, если там та версия, которая сейчас нужна.
    pub(crate) fn cached(&self, id: &str) -> Option<Arc<crate::cache::Entry>> {
        self.cache.find(id, self.wanted_source(id).as_deref())
    }

    /// Готовит трек к запуску: находит ссылку и заранее сохраняет начало песни.
    pub async fn prepare(self: &Arc<Self>, id: &str) -> Result<()> {
        if self.downloaded_file(id).is_some() || self.cached(id).is_some_and(|e| e.until(0).is_some_and(|n| n >= START.min(e.size()))) {
            return Ok(());
        }
        let a = self.audio(id, false).await?;
        let Some(entry) = self.cache.open(id, &a) else { return Ok(()) };
        let mut source = Source { yt: self.clone(), id: id.to_owned(), size: a.size, audio: Some(a), entry: Some(entry), part: None };
        let end = START.min(source.size) - 1;
        let mut pos = 0;
        while pos <= end {
            pos += source.read(pos, end).await?.len() as u64;
        }
        Ok(())
    }

    /// Предел кэша в мегабайтах, 0 — выключен.
    pub fn set_cache_limit(&self, mb: u64) {
        self.cache.set_limit(mb * 1024 * 1024);
    }
    pub fn cache_info(&self) -> crate::CacheInfo {
        self.cache.info()
    }
    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    pub(crate) async fn chunk(&self, a: &AudioStream, start: u64, end: u64) -> Result<reqwest::Response> {
        let end = end.min(start + CHUNK - 1);
        Ok(self
            .http
            .get(&a.url)
            .header("User-Agent", a.user_agent)
            .header("Range", format!("bytes={start}-{end}"))
            .send()
            .await?
            .error_for_status()?)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=10-500"), 100), Ok(Some((10, 99))));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
    }

    /// Скачанный трек отдаётся с диска, целиком и частями, без обращения к YouTube.
    #[tokio::test]
    async fn serves_downloaded_file() {
        let d = std::env::temp_dir().join(format!("ytcore-srv-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let data: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        std::fs::write(d.join("a.m4a"), &data).unwrap();
        let track = serde_json::json!({ "id": "aaaaaaaaaaa", "title": "t", "artist": "a" });
        let index = serde_json::json!({ "aaaaaaaaaaa": { "track": track, "file": d.join("a.m4a"), "at": 1 } });
        std::fs::write(d.join("i.json"), index.to_string()).unwrap();
        let yt = crate::YtClient::new(d.join("cache"), d.clone(), d.join("i.json")).unwrap();
        assert_eq!(yt.downloaded().len(), 1);
        let base = super::StreamServer::start(yt.clone()).await.unwrap().base;
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("{base}aaaaaaaaaaa");
        let full = http.get(&url).send().await.unwrap();
        assert_eq!((full.status().as_u16(), full.headers()["content-type"].to_str().unwrap()), (200, "audio/mp4"));
        assert_eq!(full.bytes().await.unwrap(), data);
        let part = http.get(&url).header("Range", "bytes=100000-150000").send().await.unwrap();
        assert_eq!(part.status(), 206);
        assert_eq!(part.bytes().await.unwrap(), data[100000..=150000]);
        assert_eq!(http.get(&url).header("Range", "bytes=200000-").send().await.unwrap().status(), 416);
        yt.remove_download("aaaaaaaaaaa").unwrap();
        assert!(!d.join("a.m4a").exists() && yt.downloaded().is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Повтор песни идёт с диска, а недостающие куски докачиваются.
    #[tokio::test]
    async fn plays_from_cache() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        const ID: &str = "bbbbbbbbbbb";
        let data: Vec<u8> = (0..5_000_000u32).map(|i| (i * 7 / 3) as u8).collect();
        let sent = std::sync::Arc::new(AtomicU64::new(0));
        let (d2, s2) = (data.clone(), sent.clone());
        let up = axum::Router::new().route("/a", axum::routing::get(move |h: super::HeaderMap| async move {
            let (a, b) = super::parse_range(h["range"].to_str().ok(), d2.len() as u64).unwrap().unwrap();
            s2.fetch_add(b - a + 1, Relaxed);
            (super::StatusCode::PARTIAL_CONTENT, d2[a as usize..=b as usize].to_vec())
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/a", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, up).await });

        let d = std::env::temp_dir().join(format!("ytcore-play-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let start = |link: bool| {
            let (d, url, size) = (d.clone(), url.clone(), data.len() as u64);
            async move {
                std::env::set_var("NO_PROXY", "127.0.0.1");
                let yt = crate::YtClient::new(d.join("cache"), d.join("music"), d.join("i.json")).unwrap();
                yt.set_uncensored(false);
                yt.set_cache_limit(50);
                if link {
                    let a = crate::AudioStream { url, mime: "audio/mp4".into(), size, user_agent: "t", expires: u64::MAX, loudness: Some(2.0), source: ID.into() };
                    yt.streams.lock().await.insert(ID.into(), a);
                }
                let base = super::StreamServer::start(yt.clone()).await.unwrap().base;
                (yt, format!("{base}{ID}"))
            }
        };
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let get = |u: String, r: &'static str| { let q = http.get(u).header("Range", r); async move { q.send().await.unwrap().bytes().await.unwrap() } };

        let (yt, u) = start(true).await;
        // Начало готовится заранее, потом перемотка в середину, потом песня целиком.
        yt.prepare(ID).await.unwrap();
        assert_eq!(sent.load(Relaxed), super::START);
        assert_eq!(get(u.clone(), "bytes=3000000-3999999").await, data[3_000_000..4_000_000]);
        assert_eq!(get(u.clone(), "bytes=0-").await, data);
        assert_eq!(sent.load(Relaxed), data.len() as u64, "каждый байт скачан ровно один раз");
        assert_eq!(get(u, "bytes=100-").await, data[100..]);
        assert_eq!(sent.load(Relaxed), data.len() as u64);
        assert_eq!(yt.cache_info().tracks, 1);

        // Новый запуск без ссылок и сети: играет, громкость известна, скачивание берёт файл из кэша.
        let (yt, u) = start(false).await;
        assert_eq!(get(u.clone(), "bytes=0-").await, data);
        assert_eq!(yt.loudness(ID).await.unwrap(), Some(2.0));
        let t = crate::Track { id: ID.into(), title: "T".into(), artist: "A".into(), ..Default::default() };
        assert_eq!(std::fs::read(yt.download(&t).await.unwrap()).unwrap(), data);
        assert_eq!(sent.load(Relaxed), data.len() as u64);
        // Песня сохранена наполовину, а YouTube отдаёт уже другую дорожку: повторный запуск играет её.
        const NEW: &str = "ddddddddddd";
        let link = |size: u64| crate::AudioStream { url: url.clone(), mime: "audio/mp4".into(), size, user_agent: "t", expires: u64::MAX, loudness: None, source: NEW.into() };
        yt.streams.lock().await.insert(NEW.into(), link(4_000_000));
        yt.prepare(NEW).await.unwrap();
        yt.streams.lock().await.insert(NEW.into(), link(data.len() as u64));
        let mut old = super::Source { yt: yt.clone(), id: NEW.into(), size: 4_000_000, audio: None, entry: yt.cached(NEW), part: None };
        assert!(old.read(super::START, 3_999_999).await.is_err());
        assert_eq!(yt.cached(NEW).unwrap().size(), data.len() as u64);
        assert_eq!(get(u.replace(ID, NEW), "bytes=0-").await, data);
        // Выбрали другую версию: прежняя запись больше не подходит.
        yt.choose_version(ID, Some("ccccccccccc".into())).await;
        assert!(yt.cached(ID).is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
