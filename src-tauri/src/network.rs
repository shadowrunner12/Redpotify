use crate::config::{ProxyConfig, ProxyMode};
use crate::error::{AppError, AppResult};
use reqwest::{Client, Proxy};
use serde::Serialize;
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

/// Build an HTTP client configured according to Redpotify's proxy settings.
pub fn build_http_client(cfg: &ProxyConfig, target: ProxyTarget) -> AppResult<Client> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .user_agent("Redpotify/0.1.0 (Windows NT 10.0; Win64; x64)");

    match cfg.mode {
        ProxyMode::None => {
            builder = builder.no_proxy();
        }
        ProxyMode::System => {
            // reqwest uses system/environment proxy automatically when not disabled
        }
        ProxyMode::Manual => {
            let proxy_url = if target == ProxyTarget::AudioSource && cfg.split_proxy {
                cfg.audio_proxy_url.clone()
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
    let client = match build_http_client(cfg, ProxyTarget::Spotify) {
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

    match client.get(target_url).send().await {
        Ok(resp) => {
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
        Err(err) => ProxyTestResult {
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
