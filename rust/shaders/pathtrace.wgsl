
struct Params {
  camPos: vec4f,      // w: aperture radius (0 = pinhole)
  camFwd: vec4f,      // w: focus distance
  camRight: vec4f,    // w: tan(fov/2) for perspective, half-height for orthographic
  camUp: vec4f,       // w: 0 perspective, 1 orthographic
  sunDir: vec4f,      // direction towards the sun; w: cos(angular radius)
  sunColor: vec4f,    // rgb irradiance; w: 1 enabled
  skyColor: vec4f,    // rgb radiance of the uniform sky; with the atmosphere, the sun as its scattering sees it
  bgColor: vec4f,     // rgb; w: 1 = camera rays that miss show this instead of the sky
  ground: vec4f,      // rgb albedo; w: 1 enabled
  gridOrigin: vec4f,  // world position of voxel (0,0,0); w: ground height (world z)
  dims: vec4u,        // grid size; w: sample index
  misc: vec4u,        // x width, y height, z max bounces, w seed
  rayleigh: vec4f,    // atmosphere: rgb Rayleigh colour × density; w Mie density
  mie: vec4f,         // rgb Mie colour; w Mie anisotropy g
  env: vec4f,         // x sky mode (0 uniform, 1 atmosphere, 2 HDR), y HDR intensity, z HDR rotation (rad), w atmosphere: haze extinction / scattering
  extra: vec4f,       // x scene radius, y horizon fade, z show sun disk, w fog anisotropy g
  envSample: vec4u,   // x,y size of the sky sampling table; z 1 = importance sampling on
  fog: vec4f,         // rgb fog colour (scattering albedo); w extinction per voxel (0 = off)
  samp: vec4f,        // MagicaVoxel's Bounce settings: x diffuse, y specular, z scatter, w energy (0 = no limit)
  flags: vec4u,       // x: MagicaVoxel's Sample switches (FLAG_* below); y: groundCut(); z: where the objects' flags start in pool (seenVoxel)
  display: vec4f,     // how the present pass shows radiance: x exposure, y tone curve (0 none, 1 ACES, 2 Reinhard)
  shape: vec4f,       // the voxels' shape (shapes.wgsl): x which (as SHAPE there), y radius of Round's edges; z width of the grid lines (voxels)
  lens: vec4f,        // x the aperture's sides (0 round), y its rotation (rad), z 1 = panorama; w most luminance of a sample's indirect light (0 = no limit)
  // Motion blur: camPos to camUp again, at the end of the time the samples are spread over.
  endPos: vec4f,
  endFwd: vec4f,
  endRight: vec4f,
  endUp: vec4f,       // w: 1 = the camera moves (0: these four are unused)
  grid: vec4f,        // grid lines (GRID): rgb their colour, w voxels from one to the next
};

struct Material {
  color: vec4f,  // linear rgb, a = alpha
  a: vec4f,      // x type (0 diffuse, 1 metal, 2 glass, 3 emit, 4 blend, 5 media), y rough, z metal, w emit
  b: vec4f,      // x ior, y flux, z spec, w transparency (0-1)
  c: vec4f,      // x density, y medium (0 absorb, 1 scatter, 2 emissive, 3 subsurface), z phase g, w _ldr
};

@group(0) @binding(0) var<uniform> P: Params;
// The scene is a sparse grid (src/vox/grid.ts): bricks holds one u32 per 8×8×8 brick (0 = empty,
// else 1 + its slot); pool holds 512 palette indices per slot, four per u32, x fastest.
@group(0) @binding(1) var<storage, read> pool: array<u32>;
@group(0) @binding(2) var bricks: texture_3d<u32>;
@group(0) @binding(3) var<storage, read> mats: array<Material, 256>;
@group(0) @binding(4) var<storage, read_write> accum: array<vec4f>;
@group(0) @binding(5) var envTex: texture_2d<f32>;
@group(0) @binding(6) var<storage, read> envTable: array<f32>;
// Denoiser guides, summed like accum: per pixel [albedo, depth] and [normal, Σ illumination luminance²]
// of what the camera ray first hits (see denoise.wgsl.ts).
@group(0) @binding(7) var<storage, read_write> feat: array<vec4f>;
// Lamps: the glowing voxels with an open face. [0] = (count, total power, 0, 0), then one entry
// per lamp: (grid cell xyz, cumulative power fraction). Power = luminance × _emit × 2^_flux, so a
// voxel's chance of being picked can also be worked out from its material (lampPower).
@group(0) @binding(9) var<storage, read> lamps: array<vec4f>;

const PI = 3.14159265359;
// MagicaVoxel's Sample switches (Render tab, sampling settings).
const FLAG_STOCHASTIC = 1u;   // random samples (off: an even sequence for each sample's first 32 numbers)
const FLAG_MIS_REFLECT = 2u;  // glossy reflections also aim at the sun, weighed against the lobe (less highlight noise)
const FLAG_MIS_SCATTER = 4u;  // fog and media also find the sun by scattering, weighed against sun sampling
const FLAG_PIXELATED = 8u;    // lighting is worked out once per voxel face, for a pixel-art look
const FLAG_AA = 16u;          // anti-aliasing: jitter inside the pixel
const FLAG_SHADOW = 32u;      // the sun casts shadows
const FLAG_TR_SHADOW = 64u;   // see-through shadows: sunlight passes through glass, tinted
fn flag(f: u32) -> bool { return (P.flags.x & f) != 0u; }
// With the ground on, the ground's height in the grid (renderer.rs ground_cut): voxels below it
// aren't there for the tracer (not seen, no shadows, no light, no media). 0 with the ground off
// or at the scene's lowest voxel, and always in the Model view, which draws everything.
fn groundCut() -> i32 { return i32(P.flags.y); }
// Energy: indirect light (after the first bounce) is capped per sample, which keeps rare bright
// paths from speckling the image.
fn limitEnergy(v: vec3f, bounce: u32, energy: f32) -> vec3f {
  if (energy <= 0.0 || bounce <= 1u) { return v; }
  return min(v, vec3f(energy));
}
// Clamp (P.lens.w): the light a sample brings after the first bounce is added up apart, and its
// luminance limited at the end (limitIndirect). What the camera sees directly (through glass
// too), and the light falling straight on the first thing it meets, is never in it.
var<private> indirect: vec3f;
fn addLight(sum: vec3f, v: vec3f, isIndirect: bool) -> vec3f {
  if (P.lens.w > 0.0 && isIndirect) { indirect += v; return sum; }
  return sum + v;
}
fn limitIndirect() -> vec3f {
  let lum = dot(indirect, vec3f(0.2126, 0.7152, 0.0722));
  return indirect * select(1.0, P.lens.w / lum, lum > P.lens.w);
}
const BRICK = 8;
const GROUND_ID = 256u;
const BIG = 1e30;
const EPS = 1e-3;
// Media inside voxels, in MagicaVoxel's units (fitted against its renders of 14-voxel blocks at
// _d 0.01, 0.05 and 0.25: test-scenes/reference/match/media-*). The same for Glass, Blend and Cloud.
// Absorb: the colour is what gets through 1 / (ABSORB_SCALE x _d) voxels (transmittance = colour ^ (scale x _d x voxels)).
const ABSORB_SCALE = 1.0;
// Scatter: collisions per voxel of travel, per unit of _d.
const SCATTER_SCALE = 1.0;
// Subsurface: the block's faces are a matt skin that light also passes through (see sssSkin);
// inside is a scattering medium of this many collisions per voxel, per unit of _d.
const SSS_SCALE = 1.0;
// Of the light that meets the skin, the share sent back on the same side and the share sent on
// through it (both spread evenly like a matt surface, both tinted by the colour).
const SSS_REFLECT = 0.3;
const SSS_TRANSMIT = 0.7;
// Emissive: light given off per voxel of travel, per unit of _d (x the colour).
const MEDIA_EMIT_SCALE = 0.8;

// ---------- random numbers ----------
var<private> rngState: u32;
fn pcg(v: u32) -> u32 {
  let s = v * 747796405u + 2891336453u;
  let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
  return (w >> 22u) ^ w;
}
// Without Stochastic, the first 32 numbers each sample draws come from an even sequence over the
// pixel's samples instead (an additive recurrence per dimension, stepping by √prime, shifted by a
// random amount per pixel so neighbouring pixels don't share a pattern): less noise for the same
// number of samples, most of all in soft shadows and the first bounce.
const STEPS = array<u32, 32>(1779033703u, 3144134277u, 1013904242u, 2773480762u, 1359893119u, 2600822924u, 528734635u, 1541459225u, 3418070365u, 1654270250u, 2438529370u, 355462360u, 1731405415u, 2394180231u, 3675008525u, 1203062813u, 2925498710u, 3479995859u, 796084093u, 1830299338u, 2336478295u, 3814765974u, 474308610u, 1863934769u, 3645816497u, 214214161u, 639484402u, 1477814206u, 1891102055u, 2706455657u, 1157183029u, 1913507325u);
var<private> evenDim: u32;      // next dimension of the even sequence (32 = use random numbers)
var<private> pixelSeed: u32;
fn rand() -> f32 {
  if (evenDim < 32u) {
    let shift = pcg(pixelSeed ^ (evenDim * 0x9E3779B9u));
    let v = shift + P.dims.w * STEPS[evenDim];
    evenDim++;
    return f32(v >> 8u) * (1.0 / 16777216.0);
  }
  rngState = pcg(rngState);
  return f32(rngState >> 8u) * (1.0 / 16777216.0);
}

// ---------- sampling ----------
fn basis(n: vec3f) -> mat3x3f {
  let s = select(-1.0, 1.0, n.z >= 0.0);
  let a = -1.0 / (s + n.z);
  let b = n.x * n.y * a;
  let t = vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
  let bt = vec3f(b, s + n.y * n.y * a, -n.y);
  return mat3x3f(t, bt, n);
}
fn cosineHemisphere(n: vec3f) -> vec3f {
  let u = rand(); let v = rand();
  let r = sqrt(u); let phi = 2.0 * PI * v;
  return normalize(basis(n) * vec3f(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - u))));
}
fn sampleCone(dir: vec3f, cosMax: f32) -> vec3f {
  let u = rand(); let v = rand();
  let c = 1.0 - u * (1.0 - cosMax);
  let s = sqrt(max(0.0, 1.0 - c * c));
  let phi = 2.0 * PI * v;
  return normalize(basis(dir) * vec3f(s * cos(phi), s * sin(phi), c));
}
fn randomInDisk() -> vec2f {
  let r = sqrt(rand()); let phi = 2.0 * PI * rand();
  return vec2f(cos(phi), sin(phi)) * r;
}
// A point in the aperture: the disc, or the regular polygon in it (cam.blades), evenly by area.
// The polygon has a corner at the top (up is +y) before it is turned.
fn randomInAperture() -> vec2f {
  if (P.lens.x < 2.5) { return randomInDisk(); }
  // One of the triangles from the centre to a side, and a point in it.
  let u = rand() * P.lens.x; let r = sqrt(rand());
  let k = min(floor(u), P.lens.x - 1.0);
  let a = P.lens.y + PI * 0.5 + 2.0 * PI * k / P.lens.x;
  let b = a + 2.0 * PI / P.lens.x;
  return mix(vec2f(cos(a), sin(a)), vec2f(cos(b), sin(b)), u - k) * r;
}
fn randomUnit() -> vec3f {
  let z = rand() * 2.0 - 1.0; let phi = 2.0 * PI * rand();
  let r = sqrt(max(0.0, 1.0 - z * z));
  return vec3f(r * cos(phi), r * sin(phi), z);
}

