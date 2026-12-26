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
use crate::db::{Database, WindowState};
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, PhysicalPosition, PhysicalSize, Position, Size, WindowEvent};

pub struct AppState {
    pub db: Database,
    pub player: AudioPlayer,
    pub queue: Mutex<PlaybackQueue>,
    pub play_generation: AtomicU64,
}

fn persist_window_state(app: &tauri::AppHandle, window: &tauri::Window) {
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let state = app.state::<AppState>();
    let maximized = window.is_maximized().unwrap_or(false);
    let mut ws = state.db.load_window_state().unwrap_or(WindowState {
        width: 1220,
        height: 780,
        x: None,
        y: None,
        maximized: false,
    });
    ws.maximized = maximized;

    if !maximized {
        if let Ok(sz) = window.inner_size() {
            if sz.width >= 760 && sz.height >= 500 {
                ws.width = sz.width;
                ws.height = sz.height;
            }
        }
        if let Ok(pos) = window.outer_position() {
            if pos.x > -3000 && pos.y > -3000 && pos.x < 10000 && pos.y < 10000 {
                ws.x = Some(pos.x);
                ws.y = Some(pos.y);
            }
        }
    }
    let _ = state.db.save_window_state(&ws);
}

thread_local! {
    pub static SUPPRESS_PANIC_LOG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn install_crash_logger() {
    let log_path = app_data_dir().join("crash.log");
    std::panic::set_hook(Box::new(move |info| {
        if SUPPRESS_PANIC_LOG.with(|f| f.get()) {
            return;
        }
        if let Some(dir) = log_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let thread = std::thread::current();
        let line = format!(
            "[{}] panic in thread '{}': {}\n{}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            thread.name().unwrap_or("unnamed"),
            info,
            std::backtrace::Backtrace::force_capture()
        );
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    install_crash_logger();
    crate::audio::source::cleanup_corrupt_stream_cache();
    crate::audio::source::spawn_background_engine_warmup();
    let db_path = app_data_dir().join("redpotify.db");
    let db = Database::open(&db_path).expect("failed to initialize Redpotify SQLite database");

    tauri::Builder::default()
        .manage(AppState {
            db,
            player: AudioPlayer::new(),
            queue: Mutex::new(PlaybackQueue::default()),
            play_generation: AtomicU64::new(0),
        })
        .setup(|app| {
            // Restore saved window size, position, and maximized state from SQLite
            if let Some(main_win) = app.get_webview_window("main") {
                let state = app.state::<AppState>();
                if let Some(ws) = state.db.load_window_state() {
                    if ws.width >= 760 && ws.height >= 500 {
                        let _ = main_win
                            .set_size(Size::Physical(PhysicalSize::new(ws.width, ws.height)));
                    }
                    if let (Some(x), Some(y)) = (ws.x, ws.y) {
                        if x > -3000 && y > -3000 && x < 10000 && y < 10000 {
                            let _ = main_win
                                .set_position(Position::Physical(PhysicalPosition::new(x, y)));
                        }
                    }
                    if ws.maximized {
                        let _ = main_win.maximize();
                    }
                }
            }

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
            match event {
                WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                    persist_window_state(window.app_handle(), window);
                }
                WindowEvent::CloseRequested { api, .. } => {
                    persist_window_state(window.app_handle(), window);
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
                _ => {}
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
            commands::spotify_get_album_tracks,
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
            commands::clear_stream_cache,
            commands::get_stream_cached_ids,
            commands::diagnose_audio_engines,
            commands::get_audio_tools_info,
            commands::repair_audio_tools,
            commands::export_diagnostic_report,
            commands::spotify_get_cached_home,
            commands::spotify_get_home_meta,
            commands::spotify_dismiss_home_card,
            commands::spotify_hide_home_shelf,
            commands::spotify_reset_home_prefs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Redpotify");
}
