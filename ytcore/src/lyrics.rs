//! Тексты песен из открытой базы LRCLIB (https://lrclib.net).
use crate::{
    uncensored::{artists, title_key, NOTES},
    Track, YtClient,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const API: &str = "https://lrclib.net/api";
/// Синхронный текст от записи другой длины будет опаздывать или спешить.
const SYNC_GAP: f64 = 3.0;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Line {
    /// Секунда, с которой поётся строка.
    pub at: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<Line>,
}

/// Разбирает LRC: `[01:02.50]строка`, меток в строке может быть несколько.
fn parse_lrc(text: &str) -> Vec<Line> {
    let mut out = vec![];
    for raw in text.lines() {
        let (mut rest, mut marks) = (raw.trim(), vec![]);
        while let Some((mark, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let time = mark.split_once(':').and_then(|(m, s)| Some(m.parse::<u32>().ok()? as f64 * 60.0 + s.replace(':', ".").parse::<f64>().ok()?));
            // Служебные метки вида [ar:Кино] пропускаем.
            marks.extend(time.filter(|t| t.is_finite() && *t >= 0.0));
            rest = tail.trim_start();
        }
        out.extend(marks.into_iter().map(|at| Line { at, text: rest.trim().to_owned() }));
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

fn filled(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Лучший ответ: синхронный подходящей длины, иначе обычный текст.
fn pick(t: &Track, found: &[Found]) -> Option<Lyrics> {
    let names = artists(t);
    let fits = |f: &&Found| {
        let artist = f.artist_name.as_deref().unwrap_or("").to_lowercase();
        title_key(f.track_name.as_deref().unwrap_or("")) == title_key(&t.title) && names.iter().any(|a| artist.contains(a.as_str()))
    };
    let gap = |f: &Found| match (t.duration, f.duration) {
        (Some(a), Some(b)) => (a as f64 - b).abs(),
        _ => 0.0,
    };
    let good: Vec<&Found> = found.iter().filter(fits).collect();
    let synced = good
        .iter()
        .filter(|f| gap(f) <= SYNC_GAP)
        .filter_map(|f| Some((gap(f), parse_lrc(filled(&f.synced_lyrics)?))))
        .filter(|(_, l)| l.iter().any(|l| !l.text.is_empty()))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, lines)) = synced {
        return Some(Lyrics { synced: true, lines });
    }
    let plain = good.iter().min_by(|a, b| gap(a).total_cmp(&gap(b))).and_then(|_| {
        let mut by_gap = good.clone();
        by_gap.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        by_gap.into_iter().find_map(|f| {
            let lines = |text: &str| text.lines().map(|l| Line { at: 0.0, text: l.trim().to_owned() }).collect::<Vec<_>>();
            filled(&f.plain_lyrics).map(lines).or_else(|| Some(parse_lrc(filled(&f.synced_lyrics)?)))
        })
    })?;
    Some(Lyrics { synced: false, lines: plain })
}

impl YtClient {
    /// Текст песни; `None`, если его нет в базе.
    pub async fn lyrics(&self, t: &Track) -> Result<Option<Lyrics>> {
        let title = NOTES.replace_all(&t.title, "").into_owned();
        let artist = artists(t).first().cloned().unwrap_or_default();
        let url = url::Url::parse_with_params(&format!("{API}/search"), [("track_name", &title), ("artist_name", &artist)])?;
        let found: Vec<Found> = self
            .http
            .get(url)
            .header("User-Agent", "Syren (https://github.com/vladimirmitnovitskiy/Syren)")
            .send()
            .await
            .context("нет связи с базой текстов")?
            .error_for_status()
            .context("база текстов не отвечает")?
            .json()
            .await?;
        Ok(pick(t, &found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(title: &str, duration: f64, plain: &str, synced: &str) -> Found {
        let s = |s: &str| Some(s.to_owned());
        Found { track_name: s(title), artist_name: s("Кино"), duration: Some(duration), plain_lyrics: s(plain), synced_lyrics: s(synced) }
    }

    #[test]
    fn lrc() {
        let l = parse_lrc("[ar:Кино]\n[00:10.50]Раз\n[00:05.00][01:00.25] Два\n[00:20.00]\nбез метки");
        assert_eq!(l.iter().map(|l| (l.at, l.text.as_str())).collect::<Vec<_>>(), [(5.0, "Два"), (10.5, "Раз"), (20.0, ""), (60.25, "Два")]);
    }

    #[test]
    fn choice() {
        let t = Track { title: "Группа крови (Remastered)".into(), artist: "Кино".into(), duration: Some(285), ..Default::default() };
        let t = Track { title: "Группа крови".into(), ..t };
        let all = [f("Группа крови", 237.0, "a", "[00:01.00]чужая длина"), f("Группа крови", 286.0, "b", "[00:01.00]наша"), f("Другая", 285.0, "c", "[00:01.00]нет")];
        let l = pick(&t, &all).unwrap();
        assert!(l.synced && l.lines[0].text == "наша");
        let l = pick(&t, &all[..1]).unwrap();
        assert!(!l.synced && l.lines[0].text == "a");
        assert_eq!(pick(&t, &all[2..]), None);
    }
}
