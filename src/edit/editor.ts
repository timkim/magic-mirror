// The voxel editor, modelled on MagicaVoxel. In the world view a click selects an object (or the
// whole group it's in) and dragging it moves it; double-click opens a group, one level at a time,
// down to a single model, and double-clicking a model starts editing its voxels: Attach, Erase or
// Paint with a Voxel, Box, Face, Line or Sphere brush, optionally mirrored. Esc steps back out. Every
// change is an undoable command, and the same methods (setVoxels, setColor, setMaterial,
// addModel, moveObject, rotateObject, resizeModel, setObject, setLayer) are what scripts and
// the AI assistant call.

import { get, writable } from 'svelte/store';
import { IDENTITY_ROT } from '../vox/parser';
import { placementBounds, worldToModel, type PlacedModel } from '../vox/scene';
import type { GroupNode, Rot3, SceneNode, TransformFrame, TransformNode, VoxDict, VoxFile, VoxModel } from '../vox/types';
import { Clipboard, type Clip } from './clipboard';
import * as B from './brush';
import type { BrushOptions, Brush, EditMode } from './brush';
import type { Command, History } from './history';
import { cameraRay, castRay, planeCell, project, type GridHit } from './pick';
import { ModelVolume } from './volume';
import type { FrameParams } from '../render/renderer';
import type { VoxelGrid } from '../vox/scene';

export type { EditMode, Brush, BrushOptions } from './brush';

function mulRot(a: Rot3, b: Rot3): Rot3 {
  const o = [0, 0, 0, 0, 0, 0, 0, 0, 0] as Rot3;
  for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) o[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j];
  return o;
}
const applyRot = (r: Rot3, v: number[]): V3 => [0, 1, 2].map((i) => r[i * 3] * v[0] + r[i * 3 + 1] * v[1] + r[i * 3 + 2] * v[2]) as V3;
const toBase64 = (b: Uint8Array) => {
  let s = '';
  for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode(...b.subarray(i, i + 0x8000));
  return btoa(s);
};

/** A quarter turn about Z (counter-clockwise seen from above). */
const ROT_Z90: Rot3 = [0, -1, 0, 1, 0, 0, 0, 0, 1];
type V3 = [number, number, number];

/** What the editor needs from the app (kept small so it also works headless). */
export interface EditorHost {
  readonly file: VoxFile | null;
  readonly grid: VoxelGrid | null;
  placements(): readonly PlacedModel[];
  cameraFrame(): FrameParams['camera'] | null;
  modelsChanged(modelIds: number[]): void;
  materialsChanged(): void;
  /** The file's camera slots changed. */
  camerasChanged?(): void;
  /** The scene graph or a model size changed: rebuild everything, keeping the view. */
  structureChanged(): void;
  setStatus(id: string, text: string): void;
}

/** One voxel change inside a model: cell index -> colour before and after. */
type Diff = Map<number, [number, number]>;

export interface Preview {
  /** World-space inclusive voxel boxes to outline. */
  /** model = the selection, focus = the open group, hover = what a click would select, target = what a brush would change. */
  boxes: { min: V3; max: V3; kind: 'target' | 'model' | 'focus' | 'hover' | 'select' }[];
  /** A screen rectangle being dragged out (Rect select), u/v in 0..1. */
  rect?: [number, number, number, number];
}

export class VoxelEditor {
  /** Editing the selected model's voxels (MagicaVoxel's model edit); false = the world view. */
  readonly enabled = writable(false);
  /** Groups opened with double-click, outermost first (transform node ids). */
  readonly focus = writable<number[]>([]);
  readonly mode = writable<EditMode>('attach');
  readonly brush = writable<Brush>('voxel');
  /** Palette index used to attach and paint. */
  readonly color = writable(1);
  readonly mirror = writable({ x: false, y: false, z: false });
  /** Axis mode: brushes repeat along the whole model on these axes. */
  readonly axis = writable({ x: false, y: false, z: false });
  readonly options = writable<BrushOptions>({ ...B.DEFAULT_OPTIONS });
  /** Selected voxels in the model being edited (cell indices). */
  readonly voxelSelection = writable<{ modelId: number; cells: Set<number> } | null>(null);
  /** The Pattern brush's stamp (voxels with palette indices, from a corner at 0). */
  readonly pattern = writable<{ p: V3; c: number }[] | null>(null);
  /** The selected object or group at the current level: the id of its transform node. */
  readonly selected = writable<number | null>(null);
  readonly preview = writable<Preview>({ boxes: [] });

  private volumes = new Map<number, ModelVolume>();
  private stroke: {
    modelId: number; diff: Diff; label: string; mode: EditMode;
    start: { base: V3; axis: number; plane: number; hit: GridHit; normal: V3 };
    end?: V3; last?: V3; layers?: number; layerPlane?: { axis: number; plane: number; from: V3 };
  } | null = null;
  private voxMove: { modelId: number; orig: Uint8Array; axis: number; plane: number; from: V3; along: number | null; sel: Set<number> | null; delta: V3 } | null = null;
  private selDrag: { modelId: number; kind: 'box' | 'rect'; base: V3; axis: number; plane: number; uv: [number, number]; end?: V3; endUv?: [number, number]; op: 'set' | 'add' | 'remove' } | null = null;
  private moving: { nodeId: number; axis: number; plane: number; from: V3; delta: V3 } | null = null;

  constructor(readonly host: EditorHost, readonly history: History) {}

  /** Forget cached volumes (after opening a file, or undoing a structural change). */
  reset() {
    this.volumes.clear();
    this.stroke = null;
    this.voxelSelection.set(null);
    this.selected.set(null);
    this.focus.set([]);
    this.enabled.set(false);
    this.preview.set({ boxes: [] });
  }

  volume(modelId: number) {
    const file = this.host.file!;
    let v = this.volumes.get(modelId);
    if (!v || v.model !== file.models[modelId]) {
      v = new ModelVolume(file.models[modelId]);
      this.volumes.set(modelId, v);
    }
    return v;
  }

  selectedPlacement(): PlacedModel | null {
    const id = get(this.selected);
    return id === null ? null : (this.host.placements().find((p) => p.nodeId === id) ?? null);
  }

  /** Every placed model under the selected object or group. */
  selectionPlacements(): PlacedModel[] {
    const id = get(this.selected);
    if (id === null) return [];
    return this.host.placements().filter((p) => p.nodeId === id || p.path?.includes(id));
  }

  /**
   * Select an object or group (by transform node id). The open groups follow it, so selecting
   * something from the outliner opens the groups it's in. Selecting something else stops editing.
   */
  select(nodeId: number | null, opts: { edit?: boolean } = {}) {
    if (nodeId !== get(this.selected)) {
      this.enabled.set(false);
      this.voxelSelection.set(null);
    }
    this.selected.set(nodeId);
    if (nodeId !== null && this.host.file) this.focus.set(this.ancestors(nodeId));
    if (opts.edit && nodeId !== null && !this.isGroup(nodeId)) this.enabled.set(true);
    if (nodeId !== null) this.host.setStatus('msg', `${get(this.enabled) ? 'Editing' : 'Selected'} ${this.nameOf(nodeId)}`);
    this.preview.set({ boxes: this.modelBox() });
  }

  /** A transform's display name. */
  nameOf(nodeId: number): string {
    const file = this.host.file;
    const n = file?.nodes.get(nodeId);
    if (n?.kind !== 'transform') return `node ${nodeId}`;
    if (n.attrs._name) return n.attrs._name;
    const c = file!.nodes.get(n.childId);
    return c?.kind === 'group' ? `group ${nodeId}` : `model ${c?.kind === 'shape' ? c.models[0]?.modelId : nodeId}`;
  }

  /** True for a transform that holds a group (rather than a model). */
  isGroup(nodeId: number): boolean {
    const n = this.host.file?.nodes.get(nodeId);
    return n?.kind === 'transform' && this.host.file!.nodes.get(n.childId)?.kind === 'group';
  }

  /** Group transforms containing a node, outermost first (the root isn't included). */
  ancestors(nodeId: number): number[] {
    const file = this.host.file!;
    const out: number[] = [];
    let id = nodeId;
    for (let guard = 0; guard < 256; guard++) {
      const g = this.parentGroup(id);
      if (!g) break;
      let owner: number | undefined;
      for (const n of file.nodes.values()) if (n.kind === 'transform' && n.childId === g.id) owner = n.id;
      if (owner === undefined || owner === 0) break;
      out.unshift(owner);
      id = owner;
    }
    return out;
  }

