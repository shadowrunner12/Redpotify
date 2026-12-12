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

  let totalMs = $derived(playback.duration_ms || currentTrack?.duration_ms || 0);
</script>

<footer class="h-20 shrink-0 bg-rp-black border-t border-rp-border px-4 flex items-center justify-between gap-4">
  <div class="flex items-center gap-3 w-72 min-w-0">
    <div class="w-12 h-12 rounded bg-rp-surface border border-rp-border flex items-center justify-center shrink-0 overflow-hidden">
      {#if currentTrack?.cover_url}
        <img src={currentTrack.cover_url} alt="" class="w-full h-full object-cover" />
      {:else}
        <img src="/logo.svg" alt="" class="w-7 h-7 opacity-90" />
      {/if}
    </div>
    <div class="min-w-0 flex-1">
      <div class="text-sm font-semibold text-white truncate">
        {currentTrack ? currentTrack.name : 'No track playing'}
      </div>
      <div class="text-xs text-rp-muted truncate">
        {currentTrack ? currentTrack.artists.join(', ') : 'Select any song to stream'}
      </div>
    </div>
    {#if currentTrack}
      <button
        type="button"
        onclick={() => onToggleLike(currentTrack)}
        class="p-1.5 text-rp-muted hover:text-white shrink-0"
        title={currentTrack.is_liked ? 'Unlike' : 'Like Track'}
      >
        <Heart class="w-4 h-4 {currentTrack.is_liked ? 'text-rp-red fill-rp-red' : ''}" />
      </button>
    {/if}
  </div>

  <div class="flex-1 max-w-xl flex flex-col items-center gap-1.5">
    <div class="flex items-center gap-5">
      <button
        type="button"
        onclick={onToggleShuffle}
        class="{shuffle ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
        title="Shuffle"
      >
        <Shuffle class="w-4 h-4" />
      </button>
      <button type="button" onclick={onPrev} class="text-rp-muted hover:text-white" title="Previous">
        <SkipBack class="w-5 h-5" />
      </button>
      <button
        type="button"
        onclick={onTogglePlay}
        class="w-9 h-9 rounded-full bg-rp-red hover:bg-rp-redHover text-white flex items-center justify-center"
        title={playback.is_playing ? 'Pause' : 'Play'}
      >
        {#if playback.is_loading}
          <Loader2 class="w-4 h-4 animate-spin" />
        {:else if playback.is_playing}
          <Pause class="w-4 h-4 fill-white" />
        {:else}
          <Play class="w-4 h-4 fill-white ml-0.5" />
        {/if}
      </button>
      <button type="button" onclick={onNext} class="text-rp-muted hover:text-white" title="Next">
        <SkipForward class="w-5 h-5" />
      </button>
      <button
        type="button"
        onclick={onCycleRepeat}
        class="{repeat !== 'off' ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
        title="Repeat: {repeat}"
      >
        {#if repeat === 'one'}
          <Repeat1 class="w-4 h-4" />
        {:else}
          <Repeat class="w-4 h-4" />
        {/if}
      </button>
    </div>

    <div class="w-full flex items-center gap-2 text-[11px] text-rp-muted font-mono">
      <span>{formatDuration(playback.position_ms)}</span>
      <input
        type="range"
        min="0"
        max={Math.max(totalMs, 1)}
        value={Math.min(playback.position_ms, totalMs)}
        onchange={(e) => onSeek(Number(e.currentTarget.value))}
        class="flex-1 h-1 accent-rp-red cursor-pointer"
      />
      <span>{formatDuration(totalMs)}</span>
    </div>
  </div>

  <div class="w-64 hidden md:flex items-center justify-end gap-2.5">
    {#if currentTrack}
      <button
        type="button"
        onclick={onOpenAltMatch}
        class="p-1 text-rp-muted hover:text-white"
        title="Switch Audio Source (Alternative Match)"
      >
        <Replace class="w-4 h-4" />
      </button>
    {/if}
    <button
      type="button"
      onclick={onOpenEq}
      class="p-1 text-rp-muted hover:text-white"
      title="Equalizer"
    >
      <Sliders class="w-4 h-4" />
    </button>
    <button
      type="button"
      onclick={onToggleLyrics}
      class="p-1 {lyricsOpen ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
      title="Synced Lyrics"
    >
      <Mic2 class="w-4 h-4" />
    </button>
    <button
      type="button"
      onclick={onToggleQueue}
      class="p-1 {queueOpen ? 'text-rp-red' : 'text-rp-muted hover:text-white'}"
      title="Queue"
    >
      <ListMusic class="w-4 h-4" />
    </button>
    <div class="flex items-center gap-1.5 w-24">
      <Volume2 class="w-4 h-4 text-rp-muted shrink-0" />
      <input
        type="range"
        min="0"
        max="1"
        step="0.02"
        value={playback.volume}
        oninput={(e) => onVolume(Number(e.currentTarget.value))}
        class="w-full h-1 accent-rp-red cursor-pointer"
      />
    </div>
  </div>
</footer>
