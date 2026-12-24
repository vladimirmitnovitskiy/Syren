//! `cargo run -p ytcore --example browse -- "исполнитель"`: страница, альбом и все треки.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let d = std::env::temp_dir().join("ytcore-check");
    let yt = ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?;
    let q = std::env::args().nth(1).unwrap_or("скриптонит".into());
    let found = yt.search_artists(&q).await?;
    println!("найдено: {:?}", found.iter().take(3).map(|c| (&c.title, &c.subtitle)).collect::<Vec<_>>());
    let p = yt.browse(&found[0].id).await?;
    let album = p.sections[0].cards[0].id.clone();
    for (name, p) in [("исполнитель", &p), ("альбом", &yt.browse(&album).await?), ("все треки", &yt.browse(p.all.as_deref().unwrap_or(&album)).await?)] {
        println!("== {name}: {} | {} | обложка {} | треков {} | все: {:?}", p.title, p.subtitle, p.thumb.is_some(), p.tracks.len(), p.all);
        p.tracks.iter().take(2).for_each(|t| println!("   {} — {} {:?} обложка {} E {} {:?}", t.artist, t.title, t.duration, t.thumb.is_some(), t.explicit, t.artists));
        p.sections.iter().for_each(|s| println!("   [{}] {}: {} / {}", s.title, s.cards.len(), s.cards[0].title, s.cards[0].subtitle));
    }
    Ok(())
}