  /** The object or group a placed model belongs to at the current level (null if it's outside the open group). */
  levelOf(p: PlacedModel, focus = get(this.focus)): number | null {
    const path = p.path ?? (p.nodeId !== undefined ? [0, p.nodeId] : []);
    const start = focus.length ? path.indexOf(focus[focus.length - 1]) : 0;
    if (start < 0) return null;
    return path[start + 1] ?? null;
  }

  /** Open a group, or start editing a model (default: the selection). */
  enter(nodeId = get(this.selected)) {
    if (nodeId === null) return;
    if (this.isGroup(nodeId)) {
      this.selected.set(null);
      this.enabled.set(false);
      this.focus.set([...this.ancestors(nodeId), nodeId]);
      this.host.setStatus('msg', `Opened ${this.nameOf(nodeId)}: click to pick inside it, Esc to close it`);
      this.preview.set({ boxes: [] });
    } else this.select(nodeId, { edit: true });
  }

  /**
   * A tool was picked: start editing if a model is selected; otherwise say how to get to one.
   * Returns true when editing.
   */
  useTool(): boolean {
    const sel = get(this.selected);
    if (get(this.enabled)) return true;
    if (sel !== null && !this.isGroup(sel)) {
      this.select(sel, { edit: true });
      return true;
    }
    this.host.setStatus('msg', sel === null ? 'Double-click a model to edit its voxels' : 'That\'s a group: double-click it to open it, then double-click a model');
    return false;
  }

  /** Step back out one level: stop editing, then close the innermost group, then deselect. */
  exit() {
    if (get(this.enabled)) {
      this.enabled.set(false);
      this.host.setStatus('msg', `Stopped editing ${this.nameOf(get(this.selected)!)}`);
    } else {
      const f = get(this.focus);
      if (f.length) this.select(f[f.length - 1]);
      else this.select(null);
    }
    this.preview.set({ boxes: this.modelBox() });
  }

  /** World-space box of the open group (null at the top level). */
  focusBox(): { lo: V3; hi: V3 } | null {
    const f = get(this.focus);
    const ps = get(this.enabled) ? this.selectionPlacements() : f.length ? this.host.placements().filter((p) => p.path?.includes(f[f.length - 1])) : [];
    if (!ps.length || !this.host.file) return null;
    const bs = ps.map((p) => placementBounds(this.host.file!, p));
    return { lo: [0, 1, 2].map((i) => Math.min(...bs.map((b) => b.lo[i]))) as V3, hi: [0, 1, 2].map((i) => Math.max(...bs.map((b) => b.hi[i]))) as V3 };
  }

  // ---- Scripting / assistant API -------------------------------------------------------

  /** Set voxels of one model in its own coordinates (colour 0 erases). One undo step. */
  setVoxels(modelId: number, voxels: [number, number, number, number][], label = 'Edit voxels') {
    const vol = this.volume(modelId);
    const diff: Diff = new Map();
    for (const [x, y, z, c] of voxels) {
      if (!vol.inside(x, y, z)) continue;
      const i = vol.index(x, y, z);
      const before = diff.get(i)?.[0] ?? vol.cells[i];
      diff.set(i, [before, c]);
    }
    for (const [i, [a, b]] of diff) if (a === b) diff.delete(i);
    if (diff.size === 0) return 0;
    this.history.run(this.diffCommand(modelId, diff, label));
    return diff.size;
  }

  /** Change one palette colour (RGBA bytes). */
  setColor(index: number, rgba: [number, number, number, number], label = `Colour ${index}`) {
    const file = this.host.file!;
    const before = Array.from(file.palette.subarray(index * 4, index * 4 + 4)) as [number, number, number, number];
    if (before.every((v, i) => v === rgba[i])) return;
    const set = (c: number[]) => {
      file.palette.set(c, index * 4);
      this.host.materialsChanged();
    };
    this.history.run({ label, apply: () => set(rgba), revert: () => set(before) });
  }

  /** Replace one palette entry's material (MATL keys, e.g. {_type: '_metal', _rough: '0.2'}). */
  setMaterial(index: number, dict: VoxDict, label = `Material ${index}`) {
    const file = this.host.file!;
    const before = file.materials.get(index);
    const set = (d: VoxDict | undefined) => {
      if (d) file.materials.set(index, d);
      else file.materials.delete(index);
      this.host.materialsChanged();
    };
    this.history.run({ label, apply: () => set({ _type: '_diffuse', ...dict }), revert: () => set(before) });
  }

  /** Add an empty model of the given size centred at `at` (world). Returns its model id. */
  addModel(size: V3, at: V3, name = 'model') {
    const file = this.host.file!;
    const root = file.nodes.get(0);
    const groupId = root?.kind === 'transform' ? root.childId : -1;
    if (file.nodes.get(groupId)?.kind !== 'group') throw new Error('This file has no scene group to add models to.');
    const next = Math.max(-1, ...file.nodes.keys()) + 1;
    const modelId = file.models.length;
    const model = { size: size.map((v) => Math.max(1, Math.min(256, Math.round(v)))) as V3, voxels: new Uint8Array(0) };
    const layerId = Math.min(...[...file.layers.keys(), 0]);
    const trn = { kind: 'transform' as const, id: next, attrs: { _name: name }, childId: next + 1, layerId, frames: [{ rotation: IDENTITY_ROT, translation: at.map(Math.round) as V3 }] };
    const shp = { kind: 'shape' as const, id: next + 1, attrs: {}, models: [{ modelId }] };
    const group = () => file.nodes.get(groupId) as GroupNode;
    const apply = () => {
      file.models[modelId] = model;
      file.nodes.set(trn.id, trn);
      file.nodes.set(shp.id, shp);
      group().childIds.push(next);
      this.host.structureChanged();
      this.selected.set(trn.id);
    };
    const revert = () => {
      group().childIds = group().childIds.filter((c) => c !== next);
      file.nodes.delete(trn.id);
      file.nodes.delete(shp.id);
      file.models.length = modelId;
      this.selected.set(null);
      this.host.structureChanged();
    };
    this.history.run({ label: `New model "${name}"`, apply, revert });
    return modelId;
  }

  /**
   * Replace an object's transform frames (its position, rotation and keyframes). One frame with
   * no `frame` number makes it static. Translations are relative to its parent, like the file.
   */
  setTransform(nodeId: number, frames: TransformFrame[], label = 'Move object') {
    const file = this.host.file!;
    const node = file.nodes.get(nodeId);
    if (node?.kind !== 'transform') throw new Error(`No object with id ${nodeId}`);
    const before = node.frames;
    const after = frames.map((f) => ({ ...f, attrs: undefined }));
    const set = (fr: TransformFrame[]) => {
      node.frames = fr;
      this.host.structureChanged();
    };
    this.history.run({ label, apply: () => set(after), revert: () => set(before) });
  }

  private transform(nodeId: number) {
    const node = this.host.file!.nodes.get(nodeId);
    if (node?.kind !== 'transform') throw new Error(`No object with id ${nodeId}`);
    return node;
  }

  /** Move an object by whole voxels. Keyframed objects move every key, keeping the animation. */
  moveObject(nodeId: number, delta: V3, label = 'Move object') {
    if (delta.every((d) => d === 0)) return;
    const node = this.transform(nodeId);
    this.setTransform(nodeId, node.frames.map((f) => ({ ...f, translation: f.translation.map((v, i) => v + Math.round(delta[i])) as V3 })), label);
  }

  /** Turn an object about Z by quarter turns (1 = 90° counter-clockwise from above), in place. */
  rotateObject(nodeId: number, quarterTurns: number, label = 'Rotate object') {
    const turns = ((Math.round(quarterTurns) % 4) + 4) % 4;
    if (!turns) return;
    const node = this.transform(nodeId);
    let r: Rot3 = [1, 0, 0, 0, 1, 0, 0, 0, 1];
    for (let i = 0; i < turns; i++) r = mulRot(ROT_Z90, r);
    this.setTransform(nodeId, node.frames.map((f) => ({ ...f, rotation: mulRot(r, f.rotation) })), label);
  }