// ---------- voxel traversal ----------
// A hit is the first cell whose id differs from `inside` (0 = travelling through air).
// n points back towards the ray's origin, across the face that was crossed.
struct Hit { t: f32, n: vec3f, id: u32, hit: bool };

// 1/d with tiny components clamped to 1e-9 *keeping their sign*: the march steps by sign(d), so a
// tiny negative component turned positive here (a camera ray almost exactly level, or straight
// down at yaw -90) walked bricks behind the ray's origin, smeared voxels into stripes, and a hit
// behind the camera could turn the pixel to NaN and, through bloom and the denoiser, black out the
// whole frame. -0 stays +: sign(-0) is 0, so that axis isn't stepped at all.
fn safeInv(d: vec3f) -> vec3f {
  let s = select(vec3f(1.0), vec3f(-1.0), d < vec3f(0.0));
  return 1.0 / select(d, s * 1e-9, abs(d) < vec3f(1e-9));
}

// Palette index of a voxel in a brick slot (slot 0 = empty brick); l is the voxel within the brick.
// (seenVoxel: in shapes.wgsl for the path tracer, and in preview.wgsl.)
fn brickVoxel(slot: u32, l: vec3i) -> u32 {
  if (slot == 0u) { return 0u; }
  let i = (slot - 1u) * 512u + u32(l.x | (l.y << 3u) | (l.z << 6u));
  return seenVoxel((pool[i >> 2u] >> ((i & 3u) * 8u)) & 0xFFu, i);
}

// Palette index of the voxel at a grid cell.
fn brickVoxelAt(cell: vec3i) -> u32 {
  if (any(cell < vec3i(0)) || any(cell >= vec3i(P.dims.xyz))) { return 0u; }
  let slot = textureLoad(bricks, cell >> vec3u(3u), 0).r;
  return brickVoxel(slot, cell & vec3i(7));
}
fn traceBrick(ro: vec3f, rd: vec3f, inv: vec3f, bcell: vec3i, slot: u32, tStart: f32, tEnd: f32, n0: vec3f, inside: u32) -> Hit {
  var h: Hit; h.hit = false;
  let base = bcell * BRICK;
  // Not below the ground cut (see groundCut).
  let lo = max(base, vec3i(0, 0, groundCut()));
  let hi = min(base + vec3i(BRICK), vec3i(P.dims.xyz)) - vec3i(1);
  let stepf = sign(rd);
  let st = vec3i(stepf);
  var v = clamp(vec3i(floor(ro + rd * tStart)), lo, hi);
  let tDelta = abs(inv);
  var tNext = select(vec3f(BIG), (vec3f(v) + max(stepf, vec3f(0.0)) - ro) * inv, st != vec3i(0));
  var t = tStart;
  var n = n0;
  for (var i = 0; i < 32; i++) {
    if (any(v < lo) || any(v > hi) || t > tEnd) { break; }
    let id = brickVoxel(slot, v - base);
    if (id != inside) { h.hit = true; h.t = t; h.n = n; h.id = id; return h; }
    if (tNext.x < tNext.y && tNext.x < tNext.z) { v.x += st.x; t = tNext.x; tNext.x += tDelta.x; n = vec3f(-stepf.x, 0.0, 0.0); }
    else if (tNext.y < tNext.z) { v.y += st.y; t = tNext.y; tNext.y += tDelta.y; n = vec3f(0.0, -stepf.y, 0.0); }
    else { v.z += st.z; t = tNext.z; tNext.z += tDelta.z; n = vec3f(0.0, 0.0, -stepf.z); }
  }
  return h;
}

// ro is in grid space (world minus gridOrigin).
fn traceGrid(ro: vec3f, rd: vec3f, tLimit: f32, inside: u32) -> Hit {
  let dims = vec3f(P.dims.xyz);
  let inv = safeInv(rd);
  // The grid's box, from the ground cut up (see groundCut).
  let ta = (vec3f(0.0, 0.0, f32(groundCut())) - ro) * inv;
  let tb = (dims - ro) * inv;
  let tmin3 = min(ta, tb);
  let tmax3 = max(ta, tb);
  let tEnter = max(max(tmin3.x, tmin3.y), max(tmin3.z, 0.0));
  let tExit = min(min(tmax3.x, tmax3.y), tmax3.z);
  let stepf = sign(rd);
  // A ray inside glass or a cloud that reaches the edge of the grid has reached air: the material
  // ends there like anywhere else (without this, voxels on the grid's outer faces never let the
  // ray out, and showed as solid blocks in a thin cloud).
  var edge: Hit; edge.hit = false; edge.t = tLimit;
  if (inside != 0u) {
    edge.id = 0u;
    edge.t = max(tExit, 0.0);
    if (tmax3.x <= tmax3.y && tmax3.x <= tmax3.z) { edge.n = vec3f(-stepf.x, 0.0, 0.0); }
    else if (tmax3.y <= tmax3.z) { edge.n = vec3f(0.0, -stepf.y, 0.0); }
    else { edge.n = vec3f(0.0, 0.0, -stepf.z); }
    edge.hit = edge.t < tLimit;
    if (!edge.hit) { edge.t = tLimit; }
  }
  if (tEnter >= tExit || tEnter > tLimit) { return edge; }

  let st = vec3i(stepf);
  var n = vec3f(0.0);
  if (tmin3.x >= tmin3.y && tmin3.x >= tmin3.z) { n = vec3f(-stepf.x, 0.0, 0.0); }
  else if (tmin3.y >= tmin3.z) { n = vec3f(0.0, -stepf.y, 0.0); }
  else { n = vec3f(0.0, 0.0, -stepf.z); }

  let bdims = (vec3i(P.dims.xyz) + vec3i(BRICK - 1)) / BRICK;
  let B = f32(BRICK);
  var cell = clamp(vec3i(floor((ro + rd * tEnter) / B)), vec3i(0), bdims - vec3i(1));
  let tDelta = abs(inv) * B;
  var tNext = select(vec3f(BIG), (vec3f(cell) * B + max(stepf, vec3f(0.0)) * B - ro) * inv, st != vec3i(0));
  var t = tEnter;
  for (var i = 0; i < 1024; i++) {
    if (any(cell < vec3i(0)) || any(cell >= bdims) || t > tExit || t > tLimit) { break; }
    let tCellExit = min(min(tNext.x, tNext.y), tNext.z);
    // Inside glass every brick must be walked: an empty brick is where the glass ends.
    let slot = textureLoad(bricks, cell, 0).r;
    if (inside != 0u || slot != 0u) {
      let r = traceBrick(ro, rd, inv, cell, slot, t, min(tCellExit, tExit), n, inside);
      if (r.hit && r.t < tLimit) { return r; }
    }
    if (tNext.x < tNext.y && tNext.x < tNext.z) { cell.x += st.x; t = tNext.x; tNext.x += tDelta.x; n = vec3f(-stepf.x, 0.0, 0.0); }
    else if (tNext.y < tNext.z) { cell.y += st.y; t = tNext.y; tNext.y += tDelta.y; n = vec3f(0.0, -stepf.y, 0.0); }
    else { cell.z += st.z; t = tNext.z; tNext.z += tDelta.z; n = vec3f(0.0, 0.0, -stepf.z); }
  }
  return edge;
}

// World-space scene query: voxels plus the optional ground plane.
fn traceScene(ro: vec3f, rd: vec3f, inside: u32) -> Hit {
  var h = traceGrid(ro - P.gridOrigin.xyz, rd, BIG, inside);
  // The ground stops rays inside glass or a cloud too: a cloud sitting on the ground ends there
  // (the bounce off it stays inside the cloud) instead of letting rays through to the sky.
  if (P.ground.w > 0.5 && rd.z < 0.0) {
    let tg = (P.gridOrigin.w - ro.z) / rd.z;
    // The ground wins a tie with the grid's bottom edge (a cloud or glass resting on it).
    if (tg > 0.0 && (!h.hit || tg < h.t + EPS)) {
      h.hit = true; h.t = tg; h.n = vec3f(0.0, 0.0, 1.0); h.id = GROUND_ID;
    }
  }
  return h;
}

