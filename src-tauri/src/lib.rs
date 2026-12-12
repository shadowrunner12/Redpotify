pub mod audio;
pub mod cache;
pub mod commands;
pub mod config;
pub mod db;
pub mod downloads;
pub mod error;
pub mod lyrics;
pub mod network;
pub mod spotify;
pub mod updater;

use crate::audio::player::AudioPlayer;
use crate::audio::queue::PlaybackQueue;
use crate::config::app_data_dir;
use crate::db::Database;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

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
        .setup(|app| {
            let show_item = MenuItem::with_id(app, "show", "Show Redpotify", true, None::<&str>)?;
            let toggle_item =
                MenuItem::with_id(app, "play_pause", "Play / Pause", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Redpotify", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &toggle_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("Redpotify")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "play_pause" => {
                        let state = app.state::<AppState>();
                        let st = state.player.state();
                        if st.is_playing {
                            let _ = state.player.pause();
                        } else {
                            let _ = state.player.play();
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let minimize = window
                    .app_handle()
                    .state::<AppState>()
                    .db
                    .load_settings()
                    .map(|s| s.minimize_to_tray)
                    .unwrap_or(false);
                if minimize {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::test_proxy_connection,
            commands::get_app_info,
            commands::get_cache_stats,
            commands::clear_cache,
            commands::open_spotify_login_window,
            commands::close_spotify_login_window,
            commands::spotify_try_capture_login_cookie,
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
            commands::download_track,
            commands::downloads_list,
            commands::download_delete,
            commands::downloads_open_folder,
            commands::check_for_updates,
            commands::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Redpotify");
}
