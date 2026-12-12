use crate::error::{AppError, AppResult};
use reqwest::Client;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;

pub const GITHUB_REPO: &str = "shadowrunner12/Redpotify";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_notes: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub release_url: String,
}

fn parse_semver(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    parse_semver(latest) > parse_semver(current)
}

pub async fn check_github_release(client: &Client, current_version: &str) -> AppResult<UpdateInfo> {
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("Redpotify/{current_version}"))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Spotify(format!(
            "GitHub release check returned HTTP {}",
            resp.status().as_u16()
        )));
    }

    let json: Value = resp.json().await?;
    let tag = json
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or(current_version)
        .to_string();
    let release_notes = json
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let release_url = json
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/shadowrunner12/Redpotify/releases")
        .to_string();

    // Pick Windows NSIS .exe setup first, then .msi
    let mut download_url: Option<String> = None;
    let mut asset_name: Option<String> = None;
    if let Some(assets) = json.get("assets").and_then(Value::as_array) {
        let mut fallback_msi: Option<(String, String)> = None;
        for asset in assets {
            let name = asset.get("name").and_then(Value::as_str).unwrap_or("");
            let url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.is_empty() || url.is_empty() {
                continue;
            }
            let lower = name.to_lowercase();
            if lower.ends_with(".exe") {
                download_url = Some(url.to_string());
                asset_name = Some(name.to_string());
                break;
            } else if lower.ends_with(".msi") && fallback_msi.is_none() {
                fallback_msi = Some((url.to_string(), name.to_string()));
            }
        }
        if download_url.is_none() {
            if let Some((u, n)) = fallback_msi {
                download_url = Some(u);
                asset_name = Some(n);
            }
        }
    }

    let has_update = is_newer_version(current_version, &tag);
    Ok(UpdateInfo {
        current_version: current_version.to_string(),
        latest_version: tag,
        has_update,
        release_notes,
        download_url,
        asset_name,
        release_url,
    })
}

pub async fn download_installer(
    client: &Client,
    download_url: &str,
    asset_name: &str,
) -> AppResult<PathBuf> {
    let dir = std::env::temp_dir().join("RedpotifyUpdate");
    std::fs::create_dir_all(&dir)?;
    let safe_name = asset_name.replace(['/', '\\', ':'], "_");
    let target = dir.join(safe_name);

    let bytes = client.get(download_url).send().await?.bytes().await?;
    std::fs::write(&target, &bytes)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_correctly() {
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(!is_newer_version("1.1.0", "v1.1.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
    }
}
