<script lang="ts">
  import {
    Heart,
    Play,
    Pause,
    Shuffle,
    Clock,
    Music,
    RefreshCw,
    Download,
    Check,
    Loader2,
    Search,
    Zap,
  } from 'lucide-svelte';
  import { formatDuration } from '../api';
  import type { SpotifyTrack } from '../types';

  interface Props {
    title: string;
    subtitle: string;
    coverUrl: string | null;
    isLikedCollection?: boolean;
    tracks: SpotifyTrack[];
    downloadedIds: Set<string>;
    cachedIds: Set<string>;
    downloadingIds: Set<string>;
    loading: boolean;
    error: string;
    activeTrackId: string | null;
    isPlaying: boolean;
    onPlayTrack: (track: SpotifyTrack) => void;
    onTogglePlay: () => void;
    onPlayShuffle: (tracks: SpotifyTrack[]) => void;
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
    cachedIds,
    downloadingIds,
    loading,
    error,
    activeTrackId,
    isPlaying,
    onPlayTrack,
    onTogglePlay,
    onPlayShuffle,
    onToggleLike,
    onDownloadTrack,
    onContextMenu,
    onRefresh,
  }: Props = $props();

  let filterText = $state('');

  let filteredTracks = $derived.by(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return tracks;
    return tracks.filter(
      (t) =>
        t.name.toLowerCase().includes(q) ||
        t.artists.some((a) => a.toLowerCase().includes(q)) ||
        t.album_name.toLowerCase().includes(q),
    );
  });

  let isCollectionPlaying = $derived(
    isPlaying && activeTrackId !== null && tracks.some((t) => t.id === activeTrackId),
  );

  let totalMinutes = $derived(
    Math.round(tracks.reduce((acc, t) => acc + (t.duration_ms || 0), 0) / 60000),
  );
</script>

