use crate::config::AppSettings;
use crate::downloads::OfflineDownload;
use crate::error::AppResult;
use crate::lyrics::LyricsData;
use crate::spotify::models::{HomePrefs, HomeSection, SpotifySession, SpotifyTrack};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
}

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
                title TEXT NOT NULL DEFAULT '',
                artists_json TEXT NOT NULL DEFAULT '[]',
                album_name TEXT NOT NULL DEFAULT '',
                duration_ms INTEGER NOT NULL DEFAULT 0,
                cover_url TEXT,
                file_path TEXT NOT NULL,
                quality TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                downloaded_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS recently_played (
                spotify_id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                played_at TEXT NOT NULL
            );
            ",
        )?;
        let _ = conn.execute(
            "ALTER TABLE track_source_matches ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE offline_downloads ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE offline_downloads ADD COLUMN artists_json TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE offline_downloads ADD COLUMN album_name TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE offline_downloads ADD COLUMN duration_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE offline_downloads ADD COLUMN cover_url TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE recently_played ADD COLUMN play_count INTEGER NOT NULL DEFAULT 1",
            [],
        );
        Ok(())
    }

    pub fn load_window_state(&self) -> Option<WindowState> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = 'window_state'",
                [],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        raw.and_then(|s| serde_json::from_str::<WindowState>(&s).ok())
    }

    pub fn save_window_state(&self, ws: &WindowState) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let payload = serde_json::to_string(ws)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO kv_settings (key, value, updated_at) VALUES ('window_state', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![payload, now],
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

    pub fn save_offline_download(&self, dl: &OfflineDownload) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let artists_json = serde_json::to_string(&dl.artists)?;
        conn.execute(
            "INSERT INTO offline_downloads
             (spotify_id, title, artists_json, album_name, duration_ms, cover_url, file_path, quality, size_bytes, downloaded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(spotify_id) DO UPDATE SET
               title = excluded.title,
               artists_json = excluded.artists_json,
               album_name = excluded.album_name,
               duration_ms = excluded.duration_ms,
               cover_url = excluded.cover_url,
               file_path = excluded.file_path,
               quality = excluded.quality,
               size_bytes = excluded.size_bytes,
               downloaded_at = excluded.downloaded_at",
            params![
                dl.spotify_id,
                dl.title,
                artists_json,
                dl.album_name,
                dl.duration_ms as i64,
                dl.cover_url,
                dl.file_path,
                dl.quality,
                dl.size_bytes as i64,
                dl.downloaded_at
            ],
        )?;
        Ok(())
    }

    pub fn get_offline_download(&self, spotify_id: &str) -> AppResult<Option<OfflineDownload>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.query_row(
            "SELECT spotify_id, title, artists_json, album_name, duration_ms, cover_url, file_path, quality, size_bytes, downloaded_at
             FROM offline_downloads WHERE spotify_id = ?1",
            params![spotify_id],
            |row| {
                let artists_str: String = row.get(2)?;
                let artists: Vec<String> = serde_json::from_str(&artists_str).unwrap_or_default();
                Ok(OfflineDownload {
                    spotify_id: row.get(0)?,
                    title: row.get(1)?,
                    artists,
                    album_name: row.get(3)?,
                    duration_ms: row.get::<_, i64>(4)? as u64,
                    cover_url: row.get(5)?,
                    file_path: row.get(6)?,
                    quality: row.get(7)?,
                    size_bytes: row.get::<_, i64>(8)? as u64,
                    downloaded_at: row.get(9)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn list_offline_downloads(&self) -> AppResult<Vec<OfflineDownload>> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT spotify_id, title, artists_json, album_name, duration_ms, cover_url, file_path, quality, size_bytes, downloaded_at
             FROM offline_downloads ORDER BY downloaded_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let artists_str: String = row.get(2)?;
            let artists: Vec<String> = serde_json::from_str(&artists_str).unwrap_or_default();
            Ok(OfflineDownload {
                spotify_id: row.get(0)?,
                title: row.get(1)?,
                artists,
                album_name: row.get(3)?,
                duration_ms: row.get::<_, i64>(4)? as u64,
                cover_url: row.get(5)?,
                file_path: row.get(6)?,
                quality: row.get(7)?,
                size_bytes: row.get::<_, i64>(8)? as u64,
                downloaded_at: row.get(9)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn delete_offline_download(&self, spotify_id: &str) -> AppResult<Option<String>> {
        let existing = self.get_offline_download(spotify_id)?;
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute(
            "DELETE FROM offline_downloads WHERE spotify_id = ?1",
            params![spotify_id],
        )?;
        Ok(existing.map(|d| d.file_path))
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
        conn.execute(
            "DELETE FROM track_source_matches WHERE is_manual_override = 0",
            [],
        )?;
        Ok(())
    }

    pub fn delete_auto_track_match(&self, spotify_id: &str) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        conn.execute(
            "DELETE FROM track_source_matches WHERE spotify_id = ?1 AND is_manual_override = 0",
            params![spotify_id],
        )?;
        Ok(())
    }

    pub fn get_cached_track(&self, spotify_id: &str) -> Option<SpotifyTrack> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let from_recent: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM recently_played WHERE spotify_id = ?1",
                params![spotify_id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if let Some(track) = from_recent.and_then(|s| serde_json::from_str::<SpotifyTrack>(&s).ok()) {
            return Some(track);
        }
        let from_cache: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM cached_tracks WHERE spotify_id = ?1",
                params![spotify_id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        from_cache.and_then(|s| serde_json::from_str::<SpotifyTrack>(&s).ok())
    }

    pub fn record_recently_played(&self, track: &SpotifyTrack) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let payload = serde_json::to_string(track)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO recently_played (spotify_id, payload_json, played_at, play_count)
             VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(spotify_id) DO UPDATE SET
               payload_json = excluded.payload_json,
               played_at = excluded.played_at,
               play_count = recently_played.play_count + 1",
            params![track.id, payload, now],
        )?;
        Ok(())
    }

    pub fn get_recently_played(&self, limit: usize) -> Vec<SpotifyTrack> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let Ok(mut stmt) = conn.prepare(
            "SELECT payload_json FROM recently_played ORDER BY played_at DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.flatten()
            .filter_map(|raw| serde_json::from_str::<SpotifyTrack>(&raw).ok())
            .collect()
    }

    /// Aggregates user's top local artists weighted by play_count and recency.
    pub fn get_top_local_artists(&self, limit: usize) -> Vec<String> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let Ok(mut stmt) = conn.prepare(
            "SELECT payload_json, COALESCE(play_count, 1) FROM recently_played ORDER BY played_at DESC LIMIT 80",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(1) as f64))
        }) else {
            return Vec::new();
        };
        let mut scores: std::collections::HashMap<String, (String, f64)> =
            std::collections::HashMap::new();
        for (idx, row) in rows.flatten().enumerate() {
            if let Ok(track) = serde_json::from_str::<SpotifyTrack>(&row.0) {
                let recency_bonus = 1.0 + (40usize.saturating_sub(idx) as f64 / 40.0);
                for artist in track.artists {
                    let clean = artist.trim();
                    if clean.is_empty() || clean.eq_ignore_ascii_case("unknown") {
                        continue;
                    }
                    let key = clean.to_lowercase();
                    scores
                        .entry(key)
                        .and_modify(|e| e.1 += row.1 * recency_bonus)
                        .or_insert_with(|| (clean.to_string(), row.1 * recency_bonus));
                }
            }
        }
        let mut ranked: Vec<(String, f64)> = scores.into_values().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.into_iter().take(limit).map(|(name, _)| name).collect()
    }

    pub fn save_cached_home(&self, sections: &[HomeSection]) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let json = serde_json::to_string(sections)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO kv_settings (key, value, updated_at)
             VALUES ('cached_home_sections', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![json, now],
        )?;
        Ok(())
    }

    pub fn load_cached_home(&self) -> Vec<HomeSection> {
        self.load_cached_home_with_ts().0
    }

    pub fn load_cached_home_with_ts(&self) -> (Vec<HomeSection>, Option<String>) {
        let conn = self.conn.lock().expect("db lock poisoned");
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT value, updated_at FROM kv_settings WHERE key = 'cached_home_sections'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            Some((raw, updated_at)) => (
                serde_json::from_str::<Vec<HomeSection>>(&raw).unwrap_or_default(),
                Some(updated_at),
            ),
            None => (Vec::new(), None),
        }
    }

    pub fn load_home_prefs(&self) -> HomePrefs {
        let conn = self.conn.lock().expect("db lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = 'home_prefs'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        raw.and_then(|s| serde_json::from_str::<HomePrefs>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_home_prefs(&self, prefs: &HomePrefs) -> AppResult<()> {
        let conn = self.conn.lock().expect("db lock poisoned");
        let json = serde_json::to_string(prefs)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO kv_settings (key, value, updated_at)
             VALUES ('home_prefs', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![json, now],
        )?;
        Ok(())
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_download_crud_roundtrip() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let dl = OfflineDownload {
            spotify_id: "sp_dl_1".into(),
            title: "Red Night".into(),
            artists: vec!["Synth Artist".into()],
            album_name: "Crimson".into(),
            duration_ms: 205_000,
            cover_url: None,
            file_path: "C:/Music/Redpotify/Synth Artist - Red Night.m4a".into(),
            quality: "high".into(),
            size_bytes: 4_200_000,
            downloaded_at: "2026-12-12T00:00:00Z".into(),
        };
        db.save_offline_download(&dl).expect("save dl");
        assert_eq!(db.list_offline_downloads().expect("list").len(), 1);
        assert_eq!(db.get_offline_download("sp_dl_1").expect("get"), Some(dl));

        let removed = db.delete_offline_download("sp_dl_1").expect("delete");
        assert!(removed.is_some());
        assert!(db.list_offline_downloads().expect("list").is_empty());
    }
}
