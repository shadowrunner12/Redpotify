use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifySession;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::Deserialize;
use sha1::Sha1;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::RwLock;

type HmacSha1 = Hmac<Sha1>;

const TOTP_SECRET_SOURCES: &[&str] = &[
    "https://raw.githubusercontent.com/xyloflake/spot-secrets-go/main/secrets/secretDict.json",
    "https://git.gay/thereallo/totp-secrets/raw/branch/main/secrets/secretDict.json",
];

#[derive(Clone)]
struct CachedTotpSecret {
    fetched_at_secs: u64,
    version: u32,
    secret_bytes: Vec<u8>,
}

static TOTP_CACHE: OnceLock<RwLock<Option<CachedTotpSecret>>> = OnceLock::new();

fn totp_cache() -> &'static RwLock<Option<CachedTotpSecret>> {
    TOTP_CACHE.get_or_init(|| RwLock::new(None))
}

/// Sanitize a pasted sp_dc cookie (accepts raw value or 'sp_dc=...; ...').
pub fn normalize_sp_dc(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let value = if let Some(rest) = trimmed.strip_prefix("sp_dc=") {
        rest.split(';').next().unwrap_or("").trim()
    } else if let Some(idx) = trimmed.find("sp_dc=") {
        trimmed[idx + 6..].split(';').next().unwrap_or("").trim()
    } else {
        trimmed
    };

    if value.len() < 16 {
        return Err(AppError::Auth(
            "Invalid sp_dc cookie. Please copy the full value of the 'sp_dc' cookie from open.spotify.com.".to_string(),
        ));
    }
    Ok(value.to_string())
}

/// Transform Spotify's obfuscated cipher byte array into the UTF-8 decimal string bytes used for HMAC-SHA1.
pub fn transform_cipher_bytes(cipher_bytes: &[u8]) -> Vec<u8> {
    let joined: String = cipher_bytes
        .iter()
        .enumerate()
        .map(|(i, &b)| (b ^ ((i % 33) + 9) as u8).to_string())
        .collect();
    joined.into_bytes()
}

/// Parse user-supplied TOTP secret: accepts either raw transformed digit string or comma-separated cipher bytes.
pub fn parse_manual_totp_secret(raw: &str) -> Vec<u8> {
    let trimmed = raw.trim().trim_matches('[').trim_matches(']');
    if trimmed.contains(',') {
        let parsed: Option<Vec<u8>> = trimmed
            .split(',')
            .map(|part| part.trim().parse::<u8>().ok())
            .collect();
        if let Some(bytes) = parsed.filter(|b| !b.is_empty()) {
            return transform_cipher_bytes(&bytes);
        }
    }
    trimmed.as_bytes().to_vec()
}

/// Generate a 6-digit RFC 6238 TOTP code using HMAC-SHA1.
pub fn generate_totp(secret_bytes: &[u8], timestamp_secs: u64, period: u64) -> String {
    let counter = timestamp_secs / period;
    let counter_bytes = counter.to_be_bytes();
    let mut mac = HmacSha1::new_from_slice(secret_bytes).expect("HMAC accepts any key size");
    mac.update(&counter_bytes);
    let hash = mac.finalize().into_bytes();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let binary = ((u32::from(hash[offset]) & 0x7f) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    format!("{:06}", binary % 1_000_000)
}

#[derive(Debug, Deserialize)]
struct ServerTimeResp {
    #[serde(rename = "serverTime")]
    server_time: u64,
}

#[derive(Debug, Deserialize)]
struct AccessTokenResp {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
    #[serde(rename = "accessTokenExpirationTimestampMs")]
    expires_at_ms: Option<i64>,
    #[serde(rename = "isAnonymous")]
    is_anonymous: Option<bool>,
}

/// Fetch the latest Spotify TOTP secret from maintained open-source mirrors (cached for 1 hour).
async fn fetch_latest_totp_secret(client: &Client) -> Option<(u32, Vec<u8>)> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = totp_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.fetched_at_secs) < 3600)
        {
            return Some((cached.version, cached.secret_bytes.clone()));
        }
    }

    for url in TOTP_SECRET_SOURCES {
        let req = client
            .get(*url)
            .timeout(Duration::from_secs(8))
            .header("Accept", "application/json")
            .send()
            .await;

        let Ok(resp) = req else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(dict) = resp.json::<HashMap<String, Vec<u8>>>().await else {
            continue;
        };

        let latest = dict
            .into_iter()
            .filter_map(|(k, v)| k.parse::<u32>().ok().map(|ver| (ver, v)))
            .max_by_key(|(ver, _)| *ver)
            .filter(|(_, bytes)| !bytes.is_empty());

        if let Some((version, cipher_bytes)) = latest {
            let secret_bytes = transform_cipher_bytes(&cipher_bytes);
            let mut guard = totp_cache().write().await;
            *guard = Some(CachedTotpSecret {
                fetched_at_secs: now_secs,
                version,
                secret_bytes: secret_bytes.clone(),
            });
            return Some((version, secret_bytes));
        }
    }

    None
}

