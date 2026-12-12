use crate::config::AppSettings;
use crate::error::AppResult;
use crate::spotify::models::{SpotifySession, SpotifyTrack};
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
        conn.execute("DELETE FROM kv_settings WHERE key = ?1", params!["spotify_session"])?;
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AudioQuality, ProxyConfig, ProxyMode};

    #[test]
    fn settings_roundtrip_in_sqlite() {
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
        let loaded = db.load_settings().expect("load settings");
        assert_eq!(loaded, settings);
    }

    #[test]
    fn session_and_track_cache_roundtrip() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let session = SpotifySession {
            sp_dc: "test_cookie_value".to_string(),
            access_token: "token_abc".to_string(),
            expires_at_ms: 9_999_999_999_999,
            user_id: Some("u1".to_string()),
            display_name: Some("Tester".to_string()),
            avatar_url: None,
        };
        db.save_spotify_session(&session).expect("save session");
        assert_eq!(db.load_spotify_session().expect("load"), Some(session));

        let track = SpotifyTrack {
            id: "trk1".to_string(),
            name: "Red Song".to_string(),
            artists: vec!["Artist A".to_string()],
            album_name: "Album X".to_string(),
            duration_ms: 210_000,
            cover_url: None,
            is_liked: true,
        };
        db.cache_tracks(&[track]).expect("cache track");
        assert_eq!(db.cache_stats().expect("stats").cached_tracks, 1);

        db.clear_spotify_session().expect("clear session");
        assert_eq!(db.load_spotify_session().expect("load"), None);
    }
}
