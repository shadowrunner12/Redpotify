use crate::audio::eq::EqSettings;
use crate::audio::player::PlaybackState;
use crate::audio::queue::{QueueSnapshot, RepeatMode};
use crate::audio::source::{
    build_full_diagnostic_report, clear_stream_cache_dir, download_verified_audio_to_dir,
    fast_resolve_youtube_id, get_audio_tools_status, install_or_repair_audio_tools, is_decodable,
    is_fast_playable_header, is_valid_youtube_video_id, mime_to_ext, run_audio_diagnostics,
    search_candidates, start_live_ytdlp_stream, AudioCandidate, AudioToolsStatus, EngineDiagnostic,
};
use crate::config::{app_data_dir, AppSettings};
use crate::db::{CacheStats, SavedTrackMatch};
use crate::downloads::{build_download_path, OfflineDownload};
use crate::error::{AppError, AppResult};
use crate::lyrics::{fetch_lrclib_lyrics, LyricsData};
use crate::network::{get_shared_http_client, test_connection, ProxyTarget, ProxyTestResult};
use crate::spotify::auth::{exchange_sp_dc_for_token, is_token_expired};
use crate::spotify::client::{
    fetch_album_tracks, fetch_home_feed, fetch_liked_songs, fetch_playlist_tracks, fetch_profile,
    fetch_user_playlists, search_catalog, toggle_like_track,
};
use crate::spotify::models::{
    HomeCard, HomeContext, HomeMeta, HomePrefs, HomeSection, SearchResults, SpotifyAuthStatus,
    SpotifyPlaylist, SpotifySession, SpotifyTrack,
};
use crate::updater::{check_github_release, download_installer, UpdateInfo};
use crate::AppState;
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager, State, Url, WebviewUrl, WebviewWindowBuilder};

static PRECACHE_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
}

async fn ensure_valid_session(
    state: &AppState,
) -> AppResult<(reqwest::Client, SpotifySession, AppSettings)> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::Spotify)?;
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

fn find_cached_track_file(cache_dir: &Path, spotify_id: &str) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(cache_dir).ok()?;
    let prefix = format!("{spotify_id}_");
    for entry in entries.flatten() {
        let p = entry.path();
        let matches = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| {
                n.starts_with(&prefix)
                    && !n.ends_with(".part")
                    && !n.ends_with(".ytdl")
                    && !n.contains("_ytdlp_t")
                    && !n.contains("_stream_t")
                    && !n.contains("_raw_t")
                    && !n.contains("-Frag")
            })
            .unwrap_or(false);
        if matches {
            if is_fast_playable_header(&p) {
                return Some(p);
            }
            let _ = std::fs::remove_file(&p);
        }
    }
    None
}

fn spawn_background_next_precache(state: &AppState, current_id: &str) {
    let my_precache_gen = PRECACHE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let next_track = state
        .queue
        .lock()
        .ok()
        .and_then(|q| q.peek_next_track())
        .filter(|t| t.id != current_id);
    let Some(next) = next_track else {
        return;
    };
    if state
        .db
        .get_offline_download(&next.id)
        .ok()
        .flatten()
        .map(|d| std::path::Path::new(&d.file_path).exists())
        .unwrap_or(false)
    {
        return;
    }
    let Ok(settings) = state.db.load_settings() else {
        return;
    };
    if !settings.gapless_playback {
        return;
    }
    let saved_id = state
        .db
        .get_track_match(&next.id)
        .ok()
        .flatten()
        .map(|m| m.source_id)
        .filter(|id| is_valid_youtube_video_id(id));

    tokio::spawn(async move {
        // Short 1.5s head-start so the active live stream grabs initial bandwidth burst first;
        // if the user skips to another song before then, PRECACHE_GEN cancels this stale prefetch.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if PRECACHE_GEN.load(Ordering::SeqCst) != my_precache_gen {
            return;
        }
        let cache_dir = app_data_dir().join("stream_cache");
        if find_cached_track_file(&cache_dir, &next.id).is_some() {
            return;
        }
        let Ok(client) = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource) else {
            return;
        };
        let sid = match saved_id {
            Some(id) => id,
            None => fast_resolve_youtube_id(&client, &next)
                .await
                .map(|c| c.source_id)
                .unwrap_or_default(),
        };
        if PRECACHE_GEN.load(Ordering::SeqCst) != my_precache_gen {
            return;
        }
        if let Ok((_, path, _)) = download_verified_audio_to_dir(
            &client,
            &next,
            &sid,
            &next.name,
            &settings.audio_quality,
            &settings.proxy,
            &cache_dir,
            &next.id,
        )
        .await
        {
            let _ = crate::cache::enforce_dir_size_limit(
                &cache_dir,
                settings.cache_limit_mb,
                Some(path.as_path()),
            );
        }
    });
}

