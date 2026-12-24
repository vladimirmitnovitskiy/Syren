//! Хранение медиатеки в скрытой папке приложения на Google Диске пользователя.
//! Вход идёт через системный браузер (OAuth с PKCE), остальные файлы Диска недоступны.
use anyhow::{anyhow, bail, Context, Result};
pub use anyhow::Error;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::Rng;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::watch,
};
use url::Url;

const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const FILE: &str = "library.json.gz";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Столько действует одноразовый код входа, с запасом.
const CODE_LIFE: Duration = Duration::from_secs(8 * 60);
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1500 });
const MAX_SIZE: u64 = 64 * 1024 * 1024;

/// Запрос не дошёл до Google.
#[derive(Debug)]
struct Offline;
impl std::fmt::Display for Offline {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("нет связи с Google")
    }
}
impl std::error::Error for Offline {}

/// Регистрация приложения в Google Cloud. Для настольных программ «секрет» не является тайной.
pub struct Client {
    pub id: &'static str,
    pub secret: &'static str,
}

struct Hosts {
    auth: String,
    token: String,
    api: String,
}

#[derive(Serialize)]
pub struct Pull {
    /// Содержимое файлов; обычно один, но два устройства могли создать их одновременно.
    pub docs: Vec<String>,
    /// Метка версии. Если она совпала с известной, `docs` пуст.
    pub tag: String,
}

pub struct Drive {
    client: Client,
    hosts: Hosts,
    http: reqwest::Client,
    file: PathBuf,
    access: tokio::sync::Mutex<Option<(String, Instant)>>,
    refresh: Mutex<Option<String>>,
    /// Новая попытка входа отменяет прежнюю.
    attempt: watch::Sender<u64>,
}

fn random() -> String {
    URL_SAFE_NO_PAD.encode(rand::rng().random::<[u8; 32]>())
}

