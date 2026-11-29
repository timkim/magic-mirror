import { describe, expect, it } from 'vitest';
import { parseVox } from '../src/vox/parser';
import { SceneBaker, buildVoxelGrid } from '../src/vox/scene';
import { writeVox } from '../src/vox/writer';
import { serializeVox } from '../src/vox/serialize';
import { History } from '../src/edit/history';
import { VoxelEditor, type EditorHost } from '../src/edit/editor';
import { castRay } from '../src/edit/pick';
import { emptyScene } from '../src/vox/empty';
import { cameraFromSlot, slotFromCamera } from '../src/vox/renderSettings';
import type { SettingValue } from '../src/core/settings';

function setup() {
  const file = parseVox(writeVox({ objects: [{ name: 'box', size: [4, 4, 4], voxels: [[0, 0, 0, 3], [3, 3, 3, 3]], translation: [10, 0, 2], rotation: 17 }] }));
  let baker = new SceneBaker(file);
  const host: EditorHost = {
    file,
    get grid() { return baker.grid; },
    placements: () => baker.placements,
    cameraFrame: () => null,
    modelsChanged: (ids) => { if (!baker.refreshModels(ids)) baker = new SceneBaker(file); },
    materialsChanged: () => {},
    structureChanged: () => { baker = new SceneBaker(file); },
    setStatus: () => {},
  };
  const history = new History();
  return { file, host, history, editor: new VoxelEditor(host, history), baker: () => baker };
}

