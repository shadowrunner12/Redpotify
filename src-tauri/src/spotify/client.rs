use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::{
    HomeCard, HomeSection, SearchResults, SpotifyPlaylist, SpotifyTrack,
};
use reqwest::{Client, Method, Response};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::RwLock;

const WEB_API_BASE: &str = "https://api.spotify.com/v1";
const WEB_PLAYER_CLIENT_ID: &str = "d8a5ed958d274c2e8ee717e6a4b0971d";
const WEB_PLAYER_CLIENT_VERSION: &str = "1.2.60.0";

#[derive(Clone)]
struct CachedClientToken {
    token: String,
    expires_at_secs: u64,
}

static CLIENT_TOKEN_CACHE: OnceLock<RwLock<Option<CachedClientToken>>> = OnceLock::new();

fn client_token_cache() -> &'static RwLock<Option<CachedClientToken>> {
    CLIENT_TOKEN_CACHE.get_or_init(|| RwLock::new(None))
}

/// Fetch and cache Spotify's Web Player `client-token` from clienttoken.spotify.com.
/// Required by api.spotify.com and api-partner.spotify.com to avoid HTTP 429 rate-limits.
async fn get_client_token(client: &Client) -> Option<String> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = client_token_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs + 60 < c.expires_at_secs)
        {
            return Some(cached.token.clone());
        }
    }

    let payload = serde_json::json!({
        "client_data": {
            "client_version": WEB_PLAYER_CLIENT_VERSION,
            "client_id": WEB_PLAYER_CLIENT_ID,
            "js_sdk_data": {
                "device_brand": "unknown",
                "device_model": "unknown",
                "os": "windows",
                "os_version": "NT 10.0",
                "device_id": "redpotify-win-webplayer-01",
                "device_type": "computer"
            }
        }
    });

    let resp = client
        .post("https://clienttoken.spotify.com/v1/clienttoken")
        .timeout(Duration::from_secs(10))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("Origin", "https://open.spotify.com")
        .header("Referer", "https://open.spotify.com/")
        .json(&payload)
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let json: Value = resp.json().await.ok()?;
    let token = json
        .pointer("/granted_token/token")
        .and_then(Value::as_str)?
        .to_string();
    let ttl = json
        .pointer("/granted_token/expires_after_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(3600);

    let mut guard = client_token_cache().write().await;
    *guard = Some(CachedClientToken {
        token: token.clone(),
        expires_at_secs: now_secs + ttl,
    });
    Some(token)
}

/// Centralized Spotify API request helper:
/// - Attaches Web Player headers + `client-token`
/// - Automatically respects `HTTP 429` + `Retry-After` (up to 2 retries)
async fn spotify_send(
    client: &Client,
    method: Method,
    url: &str,
    token: &str,
    empty_body: bool,
) -> AppResult<Response> {
    let client_token = get_client_token(client).await;

    for attempt in 0..3u8 {
        let mut req = client
            .request(method.clone(), url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("Origin", "https://open.spotify.com")
            .header("Referer", "https://open.spotify.com/")
            .header("app-platform", "WebPlayer")
            .header("spotify-app-version", WEB_PLAYER_CLIENT_VERSION);

        if let Some(ref ct) = client_token {
            req = req.header("client-token", ct);
        }
        if empty_body {
            req = req.header("Content-Length", "0");
        }

        let resp = req.send().await?;
        if resp.status().as_u16() == 429 && attempt < 2 {
            let wait_secs = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(2 * u64::from(attempt + 1))
                .clamp(1, 6);
            tokio::time::sleep(Duration::from_secs(wait_secs)).await;
            continue;
        }
        return Ok(resp);
    }

    Err(AppError::Spotify(
        "Spotify rate limit (HTTP 429). Please wait a few seconds or switch VPN server."
            .to_string(),
    ))
}

fn format_api_error(context: &str, resp: &Response) -> AppError {
    let code = resp.status().as_u16();
    if code == 429 {
        let retry = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(|s| format!(" (retry in {s}s)"))
            .unwrap_or_default();
        AppError::Spotify(format!(
            "{context} — Spotify rate limit HTTP 429{retry}. Wait a moment or try another VPN server."
        ))
    } else {
        AppError::Spotify(format!("{context} (HTTP {code})"))
    }
}

pub async fn fetch_profile(
    client: &Client,
    token: &str,
) -> AppResult<(Option<String>, Option<String>, Option<String>)> {
    let resp = spotify_send(client, Method::GET, &format!("{WEB_API_BASE}/me"), token, false).await?;

    if !resp.status().is_success() {
        return Err(format_api_error("Failed to load profile", &resp));
    }

    let json: Value = resp.json().await?;
    let user_id = json.get("id").and_then(Value::as_str).map(String::from);
    let display_name = json
        .get("display_name")
        .and_then(Value::as_str)
        .map(String::from)
        .or_else(|| user_id.clone());
    let avatar_url = json
        .get("images")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|img| img.get("url"))
        .and_then(Value::as_str)
        .map(String::from);

    Ok((user_id, display_name, avatar_url))
}