impl Drive {
    /// `file` — где хранить разрешение, выданное пользователем.
    pub fn new(client: Client, file: PathBuf) -> Result<Self> {
        let hosts = Hosts {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            api: "https://www.googleapis.com".into(),
        };
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self::with(client, file, hosts, http))
    }

    fn with(client: Client, file: PathBuf, hosts: Hosts, http: reqwest::Client) -> Self {
        let refresh = std::fs::read_to_string(&file).ok().filter(|s| !s.is_empty());
        Self { client, hosts, http, file, access: Default::default(), refresh: Mutex::new(refresh), attempt: watch::channel(0).0 }
    }

    pub fn connected(&self) -> bool {
        self.refresh.lock().unwrap().is_some()
    }

    /// Отменяет незавершённый вход.
    pub fn cancel(&self) {
        self.attempt.send_modify(|n| *n += 1);
    }

    /// Открывает страницу Google через `open` и ждёт разрешения; `back` вызывается, когда браузер больше
    /// не нужен. `false` — вход отменён.
    pub async fn connect(&self, open: impl FnOnce(String) -> Result<()>, back: impl FnOnce()) -> Result<bool> {
        self.cancel();
        let mut attempt = self.attempt.subscribe();
        attempt.mark_unchanged();
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let (state, verifier) = (random(), random());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let url = Url::parse_with_params(
            &self.hosts.auth,
            [
                ("client_id", self.client.id),
                ("redirect_uri", &redirect),
                ("response_type", "code"),
                ("scope", SCOPE),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("access_type", "offline"),
                ("prompt", "consent"),
            ],
        )?;
        open(url.into())?;
        let code = tokio::select! {
            c = wait_code(&listener, &state) => c?,
            _ = attempt.changed() => return Ok(false),
            _ = tokio::time::sleep(LOGIN_TIMEOUT) => bail!("время ожидания входа вышло"),
        };
        back();
        let Some(code) = code else { return Ok(false) };
        let params = [("code", &*code), ("code_verifier", &*verifier), ("redirect_uri", &*redirect), ("grant_type", "authorization_code")];
        let until = Instant::now() + CODE_LIFE;
        let v = loop {
            match self.token(&params).await {
                Ok(v) => break v,
                // Android не пускает фоновые приложения в сеть: ждём, пока плеер вернут на экран.
                Err(e) if e.is::<Offline>() && Instant::now() < until => {
                    tokio::select! {
                        _ = tokio::time::sleep(RETRY) => {}
                        _ = attempt.changed() => return Ok(false),
                    }
                }
                Err(e) => return Err(e),
            }
        };
        if !v["scope"].as_str().unwrap_or("").split(' ').any(|s| s == SCOPE) {
            bail!("не выдан доступ к данным приложения на Диске: отметьте его галочкой при входе");
        }
        let refresh = v["refresh_token"].as_str().context("Google не выдал постоянный доступ")?;
        write_private(&self.file, refresh.as_bytes())?;
        *self.refresh.lock().unwrap() = Some(refresh.to_owned());
        self.remember(&v).await;
        Ok(true)
    }

    /// Забывает доступ на этом устройстве. Файл на Диске остаётся для других.
    pub async fn disconnect(&self) -> Result<()> {
        *self.access.lock().await = None;
        *self.refresh.lock().unwrap() = None;
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    async fn remember(&self, v: &Value) -> Option<String> {
        let token = v["access_token"].as_str()?.to_owned();
        let life = Duration::from_secs(v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120));
        *self.access.lock().await = Some((token.clone(), Instant::now() + life));
        Some(token)
    }

    async fn token(&self, params: &[(&str, &str)]) -> Result<Value> {
        let mut form = vec![("client_id", self.client.id), ("client_secret", self.client.secret)];
        form.extend_from_slice(params);
        let resp = self.http.post(&self.hosts.token).form(&form).timeout(Duration::from_secs(20)).send().await.map_err(|_| Offline)?;
        let ok = resp.status().is_success();
        let v: Value = resp.json().await.context("Google ответил непонятно")?;
        if !ok {
            bail!("Google: {}", v["error"].as_str().unwrap_or("ошибка входа"));
        }
        Ok(v)
    }

    async fn access(&self) -> Result<String> {
        if let Some((t, until)) = &*self.access.lock().await {
            if *until > Instant::now() {
                return Ok(t.clone());
            }
        }
        let refresh = self.refresh.lock().unwrap().clone().context("Google Диск не подключён")?;
        match self.token(&[("refresh_token", &refresh), ("grant_type", "refresh_token")]).await {
            Ok(v) => self.remember(&v).await.context("Google не выдал доступ"),
            Err(e) if e.to_string().contains("invalid_grant") => {
                self.disconnect().await?;
                Err(anyhow!("доступ к Google Диску отозван, подключите его заново"))
            }
            Err(e) => Err(e),
        }
    }

    async fn send(&self, make: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let mut again = true;
        loop {
            let resp = make(&self.http).bearer_auth(self.access().await?).send().await.context("нет связи с Google Диском")?;
            let status = resp.status();
            if status == 401 && again {
                // Ключ мог устареть раньше срока.
                *self.access.lock().await = None;
                again = false;
                continue;
            }
            if !status.is_success() {
                let v: Value = resp.json().await.unwrap_or_default();
                bail!("Google Диск: {}", v["error"]["message"].as_str().unwrap_or(status.as_str()));
            }
            return Ok(resp);
        }
    }

    /// Файлы приложения: (id, контрольная сумма), старые первыми.
    async fn files(&self) -> Result<Vec<(String, String)>> {
        let url = Url::parse_with_params(
            &format!("{}/drive/v3/files", self.hosts.api),
            [
                ("spaces", "appDataFolder"),
                ("q", &format!("name = '{FILE}' and trashed = false")),
                ("fields", "files(id,md5Checksum)"),
                ("orderBy", "createdTime"),
            ],
        )?;
        let v: Value = self.send(|h| h.get(url.clone())).await?.json().await?;
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        Ok(v["files"].as_array().into_iter().flatten().map(|f| (text(&f["id"]), text(&f["md5Checksum"]))).collect())
    }

    /// Скачивает данные, если они изменились с версии `known`.
    pub async fn pull(&self, known: &str) -> Result<Pull> {
        let files = self.files().await?;
        let tag = tag(&files);
        let mut docs = vec![];
        if tag != known {
            for (id, _) in &files {
                let url = format!("{}/drive/v3/files/{id}?alt=media", self.hosts.api);
                let bytes = self.send(|h| h.get(&url)).await?.bytes().await?;
                let mut text = String::new();
                flate2::read::GzDecoder::new(&bytes[..])
                    .take(MAX_SIZE)
                    .read_to_string(&mut text)
                    .context("файл на Диске повреждён")?;
                docs.push(text);
            }
        }
        Ok(Pull { docs, tag })
    }

    /// Сохраняет объединённые данные и возвращает новую метку.
    pub async fn push(&self, doc: &str) -> Result<String> {
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        gz.write_all(doc.as_bytes())?;
        let body = gz.finish()?;
        let files = self.files().await?;
        let api = &self.hosts.api;
        let id = match files.first() {
            Some((id, _)) => id.clone(),
            None => {
                let meta = json!({ "name": FILE, "parents": ["appDataFolder"], "mimeType": "application/gzip" });
                let url = format!("{api}/drive/v3/files?fields=id");
                let v: Value = self.send(|h| h.post(&url).json(&meta)).await?.json().await?;
                v["id"].as_str().context("Google Диск не создал файл")?.to_owned()
            }
        };
        let url = format!("{api}/upload/drive/v3/files/{id}?uploadType=media&fields=id,md5Checksum");
        let v: Value = self
            .send(|h| h.patch(&url).header("Content-Type", "application/gzip").body(body.clone()))
            .await?
            .json()
            .await?;
        // Всё из лишних файлов уже вошло в `doc`.
        for (extra, _) in files.iter().skip(1) {
            let url = format!("{api}/drive/v3/files/{extra}");
            let _ = self.send(|h| h.delete(&url)).await;
        }
        Ok(tag(&[(id, v["md5Checksum"].as_str().unwrap_or_default().to_owned())]))
    }
}

