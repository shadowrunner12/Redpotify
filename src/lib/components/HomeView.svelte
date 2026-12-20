<script lang="ts">
  import {
    Play,
    Pause,
    Heart,
    RefreshCw,
    Wifi,
    LogIn,
    ChevronLeft,
    ChevronRight,
    Search,
    Disc3,
  } from 'lucide-svelte';
  import type {
    HomeCard,
    HomeSection,
    NavTab,
    SpotifyAuthStatus,
    SpotifyPlaylist,
    SpotifyTrack,
  } from '../types';

  interface Props {
    proxyMode: string;
    auth: SpotifyAuthStatus;
    sections: HomeSection[];
    playlists: SpotifyPlaylist[];
    activeTrackId: string | null;
    isPlaying: boolean;
    loading: boolean;
    error: string;
    onRefresh: () => void;
    onOpenLogin: () => void;
    onOpenLiked: () => void;
    onTogglePlay: () => void;
    onNavigate: (tab: NavTab) => void;
    onCardClick: (card: HomeCard, shelfItems?: HomeCard[]) => void;
    onTrackContextMenu?: (track: SpotifyTrack, e: MouseEvent) => void;
  }

  let {
    proxyMode,
    auth,
    sections,
    playlists,
    activeTrackId,
    isPlaying,
    loading,
    error,
    onRefresh,
    onOpenLogin,
    onOpenLiked,
    onTogglePlay,
    onNavigate,
    onCardClick,
    onTrackContextMenu,
  }: Props = $props();

  type FilterChip = 'all' | 'music' | 'playlists';
  let activeFilter: FilterChip = $state('all');
  let expandedShelves: Set<string> = $state(new Set());
  let hoveredAccentIdx: number = $state(0);
  let shelfEls: Record<string, HTMLDivElement | undefined> = $state({});

  const AMBIENT_GRADIENTS = [
    'from-[#59070d]/90 via-[#220609]/60 to-rp-base',
    'from-[#4c0b1d]/90 via-[#1f0710]/60 to-rp-base',
    'from-[#63120b]/90 via-[#240a08]/60 to-rp-base',
    'from-[#3b0d2c]/90 via-[#180715]/60 to-rp-base',
    'from-[#4f080c]/90 via-[#1e0608]/60 to-rp-base',
    'from-[#1c2536]/90 via-[#0e121b]/60 to-rp-base',
  ];

  let greeting = $derived.by(() => {
    const h = new Date().getHours();
    if (h < 12) return 'Good morning';
    if (h < 18) return 'Good afternoon';
    return 'Good evening';
  });

  // Build Spotify's signature 8-tile Quick-Access Grid (Liked Songs + top playlists + recent items)
  let quickShortcuts = $derived.by(() => {
    const seen = new Set<string>();
    const out: HomeCard[] = [];

    for (const pl of playlists.slice(0, 5)) {
      const key = `playlist:${pl.id}`;
      if (!seen.has(key)) {
        seen.add(key);
        out.push({
          id: pl.id,
          kind: 'playlist',
          title: pl.name,
          subtitle: `${pl.track_count} tracks`,
          cover_url: pl.cover_url,
        });
      }
    }

    for (const sec of sections) {
      for (const item of sec.items) {
        if (out.length >= 7) break;
        const key = `${item.kind}:${item.id}`;
        if (!seen.has(key)) {
          seen.add(key);
          out.push(item);
        }
      }
      if (out.length >= 7) break;
    }

    return out.slice(0, 7);
  });

  let filteredSections = $derived.by(() => {
    if (activeFilter === 'all') return sections;
    return sections
      .map((sec) => ({
        title: sec.title,
        items: sec.items.filter((c) =>
          activeFilter === 'playlists'
            ? c.kind === 'playlist'
            : c.kind === 'track' || c.kind === 'album' || c.kind === 'artist',
        ),
      }))
      .filter((sec) => sec.items.length > 0);
  });

  function toggleExpand(title: string) {
    const next = new Set(expandedShelves);
    if (next.has(title)) {
      next.delete(title);
    } else {
      next.add(title);
    }
    expandedShelves = next;
  }

  function scrollShelf(title: string, dir: -1 | 1) {
    const el = shelfEls[title];
    if (!el) return;
    el.scrollBy({ left: dir * 560, behavior: 'smooth' });
  }

  function isActiveTrack(card: HomeCard): boolean {
    return card.kind === 'track' && activeTrackId === card.id;
  }

  function handleCardAction(card: HomeCard, shelfItems?: HomeCard[], e?: MouseEvent) {
    if (e) e.stopPropagation();
    if (isActiveTrack(card)) {
      onTogglePlay();
      return;
    }
    onCardClick(card, shelfItems);
  }

  function handleCardRightClick(card: HomeCard, e: MouseEvent) {
    if (card.kind !== 'track' || !onTrackContextMenu) return;
    e.preventDefault();
    onTrackContextMenu(
      {
        id: card.id,
        name: card.title,
        artists: [card.subtitle],
        album_name: '',
        duration_ms: 0,
        cover_url: card.cover_url,
        is_liked: false,
      },
      e,
    );
  }
