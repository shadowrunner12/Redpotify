<script lang="ts">
  import {
    Heart,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Shuffle,
    Repeat,
    Repeat1,
    Volume2,
    Volume1,
    VolumeX,
    Mic2,
    ListMusic,
    Sliders,
    Replace,
    Loader2,
  } from 'lucide-svelte';
  import { formatDuration } from '../api';
  import type { PlaybackState, RepeatMode, SpotifyTrack } from '../types';

  interface Props {
    currentTrack: SpotifyTrack | null;
    playback: PlaybackState;
    shuffle: boolean;
    repeat: RepeatMode;
    lyricsOpen: boolean;
    queueOpen: boolean;
    onTogglePlay: () => void;
    onNext: () => void;
    onPrev: () => void;
    onSeek: (ms: number) => void;
    onVolume: (v: number) => void;
    onToggleShuffle: () => void;
    onCycleRepeat: () => void;
    onToggleLike: (track: SpotifyTrack) => void;
    onToggleLyrics: () => void;
    onToggleQueue: () => void;
    onOpenEq: () => void;
    onOpenAltMatch: () => void;
  }

  let {
    currentTrack,
    playback,
    shuffle,
    repeat,
    lyricsOpen,
    queueOpen,
    onTogglePlay,
    onNext,
    onPrev,
    onSeek,
    onVolume,
    onToggleShuffle,
    onCycleRepeat,
    onToggleLike,
    onToggleLyrics,
    onToggleQueue,
    onOpenEq,
    onOpenAltMatch,
  }: Props = $props();

  let draggingSeek = $state(false);
  let dragMs = $state(0);
  let lastNonZeroVolume = $state(0.8);

  let totalMs = $derived(playback.duration_ms || currentTrack?.duration_ms || 0);
  let displayMs = $derived(draggingSeek ? dragMs : Math.min(playback.position_ms, totalMs || 0));
  let progressPct = $derived(totalMs > 0 ? Math.max(0, Math.min(100, (displayMs / totalMs) * 100)) : 0);
  let volumePct = $derived(Math.max(0, Math.min(100, playback.volume * 100)));

  let badgeLabel = $derived.by(() => {
    const lbl = playback.source_label ?? '';
    if (lbl.startsWith('Offline')) return { text: 'Offline', color: 'text-emerald-400' };
    if (lbl.startsWith('Cached')) return { text: 'Instant · 0ms', color: 'text-emerald-400' };
    if (lbl.startsWith('Live Stream')) return { text: 'Live', color: 'text-rp-red' };
    return null;
  });

  function toggleMute() {
    if (playback.volume > 0.01) {
      lastNonZeroVolume = playback.volume;
      onVolume(0);
    } else {
      onVolume(lastNonZeroVolume > 0.05 ? lastNonZeroVolume : 0.8);
    }
  }
</script>

