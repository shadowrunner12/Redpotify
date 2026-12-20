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

/// True when `rodio::Decoder` (Symphonia) can decode the file without panicking.
/// Rejects WebM/Opus and un-remuxed `ftypdash` containers upfront so Symphonia never panics on init seek.
pub fn is_decodable(path: &Path) -> bool {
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
    // Reject WebM (Opus) and raw DASH fragmented MP4 (`ftypdash`) before Symphonia touches them
    if header[0..4] == [0x1A, 0x45, 0xDF, 0xA3] || &header[4..12] == b"ftypdash" {
        return false;
    }
    drop(f);

    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(file) = File::open(path) else {
            return false;
        };
        rodio::Decoder::new(BufReader::new(file)).is_ok()
    }))
    .unwrap_or(false)
}

/// Remove leftover `.part`/`_tmp` files and any corrupt or undecodable files in `stream_cache` on startup.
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
            || fname.contains("_ytdlp_t")
            || fname.contains("_stream_t");
        if is_temp || !is_valid_audio_file(&path) || !is_decodable(&path) {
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

/// Fast (< 2.5s) video ID lookup before streaming. If InnerTube search is slow or blocked,
/// returns `None` immediately so `yt-dlp` resolves `ytsearch1:` inline without wasting time.
pub async fn fast_resolve_youtube_id(
    client: &Client,
    track: &SpotifyTrack,
) -> Option<AudioCandidate> {
    let query = format!("{} - {} official audio", track.artists.join(" "), track.name);
    let mut items = tokio::time::timeout(Duration::from_millis(2400), search_innertube(client, &query))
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
    match proxy_arg.as_deref() {
        Some("") => {
            for k in [
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "http_proxy",
                "https_proxy",
                "all_proxy",
            ] {
                cmd.env_remove(k);
            }
        }
        Some(p) => {
            for k in [
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "http_proxy",
                "https_proxy",
                "all_proxy",
            ] {
                cmd.env(k, p);
            }
        }
        None => {}
    }
}

fn find_ytdlp_binary() -> Option<PathBuf> {
    let managed = ytdlp_managed_path();
    if managed.metadata().map(|m| m.len() > 1_000_000).unwrap_or(false) {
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
        return Some(PathBuf::from("yt-dlp"));
    }
    None
}

fn find_deno_binary() -> Option<PathBuf> {
    let managed = deno_managed_path();
    if managed.metadata().map(|m| m.len() > 10_000_000).unwrap_or(false) {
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
    if probe
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Some(PathBuf::from("ffmpeg"));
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

async fn ensure_ytdlp_binary(client: &Client) -> Option<PathBuf> {
    let managed = ytdlp_managed_path();
    let fresh = managed
        .metadata()
        .ok()
        .filter(|m| m.len() > 1_000_000)
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .map(|age| age < Duration::from_secs(5 * 24 * 3600))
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

// ---------- Single Ultra-Fast Real-Time Streaming Engine (`yt-dlp | ffmpeg -> rodio`) ----------

/// Spawn `yt-dlp -o - | ffmpeg -probesize 32768 -analyzeduration 0 -fflags nobuffer`
/// to stream decoded PCM samples into `SharedPcmBuffer` in real time (starting playback as soon
/// as ~0.3s of audio arrives!) while simultaneously writing `<track_id>_yt.mp3` to `stream_cache`.
pub async fn start_live_ytdlp_stream(
    client: &Client,
    track: &SpotifyTrack,
    yt_source_id: &str,
    proxy: &ProxyConfig,
    cache_dir: &Path,
    cache_limit_mb: u32,
) -> AppResult<(Arc<SharedPcmBuffer>, String)> {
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
    let cache_final = cache_dir.join(format!("{}_yt.mp3", track.id));
    let cache_tmp = cache_dir.join(format!("{}_stream_t{seq}.mp3", track.id));

    let target = if yt_source_id.is_empty() {
        format!(
            "ytsearch1:{} - {} official audio",
            track.artists.join(" "),
            track.name
        )
    } else {
        format!("https://www.youtube.com/watch?v={yt_source_id}")
    };

    let proxy_arg = proxy.effective_cli_proxy_arg();
    let deno_opt = find_deno_binary();
    let (provider_label, auth_args) = build_ytdlp_auth_args();

    let mut yt_cmd = Command::new(&ytdlp_bin);
    apply_no_window(&mut yt_cmd);
    yt_cmd.env("PYTHONIOENCODING", "utf-8");
    yt_cmd.env("PYTHONUTF8", "1");
    apply_proxy_env(&mut yt_cmd, &proxy_arg);
    yt_cmd.args([
        "-f",
        "bestaudio[ext=webm]/bestaudio[acodec=opus]/bestaudio[ext=m4a]/bestaudio",
        "--no-playlist",
        "--no-warnings",
        "--no-check-certificates",
        "--no-cache-dir",
        "--buffer-size",
        "16K",
        "--socket-timeout",
        "12",
        "--retries",
        "2",
        "-o",
        "-",
    ]);
    if let Some(ref deno) = deno_opt {
        yt_cmd.args(["--js-runtimes", &format!("deno:{}", deno.display())]);
    }
    if let Some(ref p) = proxy_arg {
        yt_cmd.args(["--proxy", p]);
    }
    for arg in &auth_args {
        yt_cmd.arg(arg);
    }
    yt_cmd.arg(&target);
    yt_cmd.stdin(Stdio::null());
    yt_cmd.stdout(Stdio::piped());
    yt_cmd.stderr(Stdio::piped());

    let mut yt_child = yt_cmd
        .spawn()
        .map_err(|e| AppError::Spotify(format!("Failed to launch yt-dlp: {e}")))?;
    let yt_stdout = yt_child
        .stdout
        .take()
        .ok_or_else(|| AppError::Spotify("Failed to open yt-dlp stdout pipe".to_string()))?;
    let yt_stderr = yt_child.stderr.take();

    let sr_str = STREAM_SAMPLE_RATE.to_string();
    let ch_str = STREAM_CHANNELS.to_string();
    let mut ff_cmd = Command::new(&ffmpeg_bin);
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
        "32768",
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
        "-y",
        "-vn",
        "-c:a",
        "libmp3lame",
        "-q:a",
        "3",
    ]);
    ff_cmd.arg(&cache_tmp);
    ff_cmd.stdin(Stdio::from(yt_stdout));
    ff_cmd.stdout(Stdio::piped());
    ff_cmd.stderr(Stdio::piped());

    let mut ff_child = match ff_cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = yt_child.kill();
            let _ = yt_child.wait();
            return Err(AppError::Spotify(format!("Failed to launch FFmpeg: {e}")));
        }
    };
    let mut ff_stdout = ff_child
        .stdout
        .take()
        .ok_or_else(|| AppError::Spotify("Failed to open FFmpeg stdout pipe".to_string()))?;
    let ff_stderr = ff_child.stderr.take();

    let pcm_buf = SharedPcmBuffer::new(vec![yt_child, ff_child]);

    // Drain yt-dlp + ffmpeg stderr asynchronously so OS pipe buffers never block
    let err_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    if let Some(se) = yt_stderr {
        let log_clone = Arc::clone(&err_log);
        thread::spawn(move || {
            for line in BufReader::new(se).lines().map_while(Result::ok) {
                let t = line.trim().to_string();
                if !t.is_empty() {
                    if let Ok(mut g) = log_clone.lock() {
                        if g.len() < 25 {
                            g.push(t);
                        }
                    }
                }
            }
        });
    }
    if let Some(se) = ff_stderr {
        let log_clone = Arc::clone(&err_log);
        thread::spawn(move || {
            for line in BufReader::new(se).lines().map_while(Result::ok) {
                let t = line.trim().to_string();
                if !t.is_empty() {
                    if let Ok(mut g) = log_clone.lock() {
                        if g.len() < 25 {
                            g.push(format!("ffmpeg: {t}"));
                        }
                    }
                }
            }
        });
    }

    // Background PCM pipe reader + automatic cache finalizer
    let buf_writer = Arc::clone(&pcm_buf);
    let err_reader = Arc::clone(&err_log);
    let cache_dir_owned = cache_dir.to_path_buf();
    let target_for_log = target.clone();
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
                        if !buf_writer.push_s16le_bytes(&aligned) {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }

        let aborted = buf_writer.is_aborted();
        let err_msg = if total_pcm_bytes == 0 && !aborted {
            let joined = err_reader
                .lock()
                .map(|g| g.join(" || "))
                .unwrap_or_default();
            append_diag_log(&format!(
                "live stream failed (target={}): {}",
                target_for_log, joined
            ));
            if joined.contains("not a bot") || joined.contains("Sign in to confirm") {
                Some("YouTube rejected cookies/IP (refresh youtube_cookies.txt in Incognito)".to_string())
            } else if joined.is_empty() {
                Some("Stream closed before sending audio (check V2Ray proxy)".to_string())
            } else {
                Some(joined.chars().take(140).collect())
            }
        } else {
            None
        };

        buf_writer.finish(err_msg);

        // Finalize simultaneous MP3 cache file if full stream completed without user aborting
        if !aborted && total_pcm_bytes > 44_100 && is_valid_audio_file(&cache_tmp) {
            let _ = std::fs::remove_file(&cache_final);
            if std::fs::rename(&cache_tmp, &cache_final).is_ok() {
                let _ = enforce_dir_size_limit(
                    &cache_dir_owned,
                    cache_limit_mb,
                    Some(cache_final.as_path()),
                );
            } else {
                let _ = std::fs::remove_file(&cache_tmp);
            }
        } else {
            let _ = std::fs::remove_file(&cache_tmp);
        }
    });

    // Wait only until ~0.28 seconds of PCM samples (~25,000 samples) arrive — then start playing immediately!
    let prebuffer_buf = Arc::clone(&pcm_buf);
    let prebuffer_res = tokio::task::spawn_blocking(move || {
        prebuffer_buf.wait_for_prebuffer(24_696, Duration::from_secs(32))
    })
    .await
    .map_err(|e| AppError::Spotify(format!("Stream task error: {e}")))?;

    if let Err(msg) = prebuffer_res {
        pcm_buf.abort_and_kill();
        return Err(AppError::Spotify(format!("Live stream failed: {msg}")));
    }

    Ok((pcm_buf, format!("{provider_label} · {}", track.name)))
}