fn tag(files: &[(String, String)]) -> String {
    files.iter().map(|(id, sum)| format!("{id}:{sum}")).collect::<Vec<_>>().join(",")
}

/// Ждёт возврата из браузера. `None` — пользователь отказал.
async fn wait_code(listener: &TcpListener, state: &str) -> Result<Option<String>> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0; 8192];
        let mut len = 0;
        // Браузер может открыть соединение про запас и ничего не прислать.
        while len < buf.len() && !buf[..len].contains(&b'\n') {
            match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf[len..])).await {
                Ok(Ok(n)) if n > 0 => len += n,
                _ => break,
            }
        }
        let line = String::from_utf8_lossy(&buf[..len]).lines().next().unwrap_or_default().to_owned();
        let path = line.split(' ').nth(1).unwrap_or("/");
        let get = |k: &str| {
            Url::parse("http://127.0.0.1").ok()?.join(path).ok()?.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned())
        };
        // Чужие запросы без нашей метки не принимаем.
        let ours = get("state").as_deref() == Some(state);
        let (status, text) = match (ours, get("code")) {
            (true, Some(_)) => ("200 OK", "Готово! Вернитесь в YTplayer."),
            (true, None) => ("200 OK", "Доступ не выдан. Вернитесь в YTplayer."),
            _ => ("404 Not Found", ""),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'><title>YTplayer</title>\
             <body style='margin:0;height:100vh;display:grid;place-items:center;background:#150e25;color:#f7f4ff;font:20px system-ui;text-align:center'>{text}"
        );
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", page.len());
        let _ = sock.write_all(format!("{head}{page}").as_bytes()).await;
        let _ = sock.shutdown().await;
        if ours {
            return Ok(get("code"));
        }
    }
}

fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(data)
}

#[cfg(test)]
mod tests;
