
// What happens to the picture once it is as it is shown (present.wgsl: exposure, bloom, vignette,
// tone curve, gamma), in this order:
//   develop   lens distortion and colour fringes, then outlines (bent along with the picture),
//             then the colour grade
//   blocks    pixel art: each block's average, snapped to the palette
//   spread    ...and drawn over the block
//   grain     film grain, last (in develop, or in spread with pixel art)
// See look.rs for why.
struct Finish {
  size: vec2u,
  alpha: u32,        // 1: the picture's background is transparent (straight alpha)
  checker: f32,      // on screen: draw it over a checkerboard of squares this big (0: leave it transparent)
  warp: vec4f,       // distortion: strength (barrel positive), zoom; red's and blue's size
  ink: vec4f,        // the outlines' colour; w: 1 / the views summed in marks (0: no outlines)
  grain: vec4f,      // strength (0: none), size in pixels
  seed: vec4u,       // x: the frame; y: 1 = pixel art comes after develop
  lutMin: vec4f,     // w: points a side
  lutMax: vec4f,     // w: strength (0: no table)
  pixel: vec4f,      // block size in pixels, dither, colours in the palette
};
@group(0) @binding(0) var<uniform> U: Finish;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> marks: array<vec2f>;
@group(0) @binding(3) var<storage, read> lut: array<vec4f>;
@group(0) @binding(4) var<storage, read> palette: array<vec4f>;   // per colour: [as shown], [in Oklab]
@group(0) @binding(5) var cells: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}

