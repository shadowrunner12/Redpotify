<script lang="ts">
  import { Home, Search, Library, Download, Settings, Heart, Plus } from 'lucide-svelte';
  import type { NavTab } from '../types';

  interface Props {
    activeTab: NavTab;
    onSelect: (tab: NavTab) => void;
  }

  let { activeTab, onSelect }: Props = $props();

  const navItems: { id: NavTab; label: string }[] = [
    { id: 'home', label: 'Home' },
    { id: 'search', label: 'Search' },
    { id: 'library', label: 'Your Library' },
    { id: 'downloads', label: 'Offline Downloads' },
    { id: 'settings', label: 'Settings & Proxy' },
  ];
</script>

<aside class="w-60 shrink-0 bg-rp-black flex flex-col gap-2 p-2 border-r border-rp-border">
  <!-- Brand Header -->
  <div class="bg-rp-base rounded-lg px-4 py-3.5 flex items-center gap-3">
    <img src="/logo.svg" alt="Redpotify" class="w-8 h-8 shrink-0" />
    <div class="leading-tight">
      <div class="font-bold text-lg tracking-tight text-rp-text">Redpotify</div>
      <div class="text-[11px] text-rp-muted">Phase 1 · Rust + Tauri</div>
    </div>
  </div>

  <!-- Primary Navigation -->
  <nav class="bg-rp-base rounded-lg p-2 flex flex-col gap-1">
    {#each navItems as item}
      <button
        type="button"
        onclick={() => onSelect(item.id)}
        class="flex items-center gap-3 px-3 py-2.5 rounded-md text-sm font-semibold transition-colors text-left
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

  <!-- Playlists Panel -->
  <div class="bg-rp-base rounded-lg p-3 flex-1 flex flex-col min-h-0">
    <div class="flex items-center justify-between mb-3 px-1">
      <span class="text-xs font-semibold uppercase tracking-wider text-rp-muted">Playlists</span>
      <button
        type="button"
        title="Connect Spotify in Phase 2"
        class="p-1 rounded hover:bg-rp-surfaceHover text-rp-muted hover:text-white"
      >
        <Plus class="w-4 h-4" />
      </button>
    </div>

    <button
      type="button"
      onclick={() => onSelect('library')}
      class="flex items-center gap-3 p-2 rounded-md hover:bg-rp-surfaceHover text-left mb-2"
    >
      <div class="w-10 h-10 rounded bg-gradient-to-br from-rp-red to-rp-redMuted flex items-center justify-center shrink-0">
        <Heart class="w-5 h-5 text-white fill-white" />
      </div>
      <div class="min-w-0">
        <div class="text-sm font-semibold text-white truncate">Liked Songs</div>
        <div class="text-xs text-rp-muted truncate">Syncs in Phase 2</div>
      </div>
    </button>

    <div class="mt-auto rounded-md bg-rp-surface p-3 border border-rp-border text-xs text-rp-muted">
      Sign in with Spotify (`sp_dc` / WebView) will populate your playlists and Home feed in Phase 2.
    </div>
  </div>
</aside>
