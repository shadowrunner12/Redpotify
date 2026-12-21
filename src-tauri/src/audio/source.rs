use crate::audio::player::{SharedPcmBuffer, STREAM_CHANNELS, STREAM_SAMPLE_RATE};
use crate::cache::enforce_dir_size_limit;
use crate::config::{app_data_dir, AudioQuality, ProxyConfig};
use crate::error::{AppError, AppResult};
use crate::spotify::models::SpotifyTrack;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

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

static YTDLP_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// Check magic bytes of an audio file so HTML/JSON block pages are never cached.
pub fn is_valid_audio_magic(header: &[u8]) -> bool {
    if header.len() < 12 {
        return false;
    }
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
    if header.starts_with(b"fLaC")
        || header.starts_with(b"ID3")
        || (header[0] == 0xFF && (header[1] & 0xE0) == 0xE0)
        || header.starts_with(b"OggS")
        || &header[4..8] == b"ftyp"
        || header[0..4] == [0x1A, 0x45, 0xDF, 0xA3]
        || header.starts_with(b"RIFF")
    {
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

fn is_blocked_container(header: &[u8]) -> bool {
    if header.len() < 12 {
        return true;
    }
    if header[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return true; // WebM/Opus — decoded via FFmpeg instead of Symphonia
    }
    matches!(
        &header[4..12],
        b"ftypdash" | b"ftypiso5" | b"ftypiso6" | b"ftypiso8" | b"ftypmsdh"
    )
}

/// True when `rodio::Decoder` (Symphonia) can decode the file without panicking.
/// Rejects WebM/Opus and fragmented DASH MP4 containers upfront and suppresses caught probe panics from `crash.log`.
pub fn is_decodable(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 32];
    let Ok(n) = f.read(&mut header) else {
        return false;
    };
    if n < 12 || !is_valid_audio_magic(&header[..n]) || is_blocked_container(&header[..n]) {
        return false;
    }
    drop(f);

    crate::SUPPRESS_PANIC_LOG.with(|flag| flag.set(true));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(file) = File::open(path) else {
            return false;
        };
        rodio::Decoder::new(BufReader::new(file)).is_ok()
    }))
    .unwrap_or(false);
    crate::SUPPRESS_PANIC_LOG.with(|flag| flag.set(false));
    res
}

/// Check whether a saved track match ID is a valid 11-character YouTube video ID
/// (filters out legacy SoundCloud/JioSaavn IDs stored in SQLite by earlier versions).
pub fn is_valid_youtube_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Fast header-only check that rejects WebM/Opus and fragmented DASH MP4 files without running Symphonia.
pub fn is_fast_playable_header(path: &Path) -> bool {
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
    if n < 12 || !is_valid_audio_magic(&header[..n]) {
        return false;
    }
    !is_blocked_container(&header[..n])
}

/// Remove leftover `.part`/`_tmp`/`_raw_t` files and any corrupt files in `stream_cache` on startup.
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
            .map(|e| e.eq_ignore_ascii_case("part") || e.eq_ignore_ascii_case("ytdl"))
            .unwrap_or(false)
            || fname.contains("_ytdlp_t")
            || fname.contains("_stream_t")
            || fname.contains("_raw_t")
            || fname.contains("-Frag");
        if is_temp || !is_fast_playable_header(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Clear all cached audio files in `stream_cache` (returns number of removed files).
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
    } else if lower.contains("wav") {
        "wav"
    } else {
        "m4a"
    }
}

/// Normalize text for matching (Unicode-safe for Persian/Arabic/Latin, strips tags & punctuation).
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
    s = s
        .replace('\u{064A}', "\u{06CC}")
        .replace('\u{0643}', "\u{06A9}");
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Score a candidate against a target track using title, artists, unwanted-version penalties, and duration.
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

    let title_words: Vec<&str> = norm_target_title
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if norm_cand_title == norm_target_title {
        score += 90;
    } else if norm_cand_full.contains(&norm_target_title) {
        score += 65;
    } else if !title_words.is_empty() {
        let hits = title_words
            .iter()
            .filter(|w| norm_cand_full.contains(*w))
            .count();
        if hits * 2 < title_words.len() {
            return None;
        }
        score += (hits as i64) * 20;
    }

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
            let a_words: Vec<&str> = norm_a
                .split_whitespace()
                .filter(|w| w.chars().count() >= 2)
                .collect();
            let hits = a_words
                .iter()
                .filter(|w| norm_cand_full.contains(*w))
                .count();
            if hits > 0 {
                score += (hits as i64) * 15;
                artist_matched = true;
            }
        }
    }
    if !target_artists.is_empty() && !artist_matched {
        score -= 40;
    }

    for bad in [
        "live",
        "remix",
        "karaoke",
        "slowed",
        "reverb",
        "cover",
        "instrumental",
        "8d",
    ] {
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
        .timeout(Duration::from_secs(3))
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
    Vec::new()
}

/// Fast (< 1.2s) video ID lookup before streaming. If InnerTube search is slow or blocked,
/// returns `None` immediately so `yt-dlp` resolves `ytsearch1:` inline without wasting time.
pub async fn fast_resolve_youtube_id(
    client: &Client,
    track: &SpotifyTrack,
) -> Option<AudioCandidate> {
    let query = format!("{} - {} official audio", track.artists.join(" "), track.name);
    let mut items =
        tokio::time::timeout(Duration::from_millis(1200), search_innertube(client, &query))
            .await
            .unwrap_or_default();
    if items.is_empty() {
        return None;
    }
    items.sort_by_key(|c| -score_candidate(track, c));
    items.into_iter().next()
}

pub async fn search_candidates(
    client: &Client,
    track: &SpotifyTrack,
    proxy: &ProxyConfig,
) -> AppResult<Vec<AudioCandidate>> {
    let query = format!("{} - {} audio", track.artists.join(" "), track.name);

    let mut yt_items = tokio::time::timeout(Duration::from_secs(4), search_innertube(client, &query))
        .await
        .unwrap_or_default();
    if !yt_items.is_empty() {
        yt_items.sort_by_key(|c| -score_candidate(track, c));
        return Ok(yt_items);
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
        "No audio sources reachable. Check your V2Ray/Proxy settings in Settings.".to_string(),
    ))
}

// ---------- Managed Binaries: yt-dlp, Deno, FFmpeg ----------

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
    let all_keys = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ];
    match proxy_arg.as_deref() {
        Some("") => {
            for k in all_keys {
                cmd.env_remove(k);
            }
        }
        Some(p) if p.starts_with("socks5h://") || p.starts_with("socks5://") => {
            // Child tools like `deno.exe` reject `socks5h://` inside HTTP_PROXY/HTTPS_PROXY;
            // `yt-dlp` gets `--proxy socks5h://...` directly on CLI, and ALL_PROXY uses standard `socks5://`.
            for k in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
                cmd.env_remove(k);
            }
            let std_socks = p.replacen("socks5h://", "socks5://", 1);
            cmd.env("ALL_PROXY", &std_socks);
            cmd.env("all_proxy", &std_socks);
        }
        Some(p) => {
            for k in all_keys {
                cmd.env(k, p);
            }
        }
        None => {}
    }
}

fn ytdlp_unpacked_dir() -> PathBuf {
    app_data_dir().join("bin").join("yt-dlp_win")
}

fn ytdlp_unpacked_path() -> PathBuf {
    ytdlp_unpacked_dir().join("yt-dlp.exe")
}

fn is_ytdlp_unpacked(path: &Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("yt-dlp_win"))
        .unwrap_or(false)
}

fn find_ytdlp_binary() -> Option<PathBuf> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(None));

    // Always prefer the fast unpacked `onedir` Windows build if installed
    if cfg!(windows) {
        let unpacked = ytdlp_unpacked_path();
        if unpacked.exists() && unpacked.parent().map(|d| d.join("_internal").exists()).unwrap_or(false) {
            if let Ok(mut g) = cache.lock() {
                *g = Some(unpacked.clone());
            }
            return Some(unpacked);
        }
    }

    if let Ok(g) = cache.lock() {
        if let Some(ref cached) = *g {
            if cached.exists() || cached.as_os_str() == "yt-dlp" {
                return Some(cached.clone());
            }
        }
    }

    let managed = ytdlp_managed_path();
    if managed.metadata().map(|m| m.len() > 1_000_000).unwrap_or(false) {
        if let Ok(mut g) = cache.lock() {
            *g = Some(managed.clone());
        }
        return Some(managed);
    }
    let mut probe = Command::new("yt-dlp");
    apply_no_window(&mut probe);
    if probe
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        let p = PathBuf::from("yt-dlp");
        if let Ok(mut g) = cache.lock() {
            *g = Some(p.clone());
        }
        return Some(p);
    }
    None
}

fn find_deno_binary() -> Option<PathBuf> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(g) = cache.lock() {
        if let Some(ref cached) = *g {
            if cached.exists() || cached.as_os_str() == "deno" {
                return Some(cached.clone());
            }
        }
    }
    let managed = deno_managed_path();
    if managed.metadata().map(|m| m.len() > 10_000_000).unwrap_or(false) {
        if let Ok(mut g) = cache.lock() {
            *g = Some(managed.clone());
        }
        return Some(managed);
    }
    let mut probe = Command::new("deno");
    apply_no_window(&mut probe);
    if probe
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        let p = PathBuf::from("deno");
        if let Ok(mut g) = cache.lock() {
            *g = Some(p.clone());
        }
        return Some(p);
    }
    None
}