async fn try_api_token_exchange(
    client: &Client,
    clean_cookie: &str,
    totp_ver: u32,
    secret_bytes: &[u8],
    server_secs: u64,
    product_type: &str,
) -> Result<AccessTokenResp, u16> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let client_totp = generate_totp(secret_bytes, now_secs, 30);
    let server_totp = generate_totp(secret_bytes, server_secs, 30);

    let url = format!(
        "https://open.spotify.com/api/token?reason=init&productType={product_type}&totp={client_totp}&totpServer={server_totp}&totpVer={totp_ver}&sTime={server_secs}&cTime={now_ms}"
    );

    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(15))
        .header("Cookie", format!("sp_dc={clean_cookie}"))
        .header("Accept", "application/json")
        .header("Origin", "https://open.spotify.com")
        .header("Referer", "https://open.spotify.com/")
        .header("app-platform", "WebPlayer")
        .header("spotify-app-version", "1.2.60.0")
        .send()
        .await
        .map_err(|_| 0u16)?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(status);
    }

    resp.json::<AccessTokenResp>().await.map_err(|_| status)
}

/// Extract embedded `<script id="session" type="application/json">` JSON from open.spotify.com HTML.
fn parse_session_from_html(html: &str) -> Option<AccessTokenResp> {
    let marker = "id=\"session\"";
    let start_idx = html.find(marker)?;
    let after_marker = &html[start_idx..];
    let tag_end = after_marker.find('>')?;
    let json_start = &after_marker[tag_end + 1..];
    let script_end = json_start.find("</script>")?;
    let raw_json = json_start[..script_end].trim();
    serde_json::from_str::<AccessTokenResp>(raw_json).ok()
}

/// Fallback when Spotify rotates TOTP or blocks `/api/token`: read the Web Player session JSON directly.
async fn try_web_html_session_fallback(
    client: &Client,
    clean_cookie: &str,
) -> Result<AccessTokenResp, u16> {
    let resp = client
        .get("https://open.spotify.com/")
        .timeout(Duration::from_secs(15))
        .header("Cookie", format!("sp_dc={clean_cookie}"))
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .await
        .map_err(|_| 0u16)?;

    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(status);
    }

    let html = resp.text().await.map_err(|_| status)?;
    parse_session_from_html(&html).ok_or(status)
}

fn finalize_session(clean_cookie: String, body: AccessTokenResp) -> AppResult<SpotifySession> {
    if body.is_anonymous.unwrap_or(false) {
        return Err(AppError::Auth(
            "Spotify returned an anonymous session. Your sp_dc cookie may be expired or invalid — please sign in again."
                .to_string(),
        ));
    }

    let access_token = body.access_token.ok_or_else(|| {
        AppError::Auth(
            "Spotify did not return an accessToken. Try signing in again or switching your proxy/VPN server."
                .to_string(),
        )
    })?;

    let expires_at_ms = body
        .expires_at_ms
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() + 3_000_000);

    Ok(SpotifySession {
        sp_dc: clean_cookie,
        access_token,
        expires_at_ms,
        user_id: None,
        display_name: None,
        avatar_url: None,
    })
}

