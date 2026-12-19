use crate::config::{app_data_dir, AudioQuality, ProxyConfig};
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifyTrack;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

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
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineDiagnostic {
    pub engine: String,
    pub ok: bool,
    pub latency_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioToolsStatus {
    pub ytdlp_ready: bool,
    pub ytdlp_detail: String,
    pub deno_ready: bool,
    pub deno_detail: String,
    pub ffmpeg_ready: bool,
    pub ffmpeg_detail: String,
    pub cookies_found: bool,
    pub cookies_detail: String,
    pub effective_proxy: String,
}

const PIPED_INSTANCES: &[&str] = &[
    "https://pipedapi.kavin.rocks",
    "https://pipedapi.adminforge.de",
    "https://api.piped.private.coffee",
    "https://pipedapi.leptons.xyz",
];

const DEFAULT_HIFI_HOSTS: &[&str] = &[
    "https://api.monochrome.tf",
    "https://singapore-1.monochrome.tf",
    "https://frankfurt-1.monochrome.tf",
    "https://ohio-1.monochrome.tf",
    "https://hifi-one.spotisaver.net",
    "https://hifi-two.spotisaver.net",
    "https://triton.squid.wtf",
    "https://monochrome-api.samidy.com",
];

#[derive(Clone)]
struct CachedVisitorData {
    fetched_at_secs: u64,
    visitor_id: String,
}

#[derive(Clone)]
struct CachedHifiHosts {
    fetched_at_secs: u64,
    hosts: Vec<String>,
}

#[derive(Clone)]
struct CachedSoundCloudClientId {
    fetched_at_secs: u64,
    client_id: String,
}

static VISITOR_CACHE: OnceLock<RwLock<Option<CachedVisitorData>>> = OnceLock::new();
static HIFI_CACHE: OnceLock<RwLock<Option<CachedHifiHosts>>> = OnceLock::new();
static SC_CLIENT_CACHE: OnceLock<RwLock<Option<CachedSoundCloudClientId>>> = OnceLock::new();
static YTDLP_SEQ: AtomicU64 = AtomicU64::new(1);

fn visitor_cache() -> &'static RwLock<Option<CachedVisitorData>> {
    VISITOR_CACHE.get_or_init(|| RwLock::new(None))
}

fn hifi_cache() -> &'static RwLock<Option<CachedHifiHosts>> {
    HIFI_CACHE.get_or_init(|| RwLock::new(None))
}

fn sc_client_cache() -> &'static RwLock<Option<CachedSoundCloudClientId>> {
    SC_CLIENT_CACHE.get_or_init(|| RwLock::new(None))
}

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// Pure-Rust base64 decoder (standard + URL-safe alphabets, with or without '=' padding).
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for &b in input.as_bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// P0-4: Check magic bytes of the beginning of an audio file so HTML/JSON block pages are never cached.
pub fn is_valid_audio_magic(header: &[u8]) -> bool {
    if header.len() < 12 {
        return false;
    }
    // Reject obvious HTML/JSON/XML text payloads immediately
    let trimmed = header
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(1)
        .next()
        .unwrap_or(0);
    if trimmed == b'{' || trimmed == b'<' || trimmed == b'[' {
        return false;
    }
    // FLAC: "fLaC"
    if header.starts_with(b"fLaC") {
        return true;
    }
    // MP3 with ID3 tag: "ID3"
    if header.starts_with(b"ID3") {
        return true;
    }
    // Raw MPEG audio frame sync: 11 set bits (0xFF 0xE0..0xFF)
    if header[0] == 0xFF && (header[1] & 0xE0) == 0xE0 {
        return true;
    }
    // Ogg container: "OggS"
    if header.starts_with(b"OggS") {
        return true;
    }
    // MP4 / M4A container: "ftyp" at offset 4
    if &header[4..8] == b"ftyp" {
        return true;
    }
    // WebM / Matroska EBML header
    if header[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return true;
    }
    // WAV / RIFF
    if header.starts_with(b"RIFF") {
        return true;
    }
    false
}

/// Validate an existing audio file on disk (> 4KB and valid audio magic bytes).
pub fn is_valid_audio_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() <= 4096 {
        return false;
    }
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 32];
    let Ok(n) = f.read(&mut header) else {
        return false;
    };
    is_valid_audio_magic(&header[..n])
}

/// P0-4: Remove leftover .part/_tmp files and any corrupt or undecodable files in stream_cache on startup.
pub fn cleanup_corrupt_stream_cache() {
    let cache_dir = app_data_dir().join("stream_cache");
    let Ok(entries) = std::fs::read_dir(&cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_temp = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("part"))
            .unwrap_or(false)
            || fname.contains("_ytdlp_t");
        if is_temp || !is_valid_audio_file(&path) || !is_decodable(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Clear all cached audio files in stream_cache (returns number of removed files).
pub fn clear_stream_cache_dir() -> AppResult<u64> {
    let cache_dir = app_data_dir().join("stream_cache");
    if !cache_dir.exists() {
        return Ok(0);
    }
    let mut removed = 0u64;
    for entry in std::fs::read_dir(&cache_dir)?.flatten() {
        let path = entry.path();
        if path.is_file() && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn mime_to_ext(mime: &str) -> &'static str {
    let lower = mime.to_lowercase();
    if lower.contains("flac") {
        "flac"
    } else if lower.contains("mpeg") || lower.contains("mp3") {
        "mp3"
    } else if lower.contains("ogg") {
        "ogg"
    } else if lower.contains("webm") {
        "webm"
    } else if lower.contains("wav") {
        "wav"
    } else {
        "m4a"
    }
}

pub fn ext_to_mime(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "webm" => "audio/webm",
        "wav" => "audio/wav",
        _ => "audio/mp4",
    }
}

/// P1-1: Normalize text for matching (Unicode-safe for Persian/Arabic/Latin, strips tags & punctuation).
pub fn normalize_match_text(raw: &str) -> String {
    let mut s = raw.to_lowercase();
    for pat in [
        "(official audio)",
        "(official video)",
        "(official music video)",
        "(official lyric video)",
        "(lyric video)",
        "[official audio]",
        "[official video]",
        "(remastered)",
        "(explicit)",
        "(audio)",
        "official audio",
        "official video",
        "feat.",
        "ft.",
    ] {
        s = s.replace(pat, " ");
    }
    // Normalize common Persian/Arabic variants (ي -> ی, ك -> ک)
    s = s.replace('\u{064A}', "\u{06CC}").replace('\u{0643}', "\u{06A9}");
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// P1-1: Score a candidate against a target track using title, artists, unwanted-version penalties, and duration.
/// Returns `None` if the candidate is a poor match or duration differs by more than 20s (when both are known).
pub fn score_text_match(
    target_title: &str,
    target_artists: &[String],
    target_duration_secs: u64,
    cand_title: &str,
    cand_artist: &str,
    cand_duration_secs: u64,
) -> Option<i64> {
    let norm_target_title = normalize_match_text(target_title);
    let norm_cand_title = normalize_match_text(cand_title);
    let norm_cand_full = normalize_match_text(&format!("{cand_artist} {cand_title}"));

    if norm_target_title.is_empty() || norm_cand_full.is_empty() {
        return None;
    }

    // Duration gate: reject obvious wrong cuts/previews when both durations are known
    let mut score: i64 = 0;
    if target_duration_secs > 30 && cand_duration_secs > 0 {
        let diff = target_duration_secs.abs_diff(cand_duration_secs);
        if diff > 20 {
            return None;
        }
        if diff <= 5 {
            score += 45;
        } else {
            score += 20 - (diff as i64);
        }
    }

    // Title word overlap
    let title_words: Vec<&str> = norm_target_title
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if norm_cand_title == norm_target_title {
        score += 90;
    } else if norm_cand_full.contains(&norm_target_title) {
        score += 65;
    } else if !title_words.is_empty() {
        let hits = title_words.iter().filter(|w| norm_cand_full.contains(*w)).count();
        if hits * 2 < title_words.len() {
            return None;
        }
        score += (hits as i64) * 20;
    }

    // Artist overlap
    let mut artist_matched = false;
    for artist in target_artists {
        let norm_a = normalize_match_text(artist);
        if norm_a.is_empty() {
            continue;
        }
        if norm_cand_full.contains(&norm_a) {
            score += 45;
            artist_matched = true;
        } else {
            let a_words: Vec<&str> = norm_a.split_whitespace().filter(|w| w.chars().count() >= 2).collect();
            let hits = a_words.iter().filter(|w| norm_cand_full.contains(*w)).count();
            if hits > 0 {
                score += (hits as i64) * 15;
                artist_matched = true;
            }
        }
    }
    if !target_artists.is_empty() && !artist_matched {
        score -= 40;
    }

    // Penalize unwanted live/remix/karaoke/slowed/cover versions unless target asks for them
    for bad in ["live", "remix", "karaoke", "slowed", "reverb", "cover", "instrumental", "8d"] {
        if !norm_target_title.contains(bad) && norm_cand_title.contains(bad) {
            score -= 50;
        }
    }

    if score < 30 {
        None
    } else {
        Some(score)
    }
}

/// P0-3 + P0-4: Stream audio response directly to a `.part` file on disk, checking Content-Type and magic bytes
/// on the very first chunk, then atomically renaming to `dest_path`.
async fn stream_url_to_verified_file(
    client: &Client,
    stream: &ResolvedStream,
    dest_path: &Path,
) -> Result<u64, String> {
    let mut req = client.get(&stream.url);
    if let Some(ref ua) = stream.user_agent {
        req = req.header("User-Agent", ua);
    }
    let mut resp = req.send().await.map_err(|e| format!("net err: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        let ct_lower = ct.to_lowercase();
        if ct_lower.starts_with("text/")
            || ct_lower.contains("json")
            || ct_lower.contains("html")
            || ct_lower.contains("xml")
        {
            return Err(format!("invalid content-type ({ct_lower})"));
        }
    }

    if let Some(parent) = dest_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part_path = dest_path.with_extension("part");
    let _ = std::fs::remove_file(&part_path);

    let mut file = File::create(&part_path).map_err(|e| format!("file err: {e}"))?;
    let mut header_buf: Vec<u8> = Vec::with_capacity(64);
    let mut header_checked = false;
    let mut total_bytes: u64 = 0;

    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("stream err: {e}")
    })? {
        if !header_checked {
            header_buf.extend_from_slice(&chunk);
            if header_buf.len() >= 16 {
                if !is_valid_audio_magic(&header_buf) {
                    drop(file);
                    let _ = std::fs::remove_file(&part_path);
                    return Err("invalid audio magic bytes".to_string());
                }
                header_checked = true;
            }
        }
        file.write_all(&chunk).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("write err: {e}")
        })?;
        total_bytes += chunk.len() as u64;
    }

    drop(file);
    if !header_checked || total_bytes <= 4096 {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!("short/invalid payload ({total_bytes}B)"));
    }

    let _ = std::fs::remove_file(dest_path);
    std::fs::rename(&part_path, dest_path).map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("rename err: {e}")
    })?;
    Ok(total_bytes)
}

