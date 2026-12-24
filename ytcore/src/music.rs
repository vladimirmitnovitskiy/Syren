//! Поиск и «похожие треки» через YouTube Music.
use crate::{valid_video_id, Track, YtClient};
use anyhow::Result;
use serde_json::{json, Value};

const ORIGIN: &str = "https://music.youtube.com";
const VERSION: &str = "1.20260707.12.00";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
const SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";
const VIDEOS: &str = "EgWKAQIQAWoKEAkQChAFEAMQBA==";

impl YtClient {
    async fn music(&self, endpoint: &str, mut body: Value) -> Result<Value> {
        body["context"] = json!({ "client": {
            "clientName": "WEB_REMIX", "clientVersion": VERSION, "hl": "ru",
        }});
        let req = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
            .header("User-Agent", UA)
            .header("Origin", ORIGIN)
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", VERSION)
            .json(&body);
        self.post_json(req).await
    }

    pub async fn search(&self, query: &str, videos: bool) -> Result<Vec<Track>> {
        let params = if videos { VIDEOS } else { SONGS };
        let resp = self.music("search", json!({ "query": query, "params": params })).await?;
        let mut items = vec![];
        collect(&resp, "musicResponsiveListItemRenderer", &mut items);
        let tracks = unique(items.into_iter().filter_map(search_item));
        self.remember(&tracks);
        Ok(tracks)
    }

    /// Радио по треку: сначала сам трек, затем похожие.
    pub async fn radio(&self, id: &str) -> Result<Vec<Track>> {
        let resp = self
            .music("next", json!({ "videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true }))
            .await?;
        let mut items = vec![];
        collect(&resp, "playlistPanelVideoRenderer", &mut items);
        let tracks = unique(items.into_iter().filter_map(panel_item));
        self.remember(&tracks);
        Ok(tracks)
    }
}

fn unique(it: impl Iterator<Item = Track>) -> Vec<Track> {
    let mut seen = std::collections::HashSet::new();
    it.filter(|t| seen.insert(t.id.clone())).collect()
}

/// Собирает все объекты с ключом `key`, как бы глубоко они ни лежали.
pub(crate) fn collect<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                if k == key {
                    out.push(v);
                } else {
                    collect(v, key, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|v| collect(v, key, out)),
        _ => {}
    }
}

pub(crate) fn runs(v: &Value) -> Vec<&str> {
    v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect()
}

pub(crate) fn duration(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0u32, |a, p| Some(a.checked_mul(60)?.checked_add(p.parse().ok()?)?))
}

/// Части строки «Исполнитель • Альбом • 4:08».
fn split_line(parts: &[&str]) -> Vec<String> {
    parts.concat().split('•').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

fn thumb(v: &Value) -> Option<String> {
    let mut found = vec![];
    collect(v, "thumbnails", &mut found);
    let url = found.first()?.as_array()?.last()?["url"].as_str()?;
    // Обложки Google отдаёт в любом размере, указанном в конце адреса.
    Some(match url.rsplit_once("=w") {
        Some((base, _)) => format!("{base}=w544-h544-l90-rj"),
        None => url.to_owned(),
    })
}

fn explicit(badges: &Value) -> bool {
    let mut icons = vec![];
    collect(badges, "iconType", &mut icons);
    icons.iter().any(|i| *i == "MUSIC_EXPLICIT_BADGE")
}

fn search_item(v: &Value) -> Option<Track> {
    let id = v["playlistItemData"]["videoId"].as_str()?;
    let col = |i: usize| &v["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    let line = split_line(&runs(col(1)));
    Some(Track {
        id: valid_video_id(id).then(|| id.to_owned())?,
        title: runs(col(0)).concat(),
        artist: line.first().cloned().unwrap_or_default(),
        duration: line.iter().rev().find_map(|s| duration(s)),
        thumb: thumb(&v["thumbnail"]),
        explicit: explicit(&v["badges"]),
    })
}

fn panel_item(v: &Value) -> Option<Track> {
    let id = v["videoId"].as_str()?;
    Some(Track {
        id: valid_video_id(id).then(|| id.to_owned())?,
        title: runs(&v["title"]).concat(),
        artist: split_line(&runs(&v["longBylineText"])).first().cloned().unwrap_or_default(),
        duration: runs(&v["lengthText"]).first().and_then(|s| duration(s)),
        thumb: thumb(&v["thumbnail"]),
        explicit: explicit(&v["badges"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration("4:08"), Some(248));
        assert_eq!(duration("1:00:01"), Some(3601));
        assert_eq!(duration("Альбом: 2"), None);
        assert_eq!(duration("60 млн"), None);
    }
}
