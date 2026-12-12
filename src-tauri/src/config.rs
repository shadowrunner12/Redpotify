use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    None,
    System,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProxyProtocol {
    Http,
    Https,
    Socks5,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    Low,
    Medium,
    High,
    Lossless,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub split_proxy: bool,
    pub audio_proxy_url: Option<String>,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            mode: ProxyMode::System,
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".to_string(),
            port: 10808,
            username: None,
            password: None,
            split_proxy: false,
            audio_proxy_url: None,
        }
    }
}

impl ProxyConfig {
    pub fn manual_proxy_url(&self) -> Option<String> {
        if self.mode != ProxyMode::Manual || self.host.trim().is_empty() || self.port == 0 {
            return None;
        }
        let scheme = match self.protocol {
            ProxyProtocol::Http => "http",
            ProxyProtocol::Https => "https",
            ProxyProtocol::Socks5 => "socks5h",
        };
        let auth = match (&self.username, &self.password) {
            (Some(u), Some(p)) if !u.is_empty() => format!("{u}:{p}@"),
            (Some(u), None) if !u.is_empty() => format!("{u}@"),
            _ => String::new(),
        };
        Some(format!("{scheme}://{auth}{}:{}", self.host.trim(), self.port))
    }

    /// WebView2 proxy_url only accepts http:// or socks5:// (not socks5h://).
    pub fn webview_proxy_url(&self) -> Option<String> {
        if self.mode != ProxyMode::Manual || self.host.trim().is_empty() || self.port == 0 {
            return None;
        }
        let scheme = match self.protocol {
            ProxyProtocol::Http | ProxyProtocol::Https => "http",
            ProxyProtocol::Socks5 => "socks5",
        };
        Some(format!("{scheme}://{}:{}", self.host.trim(), self.port))
    }
}

/// Updatable Spotify internal Web Player & Pathfinder GraphQL parameters.
/// Stored in SQLite so users can update rotated hashes/secrets without rebuilding Redpotify.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpotifyEndpointConfig {
    pub totp_secret: String,
    pub totp_version: u32,
    pub pathfinder_home_hash: String,
    pub market: String,
}

impl Default for SpotifyEndpointConfig {
    fn default() -> Self {
        Self {
            totp_secret: "5507145853487499592248630329347".to_string(),
            totp_version: 5,
            pathfinder_home_hash: "d62af2714f2623c923cc9836a3c03307c3c6f275c386c717a7a14746f5c9e123"
                .to_string(),
            market: "US".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    pub proxy: ProxyConfig,
    pub audio_quality: AudioQuality,
    pub low_spec_mode: bool,
    pub minimize_to_tray: bool,
    pub cache_limit_mb: u32,
    pub download_dir: String,
    pub gapless_playback: bool,
    pub normalize_volume: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub spotify_endpoints: SpotifyEndpointConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_downloads = dirs::audio_dir()
            .or_else(dirs::download_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Redpotify")
            .to_string_lossy()
            .to_string();

        Self {
            proxy: ProxyConfig::default(),
            audio_quality: AudioQuality::High,
            low_spec_mode: false,
            minimize_to_tray: true,
            cache_limit_mb: 512,
            download_dir: default_downloads,
            gapless_playback: true,
            normalize_volume: true,
            auto_check_updates: true,
            spotify_endpoints: SpotifyEndpointConfig::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

pub fn app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Redpotify")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_socks5h_url_without_auth() {
        let cfg = ProxyConfig {
            mode: ProxyMode::Manual,
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 10808,
            ..Default::default()
        };
        assert_eq!(cfg.manual_proxy_url().as_deref(), Some("socks5h://127.0.0.1:10808"));
    }

    #[test]
    fn returns_none_when_system_mode() {
        let cfg = ProxyConfig::default();
        assert_eq!(cfg.manual_proxy_url(), None);
    }
}