async fn stream_track_into_player(
    state: &AppState,
    raw_track: &SpotifyTrack,
) -> AppResult<PlaybackState> {
    let my_gen = state.play_generation.fetch_add(1, Ordering::SeqCst) + 1;
    // Immediately stop previous audio & terminate any active streaming subprocesses (< 1 ms)
    state.player.stop_for_track_switch();

    // Enrich partial Home card tracks (duration_ms == 0) from SQLite track/recently_played cache
    let track = if raw_track.duration_ms == 0 {
        state
            .db
            .get_cached_track(&raw_track.id)
            .unwrap_or_else(|| raw_track.clone())
    } else {
        raw_track.clone()
    };

    // 1. Offline-first playback: instant 0ms disk playback
    if let Ok(Some(dl)) = state.db.get_offline_download(&track.id) {
        let local_path = std::path::PathBuf::from(&dl.file_path);
        if local_path.exists() && is_decodable(&local_path) {
            if state.play_generation.load(Ordering::SeqCst) == my_gen {
                let label = format!("Offline · {}", dl.quality);
                state.player.load_file(local_path, track.duration_ms, label)?;
                let _ = state.db.record_recently_played(&track);
                spawn_background_next_precache(state, &track.id);
            }
            return Ok(state.player.state());
        }
    }

    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;

    let cache_dir = app_data_dir().join("stream_cache");
    std::fs::create_dir_all(&cache_dir)?;

    // 2. Cached playback: instant 0ms disk playback if already streamed/pre-cached
    if let Some(cached_path) = find_cached_track_file(&cache_dir, &track.id) {
        if state.play_generation.load(Ordering::SeqCst) == my_gen {
            let label = format!("Cached · {}", track.name);
            if state
                .player
                .load_file(cached_path.clone(), track.duration_ms, label)
                .is_ok()
            {
                let _ = state.db.record_recently_played(&track);
                spawn_background_next_precache(state, &track.id);
                return Ok(state.player.state());
            }
            let _ = std::fs::remove_file(&cached_path);
        } else {
            return Ok(state.player.state());
        }
    }

    // 3. Real-time Live Streaming (`yt-dlp` growing file -> `ffmpeg` -> `rodio`)
    let mut saved_match = state.db.get_track_match(&track.id)?;
    if let Some(ref saved) = saved_match {
        if !is_valid_youtube_video_id(&saved.source_id) {
            let _ = state.db.delete_auto_track_match(&track.id);
            saved_match = None;
        }
    }
    let mut fresh_candidate: Option<AudioCandidate> = None;

    let source_id = if let Some(ref saved) = saved_match {
        saved.source_id.clone()
    } else if let Some(best) = fast_resolve_youtube_id(&client, &track).await {
        let id = best.source_id.clone();
        fresh_candidate = Some(best);
        id
    } else {
        String::new()
    };

    if state.play_generation.load(Ordering::SeqCst) != my_gen {
        return Ok(state.player.state());
    }

    let mut stream_res = start_live_ytdlp_stream(
        &client,
        &track,
        &source_id,
        &settings.proxy,
        &cache_dir,
        settings.cache_limit_mb,
    )
    .await;

    // If a previously auto-saved source_id failed, evict it and retry inline via ytsearch1
    if stream_res.is_err() {
        if let Some(ref saved) = saved_match {
            if !saved.is_manual_override
                && state.play_generation.load(Ordering::SeqCst) == my_gen
            {
                let _ = state.db.delete_auto_track_match(&track.id);
                stream_res = start_live_ytdlp_stream(
                    &client,
                    &track,
                    "",
                    &settings.proxy,
                    &cache_dir,
                    settings.cache_limit_mb,
                )
                .await;
            }
        }
    }

    let (pcm_buf, label) = match stream_res {
        Ok(ok) => ok,
        Err(err) => {
            if state.play_generation.load(Ordering::SeqCst) == my_gen {
                state.player.set_loading(false);
            }
            return Err(err);
        }
    };

    if state.play_generation.load(Ordering::SeqCst) != my_gen {
        pcm_buf.abort_and_kill();
        return Ok(state.player.state());
    }

    if let Some(best) = fresh_candidate {
        let _ = state.db.save_track_match(&SavedTrackMatch {
            spotify_id: track.id.clone(),
            provider: best.provider,
            source_id: best.source_id,
            title: best.title,
            is_manual_override: false,
        });
    }

    if let Err(err) = state.player.load_stream(pcm_buf, track.duration_ms, label) {
        state.player.set_loading(false);
        return Err(err);
    }

    let _ = state.db.record_recently_played(&track);
    spawn_background_next_precache(state, &track.id);
    Ok(state.player.state())
}

