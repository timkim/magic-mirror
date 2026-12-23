
struct D {
  size: vec2u,
  samples: f32,
  step: f32,       // à-trous step in pixels
  strength: f32,   // multiplies the brightness tolerance
  pad0: f32, pad1: f32, pad2: f32,
};
@group(0) @binding(0) var<uniform> U: D;
@group(0) @binding(1) var<storage, read> accum: array<vec4f>;
@group(0) @binding(2) var<storage, read> feat: array<vec4f>;      // per pixel: [albedo, depth], [normal, Σ lum²]
@group(0) @binding(3) var<storage, read> src: array<vec4f>;       // illumination + variance
@group(0) @binding(4) var<storage, read_write> dst: array<vec4f>;

// Transparent background (MATTE in pathtrace.wgsl), fixed per pipeline. 0: off. 1: the sums are of
// the samples that hit something, accum.w of them, so a pixel is their average, and pixels weigh
// in by how much of them is covered: the background never gets into the picture. 2: the shadow
// catcher's own image, the share of its light each pixel of the ground is missing (shadowPrep).
override MATTE: u32 = 0u;

// A pixel's sum that isn't a finite number (NaN or infinity, checked on the bits so no compiler
// can optimise the test away) reads as black, so one bad pixel can't spread through the blurs
// and black out the whole frame.
fn finite3(c: vec3f) -> vec3f {
  let e = bitcast<vec3u>(c) & vec3u(0x7f800000u);
  return select(c, vec3f(0.0), e == vec3u(0x7f800000u));
}

fn lum(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }
fn idx(p: vec2i) -> u32 { return u32(p.y) * U.size.x + u32(p.x); }
fn inside(p: vec2i) -> bool { return p.x >= 0 && p.y >= 0 && p.x < i32(U.size.x) && p.y < i32(U.size.y); }
fn n_inv() -> f32 { return 1.0 / max(U.samples, 1.0); }
// 1 / the samples a pixel's sums are of.
fn inv(i: u32) -> f32 { if (MATTE == 1u) { return 1.0 / max(accum[i].w, 1e-6); } return n_inv(); }
fn albedoAt(i: u32) -> vec3f { return max(finite3(feat[2u * i].rgb) * inv(i), vec3f(0.02)); }
fn depthAt(i: u32) -> f32 {
  if (MATTE == 2u) { return feat[shadowAt(i) + 1u].w / max(feat[shadowAt(i)].w, 1.0); }
  return finite3(feat[2u * i].www).x * inv(i);
}
fn normalAt(i: u32) -> vec3f {
  if (MATTE == 2u) { return vec3f(0.0, 0.0, 1.0); }
  return finite3(feat[2u * i + 1u].xyz) * inv(i);
}
fn illumAt(i: u32) -> vec3f { return finite3(accum[i].rgb) * inv(i) / albedoAt(i); }
// How much pixel i counts for its neighbours.
fn coverAt(i: u32) -> f32 {
  if (MATTE == 2u) { return select(0.0, feat[shadowAt(i)].x * n_inv(), feat[shadowAt(i)].w > 0.0); }
  return accum[i].w * n_inv();
}
// The shadow catcher's sums (addMatte in pathtrace.wgsl), and the share of light missing.
fn shadowAt(i: u32) -> u32 { return 2u * (U.size.x * U.size.y + i); }
fn missingAt(i: u32) -> f32 { let f = feat[shadowAt(i)]; return finite3(f.yyy).x / max(f.z, 1e-12); }

@compute @workgroup_size(8, 8)
fn prep(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let p = vec2i(gid.xy);
  let i = idx(p);
  let c = illumAt(i);
  // Variance of this pixel's mean, from its own samples...
  let m1 = lum(c);
  let m2 = feat[2u * i + 1u].w * inv(i);
  let temporal = max(m2 - m1 * m1, 0.0) * inv(i);
  // ...and, while there are few samples, from its neighbours on the same surface.
  var s1 = 0.0; var s2 = 0.0; var sw = 0.0;
  let n = normalAt(i);
  for (var y = -1; y <= 1; y++) {
    for (var x = -1; x <= 1; x++) {
      let q = p + vec2i(x, y);
      if (!inside(q)) { continue; }
      let j = idx(q);
      var w = select(0.0, 1.0, dot(normalAt(j), n) > 0.5 || (x == 0 && y == 0));
      if (MATTE == 1u && accum[j].w <= 0.0) { w = 0.0; }
      let l = lum(illumAt(j));
      s1 += l * w; s2 += l * l * w; sw += w;
    }
  }
  let mean = s1 / max(sw, 1.0);
  let spatial = max(s2 / max(sw, 1.0) - mean * mean, 0.0);
  let k = clamp((U.samples - 1.0) / 15.0, 0.0, 1.0);
  dst[i] = vec4f(c, mix(spatial, temporal, k));
}

