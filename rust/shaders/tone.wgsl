
// Toon shading and white balance, on the picture's light before bloom and the tone curve (denoised
// or not). What comes out has the form of the denoiser's result: an average, times coverage with a
// transparent background.
struct Tone {
  size: vec2u,
  samples: f32,       // the sums in src are of this many samples (1: an average)
  guides: f32,        // and the guides of this many
  balance: vec4f,     // what each channel is multiplied by; w: the exposure
  bands: f32,         // 0: no toon shading
  softness: f32,
  views: f32,         // the views summed in marks (0: none, everything is shaded)
  matte: u32,         // 1: src.w is coverage
};
@group(0) @binding(0) var<uniform> U: Tone;
@group(0) @binding(1) var<storage, read> src: array<vec4f>;
@group(0) @binding(2) var<storage, read> feat: array<vec4f>;
@group(0) @binding(3) var<storage, read> marks: array<vec2f>;
@group(0) @binding(4) var<storage, read_write> dst: array<vec4f>;

fn finite4(c: vec4f) -> vec4f {
  let e = bitcast<vec4u>(c) & vec4u(0x7f800000u);
  return select(c, vec4f(0.0), e == vec4u(0x7f800000u));
}
fn lum(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

// The light on a surface that counts as full, after exposure, and how evenly the steps look.
const FULL = 1.6;
const CURVE = 2.2;

// The picture's light at a pixel without its surface's colour; w: the coverage.
fn lightAt(i: u32) -> vec4f {
  let c = finite4(src[i]) / U.samples;
  let cover = select(1.0, c.w, U.matte == 1u);
  let k = max(cover, 1e-5);
  return vec4f(c.rgb / k / albedoAt(i, k), cover);
}
fn albedoAt(i: u32, cover: f32) -> vec3f { return max(finite4(feat[2u * i]).rgb / (U.guides * cover), vec3f(0.02)); }
// The way the surface faces, and how far away it is.
fn guideAt(i: u32, cover: f32) -> vec4f {
  let n = 1.0 / (U.guides * cover);
  return vec4f(finite4(feat[2u * i + 1u]).xyz, finite4(feat[2u * i]).w) * n;
}
fn mattAt(i: u32) -> f32 { if (U.views <= 0.0) { return 1.0; } return marks[i].y / U.views; }
// Brightness on the scale the bands are even on: 0 to U.bands.
fn step01(light: vec3f) -> f32 { return pow(clamp(lum(light) * U.balance.w / FULL, 0.0, 1.0), 1.0 / CURVE) * U.bands; }

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  if (gid.x >= U.size.x || gid.y >= U.size.y) { return; }
  let i = gid.y * U.size.x + gid.x;
  let l = lightAt(i);
  let k = max(l.w, 1e-5);
  let albedo = albedoAt(i, k);
  var c = l.rgb * albedo;
  let matt = mattAt(i);
  if (U.bands > 0.0 && matt > 0.0) {
    // The light is smoothed a little over the surface first: a step would turn what is left of the
    // noise into ragged edges. The steps' edges are then never sharper than the light's own change
    // from pixel to pixel, so a shadow's edge stays smooth instead of turning into stairs.
    let own = step01(l.rgb);
    let here = guideAt(i, k);
    let at = vec2i(gid.xy);
    var sum = 0.0; var wsum = 0.0;
    var tilt = vec2f(0.0); var spread = vec2f(1e-6);
    for (var y = -2; y <= 2; y++) {
      for (var x = -2; x <= 2; x++) {
        let q = at + vec2i(x, y);
        if (any(q < vec2i(0)) || any(q >= vec2i(U.size))) { continue; }
        let j = u32(q.y) * U.size.x + u32(q.x);
        let m = lightAt(j);
        let there = guideAt(j, max(m.w, 1e-5));
        let d = vec2f(f32(x), f32(y));
        var w = exp(-dot(d, d) / 3.0) * m.w * mattAt(j);
        let turn = there.xyz - here.xyz;
        w *= exp(-12.0 * dot(turn, turn)) * exp(-abs(there.w - here.w) / (here.w * 0.02 + 0.5));
        if (j == i) { w = 1.0; }
        let v = step01(m.rgb);
        sum += v * w; wsum += w;
        tilt += w * d * (v - own); spread += w * d * d;
      }
    }
    let v = sum / wsum;
    let slope = length(tilt / spread);
    // Nor where a pixel is of several surfaces (edges, and out of focus): their normals average to
    // a short one.
    let several = 0.5 * smoothstep(0.02, 0.35, 1.0 - dot(here.xyz, here.xyz));
    let soft = clamp(max(max(U.softness * 0.5, slope), several), 1e-3, 0.5);
    let b = clamp(floor(v + 0.5), 1.0, U.bands - 1.0);
    let band = b - 1.0 + smoothstep(-soft, soft, v - b);
    // Band 0 to the last, spread out a little so the darkest and lightest keep their contrast.
    let level = (band + 0.5 + 0.35 * (band / (U.bands - 1.0) - 0.35)) / U.bands;
    let bright = 0.84 * pow(level, CURVE) * FULL / U.balance.w;
    let was = lum(l.rgb);
    // (Where there is next to no light it has no hue to keep.)
    let hue = mix(vec3f(1.0), l.rgb / max(was, 1e-9), smoothstep(0.0, 0.02, was * U.balance.w));
    c = mix(c, hue * bright * albedo, matt);
  }
  dst[i] = vec4f(c * U.balance.rgb * l.w, l.w);
}
