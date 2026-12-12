<script lang="ts">
  import { Heart, Play, Clock, Music, RefreshCw, Download, Check, Loader2 } from 'lucide-svelte';
  import { formatDuration } from '../api';
  import type { SpotifyTrack } from '../types';

  interface Props {
    title: string;
    subtitle: string;
    coverUrl: string | null;
    isLikedCollection?: boolean;
    tracks: SpotifyTrack[];
    downloadedIds: Set<string>;
    downloadingIds: Set<string>;
    loading: boolean;
    error: string;
    activeTrackId: string | null;
    onPlayTrack: (track: SpotifyTrack) => void;
    onToggleLike: (track: SpotifyTrack) => void;
    onDownloadTrack: (track: SpotifyTrack) => void;
    onContextMenu?: (track: SpotifyTrack, e: MouseEvent) => void;
    onRefresh: () => void;
  }

  let {
    title,
    subtitle,
    coverUrl,
    isLikedCollection = false,
    tracks,
    downloadedIds,
    downloadingIds,
    loading,
    error,
    activeTrackId,
    onPlayTrack,
    onToggleLike,
    onDownloadTrack,
    onContextMenu,
    onRefresh,
  }: Props = $props();
</script>

<div class="space-y-6 pb-8">
  <div class="rounded-xl bg-gradient-to-b from-rp-red/35 to-rp-surface border border-rp-border p-6 flex flex-wrap items-end gap-5">
    {#if coverUrl}
      <img src={coverUrl} alt={title} class="w-36 h-36 rounded-lg object-cover shadow-2xl shrink-0" />
    {:else if isLikedCollection}
      <div class="w-36 h-36 rounded-lg bg-gradient-to-br from-rp-red to-rp-redMuted flex items-center justify-center shadow-2xl shrink-0">
        <Heart class="w-14 h-14 text-white fill-white" />
      </div>
    {:else}
      <div class="w-36 h-36 rounded-lg bg-rp-base flex items-center justify-center border border-rp-border shrink-0">
        <Music class="w-12 h-12 text-rp-red" />
      </div>
    {/if}

    <div class="min-w-0 flex-1 space-y-1">
      <div class="text-xs font-semibold uppercase tracking-wider text-white/80">
        {isLikedCollection ? 'Collection' : 'Playlist'}
      </div>
      <h1 class="text-3xl font-extrabold text-white truncate">{title}</h1>
      <p class="text-sm text-rp-muted">{subtitle} · {tracks.length} tracks</p>
    </div>

    <button
      type="button"
      onclick={onRefresh}
      disabled={loading}
      class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-full bg-rp-black/60 hover:bg-rp-black border border-rp-border text-xs font-semibold text-white"
    >
      <RefreshCw class="w-3.5 h-3.5 {loading ? 'animate-spin' : ''}" />
      Refresh
    </button>
  </div>

  {#if error}
    <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-4 text-xs text-red-200">{error}</div>
  {/if}

  {#if loading && tracks.length === 0}
    <div class="space-y-2">
      {#each Array(8) as _}
        <div class="h-12 rounded-md bg-rp-surface animate-pulse"></div>
      {/each}
    </div>
  {:else if tracks.length === 0}
    <div class="rounded-lg bg-rp-surface border border-rp-border p-8 text-center text-sm text-rp-muted">
      No tracks loaded yet. Make sure you are signed in to Spotify.
    </div>
  {:else}
    <div class="rounded-xl bg-rp-surface/60 border border-rp-border overflow-hidden">
      <div class="grid grid-cols-[40px_1fr_1fr_84px_60px] gap-3 px-4 py-2.5 border-b border-rp-border text-xs font-semibold text-rp-muted uppercase tracking-wider">
        <span>#</span>
        <span>Title</span>
        <span class="hidden sm:block">Album</span>
        <span class="text-center">Actions</span>
        <span class="flex justify-end"><Clock class="w-4 h-4" /></span>
      </div>

      <div class="divide-y divide-rp-border/40">
        {#each tracks as track, idx}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            oncontextmenu={(e) => { if (onContextMenu) { e.preventDefault(); onContextMenu(track, e); } }}
            class="group grid grid-cols-[40px_1fr_1fr_84px_60px] gap-3 items-center px-4 py-2.5 hover:bg-rp-surfaceHover
              {activeTrackId === track.id ? 'bg-rp-red/15' : ''}"
          >
            <button
              type="button"
              onclick={() => onPlayTrack(track)}
              class="text-xs text-rp-muted group-hover:text-white flex items-center"
            >
              <span class="group-hover:hidden">{idx + 1}</span>
              <Play class="w-3.5 h-3.5 hidden group-hover:block text-rp-red fill-rp-red" />
            </button>

            <button type="button" onclick={() => onPlayTrack(track)} class="flex items-center gap-3 min-w-0 text-left">
              {#if track.cover_url}
                <img src={track.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0 bg-rp-base" loading="lazy" />
              {:else}
                <div class="w-10 h-10 rounded bg-rp-base flex items-center justify-center shrink-0">
                  <Music class="w-4 h-4 text-rp-muted" />
                </div>
              {/if}
              <div class="min-w-0">
                <div class="text-sm font-semibold truncate {activeTrackId === track.id ? 'text-rp-red' : 'text-white'}">
                  {track.name}
                </div>
                <div class="text-xs text-rp-muted truncate">{track.artists.join(', ')}</div>
              </div>
            </button>

            <div class="hidden sm:block text-xs text-rp-muted truncate">{track.album_name}</div>

            <div class="flex items-center justify-center gap-1">
              <button
                type="button"
                onclick={() => onToggleLike(track)}
                title={track.is_liked ? 'Remove from Liked Songs' : 'Save to Liked Songs'}
                class="p-1.5 rounded-full hover:bg-rp-base"
              >
                <Heart class="w-4 h-4 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted hover:text-white'}" />
              </button>

              <button
                type="button"
                onclick={() => onDownloadTrack(track)}
                disabled={downloadingIds.has(track.id)}
                title={downloadedIds.has(track.id) ? 'Downloaded for Offline Playback' : 'Download for Offline'}
                class="p-1.5 rounded-full hover:bg-rp-base"
              >
                {#if downloadingIds.has(track.id)}
                  <Loader2 class="w-4 h-4 animate-spin text-rp-red" />
                {:else if downloadedIds.has(track.id)}
                  <Check class="w-4 h-4 text-emerald-400" />
                {:else}
                  <Download class="w-4 h-4 text-rp-muted hover:text-white" />
                {/if}
              </button>
            </div>

            <div class="text-xs text-rp-muted text-right font-mono">{formatDuration(track.duration_ms)}</div>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>
