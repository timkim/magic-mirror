// MagicaVoxel's model-editor brushes and edit commands as pure functions on a model's cells.
// Everything here is in model coordinates; the editor (editor.ts) turns clicks into these calls.
//
// Brushes: Voxel (cube, sphere, square, disc, surface; with a size), Face (extrude a whole face,
// by colour or connected), Box (a rectangle on the face you start on), Line (straight or
// projected onto the surface; or a square or circle drawn from its centre), Pattern (stamp the
// copied voxels, rotated). Each works in Attach, Erase or Paint, with Mirror and Axis modes.
// Selection: box (through the model), screen rectangle, or region (connected volume, face or
// colour). Edit commands: Full, Fill, Delete, Flip, Rotate, Loop, and moving voxels.

export type V3 = [number, number, number];
export type EditMode = 'attach' | 'erase' | 'paint' | 'select';
export type Brush = 'voxel' | 'face' | 'box' | 'line' | 'pattern';

export interface BrushOptions {
  /** Voxel brush size (1 = one voxel). */
  size: number;
  voxelShape: 'cube' | 'sphere' | 'square' | 'disc' | 'surface';
  /** Face brush: flood the face by same colour, or everything connected on that plane. */
  faceMode: 'color' | 'connected';
  lineShape: 'line' | 'square' | 'circle';
  /** Straight: on the plane you start on. Project: follows the surface under the cursor. */
  lineMode: 'straight' | 'project';
  /** Pattern brush: the copied voxels' own colours, or the current colour. */
  patternColors: 'model' | 'palette';
  /** Pattern rotation in quarter turns about x, y, z. */
  patternRot: V3;
  select: 'box' | 'rect' | 'region';
  region: 'volume' | 'face' | 'color';
}

export const DEFAULT_OPTIONS: BrushOptions = {
  size: 1,
  voxelShape: 'cube',
  faceMode: 'color',
  lineShape: 'line',
  lineMode: 'straight',
  patternColors: 'model',
  patternRot: [0, 0, 0],
  select: 'box',
  region: 'volume',
};

/** What the brushes need from a model's voxels. */
export interface Cells {
  readonly size: V3;
  readonly cells: Uint8Array;
  inside(x: number, y: number, z: number): boolean;
  index(x: number, y: number, z: number): number;
  get(x: number, y: number, z: number): number;
}

const add = (a: V3, b: V3): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const axisOf = (n: V3) => n.findIndex((v) => v !== 0);
/** The two axes across a face whose normal is along `axis`. */
const across = (axis: number) => [0, 1, 2].filter((a) => a !== axis);
const DIRS6: V3[] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

export function coords(c: Cells, i: number): V3 {
  const [sx, sy] = c.size;
  return [i % sx, Math.floor(i / sx) % sy, Math.floor(i / (sx * sy))];
}

function exposed(c: Cells, p: V3) {
  return DIRS6.some((d) => !c.get(...add(p, d)));
}
function touchesSolid(c: Cells, p: V3) {
  return DIRS6.some((d) => c.get(...add(p, d)) !== 0);
}

/** Voxel brush: a cube, sphere, flat square or disc (on the face's plane), or the surface within reach. */
export function voxelCells(c: Cells, base: V3, normal: V3, mode: EditMode, o: BrushOptions): V3[] {
  const r = Math.max(0, Math.round(o.size) - 1);
  const ax = axisOf(normal);
  const out: V3[] = [];
  const flat = o.voxelShape === 'square' || o.voxelShape === 'disc';
  const round = o.voxelShape === 'sphere' || o.voxelShape === 'disc' || o.voxelShape === 'surface';
  for (let dz = -r; dz <= r; dz++) for (let dy = -r; dy <= r; dy++) for (let dx = -r; dx <= r; dx++) {
    const d: V3 = [dx, dy, dz];
    if (flat && ax >= 0 && d[ax] !== 0) continue;
    if (round && dx * dx + dy * dy + dz * dz > (r + 0.5) ** 2) continue;
    const p = add(base, d);
    if (o.voxelShape === 'surface') {
      // Only the outside layer: empty cells against the surface, or solid cells on it.
      if (mode === 'attach' ? c.get(...p) || !touchesSolid(c, p) : !c.get(...p) || !exposed(c, p)) continue;
    }
    out.push(p);
  }
  return out;
}

