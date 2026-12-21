use crate::config::{detect_system_proxy_url, normalize_remote_dns_proxy, ProxyConfig, ProxyMode};
use crate::error::{AppError, AppResult};
use reqwest::{Client, Proxy};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct ProxyTestResult {
    pub ok: bool,
    pub target: String,
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyTarget {
    Spotify,
    AudioSource,
}

fn client_cache_key(cfg: &ProxyConfig, target: ProxyTarget) -> String {
    let sys = if cfg.mode == ProxyMode::System {
        detect_system_proxy_url().unwrap_or_default()
    } else {
        String::new()
    };
    format!(
        "{:?}|{:?}|{}|{}|{:?}|{:?}|{}|{:?}|{:?}|{}",
        cfg.mode,
        cfg.protocol,
        cfg.host,
        cfg.port,
        cfg.username,
        cfg.password,
        cfg.split_proxy,
        cfg.audio_proxy_url,
        target,
        sys
    )
}

/// Returns a warm pooled `reqwest::Client` reusing TCP/TLS keep-alive connections across requests.
pub fn get_shared_http_client(cfg: &ProxyConfig, target: ProxyTarget) -> AppResult<Client> {
    static POOL: OnceLock<Mutex<HashMap<String, Client>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(HashMap::new()));
    let key = client_cache_key(cfg, target);

    if let Ok(guard) = pool.lock() {
        if let Some(existing) = guard.get(&key) {
            return Ok(existing.clone());
        }
    }

    let built = build_http_client(cfg, target)?;
    if let Ok(mut guard) = pool.lock() {
        if guard.len() > 8 {
            guard.clear();
        }
        guard.insert(key, built.clone());
    }
    Ok(built)
}

pub fn build_http_client(cfg: &ProxyConfig, target: ProxyTarget) -> AppResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36");

    // Only apply a total-request timeout for fast Spotify metadata calls;
    // AudioSource downloads rely on connect_timeout + read_timeout so large files over VPN never abort mid-stream.
    if target == ProxyTarget::Spotify {
        builder = builder.timeout(Duration::from_secs(18));
    }

    match cfg.mode {
        ProxyMode::None => {
            builder = builder.no_proxy();
        }
        ProxyMode::System => {
            if let Some(sys_url) = detect_system_proxy_url() {
                if let Ok(proxy) = Proxy::all(&sys_url) {
                    builder = builder.proxy(proxy);
                }
            }
        }
        ProxyMode::Manual => {
            let proxy_url = if target == ProxyTarget::AudioSource && cfg.split_proxy {
                cfg.audio_proxy_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(normalize_remote_dns_proxy)
            } else {
                cfg.manual_proxy_url()
            };

            if let Some(url) = proxy_url {
                let proxy = Proxy::all(&url)
                    .map_err(|e| AppError::Config(format!("Invalid proxy URL '{url}': {e}")))?;
                builder = builder.proxy(proxy);
            } else if target == ProxyTarget::AudioSource && cfg.split_proxy {
                builder = builder.no_proxy();
            }
        }
    }

    Ok(builder.build()?)
}

pub async fn test_connection(cfg: &ProxyConfig, target_url: &str) -> ProxyTestResult {
    let start = Instant::now();
    let target_kind = if target_url.to_ascii_lowercase().contains("spotify.com") {
        ProxyTarget::Spotify
    } else {
        ProxyTarget::AudioSource
    };
    let client = match build_http_client(cfg, target_kind) {
        Ok(c) => c,
        Err(err) => {
            return ProxyTestResult {
                ok: false,
                target: target_url.to_string(),
                status_code: None,
                latency_ms: start.elapsed().as_millis() as u64,
                message: err.to_string(),
            };
        }
    };

    let timed = tokio::time::timeout(
        Duration::from_secs(20),
        client.get(target_url).timeout(Duration::from_secs(20)).send(),
    )
    .await;

    match timed {
        Err(_elapsed) => ProxyTestResult {
            ok: false,
            target: target_url.to_string(),
            status_code: None,
            latency_ms: start.elapsed().as_millis() as u64,
            message: "Connection timed out after 20 seconds. Check your proxy host/port or VPN."
                .to_string(),
        },
        Ok(Ok(resp)) => {
            let status = resp.status().as_u16();
            let ok = status < 500;
            ProxyTestResult {
                ok,
                target: target_url.to_string(),
                status_code: Some(status),
                latency_ms: start.elapsed().as_millis() as u64,
                message: if ok {
                    format!("Reachable via {:?} proxy mode.", cfg.mode)
                } else {
                    format!("Server returned HTTP {status}.")
                },
            }
        }
        Ok(Err(err)) => ProxyTestResult {
            ok: false,
            target: target_url.to_string(),
            status_code: None,
            latency_ms: start.elapsed().as_millis() as u64,
            message: err.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_client_for_all_proxy_modes() {
        for mode in [ProxyMode::None, ProxyMode::System, ProxyMode::Manual] {
            let cfg = ProxyConfig {
                mode,
                ..Default::default()
            };
            assert!(build_http_client(&cfg, ProxyTarget::Spotify).is_ok());
            assert!(build_http_client(&cfg, ProxyTarget::AudioSource).is_ok());
        }
    }
}
