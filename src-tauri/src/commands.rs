use crate::config::{app_data_dir, AppSettings};
use crate::db::CacheStats;
use crate::error::AppResult;
use crate::network::{test_connection, ProxyTestResult};
use crate::AppState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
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
