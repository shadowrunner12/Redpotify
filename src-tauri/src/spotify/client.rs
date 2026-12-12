use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::{
    HomeCard, HomeSection, SearchResults, SpotifyPlaylist, SpotifyTrack,
};
use reqwest::Client;
use serde_json::Value;

const WEB_API_BASE: &str = "https://api.spotify.com/v1";

pub async fn fetch_profile(
    client: &Client,
    token: &str,
) -> AppResult<(Option<String>, Option<String>, Option<String>)> {
    let resp = client
        .get(format!("{WEB_API_BASE}/me"))
        .bearer_auth(token)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Failed to load profile (HTTP {})",
            resp.status().as_u16()
        )));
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
    let resp = client
        .get(format!("{WEB_API_BASE}/me/playlists?limit=50"))
        .bearer_auth(token)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Failed to load playlists (HTTP {})",
            resp.status().as_u16()
        )));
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
    let resp = client
        .get(format!(
            "{WEB_API_BASE}/me/tracks?offset={offset}&limit={limit}"
        ))
        .bearer_auth(token)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Failed to load Liked Songs (HTTP {})",
            resp.status().as_u16()
        )));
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
    let resp = client
        .get(format!(
            "{WEB_API_BASE}/playlists/{playlist_id}/tracks?limit=100"
        ))
        .bearer_auth(token)
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Failed to load playlist tracks (HTTP {})",
            resp.status().as_u16()
        )));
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
    let req = if like {
        client.put(&url)
    } else {
        client.delete(&url)
    };
    let resp = req.bearer_auth(token).header("Content-Length", "0").send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Failed to update Liked Songs (HTTP {})",
            resp.status().as_u16()
        )));
    }
    Ok(())
}

async fn mark_liked_status(client: &Client, token: &str, tracks: &mut [SpotifyTrack]) {
    for chunk in tracks.chunks_mut(50) {
        let ids: Vec<&str> = chunk.iter().map(|t| t.id.as_str()).collect();
        let url = format!("{WEB_API_BASE}/me/tracks/contains?ids={}", ids.join(","));
        if let Ok(resp) = client.get(&url).bearer_auth(token).send().await {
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
    let resp = client.get(&url).bearer_auth(token).send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "Spotify search failed (HTTP {})",
            resp.status().as_u16()
        )));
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

/// Fetches Spotify Home Feed: tries Pathfinder GraphQL first, then falls back cleanly to Web API shelves.
pub async fn fetch_home_feed(
    client: &Client,
    token: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<Vec<HomeSection>> {
    // Attempt 1: Spotify Pathfinder GraphQL Home endpoint (same mechanism as Spotube plugin)
    if let Ok(sections) = try_pathfinder_home(client, token, endpoints).await {
        if !sections.is_empty() {
            return Ok(sections);
        }
    }

    // Fallback: Build rich Spotify-style Home shelves from Web API (Recently Played, Top Tracks, Your Playlists)
    let mut sections = Vec::new();

    if let Ok(playlists) = fetch_user_playlists(client, token).await {
        if !playlists.is_empty() {
            sections.push(HomeSection {
                title: "Your Playlists".to_string(),
                items: playlists
                    .into_iter()
                    .take(8)
                    .map(|p| HomeCard {
                        id: p.id,
                        kind: "playlist".to_string(),
                        title: p.name,
                        subtitle: format!("{} · {} tracks", p.owner, p.track_count),
                        cover_url: p.cover_url,
                    })
                    .collect(),
            });
        }
    }

    if let Ok(resp) = client
        .get(format!("{WEB_API_BASE}/me/player/recently-played?limit=8"))
        .bearer_auth(token)
        .send()
        .await
    {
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

    if let Ok(resp) = client
        .get(format!("{WEB_API_BASE}/me/top/tracks?limit=8&time_range=short_term"))
        .bearer_auth(token)
        .send()
        .await
    {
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

    let resp = client
        .get(&url)
        .bearer_auth(token)
        .header("app-platform", "WebPlayer")
        .send()
        .await?;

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
