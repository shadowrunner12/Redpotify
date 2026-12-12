use crate::config::{app_data_dir, AppSettings};
use crate::db::CacheStats;
use crate::error::{AppError, AppResult};
use crate::network::{build_http_client, test_connection, ProxyTarget, ProxyTestResult};
use crate::spotify::auth::{exchange_sp_dc_for_token, is_token_expired};
use crate::spotify::client::{
    fetch_home_feed, fetch_liked_songs, fetch_playlist_tracks, fetch_profile, fetch_user_playlists,
    search_catalog, toggle_like_track,
};
use crate::spotify::models::{
    HomeSection, SearchResults, SpotifyAuthStatus, SpotifyPlaylist, SpotifySession, SpotifyTrack,
};
use crate::AppState;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, Url, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
}

async fn ensure_valid_session(state: &AppState) -> AppResult<(reqwest::Client, SpotifySession, AppSettings)> {
    let settings = state.db.load_settings()?;
    let client = build_http_client(&settings.proxy, ProxyTarget::Spotify)?;
    let mut session = state
        .db
        .load_spotify_session()?
        .ok_or_else(|| AppError::Auth("Not signed in to Spotify.".to_string()))?;

    if is_token_expired(&session) {
        let mut refreshed =
            exchange_sp_dc_for_token(&client, &session.sp_dc, &settings.spotify_endpoints).await?;
        refreshed.user_id = session.user_id.clone();
        refreshed.display_name = session.display_name.clone();
        refreshed.avatar_url = session.avatar_url.clone();
        state.db.save_spotify_session(&refreshed)?;
        session = refreshed;
    }

    Ok((client, session, settings))
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppResult<AppSettings> {
    state.db.load_settings()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> AppResult<AppSettings> {
    state.db.save_settings(&settings)?;
    Ok(settings)
}

#[tauri::command]
pub async fn test_proxy_connection(
    state: State<'_, AppState>,
    target_url: String,
) -> AppResult<ProxyTestResult> {
    let settings = state.db.load_settings()?;
    Ok(test_connection(&settings.proxy, &target_url).await)
}

#[tauri::command]
pub fn get_app_info() -> AppInfo {
    AppInfo {
        name: "Redpotify".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        data_dir: app_data_dir().to_string_lossy().to_string(),
    }
}

#[tauri::command]
pub fn get_cache_stats(state: State<'_, AppState>) -> AppResult<CacheStats> {
    state.db.cache_stats()
}

#[tauri::command]
pub fn clear_cache(state: State<'_, AppState>) -> AppResult<()> {
    state.db.clear_metadata_cache()
}

// ---------- Phase 2: Spotify Auth & Sync Commands ----------

#[tauri::command]
pub fn open_spotify_login_window(app: AppHandle) -> AppResult<()> {
    if let Some(win) = app.get_webview_window("spotify-login") {
        let _ = win.set_focus();
        return Ok(());
    }
    let url = Url::parse("https://accounts.spotify.com/en/login?continue=https%3A%2F%2Fopen.spotify.com%2F")
        .map_err(|e| AppError::Config(e.to_string()))?;

    WebviewWindowBuilder::new(&app, "spotify-login", WebviewUrl::External(url))
        .title("Sign in to Spotify — Redpotify")
        .inner_size(520.0, 720.0)
        .center()
        .build()
        .map_err(|e| AppError::Config(format!("Failed to open Spotify login window: {e}")))?;
    Ok(())
}

#[tauri::command]
pub async fn spotify_login_with_cookie(
    state: State<'_, AppState>,
    sp_dc: String,
) -> AppResult<SpotifyAuthStatus> {
    let settings = state.db.load_settings()?;
    let client = build_http_client(&settings.proxy, ProxyTarget::Spotify)?;
    let mut session = exchange_sp_dc_for_token(&client, &sp_dc, &settings.spotify_endpoints).await?;

    if let Ok((uid, name, avatar)) = fetch_profile(&client, &session.access_token).await {
        session.user_id = uid;
        session.display_name = name;
        session.avatar_url = avatar;
    }

    state.db.save_spotify_session(&session)?;

    Ok(SpotifyAuthStatus {
        logged_in: true,
        user_id: session.user_id,
        display_name: session.display_name,
        avatar_url: session.avatar_url,
    })
}

#[tauri::command]
pub fn spotify_auth_status(state: State<'_, AppState>) -> AppResult<SpotifyAuthStatus> {
    match state.db.load_spotify_session()? {
        Some(s) => Ok(SpotifyAuthStatus {
            logged_in: true,
            user_id: s.user_id,
            display_name: s.display_name,
            avatar_url: s.avatar_url,
        }),
        None => Ok(SpotifyAuthStatus {
            logged_in: false,
            user_id: None,
            display_name: None,
            avatar_url: None,
        }),
    }
}

#[tauri::command]
pub fn spotify_logout(state: State<'_, AppState>) -> AppResult<()> {
    state.db.clear_spotify_session()
}

#[tauri::command]
pub async fn spotify_get_home(state: State<'_, AppState>) -> AppResult<Vec<HomeSection>> {
    let (client, session, settings) = ensure_valid_session(&state).await?;
    fetch_home_feed(&client, &session.access_token, &settings.spotify_endpoints).await
}

#[tauri::command]
pub async fn spotify_get_playlists(state: State<'_, AppState>) -> AppResult<Vec<SpotifyPlaylist>> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    fetch_user_playlists(&client, &session.access_token).await
}

#[tauri::command]
pub async fn spotify_get_liked_songs(
    state: State<'_, AppState>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> AppResult<Vec<SpotifyTrack>> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    let tracks = fetch_liked_songs(
        &client,
        &session.access_token,
        offset.unwrap_or(0),
        limit.unwrap_or(50),
    )
    .await?;
    let _ = state.db.cache_tracks(&tracks);
    Ok(tracks)
}

#[tauri::command]
pub async fn spotify_get_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: String,
) -> AppResult<Vec<SpotifyTrack>> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    let tracks = fetch_playlist_tracks(&client, &session.access_token, &playlist_id).await?;
    let _ = state.db.cache_tracks(&tracks);
    Ok(tracks)
}

#[tauri::command]
pub async fn spotify_toggle_like(
    state: State<'_, AppState>,
    track_id: String,
    like: bool,
) -> AppResult<bool> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    toggle_like_track(&client, &session.access_token, &track_id, like).await?;
    Ok(like)
}

#[tauri::command]
pub async fn spotify_search(
    state: State<'_, AppState>,
    query: String,
) -> AppResult<SearchResults> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    let results = search_catalog(&client, &session.access_token, &query).await?;
    let _ = state.db.cache_tracks(&results.tracks);
    Ok(results)
}