/// Download a SoundCloud audio/mpeg HLS (.m3u8) playlist by concatenating its MP3 segments into a verified file.
async fn stream_hls_mp3_to_verified_file(
    client: &Client,
    m3u8_url: &str,
    dest_path: &Path,
) -> Result<u64, String> {
    let resp = client
        .get(m3u8_url)
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("m3u8 net err: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("m3u8 HTTP {}", resp.status().as_u16()));
    }
    let playlist = resp.text().await.map_err(|e| format!("m3u8 read err: {e}"))?;
    let segments: Vec<String> = playlist
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && l.starts_with("http"))
        .map(String::from)
        .collect();
    if segments.is_empty() {
        return Err("empty hls playlist".to_string());
    }

    if let Some(parent) = dest_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part_path = dest_path.with_extension("part");
    let _ = std::fs::remove_file(&part_path);
    let mut file = File::create(&part_path).map_err(|e| format!("file err: {e}"))?;

    let mut total_bytes: u64 = 0;
    let mut header_checked = false;
    for seg_url in segments {
        let s_resp = client
            .get(&seg_url)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| {
                let _ = std::fs::remove_file(&part_path);
                format!("hls seg err: {e}")
            })?;
        if !s_resp.status().is_success() {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("hls seg HTTP {}", s_resp.status().as_u16()));
        }
        let bytes = s_resp.bytes().await.map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("hls seg read err: {e}")
        })?;
        if !header_checked && bytes.len() >= 12 {
            if !is_valid_audio_magic(&bytes) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err("hls invalid audio magic".to_string());
            }
            header_checked = true;
        }
        file.write_all(&bytes).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("write err: {e}")
        })?;
        total_bytes += bytes.len() as u64;
    }

    drop(file);
    if !header_checked || total_bytes <= 4096 {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!("hls short payload ({total_bytes}B)"));
    }

    let _ = std::fs::remove_file(dest_path);
    std::fs::rename(&part_path, dest_path).map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("rename err: {e}")
    })?;
    Ok(total_bytes)
}

/// Decode a HiFi-API `/track/` JSON payload into a real CDN media URL + mime type.
pub fn parse_hifi_track_payload(t_json: &Value, quality_hint: &str) -> Option<(String, String)> {
    if let Some(direct) = t_json
        .pointer("/data/OriginalTrackUrl")
        .or_else(|| t_json.pointer("/OriginalTrackUrl"))
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("http"))
    {
        let mime = if quality_hint.eq_ignore_ascii_case("LOSSLESS") {
            "audio/flac".to_string()
        } else {
            "audio/mp4".to_string()
        };
        return Some((direct.to_string(), mime));
    }

    let manifest_b64 = t_json
        .pointer("/data/manifest")
        .and_then(Value::as_str)
        .unwrap_or("");
    let manifest_mime = t_json
        .pointer("/data/manifestMimeType")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !manifest_b64.is_empty() && !manifest_mime.contains("dash+xml") {
        if let Some(decoded) = decode_base64(manifest_b64) {
            if let Ok(m_json) = serde_json::from_slice::<Value>(&decoded) {
                if let Some(stream_url) = m_json
                    .pointer("/urls/0")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("http"))
                {
                    let mime = m_json
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("audio/mp4")
                        .to_string();
                    return Some((stream_url.to_string(), mime));
                }
            }
        }
    }
    None
}

async fn get_hifi_hosts(client: &Client) -> Vec<String> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = hifi_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.fetched_at_secs) < 3600)
        {
            return cached.hosts.clone();
        }
    }

    let mut hosts: Vec<String> = DEFAULT_HIFI_HOSTS.iter().map(|s| (*s).to_string()).collect();

    if let Ok(resp) = client
        .get("https://raw.githubusercontent.com/kipavy/spotube-plugin-lossless-sources/main/sources.json")
        .timeout(Duration::from_secs(6))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                if let Some(arr) = json.get("sources").and_then(Value::as_array) {
                    let mut live = Vec::new();
                    for entry in arr {
                        let typ = entry.get("type").and_then(Value::as_str).unwrap_or("");
                        // P0-1: Only use hifi-api manifest mirrors (never raw /track/{id} endpoints)
                        if typ.eq_ignore_ascii_case("monochrome") {
                            continue;
                        }
                        let url = entry
                            .get("url")
                            .or_else(|| entry.get("baseUrl"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim_end_matches('/')
                            .to_string();
                        if url.starts_with("http") && !live.contains(&url) {
                            live.push(url);
                        }
                    }
                    for d in hosts {
                        if !live.contains(&d) {
                            live.push(d);
                        }
                    }
                    hosts = live;
                }
            }
        }
    }

    let mut guard = hifi_cache().write().await;
    *guard = Some(CachedHifiHosts {
        fetched_at_secs: now_secs,
        hosts: hosts.clone(),
    });
    hosts
}

/// Engine 1: HiFi-API manifest mirrors (real CDN AAC/FLAC URLs, ranked by score + duration).
async fn try_hifi_engine(
    client: &Client,
    track: &SpotifyTrack,
    quality: &AudioQuality,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let hosts = get_hifi_hosts(client).await;
    let query = format!("{} {}", track.artists.join(" "), track.name);
    let encoded_q = urlencoding::encode(query.trim());
    let hifi_quality = match quality {
        AudioQuality::Low => "LOW",
        AudioQuality::Medium | AudioQuality::High => "HIGH",
        AudioQuality::Lossless => "LOSSLESS",
    };
    let target_dur = track.duration_ms / 1000;
    let mut last_err = "no match".to_string();

    for base in hosts.iter().take(6) {
        let search_url = format!("{base}/search/?s={encoded_q}");
        let Ok(resp) = client
            .get(&search_url)
            .timeout(Duration::from_secs(4))
            .header("Accept", "application/json")
            .send()
            .await
        else {
            last_err = "connect err".to_string();
            continue;
        };
        if !resp.status().is_success() {
            last_err = format!("search HTTP {}", resp.status().as_u16());
            continue;
        }
        let Ok(json) = resp.json::<Value>().await else {
            continue;
        };
        let Some(items) = json
            .pointer("/data/items")
            .or_else(|| json.get("items"))
            .and_then(Value::as_array)
        else {
            continue;
        };

        let mut scored: Vec<(i64, String, String, String)> = Vec::new();
        for item in items.iter().take(10) {
            let title = item.get("title").and_then(Value::as_str).unwrap_or("");
            let artist = item
                .pointer("/artist/name")
                .or_else(|| item.pointer("/artists/0/name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let dur = item.get("duration").and_then(Value::as_u64).unwrap_or(0);
            let Some(sc) = score_text_match(&track.name, &track.artists, target_dur, title, artist, dur) else {
                continue;
            };
            let Some(tid) = item
                .get("id")
                .and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string())))
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            scored.push((sc, tid, title.to_string(), artist.to_string()));
        }
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));

        for (_, tid, title, artist) in scored.into_iter().take(2) {
            let track_url = format!("{base}/track/?id={tid}&quality={hifi_quality}");
            let Ok(t_resp) = client
                .get(&track_url)
                .timeout(Duration::from_secs(8))
                .header("Accept", "application/json")
                .send()
                .await
            else {
                continue;
            };
            if !t_resp.status().is_success() {
                last_err = format!("track HTTP {}", t_resp.status().as_u16());
                continue;
            }
            let Ok(t_json) = t_resp.json::<Value>().await else {
                continue;
            };
            let Some((cdn_url, mime)) = parse_hifi_track_payload(&t_json, hifi_quality) else {
                last_err = "no manifest url".to_string();
                continue;
            };
            let stream = ResolvedStream {
                url: cdn_url,
                provider: "hifi".to_string(),
                source_id: tid.clone(),
                title: format!("{artist} - {title}"),
                mime_type: mime.clone(),
                user_agent: None,
            };
            let ext = mime_to_ext(&mime);
            let dest = dest_dir.join(format!("{file_prefix}_hifi_{tid}.{ext}"));
            match stream_url_to_verified_file(client, &stream, &dest).await {
                Ok(size) => return Ok((stream, dest, size)),
                Err(e) => last_err = format!("cdn {e}"),
            }
        }
    }

    Err(last_err)
}

async fn fetch_soundcloud_client_id(client: &Client) -> Option<String> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = sc_client_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.fetched_at_secs) < 21_600)
        {
            return Some(cached.client_id.clone());
        }
    }

    let html = client
        .get("https://soundcloud.com/")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;

    let mut script_urls: Vec<String> = Vec::new();
    for part in html.split("src=\"") {
        if let Some(end) = part.find('"') {
            let src = &part[..end];
            if src.starts_with("https://a-v2.sndcdn.com/assets/") && src.ends_with(".js") {
                script_urls.push(src.to_string());
            }
        }
    }

    for js_url in script_urls.into_iter().rev().take(3) {
        let Ok(resp) = client.get(&js_url).timeout(Duration::from_secs(10)).send().await else {
            continue;
        };
        let Ok(js) = resp.text().await else {
            continue;
        };
        for needle in ["client_id:\"", "client_id=\"", "client_id:'"] {
            if let Some(pos) = js.find(needle) {
                let rest = &js[pos + needle.len()..];
                if let Some(cid) = rest.split(['"', '\'']).next() {
                    if cid.len() == 32 && cid.chars().all(|c| c.is_ascii_alphanumeric()) {
                        let cid_str = cid.to_string();
                        let mut guard = sc_client_cache().write().await;
                        *guard = Some(CachedSoundCloudClientId {
                            fetched_at_secs: now_secs,
                            client_id: cid_str.clone(),
                        });
                        return Some(cid_str);
                    }
                }
            }
        }
    }
    None
}

