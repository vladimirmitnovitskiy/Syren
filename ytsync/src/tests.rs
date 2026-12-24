//! Поддельный Google: проверяет PKCE, ключи и ведёт себя как Диск.
use super::*;
use axum::{
    body::Bytes,
    extract::{Path as P, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, patch, post},
    Json, Router,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
struct Fake {
    files: Vec<(String, Vec<u8>)>,
    challenge: String,
    access: u32,
    revoked: bool,
    downloads: u32,
}
type S = State<Arc<Mutex<Fake>>>;
type Q = Query<HashMap<String, String>>;

fn auth(f: &Fake, h: &HeaderMap) -> Result<(), StatusCode> {
    let ok = h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer a{}", f.access));
    if ok { Ok(()) } else { Err(StatusCode::UNAUTHORIZED) }
}
fn sum(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(b))
}
async fn token(State(f): S, body: String) -> (StatusCode, Json<Value>) {
    let q: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    let mut f = f.lock().unwrap();
    let good = !f.revoked
        && match q["grant_type"].as_str() {
            "authorization_code" => q["code"] == "c0de" && sum(q["code_verifier"].as_bytes()) == f.challenge,
            _ => q["refresh_token"] == "r1",
        };
    if !good {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" })));
    }
    f.access += 1;
    (StatusCode::OK, Json(json!({ "access_token": format!("a{}", f.access), "expires_in": 3600, "refresh_token": "r1", "scope": SCOPE })))
}
async fn list(State(f): S, h: HeaderMap, Query(q): Q) -> Result<Json<Value>, StatusCode> {
    let f = f.lock().unwrap();
    auth(&f, &h)?;
    assert_eq!(q["spaces"], "appDataFolder");
    Ok(Json(json!({ "files": f.files.iter().map(|(id, b)| json!({ "id": id, "md5Checksum": sum(b) })).collect::<Vec<_>>() })))
}
async fn create(State(f): S, h: HeaderMap, Json(v): Json<Value>) -> Result<Json<Value>, StatusCode> {
    let mut f = f.lock().unwrap();
    auth(&f, &h)?;
    assert_eq!(v["parents"][0], "appDataFolder");
    let id = format!("f{}", f.files.len());
    f.files.push((id.clone(), vec![]));
    Ok(Json(json!({ "id": id })))
}
async fn read(State(f): S, h: HeaderMap, P(id): P<String>) -> Result<Vec<u8>, StatusCode> {
    let mut f = f.lock().unwrap();
    auth(&f, &h)?;
    f.downloads += 1;
    Ok(f.files.iter().find(|x| x.0 == id).unwrap().1.clone())
}
async fn remove(State(f): S, h: HeaderMap, P(id): P<String>) -> Result<(), StatusCode> {
    let mut f = f.lock().unwrap();
    auth(&f, &h)?;
    f.files.retain(|x| x.0 != id);
    Ok(())
}
async fn write(State(f): S, h: HeaderMap, P(id): P<String>, b: Bytes) -> Result<Json<Value>, StatusCode> {
    let mut f = f.lock().unwrap();
    auth(&f, &h)?;
    f.files.iter_mut().find(|x| x.0 == id).unwrap().1 = b.to_vec();
    Ok(Json(json!({ "id": id, "md5Checksum": sum(&b) })))
}

