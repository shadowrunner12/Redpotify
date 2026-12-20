<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Sidebar from './lib/components/Sidebar.svelte';
  import HomeView from './lib/components/HomeView.svelte';
  import SearchView from './lib/components/SearchView.svelte';
  import PlaylistView from './lib/components/PlaylistView.svelte';
  import LyricsView from './lib/components/LyricsView.svelte';
  import DownloadsView from './lib/components/DownloadsView.svelte';
  import SettingsView from './lib/components/SettingsView.svelte';
  import PlayerBar from './lib/components/PlayerBar.svelte';
  import QueueDrawer from './lib/components/QueueDrawer.svelte';
  import AltMatchModal from './lib/components/AltMatchModal.svelte';
  import EqModal from './lib/components/EqModal.svelte';
  import SpotifyLoginModal from './lib/components/SpotifyLoginModal.svelte';
  import TrackContextMenu from './lib/components/TrackContextMenu.svelte';
  import {
    audioSelectAlternative,
    checkForUpdates,
    installUpdate,
    downloadDelete,
    downloadsList,
    downloadTrack,
    eqGet,
    eqSet,
    getAppInfo,
    getCacheStats,
    getSettings,
    lyricsGet,
    playerGetState,
    playerNext,
    playerPlayTrack,
    playerPrev,
    playerSeek,
    playerSetVolume,
    playerTogglePlay,
    queueAdd,
    queueCycleRepeat,
    queueGet,
    queueJump,
    queueRemove,
    queueSetShuffle,
    spotifyAuthStatus,
    spotifyGetHome,
    spotifyGetCachedHome,
    spotifyGetLikedSongs,
    spotifyGetPlaylists,
    spotifyGetPlaylistTracks,
    spotifyGetAlbumTracks,
    spotifySearch,
    spotifyLogout,
    spotifyToggleLike,
  } from './lib/api';
  import type {
    AppInfo,
    AppSettings,
    AudioCandidate,
    CacheStats,
    EqSettings,
    HomeCard,
    HomeSection,
    LyricsData,
    NavTab,
    OfflineDownload,
    PlaybackState,
    QueueSnapshot,
    SpotifyAuthStatus,
    SpotifyPlaylist,
    SpotifyTrack,
    UpdateInfo,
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
  let playback: PlaybackState = $state({
    is_playing: false,
    is_loading: false,
    position_ms: 0,
    duration_ms: 0,
    volume: 0.8,
    finished: false,
    source_label: null,
  });
  let playbackError = $state('');

  let queue: QueueSnapshot = $state({ tracks: [], current_index: null, shuffle: false, repeat: 'off' });
  let queueOpen = $state(false);
  let eqOpen = $state(false);
  let altMatchOpen = $state(false);
  let altMatchTrack: SpotifyTrack | null = $state(null);
  let ctxMenu: { track: SpotifyTrack; x: number; y: number } | null = $state(null);
  let toastMessage = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let availableUpdate: UpdateInfo | null = $state(null);
  let updatingNow = $state(false);
  let eq: EqSettings = $state({ enabled: false, bass_db: 0, mid_db: 0, treble_db: 0 });

  let lyrics: LyricsData | null = $state(null);
  let lyricsLoading = $state(false);
  let downloads: OfflineDownload[] = $state([]);
  let downloadingIds: Set<string> = $state(new Set());
  let downloadedIds = $derived(new Set(downloads.map((d) => d.spotify_id)));
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let keydownCleanup: (() => void) | null = null;
  let advancing = false;

  function showToast(msg: string) {
    toastMessage = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastMessage = '';
    }, 2800);
  }

  function openTrackContextMenu(track: SpotifyTrack, e: MouseEvent) {
    ctxMenu = { track, x: e.clientX, y: e.clientY };
  }

  async function handleAddToQueue(track: SpotifyTrack) {
    queue = await queueAdd(track);
    showToast(`Added "${track.name}" to Queue`);
  }

  async function refreshStats() {
    const [stats, dls] = await Promise.all([getCacheStats(), downloadsList()]);
    cacheStats = stats;
    downloads = dls;
  }

  async function handleDownloadTrack(track: SpotifyTrack) {
    if (downloadingIds.has(track.id)) return;
    downloadingIds = new Set([...downloadingIds, track.id]);
    playbackError = '';
    try {
      await downloadTrack(track);
      await refreshStats();
      showToast(`Downloaded "${track.name}" for offline playback`);
    } catch (err) {
      playbackError = `Download failed: ${String(err)}`;
    } finally {
      const next = new Set(downloadingIds);
      next.delete(track.id);
      downloadingIds = next;
    }
  }

  async function handleDeleteOffline(spotifyId: string) {
    await downloadDelete(spotifyId);
    await refreshStats();
  }

  async function handlePlayOffline(dl: OfflineDownload) {
    const context: SpotifyTrack[] = downloads.map((d) => ({
      id: d.spotify_id,
      name: d.title,
      artists: d.artists,
      album_name: d.album_name,
      duration_ms: d.duration_ms,
      cover_url: d.cover_url,
      is_liked: false,
    }));
    const target = context.find((t) => t.id === dl.spotify_id);
    if (target) {
      await playTrack(target, context);
    }
  }

  async function loadLyricsFor(track: SpotifyTrack) {
    lyricsLoading = true;
    lyrics = null;
    try {
      lyrics = await lyricsGet(track);
    } catch {
      lyrics = null;
    } finally {
      lyricsLoading = false;
    }
  }

  let playReqId = 0;

  async function playTrack(track: SpotifyTrack, context?: SpotifyTrack[]) {
    const reqId = ++playReqId;
    currentTrack = track;
    playbackError = '';
    playback = { ...playback, is_playing: false, is_loading: true, position_ms: 0, finished: false };
    loadLyricsFor(track);
    try {
      const nextState = await playerPlayTrack(track, context);
      if (reqId === playReqId) {
        playback = nextState;
        queue = await queueGet();
      }
    } catch (err) {
      if (reqId === playReqId) {
        playback = { ...playback, is_loading: false, is_playing: false };
        playbackError = String(err);
      }
    }
  }

  async function handleNext() {
    const reqId = ++playReqId;
    playbackError = '';
    playback = { ...playback, is_playing: false, is_loading: true, position_ms: 0, finished: false };
    try {
      const next = await playerNext();
      queue = await queueGet();
      if (reqId === playReqId) {
        if (next) {
          currentTrack = next;
          loadLyricsFor(next);
        }
        playback = await playerGetState();
      }
    } catch (err) {
      if (reqId === playReqId) {
        playback = { ...playback, is_loading: false, is_playing: false };
        playbackError = String(err);
      }
    }
  }

  async function handlePrev() {
    const reqId = ++playReqId;
    playbackError = '';
    playback = { ...playback, is_playing: false, is_loading: true, position_ms: 0, finished: false };
    try {
      const prev = await playerPrev();
      queue = await queueGet();
      if (reqId === playReqId) {
        if (prev) {
          currentTrack = prev;
          loadLyricsFor(prev);
        }
        playback = await playerGetState();
      }
    } catch (err) {
      if (reqId === playReqId) {
        playback = { ...playback, is_loading: false, is_playing: false };
        playbackError = String(err);
      }
    }
  }

  async function handleSelectAlt(candidate: AudioCandidate) {
    if (!currentTrack) return;
    const reqId = ++playReqId;
    playbackError = '';
    playback = { ...playback, is_playing: false, is_loading: true, position_ms: 0, finished: false };
    try {
      const nextState = await audioSelectAlternative(currentTrack, candidate);
      if (reqId === playReqId) {
        playback = nextState;
      }
    } catch (err) {
      if (reqId === playReqId) {
        playback = { ...playback, is_loading: false, is_playing: false };
        playbackError = String(err);
      }
    }
  }

  async function syncSpotifyHomeAndPlaylists() {
    try {
      const cached = await spotifyGetCachedHome();
      if (cached.length > 0 && homeSections.length === 0) {
        homeSections = cached;
      }
    } catch {
      // ignore cache read error
    }
    if (!auth.logged_in) return;
    homeLoading = true;
    homeError = '';
    try {
      try {
        playlists = await spotifyGetPlaylists();
      } catch (err) {
        homeError = String(err);
      }

      let sections: HomeSection[] = [];
      try {
        sections = await spotifyGetHome();
      } catch (err) {
        if (!homeError) homeError = String(err);
      }

      if (playlists.length > 0 && !sections.some((s) => s.title === 'Your Playlists')) {
        sections = [
          {
            title: 'Your Playlists',
            items: playlists.slice(0, 8).map((p) => ({
              id: p.id,
              kind: 'playlist',
              title: p.name,
              subtitle: `${p.owner} · ${p.track_count} tracks`,
              cover_url: p.cover_url,
            })),
          },
          ...sections,
        ];
      }
      homeSections = sections;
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

  async function openAlbumCard(card: HomeCard) {
    activeTab = 'playlist';
    activePlaylist = {
      id: card.id,
      name: card.title,
      description: card.subtitle,
      owner: card.subtitle || 'Album',
      track_count: 0,
      cover_url: card.cover_url,
    };
    tracksLoading = true;
    tracksError = '';
    try {
      activeTracks = await spotifyGetAlbumTracks(card.id, card.title, card.subtitle, card.cover_url);
      await refreshStats();
    } catch (err) {
      tracksError = String(err);
    } finally {
      tracksLoading = false;
    }
  }

  async function openArtistCard(card: HomeCard) {
    activeTab = 'playlist';
    activePlaylist = {
      id: card.id,
      name: card.title,
      description: 'Artist Top Tracks',
      owner: 'Spotify Artist',
      track_count: 0,
      cover_url: card.cover_url,
    };
    tracksLoading = true;
    tracksError = '';
    try {
      const res = await spotifySearch(card.title);
      activeTracks = res.tracks;
      await refreshStats();
    } catch (err) {
      tracksError = String(err);
    } finally {
      tracksLoading = false;
    }
  }

  async function handleHomeCardClick(card: HomeCard, shelfItems?: HomeCard[]) {
    if (card.kind === 'playlist') {
      await openPlaylist({
        id: card.id,
        name: card.title,
        description: card.subtitle,
        owner: 'Spotify',
        track_count: 0,
        cover_url: card.cover_url,
      });
    } else if (card.kind === 'album') {
      await openAlbumCard(card);
    } else if (card.kind === 'artist') {
      await openArtistCard(card);
    } else {
      const targetTrack: SpotifyTrack = {
        id: card.id,
        name: card.title,
        artists: card.subtitle ? card.subtitle.split(',').map((s) => s.trim()).filter(Boolean) : ['Unknown'],
        album_name: '',
        duration_ms: 0,
        cover_url: card.cover_url,
        is_liked: false,
      };
      const contextTracks: SpotifyTrack[] | undefined = shelfItems
        ? shelfItems
            .filter((i) => i.kind === 'track')
            .map((i) => ({
              id: i.id,
              name: i.title,
              artists: i.subtitle ? i.subtitle.split(',').map((s) => s.trim()).filter(Boolean) : ['Unknown'],
              album_name: '',
              duration_ms: 0,
              cover_url: i.cover_url,
              is_liked: false,
            }))
        : undefined;
      await playTrack(targetTrack, contextTracks && contextTracks.length > 1 ? contextTracks : undefined);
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
    const [s, info, stats, status, eqInit] = await Promise.all([
      getSettings(),
      getAppInfo(),
      getCacheStats(),
      spotifyAuthStatus(),
      eqGet(),
    ]);
    settings = s;
    appInfo = info;
    cacheStats = stats;
    auth = status;
    eq = eqInit;
    if (status.logged_in) {
      await syncSpotifyHomeAndPlaylists();
    }

    downloads = await downloadsList();

    if (s.auto_check_updates) {
      checkForUpdates()
        .then((u) => {
          if (u.has_update) availableUpdate = u;
        })
        .catch(() => {});
    }

    // Windows 11 Hardware Media Keys (SMTC via WebView2 MediaSession)
    if (typeof navigator !== 'undefined' && 'mediaSession' in navigator) {
      navigator.mediaSession.setActionHandler('play', async () => {
        playback = await playerTogglePlay();
      });
      navigator.mediaSession.setActionHandler('pause', async () => {
        playback = await playerTogglePlay();
      });
      navigator.mediaSession.setActionHandler('nexttrack', () => {
        handleNext();
      });
      navigator.mediaSession.setActionHandler('previoustrack', () => {
        handlePrev();
      });
    }

    const onKeyDown = async (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if (e.code === 'Space') {
        e.preventDefault();
        playback = await playerTogglePlay();
      } else if (e.altKey && e.key === 'ArrowRight') {
        e.preventDefault();
        await handleNext();
      } else if (e.altKey && e.key === 'ArrowLeft') {
        e.preventDefault();
        await handlePrev();
      } else if (e.key.toLowerCase() === 'l') {
        activeTab = activeTab === 'lyrics' ? 'home' : 'lyrics';
      } else if (e.key.toLowerCase() === 'q') {
        queueOpen = !queueOpen;
      } else if (e.key === '/') {
        e.preventDefault();
        activeTab = 'search';
      }
    };
    window.addEventListener('keydown', onKeyDown);

    pollTimer = setInterval(async () => {
      const st = await playerGetState();
      playback = st;
      if (st.finished && !st.is_loading && !advancing && !playbackError) {
        advancing = true;
        await handleNext();
        advancing = false;
      }
    }, 350);

    keydownCleanup = () => window.removeEventListener('keydown', onKeyDown);
  });

  $effect(() => {
    if (typeof navigator !== 'undefined' && 'mediaSession' in navigator && currentTrack) {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: currentTrack.name,
        artist: currentTrack.artists.join(', '),
        album: currentTrack.album_name,
        artwork: currentTrack.cover_url ? [{ src: currentTrack.cover_url }] : [],
      });
      navigator.mediaSession.playbackState = playback.is_playing ? 'playing' : 'paused';
    }
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
    (keydownCleanup as (() => void) | null)?.();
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
      {#if availableUpdate?.has_update}
        <div class="mb-4 rounded-xl bg-rp-red/20 border border-rp-red/60 px-4 py-2.5 flex flex-wrap items-center justify-between gap-2 text-xs text-white">
          <div>
            <span class="font-bold">Redpotify {availableUpdate.latest_version} is available!</span>
            <span class="text-rp-muted ml-2">Click Update Now to download and install automatically.</span>
          </div>
          <div class="flex items-center gap-2">
            {#if availableUpdate.download_url && availableUpdate.asset_name}
              <button
                type="button"
                disabled={updatingNow}
                onclick={async () => {
                  if (!availableUpdate?.download_url || !availableUpdate?.asset_name) return;
                  updatingNow = true;
                  try {
                    await installUpdate(availableUpdate.download_url, availableUpdate.asset_name);
                  } catch (err) {
                    playbackError = `Update failed: ${String(err)}`;
                    updatingNow = false;
                  }
                }}
                class="px-3.5 py-1.5 rounded-full bg-rp-red hover:bg-rp-redHover font-semibold text-white"
              >
                {updatingNow ? 'Downloading...' : 'Update Now'}
              </button>
            {/if}
            <button type="button" onclick={() => (availableUpdate = null)} class="text-rp-muted hover:text-white px-1">✕</button>
          </div>
        </div>
      {/if}

      {#if playbackError}
        <div class="mb-4 rounded-lg bg-red-950/60 border border-rp-red/60 px-4 py-2.5 text-xs text-red-200 flex items-center justify-between gap-2">
          <span>{playbackError}</span>
          <button type="button" onclick={() => (playbackError = '')} class="text-white font-bold">✕</button>
        </div>
      {/if}

      {#if activeTab === 'home'}
        <HomeView
          proxyMode={settings?.proxy.mode ?? 'system'}
          {auth}
          sections={homeSections}
          {playlists}
          activeTrackId={currentTrack?.id ?? null}
          isPlaying={playback.is_playing}
          loading={homeLoading}
          error={homeError}
          onRefresh={syncSpotifyHomeAndPlaylists}
          onOpenLogin={() => (loginModalOpen = true)}
          onOpenLiked={openLikedSongs}
          onTogglePlay={async () => {
            playback = await playerTogglePlay();
          }}
          onNavigate={(tab) => (activeTab = tab)}
          onCardClick={handleHomeCardClick}
          onTrackContextMenu={openTrackContextMenu}
        />
      {:else if activeTab === 'search'}
        <SearchView
          {auth}
          onPlayTrack={(t) => playTrack(t)}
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
          {downloadedIds}
          {downloadingIds}
          loading={tracksLoading}
          error={tracksError}
          activeTrackId={currentTrack?.id ?? null}
          onPlayTrack={(t) => playTrack(t, activeTracks)}
          onToggleLike={handleToggleLike}
          onDownloadTrack={handleDownloadTrack}
          onContextMenu={openTrackContextMenu}
          onRefresh={openLikedSongs}
        />
      {:else if activeTab === 'playlist' && activePlaylist}
        <PlaylistView
          title={activePlaylist.name}
          subtitle={activePlaylist.owner}
          coverUrl={activePlaylist.cover_url}
          tracks={activeTracks}
          {downloadedIds}
          {downloadingIds}
          loading={tracksLoading}
          error={tracksError}
          activeTrackId={currentTrack?.id ?? null}
          onPlayTrack={(t) => playTrack(t, activeTracks)}
          onToggleLike={handleToggleLike}
          onDownloadTrack={handleDownloadTrack}
          onContextMenu={openTrackContextMenu}
          onRefresh={() => activePlaylist && openPlaylist(activePlaylist)}
        />
      {:else if activeTab === 'lyrics'}
        <LyricsView
          track={currentTrack}
          {lyrics}
          loading={lyricsLoading}
          positionMs={playback.position_ms}
          onSeek={(ms) => playerSeek(ms)}
        />
      {:else if activeTab === 'downloads'}
        <DownloadsView
          {cacheStats}
          {downloads}
          activeTrackId={currentTrack?.id ?? null}
          onPlayOffline={handlePlayOffline}
          onDeleteOffline={handleDeleteOffline}
        />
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

    <QueueDrawer
      open={queueOpen}
      {queue}
      onClose={() => (queueOpen = false)}
      onJump={async (idx) => {
        const reqId = ++playReqId;
        playbackError = '';
        playback = { ...playback, is_loading: true };
        try {
          const t = await queueJump(idx);
          queue = await queueGet();
          if (t && reqId === playReqId) {
            currentTrack = t;
            loadLyricsFor(t);
            playback = await playerGetState();
          }
        } catch (err) {
          if (reqId === playReqId) {
            playback = { ...playback, is_loading: false, is_playing: false };
            playbackError = String(err);
          }
        }
      }}
      onRemove={async (idx) => {
        queue = await queueRemove(idx);
      }}
    />
  </div>

  <PlayerBar
    {currentTrack}
    {playback}
    shuffle={queue.shuffle}
    repeat={queue.repeat}
    lyricsOpen={activeTab === 'lyrics'}
    {queueOpen}
    onTogglePlay={async () => {
      playback = await playerTogglePlay();
    }}
    onNext={handleNext}
    onPrev={handlePrev}
    onSeek={(ms) => playerSeek(ms)}
    onVolume={(v) => {
      playback = { ...playback, volume: v };
      playerSetVolume(v);
    }}
    onToggleShuffle={async () => {
      queue = await queueSetShuffle(!queue.shuffle);
    }}
    onCycleRepeat={async () => {
      const nextRep = await queueCycleRepeat();
      queue = { ...queue, repeat: nextRep };
    }}
    onToggleLike={handleToggleLike}
    onToggleLyrics={() => (activeTab = activeTab === 'lyrics' ? 'home' : 'lyrics')}
    onToggleQueue={() => (queueOpen = !queueOpen)}
    onOpenEq={() => (eqOpen = true)}
    onOpenAltMatch={() => { altMatchTrack = currentTrack; altMatchOpen = true; }}
  />

  <SpotifyLoginModal
    open={loginModalOpen}
    onClose={() => (loginModalOpen = false)}
    onLoggedIn={async (status) => {
      auth = status;
      await syncSpotifyHomeAndPlaylists();
    }}
  />

  <AltMatchModal
    open={altMatchOpen}
    track={altMatchTrack ?? currentTrack}
    onClose={() => (altMatchOpen = false)}
    onSelect={handleSelectAlt}
  />

  <TrackContextMenu
    track={ctxMenu?.track ?? null}
    x={ctxMenu?.x ?? 0}
    y={ctxMenu?.y ?? 0}
    onClose={() => (ctxMenu = null)}
    onPlay={(t) => playTrack(t, activeTracks.length ? activeTracks : undefined)}
    onAddToQueue={handleAddToQueue}
    onToggleLike={handleToggleLike}
    onDownload={handleDownloadTrack}
    onAltMatch={(t) => {
      altMatchTrack = t;
      altMatchOpen = true;
    }}
    onCopyInfo={(t) => {
      navigator.clipboard?.writeText(`${t.artists.join(', ')} - ${t.name}`);
      showToast('Copied track info to clipboard');
    }}
  />

  {#if toastMessage}
    <div class="fixed bottom-24 right-5 z-40 rounded-full bg-rp-red text-white text-xs font-semibold px-4 py-2 shadow-xl">
      {toastMessage}
    </div>
  {/if}

  <EqModal
    open={eqOpen}
    {eq}
    onClose={() => (eqOpen = false)}
    onChange={async (next) => {
      eq = await eqSet(next);
    }}
  />
</div>
