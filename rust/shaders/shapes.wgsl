// Voxel shapes (Render > Shape): the scene traced with each voxel as something other than a cube.
// Appended to pathtrace.wgsl (renderer.rs pathtrace_wgsl). There is no mesh: the voxel grid is
// walked as in traceGrid, and the surface is found inside each cell from the cell and its
// neighbours.
//
// - Round, Sphere, Cylinder, Lego: each voxel is its own convex solid, met analytically.
// - Marching: between the centres of 8 neighbouring voxels, the solid is the convex hull of the
//   solid ones and of the midpoints towards the empty ones (shape_table.rs has its planes for all
//   256 cases). What the hull is on a side of that box depends only on the 4 voxels of the side,
//   so neighbouring boxes always meet: no cracks.
// - Clay: the 0.5 level of the occupancy smoothed over 3x3x3 voxels. The kernel is symmetric and
//   sums to 1, so flat walls stay exactly where they were.
//
// Marching and Clay smooth two things: everything that isn't air (the outer surface), and the
// opaque voxels against the see-through ones around them (a stone in water is smooth too). Two
// different see-through materials that touch meet at the plain voxel faces.

// The shape, fixed per pipeline (renderer.rs builds one the first time a shape is used), so the
// cube pipeline has none of this in it: settings.rs SHAPES has the order.
override SHAPE: u32 = 0u;
const SHAPE_ROUND = 1u;
const SHAPE_SPHERE = 2u;
const SHAPE_CYLINDER = 3u;
const SHAPE_LEGO = 4u;
const SHAPE_MARCHING = 5u;
const SHAPE_CLAY = 6u;

// shape_table.rs: [0..1] one bit per palette index, set for see-through materials; [2].x 1 if
// there are any; from HULL_START, HULL_PLANES planes per case: n (whole numbers) . p <= w / 2.
@group(0) @binding(11) var<storage, read> shapeTable: array<vec4i>;
@group(0) @binding(12) var<storage, read> near: array<vec2u>;
const HULL_START = 3u;
const HULL_PLANES = 12u;
fn seeThrough(id: u32) -> bool { return ((u32(shapeTable[id >> 7u][(id >> 5u) & 3u]) >> (id & 31u)) & 1u) != 0u; }

// Clay: the surface is a wide, soft kernel's (a quadratic B-spline). Single voxels and lines one
// voxel thin, which that would melt away, also get a narrow kernel's, less this.
const CLAY_THIN = 0.15;
// A medium counts as continuing over a gap narrower than this.
const GAP = 5e-4;
const LEGO_R = 0.3;
const LEGO_H = 0.2;

// The voxel a shaped surface point belongs to, for lamps: just under the surface.
fn shapeCell(hp: vec3f, n: vec3f) -> vec3f { return floor(hp - n * 5e-3 - P.gridOrigin.xyz); }

// ---------- objects' flags ----------
// Objects hidden from the camera, or that cast no shadow (scene.rs NO_CAMERA, NO_SHADOW). Fixed
// per pipeline: on only while a voxel of the scene has one. Two bits per voxel then follow the
// bricks in pool, from word P.flags.z on, in the bricks' own order.
override OBJECT_FLAGS: bool = false;
const RULE_CAMERA = 1u; // the camera's own rays, through glass too: past what is hidden from it
const RULE_LIGHT = 2u;  // rays to the sun and lamps: past what casts no shadow
// Rays gathering light off a matt surface or in a medium: the same, but glowing voxels still
// count, as that light is theirs.
const RULE_GATHER = 6u;
var<private> rayRule: u32;  // the rule for the path's next ray
var<private> skipRule: u32; // the rule while a ray is traced (0 between rays)
var<private> skipAs: u32;
// The palette index `id` of pool voxel i as the ray being traced sees it: a voxel it goes past
// is more of what the ray is travelling through.
fn seenVoxel(id: u32, i: u32) -> u32 {
  if (!OBJECT_FLAGS || skipRule == 0u || id == 0u) { return id; }
  let f = (pool[P.flags.z + (i >> 4u)] >> ((i & 15u) * 2u)) & 3u;
  if ((f & skipRule) == 0u) { return id; }
  if ((skipRule & 4u) != 0u && mats[id].a.x == 3.0) { return id; }
  return skipAs;
}
// Whether voxels must be read one at a time for that.
fn skipping() -> bool { return OBJECT_FLAGS && skipRule != 0u; }