// ---------- Settings & System Commands ----------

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
    let cache_dir = app_data_dir().join("stream_cache");
    if cache_dir.exists() {
        let _ = std::fs::remove_dir_all(&cache_dir);
    }
    state.db.clear_metadata_cache()
}

// ---------- Spotify Auth & Metadata Commands ----------

#[tauri::command]
pub async fn open_spotify_login_window(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    if let Some(win) = app.get_webview_window("spotify-login") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let settings = state.db.load_settings()?;
    let url = Url::parse(
        "https://accounts.spotify.com/en/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
    )
    .map_err(|e| AppError::Config(e.to_string()))?;

    let mut builder = WebviewWindowBuilder::new(&app, "spotify-login", WebviewUrl::External(url))
        .title("Sign in to Spotify — Redpotify")
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .inner_size(520.0, 740.0)
        .center();

    if let Some(proxy_str) = settings.proxy.webview_proxy_url() {
        if let Ok(proxy_url) = Url::parse(&proxy_str) {
            builder = builder.proxy_url(proxy_url);
        }
    }

    builder
        .build()
        .map_err(|e| AppError::Config(format!("Failed to open Spotify login window: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn close_spotify_login_window(app: AppHandle) -> AppResult<()> {
    if let Some(win) = app.get_webview_window("spotify-login") {
        let _ = win.close();
    }
    Ok(())
}

/// Automatically inspects WebView2 cookies (including HttpOnly sp_dc) on a blocking thread
/// so users never have to open DevTools or copy cookies manually.
#[tauri::command]
pub async fn spotify_try_capture_login_cookie(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<Option<SpotifyAuthStatus>> {
    let Some(win) = app.get_webview_window("spotify-login") else {
        return Ok(None);
    };

    let win_clone = win.clone();
    let sp_dc_opt = tokio::task::spawn_blocking(move || {
        for raw_url in ["https://open.spotify.com/", "https://accounts.spotify.com/"] {
            if let Ok(u) = Url::parse(raw_url) {
                if let Ok(cookies) = win_clone.cookies_for_url(u) {
                    if let Some(c) = cookies.into_iter().find(|c| c.name() == "sp_dc") {
                        let val = c.value().to_string();
                        if val.len() >= 16 {
                            return Some(val);
                        }
                    }
                }
            }
        }
        None
    })
    .await
    .map_err(|e| AppError::Config(format!("Cookie capture task error: {e}")))?;

    let Some(sp_dc) = sp_dc_opt else {
        return Ok(None);
    };

    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::Spotify)?;
    let mut session = exchange_sp_dc_for_token(&client, &sp_dc, &settings.spotify_endpoints).await?;
    if let Ok((uid, name, avatar)) = fetch_profile(&client, &session.access_token).await {
        session.user_id = uid;
        session.display_name = name;
        session.avatar_url = avatar;
    }
    state.db.save_spotify_session(&session)?;
    let _ = win.close();

    Ok(Some(SpotifyAuthStatus {
        logged_in: true,
        user_id: session.user_id,
        display_name: session.display_name,
        avatar_url: session.avatar_url,
    }))
}

#[tauri::command]
pub async fn spotify_login_with_cookie(
    state: State<'_, AppState>,
    sp_dc: String,
) -> AppResult<SpotifyAuthStatus> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::Spotify)?;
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
pub async fn spotify_auth_status(state: State<'_, AppState>) -> AppResult<SpotifyAuthStatus> {
    match state.db.load_spotify_session()? {
        Some(mut s) => {
            if s.display_name.is_none() || s.user_id.is_none() {
                if let Ok((client, session, _)) = ensure_valid_session(&state).await {
                    if let Ok((uid, name, avatar)) = fetch_profile(&client, &session.access_token).await {
                        s.user_id = uid;
                        s.display_name = name;
                        s.avatar_url = avatar;
                        let _ = state.db.save_spotify_session(&s);
                    }
                }
            }
            Ok(SpotifyAuthStatus {
                logged_in: true,
                user_id: s.user_id,
                display_name: s.display_name,
                avatar_url: s.avatar_url,
            })
        }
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

fn build_recently_played_shelf(state: &AppState) -> Option<HomeSection> {
    let recent = state.db.get_recently_played(14);
    if recent.is_empty() {
        return None;
    }
    Some(HomeSection {
        title: "Jump back in".to_string(),
        eyebrow: Some("Pick up where you left off".to_string()),
        category: Some("music".to_string()),
        items: recent
            .into_iter()
            .map(|t| HomeCard {
                id: t.id,
                kind: "track".to_string(),
                title: t.name,
                subtitle: t.artists.join(", "),
                cover_url: t.cover_url,
                badge: None,
                album_name: if t.album_name.is_empty() {
                    None
                } else {
                    Some(t.album_name)
                },
                duration_ms: if t.duration_ms > 0 {
                    Some(t.duration_ms)
                } else {
                    None
                },
            })
            .collect(),
    })
}

fn apply_home_prefs_filter(sections: Vec<HomeSection>, prefs: &HomePrefs) -> Vec<HomeSection> {
    if prefs.dismissed_cards.is_empty() && prefs.hidden_shelves.is_empty() {
        return sections;
    }
    let dismissed: std::collections::HashSet<&str> =
        prefs.dismissed_cards.iter().map(String::as_str).collect();
    let hidden: std::collections::HashSet<String> = prefs
        .hidden_shelves
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect();
    sections
        .into_iter()
        .filter(|sec| !hidden.contains(&sec.title.trim().to_lowercase()))
        .map(|mut sec| {
            sec.items.retain(|card| {
                let key = format!("{}:{}", card.kind, card.id);
                !dismissed.contains(key.as_str())
            });
            sec
        })
        .filter(|sec| !sec.items.is_empty())
        .collect()
}

fn compute_home_rotation_seed(shuffle_seed: u64) -> (u64, u32) {
    use chrono::Timelike;
    use chrono::Datelike;
    let now = chrono::Local::now();
    let day = now.ordinal() as u64;
    let hour = now.hour();
    let slot = (hour / 4) as u64;
    (day.wrapping_mul(6).wrapping_add(slot).wrapping_add(shuffle_seed), hour)
}

#[tauri::command]
pub fn spotify_get_home_meta(state: State<'_, AppState>) -> HomeMeta {
    let (_, updated_at) = state.db.load_cached_home_with_ts();
    let prefs = state.db.load_home_prefs();
    HomeMeta { updated_at, prefs }
}

#[tauri::command]
pub fn spotify_dismiss_home_card(state: State<'_, AppState>, card_key: String) -> AppResult<HomePrefs> {
    let mut prefs = state.db.load_home_prefs();
    if !card_key.trim().is_empty() && !prefs.dismissed_cards.contains(&card_key) {
        prefs.dismissed_cards.push(card_key);
        if prefs.dismissed_cards.len() > 200 {
            prefs.dismissed_cards.remove(0);
        }
        state.db.save_home_prefs(&prefs)?;
    }
    Ok(prefs)
}

#[tauri::command]
pub fn spotify_hide_home_shelf(state: State<'_, AppState>, title: String) -> AppResult<HomePrefs> {
    let mut prefs = state.db.load_home_prefs();
    let clean = title.trim().to_string();
    if !clean.is_empty() && !prefs.hidden_shelves.iter().any(|s| s.eq_ignore_ascii_case(&clean)) {
        prefs.hidden_shelves.push(clean);
        state.db.save_home_prefs(&prefs)?;
    }
    Ok(prefs)
}

#[tauri::command]
pub fn spotify_reset_home_prefs(state: State<'_, AppState>) -> AppResult<HomePrefs> {
    let mut prefs = state.db.load_home_prefs();
    prefs.dismissed_cards.clear();
    prefs.hidden_shelves.clear();
    state.db.save_home_prefs(&prefs)?;
    Ok(prefs)
}

#[tauri::command]
pub fn spotify_get_cached_home(state: State<'_, AppState>) -> Vec<HomeSection> {
    let prefs = state.db.load_home_prefs();
    let mut sections = state.db.load_cached_home();
    if let Some(recent_shelf) = build_recently_played_shelf(&state) {
        sections.retain(|s| s.title != "Recently Played" && s.title != "Jump back in");
        sections.insert(0, recent_shelf);
    }
    apply_home_prefs_filter(sections, &prefs)
}

#[tauri::command]
pub async fn spotify_get_home(
    state: State<'_, AppState>,
    shuffle: Option<bool>,
) -> AppResult<Vec<HomeSection>> {
    let (client, session, settings) = ensure_valid_session(&state).await?;
    let mut prefs = state.db.load_home_prefs();
    if shuffle.unwrap_or(false) {
        prefs.shuffle_seed = prefs.shuffle_seed.wrapping_add(1);
        let _ = state.db.save_home_prefs(&prefs);
    }
    let (rotation_seed, local_hour) = compute_home_rotation_seed(prefs.shuffle_seed);
    let ctx = HomeContext {
        display_name: session.display_name.clone(),
        market: settings.spotify_endpoints.market.clone(),
        local_recent_tracks: state.db.get_recently_played(20),
        local_top_artists: state.db.get_top_local_artists(10),
        rotation_seed,
        local_hour,
    };

    let mut sections = match fetch_home_feed(
        &client,
        &session.access_token,
        &settings.spotify_endpoints,
        &ctx,
    )
    .await
    {
        Ok(live) if !live.is_empty() => {
            let _ = state.db.save_cached_home(&live);
            live
        }
        Ok(_) => state.db.load_cached_home(),
        Err(err) => {
            let cached = state.db.load_cached_home();
            if cached.is_empty() {
                return Err(err);
            }
            cached
        }
    };

    if !sections.iter().any(|s| s.title == "Jump back in") {
        if let Some(recent_shelf) = build_recently_played_shelf(&state) {
            sections.retain(|s| s.title != "Recently Played");
            sections.insert(0, recent_shelf);
        }
    }
    Ok(apply_home_prefs_filter(sections, &prefs))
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
pub async fn spotify_get_album_tracks(
    state: State<'_, AppState>,
    album_id: String,
    album_title: String,
    artist_hint: String,
    cover_url: Option<String>,
) -> AppResult<Vec<SpotifyTrack>> {
    let (client, session, _) = ensure_valid_session(&state).await?;
    let tracks = fetch_album_tracks(
        &client,
        &session.access_token,
        &album_id,
        &album_title,
        &artist_hint,
        cover_url,
    )
    .await?;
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

// ---------- Phase 3: Playback, Queue, EQ, Alternative Match & Lyrics ----------

#[tauri::command]
pub async fn player_play_track(
    state: State<'_, AppState>,
    track: SpotifyTrack,
    context_tracks: Option<Vec<SpotifyTrack>>,
) -> AppResult<PlaybackState> {
    {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        if let Some(list) = context_tracks {
            let start = list.iter().position(|t| t.id == track.id).unwrap_or(0);
            q.set_queue(list, start);
        } else {
            q.set_queue(vec![track.clone()], 0);
        }
    }
    stream_track_into_player(&state, &track).await
}

#[tauri::command]
pub fn player_toggle_play(state: State<'_, AppState>) -> AppResult<PlaybackState> {
    let st = state.player.state();
    if st.is_playing {
        state.player.pause()?;
    } else {
        state.player.play()?;
    }
    Ok(state.player.state())
}

#[tauri::command]
pub async fn player_next(state: State<'_, AppState>) -> AppResult<Option<SpotifyTrack>> {
    let next = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.next_track()
    };
    if let Some(track) = next.clone() {
        stream_track_into_player(&state, &track).await?;
    } else {
        state.player.stop()?;
    }
    Ok(next)
}

#[tauri::command]
pub async fn player_prev(state: State<'_, AppState>) -> AppResult<Option<SpotifyTrack>> {
    let prev = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.prev_track()
    };
    if let Some(track) = prev.clone() {
        stream_track_into_player(&state, &track).await?;
    }
    Ok(prev)
}

#[tauri::command]
pub fn player_seek(state: State<'_, AppState>, position_ms: u64) -> AppResult<()> {
    state.player.seek_ms(position_ms)
}

#[tauri::command]
pub fn player_set_volume(state: State<'_, AppState>, volume: f32) -> AppResult<()> {
    state.player.set_volume(volume)
}

#[tauri::command]
pub fn player_get_state(state: State<'_, AppState>) -> PlaybackState {
    state.player.state()
}

#[tauri::command]
pub fn queue_get(state: State<'_, AppState>) -> QueueSnapshot {
    state.queue.lock().expect("queue lock poisoned").snapshot()
}

#[tauri::command]
pub fn queue_add(state: State<'_, AppState>, track: SpotifyTrack) -> QueueSnapshot {
    let (snap, cur_id) = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.add_to_queue(track);
        (q.snapshot(), q.current_track().map(|t| t.id.clone()))
    };
    if let Some(id) = cur_id {
        spawn_background_next_precache(&state, &id);
    }
    snap
}

#[tauri::command]
pub fn queue_remove(state: State<'_, AppState>, index: usize) -> QueueSnapshot {
    let (snap, cur_id) = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.remove_at(index);
        (q.snapshot(), q.current_track().map(|t| t.id.clone()))
    };
    if let Some(id) = cur_id {
        spawn_background_next_precache(&state, &id);
    }
    snap
}

#[tauri::command]
pub fn queue_set_shuffle(state: State<'_, AppState>, enabled: bool) -> QueueSnapshot {
    let (snap, cur_id) = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.set_shuffle(enabled);
        (q.snapshot(), q.current_track().map(|t| t.id.clone()))
    };
    if let Some(id) = cur_id {
        spawn_background_next_precache(&state, &id);
    }
    snap
}

#[tauri::command]
pub fn queue_cycle_repeat(state: State<'_, AppState>) -> RepeatMode {
    let (mode, cur_id) = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        (q.cycle_repeat(), q.current_track().map(|t| t.id.clone()))
    };
    if let Some(id) = cur_id {
        spawn_background_next_precache(&state, &id);
    }
    mode
}

