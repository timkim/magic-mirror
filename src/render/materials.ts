// Packs the palette and MATL materials into the GPU material table (256 × 12 floats).

import type { VoxDict } from '../vox/types';

export const MATERIAL_FLOATS = 16;

const TYPES: Record<string, number> = { _diffuse: 0, _metal: 1, _glass: 2, _emit: 3, _blend: 4, _media: 5, _cloud: 5 };

/** MagicaVoxel palettes are sRGB; the path tracer works in linear light. */
export function srgbToLinear(c: number): number {
  const v = c / 255;
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
}

function num(d: VoxDict | undefined, key: string, fallback: number) {
  if (!d || d[key] === undefined) return fallback;
  const v = Number(d[key]);
  return Number.isFinite(v) ? v : fallback;
}

export function buildMaterialTable(palette: Uint8Array, materials: Map<number, VoxDict>): Float32Array {
  const out = new Float32Array(256 * MATERIAL_FLOATS);
  for (let i = 0; i < 256; i++) {
    const o = i * MATERIAL_FLOATS;
    const m = materials.get(i);
    out[o + 0] = srgbToLinear(palette[i * 4]);
    out[o + 1] = srgbToLinear(palette[i * 4 + 1]);
    out[o + 2] = srgbToLinear(palette[i * 4 + 2]);
    out[o + 3] = palette[i * 4 + 3] / 255;
    const type = TYPES[m?._type ?? '_diffuse'] ?? 0;
    out[o + 4] = type;
    // MagicaVoxel leaves _rough out of the file when it is 0 (as it does _g): missing means smooth.
    out[o + 5] = num(m, '_rough', 0);
    // Older files store metalness in _weight; newer ones use _metal.
    out[o + 6] = type === 1 ? num(m, '_metal', num(m, '_weight', 1)) : num(m, '_metal', 0);
    out[o + 7] = type === 3 ? num(m, '_emit', num(m, '_weight', 1)) : 0;
    // _ri is the real refractive index; _ior stores it minus one. MagicaVoxel leaves both out of
    // the file at index 1 (as it does _rough at 0): a material it saved (it has _trans) without
    // them bends and reflects nothing. Other files without them get the default 1.3.
    const noIndex = m !== undefined && (m._trans !== undefined || m._alpha !== undefined) ? 0 : 0.3;
    out[o + 8] = num(m, '_ri', num(m, '_ior', noIndex) + 1);
    out[o + 9] = num(m, '_flux', 0);
    out[o + 10] = num(m, '_sp', num(m, '_spec', 0.5));
    // How see-through the surface is: glass defaults to clear, blend to opaque.
    // Media (_media/_cloud) are entered every time; blend uses its _trans.
    out[o + 11] = type === 2 ? num(m, '_trans', num(m, '_alpha', 1)) : type === 5 ? 1 : type === 4 ? num(m, '_trans', num(m, '_alpha', 0)) : 0;
    out[o + 12] = num(m, '_d', 0); // density of the medium inside (see the scales in pathtrace.wgsl.ts)
    // What fills the voxel (mirrors rust/src/materials.rs media_kind): 0 absorb, 1 scatter,
    // 2 emissive, 3 subsurface; glass, blend and cloud only. Absorb is the default for all three:
    // MagicaVoxel leaves _media_type out of the file for it (a Cloud saved as Absorb has none).
    const named: Record<string, number> = { _absorb: 0, _scatter: 1, _emit: 2, _sss: 3 };
    const numbered = m?._media !== undefined ? parseInt(m._media, 10) : NaN;
    const kind = m?._media_type !== undefined && named[m._media_type] !== undefined ? named[m._media_type] : numbered >= 0 && numbered <= 3 ? numbered : 0;
    out[o + 13] = type === 2 || type === 4 || type === 5 ? kind : 0;
    out[o + 14] = num(m, '_g', 0); // phase anisotropy
    out[o + 15] = type === 3 ? num(m, '_ldr', 0) : 0;
    out[o + 15] = 0;
  }
  return out;
}
