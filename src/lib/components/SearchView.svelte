<script lang="ts">
  import { Heart, Play, Pause, Music, Search, Loader2 } from 'lucide-svelte';
  import { formatDuration, spotifySearch } from '../api';
  import type { SearchResults, SpotifyAuthStatus, SpotifyPlaylist, SpotifyTrack } from '../types';

  interface Props {
    auth: SpotifyAuthStatus;
    query: string;
    activeTrackId: string | null;
    isPlaying: boolean;
    onQueryChange: (q: string) => void;
    onPlayTrack: (track: SpotifyTrack, context?: SpotifyTrack[]) => void;
    onTogglePlay: () => void;
    onToggleLike: (track: SpotifyTrack) => void;
    onOpenPlaylist: (playlist: SpotifyPlaylist) => void;
    onOpenLogin: () => void;
  }

  let {
    auth,
    query,
    activeTrackId,
    isPlaying,
    onQueryChange,
    onPlayTrack,
    onTogglePlay,
    onToggleLike,
    onOpenPlaylist,
    onOpenLogin,
  }: Props = $props();

  let searching = $state(false);
  let errorMsg = $state('');
  let results: SearchResults | null = $state(null);
  let lastSearched = $state('');
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;

  const BROWSE_CATEGORIES = [
    { label: 'Pop', query: 'top pop hits', gradient: 'from-[#e1118c] to-[#7c0a4d]' },
    { label: 'Hip-Hop', query: 'hip hop hits', gradient: 'from-[#dc148c] to-[#4b0e36]' },
    { label: 'Persian Pop', query: 'persian pop hits', gradient: 'from-[#e50914] to-[#590308]' },
    { label: 'Rock', query: 'classic rock hits', gradient: 'from-[#e91429] to-[#630912]' },
    { label: 'Electronic', query: 'electronic dance', gradient: 'from-[#006450] to-[#002e25]' },
    { label: 'Chill', query: 'chill lofi vibes', gradient: 'from-[#477d95] to-[#1d3540]' },
    { label: 'Workout', query: 'workout energy', gradient: 'from-[#777777] to-[#2e2e2e]' },
    { label: 'Focus', query: 'deep focus instrumental', gradient: 'from-[#503750] to-[#211621]' },
    { label: 'R&B', query: 'r&b soul', gradient: 'from-[#8d67ab] to-[#3c2b4a]' },
    { label: 'Indie', query: 'indie alternative', gradient: 'from-[#e8115b] to-[#610826]' },
    { label: 'Jazz', query: 'smooth jazz', gradient: 'from-[#1e3264] to-[#0c1429]' },
    { label: 'Sleep', query: 'sleep ambient piano', gradient: 'from-[#283ea3] to-[#101942]' },
  ];

  async function runSearch(q: string) {
    const trimmed = q.trim();
    if (!trimmed) {
      results = null;
      lastSearched = '';
      errorMsg = '';
      return;
    }
    if (!auth.logged_in) {
      onOpenLogin();
      return;
    }
    if (trimmed === lastSearched && results) return;
    searching = true;
    errorMsg = '';
    lastSearched = trimmed;
    try {
      const res = await spotifySearch(trimmed);
      if (query.trim() === trimmed || trimmed === lastSearched) {
        results = res;
      }
    } catch (err) {
      errorMsg = String(err);
    } finally {
      searching = false;
    }
  }

  $effect(() => {
    const q = query;
    if (debounceTimer) clearTimeout(debounceTimer);
    if (!q.trim()) {
      results = null;
      lastSearched = '';
      return;
    }
    debounceTimer = setTimeout(() => {
      runSearch(q);
    }, 320);
    return () => {
      if (debounceTimer) clearTimeout(debounceTimer);
    };
  });

  function handleLike(track: SpotifyTrack) {
    onToggleLike(track);
    if (results) {
      results = {
        ...results,
        tracks: results.tracks.map((t) => (t.id === track.id ? { ...t, is_liked: !t.is_liked } : t)),
      };
    }
  }
</script>

