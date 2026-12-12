<script lang="ts">
  import { X, Trash2, Play } from 'lucide-svelte';
  import type { QueueSnapshot } from '../types';

  interface Props {
    open: boolean;
    queue: QueueSnapshot;
    onClose: () => void;
    onJump: (index: number) => void;
    onRemove: (index: number) => void;
  }

  let { open, queue, onClose, onJump, onRemove }: Props = $props();
</script>

{#if open}
  <aside class="w-80 shrink-0 bg-rp-base m-2 ml-0 rounded-lg border border-rp-border flex flex-col min-h-0">
    <div class="flex items-center justify-between px-4 py-3 border-b border-rp-border">
      <span class="text-sm font-bold text-white">Play Queue ({queue.tracks.length})</span>
      <button type="button" onclick={onClose} class="p-1 rounded hover:bg-rp-surfaceHover text-rp-muted hover:text-white">
        <X class="w-4 h-4" />
      </button>
    </div>

    <div class="flex-1 overflow-y-auto p-2 space-y-1">
      {#if queue.tracks.length === 0}
        <div class="text-xs text-rp-muted text-center py-8">Queue is empty</div>
      {:else}
        {#each queue.tracks as track, idx}
          <div
            class="group flex items-center gap-2.5 p-2 rounded-md hover:bg-rp-surfaceHover
              {queue.current_index === idx ? 'bg-rp-red/20 border border-rp-red/40' : ''}"
          >
            <button type="button" onclick={() => onJump(idx)} class="flex items-center gap-2.5 flex-1 min-w-0 text-left">
              <Play class="w-3.5 h-3.5 shrink-0 {queue.current_index === idx ? 'text-rp-red fill-rp-red' : 'text-rp-muted'}" />
              <div class="min-w-0">
                <div class="text-xs font-semibold truncate {queue.current_index === idx ? 'text-rp-red' : 'text-white'}">
                  {track.name}
                </div>
                <div class="text-[11px] text-rp-muted truncate">{track.artists.join(', ')}</div>
              </div>
            </button>
            <button
              type="button"
              onclick={() => onRemove(idx)}
              class="p-1 text-rp-muted hover:text-rp-red opacity-0 group-hover:opacity-100"
              title="Remove from queue"
            >
              <Trash2 class="w-3.5 h-3.5" />
            </button>
          </div>
        {/each}
      {/if}
    </div>
  </aside>
{/if}
