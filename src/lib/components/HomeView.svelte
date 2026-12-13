<script lang="ts">
  import { Play, RefreshCw, ShieldCheck, Wifi, LogIn } from 'lucide-svelte';
  import type { HomeCard, HomeSection, NavTab, SpotifyAuthStatus } from '../types';

  interface Props {
    proxyMode: string;
    auth: SpotifyAuthStatus;
    sections: HomeSection[];
    loading: boolean;
    error: string;
    onRefresh: () => void;
    onOpenLogin: () => void;
    onNavigate: (tab: NavTab) => void;
    onCardClick: (card: HomeCard) => void;
  }

  let {
    proxyMode,
    auth,
    sections,
    loading,
    error,
    onRefresh,
    onOpenLogin,
    onNavigate,
    onCardClick,
  }: Props = $props();
</script>

<div class="space-y-8 pb-8">
  <!-- Header Banner -->
  <div class="rounded-xl bg-gradient-to-r from-rp-red/30 via-rp-surface to-rp-surface border border-rp-red/30 p-5 flex flex-wrap items-center justify-between gap-4">
    <div class="flex items-center gap-3.5 min-w-0">
      {#if auth.logged_in && auth.avatar_url}
        <img src={auth.avatar_url} alt={auth.display_name ?? 'Account'} class="w-12 h-12 rounded-full object-cover border-2 border-rp-red shrink-0" />
      {/if}
      <div class="min-w-0">
        <h1 class="text-2xl font-bold text-white truncate">
          {auth.logged_in ? `Welcome back, ${auth.display_name ?? auth.user_id ?? 'Listener'}` : 'Welcome to Redpotify'}
        </h1>
        <p class="text-sm text-rp-muted mt-1">
          {#if auth.logged_in}
            {auth.user_id ? `Signed in as @${auth.user_id} · ` : ''}Your Spotify Home feed, playlists, and Liked Songs are synced.
          {:else}
            Connect your free Spotify account to sync playlists, Liked Songs, and your Home feed.
          {/if}
        </p>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <span class="inline-flex items-center gap-1.5 text-xs font-medium px-3 py-1.5 rounded-full bg-rp-black border border-rp-border text-white">
        <Wifi class="w-3.5 h-3.5 text-rp-red" />
        Proxy: {proxyMode.toUpperCase()}
      </span>

      {#if auth.logged_in}
        <button
          type="button"
          onclick={onRefresh}
          disabled={loading}
          class="inline-flex items-center gap-1.5 text-xs font-semibold px-3.5 py-2 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-white"
        >
          <RefreshCw class="w-3.5 h-3.5 {loading ? 'animate-spin' : ''}" />
          Refresh
        </button>
      {:else}
        <button
          type="button"
          onclick={onOpenLogin}
          class="inline-flex items-center gap-1.5 text-xs font-semibold px-4 py-2 rounded-full bg-rp-red hover:bg-rp-redHover text-white"
        >
          <LogIn class="w-4 h-4" />
          Connect Spotify
        </button>
      {/if}

      <button
        type="button"
        onclick={() => onNavigate('settings')}
        class="inline-flex items-center gap-1.5 text-xs font-semibold px-3.5 py-2 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-white"
      >
        <ShieldCheck class="w-4 h-4 text-rp-red" />
        Proxy
      </button>
    </div>
  </div>

  {#if error}
    <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-4 text-xs text-red-200">
      {error}
    </div>
  {/if}

  {#if loading && sections.length === 0}
    <div class="grid grid-cols-2 sm:grid-cols-4 gap-4">
      {#each Array(8) as _}
        <div class="bg-rp-surface rounded-lg p-3.5 border border-rp-border/40 animate-pulse space-y-3">
          <div class="aspect-square rounded-md bg-rp-surfaceHover"></div>
          <div class="h-3.5 bg-rp-surfaceHover rounded w-3/4"></div>
          <div class="h-3 bg-rp-surfaceHover rounded w-1/2"></div>
        </div>
      {/each}
    </div>
  {:else if sections.length > 0}
    {#each sections as shelf}
      <section class="space-y-3">
        <h2 class="text-lg font-bold text-white">{shelf.title}</h2>
        <div class="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-4">
          {#each shelf.items as card}
            <button
              type="button"
              onclick={() => onCardClick(card)}
              class="group text-left bg-rp-surface hover:bg-rp-surfaceHover rounded-lg p-3.5 border border-rp-border/50 transition-colors"
            >
              <div class="aspect-square rounded-md bg-gradient-to-br from-rp-red/50 via-rp-black to-rp-surface mb-3 relative overflow-hidden flex items-center justify-center">
                {#if card.cover_url}
                  <img src={card.cover_url} alt={card.title} class="w-full h-full object-cover" loading="lazy" />
                {:else}
                  <img src="/logo.svg" alt="" class="w-12 h-12 opacity-80" />
                {/if}
                <div class="absolute bottom-2 right-2 w-10 h-10 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 group-hover:opacity-100 shadow-lg">
                  <Play class="w-4 h-4 fill-white ml-0.5" />
                </div>
              </div>
              <div class="text-sm font-semibold text-white truncate">{card.title}</div>
              <div class="text-xs text-rp-muted mt-0.5 truncate">{card.subtitle}</div>
            </button>
          {/each}
        </div>
      </section>
    {/each}
  {:else if !auth.logged_in}
    <div class="rounded-xl bg-rp-surface border border-rp-border p-10 text-center space-y-3">
      <img src="/logo.svg" alt="Redpotify" class="w-14 h-14 mx-auto" />
      <h2 class="text-lg font-bold text-white">Ready to sync with Spotify</h2>
      <p class="text-sm text-rp-muted max-w-md mx-auto">
        Configure your proxy in Settings if Spotify is blocked on your network, then click Connect Spotify to load your Home feed and playlists.
      </p>
      <button
        type="button"
        onclick={onOpenLogin}
        class="px-5 py-2.5 rounded-full bg-rp-red hover:bg-rp-redHover text-sm font-semibold text-white"
      >
        Connect Spotify Account
      </button>
    </div>
  {/if}
</div>
