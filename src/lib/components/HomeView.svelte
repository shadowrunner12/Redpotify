<script lang="ts">
  import {
    Play,
    Pause,
    Heart,
    RefreshCw,
    Shuffle,
    ChevronLeft,
    ChevronRight,
    Disc3,
    X,
    EyeOff,
    RotateCcw,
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
    updatedAt: string | null;
    hiddenCount: number;
    onRefresh: (shuffle?: boolean) => void;
    onDismissCard: (cardKey: string) => void;
    onHideShelf: (title: string) => void;
    onRestoreHidden: () => void;
    onPlayShelf: (shelf: HomeSection) => void;
    onOpenLogin: () => void;
    onOpenLiked: () => void;
    onTogglePlay: () => void;
    onNavigate: (tab: NavTab) => void;
    onCardClick: (card: HomeCard, shelfItems?: HomeCard[]) => void;
    onTrackContextMenu?: (track: SpotifyTrack, e: MouseEvent) => void;
  }

  let {
    proxyMode: _proxyMode,
    auth,
    sections,
    playlists,
    activeTrackId,
    isPlaying,
    loading,
    error,
    updatedAt,
    hiddenCount,
    onRefresh,
    onDismissCard,
    onHideShelf,
    onRestoreHidden,
    onPlayShelf,
    onOpenLogin,
    onOpenLiked,
    onTogglePlay,
    onNavigate,
    onCardClick,
    onTrackContextMenu,
  }: Props = $props();

  type FilterChip = 'all' | 'music' | 'playlists' | 'albums' | 'radio' | 'artists';
  let activeFilter: FilterChip = $state('all');
  let expandedShelves: Set<string> = $state(new Set());
  let hoveredAccentIdx: number = $state(0);
  let shelfEls: Record<string, HTMLDivElement | undefined> = $state({});

  const AMBIENT_GRADIENTS = [
    'from-[#59070d]/90 via-[#220609]/60 to-rp-base',
    'from-[#4c0b1d]/90 via-[#1f0710]/60 to-rp-base',
    'from-[#63120b]/90 via-[#240a08]/60 to-rp-base',
    'from-[#3b0d2c]/90 via-[#180715]/60 to-rp-base',
    'from-[#12382c]/85 via-[#0a1d17]/60 to-rp-base',
    'from-[#1c2536]/90 via-[#0e121b]/60 to-rp-base',
    'from-[#4b2d0a]/85 via-[#1e1306]/60 to-rp-base',
  ];

  let greeting = $derived.by(() => {
    const h = new Date().getHours();
    if (h < 12) return 'Good morning';
    if (h < 18) return 'Good afternoon';
    return 'Good evening';
  });

  let freshnessLabel = $derived.by(() => {
    if (!updatedAt) return '';
    const ts = Date.parse(updatedAt);
    if (Number.isNaN(ts)) return '';
    const diffMin = Math.floor((Date.now() - ts) / 60000);
    if (diffMin < 1) return 'Updated just now';
    if (diffMin < 60) return `Updated ${diffMin}m ago`;
    const diffHr = Math.floor(diffMin / 60);
    if (diffHr < 24) return `Updated ${diffHr}h ago`;
    return `Updated ${Math.floor(diffHr / 24)}d ago`;
  });

  // Build Spotify's signature 8-tile Quick-Access Grid (Liked Songs + recent items + top playlists)
  let quickShortcuts = $derived.by(() => {
    const seen = new Set<string>();
    const out: HomeCard[] = [];

    for (const pl of playlists.slice(0, 4)) {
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

  function cardMatchesFilter(card: HomeCard, shelfCategory: string | null | undefined, filter: FilterChip): boolean {
    if (filter === 'all') return true;
    if (filter === 'music') return card.kind === 'track';
    if (filter === 'playlists') return card.kind === 'playlist';
    if (filter === 'albums') return card.kind === 'album' || card.badge === 'NEW';
    if (filter === 'radio') {
      return (
        card.badge === 'RADIO' ||
        card.badge === 'MIX' ||
        shelfCategory === 'radio' ||
        shelfCategory === 'mixes'
      );
    }
    if (filter === 'artists') return card.kind === 'artist';
    return true;
  }

  let filteredSections = $derived.by(() => {
    if (activeFilter === 'all') return sections;
    return sections
      .map((sec) => ({
        ...sec,
        items: sec.items.filter((c) => cardMatchesFilter(c, sec.category, activeFilter)),
      }))
      .filter((sec) => sec.items.length > 0);
  });

  function hasTracks(shelf: HomeSection): boolean {
    return shelf.items.some((i) => i.kind === 'track');
  }

  function badgeClass(badge: string): string {
    if (badge === 'NEW') return 'bg-rp-red text-white';
    if (badge === 'RADIO') return 'bg-emerald-500/95 text-black';
    if (badge === 'MIX') return 'bg-white/90 text-black';
    return 'bg-black/75 text-white border border-white/20';
  }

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
        artists: card.subtitle ? card.subtitle.split(',').map((s) => s.trim()).filter(Boolean) : ['Unknown'],
        album_name: card.album_name ?? '',
        duration_ms: card.duration_ms ?? 0,
        cover_url: card.cover_url,
        is_liked: false,
      },
      e,
    );
  }
