import { describe, expect, it } from 'vitest';
import * as B from '../src/edit/brush';
import { ModelVolume } from '../src/edit/volume';
import { parseVox } from '../src/vox/parser';
import { SceneBaker } from '../src/vox/scene';
import { writeVox } from '../src/vox/writer';
import { History } from '../src/edit/history';
import { VoxelEditor } from '../src/edit/editor';

type V3 = [number, number, number];
function vol(size: V3, voxels: [number, number, number, number][] = []) {
  return new ModelVolume({ size, voxels: new Uint8Array(voxels.flat()) });
}
const o = (x: Partial<B.BrushOptions> = {}) => ({ ...B.DEFAULT_OPTIONS, ...x });

describe('brushes', () => {
  it('voxel brush shapes', () => {
    const v = vol([9, 9, 9]);
    expect(B.voxelCells(v, [4, 4, 4], [0, 0, 1], 'attach', o({ size: 2 })).length).toBe(27);
    expect(B.voxelCells(v, [4, 4, 4], [0, 0, 1], 'attach', o({ size: 2, voxelShape: 'square' })).length).toBe(9);
    expect(B.voxelCells(v, [4, 4, 4], [0, 0, 1], 'attach', o({ size: 3, voxelShape: 'disc' })).length).toBe(21);
    expect(B.voxelCells(v, [4, 4, 4], [0, 0, 1], 'attach', o({ size: 2, voxelShape: 'sphere' })).length).toBe(19);
  });

  it('surface mode only touches the outside layer', () => {
    const cells: [number, number, number, number][] = [];
    for (let x = 0; x < 5; x++) for (let y = 0; y < 5; y++) for (let z = 0; z < 5; z++) cells.push([x, y, z, 1]);
    const v = vol([7, 7, 7], cells);
    const paint = B.voxelCells(v, [2, 2, 4], [0, 0, 1], 'paint', o({ size: 3, voxelShape: 'surface' }));
    expect(paint.every((p) => v.get(...p) && (p[2] === 4 || p[0] === 0 || p[1] === 0 || p[0] === 4 || p[1] === 4))).toBe(true);
    expect(paint.some((p) => p[2] === 3 && p[0] === 2 && p[1] === 2)).toBe(false);
  });

  it('face brush extrudes the same-coloured face by layers', () => {
    const v = vol([6, 6, 6], [[1, 1, 0, 3], [2, 1, 0, 3], [3, 1, 0, 5]]);
    expect(B.faceCells(v, [1, 1, 0], [0, 0, 1], 'attach', o(), 1)).toEqual([[1, 1, 1], [2, 1, 1]]);
    expect(B.faceCells(v, [1, 1, 0], [0, 0, 1], 'attach', o({ faceMode: 'connected' }), 2).length).toBe(6);
  });

  it('box, line, square and circle', () => {
    expect(B.boxCells([0, 0, 2], [3, 1, 2], 2).length).toBe(8);
    expect(B.lineCells([0, 0, 0], [4, 2, 0]).length).toBe(5);
    expect(B.centreCells([5, 5, 0], [7, 5, 0], 2, 'square').length).toBe(25);
    expect(B.centreCells([5, 5, 0], [7, 5, 0], 2, 'circle').length).toBe(21);
  });

  it('mirror and axis modes', () => {
    expect(B.mirrorCells([10, 10, 10], [[1, 2, 3]], { x: true, y: false, z: false })).toEqual([[1, 2, 3], [8, 2, 3]]);
    expect(B.axisCells([4, 4, 4], [[1, 2, 3]], { x: false, y: false, z: true }).length).toBe(4);
  });

  it('patterns turn and sit on the face', () => {
    const pat = [{ p: [0, 0, 0] as V3, c: 1 }, { p: [2, 0, 0] as V3, c: 2 }];
    const turned = B.rotatePattern(pat, [0, 0, 1]);
    expect(turned.map((x) => x.p).sort()).toEqual([[0, 0, 0], [0, 2, 0]]);
    const placed = B.placePattern(pat, [5, 5, 3], [0, 0, 1]);
    expect(placed.map((x) => x.p)).toEqual([[4, 5, 3], [6, 5, 3]]);
  });

  it('selection: region by volume, face and colour, and box through the model', () => {
    const v = vol([5, 5, 5], [[0, 0, 0, 1], [1, 0, 0, 1], [1, 0, 1, 2], [4, 4, 4, 1]]);
    expect(B.regionCells(v, [0, 0, 0], [0, 0, 1], 'volume').length).toBe(3);
    expect(B.regionCells(v, [0, 0, 0], [0, 0, 1], 'color').length).toBe(3);
    expect(B.boxSelect(v, [0, 0, 0], [1, 0, 0], 2).length).toBe(3);
  });

  it('flip, loop, turn and move', () => {
    const v = vol([4, 2, 1], [[0, 0, 0, 7]]);
    expect(B.coords(v, B.opFlip(v, 0, null).cells.indexOf(7))).toEqual([3, 0, 0]);
    expect(B.coords(v, B.opLoop(v, 0, -1, null).cells.indexOf(7))).toEqual([3, 0, 0]);
    const r = B.opRotate(v, 2, null);
    expect(r.size).toEqual([2, 4, 1]);
    expect(B.opMove(v, [2, 1, 0], null).cells[v.index(2, 1, 0)]).toBe(7);
  });
});

describe('editor commands', () => {
  it('fills, deletes a selection and turns the whole model', () => {
    const file = parseVox(writeVox({ objects: [{ name: 'm', size: [4, 2, 2], voxels: [[0, 0, 0, 3], [3, 1, 1, 3]], translation: [0, 0, 1] }] }));
    let baker = new SceneBaker(file);
    const history = new History();
    const ed = new VoxelEditor({ file, get grid() { return baker.grid; }, placements: () => baker.placements, cameraFrame: () => null, modelsChanged: (ids) => { if (!baker.refreshModels(ids)) baker = new SceneBaker(file); }, materialsChanged: () => {}, structureChanged: () => { baker = new SceneBaker(file); }, setStatus: () => {} }, history);
    ed.select(2, { edit: true });
    ed.color.set(9);
    ed.fill();
    expect(Array.from(file.models[0].voxels).filter((_, i) => i % 4 === 3)).toEqual([9, 9]);
    ed.selectAll();
    ed.invertSelection();
    ed.full();
    expect(file.models[0].voxels.length / 4).toBe(16);
    ed.rotate(2);
    expect(file.models[0].size).toEqual([2, 4, 2]);
    history.undo();
    history.undo();
    history.undo();
    expect(file.models[0].voxels.length / 4).toBe(2);
  });
});