#[tauri::command]
pub async fn queue_jump(state: State<'_, AppState>, index: usize) -> AppResult<Option<SpotifyTrack>> {
    let track = {
        let mut q = state.queue.lock().expect("queue lock poisoned");
        q.jump_to_index(index)
    };
    if let Some(t) = track.clone() {
        stream_track_into_player(&state, &t).await?;
    }
    Ok(track)
}

#[tauri::command]
pub fn eq_get(state: State<'_, AppState>) -> EqSettings {
    state.player.get_eq()
}

#[tauri::command]
pub fn eq_set(state: State<'_, AppState>, eq: EqSettings) -> EqSettings {
    state.player.set_eq(&eq);
    state.player.get_eq()
}

#[tauri::command]
pub async fn audio_search_alternatives(
    state: State<'_, AppState>,
    track: SpotifyTrack,
) -> AppResult<Vec<AudioCandidate>> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;
    search_candidates(&client, &track, &settings.proxy).await
}

#[tauri::command]
pub async fn audio_select_alternative(
    state: State<'_, AppState>,
    track: SpotifyTrack,
    candidate: AudioCandidate,
) -> AppResult<PlaybackState> {
    let cache_dir = app_data_dir().join("stream_cache");
    if let Ok(entries) = std::fs::read_dir(&cache_dir) {
        let prefix = format!("{}_", track.id);
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(&prefix))
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    state.db.save_track_match(&SavedTrackMatch {
        spotify_id: track.id.clone(),
        provider: candidate.provider,
        source_id: candidate.source_id,
        title: candidate.title,
        is_manual_override: true,
    })?;
    stream_track_into_player(&state, &track).await
}

