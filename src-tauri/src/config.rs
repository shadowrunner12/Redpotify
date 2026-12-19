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

/// Upgrade `socks5://` to `socks5h://` so DNS resolves remotely through V2Ray/Clash
/// rather than leaking to local ISP DNS (which is poisoned on restricted networks).
pub fn normalize_remote_dns_proxy(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("socks5://") {
        format!("socks5h://{rest}")
    } else if !trimmed.is_empty() && !trimmed.contains("://") {
        format!("http://{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// Parse a Windows `ProxyServer` registry value (e.g. `127.0.0.1:10809` or `http=127.0.0.1:10809;https=...`).
pub fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('=') {
        return Some(normalize_remote_dns_proxy(trimmed));
    }
    let mut https_val = None;
    let mut http_val = None;
    let mut socks_val = None;
    for part in trimmed.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "https" => https_val = Some(format!("http://{}", val.trim_start_matches("http://").trim_start_matches("https://"))),
                "http" => http_val = Some(format!("http://{}", val.trim_start_matches("http://"))),
                "socks" | "socks5" => socks_val = Some(format!("socks5h://{}", val.trim_start_matches("socks5://").trim_start_matches("socks5h://").trim_start_matches("socks://"))),
                _ => {}
            }
        }
    }
    https_val.or(http_val).or(socks_val)
}

pub fn detect_system_proxy_url() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(val) = std::env::var(key) {
            let t = val.trim();
            if !t.is_empty() {
                return Some(normalize_remote_dns_proxy(t));
            }
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new("reg");
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ]);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut enabled = false;
                let mut server: Option<String> = None;
                for line in text.lines() {
                    let l = line.trim();
                    if l.starts_with("ProxyEnable") && (l.ends_with("0x1") || l.ends_with(" 1")) {
                        enabled = true;
                    } else if l.starts_with("ProxyServer") {
                        if let Some(val) = l.split("REG_SZ").nth(1) {
                            server = parse_windows_proxy_server(val);
                        }
                    }
                }
                if enabled {
                    return server;
                }
            }
        }
    }

    None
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

    /// Effective proxy URL for external CLI tools (`yt-dlp`, `deno`, `ffmpeg` downloads):
    /// - `None` mode -> `Some("")` (explicitly disables system proxy in `yt-dlp`)
    /// - `System` mode -> detected Windows / env proxy URL (or `None` to let child inherit OS)
    /// - `Manual` mode -> split audio proxy URL (normalized to `socks5h://`) or manual proxy URL
    pub fn effective_cli_proxy_arg(&self) -> Option<String> {
        match self.mode {
            ProxyMode::None => Some(String::new()),
            ProxyMode::System => detect_system_proxy_url(),
            ProxyMode::Manual => {
                if self.split_proxy {
                    match self.audio_proxy_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(raw) => Some(normalize_remote_dns_proxy(raw)),
                        None => Some(String::new()),
                    }
                } else {
                    self.manual_proxy_url()
                }
            }
        }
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