@compute @workgroup_size(8, 8)
fn atrous(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let p = vec2i(gid.xy);
  let i = idx(p);
  let cp = src[i];
  if (MATTE != 0u && coverAt(i) <= 0.0) { dst[i] = vec4f(0.0); return; }
  let np = normalAt(i);
  let zp = depthAt(i);
  let lp = lum(cp.rgb);
  let sky = dot(np, np) < 0.25;
  let tolL = U.strength * 4.0 * sqrt(max(cp.w, 0.0)) + 1e-4;
  let tolZ = max(zp, 1.0) * 0.02 * U.step + 0.5;
  let kern = array<f32, 3>(0.375, 0.25, 0.0625);
  var sum = vec3f(0.0);
  var vsum = 0.0;
  var wsum = 0.0;
  for (var y = -2; y <= 2; y++) {
    for (var x = -2; x <= 2; x++) {
      let q = p + vec2i(x, y) * i32(U.step);
      if (!inside(q)) { continue; }
      let j = idx(q);
      let cq = src[j];
      let nq = normalAt(j);
      var w = kern[abs(x)] * kern[abs(y)];
      if (MATTE != 0u) { w *= coverAt(j); if (w <= 0.0) { continue; } }
      if (x != 0 || y != 0) {
        let skyQ = dot(nq, nq) < 0.25;
        if (sky != skyQ) { continue; }
        if (!sky) { w *= pow(max(dot(np, nq), 0.0), 64.0); }
        w *= exp(-abs(zp - depthAt(j)) / tolZ);
        w *= exp(-abs(lp - lum(cq.rgb)) / tolL);
      }
      sum += cq.rgb * w;
      vsum += cq.w * w * w;
      wsum += w;
    }
  }
  dst[i] = vec4f(sum / wsum, vsum / (wsum * wsum));
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let i = idx(vec2i(gid.xy));
  if (MATTE == 2u) { dst[i] = vec4f(clamp(src[i].x, 0.0, 1.0) * coverAt(i)); return; }
  if (MATTE == 1u) { dst[i] = vec4f(src[i].rgb * albedoAt(i), 1.0) * coverAt(i); return; }
  dst[i] = vec4f(src[i].rgb * albedoAt(i), 1.0);
}

// The shadow catcher's image for the passes above (MATTE 2): the share of light missing at each
// pixel of the ground, and the variance of that (a ratio of two sums over the same samples).
@compute @workgroup_size(8, 8)
fn shadowPrep(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let p = vec2i(gid.xy);
  let i = idx(p);
  let a = feat[shadowAt(i)]; let b = feat[shadowAt(i) + 1u];
  if (a.w <= 0.0) { dst[i] = vec4f(0.0); return; }
  let r = missingAt(i);
  let temporal = max(b.x - 2.0 * r * b.y + r * r * b.z, 0.0) / max(a.z * a.z, 1e-12);
  var s1 = 0.0; var s2 = 0.0; var sw = 0.0;
  for (var y = -1; y <= 1; y++) {
    for (var x = -1; x <= 1; x++) {
      let q = p + vec2i(x, y);
      if (!inside(q)) { continue; }
      let j = idx(q);
      if (feat[shadowAt(j)].w <= 0.0) { continue; }
      let v = missingAt(j);
      s1 += v; s2 += v * v; sw += 1.0;
    }
  }
  let mean = s1 / max(sw, 1.0);
  let spatial = max(s2 / max(sw, 1.0) - mean * mean, 0.0);
  let k = clamp((a.w - 1.0) / 15.0, 0.0, 1.0);
  dst[i] = vec4f(vec3f(r), mix(spatial, temporal, k));
}
