import { invoke } from '@tauri-apps/api/core';
import type {
  AppInfo,
  AppSettings,
  CacheStats,
  HomeMeta,
  HomePrefs,
  HomeSection,
  ProxyTestResult,
  SearchResults,
  SpotifyAuthStatus,
  SpotifyPlaylist,
  SpotifyTrack,
  PlaybackState,
  QueueSnapshot,
  RepeatMode,
  EqSettings,
  AudioCandidate,
  LyricsData,
  OfflineDownload,
  UpdateInfo,
  EngineDiagnostic,
  AudioToolsStatus,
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
  auto_check_updates: true,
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

export async function spotifyGetHome(shuffle = false): Promise<HomeSection[]> {
  if (!isTauriRuntime()) return [];
  return invoke<HomeSection[]>('spotify_get_home', { shuffle });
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

export async function playerPlayTrack(
  track: SpotifyTrack,
  contextTracks?: SpotifyTrack[],
): Promise<PlaybackState> {
  if (!isTauriRuntime()) {
    return {
      is_playing: true,
      is_loading: false,
      position_ms: 0,
      duration_ms: track.duration_ms,
      volume: 0.8,
      finished: false,
      source_label: 'preview',
    };
  }
  return invoke<PlaybackState>('player_play_track', { track, contextTracks: contextTracks ?? null });
}

export async function playerTogglePlay(): Promise<PlaybackState> {
  if (!isTauriRuntime()) {
    return { is_playing: false, is_loading: false, position_ms: 0, duration_ms: 0, volume: 0.8, finished: false, source_label: null };
  }
  return invoke<PlaybackState>('player_toggle_play');
}

export async function playerNext(): Promise<SpotifyTrack | null> {
  if (!isTauriRuntime()) return null;
  return invoke<SpotifyTrack | null>('player_next');
}

export async function playerPrev(): Promise<SpotifyTrack | null> {
  if (!isTauriRuntime()) return null;
  return invoke<SpotifyTrack | null>('player_prev');
}

export async function playerSeek(positionMs: number): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('player_seek', { positionMs });
}

export async function playerSetVolume(volume: number): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('player_set_volume', { volume });
}

export async function playerGetState(): Promise<PlaybackState> {
  if (!isTauriRuntime()) {
    return { is_playing: false, is_loading: false, position_ms: 0, duration_ms: 0, volume: 0.8, finished: false, source_label: null };
  }
  return invoke<PlaybackState>('player_get_state');
}

export async function queueGet(): Promise<QueueSnapshot> {
  if (!isTauriRuntime()) return { tracks: [], current_index: null, shuffle: false, repeat: 'off' };
  return invoke<QueueSnapshot>('queue_get');
}

export async function queueRemove(index: number): Promise<QueueSnapshot> {
  if (!isTauriRuntime()) return { tracks: [], current_index: null, shuffle: false, repeat: 'off' };
  return invoke<QueueSnapshot>('queue_remove', { index });
}

export async function queueSetShuffle(enabled: boolean): Promise<QueueSnapshot> {
  if (!isTauriRuntime()) return { tracks: [], current_index: null, shuffle: enabled, repeat: 'off' };
  return invoke<QueueSnapshot>('queue_set_shuffle', { enabled });
}

export async function queueCycleRepeat(): Promise<RepeatMode> {
  if (!isTauriRuntime()) return 'off';
  return invoke<RepeatMode>('queue_cycle_repeat');
}

export async function queueJump(index: number): Promise<SpotifyTrack | null> {
  if (!isTauriRuntime()) return null;
  return invoke<SpotifyTrack | null>('queue_jump', { index });
}

export async function eqGet(): Promise<EqSettings> {
  if (!isTauriRuntime()) return { enabled: false, bass_db: 0, mid_db: 0, treble_db: 0 };
  return invoke<EqSettings>('eq_get');
}

export async function eqSet(eq: EqSettings): Promise<EqSettings> {
  if (!isTauriRuntime()) return eq;
  return invoke<EqSettings>('eq_set', { eq });
}

export async function audioSearchAlternatives(track: SpotifyTrack): Promise<AudioCandidate[]> {
  if (!isTauriRuntime()) return [];
  return invoke<AudioCandidate[]>('audio_search_alternatives', { track });
}

export async function audioSelectAlternative(
  track: SpotifyTrack,
  candidate: AudioCandidate,
): Promise<PlaybackState> {
  if (!isTauriRuntime()) {
    return { is_playing: true, is_loading: false, position_ms: 0, duration_ms: track.duration_ms, volume: 0.8, finished: false, source_label: candidate.title };
  }
  return invoke<PlaybackState>('audio_select_alternative', { track, candidate });
}

export async function lyricsGet(track: SpotifyTrack): Promise<LyricsData | null> {
  if (!isTauriRuntime()) return null;
  return invoke<LyricsData | null>('lyrics_get', { track });
}

