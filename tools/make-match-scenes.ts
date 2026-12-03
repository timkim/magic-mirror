// Generates the calibration scenes in test-scenes/match/. Each isolates one part of the look
// (sky and sun, glass and media densities, fog) and carries its own camera in slot 0, so
// MagicaVoxel and Magic Prism render the same view. Open one in MagicaVoxel, load camera slot 0,
// render, save the image, then save the file (so it holds MagicaVoxel's full settings) and put
// both in test-scenes/reference/match/.
//
//   npx tsx tools/make-match-scenes.ts

import { mkdirSync, writeFileSync } from 'node:fs';
import { writeVox, type WriterObject } from '../src/vox/writer';

type V = [number, number, number, number];
type Scene = Parameters<typeof writeVox>[0];

function box(sx: number, sy: number, sz: number, c: number): V[] {
  const v: V[] = [];
  for (let z = 0; z < sz; z++) for (let y = 0; y < sy; y++) for (let x = 0; x < sx; x++) v.push([x, y, z, c]);
  return v;
}
function sphere(r: number, c: number): { size: [number, number, number]; voxels: V[] } {
  const d = r * 2;
  const v: V[] = [];
  for (let z = 0; z < d; z++) for (let y = 0; y < d; y++) for (let x = 0; x < d; x++) {
    const dx = x - r + 0.5, dy = y - r + 0.5, dz = z - r + 0.5;
    if (dx * dx + dy * dy + dz * dz <= r * r) v.push([x, y, z, c]);
  }
  return { size: [d, d, d], voxels: v };
}

const base: Record<number, [number, number, number]> = {
  1: [235, 235, 235], 2: [220, 60, 50], 3: [60, 170, 80], 4: [60, 100, 220], 5: [240, 190, 40], 9: [90, 90, 95],
};

// Camera slot 0. Angles are as stored in the file (pitch negative looking down; yaw negated panel yaw).
const cam = (focus: string, pitch: number, yaw: number, radius: number) => ({
  id: 0,
  attrs: { _mode: 'pers', _focus: focus, _angle: `${pitch} ${yaw} 0`, _radius: String(radius), _frustum: '0.414214', _fov: '45' },
});

const scenes: Record<string, Scene> = {};

// --- Sky, sun and shadows -------------------------------------------------------------------
// White slab with a few coloured blocks and a sphere; long shadows fall on the slab. The camera
// sees the horizon and some sky.
function skyObjects(): WriterObject[] {
  return [
    { name: 'slab', size: [80, 80, 2], voxels: box(80, 80, 2, 1), translation: [0, 0, 1] },
    { name: 'red', size: [12, 12, 12], voxels: box(12, 12, 12, 2), translation: [-18, -12, 8] },
    { name: 'green', size: [8, 8, 24], voxels: box(8, 8, 24, 3), translation: [16, -14, 14] },
    { name: 'blue', size: [16, 6, 6], voxels: box(16, 6, 6, 4), translation: [-12, 18, 5] },
    { name: 'white', size: [10, 10, 16], voxels: box(10, 10, 16, 1), translation: [16, 16, 10] },
    { name: 'ball', ...sphere(7, 1), translation: [0, 0, 9] },
  ];
}
const skyCam = cam('0 0 22', -9, 35, 165);
const sun = (pitch: number, yaw: number, i = 1) => ({ _type: '_inf', _i: String(i), _k: '255 255 255', _angle: `${pitch} ${yaw}`, _area: '0.05', _disk: '0' });
for (const [name, ro] of Object.entries({
  'sky-atm-sun60': [sun(60, 120), { _type: '_env', _mode: '1' }],
  'sky-atm-sun25': [sun(25, 120), { _type: '_env', _mode: '1' }],
  'sky-atm-sun06': [sun(6, 120), { _type: '_env', _mode: '1' }],
  // Sun in front of the camera, low: the warm horizon and the sky around the sun.
  'sky-atm-sun06-front': [sun(6, 215), { _type: '_env', _mode: '1' }],
  // Sky light alone (sun off): the colour and strength of shadows' fill light.
  'sky-uni-nosun': [sun(60, 120, 0), { _type: '_uni', _i: '1', _k: '255 255 255' }, { _type: '_env', _mode: '0' }],
} as Record<string, Record<string, string>[]>)) {
  scenes[name] = { objects: skyObjects(), palette: base, renderObjects: ro, cameras: [skyCam] } as Scene;
}

