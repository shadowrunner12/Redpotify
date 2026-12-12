use crate::config::SpotifyEndpointConfig;
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifySession;
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::Deserialize;
use sha1::Sha1;

type HmacSha1 = Hmac<Sha1>;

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

/// Exchange an sp_dc cookie for a Spotify Web Player Bearer token using TOTP.
pub async fn exchange_sp_dc_for_token(
    client: &Client,
    sp_dc: &str,
    endpoints: &SpotifyEndpointConfig,
) -> AppResult<SpotifySession> {
    let clean_cookie = normalize_sp_dc(sp_dc)?;

    // Fetch Spotify server time (falls back to local UTC if endpoint changes)
    let server_secs = match client
        .get("https://open.spotify.com/api/server-time")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp
            .json::<ServerTimeResp>()
            .await
            .map(|r| r.server_time)
            .unwrap_or_else(|_| chrono::Utc::now().timestamp() as u64),
        _ => chrono::Utc::now().timestamp() as u64,
    };

    let totp = generate_totp(endpoints.totp_secret.as_bytes(), server_secs, 30);
    let ts_ms = server_secs * 1000;
    let url = format!(
        "https://open.spotify.com/get_access_token?reason=transport&productType=web-player&totp={totp}&totpServer={totp}&totpVer={}&ts={ts_ms}",
        endpoints.totp_version
    );

    let resp = client
        .get(&url)
        .header("Cookie", format!("sp_dc={clean_cookie}"))
        .header("Accept", "application/json")
        .header("Origin", "https://open.spotify.com")
        .header("Referer", "https://open.spotify.com/")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Auth(format!(
            "Spotify token endpoint returned HTTP {}. Check your proxy or update TOTP settings.",
            resp.status().as_u16()
        )));
    }

    let body: AccessTokenResp = resp.json().await?;
    if body.is_anonymous.unwrap_or(false) {
        return Err(AppError::Auth(
            "Spotify returned an anonymous session. Your sp_dc cookie may be expired or invalid."
                .to_string(),
        ));
    }

    let access_token = body.access_token.ok_or_else(|| {
        AppError::Auth(
            "Spotify did not return an accessToken. Try updating TOTP secret in Settings."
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
        // RFC 6238 SHA-1 test vector: secret = "12345678901234567890", T = 59s -> 287082 (6-digit)
        let otp = generate_totp(b"12345678901234567890", 59, 30);
        assert_eq!(otp, "287082");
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
