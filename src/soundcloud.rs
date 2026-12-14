//! SoundCloud's public web API (api-v2), as soundcloud.com's own player uses it: a
//! scraped web `client_id`, search and charts, and progressive transcoding streams
//! played straight from SoundCloud's servers. No sign-in is needed for public tracks.
//! (The shape of this API was learned from public clients such as MotlySCL; this is
//! an independent implementation for this app's engine and UI.)

use std::sync::Mutex as StdMutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::model::{Link, Thumb, Track};

const API: &str = "https://api-v2.soundcloud.com";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

static CLIENT_ID: StdMutex<Option<String>> = StdMutex::new(None);

/// A client for api-v2: the proxy-aware builder the Spotify reader uses, with a
/// browser user agent (SoundCloud refuses unknown ones).
pub fn http() -> Result<reqwest::Client> {
    Ok(crate::proxy::apply(reqwest::Client::builder())
        .user_agent(UA)
        .connect_timeout(crate::proxy::CONNECT)
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Pull the web `client_id` out of a page or bundle: the hydration block's apiClient
/// id first, then any `client_id: "..."` in the text (a JS bundle's copy).
fn scan_client_id(text: &str) -> Option<String> {
    if let Some(at) = text.find("\"hydratable\":\"apiClient\"")
        && let Some(rest) = text[at..].split("\"id\":\"").nth(1)
        && let Some(id) = rest.split('"').next()
        && (24..=40).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Some(id.to_owned());
    }
    let mut rest = text;
    while let Some(at) = rest.find("client_id") {
        let after = &rest[at + "client_id".len()..];
        let after = after.trim_start_matches([' ', '\t', '\r', '\n', ':', '=']);
        let token: String = after.chars().skip_while(|c| *c == '"' || *c == '\'').take_while(|c| c.is_ascii_alphanumeric()).collect();
        if (24..=40).contains(&token.len()) {
            return Some(token);
        }
        rest = &rest[at + 1..];
    }
    None
}

/// SoundCloud's public web client id, scraped once from soundcloud.com and kept.
pub async fn client_id(http: &reqwest::Client) -> Result<String> {
    if let Some(id) = CLIENT_ID.lock().unwrap().clone() {
        return Ok(id);
    }
    let found = async {
        let html = http.get("https://soundcloud.com/").send().await?.error_for_status()?.text().await?;
        if let Some(id) = scan_client_id(&html) {
            return Ok(id);
        }
        // Fallbacks in the homepage's own asset bundles, last ones first (the newest
        // bundle is likeliest to carry the current id).
        let mut scripts: Vec<String> = Vec::new();
        let mut rest = html.as_str();
        while let Some(at) = rest.find("https://a-v2.sndcdn.com/assets/") {
            let tail = &rest[at..];
            if let Some(end) = tail.find(".js") {
                scripts.push(tail[..end + 3].to_owned());
            }
            rest = &tail[1..];
        }
        for url in scripts.iter().rev().take(6) {
            let Ok(Ok(js)) = tokio::time::timeout(Duration::from_secs(10), async { http.get(url).send().await?.error_for_status()?.text().await }).await else {
                continue;
            };
            if let Some(id) = scan_client_id(&js) {
                return Ok(id);
            }
        }
        bail!("could not find SoundCloud's client_id")
    }
    .await;
    if let Ok(id) = &found {
        *CLIENT_ID.lock().unwrap() = Some(id.clone());
    }
    found
}

async fn get_json(http: &reqwest::Client, url: &str) -> Result<Value> {
    Ok(http.get(url).send().await?.error_for_status()?.json().await?)
}

/// One SoundCloud track as a queue track: its id rides as `soundcloud:<id>`, which
/// the backend's playback branch resolves to a stream.
fn sc_track(v: &Value) -> Option<Track> {
    let id = v["id"].as_u64()?;
    let title = v["title"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let user = v["user"]["username"].as_str().unwrap_or_default().trim();
    let user_id = v["user"]["id"].as_u64();
    let thumbs = v["artwork_url"]
        .as_str()
        .map(|u| Thumb { url: u.replace("-large", "-t500x500"), width: 500, height: 500 })
        .into_iter()
        .collect();
    Some(Track {
        id: format!("soundcloud:{id}"),
        title: title.to_owned(),
        artists: (!user.is_empty()).then(|| Link { name: user.to_owned(), id: user_id.map(|u| format!("soundcloud-user:{u}")) }).into_iter().collect(),
        album: None,
        duration: v["duration"].as_u64().map(|ms| ((ms + 500) / 1000) as u32),
        thumbs,
        track_nr: None,
        plays: v["playback_count"].as_u64(),
        music_video: false,
        video: false,
        as_video: false,
        published: None,
        explicit: false,
        stands_for: None,
    })
}

/// The next page's offset, from a paging answer's `next_href` (or its length).
fn next_offset(v: &Value, offset: usize, got: usize) -> Option<usize> {
    let next = v["next_href"].as_str()?;
    let parsed = url::Url::parse(next).ok()?;
    parsed
        .query_pairs()
        .find(|(k, _)| k == "offset")
        .and_then(|(_, o)| o.parse::<usize>().ok())
        .or(Some(offset + got))
}

/// Search tracks: one page of synth tracks and the next page's offset, if any.
pub async fn search_tracks(http: &reqwest::Client, query: &str, offset: usize) -> Result<(Vec<Track>, Option<usize>)> {
    let cid = client_id(http).await?;
    let mut url = url::Url::parse(&format!("{API}/search/tracks")).unwrap();
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("limit", "30")
        .append_pair("offset", &offset.to_string())
        .append_pair("access", "playable,preview,blocked")
        .append_pair("linked_partitioning", "1")
        .append_pair("client_id", &cid);
    let v = get_json(http, url.as_str()).await?;
    let tracks: Vec<Track> = v["collection"].as_array().into_iter().flatten().filter_map(sc_track).collect();
    let next = next_offset(&v, offset, tracks.len());
    Ok((tracks, next))
}

/// Trending tracks right now (the charts endpoint's first page).
pub async fn trending(http: &reqwest::Client) -> Result<Vec<Track>> {
    let cid = client_id(http).await?;
    let url = format!("{API}/charts?kind=trending&genre=soundcloud:genres:all-music&limit=30&linked_partitioning=1&client_id={cid}");
    let v = get_json(http, &url).await?;
    Ok(v["collection"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|it| sc_track(it.get("track").unwrap_or(it)))
        .collect())
}

/// Resolve a soundcloud.com link: a track plays as itself; a playlist's tracks all
/// come back (the answer for a playlist carries its tracks inline).
pub async fn resolve_url(http: &reqwest::Client, link: &str) -> Result<Vec<Track>> {
    let cid = client_id(http).await?;
    let mut url = url::Url::parse(&format!("{API}/resolve")).unwrap();
    url.query_pairs_mut().append_pair("url", link).append_pair("client_id", &cid);
    let v = get_json(http, url.as_str()).await?;
    match v["kind"].as_str() {
        Some("track") => sc_track(&v).map(|t| vec![t]).ok_or_else(|| anyhow::anyhow!("not a track")),
        Some("playlist") => Ok(v["tracks"].as_array().into_iter().flatten().filter_map(sc_track).collect()),
        _ => sc_track(&v).map(|t| vec![t]).ok_or_else(|| anyhow::anyhow!("not a track")),
    }
}

/// The playable stream for one track: its best progressive transcoding (mp3 first),
/// fetched whole. Returns the bytes and the track's length in ms.
pub async fn download_track(http: &reqwest::Client, track_id: &str) -> Result<(Vec<u8>, u64)> {
    let cid = client_id(http).await?;
    let v = get_json(http, &format!("{API}/tracks/{track_id}?client_id={cid}")).await?;
    let duration_ms = v["duration"].as_u64().unwrap_or(0);
    let transcodings = v["media"]["transcodings"].as_array().cloned().unwrap_or_default();
    let rank = |t: &Value| {
        let preset = t["preset"].as_str().unwrap_or_default();
        let proto = t["format"]["protocol"].as_str().unwrap_or_default();
        if proto != "progressive" && proto != "http" {
            return None;
        }
        Some(if preset.starts_with("mp3_") {
            0
        } else if preset == "aac_160k" {
            1
        } else if preset.starts_with("opus_") {
            2
        } else if preset.starts_with("aac_") {
            3
        } else {
            4
        })
    };
    let best = transcodings.iter().filter_map(|t| rank(t).map(|r| (r, t))).min_by_key(|(r, _)| *r);
    let Some((_, transcoding)) = best else {
        bail!("no playable stream for this track");
    };
    let mut target = transcoding["url"].as_str().context("transcoding has no url")?.to_owned();
    target.push_str(if target.contains('?') { "&" } else { "?" });
    target.push_str(&format!("client_id={cid}"));
    if let Some(auth) = v["track_authorization"].as_str().filter(|a| !a.is_empty()) {
        target.push_str(&format!("&track_authorization={auth}"));
    }
    let bytes = http.get(&target).send().await?.error_for_status()?.bytes().await?;
    Ok((bytes.to_vec(), duration_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_id_scans_hydration_and_bundles() {
        let html = r#"x{"hydratable":"apiClient","data":{"id":"Z9y8X7w6V5u4T3s2R1q0P9o8N7m6"}}"#;
        assert_eq!(scan_client_id(html).as_deref(), Some("Z9y8X7w6V5u4T3s2R1q0P9o8N7m6"));
        let js = r#"var e={client_id:"Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4",env:"prod"};"#;
        assert_eq!(scan_client_id(js).as_deref(), Some("Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4"));
        assert_eq!(scan_client_id("nothing here"), None);
    }

    #[test]
    fn a_track_becomes_a_queue_track() {
        let v: Value = serde_json::json!({"id": 123u64, "title": " Song ", "user": {"id": 7u64, "username": "Artist"}, "duration": 184500u64, "artwork_url": "https://i1.sndcdn.com/x-large.jpg", "playback_count": 42u64});
        let t = sc_track(&v).unwrap();
        assert_eq!((t.id.as_str(), t.title.as_str()), ("soundcloud:123", "Song"));
        assert_eq!(t.artists[0].name, "Artist");
        assert_eq!(t.artists[0].id.as_deref(), Some("soundcloud-user:7"));
        assert_eq!(t.duration, Some(185));
        assert_eq!(t.plays, Some(42));
        assert_eq!(t.thumbs[0].url, "https://i1.sndcdn.com/x-t500x500.jpg");
    }
}