/**
 * Face brush: the face under the cursor (flooded across its plane, by same colour or everything
 * connected), extruded `layers` deep: outwards when attaching, inwards when erasing.
 */
export function faceCells(c: Cells, seed: V3, normal: V3, mode: EditMode, o: BrushOptions, layers = 1): V3[] {
  const colour = c.get(...seed);
  if (!colour) return [];
  const ax = axisOf(normal);
  const dirs = across(ax).flatMap((a) => [1, -1].map((s) => { const d: V3 = [0, 0, 0]; d[a] = s; return d; }));
  const seen = new Set([c.index(...seed)]);
  const queue: V3[] = [seed];
  const face: V3[] = [];
  while (queue.length && face.length < 262144) {
    const p = queue.pop()!;
    face.push(p);
    for (const d of dirs) {
      const q = add(p, d);
      if (!c.inside(...q) || seen.has(c.index(...q))) continue;
      const v = c.get(...q);
      if (!v || (o.faceMode === 'color' && v !== colour) || c.get(...add(q, normal))) continue;
      seen.add(c.index(...q));
      queue.push(q);
    }
  }
  const n = Math.max(1, Math.round(layers));
  if (mode === 'paint' || mode === 'select') return face;
  const out: V3[] = [];
  for (const p of face) for (let k = 0; k < n; k++) {
    const s = mode === 'attach' ? k + 1 : -k;
    out.push([p[0] + normal[0] * s, p[1] + normal[1] * s, p[2] + normal[2] * s]);
  }
  return out;
}

/** Box brush: the rectangle between two cells, on the plane across `axis` through `a`. */
export function boxCells(a: V3, b: V3, axis: number): V3[] {
  const [u, v] = across(axis);
  const out: V3[] = [];
  for (let i = Math.min(a[u], b[u]); i <= Math.max(a[u], b[u]); i++)
    for (let j = Math.min(a[v], b[v]); j <= Math.max(a[v], b[v]); j++) {
      const p: V3 = [...a];
      p[u] = i;
      p[v] = j;
      out.push(p);
    }
  return out;
}

/** A 3D line one voxel thick (each step moves along the longest axis). */
export function lineCells(a: V3, b: V3): V3[] {
  const d = b.map((v, i) => v - a[i]);
  const n = Math.max(...d.map(Math.abs));
  const out: V3[] = [];
  for (let k = 0; k <= n; k++) {
    const t = n ? k / n : 0;
    out.push([Math.round(a[0] + d[0] * t), Math.round(a[1] + d[1] * t), Math.round(a[2] + d[2] * t)]);
  }
  return out;
}

/** Line brush's Square and Circle: filled, centred on `a`, reaching `b`, on the plane across `axis`. */
export function centreCells(a: V3, b: V3, axis: number, shape: 'square' | 'circle'): V3[] {
  const [u, v] = across(axis);
  const du = b[u] - a[u], dv = b[v] - a[v];
  const r = shape === 'square' ? Math.max(Math.abs(du), Math.abs(dv)) : Math.round(Math.hypot(du, dv));
  const out: V3[] = [];
  for (let i = -r; i <= r; i++) for (let j = -r; j <= r; j++) {
    if (shape === 'circle' && i * i + j * j > (r + 0.5) ** 2) continue;
    const p: V3 = [...a];
    p[u] += i;
    p[v] += j;
    out.push(p);
  }
  return out;
}

/** A pattern (voxels with colours, model coordinates from 0), rotated in quarter turns about x, y, z. */
export function rotatePattern(cells: { p: V3; c: number }[], rot: V3): { p: V3; c: number }[] {
  let out = cells.map((x) => ({ p: [...x.p] as V3, c: x.c }));
  const turn = (a: number, b: number) => {
    out = out.map((x) => { const p: V3 = [...x.p]; p[a] = -x.p[b]; p[b] = x.p[a]; return { p, c: x.c }; });
  };
  for (let k = 0; k < ((rot[0] % 4) + 4) % 4; k++) turn(1, 2);
  for (let k = 0; k < ((rot[1] % 4) + 4) % 4; k++) turn(2, 0);
  for (let k = 0; k < ((rot[2] % 4) + 4) % 4; k++) turn(0, 1);
  // Back to a corner at 0.
  const lo = [0, 1, 2].map((i) => Math.min(...out.map((x) => x.p[i])));
  return out.map((x) => ({ p: [x.p[0] - lo[0], x.p[1] - lo[1], x.p[2] - lo[2]], c: x.c }));
}

