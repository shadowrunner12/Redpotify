use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::{
    HomeCard, HomeContext, HomeSection, SearchResults, SpotifyAlbum, SpotifyArtist,
    SpotifyPlaylist, SpotifyTrack,
};
use reqwest::{Client, Method, Response};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::RwLock;

const WEB_API_BASE: &str = "https://api.spotify.com/v1";
const PATHFINDER_V2_URL: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const WEB_PLAYER_CLIENT_ID: &str = "d8a5ed958d274c2e8ee717e6a4b0971d";
const WEB_PLAYER_CLIENT_VERSION: &str = "1.2.60.0";

const TRACKED_OPS: &[&str] = &[
    "profileAttributes",
    "libraryV3",
    "fetchLibraryTracks",
    "fetchPlaylist",
    "searchDesktop",
    "home",
    "homeV2",
];

#[derive(Clone)]
struct CachedClientToken {
    token: String,
    expires_at_secs: u64,
}

#[derive(Clone)]
struct CachedHashes {
    fetched_at_secs: u64,
    hashes: HashMap<String, String>,
}

static CLIENT_TOKEN_CACHE: OnceLock<RwLock<Option<CachedClientToken>>> = OnceLock::new();
static PATHFINDER_HASH_CACHE: OnceLock<RwLock<Option<CachedHashes>>> = OnceLock::new();

fn client_token_cache() -> &'static RwLock<Option<CachedClientToken>> {
    CLIENT_TOKEN_CACHE.get_or_init(|| RwLock::new(None))
}

fn pathfinder_hash_cache() -> &'static RwLock<Option<CachedHashes>> {
    PATHFINDER_HASH_CACHE.get_or_init(|| RwLock::new(None))
}

fn default_fallback_hashes() -> HashMap<String, String> {
    let mut map = HashMap::new();
    map.insert(
        "fetchPlaylist".to_string(),
        "7982b11e21535cd2594badc40030b745671b61a1fa66766e569d45e6364f3422".to_string(),
    );
    map.insert(
        "libraryV3".to_string(),
        "e25e473b160efdd4ababa7d98aa909ce0e5ab9c49c81f6d040da077a09e34ab3".to_string(),
    );
    map.insert(
        "profileAttributes".to_string(),
        "53bcb064f6cd18c23f752bc324a791194d20df612d8e1239c735144ab0399ced".to_string(),
    );
    map.insert(
        "fetchLibraryTracks".to_string(),
        "087278b20b743578a6262c2b0b4bcd20d879c503cc359a2285baf083ef944240".to_string(),
    );
    map.insert(
        "searchDesktop".to_string(),
        "fcad5a3e0d5af727fb76966f06971c19cfa2275e6ff7671196753e008611873c".to_string(),
    );
    map
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Extract Pathfinder persisted-query SHA-256 hashes from Spotify Web Player JS bundle text.
/// Matches exact `"<op>","query","<64-hex>"` registrations first so common words like `"home"` never false-match.
fn extract_hashes_from_js(js: &str, out: &mut HashMap<String, String>) {
    for &op in TRACKED_OPS {
        if out.contains_key(op) {
            continue;
        }
        for exact_prefix in [
            format!("\"{op}\",\"query\",\""),
            format!("'{op}','query','"),
        ] {
            if let Some(idx) = js.find(&exact_prefix) {
                let start = idx + exact_prefix.len();
                if start + 64 <= js.len() {
                    let candidate = &js[start..start + 64];
                    let end_b = js.as_bytes().get(start + 64);
                    if is_sha256_hex(candidate) && matches!(end_b, Some(b'"') | Some(b'\'')) {
                        out.insert(op.to_string(), candidate.to_string());
                        break;
                    }
                }
            }
        }
        if out.contains_key(op) {
            continue;
        }

        // Secondary scan only for unique operation names (skip generic short word "home")
        if op == "home" {
            continue;
        }
        let needle = format!("\"{op}\"");
        let mut search_from = 0usize;
        while let Some(rel_idx) = js[search_from..].find(&needle) {
            let abs_idx = search_from + rel_idx + needle.len();
            let window_end = (abs_idx + 140).min(js.len());
            let slice = &js[abs_idx..window_end];

            let mut cursor = 0usize;
            let mut found = false;
            while let Some(q1) = slice[cursor..].find('"') {
                let start = cursor + q1 + 1;
                if start + 64 <= slice.len() {
                    let candidate = &slice[start..start + 64];
                    if is_sha256_hex(candidate)
                        && slice.as_bytes().get(start + 64) == Some(&b'"')
                    {
                        out.insert(op.to_string(), candidate.to_string());
                        found = true;
                        break;
                    }
                }
                cursor = start;
            }
            if found {
                break;
            }
            search_from = abs_idx;
        }
    }
}

/// Extract Spotify Web Player JS bundle URLs from open.spotify.com HTML.
fn extract_web_player_script_urls(html: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut pos = 0usize;
    while let Some(idx) = html[pos..].find("https://open.spotifycdn.com/cdn/build/web-player/") {
        let start = pos + idx;
        let rest = &html[start..];
        let end = rest
            .find(['"', '\'', ' ', '>', '<'])
            .unwrap_or(rest.len());
        let url = &rest[..end];
        if url.ends_with(".js") && !urls.iter().any(|u| u == url) {
            urls.push(url.to_string());
        }
        pos = start + end;
    }
    urls.truncate(24);
    urls
}

/// Resolve current Pathfinder v2 SHA-256 hashes from open.spotify.com bundles (cached 6 hours).
async fn resolve_pathfinder_hashes(client: &Client) -> HashMap<String, String> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = pathfinder_hash_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.fetched_at_secs) < 21_600)
        {
            return cached.hashes.clone();
        }
    }

    let mut resolved = HashMap::new();
    if let Ok(resp) = client
        .get("https://open.spotify.com/")
        .timeout(Duration::from_secs(10))
        .header("Accept", "text/html,application/xhtml+xml")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(html) = resp.text().await {
                let script_urls = extract_web_player_script_urls(&html);
                for js_url in script_urls {
                    if resolved.len() >= TRACKED_OPS.len() {
                        break;
                    }
                    if let Ok(js_resp) = client
                        .get(&js_url)
                        .timeout(Duration::from_secs(10))
                        .send()
                        .await
                    {
                        if js_resp.status().is_success() {
                            if let Ok(js_text) = js_resp.text().await {
                                extract_hashes_from_js(&js_text, &mut resolved);
                            }
                        }
                    }
                }
            }
        }
    }

    for (k, v) in default_fallback_hashes() {
        resolved.entry(k).or_insert(v);
    }

    let mut guard = pathfinder_hash_cache().write().await;
    *guard = Some(CachedHashes {
        fetched_at_secs: now_secs,
        hashes: resolved.clone(),
    });
    resolved
}

