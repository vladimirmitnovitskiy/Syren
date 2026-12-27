//! `cargo run -p ytcore --example wave -- sad "Кино Группа крови" "MACAN IVL"`: порция волны на настоящем YouTube.
//! Первый аргумент — настроение, занятие, `none` (без слов) или `mix`.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let d = std::env::temp_dir().join(format!("syren-wave-{}", std::process::id()));
    let yt = ytcore::YtClient::new(d.clone(), d.join("music"), d.join("downloads.json"))?;
    let mut args = std::env::args().skip(1);
    let kind = args.next().unwrap_or("mix".into());
    let mut favs = vec![];
    for q in args {
        // «id:…» — трек по идентификатору, в том числе удалённый.
        if let Some(id) = q.strip_prefix("id:") {
            favs.push(ytcore::Track { id: id.into(), title: format!("Песня {id}"), artist: format!("Исполнитель {id}"), ..Default::default() });
            continue;
        }
        favs.extend(yt.search(&q, false).await?.into_iter().next());
    }
    let activity = ["wake", "road", "focus", "workout", "sleep", "party"].contains(&kind.as_str());
    let mood = !activity && kind != "none" && kind != "mix";
    let mut p = serde_json::json!({ "favs": favs, "lists": [], "stats": {}, "banned": { "tracks": [], "artists": [] }, "start": [], "queue": [], "mode": "mix",
        "mood": if mood { &kind } else { "" }, "activity": if activity { &kind } else { "" }, "lang": if kind == "none" { "none" } else { "" } });
    let t = std::time::Instant::now();
    let mut wave = yt.wave(p.clone()).await?;
    let first = t.elapsed();
    // Вторая порция подбирается следом, как в приложении.
    p["queue"] = serde_json::json!(wave);
    wave.extend(yt.wave(p).await?);
    let ids: Vec<_> = wave.iter().map(|t| t.id.clone()).collect();
    let traits = yt.traits(&ids).await;
    println!("## {kind}: {} шт., первая порция {:.1} с, всё {:.1} с", wave.len(), first.as_secs_f32(), t.elapsed().as_secs_f32());
    for t in &wave {
        println!("  {} – {}  [{}]", t.artist, t.title, traits.get(&t.id).map(|x| x.join(" ")).unwrap_or("?".into()));
    }
    let _ = std::fs::remove_dir_all(d);
    Ok(())
}
