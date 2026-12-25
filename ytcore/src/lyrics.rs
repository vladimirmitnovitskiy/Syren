//! Тексты песен из открытой базы LRCLIB (https://lrclib.net).
use crate::{
    uncensored::{artists, title_key, NOTES},
    Track, YtClient,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const API: &str = "https://lrclib.net/api";
/// При такой разнице длин строки совпадают почти наверняка.
const EXACT: f64 = 3.0;
/// А это уже скорее другая запись: концерт или ремикс.
const MAX_GAP: f64 = 30.0;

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
    /// Текст точно от записи такой же длины.
    pub exact: bool,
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
        .filter(|f| gap(f) <= MAX_GAP)
        .filter_map(|f| Some((gap(f), parse_lrc(filled(&f.synced_lyrics)?))))
        .filter(|(_, l)| l.iter().any(|l| !l.text.is_empty()))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((gap, lines)) = synced {
        return Some(Lyrics { synced: true, exact: gap <= EXACT, lines });
    }
    let plain = good.iter().min_by(|a, b| gap(a).total_cmp(&gap(b))).and_then(|_| {
        let mut by_gap = good.clone();
        by_gap.sort_by(|a, b| gap(a).total_cmp(&gap(b)));
        by_gap.into_iter().find_map(|f| {
            let lines = |text: &str| text.lines().map(|l| Line { at: 0.0, text: l.trim().to_owned() }).collect::<Vec<_>>();
            filled(&f.plain_lyrics).map(lines).or_else(|| Some(parse_lrc(filled(&f.synced_lyrics)?)))
        })
    })?;
    Some(Lyrics { synced: false, exact: false, lines: plain })
}

impl YtClient {
    /// Текст песни; `None`, если его нет в базе.
    pub async fn lyrics(&self, t: &Track) -> Result<Option<Lyrics>> {
        let title = NOTES.replace_all(&t.title, "").into_owned();
        let artist = artists(t).first().cloned().unwrap_or_default();
        let mut found = self.find_lyrics(&[("track_name", &title), ("artist_name", &artist)]).await?;
        let best = pick(t, &found);
        if best.as_ref().is_some_and(|l| l.exact) {
            return Ok(best);
        }
        // Общий поиск иногда находит варианты, которых нет в поиске по полям.
        found.extend(self.find_lyrics(&[("q", &format!("{artist} {title}"))]).await.unwrap_or_default());
        Ok(pick(t, &found))
    }

    async fn find_lyrics(&self, query: &[(&str, &str)]) -> Result<Vec<Found>> {
        let url = url::Url::parse_with_params(&format!("{API}/search"), query)?;
        Ok(self
            .http
            .get(url)
            .header("User-Agent", "Syren (https://github.com/vladimirmitnovitskiy/Syren)")
            .send()
            .await
            .context("нет связи с базой текстов")?
            .error_for_status()
            .context("база текстов не отвечает")?
            .json()
            .await?)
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
        assert!(l.synced && l.exact && l.lines[0].text == "наша");
        // Слишком другая длина: только текст. Немного другая: с подсветкой, но не точно.
        let l = pick(&t, &all[..1]).unwrap();
        assert!(!l.synced && l.lines[0].text == "a");
        let l = pick(&t, &[f("Группа крови", 272.0, "d", "[00:01.00]близкая")]).unwrap();
        assert!(l.synced && !l.exact);
        assert_eq!(pick(&t, &all[2..]), None);
    }
}
