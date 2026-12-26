export type ProxyMode = 'none' | 'system' | 'manual';
export type ProxyProtocol = 'http' | 'https' | 'socks5';
export type AudioQuality = 'low' | 'medium' | 'high' | 'lossless';

export interface ProxyConfig {
  mode: ProxyMode;
  protocol: ProxyProtocol;
  host: string;
  port: number;
  username: string | null;
  password: string | null;
  split_proxy: boolean;
  audio_proxy_url: string | null;
}

export interface SpotifyEndpointConfig {
  totp_secret: string;
  totp_version: number;
  pathfinder_home_hash: string;
  market: string;
}

export interface AppSettings {
  proxy: ProxyConfig;
  audio_quality: AudioQuality;
  low_spec_mode: boolean;
  minimize_to_tray: boolean;
  cache_limit_mb: number;
  download_dir: string;
  gapless_playback: boolean;
  normalize_volume: boolean;
  auto_check_updates: boolean;
  spotify_endpoints: SpotifyEndpointConfig;
}

export interface ProxyTestResult {
  ok: boolean;
  target: string;
  status_code: number | null;
  latency_ms: number;
  message: string;
}

export interface CacheStats {
  cached_tracks: number;
  offline_downloads: number;
  db_size_bytes: number;
}

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  data_dir: string;
}

export interface SpotifyAuthStatus {
  logged_in: boolean;
  user_id: string | null;
  display_name: string | null;
  avatar_url: string | null;
}

export interface SpotifyTrack {
  id: string;
  name: string;
  artists: string[];
  album_name: string;
  duration_ms: number;
  cover_url: string | null;
  is_liked: boolean;
}

export interface SpotifyPlaylist {
  id: string;
  name: string;
  description: string;
  owner: string;
  track_count: number;
  cover_url: string | null;
}

export interface HomeCard {
  id: string;
  kind: string;
  title: string;
  subtitle: string;
  cover_url: string | null;
  badge?: string | null;
  album_name?: string | null;
  duration_ms?: number | null;
}

export interface HomeSection {
  title: string;
  eyebrow?: string | null;
  category?: string | null;
  items: HomeCard[];
}

export interface HomePrefs {
  dismissed_cards: string[];
  hidden_shelves: string[];
  shuffle_seed: number;
}

export interface HomeMeta {
  updated_at: string | null;
  prefs: HomePrefs;
}

export interface SearchResults {
  tracks: SpotifyTrack[];
  playlists: SpotifyPlaylist[];
}

export type RepeatMode = 'off' | 'all' | 'one';

export interface PlaybackState {
  is_playing: boolean;
  is_loading: boolean;
  position_ms: number;
  duration_ms: number;
  volume: number;
  finished: boolean;
  source_label: string | null;
}

export interface QueueSnapshot {
  tracks: SpotifyTrack[];
  current_index: number | null;
  shuffle: boolean;
  repeat: RepeatMode;
}

export interface EqSettings {
  enabled: boolean;
  bass_db: number;
  mid_db: number;
  treble_db: number;
}

export interface AudioCandidate {
  provider: string;
  source_id: string;
  title: string;
  uploader: string;
  duration_secs: number;
  thumbnail_url: string | null;
}

export interface LyricLine {
  time_ms: number;
  text: string;
}

export interface LyricsData {
  track_name: string;
  artist_name: string;
  synced: boolean;
  lines: LyricLine[];
  plain_lyrics: string | null;
  source: string;
}

export interface OfflineDownload {
  spotify_id: string;
  title: string;
  artists: string[];
  album_name: string;
  duration_ms: number;
  cover_url: string | null;
  file_path: string;
  quality: string;
  size_bytes: number;
  downloaded_at: string;
}

export interface UpdateInfo {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_notes: string;
  download_url: string | null;
  asset_name: string | null;
  release_url: string;
}

export type NavTab = 'home' | 'search' | 'library' | 'playlist' | 'lyrics' | 'downloads' | 'settings';

export interface EngineDiagnostic {
  engine: string;
  ok: boolean;
  latency_ms: number;
  detail: string;
}

export interface AudioToolsStatus {
  ytdlp_ready: boolean;
  ytdlp_detail: string;
  deno_ready: boolean;
  deno_detail: string;
  ffmpeg_ready: boolean;
  ffmpeg_detail: string;
  cookies_found: boolean;
  cookies_detail: string;
  effective_proxy: string;
}