<footer class="h-[84px] shrink-0 bg-rp-black px-4 flex items-center justify-between gap-4 select-none">
  <!-- Left: Now Playing Info -->
  <div class="flex items-center gap-3.5 w-[28%] min-w-[200px] max-w-[340px]">
    <button
      type="button"
      onclick={onToggleLyrics}
      class="w-14 h-14 rounded-md bg-[#242424] flex items-center justify-center shrink-0 overflow-hidden shadow-lg hover:scale-[1.03] transition-transform"
      title="Open Lyrics"
    >
      {#if currentTrack?.cover_url}
        <img src={currentTrack.cover_url} alt="" class="w-full h-full object-cover" />
      {:else}
        <img src="/logo.svg" alt="" class="w-8 h-8 opacity-85" />
      {/if}
    </button>

    <div class="min-w-0 flex-1">
      <div class="flex items-center gap-2 min-w-0">
        <span class="text-[14px] font-medium text-white truncate">
          {currentTrack ? currentTrack.name : 'Not playing'}
        </span>
        {#if badgeLabel}
          <span class="hidden lg:inline-block text-[10px] font-bold uppercase tracking-wide shrink-0 {badgeLabel.color}">
            {badgeLabel.text}
          </span>
        {/if}
      </div>
      <div class="text-[12px] text-rp-muted truncate">
        {currentTrack ? currentTrack.artists.join(', ') : 'Pick any song to start streaming'}
      </div>
    </div>

    {#if currentTrack}
      <button
        type="button"
        onclick={() => onToggleLike(currentTrack)}
        class="p-1.5 text-rp-muted hover:text-white hover:scale-110 transition-all shrink-0"
        title={currentTrack.is_liked ? 'Remove from Liked Songs' : 'Save to Liked Songs'}
      >
        <Heart class="w-4 h-4 {currentTrack.is_liked ? 'text-rp-red fill-rp-red' : ''}" />
      </button>
    {/if}
  </div>

  <!-- Center: Transport Controls + Custom Spotify Scrub Bar -->
  <div class="flex-1 max-w-[620px] flex flex-col items-center gap-2">
    <div class="flex items-center gap-5">
      <button
        type="button"
        onclick={onToggleShuffle}
        class="relative p-1 transition-colors {shuffle ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
        title="Shuffle"
      >
        <Shuffle class="w-4 h-4" />
        {#if shuffle}
          <span class="absolute -bottom-1 left-1/2 -translate-x-1/2 w-1 h-1 rounded-full bg-rp-red"></span>
        {/if}
      </button>

      <button
        type="button"
        onclick={onPrev}
        class="p-1 text-rp-muted hover:text-white active:scale-95 transition-all"
        title="Previous"
      >
        <SkipBack class="w-5 h-5 fill-current" />
      </button>

      <button
        type="button"
        onclick={onTogglePlay}
        class="w-9 h-9 rounded-full bg-white hover:scale-105 active:scale-95 text-black flex items-center justify-center transition-transform shadow-md"
        title={playback.is_playing ? 'Pause' : 'Play'}
      >
        {#if playback.is_loading}
          <Loader2 class="w-4 h-4 animate-spin text-black" />
        {:else if playback.is_playing}
          <Pause class="w-4 h-4 fill-black" />
        {:else}
          <Play class="w-4 h-4 fill-black ml-0.5" />
        {/if}
      </button>

      <button
        type="button"
        onclick={onNext}
        class="p-1 text-rp-muted hover:text-white active:scale-95 transition-all"
        title="Next"
      >
        <SkipForward class="w-5 h-5 fill-current" />
      </button>

      <button
        type="button"
        onclick={onCycleRepeat}
        class="relative p-1 transition-colors {repeat !== 'off' ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
        title="Repeat: {repeat}"
      >
        {#if repeat === 'one'}
          <Repeat1 class="w-4 h-4" />
        {:else}
          <Repeat class="w-4 h-4" />
        {/if}
        {#if repeat !== 'off'}
          <span class="absolute -bottom-1 left-1/2 -translate-x-1/2 w-1 h-1 rounded-full bg-rp-red"></span>
        {/if}
      </button>
    </div>

    <!-- Sleek Custom Progress Track -->
    <div class="w-full flex items-center gap-2.5 text-[11px] text-rp-muted tabular-nums">
      <span class="w-9 text-right">{formatDuration(displayMs)}</span>
      <div class="group relative flex-1 h-3 flex items-center cursor-pointer">
        <div class="w-full h-1 rounded-full bg-white/20 overflow-hidden">
          <div
            class="h-full rounded-full bg-white group-hover:bg-rp-red transition-colors"
            style="width: {progressPct}%"
          ></div>
        </div>
        <div
          class="w-3 h-3 rounded-full bg-white shadow-md absolute -translate-x-1/2 opacity-0 group-hover:opacity-100 pointer-events-none transition-opacity"
          style="left: {progressPct}%"
        ></div>
        <input
          type="range"
          min="0"
          max={Math.max(totalMs, 1)}
          value={displayMs}
          oninput={(e) => {
            draggingSeek = true;
            dragMs = Number(e.currentTarget.value);
          }}
          onchange={(e) => {
            const target = Number(e.currentTarget.value);
            draggingSeek = false;
            onSeek(target);
          }}
          class="absolute inset-0 w-full h-full opacity-0 cursor-pointer"
        />
      </div>
      <span class="w-9">{formatDuration(totalMs)}</span>
    </div>
  </div>

  <!-- Right: Utilities & Custom Volume Slider -->
  <div class="w-[28%] min-w-[180px] max-w-[300px] hidden md:flex items-center justify-end gap-2">
    {#if currentTrack}
      <button
        type="button"
        onclick={onOpenAltMatch}
        class="p-1.5 text-rp-muted hover:text-white transition-colors"
        title="Switch Audio Source"
      >
        <Replace class="w-4 h-4" />
      </button>
    {/if}
    <button
      type="button"
      onclick={onOpenEq}
      class="p-1.5 text-rp-muted hover:text-white transition-colors"
      title="Equalizer"
    >
      <Sliders class="w-4 h-4" />
    </button>
    <button
      type="button"
      onclick={onToggleLyrics}
      class="relative p-1.5 transition-colors {lyricsOpen ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
      title="Synced Lyrics (L)"
    >
      <Mic2 class="w-4 h-4" />
      {#if lyricsOpen}
        <span class="absolute bottom-0 left-1/2 -translate-x-1/2 w-1 h-1 rounded-full bg-rp-red"></span>
      {/if}
    </button>
    <button
      type="button"
      onclick={onToggleQueue}
      class="relative p-1.5 transition-colors {queueOpen ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
      title="Queue (Q)"
    >
      <ListMusic class="w-4 h-4" />
      {#if queueOpen}
        <span class="absolute bottom-0 left-1/2 -translate-x-1/2 w-1 h-1 rounded-full bg-rp-red"></span>
      {/if}
    </button>

    <div class="flex items-center gap-2 w-28 ml-1">
      <button
        type="button"
        onclick={toggleMute}
        class="text-rp-muted hover:text-white shrink-0 transition-colors"
        title={playback.volume === 0 ? 'Unmute' : 'Mute'}
      >
        {#if playback.volume <= 0.01}
          <VolumeX class="w-4 h-4" />
        {:else if playback.volume < 0.5}
          <Volume1 class="w-4 h-4" />
        {:else}
          <Volume2 class="w-4 h-4" />
        {/if}
      </button>

      <div class="group relative flex-1 h-3 flex items-center cursor-pointer">
        <div class="w-full h-1 rounded-full bg-white/20 overflow-hidden">
          <div
            class="h-full rounded-full bg-white group-hover:bg-rp-red transition-colors"
            style="width: {volumePct}%"
          ></div>
        </div>
        <div
          class="w-3 h-3 rounded-full bg-white shadow-md absolute -translate-x-1/2 opacity-0 group-hover:opacity-100 pointer-events-none transition-opacity"
          style="left: {volumePct}%"
        ></div>
        <input
          type="range"
          min="0"
          max="1"
          step="0.02"
          value={playback.volume}
          oninput={(e) => onVolume(Number(e.currentTarget.value))}
          class="absolute inset-0 w-full h-full opacity-0 cursor-pointer"
        />
      </div>
    </div>
  </div>
</footer>
