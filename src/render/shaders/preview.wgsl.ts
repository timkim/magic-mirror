// Model view: a fast, non-path-traced look for editing, like MagicaVoxel's Model tab.
// One ray per pixel: palette colour, fixed per-face shading, soft corner shading (ambient
// occlusion from the neighbouring voxels), thin voxel edges and a ground grid.
//
// It reuses the path tracer's header, bindings and voxel traversal (everything before the
// materials section), so both views always agree on the scene and the camera.

import { PATHTRACE_WGSL } from './pathtrace.wgsl';

const MARK = '// ---------- materials ----------';

const PREVIEW_MAIN = /* wgsl */ `
// What's being worked on (the open group, or the model being edited), in world voxels;
// everything outside it is dimmed. hi.w = 1 when set. lo.w: what not to draw (bits: 1 grid,
// 2 ground, 4 edges), so 0 draws everything.
struct Focus { lo: vec4f, hi: vec4f };
@group(0) @binding(8) var<uniform> F: Focus;
// Selected voxels, drawn white with a thin grid: [0..2] the world
// cell of the box's low corner, [3..5] its size, then one bit per cell, x fastest.
@group(0) @binding(10) var<storage, read> sel: array<u32>;

// A set of world cells in \`sel\` starting at word \`base\`: (lo x, y, z, size x, y, z, -, -), then
// one bit per cell of the box. The selection starts at 0; sel[6] is where the focus mask starts
// (0 = none): the voxels of the model being edited, so other objects inside its box are dimmed.
fn inSet(base: u32, w: vec3i) -> bool {
  let lo = vec3i(i32(sel[base]), i32(sel[base + 1u]), i32(sel[base + 2u]));
  let size = vec3i(i32(sel[base + 3u]), i32(sel[base + 4u]), i32(sel[base + 5u]));
  let d = w - lo;
  if (any(d < vec3i(0)) || any(d >= size)) { return false; }
  let k = u32(d.x + size.x * (d.y + size.y * d.z));
  return (sel[base + 8u + k / 32u] & (1u << (k % 32u))) != 0u;
}
fn selected(w: vec3i) -> bool { return inSet(0u, w); }

// Palette index at a grid cell (0 = empty or outside the grid).
fn voxelAt(c: vec3i) -> u32 {
  if (any(c < vec3i(0)) || any(c >= vec3i(P.dims.xyz))) { return 0u; }
  let slot = textureLoad(bricks, c / BRICK, 0).r;
  return brickVoxel(slot, c % BRICK);
}
fn solid(c: vec3i) -> f32 { return select(0.0, 1.0, voxelAt(c) != 0u); }

// Classic per-vertex voxel AO: 0 = fully open, 3 = fully closed corner.
fn cornerAo(a: f32, b: f32, c: f32) -> f32 {
  if (a > 0.5 && b > 0.5) { return 3.0; }
  return a + b + c;
}

fn previewRay(px: vec2f, ro: ptr<function, vec3f>, rd: ptr<function, vec3f>) {
  let size = vec2f(f32(P.misc.x), f32(P.misc.y));
  let ndc = vec2f((px.x / size.x) * 2.0 - 1.0, 1.0 - (px.y / size.y) * 2.0);
  let aspect = size.x / size.y;
  let k = P.camRight.w;
  if (P.camUp.w > 0.5) {
    *ro = P.camPos.xyz + P.camRight.xyz * (ndc.x * k * aspect) + P.camUp.xyz * (ndc.y * k);
    *rd = P.camFwd.xyz;
    return;
  }
  *ro = P.camPos.xyz;
  *rd = normalize(P.camFwd.xyz + P.camRight.xyz * (ndc.x * k * aspect) + P.camUp.xyz * (ndc.y * k));
}

// Width of one pixel, in world units, at distance t along the ray.
fn pixelWorld(t: f32) -> f32 {
  let perPx = 2.0 * P.camRight.w / f32(P.misc.y);
  return select(perPx * t, perPx, P.camUp.w > 0.5);
}

// 1 on a line of half-width w around integer coordinates of x, fading out.
fn gridLine(x: vec2f, w: f32) -> f32 {
  let d = abs(fract(x + 0.5) - 0.5);
  let m = min(d.x, d.y);
  return 1.0 - smoothstep(w * 0.5, w * 1.5, m);
}

fn toLinear(c: vec3f) -> vec3f { return pow(c, vec3f(2.2)); }

@compute @workgroup_size(8, 8)
fn preview(@builtin(global_invocation_id) gid: vec3u) {
  let w = P.misc.x; let hgt = P.misc.y;
  if (gid.x >= w || gid.y >= hgt) { return; }
  var ro: vec3f; var rd: vec3f;
  previewRay(vec2f(gid.xy) + 0.5, &ro, &rd);
  let idx = gid.y * w + gid.x;

  let local = ro - P.gridOrigin.xyz;
  let h = traceGrid(local, rd, BIG, 0u);
  // The ground: a reference plane with a grid (unless switched off).
  let hide = u32(F.lo.w + 0.5);
  let gz = P.gridOrigin.w - P.gridOrigin.z;
  var tg = BIG;
  if (rd.z < 0.0 && (hide & 2u) == 0u) { tg = (gz - local.z) / rd.z; }
  if (tg <= 0.0) { tg = BIG; }

  var col: vec3f;
  if (h.hit && h.t <= tg) {
    let n = h.n;
    let p = local + rd * h.t;
    let cell = vec3i(floor(p - n * 0.5));
    let m = mats[h.id];
    // Tangent axes of the face, and where the hit lies on it (0..1).
    let ni = vec3i(n);
    var t1 = vec3i(1, 0, 0); var t2 = vec3i(0, 1, 0);
    if (abs(n.x) > 0.5) { t1 = vec3i(0, 1, 0); t2 = vec3i(0, 0, 1); }
    else if (abs(n.y) > 0.5) { t1 = vec3i(1, 0, 0); t2 = vec3i(0, 0, 1); }
    let f = p - vec3f(cell);
    let uv = vec2f(dot(f, vec3f(t1)), dot(f, vec3f(t2)));
    // Neighbours one layer out from the face.
    let o = cell + ni;
    let s0 = solid(o - t1); let s1 = solid(o + t1);
    let s2 = solid(o - t2); let s3 = solid(o + t2);
    let c00 = cornerAo(s0, s2, solid(o - t1 - t2));
    let c10 = cornerAo(s1, s2, solid(o + t1 - t2));
    let c01 = cornerAo(s0, s3, solid(o - t1 + t2));
    let c11 = cornerAo(s1, s3, solid(o + t1 + t2));
    let ao = mix(mix(c00, c10, uv.x), mix(c01, c11, uv.x), uv.y);
    let occl = 1.0 - ao * 0.14;
    // Fixed face shading, brightest on top.
    var face = 0.62;
    if (n.z > 0.5) { face = 1.0; }
    else if (n.z < -0.5) { face = 0.5; }
    else if (abs(n.x) > 0.5) { face = 0.84; }
    let emit = m.a.x > 2.5 && m.a.x < 3.5;
    col = m.color.rgb * select(face * occl, 1.0, emit);
    // Thin dark edges, faded out where voxels get smaller than a few pixels.
    let pw = pixelWorld(h.t);
    let edge = select(gridLine(uv, pw) * (1.0 - smoothstep(0.12, 0.35, pw)), 0.0, (hide & 4u) != 0u);
    col *= 1.0 - 0.35 * edge;
    // Selected voxels: their own colour, outlined by an off-white grid on every voxel (always, even
    // with Edges off).
    if (selected(cell + vec3i(P.gridOrigin.xyz))) {
      // Far away, where the lines would merge, a light tint shows the selection instead.
      let far = smoothstep(0.2, 0.45, pw);
      let line = gridLine(uv, pw * 1.2);
      col = mix(col, vec3f(0.82), 0.9 * line * (1.0 - far) + 0.3 * far);
    }
    if (F.hi.w > 0.5) {
      let wc = vec3f(cell) + P.gridOrigin.xyz;
      let mask = sel[6];
      if (any(wc < F.lo.xyz) || any(wc > F.hi.xyz) || (mask != 0u && !inSet(mask, vec3i(wc)))) { col = mix(col, vec3f(0.03), 0.72); }
    }
  } else if (tg < BIG) {
    let p = local + rd * tg;
    var base = vec3f(0.06);
    if (P.ground.w > 0.5) { base = P.ground.rgb * 0.8; }
    let pw = pixelWorld(tg);
    let minor = gridLine(p.xy, pw) * (1.0 - smoothstep(0.06, 0.2, pw));
    let major = gridLine(p.xy / 16.0, pw / 16.0) * (1.0 - smoothstep(1.0, 3.2, pw));
    // Fade the grid with distance so the horizon stays calm.
    let fade = exp(-tg / (P.extra.x * 4.0 + 64.0));
    // Dark lines on a light ground, light lines on a dark one.
    let ink = select(vec3f(1.0), vec3f(0.0), dot(base, vec3f(0.33)) > 0.25);
    col = mix(base, ink, select((0.12 * minor + 0.22 * major) * fade, 0.0, (hide & 1u) != 0u));
    // Outline the grid's footprint.
    let inside = all(p.xy >= vec2f(0.0)) && all(p.xy <= vec2f(P.dims.xy));
    if (!inside) { col *= 0.75; }
  } else {
    // A background colour shows as in the Render view (see backgroundRadiance).
    let bgShown = P.bgColor.rgb * select(1.0, 0.6, P.display.y > 0.5 && P.display.y < 1.5) / max(P.display.x, 1e-6);
    col = select(toLinear(vec3f(0.16, 0.17, 0.19)), bgShown, P.bgColor.w > 0.5);
  }
  accum[idx] = vec4f(col, 1.0);
}
`;

export const PREVIEW_WGSL = PATHTRACE_WGSL.slice(0, PATHTRACE_WGSL.indexOf(MARK)) + PREVIEW_MAIN;
