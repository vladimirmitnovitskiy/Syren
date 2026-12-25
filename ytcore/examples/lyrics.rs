//! `cargo run -p ytcore --example lyrics -- "исполнитель" "песня" секунды`
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let d = std::env::temp_dir().join("ytcore-check");
    let yt = ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?;
    let a: Vec<String> = std::env::args().skip(1).collect();
    for x in a.chunks(3) {
        let t = ytcore::Track { artist: x[0].clone(), title: x[1].clone(), duration: x[2].parse().ok(), ..Default::default() };
        let l = yt.lyrics(&t).await?;
        println!("{} — {}: {:?}", t.artist, t.title, l.map(|l| (l.synced, l.lines.len(), l.lines.iter().find(|l| !l.text.is_empty()).map(|l| l.at))));
    }
    Ok(())
}
