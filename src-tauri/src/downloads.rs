use crate::spotify::models::SpotifyTrack;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OfflineDownload {
    pub spotify_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album_name: String,
    pub duration_ms: u64,
    pub cover_url: Option<String>,
    pub file_path: String,
    pub quality: String,
    pub size_bytes: u64,
    pub downloaded_at: String,
}

impl OfflineDownload {
    pub fn to_spotify_track(&self) -> SpotifyTrack {
        SpotifyTrack {
            id: self.spotify_id.clone(),
            name: self.title.clone(),
            artists: self.artists.clone(),
            album_name: self.album_name.clone(),
            duration_ms: self.duration_ms,
            cover_url: self.cover_url.clone(),
            is_liked: false,
        }
    }
}

/// Sanitize track artist & title into a safe Windows/POSIX filename.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "track".to_string()
    } else {
        trimmed.chars().take(110).collect()
    }
}

pub fn build_download_path(base_dir: &Path, track: &SpotifyTrack, ext: &str) -> PathBuf {
    let artist = track
        .artists
        .first()
        .map(String::as_str)
        .unwrap_or("Unknown");
    let stem = sanitize_filename(&format!("{artist} - {}", track.name));
    base_dir.join(format!("{stem}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_illegal_characters() {
        assert_eq!(sanitize_filename("AC/DC: Back *In* Black?"), "AC_DC_ Back _In_ Black_");
        assert_eq!(sanitize_filename("   ...  "), "track");
    }

    #[test]
    fn builds_clean_download_path() {
        let track = SpotifyTrack {
            id: "1".into(),
            name: "Starboy: Live?".into(),
            artists: vec!["The Weeknd".into()],
            album_name: "Starboy".into(),
            duration_ms: 230_000,
            cover_url: None,
            is_liked: false,
        };
        let path = build_download_path(Path::new("C:/Music"), &track, "m4a");
        assert!(path.to_string_lossy().ends_with("The Weeknd - Starboy_ Live_.m4a"));
    }
}
