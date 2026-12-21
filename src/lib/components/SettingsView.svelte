<script lang="ts">
  import { onMount } from 'svelte';
  import { CheckCircle2, AlertCircle, Save, Trash2, Wifi, Sliders, DownloadCloud, RefreshCw, Activity, Wrench, Copy } from 'lucide-svelte';
  import type { AppInfo, AppSettings, AudioToolsStatus, CacheStats, EngineDiagnostic, ProxyTestResult, UpdateInfo } from '../types';
  import {
    checkForUpdates,
    clearCache,
    clearStreamCache,
    diagnoseAudioEngines,
    exportDiagnosticReport,
    getAudioToolsInfo,
    installUpdate,
    repairAudioTools,
    saveSettings,
    testProxyConnection,
  } from '../api';

  interface Props {
    settings: AppSettings;
    appInfo: AppInfo | null;
    cacheStats: CacheStats;
    onSettingsUpdated: (updated: AppSettings) => void;
    onCacheCleared: () => void;
  }

  let { settings, appInfo, cacheStats, onSettingsUpdated, onCacheCleared }: Props = $props();

  let draft: AppSettings = $state({
    proxy: { mode: 'system', protocol: 'socks5', host: '127.0.0.1', port: 10808, username: null, password: null, split_proxy: false, audio_proxy_url: null },
    audio_quality: 'high',
    low_spec_mode: false,
    minimize_to_tray: true,
    cache_limit_mb: 512,
    download_dir: '',
    gapless_playback: true,
    normalize_volume: true,
    auto_check_updates: true,
    spotify_endpoints: { totp_secret: '', totp_version: 5, pathfinder_home_hash: '', market: 'US' },
  });
  let saving = $state(false);
  let saveMessage = $state('');
  let testing = $state(false);
  let testSecondsLeft = $state(20);
  let testTarget = $state('https://www.youtube.com');
  let testResult: ProxyTestResult | null = $state(null);
  let checkingUpdate = $state(false);
  let installingUpdate = $state(false);
  let updateInfo: UpdateInfo | null = $state(null);
  let updateError = $state('');
  let runningDiag = $state(false);
  let repairingTools = $state(false);
  let toolsStatus: AudioToolsStatus | null = $state(null);
  let diagResults: EngineDiagnostic[] = $state([]);
  let reportCopyMsg = $state('');
  let streamCacheMessage = $state('');

  $effect(() => {
    draft = JSON.parse(JSON.stringify(settings));
  });

  onMount(async () => {
    try {
      toolsStatus = await getAudioToolsInfo();
    } catch {
      toolsStatus = null;
    }
  });

  async function handleSave() {
    saving = true;
    saveMessage = '';
    try {
      const updated = await saveSettings(draft);
      onSettingsUpdated(updated);
      toolsStatus = await getAudioToolsInfo();
      saveMessage = 'Settings saved to local SQLite database.';
    } catch (err) {
      saveMessage = `Failed to save: ${String(err)}`;
    } finally {
      saving = false;
    }
  }

  async function handleTestProxy() {
    testing = true;
    testSecondsLeft = 20;
    testResult = null;
    const countdown = setInterval(() => {
      testSecondsLeft = Math.max(0, testSecondsLeft - 1);
    }, 1000);
    let timeoutHandle: ReturnType<typeof setTimeout> | null = null;
    try {
      const updated = await saveSettings(draft);
      onSettingsUpdated(updated);
      toolsStatus = await getAudioToolsInfo();
      const timeoutPromise = new Promise<ProxyTestResult>((resolve) => {
        timeoutHandle = setTimeout(() => {
          resolve({
            ok: false,
            target: testTarget,
            status_code: null,
            latency_ms: 20000,
            message: 'Connection timed out after 20 seconds. Check your proxy host/port or VPN.',
          });
        }, 21000);
      });
      testResult = await Promise.race([testProxyConnection(testTarget), timeoutPromise]);
    } catch (err) {
      testResult = {
        ok: false,
        target: testTarget,
        status_code: null,
        latency_ms: 0,
        message: String(err),
      };
    } finally {
      clearInterval(countdown);
      if (timeoutHandle) clearTimeout(timeoutHandle);
      testing = false;
    }
  }

  async function handleCheckUpdate() {
    checkingUpdate = true;
    updateError = '';
    try {
      updateInfo = await checkForUpdates();
    } catch (err) {
      updateError = String(err);
    } finally {
      checkingUpdate = false;
    }
  }

  async function handleInstallUpdate() {
    if (!updateInfo?.download_url || !updateInfo?.asset_name) return;
    installingUpdate = true;
    updateError = '';
    try {
      await installUpdate(updateInfo.download_url, updateInfo.asset_name);
    } catch (err) {
      updateError = String(err);
      installingUpdate = false;
    }
  }

  async function handleClearCache() {
    await clearCache();
    onCacheCleared();
  }

  async function handleClearStreamCache() {
    const count = await clearStreamCache();
    streamCacheMessage = `Cleared ${count} cached audio file(s).`;
  }

  async function handleRepairTools() {
    repairingTools = true;
    reportCopyMsg = '';
    try {
      const updated = await saveSettings(draft);
      onSettingsUpdated(updated);
      toolsStatus = await repairAudioTools();
      reportCopyMsg = 'Audio tools check & installation finished.';
    } catch (err) {
      reportCopyMsg = `Tool repair error: ${String(err)}`;
    } finally {
      repairingTools = false;
    }
  }

  async function handleRunDiagnostics() {
    runningDiag = true;
    diagResults = [];
    reportCopyMsg = '';
    try {
      const updated = await saveSettings(draft);
      onSettingsUpdated(updated);
      toolsStatus = await getAudioToolsInfo();
      diagResults = await diagnoseAudioEngines();
    } finally {
      runningDiag = false;
    }
  }

  async function handleCopyDiagnosticReport() {
    try {
      const report = await exportDiagnosticReport(diagResults);
      await navigator.clipboard.writeText(report);
      reportCopyMsg = 'Full diagnostic report copied to clipboard! Paste it to share.';
    } catch (err) {
      reportCopyMsg = `Could not copy report: ${String(err)}`;
    }
  }
