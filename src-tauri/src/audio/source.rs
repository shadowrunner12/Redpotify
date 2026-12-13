use crate::config::{AudioQuality, ProxyConfig, ProxyMode};
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifyTrack;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;
use std::time::Duration;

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
    "https://pipedapi.leptons.xyz",
];

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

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

fn parse_duration_text(text: &str) -> u64 {
    let parts: Vec<u64> = text
        .trim()
        .split(':')
        .filter_map(|p| p.trim().parse::<u64>().ok())
        .collect();
    match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => 0,
    }
}

fn collect_innertube_videos(val: &Value, out: &mut Vec<AudioCandidate>) {
    if out.len() >= 10 {
        return;
    }
    match val {
        Value::Object(map) => {
            // Standard YouTube videoRenderer
            if let Some(vr) = map.get("videoRenderer") {
                if let Some(vid) = vr.get("videoId").and_then(Value::as_str) {
                    if !out.iter().any(|c| c.source_id == vid) {
                        let title = vr
                            .pointer("/title/runs/0/text")
                            .or_else(|| vr.pointer("/title/simpleText"))
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown")
                            .to_string();
                        let uploader = vr
                            .pointer("/ownerText/runs/0/text")
                            .or_else(|| vr.pointer("/longBylineText/runs/0/text"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let dur_text = vr
                            .pointer("/lengthText/simpleText")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let thumb = vr
                            .pointer("/thumbnail/thumbnails/0/url")
                            .and_then(Value::as_str)
                            .map(String::from);
                        out.push(AudioCandidate {
                            provider: "youtube".to_string(),
                            source_id: vid.to_string(),
                            title,
                            uploader,
                            duration_secs: parse_duration_text(dur_text),
                            thumbnail_url: thumb,
                        });
                    }
                }
            }
            // YouTube Music musicResponsiveListItemRenderer
            if let Some(mr) = map.get("musicResponsiveListItemRenderer") {
                let vid = mr
                    .pointer("/playlistItemData/videoId")
                    .or_else(|| {
                        mr.pointer(
                            "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
                        )
                    })
                    .and_then(Value::as_str);
                if let Some(vid) = vid {
                    if !out.iter().any(|c| c.source_id == vid) {
                        let title = mr
                            .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/text")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown")
                            .to_string();
                        let uploader = mr
                            .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs/0/text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let dur_secs = mr
                            .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs")
                            .and_then(Value::as_array)
                            .and_then(|runs| {
                                runs.iter()
                                    .filter_map(|r| r.get("text").and_then(Value::as_str))
                                    .map(parse_duration_text)
                                    .find(|&d| d > 0)
                            })
                            .unwrap_or(0);
                        let thumb = mr
                            .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails/0/url")
                            .and_then(Value::as_str)
                            .map(String::from);
                        out.push(AudioCandidate {
                            provider: "ytmusic".to_string(),
                            source_id: vid.to_string(),
                            title,
                            uploader,
                            duration_secs: dur_secs,
                            thumbnail_url: thumb,
                        });
                    }
                }
            }
            for child in map.values() {
                collect_innertube_videos(child, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_innertube_videos(item, out);
            }
        }
        _ => {}
    }
}

/// Primary Search: Direct YouTube Music & YouTube InnerTube API (no yt-dlp, no CMD window, no Piped).
async fn search_innertube(client: &Client, query: &str) -> Vec<AudioCandidate> {
    // 1. Try YouTube Music WEB_REMIX search (best audio matches)
    let ytm_body = serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": "1.20250205.01.00",
                "hl": "en",
                "gl": "US"
            }
        },
        "query": query,
        "params": "EgWKAQIIAWoMEAMQBBAJEAoQBRAV"
    });

    if let Ok(resp) = client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .timeout(Duration::from_secs(12))
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&ytm_body)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                let mut items = Vec::new();
                collect_innertube_videos(&json, &mut items);
                if !items.is_empty() {
                    return items;
                }
            }
        }
    }

    // 2. Fallback to standard YouTube WEB search
    let yt_body = serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": "2.20250205.01.00",
                "hl": "en",
                "gl": "US"
            }
        },
        "query": query
    });

    if let Ok(resp) = client
        .post("https://www.youtube.com/youtubei/v1/search?prettyPrint=false")
        .timeout(Duration::from_secs(12))
        .header("Origin", "https://www.youtube.com")
        .header("Referer", "https://www.youtube.com/")
        .json(&yt_body)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                let mut items = Vec::new();
                collect_innertube_videos(&json, &mut items);
                if !items.is_empty() {
                    return items;
                }
            }
        }
    }

    Vec::new()
}