/// Fetch and cache Spotify's Web Player `client-token` from clienttoken.spotify.com.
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

/// Execute a Spotify Web Player Pathfinder v2 GraphQL query (bypasses api.spotify.com/v1 429 limits).
async fn pathfinder_query(
    client: &Client,
    token: &str,
    operation_name: &str,
    variables: Value,
    override_hash: Option<&str>,
) -> Option<Value> {
    let hash = if let Some(h) = override_hash.filter(|s| is_sha256_hex(s)) {
        h.to_string()
    } else {
        let hashes = resolve_pathfinder_hashes(client).await;
        hashes.get(operation_name)?.clone()
    };

    let client_token = get_client_token(client).await;
    let body = serde_json::json!({
        "operationName": operation_name,
        "variables": variables,
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": hash
            }
        }
    });

    let mut req = client
        .post(PATHFINDER_V2_URL)
        .timeout(Duration::from_secs(15))
        .bearer_auth(token)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .header("Origin", "https://open.spotify.com")
        .header("Referer", "https://open.spotify.com/")
        .header("app-platform", "WebPlayer")
        .header("spotify-app-version", WEB_PLAYER_CLIENT_VERSION)
        .json(&body);

    if let Some(ref ct) = client_token {
        req = req.header("client-token", ct);
    }

    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }

    let json: Value = resp.json().await.ok()?;
    if json.get("data").is_some() {
        Some(json)
    } else {
        None
    }
}

