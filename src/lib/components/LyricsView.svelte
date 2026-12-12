<script lang="ts">
  import { Mic2 } from 'lucide-svelte';
  import type { LyricsData, SpotifyTrack } from '../types';

  interface Props {
    track: SpotifyTrack | null;
    lyrics: LyricsData | null;
    loading: boolean;
    positionMs: number;
    onSeek: (ms: number) => void;
  }

  let { track, lyrics, loading, positionMs, onSeek }: Props = $props();

  let activeIndex = $derived.by(() => {
    if (!lyrics?.synced || lyrics.lines.length === 0) return -1;
    let idx = -1;
    for (let i = 0; i < lyrics.lines.length; i++) {
      if (lyrics.lines[i].time_ms <= positionMs) idx = i;
      else break;
    }
    return idx;
  });
</script>

<div class="max-w-3xl mx-auto space-y-6 pb-12">
  {#if !track}
    <div class="rounded-xl bg-rp-surface border border-rp-border p-10 text-center space-y-2">
      <Mic2 class="w-10 h-10 text-rp-red mx-auto" />
      <div class="text-base font-semibold text-white">Play a song to view Synced Lyrics</div>
    </div>
  {:else}
    <div class="flex items-center gap-4 pb-2 border-b border-rp-border">
      {#if track.cover_url}
        <img src={track.cover_url} alt="" class="w-14 h-14 rounded-lg object-cover" />
      {/if}
      <div class="min-w-0">
        <h1 class="text-xl font-bold text-white truncate">{track.name}</h1>
        <p class="text-sm text-rp-muted truncate">{track.artists.join(', ')}</p>
      </div>
      {#if lyrics}
        <span class="ml-auto text-[11px] px-2.5 py-1 rounded-full bg-rp-surface border border-rp-border text-rp-muted">
          {lyrics.synced ? 'Synced · ' : 'Plain · '}{lyrics.source}
        </span>
      {/if}
    </div>

    {#if loading}
      <div class="space-y-4 py-6">
        {#each Array(8) as _}
          <div class="h-6 bg-rp-surface rounded animate-pulse w-2/3"></div>
        {/each}
      </div>
    {:else if lyrics?.synced && lyrics.lines.length > 0}
      <div class="space-y-3 py-2">
        {#each lyrics.lines as line, idx}
          <button
            type="button"
            onclick={() => onSeek(line.time_ms)}
            class="block w-full text-left text-2xl font-bold leading-snug transition-colors
              {idx === activeIndex
                ? 'text-rp-red'
                : idx < activeIndex
                  ? 'text-white/45 hover:text-white'
                  : 'text-white/80 hover:text-white'}"
          >
            {line.text || '♪'}
          </button>
        {/each}
      </div>
    {:else if lyrics?.plain_lyrics}
      <pre class="whitespace-pre-wrap font-sans text-lg leading-relaxed text-white/90">{lyrics.plain_lyrics}</pre>
    {:else}
      <div class="rounded-xl bg-rp-surface border border-rp-border p-8 text-center text-sm text-rp-muted">
        No lyrics found on LRCLIB for this track.
      </div>
    {/if}
  {/if}
</div>
