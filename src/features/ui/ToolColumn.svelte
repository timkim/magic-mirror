<script lang="ts">
  // The tool column, like MagicaVoxel's brush panel, three buttons wide: what a click does
  // (Attach, Erase, Paint, Select), the brush (Voxel, Face, Box, Line, Pattern), Mirror and Axis
  // modes, the current brush's options, and the edit commands (Full, Fill, Delete, Flip, Rotate,
  // Loop, selection). Picking a tool starts editing the selected model.
  import type { Component } from 'svelte';
  import { get } from 'svelte/store';
  import type { App } from '../../app';
  import * as Tooltip from '$lib/components/ui/tooltip';
  import SquarePlusIcon from '@lucide/svelte/icons/square-plus';
  import EraserIcon from '@lucide/svelte/icons/eraser';
  import PaintbrushIcon from '@lucide/svelte/icons/paintbrush';
  import SelectIcon from '@lucide/svelte/icons/square-dashed-mouse-pointer';
  import BoxIcon from '@lucide/svelte/icons/box';
  import RectangleIcon from '@lucide/svelte/icons/rectangle-horizontal';
  import LayersIcon from '@lucide/svelte/icons/layers';
  import SlashIcon from '@lucide/svelte/icons/slash';
  import StampIcon from '@lucide/svelte/icons/stamp';
  import MinusIcon from '@lucide/svelte/icons/minus';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import type { Brush, BrushOptions, EditMode } from '../../edit/editor';

  let { app }: { app: App } = $props();
  const ed = app.editor;
  const { enabled, mode, brush, mirror, axis, options, color, voxelSelection, pattern } = ed;
  const scene = app.scene;
  const history = app.history.state;

  const modes: { id: EditMode; label: string; key: string; icon: Component; help: string }[] = [
    { id: 'attach', label: 'Attach', key: 'T', icon: SquarePlusIcon, help: 'Add voxels. Hold Shift to erase instead' },
    { id: 'erase', label: 'Erase', key: 'R', icon: EraserIcon, help: 'Remove voxels. Hold Shift to attach instead' },
    { id: 'paint', label: 'Paint', key: 'G', icon: PaintbrushIcon, help: 'Recolour voxels' },
    { id: 'select', label: 'Select', key: 'N / M', icon: SelectIcon, help: 'Select voxels (box, screen rectangle or region). Shift adds, Shift+Alt removes' },
  ];
  const brushes: { id: Brush; label: string; key: string; icon: Component; help: string }[] = [
    { id: 'voxel', label: 'Voxel', key: 'V', icon: BoxIcon, help: 'Draw freely; size and shape below' },
    { id: 'face', label: 'Face', key: 'F', icon: LayersIcon, help: 'The whole face you click; drag to pull it out (or push it in) more layers' },
    { id: 'box', label: 'Box', key: 'B', icon: RectangleIcon, help: 'Drag a rectangle on the face you start on' },
    { id: 'line', label: 'Line', key: 'L / C', icon: SlashIcon, help: 'Drag a line, or a square or circle from its centre' },
    { id: 'pattern', label: 'Pattern', key: 'P', icon: StampIcon, help: 'Stamp copied voxels (Ctrl+C in a model makes the pattern from the selection)' },
  ];

  let swatch = $derived.by(() => {
    void $history;
    const p = $scene?.file.palette;
    if (!p) return 'transparent';
    return `rgb(${p[$color * 4]},${p[$color * 4 + 1]},${p[$color * 4 + 2]})`;
  });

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
    if ($mode === 'select') mode.set('attach');
    if ($scene) ed.useTool();
  }
  function opt<K extends keyof BrushOptions>(k: K, v: BrushOptions[K]) {
    options.update((o) => ({ ...o, [k]: v }));
  }
  const sel = $derived($voxelSelection?.cells.size ?? 0);
  const btn = 'grid place-items-center rounded-md transition-colors disabled:opacity-35';
  const on = 'bg-primary text-primary-foreground';
  const off = 'text-muted-foreground hover:bg-muted hover:text-foreground';
  const chip = 'h-6 rounded text-[11px] font-medium transition-colors disabled:opacity-35';
</script>

