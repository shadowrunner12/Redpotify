use crate::config::{AudioQuality, ProxyConfig, ProxyMode};
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifyTrack;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioCandidate {
    pub provider: String,
    pub source_id: String,
    pub title: String,
    pub uploader: String,
    pub duration_secs: u64,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub provider: String,
    pub source_id: String,
    pub title: String,
    pub mime_type: String,
}

const PIPED_INSTANCES: &[&str] = &[
    "https://pipedapi.kavin.rocks",
    "https://pipedapi.adminforge.de",
    "https://api.piped.private.coffee",
];

/// Score how closely a candidate matches a Spotify track (higher is better).
pub fn score_candidate(track: &SpotifyTrack, candidate: &AudioCandidate) -> i64 {
    let mut score: i64 = 0;
    let target_title = track.name.to_lowercase();
    let cand_title = candidate.title.to_lowercase();

    if cand_title.contains(&target_title) {
        score += 50;
    }
    for artist in &track.artists {
        let a = artist.to_lowercase();
        if cand_title.contains(&a) || candidate.uploader.to_lowercase().contains(&a) {
            score += 30;
        }
    }
    if cand_title.contains("official audio") || candidate.uploader.to_lowercase().contains("topic") {
        score += 20;
    }
    if !target_title.contains("live") && cand_title.contains("live") {
        score -= 35;
    }
    if !target_title.contains("remix") && cand_title.contains("remix") {
        score -= 30;
    }

    let expected_secs = track.duration_ms / 1000;
    if expected_secs > 0 && candidate.duration_secs > 0 {
        let diff = expected_secs.abs_diff(candidate.duration_secs) as i64;
        score -= diff.min(120);
    }
    score
}

pub async fn search_candidates(
    client: &Client,
    track: &SpotifyTrack,
) -> AppResult<Vec<AudioCandidate>> {
    let query = format!("{} - {} audio", track.artists.join(" "), track.name);

    for base in PIPED_INSTANCES {
        let url = format!(
            "{base}/search?q={}&filter=music_songs",
            urlencoding::encode(&query)
        );
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    let mut items = parse_piped_search(&json);
                    if !items.is_empty() {
                        items.sort_by_key(|c| -score_candidate(track, c));
                        return Ok(items);
                    }
                }
            }
        }
    }

    // Fallback to yt-dlp search if installed on Windows PATH
    if let Ok(mut items) = search_with_ytdlp(&query) {
        if !items.is_empty() {
            items.sort_by_key(|c| -score_candidate(track, c));
            return Ok(items);
        }
    }

    Err(AppError::Spotify(
        "No audio sources reachable. Check your Proxy settings or install yt-dlp on PATH."
            .to_string(),
    ))
}

