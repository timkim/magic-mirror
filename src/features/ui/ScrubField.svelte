<script lang="ts">
  // A number setting as an icon and a field, like MagicaVoxel's camera panel. Drag the icon left
  // or right to change the value (Shift: finer); type in the field for an exact one.
  import type { Component } from 'svelte';
  import type { App } from '../../app';
  import { settingStore } from '../../ui/stores';

  let { app, key, icon: Icon, glyph, label, index }: { app: App; key: string; icon?: Component; glyph?: string; label: string; index?: number } = $props();
  const s = app.settings;
  const value = settingStore<number | [number, number, number]>(s, key);
  const def = s.def(key)!;
  const step = 'step' in def && def.step ? def.step : 1;
  const min = 'min' in def ? def.min : undefined, max = 'max' in def ? def.max : undefined;

  let current = $derived(index === undefined ? ($value as number) : ($value as number[])[index]);
  const round = (n: number) => Math.round(n / step) * step;
  const clamp = (n: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, n));

  function put(n: number, snap = true) {
    if (!Number.isFinite(n)) return;
    n = clamp(snap ? round(n) : n);
    if (index === undefined) $value = n;
    else {
      const v = [...($value as number[])] as [number, number, number];
      v[index] = n;
      $value = v;
    }
  }

  let drag: { x: number; start: number } | null = null;
  function down(e: PointerEvent) {
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag = { x: e.clientX, start: current };
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    // About one step per pixel, more for big ranges.
    const span = max !== undefined && min !== undefined ? (max - min) / 400 : step;
    put(drag.start + (e.clientX - drag.x) * Math.max(step, span) * (e.shiftKey ? 0.1 : 1));
  }
</script>

<div class="flex h-7 min-w-0 items-center rounded-md border border-input bg-secondary/60 focus-within:ring-2 focus-within:ring-ring/50">
  <!-- A plain title rather than a tooltip, so nothing pops over the bar while dragging. -->
  <span
    class="grid h-full w-7 shrink-0 cursor-ew-resize touch-none place-items-center text-muted-foreground hover:text-foreground"
    role="slider"
    tabindex="-1"
    aria-label={label}
    aria-valuenow={current}
    title="{label}: drag to change (Shift: finer)"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={() => (drag = null)}
  >{#if Icon}<Icon class="size-3.5" />{:else}<span class="text-[11px] font-semibold">{glyph}</span>{/if}</span>
  <input
    type="number"
    class="h-full w-full min-w-0 bg-transparent pr-1.5 text-xs tabular-nums outline-none"
    aria-label={label}
    {step}
    value={+current.toFixed(2)}
    oninput={(e) => e.currentTarget.value !== '' && put(Number(e.currentTarget.value), false)}
    onchange={(e) => put(Number(e.currentTarget.value))}
  />
</div>
