<script lang="ts">
  import { Play, ListPlus, Heart, Download, Replace, Copy } from 'lucide-svelte';
  import type { SpotifyTrack } from '../types';

  interface Props {
    track: SpotifyTrack | null;
    x: number;
    y: number;
    onClose: () => void;
    onPlay: (track: SpotifyTrack) => void;
    onAddToQueue: (track: SpotifyTrack) => void;
    onToggleLike: (track: SpotifyTrack) => void;
    onDownload: (track: SpotifyTrack) => void;
    onAltMatch: (track: SpotifyTrack) => void;
    onCopyInfo: (track: SpotifyTrack) => void;
  }

  let {
    track,
    x,
    y,
    onClose,
    onPlay,
    onAddToQueue,
    onToggleLike,
    onDownload,
    onAltMatch,
    onCopyInfo,
  }: Props = $props();

  let left = $derived(typeof window !== 'undefined' ? Math.min(x, window.innerWidth - 230) : x);
  let top = $derived(typeof window !== 'undefined' ? Math.min(y, window.innerHeight - 250) : y);
</script>

{#if track}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="fixed inset-0 z-50" onclick={onClose} oncontextmenu={(e) => { e.preventDefault(); onClose(); }}>
    <div
      class="fixed w-56 rounded-xl bg-rp-surface border border-rp-border shadow-2xl py-1.5 text-xs text-white"
      style="left: {left}px; top: {top}px;"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="px-3 py-1.5 border-b border-rp-border mb-1">
        <div class="font-semibold truncate">{track.name}</div>
        <div class="text-[11px] text-rp-muted truncate">{track.artists.join(', ')}</div>
      </div>

      <button type="button" onclick={() => { onPlay(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <Play class="w-3.5 h-3.5 text-rp-red fill-rp-red" />
        <span>Play Now</span>
      </button>

      <button type="button" onclick={() => { onAddToQueue(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <ListPlus class="w-3.5 h-3.5 text-rp-muted" />
        <span>Add to Queue</span>
      </button>

      <button type="button" onclick={() => { onToggleLike(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <Heart class="w-3.5 h-3.5 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted'}" />
        <span>{track.is_liked ? 'Remove from Liked Songs' : 'Save to Liked Songs'}</span>
      </button>

      <button type="button" onclick={() => { onDownload(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <Download class="w-3.5 h-3.5 text-rp-muted" />
        <span>Download for Offline</span>
      </button>

      <button type="button" onclick={() => { onAltMatch(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <Replace class="w-3.5 h-3.5 text-rp-muted" />
        <span>Switch Audio Source</span>
      </button>

      <div class="border-t border-rp-border my-1"></div>

      <button type="button" onclick={() => { onCopyInfo(track); onClose(); }} class="w-full flex items-center gap-2.5 px-3 py-2 hover:bg-rp-surfaceHover text-left">
        <Copy class="w-3.5 h-3.5 text-rp-muted" />
        <span>Copy Artist & Title</span>
      </button>
    </div>
  </div>
{/if}