#[tauri::command]
pub async fn lyrics_get(
    state: State<'_, AppState>,
    track: SpotifyTrack,
) -> AppResult<Option<LyricsData>> {
    if let Some(cached) = state.db.get_cached_lyrics(&track.id)? {
        return Ok(Some(cached));
    }
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;
    let artist = track.artists.first().map(String::as_str).unwrap_or("");
    let fetched =
        fetch_lrclib_lyrics(&client, &track.name, artist, &track.album_name, track.duration_ms)
            .await?;
    if let Some(ref data) = fetched {
        let _ = state.db.save_cached_lyrics(&track.id, data);
    }
    Ok(fetched)
}


// ---------- Phase 4: Offline Downloads Manager ----------

#[tauri::command]
pub async fn download_track(
    state: State<'_, AppState>,
    track: SpotifyTrack,
) -> AppResult<OfflineDownload> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;

    let mut fresh_candidate: Option<AudioCandidate> = None;
    let (source_id, source_title) = if let Some(saved) = state.db.get_track_match(&track.id)? {
        (saved.source_id, saved.title)
    } else if let Ok(candidates) = search_candidates(&client, &track, &settings.proxy).await {
        if let Some(best) = candidates.first().cloned() {
            let pair = (best.source_id.clone(), best.title.clone());
            fresh_candidate = Some(best);
            pair
        } else {
            (String::new(), track.name.clone())
        }
    } else {
        (String::new(), track.name.clone())
    };

    let download_dir = if settings.download_dir.trim().is_empty() {
        app_data_dir().join("Downloads")
    } else {
        std::path::PathBuf::from(&settings.download_dir)
    };
    std::fs::create_dir_all(&download_dir)?;

    let (resolved, downloaded_path, size_bytes) = download_verified_audio_to_dir(
        &client,
        &track,
        &source_id,
        &source_title,
        &settings.audio_quality,
        &settings.proxy,
        &download_dir,
        &track.id,
    )
    .await?;

    if let Some(best) = fresh_candidate {
        let _ = state.db.save_track_match(&SavedTrackMatch {
            spotify_id: track.id.clone(),
            provider: best.provider,
            source_id: best.source_id,
            title: best.title,
            is_manual_override: false,
        });
    }

    let ext = mime_to_ext(&resolved.mime_type);
    let target_path = build_download_path(&download_dir, &track, ext);
    if downloaded_path != target_path {
        let _ = std::fs::remove_file(&target_path);
        std::fs::rename(&downloaded_path, &target_path)?;
    }

    let record = OfflineDownload {
        spotify_id: track.id.clone(),
        title: track.name.clone(),
        artists: track.artists.clone(),
        album_name: track.album_name.clone(),
        duration_ms: track.duration_ms,
        cover_url: track.cover_url.clone(),
        file_path: target_path.to_string_lossy().to_string(),
        quality: format!("{:?}", settings.audio_quality).to_lowercase(),
        size_bytes,
        downloaded_at: chrono::Utc::now().to_rfc3339(),
    };

    state.db.save_offline_download(&record)?;
    Ok(record)
}

