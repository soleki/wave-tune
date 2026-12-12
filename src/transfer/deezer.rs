//! Deezer playlists, read from Deezer's public API (no account or key needed), as the
//! same tracks the Spotify transfer already matches and copies. Only playlists: they
//! are the part of Deezer a listener links to, and the public API serves them signed out.

use anyhow::{Result, ensure};
use serde_json::Value;

use super::spotify::{Entry, Playlist, Source, Track};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

fn http() -> Result<reqwest::Client> {
    Ok(crate::proxy::apply(reqwest::Client::builder())
        .user_agent(UA)
        .connect_timeout(crate::proxy::CONNECT)
        .timeout(std::time::Duration::from_secs(20))
        .build()?)
}

/// One playlist's name, owner, cover and songs, following the API's paging.
async fn fetch(id: &str) -> Result<(String, String, Option<String>, Vec<Track>, usize)> {
    let http = http()?;
    let mut page: Value = http
        .get(format!("https://api.deezer.com/playlist/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let name = page["title"].as_str().unwrap_or_default().trim().to_owned();
    ensure!(!name.is_empty(), crate::tr!("transfer-error-deezer-not-found"));
    let owner = page["creator"]["name"].as_str().unwrap_or_default().to_owned();
    let art = page["cover_medium"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| page["cover"].as_str().map(str::to_owned));
    let mut tracks = Vec::new();
    let mut skipped = 0;
    loop {
        let items = page["tracks"]["data"].as_array().cloned().unwrap_or_default();
        let next = page["tracks"]["next"].as_str().map(str::to_owned);
        for t in &items {
            match deezer_track(t, &art) {
                Some(track) => tracks.push(track),
                None => skipped += 1,
            }
        }
        let Some(next) = next else { break };
        page = http.get(&next).send().await?.error_for_status()?.json().await?;
    }
    Ok((name, owner, art, tracks, skipped))
}

fn deezer_track(v: &Value, playlist_art: &Option<String>) -> Option<Track> {
    let name = v["title"].as_str()?.trim();
    let artist = v["artist"]["name"].as_str()?.trim();
    if name.is_empty() || artist.is_empty() {
        return None;
    }
    let art = v["album"]["cover_small"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| playlist_art.clone());
    Some(Track {
        name: name.to_owned(),
        artists: vec![artist.to_owned()],
        local: false,
        art,
        duration: v["duration"].as_u64().map(|s| s as u32),
        uri: None,
    })
}

/// A Deezer playlist as a transferable playlist.
pub async fn playlist(id: &str) -> Result<Playlist> {
    let (name, _owner, art, tracks, skipped) = fetch(id).await?;
    Ok(Playlist { name, art, tracks, skipped })
}

/// A Deezer playlist as a picker entry (the pasted-link lookup).
pub async fn info(id: &str) -> Result<Entry> {
    let (name, owner, art, tracks, _skipped) = fetch(id).await?;
    Ok(Entry { source: Source::Deezer(id.to_owned()), name, owner, count: Some(tracks.len()), art })
}

/// The playlist id in a Deezer link (`.../playlist/12345`, any country prefix).
pub fn parse_link(link: &str) -> Option<String> {
    let parts: Vec<&str> = link.split('/').collect();
    let at = parts.iter().position(|p| *p == "playlist")?;
    let id = parts.get(at + 1)?.split(['?', '#']).next()?.trim();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deezer_links_and_tracks_parse() {
        assert_eq!(parse_link("https://www.deezer.com/en/playlist/9086227822").as_deref(), Some("9086227822"));
        assert_eq!(parse_link("https://www.deezer.com/us/playlist/123?si=x").as_deref(), Some("123"));
        assert_eq!(parse_link("https://www.deezer.com/track/555"), None);
        let v: Value = serde_json::json!({"title": " Song ", "artist": {"name": "Band"}, "album": {"cover_small": "a.jpg"}, "duration": 187});
        let t = deezer_track(&v, &None).unwrap();
        assert_eq!((t.name.as_str(), t.artists[0].as_str(), t.duration), ("Song", "Band", Some(187)));
        assert_eq!(t.art.as_deref(), Some("a.jpg"));
        assert!(deezer_track(&serde_json::json!({"title": "x"}), &None).is_none());
    }
}
