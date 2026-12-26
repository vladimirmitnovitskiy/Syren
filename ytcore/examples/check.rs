//! Проверка ядра вживую: `cargo run -p ytcore --example check`
use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let yt = {
        let d = std::env::temp_dir().join("ytcore-check");
        ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?
    };
    for videos in [false, true] {
        let r = yt.search("daft punk get lucky", videos).await?;
        println!("поиск videos={videos}: {} шт.", r.len());
        r.iter().take(3).for_each(|t| println!("  {t:?}"));
    }
    for kind in ["", "sad", "energy", "rare"] {
        let r = yt.radio_of("5NV6Rdv1a3I", kind).await?;
        println!("радио «{kind}»: {} шт., самодельных {}, {:?}", r.len(), r.iter().filter(|t| t.ugc).count(), r.iter().skip(1).take(3).map(|t| &t.title).collect::<Vec<_>>());
    }
    for _ in 0..2 {
        let t = Instant::now();
        println!("решатель: {:?} за {:?}", yt.selftest_solver().await, t.elapsed());
    }
    println!("поток без входа: {:?}", yt.audio("5NV6Rdv1a3I", false).await);
    Ok(())
}
