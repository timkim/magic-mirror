<script lang="ts">
  // The camera, laid out like MagicaVoxel's camera panel: projection buttons, framing, the file's
  // camera slots (click to load; Shift+click, or the store button then a slot, to save the current
  // view there), then compact icon fields (drag an icon to change its value).
  import type { Component } from 'svelte';
  import type { App } from '../../app';
  import { settingStore } from '../../ui/stores';
  import * as Tooltip from '$lib/components/ui/tooltip';
  import ScrubField from './ScrubField.svelte';
  import { frameAll, frameSelection } from '../frame';
  import { applySlot } from '../core';
  import ConeIcon from '@lucide/svelte/icons/cone';
  import SquareIcon from '@lucide/svelte/icons/square';
  import BoxIcon from '@lucide/svelte/icons/box';
  import MaximizeIcon from '@lucide/svelte/icons/maximize';
  import ScanIcon from '@lucide/svelte/icons/scan';
  import WandIcon from '@lucide/svelte/icons/wand-sparkles';
  import Rotate3dIcon from '@lucide/svelte/icons/rotate-3d';
  import ArrowUpDownIcon from '@lucide/svelte/icons/arrow-up-down';
  import ZoomInIcon from '@lucide/svelte/icons/zoom-in';
  import ScanEyeIcon from '@lucide/svelte/icons/scan-eye';
  import ApertureIcon from '@lucide/svelte/icons/aperture';
  import FocusIcon from '@lucide/svelte/icons/focus';
  import CrosshairIcon from '@lucide/svelte/icons/crosshair';
  import BookmarkPlusIcon from '@lucide/svelte/icons/bookmark-plus';
  import { slotFromCamera } from '../../vox/renderSettings';

  let { app }: { app: App } = $props();
  const s = app.settings;
  const scene = app.scene;
  const selected = app.editor.selected;
  const history = app.history.state;
  const projection = settingStore<string>(s, 'cam.projection');
  const slot = settingStore<string>(s, 'cam.slot');
  const yaw = settingStore<number>(s, 'cam.yaw');
  const pitch = settingStore<number>(s, 'cam.pitch');

  // Armed by the store button: the next slot clicked saves the current view.
  let storing = $state(false);

  function store(id: string) {
    const file = app.file;
    if (!file) return;
    const n = Number(id);
    const existing = file.cameras.find((c) => c.id === n)?.attrs;
    app.editor.setCamera(n, slotFromCamera((k) => s.get(k), existing), `Store the view in camera slot ${id}`);
    storing = false;
    s.set('cam.slot', id);
    app.setStatus('msg', `Stored the view in camera slot ${id} (saved with the .vox)`);
  }

  function slotClick(id: string, e: MouseEvent) {
    if (storing || e.shiftKey) store(id);
    else if (stored.has(id)) s.set('cam.slot', id);
  }

  const ISO_PITCH = 35.26;
  let iso = $derived($projection === 'orth' && Math.abs($pitch - ISO_PITCH) < 0.1 && Math.abs((((($yaw % 90) + 90) % 90) - 45)) < 0.1);
  let mode = $derived($projection === 'pers' ? 'pers' : iso ? 'iso' : 'orth');

  function setMode(m: string) {
    if (m === 'pers') s.set('cam.projection', 'pers');
    else if (m === 'orth') s.set('cam.projection', 'orth');
    else {
      // Isometric: orthographic, looking down the nearest diagonal.
      const y = Math.round((s.num('cam.yaw') - 45) / 90) * 90 + 45;
      s.apply({ 'cam.projection': 'orth', 'cam.pitch': ISO_PITCH, 'cam.yaw': y > 180 ? y - 360 : y });
    }
  }

  // The file's stored camera slots (0-9), from the camera feature.
  let stored = $derived.by(() => {
    void $scene;
    void $history;
    const d = s.def('cam.slot');
    return new Set(d?.type === 'select' ? d.options.filter((o) => o.value !== 'auto').map((o) => o.value) : []);
  });

  const modes: { id: string; label: string; icon: Component; help: string }[] = [
    { id: 'pers', label: 'Perspective', icon: ConeIcon, help: 'Things further away look smaller' },
    { id: 'orth', label: 'Orthographic', icon: SquareIcon, help: 'No perspective: parallel lines stay parallel' },
    { id: 'iso', label: 'Isometric', icon: BoxIcon, help: 'Orthographic from a 45° corner, the classic voxel-art view' },
  ];
  const btn = 'grid size-7 place-items-center rounded-md transition-colors disabled:opacity-35';
  const off = 'text-muted-foreground hover:bg-muted hover:text-foreground';
  const on = 'bg-primary text-primary-foreground';
