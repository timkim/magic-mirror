
// Outlines, from one view of guide.wgsl: `edges` finds where two neighbouring pixels are of
// different things, `ink` draws a line along those places and adds it to the sum over the views.
struct Lines {
  size: vec2u,
  half: f32,       // half the line's width, in pixels
  span: f32,       // what a pixel spans at distance 1 (orthographic: at any distance), in voxels
  fwd: vec4f,      // the way the camera looks; w: 1 = orthographic
  place: vec2f,    // where in the pixel this view's rays went
  kinds: u32,      // 1 between objects, 2 at depth jumps, 4 at creases
  pad: u32,
};
@group(0) @binding(0) var<uniform> U: Lines;
@group(0) @binding(1) var<storage, read> view: array<vec4u>;
@group(0) @binding(2) var<storage, read_write> edge: array<u32>;   // per pixel: the edge to the right and the one below, 0-1
@group(0) @binding(3) var<storage, read_write> marks: array<vec2f>;

const GROUND = 65535u;
fn unpackNormal(v: u32) -> vec3f {
  let e = (vec2f(f32(v & 0xFFu), f32((v >> 8u) & 0xFFu)) - 127.0) / 127.0;
  var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
  let t = max(-n.z, 0.0);
  n = vec3f(n.xy - select(vec2f(-t), vec2f(t), n.xy >= vec2f(0.0)), n.z);
  return normalize(n);
}
// How far apart two neighbouring pixels' points on one surface can be, in voxels: more far away
// and at a grazing angle.
fn footprint(p: vec3f, n: vec3f) -> f32 {
  let far = length(p);
  if (U.fwd.w > 0.5) { return U.span / max(abs(dot(n, U.fwd.xyz)), 0.12); }
  return U.span * far / max(abs(dot(n, p)) / max(far, 1e-6), 0.12);
}
// How much of an edge there is between two pixels, 0-1.
fn edgeBetween(a: vec4u, b: vec4u) -> f32 {
  let ia = a.w >> 16u; let ib = b.w >> 16u;
  if (ia == 0u && ib == 0u) { return 0.0; }
  if (ia == 0u || ib == 0u) {
    // Against the sky. The horizon isn't an outline.
    return select(0.0, 1.0, (U.kinds & 3u) != 0u && ia != GROUND && ib != GROUND);
  }
  if ((U.kinds & 1u) != 0u && ia != ib) { return 1.0; }
  let pa = bitcast<vec3f>(a.xyz); let pb = bitcast<vec3f>(b.xyz);
  let na = unpackNormal(a.w); let nb = unpackNormal(b.w);
  var e = 0.0;
  if ((U.kinds & 2u) != 0u) {
    // How far each point is off the plane of the other's surface: nothing along a flat floor
    // however it is seen, and across an edge no more than a pixel can span. What is left is a
    // jump. One voxel's isn't drawn (rough ground would be all lines), two voxels' is.
    let fa = footprint(pa, na); let fb = footprint(pb, nb);
    let off = max(abs(dot(na, pb - pa)) - 1.5 * fb, abs(dot(nb, pa - pb)) - 1.5 * fa);
    e = smoothstep(1.2, 1.7, off);
  }
  if ((U.kinds & 4u) != 0u && dot(na, nb) < 0.8) {
    // (Where a voxel is only a few pixels, its edges would fill the picture: they fade out.)
    let voxel = 1.0 / (U.span * select(length(pa), 1.0, U.fwd.w > 0.5));
    e = max(e, smoothstep(2.0, 6.0, voxel));
  }
  return e;
}

@compute @workgroup_size(8, 8)
fn edges(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let i = gid.y * U.size.x + gid.x;
  var e = vec2f(0.0);
  if (gid.x + 1u < U.size.x) { e.x = edgeBetween(view[i], view[i + 1u]); }
  if (gid.y + 1u < U.size.y) { e.y = edgeBetween(view[i], view[i + U.size.x]); }
  edge[i] = pack2x16unorm(e);
}

@compute @workgroup_size(8, 8)
fn ink(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let o = vec2i(gid.xy);
  let r = i32(ceil(U.half + 0.75));
  var most = 0.0;
  for (var y = -r - 1; y <= r; y++) {
    for (var x = -r - 1; x <= r; x++) {
      let p = o + vec2i(x, y);
      if (any(p < vec2i(0)) || any(p >= vec2i(U.size))) { continue; }
      let bits = edge[u32(p.y) * U.size.x + u32(p.x)];
      if (bits == 0u) { continue; }
      let e = unpack2x16unorm(bits);
      // From the middle of this pixel to the side the two pixels share (as this view's rays went).
      let d = vec2f(f32(x), f32(y)) + U.place - vec2f(0.5);
      let right = length(vec2f(d.x + 0.5, max(abs(d.y) - 0.5, 0.0)));
      let below = length(vec2f(max(abs(d.x) - 0.5, 0.0), d.y + 0.5));
      let c = clamp((vec2f(U.half) - vec2f(right, below)) * 2.0 + vec2f(0.5), vec2f(0.0), vec2f(1.0));
      most = max(most, max(e.x * c.x, e.y * c.y));
    }
  }
  marks[u32(o.y) * U.size.x + u32(o.x)].x += most;
}
