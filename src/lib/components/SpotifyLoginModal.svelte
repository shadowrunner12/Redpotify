<script lang="ts">
  import { X, ExternalLink, KeyRound, AlertCircle } from 'lucide-svelte';
  import { openSpotifyLoginWindow, spotifyLoginWithCookie } from '../api';
  import type { SpotifyAuthStatus } from '../types';

  interface Props {
    open: boolean;
    onClose: () => void;
    onLoggedIn: (status: SpotifyAuthStatus) => void;
  }

  let { open, onClose, onLoggedIn }: Props = $props();

  let spDcInput = $state('');
  let loading = $state(false);
  let errorMsg = $state('');

  async function handleOpenWebView() {
    errorMsg = '';
    try {
      await openSpotifyLoginWindow();
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleCookieLogin() {
    if (!spDcInput.trim()) {
      errorMsg = 'Please paste your sp_dc cookie value first.';
      return;
    }
    loading = true;
    errorMsg = '';
    try {
      const status = await spotifyLoginWithCookie(spDcInput);
      spDcInput = '';
      onLoggedIn(status);
      onClose();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      loading = false;
    }
  }
</script>

{#if open}
  <div class="fixed inset-0 z-50 bg-black/80 flex items-center justify-center p-4">
    <div class="w-full max-w-lg rounded-2xl bg-rp-surface border border-rp-border p-6 space-y-5 shadow-2xl">
      <div class="flex items-center justify-between">
        <div class="flex items-center gap-3">
          <img src="/logo.svg" alt="Redpotify" class="w-8 h-8" />
          <div>
            <h2 class="text-lg font-bold text-white">Connect Spotify Account</h2>
            <p class="text-xs text-rp-muted">Sync your playlists, Home feed & Liked Songs (Free account supported)</p>
          </div>
        </div>
        <button type="button" onclick={onClose} class="p-1.5 rounded-lg text-rp-muted hover:text-white hover:bg-rp-surfaceHover">
          <X class="w-5 h-5" />
        </button>
      </div>

      <div class="rounded-xl bg-rp-base border border-rp-border p-4 space-y-3">
        <div class="text-xs font-semibold text-white">Step 1 — Sign in to Spotify Web Player</div>
        <p class="text-xs text-rp-muted leading-relaxed">
          Open Spotify in the built-in window (or your browser) with your proxy active, sign in to your free account, then copy the <code class="text-white">sp_dc</code> cookie from DevTools (Application → Cookies → open.spotify.com).
        </p>
        <button
          type="button"
          onclick={handleOpenWebView}
          class="inline-flex items-center gap-2 px-4 py-2 rounded-lg bg-rp-surface hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
        >
          <ExternalLink class="w-4 h-4 text-rp-red" />
          Open Spotify Login Window
        </button>
      </div>

      <div class="space-y-2">
        <label class="block text-xs font-semibold text-white" for="spdc-input">
          Step 2 — Paste your <code class="text-rp-red">sp_dc</code> cookie
        </label>
        <div class="relative">
          <KeyRound class="w-4 h-4 text-rp-muted absolute left-3 top-3" />
          <textarea
            id="spdc-input"
            rows="3"
            bind:value={spDcInput}
            placeholder="AQB... (paste sp_dc value here)"
            class="w-full bg-rp-base border border-rp-border focus:border-rp-red rounded-xl pl-9 pr-3 py-2.5 text-xs text-white placeholder:text-rp-muted outline-none font-mono"
          ></textarea>
        </div>
      </div>

      {#if errorMsg}
        <div class="rounded-lg bg-red-950/60 border border-rp-red/60 p-3 text-xs text-red-200 flex items-start gap-2">
          <AlertCircle class="w-4 h-4 text-rp-red shrink-0 mt-0.5" />
          <span>{errorMsg}</span>
        </div>
      {/if}

      <div class="flex items-center justify-end gap-2 pt-1">
        <button
          type="button"
          onclick={onClose}
          class="px-4 py-2 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={handleCookieLogin}
          disabled={loading}
          class="px-5 py-2 rounded-full bg-rp-red hover:bg-rp-redHover disabled:opacity-60 text-xs font-semibold text-white"
        >
          {loading ? 'Connecting...' : 'Connect Account'}
        </button>
      </div>
    </div>
  </div>
{/if}
