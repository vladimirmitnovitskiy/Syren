//! `cargo run -p ytcore --example playlists -- "запрос"`: поиск плейлистов и длинный плейлист целиком.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let d = std::env::temp_dir().join("ytcore-check");
    let yt = ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?;
    let found = yt.search_playlists(&std::env::args().nth(1).unwrap_or("русский рок".into())).await?;
    println!("найдено {}: {:?}", found.len(), found.iter().take(3).map(|c| (&c.title, &c.subtitle)).collect::<Vec<_>>());
    let page = yt.browse(&found[0].id).await?;
    let (mut n, mut next) = (page.tracks.len(), page.next);
    println!("«{}», {}: сначала {n}", page.title, page.subtitle);
    while let Some(token) = next {
        let more = yt.browse_more(&token).await?;
        n += more.tracks.len();
        next = more.next;
    }
    println!("всего {n}");
    let wave = yt.wave(serde_json::json!({ "favs": page.tracks[..5], "lists": [], "stats": {}, "banned": { "tracks": [], "artists": [] }, "start": [], "queue": [],
        "mode": "mix", "activity": "road", "mood": "calm", "lang": "ru" })).await?;
    println!("волна «в дороге, спокойное, русский»: {:?}", wave.iter().map(|t| format!("{} — {}", t.artist, t.title)).collect::<Vec<_>>());
    Ok(())
}
