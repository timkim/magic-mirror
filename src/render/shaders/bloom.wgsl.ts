// Bloom, fitted in scene light (before the tone curve) against MagicaVoxel's renders of
// lamp-test.vox (Mix 25-100, Size 1-100, Aspect 0-100): downsample the averaged image to quarter
// resolution, keeping the light above the threshold (by its brightest channel, in its own
// colour), then add up nine Gaussian blurs of it, each twice as wide as the last, weighted by
// bloomWeights (renderer.ts; renderer.rs bloom_weights). The present pass adds Mix × the result.

export const BLOOM_WGSL = /* wgsl */ `
struct Bloom {
  srcSize: vec2u,
  dstSize: vec2u,
  samples: f32,
  exposure: f32,
  threshold: f32,
  radius: f32,     // blur radius in quarter-res pixels for this pass
  dir: vec2f,      // (1,0) horizontal, (0,1) vertical
  pad: vec2f,
};
@group(0) @binding(0) var<uniform> B: Bloom;
@group(0) @binding(1) var<storage, read> accum: array<vec4f>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var src: texture_2d<f32>;
@group(0) @binding(4) var prev: texture_2d<f32>;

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
      c += accum[px.y * B.srcSize.x + px.x].rgb;
      n += 1.0;
    }
  }
  c = c / (n * max(B.samples, 1.0)) * B.exposure;
  // What is above the threshold glows, keeping its hue (a saturated lamp glows in its colour
  // however bright it is). The cap only guards the half-float texture.
  let peak = max(c.r, max(c.g, c.b));
  c = c * max(peak - B.threshold, 0.0) / max(peak, 1e-6);
  c *= min(1.0, 16000.0 / max(peak, 1e-6));
  textureStore(dst, gid.xy, vec4f(c, 1.0));
}

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= B.dstSize.x || gid.y >= B.dstSize.y) { return; }
  // radius = 2 sigma; the kernel runs to 2.5 sigma, so its width is close to the sigma asked for.
  let r = max(B.radius, 0.0);
  let taps = i32(clamp(ceil(r * 1.25), 1.0, 60.0));
  let sigma = max(r / 2.0, 0.05);
  var c = vec3f(0.0);
  var wsum = 0.0;
  for (var i = -taps; i <= taps; i++) {
    let p = vec2i(gid.xy) + vec2i(B.dir * f32(i));
    let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
    wsum += w;
    // Nothing glows beyond the frame: light spread past an edge is lost, as in MagicaVoxel
    // (its wide glows dim towards the edges).
    if (any(p < vec2i(0)) || any(p >= vec2i(B.dstSize))) { continue; }
    c += textureLoad(src, p, 0).rgb * w;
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
