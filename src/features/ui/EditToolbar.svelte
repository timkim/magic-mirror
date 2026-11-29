<script lang="ts">
  // Toolbar: edit mode on/off, undo/redo, new scene, save .vox. Also the keyboard shortcuts.
  import type { App } from '../../app';
  import { get } from 'svelte/store';
  import { Button } from '$lib/components/ui/button';
  import { Toggle } from '$lib/components/ui/toggle';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import Undo2Icon from '@lucide/svelte/icons/undo-2';
  import Redo2Icon from '@lucide/svelte/icons/redo-2';
  import FilePlusIcon from '@lucide/svelte/icons/file-plus';
  import SaveIcon from '@lucide/svelte/icons/save';
  import { frameSelection } from '../frame';
  import type { Brush } from '../../edit/editor';

  let { app }: { app: App } = $props();
  const ed = app.editor;
  const { enabled, mode, brush, mirror, axis, options, selected, voxelSelection } = ed;
  const history = app.history.state;
  const scene = app.scene;

  function undo() {
    const l = app.history.undo();
    if (l) app.setStatus('msg', `Undid: ${l}`);
  }
  function redo() {
    const l = app.history.redo();
    if (l) app.setStatus('msg', `Redid: ${l}`);
  }
  function newScene() {
    if (app.history.state && $history.count && !confirm('Start a new scene? Unsaved edits to this one will be lost.')) return;
    app.newScene();
  }

  // Keys follow MagicaVoxel's. World view: select, open, move objects. Editing a model:
  // T/R/G (or A/E) Attach/Erase/Paint, V/F/B/L/C/P brushes, N/M box/region select,
  // 1/2/3 (or X/Y/Z) mirror, Ctrl+1/2/3 axis, +/- brush size (or turn the pattern; 9/0 too),
  // U full, I fill, Delete, Ctrl+A/I/D select all/invert/none, Ctrl+C pattern from selection.
  // Camera: 4 frames the selection, 5 lines up with the nearest face.
  function keydown(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (t.closest('input, textarea, select, [contenteditable="true"]')) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    if (mod && k === 'z') { e.preventDefault(); return e.shiftKey ? redo() : undo(); }
    if (mod && k === 'y') { e.preventDefault(); return redo(); }
    if (mod && k === 's') { e.preventDefault(); return app.saveVox(); }
    // The Render view only moves the camera: no selecting or editing from the keyboard either.
    if (get(app.view) === 'render' || !$scene) return;
    if (e.altKey) return;
    const sel = $selected;
    try {
      if ($enabled) {
        // Editing a model.
        if (mod) {
          const ops: Record<string, () => void> = {
            a: () => ed.selectAll(), i: () => ed.invertSelection(), d: () => ed.deselectVoxels(), c: () => ed.patternFromSelection(),
            '1': () => axis.update((m) => ({ ...m, x: !m.x })), '2': () => axis.update((m) => ({ ...m, y: !m.y })), '3': () => axis.update((m) => ({ ...m, z: !m.z })),
          };
          if (ops[k]) { e.preventDefault(); ops[k](); }
          return;
        }
        if (k === 'tab') { e.preventDefault(); return ed.exit(); }
        if (k === 'escape') {
          e.preventDefault();
          // First drop the voxel selection, then stop editing.
          return $voxelSelection ? ed.deselectVoxels() : ed.exit();
        }
        const pattern = $brush === 'pattern';
        const keys: Record<string, () => void> = {
          t: () => mode.set('attach'), a: () => mode.set('attach'), r: () => mode.set('erase'), e: () => mode.set('erase'), g: () => mode.set('paint'),
          n: () => { mode.set('select'); options.update((o) => ({ ...o, select: o.select === 'region' ? 'box' : o.select })); },
          m: () => { mode.set('select'); options.update((o) => ({ ...o, select: 'region' })); },
          v: () => brushTo('voxel'), f: () => brushTo('face'), b: () => brushTo('box'), p: () => brushTo('pattern'),
          l: () => { brushTo('line'); options.update((o) => ({ ...o, lineShape: 'line' })); },
          c: () => { brushTo('line'); options.update((o) => ({ ...o, lineShape: o.lineShape === 'circle' ? 'square' : 'circle' })); },
          '1': () => mirror.update((m) => ({ ...m, x: !m.x })), '2': () => mirror.update((m) => ({ ...m, y: !m.y })), '3': () => mirror.update((m) => ({ ...m, z: !m.z })),
          x: () => mirror.update((m) => ({ ...m, x: !m.x })), y: () => mirror.update((m) => ({ ...m, y: !m.y })), z: () => mirror.update((m) => ({ ...m, z: !m.z })),
          '=': () => (pattern ? ed.turnPattern(2, 1) : size(1)), '+': () => (pattern ? ed.turnPattern(2, 1) : size(1)), '-': () => (pattern ? ed.turnPattern(2, -1) : size(-1)),
          '9': () => ed.turnPattern(0), '0': () => ed.turnPattern(1),
          u: () => ed.full(), i: () => ed.fill(), delete: () => ed.deleteVoxels(), backspace: () => ed.deleteVoxels(),
          '4': () => frameSelection(app), '5': () => alignView(),
        };
        if (keys[k]) { e.preventDefault(); keys[k](); }
        return;
      }
      // World view.
      if (mod && k === 'c' && sel !== null) { e.preventDefault(); return void ed.copy(sel); }
      if (mod && k === 'v') { e.preventDefault(); const c = app.settings.vec('cam.target'); return void ed.paste([c[0], c[1]]); }
      if (mod && k === 'd' && sel !== null) { e.preventDefault(); return void ed.duplicate(sel); }
      if (mod) return;
      if ((k === 'delete' || k === 'backspace') && sel !== null) { e.preventDefault(); return ed.deleteObject(sel); }
    } catch (err) {
      app.setStatus('msg', (err as Error).message);
      return;
    }
    // Tab: edit the selected model, Enter: open a group or edit a model, Esc: one level back out.
    if (k === 'tab') { e.preventDefault(); return ed.enter(); }
    if (k === 'enter' && !t.closest('button, a, [role="treeitem"]')) { e.preventDefault(); return ed.enter(); }
    if (k === 'escape') { e.preventDefault(); return ed.exit(); }
    const world: Record<string, () => void> = {
      f: () => frameSelection(app), '4': () => frameSelection(app), '5': () => alignView(),
      r: () => { if (sel !== null) ed.rotateObject(sel, e.shiftKey ? 1 : -1); },
    };
    if (world[k]) { e.preventDefault(); world[k](); return; }
    // A tool key starts editing the selected model with that tool.
    const tools: Record<string, () => void> = {
      t: () => mode.set('attach'), a: () => mode.set('attach'), e: () => mode.set('erase'), g: () => mode.set('paint'),
      v: () => brush.set('voxel'), b: () => brush.set('box'), l: () => brush.set('line'), p: () => brush.set('pattern'),
    };
    if (tools[k]) { e.preventDefault(); tools[k](); ed.useTool(); return; }
    // Arrow keys nudge the selected object (PageUp/PageDown: up and down; Shift: 10 at a time).
    const nudge: Record<string, [number, number, number]> = { arrowleft: [-1, 0, 0], arrowright: [1, 0, 0], arrowup: [0, 1, 0], arrowdown: [0, -1, 0], pageup: [0, 0, 1], pagedown: [0, 0, -1] };
    if (sel !== null && nudge[k]) {
      e.preventDefault();
      ed.moveObject(sel, nudge[k].map((v) => v * (e.shiftKey ? 10 : 1)) as [number, number, number], 'Nudge object');
    }
  }

  function brushTo(b: Brush) {
    brush.set(b);
    if ($mode === 'select') mode.set('attach');
  }
  function size(d: number) {
    options.update((o) => ({ ...o, size: Math.max(1, Math.min(32, o.size + d)) }));
    app.setStatus('msg', `Brush size ${get(options).size}`);
  }
  /** Line the camera up with the nearest face (MagicaVoxel's 5). */
  function alignView() {
    const s = app.settings;
    const yaw = Math.round(s.num('cam.yaw') / 90) * 90;
    const p = s.num('cam.pitch');
    s.apply({ 'cam.yaw': yaw > 180 ? yaw - 360 : yaw, 'cam.pitch': Math.abs(p) > 45 ? Math.sign(p) * 89 : 0 });
  }
