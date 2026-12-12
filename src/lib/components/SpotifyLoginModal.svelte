<script lang="ts">
  import { onDestroy } from 'svelte';
  import { X, ExternalLink, KeyRound, AlertCircle, Loader2, ChevronDown } from 'lucide-svelte';
  import {
    closeSpotifyLoginWindow,
    openSpotifyLoginWindow,
    spotifyLoginWithCookie,
    spotifyTryCaptureLoginCookie,
  } from '../api';
  import type { SpotifyAuthStatus } from '../types';

  interface Props {
    open: boolean;
    onClose: () => void;
    onLoggedIn: (status: SpotifyAuthStatus) => void;
  }

  let { open, onClose, onLoggedIn }: Props = $props();

  let spDcInput = $state('');
  let loading = $state(false);
  let waitingForWebView = $state(false);
  let showManual = $state(false);
  let errorMsg = $state('');
  let pollId: ReturnType<typeof setInterval> | null = null;

  function stopPolling() {
    if (pollId) {
      clearInterval(pollId);
      pollId = null;
    }
    waitingForWebView = false;
  }

  async function handleOpenWebView() {
    errorMsg = '';
    try {
      await openSpotifyLoginWindow();
      waitingForWebView = true;
      stopPolling();
      waitingForWebView = true;
      pollId = setInterval(async () => {
        try {
          const captured = await spotifyTryCaptureLoginCookie();
          if (captured && captured.logged_in) {
            stopPolling();
            onLoggedIn(captured);
            onClose();
          }
        } catch (err) {
          // Keep waiting unless fatal auth error after cookie found
          const msg = String(err);
          if (msg.includes('Spotify')) {
            errorMsg = msg;
            stopPolling();
          }
        }
      }, 2000);
    } catch (err) {
      errorMsg = String(err);
      stopPolling();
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
      stopPolling();
      await closeSpotifyLoginWindow();
      onLoggedIn(status);
      onClose();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      loading = false;
    }
  }

  function handleClose() {
    stopPolling();
    closeSpotifyLoginWindow();
    onClose();
  }

  onDestroy(() => {
    stopPolling();
  });
</script>

{#if open}
  <div class="fixed inset-0 z-50 bg-black/80 flex items-center justify-center p-4">
    <div class="w-full max-w-lg rounded-2xl bg-rp-surface border border-rp-border p-6 space-y-5 shadow-2xl">
      <div class="flex items-center justify-between">
        <div class="flex items-center gap-3">
          <img src="/logo.svg" alt="Redpotify" class="w-8 h-8" />
          <div>
            <h2 class="text-lg font-bold text-white">Connect Spotify Account</h2>
            <p class="text-xs text-rp-muted">Automatic cookie detection — just sign in and wait 2 seconds</p>
          </div>
        </div>
        <button type="button" onclick={handleClose} class="p-1.5 rounded-lg text-rp-muted hover:text-white hover:bg-rp-surfaceHover">
          <X class="w-5 h-5" />
        </button>
      </div>

      <div class="rounded-xl bg-rp-base border border-rp-border p-4 space-y-3">
        <div class="text-sm font-semibold text-white">One-Click Automatic Login</div>
        <p class="text-xs text-rp-muted leading-relaxed">
          Click below to open Spotify inside Redpotify (uses your active Proxy settings). Once you log in, Redpotify automatically captures your session cookie and closes the login window.
        </p>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onclick={handleOpenWebView}
            class="inline-flex items-center gap-2 px-5 py-2.5 rounded-full bg-rp-red hover:bg-rp-redHover text-xs font-semibold text-white"
          >
            {#if waitingForWebView}
              <Loader2 class="w-4 h-4 animate-spin" />
              Waiting for Spotify Login...
            {:else}
              <ExternalLink class="w-4 h-4" />
              Sign in with Spotify
            {/if}
          </button>

          {#if waitingForWebView}
            <button
              type="button"
              onclick={() => { stopPolling(); closeSpotifyLoginWindow(); }}
              class="px-3.5 py-2 rounded-full bg-rp-surface border border-rp-border text-xs text-rp-muted hover:text-white"
            >
              Close Login Window
            </button>
          {/if}
        </div>
      </div>

      <!-- Collapsible Manual Fallback -->
      <div class="border-t border-rp-border pt-3">
        <button
          type="button"
          onclick={() => (showManual = !showManual)}
          class="flex items-center gap-1.5 text-xs text-rp-muted hover:text-white"
        >
          <ChevronDown class="w-4 h-4 transition-transform {showManual ? 'rotate-180' : ''}" />
          Manual sp_dc cookie login (optional fallback)
        </button>

        {#if showManual}
          <div class="mt-3 space-y-2.5">
            <div class="relative">
              <KeyRound class="w-4 h-4 text-rp-muted absolute left-3 top-3" />
              <textarea
                rows="2"
                bind:value={spDcInput}
                placeholder="AQB... (paste sp_dc cookie value)"
                class="w-full bg-rp-base border border-rp-border focus:border-rp-red rounded-xl pl-9 pr-3 py-2 text-xs text-white placeholder:text-rp-muted outline-none font-mono"
              ></textarea>
            </div>
            <button
              type="button"
              onclick={handleCookieLogin}
              disabled={loading}
              class="px-4 py-2 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs font-semibold text-white"
            >
              {loading ? 'Connecting...' : 'Connect with Cookie'}
            </button>
          </div>
        {/if}
      </div>

      {#if errorMsg}
        <div class="rounded-lg bg-red-950/60 border border-rp-red/60 p-3 text-xs text-red-200 flex items-start gap-2">
          <AlertCircle class="w-4 h-4 text-rp-red shrink-0 mt-0.5" />
          <span>{errorMsg}</span>
        </div>
      {/if}
    </div>
  </div>
{/if}