<div class="space-y-8 pb-12">
  {#if errorMsg}
    <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-4 text-xs text-red-200">{errorMsg}</div>
  {/if}

  {#if searching && !results}
    <div class="flex items-center justify-center py-16 text-rp-muted gap-2 text-sm">
      <Loader2 class="w-5 h-5 animate-spin text-rp-red" />
      <span>Searching Spotify...</span>
    </div>
  {:else if results && query.trim()}
    {#if results.tracks.length === 0 && results.playlists.length === 0}
      <div class="py-16 text-center space-y-2">
        <Search class="w-10 h-10 text-rp-muted mx-auto" />
        <div class="text-lg font-bold text-white">No results found for "{query}"</div>
        <p class="text-sm text-rp-muted">Check your spelling or try a different keyword.</p>
      </div>
    {:else}
      {#if results.tracks.length > 0}
        <!-- Spotify Signature Top Result + Songs 2-Column Hero -->
        <div class="grid grid-cols-1 lg:grid-cols-[340px_1fr] gap-6">
          <!-- Top Result Card -->
          <section class="space-y-3">
            <h2 class="text-xl font-bold text-white">Top result</h2>
            <div
              role="button"
              tabindex="0"
              onclick={() =>
                activeTrackId === results!.tracks[0].id
                  ? onTogglePlay()
                  : onPlayTrack(results!.tracks[0], results!.tracks)}
              onkeydown={(e) =>
                e.key === 'Enter' && onPlayTrack(results!.tracks[0], results!.tracks)}
              class="group relative p-5 rounded-lg bg-[#181818] hover:bg-[#282828] transition-colors cursor-pointer space-y-4 h-[calc(100%-2.25rem)] flex flex-col justify-between"
            >
              <div class="space-y-4">
                {#if results.tracks[0].cover_url}
                  <img
                    src={results.tracks[0].cover_url}
                    alt=""
                    class="w-24 h-24 rounded-md object-cover shadow-[0_8px_24px_rgba(0,0,0,0.5)]"
                  />
                {:else}
                  <div class="w-24 h-24 rounded-md bg-[#242424] flex items-center justify-center">
                    <Music class="w-10 h-10 text-rp-muted" />
                  </div>
                {/if}
                <div>
                  <div class="text-2xl font-black text-white truncate">{results.tracks[0].name}</div>
                  <div class="text-sm text-rp-muted mt-1 flex items-center gap-2 flex-wrap">
                    <span class="px-2 py-0.5 rounded-full bg-black/40 text-xs font-bold text-white">Song</span>
                    <span class="truncate">{results.tracks[0].artists.join(', ')}</span>
                  </div>
                </div>
              </div>

              <button
                type="button"
                onclick={(e) => {
                  e.stopPropagation();
                  if (activeTrackId === results!.tracks[0].id) onTogglePlay();
                  else onPlayTrack(results!.tracks[0], results!.tracks);
                }}
                class="absolute bottom-5 right-5 w-12 h-12 rounded-full bg-rp-red hover:bg-rp-redHover hover:scale-105 text-white flex items-center justify-center shadow-[0_8px_18px_rgba(0,0,0,0.6)] transition-all
                  {activeTrackId === results.tracks[0].id
                    ? 'opacity-100 translate-y-0'
                    : 'opacity-0 translate-y-2 group-hover:opacity-100 group-hover:translate-y-0'}"
              >
                {#if activeTrackId === results.tracks[0].id && isPlaying}
                  <Pause class="w-5 h-5 fill-white" />
                {:else}
                  <Play class="w-5 h-5 fill-white ml-0.5" />
                {/if}
              </button>
            </div>
          </section>

          <!-- Songs Top 4 List -->
          <section class="space-y-3">
            <h2 class="text-xl font-bold text-white">Songs</h2>
            <div class="space-y-1">
              {#each results.tracks.slice(0, 4) as track (track.id)}
                <div class="group flex items-center justify-between gap-3 px-2.5 py-2 rounded-md hover:bg-white/[0.08] transition-colors">
                  <button
                    type="button"
                    onclick={() => onPlayTrack(track, results!.tracks)}
                    class="flex items-center gap-3 min-w-0 flex-1 text-left"
                  >
                    <div class="relative w-10 h-10 rounded overflow-hidden shrink-0 bg-[#242424]">
                      {#if track.cover_url}
                        <img src={track.cover_url} alt="" class="w-full h-full object-cover" loading="lazy" />
                      {:else}
                        <div class="w-full h-full flex items-center justify-center">
                          <Music class="w-4 h-4 text-rp-muted" />
                        </div>
                      {/if}
                      <div class="absolute inset-0 bg-black/55 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity">
                        <Play class="w-4 h-4 text-white fill-white ml-0.5" />
                      </div>
                    </div>
                    <div class="min-w-0">
                      <div class="text-[14px] font-medium truncate {activeTrackId === track.id ? 'text-rp-red' : 'text-white'}">
                        {track.name}
                      </div>
                      <div class="text-[12px] text-rp-muted truncate">{track.artists.join(', ')}</div>
                    </div>
                  </button>

                  <div class="flex items-center gap-3 shrink-0">
                    <button
                      type="button"
                      onclick={() => handleLike(track)}
                      title={track.is_liked ? 'Unlike' : 'Add to Liked Songs'}
                      class="p-1.5 opacity-0 group-hover:opacity-100 transition-opacity {track.is_liked ? '!opacity-100' : ''}"
                    >
                      <Heart class="w-4 h-4 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted hover:text-white'}" />
                    </button>
                    <span class="text-xs text-rp-muted tabular-nums w-10 text-right">{formatDuration(track.duration_ms)}</span>
                  </div>
                </div>
              {/each}
            </div>
          </section>
        </div>

        {#if results.tracks.length > 4}
          <section class="space-y-3">
            <h2 class="text-xl font-bold text-white">More songs</h2>
            <div class="space-y-0.5">
              {#each results.tracks.slice(4) as track (track.id)}
                <div class="group flex items-center justify-between gap-3 px-2.5 py-2 rounded-md hover:bg-white/[0.08] transition-colors">
                  <button
                    type="button"
                    onclick={() => onPlayTrack(track, results!.tracks)}
                    class="flex items-center gap-3 min-w-0 flex-1 text-left"
                  >
                    {#if track.cover_url}
                      <img src={track.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0 bg-[#242424]" loading="lazy" />
                    {:else}
                      <div class="w-10 h-10 rounded bg-[#242424] flex items-center justify-center shrink-0">
                        <Music class="w-4 h-4 text-rp-muted" />
                      </div>
                    {/if}
                    <div class="min-w-0">
                      <div class="text-[14px] font-medium truncate {activeTrackId === track.id ? 'text-rp-red' : 'text-white'}">{track.name}</div>
                      <div class="text-[12px] text-rp-muted truncate">{track.artists.join(', ')} • {track.album_name}</div>
                    </div>
                  </button>
                  <div class="flex items-center gap-3 shrink-0">
                    <button
                      type="button"
                      onclick={() => handleLike(track)}
                      class="p-1.5 opacity-0 group-hover:opacity-100 {track.is_liked ? '!opacity-100' : ''}"
                    >
                      <Heart class="w-4 h-4 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted hover:text-white'}" />
                    </button>
                    <span class="text-xs text-rp-muted tabular-nums w-10 text-right">{formatDuration(track.duration_ms)}</span>
                  </div>
                </div>
              {/each}
            </div>
          </section>
        {/if}
      {/if}

      {#if results.playlists.length > 0}
        <section class="space-y-3">
          <h2 class="text-xl font-bold text-white">Playlists</h2>
          <div class="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-2">
            {#each results.playlists as pl (pl.id)}
              <button
                type="button"
                onclick={() => onOpenPlaylist(pl)}
                class="group text-left p-3 rounded-md hover:bg-[#242424] transition-colors"
              >
                <div class="aspect-square rounded-md bg-[#181818] mb-3 relative overflow-hidden flex items-center justify-center shadow-[0_8px_20px_rgba(0,0,0,0.45)]">
                  {#if pl.cover_url}
                    <img src={pl.cover_url} alt={pl.name} class="w-full h-full object-cover" loading="lazy" />
                  {:else}
                    <img src="/logo.svg" alt="" class="w-10 h-10 opacity-70" />
                  {/if}
                  <div class="absolute bottom-2 right-2 w-11 h-11 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 translate-y-2 group-hover:opacity-100 group-hover:translate-y-0 transition-all shadow-lg">
                    <Play class="w-5 h-5 fill-white ml-0.5" />
                  </div>
                </div>
                <div class="text-sm font-semibold text-white truncate">{pl.name}</div>
                <div class="text-xs text-rp-muted truncate mt-0.5">By {pl.owner}</div>
              </button>
            {/each}
          </div>
        </section>
      {/if}
    {/if}
  {:else}
    <!-- Spotify Browse All Mood & Genre Cards -->
    <section class="space-y-4">
      <h1 class="text-2xl font-bold text-white">Browse all</h1>
      <div class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-4">
        {#each BROWSE_CATEGORIES as cat}
          <button
            type="button"
            onclick={() => {
              onQueryChange(cat.query);
              runSearch(cat.query);
            }}
            class="h-28 rounded-lg bg-gradient-to-br {cat.gradient} p-4 text-left font-extrabold text-xl text-white tracking-tight shadow-lg hover:scale-[1.02] active:scale-[0.99] transition-transform overflow-hidden relative"
          >
            <span>{cat.label}</span>
            <span class="absolute -right-3 -bottom-3 w-16 h-16 rounded-md bg-white/15 rotate-[22deg]"></span>
          </button>
        {/each}
      </div>
    </section>
  {/if}
</div>
