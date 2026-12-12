import { invoke } from '@tauri-apps/api/core';
import type { AppInfo, AppSettings, CacheStats, ProxyTestResult } from './types';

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
      latency_ms: 42,
      message: 'Browser preview mode (run inside Tauri for live proxy test)',
    };
  }
  return invoke<ProxyTestResult>('test_proxy_connection', { targetUrl });
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriRuntime()) {
    return {
      name: 'Redpotify',
      version: '0.1.0',
      os: 'windows',
      arch: 'x86_64',
      data_dir: 'preview://local',
    };
  }
  return invoke<AppInfo>('get_app_info');
}

export async function getCacheStats(): Promise<CacheStats> {
  if (!isTauriRuntime()) {
    return { cached_tracks: 0, offline_downloads: 0, db_size_bytes: 0 };
  }
  return invoke<CacheStats>('get_cache_stats');
}

export async function clearCache(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>('clear_cache');
}
