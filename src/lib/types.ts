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

export interface AppSettings {
  proxy: ProxyConfig;
  audio_quality: AudioQuality;
  low_spec_mode: boolean;
  minimize_to_tray: boolean;
  cache_limit_mb: number;
  download_dir: string;
  gapless_playback: boolean;
  normalize_volume: boolean;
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

export type NavTab = 'home' | 'search' | 'library' | 'downloads' | 'settings';