</script>

<div class="max-w-3xl space-y-6 pb-10">
  <div class="flex items-center justify-between">
    <div>
      <h1 class="text-2xl font-bold text-white">Settings</h1>
      <p class="text-sm text-rp-muted mt-0.5">Proxy, Spotify internal API config, audio & low-spec mode</p>
    </div>
    <button
      type="button"
      onclick={handleSave}
      disabled={saving}
      class="inline-flex items-center gap-2 px-4 py-2 rounded-full bg-rp-red hover:bg-rp-redHover disabled:opacity-60 text-sm font-semibold text-white"
    >
      <Save class="w-4 h-4" />
      {saving ? 'Saving...' : 'Save Changes'}
    </button>
  </div>

  {#if saveMessage}
    <div class="rounded-lg bg-rp-surface border border-rp-red/40 px-4 py-2.5 text-xs text-white">
      {saveMessage}
    </div>
  {/if}

  <!-- Proxy Section -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <div class="flex items-center gap-2">
      <Wifi class="w-5 h-5 text-rp-red" />
      <h2 class="text-base font-bold text-white">Network & Proxy</h2>
    </div>

    <div class="grid grid-cols-3 gap-2">
      {#each [
        { id: 'system', label: 'System Proxy' },
        { id: 'manual', label: 'Manual Proxy' },
        { id: 'none', label: 'Direct (No Proxy)' },
      ] as opt}
        <button
          type="button"
          onclick={() => (draft.proxy.mode = opt.id as AppSettings['proxy']['mode'])}
          class="py-2 px-3 rounded-lg text-xs font-semibold border transition-colors
            {draft.proxy.mode === opt.id
              ? 'bg-rp-red border-rp-red text-white'
              : 'bg-rp-base border-rp-border text-rp-muted hover:text-white'}"
        >
          {opt.label}
        </button>
      {/each}
    </div>

    {#if draft.proxy.mode === 'manual'}
      <div class="grid grid-cols-1 sm:grid-cols-3 gap-3 pt-1">
        <label class="block space-y-1">
          <span class="text-xs text-rp-muted">Protocol</span>
          <select
            bind:value={draft.proxy.protocol}
            class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
          >
            <option value="socks5">SOCKS5 (V2Ray / Clash)</option>
            <option value="http">HTTP (V2Ray HTTP port)</option>
            <option value="https">HTTPS</option>
          </select>
        </label>

        <label class="block space-y-1">
          <span class="text-xs text-rp-muted">Host</span>
          <input
            type="text"
            bind:value={draft.proxy.host}
            class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
          />
        </label>

        <label class="block space-y-1">
          <span class="text-xs text-rp-muted">Port</span>
          <input
            type="number"
            bind:value={draft.proxy.port}
            min="1"
            max="65535"
            class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
          />
        </label>
      </div>

      <label class="flex items-center gap-2.5 pt-1 cursor-pointer">
        <input type="checkbox" bind:checked={draft.proxy.split_proxy} class="accent-rp-red w-4 h-4" />
        <span class="text-xs text-white">Enable Split Proxy (separate proxy URL for audio sources)</span>
      </label>

      {#if draft.proxy.split_proxy}
        <label class="block space-y-1">
          <span class="text-xs text-rp-muted">Audio Source Proxy URL (empty = direct without V2Ray)</span>
          <input
            type="text"
            value={draft.proxy.audio_proxy_url ?? ''}
            oninput={(e) => (draft.proxy.audio_proxy_url = e.currentTarget.value.trim() || null)}
            placeholder="socks5h://127.0.0.1:10808"
            class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
          />
        </label>
        {#if !draft.proxy.audio_proxy_url}
          <div class="rounded-lg bg-amber-950/40 border border-amber-600/50 px-3 py-2 text-xs text-amber-200 flex items-center justify-between gap-2">
            <span>Split Proxy is empty — YouTube / yt-dlp will bypass your V2Ray port and connect DIRECTLY. Uncheck Split Proxy unless V2Ray TUN mode is active.</span>
            <button
              type="button"
              onclick={() => (draft.proxy.split_proxy = false)}
              class="shrink-0 px-2.5 py-1 rounded bg-amber-500/20 hover:bg-amber-500/30 text-amber-100 font-semibold"
            >
              Use Main Proxy
            </button>
          </div>
        {/if}
      {/if}
    {/if}

    <div class="pt-2 border-t border-rp-border flex flex-wrap items-center gap-2">
      <input
        type="text"
        bind:value={testTarget}
        class="flex-1 min-w-[200px] bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-xs text-white outline-none focus:border-rp-red"
      />
      <button
        type="button"
        onclick={handleTestProxy}
        disabled={testing}
        class="px-4 py-2 rounded-lg bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white disabled:opacity-50"
      >
        {testing ? `Testing... (${testSecondsLeft}s)` : 'Test Connection'}
      </button>
    </div>

    {#if testResult}
      <div
        class="rounded-lg p-3 border text-xs flex items-start gap-2.5
          {testResult.ok ? 'bg-emerald-950/40 border-emerald-700/50 text-emerald-200' : 'bg-red-950/50 border-rp-red/60 text-red-200'}"
      >
        {#if testResult.ok}
          <CheckCircle2 class="w-4 h-4 shrink-0 mt-0.5 text-emerald-400" />
        {:else}
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5 text-rp-red" />
        {/if}
        <div>
          <div class="font-semibold">
            {testResult.ok ? `Connected (${testResult.status_code}) in ${testResult.latency_ms} ms` : 'Connection Failed'}
          </div>
          <div class="opacity-90 mt-0.5">{testResult.message}</div>
        </div>
      </div>
    {/if}
  </section>

  <!-- Audio Engine Diagnostics & Managed Tools -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <Activity class="w-5 h-5 text-rp-red" />
        <h2 class="text-base font-bold text-white">Audio Tools & Sources Diagnostics</h2>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          onclick={handleRepairTools}
          disabled={repairingTools || runningDiag}
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border disabled:opacity-60 text-xs font-semibold text-white"
        >
          <Wrench class="w-3.5 h-3.5 text-rp-red {repairingTools ? 'animate-spin' : ''}" />
          {repairingTools ? 'Installing FFmpeg/Tools...' : 'Install / Repair Audio Tools'}
        </button>
        <button
          type="button"
          onclick={handleRunDiagnostics}
          disabled={runningDiag || repairingTools}
          class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full bg-rp-red hover:bg-rp-redHover disabled:opacity-60 text-xs font-semibold text-white"
        >
          <RefreshCw class="w-3.5 h-3.5 {runningDiag ? 'animate-spin' : ''}" />
          {runningDiag ? 'Benchmarking Stream...' : 'Run Speed Test'}
        </button>
        <button
          type="button"
          onclick={handleCopyDiagnosticReport}
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
        >
          <Copy class="w-3.5 h-3.5 text-rp-red" />
          Copy Report
        </button>
      </div>
    </div>
    <p class="text-xs text-rp-muted">
      Verifies the single fast live streaming engine (<span class="text-white font-mono">yt-dlp</span> + <span class="text-white font-mono">deno</span> + <span class="text-white font-mono">ffmpeg</span>), YouTube cookies, and measures Time-to-First-Audio over your V2Ray/proxy.
    </p>

    {#if toolsStatus}
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-2 text-xs">
        <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2 flex items-center gap-2">
          <span class="w-2 h-2 rounded-full shrink-0 {toolsStatus.ytdlp_ready ? 'bg-emerald-400' : 'bg-rp-red'}"></span>
          <div class="min-w-0"><span class="font-semibold text-white">yt-dlp:</span> <span class="text-rp-muted truncate">{toolsStatus.ytdlp_detail}</span></div>
        </div>
        <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2 flex items-center gap-2">
          <span class="w-2 h-2 rounded-full shrink-0 {toolsStatus.deno_ready ? 'bg-emerald-400' : 'bg-rp-red'}"></span>
          <div class="min-w-0"><span class="font-semibold text-white">Deno JS:</span> <span class="text-rp-muted truncate">{toolsStatus.deno_detail}</span></div>
        </div>
        <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2 flex items-center gap-2">
          <span class="w-2 h-2 rounded-full shrink-0 {toolsStatus.ffmpeg_ready ? 'bg-emerald-400' : 'bg-amber-400'}"></span>
          <div class="min-w-0"><span class="font-semibold text-white">FFmpeg:</span> <span class="text-rp-muted truncate">{toolsStatus.ffmpeg_detail}</span></div>
        </div>
        <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2 flex items-center gap-2">
          <span class="w-2 h-2 rounded-full shrink-0 {toolsStatus.cookies_found ? 'bg-emerald-400' : 'bg-rp-muted'}"></span>
          <div class="min-w-0"><span class="font-semibold text-white">YT Cookies:</span> <span class="text-rp-muted truncate">{toolsStatus.cookies_detail}</span></div>
        </div>
        <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2 sm:col-span-2">
          <span class="font-semibold text-white">Effective CLI Proxy:</span> <span class="font-mono text-rp-muted">{toolsStatus.effective_proxy}</span>
        </div>
      </div>
    {/if}

    {#if reportCopyMsg}
      <div class="rounded-lg bg-rp-base border border-rp-red/40 px-3 py-2 text-xs text-emerald-200">{reportCopyMsg}</div>
    {/if}

    {#if diagResults.length > 0}
      <div class="space-y-2">
        {#each diagResults as res}
          <div class="rounded-lg px-3 py-2 border text-xs flex items-center justify-between gap-3 {res.ok ? 'bg-emerald-950/30 border-emerald-700/50 text-emerald-200' : 'bg-red-950/40 border-rp-red/50 text-red-200'}">
            <div class="flex items-center gap-2 min-w-0">
              {#if res.ok}
                <CheckCircle2 class="w-4 h-4 shrink-0 text-emerald-400" />
              {:else}
                <AlertCircle class="w-4 h-4 shrink-0 text-rp-red" />
              {/if}
              <span class="font-semibold text-white shrink-0">{res.engine}</span>
              <span class="opacity-85 truncate" title={res.detail}>{res.detail}</span>
            </div>
            <span class="font-mono opacity-75 shrink-0">{res.latency_ms} ms</span>
          </div>
        {/each}
      </div>
    {/if}
  </section>

  <!-- Updatable Spotify TOTP / Pathfinder Config -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <div class="flex items-center gap-2">
      <Sliders class="w-5 h-5 text-rp-red" />
      <h2 class="text-base font-bold text-white">Spotify Internal API Config (No Rebuild Needed)</h2>
    </div>
    <p class="text-xs text-rp-muted">
      If Spotify rotates its Web Player TOTP secret or Pathfinder GraphQL hash, update them here and click Save Changes.
    </p>
    <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
      <label class="block space-y-1 sm:col-span-2">
        <span class="text-xs text-rp-muted">TOTP Secret</span>
        <input
          type="text"
          bind:value={draft.spotify_endpoints.totp_secret}
          class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-xs font-mono text-white outline-none focus:border-rp-red"
        />
      </label>
      <label class="block space-y-1">
        <span class="text-xs text-rp-muted">TOTP Version</span>
        <input
          type="number"
          bind:value={draft.spotify_endpoints.totp_version}
          class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-xs font-mono text-white outline-none focus:border-rp-red"
        />
      </label>
    </div>
    <label class="block space-y-1">
      <span class="text-xs text-rp-muted">Pathfinder Home SHA-256 Hash</span>
      <input
        type="text"
        bind:value={draft.spotify_endpoints.pathfinder_home_hash}
        class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-xs font-mono text-white outline-none focus:border-rp-red"
      />
    </label>
  </section>

  <!-- Performance & Playback -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <h2 class="text-base font-bold text-white">Playback & Old-Laptop Performance</h2>
    <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
      <label class="block space-y-1">
        <span class="text-xs text-rp-muted">Preferred Audio Quality</span>
        <select
          bind:value={draft.audio_quality}
          class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
        >
          <option value="low">Low (96 kbps · Data Saver)</option>
          <option value="medium">Medium (160 kbps)</option>
          <option value="high">High (256–320 kbps)</option>
          <option value="lossless">Lossless (FLAC if available)</option>
        </select>
      </label>

      <label class="block space-y-1">
        <span class="text-xs text-rp-muted">Cache Limit (MB)</span>
        <input
          type="number"
          bind:value={draft.cache_limit_mb}
          min="64"
          max="10240"
          class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-sm text-white outline-none focus:border-rp-red"
        />
      </label>
    </div>

    <div class="space-y-2.5 pt-1">
      <label class="flex items-center justify-between cursor-pointer">
        <div>
          <div class="text-sm font-medium text-white">Pre-cache Next Track in Queue</div>
          <div class="text-xs text-rp-muted">Quietly pre-downloads the upcoming track in background for instant 0ms skip</div>
        </div>
        <input type="checkbox" bind:checked={draft.gapless_playback} class="accent-rp-red w-4 h-4" />
      </label>

      <label class="flex items-center justify-between cursor-pointer">
        <div>
          <div class="text-sm font-medium text-white">Low-Spec Mode</div>
          <div class="text-xs text-rp-muted">Disables animations & reduces GPU/RAM usage</div>
        </div>
        <input type="checkbox" bind:checked={draft.low_spec_mode} class="accent-rp-red w-4 h-4" />
      </label>
    </div>
  </section>

  <!-- Download Directory & Shortcuts -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <h2 class="text-base font-bold text-white">Downloads & Keyboard Shortcuts</h2>
    <label class="block space-y-1">
      <span class="text-xs text-rp-muted">Offline Download Directory</span>
      <input
        type="text"
        bind:value={draft.download_dir}
        placeholder="C:\Users\You\Music\Redpotify"
        class="w-full bg-rp-base border border-rp-border rounded-lg px-3 py-2 text-xs font-mono text-white outline-none focus:border-rp-red"
      />
    </label>
    <div class="grid grid-cols-2 sm:grid-cols-3 gap-2 text-xs pt-1">
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">Space</span> · Play / Pause</div>
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">Alt + ←/→</span> · Prev / Next</div>
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">L</span> · Toggle Lyrics</div>
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">Q</span> · Toggle Queue</div>
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">/</span> · Search</div>
      <div class="rounded-lg bg-rp-base border border-rp-border px-3 py-2"><span class="text-rp-red font-mono">Right-Click</span> · Track Menu</div>
    </div>
  </section>

  <!-- Software Updates -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 space-y-4">
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        <DownloadCloud class="w-5 h-5 text-rp-red" />
        <h2 class="text-base font-bold text-white">Software Updates</h2>
      </div>
      <button
        type="button"
        onclick={handleCheckUpdate}
        disabled={checkingUpdate}
        class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
      >
        <RefreshCw class="w-3.5 h-3.5 {checkingUpdate ? 'animate-spin' : ''}" />
        {checkingUpdate ? 'Checking...' : 'Check for Updates'}
      </button>
    </div>

    <label class="flex items-center justify-between cursor-pointer">
      <div>
        <div class="text-sm font-medium text-white">Auto-check for updates on startup</div>
        <div class="text-xs text-rp-muted">Automatically notify you when a new Redpotify release is published on GitHub</div>
      </div>
      <input type="checkbox" bind:checked={draft.auto_check_updates} class="accent-rp-red w-4 h-4" />
    </label>

    {#if updateError}
      <div class="rounded-lg bg-red-950/50 border border-rp-red/60 p-3 text-xs text-red-200">{updateError}</div>
    {/if}

    {#if updateInfo}
      {#if updateInfo.has_update}
        <div class="rounded-lg bg-rp-red/15 border border-rp-red/50 p-4 flex flex-wrap items-center justify-between gap-3">
          <div>
            <div class="text-sm font-bold text-white">New version available: {updateInfo.latest_version}</div>
            <div class="text-xs text-rp-muted">Current version: v{updateInfo.current_version}</div>
          </div>
          {#if updateInfo.download_url && updateInfo.asset_name}
            <button
              type="button"
              onclick={handleInstallUpdate}
              disabled={installingUpdate}
              class="px-4 py-2 rounded-full bg-rp-red hover:bg-rp-redHover disabled:opacity-60 text-xs font-semibold text-white"
            >
              {installingUpdate ? 'Downloading Installer...' : 'Download & Install Update'}
            </button>
          {/if}
        </div>
      {:else}
        <div class="rounded-lg bg-emerald-950/40 border border-emerald-700/50 p-3 text-xs text-emerald-200">
          You are on the latest version (v{updateInfo.current_version}).
        </div>
      {/if}
    {/if}
  </section>

  <!-- Storage & App Info -->
  <section class="rounded-xl bg-rp-surface border border-rp-border p-5 flex flex-wrap items-center justify-between gap-4">
    <div class="text-xs text-rp-muted space-y-1">
      {#if appInfo}
        <div class="text-sm font-semibold text-white">{appInfo.name} v{appInfo.version} ({appInfo.os}/{appInfo.arch})</div>
        <div class="truncate max-w-md">Data Dir: {appInfo.data_dir}</div>
      {/if}
      <div>Cached Tracks: {cacheStats.cached_tracks} · DB: {(cacheStats.db_size_bytes / 1024).toFixed(1)} KB</div>
    </div>
    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={handleClearStreamCache}
        class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
      >
        <Trash2 class="w-4 h-4 text-rp-red" />
        Clear Stream Cache
      </button>
      <button
        type="button"
        onclick={handleClearCache}
        class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
      >
        <Trash2 class="w-4 h-4 text-rp-red" />
        Clear Metadata Cache
      </button>
    </div>
    {#if streamCacheMessage}
      <div class="w-full text-xs text-emerald-300">{streamCacheMessage}</div>
    {/if}
  </section>
</div>
