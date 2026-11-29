<script lang="ts">
  // Over the render: outlines (the selection, the open group, what a click would pick, what a
  // brush would change) and a breadcrumb saying where you are, like
  // Scene › Downtown › 64_ind_1 — Editing voxels. Click a crumb to step back out to it.
  import type { App } from '../../app';
  import { project } from '../../edit/pick';
  import type { Vec3 } from '../../render/renderer';
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  let { app }: { app: App } = $props();
  const ed = app.editor;
  const { preview, enabled, focus, selected } = ed;
  const size = app.displaySize;
  const scene = app.scene;
  const history = app.history.state;

  // Re-project when the camera moves.
  let tick = $state(0);
  $effect(() => app.settings.onChange((k) => k.startsWith('cam.') && tick++));

  const EDGES = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
  let lines = $derived.by(() => {
    void tick;
    if (!$scene || !app.grid) return [];
    const cam = ed.host.cameraFrame();
    if (!cam) return [];
    const [w, h] = $size;
    const out: { d: string; kind: string }[] = [];
    for (const b of $preview.boxes.slice(0, 2000)) {
      const lo = b.min, hi = b.max.map((v) => v + 1);
      const corners: Vec3[] = [];
      for (let k = 0; k < 8; k++) corners.push([k & 1 ? hi[0] : lo[0], k & 2 ? hi[1] : lo[1], k & 4 ? hi[2] : lo[2]]);
      const pts = corners.map((c) => project(cam, c, w / h));
      let d = '';
      for (const [a, c] of EDGES) {
        const p = pts[a], q = pts[c];
        if (p && q) d += `M${(p[0] * 100).toFixed(2)} ${(p[1] * 100).toFixed(2)}L${(q[0] * 100).toFixed(2)} ${(q[1] * 100).toFixed(2)}`;
      }
      out.push({ d, kind: b.kind });
    }
    return out;
  });

  const STYLE: Record<string, { stroke: string; width: number; dash?: string }> = {
    model: { stroke: 'var(--primary)', width: 1.75 },
    editing: { stroke: 'var(--primary)', width: 1.25, dash: '5 3' },
    focus: { stroke: 'rgba(255,255,255,0.35)', width: 1, dash: '3 4' },
    hover: { stroke: 'rgba(255,255,255,0.6)', width: 1 },
    target: { stroke: '#facc15', width: 1.5 },
    select: { stroke: '#f472b6', width: 1 },
  };

  let crumbs = $derived.by(() => {
    void $history;
    if (!$scene) return [];
    const ids = [...$focus];
    if ($selected !== null) ids.push($selected);
    return ids.map((id) => ({ id, name: ed.nameOf(id), group: ed.isGroup(id) }));
  });

  function toTop() {
    ed.enabled.set(false);
    ed.focus.set([]);
    ed.select(null);
  }
</script>

{#if $preview.rect}
  {@const [a, b, c, d] = $preview.rect}
  <div class="pointer-events-none absolute border border-dashed border-pink-400 bg-pink-400/10" style:left="{Math.min(a, c) * 100}%" style:top="{Math.min(b, d) * 100}%" style:width="{Math.abs(c - a) * 100}%" style:height="{Math.abs(d - b) * 100}%"></div>
{/if}

{#if lines.length}
  <svg class="pointer-events-none absolute inset-0 size-full" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
    {#each lines as l, i (i)}
      {@const st = STYLE[l.kind === 'model' && $enabled ? 'editing' : l.kind]}
      <path d={l.d} fill="none" vector-effect="non-scaling-stroke" style:stroke={st.stroke} stroke-width={st.width} stroke-dasharray={st.dash} />
    {/each}
  </svg>
{/if}

{#if $scene}
  <nav
    class="absolute bottom-2 left-2 flex max-w-[calc(100%-1rem)] items-center gap-0.5 rounded-md border border-border bg-card/85 py-0.5 pr-1 pl-0.5 text-xs shadow backdrop-blur"
    aria-label="Where you are"
    onpointerdown={(e) => e.stopPropagation()}
    ondblclick={(e) => e.stopPropagation()}
  >
    <button type="button" class="rounded px-1.5 py-0.5 hover:bg-muted {crumbs.length ? 'text-muted-foreground' : 'font-medium'}" onclick={toTop} title="Back to the whole scene">Scene</button>
    {#each crumbs as c, i (c.id)}
      <ChevronRightIcon class="size-3 shrink-0 text-muted-foreground" />
      <button
        type="button"
        class="min-w-0 truncate rounded px-1.5 py-0.5 hover:bg-muted {i === crumbs.length - 1 ? 'font-medium' : 'text-muted-foreground'}"
        onclick={() => ed.select(c.id)}
        title={c.group ? `Group ${c.name}` : `Model ${c.name}`}
      >{c.name}</button>
    {/each}
    {#if $enabled}
      <span class="ml-1 shrink-0 rounded bg-primary px-1.5 py-0.5 font-medium text-primary-foreground">Editing voxels</span>
      <span class="ml-1.5 shrink-0 text-muted-foreground">Esc to finish</span>
    {:else if $selected !== null}
      <span class="ml-1.5 shrink-0 text-muted-foreground">{ed.isGroup($selected) ? 'Double-click to open' : 'Double-click to edit'}</span>
    {:else if $focus.length}
      <span class="ml-1.5 shrink-0 text-muted-foreground">Esc to close the group</span>
    {/if}
  </nav>
{/if}
