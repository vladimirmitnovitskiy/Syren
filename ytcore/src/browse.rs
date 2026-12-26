//! Страницы исполнителей, альбомов и плейлистов YouTube Music.
use crate::{
    music::{collect, runs, search_item, split_line, thumb},
    Track, YtClient,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const ARTISTS: &str = "EgWKAQIgAWoKEAkQChAFEAMQBA==";
const PLAYLISTS: &str = "EgWKAQIoAWoKEAkQChAFEAMQBA==";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Artist {
    pub name: String,
    pub id: String,
}

/// Ссылка на другую страницу: альбом, исполнитель или плейлист.
#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub thumb: Option<String>,
    pub round: bool,
}

#[derive(Debug, Serialize)]
pub struct Section {
    pub title: String,
    pub cards: Vec<Card>,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub title: String,
    pub subtitle: String,
    pub thumb: Option<String>,
    pub round: bool,
    pub artists: Vec<Artist>,
    pub tracks: Vec<Track>,
    /// Страница со всеми треками исполнителя.
    pub all: Option<String>,
    pub sections: Vec<Section>,
    /// Метка для следующей части длинного плейлиста.
    pub next: Option<String>,
}

/// Продолжение длинного плейлиста.
#[derive(Debug, Serialize)]
pub struct More {
    pub tracks: Vec<Track>,
    pub next: Option<String>,
}

fn text(v: &Value) -> String {
    runs(v).concat()
}

fn browse_id(v: &Value) -> Option<&str> {
    v["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()
}

/// Исполнители, на которых есть ссылки в строке под названием.
pub(crate) fn linked_artists(v: &Value) -> Vec<Artist> {
    v["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let id = browse_id(r).filter(|i| i.starts_with("UC"))?;
            Some(Artist { name: r["text"].as_str()?.to_owned(), id: id.to_owned() })
        })
        .collect()
}

fn valid(id: &str) -> bool {
    ["UC", "MPRE", "VL"].iter().any(|p| id.starts_with(p))
        && id.len() < 80
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn card(v: &Value) -> Option<Card> {
    let id = browse_id(v).filter(|i| valid(i))?;
    Some(Card {
        id: id.to_owned(),
        title: text(&v["title"]),
        subtitle: text(&v["subtitle"]),
        thumb: thumb(&v["thumbnailRenderer"]),
        round: id.starts_with("UC"),
    })
}

fn playlist_card(v: &Value) -> Option<Card> {
    let col = |i: usize| &v["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    let id = browse_id(v).filter(|i| i.starts_with("VL") && valid(i))?;
    Some(Card { id: id.to_owned(), title: text(col(0)), subtitle: text(col(1)), thumb: thumb(&v["thumbnail"]), round: false })
}

/// Метка следующей части. Ищем только внутри `scope`: у рекомендаций внизу страницы есть свои.
fn next_part(scope: &Value) -> Option<String> {
    let mut found = vec![];
    collect(scope, "continuationItemRenderer", &mut found);
    found.first()?["continuationEndpoint"]["continuationCommand"]["token"].as_str().map(str::to_owned)
}

fn artist_card(v: &Value) -> Option<Card> {
    let col = |i: usize| &v["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    let id = browse_id(v).filter(|i| i.starts_with("UC") && valid(i))?;
    Some(Card {
        id: id.to_owned(),
        title: text(col(0)),
        subtitle: split_line(&runs(col(1))).last().cloned().unwrap_or_default(),
        thumb: thumb(&v["thumbnail"]),
        round: true,
    })
}

fn page(id: &str, resp: &Value) -> Result<Page> {
    let mut found = vec![];
    for key in ["musicImmersiveHeaderRenderer", "musicVisualHeaderRenderer", "musicResponsiveHeaderRenderer", "musicDetailHeaderRenderer"] {
        collect(resp, key, &mut found);
    }
    let head = *found.first().context("YouTube не отдал эту страницу")?;
    let artists = linked_artists(&head["straplineTextOne"]);
    let cover = thumb(&head["thumbnail"]);
    let round = id.starts_with("UC");

    let mut items = vec![];
    collect(resp, "musicResponsiveListItemRenderer", &mut items);
    let mut seen = std::collections::HashSet::new();
    let tracks = items
        .into_iter()
        .filter_map(search_item)
        .filter(|t| seen.insert(t.id.clone()))
        .map(|mut t| {
            // В альбомах обложка и исполнитель указаны только в шапке.
            if t.thumb.is_none() && !round {
                t.thumb = cover.clone();
            }
            if t.artist.is_empty() {
                t.artist = artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
                t.artists = artists.clone();
            }
            t
        })
        .collect();

    let mut shelves = vec![];
    collect(resp, "musicShelfRenderer", &mut shelves);
    let all = shelves
        .iter()
        .find_map(|s| s["bottomEndpoint"]["browseEndpoint"]["browseId"].as_str())
        .filter(|i| round && valid(i))
        .map(str::to_owned);

    let mut rows = vec![];
    collect(resp, "musicCarouselShelfRenderer", &mut rows);
    let sections = rows
        .into_iter()
        .filter_map(|r| {
            let cards: Vec<Card> = r["contents"].as_array()?.iter().filter_map(|c| card(&c["musicTwoRowItemRenderer"])).collect();
            let title = text(&r["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]);
            (!cards.is_empty()).then_some(Section { title, cards })
        })
        .collect();

    let mut lists = vec![];
    collect(resp, "musicPlaylistShelfRenderer", &mut lists);
    let next = lists.first().and_then(|l| next_part(l));

    let subtitle = [&head["subtitle"], &head["monthlyListenerCount"]]
        .into_iter()
        .map(text)
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    Ok(Page { title: text(&head["title"]), subtitle, thumb: cover, round, artists, tracks, all, sections, next })
}

impl YtClient {
    /// Страница исполнителя (`UC…`), альбома (`MPRE…`) или плейлиста (`VL…`).
    pub async fn browse(&self, id: &str) -> Result<Page> {
        if !valid(id) {
            bail!("неверный адрес страницы");
        }
        let page = page(id, &self.music("browse", json!({ "browseId": id })).await?)?;
        self.remember(&page.tracks);
        Ok(page)
    }

    /// Следующая часть длинного плейлиста.
    pub async fn browse_more(&self, token: &str) -> Result<More> {
        let resp = self.music("browse", json!({ "continuation": token })).await?;
        let mut items = vec![];
        collect(&resp, "musicResponsiveListItemRenderer", &mut items);
        let tracks: Vec<Track> = items.into_iter().filter_map(search_item).collect();
        self.remember(&tracks);
        Ok(More { tracks, next: next_part(&resp["onResponseReceivedActions"]) })
    }

    pub async fn search_playlists(&self, query: &str) -> Result<Vec<Card>> {
        let resp = self.music("search", json!({ "query": query, "params": PLAYLISTS })).await?;
        let mut items = vec![];
        collect(&resp, "musicResponsiveListItemRenderer", &mut items);
        Ok(items.into_iter().filter_map(playlist_card).collect())
    }

    pub async fn search_artists(&self, query: &str) -> Result<Vec<Card>> {
        let resp = self.music("search", json!({ "query": query, "params": ARTISTS })).await?;
        let mut items = vec![];
        collect(&resp, "musicResponsiveListItemRenderer", &mut items);
        Ok(items.into_iter().filter_map(artist_card).collect())
    }
}