/// Engine 2: SoundCloud v2 direct progressive MP3 (zero YouTube, Iran/VPN friendly).
async fn try_soundcloud_engine(
    client: &Client,
    track: &SpotifyTrack,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let cid = fetch_soundcloud_client_id(client)
        .await
        .ok_or_else(|| "no client_id".to_string())?;

    let query = format!("{} {}", track.artists.join(" "), track.name);
    let search_url = format!(
        "https://api-v2.soundcloud.com/search/tracks?q={}&client_id={}&limit=20",
        urlencoding::encode(query.trim()),
        urlencoding::encode(&cid)
    );
    let resp = client
        .get(&search_url)
        .timeout(Duration::from_secs(10))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("net err: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("search HTTP {}", resp.status().as_u16()));
    }
    let json: Value = resp.json().await.map_err(|e| format!("json err: {e}"))?;
    let collection = json
        .get("collection")
        .and_then(Value::as_array)
        .ok_or_else(|| "no results".to_string())?;

    let target_dur = track.duration_ms / 1000;
    let mut scored: Vec<(i64, &Value)> = Vec::new();
    for item in collection.iter().take(20) {
        let policy = item.get("policy").and_then(Value::as_str).unwrap_or("ALLOW");
        if policy.eq_ignore_ascii_case("BLOCK") || policy.eq_ignore_ascii_case("SNIP") {
            continue;
        }
        let duration = item.get("duration").and_then(Value::as_u64).unwrap_or(0);
        let full_duration = item.get("full_duration").and_then(Value::as_u64).unwrap_or(duration);
        if full_duration > 45_000 && duration <= 35_000 {
            continue;
        }
        let title = item.get("title").and_then(Value::as_str).unwrap_or("");
        let user = item.pointer("/user/username").and_then(Value::as_str).unwrap_or("");
        if let Some(sc) = score_text_match(&track.name, &track.artists, target_dur, title, user, duration / 1000) {
            scored.push((sc, item));
        }
    }
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut last_err = "no free mp3/hls stream".to_string();
    for (_, item) in scored.into_iter().take(8) {
        let Some(transcodings) = item.pointer("/media/transcodings").and_then(Value::as_array) else {
            continue;
        };
        // Prefer progressive MP3 first, then HLS audio/mpeg (which SoundCloud uses for most tracks)
        let picked = transcodings
            .iter()
            .find(|t| {
                t.pointer("/format/protocol").and_then(Value::as_str) == Some("progressive")
                    && !t.get("snipped").and_then(Value::as_bool).unwrap_or(false)
            })
            .or_else(|| {
                transcodings.iter().find(|t| {
                    t.pointer("/format/protocol").and_then(Value::as_str) == Some("hls")
                        && t.pointer("/format/mime_type")
                            .and_then(Value::as_str)
                            .map(|m| m.contains("mpeg"))
                            .unwrap_or(false)
                        && !t.get("snipped").and_then(Value::as_bool).unwrap_or(false)
                })
            })
            .or_else(|| {
                transcodings.iter().find(|t| {
                    t.pointer("/format/protocol").and_then(Value::as_str) == Some("progressive")
                })
            })
            .or_else(|| {
                transcodings.iter().find(|t| {
                    t.pointer("/format/protocol").and_then(Value::as_str) == Some("hls")
                        && t.pointer("/format/mime_type")
                            .and_then(Value::as_str)
                            .map(|m| m.contains("mpeg"))
                            .unwrap_or(false)
                })
            });

        let Some(transcoding) = picked else {
            continue;
        };
        let is_hls = transcoding.pointer("/format/protocol").and_then(Value::as_str) == Some("hls");
        let Some(t_url) = transcoding.get("url").and_then(Value::as_str) else {
            continue;
        };
        let track_auth = item.get("track_authorization").and_then(Value::as_str).unwrap_or("");
        let sep = if t_url.contains('?') { '&' } else { '?' };
        let resolve_url = if track_auth.is_empty() {
            format!("{t_url}{sep}client_id={cid}")
        } else {
            format!(
                "{t_url}{sep}client_id={cid}&track_authorization={}",
                urlencoding::encode(track_auth)
            )
        };

        let Ok(r_resp) = client.get(&resolve_url).timeout(Duration::from_secs(8)).header("Origin", "https://soundcloud.com").header("Referer", "https://soundcloud.com/").send().await else {
            continue;
        };
        if !r_resp.status().is_success() {
            last_err = format!("resolve HTTP {}", r_resp.status().as_u16());
            continue;
        }
        let Ok(r_json) = r_resp.json::<Value>().await else {
            continue;
        };
        let Some(cdn_url) = r_json.get("url").and_then(Value::as_str).filter(|u| u.starts_with("http")) else {
            continue;
        };

        let sid = item.get("id").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_else(|| "sc".to_string());
        let title = item.get("title").and_then(Value::as_str).unwrap_or(&track.name).to_string();
        let stream = ResolvedStream {
            url: cdn_url.to_string(),
            provider: if is_hls { "soundcloud-hls".to_string() } else { "soundcloud".to_string() },
            source_id: sid.clone(),
            title,
            mime_type: "audio/mpeg".to_string(),
            user_agent: None,
        };
        let dest = dest_dir.join(format!("{file_prefix}_sc_{sid}.mp3"));
        let dl_res = if is_hls {
            stream_hls_mp3_to_verified_file(client, cdn_url, &dest).await
        } else {
            stream_url_to_verified_file(client, &stream, &dest).await
        };
        match dl_res {
            Ok(size) => return Ok((stream, dest, size)),
            Err(e) => last_err = format!("cdn {e}"),
        }
    }

    Err(last_err)
}

/// Official JioSaavn Direct API (www.jiosaavn.com/api.php — no dead third-party wrappers, 320kbps AAC/M4A).
async fn try_jiosaavn_engine(
    client: &Client,
    track: &SpotifyTrack,
    quality: &AudioQuality,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let query = format!("{} {}", track.artists.join(" "), track.name);
    let search_url = format!(
        "https://www.jiosaavn.com/api.php?__call=search.getResults&_format=json&_marker=0&api_version=4&ctx=web6dot0&n=10&p=1&q={}",
        urlencoding::encode(query.trim())
    );
    let resp = client
        .get(&search_url)
        .timeout(Duration::from_secs(10))
        .header("Accept", "application/json")
        .header("Referer", "https://www.jiosaavn.com/")
        .send()
        .await
        .map_err(|e| format!("net err: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("search HTTP {}", resp.status().as_u16()));
    }
    let text = resp.text().await.map_err(|e| format!("read err: {e}"))?;
    let json: Value = serde_json::from_str(text.trim()).map_err(|e| format!("json err: {e}"))?;
    let results = json
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| "no results".to_string())?;

    let target_dur = track.duration_ms / 1000;
    let mut scored: Vec<(i64, &Value)> = Vec::new();
    for song in results {
        let sname = song
            .get("title")
            .or_else(|| song.get("song"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let primary_artist = song
            .pointer("/more_info/artistMap/primary_artists/0/name")
            .or_else(|| song.get("subtitle"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let dur = song
            .pointer("/more_info/duration")
            .or_else(|| song.get("duration"))
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        if let Some(sc) = score_text_match(&track.name, &track.artists, target_dur, sname, primary_artist, dur) {
            scored.push((sc, song));
        }
    }
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));

    let preferred_bitrate = match quality {
        AudioQuality::Low => "96",
        AudioQuality::Medium => "160",
        AudioQuality::High | AudioQuality::Lossless => "320",
    };

    let mut last_err = "no match".to_string();
    for (_, song) in scored.into_iter().take(3) {
        let Some(enc_url) = song
            .pointer("/more_info/encrypted_media_url")
            .or_else(|| song.get("encrypted_media_url"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let has_320 = song
            .pointer("/more_info/320kbps")
            .and_then(Value::as_str)
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let bitrate = if preferred_bitrate == "320" && !has_320 {
            "160"
        } else {
            preferred_bitrate
        };

        let token_url = format!(
            "https://www.jiosaavn.com/api.php?__call=song.generateAuthToken&url={}&bitrate={}&api_version=4&_format=json&ctx=web6dot0&_marker=0",
            urlencoding::encode(enc_url),
            bitrate
        );
        let Ok(t_resp) = client
            .get(&token_url)
            .timeout(Duration::from_secs(10))
            .header("Accept", "application/json")
            .header("Referer", "https://www.jiosaavn.com/")
            .send()
            .await
        else {
            last_err = "auth token net err".to_string();
            continue;
        };
        if !t_resp.status().is_success() {
            last_err = format!("auth token HTTP {}", t_resp.status().as_u16());
            continue;
        }
        let Ok(t_text) = t_resp.text().await else {
            continue;
        };
        let Ok(t_json) = serde_json::from_str::<Value>(t_text.trim()) else {
            continue;
        };
        let Some(auth_url) = t_json
            .get("auth_url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("http"))
        else {
            last_err = "no auth_url".to_string();
            continue;
        };

        let sid = song.get("id").and_then(Value::as_str).unwrap_or("saavn").to_string();
        let sname = song
            .get("title")
            .or_else(|| song.get("song"))
            .and_then(Value::as_str)
            .unwrap_or(&track.name)
            .to_string();
        let stream = ResolvedStream {
            url: auth_url.to_string(),
            provider: "jiosaavn".to_string(),
            source_id: sid.clone(),
            title: sname,
            mime_type: "audio/mp4".to_string(),
            user_agent: None,
        };
        let dest = dest_dir.join(format!("{file_prefix}_saavn_{sid}.m4a"));
        match stream_url_to_verified_file(client, &stream, &dest).await {
            Ok(size) => return Ok((stream, dest, size)),
            Err(e) => last_err = format!("cdn {e}"),
        }
    }

    Err(last_err)
}

async fn fetch_anonymous_visitor_data(client: &Client) -> Option<String> {
    let now_secs = chrono::Utc::now().timestamp().max(0) as u64;
    {
        let guard = visitor_cache().read().await;
        if let Some(cached) = guard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.fetched_at_secs) < 3600)
        {
            return Some(cached.visitor_id.clone());
        }
    }

    let resp = client
        .get("https://www.youtube.com/sw.js_data")
        .timeout(Duration::from_secs(8))
        .header("Accept", "application/json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    let trimmed = text.trim_start_matches(")]}'").trim();
    let json: Value = serde_json::from_str(trimmed).ok()?;
    let visitor = json
        .pointer("/0/2/0/0/13")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?
        .to_string();

    let mut guard = visitor_cache().write().await;
    *guard = Some(CachedVisitorData {
        fetched_at_secs: now_secs,
        visitor_id: visitor.clone(),
    });
    Some(visitor)
}

pub fn score_candidate(track: &SpotifyTrack, candidate: &AudioCandidate) -> i64 {
    score_text_match(
        &track.name,
        &track.artists,
        track.duration_ms / 1000,
        &candidate.title,
        &candidate.uploader,
        candidate.duration_secs,
    )
    .unwrap_or(-1000)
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
                        let dur_text = vr.pointer("/lengthText/simpleText").and_then(Value::as_str).unwrap_or("");
                        let thumb = vr.pointer("/thumbnail/thumbnails/0/url").and_then(Value::as_str).map(String::from);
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

async fn search_innertube(client: &Client, query: &str) -> Vec<AudioCandidate> {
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
        .timeout(Duration::from_secs(10))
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
        .timeout(Duration::from_secs(10))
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
    proxy: &ProxyConfig,
) -> AppResult<Vec<AudioCandidate>> {
    let query = format!("{} - {} audio", track.artists.join(" "), track.name);

    let mut yt_items = tokio::time::timeout(Duration::from_secs(7), search_innertube(client, &query))
        .await
        .unwrap_or_default();
    if !yt_items.is_empty() {
        yt_items.sort_by_key(|c| -score_candidate(track, c));
        return Ok(yt_items);
    }

    for base in PIPED_INSTANCES.iter().take(2) {
        let url = format!(
            "{base}/search?q={}&filter=music_songs",
            urlencoding::encode(&query)
        );
        if let Ok(resp) = client.get(&url).timeout(Duration::from_secs(5)).send().await {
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

    let proxy_arg = proxy.effective_cli_proxy_arg();
    if let Ok(Ok(mut items)) =
        tokio::task::spawn_blocking(move || search_with_ytdlp(&query, proxy_arg)).await
    {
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
            title: item.get("title").and_then(Value::as_str).unwrap_or("Unknown").to_string(),
            uploader: item.get("uploaderName").and_then(Value::as_str).unwrap_or("").to_string(),
            duration_secs: item.get("duration").and_then(Value::as_u64).unwrap_or(0),
            thumbnail_url: item.get("thumbnail").and_then(Value::as_str).map(String::from),
        });
    }
    out
}

fn ytdlp_managed_path() -> PathBuf {
    let bin_name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    app_data_dir().join("bin").join(bin_name)
}

fn deno_managed_path() -> PathBuf {
    let bin_name = if cfg!(windows) { "deno.exe" } else { "deno" };
    app_data_dir().join("bin").join(bin_name)
}

fn ffmpeg_managed_path() -> PathBuf {
    let bin_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    app_data_dir().join("bin").join(bin_name)
}

fn apply_proxy_env(cmd: &mut Command, proxy_arg: &Option<String>) {
    match proxy_arg.as_deref() {
        Some("") => {
            for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
                cmd.env_remove(k);
            }
        }
        Some(p) => {
            for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
                cmd.env(k, p);
            }
        }
        None => {}
    }
}

