<script lang="ts">
  import { Home, Search, Library, Download, Settings, Heart, LogIn, LogOut, Music } from 'lucide-svelte';
  import type { NavTab, SpotifyAuthStatus, SpotifyPlaylist } from '../types';

  interface Props {
    activeTab: NavTab;
    selectedPlaylistId: string | null;
    auth: SpotifyAuthStatus;
    playlists: SpotifyPlaylist[];
    onSelectTab: (tab: NavTab) => void;
    onOpenPlaylist: (playlist: SpotifyPlaylist) => void;
    onOpenLiked: () => void;
    onOpenLogin: () => void;
    onLogout: () => void;
  }

  let {
    activeTab,
    selectedPlaylistId,
    auth,
    playlists,
    onSelectTab,
    onOpenPlaylist,
    onOpenLiked,
    onOpenLogin,
    onLogout,
  }: Props = $props();

  const navItems: { id: NavTab; label: string }[] = [
    { id: 'home', label: 'Home' },
    { id: 'search', label: 'Search' },
    { id: 'library', label: 'Liked Songs' },
    { id: 'downloads', label: 'Offline Downloads' },
    { id: 'settings', label: 'Settings & Proxy' },
  ];
</script>

<aside class="w-64 shrink-0 bg-rp-black flex flex-col gap-2 p-2 border-r border-rp-border">
  <!-- Brand + Account -->
  <div class="bg-rp-base rounded-lg px-3.5 py-3 flex items-center justify-between gap-2">
    <div class="flex items-center gap-2.5 min-w-0">
      {#if auth.logged_in && auth.avatar_url}
        <img src={auth.avatar_url} alt={auth.display_name ?? 'Profile'} class="w-9 h-9 rounded-full object-cover border border-rp-red/60 shrink-0" />
      {:else}
        <img src="/logo.svg" alt="Redpotify" class="w-8 h-8 shrink-0" />
      {/if}
      <div class="min-w-0 leading-tight">
        <div class="font-bold text-sm tracking-tight text-white truncate">
          {auth.logged_in ? (auth.display_name ?? auth.user_id ?? 'Spotify Account') : 'Redpotify'}
        </div>
        <div class="text-[11px] text-rp-muted truncate">
          {#if auth.logged_in}
            {auth.user_id ? `@${auth.user_id}` : 'Spotify Connected'}
          {:else}
            Not connected
          {/if}
        </div>
      </div>
    </div>

    {#if auth.logged_in}
      <button
        type="button"
        onclick={onLogout}
        title="Sign out of Spotify"
        class="p-1.5 rounded-lg text-rp-muted hover:text-white hover:bg-rp-surfaceHover shrink-0"
      >
        <LogOut class="w-4 h-4" />
      </button>
    {:else}
      <button
        type="button"
        onclick={onOpenLogin}
        title="Connect Spotify"
        class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-full bg-rp-red hover:bg-rp-redHover text-[11px] font-semibold text-white shrink-0"
      >
        <LogIn class="w-3.5 h-3.5" />
        Login
      </button>
    {/if}
  </div>

  <!-- Primary Navigation -->
  <nav class="bg-rp-base rounded-lg p-2 flex flex-col gap-1">
    {#each navItems as item}
      <button
        type="button"
        onclick={() => (item.id === 'library' ? onOpenLiked() : onSelectTab(item.id))}
        class="flex items-center gap-3 px-3 py-2 rounded-md text-sm font-semibold transition-colors text-left
          {activeTab === item.id
            ? 'bg-rp-red text-white'
            : 'text-rp-muted hover:text-white hover:bg-rp-surfaceHover'}"
      >
        {#if item.id === 'home'}
          <Home class="w-5 h-5 shrink-0" />
        {:else if item.id === 'search'}
          <Search class="w-5 h-5 shrink-0" />
        {:else if item.id === 'library'}
          <Library class="w-5 h-5 shrink-0" />
        {:else if item.id === 'downloads'}
          <Download class="w-5 h-5 shrink-0" />
        {:else}
          <Settings class="w-5 h-5 shrink-0" />
        {/if}
        <span>{item.label}</span>
      </button>
    {/each}
  </nav>

  <!-- Synced Playlists -->
  <div class="bg-rp-base rounded-lg p-2.5 flex-1 flex flex-col min-h-0">
    <div class="text-xs font-semibold uppercase tracking-wider text-rp-muted px-2 mb-2">
      Your Playlists
    </div>

    <div class="overflow-y-auto flex-1 space-y-1 pr-1">
      <button
        type="button"
        onclick={onOpenLiked}
        class="w-full flex items-center gap-2.5 p-2 rounded-md text-left
          {activeTab === 'library' ? 'bg-rp-surfaceHover' : 'hover:bg-rp-surfaceHover'}"
      >
        <div class="w-9 h-9 rounded bg-gradient-to-br from-rp-red to-rp-redMuted flex items-center justify-center shrink-0">
          <Heart class="w-4 h-4 text-white fill-white" />
        </div>
        <div class="min-w-0">
          <div class="text-sm font-semibold text-white truncate">Liked Songs</div>
          <div class="text-[11px] text-rp-muted truncate">Synced with Spotify</div>
        </div>
      </button>

      {#if auth.logged_in}
        {#each playlists as pl}
          <button
            type="button"
            onclick={() => onOpenPlaylist(pl)}
            class="w-full flex items-center gap-2.5 p-2 rounded-md text-left
              {activeTab === 'playlist' && selectedPlaylistId === pl.id
                ? 'bg-rp-surfaceHover border border-rp-red/40'
                : 'hover:bg-rp-surfaceHover'}"
          >
            {#if pl.cover_url}
              <img src={pl.cover_url} alt="" class="w-9 h-9 rounded object-cover shrink-0 bg-rp-surface" />
            {:else}
              <div class="w-9 h-9 rounded bg-rp-surface flex items-center justify-center shrink-0">
                <Music class="w-4 h-4 text-rp-muted" />
              </div>
            {/if}
            <div class="min-w-0">
              <div class="text-sm font-medium text-white truncate">{pl.name}</div>
              <div class="text-[11px] text-rp-muted truncate">{pl.track_count} tracks · {pl.owner}</div>
            </div>
          </button>
        {/each}
      {:else}
        <div class="rounded-lg bg-rp-surface border border-rp-border p-3 text-xs text-rp-muted mt-2 space-y-2">
          <p>Sign in with your Spotify account to load your playlists and Home feed.</p>
          <button
            type="button"
            onclick={onOpenLogin}
            class="w-full py-1.5 rounded-full bg-rp-red hover:bg-rp-redHover text-white font-semibold"
          >
            Connect Spotify
          </button>
        </div>
      {/if}
    </div>
  </div>
</aside>