// ---------- materials ----------
// Transparent background (out.alpha), fixed per pipeline: 0 off, 1 on, 2 with the shadow catcher.
// accum then holds the light of the samples whose camera ray hit something, and in w how many
// those are; the guides likewise. With the shadow catcher the ground doesn't count as hit: what
// its samples received is summed after the guides (addMatte).
override MATTE: u32 = 0u;
fn luminance(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

// Grid lines painted on cubes (grid.enabled), fixed per pipeline.
override GRID: bool = false;
// What one pixel spans at distance 1 (everywhere, orthographic: at any distance), in voxels.
fn pixelSpan() -> f32 {
  if (P.lens.z > 0.5) { return PI / f32(P.misc.y); }
  return 2.0 * P.camRight.w / f32(P.misc.y);
}
// How much paint there is at a point of a cube's face: 1 on a line, 0 off it. Lines run where the
// world's voxel boundaries (every P.grid.w of them) cross the face, half their width on each side.
// The samples of a pixel average a line narrower than it into a tint. Far away, where a line is a
// small part of a pixel or the lines are only a few pixels apart, that tint would turn to moiré:
// they fade out before.
fn gridPaint(hp: vec3f, n: vec3f, rd: vec3f) -> f32 {
  let span = pixelSpan() * select(distance(hp, eye), 1.0, P.camUp.w > 0.5);
  let across = min(abs(rd / max(abs(dot(rd, n)), 1e-3)), vec3f(1e3));
  // How far apart two neighbouring pixels can be along each axis of the face.
  let foot = span * sqrt(vec3f(1.0) + across * across);
  let d = abs(hp - round(hp / P.grid.w) * P.grid.w);
  let on = select(vec3f(0.0), vec3f(1.0), d < vec3f(P.shape.z * 0.5)) * select(vec3f(0.0), vec3f(1.0), abs(n) < vec3f(0.5));
  let fade = smoothstep(vec3f(0.12), vec3f(0.4), P.shape.z / foot) * smoothstep(vec3f(2.0), vec3f(5.0), P.grid.w / foot);
  let v = on * fade;
  return max(v.x, max(v.y, v.z));
}
fn isClear(m: Material) -> bool {
  return m.b.w > 0.0 && (m.a.x == 2.0 || m.a.x == 4.0 || m.a.x == 5.0);
}

// Light absorbed per voxel of travel inside an absorbing medium (Beer's law). The colour is the
// transmittance itself, so a channel at full strength is never absorbed, whatever the density.
fn mediaKind(m: Material) -> u32 { return u32(m.c.y + 0.5); }
fn isCloud(m: Material) -> bool { return m.a.x > 4.5; }
fn absorption(m: Material) -> vec3f {
  if (mediaKind(m) != 0u) { return vec3f(0.0); } // scatter, glow or subsurface instead (main loop)
  return -log(clamp(m.color.rgb, vec3f(1e-4), vec3f(1.0))) * (m.c.x * ABSORB_SCALE);
}

// A medium that scatters light inside (scatter or subsurface).
fn isMedium(m: Material) -> bool { let k = mediaKind(m); return k == 1u || k == 3u; }
// Light an emissive medium gives off per voxel of travel.
fn mediaGlow(m: Material) -> vec3f {
  if (mediaKind(m) != 2u) { return vec3f(0.0); }
  return m.color.rgb * m.c.x * MEDIA_EMIT_SCALE;
}
// Collisions per voxel of travel in a scattering medium.
// A subsurface block (Cloud with the SSS medium): its faces are a skin, not an open boundary.
fn isSss(m: Material) -> bool { return mediaKind(m) == 3u && m.b.w > 0.0; }
fn mediumSigma(m: Material) -> f32 { return max(m.c.x, 1e-5) * select(SCATTER_SCALE, SSS_SCALE, mediaKind(m) == 3u); }

// Light lost per voxel along a shadow ray inside a material (absorption or scattering out).
fn shadowExtinction(m: Material) -> vec3f {
  if (isMedium(m)) { return vec3f(mediumSigma(m)); }
  return absorption(m);
}

// ---------- fog and media ----------
fn phaseHG(cosT: f32, g: f32) -> f32 {
  let d = 1.0 + g * g - 2.0 * g * cosT;
  return (1.0 - g * g) / (4.0 * PI * pow(max(d, 1e-4), 1.5));
}

// New travel direction after scattering, around the current travel direction.
fn sampleHG(dir: vec3f, g: f32) -> vec3f {
  if (abs(g) < 1e-3) { return randomUnit(); }
  let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * rand());
  let cosT = clamp((1.0 + g * g - s * s) / (2.0 * g), -1.0, 1.0);
  let sinT = sqrt(max(0.0, 1.0 - cosT * cosT));
  let phi = 2.0 * PI * rand();
  return normalize(basis(dir) * vec3f(sinT * cos(phi), sinT * sin(phi), cosT));
}

// Fog, as MagicaVoxel renders it (fitted on its fog-d005 / fog-d030 references):
// - It is uniform and has no end: extinction per voxel is 0.001 x its density (P.fog.w), and
//   the far ground fades into it as 1 - e^(-extinction x distance).
// - A ray scatters in it once. Where it does, the sun arrives at full strength (the fog casts
//   no shadow on its own glow), so an open view shows sun x phase(angle to the sun) whatever the
//   density. After that the ray flies on through clear air to whatever it meets.
// - Nothing else gets the sun straight: its light can't cross endless fog, so surfaces are lit
//   by the glow alone (soft shadows away from the sun) and sun shadows vanish.
// Set while the shadow ray of the fog's own glow is traced.
var<private> fogGlowRay: bool;

fn fogTransmittance(ro: vec3f, rd: vec3f, tMax: f32) -> f32 {
  if (P.fog.w <= 0.0 || fogGlowRay) { return 1.0; }
  return exp(-P.fog.w * max(tMax, 0.0));
}

fn fresnel(cosi: f32, eta: f32) -> f32 {
  let r0 = (1.0 - eta) / (1.0 + eta);
  let f0 = r0 * r0;
  return f0 + (1.0 - f0) * pow(1.0 - clamp(cosi, 0.0, 1.0), 5.0);
}

// A rough glass face: the ray meets a facet tilted off the face at random, more with roughness,
// and reflects or refracts there. So the view through blurs with (index - 1) x roughness and
// reflections blur about twice as much as that, as on real frosted glass. The spread is fitted to
// MagicaVoxel's renders at _rough 0.1, 0.3 and 0.6 (glass-rough) and Blend at 0.2 (blend-trans).
const GLASS_ROUGH = 0.3;
fn roughNormal(rd: vec3f, nf: vec3f, rough: f32) -> vec3f {
  if (rough <= 0.0) { return nf; }
  let mn = normalize(nf + randomUnit() * (GLASS_ROUGH * rough));
  return select(nf, mn, dot(rd, mn) < -1e-3);
}
// Reflect or refract at an interface. nf faces the incoming ray; eta = n_from / n_to.
// Returns the new direction in xyz and w = 1 when it went through.
fn dielectric(rd: vec3f, nf: vec3f, eta: f32, rough: f32) -> vec4f {
  let mn = roughNormal(rd, nf, rough);
  let cosi = -dot(rd, mn);
  let refr = refract(rd, mn, eta);
  let tir = dot(refr, refr) < 1e-8;
  if (tir || rand() < fresnel(cosi, eta)) {
    var d = reflect(rd, mn);
    if (dot(d, nf) <= 0.0) { d = reflect(rd, nf); }
    return vec4f(d, 0.0);
  }
  var d = normalize(refr);
  if (dot(d, nf) >= 0.0) { d = normalize(refract(rd, nf, eta) - nf * 1e-6); }
  return vec4f(d, 1.0);
}

// Both ways on at an interface, for following each in turn instead of picking one:
// the mirror and refracted directions (roughened like dielectric's) and the share that reflects.
struct BothWays { refl: vec3f, refr: vec3f, f: f32 };
fn dielectricBoth(rd: vec3f, nf: vec3f, eta: f32, rough: f32) -> BothWays {
  var out: BothWays;
  let mn = roughNormal(rd, nf, rough);
  let cosi = -dot(rd, mn);
  let refr = refract(rd, mn, eta);
  out.f = select(fresnel(cosi, eta), 1.0, dot(refr, refr) < 1e-8);
  out.refl = reflect(rd, mn);
  if (dot(out.refl, nf) <= 0.0) { out.refl = reflect(rd, nf); }
  out.refr = normalize(refr + nf * 1e-12);
  if (dot(out.refr, nf) >= 0.0) { out.refr = normalize(refract(rd, nf, eta) - nf * 1e-6); }
  return out;
}

// ---------- sky ----------
// An HDR sky lights the scene, and shows behind it, at its pixel values × intensity: matched
// against MagicaVoxel's render of vhs.vox with PaintedSky_Day.hdr from the same camera.
fn envLookup(rd: vec3f) -> vec3f {
  let size = vec2i(textureDimensions(envTex));
  let u = fract(atan2(-rd.y, rd.x) / (2.0 * PI) + 0.5 + P.env.z / (2.0 * PI));
  let v = acos(clamp(rd.z, -1.0, 1.0)) / PI;
  // Bilinear, wrapping around in u (a nearest lookup showed the pixels as blocks).
  let p = vec2f(u, v) * vec2f(size) - 0.5;
  let i = vec2i(floor(p));
  let f = p - floor(p);
  let x0 = (i.x % size.x + size.x) % size.x;
  let x1 = (x0 + 1) % size.x;
  let y0 = clamp(i.y, 0, size.y - 1);
  let y1 = clamp(i.y + 1, 0, size.y - 1);
  let c = mix(mix(textureLoad(envTex, vec2i(x0, y0), 0).rgb, textureLoad(envTex, vec2i(x1, y0), 0).rgb, f.x),
              mix(textureLoad(envTex, vec2i(x0, y1), 0).rgb, textureLoad(envTex, vec2i(x1, y1), 0).rgb, f.x), f.y);
  return c * P.env.y;
}

// MagicaVoxel's atmosphere, fitted to its renders (params.ts has the constants): sunlight scattered
// once in a flat layer of air of even density. Looking through air mass mv with the sun behind air
// mass ms, a point a fraction x of the way up receives the sun through (1 - x) ms and is seen
// through x mv, which sums to
//   sun × (βR·phaseR + βM·phaseM) × mv × (e^(-β·ms) - e^(-β·mv)) / (β·(mv - ms))
// with β = βR + k·βM what the air removes. Air mass is 1 / (sin(elevation) + ATM_HORIZON). The
// same β and air mass dim the sunlight itself (sunStrength in params.ts), so shadows are filled
// by this sky and nothing else.
// The optical depths grow faster than the density settings (powers 2.5 and 2, params.ts). A sun
// below the horizon gives no light and no sky at all.
const ATM_HORIZON = 0.00086;
fn airMass(z: f32) -> f32 { return 1.0 / (max(z, 0.0) + ATM_HORIZON); }

fn atmosphere(rd: vec3f) -> vec3f {
  let mv = airMass(rd.z);
  let ms = airMass(P.sunDir.z);
  let mu = dot(rd, P.sunDir.xyz);
  let rayPhase = 0.0597 * (1.0 + mu * mu);
  let g = P.mie.w;
  let miePhase = 0.0796 * (1.0 - g * g) / pow(max(1e-4, 1.0 + g * g - 2.0 * g * mu), 1.5);
  let betaR = P.rayleigh.rgb;                 // optical depth straight up
  let betaM = P.mie.rgb * P.rayleigh.w;
  let beta = betaR + betaM * P.env.w;         // env.w: the haze's extinction / scattering
  // (e^(-β·ms) - e^(-β·mv)) / (β·(mv - ms)), written so neither a thin air nor mv = ms divides by 0.
  let x = beta * abs(mv - ms);
  let part = select((vec3f(1.0) - exp(-x)) / max(x, vec3f(1e-6)), vec3f(1.0) - 0.5 * x, x < vec3f(1e-3));
  let scatter = (betaR * rayPhase + betaM * miePhase) * mv * exp(-beta * min(mv, ms)) * part;
  // Below the horizon the horizon's colour darkens (fitted to what MagicaVoxel fades the far
  // ground into, seen from 9° and 25° above it with the sun high, low, behind and ahead; the
  // references ask for rates from 2 to 8, 4 suits them best together).
  let below = exp(4.0 * min(rd.z, 0.0));
  // skyColor holds the sun as the sky sees it in this mode (black sky when the sun is off).
  return scatter * P.skyColor.rgb * below;
}

// ---------- sky importance sampling (HDR mode) ----------
fn envSampling() -> bool { return P.env.x > 1.5 && P.envSample.z == 1u; }