pub fn parse_track(val: &Value, is_liked: bool) -> Option<SpotifyTrack> {
    let id = val.get("id")?.as_str()?.to_string();
    let name = val.get("name")?.as_str()?.to_string();
    let artists = val
        .get("artists")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str).map(String::from))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let album = val.get("album");
    let album_name = album
        .and_then(|a| a.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cover_url = album
        .and_then(|a| a.get("images"))
        .and_then(Value::as_array)
        .and_then(|imgs| imgs.first())
        .and_then(|img| img.get("url"))
        .and_then(Value::as_str)
        .map(String::from);
    let duration_ms = val.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);

    Some(SpotifyTrack {
        id,
        name,
        artists,
        album_name,
        duration_ms,
        cover_url,
        is_liked,
    })
}

pub fn parse_playlist(val: &Value) -> Option<SpotifyPlaylist> {
    let id = val.get("id")?.as_str()?.to_string();
    let name = val.get("name")?.as_str()?.to_string();
    let description = val
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let owner = val
        .get("owner")
        .and_then(|o| o.get("display_name").or_else(|| o.get("id")))
        .and_then(Value::as_str)
        .unwrap_or("Spotify")
        .to_string();
    let track_count = val
        .get("tracks")
        .and_then(|t| t.get("total"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cover_url = val
        .get("images")
        .and_then(Value::as_array)
        .and_then(|imgs| imgs.first())
        .and_then(|img| img.get("url"))
        .and_then(Value::as_str)
        .map(String::from);

    Some(SpotifyPlaylist {
        id,
        name,
        description,
        owner,
        track_count,
        cover_url,
    })
}

pub async fn fetch_user_playlists(
    client: &Client,
    token: &str,
) -> AppResult<Vec<SpotifyPlaylist>> {
    let url = format!("{WEB_API_BASE}/me/playlists?limit=50");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;

    if !resp.status().is_success() {
        return Err(format_api_error("Failed to load playlists", &resp));
    }

    let json: Value = resp.json().await?;
    let playlists = json
        .get("items")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_playlist).collect())
        .unwrap_or_default();

    Ok(playlists)
}

pub async fn fetch_liked_songs(
    client: &Client,
    token: &str,
    offset: u32,
    limit: u32,
) -> AppResult<Vec<SpotifyTrack>> {
    let url = format!("{WEB_API_BASE}/me/tracks?offset={offset}&limit={limit}");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;

    if !resp.status().is_success() {
        return Err(format_api_error("Failed to load Liked Songs", &resp));
    }

    let json: Value = resp.json().await?;
    let tracks = json
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("track").and_then(|t| parse_track(t, true)))
                .collect()
        })
        .unwrap_or_default();

    Ok(tracks)
}

