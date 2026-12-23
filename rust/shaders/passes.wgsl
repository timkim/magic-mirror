
// Render passes (out.passes): what the camera's rays meet first, on its own. Appended to the path
// tracer's shader (renderer.rs passes_wgsl), whose rays, voxel shapes and object flags it uses.
// One dispatch is one sample per pixel, with the same rays as the picture's samples of the same
// number, so the edges, depth of field and motion blur agree.

// Per pixel, summed over the samples that met something: [albedo, how many], [normal, depth].
@group(0) @binding(13) var<storage, read_write> passSum: array<vec4f>;
// Per pixel, this sample's: the voxel's grid cell (x | y << 16, z) and in z's upper half its
// palette index, 256 for the ground, or 0xFFFF for nothing. renderer.rs reads it back.
@group(0) @binding(14) var<storage, read_write> passHit: array<vec2u>;

@compute @workgroup_size(8, 8)
fn passes(@builtin(global_invocation_id) gid: vec3u) {
  let w = P.misc.x;
  if (gid.x >= w || gid.y >= P.misc.y) { return; }
  let pixel = gid.y * w + gid.x;
  // As main() starts.
  rngState = pcg(pixel ^ pcg(P.dims.w * 9781u + P.misc.w));
  pixelSeed = pcg(pixel + 0x68E31DA4u) ^ P.misc.w;
  evenDim = select(0u, 32u, flag(FLAG_STOCHASTIC));
  var ro: vec3f; var rd: vec3f;
  var jitter = vec2f(0.5);
  if (flag(FLAG_AA)) { jitter = vec2f(rand(), rand()); }
  cameraRay(vec2f(gid.xy) + jitter, &ro, &rd);
  if (OBJECT_FLAGS) { skipRule = RULE_CAMERA; }
  let h = traceWorld(ro, rd, 0u);
  skipRule = 0u;
  // (flags.w: 1 on the first sample, which starts the sums; 2 when the ground is the shadow
  // catcher, which isn't there to be seen.)
  let first = (P.flags.w & 1u) != 0u;
  var a = select(passSum[2u * pixel], vec4f(0.0), first);
  var b = select(passSum[2u * pixel + 1u], vec4f(0.0), first);
  var hit = vec2u(0u, 0xFFFFu << 16u);
  if (h.hit && !(h.id == GROUND_ID && (P.flags.w & 2u) != 0u)) {
    let hp = ro + rd * h.t;
    // Along the view direction; in a panorama, straight from the camera.
    let depth = select(dot(hp - eye, P.camFwd.xyz), distance(hp, eye), P.lens.z > 0.5);
    var albedo = P.ground.rgb;
    var cell = vec3i(0);
    if (h.id != GROUND_ID) {
      albedo = mats[h.id].color.rgb;
      if (SHAPE == 0u) { cell = vec3i(floor(hp - h.n * 0.5 - P.gridOrigin.xyz)); } else { cell = vec3i(shapeCell(hp, h.n)); }
      cell = clamp(cell, vec3i(0), vec3i(P.dims.xyz) - vec3i(1));
    }
    hit = vec2u(u32(cell.x) | (u32(cell.y) << 16u), u32(cell.z) | (h.id << 16u));
    a += vec4f(albedo, 1.0);
    b += vec4f(h.n, depth);
  }
  passSum[2u * pixel] = a;
  passSum[2u * pixel + 1u] = b;
  passHit[pixel] = hit;
}