// Index of the first entry in [start, start+count] greater than u, minus one.
fn searchCdf(start: u32, count: u32, u: f32) -> u32 {
  var lo = 0u; var hi = count;
  while (lo < hi) {
    let mid = (lo + hi) / 2u;
    if (envTable[start + mid + 1u] <= u) { lo = mid + 1u; } else { hi = mid; }
  }
  return min(lo, count - 1u);
}

fn envDir(u: f32, v: f32) -> vec3f {
  let phi = (u - 0.5 - P.env.z / (2.0 * PI)) * 2.0 * PI;
  let theta = v * PI;
  // y is negated: MagicaVoxel's HDR skies wrap the other way round (compared with its renders).
  return vec3f(sin(theta) * cos(phi), -sin(theta) * sin(phi), cos(theta));
}

fn envPdf(rd: vec3f) -> f32 {
  let w = P.envSample.x; let h = P.envSample.y;
  let u = fract(atan2(-rd.y, rd.x) / (2.0 * PI) + 0.5 + P.env.z / (2.0 * PI));
  let v = acos(clamp(rd.z, -1.0, 1.0)) / PI;
  let x = min(u32(u * f32(w)), w - 1u);
  let y = min(u32(v * f32(h)), h - 1u);
  let sinT = max(sin(v * PI), 1e-4);
  let p = envTable[(h + 1u) + h * (w + 1u) + y * w + x];
  return p / (2.0 * PI * PI * sinT);
}

// Returns a direction towards the sky in xyz and its probability density in w.
fn sampleEnv() -> vec4f {
  let w = P.envSample.x; let h = P.envSample.y;
  let y = searchCdf(0u, h, rand());
  let x = searchCdf((h + 1u) + y * (w + 1u), w, rand());
  let u = (f32(x) + rand()) / f32(w);
  let v = (f32(y) + rand()) / f32(h);
  let d = envDir(u, v);
  return vec4f(d, envPdf(d));
}

fn skyRadiance(rd: vec3f) -> vec3f {
  let mode = P.env.x;
  if (mode > 1.5) { return envLookup(rd); }
  if (mode > 0.5) { return atmosphere(rd); }
  return P.skyColor.rgb;
}

// What a camera ray sees when it misses everything.
// The radiance the present pass shows as display colour c (linear, 0-1): undoes exposure and
// the tone curve.
fn shownAs(c: vec3f) -> vec3f {
  let y = clamp(c, vec3f(0.0), vec3f(0.999));
  var x = y;
  if (P.display.y > 1.5) { x = y / (1.0 - y); }
  else if (P.display.y > 0.5) {
    // Inverse of aces() in present.wgsl.ts: (2.51 - 2.43y)x² + (0.03 - 0.59y)x - 0.14y = 0.
    let a = 2.51 - 2.43 * y; let b = 0.03 - 0.59 * y;
    x = (-b + sqrt(b * b + 4.0 * a * 0.14 * y)) / (2.0 * a);
  }
  return x / max(P.display.x, 1e-6);
}

fn backgroundRadiance(rd: vec3f) -> vec3f {
  // A background colour is shown as a fixed colour whatever the exposure: through ACES,
  // MagicaVoxel shows it at 0.6 × the colour (fitted against sparks_rocket_sparkles.vox).
  if (P.bgColor.w > 0.5) { return P.bgColor.rgb * select(1.0, 0.6, P.display.y > 0.5 && P.display.y < 1.5) / max(P.display.x, 1e-6); }
  var c = skyRadiance(rd);
  if (P.extra.z > 0.5 && dot(rd, P.sunDir.xyz) > P.sunDir.w) {
    c += P.sunColor.rgb / max(2.0 * PI * (1.0 - P.sunDir.w), 1e-4) * 0.05;
  }
  return c;
}

// The shadow catcher: the material of what stopped the last shadow ray (0: nothing did).
var<private> shadowBlocker: u32;
// Fraction of light reaching p along l from up to tMax away: solid voxels block it, clear ones
// tint it. Light from lamps (opaque = true) is blocked by any voxel; light that reaches a surface
// through glass or clouds is found by the bounce rays instead.
fn shadowTransmittance(p: vec3f, l: vec3f, startInside: u32, tMax: f32, opaque: bool) -> vec3f {
  var T = vec3f(1.0);
  var o = p;
  var inside = startInside;
  var left = tMax;
  // Without TR-Shadow (MagicaVoxel's default) every voxel blocks the light, see-through or not:
  // glass and clouds cast full shadows, and nothing inside them is lit directly (a cloud, or the
  // floor under a glass block, only gets light that bounces or scatters in).
  let through = flag(FLAG_TR_SHADOW) && !opaque;
  if (inside != 0u && !through) { return vec3f(0.0); }
  // Enough steps for a cloud full of pockets (each pocket is two steps).
  let most = select(40, 160, SHAPE != 0u);
  for (var i = 0; i < most; i++) {
    let h = traceWorld(o, l, inside);
    let reach = select(BIG, h.t, h.hit);
    if (reach >= left) {
      if (inside == 0u) { T *= fogTransmittance(o, l, left); }
      else { T *= exp(-shadowExtinction(mats[inside]) * left); }
      return T;
    }
    if (inside == 0u) { T *= fogTransmittance(o, l, reach); }
    if (!h.hit) { return T; }
    if (h.id == GROUND_ID || !through) { if (MATTE == 2u) { shadowBlocker = h.id; } return vec3f(0.0); }
    if (inside != 0u) { T *= exp(-shadowExtinction(mats[inside]) * h.t); }
    if (h.id == 0u) {
      inside = 0u;
    } else {
      let m = mats[h.id];
      if (!isClear(m)) { return vec3f(0.0); }
      // With TR-Shadow the light carries on straight through, tinted and thinned by what it crosses.
      T *= m.b.w;
      inside = h.id;
    }
    if (max(T.r, max(T.g, T.b)) < 0.01) { return vec3f(0.0); }
    if (SHAPE == 0u) { o = o + l * (h.t + EPS); }
    else { o = o + l * h.t - h.n * EPS; } // curved surfaces: straight through, not along them
    left -= h.t + EPS;
  }
  return T;
}

// ---------- lights ----------
// Magic Mirror's bodiless lights (lights::pack in the Rust app), after the lamp list: lamps[0].w
// is where they start (0 = none), then (count, 0, 0, 0) and four vec4s per light:
// [position, kind] [direction, r] [colour x brightness, a] [axis, b]. Kind 0 point or sphere
// (r = radius), 1 spot (a, b = cos of the outer and inner half angles), 2 directional (r = cos
// of the source's angular radius), 3 area (axis = right x half width, a = half height).
fn lightStart() -> u32 { return u32(lamps[0].w); }
fn lightCount() -> u32 {
  let s = lightStart();
  if (s == 0u) { return 0u; }
  return u32(lamps[s].x);
}
// One light picked at random, seen from p: the direction to it, how far, and the light it sends
// (divided by the chance of picking it; the surface's cosine is left to the caller).
struct LightSample { dir: vec3f, dist: f32, value: vec3f };
fn sampleLight(p: vec3f) -> LightSample {
  var out: LightSample;
  out.dir = vec3f(0.0, 0.0, 1.0); out.dist = BIG; out.value = vec3f(0.0);
  let n = lightCount();
  let k = min(u32(rand() * f32(n)), n - 1u);
  let b = lightStart() + 1u + 4u * k;
  let a0 = lamps[b]; let a1 = lamps[b + 1u]; let a2 = lamps[b + 2u]; let a3 = lamps[b + 3u];
  let kind = u32(a0.w + 0.5);
  if (kind == 2u) {
    out.dir = select(sampleCone(-a1.xyz, a1.w), -a1.xyz, a1.w >= 0.999999);
    out.value = a2.rgb * f32(n);
    return out;
  }
  var q = a0.xyz;
  if (kind == 0u && a1.w > 0.0) {
    // A sphere: a point inside the ball (soft shadows).
    let u = rand() * 2.0 - 1.0; let phi = 2.0 * PI * rand();
    let s = sqrt(max(0.0, 1.0 - u * u));
    q += vec3f(s * cos(phi), s * sin(phi), u) * a1.w * pow(rand(), 1.0 / 3.0);
  }
  var area = 1.0;
  if (kind == 3u) {
    let up = normalize(cross(a3.xyz, a1.xyz)) * a2.w;
    q += a3.xyz * (rand() * 2.0 - 1.0) + up * (rand() * 2.0 - 1.0);
    area = 4.0 * length(a3.xyz) * a2.w;
  }
  let d = q - p;
  let dist2 = max(dot(d, d), 1e-4);
  let dist = sqrt(dist2);
  out.dir = d / dist; out.dist = dist;
  var e = a2.rgb / dist2;
  let facing = dot(-out.dir, a1.xyz);
  if (kind == 1u) { e *= smoothstep(a2.w, a3.w, facing); }
  if (kind == 3u) { e *= max(facing, 0.0) * area; }
  out.value = e * f32(n);
  return out;
}

// ---------- lamps ----------
fn lampCount() -> u32 { return u32(lamps[0].x); }
fn lampPower(m: Material) -> f32 { return dot(m.color.rgb, vec3f(0.2126, 0.7152, 0.0722)) * m.a.w * fluxScale(m.b.y); }
// Light leaving a glowing voxel (fitted against MagicaVoxel: how much nearby surfaces receive).
// TODO(match): _ldr is not used yet.
// How bright a glowing voxel is per unit of _emit, by its Power (_flux), measured from MagicaVoxel
// renders of the same grey lamp at Power 0-3 (lamp-flux.vox): roughly ×10 per step, less from 0 to 1.
fn fluxScale(flux: f32) -> f32 {
  let t = array<f32, 5>(0.556, 1.362, 2.337, 3.342, 4.342); // log10 of the scale at Power 0..4
  let f = clamp(flux, 0.0, 4.0);
  let i = min(u32(f), 3u);
  return pow(10.0, mix(t[i], t[i + 1u], f - f32(i)));
}
fn lampRadiance(m: Material) -> vec3f { return m.color.rgb * m.a.w * fluxScale(m.b.y); }
// Faces of the voxel at cell centre c that face p, as a bit mask (x-, x+, y-, y+, z-, z+), and their count.
fn facingFaces(c: vec3f, p: vec3f) -> vec2u {
  let d = p - c;
  var mask = 0u;
  for (var a = 0; a < 3; a++) {
    if (d[a] > 0.5) { mask |= 2u << (2u * u32(a)); }
    if (d[a] < -0.5) { mask |= 1u << (2u * u32(a)); }
  }
  return vec2u(mask, countOneBits(mask));
}
// Solid-angle pdf of picking a point on lamp voxel id (centre c) seen from p across face normal n at distance t.
fn lampPdf(id: u32, cell: vec3f, p: vec3f, sn: vec3f, n: vec3f, l: vec3f, t: f32) -> f32 {
  let k = facingFaces(P.gridOrigin.xyz + cell + vec3f(0.5), p).y;
  let cosL = abs(dot(l, n));
  if (k == 0u || cosL < 1e-4) { return 0.0; }
  return lampPick(cell, id, p, sn) / f32(k) * t * t / cosL;
}