pub async fn search_candidates(
    client: &Client,
    track: &SpotifyTrack,
) -> AppResult<Vec<AudioCandidate>> {
    let query = format!("{} - {} audio", track.artists.join(" "), track.name);

    // Tier 1: Direct YouTube Music / YouTube InnerTube API (fast, pure Rust, zero CMD windows)
    let mut yt_items = search_innertube(client, &query).await;
    if !yt_items.is_empty() {
        yt_items.sort_by_key(|c| -score_candidate(track, c));
        return Ok(yt_items);
    }

    // Tier 2: Piped API instances
    for base in PIPED_INSTANCES {
        let url = format!(
            "{base}/search?q={}&filter=music_songs",
            urlencoding::encode(&query)
        );
        if let Ok(resp) = client.get(&url).timeout(Duration::from_secs(8)).send().await {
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

    // Tier 3: Silent yt-dlp fallback (CREATE_NO_WINDOW on Windows)
    if let Ok(mut items) = search_with_ytdlp(&query) {
        if !items.is_empty() {
            items.sort_by_key(|c| -score_candidate(track, c));
            return Ok(items);
        }
    }

    Err(AppError::Spotify(
        "No audio sources reachable. Check your Proxy/VPN settings in Settings.".to_string(),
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
    let mut cmd = Command::new("yt-dlp");
    apply_no_window(&mut cmd);
    let output = cmd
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

fn pick_best_innertube_audio(json: &Value, quality: &AudioQuality) -> Option<(String, String)> {
    let formats = json
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)?;
    let target_bitrate: u64 = match quality {
        AudioQuality::Low => 96_000,
        AudioQuality::Medium => 160_000,
        AudioQuality::High | AudioQuality::Lossless => 320_000,
    };

    let mut best: Option<(u64, String, String)> = None;
    for fmt in formats {
        let mime = fmt.get("mimeType").and_then(Value::as_str).unwrap_or("");
        if !mime.starts_with("audio/") {
            continue;
        }
        let Some(url) = fmt.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
            continue;
        };
        let bitrate = fmt
            .get("bitrate")
            .or_else(|| fmt.get("averageBitrate"))
            .and_then(Value::as_u64)
            .unwrap_or(128_000);
        let dist = bitrate.abs_diff(target_bitrate);
        // Strongly prefer audio/mp4 (AAC/M4A) because symphonia decodes it natively without opus/webm issues
        let format_bonus = if mime.contains("audio/mp4") {
            0
        } else {
            250_000
        };
        let rank = dist + format_bonus;
        if best.as_ref().map(|b| rank < b.0).unwrap_or(true) {
            best = Some((rank, url.to_string(), mime.to_string()));
        }
    }
    best.map(|(_, u, m)| (u, m))
}

/// Primary Stream Resolver: Direct YouTube InnerTube `/youtubei/v1/player` (ANDROID_VR & IOS clients).
async fn resolve_via_innertube(
    client: &Client,
    source_id: &str,
    quality: &AudioQuality,
) -> Option<(String, String)> {
    let clients = [
        (
            "ANDROID_VR",
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "ANDROID_VR",
                        "clientVersion": "1.60.19",
                        "deviceMake": "Oculus",
                        "deviceModel": "Quest 3",
                        "androidSdkVersion": 32,
                        "osName": "Android",
                        "osVersion": "12L",
                        "hl": "en",
                        "gl": "US"
                    }
                },
                "videoId": source_id,
                "contentCheckOk": true,
                "racyCheckOk": true
            }),
            "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        ),
        (
            "IOS",
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "IOS",
                        "clientVersion": "20.10.4",
                        "deviceMake": "Apple",
                        "deviceModel": "iPhone16,2",
                        "osName": "iPhone",
                        "osVersion": "18.3.2.22D82",
                        "hl": "en",
                        "gl": "US"
                    }
                },
                "videoId": source_id,
                "contentCheckOk": true,
                "racyCheckOk": true
            }),
            "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        ),
    ];

    for (_name, payload, ua) in clients {
        if let Ok(resp) = client
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .timeout(Duration::from_secs(12))
            .header("User-Agent", ua)
            .header("Content-Type", "application/json")
            .json(&payload)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some(found) = pick_best_innertube_audio(&json, quality) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

pub async fn resolve_audio_stream(
    client: &Client,
    source_id: &str,
    title: &str,
    quality: &AudioQuality,
    proxy: &ProxyConfig,
) -> AppResult<ResolvedStream> {
    // Tier 1: Direct YouTube InnerTube player (ANDROID_VR / IOS — pure Rust, zero CMD windows)
    if let Some((stream_url, mime)) = resolve_via_innertube(client, source_id, quality).await {
        return Ok(ResolvedStream {
            url: stream_url,
            provider: "youtube".to_string(),
            source_id: source_id.to_string(),
            title: title.to_string(),
            mime_type: mime,
        });
    }

    // Tier 2: Piped API instances
    for base in PIPED_INSTANCES {
        let url = format!("{base}/streams/{source_id}");
        if let Ok(resp) = client.get(&url).timeout(Duration::from_secs(8)).send().await {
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

    // Tier 3: Silent yt-dlp fallback (CREATE_NO_WINDOW prevents CMD window flashing on Windows)
    let mut cmd = Command::new("yt-dlp");
    apply_no_window(&mut cmd);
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
        "Could not stream this track. Check your Proxy/VPN connection or try Alternative Match."
            .to_string(),
    ))
}

fn pick_best_piped_audio(json: &Value, quality: &AudioQuality) -> Option<(String, String)> {
    let streams = json.get("audioStreams")?.as_array()?;
    let target_bitrate: u64 = match quality {
        AudioQuality::Low => 96_000,
        AudioQuality::Medium => 160_000,
        AudioQuality::High | AudioQuality::Lossless => 320_000,
    };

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
            provider: "ytmusic".into(),
            source_id: "a".into(),
            title: "The Weeknd - Blinding Lights (Official Audio)".into(),
            uploader: "The Weeknd - Topic".into(),
            duration_secs: 200,
            thumbnail_url: None,
        };
        let live = AudioCandidate {
            provider: "ytmusic".into(),
            source_id: "b".into(),
            title: "The Weeknd - Blinding Lights (Live Concert)".into(),
            uploader: "Fan Channel".into(),
            duration_secs: 260,
            thumbnail_url: None,
        };
        assert!(score_candidate(&track, &official) > score_candidate(&track, &live));
    }

    #[test]
    fn picks_mp4_audio_from_innertube_formats() {
        let sample = serde_json::json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160000, "url": "https://example.com/opus" },
                    { "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130000, "url": "https://example.com/m4a" }
                ]
            }
        });
        let (url, mime) = pick_best_innertube_audio(&sample, &AudioQuality::High).expect("audio");
        assert_eq!(url, "https://example.com/m4a");
        assert!(mime.contains("audio/mp4"));
    }
}
