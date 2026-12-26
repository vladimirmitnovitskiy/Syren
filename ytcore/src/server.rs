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
    let mut audio = match app.yt.audio(&id, false).await {
        Ok(a) => a,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    };
    let range = headers.get(header::RANGE).and_then(|h| h.to_str().ok());
    let Ok(range) = parse_range(range, audio.size) else {
        return fail(StatusCode::RANGE_NOT_SATISFIABLE, String::new());
    };
    let (start, end) = range.unwrap_or((0, audio.size.saturating_sub(1)));

    let mut resp = Response::builder()
        .header(header::CONTENT_TYPE, &audio.mime)
        // Под тем же адресом может оказаться другая версия трека.
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, end - start + 1);
    if range.is_some() {
        resp = resp
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{}", audio.size));
    }
    if method == Method::HEAD {
        return resp.body(Body::empty()).unwrap();
    }

    // Первую часть запрашиваем до ответа, чтобы ошибка дошла до плеера.
    let mut first = app.yt.chunk(&audio, start, end).await;
    if first.is_err() {
        audio = match app.yt.audio(&id, true).await {
            Ok(a) => a,
            Err(e) => return fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
        };
        first = app.yt.chunk(&audio, start, end).await;
    }
    let mut part = match first {
        Ok(p) => p,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    };
    let yt = app.yt.clone();
    let body = async_stream::try_stream! {
        let mut pos = start;
        let mut failures = 0;
        while pos <= end {
            match part.chunk().await {
                Ok(Some(bytes)) => {
                    pos += bytes.len() as u64;
                    failures = 0;
                    yield bytes;
                    continue;
                }
                Ok(None) => {}
                Err(_) => failures += 1,
            }
            if pos > end { break; }
            // Часть кончилась или связь оборвалась: продолжаем с того же места.
            loop {
                match yt.chunk(&audio, pos, end).await {
                    Ok(p) => { part = p; break; }
                    Err(e) => {
                        failures += 1;
                        if failures > 5 { Err(std::io::Error::other(format!("{e:#}")))?; }
                        tokio::time::sleep(std::time::Duration::from_secs(failures)).await;
                        if let Ok(a) = yt.audio(&id, true).await {
                            // Другая дорожка не продолжит уже отданные байты.
                            if a.size == audio.size { audio = a; }
                        }
                    }
                }
            }
        }
    };
    let body: std::pin::Pin<Box<dyn futures_core::Stream<Item = std::io::Result<bytes::Bytes>> + Send>> =
        Box::pin(body);
    resp.body(Body::from_stream(body)).unwrap()
}

impl YtClient {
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
}