// The lamp tree (Grid::lamps / add_lamp_tree): picks lamps by how much they could light a point p
// on a surface facing sn. Without one (too many lamps), lamps are picked by power.
fn lampTree() -> u32 { return u32(lamps[0].z); }
// How much the lamps of a tree node could light p: none if they are all behind the surface.
fn lampImportance(node: u32, p: vec3f, sn: vec3f) -> f32 {
  let a = lamps[node];
  let lo = P.gridOrigin.xyz + a.xyz;
  let hi = P.gridOrigin.xyz + lamps[node + 1u].xyz + vec3f(1.0);
  if (dot(select(lo, hi, sn > vec3f(0.0)) - p, sn) <= 0.0) { return 0.0; }
  let d = 0.5 * (lo + hi) - p;
  let r2 = 0.25 * dot(hi - lo, hi - lo);
  let d2 = dot(d, d);
  // The most the surface's cosine can be towards any point of the box.
  var cosBound = 1.0;
  if (d2 > r2) {
    let cosT = clamp(dot(d, sn) * inverseSqrt(d2), -1.0, 1.0);
    let sinT = sqrt(1.0 - cosT * cosT);
    let sinA = sqrt(r2 / d2); let cosA = sqrt(1.0 - r2 / d2);
    // cos(max(θ - α, 0))
    cosBound = select(cosT * cosA + sinT * sinA, 1.0, cosT > cosA);
  }
  return a.w * max(cosBound, 0.0) / max(d2, r2);
}
// Whether cell c sorts at or after the split cell s along axis a (see add_lamp_tree).
fn lampGoesRight(c: vec3f, s: vec3f, a: u32) -> bool {
  let i = a; let j = (a + 1u) % 3u; let k = (a + 2u) % 3u;
  if (c[i] != s[i]) { return c[i] > s[i]; }
  if (c[j] != s[j]) { return c[j] > s[j]; }
  return c[k] >= s[k];
}
// The chance that sampleLamp(p, sn) picks the lamp in grid cell `cell` (material id).
fn lampPick(cell: vec3f, id: u32, p: vec3f, sn: vec3f) -> f32 {
  var node = lampTree();
  if (node == 0u) { return lampPower(mats[id]) / max(lamps[0].y, 1e-20); }
  var pick = 1.0;
  for (var depth = 0; depth < 64; depth++) {
    let s = lamps[node + 2u];
    if (s.w < 0.0) { return select(0.0, pick, all(lamps[node].xyz == cell)); }
    let left = node + 3u;
    let right = u32(lamps[node + 1u].w);
    let il = lampImportance(left, p, sn);
    let ir = lampImportance(right, p, sn);
    if (il + ir <= 0.0) { return 0.0; }
    if (lampGoesRight(cell, s.xyz, u32(s.w))) { pick *= ir / (il + ir); node = right; } else { pick *= il / (il + ir); node = left; }
  }
  return 0.0;
}
// Pick a lamp by power and a point on one of its faces that faces p: (direction, distance), id and pdf.
struct LampSample { dir: vec3f, dist: f32, id: u32, pdf: f32, radiance: vec3f, cell: vec3f };
fn sampleLamp(p: vec3f, sn: vec3f) -> LampSample {
  var out: LampSample;
  out.pdf = 0.0;
  var cell: vec3f;
  var node = lampTree();
  if (node != 0u) {
    for (var depth = 0; depth < 64; depth++) {
      let s = lamps[node + 2u];
      if (s.w < 0.0) { break; }
      let left = node + 3u;
      let right = u32(lamps[node + 1u].w);
      let il = lampImportance(left, p, sn);
      let ir = lampImportance(right, p, sn);
      if (il + ir <= 0.0) { return out; }
      node = select(left, right, rand() * (il + ir) >= il);
    }
    if (lamps[node + 2u].w >= 0.0) { return out; }
    cell = lamps[node].xyz;
  } else {
    let n = lampCount();
    let u = rand();
    var lo = 1u; var hi = n;
    while (lo < hi) { let mid = (lo + hi) >> 1u; if (lamps[mid].w < u) { lo = mid + 1u; } else { hi = mid; } }
    cell = lamps[min(lo, n)].xyz;
  }
  let c = P.gridOrigin.xyz + cell + vec3f(0.5);
  let f = facingFaces(c, p);
  if (f.y == 0u) { return out; }
  // The j-th set bit of the mask, j picked uniformly.
  var j = min(u32(rand() * f32(f.y)), f.y - 1u);
  var face = 0u;
  for (var b = 0u; b < 6u; b++) {
    if ((f.x & (1u << b)) != 0u) { if (j == 0u) { face = b; break; } j--; }
  }
  let axis = face >> 1u;
  var nrm = vec3f(0.0); nrm[axis] = select(-1.0, 1.0, (face & 1u) == 1u);
  var q = c + nrm * 0.5;
  let u1 = rand() - 0.5; let u2 = rand() - 0.5;
  q[(axis + 1u) % 3u] += u1; q[(axis + 2u) % 3u] += u2;
  let d = q - p;
  let t = length(d);
  let l = d / t;
  let id = brickVoxelAt(vec3i(cell));
  if (id == 0u) { return out; }
  out.dir = l; out.dist = t; out.id = id; out.cell = cell;
  out.pdf = lampPdf(id, cell, p, sn, nrm, l, t);
  out.radiance = lampRadiance(mats[id]);
  return out;
}



// Where this sample's camera is (it moves during the shutter with motion blur).
var<private> eye: vec3f;

fn cameraRay(px: vec2f, ro: ptr<function, vec3f>, rd: ptr<function, vec3f>) {
  let size = vec2f(f32(P.misc.x), f32(P.misc.y));
  let ndc = vec2f((px.x / size.x) * 2.0 - 1.0, 1.0 - (px.y / size.y) * 2.0);
  let aspect = size.x / size.y;
  var fwd = P.camFwd.xyz; var right = P.camRight.xyz; var up = P.camUp.xyz;
  var k = P.camRight.w;
  var focus = P.camFwd.w;
  var aperture = P.camPos.w;
  eye = P.camPos.xyz;
  if (P.endUp.w > 0.5) {
    // Motion blur: the camera at a moment of its own for each sample.
    let t = rand();
    eye = mix(P.camPos.xyz, P.endPos.xyz, t);
    fwd = normalize(mix(fwd, P.endFwd.xyz, t));
    right = mix(right, P.endRight.xyz, t);
    right = normalize(right - fwd * dot(right, fwd));
    up = cross(right, fwd);
    k = mix(k, P.endRight.w, t);
    focus = mix(focus, P.endFwd.w, t);
    aperture = mix(aperture, P.endPos.w, t);
  }
  if (P.lens.z > 0.5) {
    // Panorama: across the picture is all the way round, down it is from straight up to straight down.
    let lon = ndc.x * PI; let lat = ndc.y * PI * 0.5;
    *ro = eye;
    *rd = normalize((fwd * cos(lon) + right * sin(lon)) * cos(lat) + up * sin(lat));
    return;
  }
  if (P.camUp.w > 0.5) {
    var o = eye + right * (ndc.x * k * aspect) + up * (ndc.y * k);
    // Orthographic: the eye is a plane through the camera's position, and nothing should count
    // as behind it. With a short orbit distance that plane cuts through the scene, and everything
    // on its near side (voxels and ground) was left out below a straight line across the picture.
    // Start each ray back along its own line, before the voxels and before the ground. Not in
    // fog: there the distance from the eye plane is what the fog is measured over.
    if (P.fog.w <= 0.0) {
      let half = vec3f(P.dims.xyz) * 0.5;
      let reach = length(half) + 2.0;
      var back = max(dot(o - (P.gridOrigin.xyz + half), fwd) + reach, 0.0);
      if (P.ground.w > 0.5 && fwd.z < 0.0) {
        // (Capped: near side-on the ground runs off a very long way, and far starts lose precision.)
        back = max(back, min(1.0 - (P.gridOrigin.w - o.z) / fwd.z, 2.0 * reach + 8192.0));
      }
      o -= fwd * back;
    }
    *ro = o;
    *rd = fwd;
    return;
  }
  var dir = normalize(fwd + right * (ndc.x * k * aspect) + up * (ndc.y * k));
  var origin = eye;
  if (aperture > 0.0) {
    let focusPoint = origin + dir * (focus / dot(dir, fwd));
    let d = randomInAperture() * aperture;
    origin = origin + right * d.x + up * d.y;
    dir = normalize(focusPoint - origin);
  }
  *ro = origin; *rd = dir;
}