fn find_ffmpeg_binary() -> Option<PathBuf> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(g) = cache.lock() {
        if let Some(ref cached) = *g {
            if cached.exists() || cached.as_os_str() == "ffmpeg" {
                return Some(cached.clone());
            }
        }
    }
    let managed = ffmpeg_managed_path();
    if managed.metadata().map(|m| m.len() > 5_000_000).unwrap_or(false) {
        if let Ok(mut g) = cache.lock() {
            *g = Some(managed.clone());
        }
        return Some(managed);
    }
    let mut probe = Command::new("ffmpeg");
    apply_no_window(&mut probe);
    if probe
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        let p = PathBuf::from("ffmpeg");
        if let Ok(mut g) = cache.lock() {
            *g = Some(p.clone());
        }
        return Some(p);
    }
    None
}

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> bool {
    let _ = std::fs::create_dir_all(dest_dir);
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
            &format!(
                "Expand-Archive -LiteralPath '{zip_arg}' -DestinationPath '{dir_arg}' -Force"
            ),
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

/// Warm up `yt-dlp` and `ffmpeg` in a low-priority background thread on app launch
/// so Windows Defender & the OS page cache are already warm before the first track click or diagnostic run.
pub fn spawn_background_engine_warmup() {
    thread::spawn(|| {
        if let Some(ytdlp) = find_ytdlp_binary() {
            let mut cmd = Command::new(ytdlp);
            apply_no_window(&mut cmd);
            let _ = cmd
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        if let Some(ff) = find_ffmpeg_binary() {
            let mut cmd = Command::new(ff);
            apply_no_window(&mut cmd);
            let _ = cmd
                .arg("-version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn ytdlp_checked_marker_path() -> PathBuf {
    app_data_dir().join("bin").join("ytdlp_checked_at.txt")
}

fn is_ytdlp_check_stale(marker_path: &Path, now_secs: u64) -> bool {
    let Ok(raw) = std::fs::read_to_string(marker_path) else {
        return true;
    };
    let Ok(last_ts) = raw.trim().parse::<u64>() else {
        return true;
    };
    now_secs.saturating_sub(last_ts) >= 7 * 24 * 3600
}

fn write_ytdlp_checked_marker() {
    let path = ytdlp_checked_marker_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, current_unix_secs().to_string());
}

async fn ensure_ytdlp_binary(client: &Client) -> Option<PathBuf> {
    if let Some(existing) = find_ytdlp_binary() {
        // On Windows, silently upgrade once from single-file `yt-dlp.exe` to fast unpacked `yt-dlp_win.zip`
        // (or refresh if our local check marker is older than 7 days) without EVER blocking current playback!
        let needs_unpacked = cfg!(windows) && !is_ytdlp_unpacked(&existing);
        let is_stale = is_ytdlp_check_stale(&ytdlp_checked_marker_path(), current_unix_secs());
        if needs_unpacked || is_stale {
            static UPDATE_STARTED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !UPDATE_STARTED.swap(true, Ordering::SeqCst) {
                let c = client.clone();
                tokio::spawn(async move {
                    if download_ytdlp(&c).await.is_none() {
                        UPDATE_STARTED.store(false, Ordering::SeqCst);
                    }
                });
            }
        }
        return Some(existing);
    }
    download_ytdlp(client).await
}

async fn download_ytdlp(client: &Client) -> Option<PathBuf> {
    if cfg!(windows) {
        // Download the official unpacked (`onedir`) release — extracted ONCE permanently, zero %TEMP% unpacking per song!
        let zip_url = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_win.zip";
        if let Ok(resp) = client.get(zip_url).timeout(Duration::from_secs(180)).send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    if bytes.len() > 10_000_000 {
                        let bin_dir = app_data_dir().join("bin");
                        let _ = std::fs::create_dir_all(&bin_dir);
                        let zip_path = bin_dir.join("yt-dlp_win.zip");
                        let tmp_extract = bin_dir.join("yt-dlp_win_tmp");
                        let target_dir = ytdlp_unpacked_dir();
                        let _ = std::fs::remove_dir_all(&tmp_extract);
                        if std::fs::write(&zip_path, &bytes).is_ok() {
                            let zp = zip_path.clone();
                            let te = tmp_extract.clone();
                            let td = target_dir.clone();
                            let ok = tokio::task::spawn_blocking(move || {
                                let extracted = extract_zip_archive(&zp, &te);
                                let _ = std::fs::remove_file(&zp);
                                if !extracted {
                                    let _ = std::fs::remove_dir_all(&te);
                                    return false;
                                }
                                let src_root = find_file_recursive(&te, "yt-dlp.exe")
                                    .and_then(|p| p.parent().map(Path::to_path_buf));
                                let Some(src_dir) = src_root else {
                                    let _ = std::fs::remove_dir_all(&te);
                                    return false;
                                };
                                let _ = std::fs::remove_dir_all(&td);
                                let moved = std::fs::rename(&src_dir, &td).is_ok();
                                let _ = std::fs::remove_dir_all(&te);
                                moved && td.join("yt-dlp.exe").exists()
                            })
                            .await
                            .unwrap_or(false);
                            if ok {
                                write_ytdlp_checked_marker();
                                append_diag_log("Installed fast unpacked yt-dlp_win bundle");
                                return Some(ytdlp_unpacked_path());
                            }
                        }
                    }
                }
            }
        }
    }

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
    write_ytdlp_checked_marker();
    Some(dest)
}

async fn ensure_deno_binary(client: &Client) -> Option<PathBuf> {
    if let Some(existing) = find_deno_binary() {
        return Some(existing);
    }
    if !cfg!(windows) {
        return None;
    }
    let managed = deno_managed_path();
    let url =
        "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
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
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() < 15_000_000 {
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
                let _ = std::fs::rename(&found, &target)
                    .or_else(|_| std::fs::copy(&found, &target).map(|_| ()));
            }
        }
        let _ = std::fs::remove_dir_all(&ext_clone);
        bin_clone.join("ffmpeg.exe").exists()
    })
    .await
    .unwrap_or(false);

    if installed && managed.exists() {
        Some(managed)
    } else {
        None
    }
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
                    thumbnail_url: val.get("thumbnail").and_then(Value::as_str).map(String::from),
                });
            }
        }
    }
    Ok(items)
}

