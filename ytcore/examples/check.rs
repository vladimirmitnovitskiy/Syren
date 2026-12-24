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
    println!("радио: {} шт.", yt.radio("5NV6Rdv1a3I").await?.len());
    for _ in 0..2 {
        let t = Instant::now();
        println!("решатель: {:?} за {:?}", yt.selftest_solver().await, t.elapsed());
    }
    println!("поток без входа: {:?}", yt.audio("5NV6Rdv1a3I", false).await);
    Ok(())
}
