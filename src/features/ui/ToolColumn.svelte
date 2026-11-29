<script lang="ts">
  // The tool column, like MagicaVoxel's, three buttons wide: what a click does (Attach, Erase, Paint, Move), the brush,
  // mirroring, and the current colour. Picking a tool turns on editing.
  import type { Component } from 'svelte';
  import type { App } from '../../app';
  import { get } from 'svelte/store';
  import * as Tooltip from '$lib/components/ui/tooltip';
  import SquarePlusIcon from '@lucide/svelte/icons/square-plus';
  import EraserIcon from '@lucide/svelte/icons/eraser';
  import PaintbrushIcon from '@lucide/svelte/icons/paintbrush';
  import MoveIcon from '@lucide/svelte/icons/move';
  import BoxIcon from '@lucide/svelte/icons/box';
  import RectangleIcon from '@lucide/svelte/icons/rectangle-horizontal';
  import PaintBucketIcon from '@lucide/svelte/icons/paint-bucket';
  import SlashIcon from '@lucide/svelte/icons/slash';
  import CircleIcon from '@lucide/svelte/icons/circle';
  import type { Brush, EditMode } from '../../edit/editor';

  let { app }: { app: App } = $props();
  const ed = app.editor;
  const { enabled, mode, brush, mirror, color } = ed;
  const scene = app.scene;
  const history = app.history.state;

  const modes: { id: EditMode; label: string; key: string; icon: Component; help: string }[] = [
    { id: 'attach', label: 'Attach', key: 'A', icon: SquarePlusIcon, help: 'Add voxels on the face you click' },
    { id: 'erase', label: 'Erase', key: 'E', icon: EraserIcon, help: 'Remove voxels' },
    { id: 'paint', label: 'Paint', key: 'P', icon: PaintbrushIcon, help: 'Recolour voxels' },
    { id: 'move', label: 'Move', key: 'M', icon: MoveIcon, help: 'Drag a model along the ground; Shift+drag moves it up and down' },
  ];
  const brushes: { id: Brush; label: string; key: string; icon: Component; help: string }[] = [
    { id: 'voxel', label: 'Voxel', key: 'V', icon: BoxIcon, help: 'One voxel at a time; drag to draw' },
    { id: 'box', label: 'Box', key: 'B', icon: RectangleIcon, help: 'Drag out a rectangle' },
    { id: 'face', label: 'Face', key: 'F', icon: PaintBucketIcon, help: 'The whole same-coloured face you click' },
    { id: 'line', label: 'Line', key: 'L', icon: SlashIcon, help: 'Drag a line' },
    { id: 'sphere', label: 'Sphere', key: 'S', icon: CircleIcon, help: 'Drag out a ball from its centre' },
  ];

  let swatch = $derived.by(() => {
    void $history;
    const p = $scene?.file.palette;
    if (!p) return 'transparent';
    return `rgb(${p[$color * 4]},${p[$color * 4 + 1]},${p[$color * 4 + 2]})`;
  });

  // Picking a tool starts editing the selected model; with no model selected the tool is just
  // remembered (shown outlined) for when you start.
  // Editing happens in the Model view, so picking a tool there switches to it.
  function toModel() {
    if (get(app.view) === 'render') app.view.set('model');
  }
  function pickMode(m: EditMode) {
    toModel();
    mode.set(m);
    if ($scene) ed.useTool();
  }
  function pickBrush(b: Brush) {
    toModel();
    brush.set(b);
    if ($mode === 'move') mode.set('attach');
    if ($scene) ed.useTool();
  }
</script>

{#snippet toolButton(chosen: boolean, label: string, key: string, help: string, Icon: Component, onclick: () => void, dim = false)}
  <Tooltip.Root>
    <Tooltip.Trigger>
      {#snippet child({ props })}
        <button
          {...props}
          type="button"
          class="grid size-9 place-items-center rounded-md transition-colors {chosen && $enabled ? 'bg-primary text-primary-foreground' : chosen ? 'text-foreground ring-1 ring-primary/70 ring-inset' : 'text-muted-foreground hover:bg-muted hover:text-foreground'} {dim ? 'opacity-40' : ''}"
          aria-label="{label} ({key})"
          aria-pressed={chosen}
          disabled={!$scene}
          {onclick}
        >
          <Icon class="size-4.5" />
        </button>
      {/snippet}
    </Tooltip.Trigger>
    <Tooltip.Content side="right"><span class="font-medium">{label}</span> <kbd class="ml-1 opacity-70">{key}</kbd><br /><span class="opacity-80">{help}</span></Tooltip.Content>
  </Tooltip.Root>
{/snippet}

<div class="grid grid-cols-3 justify-items-center gap-1 p-2">
  {#each modes as m (m.id)}
    {@render toolButton($mode === m.id, m.label, m.key, m.help, m.icon, () => pickMode(m.id))}
  {/each}
  <div class="col-span-3 my-1 h-px w-full bg-border"></div>
  {#each brushes as b (b.id)}
    {@render toolButton($mode !== 'move' && $brush === b.id, b.label, b.key, b.help, b.icon, () => pickBrush(b.id), $mode === 'move')}
  {/each}
  <div class="col-span-3 my-1 h-px w-full bg-border"></div>
  <span class="col-span-3 justify-self-start px-0.5 text-xs text-muted-foreground" title="Mirror edits across the model's centre">Mirror</span>
  {#each ['x', 'y', 'z'] as const as axis (axis)}
    <button
      type="button"
      class="grid h-7 w-9 place-items-center rounded-md text-xs font-medium {$mirror[axis] ? 'bg-primary text-primary-foreground' : 'text-muted-foreground hover:bg-muted hover:text-foreground'}"
      aria-label="Mirror {axis.toUpperCase()} ({axis.toUpperCase()})"
      aria-pressed={$mirror[axis]}
      title="Mirror across the model's {axis.toUpperCase()} centre ({axis.toUpperCase()})"
      disabled={!$scene}
      onclick={() => mirror.update((m) => ({ ...m, [axis]: !m[axis] }))}
    >{axis.toUpperCase()}</button>
  {/each}
  <div class="col-span-3 my-1 h-px w-full bg-border"></div>
  <div class="col-span-3 flex w-full items-center gap-2 px-0.5">
    <div class="size-8 shrink-0 rounded-md border border-border shadow-inner" style:background={swatch} title="Current colour {$color} (Alt+click the scene to pick one)" aria-label="Current colour {$color}"></div>
    <span class="text-xs text-muted-foreground tabular-nums">Colour {$color}</span>
  </div>
</div>