/// Inspect `youtube_cookies.txt` (without exposing secret values) and auto-convert Cookie-Editor JSON exports.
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

    let netscape_text = if is_json {
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(trimmed) else {
            return (
                None,
                "Invalid JSON in youtube_cookies.txt (export as Netscape format)".to_string(),
            );
        };
        let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
        for obj in arr {
            let Some(domain) = obj.get("domain").and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(value) = obj.get("value").and_then(Value::as_str) else {
                continue;
            };
            let include_sub = if domain.starts_with('.') {
                "TRUE"
            } else {
                "FALSE"
            };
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
            lines.push(format!(
                "{domain}\t{include_sub}\t{path}\t{secure}\t{expiry}\t{name}\t{value}"
            ));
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
            "No YouTube/Google tab-separated entries found (re-export in Netscape format)"
                .to_string(),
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

fn build_ytdlp_auth_args() -> (String, Vec<String>) {
    let (cookie_file_opt, _) = prepare_and_inspect_youtube_cookies();
    if let Some(cpath) = cookie_file_opt {
        return (
            "Live Stream · yt-dlp".to_string(),
            vec!["--cookies".to_string(), cpath.to_string_lossy().to_string()],
        );
    }
    if let Some(browser) = std::fs::read_to_string(app_data_dir().join("youtube_browser.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return (
            "Live Stream · yt-dlp".to_string(),
            vec!["--cookies-from-browser".to_string(), browser],
        );
    }
    (
        "Live Stream · yt-dlp".to_string(),
        vec![
            "--extractor-args".to_string(),
            "youtube:player_client=android_vr,ios".to_string(),
        ],
    )
}

// ---------- Single Ultra-Fast Real-Time Streaming Engine (`yt-dlp` Growing File -> `ffmpeg` -> `rodio`) ----------

fn ytdlp_persistent_cache_dir() -> PathBuf {
    let dir = app_data_dir().join("ytdlp_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Locate the active sequential growing media file `<raw_stem>.<ext>` while ignoring
/// transient fragment/state files (`-Frag`, `.part`, `.ytdl`, `.temp.`).
fn find_growing_stream_file(dir: &Path, raw_stem: &str) -> Option<(PathBuf, u64)> {
    let prefix_dot = format!("{raw_stem}.");
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with(&prefix_dot)
            || fname.contains("-Frag")
            || fname.ends_with(".part")
            || fname.ends_with(".ytdl")
            || fname.ends_with(".json")
            || fname.contains(".temp.")
        {
            continue;
        }
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        return Some((path, len));
    }
    None
}

fn cleanup_raw_stem_files(dir: &Path, raw_stem: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.starts_with(raw_stem))
            .unwrap_or(false)
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn summarize_stream_error(lines: &[String], fallback: &str) -> String {
    let joined = lines.join(" || ");
    if joined.contains("not a bot") || joined.contains("Sign in to confirm") {
        return "YouTube rejected cookies/IP (re-export youtube_cookies.txt)".to_string();
    }
    if joined.contains("Video unavailable") {
        return "YouTube video unavailable in this region/account".to_string();
    }
    if let Some(err_line) = lines
        .iter()
        .rev()
        .find(|l| l.contains("ERROR:") || l.starts_with("ffmpeg:"))
        .or_else(|| lines.last())
    {
        return err_line.chars().take(150).collect();
    }
    fallback.to_string()
}

#[derive(Clone)]
struct CachedStreamUrl {
    url: String,
    ext: String,
    protocol: String,
    headers: Vec<(String, String)>,
    cookies: Option<String>,
    content_length: Option<u64>,
    available_at: Option<f64>,
    cached_at: Instant,
}

const URL_CACHE_TTL: Duration = Duration::from_secs(4 * 3600);
const URL_CACHE_MAX: usize = 100;

fn url_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedStreamUrl>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CachedStreamUrl>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn url_cache_get(video_id: &str) -> Option<CachedStreamUrl> {
    if !is_valid_youtube_video_id(video_id) {
        return None;
    }
    let mut g = url_cache().lock().ok()?;
    if let Some(entry) = g.get(video_id) {
        if entry.cached_at.elapsed() < URL_CACHE_TTL {
            return Some(entry.clone());
        }
    }
    g.remove(video_id);
    None
}

fn url_cache_put(video_id: &str, entry: CachedStreamUrl) {
    if !is_valid_youtube_video_id(video_id) {
        return;
    }
    if let Ok(mut g) = url_cache().lock() {
        if g.len() >= URL_CACHE_MAX {
            g.clear();
        }
        g.insert(video_id.to_string(), entry);
    }
}

fn url_cache_remove(video_id: &str) {
    if let Ok(mut g) = url_cache().lock() {
        g.remove(video_id);
    }
}

fn finalize_cached_audio_file(
    raw_path: &Path,
    cache_dir: &Path,
    raw_stem: &str,
    track_id: &str,
    ffmpeg_bin: &Path,
    cache_limit_mb: u32,
) {
    if !is_valid_audio_file(raw_path) {
        return;
    }
    if is_decodable(raw_path) {
        let ext = raw_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("m4a");
        let final_direct = cache_dir.join(format!("{track_id}_yt.{ext}"));
        let _ = std::fs::remove_file(&final_direct);
        if std::fs::rename(raw_path, &final_direct).is_ok() {
            let _ = enforce_dir_size_limit(cache_dir, cache_limit_mb, Some(final_direct.as_path()));
        }
    } else {
        let conv_tmp = cache_dir.join(format!("{raw_stem}_conv.mp3"));
        let final_mp3 = cache_dir.join(format!("{track_id}_yt.mp3"));
        let mut conv = Command::new(ffmpeg_bin);
        apply_no_window(&mut conv);
        let ok = conv
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(raw_path)
            .args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"])
            .arg(&conv_tmp)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && is_valid_audio_file(&conv_tmp) && is_decodable(&conv_tmp) {
            let _ = std::fs::remove_file(&final_mp3);
            if std::fs::rename(&conv_tmp, &final_mp3).is_ok() {
                let _ =
                    enforce_dir_size_limit(cache_dir, cache_limit_mb, Some(final_mp3.as_path()));
            }
        }
    }
}

fn spawn_ffmpeg_pcm_decoder(
    ffmpeg_bin: &Path,
    err_log: Arc<std::sync::Mutex<Vec<String>>>,
) -> AppResult<(
    std::process::Child,
    std::process::ChildStdin,
    std::process::ChildStdout,
)> {
    let sr_str = STREAM_SAMPLE_RATE.to_string();
    let ch_str = STREAM_CHANNELS.to_string();
    let mut ff_cmd = Command::new(ffmpeg_bin);
    apply_no_window(&mut ff_cmd);
    ff_cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "nobuffer",
        "-flags",
        "low_delay",
        "-probesize",
        "16384",
        "-analyzeduration",
        "0",
        "-i",
        "pipe:0",
        "-vn",
        "-f",
        "s16le",
        "-ac",
        &ch_str,
        "-ar",
        &sr_str,
        "pipe:1",
    ]);
    ff_cmd.stdin(Stdio::piped());
    ff_cmd.stdout(Stdio::piped());
    ff_cmd.stderr(Stdio::piped());

    let mut ff_child = ff_cmd
        .spawn()
        .map_err(|e| AppError::Spotify(format!("Failed to launch FFmpeg: {e}")))?;
    let Some(ff_stdin) = ff_child.stdin.take() else {
        let _ = ff_child.kill();
        return Err(AppError::Spotify("Failed to open FFmpeg stdin".to_string()));
    };
    let Some(ff_stdout) = ff_child.stdout.take() else {
        let _ = ff_child.kill();
        return Err(AppError::Spotify("Failed to open FFmpeg stdout".to_string()));
    };
    if let Some(se) = ff_child.stderr.take() {
        thread::spawn(move || {
            for line in BufReader::new(se).lines().map_while(Result::ok) {
                let t = line.trim().to_string();
                if !t.is_empty() {
                    if let Ok(mut g) = err_log.lock() {
                        if g.len() >= 40 {
                            g.remove(0);
                        }
                        g.push(format!("ffmpeg: {t}"));
                    }
                }
            }
        });
    }
    Ok((ff_child, ff_stdin, ff_stdout))
}

#[allow(clippy::too_many_arguments)]
fn spawn_pcm_stdout_reader(
    mut ff_stdout: std::process::ChildStdout,
    pcm_buf: Arc<SharedPcmBuffer>,
    err_log: Arc<std::sync::Mutex<Vec<String>>>,
    target_for_log: String,
    raw_path: PathBuf,
    cache_dir: PathBuf,
    raw_stem: String,
    track_id: String,
    ffmpeg_bin: PathBuf,
    cache_limit_mb: u32,
    wait_handle: Option<thread::JoinHandle<()>>,
) {
    thread::spawn(move || {
        let mut raw = [0u8; 16_384];
        let mut carry: Option<u8> = None;
        let mut total_pcm_bytes: usize = 0;

        loop {
            match ff_stdout.read(&mut raw) {
                Ok(0) => break,
                Ok(n) => {
                    let mut aligned: Vec<u8> = Vec::with_capacity(n + 1);
                    if let Some(prev) = carry.take() {
                        aligned.push(prev);
                    }
                    aligned.extend_from_slice(&raw[..n]);
                    if aligned.len() % 2 == 1 {
                        carry = aligned.pop();
                    }
                    if !aligned.is_empty() {
                        total_pcm_bytes += aligned.len();
                        if !pcm_buf.push_s16le_bytes(&aligned) {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }

        if let Some(h) = wait_handle {
            let _ = h.join();
        }
        let aborted = pcm_buf.is_aborted();
        let err_msg = if total_pcm_bytes == 0 && !aborted {
            let lines = err_log.lock().map(|g| g.clone()).unwrap_or_default();
            append_diag_log(&format!(
                "live stream decode produced 0 PCM bytes (target={}): {}",
                target_for_log,
                lines.join(" || ")
            ));
            Some(summarize_stream_error(
                &lines,
                "FFmpeg produced 0 audio samples from stream",
            ))
        } else {
            None
        };

        pcm_buf.finish(err_msg);

        if !aborted && total_pcm_bytes > 44_100 {
            finalize_cached_audio_file(
                &raw_path,
                &cache_dir,
                &raw_stem,
                &track_id,
                &ffmpeg_bin,
                cache_limit_mb,
            );
        }
        cleanup_raw_stem_files(&cache_dir, &raw_stem);
    });
}

/// Parse `yt-dlp`'s `cookies` JSON string (which can be either a Netscape dump or HTTP `k=v; k2=v2`) into a clean Cookie header.
fn format_cookie_header_from_ytdlp_json(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('\n') && !trimmed.contains('\t') && trimmed.contains('=') {
        return Some(trimmed.to_string());
    }
    let mut pairs = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() || (l.starts_with('#') && !l.starts_with("#HttpOnly_")) {
            continue;
        }
        let clean = l.strip_prefix("#HttpOnly_").unwrap_or(l);
        let cols: Vec<&str> = clean.split('\t').collect();
        if cols.len() >= 7 && (cols[0].contains("google") || cols[0].contains("youtube")) {
            pairs.push(format!("{}={}", cols[5], cols[6]));
        }
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

/// Load matching YouTube/Google Cookie header from the user's prepared `youtube_cookies.txt` file
/// when `yt-dlp -j` omits the top-level `"cookies"` field.
fn load_matching_cookie_header_from_file() -> Option<String> {
    let (cookie_path, _) = prepare_and_inspect_youtube_cookies();
    let path = cookie_path?;
    let content = std::fs::read_to_string(path).ok()?;
    format_cookie_header_from_ytdlp_json(&content)
}

fn current_unix_secs_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Returns how long to wait until YouTube's `available_at` timestamp (capped at 15s) if still in the future.
fn remaining_available_at_wait(available_at: Option<f64>, now_secs: f64) -> Option<Duration> {
    let ts = available_at?;
    let delta = ts - now_secs;
    if delta > 0.05 && delta <= 15.0 {
        Some(Duration::from_secs_f64(delta + 0.15))
    } else {
        None
    }
}

fn apply_stream_headers(
    mut req: reqwest::RequestBuilder,
    stream: &CachedStreamUrl,
    range_header: Option<&str>,
) -> reqwest::RequestBuilder {
    // Match Python urllib / yt-dlp HTTP/1.1 transport so googlevideo.com does not reject HTTP/2 mismatches.
    req = req.version(reqwest::Version::HTTP_11);
    let mut has_origin = false;
    let mut has_referer = false;
    let mut has_cookie = false;
    for (k, v) in &stream.headers {
        let lower = k.to_ascii_lowercase();
        // Skip hop-by-hop or conflicting headers managed by reqwest
        if lower == "host"
            || lower == "content-length"
            || lower == "accept-encoding"
            || lower == "range"
        {
            continue;
        }
        if lower == "origin" {
            has_origin = true;
        } else if lower == "referer" {
            has_referer = true;
        } else if lower == "cookie" {
            has_cookie = true;
        }
        req = req.header(k.as_str(), v.as_str());
    }
    let is_yt_cdn =
        stream.url.contains("googlevideo.com") || stream.url.contains("youtube.com");
    if is_yt_cdn {
        if !has_origin {
            req = req.header("Origin", "https://www.youtube.com");
        }
        if !has_referer {
            req = req.header("Referer", "https://www.youtube.com/");
        }
    }
    if !has_cookie {
        if let Some(ref c) = stream.cookies {
            req = req.header("Cookie", c.as_str());
        }
    }
    if let Some(r) = range_header {
        req = req.header("Range", r);
    }
    req
}

fn parse_total_from_content_range(val: &str) -> Option<u64> {
    let total = val.rsplit('/').next()?.trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

/// Fast single-spawn URL extraction via `yt-dlp -j --no-download` (uses unpacked `yt-dlp_win` when available).
/// Returns `(CachedStreamUrl, resolved_video_id, raw_info_json)` so any fallback can reuse `--load-info-json`.
async fn resolve_direct_audio_url(
    ytdlp_bin: PathBuf,
    target: String,
    proxy_arg: Option<String>,
    deno_opt: Option<PathBuf>,
    auth_args: Vec<String>,
) -> Result<(CachedStreamUrl, String, String), String> {
    let ytdlp_cache = ytdlp_persistent_cache_dir();
    let uses_cookie_auth = auth_args.iter().any(|a| a.starts_with("--cookies"));
    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&ytdlp_bin);
        apply_no_window(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PYTHONUTF8", "1");
        apply_proxy_env(&mut cmd, &proxy_arg);
        cmd.args([
            "-f",
            "bestaudio[ext=webm]/bestaudio[acodec=opus]/bestaudio[ext=m4a]/bestaudio",
            "--force-ipv4",
            "--no-playlist",
            "--no-progress",
            "--no-download",
            "--no-check-formats",
            "-j",
            "--no-check-certificates",
            "--socket-timeout",
            "8",
            "--retries",
            "1",
            "--extractor-retries",
            "1",
        ]);
        cmd.arg("--cache-dir").arg(&ytdlp_cache);
        if let Some(ref deno) = deno_opt {
            cmd.args([
                "--js-runtimes",
                &format!("deno:{}", deno.display()),
                "--remote-components",
                "ejs:github",
            ]);
        }
        if let Some(ref p) = proxy_arg {
            cmd.args(["--proxy", p]);
        }
        for a in &auth_args {
            cmd.arg(a);
        }
        cmd.arg(&target);
        cmd.output()
    })
    .await
    .map_err(|e| format!("resolve task error: {e}"))?
    .map_err(|e| format!("yt-dlp spawn error: {e}"))?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let json_line = stdout.lines().find(|l| l.trim_start().starts_with('{'));

    if out.status.success() {
        if let Some(line) = json_line {
            if let Ok(val) = serde_json::from_str::<Value>(line) {
                if let Some(url) = val.get("url").and_then(Value::as_str).filter(|u| !u.is_empty())
                {
                    let ext = val
                        .get("ext")
                        .and_then(Value::as_str)
                        .unwrap_or("webm")
                        .to_string();
                    let protocol = val
                        .get("protocol")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let vid_id = val
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mut headers = Vec::new();
                    if let Some(map) = val.get("http_headers").and_then(Value::as_object) {
                        for (k, v) in map {
                            if let Some(vs) = v.as_str() {
                                headers.push((k.clone(), vs.to_string()));
                            }
                        }
                    }
                    let cookies = val
                        .get("cookies")
                        .and_then(Value::as_str)
                        .and_then(format_cookie_header_from_ytdlp_json)
                        .or_else(|| {
                            if uses_cookie_auth {
                                load_matching_cookie_header_from_file()
                            } else {
                                None
                            }
                        });
                    let content_length = val
                        .get("filesize")
                        .or_else(|| val.get("filesize_approx"))
                        .and_then(Value::as_u64);
                    let available_at = val.get("available_at").and_then(Value::as_f64);
                    return Ok((
                        CachedStreamUrl {
                            url: url.to_string(),
                            ext,
                            protocol,
                            headers,
                            cookies,
                            content_length,
                            available_at,
                            cached_at: Instant::now(),
                        },
                        vid_id,
                        line.to_string(),
                    ));
                }
            }
        }
    }

    let exit_str = out
        .status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "signal".to_string());
    let detail = if !stderr.trim().is_empty() {
        stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ")
    } else if !stdout.trim().is_empty() {
        stdout.lines().rev().take(2).collect::<Vec<_>>().join(" | ")
    } else {
        "empty stdout & stderr".to_string()
    };
    Err(format!("exit={exit_str}: {detail}"))
}

const DIRECT_CHUNK_SIZE: u64 = 1_048_576; // 1 MB sequential Range requests (bypasses CDN adaptive 403/throttling)

/// Sends `Range: bytes=0-` over HTTP/1.1 with cookies + Origin/Referer; if CDN responds 403, retries with 1 MB chunked Range.
async fn send_direct_range_probe(
    client: &Client,
    stream: &CachedStreamUrl,
) -> Result<(reqwest::Response, bool), (u16, Option<u16>, String)> {
    let full_req = apply_stream_headers(
        client.get(&stream.url).timeout(Duration::from_secs(240)),
        stream,
        Some("bytes=0-"),
    );
    match tokio::time::timeout(Duration::from_secs(10), full_req.send()).await {
        Ok(Ok(r)) if r.status().is_success() => Ok((r, false)),
        Ok(Ok(r)) if r.status().as_u16() == 403 => {
            let end0 = DIRECT_CHUNK_SIZE - 1;
            let range_str = format!("bytes=0-{end0}");
            let chunk_req = apply_stream_headers(
                client.get(&stream.url).timeout(Duration::from_secs(60)),
                stream,
                Some(&range_str),
            );
            match tokio::time::timeout(Duration::from_secs(10), chunk_req.send()).await {
                Ok(Ok(r2)) if r2.status().is_success() => Ok((r2, true)),
                Ok(Ok(r2)) => Err((
                    403,
                    Some(r2.status().as_u16()),
                    format!("HTTP {}", r2.status().as_u16()),
                )),
                Ok(Err(e)) => Err((403, None, format!("Direct CDN chunked error: {e}"))),
                Err(_) => Err((403, None, "Direct CDN chunked request timed out".to_string())),
            }
        }
        Ok(Ok(r)) => {
            let code = r.status().as_u16();
            Err((code, None, format!("Direct CDN returned HTTP {code}")))
        }
        Ok(Err(e)) => Err((0, None, format!("Direct CDN error: {e}"))),
        Err(_) => Err((0, None, "Direct CDN connection timed out".to_string())),
    }
}

/// Opens a direct HTTP/1.1 stream (full Range or 1 MB chunked), waiting for YouTube's `available_at`
/// timestamp only if an immediate probe returns 403 (saves a second `yt-dlp` process spawn!).
async fn open_direct_stream_response(
    client: &Client,
    stream: &CachedStreamUrl,
) -> AppResult<(reqwest::Response, bool, u64)> {
    let mut waited_ms: u64 = 0;
    let first_err = match send_direct_range_probe(client, stream).await {
        Ok((resp, chunked)) => return Ok((resp, chunked, 0)),
        Err(err) => err,
    };

    if first_err.0 == 403 {
        if let Some(wait_dur) = remaining_available_at_wait(stream.available_at, current_unix_secs_f64()) {
            waited_ms = wait_dur.as_millis() as u64;
            tokio::time::sleep(wait_dur).await;
            match send_direct_range_probe(client, stream).await {
                Ok((resp, chunked)) => return Ok((resp, chunked, waited_ms)),
                Err(retry_err) => {
                    let hdr_names: Vec<&str> =
                        stream.headers.iter().map(|(k, _)| k.as_str()).collect();
                    return Err(AppError::Spotify(format!(
                        "Direct CDN returned HTTP {} (full={}, chunked={:?}, waited={}ms, has_cookie={}, http=1.1, hdrs={hdr_names:?})",
                        retry_err.1.unwrap_or(retry_err.0),
                        retry_err.0,
                        retry_err.1,
                        waited_ms,
                        stream.cookies.is_some()
                    )));
                }
            }
        }
    }

    let hdr_names: Vec<&str> = stream.headers.iter().map(|(k, _)| k.as_str()).collect();
    let avail_delta = stream
        .available_at
        .map(|ts| format!("{:+.1}s", ts - current_unix_secs_f64()))
        .unwrap_or_else(|| "none".to_string());
    Err(AppError::Spotify(format!(
        "{} (full={}, chunked={:?}, avail={avail_delta}, waited={}ms, has_cookie={}, http=1.1, hdrs={hdr_names:?})",
        first_err.2,
        first_err.0,
        first_err.1,
        waited_ms,
        stream.cookies.is_some()
    )))
}

/// Zero-polling direct HTTP live streaming via Rust's warm pooled `reqwest` client into `ffmpeg stdin`.
/// Sends full `yt-dlp` `http_headers`, `Origin`/`Referer`, matching `Cookie`, HTTP/1.1, and `Range` requests
/// (automatically waiting for `available_at` if set & 403 occurs, and falling back to 1 MB chunked Range).
#[allow(clippy::too_many_arguments)]
async fn start_direct_reqwest_stream(
    client: &Client,
    stream: &CachedStreamUrl,
    ffmpeg_bin: &Path,
    cache_dir: &Path,
    raw_stem: &str,
    track: &SpotifyTrack,
    cache_limit_mb: u32,
    t0: Instant,
    resolve_ms: u64,
    mode_tag: &str,
) -> AppResult<(Arc<SharedPcmBuffer>, String)> {
    let (first_resp, chunked_mode, waited_ms) = open_direct_stream_response(client, stream).await?;

    let first_byte_ms = t0.elapsed().as_millis() as u64;
    let total_expected = first_resp
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_total_from_content_range)
        .or(stream.content_length);

    let raw_path = cache_dir.join(format!("{raw_stem}.{}", stream.ext));
    let mut cache_file = File::create(&raw_path).ok();

    let err_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (ff_child, mut ff_stdin, ff_stdout) =
        spawn_ffmpeg_pcm_decoder(ffmpeg_bin, Arc::clone(&err_log))?;
    let pcm_buf = SharedPcmBuffer::new(vec![ff_child]);

    let buf_pump = Arc::clone(&pcm_buf);
    let err_pump = Arc::clone(&err_log);
    let client_owned = client.clone();
    let stream_owned = stream.clone();
    tokio::spawn(async move {
        let mut resp = first_resp;
        let mut downloaded: u64 = 0;
        let mut completed_cleanly = true;

        'outer: loop {
            while let Ok(Some(chunk)) = resp.chunk().await {
                if buf_pump.is_aborted() {
                    completed_cleanly = false;
                    break 'outer;
                }
                downloaded += chunk.len() as u64;
                if let Some(ref mut f) = cache_file {
                    let _ = f.write_all(&chunk);
                }
                if ff_stdin.write_all(&chunk).is_err() {
                    completed_cleanly = false;
                    break 'outer;
                }
                let _ = ff_stdin.flush();
            }

            if !chunked_mode {
                break;
            }
            if let Some(total) = total_expected {
                if downloaded >= total {
                    break;
                }
            }
            let end = total_expected
                .map(|t| (downloaded + DIRECT_CHUNK_SIZE - 1).min(t.saturating_sub(1)))
                .unwrap_or(downloaded + DIRECT_CHUNK_SIZE - 1);
            let range_str = format!("bytes={downloaded}-{end}");
            let next_req = apply_stream_headers(
                client_owned
                    .get(&stream_owned.url)
                    .timeout(Duration::from_secs(45)),
                &stream_owned,
                Some(&range_str),
            );
            match next_req.send().await {
                Ok(r) if r.status().as_u16() == 416 => break,
                Ok(r) if r.status().is_success() => {
                    resp = r;
                }
                _ => {
                    completed_cleanly = false;
                    break;
                }
            }
        }

        if !completed_cleanly {
            if let Ok(mut g) = err_pump.lock() {
                g.push("direct HTTP stream interrupted".to_string());
            }
        }
        drop(cache_file);
        drop(ff_stdin);
    });

    spawn_pcm_stdout_reader(
        ff_stdout,
        Arc::clone(&pcm_buf),
        Arc::clone(&err_log),
        stream.url.clone(),
        raw_path.clone(),
        cache_dir.to_path_buf(),
        raw_stem.to_string(),
        track.id.clone(),
        ffmpeg_bin.to_path_buf(),
        cache_limit_mb,
        None,
    );

    let prebuffer_buf = Arc::clone(&pcm_buf);
    let prebuffer_res = tokio::task::spawn_blocking(move || {
        prebuffer_buf.wait_for_prebuffer(8_820, Duration::from_secs(18))
    })
    .await
    .map_err(|e| AppError::Spotify(format!("Stream task error: {e}")))?;

    if let Err(msg) = prebuffer_res {
        pcm_buf.abort_and_kill();
        cleanup_raw_stem_files(cache_dir, raw_stem);
        return Err(AppError::Spotify(format!("Direct stream decode failed: {msg}")));
    }

    let first_pcm_ms = t0.elapsed().as_millis() as u64;
    let range_tag = if chunked_mode { "Chunked" } else { "Range" };
    let wait_note = if waited_ms > 0 {
        format!(", wait={waited_ms}ms")
    } else {
        String::new()
    };
    Ok((
        pcm_buf,
        format!(
            "Live Stream · {mode_tag}+{range_tag} [resolve={resolve_ms}ms{wait_note}, cdn={first_byte_ms}ms, pcm={first_pcm_ms}ms] · {}",
            track.name
        ),
    ))
}

/// Real-time streaming engine with two tiers over the single `yt-dlp + deno + ffmpeg` stack:
/// 1. Fast Path: Check 4-hour in-memory URL cache (0ms!) or extract direct audio URL via unpacked `yt-dlp_win`,
///    then stream straight over Rust's pooled `reqwest` client with full headers, cookies, and Range requests (zero 12s sleep!).
/// 2. Fallback: If HLS/m3u8 or CDN blocks direct HTTP, reuse the extracted `.info.json` via `--load-info-json`
///    so `yt-dlp` NEVER runs a second extraction pass!
pub async fn start_live_ytdlp_stream(
    client: &Client,
    track: &SpotifyTrack,
    yt_source_id: &str,
    proxy: &ProxyConfig,
    cache_dir: &Path,
    cache_limit_mb: u32,
) -> AppResult<(Arc<SharedPcmBuffer>, String)> {
    let t0 = Instant::now();
    let ytdlp_bin = ensure_ytdlp_binary(client)
        .await
        .ok_or_else(|| AppError::Spotify("yt-dlp binary is missing.".to_string()))?;
    let _ = ensure_deno_binary(client).await;
    let ffmpeg_bin = ensure_ffmpeg_binary(client).await.ok_or_else(|| {
        AppError::Spotify(
            "FFmpeg is required for instant streaming. Click 'Install / Repair Audio Tools' in Settings."
                .to_string(),
        )
    })?;

    let _ = std::fs::create_dir_all(cache_dir);
    let seq = YTDLP_SEQ.fetch_add(1, Ordering::Relaxed);
    let raw_stem = format!("{}_raw_t{seq}", track.id);
    let target = if is_valid_youtube_video_id(yt_source_id) {
        format!("https://www.youtube.com/watch?v={yt_source_id}")
    } else {
        format!(
            "ytsearch1:{} - {} official audio",
            track.artists.join(" "),
            track.name
        )
    };

    let proxy_arg = proxy.effective_cli_proxy_arg();
    let deno_opt = find_deno_binary();
    let (_provider_label, auth_args) = build_ytdlp_auth_args();
    let bin_tag = if is_ytdlp_unpacked(&ytdlp_bin) {
        "Direct+Unpacked"
    } else {
        "Direct+Single"
    };

    // Fast Path 1A: Cached direct stream URL (0ms extraction!)
    if let Some(cached) = url_cache_get(yt_source_id) {
        if !cached.protocol.contains("m3u8") {
            match start_direct_reqwest_stream(
                client,
                &cached,
                &ffmpeg_bin,
                cache_dir,
                &raw_stem,
                track,
                cache_limit_mb,
                t0,
                0,
                "Direct+URLCache",
            )
            .await
            {
                Ok(ok) => return Ok(ok),
                Err(e) => {
                    url_cache_remove(yt_source_id);
                    append_diag_log(&format!("cached URL stream expired ({yt_source_id}): {e}"));
                }
            }
        }
    }

    // Fast Path 1B: Extract direct audio URL once via `yt-dlp -j` and stream directly via Rust `reqwest`
    let mut saved_info_json: Option<PathBuf> = None;
    match resolve_direct_audio_url(
        ytdlp_bin.clone(),
        target.clone(),
        proxy_arg.clone(),
        deno_opt.clone(),
        auth_args.clone(),
    )
    .await
    {
        Ok((stream, resolved_vid, raw_json)) => {
            let resolve_ms = t0.elapsed().as_millis() as u64;
            let cache_key = if is_valid_youtube_video_id(yt_source_id) {
                yt_source_id
            } else {
                &resolved_vid
            };
            if !stream.protocol.contains("m3u8") {
                match start_direct_reqwest_stream(
                    client,
                    &stream,
                    &ffmpeg_bin,
                    cache_dir,
                    &raw_stem,
                    track,
                    cache_limit_mb,
                    t0,
                    resolve_ms,
                    bin_tag,
                )
                .await
                {
                    Ok(ok) => {
                        // Only cache verified working URLs that returned HTTP 200/206!
                        url_cache_put(cache_key, stream);
                        return Ok(ok);
                    }
                    Err(e) => {
                        append_diag_log(&format!(
                            "direct HTTP stream failed ({target}, resolve={resolve_ms}ms), reusing info.json for yt-dlp fallback: {e}"
                        ));
                    }
                }
            } else {
                append_diag_log(&format!(
                    "HLS stream detected ({target}, protocol={}), reusing info.json for yt-dlp fallback",
                    stream.protocol
                ));
            }
            let info_path = cache_dir.join(format!("{raw_stem}.info.json"));
            if std::fs::write(&info_path, raw_json.as_bytes()).is_ok() {
                saved_info_json = Some(info_path);
            }
        }
        Err(e) => {
            append_diag_log(&format!(
                "URL extraction failed ({target}, proxy={:?}): {e}",
                proxy_arg
            ));
        }
    }

    // Fallback Path 2: Growing-file `yt-dlp` tail streamer (reusing `--load-info-json` so we never extract twice!)
    let ytdlp_cache = ytdlp_persistent_cache_dir();
    let out_tmpl = cache_dir
        .join(format!("{raw_stem}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let mut yt_cmd = Command::new(&ytdlp_bin);
    apply_no_window(&mut yt_cmd);
    yt_cmd.env("PYTHONIOENCODING", "utf-8");
    yt_cmd.env("PYTHONUTF8", "1");
    apply_proxy_env(&mut yt_cmd, &proxy_arg);
    yt_cmd.args([
        "-f",
        "bestaudio[ext=webm]/bestaudio[acodec=opus]/bestaudio[ext=m4a]/bestaudio",
        "--force-ipv4",
        "--concurrent-fragments",
        "1",
        "--hls-prefer-native",
        "--no-playlist",
        "--no-progress",
        "--no-part",
        "--fixup",
        "never",
        "--no-check-certificates",
        "--buffer-size",
        "32K",
        "--socket-timeout",
        "8",
        "--retries",
        "1",
        "--extractor-retries",
        "1",
        "--fragment-retries",
        "1",
        "-o",
        &out_tmpl,
    ]);
    yt_cmd.arg("--cache-dir").arg(&ytdlp_cache);
    yt_cmd.arg("--ffmpeg-location").arg(&ffmpeg_bin);
    if let Some(ref deno) = deno_opt {
        yt_cmd.args([
            "--js-runtimes",
            &format!("deno:{}", deno.display()),
            "--remote-components",
            "ejs:github",
        ]);
    }
    if let Some(ref p) = proxy_arg {
        yt_cmd.args(["--proxy", p]);
    }
    for arg in &auth_args {
        yt_cmd.arg(arg);
    }
    if let Some(ref info_path) = saved_info_json {
        yt_cmd.arg("--load-info-json").arg(info_path);
    } else {
        yt_cmd.arg(&target);
    }
    yt_cmd.stdin(Stdio::null());
    yt_cmd.stdout(Stdio::piped());
    yt_cmd.stderr(Stdio::piped());

    let mut yt_child = yt_cmd
        .spawn()
        .map_err(|e| AppError::Spotify(format!("Failed to launch yt-dlp: {e}")))?;
    let yt_stdout = yt_child.stdout.take();
    let yt_stderr = yt_child.stderr.take();

    let pcm_buf = SharedPcmBuffer::new(vec![yt_child]);
    let err_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

    if let Some(so) = yt_stdout {
        let log_clone = Arc::clone(&err_log);
        thread::spawn(move || {
            for line in BufReader::new(so).lines().map_while(Result::ok) {
                let t = line.trim().to_string();
                if !t.is_empty() {
                    if let Ok(mut g) = log_clone.lock() {
                        if g.len() >= 40 {
                            g.remove(0);
                        }
                        g.push(format!("out: {t}"));
                    }
                }
            }
        });
    }
    if let Some(se) = yt_stderr {
        let log_clone = Arc::clone(&err_log);
        thread::spawn(move || {
            for line in BufReader::new(se).lines().map_while(Result::ok) {
                let t = line.trim().to_string();
                if !t.is_empty() {
                    if let Ok(mut g) = log_clone.lock() {
                        if g.len() >= 40 {
                            g.remove(0);
                        }
                        g.push(t);
                    }
                }
            }
        });
    }

    let buf_coord = Arc::clone(&pcm_buf);
    let err_coord = Arc::clone(&err_log);
    let cache_dir_owned = cache_dir.to_path_buf();
    let raw_stem_owned = raw_stem.clone();
    let track_id_owned = track.id.clone();
    let ffmpeg_bin_owned = ffmpeg_bin.clone();
    let target_for_log = target.clone();

    thread::spawn(move || {
        let wait_start = Instant::now();
        let raw_path_opt: Option<PathBuf> = loop {
            if buf_coord.is_aborted() {
                break None;
            }
            if let Some((path, len)) = find_growing_stream_file(&cache_dir_owned, &raw_stem_owned) {
                if len >= 12_288 {
                    break Some(path);
                }
                if !buf_coord.is_child_running(0) && len >= 4_096 {
                    break Some(path);
                }
            }
            if !buf_coord.is_child_running(0) {
                if let Some((path, len)) =
                    find_growing_stream_file(&cache_dir_owned, &raw_stem_owned)
                {
                    if len >= 4_096 {
                        break Some(path);
                    }
                }
                break None;
            }
            if wait_start.elapsed() > Duration::from_secs(30) {
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };

        let Some(raw_path) = raw_path_opt else {
            if !buf_coord.is_aborted() {
                let code = buf_coord.child_exit_code(0);
                thread::sleep(Duration::from_millis(60));
                let lines = err_coord.lock().map(|g| g.clone()).unwrap_or_default();
                let msg = summarize_stream_error(
                    &lines,
                    &format!("yt-dlp exited (code={code:?}) without audio data"),
                );
                append_diag_log(&format!(
                    "live stream failed before first bytes (target={}, code={:?}): {}",
                    target_for_log,
                    code,
                    lines.join(" || ")
                ));
                buf_coord.finish(Some(msg));
            }
            cleanup_raw_stem_files(&cache_dir_owned, &raw_stem_owned);
            return;
        };

        let mut raw_file_opt = None;
        for _ in 0..8 {
            if let Ok(f) = File::open(&raw_path) {
                raw_file_opt = Some(f);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let Some(mut raw_file) = raw_file_opt else {
            buf_coord.finish(Some("Could not open live audio stream buffer file".to_string()));
            cleanup_raw_stem_files(&cache_dir_owned, &raw_stem_owned);
            return;
        };

        let (ff_child, mut ff_stdin, ff_stdout) =
            match spawn_ffmpeg_pcm_decoder(&ffmpeg_bin_owned, Arc::clone(&err_coord)) {
                Ok(t) => t,
                Err(e) => {
                    buf_coord.finish(Some(e.to_string()));
                    cleanup_raw_stem_files(&cache_dir_owned, &raw_stem_owned);
                    return;
                }
            };
        if !buf_coord.register_child(ff_child) {
            cleanup_raw_stem_files(&cache_dir_owned, &raw_stem_owned);
            return;
        }

        let buf_for_feeder = Arc::clone(&buf_coord);
        let feeder_handle = thread::spawn(move || {
            let mut chunk = [0u8; 32_768];
            let mut idle_since: Option<Instant> = None;
            loop {
                if buf_for_feeder.is_aborted() {
                    break;
                }
                match raw_file.read(&mut chunk) {
                    Ok(n) if n > 0 => {
                        idle_since = None;
                        if ff_stdin.write_all(&chunk[..n]).is_err() {
                            break;
                        }
                        let _ = ff_stdin.flush();
                    }
                    Ok(_) => {
                        if !buf_for_feeder.is_child_running(0) {
                            while let Ok(n) = raw_file.read(&mut chunk) {
                                if n == 0 || ff_stdin.write_all(&chunk[..n]).is_err() {
                                    break;
                                }
                            }
                            let _ = ff_stdin.flush();
                            break;
                        }
                        let since = *idle_since.get_or_insert_with(Instant::now);
                        if since.elapsed() > Duration::from_secs(20) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            drop(ff_stdin);
        });

        spawn_pcm_stdout_reader(
            ff_stdout,
            buf_coord,
            err_coord,
            target_for_log,
            raw_path,
            cache_dir_owned,
            raw_stem_owned,
            track_id_owned,
            ffmpeg_bin_owned,
            cache_limit_mb,
            Some(feeder_handle),
        );
    });

    let prebuffer_buf = Arc::clone(&pcm_buf);
    let prebuffer_res = tokio::task::spawn_blocking(move || {
        prebuffer_buf.wait_for_prebuffer(8_820, Duration::from_secs(32))
    })
    .await
    .map_err(|e| AppError::Spotify(format!("Stream task error: {e}")))?;

    if let Err(msg) = prebuffer_res {
        let partial_bytes = find_growing_stream_file(cache_dir, &raw_stem)
            .map(|(_, len)| len)
            .unwrap_or(0);
        let code = pcm_buf.child_exit_code(0);
        let lines = err_log.lock().map(|g| g.clone()).unwrap_or_default();
        pcm_buf.abort_and_kill();
        cleanup_raw_stem_files(cache_dir, &raw_stem);
        let detail = if lines.is_empty() {
            format!("{msg} (code={code:?}, downloaded={partial_bytes}B)")
        } else {
            format!(
                "{msg} ({})",
                summarize_stream_error(&lines, &format!("downloaded={partial_bytes}B"))
            )
        };
        append_diag_log(&format!(
            "live stream prebuffer error (target={}, code={:?}, partial={}B, proxy={:?}): {} || log=[{}]",
            target,
            code,
            partial_bytes,
            proxy_arg,
            msg,
            lines.join(" || ")
        ));
        return Err(AppError::Spotify(format!("Live stream failed: {detail}")));
    }

    let total_ms = t0.elapsed().as_millis() as u64;
    Ok((
        pcm_buf,
        format!("Live Stream · FileTail [{total_ms}ms] · {}", track.name),
    ))
}

// ---------- Single Fast File Downloader (Offline Downloads & Next-Track Pre-Cache) ----------

/// Downloads a resolved direct stream URL directly via pooled `reqwest` (HTTP/1.1 + cookies + Origin/Referer + Range).
async fn download_direct_reqwest_to_file(
    client: &Client,
    stream: &CachedStreamUrl,
    dest_path: &Path,
) -> AppResult<u64> {
    let (first_resp, chunked_mode, _waited) = open_direct_stream_response(client, stream).await?;
    let total_expected = first_resp
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_total_from_content_range)
        .or(stream.content_length);

    let mut file = File::create(dest_path)
        .map_err(|e| AppError::Spotify(format!("Cannot create download file: {e}")))?;
    let mut resp = first_resp;
    let mut downloaded: u64 = 0;

    loop {
        while let Ok(Some(chunk)) = resp.chunk().await {
            downloaded += chunk.len() as u64;
            file.write_all(&chunk)
                .map_err(|e| AppError::Spotify(format!("Download write error: {e}")))?;
        }
        if !chunked_mode {
            break;
        }
        if let Some(total) = total_expected {
            if downloaded >= total {
                break;
            }
        }
        let end = total_expected
            .map(|t| (downloaded + DIRECT_CHUNK_SIZE - 1).min(t.saturating_sub(1)))
            .unwrap_or(downloaded + DIRECT_CHUNK_SIZE - 1);
        let range_str = format!("bytes={downloaded}-{end}");
        let next_req = apply_stream_headers(
            client.get(&stream.url).timeout(Duration::from_secs(45)),
            stream,
            Some(&range_str),
        );
        match next_req.send().await {
            Ok(r) if r.status().as_u16() == 416 => break,
            Ok(r) if r.status().is_success() => resp = r,
            _ => return Err(AppError::Spotify("Direct chunked download interrupted".to_string())),
        }
    }
    let _ = file.flush();
    Ok(downloaded)
}

fn finalize_downloaded_file(
    prod_path: &Path,
    dest_dir: &Path,
    temp_prefix: &str,
    file_prefix: &str,
    track: &SpotifyTrack,
    yt_source_id: &str,
) -> Option<AppResult<(ResolvedStream, PathBuf, u64)>> {
    if is_valid_audio_file(prod_path) && is_decodable(prod_path) {
        let ext = prod_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("m4a")
            .to_ascii_lowercase();
        let size = std::fs::metadata(prod_path).map(|m| m.len()).unwrap_or(0);
        let final_path = dest_dir.join(format!("{file_prefix}_yt.{ext}"));
        let _ = std::fs::remove_file(&final_path);
        if let Err(e) = std::fs::rename(prod_path, &final_path) {
            return Some(Err(AppError::Spotify(format!("File move error: {e}"))));
        }
        return Some(Ok((
            ResolvedStream {
                url: String::new(),
                provider: "yt-dlp".to_string(),
                source_id: yt_source_id.to_string(),
                title: track.name.clone(),
                mime_type: mime_to_ext(&ext).to_string(),
                user_agent: None,
            },
            final_path,
            size,
        )));
    }
    if is_valid_audio_file(prod_path) {
        if let Some(ff) = find_ffmpeg_binary() {
            let conv_tmp = dest_dir.join(format!("{temp_prefix}_conv.mp3"));
            let mut conv = Command::new(ff);
            apply_no_window(&mut conv);
            let ok = conv
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(prod_path)
                .args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"])
                .arg(&conv_tmp)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok && is_valid_audio_file(&conv_tmp) && is_decodable(&conv_tmp) {
                let size = std::fs::metadata(&conv_tmp).map(|m| m.len()).unwrap_or(0);
                let final_path = dest_dir.join(format!("{file_prefix}_yt.mp3"));
                let _ = std::fs::remove_file(&final_path);
                let _ = std::fs::remove_file(prod_path);
                if let Err(e) = std::fs::rename(&conv_tmp, &final_path) {
                    return Some(Err(AppError::Spotify(format!("File move error: {e}"))));
                }
                return Some(Ok((
                    ResolvedStream {
                        url: String::new(),
                        provider: "yt-dlp".to_string(),
                        source_id: yt_source_id.to_string(),
                        title: track.name.clone(),
                        mime_type: "audio/mpeg".to_string(),
                        user_agent: None,
                    },
                    final_path,
                    size,
                )));
            }
            let _ = std::fs::remove_file(&conv_tmp);
        }
    }
    None
}

/// Download and mux a single track directly to disk using the single fast `yt-dlp + FFmpeg` engine
/// (used for Offline Downloads and silent background Next-Track Pre-Caching).
#[allow(clippy::too_many_arguments)]
pub async fn download_verified_audio_to_dir(
    client: &Client,
    track: &SpotifyTrack,
    yt_source_id: &str,
    _yt_title: &str,
    _quality: &AudioQuality,
    proxy: &ProxyConfig,
    dest_dir: &Path,
    file_prefix: &str,
) -> AppResult<(ResolvedStream, PathBuf, u64)> {
    let ytdlp_bin = ensure_ytdlp_binary(client)
        .await
        .ok_or_else(|| AppError::Spotify("yt-dlp binary is missing.".to_string()))?;
    let _ = ensure_deno_binary(client).await;
    let ffmpeg_bin = ensure_ffmpeg_binary(client).await.ok_or_else(|| {
        AppError::Spotify(
            "FFmpeg is missing. Click 'Install / Repair Audio Tools' in Settings.".to_string(),
        )
    })?;

    let _ = std::fs::create_dir_all(dest_dir);
    let ytdlp_cache = ytdlp_persistent_cache_dir();
    let seq = YTDLP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_prefix = format!("{file_prefix}_ytdlp_t{seq}");
    let out_tmpl = dest_dir
        .join(format!("{temp_prefix}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let target = if is_valid_youtube_video_id(yt_source_id) {
        format!("https://www.youtube.com/watch?v={yt_source_id}")
    } else {
        format!(
            "ytsearch1:{} - {} official audio",
            track.artists.join(" "),
            track.name
        )
    };

    let proxy_arg = proxy.effective_cli_proxy_arg();
    let deno_opt = find_deno_binary();
    let (_, auth_args) = build_ytdlp_auth_args();

    // Fast path 1: Cached URL (0ms extraction) -> direct HTTP/1.1 download
    if let Some(cached) = url_cache_get(yt_source_id) {
        if !cached.protocol.contains("m3u8") {
            let dl_tmp = dest_dir.join(format!("{temp_prefix}.{}", cached.ext));
            if download_direct_reqwest_to_file(client, &cached, &dl_tmp).await.is_ok() {
                if let Some(res) = finalize_downloaded_file(
                    &dl_tmp,
                    dest_dir,
                    &temp_prefix,
                    file_prefix,
                    track,
                    yt_source_id,
                ) {
                    return res;
                }
            }
            let _ = std::fs::remove_file(&dl_tmp);
            url_cache_remove(yt_source_id);
        }
    }

    // Fast path 2: Single `yt-dlp -j` resolve -> direct HTTP/1.1 download (reusing info.json on fallback!)
    let mut saved_info_json: Option<PathBuf> = None;
    if let Ok((stream, resolved_vid, raw_json)) = resolve_direct_audio_url(
        ytdlp_bin.clone(),
        target.clone(),
        proxy_arg.clone(),
        deno_opt.clone(),
        auth_args.clone(),
    )
    .await
    {
        let cache_key = if is_valid_youtube_video_id(yt_source_id) {
            yt_source_id
        } else {
            &resolved_vid
        };
        if !stream.protocol.contains("m3u8") {
            let dl_tmp = dest_dir.join(format!("{temp_prefix}.{}", stream.ext));
            if download_direct_reqwest_to_file(client, &stream, &dl_tmp).await.is_ok() {
                url_cache_put(cache_key, stream);
                if let Some(res) = finalize_downloaded_file(
                    &dl_tmp,
                    dest_dir,
                    &temp_prefix,
                    file_prefix,
                    track,
                    yt_source_id,
                ) {
                    return res;
                }
            }
            let _ = std::fs::remove_file(&dl_tmp);
        }
        let info_path = dest_dir.join(format!("{temp_prefix}.info.json"));
        if std::fs::write(&info_path, raw_json.as_bytes()).is_ok() {
            saved_info_json = Some(info_path);
        }
    }

    // Fallback: `yt-dlp` download (reusing `--load-info-json` so we never extract twice!)
    let target_for_cmd = target.clone();
    let info_for_cmd = saved_info_json.clone();

    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(ytdlp_bin);
        apply_no_window(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PYTHONUTF8", "1");
        apply_proxy_env(&mut cmd, &proxy_arg);
        cmd.args([
            "-f",
            "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio",
            "--force-ipv4",
            "--concurrent-fragments",
            "4",
            "--hls-prefer-native",
            "-o",
            &out_tmpl,
            "--no-playlist",
            "--no-warnings",
            "--no-progress",
            "--no-part",
            "--no-check-certificates",
            "--socket-timeout",
            "10",
            "--retries",
            "1",
            "--extractor-retries",
            "1",
            "--fragment-retries",
            "2",
        ]);
        cmd.arg("--cache-dir").arg(&ytdlp_cache);
        cmd.arg("--ffmpeg-location").arg(&ffmpeg_bin);
        if let Some(ref deno) = deno_opt {
            cmd.args([
                "--js-runtimes",
                &format!("deno:{}", deno.display()),
                "--remote-components",
                "ejs:github",
            ]);
        }
        if let Some(ref p) = proxy_arg {
            cmd.args(["--proxy", p]);
        }
        for a in auth_args {
            cmd.arg(a);
        }
        if let Some(ref info_path) = info_for_cmd {
            cmd.arg("--load-info-json").arg(info_path);
        } else {
            cmd.arg(target_for_cmd);
        }
        cmd.output()
    })
    .await
    .map_err(|e| AppError::Spotify(format!("Download task error: {e}")))?
    .map_err(|e| AppError::Spotify(format!("yt-dlp execution error: {e}")))?;

    if let Some(ref info_path) = saved_info_json {
        let _ = std::fs::remove_file(info_path);
    }

    let produced: Vec<PathBuf> = std::fs::read_dir(dest_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with(&temp_prefix) && !n.ends_with(".json"))
                    .unwrap_or(false)
        })
        .collect();

    if out.status.success() {
        if let Some(prod_path) = produced.first() {
            // Fast path: directly decodable M4A/MP3/OGG — zero CPU re-encoding!
            if is_valid_audio_file(prod_path) && is_decodable(prod_path) {
                let ext = prod_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("m4a")
                    .to_ascii_lowercase();
                let size = std::fs::metadata(prod_path).map(|m| m.len()).unwrap_or(0);
                let final_path = dest_dir.join(format!("{file_prefix}_yt.{ext}"));
                let _ = std::fs::remove_file(&final_path);
                std::fs::rename(prod_path, &final_path)
                    .map_err(|e| AppError::Spotify(format!("File move error: {e}")))?;
                for extra in produced.iter().skip(1) {
                    let _ = std::fs::remove_file(extra);
                }
                return Ok((
                    ResolvedStream {
                        url: String::new(),
                        provider: "yt-dlp".to_string(),
                        source_id: yt_source_id.to_string(),
                        title: track.name.clone(),
                        mime_type: mime_to_ext(&ext).to_string(),
                        user_agent: None,
                    },
                    final_path,
                    size,
                ));
            }

            // Fallback transcode only for WebM/Opus or raw DASH containers
            if is_valid_audio_file(prod_path) {
                if let Some(ff) = find_ffmpeg_binary() {
                    let conv_tmp = dest_dir.join(format!("{temp_prefix}_conv.mp3"));
                    let mut conv = Command::new(ff);
                    apply_no_window(&mut conv);
                    let ok = conv
                        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                        .arg(prod_path)
                        .args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"])
                        .arg(&conv_tmp)
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    if ok && is_valid_audio_file(&conv_tmp) && is_decodable(&conv_tmp) {
                        let size = std::fs::metadata(&conv_tmp).map(|m| m.len()).unwrap_or(0);
                        let final_path = dest_dir.join(format!("{file_prefix}_yt.mp3"));
                        let _ = std::fs::remove_file(&final_path);
                        for p in &produced {
                            let _ = std::fs::remove_file(p);
                        }
                        std::fs::rename(&conv_tmp, &final_path)
                            .map_err(|e| AppError::Spotify(format!("File move error: {e}")))?;
                        return Ok((
                            ResolvedStream {
                                url: String::new(),
                                provider: "yt-dlp".to_string(),
                                source_id: yt_source_id.to_string(),
                                title: track.name.clone(),
                                mime_type: "audio/mpeg".to_string(),
                                user_agent: None,
                            },
                            final_path,
                            size,
                        ));
                    }
                    let _ = std::fs::remove_file(&conv_tmp);
                }
            }
        }
    }

    for p in &produced {
        let _ = std::fs::remove_file(p);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    append_diag_log(&format!("download failed ({target}): {}", stderr.trim()));
    Err(AppError::Spotify(format!(
        "Download failed: {}",
        stderr
            .lines()
            .last()
            .unwrap_or("yt-dlp failed")
            .chars()
            .take(120)
            .collect::<String>()
    )))
}

// ---------- Diagnostics & Tool Repair ----------

fn append_diag_log(line: &str) {
    let path = app_data_dir().join("crash.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            f,
            "[{}] {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            line
        );
    }
}

fn describe_binary(opt: Option<PathBuf>) -> (bool, String) {
    match opt {
        None => (false, "Missing (not installed yet)".to_string()),
        Some(p) => {
            if let Ok(meta) = std::fs::metadata(&p) {
                (
                    true,
                    format!(
                        "Ready ({:.1} MB · {})",
                        meta.len() as f64 / 1_048_576.0,
                        p.display()
                    ),
                )
            } else {
                (true, format!("Ready on PATH ({})", p.display()))
            }
        }
    }
}

pub fn get_audio_tools_status(proxy: &ProxyConfig) -> AudioToolsStatus {
    let ytdlp_opt = find_ytdlp_binary();
    let (ytdlp_ready, mut ytdlp_detail) = describe_binary(ytdlp_opt.clone());
    if let Some(ref p) = ytdlp_opt {
        if is_ytdlp_unpacked(p) {
            ytdlp_detail = format!("Fast Unpacked · {ytdlp_detail}");
        } else if cfg!(windows) {
            ytdlp_detail = format!("Single-File (upgrading to Unpacked) · {ytdlp_detail}");
        }
    }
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

pub async fn install_or_repair_audio_tools(
    client: &Client,
    proxy: &ProxyConfig,
) -> AudioToolsStatus {
    if cfg!(windows) && find_ytdlp_binary().map(|p| !is_ytdlp_unpacked(&p)).unwrap_or(true) {
        let _ = download_ytdlp(client).await;
    } else {
        let _ = ensure_ytdlp_binary(client).await;
    }
    let _ = ensure_deno_binary(client).await;
    let _ = ensure_ffmpeg_binary(client).await;
    get_audio_tools_status(proxy)
}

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
    out.push_str(&format!("FFmpeg Streamer: {}\n", tools.ffmpeg_detail));
    out.push_str(&format!("YouTube Cookies: {}\n", tools.cookies_detail));

    if !diag_results.is_empty() {
        out.push_str("\n--- Live Stream Engine Benchmark ---\n");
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
        let tail: Vec<&str> = log_text
            .lines()
            .rev()
            .take(25)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        out.push_str("\n--- Last 25 Lines of crash.log ---\n");
        for line in tail {
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str("\n--- crash.log: (clean) ---\n");
    }

    out
}

/// Benchmark the single real-time `yt-dlp + FFmpeg` live streaming engine (measures exact Time-to-First-Audio!).
pub async fn run_audio_diagnostics(
    client: &Client,
    proxy: &ProxyConfig,
    _quality: &AudioQuality,
) -> Vec<EngineDiagnostic> {
    let probe_track = SpotifyTrack {
        id: "diag_live_probe".to_string(),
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
    let t0 = Instant::now();
    match start_live_ytdlp_stream(client, &probe_track, "fHI8X4OXluQ", proxy, &diag_dir, 128).await
    {
        Ok((buf, label)) => {
            let ttfa_ms = t0.elapsed().as_millis() as u64;
            buf.abort_and_kill();
            results.push(EngineDiagnostic {
                engine: "Live Stream Engine (yt-dlp + FFmpeg)".to_string(),
                ok: true,
                latency_ms: ttfa_ms,
                detail: format!("Time-to-First-Audio: {ttfa_ms} ms ({label})"),
            });
        }
        Err(e) => {
            results.push(EngineDiagnostic {
                engine: "Live Stream Engine (yt-dlp + FFmpeg)".to_string(),
                ok: false,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: e.to_string(),
            });
        }
    }

    let _ = std::fs::remove_dir_all(&diag_dir);
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_youtube_ids_and_growing_stream_files() {
        assert!(is_valid_youtube_video_id("fHI8X4OXluQ"));
        assert!(is_valid_youtube_video_id("pgMvSMIgz1E"));
        assert!(!is_valid_youtube_video_id(""));
        assert!(!is_valid_youtube_video_id("soundcloud:12345678"));
        assert!(!is_valid_youtube_video_id("12345"));

        let tmp = std::env::temp_dir().join(format!("rp_grow_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let stem = "track123_raw_t1";
        std::fs::write(tmp.join(format!("{stem}.m4a-Frag1")), vec![0u8; 40_000]).unwrap();
        std::fs::write(tmp.join(format!("{stem}.m4a.ytdl")), b"{}").unwrap();
        std::fs::write(tmp.join(format!("{stem}.info.json")), vec![b'{'; 30_000]).unwrap();
        assert!(find_growing_stream_file(&tmp, stem).is_none());

        std::fs::write(tmp.join(format!("{stem}.m4a")), vec![1u8; 30_000]).unwrap();
        let found = find_growing_stream_file(&tmp, stem).expect("should find growing .m4a");
        assert_eq!(found.1, 30_000);

        cleanup_raw_stem_files(&tmp, stem);
        assert!(find_growing_stream_file(&tmp, stem).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn blocks_dash_brands_and_caches_direct_urls() {
        assert!(is_blocked_container(b"\x1A\x45\xDF\xA3\x01\x00\x00\x00\x00\x00\x00\x00"));
        assert!(is_blocked_container(b"\x00\x00\x00\x18ftypdash\x00\x00\x00\x00"));
        assert!(is_blocked_container(b"\x00\x00\x00\x18ftypiso5\x00\x00\x00\x00"));
        assert!(is_blocked_container(b"\x00\x00\x00\x18ftypiso6\x00\x00\x00\x00"));
        assert!(!is_blocked_container(b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00"));
        assert!(!is_blocked_container(b"ID3\x03\x00\x00\x00\x00\x00\x00\x00\x00"));

        assert_eq!(
            parse_total_from_content_range("bytes 0-1048575/3456789"),
            Some(3456789)
        );
        assert_eq!(parse_total_from_content_range("bytes 0-100/*"), None);
        assert_eq!(
            format_cookie_header_from_ytdlp_json("SID=abc; HSID=xyz"),
            Some("SID=abc; HSID=xyz".to_string())
        );

        let vid = "fHI8X4OXluQ";
        url_cache_put(
            vid,
            CachedStreamUrl {
                url: "https://example.com/audio.webm".to_string(),
                ext: "webm".to_string(),
                protocol: "https".to_string(),
                headers: vec![("User-Agent".to_string(), "test".to_string())],
                cookies: None,
                content_length: Some(3_000_000),
                available_at: None,
                cached_at: Instant::now(),
            },
        );
        assert_eq!(
            url_cache_get(vid).map(|e| e.ext),
            Some("webm".to_string())
        );
        url_cache_remove(vid);
        assert!(url_cache_get(vid).is_none());
    }

    #[test]
    fn parses_netscape_cookies_marker_staleness_available_at_and_headers() {
        let netscape = "\
# Netscape HTTP Cookie File
.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSID\tvalue1
#HttpOnly_.google.com\tTRUE\t/\tTRUE\t1900000000\t__Secure-1PSID\tvalue2
.example.com\tTRUE\t/\tTRUE\t1900000000\tOTHER\tskip_me
";
        assert_eq!(
            format_cookie_header_from_ytdlp_json(netscape),
            Some("SID=value1; __Secure-1PSID=value2".to_string())
        );

        let marker = std::env::temp_dir().join(format!("rp_ytdlp_marker_{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        assert!(is_ytdlp_check_stale(&marker, 1_000_000));
        std::fs::write(&marker, "1000000").unwrap();
        assert!(!is_ytdlp_check_stale(&marker, 1_000_000 + 3600));
        assert!(is_ytdlp_check_stale(&marker, 1_000_000 + 7 * 24 * 3600));
        let _ = std::fs::remove_file(&marker);

        assert!(remaining_available_at_wait(Some(100.0), 100.0).is_none());
        assert!(remaining_available_at_wait(Some(95.0), 100.0).is_none());
        let w = remaining_available_at_wait(Some(106.0), 100.0).expect("should wait ~6.15s");
        assert!(w.as_secs_f64() > 6.0 && w.as_secs_f64() < 6.5);
        assert!(remaining_available_at_wait(Some(160.0), 100.0).is_none());

        let client = Client::new();
        let stream = CachedStreamUrl {
            url: "https://rr1---sn-test.googlevideo.com/videoplayback".to_string(),
            ext: "webm".to_string(),
            protocol: "https".to_string(),
            headers: vec![("User-Agent".to_string(), "Mozilla/5.0".to_string())],
            cookies: Some("SID=abc".to_string()),
            content_length: None,
            available_at: None,
            cached_at: Instant::now(),
        };
        let req = apply_stream_headers(client.get(&stream.url), &stream, Some("bytes=0-"))
            .build()
            .expect("should build request");
        assert_eq!(req.version(), reqwest::Version::HTTP_11);
        assert_eq!(
            req.headers().get("origin").and_then(|v| v.to_str().ok()),
            Some("https://www.youtube.com")
        );
        assert_eq!(
            req.headers().get("referer").and_then(|v| v.to_str().ok()),
            Some("https://www.youtube.com/")
        );
        assert_eq!(
            req.headers().get("cookie").and_then(|v| v.to_str().ok()),
            Some("SID=abc")
        );
        assert_eq!(
            req.headers().get("range").and_then(|v| v.to_str().ok()),
            Some("bytes=0-")
        );
    }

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
    fn scores_english_and_persian_tracks_and_rejects_wrong_duration() {
        let artists = vec!["The Weeknd".to_string()];
        let good = score_text_match(
            "Blinding Lights",
            &artists,
            200,
            "Blinding Lights",
            "The Weeknd",
            201,
        );
        let live = score_text_match(
            "Blinding Lights",
            &artists,
            200,
            "Blinding Lights (Live)",
            "Fan",
            202,
        );
        let wrong_dur = score_text_match(
            "Blinding Lights",
            &artists,
            200,
            "Blinding Lights",
            "The Weeknd",
            30,
        );
        assert!(good.unwrap() > live.unwrap_or(-999));
        assert!(wrong_dur.is_none());

        let fa_artists = vec!["شادمهر عقیلی".to_string()];
        let fa_good = score_text_match("تقدیر", &fa_artists, 240, "تقدیر", "شادمهر عقیلی", 242);
        assert!(fa_good.is_some());
    }
}