/// Legacy Web API request helper (used only as secondary fallback when Pathfinder doesn't cover an action).
async fn spotify_send(
    client: &Client,
    method: Method,
    url: &str,
    token: &str,
    empty_body: bool,
) -> AppResult<Response> {
    let client_token = get_client_token(client).await;

    for attempt in 0..2u8 {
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
        if resp.status().as_u16() == 429 && attempt == 0 {
            let wait_secs = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(2)
                .clamp(1, 4);
            tokio::time::sleep(Duration::from_secs(wait_secs)).await;
            continue;
        }
        return Ok(resp);
    }

    Err(AppError::Spotify(
        "Spotify rate limit (HTTP 429). Please try again in a moment.".to_string(),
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
        AppError::Spotify(format!("{context} — Spotify rate limit HTTP 429{retry}."))
    } else {
        AppError::Spotify(format!("{context} (HTTP {code})"))
    }
}

fn id_from_uri(uri: &str) -> String {
    uri.rsplit(':').next().unwrap_or("").to_string()
}

/// Parse a Pathfinder v2 track object (`data` node from fetchPlaylist, fetchLibraryTracks, or searchDesktop).
fn parse_pathfinder_track(data: &Value, is_liked: bool) -> Option<SpotifyTrack> {
    let uri = data.get("uri").and_then(Value::as_str)?;
    if !uri.contains(":track:") {
        return None;
    }
    let id = id_from_uri(uri);
    if id.is_empty() {
        return None;
    }
    let name = data.get("name")?.as_str()?.to_string();
    let artists = data
        .pointer("/artists/items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    a.pointer("/profile/name")
                        .or_else(|| a.get("name"))
                        .and_then(Value::as_str)
                        .map(String::from)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let album_name = data
        .pointer("/albumOfTrack/name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cover_url = data
        .pointer("/albumOfTrack/coverArt/sources/0/url")
        .and_then(Value::as_str)
        .map(String::from);
    let duration_ms = data
        .pointer("/trackDuration/totalMilliseconds")
        .or_else(|| data.pointer("/duration/totalMilliseconds"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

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

/// Parse a Pathfinder v2 playlist object (`data` node from libraryV3 or searchDesktop).
fn parse_pathfinder_playlist(data: &Value) -> Option<SpotifyPlaylist> {
    let uri = data.get("uri").and_then(Value::as_str)?;
    if !uri.contains(":playlist:") {
        return None;
    }
    let id = id_from_uri(uri);
    if id.is_empty() {
        return None;
    }
    let name = data.get("name")?.as_str()?.to_string();
    let description = data
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let owner = data
        .pointer("/ownerV2/data/name")
        .or_else(|| data.pointer("/ownerV2/data/username"))
        .and_then(Value::as_str)
        .unwrap_or("Spotify")
        .to_string();
    let track_count = data
        .pointer("/content/totalCount")
        .or_else(|| data.get("totalCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cover_url = data
        .pointer("/images/items/0/sources/0/url")
        .or_else(|| data.pointer("/coverArt/sources/0/url"))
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

pub async fn fetch_profile(
    client: &Client,
    token: &str,
) -> AppResult<(Option<String>, Option<String>, Option<String>)> {
    // Primary: Pathfinder v2 `profileAttributes` (no api.spotify.com/v1 429!)
    if let Some(json) = pathfinder_query(
        client,
        token,
        "profileAttributes",
        serde_json::json!({}),
        None,
    )
    .await
    {
        if let Some(profile) = json.pointer("/data/me/profile") {
            let username = profile
                .get("username")
                .and_then(Value::as_str)
                .map(String::from);
            let display_name = profile
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| username.clone());
            let avatar_url = profile
                .pointer("/avatar/sources/0/url")
                .and_then(Value::as_str)
                .map(String::from);
            if display_name.is_some() || username.is_some() {
                return Ok((username, display_name, avatar_url));
            }
        }
    }

    // Fallback: Web API /v1/me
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
    // Primary: Pathfinder v2 `libraryV3` (no api.spotify.com/v1 429!)
    let vars = serde_json::json!({
        "filters": ["Playlists"],
        "order": null,
        "textFilter": "",
        "features": ["LIKED_SONGS", "YOUR_EPISODES_V2", "PRERELEASES", "EVENTS"],
        "limit": 50,
        "offset": 0,
        "flatten": false,
        "expandedFolders": [],
        "folderUri": null,
        "includeFoldersWhenFlattening": true
    });
    if let Some(json) = pathfinder_query(client, token, "libraryV3", vars, None).await {
        if let Some(items) = json
            .pointer("/data/me/libraryV3/items")
            .and_then(Value::as_array)
        {
            let playlists: Vec<SpotifyPlaylist> = items
                .iter()
                .filter_map(|entry| entry.pointer("/item/data").and_then(parse_pathfinder_playlist))
                .collect();
            return Ok(playlists);
        }
    }

    // Fallback: Web API /v1/me/playlists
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
    // Primary: Pathfinder v2 `fetchLibraryTracks`
    let vars = serde_json::json!({
        "offset": offset,
        "limit": limit
    });
    if let Some(json) = pathfinder_query(client, token, "fetchLibraryTracks", vars, None).await {
        if let Some(items) = json
            .pointer("/data/me/library/tracks/items")
            .and_then(Value::as_array)
        {
            let tracks: Vec<SpotifyTrack> = items
                .iter()
                .filter_map(|entry| {
                    entry
                        .pointer("/track/data")
                        .and_then(|d| parse_pathfinder_track(d, true))
                })
                .collect();
            return Ok(tracks);
        }
    }

    // Fallback: Web API /v1/me/tracks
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
    // Primary: Pathfinder v2 `fetchPlaylist`
    let vars = serde_json::json!({
        "uri": format!("spotify:playlist:{playlist_id}"),
        "offset": 0,
        "limit": 100,
        "enableWatchFeedEntrypoint": false
    });
    if let Some(json) = pathfinder_query(client, token, "fetchPlaylist", vars, None).await {
        if let Some(items) = json
            .pointer("/data/playlistV2/content/items")
            .and_then(Value::as_array)
        {
            let tracks: Vec<SpotifyTrack> = items
                .iter()
                .filter_map(|entry| {
                    entry
                        .pointer("/itemV2/data")
                        .and_then(|d| parse_pathfinder_track(d, false))
                })
                .collect();
            return Ok(tracks);
        }
    }

    // Fallback: Web API /v1/playlists/{id}/tracks
    let url = format!("{WEB_API_BASE}/playlists/{playlist_id}/tracks?limit=100");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;
    if !resp.status().is_success() {
        return Err(format_api_error("Failed to load playlist tracks", &resp));
    }

    let json: Value = resp.json().await?;
    let tracks: Vec<SpotifyTrack> = json
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("track").and_then(|t| parse_track(t, false)))
                .collect()
        })
        .unwrap_or_default();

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

pub async fn search_catalog(
    client: &Client,
    token: &str,
    query: &str,
) -> AppResult<SearchResults> {
    // Primary: Pathfinder v2 `searchDesktop` (bypasses api.spotify.com/v1 429!)
    let vars = serde_json::json!({
        "searchTerm": query.trim(),
        "offset": 0,
        "limit": 12,
        "numberOfTopResults": 5,
        "includeAudiobooks": false,
        "includeArtistHasConcertsField": false,
        "includePreReleases": false,
        "includeLocalConcertsField": false,
        "includeAuthors": false
    });
    if let Some(json) = pathfinder_query(client, token, "searchDesktop", vars, None).await {
        let tracks: Vec<SpotifyTrack> = json
            .pointer("/data/searchV2/tracksV2/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|entry| {
                        entry
                            .pointer("/item/data")
                            .and_then(|d| parse_pathfinder_track(d, false))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let playlists: Vec<SpotifyPlaylist> = json
            .pointer("/data/searchV2/playlists/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|entry| entry.get("data").and_then(parse_pathfinder_playlist))
                    .collect()
            })
            .unwrap_or_default();

        if !tracks.is_empty() || !playlists.is_empty() {
            return Ok(SearchResults { tracks, playlists });
        }
    }

    // Fallback: Web API /v1/search
    let encoded = urlencoding::encode(query.trim());
    let url = format!("{WEB_API_BASE}/search?q={encoded}&type=track,playlist&limit=12");
    let resp = spotify_send(client, Method::GET, &url, token, false).await?;
    if !resp.status().is_success() {
        return Err(format_api_error("Spotify search failed", &resp));
    }

    let json: Value = resp.json().await?;
    let tracks: Vec<SpotifyTrack> = json
        .get("tracks")
        .and_then(|t| t.get("items"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|t| parse_track(t, false)).collect())
        .unwrap_or_default();

    let playlists: Vec<SpotifyPlaylist> = json
        .get("playlists")
        .and_then(|p| p.get("items"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_playlist).collect())
        .unwrap_or_default();

    Ok(SearchResults { tracks, playlists })
}

/// Strip `<a href=...>` HTML tags and common entities returned in Spotify Pathfinder descriptions.
pub fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Fetch tracks for an Album card clicked on the Home page (with search fallback if Web API 429s).
pub async fn fetch_album_tracks(
    client: &Client,
    token: &str,
    album_id: &str,
    album_title: &str,
    artist_hint: &str,
    cover_url: Option<String>,
) -> AppResult<Vec<SpotifyTrack>> {
    let url = format!("{WEB_API_BASE}/albums/{album_id}/tracks?limit=50");
    if let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await {
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                let tracks: Vec<SpotifyTrack> = json
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|val| {
                                let id = val.get("id")?.as_str()?.to_string();
                                let name = val.get("name")?.as_str()?.to_string();
                                let artists = val
                                    .get("artists")
                                    .and_then(Value::as_array)
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|a| {
                                                a.get("name")
                                                    .and_then(Value::as_str)
                                                    .map(String::from)
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                let duration_ms =
                                    val.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
                                Some(SpotifyTrack {
                                    id,
                                    name,
                                    artists,
                                    album_name: album_title.to_string(),
                                    duration_ms,
                                    cover_url: cover_url.clone(),
                                    is_liked: false,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !tracks.is_empty() {
                    return Ok(tracks);
                }
            }
        }
    }

    let fallback_q = format!("{artist_hint} {album_title}");
    let res = search_catalog(client, token, fallback_q.trim()).await?;
    Ok(res.tracks)
}

#[derive(Debug, Clone, Default)]
struct RichSearchResults {
    tracks: Vec<SpotifyTrack>,
    playlists: Vec<SpotifyPlaylist>,
    albums: Vec<SpotifyAlbum>,
    artists: Vec<SpotifyArtist>,
}

fn parse_pathfinder_album(data: &Value) -> Option<SpotifyAlbum> {
    let uri = data.get("uri").and_then(Value::as_str)?;
    if !uri.contains(":album:") {
        return None;
    }
    let id = id_from_uri(uri);
    if id.is_empty() {
        return None;
    }
    let name = data.get("name")?.as_str()?.to_string();
    let artist = data
        .pointer("/artists/items/0/profile/name")
        .or_else(|| data.pointer("/artists/items/0/name"))
        .and_then(Value::as_str)
        .unwrap_or("Album")
        .to_string();
    let release_date = data
        .pointer("/date/year")
        .and_then(Value::as_i64)
        .map(|y| y.to_string())
        .or_else(|| {
            data.pointer("/date/isoString")
                .and_then(Value::as_str)
                .map(|s| s.chars().take(10).collect())
        })
        .unwrap_or_default();
    let cover_url = data
        .pointer("/coverArt/sources/0/url")
        .and_then(Value::as_str)
        .map(String::from);

    Some(SpotifyAlbum {
        id,
        name,
        artist,
        release_date,
        cover_url,
    })
}

fn parse_pathfinder_artist(data: &Value) -> Option<SpotifyArtist> {
    let uri = data.get("uri").and_then(Value::as_str)?;
    if !uri.contains(":artist:") {
        return None;
    }
    let id = id_from_uri(uri);
    if id.is_empty() {
        return None;
    }
    let name = data
        .pointer("/profile/name")
        .or_else(|| data.get("name"))
        .and_then(Value::as_str)?
        .to_string();
    let cover_url = data
        .pointer("/visuals/avatarImage/sources/0/url")
        .and_then(Value::as_str)
        .map(String::from);

    Some(SpotifyArtist {
        id,
        name,
        cover_url,
        genres: Vec::new(),
    })
}

async fn search_catalog_rich(client: &Client, token: &str, query: &str) -> RichSearchResults {
    let q = query.trim();
    if q.is_empty() {
        return RichSearchResults::default();
    }
    let vars = serde_json::json!({
        "searchTerm": q,
        "offset": 0,
        "limit": 12,
        "numberOfTopResults": 5,
        "includeAudiobooks": false,
        "includeArtistHasConcertsField": false,
        "includePreReleases": false,
        "includeLocalConcertsField": false,
        "includeAuthors": false
    });
    if let Some(json) = pathfinder_query(client, token, "searchDesktop", vars, None).await {
        let tracks = json
            .pointer("/data/searchV2/tracksV2/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|e| e.pointer("/item/data").and_then(|d| parse_pathfinder_track(d, false)))
                    .collect()
            })
            .unwrap_or_default();

        let playlists = json
            .pointer("/data/searchV2/playlists/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|e| e.get("data").and_then(parse_pathfinder_playlist))
                    .collect()
            })
            .unwrap_or_default();

        let albums = json
            .pointer("/data/searchV2/albumsV2/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|e| e.get("data").and_then(parse_pathfinder_album))
                    .collect()
            })
            .unwrap_or_default();

        let artists = json
            .pointer("/data/searchV2/artists/items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|e| e.get("data").and_then(parse_pathfinder_artist))
                    .collect()
            })
            .unwrap_or_default();

        return RichSearchResults {
            tracks,
            playlists,
            albums,
            artists,
        };
    }

    if let Ok(basic) = search_catalog(client, token, q).await {
        return RichSearchResults {
            tracks: basic.tracks,
            playlists: basic.playlists,
            albums: Vec::new(),
            artists: Vec::new(),
        };
    }
    RichSearchResults::default()
}

async fn fetch_spotify_recently_played(
    client: &Client,
    token: &str,
    limit: u32,
) -> Vec<SpotifyTrack> {
    let url = format!("{WEB_API_BASE}/me/player/recently-played?limit={limit}");
    let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(json) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    json.get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("track").and_then(|t| parse_track(t, false)))
                .filter(|t| seen.insert(t.id.clone()))
                .collect()
        })
        .unwrap_or_default()
}

async fn fetch_user_top_artists(client: &Client, token: &str, limit: u32) -> Vec<SpotifyArtist> {
    for range in ["short_term", "medium_term"] {
        let url = format!("{WEB_API_BASE}/me/top/artists?time_range={range}&limit={limit}");
        let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(json) = resp.json::<Value>().await else {
            continue;
        };
        let artists: Vec<SpotifyArtist> = json
            .get("items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|a| {
                        let id = a.get("id")?.as_str()?.to_string();
                        let name = a.get("name")?.as_str()?.to_string();
                        let cover_url = a
                            .get("images")
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.first())
                            .and_then(|img| img.get("url"))
                            .and_then(Value::as_str)
                            .map(String::from);
                        let genres = a
                            .get("genres")
                            .and_then(Value::as_array)
                            .map(|g| {
                                g.iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(SpotifyArtist {
                            id,
                            name,
                            cover_url,
                            genres,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !artists.is_empty() {
            return artists;
        }
    }
    Vec::new()
}

async fn fetch_user_top_tracks(client: &Client, token: &str, limit: u32) -> Vec<SpotifyTrack> {
    for range in ["short_term", "medium_term"] {
        let url = format!("{WEB_API_BASE}/me/top/tracks?time_range={range}&limit={limit}");
        let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(json) = resp.json::<Value>().await else {
            continue;
        };
        let tracks: Vec<SpotifyTrack> = json
            .get("items")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|t| parse_track(t, false)).collect())
            .unwrap_or_default();
        if !tracks.is_empty() {
            return tracks;
        }
    }
    Vec::new()
}

async fn fetch_new_releases(
    client: &Client,
    token: &str,
    market: &str,
    limit: u32,
) -> Vec<SpotifyAlbum> {
    let m = if market.trim().len() == 2 {
        market.trim().to_ascii_uppercase()
    } else {
        "US".to_string()
    };
    let url = format!("{WEB_API_BASE}/browse/new-releases?country={m}&limit={limit}");
    let Ok(resp) = spotify_send(client, Method::GET, &url, token, false).await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(json) = resp.json::<Value>().await else {
        return Vec::new();
    };
    json.pointer("/albums/items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|a| {
                    let id = a.get("id")?.as_str()?.to_string();
                    let name = a.get("name")?.as_str()?.to_string();
                    let artist = a
                        .pointer("/artists/0/name")
                        .and_then(Value::as_str)
                        .unwrap_or("New Release")
                        .to_string();
                    let release_date = a
                        .get("release_date")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let cover_url = a
                        .get("images")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|img| img.get("url"))
                        .and_then(Value::as_str)
                        .map(String::from);
                    Some(SpotifyAlbum {
                        id,
                        name,
                        artist,
                        release_date,
                        cover_url,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn track_to_home_card(t: &SpotifyTrack, badge: Option<&str>) -> HomeCard {
    HomeCard {
        id: t.id.clone(),
        kind: "track".to_string(),
        title: t.name.clone(),
        subtitle: if t.artists.is_empty() {
            "Track".to_string()
        } else {
            t.artists.join(", ")
        },
        cover_url: t.cover_url.clone(),
        badge: badge.map(String::from),
        album_name: if t.album_name.is_empty() {
            None
        } else {
            Some(t.album_name.clone())
        },
        duration_ms: if t.duration_ms > 0 {
            Some(t.duration_ms)
        } else {
            None
        },
    }
}

fn playlist_to_home_card(p: &SpotifyPlaylist, kind: &str, badge: Option<&str>) -> HomeCard {
    let sub = strip_html_tags(&p.description);
    HomeCard {
        id: p.id.clone(),
        kind: kind.to_string(),
        title: p.name.clone(),
        subtitle: if sub.is_empty() {
            format!("By {}", p.owner)
        } else {
            sub
        },
        cover_url: p.cover_url.clone(),
        badge: badge.map(String::from),
        album_name: None,
        duration_ms: None,
    }
}

fn album_to_home_card(a: &SpotifyAlbum, badge: Option<&str>) -> HomeCard {
    let subtitle = if a.release_date.is_empty() {
        a.artist.clone()
    } else {
        format!("{} · {}", a.release_date, a.artist)
    };
    HomeCard {
        id: a.id.clone(),
        kind: "album".to_string(),
        title: a.name.clone(),
        subtitle,
        cover_url: a.cover_url.clone(),
        badge: badge.map(String::from),
        album_name: Some(a.name.clone()),
        duration_ms: None,
    }
}

fn artist_to_home_card(a: &SpotifyArtist) -> HomeCard {
    let subtitle = if a.genres.is_empty() {
        "Artist".to_string()
    } else {
        a.genres
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ")
    };
    HomeCard {
        id: a.id.clone(),
        kind: "artist".to_string(),
        title: a.name.clone(),
        subtitle,
        cover_url: a.cover_url.clone(),
        badge: None,
        album_name: None,
        duration_ms: None,
    }
}

fn dedupe_cards(cards: Vec<HomeCard>) -> Vec<HomeCard> {
    let mut seen = HashSet::new();
    cards
        .into_iter()
        .filter(|c| seen.insert(format!("{}:{}", c.kind, c.id)))
        .collect()
}

fn rotate_slice<T: Clone>(items: &[T], seed: u64) -> Vec<T> {
    if items.len() <= 1 {
        return items.to_vec();
    }
    let shift = (seed as usize) % items.len();
    let mut out = Vec::with_capacity(items.len());
    out.extend_from_slice(&items[shift..]);
    out.extend_from_slice(&items[..shift]);
    out
}

fn infer_section_category(title: &str, items: &[HomeCard]) -> String {
    let lower = title.to_ascii_lowercase();
    if lower.contains("radio") {
        return "radio".to_string();
    }
    if lower.contains("mix") || lower.contains("made for") || lower.contains("more like") {
        return "mixes".to_string();
    }
    if lower.contains("release") || lower.contains("album") || lower.contains("more from") {
        return "albums".to_string();
    }
    if !items.is_empty() && items.iter().all(|c| c.kind == "artist") {
        return "artists".to_string();
    }
    if !items.is_empty() && items.iter().all(|c| c.kind == "playlist") {
        return "playlists".to_string();
    }
    if !items.is_empty() && items.iter().all(|c| c.kind == "album") {
        return "albums".to_string();
    }
    "music".to_string()
}

fn pick_mood_query(local_hour: u32, seed: u64) -> (&'static str, &'static str, &'static str) {
    let pool: &[(&str, &str, &str)] = if (5..12).contains(&local_hour) {
        &[
            ("Morning Coffee", "Good morning vibes", "Morning Coffee Acoustic"),
            ("Fresh Start", "Ease into the day", "Happy Morning Hits"),
            ("Sunny Pop", "Upbeat morning picks", "Feel Good Pop"),
        ]
    } else if (12..18).contains(&local_hour) {
        &[
            ("Focus & Flow", "Stay in the zone", "Deep Focus Instrumental"),
            ("Afternoon Energy", "Power through the day", "Upbeat Afternoon Vibes"),
            ("Workout Boost", "High energy tracks", "Beast Mode Workout"),
        ]
    } else if (18..22).contains(&local_hour) {
        &[
            ("Evening Unwind", "Wind down with style", "Evening Chill Vibes"),
            ("Golden Hour", "Smooth evening sounds", "Sunset Chill Beats"),
            ("Dinner & Groove", "Warm evening groove", "Soulful Evening Groove"),
        ]
    } else {
        &[
            ("Late Night Drive", "After-hours atmosphere", "Late Night Drive Synth"),
            ("Midnight Chill", "Soft beats for late hours", "Late Night Chill"),
            ("Lo-Fi & Dreamy", "Quiet night soundtrack", "Lo-Fi Sleep Beats"),
        ]
    };
    pool[(seed as usize) % pool.len()]
}

fn pick_era_query(seed: u64) -> (&'static str, &'static str) {
    let pool: &[(&str, &str)] = &[
        ("All Out 2020s", "All Out 2020s"),
        ("All Out 2010s", "All Out 2010s"),
        ("All Out 2000s", "All Out 2000s"),
        ("All Out 90s", "All Out 90s"),
        ("Throwback Hits", "Throwback Party Hits"),
    ];
    pool[(seed as usize) % pool.len()]
}

fn pick_hits_query(seed: u64) -> (&'static str, &'static str) {
    let pool: &[(&str, &str)] = &[
        ("Today's Top Hits", "Updated charts & trending tracks"),
        ("Top 50 Global", "Most streamed around the world"),
        ("Viral 50 Global", "Breaking out right now"),
        ("Pop Rising", "The next wave of pop hits"),
        ("Mega Hit Mix", "Non-stop chart favorites"),
    ];
    pool[(seed as usize) % pool.len()]
}

fn build_taste_artist_list(
    top_artists: &[SpotifyArtist],
    spotify_recent: &[SpotifyTrack],
    local_top_artists: &[String],
    local_recent: &[SpotifyTrack],
    liked_tracks: &[SpotifyTrack],
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |name: &str| {
        let clean = name.trim();
        if clean.is_empty() || clean.eq_ignore_ascii_case("unknown") || clean.eq_ignore_ascii_case("spotify") {
            return;
        }
        if seen.insert(clean.to_lowercase()) {
            out.push(clean.to_string());
        }
    };

    for a in top_artists {
        push(&a.name);
    }
    for name in local_top_artists {
        push(name);
    }
    for t in spotify_recent {
        if let Some(a) = t.artists.first() {
            push(a);
        }
    }
    for t in local_recent {
        if let Some(a) = t.artists.first() {
            push(a);
        }
    }
    for t in liked_tracks {
        if let Some(a) = t.artists.first() {
            push(a);
        }
    }
    out
}

fn parse_pathfinder_home_sections(json: &Value) -> Vec<HomeSection> {
    let raw_sections_opt = json
        .pointer("/data/home/sectionContainer/sections/items")
        .or_else(|| json.pointer("/data/homeV2/sectionContainer/sections/items"))
        .and_then(Value::as_array);

    let Some(raw_sections) = raw_sections_opt else {
        return Vec::new();
    };

    let mut sections = Vec::new();
    for sec in raw_sections {
        let title = sec
            .pointer("/data/title/text")
            .or_else(|| sec.pointer("/data/title/transformedLabel"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Made For You")
            .to_string();

        let lower_title = title.to_ascii_lowercase();
        if lower_title.contains("podcast")
            || lower_title.contains("audiobook")
            || lower_title.contains("episode")
        {
            continue;
        }

        let mut cards = Vec::new();
        if let Some(items) = sec.pointer("/sectionItems/items").and_then(Value::as_array) {
            for item in items {
                let Some(d) = item
                    .pointer("/content/data")
                    .or_else(|| item.get("content"))
                else {
                    continue;
                };
                let uri = d
                    .get("uri")
                    .or_else(|| item.get("uri"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let id = id_from_uri(uri);
                if id.is_empty()
                    || uri.contains(":episode:")
                    || uri.contains(":show:")
                    || uri.contains(":audiobook:")
                    || uri.contains(":chapter:")
                {
                    continue;
                }
                let kind = if uri.contains(":playlist:") {
                    "playlist"
                } else if uri.contains(":album:") {
                    "album"
                } else if uri.contains(":artist:") {
                    "artist"
                } else {
                    "track"
                };
                let card_title = d
                    .get("name")
                    .or_else(|| d.pointer("/profile/name"))
                    .and_then(Value::as_str)
                    .unwrap_or("Untitled")
                    .to_string();
                let raw_sub = if kind == "artist" {
                    "Artist"
                } else {
                    d.get("description")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            d.pointer("/artists/items/0/profile/name")
                                .and_then(Value::as_str)
                        })
                        .or_else(|| d.pointer("/ownerV2/data/name").and_then(Value::as_str))
                        .unwrap_or("Spotify")
                };
                let subtitle = {
                    let cleaned = strip_html_tags(raw_sub);
                    if cleaned.is_empty() {
                        "Spotify".to_string()
                    } else {
                        cleaned
                    }
                };
                let cover_url = d
                    .pointer("/images/items/0/sources/0/url")
                    .or_else(|| d.pointer("/coverArt/sources/0/url"))
                    .or_else(|| d.pointer("/visuals/avatarImage/sources/0/url"))
                    .or_else(|| d.pointer("/albumOfTrack/coverArt/sources/0/url"))
                    .and_then(Value::as_str)
                    .map(String::from);
                let badge = if kind == "playlist" && card_title.to_ascii_lowercase().contains("radio")
                {
                    Some("RADIO".to_string())
                } else if kind == "album" {
                    Some("ALBUM".to_string())
                } else {
                    None
                };

                cards.push(HomeCard {
                    id,
                    kind: kind.to_string(),
                    title: card_title,
                    subtitle,
                    cover_url,
                    badge,
                    album_name: None,
                    duration_ms: None,
                });
            }
        }

        let cards = dedupe_cards(cards);
        if !cards.is_empty() {
            let category = infer_section_category(&title, &cards);
            let eyebrow = if lower_title.contains("made for") {
                Some("Personalized mixes".to_string())
            } else if lower_title.contains("more like") {
                Some("Inspired by your listening".to_string())
            } else if lower_title.contains("radio") {
                Some("Non-stop mixes".to_string())
            } else if lower_title.contains("jump back") || lower_title.contains("recent") {
                Some("Pick up where you left off".to_string())
            } else {
                None
            };
            sections.push(HomeSection {
                title,
                eyebrow,
                category: Some(category),
                items: cards,
            });
        }
    }
    sections
}

fn push_section_unique(sections: &mut Vec<HomeSection>, mut sec: HomeSection) {
    sec.items = dedupe_cards(sec.items);
    if sec.items.is_empty() {
        return;
    }
    let key = sec.title.trim().to_lowercase();
    if sections
        .iter()
        .any(|existing| existing.title.trim().to_lowercase() == key)
    {
        return;
    }
    if sec.category.is_none() {
        sec.category = Some(infer_section_category(&sec.title, &sec.items));
    }
    sections.push(sec);
}

/// Fetches a genuinely dynamic, personalized Spotify-style Home feed:
/// 1. Attempts Spotify Pathfinder v2 `home` / `homeV2` (with live hash discovery).
/// 2. In parallel, gathers the user's real listening taste (Spotify recently played, top artists,
///    top tracks, Liked Songs, New Releases, and local Redpotify play history).
/// 3. Builds personalized, rotating shelves (Jump back in, Made For You, More like <Artist>,
///    New Releases, Popular Radio, More from <Artist>, Era/Mood mixes, dynamic Today's Biggest Hits,
///    Favorite Artists, and Recommended for You).
pub async fn fetch_home_feed(
    client: &Client,
    token: &str,
    endpoints: &SpotifyEndpointConfig,
    ctx: &HomeContext,
) -> AppResult<Vec<HomeSection>> {
    let seed = ctx.rotation_seed;
    let variables = serde_json::json!({
        "timeZone": "UTC",
        "sp_t": "",
        "facet": "",
        "sectionItemsLimit": 16
    });

    // Wave 1: live Pathfinder `home` + user's real Spotify taste + new releases in parallel
    let home_fut = async {
        if let Some(v) = pathfinder_query(client, token, "home", variables.clone(), None).await {
            return Some(v);
        }
        if let Some(v) = pathfinder_query(client, token, "homeV2", variables.clone(), None).await {
            return Some(v);
        }
        pathfinder_query(
            client,
            token,
            "home",
            variables,
            Some(&endpoints.pathfinder_home_hash),
        )
        .await
    };

    let (home_json_opt, spotify_recent, top_artists, top_tracks, liked_res, new_releases) = tokio::join!(
        home_fut,
        fetch_spotify_recently_played(client, token, 25),
        fetch_user_top_artists(client, token, 12),
        fetch_user_top_tracks(client, token, 18),
        fetch_liked_songs(client, token, 0, 25),
        fetch_new_releases(client, token, &ctx.market, 16)
    );
    let liked_tracks = liked_res.unwrap_or_default();

    let mut sections: Vec<HomeSection> = Vec::new();
    let mut known_track_ids: HashSet<String> = HashSet::new();
    for t in &ctx.local_recent_tracks {
        known_track_ids.insert(t.id.clone());
    }
    for t in &spotify_recent {
        known_track_ids.insert(t.id.clone());
    }

    // Build merged "Jump back in" (local plays first, then Spotify cross-device history)
    let mut jump_cards: Vec<HomeCard> = Vec::new();
    for t in ctx.local_recent_tracks.iter().take(12) {
        jump_cards.push(track_to_home_card(t, None));
    }
    for t in spotify_recent.iter().take(14) {
        jump_cards.push(track_to_home_card(t, None));
    }
    let jump_cards = dedupe_cards(jump_cards);
    if !jump_cards.is_empty() {
        push_section_unique(
            &mut sections,
            HomeSection {
                title: "Jump back in".to_string(),
                eyebrow: Some("Pick up where you left off".to_string()),
                category: Some("music".to_string()),
                items: jump_cards.into_iter().take(14).collect(),
            },
        );
    }

    // Merge real Pathfinder `home` sections (if available)
    if let Some(json) = home_json_opt {
        for sec in parse_pathfinder_home_sections(&json) {
            push_section_unique(&mut sections, sec);
        }
    }

    // Build personalized artist seeds from all taste signals
    let base_artists = build_taste_artist_list(
        &top_artists,
        &spotify_recent,
        &ctx.local_top_artists,
        &ctx.local_recent_tracks,
        &liked_tracks,
    );
    let rotated_artists = rotate_slice(&base_artists, seed);
    let seed_artist_1 = rotated_artists.first().cloned();
    let seed_artist_2 = rotated_artists.get(1).cloned().or_else(|| seed_artist_1.clone());
    let seed_artist_3 = rotated_artists.get(2).cloned().or_else(|| seed_artist_1.clone());

    let (hits_query, hits_eyebrow) = pick_hits_query(seed);
    let (era_title, era_query) = pick_era_query(seed);
    let (mood_title, mood_eyebrow, mood_query) = pick_mood_query(ctx.local_hour, seed);
    let year = chrono::Utc::now().format("%Y").to_string();
    let new_music_query = if new_releases.is_empty() {
        format!("New Music Friday {year}")
    } else {
        "New Music Friday".to_string()
    };

    let more_like_q = seed_artist_1
        .as_deref()
        .map(|a| format!("{a} mix"))
        .unwrap_or_else(|| "Discover Weekly Mix".to_string());
    let more_from_q = seed_artist_2
        .as_deref()
        .map(|a| a.to_string())
        .unwrap_or_else(|| "Top Pop Albums".to_string());
    let radio_q = seed_artist_3
        .as_deref()
        .map(|a| format!("{a} Radio"))
        .unwrap_or_else(|| "Popular Artist Radio".to_string());
    let discover_q = seed_artist_1
        .as_deref()
        .map(|a| format!("songs like {a}"))
        .unwrap_or_else(|| format!("trending music {year}"));

    // Wave 2: parallel Pathfinder `searchDesktop` enrichment (no api.spotify.com/v1 429!)
    let (res_mix, res_hits, res_era, res_mood, res_new, res_like, res_from, res_radio, res_disc) = tokio::join!(
        search_catalog_rich(client, token, "Daily Mix"),
        search_catalog_rich(client, token, hits_query),
        search_catalog_rich(client, token, era_query),
        search_catalog_rich(client, token, mood_query),
        search_catalog_rich(client, token, &new_music_query),
        search_catalog_rich(client, token, &more_like_q),
        search_catalog_rich(client, token, &more_from_q),
        search_catalog_rich(client, token, &radio_q),
        search_catalog_rich(client, token, &discover_q)
    );

    // Shelf: Made For You
    let made_for_eyebrow = ctx
        .display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|n| format!("Made for {n}"))
        .unwrap_or_else(|| "Personalized mixes".to_string());
    let mut made_for_cards: Vec<HomeCard> = res_mix
        .playlists
        .iter()
        .take(8)
        .map(|p| playlist_to_home_card(p, "playlist", Some("MIX")))
        .collect();
    if made_for_cards.len() < 8 {
        made_for_cards.extend(
            res_like
                .playlists
                .iter()
                .take(4)
                .map(|p| playlist_to_home_card(p, "playlist", Some("MIX"))),
        );
    }
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "Made For You".to_string(),
            eyebrow: Some(made_for_eyebrow),
            category: Some("mixes".to_string()),
            items: made_for_cards,
        },
    );

    // Shelf: Your Heavy Rotation (real Spotify top tracks)
    if !top_tracks.is_empty() {
        let rotated_top = rotate_slice(&top_tracks, seed);
        push_section_unique(
            &mut sections,
            HomeSection {
                title: "Your Heavy Rotation".to_string(),
                eyebrow: Some("On repeat right now".to_string()),
                category: Some("music".to_string()),
                items: rotated_top
                    .iter()
                    .take(12)
                    .map(|t| track_to_home_card(t, None))
                    .collect(),
            },
        );
    }

    // Shelf: New Releases (real /v1/browse/new-releases + Pathfinder fallback!)
    let mut new_cards: Vec<HomeCard> = new_releases
        .iter()
        .map(|a| album_to_home_card(a, Some("NEW")))
        .collect();
    if new_cards.len() < 6 {
        new_cards.extend(
            res_new
                .albums
                .iter()
                .take(8)
                .map(|a| album_to_home_card(a, Some("NEW"))),
        );
        new_cards.extend(
            res_new
                .tracks
                .iter()
                .take(8)
                .map(|t| track_to_home_card(t, Some("NEW"))),
        );
        new_cards.extend(
            res_new
                .playlists
                .iter()
                .take(3)
                .map(|p| playlist_to_home_card(p, "playlist", Some("NEW"))),
        );
    }
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "New Releases".to_string(),
            eyebrow: Some("Fresh music & new drops".to_string()),
            category: Some("albums".to_string()),
            items: new_cards.into_iter().take(14).collect(),
        },
    );

    // Shelf: More like <Artist>
    if let Some(ref artist) = seed_artist_1 {
        let mut like_cards: Vec<HomeCard> = Vec::new();
        for p in res_like.playlists.iter().take(6) {
            like_cards.push(playlist_to_home_card(p, "playlist", Some("MIX")));
        }
        for t in res_like
            .tracks
            .iter()
            .filter(|t| !known_track_ids.contains(&t.id))
            .take(8)
        {
            like_cards.push(track_to_home_card(t, None));
        }
        for a in res_like.artists.iter().take(3) {
            if !a.name.eq_ignore_ascii_case(artist) {
                like_cards.push(artist_to_home_card(a));
            }
        }
        push_section_unique(
            &mut sections,
            HomeSection {
                title: format!("More like {artist}"),
                eyebrow: Some(format!("Because you listen to {artist}")),
                category: Some("mixes".to_string()),
                items: like_cards.into_iter().take(14).collect(),
            },
        );
    }

    // Shelf: Popular Radio
    let mut radio_cards: Vec<HomeCard> = res_radio
        .playlists
        .iter()
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            n.contains("radio") || n.contains("mix") || n.contains("essentials")
        })
        .take(8)
        .map(|p| playlist_to_home_card(p, "playlist", Some("RADIO")))
        .collect();
    if radio_cards.len() < 4 {
        radio_cards.extend(
            res_radio
                .playlists
                .iter()
                .take(8)
                .map(|p| playlist_to_home_card(p, "playlist", Some("RADIO"))),
        );
    }
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "Popular Radio".to_string(),
            eyebrow: Some(
                seed_artist_3
                    .as_deref()
                    .map(|a| format!("Inspired by {a} & more"))
                    .unwrap_or_else(|| "Non-stop personalized stations".to_string()),
            ),
            category: Some("radio".to_string()),
            items: radio_cards.into_iter().take(12).collect(),
        },
    );

    // Shelf: More from <Artist> (albums & top tracks)
    if let Some(ref artist) = seed_artist_2 {
        let mut from_cards: Vec<HomeCard> = res_from
            .albums
            .iter()
            .take(6)
            .map(|a| album_to_home_card(a, Some("ALBUM")))
            .collect();
        from_cards.extend(
            res_from
                .tracks
                .iter()
                .take(8)
                .map(|t| track_to_home_card(t, None)),
        );
        push_section_unique(
            &mut sections,
            HomeSection {
                title: format!("More from {artist}"),
                eyebrow: Some("Albums, singles & essentials".to_string()),
                category: Some("albums".to_string()),
                items: from_cards.into_iter().take(12).collect(),
            },
        );
    }

    // Shelf: Today's Biggest Hits (dynamically rotated across charts/viral/rising!)
    let mut hits_cards: Vec<HomeCard> = rotate_slice(&res_hits.tracks, seed)
        .into_iter()
        .take(10)
        .map(|t| track_to_home_card(&t, None))
        .collect();
    hits_cards.extend(
        res_hits
            .playlists
            .iter()
            .take(4)
            .map(|p| playlist_to_home_card(p, "playlist", None)),
    );
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "Today's Biggest Hits".to_string(),
            eyebrow: Some(format!("{hits_query} · {hits_eyebrow}")),
            category: Some("music".to_string()),
            items: hits_cards,
        },
    );

    // Shelf: Rotating Era / Decade Mix (e.g. All Out 2020s)
    let mut era_cards: Vec<HomeCard> = res_era
        .playlists
        .iter()
        .take(5)
        .map(|p| playlist_to_home_card(p, "playlist", None))
        .collect();
    era_cards.extend(
        rotate_slice(&res_era.tracks, seed)
            .into_iter()
            .take(8)
            .map(|t| track_to_home_card(&t, None)),
    );
    push_section_unique(
        &mut sections,
        HomeSection {
            title: era_title.to_string(),
            eyebrow: Some("Throwbacks & era essentials".to_string()),
            category: Some("playlists".to_string()),
            items: era_cards,
        },
    );

    // Shelf: Time-of-Day Mood Shelf
    let mut mood_cards: Vec<HomeCard> = res_mood
        .playlists
        .iter()
        .take(6)
        .map(|p| playlist_to_home_card(p, "playlist", None))
        .collect();
    mood_cards.extend(
        rotate_slice(&res_mood.tracks, seed)
            .into_iter()
            .take(6)
            .map(|t| track_to_home_card(&t, None)),
    );
    push_section_unique(
        &mut sections,
        HomeSection {
            title: mood_title.to_string(),
            eyebrow: Some(mood_eyebrow.to_string()),
            category: Some("playlists".to_string()),
            items: mood_cards,
        },
    );

    // Shelf: Favorite Artists (circular cards)
    let mut artist_cards: Vec<HomeCard> = top_artists.iter().map(artist_to_home_card).collect();
    if artist_cards.len() < 4 {
        for a in res_from
            .artists
            .iter()
            .chain(res_like.artists.iter())
            .chain(res_hits.artists.iter())
        {
            artist_cards.push(artist_to_home_card(a));
        }
    }
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "Favorite Artists".to_string(),
            eyebrow: Some("Artists matching your taste".to_string()),
            category: Some("artists".to_string()),
            items: artist_cards.into_iter().take(12).collect(),
        },
    );

    // Shelf: Recommended for You (tracks NOT already recently played)
    let disc_cards: Vec<HomeCard> = rotate_slice(&res_disc.tracks, seed)
        .into_iter()
        .filter(|t| !known_track_ids.contains(&t.id))
        .take(12)
        .map(|t| track_to_home_card(&t, None))
        .collect();
    push_section_unique(
        &mut sections,
        HomeSection {
            title: "Recommended for You".to_string(),
            eyebrow: Some("Fresh picks based on what you play".to_string()),
            category: Some("music".to_string()),
            items: disc_cards,
        },
    );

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

    #[test]
    fn extracts_pathfinder_hashes_from_web_player_bundle() {
        let sample_js = r#"var a=new s.g("libraryV3","query","e25e473b160efdd4ababa7d98aa909ce0e5ab9c49c81f6d040da077a09e34ab3",null);var b=new s.g("home","query","53bcb064f6cd18c23f752bc324a791194d20df612d8e1239c735144ab0399ced",null);"#;
        let mut map = HashMap::new();
        extract_hashes_from_js(sample_js, &mut map);
        assert_eq!(
            map.get("libraryV3").map(String::as_str),
            Some("e25e473b160efdd4ababa7d98aa909ce0e5ab9c49c81f6d040da077a09e34ab3")
        );
        assert_eq!(
            map.get("home").map(String::as_str),
            Some("53bcb064f6cd18c23f752bc324a791194d20df612d8e1239c735144ab0399ced")
        );
    }

    #[test]
    fn rotates_and_builds_taste_seeds_cleanly() {
        let items = vec!["A", "B", "C", "D"];
        assert_eq!(rotate_slice(&items, 0), vec!["A", "B", "C", "D"]);
        assert_eq!(rotate_slice(&items, 1), vec!["B", "C", "D", "A"]);
        assert_eq!(rotate_slice(&items, 5), vec!["B", "C", "D", "A"]);

        let top = vec![SpotifyArtist {
            id: "1".into(),
            name: "The Weeknd".into(),
            cover_url: None,
            genres: vec![],
        }];
        let local_top = vec!["the weeknd".into(), "Daft Punk".into()];
        let seeds = build_taste_artist_list(&top, &[], &local_top, &[], &[]);
        assert_eq!(seeds, vec!["The Weeknd", "Daft Punk"]);

        let (era0, _) = pick_era_query(0);
        let (era1, _) = pick_era_query(1);
        assert_ne!(era0, era1);

        let (h0, _) = pick_hits_query(0);
        let (h1, _) = pick_hits_query(1);
        assert_ne!(h0, h1);
    }
}