pub async fn fetch_playlist_tracks(
    client: &Client,
    token: &str,
    playlist_id: &str,
) -> AppResult<Vec<SpotifyTrack>> {
    let url = format!("{WEB_API_BASE}/playlists/{playlist_id}/tracks?limit=100");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;

    if !resp.status().is_success() {
        return Err(format_api_error("Failed to load playlist tracks", &resp));
    }

    let json: Value = resp.json().await?;
    let mut tracks: Vec<SpotifyTrack> = json
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("track").and_then(|t| parse_track(t, false)))
                .collect()
        })
        .unwrap_or_default();

    mark_liked_status(client, token, &mut tracks).await;
    Ok(tracks)
}

pub async fn toggle_like_track(
    client: &Client,
    token: &str,
    track_id: &str,
    like: bool,
) -> AppResult<()> {
    let url = format!("{WEB_API_BASE}/me/tracks?ids={track_id}");
    let method = if like { Method::PUT } else { Method::DELETE };
    let resp = spotify_send(client, method, &url, token, true).await?;
    if !resp.status().is_success() {
        return Err(format_api_error("Failed to update Liked Songs", &resp));
    }
    Ok(())
}

async fn mark_liked_status(client: &Client, token: &str, tracks: &mut [SpotifyTrack]) {
    for chunk in tracks.chunks_mut(50) {
        let ids: Vec<&str> = chunk.iter().map(|t| t.id.as_str()).collect();
        let url = format!("{WEB_API_BASE}/me/tracks/contains?ids={}", ids.join(","));
        if let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await {
            if let Ok(flags) = resp.json::<Vec<bool>>().await {
                for (track, liked) in chunk.iter_mut().zip(flags.into_iter()) {
                    track.is_liked = liked;
                }
            }
        }
    }
}

pub async fn search_catalog(
    client: &Client,
    token: &str,
    query: &str,
) -> AppResult<SearchResults> {
    let encoded = urlencoding::encode(query.trim());
    let url = format!("{WEB_API_BASE}/search?q={encoded}&type=track,playlist&limit=12");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;
    if !resp.status().is_success() {
        return Err(format_api_error("Spotify search failed", &resp));
    }

    let json: Value = resp.json().await?;
    let mut tracks: Vec<SpotifyTrack> = json
        .get("tracks")
        .and_then(|t| t.get("items"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|t| parse_track(t, false)).collect())
        .unwrap_or_default();

    mark_liked_status(client, token, &mut tracks).await;

    let playlists: Vec<SpotifyPlaylist> = json
        .get("playlists")
        .and_then(|p| p.get("items"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_playlist).collect())
        .unwrap_or_default();

    Ok(SearchResults { tracks, playlists })
}