</script>

{#snippet iconButton(label: string, help: string, Icon: Component, active: boolean, onclick: () => void, disabled = false)}
  <Tooltip.Root>
    <Tooltip.Trigger>
      {#snippet child({ props })}
        <button {...props} type="button" class="{btn} {active ? on : off}" aria-label={label} aria-pressed={active} {disabled} {onclick}><Icon class="size-4" /></button>
      {/snippet}
    </Tooltip.Trigger>
    <Tooltip.Content side="top"><span class="font-medium">{label}</span><br /><span class="opacity-80">{help}</span></Tooltip.Content>
  </Tooltip.Root>
{/snippet}

<div class="grid gap-2.5">
  <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
    <div class="flex gap-0.5 rounded-lg border border-border p-0.5" role="group" aria-label="Projection">
      {#each modes as m (m.id)}{@render iconButton(m.label, m.help, m.icon, mode === m.id, () => setMode(m.id))}{/each}
    </div>
    <div class="flex gap-0.5" role="group" aria-label="Framing">
      {@render iconButton('Frame the scene', 'Fit everything in view, keeping the angle', MaximizeIcon, false, () => frameAll(app), !$scene)}
      {@render iconButton('Frame the selection (F)', 'Fit the selected object in view', ScanIcon, false, () => frameSelection(app), $selected === null)}
    </div>
    <div class="flex items-center gap-0.5" role="group" aria-label="File camera slots">
      {@render iconButton('Auto frame', 'Reset to a default view of the whole scene', WandIcon, $slot === 'auto', () => { s.set('cam.slot', 'auto'); applySlot(s, 'auto'); }, !$scene)}
      {#each Array.from({ length: 10 }, (_, i) => String(i)) as id (id)}
        <button
          type="button"
          class="{btn} w-6 text-xs font-medium tabular-nums {storing ? 'text-foreground ring-1 ring-primary ring-inset hover:bg-primary hover:text-primary-foreground' : $slot === id ? on : stored.has(id) ? off : 'text-muted-foreground/40 hover:bg-muted'}"
          disabled={!$scene}
          aria-label="Camera slot {id}"
          aria-pressed={$slot === id}
          title={storing ? `Store the current view in slot ${id}` : stored.has(id) ? `Load camera slot ${id} (Shift+click: store the current view here)` : `Slot ${id} is empty (Shift+click: store the current view here)`}
          onclick={(e) => slotClick(id, e)}
        >{id}</button>
      {/each}
      {@render iconButton(storing ? 'Pick a slot to store into' : 'Store the view', storing ? 'Click a slot 0-9, or here again to cancel' : 'Save the current view in a camera slot; it goes into the .vox for MagicaVoxel too', BookmarkPlusIcon, storing, () => (storing = !storing), !$scene)}
    </div>
  </div>

  <div class="grid grid-cols-[repeat(auto-fill,minmax(112px,1fr))] gap-1.5">
    <ScrubField {app} key="cam.yaw" icon={Rotate3dIcon} label="Yaw (turn around)" />
    <ScrubField {app} key="cam.pitch" icon={ArrowUpDownIcon} label="Pitch (look up or down)" />
    {#if $projection === 'pers'}
      <ScrubField {app} key="cam.distance" icon={ZoomInIcon} label="Distance from the target" />
      <ScrubField {app} key="cam.fov" icon={ScanEyeIcon} label="Field of view (vertical, degrees)" />
    {:else}
      <ScrubField {app} key="cam.orthoSize" icon={ZoomInIcon} label="Zoom (height of the view, in voxels)" />
    {/if}
    <ScrubField {app} key="cam.target" index={0} icon={CrosshairIcon} label="Target X" />
    <ScrubField {app} key="cam.target" index={1} glyph="Y" label="Target Y" />
    <ScrubField {app} key="cam.target" index={2} glyph="Z" label="Target Z" />
    <ScrubField {app} key="cam.aperture" icon={ApertureIcon} label="Aperture (depth of field; 0 = everything sharp)" />
    <ScrubField {app} key="cam.focus" icon={FocusIcon} label="Focus distance (0 = the target)" />
  </div>
</div>