</script>

<div class="-mx-6 -mt-6 min-h-full pb-12">
  <!-- Spotify Dynamic Top Ambient Gradient Wash + Sticky Filter Header -->
  <div
    class="bg-gradient-to-b {AMBIENT_GRADIENTS[hoveredAccentIdx % AMBIENT_GRADIENTS.length]} px-6 pt-4 pb-6 transition-colors duration-500"
  >
    <!-- Top Filter Chips + Feed Controls -->
    <div class="flex flex-wrap items-center justify-between gap-3 mb-5">
      <div class="flex flex-wrap items-center gap-2">
        {#each [
          { id: 'all', label: 'All' },
          { id: 'music', label: 'Music' },
          { id: 'playlists', label: 'Playlists' },
          { id: 'albums', label: 'Albums & New' },
          { id: 'radio', label: 'Radio & Mixes' },
          { id: 'artists', label: 'Artists' },
        ] as chip}
          <button
            type="button"
            onclick={() => (activeFilter = chip.id as FilterChip)}
            class="px-3.5 py-1.5 rounded-full text-xs font-semibold transition-all
              {activeFilter === chip.id
                ? 'bg-white text-black shadow-sm'
                : 'bg-white/10 hover:bg-white/[0.18] text-white'}"
          >
            {chip.label}
          </button>
        {/each}
      </div>

      {#if auth.logged_in}
        <div class="flex flex-wrap items-center gap-2">
          {#if freshnessLabel}
            <span class="hidden md:inline text-[11px] font-medium text-white/60 mr-1">
              {freshnessLabel}
            </span>
          {/if}

          {#if hiddenCount > 0}
            <button
              type="button"
              onclick={onRestoreHidden}
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-white/10 hover:bg-white/20 text-xs font-medium text-white/90 transition-colors"
              title="Restore dismissed cards and hidden shelves"
            >
              <RotateCcw class="w-3.5 h-3.5" />
              <span>Restore ({hiddenCount})</span>
            </button>
          {/if}

          <button
            type="button"
            onclick={() => onRefresh(true)}
            disabled={loading}
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-white/10 hover:bg-white/20 text-xs font-semibold text-white disabled:opacity-50 transition-colors"
            title="Rotate artists, era mixes, charts, and recommendations"
          >
            <Shuffle class="w-3.5 h-3.5" />
            <span class="hidden sm:inline">Shuffle Feed</span>
          </button>

          <button
            type="button"
            onclick={() => onRefresh(false)}
            disabled={loading}
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-black/35 hover:bg-black/55 text-xs font-medium text-white/85 hover:text-white disabled:opacity-50 transition-colors"
            title="Refresh Home Feed"
          >
            <RefreshCw class="w-3.5 h-3.5 {loading ? 'animate-spin' : ''}" />
            <span class="hidden sm:inline">Refresh</span>
          </button>
        </div>
      {/if}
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
            class="group relative h-14 rounded-[4px] bg-white/[0.08] hover:bg-white/[0.18] flex items-center gap-3 pr-2.5 overflow-hidden cursor-pointer transition-colors"
          >
            <div class="w-14 h-14 shrink-0 bg-[#1a1a20] flex items-center justify-center overflow-hidden shadow-md">
              {#if item.cover_url}
                <img src={item.cover_url} alt={item.title} class="w-full h-full object-cover" loading="lazy" />
              {:else}
                <Disc3 class="w-6 h-6 text-rp-red/80" />
              {/if}
            </div>
            <div class="min-w-0 flex-1">
              <div
                class="text-[13px] font-bold truncate {isActiveTrack(item) ? 'text-rp-red' : 'text-white'}"
              >
                {item.title}
              </div>
              <div class="text-[11px] text-white/55 truncate">
                {item.subtitle}
              </div>
            </div>
            <button
              type="button"
              onclick={(e) => {
                e.stopPropagation();
                onDismissCard(`${item.kind}:${item.id}`);
              }}
              class="w-6 h-6 rounded-full bg-black/50 hover:bg-black/80 text-white/65 hover:text-white flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity shrink-0"
              title="Remove from Home"
            >
              <X class="w-3.5 h-3.5" />
            </button>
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
  <div class="px-6 space-y-9 mt-2">
    {#if error}
      <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-3.5 text-xs text-red-200 flex items-center justify-between gap-3">
        <span>{error}</span>
        <button
          type="button"
          onclick={() => onRefresh(false)}
          class="px-3 py-1 rounded-full bg-rp-red text-white font-semibold shrink-0"
        >
          Retry
        </button>
      </div>
    {/if}

    {#if loading && sections.length === 0}
      <!-- Spotify Skeleton Shelves -->
      {#each Array(3) as _}
        <div class="space-y-3">
          <div class="h-3 w-28 rounded bg-rp-surface/80 animate-pulse"></div>
          <div class="h-6 w-48 rounded bg-rp-surface animate-pulse"></div>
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
        <section class="group/shelf space-y-2.5">
          <!-- Shelf Header with Eyebrow, Title, Play All, Hide, Scroll & Show All -->
          <div class="flex items-end justify-between gap-4">
            <div class="min-w-0">
              {#if shelf.eyebrow}
                <div class="text-[11px] font-semibold uppercase tracking-wider text-[#a7a7a7] mb-0.5 truncate">
                  {shelf.eyebrow}
                </div>
              {/if}
              <button
                type="button"
                onclick={() => toggleExpand(shelf.title)}
                class="text-xl font-bold text-white hover:underline tracking-tight text-left truncate block max-w-full"
              >
                {shelf.title}
              </button>
            </div>

            <div class="flex items-center gap-1.5 shrink-0">
              {#if hasTracks(shelf)}
                <button
                  type="button"
                  onclick={() => onPlayShelf(shelf)}
                  class="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-white/[0.08] hover:bg-rp-red text-[11px] font-semibold text-white transition-colors mr-1"
                  title="Play all tracks in this section"
                >
                  <Play class="w-3 h-3 fill-white" />
                  <span class="hidden sm:inline">Play all</span>
                </button>
              {/if}

              <button
                type="button"
                onclick={() => onHideShelf(shelf.title)}
                class="w-7 h-7 rounded-full hover:bg-white/10 text-rp-muted hover:text-white flex items-center justify-center opacity-0 group-hover/shelf:opacity-100 transition-opacity"
                title="Hide this section"
              >
                <EyeOff class="w-3.5 h-3.5" />
              </button>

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
                  class="text-xs font-bold text-[#b3b3b3] hover:text-white hover:underline ml-1"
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
                class="group relative text-left p-3 rounded-[6px] hover:bg-[#1a1a21] transition-colors duration-200 cursor-pointer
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
                        class="w-full h-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                        loading="lazy"
                      />
                    {:else}
                      <img src="/logo.svg" alt="" class="w-12 h-12 opacity-75" />
                    {/if}
                  </div>

                  <!-- Optional Pill Badge (NEW / RADIO / MIX / ALBUM) -->
                  {#if card.badge && card.kind !== 'artist'}
                    <span
                      class="absolute top-2 left-2 px-1.5 py-0.5 rounded-[3px] text-[9px] font-extrabold tracking-wider uppercase shadow {badgeClass(card.badge)}"
                    >
                      {card.badge}
                    </span>
                  {/if}

                  <!-- Dismiss / Not Interested Button -->
                  <button
                    type="button"
                    onclick={(e) => {
                      e.stopPropagation();
                      onDismissCard(`${card.kind}:${card.id}`);
                    }}
                    class="absolute top-2 right-2 w-6 h-6 rounded-full bg-black/70 hover:bg-black text-white/80 hover:text-white flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity shadow"
                    title="Not interested"
                  >
                    <X class="w-3.5 h-3.5" />
                  </button>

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
    {:else if auth.logged_in && sections.length > 0}
      <div class="rounded-xl bg-rp-surface/60 border border-white/10 p-8 text-center space-y-3">
        <p class="text-sm text-rp-muted">No items match the <span class="text-white font-semibold">{activeFilter}</span> filter.</p>
        <button
          type="button"
          onclick={() => (activeFilter = 'all')}
          class="px-5 py-2 rounded-full bg-white text-black text-xs font-bold hover:scale-105 transition-transform"
        >
          Show All
        </button>
      </div>
    {:else if !auth.logged_in}
      <!-- Logged-out Spotify Hero Card -->
      <div class="rounded-2xl bg-gradient-to-br from-[#1b1b22] to-[#111115] border border-white/10 p-10 text-center space-y-4 max-w-xl mx-auto mt-6 shadow-2xl">
        <img src="/logo.svg" alt="Redpotify" class="w-16 h-16 mx-auto drop-shadow-lg" />
        <h2 class="text-2xl font-extrabold text-white">Log in to load your Spotify Home</h2>
        <p class="text-sm text-[#a7a7a7] leading-relaxed">
          Sync your personalized Made For You mixes, Recently Played tracks, New Releases, Popular Radio, and Liked Songs with instant live audio streaming.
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