// Adds a sample to the sums with a transparent background. cover: how much of it counts as hit
// (the far ground fades out). ground: the same for the shadow catcher; lit is the light the
// ground there would get with nothing around, got what it did.
fn addMatte(pixel: u32, radiance: vec3f, cover: f32, albedo: vec3f, normal: vec3f, depth: f32, ground: f32, caught: bool, lit: f32, got: f32, groundDepth: f32) {
  let first = P.dims.w == 0u;
  let colour = select(vec3f(0.0), radiance, cover > 0.0);
  accum[pixel] = select(accum[pixel], vec4f(0.0), first) + vec4f(colour, cover);
  let il = luminance(colour / max(albedo, vec3f(0.02))) / max(cover, 1e-6);
  feat[2u * pixel] = select(feat[2u * pixel], vec4f(0.0), first) + vec4f(albedo, depth) * cover;
  feat[2u * pixel + 1u] = select(feat[2u * pixel + 1u], vec4f(0.0), first) + vec4f(normal, min(il * il, 1e6)) * cover;
  if (MATTE == 2u) {
    // [how much ground, sum of lit - got, sum of lit, samples], [the squares of those two sums'
    // terms and their product, depth]: denoise.wgsl makes the shadow of them.
    let i = 2u * (P.misc.x * P.misc.y + pixel);
    let k = select(0.0, 1.0, caught);
    let lost = lit - got;
    feat[i] = select(feat[i], vec4f(0.0), first) + vec4f(ground, vec3f(lost, lit, 1.0) * k);
    feat[i + 1u] = select(feat[i + 1u], vec4f(0.0), first) + vec4f(lost * lost, lost * lit, lit * lit, groundDepth) * k;
  }
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
  let w = P.misc.x; let hgt = P.misc.y;
  if (gid.x >= w || gid.y >= hgt) { return; }
  let pixel = gid.y * w + gid.x;
  rngState = pcg(pixel ^ pcg(P.dims.w * 9781u + P.misc.w));
  pixelSeed = pcg(pixel + 0x68E31DA4u) ^ P.misc.w;
  evenDim = select(0u, 32u, flag(FLAG_STOCHASTIC));

  var ro: vec3f; var rd: vec3f;
  // Anti-aliasing jitters inside the pixel (evenly over the samples without Stochastic).
  var jitter = vec2f(0.5);
  if (flag(FLAG_AA)) {
    jitter = vec2f(rand(), rand());
  }
  cameraRay(vec2f(gid.xy) + jitter, &ro, &rd);

  var radiance = vec3f(0.0);
  var throughput = vec3f(1.0);
  var inside = 0u;          // id of the clear material or medium the ray is travelling through
  var cameraPath = true;    // still seeing directly through glass from the camera
  var seen = vec3f(0.0);    // lamps and sky the camera sees directly (through glass too): never clamped
  var lastDiffusePdf = 0.0; // pdf of the last bounce if it was diffuse (for MIS), else 0
  let maxBounces = P.misc.z;
  // Bounces left by kind (MagicaVoxel's Bounce settings), and the energy limit on indirect light.
  var diffLeft = u32(P.samp.x);
  var specLeft = u32(P.samp.y);
  var scatLeft = u32(P.samp.z);
  let energy = P.samp.w;
  var lastReflect = false;     // the last bounce was a reflection (it may see the sun)
  var lastLobePdf = 0.0;       // pdf of that reflection's direction (0 for a mirror), for MIS-Reflect
  var lastPhasePdf = 0.0;      // pdf of the last scattering direction (MIS-Scatter), else 0
  let sunPdf = 1.0 / max(2.0 * PI * (1.0 - P.sunDir.w), 1e-6);
  let sunL = P.sunColor.rgb * sunPdf; // the sun's radiance

  // Direct light is queued as one shadow ray and traced at the top of the next iteration,
  // so the whole shader has a single shadow-ray call site (keeps compile times short).
  var neePending = false;
  var neeValue = vec3f(0.0);
  var neeOrigin = vec3f(0.0);
  var neeDir = vec3f(0.0);
  var neeInside = 0u;
  var neeDirect = false;    // the sun in a reflection: direct light, so not energy-limited
  var neeLamp = false;      // light from a lamp voxel (blocked by any voxel)
  var neeCell = vec3f(-1.0); // that lamp's grid cell (x < 0: a light, not a lamp), for shaped voxels
  var neeFogGlow = false;   // the sun reaching a point in the fog (the fog doesn't dim it)
  var fogLeft = P.fog.w > 0.0; // the path hasn't scattered in the fog yet
  var segment: Hit;         // the ray being followed, kept while its fog glow is looked up
  var segmentKept = false;
  var glowChance = 0.0;     // chance the last diffuse bounce aimed at the fog's glow itself (0 = it didn't)
  var neeMax = BIG;         // how far the shadow ray goes
  var diffuseOrigin = vec3f(BIG); // where the last diffuse bounce left from (lamp MIS)
  var diffuseNormal = vec3f(0.0, 0.0, 1.0);
  var lampChance = 0.0;     // chance that bounce sampled a lamp directly (0 = it didn't)
  var done = false;
  var bounce = 0u;
  // Glass seen from the camera: the reflection off its face and the view through it are both
  // followed (the reflection after the path through has finished), each weighed by its share,
  // instead of picking one at random per sample. Same picture, less grain on glass.
  var splitDone = false;
  var splitPending = false;
  var splitRo = vec3f(0.0);
  var splitRd = vec3f(0.0);
  var splitThroughput = vec3f(0.0);
  var splitBounce = 0u;
  var splitLeft = vec3u(0u);
  // Stepping into or out of a cloud isn't a bounce: those steps are counted here instead, so a
  // cloud full of small pockets doesn't use up the bounces (and come out darker).
  var crossings = 0u;
  let maxCrossings = select(96u, 400u, SHAPE != 0u);
  // First thing the camera ray meets, for the denoiser (sky and volumes: no normal).
  var fSet = false;
  var fAlbedo = vec3f(1.0);
  var fNormal = vec3f(0.0);
  var fDepth = 1e4;
  // Transparent background (addMatte): cover is -1 until the camera ray has met something or nothing.
  var cover = -1.0;
  var ground = 0.0;
  var onGround = false;     // what it met first is the ground
  var caught = false;       // this sample is the shadow catcher's
  var lit = 0.0;
  var groundDepth = 0.0;
  if (OBJECT_FLAGS) { rayRule = RULE_CAMERA; }

  loop {
    if (neePending) {
      // Lamps always cast shadows (Shadow only switches off the sun's).
      fogGlowRay = neeFogGlow || (MATTE == 2u && caught);
      if (OBJECT_FLAGS) { skipRule = RULE_LIGHT; }
      if (MATTE == 2u) { shadowBlocker = 0u; }
      var vis = vec3f(1.0);
      if (SHAPE != 0u && neeLamp && neeCell.x >= 0.0) { vis = lampSeen(neeOrigin, neeDir, neeCell); }
      else if (flag(FLAG_SHADOW) || neeLamp) { vis = shadowTransmittance(neeOrigin, neeDir, neeInside, neeMax, neeLamp); }
      if (OBJECT_FLAGS) { skipRule = 0u; }
      if (MATTE == 2u && caught && bounce == 1u) {
        // A lamp voxel behind another one (the far side of a glowing block) isn't in shadow: its
        // light never comes this way.
        if (!(neeLamp && shadowBlocker > 0u && shadowBlocker < GROUND_ID && mats[shadowBlocker].a.x == 3.0)) { lit += luminance(neeValue); }
      }
      neeCell = vec3f(-1.0);
      fogGlowRay = false;
      neeFogGlow = false;
      radiance = addLight(radiance, select(limitEnergy(neeValue * vis, bounce, energy), neeValue * vis, neeDirect), bounce > 1u);
      neePending = false;
      neeDirect = false;
      neeLamp = false;
      neeMax = BIG;
    }
    if (done || bounce > maxBounces + 8u) {
      if (!splitPending) { break; }
      // Now the reflection off the glass the camera ray met first.
      splitPending = false;
      done = false;
      ro = splitRo; rd = splitRd; throughput = splitThroughput;
      bounce = splitBounce;
      diffLeft = splitLeft.x; specLeft = splitLeft.y; scatLeft = splitLeft.z;
      inside = 0u;
      cameraPath = false;
      if (OBJECT_FLAGS) { rayRule = 0u; }
      lastDiffusePdf = 0.0; lastPhasePdf = 0.0; lastReflect = false; lampChance = 0.0;
      fSet = true;
      fogLeft = P.fog.w > 0.0; glowChance = 0.0; segmentKept = false;
    }
    var h: Hit;
    if (segmentKept) {
      h = segment;
      segmentKept = false;
    } else {
      bounce++;
      if (OBJECT_FLAGS) { skipRule = rayRule; }
      h = traceWorld(ro, rd, inside);
      if (OBJECT_FLAGS) { skipRule = 0u; }
      if (MATTE != 0u && cover < 0.0) {
        cover = select(0.0, 1.0, h.hit);
        onGround = h.hit && h.id == GROUND_ID;
        // The shadow catcher is seen through clear air: fog would only wash its shadows out.
        if (MATTE == 2u && onGround) { ground = 1.0; cover = 0.0; fogLeft = false; }
      }
      if (MATTE == 2u && caught && bounce == 2u) {
        // The sky the bounce off the ground was sent to, whatever is in the way.
        var open = skyRadiance(rd);
        if (lastDiffusePdf > 0.0 && envSampling()) { let e = envPdf(rd); open *= lastDiffusePdf * lastDiffusePdf / (lastDiffusePdf * lastDiffusePdf + e * e); }
        lit += luminance(limitEnergy(throughput * open, bounce, energy));
      }
      // The fog's glow along this ray, up to what the ray meets: the sun's light scattered
      // towards us at a point picked by how likely the ray is to scatter there. Every ray
      // gets it (rather than only the few that happen to scatter), which keeps the haze smooth.
      if (fogLeft && inside == 0u && scatLeft > 0u && P.sunColor.w > 0.5) {
        let reach = 1.0 - exp(-P.fog.w * select(BIG, h.t, h.hit));
        let ts = -log(max(1.0 - rand() * reach, 1e-7)) / P.fog.w;
        let l = sampleCone(P.sunDir.xyz, P.sunDir.w);
        let ph = phaseHG(dot(rd, l), P.extra.w);
        // A bounce ray into open fog was also aimed at the glow from its surface: weigh the two.
        var w = 1.0;
        if (!h.hit && glowChance > 0.0 && lastDiffusePdf > 0.0) {
          let gp = glowChance * ph;
          w = lastDiffusePdf * lastDiffusePdf / (lastDiffusePdf * lastDiffusePdf + gp * gp);
        }
        neeValue = throughput * P.fog.rgb * P.sunColor.rgb * ph * reach * w;
        neeOrigin = ro + rd * ts; neeDir = l; neeInside = 0u; neePending = true; neeFogGlow = true;
        neeLamp = false; neeDirect = false; neeMax = BIG;
        segment = h;
        segmentKept = true;
        continue;
      }
    }
    if (inside != 0u) {
      // An emissive medium glows along the way (up to where the ray next meets something).
      let glow = mediaGlow(mats[inside]);
      if (max(glow.r, max(glow.g, glow.b)) > 0.0) { radiance = addLight(radiance, throughput * glow * min(select(64.0, h.t, h.hit), 64.0), !cameraPath); }
      throughput *= exp(-absorption(mats[inside]) * min(h.t, 64.0));
    }

    // Scattering inside a medium (smoke, clouds, subsurface) or in the fog.
    var scatterT = BIG;
    var scatterColor = vec3f(1.0);
    var scatterG = 0.0;
    if (inside != 0u && isMedium(mats[inside])) {
      let m = mats[inside];
      let tf = -log(max(1.0 - rand(), 1e-7)) / mediumSigma(m);
      if (tf < h.t) { scatterT = tf; scatterColor = m.color.rgb; scatterG = m.c.z; }
    } else if (inside == 0u && fogLeft) {
      let tf = -log(max(1.0 - rand(), 1e-7)) / P.fog.w;
      if (tf < select(BIG, h.t, h.hit)) { scatterT = tf; scatterColor = P.fog.rgb; scatterG = P.extra.w; }
    }
    if (scatterT < BIG) {
      let p = ro + rd * scatterT;
      // Fog in front of open sky is as far away as the sky, for the denoiser.
      let inFog = inside == 0u;
      if (!fSet) { fSet = true; fDepth = select(distance(p, eye), 1e4, inFog && !h.hit); }
      if (scatLeft == 0u || bounce > maxBounces) { done = true; continue; }
      scatLeft--;
      throughput *= scatterColor;
      // The fog's glow was already taken along the whole ray (above); from here on the air is clear.
      if (inFog) { fogLeft = false; }
      if (P.sunColor.w > 0.5 && !inFog) {
        let l = sampleCone(P.sunDir.xyz, P.sunDir.w);
        let ph = phaseHG(dot(rd, l), scatterG);
        // With MIS-Scatter the sun is also found by the scattered ray; weigh the two.
        let w = select(1.0, sunPdf * sunPdf / (sunPdf * sunPdf + ph * ph), flag(FLAG_MIS_SCATTER));
        neeValue = throughput * P.sunColor.rgb * ph * w;
        // Without MIS-Scatter MagicaVoxel finds the sun from inside a medium only by a scattered
        // ray running into it, and past the first scattering that is indirect light: the sun's
        // radiance is cut to the Energy limit, which leaves next to nothing of it. So a cloud is
        // lit by sunlight scattered once, and by the sky (fitted on the TR-Shadow references:
        // Tim's cloud with and without MIS-Scatter, media-glass-scatter-trshadow).
        if (!flag(FLAG_MIS_SCATTER) && !cameraPath && energy > 0.0) {
          neeValue = min(throughput * sunL, vec3f(energy)) * ph / sunPdf;
          // So little is left that most of these shadow rays aren't worth tracing: follow a few,
          // weighted up (the same picture on average, and a deep cloud renders much faster).
          let keep = clamp(max(neeValue.r, max(neeValue.g, neeValue.b)) * 200.0, 0.05, 1.0);
          neeValue = select(vec3f(0.0), neeValue / keep, rand() < keep);
        }
        if (max(neeValue.r, max(neeValue.g, neeValue.b)) > 0.0) {
          neeOrigin = p; neeDir = l; neeInside = inside; neePending = true;
        }
      }
      let prevDir = rd;
      ro = p;
      rd = sampleHG(rd, scatterG);
      lastPhasePdf = select(phaseHG(dot(prevDir, rd), scatterG), 0.0, inFog);
      lastReflect = false;
      cameraPath = false;
      if (OBJECT_FLAGS) { rayRule = RULE_GATHER; }
      lastDiffusePdf = 0.0;
      continue;
    }

    if (!h.hit) {
      fSet = true;
      var sky = select(skyRadiance(rd), backgroundRadiance(rd), cameraPath);
      // With the ground on, no light comes up from below the horizon: MagicaVoxel shows the
      // underside of a slab resting on the ground pure black from a camera under it.
      if (!cameraPath && P.ground.w > 0.5 && rd.z < 0.0) { sky = vec3f(0.0); }
      // The sky was also sampled directly at the last diffuse bounce: combine the two (MIS).
      if (lastDiffusePdf > 0.0 && envSampling()) {
        let e = envPdf(rd);
        sky *= lastDiffusePdf * lastDiffusePdf / (lastDiffusePdf * lastDiffusePdf + e * e);
      }
      // The sun itself, seen by a reflection or (MIS-Scatter) a scattered ray. Reflections always
      // see it; with MIS-Reflect, glossy reflections also aimed at the sun (below), so the two
      // are weighed. It's direct light, so the energy limit doesn't apply.
      var sunSeen = vec3f(0.0);
      if (P.sunColor.w > 0.5 && dot(rd, P.sunDir.xyz) > P.sunDir.w) {
        if (lastReflect) {
          let w = select(1.0, lastLobePdf / (lastLobePdf + sunPdf), flag(FLAG_MIS_REFLECT) && lastLobePdf > 0.0);
          sunSeen += sunL * w;
        }
        if (lastPhasePdf > 0.0 && flag(FLAG_MIS_SCATTER)) { sky += sunL * lastPhasePdf * lastPhasePdf / (lastPhasePdf * lastPhasePdf + sunPdf * sunPdf); }
      }
      if (cameraPath) { seen += throughput * sky; } else { radiance = addLight(radiance, limitEnergy(throughput * sky, bounce, energy), true); }
      radiance = addLight(radiance, throughput * sunSeen, true);
      done = true;
      continue;
    }
    let hp = ro + rd * h.t;

    // Leaving a cloud: no surface, just carry on.
    // (A subsurface block has a skin instead: below.)
    // Blend from inside: only its see-through share is skin or lets the ray out; the rest of the
    // face is the back of its opaque share (matt, below).
    let blendWall = inside != 0u && h.id == 0u && mats[inside].a.x == 4.0 && rand() >= mats[inside].b.w;
    let sssOut = inside != 0u && h.id == 0u && isSss(mats[inside]) && !blendWall;
    if (inside != 0u && h.id == 0u && isCloud(mats[inside]) && !sssOut && !blendWall) {
      inside = 0u;
      ro = hp - h.n * EPS;
      bounce--;
      crossings++;
      if (crossings > maxCrossings) { done = true; }
      continue;
    }

    // Leaving a clear material into air.
    if (inside != 0u && h.id == 0u && !sssOut && !blendWall) {
      if (specLeft == 0u) {
        // Shaped glass is many small solids: out of bounces, a ray goes on straight through
        // rather than ending black.
        if (SHAPE != 0u && crossings < maxCrossings) { crossings++; bounce--; inside = 0u; ro = hp - h.n * EPS; continue; }
        done = true; continue;
      }
      specLeft--;
      let m = mats[inside];
      let r = dielectric(rd, h.n, m.b.x, m.a.y);
      if (r.w > 0.5) { inside = 0u; ro = hp - h.n * EPS; } else { ro = hp + h.n * EPS; lastDiffusePdf = 0.0; }
      rd = r.xyz;
      continue;
    }

    // Ground seen from the camera fades into the background with distance. At 1 this matches
    // MagicaVoxel (fitted: a fade of 1 - e^(-distance / 20000 voxels)); higher fades sooner.
    // In fog the ground fades into the fog instead. An orthographic camera has no distance to
    // fade by: MagicaVoxel shows its ground evenly lit from edge to edge (cam-orth reference).
    if (h.id == GROUND_ID && cameraPath && P.extra.y > 0.0 && P.fog.w <= 0.0 && P.camUp.w < 0.5) {
      // Blended rather than picked at random per sample, so the far ground isn't speckled.
      let fade = 1.0 - exp(-h.t * P.extra.y / 20000.0);
      if (MATTE == 2u && onGround) { ground = 1.0 - fade; }
      else if (MATTE != 0u && onGround) { cover = 1.0 - fade; }
      else { radiance += throughput * backgroundRadiance(rd) * fade; }
      throughput *= 1.0 - fade;
    }

    var m: Material;
    if (h.id == GROUND_ID) {
      m.color = vec4f(P.ground.rgb, 1.0); m.a = vec4f(0.0, 1.0, 0.0, 0.0); m.b = vec4f(1.5, 0.0, 0.0, 0.0); m.c = vec4f(0.0);
      if (MATTE == 2u && onGround && cameraPath) {
        // The shadow catcher: from here on radiance is only what this point of the ground gets.
        caught = true;
        groundDepth = distance(hp, eye);
        m.color = vec4f(1.0);
        throughput = vec3f(1.0);
        radiance = vec3f(0.0);
      }
    } else {
      m = mats[select(h.id, inside, sssOut || blendWall)];
      if (GRID && inside == 0u && (!isCloud(m) || isSss(m))) {
        // Paint: matt and opaque whatever the voxel is made of.
        let paint = gridPaint(hp, h.n, rd);
        if (paint > 0.0 && rand() < paint) {
          m.color = vec4f(P.grid.rgb, 1.0); m.a = vec4f(0.0, 1.0, 0.0, 0.0); m.b = vec4f(1.5, 0.0, 0.0, 0.0); m.c = vec4f(0.0);
        }
      }
    }
    // Blend (and Glass): _trans is the share of the face that is skin; the rest is its ordinary surface.
    let sssFace = h.id != GROUND_ID && h.id != inside && h.id != 0u && isSss(m);
    let sssIn = sssFace && rand() < m.b.w;

    // Entering a cloud: no surface, the ray continues inside (and may scatter, glow or be
    // absorbed). Glass and blend have a surface even with a medium inside (below).
    if (h.id != GROUND_ID && h.id != inside && isCloud(m) && isClear(m) && !sssFace && !sssOut && !blendWall && rand() < m.b.w) {
      inside = h.id;
      ro = hp - h.n * EPS;
      bounce--;
      crossings++;
      if (crossings > maxCrossings) { done = true; }
      continue;
    }

    // Entering a clear material (glass, or the see-through part of a blend).
    if (h.id != GROUND_ID && h.id != inside && isClear(m) && !sssFace && !sssOut && !blendWall && rand() < m.b.w) {
      if (specLeft == 0u) {
        if (SHAPE != 0u && crossings < maxCrossings) { crossings++; bounce--; inside = h.id; ro = hp - h.n * EPS; continue; }
        done = true; continue;
      }
      specLeft--;
      if (cameraPath && !splitDone && inside == 0u) {
        splitDone = true;
        let both = dielectricBoth(rd, h.n, 1.0 / m.b.x, m.a.y);
        if (both.f > 0.0 && both.f < 1.0) {
          splitPending = true;
          splitRo = hp + h.n * EPS; splitRd = both.refl; splitThroughput = throughput * both.f;
          splitBounce = bounce; splitLeft = vec3u(diffLeft, specLeft, scatLeft);
          throughput *= 1.0 - both.f;
          inside = h.id; ro = hp - h.n * EPS; rd = both.refr;
          continue;
        }
      }
      let r = dielectric(rd, h.n, 1.0 / m.b.x, m.a.y);
      if (r.w > 0.5) { inside = h.id; ro = hp - h.n * EPS; } else { ro = hp + h.n * EPS; cameraPath = false; lastDiffusePdf = 0.0; if (OBJECT_FLAGS && rayRule == RULE_CAMERA) { rayRule = 0u; } }
      rd = r.xyz;
      continue;
    }

    var albedo = m.color.rgb;
    let mtype = m.a.x;
    // The skin of a subsurface block, met from outside or from inside: a matt surface that sends
    // part of the light on through to the other side (sn: the side the path leaves on).
    var sn = h.n;
    let skin = sssIn || sssOut;
    if (skin) {
      albedo *= SSS_REFLECT + SSS_TRANSMIT;
      if (rand() * (SSS_REFLECT + SSS_TRANSMIT) < SSS_TRANSMIT) { sn = -h.n; inside = select(h.id, 0u, sssOut); }
    }
    if (!fSet) { fSet = true; fAlbedo = albedo; fNormal = h.n; fDepth = distance(hp, eye); }
    if (mtype == 3.0 && m.a.w > 0.0) {
      // Strength fitted against MagicaVoxel renders (the light emitters cast on nearby surfaces).
      // A bounce ray straight from a diffuse surface may also have been found by lamp sampling:
      // weigh the two (power heuristic).
      var w = 1.0;
      if (lampChance > 0.0 && inside == 0u && all(ro == diffuseOrigin) && lastDiffusePdf > 0.0) {
        var lp = 0.0;
        if (SHAPE == 0u) { lp = lampChance * lampPdf(h.id, floor(hp - h.n * 0.5 - P.gridOrigin.xyz), ro, diffuseNormal, h.n, rd, h.t); }
        else { lp = lampChance * lampPdfShaped(h.id, shapeCell(hp, h.n), ro, diffuseNormal, rd); }
        w = lastDiffusePdf * lastDiffusePdf / (lastDiffusePdf * lastDiffusePdf + lp * lp);
      }
      // Light from a lamp reaching a surface is direct light there, like the sun's: the energy
      // limit starts one bounce later.
      // _ldr: seen from the camera, the emitter shows (that much of the way) as its own colour
      // instead of as bright light, though it still lights the scene at full strength.
      var e = lampRadiance(m);
      // MagicaVoxel's bloom works on what is shown, so these glow only as much as they show.
      if (cameraPath && m.c.w > 0.0) { e = mix(e, shownAs(m.color.rgb), clamp(m.c.w, 0.0, 1.0)); }
      if (cameraPath) { seen += throughput * e * w; } else { radiance = addLight(radiance, limitEnergy(throughput * e * w, bounce - 1u, energy), true); }
      if (MATTE == 2u && caught && bounce == 2u) { lit += luminance(limitEnergy(throughput * e * w, bounce - 1u, energy)); }
    }
    if (bounce > maxBounces) { done = true; continue; }
    cameraPath = false;
    lastPhasePdf = 0.0;
    lastReflect = false;
    var p = hp + sn * EPS;
    // Pixelated: light each voxel face once, at its centre (on the ground, per ground cell).
    if (flag(FLAG_PIXELATED)) {
      if (h.id == GROUND_ID) { p = vec3f(floor(hp.xy) + 0.5, hp.z) + h.n * EPS; }
      else if (SHAPE == 0u) { // (a shaped voxel has no flat face to light at once)
        let cell = floor(hp - P.gridOrigin.xyz - h.n * 0.5);
        p = P.gridOrigin.xyz + cell + vec3f(0.5) + h.n * (0.5 + EPS);
      }
      if ((sn.x != h.n.x || sn.y != h.n.y || sn.z != h.n.z) && (SHAPE == 0u || h.id == GROUND_ID)) { p -= h.n * (2.0 * EPS); }
    }

    // Blend materials have a glossy coat whose strength follows Fresnel and _sp.
    let coat = select(0.0, fresnel(-dot(rd, h.n), 1.0 / m.b.x) * clamp(m.b.z, 0.0, 1.0), mtype == 4.0 && !skin && !blendWall);
    let isMetal = (mtype == 1.0 || mtype == 4.0) && !skin && !blendWall && rand() < m.a.z;
    var mirrors = isMetal || rand() < coat;
    // Out of reflections: in the wells between shaped metal voxels that is common, and a matt
    // surface looks better there than a black hole.
    if (SHAPE != 0u && specLeft == 0u) { mirrors = false; }
    if (mirrors) {
      if (specLeft == 0u) { done = true; continue; }
      specLeft--;
      // Glossy reflection: directions spread evenly in a cone around the mirror direction,
      // wider with roughness (a mirror below a small roughness).
      let refl = reflect(rd, h.n);
      let r2 = m.a.y * m.a.y;
      let cosLobe = 1.0 / sqrt(1.0 + r2 * r2);
      let glossy = r2 > 0.02;
      let lobePdf = select(0.0, 1.0 / max(2.0 * PI * (1.0 - cosLobe), 1e-6), glossy);
      var dir = select(refl, sampleCone(refl, cosLobe), glossy);
      if (dot(dir, h.n) <= 0.0) { dir = refl; }
      let tint = select(vec3f(1.0), albedo, isMetal);
      // MIS-Reflect: also aim at the sun, weighed against finding it by reflecting.
      if (flag(FLAG_MIS_REFLECT) && glossy && P.sunColor.w > 0.5) {
        let l = sampleCone(P.sunDir.xyz, P.sunDir.w);
        if (dot(l, refl) >= cosLobe && dot(l, h.n) > 0.0) {
          neeValue = throughput * tint * sunL * lobePdf / (lobePdf + sunPdf);
          neeOrigin = p; neeDir = l; neeInside = inside; neePending = true; neeDirect = true;
        }
      }
      throughput *= tint;
      ro = p; rd = dir;
      lastDiffusePdf = 0.0;
      lastReflect = true;
      lastLobePdf = lobePdf;
      if (OBJECT_FLAGS) { rayRule = 0u; }
    } else {
      if (diffLeft == 0u) {
        // Out of diffuse bounces: still take the sun here, then stop.
        done = true;
      } else { diffLeft--; }
      // Direct light: the sun, the HDR sky, a lamp or a light, one picked at random.
      // In fog the sun doesn't reach surfaces (see fogTransmittance); its place is taken by the
      // fog's glow, which is brightest around the sun.
      let useGlow = P.sunColor.w > 0.5 && fogLeft && scatLeft > 0u && inside == 0u;
      // (A path out of diffuse bounces ends at a subsurface skin without picking up the sun.)
      let useSun = ((P.sunColor.w > 0.5 && P.fog.w <= 0.0) || useGlow) && !(done && skin);
      let useEnv = envSampling();
      let useLamps = lampCount() > 0u && inside == 0u;
      let useLights = lightCount() > 0u && inside == 0u;
      let nSun = select(0u, 1u, useSun);
      let nEnv = select(0u, 1u, useEnv);
      let nLamp = select(0u, 1u, useLamps);
      let kinds = nSun + nEnv + nLamp + select(0u, 1u, useLights);
      let weight = f32(max(kinds, 1u));
      let pick = min(u32(rand() * weight), max(kinds, 1u) - 1u);
      let pickSun = useSun && pick == 0u;
      let pickLamp = useLamps && pick == nSun + nEnv;
      let pickLight = useLights && pick == kinds - 1u;
      lampChance = select(0.0, 1.0 / weight, useLamps && !done);
      glowChance = select(0.0, 1.0 / weight, useGlow && !done);
      if (pickLight) {
        let ls = sampleLight(p);
        let ndl = dot(sn, ls.dir);
        if (ndl > 0.0 && max(ls.value.r, max(ls.value.g, ls.value.b)) > 0.0) {
          neeValue = throughput * albedo * (1.0 / PI) * ls.value * ndl * weight;
          neeOrigin = p; neeDir = ls.dir; neeInside = inside; neePending = true;
          neeLamp = true; neeMax = select(ls.dist - 2.0 * EPS, BIG, ls.dist >= BIG);
        }
      } else if (pickLamp) {
        let ls = sampleLamp(p, sn);
        let ndl = dot(sn, ls.dir);
        if (ls.pdf > 0.0 && ndl > 0.0) {
          let bsdfPdf = ndl / PI;
          // The last bounce has no bounce ray to share the job with.
          let lp = ls.pdf / weight;
          let mis = select(lp * lp / (lp * lp + bsdfPdf * bsdfPdf), 1.0, done);
          neeValue = throughput * albedo * (1.0 / PI) * ls.radiance * ndl / lp * mis;
          neeOrigin = p; neeDir = ls.dir; neeInside = inside; neePending = true;
          neeLamp = true; neeMax = ls.dist - 2.0 * EPS; neeCell = ls.cell;
        }
      } else if (pickSun && useGlow) {
        // Open fog in direction l glows with sun x phase(l, sun): aim by that phase function,
        // weighed against the bounce ray finding the same glow (which also covers the fog in
        // front of whatever blocks l). The energy limit applies as it does to the bounce ray's.
        let l = sampleHG(P.sunDir.xyz, P.extra.w);
        let ndl = dot(sn, l);
        if (ndl > 0.0) {
          let ph = phaseHG(dot(l, P.sunDir.xyz), P.extra.w);
          let gp = ph / weight;
          let bsdfPdf = ndl / PI;
          let mis = select(gp * gp / (gp * gp + bsdfPdf * bsdfPdf), 1.0, done);
          let glow = limitEnergy(throughput * albedo * P.fog.rgb * P.sunColor.rgb * ph, bounce + 1u, energy);
          neeValue = glow * (ndl / PI) / gp * mis;
          neeOrigin = p; neeDir = l; neeInside = inside; neePending = true; neeDirect = true; neeFogGlow = true;
        }
      } else if (pickSun) {
        let l = sampleCone(P.sunDir.xyz, P.sunDir.w);
        let ndl = dot(sn, l);
        if (ndl > 0.0) {
          neeValue = throughput * albedo * (1.0 / PI) * P.sunColor.rgb * ndl * weight;
          neeOrigin = p; neeDir = l; neeInside = inside; neePending = true;
        }
      } else if (useEnv && pick == nSun) {
        let s = sampleEnv();
        let ndl = dot(sn, s.xyz);
        if (ndl > 0.0 && s.w > 0.0) {
          let bsdfPdf = ndl / PI;
          let mis = s.w * s.w / (s.w * s.w + bsdfPdf * bsdfPdf);
          neeValue = throughput * albedo * (1.0 / PI) * envLookup(s.xyz) * ndl / s.w * mis * weight;
          neeOrigin = p; neeDir = s.xyz; neeInside = inside; neePending = true;
        }
      }
      throughput *= albedo;
      if (OBJECT_FLAGS) { rayRule = RULE_GATHER; }
      ro = p; rd = cosineHemisphere(sn);
      diffuseOrigin = p;
      diffuseNormal = sn;
      lastDiffusePdf = max(dot(rd, sn), 0.0) / PI;
    }

    if (bounce >= 4u) {
      let q = clamp(max(throughput.r, max(throughput.g, throughput.b)), 0.05, 1.0);
      if (rand() > q) { done = true; continue; }
      throughput /= q;
    }
  }

  if (P.lens.w > 0.0) { radiance += limitIndirect(); }
  // Clamp rare fireflies so progressive frames settle quickly. Lights the camera sees directly
  // aren't fireflies: they keep their full strength and colour, which is what bloom spreads.
  let got = luminance(radiance);
  radiance = min(radiance, vec3f(64.0)) + seen;
  if (MATTE != 0u) {
    addMatte(pixel, radiance, cover, fAlbedo, fNormal, fDepth, ground, caught, min(lit, 64.0), min(got, 64.0), groundDepth);
    return;
  }
  let first = P.dims.w == 0u;
  let prev = select(accum[pixel], vec4f(0.0), first);
  accum[pixel] = prev + vec4f(radiance, 1.0);
  let il = dot(radiance / max(fAlbedo, vec3f(0.02)), vec3f(0.2126, 0.7152, 0.0722));
  let fa = select(feat[2u * pixel], vec4f(0.0), first);
  let fb = select(feat[2u * pixel + 1u], vec4f(0.0), first);
  feat[2u * pixel] = fa + vec4f(fAlbedo, fDepth);
  feat[2u * pixel + 1u] = fb + vec4f(fNormal, min(il * il, 1e6));
}
