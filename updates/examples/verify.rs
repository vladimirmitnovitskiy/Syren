//! Проверяет файлы из `dist/latest.json` ключом, встроенным в плеер.
fn main() -> anyhow::Result<()> {
    let up = updates::Updater::new()?;
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read("dist/latest.json")?)?;
    for (system, f) in m["files"].as_object().unwrap() {
        let data = std::fs::read(format!("dist/{}", f["name"].as_str().unwrap()))?;
        anyhow::ensure!(data.len() as u64 == f["size"], "{system}: размер не совпал");
        up.verify(&data, f["signature"].as_str().unwrap())?;
        println!("{system}: подпись верна");
    }
    Ok(())
}
