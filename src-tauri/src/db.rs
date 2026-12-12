use crate::config::AppSettings;
use crate::error::AppResult;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct CacheStats {
    pub cached_tracks: u64,
    pub offline_downloads: u64,
    pub db_size_bytes: u64,
}

pub struct Database {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Database {
    pub fn open(db_path: &Path) -> AppResult<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        let db = Self {
            conn: Mutex::new(conn),
            path: db_path.to_path_buf(),
        };
        db.migrate()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
            path: PathBuf::from(":memory:"),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS cached_tracks (
                spotify_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album TEXT,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                cover_url TEXT,
                payload_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS track_source_matches (
                spotify_id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                source_id TEXT NOT NULL,
                is_manual_override INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS offline_downloads (
                spotify_id TEXT PRIMARY KEY,
                file_path TEXT NOT NULL,
                quality TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                downloaded_at TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn load_settings(&self) -> AppResult<AppSettings> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = ?1",
                params!["app_settings"],
                |row| row.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let json = serde_json::to_string(settings)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO kv_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params!["app_settings", json, now],
        )?;
        Ok(())
    }

    pub fn cache_stats(&self) -> AppResult<CacheStats> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let cached_tracks: u64 = conn.query_row(
            "SELECT COUNT(*) FROM cached_tracks",
            [],
            |row| row.get(0),
        )?;
        let offline_downloads: u64 = conn.query_row(
            "SELECT COUNT(*) FROM offline_downloads",
            [],
            |row| row.get(0),
        )?;
        let db_size_bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);

        Ok(CacheStats {
            cached_tracks,
            offline_downloads,
            db_size_bytes,
        })
    }

    pub fn clear_metadata_cache(&self) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute("DELETE FROM cached_tracks", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AudioQuality, ProxyMode};

    #[test]
    fn settings_roundtrip_in_sqlite() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let settings = AppSettings {
            low_spec_mode: true,
            audio_quality: AudioQuality::Lossless,
            proxy: crate::config::ProxyConfig {
                mode: ProxyMode::Manual,
                port: 7890,
                ..Default::default()
            },
            ..Default::default()
        };

        db.save_settings(&settings).expect("save settings");
        let loaded = db.load_settings().expect("load settings");
        assert_eq!(loaded, settings);
    }

    #[test]
    fn cache_stats_defaults_to_zero() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let stats = db.cache_stats().expect("stats");
        assert_eq!(stats.cached_tracks, 0);
        assert_eq!(stats.offline_downloads, 0);
    }
}