describe('VoxelEditor', () => {
  it('edits a model, keeps the grid in step, and undoes', () => {
    const { file, history, editor, baker } = setup();
    expect(editor.setVoxels(0, [[1, 1, 1, 9], [2, 2, 2, 9], [0, 0, 0, 0]], 'test')).toBe(3);
    const full = buildVoxelGrid(file);
    expect(baker().grid.voxelCount).toBe(3);
    expect(Array.from(baker().grid.toDense()).filter(Boolean).length).toBe(full.voxelCount);
    history.undo();
    expect(baker().grid.voxelCount).toBe(2);
    history.redo();
    expect(parseVox(serializeVox(file)).models[0].voxels.length / 4).toBe(3);
  });

  it('finds the owning model of a voxel through its rotation', () => {
    const { editor, baker } = setup();
    const g = baker().grid;
    const i = g.toDense().findIndex(Boolean);
    const cx = (i % g.dims[0]) + g.origin[0], cy = Math.floor(i / g.dims[0]) % g.dims[1] + g.origin[1];
    const hit = castRay(g, [cx + 0.5, cy + 0.5, 100], [0, 0, -1]);
    expect(hit && !hit.ground).toBe(true);
    expect(editor.ownerOf(hit!.cell)?.modelId).toBe(0);
  });

  it('adds a model to an empty scene and undoes it', () => {
    const file = emptyScene();
    let baker = new SceneBaker(file);
    const history = new History();
    const ed = new VoxelEditor({ file, get grid() { return baker.grid; }, placements: () => baker.placements, cameraFrame: () => null, modelsChanged: (ids) => { if (!baker.refreshModels(ids)) baker = new SceneBaker(file); }, materialsChanged: () => {}, structureChanged: () => { baker = new SceneBaker(file); }, setStatus: () => {} }, history);
    const id = ed.addModel([8, 8, 8], [0, 0, 4], 'tower');
    ed.setVoxels(id, [[0, 0, 0, 5], [7, 7, 7, 5]]);
    expect(baker.grid.voxelCount).toBe(2);
    const again = parseVox(serializeVox(file));
    expect(buildVoxelGrid(again).voxelCount).toBe(2);
    history.undo();
    history.undo();
    expect(baker.placements.length).toBe(0);
  });

  it('moves, rotates and resizes objects in place, and edits layers', () => {
    const { file, history, editor, baker } = setup();
    const node = baker().placements[0].nodeId!;
    const world = () => { const g = baker().grid, out: string[] = []; g.toDense().forEach((c, i) => { if (c) out.push([i % g.dims[0] + g.origin[0], Math.floor(i / g.dims[0]) % g.dims[1] + g.origin[1], Math.floor(i / (g.dims[0] * g.dims[1])) + g.origin[2]].join(',')); }); return out.sort(); };
    const before = world();

    editor.moveObject(node, [3, -2, 1]);
    expect(world()).toEqual(before.map((p) => { const [x, y, z] = p.split(',').map(Number); return [x + 3, y - 2, z + 1].join(','); }).sort());
    history.undo();
    expect(world()).toEqual(before);

    // Growing the box (and shifting voxels inside it) must not move anything in the world.
    const r = editor.resizeModel(0, [7, 6, 9], [2, 1, 3]);
    expect(r.cut).toBe(0);
    expect(world()).toEqual(before);
    // Shrinking cuts voxels outside the box, but keeps the rest in place.
    history.undo();
    const cut = editor.resizeModel(0, [2, 2, 2]);
    expect(cut.cut).toBe(1);
    expect(before).toEqual(expect.arrayContaining(world()));
    history.undo();

    editor.rotateObject(node, 2);
    expect(world()).not.toEqual(before);
    editor.rotateObject(node, 2);
    expect(world()).toEqual(before);

    editor.setObject(node, { hidden: true });
    expect(baker().placements.length).toBe(0);
    history.undo();
    editor.setLayer(0, { name: 'Buildings', hidden: true });
    expect(baker().placements.length).toBe(0);
    const again = parseVox(serializeVox(file));
    expect(again.layers.get(0)?.attrs._name).toBe('Buildings');
    expect(again.layers.get(0)?.hidden).toBe(true);
    history.undo();
    expect(baker().placements.length).toBe(1);
  });

  it('duplicates, deletes, copies and pastes across files with different palettes', () => {
    const { file, history, editor, baker } = setup();
    const node = baker().placements[0].nodeId!;
    const count = baker().grid.voxelCount;
    const dup = editor.duplicate(node);
    expect(baker().placements.length).toBe(2);
    expect(baker().grid.voxelCount).toBe(count * 2);
    expect(file.models.length).toBe(2); // its own copy of the voxels
    editor.setVoxels(baker().placements.find((p) => p.nodeId === dup)!.modelId, [[1, 1, 1, 9]]);
    expect(baker().grid.voxelCount).toBe(count * 2 + 1); // the original is untouched
    editor.deleteObject(node);
    expect(baker().placements.length).toBe(1);
    // Saving drops the now-unused model and renumbers.
    const saved = parseVox(serializeVox(file));
    expect(saved.models.length).toBe(1);
    expect(buildVoxelGrid(saved).voxelCount).toBe(count + 1);
    history.undo();
    expect(baker().placements.length).toBe(2);

    // Copy from this file, paste into another whose colour 3 is different.
    file.palette.set([250, 10, 10, 255], 3 * 4); // a colour the other file doesn't have
    const clip = editor.copy(node);
    const other = setup();
    other.file.palette.set([1, 2, 3, 255], 3 * 4);
    const pasted = other.editor.paste([100, 100], clip)!;
    const p = other.baker().placements.find((q) => q.nodeId === pasted)!;
    const v = other.file.models[p.modelId].voxels;
    const idx = v[3];
    expect(idx).not.toBe(3); // moved to a slot that has the original colour
    expect(Array.from(other.file.palette.subarray(idx * 4, idx * 4 + 4))).toEqual(Array.from(file.palette.subarray(12, 16)));
    const b = other.baker().grid;
    expect(b.origin[2]).toBe(other.baker().grid.origin[2]);
    other.history.undo();
    expect(other.baker().placements.length).toBe(1);
    expect(Array.from(other.file.palette.subarray(idx * 4, idx * 4 + 4))).not.toEqual(Array.from(file.palette.subarray(12, 16)));
  });

  it('opens groups one level at a time, down to editing a model, and steps back out', () => {
    const file = parseVox(writeVox({ objects: [
      { name: 'house', size: [2, 2, 2], voxels: [[0, 0, 0, 1]], translation: [0, 0, 1] },
      { name: 'door', size: [2, 2, 2], voxels: [[0, 0, 0, 2]], translation: [10, 0, 1] },
      { name: 'roof', size: [2, 2, 2], voxels: [[0, 0, 0, 3]], translation: [20, 0, 1] },
    ] }));
    // Put door (4) and roof (6) in a group "street" (10 -> 11).
    const top = file.nodes.get(1) as { childIds: number[] };
    top.childIds = [2, 10];
    file.nodes.set(10, { kind: 'transform', id: 10, attrs: { _name: 'street' }, childId: 11, layerId: 0, frames: [{ rotation: [1, 0, 0, 0, 1, 0, 0, 0, 1], translation: [0, 0, 0] }] });
    file.nodes.set(11, { kind: 'group', id: 11, attrs: {}, childIds: [4, 6] });
    const baker = new SceneBaker(file);
    const ed = new VoxelEditor({ file, get grid() { return baker.grid; }, placements: () => baker.placements, cameraFrame: () => null, modelsChanged: () => {}, materialsChanged: () => {}, structureChanged: () => {}, setStatus: () => {} }, new History());
    const door = baker.placements.find((p) => p.nodeId === 4)!;
    const get = <T>(s: { subscribe(f: (v: T) => void): () => void }) => { let v!: T; s.subscribe((x) => (v = x))(); return v; };

    // World view, top level: the door belongs to the group.
    expect(ed.levelOf(door)).toBe(10);
    expect(ed.useTool()).toBe(false); // nothing selected yet
    ed.select(10);
    expect(ed.useTool()).toBe(false); // a group can't be edited
    ed.enter();
    expect(get(ed.focus)).toEqual([10]);
    expect(ed.levelOf(door)).toBe(4);
    ed.select(4);
    ed.enter();
    expect(get(ed.enabled)).toBe(true);
    expect(ed.focusBox()).toEqual({ lo: [9, -1, 0], hi: [10, 0, 1] });

    // Esc: stop editing, then close the group (selecting it), then deselect.
    ed.exit();
    expect([get(ed.enabled), get(ed.selected), get(ed.focus)]).toEqual([false, 4, [10]]);
    ed.exit();
    expect([get(ed.selected), get(ed.focus)]).toEqual([10, []]);
    ed.exit();
    expect(get(ed.selected)).toBe(null);

    // Selecting something deep (from the outliner) opens the groups around it.
    ed.select(6, { edit: true });
    expect([get(ed.focus), get(ed.enabled)]).toEqual([[10], true]);
    ed.select(2);
    expect([get(ed.focus), get(ed.enabled)]).toEqual([[], false]);
  });

  it('stores the view in a camera slot that loads back the same, and undoes it', () => {
    const { file, editor, history } = setup();
    const view: Record<string, SettingValue> = { 'cam.target': [10, -4, 8], 'cam.pitch': 30, 'cam.yaw': -135, 'cam.distance': 120, 'cam.fov': 40, 'cam.orthoSize': 90, 'cam.projection': 'pers' };
    editor.setCamera(3, slotFromCamera((k) => view[k]));
    const back = cameraFromSlot(parseVox(serializeVox(file)), 3);
    for (const k of ['cam.target', 'cam.pitch', 'cam.yaw', 'cam.distance', 'cam.fov', 'cam.projection']) expect(back[k]).toEqual(view[k]);
    // Orthographic keeps its zoom.
    const orth: Record<string, SettingValue> = { ...view, 'cam.projection': 'orth' };
    editor.setCamera(3, slotFromCamera((k) => orth[k], file.cameras.find((c) => c.id === 3)!.attrs));
    expect(cameraFromSlot(file, 3)['cam.orthoSize']).toBe(90);
    history.undo();
    history.undo();
    expect(file.cameras.find((c) => c.id === 3)).toBeUndefined();
  });
});
