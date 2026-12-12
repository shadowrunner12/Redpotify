<script lang="ts">
  import { Play, ShieldCheck, Wifi } from 'lucide-svelte';
  import type { NavTab } from '../types';

  interface Props {
    proxyMode: string;
    onNavigate: (tab: NavTab) => void;
  }

  let { proxyMode, onNavigate }: Props = $props();

  const quickPicks = [
    { title: 'Liked Songs', subtitle: 'Your synced favorites' },
    { title: 'Recently Played', subtitle: 'Pick up where you left off' },
    { title: 'Offline Downloads', subtitle: 'Ready without internet' },
    { title: 'Daily Mix 1', subtitle: 'Spotify Home Feed (Phase 2)' },
    { title: 'Discover Weekly', subtitle: 'Personalized recommendations' },
    { title: 'Top Tracks', subtitle: 'Most played this month' },
  ];

  const featuredShelves = [
    { title: 'Made For You', items: ['Red Mix', 'Night Drive', 'Focus Flow', 'Acoustic Chill'] },
    { title: 'Jump Back In', items: ['Synthwave Essentials', 'Lo-Fi Coding', 'Rock Classics', 'Deep Bass'] },
  ];
</script>

<div class="space-y-8 pb-8">
  <!-- Header Banner -->
  <div class="rounded-xl bg-gradient-to-r from-rp-red/25 via-rp-surface to-rp-surface border border-rp-red/30 p-5 flex flex-wrap items-center justify-between gap-4">
    <div>
      <h1 class="text-2xl font-bold text-white">Welcome to Redpotify</h1>
      <p class="text-sm text-rp-muted mt-1">
        Lightweight Rust desktop client ready for Windows 11. Configure your proxy first if Spotify is restricted on your network.
      </p>
    </div>
    <div class="flex items-center gap-2">
      <span class="inline-flex items-center gap-1.5 text-xs font-medium px-3 py-1.5 rounded-full bg-rp-black border border-rp-border text-white">
        <Wifi class="w-3.5 h-3.5 text-rp-red" />
        Proxy: {proxyMode.toUpperCase()}
      </span>
      <button
        type="button"
        onclick={() => onNavigate('settings')}
        class="inline-flex items-center gap-1.5 text-xs font-semibold px-3.5 py-2 rounded-full bg-rp-red hover:bg-rp-redHover text-white"
      >
        <ShieldCheck class="w-4 h-4" />
        Proxy & Settings
      </button>
    </div>
  </div>

  <!-- Quick Grid (Spotify Style) -->
  <section>
    <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
      {#each quickPicks as pick}
        <div class="group flex items-center justify-between bg-rp-surface hover:bg-rp-surfaceHover rounded-md overflow-hidden border border-rp-border/60 pr-3 cursor-pointer">
          <div class="flex items-center gap-3 min-w-0">
            <div class="w-14 h-14 bg-gradient-to-br from-rp-red to-black shrink-0 flex items-center justify-center font-bold text-white text-lg">
              R
            </div>
            <div class="min-w-0 py-1">
              <div class="text-sm font-semibold text-white truncate">{pick.title}</div>
              <div class="text-xs text-rp-muted truncate">{pick.subtitle}</div>
            </div>
          </div>
          <div class="w-9 h-9 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 group-hover:opacity-100 shadow-lg shrink-0">
            <Play class="w-4 h-4 fill-white ml-0.5" />
          </div>
        </div>
      {/each}
    </div>
  </section>

  <!-- Shelves -->
  {#each featuredShelves as shelf}
    <section class="space-y-3">
      <h2 class="text-lg font-bold text-white">{shelf.title}</h2>
      <div class="grid grid-cols-2 sm:grid-cols-4 gap-4">
        {#each shelf.items as card}
          <div class="group bg-rp-surface hover:bg-rp-surfaceHover rounded-lg p-3.5 border border-rp-border/50 cursor-pointer">
            <div class="aspect-square rounded-md bg-gradient-to-br from-rp-red/70 via-rp-black to-rp-surface mb-3 relative flex items-center justify-center">
              <img src="/logo.svg" alt="" class="w-12 h-12 opacity-80" />
              <div class="absolute bottom-2 right-2 w-10 h-10 rounded-full bg-rp-red text-white flex items-center justify-center opacity-0 group-hover:opacity-100 shadow-lg">
                <Play class="w-4 h-4 fill-white ml-0.5" />
              </div>
            </div>
            <div class="text-sm font-semibold text-white truncate">{card}</div>
            <div class="text-xs text-rp-muted mt-0.5 truncate">Connect Spotify in Phase 2</div>
          </div>
        {/each}
      </div>
    </section>
  {/each}
</div>