#[tauri::command]
pub fn downloads_list(state: State<'_, AppState>) -> AppResult<Vec<OfflineDownload>> {
    state.db.list_offline_downloads()
}

#[tauri::command]
pub fn download_delete(state: State<'_, AppState>, spotify_id: String) -> AppResult<()> {
    if let Some(path) = state.db.delete_offline_download(&spotify_id)? {
        let p = std::path::PathBuf::from(path);
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn downloads_open_folder(state: State<'_, AppState>) -> AppResult<()> {
    let settings = state.db.load_settings()?;
    let dir = if settings.download_dir.trim().is_empty() {
        app_data_dir().join("Downloads")
    } else {
        std::path::PathBuf::from(&settings.download_dir)
    };
    std::fs::create_dir_all(&dir)?;

    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
    Ok(())
}


// ---------- v1.1.0: Auto-Updater Commands ----------

#[tauri::command]
pub async fn check_for_updates(state: State<'_, AppState>) -> AppResult<UpdateInfo> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::Spotify)?;
    check_github_release(&client, env!("CARGO_PKG_VERSION")).await
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    asset_name: String,
) -> AppResult<()> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::Spotify)?;
    let installer_path = download_installer(&client, &download_url, &asset_name).await?;

    #[cfg(target_os = "windows")]
    {
        let lower = asset_name.to_lowercase();
        if lower.ends_with(".msi") {
            let _ = std::process::Command::new("msiexec")
                .args(["/i", &installer_path.to_string_lossy(), "/passive"])
                .spawn();
        } else {
            let _ = std::process::Command::new(&installer_path).spawn();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = installer_path;
    }

    app.exit(0);
    Ok(())
}

// ---------- Stream Cache, Audio Tools Repair & Diagnostics ----------

#[tauri::command]
pub fn get_stream_cached_ids() -> Vec<String> {
    let cache_dir = app_data_dir().join("stream_cache");
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.ends_with(".part")
            || fname.ends_with(".ytdl")
            || fname.contains("_ytdlp_t")
            || fname.contains("_stream_t")
            || fname.contains("_raw_t")
            || fname.contains("-Frag")
        {
            continue;
        }
        if let Some((id, _)) = fname.split_once("_yt.") {
            if is_fast_playable_header(&p) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

#[tauri::command]
pub fn clear_stream_cache() -> AppResult<u64> {
    clear_stream_cache_dir()
}

#[tauri::command]
pub async fn diagnose_audio_engines(state: State<'_, AppState>) -> AppResult<Vec<EngineDiagnostic>> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;
    Ok(run_audio_diagnostics(&client, &settings.proxy, &settings.audio_quality).await)
}

#[tauri::command]
pub fn get_audio_tools_info(state: State<'_, AppState>) -> AppResult<AudioToolsStatus> {
    let settings = state.db.load_settings()?;
    Ok(get_audio_tools_status(&settings.proxy))
}

#[tauri::command]
pub async fn repair_audio_tools(state: State<'_, AppState>) -> AppResult<AudioToolsStatus> {
    let settings = state.db.load_settings()?;
    let client = get_shared_http_client(&settings.proxy, ProxyTarget::AudioSource)?;
    Ok(install_or_repair_audio_tools(&client, &settings.proxy).await)
}

#[tauri::command]
pub fn export_diagnostic_report(
    state: State<'_, AppState>,
    diag_results: Option<Vec<EngineDiagnostic>>,
) -> AppResult<String> {
    let settings = state.db.load_settings()?;
    Ok(build_full_diagnostic_report(
        &settings.proxy,
        &diag_results.unwrap_or_default(),
    ))
}