  /**
   * Change a model's box size. `offset` shifts its voxels inside the new box (e.g. grow it
   * downwards by [0, 0, 4] with a size 4 taller); voxels that fall outside are cut. Every object
   * showing this model is moved so its voxels stay where they were in the world.
   */
  resizeModel(modelId: number, size: V3, offset: V3 = [0, 0, 0], label = 'Resize model') {
    const file = this.host.file!;
    const old = file.models[modelId];
    if (!old) throw new Error(`No model ${modelId}`);
    const ns = size.map((v) => Math.max(1, Math.min(256, Math.round(v)))) as V3;
    const off = offset.map(Math.round) as V3;
    const kept: number[] = [];
    for (let i = 0; i < old.voxels.length; i += 4) {
      const x = old.voxels[i] + off[0], y = old.voxels[i + 1] + off[1], z = old.voxels[i + 2] + off[2];
      if (x >= 0 && y >= 0 && z >= 0 && x < ns[0] && y < ns[1] && z < ns[2]) kept.push(x, y, z, old.voxels[i + 3]);
    }
    const next = { size: ns, voxels: new Uint8Array(kept) };
    // Pivots sit at floor(size / 2), so compensate each object that shows only this model.
    const shift = [0, 1, 2].map((i) => Math.floor(ns[i] / 2) - Math.floor(old.size[i] / 2) - off[i]);
    const moves: { node: TransformNode; before: TransformFrame[]; after: TransformFrame[] }[] = [];
    for (const n of file.nodes.values()) {
      if (n.kind !== 'transform') continue;
      const child = file.nodes.get(n.childId);
      if (child?.kind !== 'shape' || !child.models.every((m) => m.modelId === modelId)) continue;
      moves.push({ node: n, before: n.frames, after: n.frames.map((f) => ({ ...f, attrs: undefined, translation: f.translation.map((v, i) => v + applyRot(f.rotation, shift)[i]) as V3 })) });
    }
    const set = (model: typeof old, which: 'before' | 'after') => {
      file.models[modelId] = model;
      for (const m of moves) m.node.frames = m[which];
      this.host.structureChanged();
    };
    this.history.run({ label, apply: () => set(next, 'after'), revert: () => set(old, 'before') });
    return { size: ns, voxels: kept.length / 4, cut: old.voxels.length / 4 - kept.length / 4 };
  }

  /** Rename, hide or show an object, or put it on another layer. */
  setObject(nodeId: number, change: { name?: string; hidden?: boolean; layer?: number }, label = 'Object') {
    const node = this.transform(nodeId);
    const before = { attrs: { ...node.attrs }, layerId: node.layerId };
    const attrs = { ...node.attrs };
    if (change.name !== undefined) { if (change.name) attrs._name = change.name; else delete attrs._name; }
    if (change.hidden !== undefined) { if (change.hidden) attrs._hidden = '1'; else delete attrs._hidden; }
    const layerId = change.layer ?? node.layerId;
    if (change.layer !== undefined && !this.host.file!.layers.has(change.layer)) throw new Error(`No layer ${change.layer}`);
    const set = (a: VoxDict, l: number) => {
      node.attrs = a;
      node.layerId = l;
      this.host.structureChanged();
    };
    this.history.run({ label, apply: () => set(attrs, layerId), revert: () => set(before.attrs, before.layerId) });
  }

  /** Rename, hide or show a layer (MagicaVoxel's 16 layers). */
  setLayer(layerId: number, change: { name?: string; hidden?: boolean }, label = `Layer ${layerId}`) {
    const file = this.host.file!;
    const before = file.layers.get(layerId) ?? { id: layerId, attrs: {}, hidden: false };
    const attrs = { ...before.attrs };
    if (change.name !== undefined) { if (change.name) attrs._name = change.name; else delete attrs._name; }
    if (change.hidden !== undefined) attrs._hidden = change.hidden ? '1' : '0';
    const after = { id: layerId, attrs, hidden: attrs._hidden === '1' };
    const existed = file.layers.has(layerId);
    const set = (l: typeof before | null) => {
      if (l) file.layers.set(layerId, l);
      else file.layers.delete(layerId);
      this.host.structureChanged();
    };
    this.history.run({ label, apply: () => set(after), revert: () => set(existed ? before : null) });
  }

  /** Store (or with null, clear) one of the file's ten camera slots. One undo step. */
  setCamera(id: number, attrs: VoxDict | null, label = `Camera slot ${id}`) {
    const file = this.host.file!;
    const before = file.cameras.find((c) => c.id === id)?.attrs ?? null;
    const set = (a: VoxDict | null) => {
      file.cameras = file.cameras.filter((c) => c.id !== id);
      if (a) file.cameras = [...file.cameras, { id, attrs: { ...a } }].sort((x, y) => x.id - y.id);
      this.host.camerasChanged?.();
    };
    this.history.run({ label, apply: () => set(attrs), revert: () => set(before) });
  }

  /** The group directly holding a node, if any. */
  parentGroup(nodeId: number): GroupNode | null {
    for (const n of this.host.file!.nodes.values()) if (n.kind === 'group' && n.childIds.includes(nodeId)) return n;
    return null;
  }

  /** The scene's top group (under root transform 0). */
  private rootGroup(): GroupNode {
    const file = this.host.file!;
    const root = file.nodes.get(0);
    const g = root?.kind === 'transform' ? file.nodes.get(root.childId) : undefined;
    if (g?.kind !== 'group') throw new Error('This file has no scene group.');
    return g;
  }

  /** A transform and everything below it, in depth-first order. */
  subtree(nodeId: number): SceneNode[] {
    const file = this.host.file!;
    const out: SceneNode[] = [];
    const visit = (id: number) => {
      const n = file.nodes.get(id);
      if (!n || out.includes(n)) return;
      out.push(n);
      if (n.kind === 'transform') visit(n.childId);
      else if (n.kind === 'group') n.childIds.forEach(visit);
    };
    visit(nodeId);
    return out;
  }

  /**
   * Add copies of `nodes` (a subtree whose first node is a transform) with fresh node ids and
   * copies of their models, under `parent`. Returns the new root's id. Not undoable on its own.
   */
  private insertCopy(nodes: SceneNode[], models: Map<number, VoxModel>, parent: GroupNode, place: (f: TransformFrame[]) => TransformFrame[]): { root: number; nodeIds: number[]; modelIds: number[] } {
    const file = this.host.file!;
    let next = Math.max(-1, ...file.nodes.keys()) + 1;
    const ids = new Map(nodes.map((n) => [n.id, next++]));
    const modelIds = new Map<number, number>();
    for (const [old, m] of models) {
      modelIds.set(old, file.models.length);
      file.models.push({ size: [...m.size] as V3, voxels: m.voxels.slice() });
    }
    nodes.forEach((n, i) => {
      const id = ids.get(n.id)!;
      if (n.kind === 'transform') {
        const frames = n.frames.map((f) => ({ ...f, attrs: undefined }));
        file.nodes.set(id, { ...n, id, attrs: { ...n.attrs }, childId: ids.get(n.childId) ?? -1, frames: i === 0 ? place(frames) : frames });
      } else if (n.kind === 'group') {
        file.nodes.set(id, { ...n, id, attrs: { ...n.attrs }, childIds: n.childIds.map((c) => ids.get(c)!).filter((c) => c !== undefined) });
      } else {
        file.nodes.set(id, { ...n, id, attrs: { ...n.attrs }, models: n.models.map((m) => ({ ...m, attrs: undefined, modelId: modelIds.get(m.modelId) ?? m.modelId })) });
      }
    });
    const root = ids.get(nodes[0].id)!;
    parent.childIds.push(root);
    return { root, nodeIds: [...ids.values()], modelIds: [...modelIds.values()] };
  }

  /** Undo for insertCopy: remove the nodes, and the models if they're still the last ones. */
  private removeCopy(parent: GroupNode, made: { root: number; nodeIds: number[]; modelIds: number[] }) {
    const file = this.host.file!;
    parent.childIds = parent.childIds.filter((c) => c !== made.root);
    for (const id of made.nodeIds) file.nodes.delete(id);
    if (made.modelIds.length && made.modelIds.at(-1) === file.models.length - 1) file.models.length = made.modelIds[0];
  }

  private modelsOf(nodes: SceneNode[]) {
    const file = this.host.file!;
    const models = new Map<number, VoxModel>();
    for (const n of nodes) if (n.kind === 'shape') for (const m of n.models) if (file.models[m.modelId]) models.set(m.modelId, file.models[m.modelId]);
    return models;
  }

  /** Duplicate an object or group next to the original (its own copy of the voxels). */
  duplicate(nodeId: number, offset?: V3): number {
    const nodes = this.subtree(nodeId);
    if (nodes[0]?.kind !== 'transform') throw new Error(`No object with id ${nodeId}`);
    const parent = this.parentGroup(nodeId);
    if (!parent) throw new Error("The scene's root can't be duplicated.");
    // Default: beside the original, past its width.
    const before = this.selectionPlacementsOf(nodeId);
    let off = offset;
    if (!off) {
      const b = before.map((p) => placementBounds(this.host.file!, p));
      const w = b.length ? Math.max(...b.map((x) => x.hi[0])) - Math.min(...b.map((x) => x.lo[0])) + 1 : 8;
      off = [w + 2, 0, 0];
    }
    const o = off;
    let made: ReturnType<VoxelEditor['insertCopy']> | null = null;
    this.history.run({
      label: `Duplicate ${nodes[0].attrs._name ?? 'object'}`,
      apply: () => {
        made = this.insertCopy(nodes, this.modelsOf(nodes), parent, (fr) => fr.map((f) => ({ ...f, translation: f.translation.map((v, i) => v + o[i]) as V3 })));
        this.host.structureChanged();
        this.select(made.root);
      },
      revert: () => {
        if (made) this.removeCopy(parent, made);
        this.selected.set(nodeId);
        this.host.structureChanged();
      },
    });
    return made!.root;
  }