// ---------- voxels ----------
var<private> slotBrick: vec3i;
var<private> slotValue: u32;
fn slotAt(b: vec3i) -> u32 {
  if (any(b != slotBrick)) {
    slotBrick = b;
    slotValue = 0u;
    if (all(b >= vec3i(0)) && all(b < (vec3i(P.dims.xyz) + vec3i(BRICK - 1)) / BRICK)) { slotValue = textureLoad(bricks, b, 0).r; }
  }
  return slotValue;
}
// Marching and Clay on the ground: the lowest layer carries on below it, so shapes stand on the
// ground with upright sides instead of being rounded off underneath.
fn groundSkirt() -> bool { return SHAPE >= SHAPE_MARCHING && P.ground.w > 0.5 && P.gridOrigin.w - P.gridOrigin.z > -1e-3; }
// Palette index at a grid cell as the shapes see it: nothing below the ground cut.
fn shapeVoxel(c0: vec3i) -> u32 {
  var c = c0;
  let cut = groundCut();
  if (c.z < cut) {
    if (c.z < cut - 1 || !groundSkirt()) { return 0u; }
    c.z = cut;
  }
  if (any(c < vec3i(0)) || any(c >= vec3i(P.dims.xyz))) { return 0u; }
  return brickVoxel(slotAt(c >> vec3u(3u)), c & vec3i(7));
}
// Where the voxel c is in the pool, if all the voxels from c - 1 to c + `after` are in its brick
// (y: 0 no, 1 yes, 2 yes and it's empty).
fn wholeBrick(c: vec3i, after: i32) -> vec2u {
  let l = c & vec3i(7);
  if (skipping()) { return vec2u(0u); }
  if (any(l < vec3i(1)) || any(l > vec3i(7 - after)) || any(c < vec3i(1)) || c.z <= groundCut()) { return vec2u(0u); }
  let slot = slotAt(c >> vec3u(3u));
  if (slot == 0u) { return vec2u(0u, 2u); }
  return vec2u((slot - 1u) * 512u + u32(l.x | (l.y << 3u) | (l.z << 6u)), 1u);
}
// Pool voxels i, i + 1, i + 2, one byte each (the lowest 3 bytes).
fn poolRow(i: u32) -> u32 {
  let k = i & 3u;
  var v = pool[i >> 2u] >> (k * 8u);
  if (k > 1u) { v |= pool[(i >> 2u) + 1u] << (32u - k * 8u); }
  return v & 0xFFFFFFu;
}
// Three voxels in a row along x (c.x - 1 .. c.x + 1), one byte each.
fn shapeRow(c: vec3i) -> u32 {
  let lx = c.x & 7;
  if (!skipping() && lx >= 1 && lx <= 6 && c.x + 1 < i32(P.dims.x) && c.x > 0 && c.z >= groundCut()) {
    if (any(c.yz < vec2i(0)) || any(c.yz >= vec2i(P.dims.yz))) { return 0u; }
    let slot = slotAt(c >> vec3u(3u));
    if (slot == 0u) { return 0u; }
    return poolRow((slot - 1u) * 512u + u32((lx - 1) | ((c.y & 7) << 3u) | ((c.z & 7) << 6u)));
  }
  return shapeVoxel(c - vec3i(1, 0, 0)) | (shapeVoxel(c) << 8u) | (shapeVoxel(c + vec3i(1, 0, 0)) << 16u);
}
// Marching and Clay: which 2x2x2 blocks of a brick have a voxel in reach (near.wgsl), one bit each.
fn nearBits(b: vec3i) -> vec2u {
  let n = (vec3i(P.dims.xyz) + vec3i(BRICK - 1)) / BRICK;
  if (any(b < vec3i(0)) || any(b >= n)) { return vec2u(0xFFFFFFFFu); }
  return near[b.x + n.x * (b.y + n.y * b.z)];
}
fn isNear(bits: vec2u, c: vec3i) -> bool {
  let l = vec3u(c & vec3i(7)) >> vec3u(1u);
  return ((select(bits.x, bits.y, l.z > 1u) >> (l.x + 4u * l.y + 16u * (l.z & 1u))) & 1u) != 0u;
}

// ---------- one solid per voxel ----------
// The part [a, b] of a ray inside a cell's solid (relative to where o is) and the solid's id
// (0: none). part 1 is a Lego stud: it stands in the cell above its voxel.
struct Span { id: u32, a: f32, b: f32, part: u32 };

fn boxSpan(o: vec3f, inv: vec3f, half: vec3f) -> vec2f {
  let ta = (-half - o) * inv; let tb = (half - o) * inv;
  let lo = min(ta, tb); let hi = max(ta, tb);
  return vec2f(max(max(lo.x, lo.y), lo.z), min(min(hi.x, hi.y), hi.z));
}
// An upright cylinder of radius r between heights z0 and z1.
fn cylinderSpan(o: vec3f, d: vec3f, inv: vec3f, r: f32, z0: f32, z1: f32) -> vec2f {
  let za = (z0 - o.z) * inv.z; let zb = (z1 - o.z) * inv.z;
  var s = vec2f(min(za, zb), max(za, zb));
  let a = dot(d.xy, d.xy);
  if (a < 1e-12) { return select(vec2f(1.0, -1.0), s, dot(o.xy, o.xy) <= r * r); }
  let m = -dot(o.xy, d.xy) / a;
  let q = o.xy + d.xy * m;
  let h = r * r - dot(q, q);
  if (h <= 0.0) { return vec2f(1.0, -1.0); }
  let w = sqrt(h / a);
  return vec2f(max(s.x, m - w), min(s.y, m + w));
}
// How far p is out of the rounded cube (squared, less the radius squared) and its slope along d.
fn roundValue(p: vec3f, d: vec3f, r: f32) -> vec2f {
  let e = sign(p) * max(abs(p) - vec3f(0.5 - r), vec3f(0.0));
  return vec2f(dot(e, e) - r * r, 2.0 * dot(e, d));
}
// A cube with edges and corners rounded to radius r. The value above is convex along a ray, so
// Newton's method from the cube's own faces inwards walks onto the surface without overshooting.
fn roundSpan(o: vec3f, d: vec3f, inv: vec3f, r: f32) -> vec2f {
  let none = vec2f(1.0, -1.0);
  var s = boxSpan(o, inv, vec3f(0.5));
  if (s.x >= s.y) { return none; }
  let tol = r * r * 1e-4;
  for (var side = 0; side < 2; side++) {
    let dir = select(-1.0, 1.0, side == 0);
    var t = select(s.y, s.x, side == 0);
    var ok = false;
    for (var i = 0; i < 12; i++) {
      let v = roundValue(o + d * t, d, r);
      if (v.x <= tol) { ok = true; break; }
      if (v.y * dir >= 0.0) { return none; }
      t -= v.x / v.y;
    }
    if (!ok) { return none; }
    if (side == 0) { s.x = t; } else { s.y = t; }
  }
  return s;
}
fn shapeSpan(c: vec3i, o: vec3f, d: vec3f, inv: vec3f) -> Span {
  var out: Span;
  out.id = shapeVoxel(c); out.part = 0u;
  var s = vec2f(1.0, -1.0);
  if (out.id == 0u) {
    if (SHAPE != SHAPE_LEGO) { return out; }
    out.id = shapeVoxel(c - vec3i(0, 0, 1));
    if (out.id == 0u) { return out; }
    out.part = 1u;
    s = cylinderSpan(o, d, inv, LEGO_R, -0.5, -0.5 + LEGO_H);
  } else if (SHAPE == SHAPE_LEGO) {
    s = boxSpan(o, inv, vec3f(0.5));
  } else if (SHAPE == SHAPE_CYLINDER) {
    s = cylinderSpan(o, d, inv, 0.5, -0.5, 0.5);
  } else if (SHAPE == SHAPE_SPHERE || P.shape.y >= 0.4999) {
    let m = -dot(o, d);
    let q = o + d * m;
    let h = 0.25 - dot(q, q);
    if (h > 0.0) { let w = sqrt(h); s = vec2f(m - w, m + w); }
  } else {
    s = roundSpan(o, d, inv, P.shape.y);
  }
  if (s.x >= s.y) { out.id = 0u; }
  out.a = s.x; out.b = s.y;
  return out;
}
// The solid's outward normal at a point p on it.
fn shapeNormal(p: vec3f, part: u32) -> vec3f {
  let ap = abs(p);
  if (SHAPE == SHAPE_CYLINDER || (SHAPE == SHAPE_LEGO && part == 1u)) {
    let r = length(p.xy);
    let top = select(ap.z - 0.5, max(p.z + 0.5 - LEGO_H, -0.5 - p.z), part == 1u);
    if (r - select(0.5, LEGO_R, part == 1u) > top) { return vec3f(p.xy / max(r, 1e-6), 0.0); }
    return vec3f(0.0, 0.0, select(sign(p.z), select(-1.0, 1.0, p.z > -0.5 + 0.5 * LEGO_H), part == 1u));
  }
  if (SHAPE == SHAPE_SPHERE || (SHAPE == SHAPE_ROUND && P.shape.y >= 0.4999)) { return normalize(p); }
  if (SHAPE == SHAPE_ROUND) {
    let e = sign(p) * max(ap - vec3f(0.5 - P.shape.y), vec3f(0.0));
    let l = length(e);
    if (l > 1e-6) { return e / l; }
  }
  if (ap.x >= ap.y && ap.x >= ap.z) { return vec3f(sign(p.x), 0.0, 0.0); }
  if (ap.y >= ap.z) { return vec3f(0.0, sign(p.y), 0.0); }
  return vec3f(0.0, 0.0, sign(p.z));
}

