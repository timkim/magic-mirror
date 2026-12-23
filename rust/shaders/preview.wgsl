
// What's being worked on (the open group, or the model being edited), in world voxels;
// everything outside it is dimmed. hi.w = 1 when set. lo.w: what not to draw (bits: 1 grid,
// 2 ground, 4 edges), so 0 draws everything, plus 8: sun shadows on, and 16: the background off
// (only the edited model's own voxels are there: the focus box and mask below).
struct Focus { lo: vec4f, hi: vec4f };
@group(0) @binding(8) var<uniform> F: Focus;
// Selected voxels, outlined by a light or dark grid: [0..2] the world
// cell of the box's low corner, [3..5] its size, then one bit per cell, x fastest.
@group(0) @binding(10) var<storage, read> sel: array<u32>;

// A set of world cells in `sel` starting at word `base`: (lo x, y, z, size x, y, z, -, -), then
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

// The Model view shows every object, whatever its render flags (see seenVoxel in shapes.wgsl).
fn seenVoxel(id: u32, i: u32) -> u32 { return id; }

// Palette index at a grid cell (0 = empty or outside the grid).
fn voxelAt(c: vec3i) -> u32 {
  if (any(c < vec3i(0)) || any(c >= vec3i(P.dims.xyz))) { return 0u; }
  let slot = textureLoad(bricks, c / BRICK, 0).r;
  return brickVoxel(slot, c % BRICK);
}
fn solid(c: vec3i) -> f32 { return select(0.0, 1.0, voxelAt(c) != 0u && shown(c)); }

fn hideBits() -> u32 { return u32(F.lo.w + 0.5); }
// Background off while editing: only the edited model's voxels count, everything else in the
// scene is looked (and lit) straight through.
fn onlyFocus() -> bool { return (hideBits() & 16u) != 0u && F.hi.w > 0.5; }

// Whether a grid cell's voxel is drawn: always, unless the background is off and it isn't one of
// the edited model's voxels.
fn shown(c: vec3i) -> bool {
  if (!onlyFocus()) { return true; }
  let wc = c + vec3i(P.gridOrigin.xyz);
  if (any(vec3f(wc) < F.lo.xyz) || any(vec3f(wc) > F.hi.xyz)) { return false; }
  let mask = sel[6];
  return mask == 0u || inSet(mask, wc);
}

// traceGrid for the Model view (grid space, from air): with the background off, only within the
// focus box, stepping past voxels that aren't shown. A restart from inside the grid that hits at
// once gets the normal of the face it came in by.
fn traceShown(ro: vec3f, rd: vec3f, tLimit: f32) -> Hit {
  if (!onlyFocus()) { return traceGrid(ro, rd, tLimit, 0u); }
  var none: Hit; none.hit = false; none.t = tLimit;
  let inv = safeInv(rd);
  let ta = (F.lo.xyz - P.gridOrigin.xyz - ro) * inv;
  let tb = (F.hi.xyz + vec3f(1.0) - P.gridOrigin.xyz - ro) * inv;
  let tmin3 = min(ta, tb);
  let tmax3 = max(ta, tb);
  let t1 = min(min(min(tmax3.x, tmax3.y), tmax3.z), tLimit);
  var t = max(max(tmin3.x, tmin3.y), max(tmin3.z, 0.0));
  if (t >= t1) { return none; }
  let back = -sign(rd);
  var nIn = vec3f(0.0, 0.0, back.z);
  if (tmin3.x >= tmin3.y && tmin3.x >= tmin3.z) { nIn = vec3f(back.x, 0.0, 0.0); }
  else if (tmin3.y >= tmin3.z) { nIn = vec3f(0.0, back.y, 0.0); }
  t += 1e-4;
  for (var i = 0; i < 64; i++) {
    if (t >= t1) { break; }
    let o = ro + rd * t;
    var h = traceGrid(o, rd, t1 - t, 0u);
    if (!h.hit) { break; }
    if (h.t <= 0.0) { h.n = nIn; }
    let c = vec3i(floor(o + rd * h.t - h.n * 0.5));
    if (shown(c)) { h.t += t; return h; }
    // Past that voxel: out through its far side.
    let tc = max((vec3f(c) - ro) * inv, (vec3f(c) + vec3f(1.0) - ro) * inv);
    let tOut = min(min(tc.x, tc.y), tc.z);
    if (tc.x <= tc.y && tc.x <= tc.z) { nIn = vec3f(back.x, 0.0, 0.0); }
    else if (tc.y <= tc.z) { nIn = vec3f(0.0, back.y, 0.0); }
    else { nIn = vec3f(0.0, 0.0, back.z); }
    t = max(tOut, t) + 1e-4;
  }
  return none;
}