fn find_deno_binary() -> Option<PathBuf> {
    let managed = deno_managed_path();
    if managed.metadata().map(|m| m.len() > 10_000_000).unwrap_or(false) {
        return Some(managed);
    }
    let mut probe = Command::new("deno");
    apply_no_window(&mut probe);
    if probe.arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        return Some(PathBuf::from("deno"));
    }
    None
}

fn find_ffmpeg_binary() -> Option<PathBuf> {
    let managed = ffmpeg_managed_path();
    if managed.metadata().map(|m| m.len() > 5_000_000).unwrap_or(false) {
        return Some(managed);
    }
    let mut probe = Command::new("ffmpeg");
    apply_no_window(&mut probe);
    if probe.arg("-version").output().map(|o| o.status.success()).unwrap_or(false) {
        return Some(PathBuf::from("ffmpeg"));
    }
    None
}

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> bool {
    let _ = std::fs::create_dir_all(dest_dir);
    // Windows 10/11 includes `tar.exe` which extracts large ZIPs 10x faster than PowerShell Expand-Archive
    let mut tar_cmd = Command::new("tar");
    apply_no_window(&mut tar_cmd);
    tar_cmd.arg("-xf").arg(zip_path).arg("-C").arg(dest_dir);
    let tar_ok = tar_cmd.output().map(|o| o.status.success()).unwrap_or(false);
    if tar_ok {
        return true;
    }

    #[cfg(windows)]
    {
        let zip_arg = zip_path.to_string_lossy().replace('\'', "''");
        let dir_arg = dest_dir.to_string_lossy().replace('\'', "''");
        let mut ps = Command::new("powershell");
        apply_no_window(&mut ps);
        ps.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Expand-Archive -LiteralPath '{zip_arg}' -DestinationPath '{dir_arg}' -Force"),
        ]);
        if ps.output().map(|o| o.status.success()).unwrap_or(false) {
            return true;
        }
    }

    tar_ok
}

fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target_name) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(target_name))
            .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

/// yt-dlp needs a JavaScript runtime to solve YouTube challenges. Download Deno next to yt-dlp (Windows).
async fn ensure_deno_binary(client: &Client) -> Option<PathBuf> {
    if let Some(existing) = find_deno_binary() {
        return Some(existing);
    }
    if !cfg!(windows) {
        return None;
    }
    let managed = deno_managed_path();
    let url = "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 10_000_000 {
        return None;
    }
    let bin_dir = managed.parent()?.to_path_buf();
    std::fs::create_dir_all(&bin_dir).ok()?;
    let zip_path = bin_dir.join("deno.zip");
    std::fs::write(&zip_path, &bytes).ok()?;

    let zip_clone = zip_path.clone();
    let bin_clone = bin_dir.clone();
    let unpacked = tokio::task::spawn_blocking(move || extract_zip_archive(&zip_clone, &bin_clone))
        .await
        .unwrap_or(false);
    let _ = std::fs::remove_file(&zip_path);
    if unpacked && managed.exists() {
        Some(managed)
    } else {
        None
    }
}

/// Auto-manage `ffmpeg.exe` on Windows so `yt-dlp` can remux YouTube DASH M4A, HLS AAC, and convert WebM/Ogg Opus.
async fn ensure_ffmpeg_binary(client: &Client) -> Option<PathBuf> {
    if let Some(existing) = find_ffmpeg_binary() {
        return Some(existing);
    }
    if !cfg!(windows) {
        return None;
    }
    let managed = ffmpeg_managed_path();
    let url = "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip";
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(420))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        append_diag_log(&format!("ffmpeg download failed: HTTP {}", resp.status().as_u16()));
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 15_000_000 {
        append_diag_log(&format!("ffmpeg download too small: {} bytes", bytes.len()));
        return None;
    }
    let bin_dir = managed.parent()?.to_path_buf();
    std::fs::create_dir_all(&bin_dir).ok()?;
    let zip_path = bin_dir.join("ffmpeg_dl.zip");
    let extract_dir = bin_dir.join("ffmpeg_extract_tmp");
    let _ = std::fs::remove_dir_all(&extract_dir);
    std::fs::write(&zip_path, &bytes).ok()?;

    let zip_clone = zip_path.clone();
    let ext_clone = extract_dir.clone();
    let bin_clone = bin_dir.clone();
    let installed = tokio::task::spawn_blocking(move || {
        let ok = extract_zip_archive(&zip_clone, &ext_clone);
        let _ = std::fs::remove_file(&zip_clone);
        if !ok {
            let _ = std::fs::remove_dir_all(&ext_clone);
            return false;
        }
        for exe_name in ["ffmpeg.exe", "ffprobe.exe"] {
            if let Some(found) = find_file_recursive(&ext_clone, exe_name) {
                let target = bin_clone.join(exe_name);
                let _ = std::fs::remove_file(&target);
                let _ = std::fs::rename(&found, &target).or_else(|_| std::fs::copy(&found, &target).map(|_| ()));
            }
        }
        let _ = std::fs::remove_dir_all(&ext_clone);
        bin_clone.join("ffmpeg.exe").exists()
    })
    .await
    .unwrap_or(false);

    if installed && managed.exists() {
        append_diag_log("ffmpeg.exe installed successfully into managed bin directory");
        Some(managed)
    } else {
        append_diag_log("ffmpeg.exe extraction failed");
        None
    }
}

fn spawn_background_tool_fetches(client: &Client) {
    if find_deno_binary().is_none() {
        static DENO_FETCH_STARTED: AtomicBool = AtomicBool::new(false);
        if !DENO_FETCH_STARTED.swap(true, Ordering::SeqCst) {
            let c = client.clone();
            tokio::spawn(async move {
                if ensure_deno_binary(&c).await.is_none() {
                    DENO_FETCH_STARTED.store(false, Ordering::SeqCst);
                }
            });
        }
    }
    if find_ffmpeg_binary().is_none() {
        static FFMPEG_FETCH_STARTED: AtomicBool = AtomicBool::new(false);
        if !FFMPEG_FETCH_STARTED.swap(true, Ordering::SeqCst) {
            let c = client.clone();
            tokio::spawn(async move {
                if ensure_ffmpeg_binary(&c).await.is_none() {
                    FFMPEG_FETCH_STARTED.store(false, Ordering::SeqCst);
                }
            });
        }
    }
}

