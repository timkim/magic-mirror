// Bloom, fitted against MagicaVoxel (lamp-test.vox with and without bloom): downsample the averaged
// image to quarter resolution, keeping the light above the threshold (by brightness, in its own
// colour), then add up seven blurs of it, each twice as wide as the last, equally weighted. That
// gives MagicaVoxel's glow: bright near the light with a long, faint tail. The present pass adds it.

export const BLOOM_WGSL = /* wgsl */ `
struct Bloom {
  srcSize: vec2u,
  dstSize: vec2u,
  samples: f32,
  exposure: f32,
  threshold: f32,
  radius: f32,     // blur radius in quarter-res pixels for this pass
  dir: vec2f,      // (1,0) horizontal, (0,1) vertical
  traced: f32,    // samples summed in the path tracer's buffer (samples is 1 for denoised input)
  pad: f32,
};
@group(0) @binding(0) var<uniform> B: Bloom;
@group(0) @binding(1) var<storage, read> accum: array<vec4f>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var src: texture_2d<f32>;
@group(0) @binding(4) var prev: texture_2d<f32>;
// The path tracer's sums: w is how much brighter the bloom sees each pixel (_ldr emitters).
@group(0) @binding(5) var<storage, read> sums: array<vec4f>;

@compute @workgroup_size(8, 8)
fn prep(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= B.dstSize.x || gid.y >= B.dstSize.y) { return; }
  let scale = vec2f(B.srcSize) / vec2f(B.dstSize);
  let x0 = u32(f32(gid.x) * scale.x);
  let y0 = u32(f32(gid.y) * scale.y);
  let nx = max(1u, u32(ceil(scale.x)));
  let ny = max(1u, u32(ceil(scale.y)));
  var c = vec3f(0.0);
  var n = 0.0;
  for (var y = 0u; y < ny; y++) {
    for (var x = 0u; x < nx; x++) {
      let px = min(vec2u(x0 + x, y0 + y), B.srcSize - vec2u(1u));
      let i = px.y * B.srcSize.x + px.x;
      c += accum[i].rgb * (sums[i].w / max(B.traced, 1.0));
      n += 1.0;
    }
  }
  c = c / (n * max(B.samples, 1.0)) * B.exposure;
  let lum = dot(c, vec3f(0.2126, 0.7152, 0.0722));
  c = c * max(lum - B.threshold, 0.0) / max(lum, 1e-6);
  textureStore(dst, gid.xy, vec4f(min(c, vec3f(64.0)), 1.0));
}

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= B.dstSize.x || gid.y >= B.dstSize.y) { return; }
  let r = max(B.radius, 0.5);
  let taps = i32(min(ceil(r), 48.0));
  let sigma = max(r / 2.0, 0.5);
  var c = vec3f(0.0);
  var wsum = 0.0;
  for (var i = -taps; i <= taps; i++) {
    let p = clamp(vec2i(gid.xy) + vec2i(B.dir * f32(i)), vec2i(0), vec2i(B.dstSize) - vec2i(1));
    let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
    c += textureLoad(src, p, 0).rgb * w;
    wsum += w;
  }
  textureStore(dst, gid.xy, vec4f(c / wsum, 1.0));
}

// One level of the sum: dst = prev + src × weight (radius holds the weight; a negative weight
// starts the sum, ignoring prev).
@compute @workgroup_size(8, 8)
fn accumulate(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= B.dstSize.x || gid.y >= B.dstSize.y) { return; }
  let c = textureLoad(src, vec2i(gid.xy), 0).rgb * abs(B.radius);
  let p = select(textureLoad(prev, vec2i(gid.xy), 0).rgb, vec3f(0.0), B.radius < 0.0);
  textureStore(dst, gid.xy, vec4f(c + p, 1.0));
}
`;
