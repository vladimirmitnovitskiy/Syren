//! Подмена цензурных версий: сначала перезалив, затем официальная с пометкой «E» (explicit).
use crate::{Track, YtClient};
use regex::Regex;
use std::sync::{atomic::Ordering, LazyLock};

/// Пометки, которые не меняют саму песню: цензура, гости, формат издания.
pub(crate) static NOTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\s*[(\[][^)\]]*\b(?:clean|edited|censored|explicit|radio edit|radio version|feat\.?|ft\.?|при участии)(?:\b|\s)[^)\]]*[)\]]|\s+[-–]\s+(?:clean|edited|explicit|radio edit)(?: version)?$|\s+(?:feat\.|ft\.)\s.*$",
    )
    .unwrap()
});

pub(crate) fn title_key(title: &str) -> String {
    NOTES.replace_all(title, "").to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

pub(crate) fn artists(t: &Track) -> Vec<String> {
    t.artist
        .replace(" и ", ",")
        .replace(" & ", ",")
        .split(',')
        .map(|a| a.trim().to_lowercase())
        .filter(|a| !a.is_empty())
        .collect()
}

/// Та же ли это песня. Другое название в скобках (remix, live) — уже другая.
fn same_song(a: &Track, b: &Track) -> bool {
    let (ka, kb) = (title_key(&a.title), title_key(&b.title));
    let (aa, ab) = (artists(a), artists(b));
    // Короткая радиоверсия отличается длиной, а сильная разница — это уже другая запись.
    let close = match (a.duration, b.duration) {
        (Some(x), Some(y)) => x.abs_diff(y) <= 45,
        _ => true,
    };
    !ka.is_empty() && ka == kb && close && aa.first().is_some_and(|m| ab.contains(m))
}

fn best<'a>(t: &Track, found: &'a [Track]) -> Option<&'a Track> {
    found
        .iter()
        .filter(|f| f.explicit && f.id != t.id && same_song(t, f))
        .min_by_key(|f| f.duration.unwrap_or(0).abs_diff(t.duration.unwrap_or(0)))
}

impl YtClient {
    pub fn set_uncensored(&self, on: bool) {
        self.uncensored.store(on, Ordering::Relaxed);
    }

    /// Запоминает треки из ответов YouTube, чтобы не узнавать о них отдельно.
    pub(crate) fn remember(&self, tracks: &[Track]) {
        let mut known = self.known.lock().unwrap();
        if known.len() > 5000 {
            known.clear();
        }
        known.extend(tracks.iter().map(|t| (t.id.clone(), t.clone())));
    }

    /// Запоминает выбор пользователя. `Some(id)` самого трека — играть его как есть,
    /// `None` — снова выбирать автоматически.
    pub async fn choose_version(&self, id: &str, version: Option<String>) {
        match version {
            Some(v) => self.chosen.lock().unwrap().insert(id.to_owned(), v),
            None => self.chosen.lock().unwrap().remove(id),
        };
        self.streams.lock().await.remove(id);
    }

    /// Какая загрузка нужна для трека, если это уже решено; без обращения к сети.
    pub(crate) fn wanted_source(&self, id: &str) -> Option<String> {
        if let Some(v) = self.chosen.lock().unwrap().get(id) {
            return Some(v.clone());
        }
        if !self.uncensored.load(Ordering::Relaxed) {
            return Some(id.to_owned());
        }
        self.swaps.lock().unwrap().get(id).map(|swap| swap.clone().unwrap_or_else(|| id.to_owned()))
    }

    /// Данные трека по его идентификатору.
    async fn track(&self, id: &str) -> Option<Track> {
        let known = self.known.lock().unwrap().get(id).cloned();
        match known {
            // Без длительности перезалив не с чем сравнить.
            Some(t) if t.duration.is_some() => Some(t),
            _ => self.radio(id).await.ok()?.into_iter().find(|t| t.id == id),
        }
    }

    /// Что играть вместо этого трека. При любой неудаче — `None`, то есть исходный.
    pub async fn uncensored_id(&self, id: &str) -> Option<String> {
        if let Some(v) = self.chosen.lock().unwrap().get(id) {
            return (v != id).then(|| v.clone());
        }
        if !self.uncensored.load(Ordering::Relaxed) {
            return None;
        }
        // Одну песню могут запросить сразу плеер и интерфейс: ищем один раз.
        let _guard = self.resolving.lock().await;
        if let Some(r) = self.swaps.lock().unwrap().get(id) {
            return r.clone();
        }
        if self.quiet_until.load(Ordering::Relaxed) > crate::now() {
            return None;
        }
        let track = self.track(id).await?;
        let mut swap = self.find_reupload(&track).await.ok()?.map(|v| v.id);
        if swap.is_none() && !track.explicit {
            let query = format!("{} {}", track.artist, NOTES.replace_all(&track.title, ""));
            let found = self.search(&query, false).await.ok()?;
            swap = best(&track, &found).map(|t| t.id.clone());
        }
        let json = {
            let mut swaps = self.swaps.lock().unwrap();
            swaps.insert(id.to_owned(), swap.clone());
            serde_json::to_vec(&*swaps).ok()?
        };
        // Найденное храним, чтобы не искать одно и то же после перезапуска.
        let _ = tokio::fs::write(self.cache_dir.join("versions-2.json"), json).await;
        swap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, artist: &str, title: &str, duration: u32, explicit: bool) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(), duration: Some(duration), explicit, ..Default::default() }
    }

    #[test]
    fn picks_the_same_song_only() {
        let clean = t("a", "Artist", "Song (Clean Version)", 200, false);
        let found = [
            t("b", "Artist", "Song (Remix)", 200, true),
            t("c", "Artist", "Song (Live)", 201, true),
            t("d", "Other", "Song", 200, true),
            t("e", "Artist", "Song", 200, false),
            t("f", "Artist", "Song", 400, true),
            t("g", "Artist и Guest", "Song (feat. Guest)", 202, true),
        ];
        assert_eq!(best(&clean, &found).map(|t| t.id.as_str()), Some("g"));
        assert_eq!(best(&clean, &found[..5]), None);
    }

    #[test]
    fn title_notes() {
        assert_eq!(title_key("Song - Radio Edit"), title_key("Song"));
        assert_eq!(title_key("Песня (feat. Гость) [Explicit]"), title_key("Песня"));
        assert_ne!(title_key("Song (Live)"), title_key("Song"));
        // «Clean» в самом названии трогать нельзя.
        assert_eq!(title_key("Clean Slate"), "cleanslate");
    }
}