fn find_ytdlp_binary() -> Option<PathBuf> {
    let managed = ytdlp_managed_path();
    if managed.exists() && managed.metadata().map(|m| m.len() > 1_000_000).unwrap_or(false) {
        return Some(managed);
    }
    let mut probe = Command::new("yt-dlp");
    apply_no_window(&mut probe);
    if probe.arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        return Some(PathBuf::from("yt-dlp"));
    }
    None
}

async fn ensure_ytdlp_binary(client: &Client) -> Option<PathBuf> {
    let managed = ytdlp_managed_path();
    let fresh = managed
        .metadata()
        .ok()
        .filter(|m| m.len() > 1_000_000)
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .map(|age| age < Duration::from_secs(3 * 24 * 3600))
        .unwrap_or(false);
    if fresh {
        return Some(managed);
    }
    if let Some(path) = download_ytdlp(client).await {
        return Some(path);
    }
    find_ytdlp_binary()
}

async fn download_ytdlp(client: &Client) -> Option<PathBuf> {
    let download_url = if cfg!(windows) {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
    } else {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
    };

    let resp = client
        .get(download_url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 1_000_000 || (cfg!(windows) && !bytes.starts_with(b"MZ")) {
        return None;
    }

    let dest = ytdlp_managed_path();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    let tmp = dest.with_extension("new");
    std::fs::write(&tmp, &bytes).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    if std::fs::rename(&tmp, &dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(dest)
}

fn search_with_ytdlp(query: &str, proxy_arg: Option<String>) -> AppResult<Vec<AudioCandidate>> {
    let Some(bin) = find_ytdlp_binary() else {
        return Ok(Vec::new());
    };
    let mut cmd = Command::new(bin);
    apply_no_window(&mut cmd);
    apply_proxy_env(&mut cmd, &proxy_arg);
    cmd.args([
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--socket-timeout",
        "10",
    ]);
    if let Some(ref p) = proxy_arg {
        cmd.args(["--proxy", p]);
    }
    cmd.arg(format!("ytsearch6:{query}"));
    let output = cmd.output()?;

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
                    title: val.get("title").and_then(Value::as_str).unwrap_or("Unknown").to_string(),
                    uploader: val
                        .get("uploader")
                        .or_else(|| val.get("channel"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    duration_secs: val.get("duration").and_then(Value::as_f64).map(|d| d as u64).unwrap_or(0),
                    thumbnail_url: val.get("thumbnail").and_then(Value::as_str).map(String::from),
                });
            }
        }
    }
    Ok(items)
}

/// Inspect `youtube_cookies.txt` (without ever exposing cookie secret values) and auto-convert
/// Cookie-Editor JSON exports into Netscape `cookies.txt` format if needed.
fn prepare_and_inspect_youtube_cookies() -> (Option<PathBuf>, String) {
    let raw_path = app_data_dir().join("youtube_cookies.txt");
    let Ok(content) = std::fs::read_to_string(&raw_path) else {
        return (None, "Not found (using cookie-free clients)".to_string());
    };
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return (None, "youtube_cookies.txt is empty".to_string());
    }
    let is_json = trimmed.starts_with('[');

    // Auto-convert JSON array cookies (e.g. from Cookie-Editor default JSON export) into Netscape format
    let netscape_text = if is_json {
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(trimmed) else {
            return (None, "Invalid JSON in youtube_cookies.txt (export as Netscape format)".to_string());
        };
        let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
        for obj in arr {
            let Some(domain) = obj.get("domain").and_then(Value::as_str) else { continue };
            let Some(name) = obj.get("name").and_then(Value::as_str) else { continue };
            let Some(value) = obj.get("value").and_then(Value::as_str) else { continue };
            let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
            let path = obj.get("path").and_then(Value::as_str).unwrap_or("/");
            let secure = if obj.get("secure").and_then(Value::as_bool).unwrap_or(true) {
                "TRUE"
            } else {
                "FALSE"
            };
            let expiry = obj
                .get("expirationDate")
                .and_then(Value::as_f64)
                .map(|v| v as i64)
                .unwrap_or(0)
                .max(0);
            lines.push(format!("{domain}\t{include_sub}\t{path}\t{secure}\t{expiry}\t{name}\t{value}"));
        }
        let converted = lines.join("\n") + "\n";
        let conv_path = app_data_dir().join("youtube_cookies_netscape.txt");
        let _ = std::fs::write(&conv_path, &converted);
        converted
    } else {
        content
    };

    let active_path = if is_json {
        app_data_dir().join("youtube_cookies_netscape.txt")
    } else {
        raw_path
    };

    let now_ts = chrono::Utc::now().timestamp();
    let mut yt_count = 0usize;
    let mut has_auth = false;
    let mut expired_auth = false;

    for line in netscape_text.lines() {
        let l = line.trim();
        if l.is_empty() || (l.starts_with('#') && !l.starts_with("#HttpOnly_")) {
            continue;
        }
        let clean = l.strip_prefix("#HttpOnly_").unwrap_or(l);
        let cols: Vec<&str> = clean.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0];
        let expiry: i64 = cols[4].parse().unwrap_or(0);
        let name = cols[5];
        if domain.contains("youtube.com") || domain.contains("google.com") {
            yt_count += 1;
            if matches!(
                name,
                "SID" | "__Secure-1PSID" | "__Secure-3PSID" | "LOGIN_INFO" | "__Secure-1PSIDTS"
            ) {
                if expiry > 0 && expiry < now_ts {
                    expired_auth = true;
                } else {
                    has_auth = true;
                }
            }
        }
    }

    if yt_count == 0 {
        return (
            None,
            "No YouTube/Google tab-separated entries found (re-export in Netscape format)".to_string(),
        );
    }
    let detail = if has_auth {
        format!("{yt_count} entries · Logged-in session cookies present")
    } else if expired_auth {
        format!("{yt_count} entries · WARNING: Auth cookies appear expired")
    } else {
        format!("{yt_count} entries · WARNING: Logged-out cookies (no SID/__Secure-1PSID)")
    };
    (Some(active_path), detail)
}

fn pick_best_innertube_audio(json: &Value, quality: &AudioQuality) -> Option<(String, String)> {
    let formats = json
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)?;
    let target_bitrate: u64 = match quality {
        AudioQuality::Low => 96_000,
        AudioQuality::Medium => 160_000,
        AudioQuality::High | AudioQuality::Lossless => 256_000,
    };

    let mut best: Option<(u64, String, String)> = None;
    for fmt in formats {
        let mime = fmt.get("mimeType").and_then(Value::as_str).unwrap_or("");
        // Symphonia decodes AAC/MP4, MP3, and Ogg Vorbis, NOT WebM/Opus
        if !mime.starts_with("audio/") || mime.contains("opus") || mime.contains("webm") {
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
        let format_bonus = if mime.contains("audio/mp4") { 0 } else { 250_000 };
        let rank = dist + format_bonus;
        if best.as_ref().map(|b| rank < b.0).unwrap_or(true) {
            best = Some((rank, url.to_string(), mime.to_string()));
        }
    }
    best.map(|(_, u, m)| (u, m))
}

async fn try_innertube_engine(
    client: &Client,
    source_id: &str,
    title: &str,
    quality: &AudioQuality,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    if source_id.is_empty() {
        return Err("no video id".to_string());
    }
    let visitor = fetch_anonymous_visitor_data(client).await;
    let mut last_status = "no response".to_string();

    let clients = [
        (
            "ANDROID_VR",
            "28",
            "1.65.10",
            "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "ANDROID_VR",
                        "clientVersion": "1.65.10",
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
        ),
        (
            "IOS",
            "5",
            "21.26.4",
            "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "IOS",
                        "clientVersion": "21.26.4",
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
        ),
        (
            "ANDROID",
            "3",
            "21.26.364",
            "com.google.android.youtube/21.26.364 (Linux; U; Android 15; en_US; Pixel 9 Pro Build/AP3A.241105.008) gzip",
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "ANDROID",
                        "clientVersion": "21.26.364",
                        "deviceMake": "Google",
                        "deviceModel": "Pixel 9 Pro",
                        "androidSdkVersion": 35,
                        "osName": "Android",
                        "osVersion": "15",
                        "hl": "en",
                        "gl": "US"
                    }
                },
                "videoId": source_id,
                "contentCheckOk": true,
                "racyCheckOk": true
            }),
        ),
    ];

    let endpoints = [
        "https://music.youtube.com/youtubei/v1/player?prettyPrint=false",
        "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
    ];

    for (name, client_num, client_ver, ua, mut payload) in clients {
        if let Some(ref vis) = visitor {
            payload["context"]["client"]["visitorData"] = Value::String(vis.clone());
        }
        for endpoint in endpoints {
            let mut req = client
                .post(endpoint)
                .timeout(Duration::from_secs(10))
                .header("User-Agent", ua)
                .header("X-YouTube-Client-Name", client_num)
                .header("X-YouTube-Client-Version", client_ver)
                .header("Content-Type", "application/json")
                .json(&payload);

            if let Some(ref vis) = visitor {
                req = req.header("X-Goog-Visitor-Id", vis);
            }

            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(json) = resp.json::<Value>().await {
                        if let Some((url, mime)) = pick_best_innertube_audio(&json, quality) {
                            let stream = ResolvedStream {
                                url,
                                provider: format!("youtube ({name})"),
                                source_id: source_id.to_string(),
                                title: title.to_string(),
                                mime_type: mime.clone(),
                                user_agent: Some(ua.to_string()),
                            };
                            let ext = mime_to_ext(&mime);
                            let dest = dest_dir.join(format!("{file_prefix}_yt_{source_id}.{ext}"));
                            match stream_url_to_verified_file(client, &stream, &dest).await {
                                Ok(size) => {
                                    if is_decodable(&dest) {
                                        return Ok((stream, dest, size));
                                    }
                                    let _ = std::fs::remove_file(&dest);
                                    last_status = format!("{name}:undecodable container");
                                    continue;
                                }
                                Err(e) => {
                                    last_status = format!("{name}:cdn {e}");
                                    continue;
                                }
                            }
                        }
                        let play_status = json
                            .pointer("/playabilityStatus/status")
                            .and_then(Value::as_str)
                            .unwrap_or("NO_FORMATS");
                        last_status = format!("{name}:{play_status}");
                        break;
                    }
                }
                Ok(resp) => {
                    last_status = format!("{name}:HTTP {}", resp.status().as_u16());
                }
                Err(e) => {
                    last_status = format!("{name}:{e}");
                }
            }
        }
    }

    Err(last_status)
}