// What the ray does in one cell, between t0 and t1 along it. n0: the face it came in by (towards
// the ray). hit false: nothing here, carry on into the next cell.
fn solidCell(ro: vec3f, d: vec3f, inv: vec3f, c: vec3i, t0: f32, t1: f32, n0: vec3f, inside: u32) -> Hit {
  var h: Hit; h.hit = false; h.t = t0; h.n = n0;
  let o = (ro - vec3f(c) - 0.5) + d * t0;
  let s = shapeSpan(c, o, d, inv);
  if (inside == 0u) {
    if (s.id == 0u) { return h; }
    let a = t0 + s.a; let b = t0 + s.b;
    // Behind the ray, or the solid the ray is just leaving (it starts a hair inside it).
    if (b <= 0.0 || a + b <= 0.0) { return h; }
    let e = max(s.a, -t0);
    h.hit = true; h.id = s.id; h.t = t0 + e; h.n = shapeNormal(o + d * e, s.part);
    return h;
  }
  let here = s.id != 0u && s.a <= GAP && s.b > 0.0;
  if (here && s.id == inside) {
    if (s.b >= t1 - t0 - GAP) { return h; }
    h.hit = true; h.id = 0u; h.t = t0 + s.b; h.n = -shapeNormal(o + d * s.b, s.part);
    return h;
  }
  // The medium ends at this cell's face: at another solid's flat side, or in the air of a gap.
  h.hit = true; h.id = select(0u, s.id, here);
  return h;
}

// ---------- Marching ----------
struct HullSpan { a: f32, b: f32, na: vec3f, nb: vec3f };
// The part of a ray inside the hull for the solid corners `mask` (o in the box, 0 to 1).
fn hullSpan(mask: u32, o: vec3f, d: vec3f) -> HullSpan {
  var s: HullSpan;
  s.a = -BIG; s.b = BIG;
  if (mask == 0u) { s.a = BIG; s.b = -BIG; return s; }
  let base = HULL_START + mask * HULL_PLANES;
  for (var i = 0u; i < HULL_PLANES; i++) {
    let q = shapeTable[base + i];
    if (all(q.xyz == vec3i(0))) { break; }
    let n = vec3f(q.xyz);
    let nd = dot(n, d);
    let room = f32(q.w) * 0.5 - dot(n, o);
    if (abs(nd) < 1e-7) {
      if (room < 0.0) { s.a = BIG; s.b = -BIG; return s; }
      continue;
    }
    let t = room / nd;
    if (nd < 0.0) { if (t > s.a) { s.a = t; s.na = n; } }
    else if (t < s.b) { s.b = t; s.nb = n; }
  }
  return s;
}
// The corners next to those in m along x, y and z.
fn flipX(m: u32) -> u32 { return ((m & 0xAAu) >> 1u) | ((m & 0x55u) << 1u); }
fn flipY(m: u32) -> u32 { return ((m & 0xCCu) >> 2u) | ((m & 0x33u) << 2u); }
fn flipZ(m: u32) -> u32 { return (m >> 4u) | ((m & 0x0Fu) << 4u); }
var<private> cornerId: array<u32, 8>;
// Which see-through material fills octant k: its own voxel's, else the nearest one's.
fn clearCorner(k: u32, clear: u32) -> u32 {
  const order = array<u32, 8>(0u, 4u, 1u, 2u, 5u, 6u, 3u, 7u);
  for (var i = 0u; i < 8u; i++) { let j = k ^ order[i]; if (((clear >> j) & 1u) != 0u) { return cornerId[j]; } }
  return 0u;
}
// The opaque voxel a point (0 to 1 in the box) belongs to: the nearest.
fn opaqueCorner(p: vec3f, opaque: u32) -> u32 {
  var best = BIG; var id = 0u;
  for (var j = 0u; j < 8u; j++) {
    if (((opaque >> j) & 1u) == 0u) { continue; }
    let e = p - vec3f(vec3u(j & 1u, (j >> 1u) & 1u, j >> 2u));
    let q = dot(e, e);
    if (q < best) { best = q; id = cornerId[j]; }
  }
  return id;
}
fn octant(p: vec3f) -> u32 { return select(0u, 1u, p.x > 0.5) | select(0u, 2u, p.y > 0.5) | select(0u, 4u, p.z > 0.5); }