export async function downloadTrack(track: SpotifyTrack): Promise<OfflineDownload> {
  if (!isTauriRuntime()) {
    return {
      spotify_id: track.id,
      title: track.name,
      artists: track.artists,
      album_name: track.album_name,
      duration_ms: track.duration_ms,
      cover_url: track.cover_url,
      file_path: 'preview://offline.m4a',
      quality: 'high',
      size_bytes: 3_500_000,
      downloaded_at: new Date().toISOString(),
    };
  }
  return invoke<OfflineDownload>('download_track', { track });
}

export async function downloadsList(): Promise<OfflineDownload[]> {
  if (!isTauriRuntime()) return [];
  return invoke<OfflineDownload[]>('downloads_list');
}

export async function downloadDelete(spotifyId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('download_delete', { spotifyId });
}

export async function downloadsOpenFolder(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('downloads_open_folder');
}

export async function queueAdd(track: SpotifyTrack): Promise<QueueSnapshot> {
  if (!isTauriRuntime()) return { tracks: [track], current_index: 0, shuffle: false, repeat: 'off' };
  return invoke<QueueSnapshot>('queue_add', { track });
}

export async function closeSpotifyLoginWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('close_spotify_login_window');
}

export async function spotifyTryCaptureLoginCookie(): Promise<SpotifyAuthStatus | null> {
  if (!isTauriRuntime()) return null;
  return invoke<SpotifyAuthStatus | null>('spotify_try_capture_login_cookie');
}

export async function checkForUpdates(): Promise<UpdateInfo> {
  if (!isTauriRuntime()) {
    return {
      current_version: '1.1.0',
      latest_version: 'v1.1.0',
      has_update: false,
      release_notes: '',
      download_url: null,
      asset_name: null,
      release_url: 'https://github.com/shadowrunner12/Redpotify/releases',
    };
  }
  return invoke<UpdateInfo>('check_for_updates');
}

export async function installUpdate(downloadUrl: string, assetName: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('install_update', { downloadUrl, assetName });
}

export async function clearStreamCache(): Promise<number> {
  if (!isTauriRuntime()) return 0;
  return invoke<number>('clear_stream_cache');
}

export async function getStreamCachedIds(): Promise<string[]> {
  if (!isTauriRuntime()) return [];
  return invoke<string[]>('get_stream_cached_ids');
}

export async function diagnoseAudioEngines(): Promise<EngineDiagnostic[]> {
  if (!isTauriRuntime()) return [];
  return invoke<EngineDiagnostic[]>('diagnose_audio_engines');
}

export async function spotifyGetCachedHome(): Promise<HomeSection[]> {
  if (!isTauriRuntime()) return [];
  return invoke<HomeSection[]>('spotify_get_cached_home');
}

export async function spotifyGetHomeMeta(): Promise<HomeMeta> {
  if (!isTauriRuntime()) {
    return { updated_at: null, prefs: { dismissed_cards: [], hidden_shelves: [], shuffle_seed: 0 } };
  }
  return invoke<HomeMeta>('spotify_get_home_meta');
}

export async function spotifyDismissHomeCard(cardKey: string): Promise<HomePrefs> {
  if (!isTauriRuntime()) return { dismissed_cards: [cardKey], hidden_shelves: [], shuffle_seed: 0 };
  return invoke<HomePrefs>('spotify_dismiss_home_card', { cardKey });
}

export async function spotifyHideHomeShelf(title: string): Promise<HomePrefs> {
  if (!isTauriRuntime()) return { dismissed_cards: [], hidden_shelves: [title], shuffle_seed: 0 };
  return invoke<HomePrefs>('spotify_hide_home_shelf', { title });
}

export async function spotifyResetHomePrefs(): Promise<HomePrefs> {
  if (!isTauriRuntime()) return { dismissed_cards: [], hidden_shelves: [], shuffle_seed: 0 };
  return invoke<HomePrefs>('spotify_reset_home_prefs');
}

export async function getAudioToolsInfo(): Promise<AudioToolsStatus> {
  if (!isTauriRuntime()) {
    return {
      ytdlp_ready: false,
      ytdlp_detail: 'Browser preview',
      deno_ready: false,
      deno_detail: 'Browser preview',
      ffmpeg_ready: false,
      ffmpeg_detail: 'Browser preview',
      cookies_found: false,
      cookies_detail: 'Browser preview',
      effective_proxy: 'Browser preview',
    };
  }
  return invoke<AudioToolsStatus>('get_audio_tools_info');
}

export async function repairAudioTools(): Promise<AudioToolsStatus> {
  if (!isTauriRuntime()) return getAudioToolsInfo();
  return invoke<AudioToolsStatus>('repair_audio_tools');
}

export async function exportDiagnosticReport(diagResults?: EngineDiagnostic[]): Promise<string> {
  if (!isTauriRuntime()) return 'Redpotify browser preview';
  return invoke<string>('export_diagnostic_report', { diagResults: diagResults ?? [] });
}

export async function spotifyGetAlbumTracks(
  albumId: string,
  albumTitle: string,
  artistHint: string,
  coverUrl: string | null,
): Promise<SpotifyTrack[]> {
  if (!isTauriRuntime()) return [];
  return invoke<SpotifyTrack[]>('spotify_get_album_tracks', {
    albumId,
    albumTitle,
    artistHint,
    coverUrl,
  });
}
