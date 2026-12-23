// For the Marching and Clay shapes (shapes.wgsl): which parts of the grid have a solid voxel in
// reach, so rays in the air step over the rest without looking at 8 or 27 voxels for each cell.
// One bit per 2x2x2 voxels, 64 per brick: set if there is a voxel in them or next to them.
// Run when the voxels change, and only for those two shapes.
struct Size { bricks: vec4u };
@group(0) @binding(0) var<uniform> S: Size;
@group(0) @binding(1) var<storage, read> pool: array<u32>;
@group(0) @binding(2) var bricks: texture_3d<u32>;
@group(0) @binding(3) var<storage, read_write> near: array<vec2u>;

@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  if (any(gid >= S.bricks.xyz)) { return; }
  // The brick and its 26 neighbours.
  var slots: array<u32, 27>;
  var any27 = 0u;
  for (var i = 0; i < 27; i++) {
    let b = vec3i(gid) + vec3i(i % 3, (i / 3) % 3, i / 9) - vec3i(1);
    if (all(b >= vec3i(0)) && all(b < vec3i(S.bricks.xyz))) { slots[i] = textureLoad(bricks, b, 0).r; }
    any27 |= slots[i];
  }
  var out = vec2u(0u);
  if (any27 != 0u) {
    // Rows of 10 voxels along x (one further than the brick at each end), 10 x 10 of them.
    for (var i = 0; i < 100; i++) {
      let y = i % 10 - 1; let z = i / 10 - 1;
      let nb = 3 * (((y + 8) >> 3u) + 3 * ((z + 8) >> 3u));
      let at = u32(((y & 7) << 3u) | ((z & 7) << 6u));
      var row = 0u;
      if (slots[nb] != 0u) { row |= select(0u, 1u, (pool[((slots[nb] - 1u) * 512u + at + 7u) >> 2u] >> 24u) != 0u); }
      if (slots[nb + 1] != 0u) {
        let w = ((slots[nb + 1] - 1u) * 512u + at) >> 2u;
        for (var x = 0u; x < 8u; x++) { row |= select(0u, 2u << x, ((pool[w + (x >> 2u)] >> ((x & 3u) * 8u)) & 0xFFu) != 0u); }
      }
      if (slots[nb + 2] != 0u) { row |= select(0u, 512u, (pool[((slots[nb + 2] - 1u) * 512u + at) >> 2u] & 0xFFu) != 0u); }
      if (row == 0u) { continue; }
      // Block k covers voxels 2k and 2k + 1, and reaches from 2k - 1 to 2k + 2.
      var bx = 0u;
      for (var k = 0u; k < 4u; k++) { bx |= select(0u, 1u << k, ((row >> (2u * k)) & 15u) != 0u); }
      for (var kz = 0; kz < 4; kz++) {
        if (z < 2 * kz - 1 || z > 2 * kz + 2) { continue; }
        for (var ky = 0; ky < 4; ky++) {
          if (y < 2 * ky - 1 || y > 2 * ky + 2) { continue; }
          let bit = u32(4 * ky + 16 * (kz & 1));
          if (kz < 2) { out.x |= bx << bit; } else { out.y |= bx << bit; }
        }
      }
    }
  }
  near[gid.x + S.bricks.x * (gid.y + S.bricks.y * gid.z)] = out;
}