/**
 * Where a pattern goes: centred across the face at `base`, and sitting on it (stacked outwards
 * along the normal; for a face pointing down or sideways it hangs the other way).
 */
export function placePattern(pat: { p: V3; c: number }[], base: V3, normal: V3): { p: V3; c: number }[] {
  if (!pat.length) return [];
  const ax = axisOf(normal);
  const size = [0, 1, 2].map((i) => Math.max(...pat.map((x) => x.p[i])) + 1);
  const off: V3 = [0, 0, 0];
  for (const a of across(ax)) off[a] = base[a] - Math.floor(size[a] / 2);
  off[ax] = normal[ax] > 0 ? base[ax] : base[ax] - size[ax] + 1;
  return pat.map((x) => ({ p: add(x.p, off), c: x.c }));
}

/** Mirror cells across the model's centre on the chosen axes. */
export function mirrorCells(size: V3, cells: V3[], m: { x: boolean; y: boolean; z: boolean }): V3[] {
  let out = cells;
  (['x', 'y', 'z'] as const).forEach((k, a) => {
    if (m[k]) out = out.flatMap((p) => { const q: V3 = [...p]; q[a] = size[a] - 1 - p[a]; return [p, q]; });
  });
  return out;
}

/** Axis mode: repeat each cell along the whole model on the chosen axes. */
export function axisCells(size: V3, cells: V3[], m: { x: boolean; y: boolean; z: boolean }): V3[] {
  let out = cells;
  (['x', 'y', 'z'] as const).forEach((k, a) => {
    if (!m[k]) return;
    const seen = new Set<string>();
    out = out.flatMap((p) => {
      const key = p.filter((_, i) => i !== a).join(',');
      if (seen.has(key)) return [];
      seen.add(key);
      return Array.from({ length: size[a] }, (_, t) => { const q: V3 = [...p]; q[a] = t; return q; });
    });
  });
  return out;
}

// ---- Selection ------------------------------------------------------------------------------

/** Region select: the connected volume, the face (same plane, any colour), or every voxel of the colour. */
export function regionCells(c: Cells, seed: V3, normal: V3, kind: BrushOptions['region']): number[] {
  const colour = c.get(...seed);
  if (!colour) return [];
  if (kind === 'color') {
    const out: number[] = [];
    for (let i = 0; i < c.cells.length; i++) if (c.cells[i] === colour) out.push(i);
    return out;
  }
  if (kind === 'face') return faceCells(c, seed, normal, 'select', { ...DEFAULT_OPTIONS, faceMode: 'connected' }).map((p) => c.index(...p));
  const seen = new Set([c.index(...seed)]);
  const queue: V3[] = [seed];
  while (queue.length) {
    const p = queue.pop()!;
    for (const d of DIRS6) {
      const q = add(p, d);
      if (!c.get(...q) || seen.has(c.index(...q))) continue;
      seen.add(c.index(...q));
      queue.push(q);
    }
  }
  return [...seen];
}

/** Box select: every voxel inside the rectangle, all the way through the model along `axis`. */
export function boxSelect(c: Cells, a: V3, b: V3, axis: number): number[] {
  const lo = [0, 1, 2].map((i) => (i === axis ? 0 : Math.max(0, Math.min(a[i], b[i]))));
  const hi = [0, 1, 2].map((i) => (i === axis ? c.size[i] - 1 : Math.min(c.size[i] - 1, Math.max(a[i], b[i]))));
  const out: number[] = [];
  for (let z = lo[2]; z <= hi[2]; z++) for (let y = lo[1]; y <= hi[1]; y++) for (let x = lo[0]; x <= hi[0]; x++) {
    const i = c.index(x, y, z);
    if (c.cells[i]) out.push(i);
  }
  return out;
}

// ---- Edit commands: return the model's new cells (same size) ---------------------------------

/** Which cells a command works on: the selection, or the whole model. */
function scope(c: Cells, sel: Set<number> | null): number[] {
  if (sel?.size) return [...sel];
  return Array.from({ length: c.cells.length }, (_, i) => i);
}

/** Full: fill the whole volume (or the selection's box) with a colour. */
export function opFull(c: Cells, colour: number, sel: Set<number> | null): Uint8Array {
  const out = c.cells.slice();
  if (sel?.size) {
    const { lo, hi } = bounds(c, sel);
    for (let z = lo[2]; z <= hi[2]; z++) for (let y = lo[1]; y <= hi[1]; y++) for (let x = lo[0]; x <= hi[0]; x++) out[c.index(x, y, z)] = colour;
  } else out.fill(colour);
  return out;
}