/// Transcode an undecodable container (such as WebM/Opus, Ogg/Opus, or raw DASH/HLS M4A) into standard MP3 using FFmpeg.
fn transcode_to_mp3_with_ffmpeg(ffmpeg_bin: &Path, input_path: &Path, output_mp3: &Path) -> bool {
    let _ = std::fs::remove_file(output_mp3);
    let mut cmd = Command::new(ffmpeg_bin);
    apply_no_window(&mut cmd);
    cmd.args(["-y", "-v", "error", "-i"])
        .arg(input_path)
        .args(["-vn", "-acodec", "libmp3lame", "-q:a", "2"])
        .arg(output_mp3);
    if cmd.output().map(|o| o.status.success()).unwrap_or(false)
        && is_valid_audio_file(output_mp3)
        && is_decodable(output_mp3)
    {
        return true;
    }
    let _ = std::fs::remove_file(output_mp3);
    false
}

/// Run `yt-dlp` into a unique temp file with `%(ext)s`, verify both magic bytes AND `rodio` decodability
/// (auto-remuxing/transcoding via `ffmpeg` when available), and return `(final_path, mime_type, size_bytes)`.
#[allow(clippy::too_many_arguments)]
async fn run_ytdlp_to_file(
    bin: PathBuf,
    vid_or_search: String,
    dest_dir: PathBuf,
    final_stem: String,
    is_soundcloud: bool,
    proxy_arg: Option<String>,
    use_remote_ejs: bool,
    extra_args: Vec<String>,
) -> Result<(PathBuf, String, u64), String> {
    let seq = YTDLP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_prefix = format!("{final_stem}_ytdlp_t{seq}");
    let out_tmpl = dest_dir
        .join(format!("{temp_prefix}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let deno_opt = find_deno_binary();
    let ffmpeg_opt = find_ffmpeg_binary();
    let ffmpeg_for_cmd = ffmpeg_opt.clone();
    let proxy_clone = proxy_arg.clone();
    let target_clone = vid_or_search.clone();

    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(bin);
        apply_no_window(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PYTHONUTF8", "1");
        apply_proxy_env(&mut cmd, &proxy_clone);

        let fmt_selector = match (is_soundcloud, ffmpeg_for_cmd.is_some()) {
            (true, true) => "http_mp3_128/hls_mp3_128/bestaudio/best",
            (true, false) => "http_mp3_128/hls_mp3_128/bestaudio[acodec=mp3]/bestaudio[ext=mp3]",
            (false, true) => "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/bestaudio[acodec=mp3]/bestaudio/best",
            (false, false) => {
                "bestaudio[acodec^=mp4a][protocol^=http]/bestaudio[acodec=mp3]/bestaudio[acodec=vorbis]/bestaudio[ext=m4a]"
            }
        };

        cmd.args([
            "-f",
            fmt_selector,
            "-o",
            &out_tmpl,
            "--no-playlist",
            "--no-part",
            "--no-check-certificates",
            "--socket-timeout",
            "15",
            "--retries",
            "2",
            "--fragment-retries",
            "2",
            "-v",
        ]);

        if let Some(ref ff) = ffmpeg_for_cmd {
            cmd.arg("--ffmpeg-location").arg(ff);
            cmd.args(["--fixup", "detect_or_warn"]);
        }
        if let Some(ref deno) = deno_opt {
            cmd.args(["--js-runtimes", &format!("deno:{}", deno.display())]);
            if use_remote_ejs {
                cmd.args(["--remote-components", "ejs:github"]);
            }
        }
        if let Some(ref p) = proxy_clone {
            cmd.args(["--proxy", p]);
        }
        for a in extra_args {
            cmd.arg(a);
        }
        cmd.arg(target_clone);
        cmd.output()
    })
    .await
    .map_err(|e| format!("task err: {e}"))?
    .map_err(|e| format!("exec err: {e}"))?;

    // Locate any file produced for `temp_prefix.*`
    let mut produced_files: Vec<PathBuf> = std::fs::read_dir(&dest_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with(&temp_prefix))
                    .unwrap_or(false)
        })
        .collect();
    produced_files.sort();
    let produced = produced_files.first().cloned();

    if out.status.success() {
        if let Some(ref prod_path) = produced {
            let ext = prod_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("m4a")
                .to_ascii_lowercase();

            // Path A: Directly decodable by rodio/symphonia (zero CPU re-encoding!)
            if is_valid_audio_file(prod_path) && is_decodable(prod_path) {
                let size = std::fs::metadata(prod_path).map(|m| m.len()).unwrap_or(0);
                let final_path = dest_dir.join(format!("{final_stem}.{ext}"));
                let _ = std::fs::remove_file(&final_path);
                std::fs::rename(prod_path, &final_path).map_err(|e| format!("rename err: {e}"))?;
                for extra in produced_files.iter().skip(1) {
                    let _ = std::fs::remove_file(extra);
                }
                return Ok((final_path, ext_to_mime(&ext).to_string(), size));
            }

            // Path B: File downloaded (e.g. WebM/Opus 251, Ogg/Opus, or DASH M4A) — transcode to standard MP3 via FFmpeg!
            if let Some(ref ff) = ffmpeg_opt {
                let converted_tmp = dest_dir.join(format!("{temp_prefix}_conv.mp3"));
                let ff_clone = ff.clone();
                let in_clone = prod_path.clone();
                let out_clone = converted_tmp.clone();
                let transcoded = tokio::task::spawn_blocking(move || {
                    transcode_to_mp3_with_ffmpeg(&ff_clone, &in_clone, &out_clone)
                })
                .await
                .unwrap_or(false);

                if transcoded {
                    let size = std::fs::metadata(&converted_tmp).map(|m| m.len()).unwrap_or(0);
                    let final_path = dest_dir.join(format!("{final_stem}.mp3"));
                    let _ = std::fs::remove_file(&final_path);
                    for p in &produced_files {
                        let _ = std::fs::remove_file(p);
                    }
                    std::fs::rename(&converted_tmp, &final_path)
                        .map_err(|e| format!("rename err: {e}"))?;
                    return Ok((final_path, "audio/mpeg".to_string(), size));
                }
                let _ = std::fs::remove_file(&converted_tmp);
            }
        }
    }

    // Gather complete diagnostic details (file size, magic hex bytes, exit code, and stderr tail)
    let file_diag = match produced.as_ref() {
        None => "no_output_file".to_string(),
        Some(p) => {
            let sz = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let mut head = [0u8; 24];
            let n = File::open(p).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
            let hex: String = head[..n].iter().map(|b| format!("{b:02x}")).collect();
            format!(
                "file={} ({}B, magic={})",
                p.file_name().and_then(|s| s.to_str()).unwrap_or("?"),
                sz,
                hex
            )
        }
    };
    for p in &produced_files {
        let _ = std::fs::remove_file(p);
    }

    let stderr = String::from_utf8_lossy(&out.stderr);
    let tail_lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rev()
        .take(18)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    append_diag_log(&format!(
        "yt-dlp attempt failed (target={}, code={:?}, {}, ffmpeg={}): {}",
        vid_or_search,
        out.status.code(),
        file_diag,
        ffmpeg_opt.is_some(),
        tail_lines.join(" || ")
    ));

    if stderr.contains("writing DASH m4a") && ffmpeg_opt.is_none() {
        return Err(
            "DASH m4a container requires FFmpeg (click 'Install / Repair Audio Tools' in Settings)"
                .to_string(),
        );
    }
    if stderr.contains("Requested format is not available") {
        return Err(
            "no compatible audio format returned by YouTube for this client/cookie".to_string(),
        );
    }
    if stderr.contains("not a bot") || stderr.contains("Sign in to confirm") {
        return Err("YouTube bot check triggered for this IP/cookie".to_string());
    }
    if stderr.contains("Video unavailable") {
        return Err("video unavailable on this client/region".to_string());
    }
    let err_line = stderr
        .lines()
        .rev()
        .find(|l| l.contains("ERROR:") || l.contains("Error"))
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("yt-dlp failed")
        .trim();
    Err(format!(
        "{} ({})",
        err_line.chars().take(110).collect::<String>(),
        file_diag
    ))
}