  private selectionPlacementsOf(nodeId: number) {
    return this.host.placements().filter((p) => p.nodeId === nodeId || p.path?.includes(nodeId));
  }

  /** Remove an object or group from the scene (its models stay until the file is saved). */
  deleteObject(nodeId: number) {
    const parent = this.parentGroup(nodeId);
    if (!parent || nodeId === 0) throw new Error("The scene's root can't be deleted.");
    const name = this.host.file!.nodes.get(nodeId)?.attrs._name ?? 'object';
    const at = parent.childIds.indexOf(nodeId);
    this.history.run({
      label: `Delete ${name}`,
      apply: () => {
        parent.childIds = parent.childIds.filter((c) => c !== nodeId);
        if (get(this.selected) === nodeId) this.selected.set(null);
        this.host.structureChanged();
      },
      revert: () => {
        parent.childIds.splice(at, 0, nodeId);
        this.host.structureChanged();
      },
    });
  }

  /** Copy an object or group to the clipboard (kept in this browser, so it pastes into other files too). */
  copy(nodeId: number): Clip {
    const clip = this.makeClip(nodeId);
    Clipboard.save(clip);
    this.host.setStatus('msg', `Copied ${clip.name}`);
    return clip;
  }

  /** An object or group as a clip (its nodes, models and colours), without touching the clipboard. */
  makeClip(nodeId: number): Clip {
    const file = this.host.file!;
    const nodes = this.subtree(nodeId);
    if (nodes[0]?.kind !== 'transform') throw new Error(`No object with id ${nodeId}`);
    const models = this.modelsOf(nodes);
    const used = new Set<number>();
    for (const m of models.values()) for (let i = 3; i < m.voxels.length; i += 4) used.add(m.voxels[i]);
    const b = this.selectionPlacementsOf(nodeId).map((p) => placementBounds(file, p));
    const clip: Clip = {
      kind: 'magic-mirror-clip',
      name: nodes[0].attrs._name ?? 'object',
      nodes: nodes.map((n) => (n.kind === 'transform' ? { ...n, frames: n.frames.map((f) => ({ ...f, attrs: undefined })) } : n.kind === 'shape' ? { ...n, models: n.models.map((m) => ({ ...m, attrs: undefined })) } : n)),
      models: [...models].map(([id, m]) => ({ id, size: m.size, voxels: toBase64(m.voxels) })),
      colors: [...used].map((i) => ({ index: i, rgba: Array.from(file.palette.subarray(i * 4, i * 4 + 4)), material: file.materials.get(i) })),
      bottom: b.length ? Math.min(...b.map((x) => x.lo[2])) : 0,
      center: b.length ? ([0, 1].map((i) => Math.round((Math.min(...b.map((x) => x.lo[i])) + Math.max(...b.map((x) => x.hi[i]))) / 2)) as [number, number]) : [0, 0],
      extent: b.length ? ([0, 1].map((i) => Math.max(...b.map((x) => x.hi[i])) - Math.min(...b.map((x) => x.lo[i])) + 1) as [number, number]) : [8, 8],
    };
    return clip;
  }

  /**
   * Paste the clipboard into the top group, centred at (x, y) with its bottom on the ground.
   * Colours keep their look: an index whose colour differs here is mapped to a matching or free
   * palette slot (taking its material along).
   */
  paste(at: [number, number], clip = Clipboard.load(), bottom?: number): number | null {
    if (!clip) return null;
    const file = this.host.file!;
    const parent = this.rootGroup();
    // Colour mapping: keep an index whose colour already matches, reuse an exact match elsewhere,
    // and put the rest in free slots, side by side when possible so a block of colours (all the
    // terrain, say) stays a block in this palette too.
    const same = (i: number, rgba: number[]) => rgba.every((v, k) => file.palette[i * 4 + k] === v);
    const usedHere = new Set<number>();
    for (const m of file.models) for (let i = 3; i < m.voxels.length; i += 4) usedHere.add(m.voxels[i]);
    const remap = new Map<number, number>();
    const newColors: { index: number; rgba: number[]; material?: VoxDict }[] = [];
    const homeless: typeof clip.colors = [];
    for (const c of [...clip.colors].sort((a, b) => a.index - b.index)) {
      if (same(c.index, c.rgba)) continue;
      let to = -1;
      for (let i = 1; i < 256 && to < 0; i++) if (same(i, c.rgba)) to = i;
      if (to >= 0) remap.set(c.index, to);
      else homeless.push(c);
    }
    const isFree = (i: number) => !usedHere.has(i) && !remap.has(i) && ![...remap.values()].includes(i);
    let run = -1;
    for (let start = 1; start + homeless.length <= 256 && run < 0 && homeless.length; start++) {
      let ok = true;
      for (let k = 0; k < homeless.length && ok; k++) ok = isFree(start + k);
      if (ok) run = start;
    }
    homeless.forEach((c, k) => {
      let to = run >= 0 ? run + k : -1;
      for (let i = 1; i < 256 && to < 0; i++) if (isFree(i) && !newColors.some((n) => n.index === i)) to = i;
      if (to < 0) to = c.index; // palette full: keep the index
      if (to !== c.index) remap.set(c.index, to);
      newColors.push({ index: to, rgba: c.rgba, material: c.material });
      usedHere.add(to);
    });
    const models = new Map<number, VoxModel>();
    for (const m of clip.models) {
      const v = Uint8Array.from(atob(m.voxels), (ch) => ch.charCodeAt(0));
      for (let i = 3; i < v.length; i += 4) v[i] = remap.get(v[i]) ?? v[i];
      models.set(m.id, { size: m.size as V3, voxels: v });
    }
    const ground = bottom ?? this.host.grid?.origin[2] ?? 0;
    // Pasting where it came from would hide it inside the original: put it alongside instead.
    if (bottom === undefined && Math.abs(at[0] - clip.center[0]) < 2 && Math.abs(at[1] - clip.center[1]) < 2) at = [at[0] + (clip.extent?.[0] ?? 8) + 2, at[1]];
    const shift: V3 = [Math.round(at[0]) - clip.center[0], Math.round(at[1]) - clip.center[1], ground - clip.bottom];
    const oldColors = newColors.map((c) => ({ index: c.index, rgba: Array.from(file.palette.subarray(c.index * 4, c.index * 4 + 4)), material: file.materials.get(c.index) }));
    const setColors = (list: typeof newColors) => {
      for (const c of list) {
        file.palette.set(c.rgba, c.index * 4);
        if (c.material) file.materials.set(c.index, c.material);
        else file.materials.delete(c.index);
      }
      if (list.length) this.host.materialsChanged();
    };
    let made: ReturnType<VoxelEditor['insertCopy']> | null = null;
    this.history.run({
      label: `${clip.kind === 'magic-mirror-clip' && clip.fromLibrary ? 'Place' : 'Paste'} ${clip.name}`,
      apply: () => {
        setColors(newColors);
        made = this.insertCopy(clip.nodes as SceneNode[], models, parent, (fr) => fr.map((f) => ({ ...f, translation: f.translation.map((v, i) => v + shift[i]) as V3 })));
        this.host.structureChanged();
        this.select(made.root);
      },
      revert: () => {
        if (made) this.removeCopy(parent, made);
        setColors(oldColors);
        this.selected.set(null);
        this.host.structureChanged();
      },
    });
    if (remap.size) this.host.setStatus('msg', `Pasted ${clip.name}; ${remap.size} colour${remap.size > 1 ? 's' : ''} moved to free palette slots`);
    return made!.root;
  }

  /** Run several edits as one undo step. */
  group(label: string, fn: () => void) {
    const start = this.history.size;
    fn();
    this.history.squash(start, label);
  }

  private diffCommand(modelId: number, diff: Diff, label: string): Command {
    const write = (k: 0 | 1) => {
      const vol = this.volume(modelId);
      for (const [i, d] of diff) vol.cells[i] = d[k];
      vol.pack();
      this.host.modelsChanged([modelId]);
    };
    return { label, apply: () => write(1), revert: () => write(0) };
  }

