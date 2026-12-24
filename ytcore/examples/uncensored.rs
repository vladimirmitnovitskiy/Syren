//! `cargo run -p ytcore --example uncensored -- "запрос"`: чем заменятся первый найденный трек.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let yt = {
        let d = std::env::temp_dir().join("ytcore-check");
        ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?
    };
    for q in std::env::args().skip(1) {
        println!("== {q}");
        for t in yt.search(&q, false).await?.iter().take(1) {
            let id = yt.uncensored_id(&t.id).await;
            let all = yt.versions(t).await?;
            println!("  {} — {} ({:?} с, E: {}), вариантов {}", t.artist, t.title, t.duration, t.explicit, all.len());
            match (all.iter().find(|v| Some(&v.id) == id.as_ref()), &id) {
                (Some(v), _) => println!("    -> перезалив «{}» [{}] {} с, {}", v.title, v.channel, v.duration, v.age),
                (None, Some(id)) => println!("    -> официальная с пометкой E: {id}"),
                (None, None) => println!("    -> как есть"),
            }
        }
    }
    Ok(())
}
