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
    /// Build a formatted proxy URL for reqwest when in Manual mode.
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
        }
    }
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
    fn builds_http_url_with_auth() {
        let cfg = ProxyConfig {
            mode: ProxyMode::Manual,
            protocol: ProxyProtocol::Http,
            host: "proxy.local".into(),
            port: 8080,
            username: Some("user".into()),
            password: Some("pass".into()),
            ..Default::default()
        };
        assert_eq!(cfg.manual_proxy_url().as_deref(), Some("http://user:pass@proxy.local:8080"));
    }

    #[test]
    fn returns_none_when_system_mode() {
        let cfg = ProxyConfig::default();
        assert_eq!(cfg.manual_proxy_url(), None);
    }
}