/// Fetches Spotify Home Feed: tries Pathfinder GraphQL first, then falls back cleanly to paced Web API shelves.
pub async fn fetch_home_feed(
    client: &Client,
    token: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<Vec<HomeSection>> {
    // Attempt 1: Spotify Pathfinder GraphQL Home endpoint (with Client-Token)
    if let Ok(sections) = try_pathfinder_home(client, token, endpoints).await {
        if !sections.is_empty() {
            return Ok(sections);
        }
    }

    // Fallback: Build rich Spotify-style Home shelves with gentle pacing (avoids 429 bursts)
    let mut sections = Vec::new();

    let recent_url = format!("{WEB_API_BASE}/me/player/recently-played?limit=8");
    if let Ok(resp) = spotify_send(client, Method::GET, &recent_url, token, false).await {
        if let Ok(json) = resp.json::<Value>().await {
            let items: Vec<HomeCard> = json
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|entry| entry.get("track").and_then(|t| parse_track(t, false)))
                        .map(|t| HomeCard {
                            id: t.id,
                            kind: "track".to_string(),
                            title: t.name,
                            subtitle: t.artists.join(", "),
                            cover_url: t.cover_url,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(HomeSection {
                    title: "Recently Played".to_string(),
                    items,
                });
            }
        }
    }

    tokio::time::sleep(Duration::from_millis(250)).await;

    let top_url = format!("{WEB_API_BASE}/me/top/tracks?limit=8&time_range=short_term");
    if let Ok(resp) = spotify_send(client, Method::GET, &top_url, token, false).await {
        if let Ok(json) = resp.json::<Value>().await {
            let items: Vec<HomeCard> = json
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|t| parse_track(t, false))
                        .map(|t| HomeCard {
                            id: t.id,
                            kind: "track".to_string(),
                            title: t.name,
                            subtitle: t.artists.join(", "),
                            cover_url: t.cover_url,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(HomeSection {
                    title: "Your Top Tracks".to_string(),
                    items,
                });
            }
        }
    }

    Ok(sections)
}

async fn try_pathfinder_home(
    client: &Client,
    token: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<Vec<HomeSection>> {
    let variables = serde_json::json!({
        "timeZone": "UTC",
        "sp_t": "",
        "facet": "",
        "sectionItemsLimit": 10
    });
    let extensions = serde_json::json!({
        "persistedQuery": {
            "version": 1,
            "sha256Hash": endpoints.pathfinder_home_hash
        }
    });

    let url = format!(
        "https://api-partner.spotify.com/pathfinder/v1/query?operationName=home&variables={}&extensions={}",
        urlencoding::encode(&variables.to_string()),
        urlencoding::encode(&extensions.to_string())
    );

    let resp = spotify_send(client, Method::GET, &url, token, false).await?;

    if !resp.status().is_success() {
        return Ok(Vec::new());
    }

    let json: Value = resp.json().await?;
    let mut sections = Vec::new();
    let Some(raw_sections) = json
        .pointer("/data/home/sectionContainer/sections/items")
        .and_then(Value::as_array)
    else {
        return Ok(sections);
    };

    for sec in raw_sections {
        let title = sec
            .pointer("/data/title/text")
            .and_then(Value::as_str)
            .unwrap_or("Recommended")
            .to_string();

        let mut cards = Vec::new();
        if let Some(items) = sec.pointer("/sectionItems/items").and_then(Value::as_array) {
            for item in items {
                let data = item.pointer("/content/data");
                if let Some(d) = data {
                    let uri = d.get("uri").and_then(Value::as_str).unwrap_or("");
                    let id = uri.rsplit(':').next().unwrap_or("").to_string();
                    if id.is_empty() {
                        continue;
                    }
                    let kind = if uri.contains(":playlist:") {
                        "playlist"
                    } else if uri.contains(":album:") {
                        "album"
                    } else {
                        "track"
                    };
                    let card_title = d
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("Untitled")
                        .to_string();
                    let subtitle = d
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("Spotify Mix")
                        .to_string();
                    let cover_url = d
                        .pointer("/images/items/0/sources/0/url")
                        .or_else(|| d.pointer("/coverArt/sources/0/url"))
                        .and_then(Value::as_str)
                        .map(String::from);

                    cards.push(HomeCard {
                        id,
                        kind: kind.to_string(),
                        title: card_title,
                        subtitle,
                        cover_url,
                    });
                }
            }
        }

        if !cards.is_empty() {
            sections.push(HomeSection { title, items: cards });
        }
    }

    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spotify_track_json() {
        let sample = serde_json::json!({
            "id": "abc123",
            "name": "Midnight Red",
            "duration_ms": 195000,
            "artists": [{"name": "Artist One"}, {"name": "Artist Two"}],
            "album": {
                "name": "Dark Album",
                "images": [{"url": "https://i.scdn.co/image/sample"}]
            }
        });
        let track = parse_track(&sample, true).expect("parse track");
        assert_eq!(track.id, "abc123");
        assert_eq!(track.artists, vec!["Artist One", "Artist Two"]);
        assert_eq!(track.cover_url.as_deref(), Some("https://i.scdn.co/image/sample"));
        assert!(track.is_liked);
    }
}