/** Fill: paint every voxel (or every selected one) with a colour. */
export function opFill(c: Cells, colour: number, sel: Set<number> | null): Uint8Array {
  const out = c.cells.slice();
  for (const i of scope(c, sel)) if (out[i]) out[i] = colour;
  return out;
}

/** Delete: erase the selected voxels, or all of them. */
export function opDelete(c: Cells, sel: Set<number> | null): Uint8Array {
  const out = c.cells.slice();
  for (const i of scope(c, sel)) out[i] = 0;
  return out;
}

export function bounds(c: Cells, sel: Set<number> | null): { lo: V3; hi: V3 } {
  if (!sel?.size) return { lo: [0, 0, 0], hi: [c.size[0] - 1, c.size[1] - 1, c.size[2] - 1] };
  const lo: V3 = [Infinity, Infinity, Infinity], hi: V3 = [-Infinity, -Infinity, -Infinity];
  for (const i of sel) {
    const p = coords(c, i);
    for (let a = 0; a < 3; a++) { lo[a] = Math.min(lo[a], p[a]); hi[a] = Math.max(hi[a], p[a]); }
  }
  return { lo, hi };
}

/** Move cells (the selection, or everything) to new places within the same box; cells pushed outside are lost. */
function remap(c: Cells, sel: Set<number> | null, to: (p: V3) => V3): { cells: Uint8Array; moved: Set<number> } {
  const out = c.cells.slice();
  const items = scope(c, sel).filter((i) => c.cells[i]);
  for (const i of items) out[i] = 0;
  const moved = new Set<number>();
  for (const i of items) {
    const q = to(coords(c, i));
    if (!c.inside(...q)) continue;
    const j = c.index(...q);
    out[j] = c.cells[i];
    moved.add(j);
  }
  return { cells: out, moved };
}

/** Flip along an axis, within the model (or the selection's box). */
export function opFlip(c: Cells, axis: number, sel: Set<number> | null) {
  const { lo, hi } = bounds(c, sel);
  return remap(c, sel, (p) => { const q: V3 = [...p]; q[axis] = lo[axis] + hi[axis] - p[axis]; return q; });
}

/** Loop: shift by `step` along an axis, wrapping around the model (or the selection's box). */
export function opLoop(c: Cells, axis: number, step: number, sel: Set<number> | null) {
  const { lo, hi } = bounds(c, sel);
  const span = hi[axis] - lo[axis] + 1;
  return remap(c, sel, (p) => { const q: V3 = [...p]; q[axis] = lo[axis] + ((((p[axis] - lo[axis] + step) % span) + span) % span); return q; });
}

/** Move by an offset (cells pushed past the edge are lost). */
export function opMove(c: Cells, d: V3, sel: Set<number> | null) {
  return remap(c, sel, (p) => add(p, d));
}

/**
 * Rotate a quarter turn about an axis (counter-clockwise looking down it). The whole model
 * returns its new size (the other two sides swap); a selection turns in place about its centre.
 */
export function opRotate(c: Cells, axis: number, sel: Set<number> | null): { size: V3; cells: Uint8Array; moved: Set<number> } {
  const [a, b] = across(axis);
  if (sel?.size) {
    const { lo, hi } = bounds(c, sel);
    const ca = (lo[a] + hi[a]) / 2, cb = (lo[b] + hi[b]) / 2;
    const r = remap(c, sel, (p) => { const q: V3 = [...p]; q[a] = Math.round(ca - (p[b] - cb)); q[b] = Math.round(cb + (p[a] - ca)); return q; });
    return { size: [...c.size], ...r };
  }
  const size: V3 = [...c.size];
  size[a] = c.size[b];
  size[b] = c.size[a];
  const out = new Uint8Array(c.cells.length);
  const idx = (p: V3) => p[0] + size[0] * (p[1] + size[1] * p[2]);
  for (let i = 0; i < c.cells.length; i++) {
    if (!c.cells[i]) continue;
    const p = coords(c, i);
    const q: V3 = [...p];
    q[a] = c.size[b] - 1 - p[b];
    q[b] = p[a];
    out[idx(q)] = c.cells[i];
  }
  return { size, cells: out, moved: new Set() };
}