// The box between voxel centres c - 1 and c (ro is shifted by half a voxel, so it is cell c).
fn marchingCell(ro: vec3f, d: vec3f, inv: vec3f, c: vec3i, t0: f32, t1: f32, n0: vec3f, inside: u32) -> Hit {
  var h: Hit; h.hit = false; h.t = t0; h.n = n0;
  var all8 = 0u;
  let at = wholeBrick(c, 0);
  if (at.y != 2u) {
    var same = 0u;
    for (var k = 0u; k < 4u; k++) {
      // Two voxels along x at a time.
      var pair: u32;
      if (at.y == 1u) {
        let i = at.x - 73u + 8u * (k & 1u) + 64u * (k >> 1u);
        pair = pool[i >> 2u] >> ((i & 3u) * 8u);
        if ((i & 3u) == 3u) { pair |= pool[(i >> 2u) + 1u] << 8u; }
      } else {
        let b = c - vec3i(1) + vec3i(0, i32(k & 1u), i32(k >> 1u));
        pair = shapeVoxel(b) | (shapeVoxel(b + vec3i(1, 0, 0)) << 8u);
      }
      let a = pair & 0xFFu; let b = (pair >> 8u) & 0xFFu;
      cornerId[2u * k] = a; cornerId[2u * k + 1u] = b;
      all8 |= (select(0u, 1u, a != 0u) | select(0u, 2u, b != 0u)) << (2u * k);
      same += select(0u, 1u, a == inside && b == inside);
    }
    // Deep inside the medium.
    if (inside != 0u && same == 4u) { return h; }
  }
  if (all8 == 0u) {
    if (inside != 0u) { h.hit = true; h.id = 0u; }
    return h;
  }
  let o = (ro - vec3f(c)) + d * t0;
  let len = t1 - t0;
  let s = hullSpan(all8, o, d);
  if (inside == 0u && (s.a >= s.b || s.b <= 1e-6 || s.a > len)) { return h; }
  var clear = 0u; var mixedClear = false; var oneClear = 0u;
  if (shapeTable[2].x != 0) {
    for (var j = 0u; j < 8u; j++) {
      let id = cornerId[j];
      if (id == 0u || !seeThrough(id)) { continue; }
      clear |= 1u << j;
      mixedClear = mixedClear || (oneClear != 0u && oneClear != id);
      oneClear = id;
    }
  }
  let opaque = all8 & ~clear;
  // Opaque against see-through: empty corners side with the voxels next to them, so the border
  // between the two runs straight up to the outer surface.
  var ext = opaque;
  if (clear != 0u && opaque != 0u) {
    let ox = flipX(opaque); let oy = flipY(opaque); let oz = flipZ(opaque);
    let cx = flipX(clear); let cy = flipY(clear); let cz = flipZ(clear);
    // (The voxel above or below goes first: a post coming out of water gets no collar, and the
    // floor stays whole around a block of glass standing on it.)
    var pick = oz | ((ox | oy) & ~cz);
    var left = ~(ox | oy | oz | cx | cy | cz);
    pick |= left & (flipX(oy) | flipY(oz) | flipZ(ox));
    left &= ~(flipX(oy) | flipY(oz) | flipZ(ox) | flipX(cy) | flipY(cz) | flipZ(cx));
    pick |= left & flipX(flipY(oz));
    ext |= pick & ~all8;
  }
  if (inside == 0u) {
    h.hit = true;
    let e = max(s.a, 0.0);
    h.t = t0 + e;
    if (s.a > -1e-3) { h.n = normalize(s.na); }
    let p = o + d * e;
    var op = clear == 0u;
    if (!op && opaque != 0u) { let q = hullSpan(ext, o, d); op = q.a < q.b && q.a <= e + GAP && q.b > e + GAP; }
    if (op) { h.id = opaqueCorner(p, opaque); } else { h.id = clearCorner(octant(p - h.n * EPS), clear); }
    return h;
  }
  if (s.a > GAP || s.b <= 0.0 || s.a >= s.b) { h.hit = true; h.id = 0u; return h; }
  // Where the medium ends in this box: the outer surface, or an opaque solid in it.
  var end = min(s.b, len);
  var stop = 0u; // 1 out into the air, 2 into the opaque
  if (s.b < len) { stop = 1u; }
  var q: HullSpan;
  if (opaque != 0u) {
    if (clear == 0u) { q.a = -BIG; q.b = BIG; } else { q = hullSpan(ext, o, d); }
    if (q.a < q.b && q.b > 1e-6 && q.a < end) { end = max(q.a, 0.0); stop = 2u; }
  }
  // Another see-through material on the way there: they meet halfway between voxel centres.
  if (clear != 0u && (mixedClear || oneClear != inside)) {
    var t = 0.0; var n = n0;
    let mid = (vec3f(0.5) - o) * inv;
    for (var i = 0; i < 4; i++) {
      let later = select(vec3f(BIG), mid, mid > vec3f(t));
      let next = min(min(later.x, later.y), later.z);
      let id = clearCorner(octant(o + d * (0.5 * (t + min(next, end)))), clear);
      if (id != inside && t < end) { h.hit = true; h.id = id; h.t = t0 + t; h.n = n; return h; }
      if (next >= end) { break; }
      t = next;
      n = select(vec3f(0.0), -sign(d), later == vec3f(next));
      n = normalize(n);
    }
  }
  if (stop == 0u) { return h; }
  h.hit = true; h.t = t0 + end;
  if (stop == 1u) { h.id = 0u; h.n = -normalize(s.nb); return h; }
  if (q.a > -1e-3) { h.n = normalize(q.na); }
  h.id = opaqueCorner(o + d * end, opaque);
  return h;
}

