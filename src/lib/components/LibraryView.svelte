<script lang="ts">
  import { HardDrive, Heart, Music } from 'lucide-svelte';
  import type { CacheStats } from '../types';

  interface Props {
    mode: 'library' | 'downloads';
    cacheStats: CacheStats;
  }

  let { mode, cacheStats }: Props = $props();
</script>

<div class="space-y-6 pb-8">
  <div class="flex items-center gap-3">
    {#if mode === 'downloads'}
      <HardDrive class="w-7 h-7 text-rp-red" />
      <h1 class="text-2xl font-bold text-white">Offline Downloads</h1>
    {:else}
      <Heart class="w-7 h-7 text-rp-red fill-rp-red" />
      <h1 class="text-2xl font-bold text-white">Your Library</h1>
    {/if}
  </div>

  <div class="grid grid-cols-1 sm:grid-cols-3 gap-4">
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Cached Metadata Tracks</div>
      <div class="text-2xl font-bold text-white mt-1">{cacheStats.cached_tracks}</div>
    </div>
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Offline Downloaded Tracks</div>
      <div class="text-2xl font-bold text-white mt-1">{cacheStats.offline_downloads}</div>
    </div>
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Local Database Size</div>
      <div class="text-2xl font-bold text-white mt-1">{(cacheStats.db_size_bytes / 1024).toFixed(1)} KB</div>
    </div>
  </div>

  <div class="rounded-lg bg-rp-surface border border-rp-border p-8 text-center space-y-2">
    <Music class="w-10 h-10 text-rp-red mx-auto" />
    <div class="text-base font-semibold text-white">
      {mode === 'downloads' ? 'No offline tracks downloaded yet' : 'Ready for Spotify Library Sync'}
    </div>
    <p class="text-sm text-rp-muted max-w-md mx-auto">
      {mode === 'downloads'
        ? 'SQLite offline storage is initialized. Track downloads with ID3 cover tagging will be enabled in Phase 4.'
        : 'Your Liked Songs and Spotify playlists will appear here once Phase 2 authentication is added.'}
    </p>
  </div>
</div>