{#snippet toolButton(chosen: boolean, label: string, key: string, help: string, Icon: Component, onclick: () => void, dim = false)}
  <Tooltip.Root>
    <Tooltip.Trigger>
      {#snippet child({ props })}
        <button
          {...props}
          type="button"
          class="{btn} size-9 {chosen && $enabled ? on : chosen ? 'text-foreground ring-1 ring-primary/70 ring-inset' : off} {dim ? 'opacity-40' : ''}"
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

<!-- A row of small text choices (one picked). -->
{#snippet choices(items: [string, string, string][], current: string, pick: (v: string) => void)}
  <div class="col-span-3 grid w-full gap-0.5" style:grid-template-columns="repeat({Math.min(3, items.length)}, minmax(0, 1fr))">
    {#each items as [value, label, help] (value)}
      <button type="button" class="{chip} {current === value ? on : off}" title={help} aria-pressed={current === value} onclick={() => pick(value)}>{label}</button>
    {/each}
  </div>
{/snippet}

{#snippet heading(text: string, help = '')}
  <span class="col-span-3 justify-self-start px-0.5 text-xs text-muted-foreground" title={help}>{text}</span>
{/snippet}

{#snippet axisRow(name: string, value: { x: boolean; y: boolean; z: boolean }, toggle: (a: 'x' | 'y' | 'z') => void, help: string)}
  <span class="col-span-3 justify-self-start px-0.5 text-xs text-muted-foreground" title={help}>{name}</span>
  {#each ['x', 'y', 'z'] as const as a (a)}
    <button
      type="button"
      class="{btn} h-7 w-9 text-xs font-medium {value[a] ? on : off}"
      aria-label="{name} {a.toUpperCase()}"
      aria-pressed={value[a]}
      title="{name} {a.toUpperCase()}"
      disabled={!$scene}
      onclick={() => toggle(a)}
    >{a.toUpperCase()}</button>
  {/each}
{/snippet}

{#snippet rule()}<div class="col-span-3 my-1 h-px w-full bg-border"></div>{/snippet}

<div class="grid grid-cols-3 justify-items-center gap-x-1.5 gap-y-2 p-3">
  {#each modes as m (m.id)}
    {@render toolButton($mode === m.id, m.label, m.key, m.help, m.icon, () => pickMode(m.id))}
  {/each}
  {@render rule()}
  {#each brushes as b (b.id)}
    {@render toolButton($mode !== 'select' && $brush === b.id, b.label, b.key, b.help, b.icon, () => pickBrush(b.id), $mode === 'select')}
  {/each}
  {@render rule()}
  {@render axisRow('Mirror', $mirror, (a) => mirror.update((m) => ({ ...m, [a]: !m[a] })), "Mirror edits across the model's centre (1 2 3, or X Y Z)")}
  {@render axisRow('Axis', $axis, (a) => axis.update((m) => ({ ...m, [a]: !m[a] })), 'Repeat edits along the whole model on an axis (Ctrl+1 2 3)')}

  {@render rule()}
  <!-- Options for the current tool. -->
  {#if $mode === 'select'}
    {@render heading('Select')}
    {@render choices([['box', 'Box', 'Drag a rectangle on a face; selects through the whole model'], ['rect', 'Rect', 'Drag a rectangle on screen'], ['region', 'Region', 'Click: connected voxels']], $options.select, (v) => opt('select', v as BrushOptions['select']))}
    {#if $options.select === 'region'}
      {@render choices([['volume', 'Volume', 'Everything connected'], ['face', 'Face', 'The face you click'], ['color', 'Colour', 'Every voxel of that colour']], $options.region, (v) => opt('region', v as BrushOptions['region']))}
    {/if}
    <span class="col-span-3 px-0.5 text-[11px] leading-snug text-muted-foreground">Shift adds, Shift+Alt removes. Ctrl+drag moves the selection.</span>
  {:else if $brush === 'voxel'}
    {@render heading('Size', '+ / -')}
    <div class="col-span-3 flex w-full items-center gap-1">
      <button type="button" class="{btn} size-6 {off}" aria-label="Smaller brush (-)" onclick={() => opt('size', Math.max(1, $options.size - 1))}><MinusIcon class="size-3.5" /></button>
      <input type="number" min="1" max="32" class="h-6 min-w-0 flex-1 rounded border border-input bg-transparent text-center text-xs tabular-nums" aria-label="Brush size" value={$options.size} oninput={(e) => opt('size', Math.max(1, Math.min(32, Number(e.currentTarget.value) || 1)))} />
      <button type="button" class="{btn} size-6 {off}" aria-label="Bigger brush (+)" onclick={() => opt('size', Math.min(32, $options.size + 1))}><PlusIcon class="size-3.5" /></button>
    </div>
    {@render choices([['cube', 'Cube', 'A cube'], ['sphere', 'Sphere', 'A ball'], ['square', 'Square', 'Flat on the face'], ['disc', 'Disc', 'Flat round, on the face'], ['surface', 'Surface', 'Only the outside layer within reach']], $options.voxelShape, (v) => opt('voxelShape', v as BrushOptions['voxelShape']))}
  {:else if $brush === 'face'}
    {@render heading('Face')}
    {@render choices([['color', 'Colour', 'The same-coloured face'], ['connected', 'Connected', 'Everything connected on that plane']], $options.faceMode, (v) => opt('faceMode', v as BrushOptions['faceMode']))}
  {:else if $brush === 'line'}
    {@render heading('Shape', 'L: line, C: circle / square')}
    {@render choices([['line', 'Line', 'Drag from end to end'], ['square', 'Square', 'Drag from the centre'], ['circle', 'Circle', 'Drag from the centre']], $options.lineShape, (v) => opt('lineShape', v as BrushOptions['lineShape']))}
    {#if $options.lineShape === 'line'}
      {@render choices([['straight', 'Straight', 'On the plane you start on'], ['project', 'Project', 'Follows the surface under the cursor']], $options.lineMode, (v) => opt('lineMode', v as BrushOptions['lineMode']))}
    {/if}
  {:else if $brush === 'pattern'}
    {@render heading('Pattern', $pattern ? `${$pattern.length} voxels` : 'none yet')}
    {@render choices([['model', 'Own', "The pattern's own colours"], ['palette', 'Palette', 'The current colour']], $options.patternColors, (v) => opt('patternColors', v as BrushOptions['patternColors']))}
    {#each ['X', 'Y', 'Z'] as a, i (a)}
      <button type="button" class="{chip} w-full {off}" title="Turn the pattern about {a} ({['9', '0', '+ / -'][i]})" onclick={() => ed.turnPattern(i)}>⟳ {a}</button>
    {/each}
    <button type="button" class="{chip} col-span-3 w-full {off}" disabled={!$enabled} title="Use the selected voxels (or the whole model) as the pattern (Ctrl+C)" onclick={() => ed.patternFromSelection()}>Pattern from selection</button>
  {:else if $brush === 'box'}
    <span class="col-span-3 px-0.5 text-[11px] leading-snug text-muted-foreground">Drag a rectangle on the face you start on.</span>
  {/if}

  {@render rule()}
  <!-- MagicaVoxel's edit commands: on the selection if there is one, else the whole model. -->
  {@render heading(sel ? `Edit ${sel} selected` : 'Edit model')}
  <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="Fill the model (or the selection's box) with the colour (U)" onclick={() => ed.full()}>Full</button>
  <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="Paint every voxel (or the selection) with the colour (I)" onclick={() => ed.fill()}>Fill</button>
  <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="Delete the selected voxels, or all of them (Delete)" onclick={() => ed.deleteVoxels()}>Delete</button>
  {#each [['Flip', (i: number) => ed.flip(i), 'Mirror the voxels along'], ['Turn', (i: number) => ed.rotate(i), 'Rotate 90° about'], ['Loop', (i: number) => ed.loop(i, 1), 'Shift by one with wrap-around along']] as const as [name, run, help] (name)}
    {#each ['X', 'Y', 'Z'] as a, i (a)}
      <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="{help} {a}{name === 'Loop' ? ' (Shift+click: the other way)' : ''}" onclick={(e) => (name === 'Loop' && e.shiftKey ? ed.loop(i, -1) : run(i))}>{name} {a}</button>
    {/each}
  {/each}
  <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="Select every voxel (Ctrl+A)" onclick={() => ed.selectAll()}>All</button>
  <button type="button" class="{chip} w-full {off}" disabled={!$enabled} title="Invert the selection (Ctrl+I)" onclick={() => ed.invertSelection()}>Invert</button>
  <button type="button" class="{chip} w-full {off}" disabled={!sel} title="Select nothing (Ctrl+D)" onclick={() => ed.deselectVoxels()}>None</button>

  {@render rule()}
  <div class="col-span-3 flex w-full items-center gap-2 px-0.5">
    <div class="size-8 shrink-0 rounded-md border border-border shadow-inner" style:background={swatch} title="Current colour {$color} (Alt+click the scene to pick one)" aria-label="Current colour {$color}"></div>
    <span class="text-xs text-muted-foreground tabular-nums">Colour {$color}</span>
  </div>
</div>