// ---------- Clay ----------
// The 27 voxels around a cell, x fastest: solid, and which of those are opaque.
var<private> claySolid: u32;
var<private> clayOpaque: u32;
var<private> clayRow: array<u32, 9>;
const CLAY_FULL = 0x7FFFFFFu;
// The medium the ray is in ends where this reaches 0 (kept from cell to cell: it is continuous).
var<private> clayPrev: vec2f; // value and slope along the ray
var<private> clayOn: bool;

// Smoothed occupancy of `mask` at u (-0.5 to 0.5 in the middle cell): gradient, and value in w.
fn clayField(mask: u32, u: vec3f) -> vec4f {
  let up = u + 0.5; let dn = 0.5 - u; let a = abs(u);
  let pos = u > vec3f(0.0); let zero = vec3f(0.0);
  // Weights of the voxels before, at and after, per axis, and their slopes.
  var w0 = 0.5 * dn * dn; var w1 = 0.75 - u * u; var w2 = 0.5 * up * up;
  var d0 = -dn; var d1 = -2.0 * u; var d2 = up;
  var best = vec4f(0.0);
  for (var kernel = 0; kernel < 2; kernel++) {
    let v = clayBlur(mask, w0, w1, w2, d0, d1, d2);
    if (kernel == 1) { return select(best, v - vec4f(zero, CLAY_THIN), v.w - CLAY_THIN > best.w); }
    best = v;
    if (v.w > 1.0 - CLAY_THIN || !clayThin(mask)) { break; }
    let s = a * a * (3.0 - 2.0 * a); let ds = 6.0 * a * (1.0 - a);
    w0 = select(s, zero, pos); w1 = 1.0 - s; w2 = select(zero, s, pos);
    d0 = select(-ds, zero, pos); d1 = -ds * sign(u); d2 = select(zero, ds, pos);
  }
  return best;
}
// Whether the middle voxel stands alone or in a thin line: nothing on either side along two axes.
fn clayThin(mask: u32) -> bool {
  if ((mask & (1u << 13u)) == 0u) { return false; }
  let x = (mask & ((1u << 12u) | (1u << 14u))) == 0u;
  let y = (mask & ((1u << 10u) | (1u << 16u))) == 0u;
  let z = (mask & ((1u << 4u) | (1u << 22u))) == 0u;
  return (x && y) || (y && z) || (z && x);
}
// The voxels of `mask` weighed by w0, w1, w2 (before, at and after, per axis; d: their slopes).
fn clayBlur(mask: u32, w0: vec3f, w1: vec3f, w2: vec3f, d0: vec3f, d1: vec3f, d2: vec3f) -> vec4f {
  let wx = vec3f(w0.x, w1.x, w2.x); let dx = vec3f(d0.x, d1.x, d2.x);
  let wy = vec3f(w0.y, w1.y, w2.y); let dy = vec3f(d0.y, d1.y, d2.y);
  let wz = vec3f(w0.z, w1.z, w2.z); let dz = vec3f(d0.z, d1.z, d2.z);
  var out = vec4f(0.0);
  for (var z = 0u; z < 3u; z++) {
    let layer = (mask >> (9u * z)) & 0x1FFu;
    if (layer == 0u) { continue; }
    var sum = vec3f(0.0); // d/dx, d/dy, value
    for (var y = 0u; y < 3u; y++) {
      let b = (layer >> (3u * y)) & 7u;
      let row = vec3f(vec3u(b & 1u, (b >> 1u) & 1u, b >> 2u));
      let v = dot(wx, row);
      sum += vec3f(wy[y] * dot(dx, row), dy[y] * v, wy[y] * v);
    }
    out += vec4f(sum.xy * wz[z], sum.z * dz[z], sum.z * wz[z]);
  }
  return out;
}
// How far the ray's medium has to go at u: gradient, value (0 at its end). See `inside`.
// Inside a medium that is the nearer of the outer surface and of the opaque voxels in it: those
// begin where their own surface is, and in an opaque voxel's cell (clayOwn) wherever they are at
// least half of what is there, so a pattern in a wall comes right up to the wall's face.
var<private> clayOwn: bool;
var<private> clayInOpaque: bool; // whether u is past the latter
fn clayRoom(u: vec3f, inside: u32) -> vec4f {
  var out = vec4f(0.0); var f = vec4f(0.0);
  clayInOpaque = false;
  for (var part = 0; part < 2; part++) {
    let v = clayField(select(clayOpaque, claySolid, part == 0), u);
    if (part == 0) {
      if (inside == 0u) { return vec4f(-v.xyz, 0.5 - v.w); }
      f = v;
      out = vec4f(v.xyz, v.w - 0.5);
      if (clayOpaque == 0u) { break; }
    } else {
      let q = select(vec4f(0.0, 0.0, 0.0, 0.5), 0.5 * f, clayOwn) - v;
      clayInOpaque = q.w <= 1e-6;
      if (q.w < out.w) { out = q; }
    }
  }
  return out;
}
fn clayId(j: u32) -> u32 { return (clayRow[j / 3u] >> ((j % 3u) * 8u)) & 0xFFu; }
// The nearest voxel of `mask` to u.
fn clayNearest(mask: u32, u: vec3f) -> u32 {
  if ((mask & (1u << 13u)) != 0u) { return clayId(13u); }
  var best = BIG; var id = 0u;
  for (var j = 0u; j < 27u; j++) {
    if (((mask >> j) & 1u) == 0u) { continue; }
    let e = u - (vec3f(vec3u(j % 3u, (j / 3u) % 3u, j / 9u)) - 1.0);
    // The nearest voxel box, not centre: fills belong to what they lean on.
    let g = max(abs(e) - 0.5, vec3f(0.0));
    let q = dot(g, g) + 1e-3 * dot(e, e);
    if (q < best) { best = q; id = clayId(j); }
  }
  return id;
}
// Whether the solid voxels of m are all in one outer layer.
fn clayFlat(m: u32) -> bool {
  return (m & ~0x1249249u) == 0u || (m & ~0x4924924u) == 0u || (m & ~0x1c0e07u) == 0u || (m & ~0x70381c0u) == 0u || (m & ~0x1ffu) == 0u || (m & ~0x7fc0000u) == 0u;
}
// The see-through voxels of claySolid, taken out of clayOpaque.
fn clayClear() -> u32 {
  if (shapeTable[2].x == 0) { return 0u; }
  var clear = 0u;
  for (var j = 0u; j < 27u; j++) {
    if (((claySolid >> j) & 1u) != 0u && seeThrough(clayId(j))) { clear |= 1u << j; }
  }
  clayOpaque &= ~clear;
  // An empty cell goes with the voxel below it, then above, then with the opaque: a post coming
  // out of water gets no collar, and the floor stays whole around a block of glass on it.
  var own = 13u;
  if ((claySolid & (1u << own)) == 0u) { own = select(22u, 4u, (claySolid & (1u << 4u)) != 0u); }
  clayOwn = (clear & (1u << own)) == 0u;
  return clear;
}
fn clayCell(ro: vec3f, d: vec3f, inv: vec3f, c: vec3i, t0: f32, t1: f32, n0: vec3f, inside: u32) -> Hit {
  var h: Hit; h.hit = false; h.t = t0; h.n = n0;
  claySolid = 0u;
  let at = wholeBrick(c, 1);
  if (at.y != 2u) {
    var same = 0u;
    for (var j = 0u; j < 9u; j++) {
      var r: u32;
      if (at.y == 1u) { r = poolRow(at.x - 73u + 8u * (j % 3u) + 64u * (j / 3u)); }
      else { r = shapeRow(c + vec3i(0, i32(j % 3u) - 1, i32(j / 3u) - 1)); }
      clayRow[j] = r;
      if (r != 0u) {
        claySolid |= (select(0u, 1u, (r & 0xFFu) != 0u) | select(0u, 2u, (r & 0xFF00u) != 0u) | select(0u, 4u, (r & 0xFF0000u) != 0u)) << (3u * j);
        same += select(0u, 1u, r == inside * 0x10101u);
      }
    }
    // Deep inside the medium.
    if (inside != 0u && same == 9u) { clayPrev = vec2f(0.5, 0.0); clayOn = true; return h; }
  }
  // In the air next to a flat side (every solid voxel around is in one layer on one side): the
  // surface can't come out of that layer. The common case, so worth not looking for it.
  if (inside == 0u && claySolid != 0u && clayFlat(claySolid)) { clayOn = false; return h; }
  clayOpaque = claySolid;
  var clear = 0u;
  if (inside != 0u) { clear = clayClear(); }
  let o = (ro - vec3f(c) - 0.5) + d * t0;
  let half = vec3f(0.5);
  if (claySolid == 0u) {
    clayPrev = vec2f(0.5, 0.0); clayOn = true;
    if (inside != 0u) { h.hit = true; h.id = 0u; }
    return h;
  }
  if (inside != 0u) {
    // The see-through material here: one per cell, so two different ones meet at voxel faces.
    let id = select(0u, clayNearest(clear, vec3f(0.0)), clear != 0u);
    if (id != inside) {
      h.hit = true; h.id = id;
      if (id == 0u) { h.id = clayNearest(clayOpaque, o); }
      return h;
    }
    if (claySolid == CLAY_FULL && clayOpaque == 0u) { clayPrev = vec2f(0.5, 0.0); clayOn = true; return h; }
  }
  let len = t1 - t0;
  let steps = clamp(ceil(len * 2.0), 1.0, 4.0);
  // The search, one look at the field per turn: 0 where the ray starts, 1 step by step along the
  // cell, 2 the lowest point between two steps (so thin edges aren't stepped over), 3 closing in
  // on the end of the medium between lo and hi, 4 the normal there, 5 what is just past it.
  var stage = select(0, 1, clayOn);
  var t = select(0.0, len / steps, clayOn);
  var step = 1.0; var turns = 0;
  var next = clayPrev;
  var lo = 0.0; var hi = 0.0; var vlo = 0.0; var vhi = 0.0;
  var medium = inside;
  clayOn = true;
  for (var k = 0; k < 24; k++) {
    let e = clayRoom(clamp(o + d * t, -half, half), medium);
    let v = vec2f(e.w, dot(e.xyz, d));
    if (stage == 0) {
      clayPrev = v;
      if (v.x < 0.0) {
        if (v.y <= 0.0) {
          // Starting past the surface: in through the side of the scene's box, or a hair off.
          h.hit = true;
          if (t0 <= 0.0) { h.n = normalize(e.xyz - d * 1e-4); }
          stage = 5;
          if (inside == 0u) { clear = clayClear(); medium = 1u; }
          continue;
        }
        clayPrev.x = 1e-6;
      }
      stage = 1; t = len / steps;
    } else if (stage == 1 || stage == 2) {
      if (v.x < 0.0) {
        lo = len * (step - 1.0) / steps; vlo = clayPrev.x; hi = t; vhi = v.x;
        stage = 3;
      } else {
        if (stage == 1) {
          next = v;
          if (clayPrev.y < 0.0 && v.y > 0.0) {
            stage = 2;
            t = len * (step - 1.0 + clayPrev.y / (clayPrev.y - v.y)) / steps;
            continue;
          }
        }
        clayPrev = next;
        if (step >= steps) { return h; }
        step += 1.0; stage = 1; t = len * step / steps;
      }
    } else if (stage == 3) {
      if (v.x < 0.0) { hi = t; vhi = v.x; } else { lo = t; vlo = v.x; }
      turns++;
    } else if (stage == 4) {
      h.hit = true; h.t = t0 + lo; h.n = normalize(e.xyz);
      if (inside == 0u) { clear = clayClear(); medium = 1u; }
      if (clear == 0u || clayOpaque == 0u) { break; }
      stage = 5; t = hi;
      continue;
    } else { break; }
    if (stage == 3) {
      t = mix(lo, hi, clamp(vlo / max(vlo - vhi, 1e-9), 0.08, 0.92));
      if (turns >= 6 || vlo < 1e-6) { stage = 4; t = lo; }
    }
  }
  // Into the opaque: the voxel it leans on. Else out of the medium, or into the one here.
  if (clear == 0u || (clayOpaque != 0u && clayInOpaque)) { h.id = clayNearest(clayOpaque, clamp(o + d * hi, -half, half)); }
  else if (inside != 0u) { h.id = 0u; }
  else { h.id = clayNearest(clear, vec3f(0.0)); }
  if (inside != 0u && clayOpaque == 0u) { h.id = 0u; }
  return h;
}

