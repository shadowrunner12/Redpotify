<script lang="ts">
  import { HardDrive, Music } from 'lucide-svelte';
  import type { CacheStats } from '../types';

  interface Props {
    cacheStats: CacheStats;
  }

  let { cacheStats }: Props = $props();
</script>

<div class="space-y-6 pb-8">
  <div class="flex items-center gap-3">
    <HardDrive class="w-7 h-7 text-rp-red" />
    <h1 class="text-2xl font-bold text-white">Offline Downloads</h1>
  </div>

  <div class="grid grid-cols-1 sm:grid-cols-3 gap-4">
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Cached Spotify Tracks</div>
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
    <div class="text-base font-semibold text-white">Offline Audio Downloads Ready for Phase 4</div>
    <p class="text-sm text-rp-muted max-w-md mx-auto">
      Track metadata is already caching locally in SQLite. Audio streaming arrives in Phase 3 and offline downloads in Phase 4.
    </p>
  </div>
</div>
