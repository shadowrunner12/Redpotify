<script lang="ts">
  import { HardDrive, Music, Play, Trash2, FolderOpen } from 'lucide-svelte';
  import { downloadsOpenFolder, formatDuration } from '../api';
  import type { CacheStats, OfflineDownload, SpotifyTrack } from '../types';

  interface Props {
    cacheStats: CacheStats;
    downloads: OfflineDownload[];
    activeTrackId: string | null;
    onPlayOffline: (dl: OfflineDownload) => void;
    onDeleteOffline: (spotifyId: string) => void;
  }

  let { cacheStats, downloads, activeTrackId, onPlayOffline, onDeleteOffline }: Props = $props();

  let totalMb = $derived(
    (downloads.reduce((acc, d) => acc + d.size_bytes, 0) / (1024 * 1024)).toFixed(1),
  );
</script>

<div class="space-y-6 pb-8">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <div class="flex items-center gap-3">
      <HardDrive class="w-7 h-7 text-rp-red" />
      <div>
        <h1 class="text-2xl font-bold text-white">Offline Downloads</h1>
        <p class="text-xs text-rp-muted">Plays directly from disk without internet or proxy</p>
      </div>
    </div>
    <button
      type="button"
      onclick={() => downloadsOpenFolder()}
      class="inline-flex items-center gap-2 px-4 py-2 rounded-full bg-rp-surface hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
    >
      <FolderOpen class="w-4 h-4 text-rp-red" />
      Open Folder
    </button>
  </div>

  <div class="grid grid-cols-1 sm:grid-cols-3 gap-4">
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Offline Tracks</div>
      <div class="text-2xl font-bold text-white mt-1">{downloads.length}</div>
    </div>
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Offline Audio Size</div>
      <div class="text-2xl font-bold text-white mt-1">{totalMb} MB</div>
    </div>
    <div class="rounded-lg bg-rp-surface border border-rp-border p-4">
      <div class="text-xs text-rp-muted">Cached Metadata Tracks</div>
      <div class="text-2xl font-bold text-white mt-1">{cacheStats.cached_tracks}</div>
    </div>
  </div>

  {#if downloads.length === 0}
    <div class="rounded-lg bg-rp-surface border border-rp-border p-8 text-center space-y-2">
      <Music class="w-10 h-10 text-rp-red mx-auto" />
      <div class="text-base font-semibold text-white">No offline tracks yet</div>
      <p class="text-sm text-rp-muted max-w-md mx-auto">
        Click the Download icon next to any song in your Playlists or Liked Songs to save it for offline playback.
      </p>
    </div>
  {:else}
    <div class="rounded-xl bg-rp-surface border border-rp-border divide-y divide-rp-border/40">
      {#each downloads as dl}
        <div
          class="flex items-center justify-between gap-3 px-4 py-3 hover:bg-rp-surfaceHover
            {activeTrackId === dl.spotify_id ? 'bg-rp-red/15' : ''}"
        >
          <button
            type="button"
            onclick={() => onPlayOffline(dl)}
            class="flex items-center gap-3 min-w-0 flex-1 text-left"
          >
            {#if dl.cover_url}
              <img src={dl.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0" />
            {:else}
              <div class="w-10 h-10 rounded bg-rp-base flex items-center justify-center shrink-0">
                <Play class="w-4 h-4 text-rp-red fill-rp-red" />
              </div>
            {/if}
            <div class="min-w-0">
              <div class="text-sm font-semibold truncate {activeTrackId === dl.spotify_id ? 'text-rp-red' : 'text-white'}">
                {dl.title}
              </div>
              <div class="text-xs text-rp-muted truncate">
                {dl.artists.join(', ')} · {(dl.size_bytes / (1024 * 1024)).toFixed(1)} MB · {dl.quality.toUpperCase()}
              </div>
            </div>
          </button>

          <div class="flex items-center gap-3 shrink-0">
            <span class="text-xs text-rp-muted font-mono">{formatDuration(dl.duration_ms)}</span>
            <button
              type="button"
              onclick={() => onDeleteOffline(dl.spotify_id)}
              title="Delete offline file"
              class="p-1.5 rounded-lg text-rp-muted hover:text-rp-red hover:bg-rp-base"
            >
              <Trash2 class="w-4 h-4" />
            </button>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>
