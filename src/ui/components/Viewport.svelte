<script lang="ts">
  // The render view: fits the image to the available space, hosts the WebGPU canvas and any
  // 'stage' overlays from features, and handles orbit (drag), pan (right-drag or Shift) and zoom.
  import { onMount } from 'svelte';
  import type { App } from '../../app';
  import { orbitDirection } from '../../render/params';
  import Ruler from './Ruler.svelte';
  import * as DropdownMenu from '$lib/components/ui/dropdown-menu';
  import EllipsisIcon from '@lucide/svelte/icons/ellipsis';

  let { app }: { app: App } = $props();
  const outputSize = app.outputSize;
  const scene = app.scene;
  const overlays = app.ui('stage');
  const cursor = app.viewportCursor;
  const view = app.view;
  const options = app.viewOptions;
  let cursorAt = $state<[number, number] | null>(null);

  // ` switches between the model view and the render view (outside text fields).
  function viewKey(e: KeyboardEvent) {
    if (e.key !== '`' || e.ctrlKey || e.metaKey || e.altKey) return;
    if ((e.target as HTMLElement).closest('input, textarea, select, [contenteditable="true"]')) return;
    e.preventDefault();
    view.update((v) => (v === 'model' ? 'render' : 'model'));
  }

  let viewport: HTMLElement;
  let canvas: HTMLCanvasElement;
  let box = $state({ w: 800, h: 600 });
  let dragging = $state(false);

  // The model view fills the viewport; the render view is the largest stage with the render's
  // aspect ratio that fits.
  let stage = $derived.by(() => {
    if ($view === 'model') return { w: Math.max(1, box.w), h: Math.max(1, box.h) };
    const [w, h] = $outputSize;
    const k = Math.min((box.w - 24) / w, (box.h - 24) / h);
    return { w: Math.max(1, Math.floor(w * k)), h: Math.max(1, Math.floor(h * k)) };
  });
  // In the model view, the part the render will show (same vertical view, the render's width).
  let gate = $derived.by(() => {
    const [w, h] = $outputSize;
    const frac = (stage.h * (w / h)) / stage.w;
    return frac < 0.98 ? frac : null;
  });

  onMount(() => {
    app.attachCanvas(canvas);
    const ro = new ResizeObserver(() => {
      box = { w: viewport.clientWidth, h: viewport.clientHeight };
      app.setViewportSize(viewport.clientWidth, viewport.clientHeight);
    });
    ro.observe(viewport);
    return () => ro.disconnect();
  });

  const s = app.settings;
  let drag: { x: number; y: number; pan: boolean; moved: number; button: number } | null = null;
  let toolDrag: (typeof app.viewportTools)[number] | null = null;
  const activeTool = () => app.viewportTools.find((t) => t.active()) ?? null;

  function uv(e: PointerEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return [(e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height, r.width / r.height] as const;
  }

  function pointerdown(e: PointerEvent) {
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const tool = activeTool();
    if (tool) {
      // Editing: left button edits, right-drag orbits, middle or Shift+right pans.
      if (e.button === 0 && tool.pointerDown(...uv(e), e)) {
        toolDrag = tool;
        return;
      }
      drag = { x: e.clientX, y: e.clientY, pan: e.button === 1 || (e.button === 2 && e.shiftKey), moved: 0, button: e.button };
      return;
    }
    // Same as the Model view (and MagicaVoxel): right- or left-drag orbits, middle or Shift+right pans.
    drag = { x: e.clientX, y: e.clientY, pan: e.button === 1 || (e.button === 2 && e.shiftKey), moved: 0, button: e.button };
  }

  function pointerup(e: PointerEvent) {
    // A left click on empty space that didn't orbit.
    if (drag && drag.button === 0 && drag.moved < 4) activeTool()?.click?.(...uv(e), e);
    toolDrag?.pointerUp(e);
    toolDrag = null;
    drag = null;
  }

  function pointermove(e: PointerEvent) {
    if ($view === 'render' && $options.ruler) {
      const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
      cursorAt = [e.clientX - r.left, e.clientY - r.top];
    }
    if (toolDrag) return toolDrag.pointerMove(...uv(e), e);
    if (!drag) {
      activeTool()?.pointerMove(...uv(e), e);
      return;
    }
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    drag.moved += Math.abs(dx) + Math.abs(dy);
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (drag.pan) {
      const yaw = (s.num('cam.yaw') * Math.PI) / 180;
      const back = orbitDirection(s.num('cam.yaw'), s.num('cam.pitch'));
      const right = [-Math.sin(yaw), Math.cos(yaw), 0];
      const up = [-back[2] * Math.cos(yaw), -back[2] * Math.sin(yaw), Math.hypot(back[0], back[1])];
      const k = (s.num('cam.distance') * Math.tan((s.num('cam.fov') * Math.PI) / 360) * 2) / stage.h;
      const t = s.vec('cam.target');
      // The scene follows the cursor, so the target moves the opposite way.
      s.set('cam.target', [0, 1, 2].map((i) => t[i] + (-right[i] * dx + up[i] * dy) * k) as [number, number, number]);
    } else {
      let yaw = s.num('cam.yaw') - dx * 0.3;
      if (yaw > 180) yaw -= 360;
      if (yaw < -180) yaw += 360;
      s.set('cam.yaw', yaw);
      s.set('cam.pitch', Math.max(-89, Math.min(89, s.num('cam.pitch') + dy * 0.3)));
    }
  }

  function wheel(e: WheelEvent) {
    e.preventDefault();
    const k = Math.exp(e.deltaY * 0.001);
    s.set('cam.distance', Math.max(1, s.num('cam.distance') * k));
    s.set('cam.orthoSize', Math.max(1, s.num('cam.orthoSize') * k));
  }

  let stageEl: HTMLElement;
  function drop(e: DragEvent) {
    e.preventDefault();
    dragging = false;
    const r = stageEl.getBoundingClientRect();
    const u = (e.clientX - r.left) / r.width, v = (e.clientY - r.top) / r.height;
    if ($view === 'model') for (const h of app.stageDrops) if (h(e, u, v, r.width / r.height)) return;
    for (const f of Array.from(e.dataTransfer?.files ?? [])) app.openFile(f);
  }
</script>

<svelte:window
  ondragover={(e) => {
    e.preventDefault();
    dragging = true;
  }}
  ondragleave={() => (dragging = false)}
  ondrop={drop}
  onkeydown={viewKey}
/>

<main class="relative grid min-h-0 flex-1 place-items-center overflow-hidden bg-background {dragging ? 'outline-2 -outline-offset-8 outline-ring outline-dashed' : ''}" bind:this={viewport}>
  <div
    bind:this={stageEl}
    class="relative touch-none bg-black {$view === 'model' ? '' : 'ring-1 ring-border'} {$cursor ? '' : 'cursor-grab active:cursor-grabbing'}"
    style:cursor={$cursor}
    style:width="{stage.w}px"
    style:height="{stage.h}px"
    role="application"
    aria-label={$view === 'model' ? 'Model view: click to select, double-click to open or edit, drag empty space to orbit, right-drag to pan, scroll to zoom' : 'Render view: drag to orbit, right-drag to pan, scroll to zoom'}
    onpointerdown={pointerdown}
    onpointermove={pointermove}
    onpointerup={pointerup}
    onpointerleave={() => { cursorAt = null; activeTool()?.leave?.(); }}
    ondblclick={(e) => {
      const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
      if (e.button === 0) activeTool()?.doubleClick?.((e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height, r.width / r.height, e);
    }}
    oncontextmenu={(e) => e.preventDefault()}
    onwheel={wheel}
  >
    <canvas bind:this={canvas} class="absolute inset-0 block size-full"></canvas>
    {#if $view === 'model' && $options.renderFrame && gate && $scene}
      <!-- Shade what the render won't include, like a camera's frame guides. -->
      <div class="pointer-events-none absolute inset-y-0 left-0 bg-black/35" style:width="{((1 - gate) / 2) * 100}%"></div>
      <div class="pointer-events-none absolute inset-y-0 right-0 bg-black/35" style:width="{((1 - gate) / 2) * 100}%"></div>
      <div class="pointer-events-none absolute inset-y-0 border-x border-white/25" style:left="{((1 - gate) / 2) * 100}%" style:right="{((1 - gate) / 2) * 100}%" title="Render frame"></div>
    {/if}
    {#if $view === 'model'}
      <!-- Selection outlines and the breadcrumb: the Render view only moves the camera. -->
      {#each overlays as o, i (i)}
        <o.component {app} />
      {/each}
    {:else if $options.ruler && $scene}
      <Ruler width={stage.w} height={stage.h} outW={$outputSize[0]} outH={$outputSize[1]} cursor={cursorAt} />
    {/if}
  </div>
  <div
    class="absolute top-2 left-1/2 z-10 flex -translate-x-1/2 rounded-md border border-border bg-background/80 p-0.5 text-xs shadow backdrop-blur"
    role="radiogroup"
    aria-label="Viewport view (&#96; to switch)"
  >
    {#each [['model', 'Model', 'Fast flat-shaded view for editing'], ['render', 'Render', 'Path-traced render']] as [id, label, tip] (id)}
      <button
        type="button"
        role="radio"
        aria-checked={$view === id}
        title="{tip} (&#96;)"
        class="rounded px-3 py-1 font-medium transition-colors {$view === id ? 'bg-primary text-primary-foreground' : 'text-muted-foreground hover:text-foreground'}"
        onclick={() => view.set(id as 'model' | 'render')}
      >
        {label}
      </button>
    {/each}
    <DropdownMenu.Root>
      <DropdownMenu.Trigger class="ml-0.5 grid w-7 place-items-center rounded text-muted-foreground hover:bg-muted hover:text-foreground" aria-label="View options" title="View options">
        <EllipsisIcon class="size-4" />
      </DropdownMenu.Trigger>
      <DropdownMenu.Content align="end" class="w-56">
        <DropdownMenu.Label>Model view</DropdownMenu.Label>
        <DropdownMenu.CheckboxItem checked={$options.renderFrame} onCheckedChange={(v) => options.update((o) => ({ ...o, renderFrame: v }))}>
          Shade outside the render frame
        </DropdownMenu.CheckboxItem>
        <DropdownMenu.Separator />
        <DropdownMenu.Label>Render view</DropdownMenu.Label>
        <DropdownMenu.CheckboxItem checked={$options.ruler} onCheckedChange={(v) => options.update((o) => ({ ...o, ruler: v }))}>
          Ruler (output pixels)
        </DropdownMenu.CheckboxItem>
      </DropdownMenu.Content>
    </DropdownMenu.Root>
  </div>
  {#if !$scene}
    <div class="pointer-events-none absolute text-center text-sm text-muted-foreground">
      Drop a .vox file here, or pick a test scene
    </div>
  {/if}
</main>