// ---------- Single Fast File Downloader (Offline Downloads & Next-Track Pre-Cache) ----------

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
    let seq = YTDLP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_prefix = format!("{file_prefix}_ytdlp_t{seq}");
    let out_tmpl = dest_dir
        .join(format!("{temp_prefix}.%(ext)s"))
        .to_string_lossy()
        .to_string();

    let target = if yt_source_id.is_empty() {
        format!(
            "ytsearch1:{} - {} official audio",
            track.artists.join(" "),
            track.name
        )
    } else {
        format!("https://www.youtube.com/watch?v={yt_source_id}")
    };

    let proxy_arg = proxy.effective_cli_proxy_arg();
    let deno_opt = find_deno_binary();
    let (_, auth_args) = build_ytdlp_auth_args();
    let target_for_cmd = target.clone();

    let out = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(ytdlp_bin);
        apply_no_window(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PYTHONUTF8", "1");
        apply_proxy_env(&mut cmd, &proxy_arg);
        cmd.args([
            "-f",
            "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio",
            "--concurrent-fragments",
            "4",
            "-x",
            "--audio-format",
            "mp3",
            "--audio-quality",
            "2",
            "-o",
            &out_tmpl,
            "--no-playlist",
            "--no-warnings",
            "--no-part",
            "--no-check-certificates",
            "--no-cache-dir",
            "--socket-timeout",
            "15",
            "--retries",
            "2",
        ]);
        cmd.arg("--ffmpeg-location").arg(&ffmpeg_bin);
        if let Some(ref deno) = deno_opt {
            cmd.args(["--js-runtimes", &format!("deno:{}", deno.display())]);
        }
        if let Some(ref p) = proxy_arg {
            cmd.args(["--proxy", p]);
        }
        for a in auth_args {
            cmd.arg(a);
        }
        cmd.arg(target_for_cmd);
        cmd.output()
    })
    .await
    .map_err(|e| AppError::Spotify(format!("Download task error: {e}")))?
    .map_err(|e| AppError::Spotify(format!("yt-dlp execution error: {e}")))?;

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
                    .map(|n| n.starts_with(&temp_prefix))
                    .unwrap_or(false)
        })
        .collect();

    if out.status.success() {
        if let Some(prod_path) = produced.first() {
            if is_valid_audio_file(prod_path) && is_decodable(prod_path) {
                let size = std::fs::metadata(prod_path).map(|m| m.len()).unwrap_or(0);
                let final_path = dest_dir.join(format!("{file_prefix}_yt.mp3"));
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
                        mime_type: "audio/mpeg".to_string(),
                        user_agent: None,
                    },
                    final_path,
                    size,
                ));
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

pub async fn install_or_repair_audio_tools(
    client: &Client,
    proxy: &ProxyConfig,
) -> AudioToolsStatus {
    let _ = ensure_ytdlp_binary(client).await;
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
                engine: "Live Stream Engine (yt-dlp + FFmpeg Pipe)".to_string(),
                ok: true,
                latency_ms: ttfa_ms,
                detail: format!("Time-to-First-Audio: {ttfa_ms} ms ({label})"),
            });
        }
        Err(e) => {
            results.push(EngineDiagnostic {
                engine: "Live Stream Engine (yt-dlp + FFmpeg Pipe)".to_string(),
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
