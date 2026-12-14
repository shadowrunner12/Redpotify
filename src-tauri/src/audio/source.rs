use crate::config::{app_data_dir, AudioQuality, ProxyConfig, ProxyMode};
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifyTrack;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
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

#[derive(Debug, Clone, Serialize)]
pub struct EngineDiagnostic {
    pub engine: String,
    pub ok: bool,
    pub latency_ms: u64,
    pub detail: String,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Engine {
    JioSaavn,
    SoundCloud,
    HiFi,
    YouTube,
    YtDlp,
    Piped,
}

impl Engine {
    fn label(self) -> &'static str {
        match self {
            Engine::JioSaavn => "JioSaavn",
            Engine::SoundCloud => "SoundCloud",
            Engine::HiFi => "HiFi",
            Engine::YouTube => "YouTube",
            Engine::YtDlp => "yt-dlp",
            Engine::Piped => "Piped",
        }
    }
}

/// Remembers which engine worked last and which ones are down, so dead engines are not retried on every play.
#[derive(Default)]
struct EngineHealth {
    last_good: Option<Engine>,
    down_until: Vec<(Engine, Instant)>,
}

static ENGINE_HEALTH: OnceLock<std::sync::Mutex<EngineHealth>> = OnceLock::new();

fn engine_health() -> std::sync::MutexGuard<'static, EngineHealth> {
    ENGINE_HEALTH
        .get_or_init(|| std::sync::Mutex::new(EngineHealth::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn engine_is_down(engine: Engine) -> bool {
    let now = Instant::now();
    engine_health()
        .down_until
        .iter()
        .any(|(e, until)| *e == engine && *until > now)
}

fn mark_engine_down(engine: Engine, secs: u64) {
    let mut health = engine_health();
    health.down_until.retain(|(e, _)| *e != engine);
    health
        .down_until
        .push((engine, Instant::now() + Duration::from_secs(secs)));
    if health.last_good == Some(engine) {
        health.last_good = None;
    }
}

fn mark_engine_good(engine: Engine) {
    let mut health = engine_health();
    health.down_until.retain(|(e, _)| *e != engine);
    health.last_good = Some(engine);
}

/// Network or block style failures that are worth remembering; a plain "no match" is not.
fn looks_like_outage(err: &str) -> bool {
    let e = err.to_lowercase();
    [
        "timed out",
        "connect",
        "error sending request",
        "http 401",
        "http 403",
        "http 502",
        "http 503",
        "login_required",
        "not a bot",
        "no client_id",
        "no formats",
    ]
    .iter()
    .any(|k| e.contains(k))
}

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

/// P0-4: Remove leftover .part files and any corrupt/non-audio files in stream_cache on startup.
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
        let is_part = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("part"))
            .unwrap_or(false);
        if is_part || !is_valid_audio_file(&path) {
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
    } else {
        "m4a"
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
        scored.sort_by(|a, b| b.0.cmp(&a.0));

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
    scored.sort_by(|a, b| b.0.cmp(&a.0));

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
    scored.sort_by(|a, b| b.0.cmp(&a.0));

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
) -> AppResult<Vec<AudioCandidate>> {
    let query = format!("{} - {} audio", track.artists.join(" "), track.name);

    let mut yt_items = search_innertube(client, &query).await;
    if !yt_items.is_empty() {
        yt_items.sort_by_key(|c| -score_candidate(track, c));
        return Ok(yt_items);
    }

    for base in PIPED_INSTANCES {
        let url = format!(
            "{base}/search?q={}&filter=music_songs",
            urlencoding::encode(&query)
        );
        if let Ok(resp) = client.get(&url).timeout(Duration::from_secs(7)).send().await {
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

/// yt-dlp needs a JavaScript runtime to solve YouTube challenges. Download Deno next to yt-dlp (Windows only).
async fn ensure_deno_binary(client: &Client) -> Option<PathBuf> {
    let managed = deno_managed_path();
    if managed.metadata().map(|m| m.len() > 10_000_000).unwrap_or(false) {
        return Some(managed);
    }
    if !cfg!(windows) {
        return None;
    }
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

    let zip_arg = zip_path.to_string_lossy().to_string();
    let dir_arg = bin_dir.to_string_lossy().to_string();
    let unpacked = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new("powershell");
        apply_no_window(&mut cmd);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Expand-Archive -LiteralPath '{zip_arg}' -DestinationPath '{dir_arg}' -Force"),
        ]);
        cmd.output().map(|o| o.status.success()).unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    let _ = std::fs::remove_file(&zip_path);
    if unpacked && managed.exists() {
        Some(managed)
    } else {
        None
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
    if let Some(existing) = find_ytdlp_binary() {
        return Some(existing);
    }

    let download_url = if cfg!(windows) {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
    } else {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
    };

    let resp = client
        .get(download_url)
        .timeout(Duration::from_secs(45))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 1_000_000 {
        return None;
    }

    let dest = ytdlp_managed_path();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    std::fs::write(&dest, &bytes).ok()?;
    Some(dest)
}

fn search_with_ytdlp(query: &str) -> AppResult<Vec<AudioCandidate>> {
    let Some(bin) = find_ytdlp_binary() else {
        return Ok(Vec::new());
    };
    let mut cmd = Command::new(bin);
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
        // Strongly prefer AAC/M4A over WebM/Opus for maximum symphonia compatibility
        let format_bonus = if mime.contains("audio/mp4") { 0 } else { 500_000 };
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
                                provider: "youtube".to_string(),
                                source_id: source_id.to_string(),
                                title: title.to_string(),
                                mime_type: mime.clone(),
                                user_agent: Some(ua.to_string()),
                            };
                            let ext = mime_to_ext(&mime);
                            let dest = dest_dir.join(format!("{file_prefix}_yt_{source_id}.{ext}"));
                            match stream_url_to_verified_file(client, &stream, &dest).await {
                                Ok(size) => return Ok((stream, dest, size)),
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

async fn run_ytdlp_to_file(
    bin: PathBuf,
    vid_or_search: String,
    dest_path: PathBuf,
    proxy_arg: Option<String>,
    extra_args: Vec<String>,
) -> Result<u64, String> {
    let part_path = dest_path.with_extension("part");
    let part_str = part_path.to_string_lossy().to_string();
    let part_clone = part_path.clone();
    let out = tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_file(&part_clone);
        let mut cmd = Command::new(bin);
        apply_no_window(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PYTHONUTF8", "1");
        cmd.args([
            "-f",
            "bestaudio[ext=m4a]/bestaudio[ext=mp3]/bestaudio",
            "-o",
            &part_str,
            "--no-warnings",
            "--no-playlist",
            "--no-part",
        ]);
        let deno = deno_managed_path();
        if deno.exists() {
            cmd.args(["--js-runtimes", &format!("deno:{}", deno.display())]);
        }
        if let Some(p) = proxy_arg {
            cmd.args(["--proxy", &p]);
        }
        for a in extra_args {
            cmd.arg(a);
        }
        cmd.arg(vid_or_search);
        cmd.output()
    })
    .await
    .map_err(|e| format!("task err: {e}"))?
    .map_err(|e| format!("exec err: {e}"))?;

    if out.status.success() && is_valid_audio_file(&part_path) {
        let size = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&dest_path);
        std::fs::rename(&part_path, &dest_path).map_err(|e| format!("rename err: {e}"))?;
        return Ok(size);
    }
    let _ = std::fs::remove_file(&part_path);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if stderr.contains("Requested format is not available") {
        return Err("no formats: install the Deno JS runtime so yt-dlp can solve YouTube challenges".to_string());
    }
    if stderr.contains("not a bot") {
        return Err("YouTube rejected these cookies or this IP (export fresh cookies)".to_string());
    }
    let snippet = stderr.lines().last().unwrap_or("failed").trim();
    Err(snippet.chars().take(100).collect())
}

async fn try_ytdlp_engine(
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

    // Fetch Deno in the background once, so the engine time limit cannot cancel the big download
    if !deno_managed_path().exists() {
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

    let proxy_arg = if proxy.mode == ProxyMode::Manual {
        proxy
            .audio_proxy_url
            .clone()
            .filter(|_| proxy.split_proxy)
            .or_else(|| proxy.manual_proxy_url())
    } else {
        None
    };

    let target = if source_id.is_empty() {
        format!("ytsearch1:{} {}", track.artists.join(" "), track.name)
    } else {
        format!("https://www.youtube.com/watch?v={source_id}")
    };
    let dest = dest_dir.join(format!("{file_prefix}_ytdlp.m4a"));
    let custom_cookies = app_data_dir().join("youtube_cookies.txt");
    // Optional: a file named youtube_browser.txt containing e.g. "firefox" makes yt-dlp read that browser's cookies
    let browser_cookie = std::fs::read_to_string(app_data_dir().join("youtube_browser.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut last_err = String::new();

    // If user provided youtube_cookies.txt, try it FIRST with cookie-compatible clients (tv, mweb, web)
    if custom_cookies.exists() {
        let cookie_path = custom_cookies.to_string_lossy().to_string();
        for extra in [
            vec![
                "--cookies".to_string(),
                cookie_path.clone(),
                "--extractor-args".to_string(),
                "youtube:player_client=tv,mweb,web_embedded".to_string(),
            ],
            vec!["--cookies".to_string(), cookie_path],
        ] {
            match run_ytdlp_to_file(bin.clone(), target.clone(), dest.clone(), proxy_arg.clone(), extra).await {
                Ok(size) => {
                    return Ok((
                        ResolvedStream {
                            url: String::new(),
                            provider: "yt-dlp (cookies)".to_string(),
                            source_id: source_id.to_string(),
                            title: track.name.clone(),
                            mime_type: "audio/mp4".to_string(),
                            user_agent: None,
                        },
                        dest,
                        size,
                    ));
                }
                Err(e) => last_err = format!("cookies: {e}"),
            }
        }
    } else if let Some(browser) = browser_cookie {
        match run_ytdlp_to_file(
            bin.clone(),
            target.clone(),
            dest.clone(),
            proxy_arg.clone(),
            vec![
                "--cookies-from-browser".to_string(),
                browser,
                "--extractor-args".to_string(),
                "youtube:player_client=tv,mweb,web_embedded".to_string(),
            ],
        )
        .await
        {
            Ok(size) => {
                return Ok((
                    ResolvedStream {
                        url: String::new(),
                        provider: "yt-dlp (browser cookies)".to_string(),
                        source_id: source_id.to_string(),
                        title: track.name.clone(),
                        mime_type: "audio/mp4".to_string(),
                        user_agent: None,
                    },
                    dest,
                    size,
                ));
            }
            Err(e) => last_err = format!("browser cookies: {e}"),
        }
    } else {
        match run_ytdlp_to_file(
            bin.clone(),
            target.clone(),
            dest.clone(),
            proxy_arg.clone(),
            vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android_vr,tv,web_embedded".to_string(),
            ],
        )
        .await
        {
            Ok(size) => {
                return Ok((
                    ResolvedStream {
                        url: String::new(),
                        provider: "yt-dlp".to_string(),
                        source_id: source_id.to_string(),
                        title: track.name.clone(),
                        mime_type: "audio/mp4".to_string(),
                        user_agent: None,
                    },
                    dest,
                    size,
                ));
            }
            Err(e) => last_err = e,
        }
    }

    // Fallback: yt-dlp SoundCloud search (immune to YouTube bot checks!)
    let sc_target = format!("scsearch1:{} {}", track.artists.join(" "), track.name);
    let sc_dest = dest_dir.join(format!("{file_prefix}_ytdlp_sc.mp3"));
    if let Ok(size) = run_ytdlp_to_file(
        bin.clone(),
        sc_target,
        sc_dest.clone(),
        proxy_arg.clone(),
        vec![],
    )
    .await
    {
        return Ok((
            ResolvedStream {
                url: String::new(),
                provider: "yt-dlp (soundcloud)".to_string(),
                source_id: source_id.to_string(),
                title: track.name.clone(),
                mime_type: "audio/mpeg".to_string(),
                user_agent: None,
            },
            sc_dest,
            size,
        ));
    }

    Err(last_err)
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

/// Unified 6-engine streaming failover resolver.
/// Downloads directly to `dest_dir` via `.part` file + magic-byte validation.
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

    let mut order = vec![
        Engine::JioSaavn,
        Engine::SoundCloud,
        Engine::HiFi,
        Engine::YouTube,
        Engine::YtDlp,
        Engine::Piped,
    ];
    // Try the engine that worked last first. With YouTube cookies set up, yt-dlp goes first.
    let last_good = engine_health().last_good;
    let preferred = last_good.or_else(|| {
        let has_cookies = app_data_dir().join("youtube_cookies.txt").exists()
            || app_data_dir().join("youtube_browser.txt").exists();
        has_cookies.then_some(Engine::YtDlp)
    });
    if let Some(first) = preferred {
        order.retain(|e| *e != first);
        order.insert(0, first);
    }
    // If every engine is marked down, try them all again instead of failing at once
    let skip_down = !order.iter().all(|e| engine_is_down(*e));

    for engine in order {
        if skip_down && engine_is_down(engine) {
            errors.push(format!("{}: skipped (failed recently)", engine.label()));
            continue;
        }
        let attempt = match engine {
            Engine::JioSaavn => {
                with_budget(12, try_jiosaavn_engine(client, track, quality, dest_dir, file_prefix)).await
            }
            Engine::SoundCloud => {
                with_budget(45, try_soundcloud_engine(client, track, dest_dir, file_prefix)).await
            }
            Engine::HiFi => {
                with_budget(20, try_hifi_engine(client, track, quality, dest_dir, file_prefix)).await
            }
            Engine::YouTube => {
                with_budget(12, try_innertube_engine(client, yt_source_id, yt_title, quality, dest_dir, file_prefix)).await
            }
            Engine::YtDlp => {
                with_budget(60, try_ytdlp_engine(client, yt_source_id, track, proxy, dest_dir, file_prefix)).await
            }
            Engine::Piped => {
                with_budget(15, try_piped_engine(client, yt_source_id, yt_title, quality, dest_dir, file_prefix)).await
            }
        };
        match attempt.and_then(check_playable) {
            Ok(res) => {
                mark_engine_good(engine);
                return Ok(res);
            }
            Err(e) => {
                if looks_like_outage(&e) {
                    mark_engine_down(engine, 180);
                }
                errors.push(format!("{}: {e}", engine.label()));
            }
        }
    }

    Err(AppError::Spotify(format!(
        "All audio engines failed ({}). Run Audio Diagnostics in Settings or try another VPN.",
        errors.join(" | ")
    )))
}

/// True when the audio decoder can open the file. The decoder can panic on some containers, so the call is isolated.
fn is_decodable(path: &Path) -> bool {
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

    // 1. HiFi-API
    let t0 = Instant::now();
    match try_hifi_engine(client, &probe_track, quality, &diag_dir, "d1").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "HiFi-API (Tidal/Monochrome)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "HiFi-API (Tidal/Monochrome)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 2. SoundCloud
    let t0 = Instant::now();
    match try_soundcloud_engine(client, &probe_track, &diag_dir, "d2").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "SoundCloud v2".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "SoundCloud v2".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 3. JioSaavn
    let t0 = Instant::now();
    match try_jiosaavn_engine(client, &probe_track, quality, &diag_dir, "d3").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "JioSaavn (Official API)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "JioSaavn (Official API)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 4. YouTube InnerTube (known video ID for Blinding Lights official audio)
    let yt_id = "fHI8X4OXluQ";
    let t0 = Instant::now();
    match try_innertube_engine(client, yt_id, "Blinding Lights", quality, &diag_dir, "d4").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "YouTube InnerTube".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "YouTube InnerTube".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 5. yt-dlp
    let t0 = Instant::now();
    match try_ytdlp_engine(client, yt_id, &probe_track, proxy, &diag_dir, "d5").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "yt-dlp (Auto-managed)".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "yt-dlp (Auto-managed)".to_string(),
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: e,
        }),
    }

    // 6. Piped
    let t0 = Instant::now();
    match try_piped_engine(client, yt_id, "Blinding Lights", quality, &diag_dir, "d6").await {
        Ok((s, p, sz)) => {
            let _ = std::fs::remove_file(p);
            results.push(EngineDiagnostic {
                engine: "Piped API".to_string(),
                ok: true,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("OK · {} · {:.1} MB", s.mime_type, sz as f64 / 1_048_576.0),
            });
        }
        Err(e) => results.push(EngineDiagnostic {
            engine: "Piped API".to_string(),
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