async fn try_ytdlp_youtube_only(
    client: &Client,
    source_id: &str,
    track: &SpotifyTrack,
    proxy: &ProxyConfig,
    dest_dir: &Path,
    file_prefix: &str,
    mode_filter: Option<bool>,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let Some(bin) = ensure_ytdlp_binary(client).await else {
        return Err("yt-dlp unavailable".to_string());
    };
    spawn_background_tool_fetches(client);

    let proxy_arg = proxy.effective_cli_proxy_arg();
    let target = if source_id.is_empty() {
        format!("ytsearch1:{} {}", track.artists.join(" "), track.name)
    } else {
        format!("https://www.youtube.com/watch?v={source_id}")
    };

    let (cookie_file_opt, _) = prepare_and_inspect_youtube_cookies();
    let browser_cookie = std::fs::read_to_string(app_data_dir().join("youtube_browser.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // Build non-exclusive ordered attempts:
    // 1) Cookie-compatible non-SABR clients (`web_creator,tv,mweb`) if cookies exist
    // 2) Cookie-free mobile/VR clients (`android_vr,ios,tv_simply`) — never blocked by expired cookies or missing PO tokens!
    // 3) Default yt-dlp with cookies + remote EJS fallback
    let mut attempts: Vec<(&str, bool, bool, Vec<String>)> = Vec::new();

    if let Some(ref cpath) = cookie_file_opt {
        let cstr = cpath.to_string_lossy().to_string();
        attempts.push((
            "yt-dlp (cookies · web_creator/tv)",
            true,
            false,
            vec![
                "--cookies".to_string(),
                cstr.clone(),
                "--extractor-args".to_string(),
                "youtube:player_client=web_creator,tv,mweb".to_string(),
            ],
        ));
        attempts.push((
            "yt-dlp (no-cookie · android_vr/ios)",
            false,
            false,
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr,ios,tv_simply".to_string(),
            ],
        ));
        attempts.push((
            "yt-dlp (cookies · default+ejs)",
            true,
            true,
            vec!["--cookies".to_string(), cstr],
        ));
    } else if let Some(browser) = browser_cookie {
        attempts.push((
            "yt-dlp (browser cookies)",
            true,
            false,
            vec![
                "--cookies-from-browser".to_string(),
                browser,
                "--extractor-args".to_string(),
                "youtube:player_client=web_creator,tv,mweb".to_string(),
            ],
        ));
        attempts.push((
            "yt-dlp (no-cookie · android_vr/ios)",
            false,
            false,
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr,ios,tv_simply".to_string(),
            ],
        ));
    } else {
        attempts.push((
            "yt-dlp (android_vr/ios)",
            false,
            false,
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr,ios,tv_simply".to_string(),
            ],
        ));
        attempts.push((
            "yt-dlp (tv/mweb+ejs)",
            false,
            true,
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=tv,mweb".to_string(),
            ],
        ));
    }

    let mut errors = Vec::new();
    for (label, uses_cookies, use_remote_ejs, extra) in attempts {
        if let Some(want_cookies) = mode_filter {
            if uses_cookies != want_cookies {
                continue;
            }
        }
        match run_ytdlp_to_file(
            bin.clone(),
            target.clone(),
            dest_dir.to_path_buf(),
            format!("{file_prefix}_yt"),
            false,
            proxy_arg.clone(),
            use_remote_ejs,
            extra,
        )
        .await
        {
            Ok((final_path, mime_type, size)) => {
                return Ok((
                    ResolvedStream {
                        url: String::new(),
                        provider: label.to_string(),
                        source_id: source_id.to_string(),
                        title: track.name.clone(),
                        mime_type,
                        user_agent: None,
                    },
                    final_path,
                    size,
                ));
            }
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }

    if errors.is_empty() {
        Err("skipped (cookies not configured)".to_string())
    } else {
        Err(errors.join(" | "))
    }
}

async fn try_ytdlp_soundcloud_fallback(
    client: &Client,
    source_id: &str,
    track: &SpotifyTrack,
    proxy: &ProxyConfig,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let Some(bin) = ensure_ytdlp_binary(client).await else {
        return Err("yt-dlp unavailable".to_string());
    };
    let proxy_arg = proxy.effective_cli_proxy_arg();
    let sc_target = format!("scsearch1:{} {}", track.artists.join(" "), track.name);
    let (final_path, mime_type, size) = run_ytdlp_to_file(
        bin,
        sc_target,
        dest_dir.to_path_buf(),
        format!("{file_prefix}_ytsc"),
        true,
        proxy_arg,
        false,
        vec![],
    )
    .await?;
    Ok((
        ResolvedStream {
            url: String::new(),
            provider: "yt-dlp (soundcloud)".to_string(),
            source_id: source_id.to_string(),
            title: track.name.clone(),
            mime_type,
            user_agent: None,
        },
        final_path,
        size,
    ))
}

async fn try_piped_engine(
    client: &Client,
    source_id: &str,
    title: &str,
    quality: &AudioQuality,
    dest_dir: &Path,
    file_prefix: &str,
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    if source_id.is_empty() {
        return Err("no video id".to_string());
    }
    let mut last_err = "unreachable".to_string();
    for base in PIPED_INSTANCES {
        let url = format!("{base}/streams/{source_id}");
        if let Ok(resp) = client.get(&url).timeout(Duration::from_secs(7)).send().await {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    if let Some((stream_url, mime)) = pick_best_piped_audio(&json, quality) {
                        let stream = ResolvedStream {
                            url: stream_url,
                            provider: "piped".to_string(),
                            source_id: source_id.to_string(),
                            title: title.to_string(),
                            mime_type: mime.clone(),
                            user_agent: None,
                        };
                        let ext = mime_to_ext(&mime);
                        let dest = dest_dir.join(format!("{file_prefix}_piped_{source_id}.{ext}"));
                        match stream_url_to_verified_file(client, &stream, &dest).await {
                            Ok(size) => return Ok((stream, dest, size)),
                            Err(e) => last_err = format!("cdn {e}"),
                        }
                    }
                }
            } else {
                last_err = format!("HTTP {}", resp.status().as_u16());
            }
        }
    }
    Err(last_err)
}

/// Unified multi-engine streaming failover resolver.
/// Every engine result is verified with `check_playable` (`rodio::Decoder`) before returning,
/// so an undecodable container on one engine cleanly falls through to the next engine.
#[allow(clippy::too_many_arguments)]
pub async fn download_verified_audio_to_dir(
    client: &Client,
    track: &SpotifyTrack,
    yt_source_id: &str,
    yt_title: &str,
    quality: &AudioQuality,
    proxy: &ProxyConfig,
    dest_dir: &Path,
    file_prefix: &str,
) -> AppResult<(ResolvedStream, PathBuf, u64)> {
    let _ = std::fs::create_dir_all(dest_dir);
    let mut errors: Vec<String> = Vec::new();

    // 1. Primary: yt-dlp YouTube (tries cookie-compatible non-SABR clients -> cookie-free Android VR/iOS -> default+EJS)
    match with_budget(
        85,
        try_ytdlp_youtube_only(client, yt_source_id, track, proxy, dest_dir, file_prefix, None),
    )
    .await
    .and_then(check_playable)
    {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("yt-dlp: {e}")),
    }

    // 2. Direct YouTube InnerTube (ANDROID_VR / IOS AAC/M4A — fast pure-Rust fallback)
    if !yt_source_id.is_empty() {
        match with_budget(
            15,
            try_innertube_engine(client, yt_source_id, yt_title, quality, dest_dir, file_prefix),
        )
        .await
        .and_then(check_playable)
        {
            Ok(res) => return Ok(res),
            Err(e) => errors.push(format!("InnerTube: {e}")),
        }
    }

    // 3. Direct SoundCloud v2 API (progressive & HLS MP3 with duration/artist match verification — immune to YouTube bot checks)
    match with_budget(
        25,
        try_soundcloud_engine(client, track, dest_dir, file_prefix),
    )
    .await
    .and_then(check_playable)
    {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("SoundCloud: {e}")),
    }

    // 4. HiFi-API manifest mirrors (direct CDN AAC/FLAC, zero YouTube)
    match with_budget(
        18,
        try_hifi_engine(client, track, quality, dest_dir, file_prefix),
    )
    .await
    .and_then(check_playable)
    {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("HiFi: {e}")),
    }

    // 5. Official JioSaavn Direct API (320kbps AAC/M4A, zero YouTube)
    match with_budget(
        15,
        try_jiosaavn_engine(client, track, quality, dest_dir, file_prefix),
    )
    .await
    .and_then(check_playable)
    {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("JioSaavn: {e}")),
    }

    // 6. yt-dlp SoundCloud MP3 fallback (`http_mp3_128`/`hls_mp3_128`)
    match with_budget(
        35,
        try_ytdlp_soundcloud_fallback(client, yt_source_id, track, proxy, dest_dir, file_prefix),
    )
    .await
    .and_then(check_playable)
    {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("yt-dlp-sc: {e}")),
    }

    // 7. Piped API fallback
    if !yt_source_id.is_empty() {
        match with_budget(
            12,
            try_piped_engine(client, yt_source_id, yt_title, quality, dest_dir, file_prefix),
        )
        .await
        .and_then(check_playable)
        {
            Ok(res) => return Ok(res),
            Err(e) => errors.push(format!("Piped: {e}")),
        }
    }

    let summary = errors.join(" || ");
    append_diag_log(&format!("All engines failed for '{}': {}", track.name, summary));
    Err(AppError::Spotify(format!(
        "Playback failed across all sources ({}). Open Settings -> Audio Sources Diagnostics to inspect & repair.",
        errors.into_iter().take(3).collect::<Vec<_>>().join(" | ")
    )))
}

/// True when the audio decoder can open the file. The decoder can panic on some containers, so the call is isolated.
pub fn is_decodable(path: &Path) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(file) = File::open(path) else {
            return false;
        };
        rodio::Decoder::new(std::io::BufReader::new(file)).is_ok()
    }))
    .unwrap_or(false)
}

fn append_diag_log(line: &str) {
    let path = app_data_dir().join("crash.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            f,
            "[{}] {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            line
        );
    }
}