<div class="-mx-6 -mt-6 min-h-full pb-12">
  <!-- Full-bleed Spotify Playlist / Liked Songs Hero Header -->
  <div
    class="px-6 pt-12 pb-6 flex flex-col sm:flex-row sm:items-end gap-6
      {isLikedCollection
        ? 'bg-gradient-to-b from-[#a80710]/85 via-[#4e080d]/60 to-rp-base'
        : 'bg-gradient-to-b from-[#454552]/75 via-[#222229]/55 to-rp-base'}"
  >
    {#if coverUrl}
      <img
        src={coverUrl}
        alt={title}
        class="w-40 h-40 lg:w-52 lg:h-52 rounded-md object-cover shadow-[0_12px_40px_rgba(0,0,0,0.65)] shrink-0"
      />
    {:else if isLikedCollection}
      <div
        class="w-40 h-40 lg:w-52 lg:h-52 rounded-md bg-gradient-to-br from-[#ff1f2d] via-[#b80710] to-[#3a0307] flex items-center justify-center shadow-[0_12px_40px_rgba(0,0,0,0.65)] shrink-0"
      >
        <Heart class="w-20 h-20 text-white fill-white" />
      </div>
    {:else}
      <div
        class="w-40 h-40 lg:w-52 lg:h-52 rounded-md bg-[#242424] flex items-center justify-center shadow-[0_12px_40px_rgba(0,0,0,0.65)] shrink-0"
      >
        <Music class="w-16 h-16 text-rp-muted" />
      </div>
    {/if}

    <div class="min-w-0 flex-1 space-y-2 pb-1">
      <div class="text-xs font-bold text-white/90">
        {isLikedCollection ? 'Playlist' : 'Playlist'}
      </div>
      <h1 class="text-3xl sm:text-5xl lg:text-6xl font-black tracking-tight text-white truncate leading-tight">
        {title}
      </h1>
      <div class="text-sm text-white/80 flex flex-wrap items-center gap-1.5 pt-1">
        <span class="font-bold text-white">{subtitle}</span>
        <span>•</span>
        <span>{tracks.length} songs</span>
        {#if totalMinutes > 0}
          <span>•</span>
          <span class="text-white/65">about {totalMinutes} min</span>
        {/if}
      </div>
    </div>
  </div>

  <!-- Spotify Action Bar -->
  <div class="px-6 py-4 flex flex-wrap items-center justify-between gap-4">
    <div class="flex items-center gap-4">
      <button
        type="button"
        disabled={tracks.length === 0}
        onclick={() => {
          if (isCollectionPlaying) {
            onTogglePlay();
          } else if (tracks.length > 0) {
            onPlayTrack(tracks[0]);
          }
        }}
        class="w-14 h-14 rounded-full bg-rp-red hover:bg-rp-redHover hover:scale-105 active:scale-95 disabled:opacity-40 text-white flex items-center justify-center shadow-[0_8px_20px_rgba(0,0,0,0.5)] transition-all"
        title={isCollectionPlaying ? 'Pause' : 'Play'}
      >
        {#if isCollectionPlaying}
          <Pause class="w-6 h-6 fill-white" />
        {:else}
          <Play class="w-6 h-6 fill-white ml-0.5" />
        {/if}
      </button>

      <button
        type="button"
        disabled={tracks.length === 0}
        onclick={() => onPlayShuffle(tracks)}
        class="p-2.5 rounded-full text-rp-muted hover:text-white hover:scale-105 disabled:opacity-40 transition-all"
        title="Shuffle Play"
      >
        <Shuffle class="w-6 h-6" />
      </button>

      <button
        type="button"
        onclick={onRefresh}
        disabled={loading}
        class="p-2.5 rounded-full text-rp-muted hover:text-white disabled:opacity-50 transition-colors"
        title="Refresh Tracks"
      >
        <RefreshCw class="w-5 h-5 {loading ? 'animate-spin' : ''}" />
      </button>
    </div>

    <!-- Inline Filter Tracks Box -->
    {#if tracks.length > 5}
      <div class="relative w-full sm:w-64">
        <Search class="w-3.5 h-3.5 text-rp-muted absolute left-3 top-1/2 -translate-y-1/2" />
        <input
          type="text"
          bind:value={filterText}
          placeholder="Search in playlist..."
          class="w-full bg-white/[0.08] focus:bg-white/[0.14] rounded-md pl-8 pr-3 py-1.5 text-xs text-white placeholder:text-rp-muted outline-none transition-colors"
        />
      </div>
    {/if}
  </div>

  <!-- Tracks Area -->
  <div class="px-6">
    {#if error}
      <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-4 text-xs text-red-200 mb-4">{error}</div>
    {/if}

    {#if loading && tracks.length === 0}
      <div class="space-y-2 mt-2">
        {#each Array(8) as _}
          <div class="h-14 rounded-md bg-white/[0.05] animate-pulse"></div>
        {/each}
      </div>
    {:else if tracks.length === 0}
      <div class="py-16 text-center text-sm text-rp-muted">
        No tracks found yet. Make sure you are signed in to Spotify.
      </div>
    {:else}
      <!-- Borderless Spotify Table Header -->
      <div class="grid grid-cols-[36px_1fr_1fr_84px_56px] gap-4 px-3 py-2 border-b border-white/[0.08] text-xs font-medium text-rp-muted uppercase tracking-wider mb-1">
        <span class="text-center">#</span>
        <span>Title</span>
        <span class="hidden md:block">Album</span>
        <span class="text-center"></span>
        <span class="flex justify-end"><Clock class="w-4 h-4" /></span>
      </div>

      <div class="space-y-0.5">
        {#each filteredTracks as track, idx (track.id + ':' + idx)}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            oncontextmenu={(e) => { if (onContextMenu) { e.preventDefault(); onContextMenu(track, e); } }}
            ondblclick={() => onPlayTrack(track)}
            class="group grid grid-cols-[36px_1fr_1fr_84px_56px] gap-4 items-center px-3 py-2 rounded-md hover:bg-white/[0.08] transition-colors
              {activeTrackId === track.id ? 'bg-white/[0.08]' : ''}"
          >
            <button
              type="button"
              onclick={() => (activeTrackId === track.id ? onTogglePlay() : onPlayTrack(track))}
              class="flex items-center justify-center text-sm tabular-nums text-rp-muted group-hover:text-white"
            >
              {#if activeTrackId === track.id}
                <div class="eq-bars {isPlaying ? '' : 'paused'} group-hover:hidden" aria-hidden="true">
                  <span></span><span></span><span></span>
                </div>
                {#if isPlaying}
                  <Pause class="w-4 h-4 hidden group-hover:block text-white fill-white" />
                {:else}
                  <Play class="w-4 h-4 hidden group-hover:block text-white fill-white ml-0.5" />
                {/if}
              {:else}
                <span class="group-hover:hidden">{idx + 1}</span>
                <Play class="w-4 h-4 hidden group-hover:block text-white fill-white ml-0.5" />
              {/if}
            </button>

            <button
              type="button"
              onclick={() => onPlayTrack(track)}
              class="flex items-center gap-3 min-w-0 text-left"
            >
              {#if track.cover_url}
                <img src={track.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0 bg-[#242424]" loading="lazy" />
              {:else}
                <div class="w-10 h-10 rounded bg-[#242424] flex items-center justify-center shrink-0">
                  <Music class="w-4 h-4 text-rp-muted" />
                </div>
              {/if}
              <div class="min-w-0">
                <div class="text-[14px] font-medium truncate flex items-center gap-1.5 {activeTrackId === track.id ? 'text-rp-red' : 'text-white'}">
                  <span class="truncate">{track.name}</span>
                  {#if cachedIds.has(track.id) && !downloadedIds.has(track.id)}
                    <Zap class="w-3 h-3 text-emerald-400 shrink-0" aria-label="Cached for 0ms instant playback" />
                  {/if}
                </div>
                <div class="text-[12px] text-rp-muted truncate group-hover:text-white/80">
                  {track.artists.join(', ')}
                </div>
              </div>
            </button>

            <div class="hidden md:block text-[13px] text-rp-muted truncate group-hover:text-white/80">
              {track.album_name}
            </div>

            <div class="flex items-center justify-center gap-1">
              <button
                type="button"
                onclick={() => onToggleLike(track)}
                title={track.is_liked ? 'Remove from Liked Songs' : 'Save to Liked Songs'}
                class="p-1.5 rounded-full transition-opacity {track.is_liked ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'}"
              >
                <Heart class="w-4 h-4 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted hover:text-white'}" />
              </button>

              <button
                type="button"
                onclick={() => onDownloadTrack(track)}
                disabled={downloadingIds.has(track.id)}
                title={downloadedIds.has(track.id) ? 'Downloaded for Offline Playback' : 'Download for Offline'}
                class="p-1.5 rounded-full transition-opacity {downloadedIds.has(track.id) || downloadingIds.has(track.id) ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'}"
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

            <div class="text-[13px] text-rp-muted text-right tabular-nums">{formatDuration(track.duration_ms)}</div>
          </div>
        {/each}
      </div>
    {/if}
  </div>
</div>