  // ---- Pointer tool ----------------------------------------------------------------------

  private ray(u: number, v: number, aspect: number) {
    const cam = this.host.cameraFrame();
    return cam ? cameraRay(cam, u, v, aspect) : null;
  }

  /** What's under a point of the render (u, v in 0..1): a voxel, or the ground. */
  pickAt(u: number, v: number, aspect: number): GridHit | null {
    const r = this.ray(u, v, aspect);
    return r && this.host.grid ? castRay(this.host.grid, r.origin, r.dir) : null;
  }

  /** Which placed model owns a world voxel (the last one drawn there, like the baker). */
  ownerOf(cell: V3): PlacedModel | null {
    const file = this.host.file!;
    const ps = this.host.placements();
    for (let i = ps.length - 1; i >= 0; i--) {
      const l = worldToModel(file, ps[i], cell);
      if (this.volume(ps[i].modelId).get(...l)) return ps[i];
    }
    return null;
  }

  private toWorld(p: PlacedModel, l: V3): V3 {
    const s = this.host.file!.models[p.modelId].size, r = p.rotation;
    const d = [l[0] - Math.floor(s[0] / 2), l[1] - Math.floor(s[1] / 2), l[2] - Math.floor(s[2] / 2)];
    return [0, 1, 2].map((i) => r[i * 3] * d[0] + r[i * 3 + 1] * d[1] + r[i * 3 + 2] * d[2] + p.translation[i]) as V3;
  }

  // ---- Brushes (model edit) ---------------------------------------------------------------

  /** A world direction in the model's own axes. */
  private toModelDir(p: PlacedModel, n: V3): V3 {
    const r = p.rotation;
    return [0, 1, 2].map((j) => r[j] * n[0] + r[3 + j] * n[1] + r[6 + j] * n[2]) as V3;
  }

  /** The mode in effect: Shift swaps Attach and Erase for as long as it's held, like MagicaVoxel. */
  private effectiveMode(shift: boolean): EditMode {
    const m = get(this.mode);
    if (shift && m === 'attach') return 'erase';
    if (shift && m === 'erase') return 'attach';
    return m;
  }

  /** The Pattern brush's stamp, rotated, with the colour rule applied. */
  private patternStamp(): { p: V3; c: number }[] {
    const pat = get(this.pattern);
    if (!pat?.length) return [];
    const o = get(this.options);
    const rot = B.rotatePattern(pat, o.patternRot);
    return o.patternColors === 'palette' ? rot.map((x) => ({ p: x.p, c: get(this.color) })) : rot;
  }

  /**
   * The cells (and colours) a brush stroke changes, in model space, before Mirror and Axis.
   * `base` is the cell clicked (or, when attaching, the empty cell in front of it).
   */
  private brushCells(p: PlacedModel, st: NonNullable<VoxelEditor['stroke']>, end?: V3): { cells: V3[]; colors?: number[] } {
    const file = this.host.file!;
    const vol = this.volume(p.modelId);
    const o = get(this.options);
    const brush = get(this.brush);
    const mode = st.mode;
    const start = worldToModel(file, p, st.start.base);
    const nl = this.toModelDir(p, st.start.normal);
    const ax = nl.findIndex((v) => v !== 0);
    if (brush === 'voxel') return { cells: B.voxelCells(vol, start, nl, mode, o) };
    if (brush === 'face') {
      if (st.start.hit.ground) return { cells: [] };
      return { cells: B.faceCells(vol, worldToModel(file, p, st.start.hit.cell), nl, mode, o, st.layers ?? 1) };
    }
    if (brush === 'pattern') {
      const placed = B.placePattern(this.patternStamp(), start, nl);
      return { cells: placed.map((x) => x.p), colors: placed.map((x) => x.c) };
    }
    const e = end ? worldToModel(file, p, end) : start;
    if (brush === 'box') return { cells: B.boxCells(start, e, ax) };
    // Line: a line, or a square or circle from its centre.
    if (o.lineShape !== 'line') return { cells: B.centreCells(start, e, ax, o.lineShape) };
    return { cells: B.lineCells(start, e) };
  }

  /** Apply Mirror and Axis modes, and keep what's inside the model. */
  private expand(modelId: number, cells: V3[], colors?: number[]): { cells: V3[]; colors?: number[] } {
    const vol = this.volume(modelId);
    const m = get(this.mirror), a = get(this.axis);
    if (colors && (m.x || m.y || m.z || a.x || a.y || a.z)) {
      // Patterns keep their colours: mirror each stamped cell with its colour.
      const out: V3[] = [], cols: number[] = [];
      cells.forEach((c, i) => {
        for (const q of B.axisCells(vol.size, B.mirrorCells(vol.size, [c], m), a)) if (vol.inside(...q)) { out.push(q); cols.push(colors[i]); }
      });
      return { cells: out, colors: cols };
    }
    const all = B.axisCells(vol.size, B.mirrorCells(vol.size, cells, m), a);
    if (!colors) return { cells: all.filter((c) => vol.inside(...c)) };
    const keep = all.map((c, i) => [c, colors[i]] as const).filter(([c]) => vol.inside(...c));
    return { cells: keep.map((k) => k[0]), colors: keep.map((k) => k[1]) };
  }

  /** Write cells into the stroke (Attach fills empty cells, Paint recolours solid ones, Erase clears). */
  private addToStroke(cells: V3[], colors?: number[]) {
    const st = this.stroke!;
    const vol = this.volume(st.modelId);
    const ex = this.expand(st.modelId, cells, colors);
    const mode = st.mode;
    let changed = false;
    ex.cells.forEach((cell, k) => {
      const i = vol.index(...cell);
      const now = vol.cells[i];
      const c = mode === 'erase' ? 0 : (ex.colors?.[k] ?? get(this.color));
      if (mode === 'paint' && now === 0) return;
      if (mode === 'attach' && now !== 0) return;
      if (now === c) return;
      if (!st.diff.has(i)) st.diff.set(i, [now, c]);
      else st.diff.get(i)![1] = c;
      vol.cells[i] = c;
      changed = true;
    });
    if (changed) {
      vol.pack();
      this.host.modelsChanged([st.modelId]);
    }
  }

  /** Undo the stroke so far (to redraw it, e.g. when a face extrusion gets deeper). */
  private rewindStroke() {
    const st = this.stroke!;
    const vol = this.volume(st.modelId);
    for (const [i, [a]] of st.diff) vol.cells[i] = a;
    st.diff.clear();
    vol.pack();
    this.host.modelsChanged([st.modelId]);
  }

  /** Replace a model's cells (same size) with an undoable diff. */
  private commitCells(modelId: number, next: Uint8Array, label: string) {
    const vol = this.volume(modelId);
    const diff: Diff = new Map();
    for (let i = 0; i < next.length; i++) if (next[i] !== vol.cells[i]) diff.set(i, [vol.cells[i], next[i]]);
    if (!diff.size) return 0;
    this.history.run(this.diffCommand(modelId, diff, `${label}: ${diff.size} voxels`));
    return diff.size;
  }

  // ---- Edit commands on the model being edited (the selection, or the whole model) ----------

  private editing(): { p: PlacedModel; vol: ModelVolume; sel: Set<number> | null } | null {
    const p = this.selectedPlacement();
    if (!get(this.enabled) || !p) {
      this.host.setStatus('msg', 'Double-click a model to edit it first');
      return null;
    }
    const s = get(this.voxelSelection);
    return { p, vol: this.volume(p.modelId), sel: s && s.modelId === p.modelId && s.cells.size ? s.cells : null };
  }

