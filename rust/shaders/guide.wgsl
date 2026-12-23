
// What outlines and toon shading go by: one ray a pixel, all with the same place in the pixel, on
// the lens and in time, so each such view is a clean picture without noise. Appended to the path
// tracer's shader (look.rs guide_wgsl), whose rays, voxel shapes and object flags it uses. look.rs
// takes several views, each from another place, and lines.wgsl averages what they give.
// P.endPos (unused by a camera that stands still): xy the place in the pixel, zw on the lens.

// Per pixel: where the ray met something, from the camera (three floats), and its normal and
// which object it is of (0 nothing, 65535 the ground).
@group(0) @binding(13) var<storage, read_write> view: array<vec4u>;
// Per slot of pool, 512 object numbers of 16 bits (scene.rs object_ids); one 0 while they aren't needed.
@group(0) @binding(14) var<storage, read> objects: array<u32>;
// Per pixel, summed over the views: ink (lines.wgsl), and how much toon shading applies.
@group(0) @binding(15) var<storage, read_write> marks: array<vec2f>;

fn objectAt(cell: vec3i) -> u32 {
  let slot = textureLoad(bricks, cell >> vec3u(3u), 0).r;
  if (slot == 0u) { return 1u; }
  let l = cell & vec3i(7);
  let i = (slot - 1u) * 512u + u32(l.x | (l.y << 3u) | (l.z << 6u));
  return max((objects[i >> 1u] >> ((i & 1u) * 16u)) & 0xFFFFu, 1u);
}
// The object of the voxel met. A shaped voxel's surface can be in the cell next to it: the nearest
// one of that colour then, the one below first (as `settle` in passes.rs).
fn objectOf(cell: vec3i, id: u32) -> u32 {
  if (arrayLength(&objects) < 2u) { return 1u; }
  if (SHAPE == 0u || brickVoxelAt(cell) == id) { return objectAt(cell); }
  var best = 1000; var at = cell;
  for (var i = 0; i < 27; i++) {
    let d = vec3i(i % 3, (i / 3) % 3, i / 9) - vec3i(1);
    let far = dot(d, d) * 4 + d.z;
    if (far < best && brickVoxelAt(cell + d) == id) { best = far; at = cell + d; }
  }
  return objectAt(at);
}
// A direction in 16 bits (octahedral).
fn packNormal(n: vec3f) -> u32 {
  let o = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
  let s = select(vec2f(-1.0), vec2f(1.0), o >= vec2f(0.0));
  let e = select((vec2f(1.0) - abs(o.yx)) * s, o, n.z >= 0.0);
  let q = vec2u(vec2i(round(clamp(e, vec2f(-1.0), vec2f(1.0)) * 127.0)) + vec2i(127));
  return q.x | (q.y << 8u);
}

@compute @workgroup_size(8, 8)
fn guide(@builtin(global_invocation_id) gid: vec3u) {
  let w = P.misc.x;
  if (gid.x >= w || gid.y >= P.misc.y) { return; }
  let pixel = gid.y * w + gid.x;
  var ro: vec3f; var rd: vec3f;
  cameraRay(vec2f(gid.xy) + P.endPos.xy, &ro, &rd);
  if (any(P.endPos.zw != vec2f(0.0))) {
    let focus = ro + rd * (P.camFwd.w / dot(rd, P.camFwd.xyz));
    ro += P.camRight.xyz * P.endPos.z + P.camUp.xyz * P.endPos.w;
    rd = normalize(focus - ro);
  }
  if (OBJECT_FLAGS) { skipRule = RULE_CAMERA; }
  let h = traceWorld(ro, rd, 0u);
  skipRule = 0u;
  var out = vec4u(0u);
  var matt = 0.0;
  // (flags.w: 1 on the first view, which starts the sums; 2 when the ground is the shadow
  // catcher, which isn't there to be seen.)
  if (h.hit && !(h.id == GROUND_ID && (P.flags.w & 2u) != 0u)) {
    let hp = ro + rd * h.t;
    let far = distance(hp, eye);
    var object = 65535u;
    matt = 1.0;
    if (h.id == GROUND_ID) {
      matt = exp(-far * P.extra.y / 20000.0);
    } else {
      var cell: vec3i;
      if (SHAPE == 0u) { cell = vec3i(floor(hp - h.n * 0.5 - P.gridOrigin.xyz)); } else { cell = vec3i(shapeCell(hp, h.n)); }
      object = objectOf(clamp(cell, vec3i(0), vec3i(P.dims.xyz) - vec3i(1)), h.id);
      let m = mats[h.id];
      // Light of its own, a mirror's and what is seen through glass aren't light on a surface.
      if (m.a.x == 3.0 && m.a.w > 0.0) { matt = 0.0; }
      if (m.a.x == 1.0 || m.a.x == 4.0) { matt = 1.0 - smoothstep(0.0, 0.5, m.a.z); }
      if (isClear(m) && !isSss(m)) { matt *= 1.0 - m.b.w; }
    }
    matt *= exp(-far * P.fog.w);
    out = vec4u(bitcast<vec3u>(hp - P.camPos.xyz), packNormal(h.n) | (object << 16u));
  }
  view[pixel] = out;
  marks[pixel] = select(marks[pixel], vec2f(0.0), (P.flags.w & 1u) != 0u) + vec2f(0.0, matt);
}
