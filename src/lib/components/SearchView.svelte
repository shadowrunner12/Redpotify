<script lang="ts">
  import { Search, Heart, Play, Music } from 'lucide-svelte';
  import { formatDuration, spotifySearch } from '../api';
  import type { SearchResults, SpotifyAuthStatus, SpotifyPlaylist, SpotifyTrack } from '../types';

  interface Props {
    auth: SpotifyAuthStatus;
    onPlayTrack: (track: SpotifyTrack) => void;
    onToggleLike: (track: SpotifyTrack) => void;
    onOpenPlaylist: (playlist: SpotifyPlaylist) => void;
    onOpenLogin: () => void;
  }

  let { auth, onPlayTrack, onToggleLike, onOpenPlaylist, onOpenLogin }: Props = $props();

  let query = $state('');
  let searching = $state(false);
  let errorMsg = $state('');
  let results: SearchResults | null = $state(null);

  async function handleSearch(e: Event) {
    e.preventDefault();
    if (!query.trim()) return;
    if (!auth.logged_in) {
      onOpenLogin();
      return;
    }
    searching = true;
    errorMsg = '';
    try {
      results = await spotifySearch(query);
    } catch (err) {
      errorMsg = String(err);
    } finally {
      searching = false;
    }
  }

  async function handleLike(track: SpotifyTrack) {
    onToggleLike(track);
    if (results) {
      results = {
        ...results,
        tracks: results.tracks.map((t) => (t.id === track.id ? { ...t, is_liked: !t.is_liked } : t)),
      };
    }
  }
</script>

<div class="space-y-6 pb-8">
  <form onsubmit={handleSearch} class="flex items-center gap-2 max-w-2xl">
    <div class="relative flex-1">
      <Search class="w-5 h-5 text-rp-muted absolute left-3.5 top-1/2 -translate-y-1/2" />
      <input
        type="text"
        bind:value={query}
        placeholder="Search songs, artists, or playlists on Spotify..."
        class="w-full bg-rp-surface border border-rp-border focus:border-rp-red rounded-full pl-11 pr-4 py-2.5 text-sm text-white placeholder:text-rp-muted outline-none"
      />
    </div>
    <button
      type="submit"
      disabled={searching}
      class="px-5 py-2.5 rounded-full bg-rp-red hover:bg-rp-redHover disabled:opacity-60 text-sm font-semibold text-white"
    >
      {searching ? 'Searching...' : 'Search'}
    </button>
  </form>

  {#if errorMsg}
    <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-4 text-xs text-red-200">{errorMsg}</div>
  {/if}

  {#if results}
    {#if results.tracks.length > 0}
      <section class="space-y-3">
        <h2 class="text-lg font-bold text-white">Songs</h2>
        <div class="rounded-xl bg-rp-surface border border-rp-border divide-y divide-rp-border/40">
          {#each results.tracks as track}
            <div class="flex items-center justify-between gap-3 px-4 py-2.5 hover:bg-rp-surfaceHover">
              <button type="button" onclick={() => onPlayTrack(track)} class="flex items-center gap-3 min-w-0 flex-1 text-left">
                {#if track.cover_url}
                  <img src={track.cover_url} alt="" class="w-10 h-10 rounded object-cover shrink-0" />
                {:else}
                  <div class="w-10 h-10 rounded bg-rp-base flex items-center justify-center shrink-0">
                    <Music class="w-4 h-4 text-rp-muted" />
                  </div>
                {/if}
                <div class="min-w-0">
                  <div class="text-sm font-semibold text-white truncate">{track.name}</div>
                  <div class="text-xs text-rp-muted truncate">{track.artists.join(', ')} · {track.album_name}</div>
                </div>
              </button>

              <div class="flex items-center gap-3 shrink-0">
                <button
                  type="button"
                  onclick={() => handleLike(track)}
                  title={track.is_liked ? 'Unlike' : 'Add to Liked Songs'}
                  class="p-1.5 rounded-full hover:bg-rp-base"
                >
                  <Heart class="w-4 h-4 {track.is_liked ? 'text-rp-red fill-rp-red' : 'text-rp-muted hover:text-white'}" />
                </button>
                <span class="text-xs text-rp-muted font-mono w-10 text-right">{formatDuration(track.duration_ms)}</span>
              </div>
            </div>
          {/each}
        </div>
      </section>
    {/if}

    {#if results.playlists.length > 0}
      <section class="space-y-3">
        <h2 class="text-lg font-bold text-white">Playlists</h2>
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-4">
          {#each results.playlists as pl}
            <button
              type="button"
              onclick={() => onOpenPlaylist(pl)}
              class="group text-left bg-rp-surface hover:bg-rp-surfaceHover rounded-lg p-3.5 border border-rp-border/50"
            >
              <div class="aspect-square rounded-md bg-rp-base mb-3 relative overflow-hidden flex items-center justify-center">
                {#if pl.cover_url}
                  <img src={pl.cover_url} alt={pl.name} class="w-full h-full object-cover" />
                {:else}
                  <img src="/logo.svg" alt="" class="w-10 h-10 opacity-70" />
                {/if}
                <div class="absolute bottom-2 right-2 w-9 h-9 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 group-hover:opacity-100">
                  <Play class="w-4 h-4 fill-white ml-0.5" />
                </div>
              </div>
              <div class="text-sm font-semibold text-white truncate">{pl.name}</div>
              <div class="text-xs text-rp-muted truncate">{pl.owner}</div>
            </button>
          {/each}
        </div>
      </section>
    {/if}
  {:else}
    <div class="rounded-xl bg-rp-surface border border-rp-border p-8 text-center text-sm text-rp-muted">
      Type an artist, song, or playlist name and press Enter to search Spotify live.
    </div>
  {/if}
</div>