  /** Full: fill the model (or the selection's box) with the current colour. */
  full() {
    const e = this.editing();
    if (e) this.commitCells(e.p.modelId, B.opFull(e.vol, get(this.color), e.sel), 'Full');
  }
  /** Fill: paint every voxel (or the selection) with the current colour. */
  fill() {
    const e = this.editing();
    if (e) this.commitCells(e.p.modelId, B.opFill(e.vol, get(this.color), e.sel), 'Fill');
  }
  /** Delete the selected voxels, or all of them. */
  deleteVoxels() {
    const e = this.editing();
    if (!e) return;
    this.commitCells(e.p.modelId, B.opDelete(e.vol, e.sel), e.sel ? 'Delete selection' : 'Clear model');
    this.voxelSelection.set(null);
  }
  private transformed(label: string, r: { cells: Uint8Array; moved: Set<number> }, modelId: number, hadSel: boolean) {
    this.commitCells(modelId, r.cells, label);
    if (hadSel) this.voxelSelection.set({ modelId, cells: r.moved });
    this.preview.set({ boxes: this.modelBox() });
  }
  flip(axis: number) {
    const e = this.editing();
    if (e) this.transformed(`Flip ${'XYZ'[axis]}`, B.opFlip(e.vol, axis, e.sel), e.p.modelId, !!e.sel);
  }
  loop(axis: number, step = 1) {
    const e = this.editing();
    if (e) this.transformed(`Loop ${step > 0 ? '+' : '-'}${'XYZ'[axis]}`, B.opLoop(e.vol, axis, step, e.sel), e.p.modelId, !!e.sel);
  }
  /** Rotate a quarter turn about an axis: the selection in place, or the whole model (its size turns too). */
  rotate(axis: number) {
    const e = this.editing();
    if (!e) return;
    const r = B.opRotate(e.vol, axis, e.sel);
    if (e.sel) return this.transformed(`Rotate ${'XYZ'[axis]}`, r, e.p.modelId, true);
    const voxels: number[] = [];
    const [sx, sy] = r.size;
    for (let i = 0; i < r.cells.length; i++) if (r.cells[i]) voxels.push(i % sx, Math.floor(i / sx) % sy, Math.floor(i / (sx * sy)), r.cells[i]);
    this.replaceModel(e.p.modelId, r.size, new Uint8Array(voxels), `Rotate model ${'XYZ'[axis]}`);
  }

  /** Swap in new voxels (and size) for a model, keeping it centred where it was. One undo step. */
  private replaceModel(modelId: number, size: V3, voxels: Uint8Array, label: string) {
    const file = this.host.file!;
    const old = file.models[modelId];
    const next = { size, voxels };
    const shift = [0, 1, 2].map((i) => Math.floor(size[i] / 2) - Math.floor(old.size[i] / 2));
    const moves: { node: TransformNode; before: TransformFrame[]; after: TransformFrame[] }[] = [];
    for (const n of file.nodes.values()) {
      if (n.kind !== 'transform') continue;
      const child = file.nodes.get(n.childId);
      if (child?.kind !== 'shape' || !child.models.every((m) => m.modelId === modelId)) continue;
      moves.push({ node: n, before: n.frames, after: n.frames.map((f) => ({ ...f, attrs: undefined, translation: f.translation.map((v, i) => v + applyRot(f.rotation, shift)[i] - shift[i]) as V3 })) });
    }
    const set = (model: VoxModel, which: 'before' | 'after') => {
      file.models[modelId] = model;
      for (const m of moves) m.node.frames = m[which];
      this.host.structureChanged();
    };
    this.voxelSelection.set(null);
    this.history.run({ label, apply: () => set(next, 'after'), revert: () => set(old, 'before') });
  }

  // ---- Voxel selection --------------------------------------------------------------------

  private setSelection(modelId: number, cells: number[], op: 'set' | 'add' | 'remove') {
    const cur = get(this.voxelSelection);
    const base = op === 'set' || cur?.modelId !== modelId ? new Set<number>() : new Set(cur.cells);
    for (const i of cells) if (op === 'remove') base.delete(i); else base.add(i);
    this.voxelSelection.set(base.size ? { modelId, cells: base } : null);
    this.host.setStatus('msg', base.size ? `${base.size} voxels selected` : 'Nothing selected');
    this.preview.set({ boxes: this.modelBox() });
  }
  selectAll() {
    const e = this.editing();
    if (!e) return;
    const all: number[] = [];
    for (let i = 0; i < e.vol.cells.length; i++) if (e.vol.cells[i]) all.push(i);
    this.setSelection(e.p.modelId, all, 'set');
  }
  invertSelection() {
    const e = this.editing();
    if (!e) return;
    const out: number[] = [];
    for (let i = 0; i < e.vol.cells.length; i++) if (e.vol.cells[i] && !e.sel?.has(i)) out.push(i);
    this.setSelection(e.p.modelId, out, 'set');
  }
  deselectVoxels() {
    this.voxelSelection.set(null);
    this.preview.set({ boxes: this.modelBox() });
  }
  /** Use the selected voxels (or the whole model) as the Pattern brush's stamp. */
  patternFromSelection() {
    const e = this.editing();
    if (!e) return;
    const idx = e.sel ? [...e.sel] : Array.from({ length: e.vol.cells.length }, (_, i) => i).filter((i) => e.vol.cells[i]);
    if (!idx.length) return this.host.setStatus('msg', 'Nothing to make a pattern from');
    const pts = idx.map((i) => ({ p: B.coords(e.vol, i), c: e.vol.cells[i] }));
    const lo = [0, 1, 2].map((a) => Math.min(...pts.map((x) => x.p[a])));
    this.pattern.set(pts.map((x) => ({ p: [x.p[0] - lo[0], x.p[1] - lo[1], x.p[2] - lo[2]] as V3, c: x.c })));
    this.brush.set('pattern');
    if (get(this.mode) === 'select') this.mode.set('attach');
    this.host.setStatus('msg', `Pattern: ${pts.length} voxels. Click to stamp it; + / - , 9 / 0 turn it`);
  }
  /** Turn the pattern a quarter turn about x (0), y (1) or z (2). */
  turnPattern(axis: number, dir = 1) {
    this.options.update((o) => { const r = [...o.patternRot] as V3; r[axis] = (r[axis] + dir + 4) % 4; return { ...o, patternRot: r }; });
  }

  /** Boxes around a set of placed models. */
  private boundsOf(ps: PlacedModel[]): { min: V3; max: V3 } | null {
    if (!ps.length || !this.host.file) return null;
    const bs = ps.map((p) => placementBounds(this.host.file!, p));
    return { min: [0, 1, 2].map((i) => Math.min(...bs.map((b) => b.lo[i]))) as V3, max: [0, 1, 2].map((i) => Math.max(...bs.map((b) => b.hi[i]))) as V3 };
  }

  /** The object a click on this placed model picks: at the open level, or the nearest enclosing level. */
  private pickLevel(p: PlacedModel): number | null {
    let f = get(this.focus);
    let node = this.levelOf(p, f);
    while (node === null && f.length) {
      f = f.slice(0, -1);
      node = this.levelOf(p, f);
    }
    return node;
  }

  private startMove(nodeId: number, r: { origin: V3; dir: V3 }, hit: GridHit | null, vertical: boolean) {
    // Drag on the horizontal plane through the clicked point; with Shift, up and down.
    const t = hit ? hit.t : 0;
    const at = [0, 1, 2].map((i) => r.origin[i] + r.dir[i] * t) as V3;
    let axis = 2, plane = hit ? at[2] : this.host.grid!.origin[2];
    if (vertical) {
      const cam = this.host.cameraFrame()!;
      axis = Math.abs(cam.forward[0]) > Math.abs(cam.forward[1]) ? 0 : 1;
      plane = at[axis];
    }
    const from = planeCell(r.origin, r.dir, axis, plane);
    if (from) this.moving = { nodeId, axis, plane, from, delta: [0, 0, 0] };
  }