// The light the Model view's shadows come from: the scene's sun when it's on and above the
// horizon, else a fixed one high over the front left.
fn shadowSun() -> vec3f {
  if (P.sunColor.w > 0.5 && P.sunDir.z > 0.05) { return cleanDir(normalize(P.sunDir.xyz)); }
  return normalize(vec3f(-0.35, -0.5, 0.8));
}

// How lit a point is (1 lit, SHADE in shadow) with Shadows on: one ray towards the sun through the
// same voxels (grid space; p already lifted off its surface). Faces turned from the sun are in
// their own shadow.
const SHADE = 0.6;
fn sunLit(p: vec3f, n: vec3f) -> f32 {
  if ((hideBits() & 8u) == 0u) { return 1.0; }
  let l = shadowSun();
  if (dot(n, l) <= 0.0) { return SHADE; }
  return select(1.0, SHADE, traceShown(p, l, BIG).hit);
}

// Classic per-vertex voxel AO: 0 = fully open, 3 = fully closed corner.
fn cornerAo(a: f32, b: f32, c: f32) -> f32 {
  if (a > 0.5 && b > 0.5) { return 3.0; }
  return a + b + c;
}

// A direction with its tiny components set to exactly 0, so the march doesn't step along an axis
// the ray barely moves on. (safeInv used to drop the sign of such a component, which smeared
// voxels into stripes at yaw -90 straight down; it keeps the sign now, and this stays as a guard.)
fn cleanDir(d: vec3f) -> vec3f { return select(d, vec3f(0.0), abs(d) < vec3f(1e-7)); }