// ---------- the walk ----------
fn shapeInCell(ro: vec3f, d: vec3f, inv: vec3f, c: vec3i, t0: f32, t1: f32, n0: vec3f, inside: u32) -> Hit {
  if (SHAPE == SHAPE_MARCHING) { return marchingCell(ro, d, inv, c, t0, t1, n0, inside); }
  if (SHAPE == SHAPE_CLAY) { return clayCell(ro, d, inv, c, t0, t1, n0, inside); }
  return solidCell(ro, d, inv, c, t0, t1, n0, inside);
}

// traceGrid for the shapes: ro is in grid space.
fn traceShaped(ro0: vec3f, rd: vec3f, inside: u32) -> Hit {
  // Marching walks the boxes between voxel centres: the same grid, shifted by half a voxel.
  let shift = select(0.0, 0.5, SHAPE == SHAPE_MARCHING);
  let ro = ro0 + shift;
  let lo = vec3f(0.0, 0.0, f32(groundCut())) + shift;
  // Lego studs stand on top of the highest voxels.
  let hi = vec3f(P.dims.xyz) + shift + vec3f(0.0, 0.0, select(0.0, 1.0, SHAPE == SHAPE_LEGO));
  let inv = safeInv(rd);
  let stepf = sign(rd);
  let st = vec3i(stepf);
  let ta = (lo - ro) * inv; let tb = (hi - ro) * inv;
  let tmin3 = min(ta, tb); let tmax3 = max(ta, tb);
  let tEnter = max(max(tmin3.x, tmin3.y), max(tmin3.z, 0.0));
  let tExit = min(min(tmax3.x, tmax3.y), tmax3.z);
  // Out of a medium at the side of the grid, as in traceGrid.
  var edge: Hit; edge.hit = inside != 0u; edge.id = 0u; edge.t = select(BIG, max(tExit, 0.0), inside != 0u);
  if (tmax3.x <= tmax3.y && tmax3.x <= tmax3.z) { edge.n = vec3f(-stepf.x, 0.0, 0.0); }
  else if (tmax3.y <= tmax3.z) { edge.n = vec3f(0.0, -stepf.y, 0.0); }
  else { edge.n = vec3f(0.0, 0.0, -stepf.z); }
  if (tEnter >= tExit) { return edge; }
  var n = -rd;
  if (tEnter > 0.0) {
    if (tmin3.x >= tmin3.y && tmin3.x >= tmin3.z) { n = vec3f(-stepf.x, 0.0, 0.0); }
    else if (tmin3.y >= tmin3.z) { n = vec3f(0.0, -stepf.y, 0.0); }
    else { n = vec3f(0.0, 0.0, -stepf.z); }
  }
  slotBrick = vec3i(-9);
  clayOn = false;
  let cLo = vec3i(0, 0, groundCut());
  let cHi = vec3i(ceil(hi)) - vec3i(1);
  let B = f32(BRICK);
  let bHi = cHi / BRICK;
  var brick = clamp(vec3i(floor((ro + rd * tEnter) / B)), vec3i(0), bHi);
  let bDelta = abs(inv) * B;
  let tDelta = abs(inv);
  var bNext = select(vec3f(BIG), (vec3f(brick) * B + max(stepf, vec3f(0.0)) * B - ro) * inv, st != vec3i(0));
  var t = tEnter;
  for (var i = 0; i < 1024; i++) {
    if (any(brick < vec3i(0)) || any(brick > bHi) || t > tExit) { break; }
    let tOut = min(min(min(bNext.x, bNext.y), bNext.z), tExit);
    // Inside a medium every cell must be walked. In air, only bricks with something in reach.
    var walk = inside != 0u;
    var bits = vec2u(0xFFFFFFFFu);
    if (!walk) {
      if (SHAPE < SHAPE_LEGO) { walk = slotAt(brick) != 0u; }
      else if (SHAPE == SHAPE_LEGO) { walk = slotAt(brick) != 0u || slotAt(brick - vec3i(0, 0, 1)) != 0u; }
      else { bits = nearBits(brick); walk = any(bits != vec2u(0u)); }
    }
    if (!walk) {
      clayPrev = vec2f(0.5, 0.0); clayOn = true;
    } else {
      let vLo = max(brick * BRICK, cLo);
      let vHi = min(brick * BRICK + vec3i(BRICK - 1), cHi);
      var v = clamp(vec3i(floor(ro + rd * t)), vLo, vHi);
      var tNext = select(vec3f(BIG), (vec3f(v) + max(stepf, vec3f(0.0)) - ro) * inv, st != vec3i(0));
      for (var k = 0; k < 32; k++) {
        // (At tOut the ray is out of the brick or the scene's box: v would be a cell it never enters.)
        if (any(v < vLo) || any(v > vHi) || t >= tOut) { break; }
        let tCell = max(min(min(min(tNext.x, tNext.y), tNext.z), tExit), t);
        if (isNear(bits, v)) {
          let h = shapeInCell(ro, rd, inv, v, t, tCell, n, inside);
          if (h.hit) { return h; }
        } else { clayPrev = vec2f(0.5, 0.0); clayOn = true; }
        if (tNext.x < tNext.y && tNext.x < tNext.z) { v.x += st.x; t = tCell; tNext.x += tDelta.x; n = vec3f(-stepf.x, 0.0, 0.0); }
        else if (tNext.y < tNext.z) { v.y += st.y; t = tCell; tNext.y += tDelta.y; n = vec3f(0.0, -stepf.y, 0.0); }
        else { v.z += st.z; t = tCell; tNext.z += tDelta.z; n = vec3f(0.0, 0.0, -stepf.z); }
      }
    }
    if (bNext.x < bNext.y && bNext.x < bNext.z) { brick.x += st.x; t = bNext.x; bNext.x += bDelta.x; n = vec3f(-stepf.x, 0.0, 0.0); }
    else if (bNext.y < bNext.z) { brick.y += st.y; t = bNext.y; bNext.y += bDelta.y; n = vec3f(0.0, -stepf.y, 0.0); }
    else { brick.z += st.z; t = bNext.z; bNext.z += bDelta.z; n = vec3f(0.0, 0.0, -stepf.z); }
  }
  return edge;
}