  /** Pointer pressed on the render (u, v in 0..1). Returns true if the editor used it; false lets the view orbit. */
  pointerDown(u: number, v: number, aspect: number, e: { ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey?: boolean }): boolean {
    if (!this.host.grid || !this.host.file) return false;
    const r = this.ray(u, v, aspect);
    if (!r) return false;
    const hit = castRay(this.host.grid, r.origin, r.dir);
    if (e.altKey && !(get(this.mode) === 'select' && e.shiftKey)) {
      // Eyedropper.
      if (hit && !hit.ground) {
        const c = this.host.grid.getWorld(...hit.cell);
        if (c) this.color.set(c);
      }
      return true;
    }
    const owner = hit && !hit.ground ? this.ownerOf(hit.cell) : null;
    if (!get(this.enabled)) {
      // World view: a click selects at the open level; dragging the selection moves it.
      // Empty space orbits (a click there without dragging deselects; see click()).
      if (!owner) return false;
      const node = this.pickLevel(owner);
      if (node === null) return false;
      if (node !== get(this.selected)) this.select(node);
      this.startMove(node, r, hit, !!e.shiftKey);
      return true;
    }
    const p = this.selectedPlacement();
    if (!p || !hit) return false;
    const onModel = owner?.nodeId === p.nodeId;
    const vol = this.volume(p.modelId);
    const axis = hit.normal.findIndex((x) => x !== 0);

    // Ctrl+drag moves voxels (the selection, or all) across the face's plane; Ctrl+Shift+drag
    // moves them out along it.
    if (e.ctrlKey || e.metaKey) {
      if (!onModel) return true;
      const face = hit.cell[axis] + (hit.normal[axis] > 0 ? 1 : 0);
      let plane = { axis, plane: face };
      let along: number | null = null;
      if (e.shiftKey) {
        const cam = this.host.cameraFrame()!;
        const other = [0, 1, 2].filter((a) => a !== axis).sort((a, b) => Math.abs(cam.forward[b]) - Math.abs(cam.forward[a]))[0];
        plane = { axis: other, plane: hit.cell[other] + 0.5 };
        along = axis;
      }
      const from = planeCell(r.origin, r.dir, plane.axis, plane.plane);
      if (!from) return true;
      const s = get(this.voxelSelection);
      this.voxMove = { modelId: p.modelId, orig: vol.cells.slice(), axis: plane.axis, plane: plane.plane, from, along, sel: s?.modelId === p.modelId && s.cells.size ? s.cells : null, delta: [0, 0, 0] };
      return true;
    }

    if (get(this.mode) === 'select') {
      const o = get(this.options);
      const op = e.shiftKey && e.altKey ? 'remove' : e.shiftKey ? 'add' : 'set';
      if (o.select === 'region') {
        if (onModel) this.setSelection(p.modelId, B.regionCells(vol, worldToModel(this.host.file, p, hit.cell), this.toModelDir(p, hit.normal), o.region), op);
        else if (op === 'set') this.deselectVoxels();
        return true;
      }
      this.selDrag = { modelId: p.modelId, kind: o.select, base: hit.cell, axis, plane: hit.cell[axis] + 0.5, uv: [u, v], op };
      return true;
    }

    const mode = this.effectiveMode(!!e.shiftKey);
    if (mode !== 'attach' && !onModel) return true;
    const base: V3 = mode === 'attach' ? [hit.cell[0] + hit.normal[0], hit.cell[1] + hit.normal[1], hit.cell[2] + hit.normal[2]] : hit.cell;
    const brush = get(this.brush);
    const names = { attach: 'Attach', erase: 'Erase', paint: 'Paint', select: 'Select' };
    this.stroke = { modelId: p.modelId, diff: new Map(), label: `${names[mode]} (${brush})`, mode, start: { base, axis, plane: base[axis] + 0.5, hit, normal: hit.normal } };
    if (brush === 'face') {
      // Dragging pulls the face out (or pushes it in) more layers, along a plane through the normal.
      const cam = this.host.cameraFrame()!;
      const other = [0, 1, 2].filter((a) => a !== axis).sort((a, b) => Math.abs(cam.forward[b]) - Math.abs(cam.forward[a]))[0];
      const from = planeCell(r.origin, r.dir, other, hit.cell[other] + 0.5);
      if (from) this.stroke.layerPlane = { axis: other, plane: hit.cell[other] + 0.5, from };
      this.stroke.layers = 1;
    }
    const lineLike = brush === 'box' || (brush === 'line' && !(get(this.options).lineMode === 'project' && get(this.options).lineShape === 'line'));
    if (lineLike) this.preview.set({ boxes: [...this.modelBox(), { min: base, max: base, kind: 'target' }] });
    else {
      const c = this.brushCells(p, this.stroke);
      this.addToStroke(c.cells, c.colors);
      this.stroke.last = base;
    }
    return true;
  }

  /** A click that didn't drag, on empty space (the editor didn't take the press). */
  click() {
    if (!get(this.enabled) && get(this.selected) !== null) this.select(null);
  }

  /** Double-click: open the group under the cursor, or start editing the model; on empty space, step out. */
  doubleClick(u: number, v: number, aspect: number) {
    if (!this.host.grid || !this.host.file) return;
    const r = this.ray(u, v, aspect);
    const hit = r && castRay(this.host.grid, r.origin, r.dir);
    const owner = hit && !hit.ground ? this.ownerOf(hit.cell) : null;
    if (get(this.enabled)) {
      if (owner?.nodeId !== undefined && owner.nodeId !== get(this.selected)) this.select(owner.nodeId, { edit: true });
      else if (!owner) this.exit();
      return;
    }
    if (!owner) return this.exit();
    const node = this.pickLevel(owner);
    if (node === null) return;
    if (this.isGroup(node)) {
      this.enter(node);
      const inner = this.levelOf(owner);
      if (inner !== null) this.select(inner);
    } else this.select(node, { edit: true });
    this.hover(u, v, aspect);
  }

  pointerMove(u: number, v: number, aspect: number) {
    const r = this.ray(u, v, aspect);
    if (!r) return;
    if (this.moving) {
      const m = this.moving;
      const now = planeCell(r.origin, r.dir, m.axis, m.plane);
      if (!now) return;
      m.delta = m.axis === 2 ? [now[0] - m.from[0], now[1] - m.from[1], 0] : [0, 0, now[2] - m.from[2]];
      const box = this.boundsOf(this.selectionPlacementsOf(m.nodeId));
      if (box) this.preview.set({ boxes: [...this.modelBox(), { min: box.min.map((x, i) => x + m.delta[i]) as V3, max: box.max.map((x, i) => x + m.delta[i]) as V3, kind: 'target' }] });
      if (m.delta.some((d) => d !== 0)) this.host.setStatus('msg', `Move by ${m.delta.join(', ')}`);
      return;
    }
    const p = this.selectedPlacement();
    if (this.voxMove && p) {
      const m = this.voxMove;
      const now = planeCell(r.origin, r.dir, m.axis, m.plane);
      if (!now) return;
      const d = [0, 1, 2].map((i) => now[i] - m.from[i]) as V3;
      if (m.along !== null) for (let i = 0; i < 3; i++) if (i !== m.along) d[i] = 0;
      if (d.every((x, i) => x === m.delta[i])) return;
      m.delta = d;
      const vol = this.volume(m.modelId);
      const src: B.Cells = { size: vol.size, cells: m.orig, inside: (x, y, z) => vol.inside(x, y, z), index: (x, y, z) => vol.index(x, y, z), get: (x, y, z) => (vol.inside(x, y, z) ? m.orig[vol.index(x, y, z)] : 0) };
      const res = B.opMove(src, this.toModelDir(p, d), m.sel);
      vol.cells.set(res.cells);
      vol.pack();
      this.host.modelsChanged([m.modelId]);
      if (m.sel) this.voxelSelection.set({ modelId: m.modelId, cells: res.moved });
      this.preview.set({ boxes: this.modelBox() });
      this.host.setStatus('msg', `Move voxels by ${d.join(', ')}`);
      return;
    }
    if (this.selDrag) {
      const sd = this.selDrag;
      if (sd.kind === 'rect') {
        sd.endUv = [u, v];
        this.preview.set({ boxes: this.modelBox(), rect: [sd.uv[0], sd.uv[1], u, v] });
      } else {
        const end = planeCell(r.origin, r.dir, sd.axis, sd.plane);
        if (!end) return;
        sd.end = end;
        this.preview.set({ boxes: [...this.modelBox(), { min: [0, 1, 2].map((i) => Math.min(sd.base[i], end[i])) as V3, max: [0, 1, 2].map((i) => Math.max(sd.base[i], end[i])) as V3, kind: 'target' }] });
      }
      return;
    }
    if (!this.stroke) return this.hover(u, v, aspect);
    const st = this.stroke;
    if (!p) return;
    const brush = get(this.brush), o = get(this.options);
    if (brush === 'face') {
      const lp = st.layerPlane;
      if (!lp) return;
      const now = planeCell(r.origin, r.dir, lp.axis, lp.plane);
      if (!now) return;
      const ax = st.start.axis, sign = st.start.normal[ax];
      const n = Math.max(1, 1 + Math.round((now[ax] - lp.from[ax]) * sign * (st.mode === 'erase' ? -1 : 1)));
      if (n === st.layers) return;
      st.layers = n;
      this.rewindStroke();
      const c = this.brushCells(p, st);
      this.addToStroke(c.cells, c.colors);
      this.host.setStatus('msg', `${st.mode === 'erase' ? 'Push in' : 'Pull out'} ${n} layer${n > 1 ? 's' : ''}`);
      return;
    }
    if (brush === 'box' || (brush === 'line' && !(o.lineMode === 'project' && o.lineShape === 'line'))) {
      // Shapes stay on the plane where the drag began.
      const end = planeCell(r.origin, r.dir, st.start.axis, st.start.plane);
      if (!end) return;
      st.end = end;
      const c = this.expand(p.modelId, this.brushCells(p, st, end).cells);
      const w = c.cells.slice(0, 20000).map((x) => this.toWorld(p, x));
      const boxes: Preview['boxes'] = [...this.modelBox()];
      if (w.length && w.length <= 600) for (const x of w) boxes.push({ min: x, max: x, kind: 'target' });
      else if (w.length) boxes.push({ min: [0, 1, 2].map((i) => Math.min(...w.map((x) => x[i]))) as V3, max: [0, 1, 2].map((i) => Math.max(...w.map((x) => x[i]))) as V3, kind: 'target' });
      this.preview.set({ boxes });
      return;
    }
    // Voxel and Pattern brushes paint as you drag (Attach stays on the plane it started on, so it
    // doesn't climb towards the camera); a projected Line follows the surface.
    let base: V3 | null = null;
    if (st.mode === 'attach' && brush !== 'line') base = planeCell(r.origin, r.dir, st.start.axis, st.start.plane);
    else {
      const hit = castRay(this.host.grid!, r.origin, r.dir);
      if (hit && (st.mode === 'attach' || this.ownerOf(hit.cell)?.nodeId === p.nodeId))
        base = st.mode === 'attach' ? [hit.cell[0] + hit.normal[0], hit.cell[1] + hit.normal[1], hit.cell[2] + hit.normal[2]] : hit.cell;
    }
    if (!base || (st.last && base.every((x, i) => x === st.last![i]))) return this.hover(u, v, aspect);
    if (brush === 'line') {
      // Projected line: join to the last point so fast drags don't leave gaps.
      const file = this.host.file!;
      const cells = st.last ? B.lineCells(worldToModel(file, p, st.last), worldToModel(file, p, base)) : [worldToModel(file, p, base)];
      this.addToStroke(cells);
    } else {
      const c = this.brushCells(p, { ...st, start: { ...st.start, base } });
      this.addToStroke(c.cells, c.colors);
    }
    st.last = base;
    this.hover(u, v, aspect);
  }

