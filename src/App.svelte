<script lang="ts">
  import { onMount } from 'svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import HomeView from './lib/components/HomeView.svelte';
  import SearchView from './lib/components/SearchView.svelte';
  import LibraryView from './lib/components/LibraryView.svelte';
  import SettingsView from './lib/components/SettingsView.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import { getAppInfo, getCacheStats, getSettings } from './lib/api';
  import type { AppInfo, AppSettings, CacheStats, NavTab } from './lib/types';

  let activeTab: NavTab = $state('home');
  let settings: AppSettings | null = $state(null);
  let appInfo: AppInfo | null = $state(null);
  let cacheStats: CacheStats = $state({ cached_tracks: 0, offline_downloads: 0, db_size_bytes: 0 });

  async function refreshStats() {
    cacheStats = await getCacheStats();
  }

  onMount(async () => {
    const [s, info, stats] = await Promise.all([getSettings(), getAppInfo(), getCacheStats()]);
    settings = s;
    appInfo = info;
    cacheStats = stats;
  });

  $effect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.classList.toggle('low-spec', Boolean(settings?.low_spec_mode));
    }
  });
</script>

<div class="h-screen w-screen flex flex-col bg-rp-black text-rp-text overflow-hidden">
  <div class="flex-1 flex min-h-0">
    <Sidebar {activeTab} onSelect={(tab) => (activeTab = tab)} />

    <main class="flex-1 bg-rp-base m-2 ml-0 rounded-lg overflow-y-auto p-6">
      {#if activeTab === 'home'}
        <HomeView proxyMode={settings?.proxy.mode ?? 'system'} onNavigate={(tab) => (activeTab = tab)} />
      {:else if activeTab === 'search'}
        <SearchView />
      {:else if activeTab === 'library'}
        <LibraryView mode="library" {cacheStats} />
      {:else if activeTab === 'downloads'}
        <LibraryView mode="downloads" {cacheStats} />
      {:else if activeTab === 'settings' && settings}
        <SettingsView
          {settings}
          {appInfo}
          {cacheStats}
          onSettingsUpdated={(updated) => (settings = updated)}
          onCacheCleared={refreshStats}
        />
      {/if}
    </main>
  </div>

  <PlayerBar />
</div>