/// Rejects files the player cannot open, so the next engine gets a chance.
/// The bad file is kept in bad_audio and its first bytes are logged to find out what it was.
fn check_playable(
    res: (ResolvedStream, PathBuf, u64),
) -> Result<(ResolvedStream, PathBuf, u64), String> {
    let (stream, path, size) = res;
    if is_decodable(&path) {
        return Ok((stream, path, size));
    }
    let mut head = [0u8; 48];
    let n = File::open(&path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    let hex: String = head[..n].iter().map(|b| format!("{b:02x}")).collect();
    append_diag_log(&format!(
        "undecodable audio from {} ({}, {} bytes) head={}",
        stream.provider, stream.mime_type, size, hex
    ));
    let bad_dir = app_data_dir().join("bad_audio");
    let _ = std::fs::create_dir_all(&bad_dir);
    if let Some(name) = path.file_name() {
        if std::fs::rename(&path, bad_dir.join(name)).is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
    Err(format!(
        "{} returned a file the player cannot decode",
        stream.provider
    ))
}

/// Hard time limit for one engine so a dead host can never block playback for a long time.
async fn with_budget<T>(
    secs: u64,
    fut: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    match tokio::time::timeout(Duration::from_secs(secs), fut).await {
        Ok(result) => result,
        Err(_) => Err(format!("timed out after {secs}s")),
    }
}

fn describe_binary(opt: Option<PathBuf>) -> (bool, String) {
    match opt {
        None => (false, "Missing (not installed yet)".to_string()),
        Some(p) => {
            if let Ok(meta) = std::fs::metadata(&p) {
                (
                    true,
                    format!("Ready ({:.1} MB · {})", meta.len() as f64 / 1_048_576.0, p.display()),
                )
            } else {
                (true, format!("Ready on PATH ({})", p.display()))
            }
        }
    }
}

pub fn get_audio_tools_status(proxy: &ProxyConfig) -> AudioToolsStatus {
    let (ytdlp_ready, ytdlp_detail) = describe_binary(find_ytdlp_binary());
    let (deno_ready, deno_detail) = describe_binary(find_deno_binary());
    let (ffmpeg_ready, ffmpeg_detail) = describe_binary(find_ffmpeg_binary());
    let (cookie_path, cookies_detail) = prepare_and_inspect_youtube_cookies();
    let effective_proxy = match proxy.effective_cli_proxy_arg() {
        Some(ref s) if s.is_empty() => "Direct (No Proxy)".to_string(),
        Some(s) => s,
        None => "OS Inherited (No explicit system proxy detected)".to_string(),
    };
    AudioToolsStatus {
        ytdlp_ready,
        ytdlp_detail,
        deno_ready,
        deno_detail,
        ffmpeg_ready,
        ffmpeg_detail,
        cookies_found: cookie_path.is_some(),
        cookies_detail,
        effective_proxy,
    }
}

/// Synchronously download/repair `yt-dlp`, `deno`, and `ffmpeg` over the user's configured proxy.
pub async fn install_or_repair_audio_tools(client: &Client, proxy: &ProxyConfig) -> AudioToolsStatus {
    let _ = ensure_ytdlp_binary(client).await;
    let _ = ensure_deno_binary(client).await;
    let _ = ensure_ffmpeg_binary(client).await;
    get_audio_tools_status(proxy)
}

/// Build a sanitized, copy-pasteable diagnostic report (never includes cookie values or passwords).
pub fn build_full_diagnostic_report(
    proxy: &ProxyConfig,
    diag_results: &[EngineDiagnostic],
) -> String {
    let tools = get_audio_tools_status(proxy);
    let mut out = String::new();
    out.push_str(&format!(
        "=== Redpotify v{} Audio Diagnostic Report ===\n",
        env!("CARGO_PKG_VERSION")
    ));
    out.push_str(&format!(
        "OS/Arch: {}/{}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!(
        "Proxy Mode: {:?} (protocol={:?}, host={}, port={}, split={})\n",
        proxy.mode, proxy.protocol, proxy.host, proxy.port, proxy.split_proxy
    ));
    out.push_str(&format!("Effective CLI Proxy: {}\n", tools.effective_proxy));
    out.push_str(&format!("yt-dlp: {}\n", tools.ytdlp_detail));
    out.push_str(&format!("Deno JS Runtime: {}\n", tools.deno_detail));
    out.push_str(&format!("FFmpeg Remuxer: {}\n", tools.ffmpeg_detail));
    out.push_str(&format!("YouTube Cookies: {}\n", tools.cookies_detail));

    let bad_dir = app_data_dir().join("bad_audio");
    if let Ok(entries) = std::fs::read_dir(&bad_dir) {
        let names: Vec<String> = entries
            .flatten()
            .take(10)
            .filter_map(|e| {
                let p = e.path();
                let sz = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| format!("{n} ({sz}B)"))
            })
            .collect();
        out.push_str(&format!("bad_audio files: {:?}\n", names));
    }

    if !diag_results.is_empty() {
        out.push_str("\n--- Engine Test Results ---\n");
        for r in diag_results {
            out.push_str(&format!(
                "[{}] {} ({} ms): {}\n",
                if r.ok { "PASS" } else { "FAIL" },
                r.engine,
                r.latency_ms,
                r.detail
            ));
        }
    }

    let log_path = app_data_dir().join("crash.log");
    if let Ok(log_text) = std::fs::read_to_string(&log_path) {
        let tail: Vec<&str> = log_text.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
        out.push_str("\n--- Last 30 Lines of crash.log ---\n");
        for line in tail {
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str("\n--- crash.log: (no entries yet) ---\n");
    }

    out
}

/// P2: Test every audio engine independently with a known track and return per-engine pass/fail diagnostics.
pub async fn run_audio_diagnostics(
    client: &Client,
    proxy: &ProxyConfig,
    quality: &AudioQuality,
) -> Vec<EngineDiagnostic> {
    let probe_track = SpotifyTrack {
        id: "diag_probe".to_string(),
        name: "Blinding Lights".to_string(),
        artists: vec!["The Weeknd".to_string()],
        album_name: "After Hours".to_string(),
        duration_ms: 200_000,
        cover_url: None,
        is_liked: false,
    };
    let diag_dir = app_data_dir().join("diag_tmp");
    let _ = std::fs::create_dir_all(&diag_dir);

    let mut results = Vec::new();
    let yt_id = "fHI8X4OXluQ";
    let (cookie_path, _) = prepare_and_inspect_youtube_cookies();

    // 1. yt-dlp WITH cookies (if present)
    if cookie_path.is_some() {
        let t0 = Instant::now();
        match with_budget(
            45,
            try_ytdlp_youtube_only(client, yt_id, &probe_track, proxy, &diag_dir, "d1_ck", Some(true)),
        )
        .await
        .and_then(check_playable)
        {
            Ok((s, p, sz)) => {
                let _ = std::fs::remove_file(p);
                results.push(EngineDiagnostic {
                    engine: "yt-dlp (With YouTube Cookies)".to_string(),
                    ok: true,
                    latency_ms: t0.elapsed().as_millis() as u64,
                    detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
                });
            }
            Err(e) => results.push(EngineDiagnostic {
                engine: "yt-dlp (With YouTube Cookies)".to_string(),
                ok: false,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: e,
            }),
        }
    }

    // 2. yt-dlp WITHOUT cookies (Android VR / iOS)
    let t0 = Instant::now();
    match with_budget(
        45,
        try_ytdlp_youtube_only(client, yt_id, &probe_track, proxy, &diag_dir, "d2_nc", Some(false)),
    )
    .await
    .and_then(check_playable)
    {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "yt-dlp (Cookie-Free Android VR / iOS)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "yt-dlp (Cookie-Free Android VR / iOS)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 3. Direct YouTube InnerTube
    let t0 = Instant::now();
    match with_budget(
        15,
        try_innertube_engine(client, yt_id, "Blinding Lights", quality, &diag_dir, "d3_it"),
    )
    .await
    .and_then(check_playable)
    {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "YouTube InnerTube (Direct Rust)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "YouTube InnerTube (Direct Rust)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 4. SoundCloud v2 Direct
    let t0 = Instant::now();
    match with_budget(25, try_soundcloud_engine(client, &probe_track, &diag_dir, "d4_sc"))
        .await
        .and_then(check_playable)
    {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "SoundCloud v2 (Direct MP3/HLS)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "SoundCloud v2 (Direct MP3/HLS)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 5. HiFi-API
    let t0 = Instant::now();
    match with_budget(18, try_hifi_engine(client, &probe_track, quality, &diag_dir, "d5_hf"))
        .await
        .and_then(check_playable)
    {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "HiFi-API (Tidal/Monochrome Mirrors)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "HiFi-API (Tidal/Monochrome Mirrors)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 6. JioSaavn Direct
    let t0 = Instant::now();
    match with_budget(15, try_jiosaavn_engine(client, &probe_track, quality, &diag_dir, "d6_js"))
        .await
        .and_then(check_playable)
    {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "JioSaavn (320kbps AAC/M4A)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "JioSaavn (320kbps AAC/M4A)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    let _ = std::fs::remove_dir_all(&diag_dir);
    results
}

fn pick_best_piped_audio(json: &Value, quality: &AudioQuality) -> Option<(String, String)> {
    let streams = json.get("audioStreams")?.as_array()?;
    let target_bitrate: u64 = match quality {
        AudioQuality::Low => 96_000,
        AudioQuality::Medium => 160_000,
        AudioQuality::High | AudioQuality::Lossless => 256_000,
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
            250_000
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
    fn validates_real_audio_magic_and_rejects_html_json() {
        assert!(is_valid_audio_magic(b"fLaC\x00\x00\x00\x22\x10\x00\x10\x00"));
        assert!(is_valid_audio_magic(b"ID3\x03\x00\x00\x00\x00\x00\x00\x00\x00"));
        assert!(is_valid_audio_magic(b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00"));
        assert!(is_valid_audio_magic(b"OggS\x00\x02\x00\x00\x00\x00\x00\x00"));
        assert!(!is_valid_audio_magic(b"{\"error\":\"unauthorized\"}"));
        assert!(!is_valid_audio_magic(b"<!DOCTYPE html><html>Blocked</html>"));
    }

    #[test]
    fn parses_hifi_base64_manifest_fixture() {
        let fixture = serde_json::json!({
            "version": "2.6",
            "data": {
                "trackId": 123456,
                "manifestMimeType": "application/vnd.tidal.bts",
                "manifest": "eyJtaW1lVHlwZSI6ImF1ZGlvL21wNCIsInVybHMiOlsiaHR0cHM6Ly9jZG4uZXhhbXBsZS5jb20vdHJhY2subTRhIl19"
            }
        });
        let (url, mime) = parse_hifi_track_payload(&fixture, "HIGH").expect("manifest url");
        assert_eq!(url, "https://cdn.example.com/track.m4a");
        assert_eq!(mime, "audio/mp4");
    }

    #[test]
    fn scores_english_and_persian_tracks_and_rejects_wrong_duration() {
        let artists = vec!["The Weeknd".to_string()];
        let good = score_text_match("Blinding Lights", &artists, 200, "Blinding Lights", "The Weeknd", 201);
        let live = score_text_match("Blinding Lights", &artists, 200, "Blinding Lights (Live)", "Fan", 202);
        let wrong_dur = score_text_match("Blinding Lights", &artists, 200, "Blinding Lights", "The Weeknd", 30);
        assert!(good.unwrap() > live.unwrap_or(-999));
        assert!(wrong_dur.is_none());

        let fa_artists = vec!["شادمهر عقیلی".to_string()];
        let fa_good = score_text_match("تقدیر", &fa_artists, 240, "تقدیر", "شادمهر عقیلی", 242);
        assert!(fa_good.is_some());
    }
}
