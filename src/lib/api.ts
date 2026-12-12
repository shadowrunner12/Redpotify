import { invoke } from '@tauri-apps/api/core';
import type {
  AppInfo,
  AppSettings,
  CacheStats,
  HomeSection,
  ProxyTestResult,
  SearchResults,
  SpotifyAuthStatus,
  SpotifyPlaylist,
  SpotifyTrack,
} from './types';

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

const DEFAULT_SETTINGS: AppSettings = {
  proxy: {
    mode: 'system',
    protocol: 'socks5',
    host: '127.0.0.1',
    port: 10808,
    username: null,
    password: null,
    split_proxy: false,
    audio_proxy_url: null,
  },
  audio_quality: 'high',
  low_spec_mode: false,
  minimize_to_tray: true,
  cache_limit_mb: 512,
  download_dir: '',
  gapless_playback: true,
  normalize_volume: true,
  spotify_endpoints: {
    totp_secret: '5507145853487499592248630329347',
    totp_version: 5,
    pathfinder_home_hash: 'd62af2714f2623c923cc9836a3c03307c3c6f275c386c717a7a14746f5c9e123',
    market: 'US',
  },
};

export async function getSettings(): Promise<AppSettings> {
  if (!isTauriRuntime()) return JSON.parse(JSON.stringify(DEFAULT_SETTINGS));
  return invoke<AppSettings>('get_settings');
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  if (!isTauriRuntime()) return settings;
  return invoke<AppSettings>('save_settings', { settings });
}

export async function testProxyConnection(targetUrl: string): Promise<ProxyTestResult> {
  if (!isTauriRuntime()) {
    return {
      ok: true,
      target: targetUrl,
      status_code: 200,
      latency_ms: 40,
      message: 'Browser preview mode',
    };
  }
  return invoke<ProxyTestResult>('test_proxy_connection', { targetUrl });
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriRuntime()) {
    return { name: 'Redpotify', version: '0.2.0', os: 'windows', arch: 'x86_64', data_dir: 'preview://local' };
  }
  return invoke<AppInfo>('get_app_info');
}

export async function getCacheStats(): Promise<CacheStats> {
  if (!isTauriRuntime()) return { cached_tracks: 0, offline_downloads: 0, db_size_bytes: 0 };
  return invoke<CacheStats>('get_cache_stats');
}

export async function clearCache(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('clear_cache');
}

export async function openSpotifyLoginWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('open_spotify_login_window');
}

export async function spotifyLoginWithCookie(spDc: string): Promise<SpotifyAuthStatus> {
  if (!isTauriRuntime()) {
    return { logged_in: true, user_id: 'demo', display_name: 'Demo User', avatar_url: null };
  }
  return invoke<SpotifyAuthStatus>('spotify_login_with_cookie', { spDc });
}

export async function spotifyAuthStatus(): Promise<SpotifyAuthStatus> {
  if (!isTauriRuntime()) return { logged_in: false, user_id: null, display_name: null, avatar_url: null };
  return invoke<SpotifyAuthStatus>('spotify_auth_status');
}

export async function spotifyLogout(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('spotify_logout');
}

export async function spotifyGetHome(): Promise<HomeSection[]> {
  if (!isTauriRuntime()) return [];
  return invoke<HomeSection[]>('spotify_get_home');
}

export async function spotifyGetPlaylists(): Promise<SpotifyPlaylist[]> {
  if (!isTauriRuntime()) return [];
  return invoke<SpotifyPlaylist[]>('spotify_get_playlists');
}

export async function spotifyGetLikedSongs(offset = 0, limit = 50): Promise<SpotifyTrack[]> {
  if (!isTauriRuntime()) return [];
  return invoke<SpotifyTrack[]>('spotify_get_liked_songs', { offset, limit });
}

export async function spotifyGetPlaylistTracks(playlistId: string): Promise<SpotifyTrack[]> {
  if (!isTauriRuntime()) return [];
  return invoke<SpotifyTrack[]>('spotify_get_playlist_tracks', { playlistId });
}

export async function spotifyToggleLike(trackId: string, like: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return like;
  return invoke<boolean>('spotify_toggle_like', { trackId, like });
}

export async function spotifySearch(query: string): Promise<SearchResults> {
  if (!isTauriRuntime()) return { tracks: [], playlists: [] };
  return invoke<SearchResults>('spotify_search', { query });
}

export function formatDuration(ms: number): string {
  const totalSec = Math.floor(ms / 1000);
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${mins}:${secs.toString().padStart(2, '0')}`;
}
