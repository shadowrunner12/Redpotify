<script lang="ts">
  import {
    Heart,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Shuffle,
    Repeat,
    Volume2,
    Mic2,
    ListMusic,
  } from 'lucide-svelte';
  import { formatDuration } from '../api';
  import type { SpotifyTrack } from '../types';

  interface Props {
    currentTrack: SpotifyTrack | null;
    onToggleLike: (track: SpotifyTrack) => void;
  }

  let { currentTrack, onToggleLike }: Props = $props();

  let playing = $state(false);
  let volume = $state(80);
  let progress = $state(0);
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
    <div class="min-w-0">
      <div class="text-sm font-semibold text-white truncate">
        {currentTrack ? currentTrack.name : 'No track selected'}
      </div>
      <div class="text-xs text-rp-muted truncate">
        {currentTrack ? currentTrack.artists.join(', ') : 'Audio Engine arrives in Phase 3'}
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
      <button type="button" class="text-rp-muted hover:text-white" title="Shuffle">
        <Shuffle class="w-4 h-4" />
      </button>
      <button type="button" class="text-rp-muted hover:text-white" title="Previous">
        <SkipBack class="w-5 h-5" />
      </button>
      <button
        type="button"
        onclick={() => (playing = !playing)}
        class="w-9 h-9 rounded-full bg-rp-red hover:bg-rp-redHover text-white flex items-center justify-center"
        title={playing ? 'Pause' : 'Play'}
      >
        {#if playing}
          <Pause class="w-4 h-4 fill-white" />
        {:else}
          <Play class="w-4 h-4 fill-white ml-0.5" />
        {/if}
      </button>
      <button type="button" class="text-rp-muted hover:text-white" title="Next">
        <SkipForward class="w-5 h-5" />
      </button>
      <button type="button" class="text-rp-muted hover:text-white" title="Repeat">
        <Repeat class="w-4 h-4" />
      </button>
    </div>

    <div class="w-full flex items-center gap-2 text-[11px] text-rp-muted font-mono">
      <span>0:00</span>
      <input type="range" min="0" max="100" bind:value={progress} class="flex-1 h-1 accent-rp-red cursor-pointer" />
      <span>{currentTrack ? formatDuration(currentTrack.duration_ms) : '0:00'}</span>
    </div>
  </div>

  <div class="w-56 hidden md:flex items-center justify-end gap-3">
    <button type="button" class="text-rp-muted hover:text-white" title="Synced Lyrics (Phase 3)">
      <Mic2 class="w-4 h-4" />
    </button>
    <button type="button" class="text-rp-muted hover:text-white" title="Queue (Phase 3)">
      <ListMusic class="w-4 h-4" />
    </button>
    <div class="flex items-center gap-2 w-28">
      <Volume2 class="w-4 h-4 text-rp-muted shrink-0" />
      <input type="range" min="0" max="100" bind:value={volume} class="w-full h-1 accent-rp-red cursor-pointer" />
    </div>
  </div>
</footer>
