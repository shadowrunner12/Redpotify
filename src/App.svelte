<script lang="ts">
  import { onMount } from 'svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import HomeView from './lib/components/HomeView.svelte';
  import SearchView from './lib/components/SearchView.svelte';
  import PlaylistView from './lib/components/PlaylistView.svelte';
  import DownloadsView from './lib/components/DownloadsView.svelte';
  import SettingsView from './lib/components/SettingsView.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import SpotifyLoginModal from './lib/components/SpotifyLoginModal.svelte';
  import {
    getAppInfo,
    getCacheStats,
    getSettings,
    spotifyAuthStatus,
    spotifyGetHome,
    spotifyGetLikedSongs,
    spotifyGetPlaylists,
    spotifyGetPlaylistTracks,
    spotifyLogout,
    spotifyToggleLike,
  } from './lib/api';
  import type {
    AppInfo,
    AppSettings,
    CacheStats,
    HomeCard,
    HomeSection,
    NavTab,
    SpotifyAuthStatus,
    SpotifyPlaylist,
    SpotifyTrack,
  } from './lib/types';

  let activeTab: NavTab = $state('home');
  let settings: AppSettings | null = $state(null);
  let appInfo: AppInfo | null = $state(null);
  let cacheStats: CacheStats = $state({ cached_tracks: 0, offline_downloads: 0, db_size_bytes: 0 });

  let auth: SpotifyAuthStatus = $state({ logged_in: false, user_id: null, display_name: null, avatar_url: null });
  let loginModalOpen = $state(false);

  let homeSections: HomeSection[] = $state([]);
  let homeLoading = $state(false);
  let homeError = $state('');

  let playlists: SpotifyPlaylist[] = $state([]);
  let activePlaylist: SpotifyPlaylist | null = $state(null);
  let activeTracks: SpotifyTrack[] = $state([]);
  let tracksLoading = $state(false);
  let tracksError = $state('');

  let currentTrack: SpotifyTrack | null = $state(null);

  async function refreshStats() {
    cacheStats = await getCacheStats();
  }

  async function syncSpotifyHomeAndPlaylists() {
    if (!auth.logged_in) return;
    homeLoading = true;
    homeError = '';
    try {
      const [sections, pls] = await Promise.all([spotifyGetHome(), spotifyGetPlaylists()]);
      homeSections = sections;
      playlists = pls;
    } catch (err) {
      homeError = String(err);
    } finally {
      homeLoading = false;
    }
  }

  async function openLikedSongs() {
    activeTab = 'library';
    activePlaylist = null;
    if (!auth.logged_in) {
      activeTracks = [];
      return;
    }
    tracksLoading = true;
    tracksError = '';
    try {
      activeTracks = await spotifyGetLikedSongs(0, 50);
      await refreshStats();
    } catch (err) {
      tracksError = String(err);
    } finally {
      tracksLoading = false;
    }
  }

  async function openPlaylist(pl: SpotifyPlaylist) {
    activeTab = 'playlist';
    activePlaylist = pl;
    tracksLoading = true;
    tracksError = '';
    try {
      activeTracks = await spotifyGetPlaylistTracks(pl.id);
      await refreshStats();
    } catch (err) {
      tracksError = String(err);
    } finally {
      tracksLoading = false;
    }
  }

  async function handleHomeCardClick(card: HomeCard) {
    if (card.kind === 'playlist') {
      await openPlaylist({
        id: card.id,
        name: card.title,
        description: card.subtitle,
        owner: 'Spotify',
        track_count: 0,
        cover_url: card.cover_url,
      });
    } else {
      currentTrack = {
        id: card.id,
        name: card.title,
        artists: [card.subtitle],
        album_name: '',
        duration_ms: 0,
        cover_url: card.cover_url,
        is_liked: false,
      };
    }
  }

  async function handleToggleLike(track: SpotifyTrack) {
    if (!auth.logged_in) {
      loginModalOpen = true;
      return;
    }
    const nextLiked = !track.is_liked;
    try {
      await spotifyToggleLike(track.id, nextLiked);
      activeTracks = activeTracks.map((t) => (t.id === track.id ? { ...t, is_liked: nextLiked } : t));
      if (currentTrack && currentTrack.id === track.id) {
        currentTrack = { ...currentTrack, is_liked: nextLiked };
      }
    } catch (err) {
      tracksError = String(err);
    }
  }

  async function handleLogout() {
    await spotifyLogout();
    auth = { logged_in: false, user_id: null, display_name: null, avatar_url: null };
    homeSections = [];
    playlists = [];
    activeTracks = [];
    activeTab = 'home';
  }

  onMount(async () => {
    const [s, info, stats, status] = await Promise.all([
      getSettings(),
      getAppInfo(),
      getCacheStats(),
      spotifyAuthStatus(),
    ]);
    settings = s;
    appInfo = info;
    cacheStats = stats;
    auth = status;
    if (status.logged_in) {
      await syncSpotifyHomeAndPlaylists();
    }
  });

  $effect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.classList.toggle('low-spec', Boolean(settings?.low_spec_mode));
    }
  });
