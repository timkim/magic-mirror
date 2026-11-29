// The voxel editor feature: toolbar (edit mode, undo/redo, new scene, save .vox), the tool column
// (mode, brush, mirror, colour), the palette and material panel, the Selection panel, the
// outliner and layers, and the outlines drawn over the render. The editing itself lives in src/edit/editor.ts.

import { get } from 'svelte/store';
import type { Feature } from '../core/feature';
import EditToolbar from './ui/EditToolbar.svelte';
import EditPanel from './ui/EditPanel.svelte';
import PalettePanel from './ui/PalettePanel.svelte';
import EditOverlay from './ui/EditOverlay.svelte';
import LayersPanel from './ui/LayersPanel.svelte';
import OutlinerPanel from './ui/OutlinerPanel.svelte';
import ToolColumn from './ui/ToolColumn.svelte';

export const editorFeature: Feature = {
  id: 'editor',
  ui: [
    { slot: 'toolbar', component: EditToolbar, order: 5 },
    { slot: 'tools', component: ToolColumn },
    { slot: 'left', component: PalettePanel, title: 'Palette', order: -20 },
    { slot: 'right', component: EditPanel, title: 'Selection', order: -40 },
    { slot: 'right', component: OutlinerPanel, title: 'Outliner', order: -39 },
    { slot: 'tools', component: LayersPanel, title: 'Layers', order: 10 },
    { slot: 'stage', component: EditOverlay },
  ],
  init(app) {
    const ed = app.editor;
    app.viewportTools.push({
      // On with a scene in the Model view: in the world view clicks select and drags move, while
      // editing clicks edit voxels. Empty space orbits either way. The Render view only moves the camera.
      active: () => !!app.file && get(app.view) === 'model',
      pointerDown: (u, v, a, e) => ed.pointerDown(u, v, a, e),
      pointerMove: (u, v, a) => ed.pointerMove(u, v, a),
      pointerUp: () => ed.pointerUp(),
      click: () => ed.click(),
      doubleClick: (u, v, a) => ed.doubleClick(u, v, a),
      leave: () => ed.leave(),
    });
    const cursor = () => app.viewportCursor.set(get(ed.enabled) ? (get(ed.mode) === 'select' ? 'cell' : 'crosshair') : null);
    ed.enabled.subscribe(cursor);
    ed.mode.subscribe(cursor);
  },
};
