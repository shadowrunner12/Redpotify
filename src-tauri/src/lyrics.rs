use crate::error::AppResult;
use reqwest::Client;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsData {
    pub track_name: String,
    pub artist_name: String,
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    pub plain_lyrics: Option<String>,
    pub source: String,
}

#[derive(Debug, Deserialize)]
struct LrcLibResp {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

/// Parse standard LRC format (`[mm:ss.xx] line`) into sorted LyricLine entries.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') {
            continue;
        }
        let Some(close_idx) = trimmed.find(']') else {
            continue;
        };
        let tag = &trimmed[1..close_idx];
        let text = trimmed[close_idx + 1..].trim().to_string();
        if let Some(time_ms) = parse_lrc_timestamp(tag) {
            lines.push(LyricLine { time_ms, text });
        }
    }
    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (sec_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, f),
        None => (sec_part, "0"),
    };
    let secs: u64 = sec_str.trim().parse().ok()?;
    let frac_trimmed = frac_str.trim();
    let ms: u64 = match frac_trimmed.len() {
        0 => 0,
        1 => frac_trimmed.parse::<u64>().ok()? * 100,
        2 => frac_trimmed.parse::<u64>().ok()? * 10,
        _ => frac_trimmed[..3].parse::<u64>().ok()?,
    };
    Some(mins * 60_000 + secs * 1_000 + ms)
}

pub async fn fetch_lrclib_lyrics(
    client: &Client,
    track_name: &str,
    artist_name: &str,
    album_name: &str,
    duration_ms: u64,
) -> AppResult<Option<LyricsData>> {
    let duration_secs = duration_ms / 1000;
    let url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}&album_name={}&duration={}",
        urlencoding::encode(track_name),
        urlencoding::encode(artist_name),
        urlencoding::encode(album_name),
        duration_secs
    );

    if let Ok(resp) = client.get(&url).send().await {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<LrcLibResp>().await {
                if let Some(data) = build_lyrics_data(track_name, artist_name, body) {
                    return Ok(Some(data));
                }
            }
        }
    }

    // Fallback to LRCLIB search endpoint
    let query = format!("{artist_name} {track_name}");
    let search_url = format!(
        "https://lrclib.net/api/search?q={}",
        urlencoding::encode(&query)
    );
    if let Ok(resp) = client.get(&search_url).send().await {
        if resp.status().is_success() {
            if let Ok(items) = resp.json::<Vec<LrcLibResp>>().await {
                if let Some(first) = items.into_iter().next() {
                    return Ok(build_lyrics_data(track_name, artist_name, first));
                }
            }
        }
    }

    Ok(None)
}

fn build_lyrics_data(track_name: &str, artist_name: &str, resp: LrcLibResp) -> Option<LyricsData> {
    if let Some(synced) = resp.synced_lyrics {
        let lines = parse_lrc(&synced);
        if !lines.is_empty() {
            return Some(LyricsData {
                track_name: track_name.to_string(),
                artist_name: artist_name.to_string(),
                synced: true,
                lines,
                plain_lyrics: resp.plain_lyrics,
                source: "LRCLIB".to_string(),
            });
        }
    }

    resp.plain_lyrics.map(|plain| LyricsData {
        track_name: track_name.to_string(),
        artist_name: artist_name.to_string(),
        synced: false,
        lines: Vec::new(),
        plain_lyrics: Some(plain),
        source: "LRCLIB".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_timestamps() {
        let raw = "[00:12.50] First line\n[01:05.125] Second line\n[ar:Artist]";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].time_ms, 12_500);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[1].time_ms, 65_125);
        assert_eq!(lines[1].text, "Second line");
    }
}