</script>

<div class="h-screen w-screen flex flex-col bg-rp-black text-rp-text overflow-hidden">
  <div class="flex-1 flex min-h-0">
    <Sidebar
      {activeTab}
      selectedPlaylistId={activePlaylist?.id ?? null}
      {auth}
      {playlists}
      onSelectTab={(tab) => (activeTab = tab)}
      onOpenPlaylist={openPlaylist}
      onOpenLiked={openLikedSongs}
      onOpenLogin={() => (loginModalOpen = true)}
      onLogout={handleLogout}
    />

    <main class="flex-1 bg-rp-base m-2 ml-0 rounded-lg overflow-y-auto p-6">
      {#if activeTab === 'home'}
        <HomeView
          proxyMode={settings?.proxy.mode ?? 'system'}
          {auth}
          sections={homeSections}
          loading={homeLoading}
          error={homeError}
          onRefresh={syncSpotifyHomeAndPlaylists}
          onOpenLogin={() => (loginModalOpen = true)}
          onNavigate={(tab) => (activeTab = tab)}
          onCardClick={handleHomeCardClick}
        />
      {:else if activeTab === 'search'}
        <SearchView
          {auth}
          onPlayTrack={(t) => (currentTrack = t)}
          onToggleLike={handleToggleLike}
          onOpenPlaylist={openPlaylist}
          onOpenLogin={() => (loginModalOpen = true)}
        />
      {:else if activeTab === 'library'}
        <PlaylistView
          title="Liked Songs"
          subtitle={auth.display_name ?? 'Your Spotify Favorites'}
          coverUrl={null}
          isLikedCollection={true}
          tracks={activeTracks}
          loading={tracksLoading}
          error={tracksError}
          activeTrackId={currentTrack?.id ?? null}
          onPlayTrack={(t) => (currentTrack = t)}
          onToggleLike={handleToggleLike}
          onRefresh={openLikedSongs}
        />
      {:else if activeTab === 'playlist' && activePlaylist}
        <PlaylistView
          title={activePlaylist.name}
          subtitle={activePlaylist.owner}
          coverUrl={activePlaylist.cover_url}
          tracks={activeTracks}
          loading={tracksLoading}
          error={tracksError}
          activeTrackId={currentTrack?.id ?? null}
          onPlayTrack={(t) => (currentTrack = t)}
          onToggleLike={handleToggleLike}
          onRefresh={() => activePlaylist && openPlaylist(activePlaylist)}
        />
      {:else if activeTab === 'downloads'}
        <DownloadsView {cacheStats} />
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

  <PlayerBar {currentTrack} onToggleLike={handleToggleLike} />

  <SpotifyLoginModal
    open={loginModalOpen}
    onClose={() => (loginModalOpen = false)}
    onLoggedIn={async (status) => {
      auth = status;
      await syncSpotifyHomeAndPlaylists();
    }}
  />
</div>