async fn setup(name: &str) -> (Arc<Mutex<Fake>>, impl Fn(&str) -> Drive) {
    let fake = Arc::new(Mutex::new(Fake::default()));
    let app = Router::new()
        .route("/token", post(token))
        .route("/drive/v3/files", get(list).post(create))
        .route("/drive/v3/files/{id}", get(read).delete(remove))
        .route("/upload/drive/v3/files/{id}", patch(write))
        .with_state(fake.clone());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    let dir = std::env::temp_dir().join(format!("ytsync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let make = move |device: &str| {
        let hosts = Hosts { auth: "https://google.test/auth".into(), token: format!("{base}/token"), api: base.clone() };
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        Drive::with(Client { id: "id", secret: "s" }, dir.join(device), hosts, http)
    };
    (fake, make)
}

/// Вместо пользователя и браузера: открывает адрес возврата с заданными параметрами.
fn browser(fake: &Arc<Mutex<Fake>>, reply: &'static str) -> impl FnOnce(String) -> Result<()> {
    let fake = fake.clone();
    move |url| {
        let q: HashMap<String, String> = Url::parse(&url)?.query_pairs().into_owned().collect();
        fake.lock().unwrap().challenge = q["code_challenge"].clone();
        tokio::spawn(async move {
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            let back = &q["redirect_uri"];
            assert_eq!(http.get(format!("{back}/?code=evil&state=wrong")).send().await.unwrap().status(), 404);
            http.get(format!("{back}/?{reply}&state={}", q["state"])).send().await.unwrap();
        });
        Ok(())
    }
}

#[tokio::test]
async fn two_devices() {
    let (fake, make) = setup("two").await;
    let (a, b) = (make("a"), make("b"));
    assert!(!a.connected());
    assert!(a.connect(browser(&fake, "code=c0de"), || ()).await.unwrap());
    let first = a.pull("").await.unwrap();
    assert!(first.docs.is_empty() && first.tag.is_empty());
    let tag = a.push("{\"привет\":1}").await.unwrap();
    // Разрешение переживает перезапуск.
    assert!(make("a").connected());

    assert!(b.connect(browser(&fake, "code=c0de"), || ()).await.unwrap());
    let got = b.pull("").await.unwrap();
    assert_eq!((got.docs, &got.tag), (vec!["{\"привет\":1}".to_owned()], &tag));
    // Ключ первого устройства уже недействителен: он обновляется сам, а неизменившийся файл не качается.
    let before = fake.lock().unwrap().downloads;
    assert!(a.pull(&tag).await.unwrap().docs.is_empty());
    assert_eq!(fake.lock().unwrap().downloads, before);

    // Файлы, созданные одновременно, сливаются в один.
    let copy = fake.lock().unwrap().files[0].1.clone();
    fake.lock().unwrap().files.push(("dup".into(), copy));
    let got = a.pull(&tag).await.unwrap();
    assert_eq!(got.docs.len(), 2);
    let tag = a.push("{}").await.unwrap();
    assert_eq!(fake.lock().unwrap().files.len(), 1);
    assert_eq!(a.pull(&tag).await.unwrap().tag, tag);
}

#[tokio::test]
async fn refusal_cancel_and_revocation() {
    let (fake, make) = setup("no").await;
    let a = Arc::new(make("a"));
    assert!(!a.connect(browser(&fake, "error=access_denied"), || ()).await.unwrap());
    let waiting = { let a = a.clone(); tokio::spawn(async move { a.connect(|_| Ok(()), || ()).await }) };
    tokio::time::sleep(Duration::from_millis(100)).await;
    a.cancel();
    assert!(!waiting.await.unwrap().unwrap());
    assert!(!a.connected());

    assert!(a.connect(browser(&fake, "code=c0de"), || ()).await.unwrap());
    { let mut f = fake.lock().unwrap(); f.revoked = true; f.access += 1; }
    assert!(a.pull("").await.err().unwrap().to_string().contains("отозван"));
    assert!(!a.connected() && !make("a").connected());
}

/// Как на Android: код уже получен, а сети у фонового приложения ещё нет.
#[tokio::test]
async fn waits_for_network() {
    let (fake, make) = setup("net").await;
    let mut a = make("a");
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    a.hosts.token = format!("http://{}/token", l.local_addr().unwrap());
    tokio::spawn(async move {
        for _ in 0..3 {
            drop(l.accept().await);
        }
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0; 4096];
        let _ = s.read(&mut buf).await;
        let body = json!({ "access_token": "x", "refresh_token": "r", "scope": SCOPE }).to_string();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
        s.write_all((head + &body).as_bytes()).await.unwrap();
    });
    let mut returned = false;
    assert!(a.connect(browser(&fake, "code=c0de"), || returned = true).await.unwrap());
    assert!(returned && a.connected());
}