// --- Media densities ------------------------------------------------------------------------
// Three 14-voxel blocks of one medium at densities 0.01, 0.05 and 0.25 (left to right) in front
// of a striped wall, lit from the side by the sun under a plain sky.
function mediaScene(mat: (d: string) => Record<string, string>, colour: [number, number, number]): Scene {
  const stripes: V[] = [];
  for (let z = 0; z < 26; z++) for (let x = 0; x < 84; x++) stripes.push([x, 0, z, [2, 1, 4, 1, 3, 1][Math.floor(x / 4) % 6]], [x, 1, z, 1]);
  const objs: WriterObject[] = [
    { name: 'floor', size: [84, 56, 1], voxels: box(84, 56, 1, 1), translation: [0, 0, 0] },
    { name: 'wall', size: [84, 2, 26], voxels: stripes, translation: [0, 20, 13] },
    { name: 'post', size: [3, 3, 20], voxels: box(3, 3, 20, 9), translation: [0, 12, 10] },
  ];
  const ds = ['0.01', '0.05', '0.25'];
  ds.forEach((_, i) => objs.push({ name: `d${ds[i]}`, size: [14, 14, 14], voxels: box(14, 14, 14, 20 + i), translation: [-26 + i * 26, -2, 8] }));
  const materials: Record<number, Record<string, string>> = {};
  ds.forEach((d, i) => (materials[20 + i] = mat(d)));
  return {
    objects: objs,
    palette: { ...base, 20: colour, 21: colour, 22: colour },
    materials,
    renderObjects: [sun(40, 150), { _type: '_uni', _i: '0.7', _k: '255 255 255' }, { _type: '_env', _mode: '0' }],
    cameras: [cam('0 4 14', -12, 0, 170)],
  } as Scene;
}
const tint: [number, number, number] = [255, 150, 60];
const media = (type: string, mt: string, extra: Record<string, string> = {}) => (d: string) => ({ _type: type, _media_type: mt, _d: d, ...extra });
scenes['media-cloud-absorb'] = mediaScene(media('_media', '_absorb'), tint);
scenes['media-cloud-scatter'] = mediaScene(media('_media', '_scatter', { _g: '0' }), [245, 245, 250]);
scenes['media-cloud-emit'] = mediaScene(media('_media', '_emit'), tint);
scenes['media-cloud-sss'] = mediaScene(media('_media', '_sss', { _g: '0' }), tint);
const glass = { _trans: '1', _rough: '0', _ri: '1.3' };
scenes['media-glass-absorb'] = mediaScene(media('_glass', '_absorb', glass), [80, 160, 255]);
scenes['media-glass-scatter'] = mediaScene(media('_glass', '_scatter', { ...glass, _g: '0' }), [245, 245, 250]);
scenes['media-blend-sss'] = mediaScene(media('_blend', '_sss', { _trans: '0.6', _rough: '0.2', _ri: '1.4', _sp: '0.5', _g: '0' }), [255, 210, 170]);

// --- Fog ------------------------------------------------------------------------------------
for (const [name, d] of [['fog-d005', '0.05'], ['fog-d030', '0.3']] as const) {
  scenes[name] = {
    objects: skyObjects(),
    palette: base,
    renderObjects: [{ ...sun(20, 200), _k: '255 240 220' }, { _type: '_env', _mode: '1' }, { _type: '_fog_uni', _d: d, _k: '255 255 255', _g: '0.5' }],
    cameras: [skyCam],
  } as Scene;
}

// MagicaVoxel's default lens has a little depth of field (_aperture 0.25). It is switched off
// here so blur doesn't hide what each scene measures (the -dof references keep the default).
const lens = { _type: '_lens', _proj: '0', _fov: '45', _aperture: '0', _blade_n: '0', _blade_r: '0' };
mkdirSync('test-scenes/match', { recursive: true });
for (const [name, scene] of Object.entries(scenes)) {
  scene.renderObjects = [...(scene.renderObjects ?? []), lens];
  writeFileSync(`test-scenes/match/${name}.vox`, writeVox(scene));
  console.log(`test-scenes/match/${name}.vox`);
}
