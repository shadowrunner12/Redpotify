<script lang="ts">
  import { X, Trash2, Play, Music, Zap } from 'lucide-svelte';
  import { formatDuration } from '../api';
  import type { QueueSnapshot } from '../types';

  interface Props {
    open: boolean;
    queue: QueueSnapshot;
    cachedIds: Set<string>;
    downloadedIds: Set<string>;
    isPlaying: boolean;
    onClose: () => void;
    onJump: (index: number) => void;
    onRemove: (index: number) => void;
  }

  let { open, queue, cachedIds, downloadedIds, isPlaying, onClose, onJump, onRemove }: Props = $props();

  let nowPlaying = $derived(
    queue.current_index !== null ? queue.tracks[queue.current_index] ?? null : null,
  );
  let nextUp = $derived(
    queue.tracks
      .map((track, idx) => ({ track, idx }))
      .filter((item) => item.idx !== queue.current_index),
  );
</script>

{#if open}
  <aside class="w-[300px] lg:w-[320px] shrink-0 bg-rp-base m-2 ml-0 rounded-lg flex flex-col min-h-0 overflow-hidden">
    <div class="flex items-center justify-between px-4 py-3.5">
      <span class="text-[15px] font-bold text-white">Queue</span>
      <button
        type="button"
        onclick={onClose}
        class="p-1.5 rounded-full hover:bg-white/10 text-rp-muted hover:text-white transition-colors"
        title="Close Queue"
      >
        <X class="w-4 h-4" />
      </button>
    </div>

    <div class="flex-1 overflow-y-auto px-3 pb-4 space-y-5">
      {#if !nowPlaying && nextUp.length === 0}
        <div class="text-xs text-rp-muted text-center py-12">Your queue is empty. Play a song or playlist!</div>
      {:else}
        {#if nowPlaying}
          <section class="space-y-2">
            <div class="px-1 text-[13px] font-bold text-white">Now playing</div>
            <div class="flex items-center gap-3 p-2 rounded-md bg-white/[0.06]">
              <div class="w-11 h-11 rounded bg-[#242424] flex items-center justify-center shrink-0 overflow-hidden">
                {#if nowPlaying.cover_url}
                  <img src={nowPlaying.cover_url} alt="" class="w-full h-full object-cover" />
                {:else}
                  <Music class="w-4 h-4 text-rp-muted" />
                {/if}
              </div>
              <div class="min-w-0 flex-1">
                <div class="text-[13px] font-semibold text-rp-red truncate">{nowPlaying.name}</div>
                <div class="text-[11px] text-rp-muted truncate">{nowPlaying.artists.join(', ')}</div>
              </div>
              <div class="eq-bars {isPlaying ? '' : 'paused'} shrink-0" aria-hidden="true">
                <span></span><span></span><span></span>
              </div>
            </div>
          </section>
        {/if}

        {#if nextUp.length > 0}
          <section class="space-y-1.5">
            <div class="px-1 flex items-center justify-between">
              <span class="text-[13px] font-bold text-white">Next up</span>
              <span class="text-[11px] text-rp-muted">{nextUp.length} songs</span>
            </div>

            {#each nextUp as item (item.idx + ':' + item.track.id)}
              <div class="group flex items-center gap-2.5 p-2 rounded-md hover:bg-white/[0.07] transition-colors">
                <button
                  type="button"
                  onclick={() => onJump(item.idx)}
                  class="flex items-center gap-2.5 flex-1 min-w-0 text-left"
                >
                  <div class="relative w-10 h-10 rounded bg-[#242424] flex items-center justify-center shrink-0 overflow-hidden">
                    {#if item.track.cover_url}
                      <img src={item.track.cover_url} alt="" class="w-full h-full object-cover" loading="lazy" />
                    {:else}
                      <Music class="w-4 h-4 text-rp-muted" />
                    {/if}
                    <div class="absolute inset-0 bg-black/55 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity">
                      <Play class="w-4 h-4 text-white fill-white ml-0.5" />
                    </div>
                  </div>
                  <div class="min-w-0 flex-1">
                    <div class="text-[13px] font-medium text-white truncate flex items-center gap-1.5">
                      <span class="truncate">{item.track.name}</span>
                      {#if downloadedIds.has(item.track.id) || cachedIds.has(item.track.id)}
                        <span
                          class="inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-400 text-[9px] font-bold shrink-0"
                          title="Pre-downloaded for instant 0ms playback"
                        >
                          <Zap class="w-2.5 h-2.5" />
                          0ms
                        </span>
                      {/if}
                    </div>
                    <div class="text-[11px] text-rp-muted truncate">{item.track.artists.join(', ')}</div>
                  </div>
                </button>
                <span class="text-[11px] text-rp-muted tabular-nums group-hover:hidden shrink-0">
                  {formatDuration(item.track.duration_ms)}
                </span>
                <button
                  type="button"
                  onclick={() => onRemove(item.idx)}
                  class="p-1 text-rp-muted hover:text-rp-red hidden group-hover:block shrink-0"
                  title="Remove from queue"
                >
                  <Trash2 class="w-3.5 h-3.5" />
                </button>
              </div>
            {/each}
          </section>
        {/if}
      {/if}
    </div>
  </aside>
{/if}
