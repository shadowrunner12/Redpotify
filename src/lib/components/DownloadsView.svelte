<script lang="ts">
  import { HardDrive, Music, Play, Trash2, FolderOpen } from 'lucide-svelte';
  import { downloadsOpenFolder, formatDuration } from '../api';
  import type { CacheStats, OfflineDownload } from '../types';

  interface Props {
    cacheStats: CacheStats;
    downloads: OfflineDownload[];
    activeTrackId: string | null;
    isPlaying: boolean;
    onPlayOffline: (dl: OfflineDownload) => void;
    onDeleteOffline: (spotifyId: string) => void;
  }

  let { cacheStats, downloads, activeTrackId, isPlaying, onPlayOffline, onDeleteOffline }: Props = $props();

  let totalMb = $derived(
    (downloads.reduce((acc, d) => acc + d.size_bytes, 0) / (1024 * 1024)).toFixed(1),
  );
</script>

<div class="-mx-6 -mt-6 min-h-full pb-12">
  <!-- Full-bleed Spotify Collection Header -->
  <div class="bg-gradient-to-b from-[#1f4d36]/80 via-[#122b1e]/55 to-rp-base px-6 pt-12 pb-6 flex flex-col sm:flex-row sm:items-end gap-6">
    <div class="w-40 h-40 lg:w-48 lg:h-48 rounded-md bg-gradient-to-br from-emerald-500 to-emerald-950 flex items-center justify-center shadow-[0_12px_40px_rgba(0,0,0,0.65)] shrink-0">
      <HardDrive class="w-20 h-20 text-white" />
    </div>
    <div class="min-w-0 flex-1 space-y-2 pb-1">
      <div class="text-xs font-bold text-white/90">Offline Library</div>
      <h1 class="text-3xl sm:text-5xl font-black tracking-tight text-white">Downloads</h1>
      <div class="text-sm text-white/80 flex flex-wrap items-center gap-1.5">
        <span>{downloads.length} offline songs</span>
        <span>•</span>
        <span>{totalMb} MB</span>
        <span>•</span>
        <span>{cacheStats.cached_tracks} cached tracks</span>
      </div>
    </div>
  </div>

  <!-- Action Bar -->
  <div class="px-6 py-4 flex items-center gap-4">
    <button
      type="button"
      disabled={downloads.length === 0}
      onclick={() => downloads.length > 0 && onPlayOffline(downloads[0])}
      class="w-14 h-14 rounded-full bg-rp-red hover:bg-rp-redHover hover:scale-105 disabled:opacity-40 text-white flex items-center justify-center shadow-[0_8px_20px_rgba(0,0,0,0.5)] transition-all"
      title="Play Offline Downloads"
    >
      <Play class="w-6 h-6 fill-white ml-0.5" />
    </button>

    <button
      type="button"
      onclick={() => downloadsOpenFolder()}
      class="inline-flex items-center gap-2 px-4 py-2 rounded-full bg-white/10 hover:bg-white/[0.16] text-xs font-semibold text-white transition-colors"
    >
      <FolderOpen class="w-4 h-4" />
      Open Folder
    </button>
  </div>

  <div class="px-6">
    {#if downloads.length === 0}
      <div class="py-16 text-center space-y-2">
        <Music class="w-10 h-10 text-rp-muted mx-auto" />
        <div class="text-lg font-bold text-white">No offline downloads yet</div>
        <p class="text-sm text-rp-muted max-w-md mx-auto">
          Click the download icon next to any song to save it for instant playback without internet or proxy.
        </p>
      </div>
    {:else}
      <div class="space-y-0.5">
        {#each downloads as dl, idx (dl.spotify_id)}
          <div
            class="group flex items-center justify-between gap-4 px-3 py-2 rounded-md hover:bg-white/[0.08] transition-colors
              {activeTrackId === dl.spotify_id ? 'bg-white/[0.08]' : ''}"
          >
            <button
              type="button"
              onclick={() => onPlayOffline(dl)}
              class="flex items-center gap-3 min-w-0 flex-1 text-left"
            >
              <div class="w-6 flex items-center justify-center text-sm tabular-nums text-rp-muted shrink-0">
                {#if activeTrackId === dl.spotify_id}
                  <div class="eq-bars {isPlaying ? '' : 'paused'}" aria-hidden="true">
                    <span></span><span></span><span></span>
                  </div>
                {:else}
                  <span class="group-hover:hidden">{idx + 1}</span>
                  <Play class="w-4 h-4 hidden group-hover:block text-white fill-white ml-0.5" />
                {/if}
              </div>

              {#if dl.cover_url}
                <img src={dl.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0 bg-[#242424]" />
              {:else}
                <div class="w-10 h-10 rounded bg-[#242424] flex items-center justify-center shrink-0">
                  <Music class="w-4 h-4 text-rp-muted" />
                </div>
              {/if}

              <div class="min-w-0">
                <div class="text-[14px] font-medium truncate {activeTrackId === dl.spotify_id ? 'text-rp-red' : 'text-white'}">
                  {dl.title}
                </div>
                <div class="text-[12px] text-rp-muted truncate">
                  {dl.artists.join(', ')} • {(dl.size_bytes / (1024 * 1024)).toFixed(1)} MB • {dl.quality.toUpperCase()}
                </div>
              </div>
            </button>

            <div class="flex items-center gap-3 shrink-0">
              <span class="text-[13px] text-rp-muted tabular-nums">{formatDuration(dl.duration_ms)}</span>
              <button
                type="button"
                onclick={() => onDeleteOffline(dl.spotify_id)}
                title="Delete offline file"
                class="p-1.5 rounded-full text-rp-muted hover:text-rp-red opacity-0 group-hover:opacity-100 transition-opacity"
              >
                <Trash2 class="w-4 h-4" />
              </button>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>
</div>
