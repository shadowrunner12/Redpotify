use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpotifySession {
    pub sp_dc: String,
    pub access_token: String,
    pub expires_at_ms: i64,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyAuthStatus {
    pub logged_in: bool,
    pub user_id: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpotifyTrack {
    pub id: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album_name: String,
    pub duration_ms: u64,
    pub cover_url: Option<String>,
    pub is_liked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpotifyPlaylist {
    pub id: String,
    pub name: String,
    pub description: String,
    pub owner: String,
    pub track_count: u64,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeCard {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub cover_url: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub album_name: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeSection {
    pub title: String,
    #[serde(default)]
    pub eyebrow: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    pub items: Vec<HomeCard>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyAlbum {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub release_date: String,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyArtist {
    pub id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HomePrefs {
    #[serde(default)]
    pub dismissed_cards: Vec<String>,
    #[serde(default)]
    pub hidden_shelves: Vec<String>,
    #[serde(default)]
    pub shuffle_seed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeMeta {
    pub updated_at: Option<String>,
    pub prefs: HomePrefs,
}

#[derive(Debug, Clone, Default)]
pub struct HomeContext {
    pub display_name: Option<String>,
    pub market: String,
    pub local_recent_tracks: Vec<SpotifyTrack>,
    pub local_top_artists: Vec<String>,
    pub rotation_seed: u64,
    pub local_hour: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<SpotifyTrack>,
    pub playlists: Vec<SpotifyPlaylist>,
}
