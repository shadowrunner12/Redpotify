<script lang="ts">
  import {
    Library,
    Download,
    Settings,
    Heart,
    Music,
    PanelLeftClose,
    PanelLeftOpen,
    Search,
    Volume2,
    X,
  } from 'lucide-svelte';
  import type { NavTab, SpotifyAuthStatus, SpotifyPlaylist } from '../types';

  interface Props {
    activeTab: NavTab;
    selectedPlaylistId: string | null;
    auth: SpotifyAuthStatus;
    playlists: SpotifyPlaylist[];
    isPlaying: boolean;
    onSelectTab: (tab: NavTab) => void;
    onOpenPlaylist: (playlist: SpotifyPlaylist) => void;
    onOpenLiked: () => void;
    onOpenLogin: () => void;
  }

  let {
    activeTab,
    selectedPlaylistId,
    auth,
    playlists,
    isPlaying,
    onSelectTab,
    onOpenPlaylist,
    onOpenLiked,
    onOpenLogin,
  }: Props = $props();

  let collapsed = $state(false);
  let filterText = $state('');
  let filterOpen = $state(false);
  let libChip = $state<'all' | 'playlists'>('all');

  let filteredPlaylists = $derived.by(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return playlists;
    return playlists.filter(
      (p) => p.name.toLowerCase().includes(q) || p.owner.toLowerCase().includes(q),
    );
  });
</script>

<aside
  class="{collapsed ? 'w-[76px]' : 'w-[280px] lg:w-[300px]'} shrink-0 bg-rp-black flex flex-col gap-2 p-2 pr-0 select-none transition-[width] duration-200"