fn previewRay(px: vec2f, ro: ptr<function, vec3f>, rd: ptr<function, vec3f>) {
  let size = vec2f(f32(P.misc.x), f32(P.misc.y));
  let ndc = vec2f((px.x / size.x) * 2.0 - 1.0, 1.0 - (px.y / size.y) * 2.0);
  let aspect = size.x / size.y;
  let k = P.camRight.w;
  if (P.camUp.w > 0.5) {
    *ro = P.camPos.xyz + P.camRight.xyz * (ndc.x * k * aspect) + P.camUp.xyz * (ndc.y * k);
    *rd = cleanDir(P.camFwd.xyz);
    return;
  }
  *ro = P.camPos.xyz;
  *rd = cleanDir(normalize(P.camFwd.xyz + P.camRight.xyz * (ndc.x * k * aspect) + P.camUp.xyz * (ndc.y * k)));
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

// The world origin lines on the ground (linear colours): the model axes' red and green (view.rs
// AXIS_COLOURS), muted, and how strongly they cover the ground.
const ORIGIN_X = vec3f(0.66, 0.07, 0.06);
const ORIGIN_Y = vec3f(0.09, 0.46, 0.09);
const ORIGIN_STRENGTH = 0.85;
// How much light voxels below the ground keep in the Model view (they show through it).
const BELOW_GROUND = 0.55;

@compute @workgroup_size(8, 8)
fn preview(@builtin(global_invocation_id) gid: vec3u) {
  let w = P.misc.x; let hgt = P.misc.y;
  if (gid.x >= w || gid.y >= hgt) { return; }
  var ro: vec3f; var rd: vec3f;
  previewRay(vec2f(gid.xy) + 0.5, &ro, &rd);
  let idx = gid.y * w + gid.x;

  var local = ro - P.gridOrigin.xyz;
  let hide = hideBits();
  let gz = P.gridOrigin.w - P.gridOrigin.z;
  // Orthographic: the eye is a plane through the camera's position, and nothing should count as
  // behind it (with a short orbit distance that plane cuts through the scene, and everything on
  // the near side of it, ground included, went missing below a straight line across the view).
  // Start each ray back along its own line, before the voxels and before the ground.
  let ortho = P.camUp.w > 0.5;
  if (ortho) {
    let half = vec3f(P.dims.xyz) * 0.5;
    let reach = length(half) + 2.0;
    var back = max(dot(local - half, rd) + reach, 0.0);
    if (rd.z < 0.0 && (hide & 2u) == 0u) {
      // (Capped: near side-on the ground runs off a very long way, and far starts lose precision.)
      back = max(back, min(1.0 - (gz - local.z) / rd.z, 2.0 * reach + 8192.0));
    }
    local -= rd * back;
  }
  let h = traceShown(local, rd, BIG);
  // The ground: a reference plane with a grid (unless switched off). It never hides a voxel:
  // voxels below it (a model moved down past it) show through it, darkened below, since the
  // Render view leaves them out.
  var tg = BIG;
  if (rd.z < 0.0 && (hide & 2u) == 0u) { tg = (gz - local.z) / rd.z; }
  if (tg <= 0.0) { tg = BIG; }

  var col: vec3f;
  if (h.hit) {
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
    col = m.color.rgb * select(face * occl * sunLit(p + n * 1e-3, n), 1.0, emit);
    // Thin dark edges, faded out where voxels get smaller than a few pixels.
    let pw = pixelWorld(h.t);
    let edge = select(gridLine(uv, pw) * (1.0 - smoothstep(0.12, 0.35, pw)), 0.0, (hide & 4u) != 0u);
    col *= 1.0 - 0.35 * edge;
    // Selected voxels: their own colour, outlined by a grid on every voxel (always, even with
    // Edges off). The grid is off-white on dark voxels and near-black on light ones (as the ground
    // grid picks its ink), so it shows on any colour, white included. Picked per face from the
    // voxel's colour and face shading, so a face never mixes the two.
    if (selected(cell + vec3i(P.gridOrigin.xyz))) {
      let lum = dot(m.color.rgb, vec3f(0.2126, 0.7152, 0.0722)) * select(face, 1.0, emit);
      let ink = select(vec3f(0.82), vec3f(0.03), lum > 0.3);
      // Far away, where the lines would merge, a tint of the same ink shows the selection instead.
      let far = smoothstep(0.2, 0.45, pw);
      let line = gridLine(uv, pw * 1.2);
      col = mix(col, ink, 0.9 * line * (1.0 - far) + 0.3 * far);
    }
    // Below the ground, with the render's ground on (so the Render view leaves it out): darker,
    // as if seen through the ground, whether or not the Model view draws the ground.
    if (P.ground.w > 0.5 && f32(cell.z) + 1.0 <= gz + 1e-3) { col *= BELOW_GROUND; }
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
    // World x, y of the point (the grid's origin is a whole voxel, so lines stay on voxel edges).
    let wxy = p.xy + P.gridOrigin.xy;
    let minor = gridLine(p.xy, pw) * (1.0 - smoothstep(0.06, 0.2, pw));
    // Every 16 voxels counted from the world's 0, 0, so the origin lines fall on major lines.
    let major = gridLine(wxy / 16.0, pw / 16.0) * (1.0 - smoothstep(1.0, 3.2, pw));
    // Fade the grid with distance so the horizon stays calm.
    // (Orthographic has no horizon, and its distances are measured from an arbitrary start: an even, quieter grid.)
    let fade = select(exp(-tg / (P.extra.x * 4.0 + 64.0)), 0.6, ortho);
    // Dark lines on a light ground, light lines on a dark one.
    let ink = select(vec3f(1.0), vec3f(0.0), dot(base, vec3f(0.33)) > 0.25);
    let gridOn = (hide & 1u) == 0u;
    col = mix(base, ink, select(0.0, (0.12 * minor + 0.22 * major) * fade, gridOn));
    // The world origin (with the grid): the X axis (y = 0) in a muted red and the Y axis (x = 0)
    // in a muted green, about twice as wide as a grid line (2.5 to 3.5 pixels against 1 to 2), crossing at 0, 0. Hidden by voxels
    // like the grid, and faded with distance the same way.
    if (gridOn) {
      let ax = abs(wxy);
      let onX = 1.0 - smoothstep(pw * 1.2, pw * 2.2, ax.y);
      let onY = 1.0 - smoothstep(pw * 1.2, pw * 2.2, ax.x);
      col = mix(col, ORIGIN_X, ORIGIN_STRENGTH * onX * fade);
      col = mix(col, ORIGIN_Y, ORIGIN_STRENGTH * onY * fade);
    }
    col *= sunLit(vec3f(p.xy, gz + 1e-3), vec3f(0.0, 0.0, 1.0));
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