</script>

<div class="-mx-6 -mt-6 min-h-full pb-10">
  <!-- Spotify Dynamic Top Ambient Gradient Wash + Sticky Filter Header -->
  <div
    class="bg-gradient-to-b {AMBIENT_GRADIENTS[hoveredAccentIdx % AMBIENT_GRADIENTS.length]} px-6 pt-4 pb-6 transition-colors duration-500"
  >
    <!-- Top Filter Chips & Action Bar (Official Spotify Desktop Layout) -->
    <div class="flex flex-wrap items-center justify-between gap-3 mb-5">
      <div class="flex items-center gap-2">
        {#each [
          { id: 'all', label: 'All' },
          { id: 'music', label: 'Music' },
          { id: 'playlists', label: 'Playlists' },
        ] as chip}
          <button
            type="button"
            onclick={() => (activeFilter = chip.id as FilterChip)}
            class="px-3.5 py-1.5 rounded-full text-xs font-semibold transition-colors
              {activeFilter === chip.id
                ? 'bg-white text-black shadow-sm'
                : 'bg-white/10 hover:bg-white/[0.18] text-white'}"
          >
            {chip.label}
          </button>
        {/each}
      </div>

      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={() => onNavigate('search')}
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-black/40 hover:bg-black/60 border border-white/10 text-xs text-rp-muted hover:text-white transition-colors"
          title="Search Spotify (/)"
        >
          <Search class="w-3.5 h-3.5" />
          <span class="hidden sm:inline">Search</span>
        </button>

        <button
          type="button"
          onclick={() => onNavigate('settings')}
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-black/40 hover:bg-black/60 border border-white/10 text-xs font-medium text-white transition-colors"
          title="Network & Proxy Settings"
        >
          <Wifi class="w-3.5 h-3.5 text-rp-red" />
          <span>{proxyMode.toUpperCase()}</span>
        </button>

        {#if auth.logged_in}
          <button
            type="button"
            onclick={onRefresh}
            disabled={loading}
            class="p-1.5 rounded-full bg-black/40 hover:bg-black/60 border border-white/10 text-white disabled:opacity-50 transition-colors"
            title="Refresh Home Feed"
          >
            <RefreshCw class="w-3.5 h-3.5 {loading ? 'animate-spin' : ''}" />
          </button>

          <div
            class="inline-flex items-center gap-2 pl-1 pr-3 py-1 rounded-full bg-black/50 border border-white/10 text-xs font-semibold text-white"
          >
            {#if auth.avatar_url}
              <img
                src={auth.avatar_url}
                alt={auth.display_name ?? 'Profile'}
                class="w-6 h-6 rounded-full object-cover"
              />
            {:else}
              <div class="w-6 h-6 rounded-full bg-rp-red text-white flex items-center justify-center text-[11px] font-bold">
                {(auth.display_name ?? auth.user_id ?? 'U').slice(0, 1).toUpperCase()}
              </div>
            {/if}
            <span class="max-w-[120px] truncate">{auth.display_name ?? auth.user_id ?? 'Listener'}</span>
          </div>
        {:else}
          <button
            type="button"
            onclick={onOpenLogin}
            class="inline-flex items-center gap-1.5 px-4 py-1.5 rounded-full bg-white hover:scale-105 text-black text-xs font-bold transition-transform"
          >
            <LogIn class="w-3.5 h-3.5" />
            Log in
          </button>
        {/if}
      </div>
    </div>

    <!-- Greeting Title -->
    <h1 class="text-2xl sm:text-3xl font-extrabold tracking-tight text-white mb-4">
      {greeting}{auth.logged_in && auth.display_name ? `, ${auth.display_name}` : ''}
    </h1>

    <!-- Spotify Signature 2x4 Horizontal Quick-Access Shortcuts Grid -->
    {#if auth.logged_in}
      <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2.5">
        <!-- Tile 1: Liked Songs (Always Pinned First Like Spotify Desktop) -->
        <div
          role="button"
          tabindex="0"
          onmouseenter={() => (hoveredAccentIdx = 0)}
          onclick={onOpenLiked}
          onkeydown={(e) => e.key === 'Enter' && onOpenLiked()}
          class="group h-14 rounded-[4px] bg-white/[0.08] hover:bg-white/[0.18] flex items-center gap-3 pr-2.5 overflow-hidden cursor-pointer transition-colors"
        >
          <div
            class="w-14 h-14 shrink-0 bg-gradient-to-br from-[#ff1f2d] via-[#b80710] to-[#3a0307] flex items-center justify-center shadow-md"
          >
            <Heart class="w-6 h-6 text-white fill-white" />
          </div>
          <span class="text-[13px] font-bold text-white truncate flex-1">Liked Songs</span>
          <span
            class="w-9 h-9 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 group-hover:opacity-100 shadow-[0_6px_14px_rgba(0,0,0,0.55)] transition-all duration-200 hover:scale-105 shrink-0"
          >
            <Play class="w-4 h-4 fill-white ml-0.5" />
          </span>
        </div>

        {#each quickShortcuts as item, idx}
          <div
            role="button"
            tabindex="0"
            onmouseenter={() => (hoveredAccentIdx = idx + 1)}
            onclick={() => handleCardAction(item)}
            onkeydown={(e) => e.key === 'Enter' && handleCardAction(item)}
            oncontextmenu={(e) => handleCardRightClick(item, e)}
            class="group h-14 rounded-[4px] bg-white/[0.08] hover:bg-white/[0.18] flex items-center gap-3 pr-2.5 overflow-hidden cursor-pointer transition-colors"
          >
            <div class="w-14 h-14 shrink-0 bg-[#1a1a20] flex items-center justify-center overflow-hidden shadow-md">
              {#if item.cover_url}
                <img src={item.cover_url} alt={item.title} class="w-full h-full object-cover" loading="lazy" />
              {:else}
                <Disc3 class="w-6 h-6 text-rp-red/80" />
              {/if}
            </div>
            <span
              class="text-[13px] font-bold truncate flex-1 {isActiveTrack(item) ? 'text-rp-red' : 'text-white'}"
            >
              {item.title}
            </span>
            <button
              type="button"
              onclick={(e) => handleCardAction(item, undefined, e)}
              class="w-9 h-9 rounded-full bg-rp-red hover:bg-rp-redHover text-white flex items-center justify-center shadow-[0_6px_14px_rgba(0,0,0,0.55)] transition-all duration-200 hover:scale-105 shrink-0
                {isActiveTrack(item) ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'}"
              title={isActiveTrack(item) && isPlaying ? 'Pause' : 'Play'}
            >
              {#if isActiveTrack(item) && isPlaying}
                <Pause class="w-4 h-4 fill-white" />
              {:else}
                <Play class="w-4 h-4 fill-white ml-0.5" />
              {/if}
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </div>

  <!-- Shelves Content Area -->
  <div class="px-6 space-y-8 mt-2">
    {#if error}
      <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-3.5 text-xs text-red-200 flex items-center justify-between gap-3">
        <span>{error}</span>
        <button
          type="button"
          onclick={onRefresh}
          class="px-3 py-1 rounded-full bg-rp-red text-white font-semibold shrink-0"
        >
          Retry
        </button>
      </div>
    {/if}

    {#if loading && sections.length === 0}
      <!-- Spotify Skeleton Shelves -->
      {#each Array(2) as _}
        <div class="space-y-3">
          <div class="h-6 w-44 rounded bg-rp-surface animate-pulse"></div>
          <div class="grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-6 gap-3">
            {#each Array(6) as _card}
              <div class="p-3 rounded-md bg-rp-surface/60 animate-pulse space-y-3">
                <div class="aspect-square rounded-md bg-rp-surfaceHover"></div>
                <div class="h-3.5 bg-rp-surfaceHover rounded w-4/5"></div>
                <div class="h-3 bg-rp-surfaceHover rounded w-3/5"></div>
              </div>
            {/each}
          </div>
        </div>
      {/each}
    {:else if filteredSections.length > 0}
      {#each filteredSections as shelf (shelf.title)}
        <section class="space-y-2.5">
          <!-- Shelf Header with Title, Scroll Buttons & Show All -->
          <div class="flex items-end justify-between gap-4">
            <button
              type="button"
              onclick={() => toggleExpand(shelf.title)}
              class="text-xl font-bold text-white hover:underline tracking-tight text-left"
            >
              {shelf.title}
            </button>

            <div class="flex items-center gap-1.5 shrink-0">
              {#if !expandedShelves.has(shelf.title) && shelf.items.length > 5}
                <button
                  type="button"
                  onclick={() => scrollShelf(shelf.title, -1)}
                  class="w-7 h-7 rounded-full bg-rp-surface hover:bg-rp-surfaceHover border border-rp-border/70 text-rp-muted hover:text-white flex items-center justify-center transition-colors"
                  title="Scroll Left"
                >
                  <ChevronLeft class="w-4 h-4" />
                </button>
                <button
                  type="button"
                  onclick={() => scrollShelf(shelf.title, 1)}
                  class="w-7 h-7 rounded-full bg-rp-surface hover:bg-rp-surfaceHover border border-rp-border/70 text-rp-muted hover:text-white flex items-center justify-center transition-colors"
                  title="Scroll Right"
                >
                  <ChevronRight class="w-4 h-4" />
                </button>
              {/if}
              {#if shelf.items.length > 5}
                <button
                  type="button"
                  onclick={() => toggleExpand(shelf.title)}
                  class="text-xs font-bold text-[#b3b3b3] hover:text-white hover:underline ml-1.5"
                >
                  {expandedShelves.has(shelf.title) ? 'Show less' : 'Show all'}
                </button>
              {/if}
            </div>
          </div>

          <!-- Spotify Media Cards Row (Horizontal Carousel or Expanded Grid) -->
          <div
            bind:this={shelfEls[shelf.title]}
            class={expandedShelves.has(shelf.title)
              ? 'grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-2'
              : 'flex gap-2 overflow-x-auto no-scrollbar scroll-smooth -mx-2 px-2 pb-1'}
          >
            {#each shelf.items as card (card.kind + ':' + card.id)}
              <div
                role="button"
                tabindex="0"
                onclick={() => onCardClick(card, shelf.items)}
                onkeydown={(e) => e.key === 'Enter' && onCardClick(card, shelf.items)}
                oncontextmenu={(e) => handleCardRightClick(card, e)}
                class="group text-left p-3 rounded-[6px] hover:bg-[#1a1a21] transition-colors duration-200 cursor-pointer
                  {expandedShelves.has(shelf.title) ? 'w-full' : 'w-[162px] sm:w-[174px] shrink-0'}"
              >
                <div class="aspect-square w-full mb-3 relative">
                  <div
                    class="w-full h-full overflow-hidden bg-[#18181d] flex items-center justify-center shadow-[0_8px_24px_rgba(0,0,0,0.55)]
                      {card.kind === 'artist' ? 'rounded-full' : 'rounded-[6px]'}"
                  >
                    {#if card.cover_url}
                      <img
                        src={card.cover_url}
                        alt={card.title}
                        class="w-full h-full object-cover transition-transform duration-300 group-hover:scale-[1.02]"
                        loading="lazy"
                      />
                    {:else}
                      <img src="/logo.svg" alt="" class="w-12 h-12 opacity-75" />
                    {/if}
                  </div>

                  <!-- Slide-Up Spotify Play/Pause Action Button -->
                  <button
                    type="button"
                    onclick={(e) => handleCardAction(card, shelf.items, e)}
                    class="absolute bottom-2 right-2 w-11 h-11 rounded-full bg-rp-red hover:bg-rp-redHover hover:scale-105 active:scale-95 text-white flex items-center justify-center shadow-[0_8px_18px_rgba(0,0,0,0.6)] transition-all duration-200
                      {isActiveTrack(card)
                        ? 'opacity-100 translate-y-0'
                        : 'opacity-0 translate-y-2 group-hover:opacity-100 group-hover:translate-y-0'}"
                    title={isActiveTrack(card) && isPlaying ? 'Pause' : 'Play'}
                  >
                    {#if isActiveTrack(card) && isPlaying}
                      <Pause class="w-5 h-5 fill-white" />
                    {:else}
                      <Play class="w-5 h-5 fill-white ml-0.5" />
                    {/if}
                  </button>
                </div>

                <div
                  class="text-[14px] font-semibold truncate leading-snug {isActiveTrack(card) ? 'text-rp-red' : 'text-white'}"
                >
                  {card.title}
                </div>
                <div class="text-[12px] text-[#a7a7a7] mt-1 line-clamp-2 leading-relaxed">
                  {card.subtitle}
                </div>
              </div>
            {/each}
          </div>
        </section>
      {/each}
    {:else if !auth.logged_in}
      <!-- Logged-out Spotify Hero Card -->
      <div class="rounded-2xl bg-gradient-to-br from-[#1b1b22] to-[#111115] border border-white/10 p-10 text-center space-y-4 max-w-xl mx-auto mt-6 shadow-2xl">
        <img src="/logo.svg" alt="Redpotify" class="w-16 h-16 mx-auto drop-shadow-lg" />
        <h2 class="text-2xl font-extrabold text-white">Log in to load your Spotify Home</h2>
        <p class="text-sm text-[#a7a7a7] leading-relaxed">
          Sync your personalized Made For You mixes, Recently Played tracks, Playlists, and Liked Songs with instant live audio streaming.
        </p>
        <div class="pt-1 flex flex-wrap items-center justify-center gap-3">
          <button
            type="button"
            onclick={onOpenLogin}
            class="px-7 py-3 rounded-full bg-rp-red hover:bg-rp-redHover hover:scale-105 text-sm font-bold text-white shadow-lg transition-all"
          >
            Connect Spotify Account
          </button>
          <button
            type="button"
            onclick={() => onNavigate('settings')}
            class="px-5 py-3 rounded-full bg-white/10 hover:bg-white/15 text-sm font-semibold text-white transition-colors"
          >
            Configure V2Ray / Proxy
          </button>
        </div>
      </div>
    {/if}
  </div>
</div>
