pub mod commands;
pub mod config;
pub mod db;
pub mod error;
pub mod network;
pub mod spotify;

use crate::config::app_data_dir;
use crate::db::Database;

pub struct AppState {
    pub db: Database,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let db_path = app_data_dir().join("redpotify.db");
    let db = Database::open(&db_path).expect("failed to initialize Redpotify SQLite database");

    tauri::Builder::default()
        .manage(AppState { db })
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running Redpotify");
}