>
  <div class="bg-rp-base rounded-lg flex-1 flex flex-col min-h-0 overflow-hidden">
    <!-- Library Header -->
    <div class="px-3.5 pt-3 pb-2 flex items-center {collapsed ? 'justify-center' : 'justify-between'} gap-2">
      {#if !collapsed}
        <button
          type="button"
          onclick={() => onSelectTab('home')}
          class="flex items-center gap-2.5 text-rp-muted hover:text-white transition-colors group"
          title="Your Library"
        >
          <Library class="w-5 h-5 group-hover:text-white transition-colors" />
          <span class="text-[15px] font-bold text-white/90 group-hover:text-white">Your Library</span>
        </button>
      {/if}

      <button
        type="button"
        onclick={() => (collapsed = !collapsed)}
        title={collapsed ? 'Expand Your Library' : 'Collapse Your Library'}
        class="p-1.5 rounded-full text-rp-muted hover:text-white hover:bg-rp-surfaceHover transition-colors"
      >
        {#if collapsed}
          <PanelLeftOpen class="w-5 h-5" />
        {:else}
          <PanelLeftClose class="w-4 h-4" />
        {/if}
      </button>
    </div>

    {#if !collapsed}
      <!-- Filter Pills & Mini Search -->
      <div class="px-3 pb-2 flex items-center justify-between gap-2">
        <div class="flex items-center gap-1.5">
          <button
            type="button"
            onclick={() => (libChip = 'all')}
            class="px-3 py-1 rounded-full text-xs font-medium transition-colors
              {libChip === 'all' ? 'bg-white text-black' : 'bg-[#232323] hover:bg-[#2e2e2e] text-white'}"
          >
            Playlists
          </button>
          <button
            type="button"
            onclick={() => onSelectTab('downloads')}
            class="px-3 py-1 rounded-full text-xs font-medium transition-colors
              {activeTab === 'downloads' ? 'bg-white text-black' : 'bg-[#232323] hover:bg-[#2e2e2e] text-white'}"
          >
            Downloads
          </button>
        </div>

        <button
          type="button"
          onclick={() => {
            filterOpen = !filterOpen;
            if (!filterOpen) filterText = '';
          }}
          class="p-1.5 rounded-full text-rp-muted hover:text-white hover:bg-rp-surfaceHover transition-colors"
          title="Search in Your Library"
        >
          {#if filterOpen}
            <X class="w-3.5 h-3.5" />
          {:else}
            <Search class="w-3.5 h-3.5" />
          {/if}
        </button>
      </div>

      {#if filterOpen}
        <div class="px-3 pb-2">
          <input
            type="text"
            bind:value={filterText}
            placeholder="Filter playlists..."
            class="w-full bg-[#242424] focus:bg-[#2c2c2c] rounded-md px-2.5 py-1.5 text-xs text-white placeholder:text-rp-muted outline-none"
          />
        </div>
      {/if}
    {/if}

    <!-- Library Items List -->
    <div class="overflow-y-auto flex-1 px-2 pb-2 space-y-0.5">
      <!-- Pinned Liked Songs -->
      <button
        type="button"
        onclick={onOpenLiked}
        title="Liked Songs"
        class="w-full flex items-center {collapsed ? 'justify-center p-2' : 'gap-3 p-2'} rounded-md text-left transition-colors
          {activeTab === 'library' ? 'bg-white/[0.12]' : 'hover:bg-white/[0.07]'}"
      >
        <div class="w-12 h-12 rounded-md bg-gradient-to-br from-[#ff1f2d] via-[#b80710] to-[#3a0307] flex items-center justify-center shrink-0 shadow-md">
          <Heart class="w-5 h-5 text-white fill-white" />
        </div>
        {#if !collapsed}
          <div class="min-w-0 flex-1">
            <div class="text-[14px] font-medium truncate {activeTab === 'library' ? 'text-rp-red' : 'text-white'}">
              Liked Songs
            </div>
            <div class="text-[12px] text-rp-muted truncate">Playlist • Spotify</div>
          </div>
        {/if}
      </button>

      <!-- Pinned Offline Downloads shortcut -->
      <button
        type="button"
        onclick={() => onSelectTab('downloads')}
        title="Offline Downloads"
        class="w-full flex items-center {collapsed ? 'justify-center p-2' : 'gap-3 p-2'} rounded-md text-left transition-colors
          {activeTab === 'downloads' ? 'bg-white/[0.12]' : 'hover:bg-white/[0.07]'}"
      >
        <div class="w-12 h-12 rounded-md bg-gradient-to-br from-[#1f3b2c] to-[#0d1f16] flex items-center justify-center shrink-0 shadow-md">
          <Download class="w-5 h-5 text-emerald-400" />
        </div>
        {#if !collapsed}
          <div class="min-w-0 flex-1">
            <div class="text-[14px] font-medium truncate {activeTab === 'downloads' ? 'text-rp-red' : 'text-white'}">
              Offline Downloads
            </div>
            <div class="text-[12px] text-rp-muted truncate">Local • Plays without VPN</div>
          </div>
        {/if}
      </button>

      {#if auth.logged_in}
        {#each filteredPlaylists as pl (pl.id)}
          <button
            type="button"
            onclick={() => onOpenPlaylist(pl)}
            title={pl.name}
            class="w-full flex items-center {collapsed ? 'justify-center p-2' : 'gap-3 p-2'} rounded-md text-left transition-colors
              {activeTab === 'playlist' && selectedPlaylistId === pl.id
                ? 'bg-white/[0.12]'
                : 'hover:bg-white/[0.07]'}"
          >
            {#if pl.cover_url}
              <img src={pl.cover_url} alt="" class="w-12 h-12 rounded-md object-cover shrink-0 bg-[#242424]" loading="lazy" />
            {:else}
              <div class="w-12 h-12 rounded-md bg-[#242424] flex items-center justify-center shrink-0">
                <Music class="w-5 h-5 text-rp-muted" />
              </div>
            {/if}
            {#if !collapsed}
              <div class="min-w-0 flex-1">
                <div
                  class="text-[14px] font-medium truncate
                    {activeTab === 'playlist' && selectedPlaylistId === pl.id ? 'text-rp-red' : 'text-white'}"
                >
                  {pl.name}
                </div>
                <div class="text-[12px] text-rp-muted truncate">
                  Playlist • {pl.owner}{#if pl.track_count > 0} • {pl.track_count} songs{/if}
                </div>
              </div>
              {#if activeTab === 'playlist' && selectedPlaylistId === pl.id && isPlaying}
                <Volume2 class="w-4 h-4 text-rp-red shrink-0" />
              {/if}
            {/if}
          </button>
        {/each}
      {:else if !collapsed}
        <div class="rounded-lg bg-[#242424] p-4 mt-3 space-y-2.5">
          <div class="text-sm font-bold text-white">Sync your Spotify library</div>
          <p class="text-xs text-rp-muted leading-relaxed">
            Sign in to access your playlists, Liked Songs, and personalized mixes.
          </p>
          <button
            type="button"
            onclick={onOpenLogin}
            class="px-4 py-1.5 rounded-full bg-white hover:scale-105 text-black text-xs font-bold transition-transform"
          >
            Log in
          </button>
        </div>
      {/if}
    </div>

    <!-- Subtle Bottom Settings Bar -->
    <div class="p-2 border-t border-white/[0.06]">
      <button
        type="button"
        onclick={() => onSelectTab('settings')}
        title="Settings & Proxy"
        class="w-full flex items-center {collapsed ? 'justify-center' : 'gap-2.5'} px-2.5 py-2 rounded-md text-xs font-medium transition-colors
          {activeTab === 'settings' ? 'bg-white/[0.12] text-white' : 'text-rp-muted hover:text-white hover:bg-white/[0.07]'}"
      >
        <Settings class="w-4 h-4 shrink-0" />
        {#if !collapsed}
          <span>Settings & Proxy</span>
        {/if}
      </button>
    </div>
  </div>
</aside>
