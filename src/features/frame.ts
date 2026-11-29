// Point the camera at the selected object or group (outliner button, F key).

import type { App } from '../app';
import { placementBounds } from '../vox/scene';
import { frameScene } from '../render/params';

export function frameSelection(app: App) {
  const ps = app.editor.selectionPlacements();
  if (!ps.length || !app.file) return;
  const bs = ps.map((p) => placementBounds(app.file!, p));
  const lo = [0, 1, 2].map((i) => Math.min(...bs.map((b) => b.lo[i]))), hi = [0, 1, 2].map((i) => Math.max(...bs.map((b) => b.hi[i])));
  const s = app.settings;
  const r = Math.hypot(hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1) / 2;
  s.set('cam.target', [0, 1, 2].map((i) => (lo[i] + hi[i] + 1) / 2) as [number, number, number]);
  s.set('cam.distance', Math.max(4, (r / Math.sin((s.num('cam.fov') * Math.PI) / 360)) * 0.9));
  s.set('cam.orthoSize', Math.max(4, r * 2.4));
}

/** Fit the whole scene in view, keeping the current viewing angle. */
export function frameAll(app: App) {
  if (!app.grid) return;
  const s = app.settings;
  const f = frameScene(app.grid, s.num('cam.fov'));
  s.apply({ 'cam.target': f.target, 'cam.distance': f.distance, 'cam.orthoSize': f.distance * 0.8 });
}
