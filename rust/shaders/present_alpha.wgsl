
// The present pass with a transparent background (out.alpha): present.wgsl's exposure, bloom,
// vignette, tone curve and gamma, with straight (not premultiplied) alpha out.
//
// The picture is put together as three layers, from the bottom up:
// - the shadow catcher's shadow: black, as opaque as the share of light the ground is missing;
// - what the camera sees, as opaque as the share of samples that hit something;
// - bloom: on the object it is added to the light, as in present.wgsl. Past its edge the glow is
//   a layer of its own, as opaque as it is bright, so over black it looks as it always did.
struct Post {
  size: vec2u,
  samples: f32,
  exposure: f32,   // linear multiplier
  tonemap: u32,    // 0 none, 1 ACES, 2 Reinhard
  gamma: f32,
  vignette: f32,
  bloomMix: f32,
  checker: f32,    // on screen: draw it over a checkerboard of squares this big (0: leave it transparent)
  shadow: u32,     // 1: the shadow catcher is on
  pad0: u32, pad1: u32,
};
@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var<storage, read> accum: array<vec4f>; // light of the samples that hit something; how many
@group(0) @binding(2) var bloomTex: texture_2d<f32>;
@group(0) @binding(3) var bloomSampler: sampler;
@group(0) @binding(4) var<storage, read> shadow: array<vec4f>; // x: the shadow's alpha

// (As in present.wgsl.)
fn finite4(c: vec4f) -> vec4f {
  let e = bitcast<vec4u>(c) & vec4u(0x7f800000u);
  return select(c, vec4f(0.0), e == vec4u(0x7f800000u));
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}

fn aces(x: vec3f) -> vec3f {
  return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
}
fn shown(light: vec3f) -> vec3f {
  var c = light;
  if (post.tonemap == 1u) { c = aces(c); }
  else if (post.tonemap == 2u) { c = c / (1.0 + c); }
  return pow(clamp(c, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / post.gamma));
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
  let px = vec2u(pos.xy);
  let i = min(px.y, post.size.y - 1u) * post.size.x + min(px.x, post.size.x - 1u);
  let sum = finite4(accum[i]);
  let a = clamp(sum.w / max(post.samples, 1.0), 0.0, 1.0);
  let uv = pos.xy / vec2f(post.size);
  var light = sum.rgb / max(sum.w, 1e-6) * post.exposure;
  var glow = vec3f(0.0);
  if (post.bloomMix > 0.0) { glow = textureSampleLevel(bloomTex, bloomSampler, uv, 0.0).rgb * post.bloomMix; }
  light += glow;
  if (post.vignette > 0.0) {
    let v = mix(1.0, smoothstep(0.85, 0.2, length(uv - 0.5)), post.vignette);
    light *= v; glow *= v;
  }
  // Bottom to top, premultiplied.
  var out = vec4f(0.0);
  if (post.shadow == 1u) { out.w = clamp(finite4(shadow[i]).x, 0.0, 1.0); }
  if (post.bloomMix > 0.0) {
    let g = shown(glow);
    out = vec4f(g, max(g.r, max(g.g, g.b))) + out * (1.0 - max(g.r, max(g.g, g.b)));
  }
  out = vec4f(shown(light), 1.0) * a + out * (1.0 - a);
  if (post.checker > 0.0) {
    let c = vec2u(pos.xy / post.checker);
    let back = select(0.27, 0.36, ((c.x + c.y) & 1u) == 0u);
    return vec4f(out.rgb + vec3f(back) * (1.0 - out.w), 1.0);
  }
  return vec4f(out.rgb / max(out.w, 1e-6), out.w);
}
