<script lang="ts">
  import { Search } from 'lucide-svelte';

  let query = $state('');
  const genres = ['Pop', 'Hip-Hop', 'Rock', 'Electronic', 'Persian', 'Indie', 'Jazz', 'Classical'];
</script>

<div class="space-y-6 pb-8">
  <div class="relative max-w-xl">
    <Search class="w-5 h-5 text-rp-muted absolute left-3.5 top-1/2 -translate-y-1/2" />
    <input
      type="text"
      bind:value={query}
      placeholder="What do you want to play?"
      class="w-full bg-rp-surface border border-rp-border focus:border-rp-red rounded-full pl-11 pr-4 py-2.5 text-sm text-white placeholder:text-rp-muted outline-none"
    />
  </div>

  {#if query.trim()}
    <div class="rounded-lg bg-rp-surface border border-rp-border p-5 text-sm text-rp-muted">
      Search for <span class="text-white font-semibold">"{query}"</span> will query Spotify metadata + audio sources once Phase 2 & 3 are connected.
    </div>
  {:else}
    <section class="space-y-3">
      <h2 class="text-lg font-bold text-white">Browse Categories</h2>
      <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
        {#each genres as genre}
          <div class="h-24 rounded-lg p-4 bg-gradient-to-br from-rp-red/80 to-rp-surface border border-rp-border font-bold text-white text-base flex items-end cursor-pointer hover:from-rp-red">
            {genre}
          </div>
        {/each}
      </div>
    </section>
  {/if}
</div>
