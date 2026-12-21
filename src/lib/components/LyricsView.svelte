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
  let lineEls: Record<number, HTMLButtonElement | undefined> = $state({});

  let activeIndex = $derived.by(() => {
    if (!lyrics?.synced || lyrics.lines.length === 0) return -1;
    let idx = -1;
    for (let i = 0; i < lyrics.lines.length; i++) {
      if (lyrics.lines[i].time_ms <= positionMs) idx = i;
      else break;
    }
    return idx;
  });

  $effect(() => {
    const idx = activeIndex;
    if (idx >= 0 && lineEls[idx]) {
      lineEls[idx]?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
  });
</script>

<div class="-mx-6 -mt-6 min-h-full bg-gradient-to-b from-[#6b0d14]/75 via-[#2e0b0f]/55 to-rp-base px-8 py-8 pb-24">
  <div class="max-w-3xl mx-auto space-y-8">
    {#if !track}
      <div class="py-24 text-center space-y-3">
        <Mic2 class="w-12 h-12 text-white/60 mx-auto" />
        <div class="text-xl font-bold text-white">Play a song to view Synced Lyrics</div>
        <p class="text-sm text-white/60">Click any line during playback to jump straight to that moment.</p>
      </div>
    {:else}
      <div class="flex items-center gap-4">
        {#if track.cover_url}
          <img src={track.cover_url} alt="" class="w-16 h-16 rounded-md object-cover shadow-2xl" />
        {/if}
        <div class="min-w-0">
          <h1 class="text-2xl font-black text-white truncate">{track.name}</h1>
          <p class="text-sm text-white/75 truncate">{track.artists.join(', ')}</p>
        </div>
        {#if lyrics}
          <span class="ml-auto text-[11px] font-semibold px-3 py-1 rounded-full bg-black/30 text-white/80">
            {lyrics.synced ? 'Synced' : 'Plain'} • {lyrics.source}
          </span>
        {/if}
      </div>

      {#if loading}
        <div class="space-y-5 py-6">
          {#each Array(8) as _}
            <div class="h-8 bg-white/10 rounded animate-pulse w-3/4"></div>
          {/each}
        </div>
      {:else if lyrics?.synced && lyrics.lines.length > 0}
        <div class="space-y-4 py-4">
          {#each lyrics.lines as line, idx}
            <button
              bind:this={lineEls[idx]}
              type="button"
              onclick={() => onSeek(line.time_ms)}
              class="block w-full text-left text-2xl sm:text-4xl font-extrabold leading-snug tracking-tight transition-all duration-200
                {idx === activeIndex
                  ? 'text-white scale-[1.01] origin-left'
                  : idx < activeIndex
                    ? 'text-white/40 hover:text-white/80'
                    : 'text-black/55 hover:text-white/90'}"
            >
              {line.text || '♪'}
            </button>
          {/each}
        </div>
      {:else if lyrics?.plain_lyrics}
        <pre class="whitespace-pre-wrap font-sans text-2xl font-bold leading-relaxed text-white/90">{lyrics.plain_lyrics}</pre>
      {:else}
        <div class="py-16 text-center text-base font-medium text-white/70">
          Looks like we don't have the lyrics for this one yet.
        </div>
      {/if}
    {/if}
  </div>
</div>