fn luma(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

// ---------- lens ----------
// The picture at a pixel, premultiplied, with outlines over it.
fn texel(p: vec2i) -> vec4f {
  let q = clamp(p, vec2i(0), vec2i(U.size) - vec2i(1));
  let t = textureLoad(picture, q, 0);
  var c = vec4f(t.rgb * t.a, t.a);
  if (U.ink.w > 0.0) {
    let k = clamp(marks[u32(q.y) * U.size.x + u32(q.x)].x * U.ink.w, 0.0, 1.0);
    c = mix(c, vec4f(U.ink.rgb, 1.0), k);
  }
  return c;
}
// The picture at a place between pixels: a cubic curve (Catmull-Rom) through the sixteen around it,
// which keeps it sharper than mixing the nearest four, kept between those so edges don't ring.
fn cubic(f: f32) -> vec4f {
  return vec4f(f * (-0.5 + f * (1.0 - 0.5 * f)), 1.0 + f * f * (-2.5 + 1.5 * f), f * (0.5 + f * (2.0 - 1.5 * f)), f * f * (-0.5 + 0.5 * f));
}
fn between(at: vec2f) -> vec4f {
  let p = at - vec2f(0.5);
  let i = vec2i(floor(p));
  let f = p - floor(p);
  let wx = cubic(f.x); let wy = cubic(f.y);
  var sum = vec4f(0.0); var lo = vec4f(1e9); var hi = vec4f(-1e9);
  for (var y = 0; y < 4; y++) {
    for (var x = 0; x < 4; x++) {
      let t = texel(i + vec2i(x - 1, y - 1));
      sum += t * wx[x] * wy[y];
      if ((x == 1 || x == 2) && (y == 1 || y == 2)) { lo = min(lo, t); hi = max(hi, t); }
    }
  }
  return clamp(sum, lo, hi);
}
// Where in the picture the light at a place of the finished one comes from; `size` is how big this
// colour's picture is.
fn bent(at: vec2f, size: f32) -> vec2f {
  let middle = vec2f(U.size) * 0.5;
  let v = at - middle;
  let r2 = dot(v, v) / dot(middle, middle);
  return middle + v * (1.0 + U.warp.x * r2) * U.warp.y * size;
}

// ---------- colour grade ----------
fn grade(c: vec3f) -> vec3f {
  let n = i32(U.lutMin.w);
  let p = clamp((c - U.lutMin.xyz) / (U.lutMax.xyz - U.lutMin.xyz), vec3f(0.0), vec3f(1.0)) * f32(n - 1);
  let i = min(vec3i(floor(p)), vec3i(n - 2));
  let f = p - vec3f(i);
  let a = i.x + n * (i.y + n * i.z);
  let x0 = mix(mix(lut[a], lut[a + 1], f.x), mix(lut[a + n], lut[a + n + 1], f.x), f.y);
  let b = a + n * n;
  let x1 = mix(mix(lut[b], lut[b + 1], f.x), mix(lut[b + n], lut[b + n + 1], f.x), f.y);
  return mix(c, mix(x0, x1, f.z).rgb, U.lutMax.w);
}

// ---------- film grain ----------
fn pcg(v: u32) -> u32 {
  let s = v * 747796405u + 2891336453u;
  let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
  return (w >> 22u) ^ w;
}
// A number for a point of a lattice, the same every time: spread like a bell curve, about -2 to 2.
fn speck(p: vec2i, layer: u32) -> f32 {
  let h = pcg(bitcast<u32>(p.x) + pcg(bitcast<u32>(p.y) + pcg(U.seed.x + layer * 0x9E3779B9u)));
  let g = pcg(h);
  return (f32(h & 0xFFFFu) + f32(h >> 16u) + f32(g & 0xFFFFu) + f32(g >> 16u)) / 65535.0 * 1.7320508 - 3.4641016;
}
// Noise with specks `size` pixels big, as strong everywhere.
fn specks(at: vec2f, size: f32, layer: u32) -> f32 {
  let p = at / size - vec2f(0.5);
  let i = vec2i(floor(p));
  let f = smoothstep(vec2f(0.0), vec2f(1.0), p - floor(p));
  let w = vec4f((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
  let v = vec4f(speck(i, layer), speck(i + vec2i(1, 0), layer), speck(i + vec2i(0, 1), layer), speck(i + vec2i(1, 1), layer));
  return dot(v, w) / length(w);
}
// Film's grain is silver clumps of many sizes: fine specks and softer ones twice as big, the same in
// every colour, most in the mid-tones and none in black and white.
fn grainy(c: vec3f, at: vec2f) -> vec3f {
  let l = clamp(luma(c), 0.0, 1.0);
  let n = 0.75 * specks(at, U.grain.y, 0u) + 0.66 * specks(at, U.grain.y * 2.2, 1u);
  return c + vec3f(n * U.grain.x * 0.065 * pow(4.0 * l * (1.0 - l), 0.8));
}

// ---------- what is drawn ----------
fn shown(c: vec4f, at: vec2f) -> vec4f {
  if (U.checker <= 0.0) { return c; }
  let s = vec2u(at / U.checker);
  return vec4f(mix(vec3f(select(0.27, 0.36, ((s.x + s.y) & 1u) == 0u)), c.rgb, c.a), 1.0);
}

@fragment
fn develop(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  var c: vec4f;
  if (any(U.warp != vec4f(0.0, 1.0, 1.0, 1.0))) {
    c = between(bent(pos.xy, 1.0));
    if (U.warp.z != U.warp.w) {
      let r = between(bent(pos.xy, U.warp.z)); let b = between(bent(pos.xy, U.warp.w));
      c = vec4f(r.r, c.g, b.b, max(c.a, max(r.a, b.a)));
    }
  } else { c = texel(vec2i(pos.xy)); }
  c = vec4f(clamp(c.rgb / max(c.a, 1e-6), vec3f(0.0), vec3f(1.0)), c.a);
  if (U.lutMax.w > 0.0) { c = vec4f(grade(c.rgb), c.a); }
  if (U.seed.y == 1u) { return c; }
  if (U.grain.x > 0.0) { c = vec4f(grainy(c.rgb, pos.xy), c.a); }
  return shown(c, pos.xy);
}

// ---------- pixel art ----------
fn oklab(c: vec3f) -> vec3f {
  let l = select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
  let m = pow(max(vec3f(
    dot(l, vec3f(0.4122214708, 0.5363325363, 0.0514459929)),
    dot(l, vec3f(0.2119034982, 0.6806995451, 0.1073969566)),
    dot(l, vec3f(0.0883024619, 0.2817188376, 0.6299787005))), vec3f(0.0)), vec3f(1.0 / 3.0));
  return vec3f(
    dot(m, vec3f(0.2104542553, 0.7936177850, -0.0040720468)),
    dot(m, vec3f(1.9779984951, -2.4285922050, 0.4505937099)),
    dot(m, vec3f(0.0259040371, 0.7827717662, -0.8086757660)));
}
// The 8x8 Bayer pattern: 0 to 1, evenly.
fn bayer(p: vec2u) -> f32 {
  let x = p.x ^ p.y; let y = p.y;
  let v = ((x & 1u) << 5u) | ((y & 1u) << 4u) | ((x & 2u) << 2u) | ((y & 2u) << 1u) | ((x & 4u) >> 1u) | ((y & 4u) >> 2u);
  return (f32(v) + 0.5) / 64.0;
}
fn snapped(c: vec3f, block: vec2u) -> vec3f {
  let n = u32(U.pixel.z);
  if (n == 0u) { return c; }
  let want = oklab(c);
  var a = 0u; var least = 1e9;
  for (var i = 0u; i < n; i++) {
    let d = want - palette[2u * i + 1u].xyz;
    if (dot(d, d) < least) { least = dot(d, d); a = i; }
  }
  if (U.pixel.y > 0.0) {
    // The colour to mix in: of the ones near, the one that together with the nearest comes closest
    // to the wanted colour. Two colours far apart make a coarse pattern, so they count for less.
    let pa = palette[2u * a + 1u].xyz;
    var b = a; var share = 0.0;
    for (var i = 0u; i < n; i++) {
      let d = palette[2u * i + 1u].xyz - pa;
      let size = dot(d, d);
      if (size < 1e-9) { continue; }
      let t = clamp(dot(want - pa, d) / size, 0.0, 1.0);
      let miss = want - pa - d * t;
      let e = dot(miss, miss) + 0.55 * t * (1.0 - t) * size;
      if (e < least) { least = e; b = i; share = t; }
    }
    if (share > 0.5 + (bayer(block) - 0.5) * U.pixel.y) { a = b; }
  }
  return palette[2u * a].rgb;
}

@fragment
fn blocks(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let b = floor(pos.xy);
  let lo = vec2i(ceil(b * U.pixel.x - vec2f(0.5)));
  let hi = min(vec2i(ceil((b + vec2f(1.0)) * U.pixel.x - vec2f(0.5))), vec2i(U.size));
  var sum = vec4f(0.0);
  for (var y = lo.y; y < hi.y; y++) {
    for (var x = lo.x; x < hi.x; x++) {
      let t = textureLoad(picture, vec2i(x, y), 0);
      sum += vec4f(t.rgb * t.a, t.a);
    }
  }
  let size = max(hi - lo, vec2i(1));
  if (U.alpha == 1u && sum.w / f32(size.x * size.y) < 0.5) { return vec4f(0.0); }
  return vec4f(snapped(sum.rgb / max(sum.w, 1e-6), vec2u(b)), 1.0);
}

@fragment
fn spread(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  var c = textureLoad(cells, vec2i(floor(pos.xy / U.pixel.x)), 0);
  if (U.grain.x > 0.0 && c.a > 0.0) { c = vec4f(grainy(c.rgb, pos.xy), c.a); }
  return shown(c, pos.xy);
}
