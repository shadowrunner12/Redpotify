pub mod audio;
pub mod commands;
pub mod config;
pub mod db;
pub mod error;
pub mod lyrics;
pub mod network;
pub mod spotify;

use crate::audio::player::AudioPlayer;
use crate::audio::queue::PlaybackQueue;
use crate::config::app_data_dir;
use crate::db::Database;
use std::sync::Mutex;

pub struct AppState {
    pub db: Database,
    pub player: AudioPlayer,
    pub queue: Mutex<PlaybackQueue>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let db_path = app_data_dir().join("redpotify.db");
    let db = Database::open(&db_path).expect("failed to initialize Redpotify SQLite database");

    tauri::Builder::default()
        .manage(AppState {
            db,
            player: AudioPlayer::new(),
            queue: Mutex::new(PlaybackQueue::default()),
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::test_proxy_connection,
            commands::get_app_info,
            commands::get_cache_stats,
            commands::clear_cache,
            commands::open_spotify_login_window,
            commands::spotify_login_with_cookie,
            commands::spotify_auth_status,
            commands::spotify_logout,
            commands::spotify_get_home,
            commands::spotify_get_playlists,
            commands::spotify_get_liked_songs,
            commands::spotify_get_playlist_tracks,
            commands::spotify_toggle_like,
            commands::spotify_search,
            commands::player_play_track,
            commands::player_toggle_play,
            commands::player_next,
            commands::player_prev,
            commands::player_seek,
            commands::player_set_volume,
            commands::player_get_state,
            commands::queue_get,
            commands::queue_add,
            commands::queue_remove,
            commands::queue_set_shuffle,
            commands::queue_cycle_repeat,
            commands::queue_jump,
            commands::eq_get,
            commands::eq_set,
            commands::audio_search_alternatives,
            commands::audio_select_alternative,
            commands::lyrics_get,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Redpotify");
}