/// Exchange an sp_dc cookie for a Spotify Web Player Bearer token using:
/// 1) Auto-fetched latest TOTP secret against `/api/token`
/// 2) User-configured TOTP secret in Settings (if provided)
/// 3) Direct `open.spotify.com` HTML session extraction fallback (no TOTP needed)
pub async fn exchange_sp_dc_for_token(
    client: &Client,
    sp_dc: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<SpotifySession> {
    let clean_cookie = normalize_sp_dc(sp_dc)?;

    // Fetch Spotify server time (short timeout, falls back to local UTC)
    let server_secs = match client
        .get("https://open.spotify.com/api/server-time")
        .timeout(Duration::from_secs(8))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp
            .json::<ServerTimeResp>()
            .await
            .map(|r| r.server_time)
            .unwrap_or_else(|_| chrono::Utc::now().timestamp().max(0) as u64),
        _ => chrono::Utc::now().timestamp().max(0) as u64,
    };

    let mut last_status: u16 = 0;

    // Tier 1: Dynamically fetched latest TOTP secret
    if let Some((latest_ver, latest_secret)) = fetch_latest_totp_secret(client).await {
        for product_type in ["web-player", "mobile-web-player"] {
            match try_api_token_exchange(
                client,
                &clean_cookie,
                latest_ver,
                &latest_secret,
                server_secs,
                product_type,
            )
            .await
            {
                Ok(body) if body.access_token.is_some() => {
                    return finalize_session(clean_cookie, body);
                }
                Ok(_) => {}
                Err(code) => last_status = code,
            }
        }
    }

    // Tier 2: User-configured TOTP secret from Settings
    if !endpoints.totp_secret.trim().is_empty() {
        let manual_secret = parse_manual_totp_secret(&endpoints.totp_secret);
        match try_api_token_exchange(
            client,
            &clean_cookie,
            endpoints.totp_version,
            &manual_secret,
            server_secs,
            "web-player",
        )
        .await
        {
            Ok(body) if body.access_token.is_some() => {
                return finalize_session(clean_cookie, body);
            }
            Ok(_) => {}
            Err(code) => {
                if code != 0 {
                    last_status = code;
                }
            }
        }
    }

    // Tier 3: Direct open.spotify.com HTML session token fallback (works even if TOTP rotated)
    match try_web_html_session_fallback(client, &clean_cookie).await {
        Ok(body) if body.access_token.is_some() => return finalize_session(clean_cookie, body),
        Ok(_) => {}
        Err(code) => {
            if code != 0 {
                last_status = code;
            }
        }
    }

    if last_status == 403 {
        Err(AppError::Auth(
            "Spotify returned HTTP 403. Your current VPN/proxy IP may be blocked by Spotify — try switching VPN server or checking your proxy."
                .to_string(),
        ))
    } else if last_status > 0 {
        Err(AppError::Auth(format!(
            "Spotify token exchange failed with HTTP {last_status}. Check your proxy/VPN or sign in again."
        )))
    } else {
        Err(AppError::Auth(
            "Could not reach Spotify token endpoint. Check your internet connection or proxy settings."
                .to_string(),
        ))
    }
}

pub fn is_token_expired(session: &SpotifySession) -> bool {
    let now_ms = chrono::Utc::now().timestamp_millis();
    // Refresh 2 minutes before expiry
    now_ms + 120_000 >= session.expires_at_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_totp_test_vector() {
        let otp = generate_totp(b"12345678901234567890", 59, 30);
        assert_eq!(otp, "287082");
    }

    #[test]
    fn transforms_spotify_v5_cipher_bytes_accurately() {
        let v5_cipher: &[u8] = &[
            12, 56, 76, 33, 88, 44, 88, 33, 78, 78, 11, 66, 22, 22, 55, 69, 54,
        ];
        let transformed = String::from_utf8(transform_cipher_bytes(v5_cipher)).expect("utf8");
        assert!(transformed.starts_with("550714585348749"));
    }

    #[test]
    fn extracts_session_json_from_web_html() {
        let html = r#"<html><head><script id="session" type="application/json">{"accessToken":"BQTestToken123","accessTokenExpirationTimestampMs":1900000000000,"isAnonymous":false}</script></head></html>"#;
        let parsed = parse_session_from_html(html).expect("should parse session");
        assert_eq!(parsed.access_token.as_deref(), Some("BQTestToken123"));
        assert_eq!(parsed.is_anonymous, Some(false));
    }

    #[test]
    fn normalizes_sp_dc_cookie_formats() {
        let raw = "sp_dc=AQB1234567890abcdef123456; sp_key=xyz";
        assert_eq!(
            normalize_sp_dc(raw).expect("valid"),
            "AQB1234567890abcdef123456"
        );
        assert!(normalize_sp_dc("short").is_err());
    }
}
