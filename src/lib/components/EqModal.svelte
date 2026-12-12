<script lang="ts">
  import { X, Sliders } from 'lucide-svelte';
  import type { EqSettings } from '../types';

  interface Props {
    open: boolean;
    eq: EqSettings;
    onClose: () => void;
    onChange: (next: EqSettings) => void;
  }

  let { open, eq, onClose, onChange }: Props = $props();

  const presets: { name: string; bass: number; mid: number; treble: number }[] = [
    { name: 'Flat', bass: 0, mid: 0, treble: 0 },
    { name: 'Bass Boost', bass: 6, mid: 0, treble: 1 },
    { name: 'Vocal', bass: -2, mid: 4.5, treble: 2 },
    { name: 'Rock', bass: 4, mid: -1, treble: 4 },
    { name: 'Electronic', bass: 5.5, mid: 1, treble: 4.5 },
  ];

  function apply(partial: Partial<EqSettings>) {
    onChange({ ...eq, ...partial });
  }
</script>

{#if open}
  <div class="fixed inset-0 z-50 bg-black/75 flex items-center justify-center p-4">
    <div class="w-full max-w-md rounded-2xl bg-rp-surface border border-rp-border p-5 space-y-4 shadow-2xl">
      <div class="flex items-center justify-between">
        <div class="flex items-center gap-2">
          <Sliders class="w-5 h-5 text-rp-red" />
          <h2 class="text-base font-bold text-white">3-Band Equalizer</h2>
        </div>
        <button type="button" onclick={onClose} class="p-1 text-rp-muted hover:text-white">
          <X class="w-5 h-5" />
        </button>
      </div>

      <label class="flex items-center justify-between cursor-pointer">
        <span class="text-sm font-medium text-white">Enable Equalizer</span>
        <input
          type="checkbox"
          checked={eq.enabled}
          onchange={(e) => apply({ enabled: e.currentTarget.checked })}
          class="accent-rp-red w-4 h-4"
        />
      </label>

      <div class="flex flex-wrap gap-1.5">
        {#each presets as p}
          <button
            type="button"
            onclick={() => apply({ enabled: true, bass_db: p.bass, mid_db: p.mid, treble_db: p.treble })}
            class="px-3 py-1 rounded-full bg-rp-base hover:bg-rp-surfaceHover border border-rp-border text-xs text-white"
          >
            {p.name}
          </button>
        {/each}
      </div>

      <div class="space-y-3 pt-1">
        <label class="block space-y-1">
          <div class="flex justify-between text-xs"><span class="text-rp-muted">Bass</span><span class="text-white font-mono">{eq.bass_db.toFixed(1)} dB</span></div>
          <input type="range" min="-12" max="12" step="0.5" value={eq.bass_db} oninput={(e) => apply({ bass_db: Number(e.currentTarget.value) })} class="w-full accent-rp-red" />
        </label>
        <label class="block space-y-1">
          <div class="flex justify-between text-xs"><span class="text-rp-muted">Mid</span><span class="text-white font-mono">{eq.mid_db.toFixed(1)} dB</span></div>
          <input type="range" min="-12" max="12" step="0.5" value={eq.mid_db} oninput={(e) => apply({ mid_db: Number(e.currentTarget.value) })} class="w-full accent-rp-red" />
        </label>
        <label class="block space-y-1">
          <div class="flex justify-between text-xs"><span class="text-rp-muted">Treble</span><span class="text-white font-mono">{eq.treble_db.toFixed(1)} dB</span></div>
          <input type="range" min="-12" max="12" step="0.5" value={eq.treble_db} oninput={(e) => apply({ treble_db: Number(e.currentTarget.value) })} class="w-full accent-rp-red" />
        </label>
      </div>
    </div>
  </div>
{/if}
