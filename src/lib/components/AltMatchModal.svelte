<script lang="ts">
  import { X, RefreshCw, Play } from 'lucide-svelte';
  import { audioSearchAlternatives, formatDuration } from '../api';
  import type { AudioCandidate, SpotifyTrack } from '../types';

  interface Props {
    open: boolean;
    track: SpotifyTrack | null;
    onClose: () => void;
    onSelect: (candidate: AudioCandidate) => void;
  }

  let { open, track, onClose, onSelect }: Props = $props();

  let candidates: AudioCandidate[] = $state([]);
  let loading = $state(false);
  let errorMsg = $state('');

  async function loadCandidates() {
    if (!track) return;
    loading = true;
    errorMsg = '';
    try {
      candidates = await audioSearchAlternatives(track);
    } catch (err) {
      errorMsg = String(err);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    if (open && track) {
      loadCandidates();
    }
  });
</script>

{#if open && track}
  <div class="fixed inset-0 z-50 bg-black/80 flex items-center justify-center p-4">
    <div class="w-full max-w-xl rounded-2xl bg-rp-surface border border-rp-border p-5 space-y-4 shadow-2xl max-h-[80vh] flex flex-col">
      <div class="flex items-center justify-between">
        <div class="min-w-0">
          <h2 class="text-base font-bold text-white truncate">Switch Audio Source (Alternative Match)</h2>
          <p class="text-xs text-rp-muted truncate">{track.name} — {track.artists.join(', ')}</p>
        </div>
        <button type="button" onclick={onClose} class="p-1.5 rounded-lg text-rp-muted hover:text-white">
          <X class="w-5 h-5" />
        </button>
      </div>

      {#if errorMsg}
        <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-3 text-xs text-red-200">{errorMsg}</div>
      {/if}

      <div class="flex-1 overflow-y-auto space-y-2 pr-1">
        {#if loading}
          <div class="py-10 text-center text-xs text-rp-muted flex items-center justify-center gap-2">
            <RefreshCw class="w-4 h-4 animate-spin text-rp-red" />
            Searching alternative audio sources...
          </div>
        {:else if candidates.length === 0}
          <div class="py-8 text-center text-xs text-rp-muted">No alternative sources found.</div>
        {:else}
          {#each candidates as cand}
            <button
              type="button"
              onclick={() => {
                onSelect(cand);
                onClose();
              }}
              class="w-full flex items-center gap-3 p-2.5 rounded-lg bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-left"
            >
              {#if cand.thumbnail_url}
                <img src={cand.thumbnail_url} alt="" class="w-12 h-9 rounded object-cover shrink-0" />
              {/if}
              <div class="min-w-0 flex-1">
                <div class="text-xs font-semibold text-white truncate">{cand.title}</div>
                <div class="text-[11px] text-rp-muted truncate">
                  {cand.uploader} · {formatDuration(cand.duration_secs * 1000)} · {cand.provider}
                </div>
              </div>
              <Play class="w-4 h-4 text-rp-red fill-rp-red shrink-0" />
            </button>
          {/each}
        {/if}
      </div>
    </div>
  </div>
{/if}