fn parse_piped_search(json: &Value) -> Vec<AudioCandidate> {
    let mut out = Vec::new();
    let Some(items) = json.get("items").and_then(Value::as_array) else {
        return out;
    };
    for item in items.iter().take(10) {
        let url = item.get("url").and_then(Value::as_str).unwrap_or("");
        let source_id = url
            .split("v=")
            .nth(1)
            .unwrap_or("")
            .split('&')
            .next()
            .unwrap_or("")
            .to_string();
        if source_id.is_empty() {
            continue;
        }
        out.push(AudioCandidate {
            provider: "piped".to_string(),
            source_id,
            title: item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Unknown")
                .to_string(),
            uploader: item
                .get("uploaderName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            duration_secs: item.get("duration").and_then(Value::as_u64).unwrap_or(0),
            thumbnail_url: item
                .get("thumbnail")
                .and_then(Value::as_str)
                .map(String::from),
        });
    }
    out
}

fn search_with_ytdlp(query: &str) -> AppResult<Vec<AudioCandidate>> {
    let output = Command::new("yt-dlp")
        .args([
            "--flat-playlist",
            "--dump-json",
            "--no-warnings",
            &format!("ytsearch6:{query}"),
        ])
        .output()?;

    if !output.status.success() {
        return Ok(Vec::new());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut items = Vec::new();
    for line in stdout.lines() {
        if let Ok(val) = serde_json::from_str::<Value>(line) {
            if let Some(id) = val.get("id").and_then(Value::as_str) {
                items.push(AudioCandidate {
                    provider: "yt-dlp".to_string(),
                    source_id: id.to_string(),
                    title: val
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown")
                        .to_string(),
                    uploader: val
                        .get("uploader")
                        .or_else(|| val.get("channel"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    duration_secs: val
                        .get("duration")
                        .and_then(Value::as_f64)
                        .map(|d| d as u64)
                        .unwrap_or(0),
                    thumbnail_url: val
                        .get("thumbnail")
                        .and_then(Value::as_str)
                        .map(String::from),
                });
            }
        }
    }
    Ok(items)
}

pub async fn resolve_audio_stream(
    client: &Client,
    source_id: &str,
    title: &str,
    quality: &AudioQuality,
    proxy: &ProxyConfig,
) -> AppResult<ResolvedStream> {
    // Try Piped API instances first
    for base in PIPED_INSTANCES {
        let url = format!("{base}/streams/{source_id}");
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some((stream_url, mime)) = pick_best_piped_audio(&json, quality) {
                        return Ok(ResolvedStream {
                            url: stream_url,
                            provider: "piped".to_string(),
                            source_id: source_id.to_string(),
                            title: title.to_string(),
                            mime_type: mime,
                        });
                    }
                }
            }
        }
    }

    // Fallback to yt-dlp -g for direct stream URL
    let mut cmd = Command::new("yt-dlp");
    cmd.args(["-f", "bestaudio[ext=m4a]/bestaudio", "-g", "--no-warnings"]);
    if proxy.mode == ProxyMode::Manual {
        if let Some(p) = proxy
            .audio_proxy_url
            .clone()
            .filter(|_| proxy.split_proxy)
            .or_else(|| proxy.manual_proxy_url())
        {
            cmd.args(["--proxy", &p]);
        }
    }
    cmd.arg(format!("https://www.youtube.com/watch?v={source_id}"));

    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let direct = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !direct.is_empty() {
                return Ok(ResolvedStream {
                    url: direct,
                    provider: "yt-dlp".to_string(),
                    source_id: source_id.to_string(),
                    title: title.to_string(),
                    mime_type: "audio/mp4".to_string(),
                });
            }
        }
    }

    Err(AppError::Spotify(
        "Could not resolve playable audio stream. Verify your proxy or install yt-dlp.".to_string(),
    ))
}

fn pick_best_piped_audio(json: &Value, quality: &AudioQuality) -> Option<(String, String)> {
    let streams = json.get("audioStreams")?.as_array()?;
    let target_bitrate: u64 = match quality {
        AudioQuality::Low => 96_000,
        AudioQuality::Medium => 160_000,
        AudioQuality::High | AudioQuality::Lossless => 320_000,
    };

    // Prefer m4a/mp4/aac or mp3 streams supported directly by symphonia
    let mut best: Option<(u64, String, String)> = None;
    for s in streams {
        let url = match s.get("url").and_then(Value::as_str) {
            Some(u) if !u.is_empty() => u,
            _ => continue,
        };
        let mime = s.get("mimeType").and_then(Value::as_str).unwrap_or("");
        let bitrate = s.get("bitrate").and_then(Value::as_u64).unwrap_or(128_000);
        let dist = bitrate.abs_diff(target_bitrate);
        let format_bonus = if mime.contains("mp4") || mime.contains("mpeg") {
            0
        } else {
            50_000
        };
        let rank = dist + format_bonus;
        if best.as_ref().map(|b| rank < b.0).unwrap_or(true) {
            best = Some((rank, url.to_string(), mime.to_string()));
        }
    }

    best.map(|(_, u, m)| (u, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_official_audio_over_live_version() {
        let track = SpotifyTrack {
            id: "1".into(),
            name: "Blinding Lights".into(),
            artists: vec!["The Weeknd".into()],
            album_name: "After Hours".into(),
            duration_ms: 200_000,
            cover_url: None,
            is_liked: false,
        };
        let official = AudioCandidate {
            provider: "piped".into(),
            source_id: "a".into(),
            title: "The Weeknd - Blinding Lights (Official Audio)".into(),
            uploader: "The Weeknd - Topic".into(),
            duration_secs: 200,
            thumbnail_url: None,
        };
        let live = AudioCandidate {
            provider: "piped".into(),
            source_id: "b".into(),
            title: "The Weeknd - Blinding Lights (Live Concert)".into(),
            uploader: "Fan Channel".into(),
            duration_secs: 260,
            thumbnail_url: None,
        };
        assert!(score_candidate(&track, &official) > score_candidate(&track, &live));
    }
}