  pointerUp() {
    if (this.moving) {
      const m = this.moving;
      this.moving = null;
      if (m.delta.some((d) => d !== 0)) this.moveObject(m.nodeId, m.delta, `Move ${this.nameOf(m.nodeId)} by ${m.delta.join(', ')}`);
      this.preview.set({ boxes: this.modelBox() });
      return;
    }
    if (this.voxMove) {
      const m = this.voxMove;
      this.voxMove = null;
      const vol = this.volume(m.modelId);
      const diff: Diff = new Map();
      for (let i = 0; i < m.orig.length; i++) if (m.orig[i] !== vol.cells[i]) diff.set(i, [m.orig[i], vol.cells[i]]);
      if (diff.size) this.history.push(this.diffCommand(m.modelId, diff, `Move voxels by ${m.delta.join(', ')}`));
      this.preview.set({ boxes: this.modelBox() });
      return;
    }
    if (this.selDrag) {
      const sd = this.selDrag;
      this.selDrag = null;
      const p = this.selectedPlacement();
      if (!p) return;
      const vol = this.volume(p.modelId), file = this.host.file!;
      let cells: number[] = [];
      if (sd.kind === 'box') {
        const a = worldToModel(file, p, sd.base), b = worldToModel(file, p, sd.end ?? sd.base);
        cells = B.boxSelect(vol, a, b, this.toModelDir(p, (() => { const n: V3 = [0, 0, 0]; n[sd.axis] = 1; return n; })()).findIndex((x) => x !== 0));
      } else if (sd.endUv) {
        // Every voxel whose centre falls inside the dragged screen rectangle.
        const cam = this.host.cameraFrame();
        if (cam) {
          const u0 = Math.min(sd.uv[0], sd.endUv[0]), u1 = Math.max(sd.uv[0], sd.endUv[0]);
          const v0 = Math.min(sd.uv[1], sd.endUv[1]), v1 = Math.max(sd.uv[1], sd.endUv[1]);
          const aspect = this.lastAspect || 1;
          for (let i = 0; i < vol.cells.length; i++) {
            if (!vol.cells[i]) continue;
            const wc = this.toWorld(p, B.coords(vol, i));
            const q = project(cam, [wc[0] + 0.5, wc[1] + 0.5, wc[2] + 0.5], aspect);
            if (q && q[0] >= u0 && q[0] <= u1 && q[1] >= v0 && q[1] <= v1) cells.push(i);
          }
        }
      }
      this.setSelection(p.modelId, cells, sd.op);
      return;
    }
    const st = this.stroke;
    if (!st) return;
    const p = this.selectedPlacement();
    const brush = get(this.brush), o = get(this.options);
    if (p && (brush === 'box' || (brush === 'line' && !(o.lineMode === 'project' && o.lineShape === 'line')))) {
      const c = this.brushCells(p, st, st.end ?? st.start.base);
      this.addToStroke(c.cells, c.colors);
    }
    this.stroke = null;
    for (const [i, [a, b]] of st.diff) if (a === b) st.diff.delete(i);
    if (st.diff.size) this.history.push(this.diffCommand(st.modelId, st.diff, `${st.label}: ${st.diff.size} voxels`));
    this.preview.set({ boxes: this.modelBox() });
  }

  /** Outlines that stay up: the open group, the selection, and selected voxels. */
  private modelBox(): Preview['boxes'] {
    const out: Preview['boxes'] = [];
    if (!this.host.file) return out;
    if (!get(this.enabled) && get(this.focus).length) {
      const f = this.focusBox();
      if (f) out.push({ min: f.lo, max: f.hi, kind: 'focus' });
    }
    const sel = this.boundsOf(this.selectionPlacements());
    if (sel) out.push({ ...sel, kind: 'model' });
    const vs = get(this.voxelSelection);
    const p = this.selectedPlacement();
    if (get(this.enabled) && vs && p && vs.modelId === p.modelId && vs.cells.size) {
      const vol = this.volume(p.modelId);
      // Each selected voxel when there are few; otherwise the box around them.
      if (vs.cells.size <= 1500) for (const i of vs.cells) { const w = this.toWorld(p, B.coords(vol, i)); out.push({ min: w, max: w, kind: 'select' }); }
      else {
        const b = B.bounds(vol, vs.cells);
        const a = this.toWorld(p, b.lo), c = this.toWorld(p, b.hi);
        out.push({ min: [0, 1, 2].map((i) => Math.min(a[i], c[i])) as V3, max: [0, 1, 2].map((i) => Math.max(a[i], c[i])) as V3, kind: 'select' });
      }
    }
    return out;
  }

  private lastAspect = 0;

  hover(u: number, v: number, aspect: number) {
    if (!this.host.grid || !this.host.file) return;
    this.lastAspect = aspect;
    const r = this.ray(u, v, aspect);
    const boxes = this.modelBox();
    const hit = r && castRay(this.host.grid, r.origin, r.dir);
    if (!get(this.enabled)) {
      // World view: outline what a click would select.
      const owner = hit && !hit.ground ? this.ownerOf(hit.cell) : null;
      const node = owner ? this.pickLevel(owner) : null;
      if (node !== null && node !== get(this.selected)) {
        const b = this.boundsOf(this.selectionPlacementsOf(node));
        if (b) boxes.push({ ...b, kind: 'hover' });
      }
      this.preview.set({ boxes });
      return;
    }
    const p = this.selectedPlacement();
    if (hit && p) {
      const mode = get(this.mode);
      const onModel = !hit.ground && this.ownerOf(hit.cell)?.nodeId === p.nodeId;
      if (mode === 'select') {
        if (onModel) boxes.push({ min: hit.cell, max: hit.cell, kind: 'target' });
      } else if (mode === 'attach' || onModel) {
        // What a click here would change.
        const base: V3 = mode === 'attach' ? [hit.cell[0] + hit.normal[0], hit.cell[1] + hit.normal[1], hit.cell[2] + hit.normal[2]] : hit.cell;
        const axis = hit.normal.findIndex((x) => x !== 0);
        const st = { modelId: p.modelId, diff: new Map(), label: '', mode, start: { base, axis, plane: base[axis] + 0.5, hit, normal: hit.normal } } as NonNullable<VoxelEditor['stroke']>;
        const c = this.expand(p.modelId, this.brushCells(p, st).cells);
        const w = c.cells.slice(0, 8192).map((x) => this.toWorld(p, x));
        if (w.length > 0 && w.length <= 400) for (const x of w) boxes.push({ min: x, max: x, kind: 'target' });
        else if (w.length) boxes.push({ min: [0, 1, 2].map((i) => Math.min(...w.map((x) => x[i]))) as V3, max: [0, 1, 2].map((i) => Math.max(...w.map((x) => x[i]))) as V3, kind: 'target' });
      }
    }
    this.preview.set({ boxes });
  }

  leave() {
    if (!this.stroke && !this.selDrag) this.preview.set({ boxes: this.modelBox() });
  }
}
