use crate::config::AppSettings;
use crate::error::AppResult;
use crate::lyrics::LyricsData;
use crate::spotify::models::{SpotifySession, SpotifyTrack};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct CacheStats {
    pub cached_tracks: u64,
    pub offline_downloads: u64,
    pub db_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedTrackMatch {
    pub spotify_id: String,
    pub provider: String,
    pub source_id: String,
    pub title: String,
    pub is_manual_override: bool,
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
                title TEXT NOT NULL DEFAULT '',
                is_manual_override INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS cached_lyrics (
                spotify_id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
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
        // Safely add title column if upgrading from Phase 1/2 schema
        let _ = conn.execute(
            "ALTER TABLE track_source_matches ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            [],
        );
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

    pub fn load_spotify_session(&self) -> AppResult<Option<SpotifySession>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = ?1",
                params!["spotify_session"],
                |row| row.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn save_spotify_session(&self, session: &SpotifySession) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let json = serde_json::to_string(session)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO kv_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params!["spotify_session", json, now],
        )?;
        Ok(())
    }

    pub fn clear_spotify_session(&self) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute(
            "DELETE FROM kv_settings WHERE key = ?1",
            params!["spotify_session"],
        )?;
        Ok(())
    }

    pub fn cache_tracks(&self, tracks: &[SpotifyTrack]) -> AppResult<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().expect("db lock poisoned");
        let tx = conn.transaction()?;
        let now = chrono::Utc::now().to_rfc3339();
        for t in tracks {
            let payload = serde_json::to_string(t)?;
            tx.execute(
                "INSERT INTO cached_tracks (spotify_id, title, artist, album, duration_ms, cover_url, payload_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(spotify_id) DO UPDATE SET
                   title = excluded.title,
                   artist = excluded.artist,
                   album = excluded.album,
                   duration_ms = excluded.duration_ms,
                   cover_url = excluded.cover_url,
                   payload_json = excluded.payload_json,
                   updated_at = excluded.updated_at",
                params![
                    t.id,
                    t.name,
                    t.artists.join(", "),
                    t.album_name,
                    t.duration_ms as i64,
                    t.cover_url,
                    payload,
                    now
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_track_match(&self, spotify_id: &str) -> AppResult<Option<SavedTrackMatch>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.query_row(
            "SELECT spotify_id, provider, source_id, title, is_manual_override
             FROM track_source_matches WHERE spotify_id = ?1",
            params![spotify_id],
            |row| {
                Ok(SavedTrackMatch {
                    spotify_id: row.get(0)?,
                    provider: row.get(1)?,
                    source_id: row.get(2)?,
                    title: row.get(3)?,
                    is_manual_override: row.get::<_, i64>(4)? != 0,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn save_track_match(&self, m: &SavedTrackMatch) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO track_source_matches (spotify_id, provider, source_id, title, is_manual_override, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(spotify_id) DO UPDATE SET
               provider = excluded.provider,
               source_id = excluded.source_id,
               title = excluded.title,
               is_manual_override = excluded.is_manual_override,
               updated_at = excluded.updated_at",
            params![
                m.spotify_id,
                m.provider,
                m.source_id,
                m.title,
                if m.is_manual_override { 1 } else { 0 },
                now
            ],
        )?;
        Ok(())
    }

    pub fn get_cached_lyrics(&self, spotify_id: &str) -> AppResult<Option<LyricsData>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM cached_lyrics WHERE spotify_id = ?1",
                params![spotify_id],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    pub fn save_cached_lyrics(&self, spotify_id: &str, data: &LyricsData) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let json = serde_json::to_string(data)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO cached_lyrics (spotify_id, payload_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(spotify_id) DO UPDATE SET payload_json = excluded.payload_json, updated_at = excluded.updated_at",
            params![spotify_id, json, now],
        )?;
        Ok(())
    }

    pub fn cache_stats(&self) -> AppResult<CacheStats> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let cached_tracks: u64 =
            conn.query_row("SELECT COUNT(*) FROM cached_tracks", [], |row| row.get(0))?;
        let offline_downloads: u64 =
            conn.query_row("SELECT COUNT(*) FROM offline_downloads", [], |row| row.get(0))?;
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
        conn.execute("DELETE FROM cached_lyrics", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AudioQuality, ProxyConfig, ProxyMode};

    #[test]
    fn settings_and_match_roundtrip() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let settings = AppSettings {
            low_spec_mode: true,
            audio_quality: AudioQuality::Lossless,
            proxy: ProxyConfig {
                mode: ProxyMode::Manual,
                port: 7890,
                ..Default::default()
            },
            ..Default::default()
        };
        db.save_settings(&settings).expect("save settings");
        assert_eq!(db.load_settings().expect("load"), settings);

        let m = SavedTrackMatch {
            spotify_id: "sp_1".to_string(),
            provider: "piped".to_string(),
            source_id: "dQw4w9WgXcQ".to_string(),
            title: "Official Audio".to_string(),
            is_manual_override: true,
        };
        db.save_track_match(&m).expect("save match");
        assert_eq!(db.get_track_match("sp_1").expect("get"), Some(m));
    }
}