// The scene as it is rendered: traceScene for cubes, the shaped surfaces otherwise.
fn traceWorld(ro: vec3f, rd: vec3f, inside: u32) -> Hit {
  if (OBJECT_FLAGS) { skipAs = inside; }
  if (SHAPE == 0u) { return traceScene(ro, rd, inside); }
  var h = traceShaped(ro - P.gridOrigin.xyz, rd, inside);
  // Normals always face the ray (a tangent one can round to the other side).
  if (h.hit) {
    let c = dot(h.n, rd);
    if (c > -1e-4) { h.n = normalize(h.n - rd * (c + 2e-4)); }
  }
  if (P.ground.w > 0.5 && rd.z < 0.0) {
    let tg = (P.gridOrigin.w - ro.z) / rd.z;
    if (tg > 0.0 && (!h.hit || tg < h.t + EPS)) {
      h.hit = true; h.t = tg; h.n = vec3f(0.0, 0.0, 1.0); h.id = GROUND_ID;
    }
  }
  return h;
}

// Whether a ray towards the lamp voxel in `cell` meets its surface first (the light of a shaped
// lamp: sampleLamp aims at the voxel's cube, and only the rays that meet the shape count).
fn lampSeen(o: vec3f, l: vec3f, cell: vec3f) -> vec3f {
  if (OBJECT_FLAGS) { skipRule = RULE_GATHER; }
  let h = traceWorld(o, l, 0u);
  if (!h.hit || h.id == GROUND_ID || h.id == 0u) { return vec3f(0.0); }
  if (MATTE == 2u) { shadowBlocker = h.id; }
  if (mats[h.id].a.x != 3.0 || any(shapeCell(o + l * h.t, h.n) != cell)) { return vec3f(0.0); }
  if (MATTE == 2u) { shadowBlocker = 0u; }
  return vec3f(fogTransmittance(o, l, h.t));
}
// lampPdf for a shaped lamp: the chance that sampleLamp(p, sn) aims along l at the voxel in
// `cell`. 0 where the surface isn't in a lamp's own voxel (studs and fills): it is found by
// bounce rays only.
fn lampPdfShaped(id: u32, cell: vec3f, p: vec3f, sn: vec3f, l: vec3f) -> f32 {
  if (brickVoxelAt(vec3i(cell)) != id) { return 0.0; }
  let o = p - P.gridOrigin.xyz - cell - 0.5;
  let inv = safeInv(l);
  let face = min((vec3f(-0.5) - o) * inv, (vec3f(0.5) - o) * inv);
  let t = max(max(face.x, face.y), face.z);
  if (t <= 0.0) { return 0.0; }
  var n = vec3f(0.0, 0.0, 1.0);
  if (face.x >= face.y && face.x >= face.z) { n = vec3f(1.0, 0.0, 0.0); } else if (face.y >= face.z) { n = vec3f(0.0, 1.0, 0.0); }
  return lampPdf(id, cell, p, sn, n, l, t);
}
