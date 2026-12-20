use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::{
    HomeCard, HomeSection, SearchResults, SpotifyPlaylist, SpotifyTrack,
};
use reqwest::{Client, Method, Response};
use serde_json::Value;
use std::collections::HashMap;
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
        let exact_prefix = format!("\"{op}\",\"query\",\"");
        if let Some(idx) = js.find(&exact_prefix) {
            let start = idx + exact_prefix.len();
            if start + 64 <= js.len() {
                let candidate = &js[start..start + 64];
                if is_sha256_hex(candidate) && js.as_bytes().get(start + 64) == Some(&b'"') {
                    out.insert(op.to_string(), candidate.to_string());
                    continue;
                }
            }
        }

        // Secondary scan only for unique operation names (skip generic short words like "home")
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
    urls.truncate(8);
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

/// Fetches Spotify Home Feed via Pathfinder v2 `home` (with live-resolved hash),
/// strips HTML from descriptions, and enriches with parallel Spotify-style shelves when needed.
pub async fn fetch_home_feed(
    client: &Client,
    token: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<Vec<HomeSection>> {
    let variables = serde_json::json!({
        "timeZone": "UTC",
        "sp_t": "",
        "facet": "",
        "sectionItemsLimit": 16
    });

    let json_opt = match pathfinder_query(client, token, "home", variables.clone(), None).await {
        Some(v) => Some(v),
        None => {
            pathfinder_query(
                client,
                token,
                "home",
                variables,
                Some(&endpoints.pathfinder_home_hash),
            )
            .await
        }
    };

    let mut sections = Vec::new();
    if let Some(json) = json_opt {
        let raw_sections_opt = json
            .pointer("/data/home/sectionContainer/sections/items")
            .or_else(|| json.pointer("/data/homeV2/sectionContainer/sections/items"))
            .and_then(Value::as_array);

        if let Some(raw_sections) = raw_sections_opt {
            for sec in raw_sections {
                let title = sec
                    .pointer("/data/title/text")
                    .or_else(|| sec.pointer("/data/title/transformedLabel"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Made For You")
                    .to_string();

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
                                .or_else(|| {
                                    d.pointer("/ownerV2/data/name").and_then(Value::as_str)
                                })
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

                        cards.push(HomeCard {
                            id,
                            kind: kind.to_string(),
                            title: card_title,
                            subtitle,
                            cover_url,
                        });
                    }
                }

                if !cards.is_empty() {
                    sections.push(HomeSection { title, items: cards });
                }
            }
        }
    }

    // If Pathfinder `home` returned fewer than 3 shelves, enrich Home in parallel with Spotify-style shelves
    if sections.len() < 3 {
        let (r_mix, r_hits, r_chill, r_persian) = tokio::join!(
            search_catalog(client, token, "Daily Mix"),
            search_catalog(client, token, "Today's Top Hits"),
            search_catalog(client, token, "Chill Vibes"),
            search_catalog(client, token, "Persian Hits")
        );

        let extra_shelves = [
            ("Made For You", r_mix, true),
            ("Today's Biggest Hits", r_hits, false),
            ("Chill & Late Night", r_chill, true),
            ("Persian & Regional Hits", r_persian, false),
        ];

        for (shelf_title, res_opt, playlists_first) in extra_shelves {
            if sections.iter().any(|s| s.title == shelf_title) {
                continue;
            }
            if let Ok(res) = res_opt {
                let mut cards: Vec<HomeCard> = Vec::new();
                if playlists_first {
                    for p in res.playlists.into_iter().take(6) {
                        let sub = strip_html_tags(&p.description);
                        cards.push(HomeCard {
                            id: p.id,
                            kind: "playlist".to_string(),
                            title: p.name,
                            subtitle: if sub.is_empty() {
                                format!("By {}", p.owner)
                            } else {
                                sub
                            },
                            cover_url: p.cover_url,
                        });
                    }
                    for t in res.tracks.into_iter().take(4) {
                        cards.push(HomeCard {
                            id: t.id,
                            kind: "track".to_string(),
                            title: t.name,
                            subtitle: t.artists.join(", "),
                            cover_url: t.cover_url,
                        });
                    }
                } else {
                    for t in res.tracks.into_iter().take(6) {
                        cards.push(HomeCard {
                            id: t.id,
                            kind: "track".to_string(),
                            title: t.name,
                            subtitle: t.artists.join(", "),
                            cover_url: t.cover_url,
                        });
                    }
                    for p in res.playlists.into_iter().take(4) {
                        let sub = strip_html_tags(&p.description);
                        cards.push(HomeCard {
                            id: p.id,
                            kind: "playlist".to_string(),
                            title: p.name,
                            subtitle: if sub.is_empty() {
                                format!("By {}", p.owner)
                            } else {
                                sub
                            },
                            cover_url: p.cover_url,
                        });
                    }
                }
                if !cards.is_empty() {
                    sections.push(HomeSection {
                        title: shelf_title.to_string(),
                        items: cards,
                    });
                }
            }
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

    #[test]
    fn extracts_pathfinder_hashes_from_web_player_bundle() {
        let sample_js = r#"var a=new s.g("libraryV3","query","e25e473b160efdd4ababa7d98aa909ce0e5ab9c49c81f6d040da077a09e34ab3",null);var b=new s.g("profileAttributes","query","53bcb064f6cd18c23f752bc324a791194d20df612d8e1239c735144ab0399ced",null);"#;
        let mut map = HashMap::new();
        extract_hashes_from_js(sample_js, &mut map);
        assert_eq!(
            map.get("libraryV3").map(String::as_str),
            Some("e25e473b160efdd4ababa7d98aa909ce0e5ab9c49c81f6d040da077a09e34ab3")
        );
        assert_eq!(
            map.get("profileAttributes").map(String::as_str),
            Some("53bcb064f6cd18c23f752bc324a791194d20df612d8e1239c735144ab0399ced")
        );
    }
}