</script>

<svelte:window onkeydown={keydown} />

<Toggle size="sm" variant="outline" pressed={$enabled} onPressedChange={() => ($enabled ? ed.exit() : ed.enter())} disabled={!$scene || $selected === null} title={$enabled ? 'Back to the world view (Tab, Esc)' : 'Edit the selected model\'s voxels, or open the selected group (Tab)'} aria-label="Edit voxels"><PencilIcon />Edit</Toggle>
<Button size="icon-sm" variant="ghost" onclick={undo} disabled={!$history.undo} title={$history.undo ? `Undo: ${$history.undo} (Ctrl+Z)` : 'Nothing to undo'} aria-label="Undo"><Undo2Icon /></Button>
<Button size="icon-sm" variant="ghost" onclick={redo} disabled={!$history.redo} title={$history.redo ? `Redo: ${$history.redo} (Ctrl+Shift+Z)` : 'Nothing to redo'} aria-label="Redo"><Redo2Icon /></Button>
<Button size="sm" variant="ghost" onclick={newScene} title="Start an empty scene with one model to build in"><FilePlusIcon />New</Button>
<Button size="sm" variant="outline" onclick={() => app.saveVox()} disabled={!$scene} title="Download the scene with your edits as a .vox MagicaVoxel can open (Ctrl+S)"><SaveIcon />Save .vox</Button>
