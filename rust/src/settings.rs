//! Turns an app settings snapshot (JSON: key → value, as the app's Settings.snapshot()
//! produces) into renderer inputs. Mirrors src/render/params.ts; the maths is done in f64
//! like JavaScript so both renderers produce the same pixels.

use serde_json::{Map, Value};

pub type Vec3 = [f64; 3];

pub struct Snapshot(pub Map<String, Value>);

impl Snapshot {
    pub fn num(&self, k: &str, d: f64) -> f64 {
        self.0.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(d)
    }
    pub fn boolean(&self, k: &str, d: bool) -> bool {
        self.0.get(k).and_then(|v| v.as_bool()).unwrap_or(d)
    }
    pub fn string(&self, k: &str, d: &str) -> String {
        self.0.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string()
    }
    pub fn vec(&self, k: &str, d: Vec3) -> Vec3 {
        match self.0.get(k).and_then(|v| v.as_array()) {
            Some(a) if a.len() >= 3 => [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(d[i])),
            _ => d,
        }
    }
    pub fn set(&mut self, k: &str, v: Value) {
        self.0.insert(k.to_string(), v);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub scale: f64,
    pub orthographic: bool,
    pub aperture: f64,
    pub focus_distance: f64,
    /// The aperture's sides: 0 is round, 3 to 12 a regular polygon.
    pub blades: u32,
    /// How far the polygon is turned counter-clockwise from having a corner at the top, in degrees.
    pub blade_rotation: f64,
    /// A full 360° x 180° picture (equirectangular) from `position`: see `traced`.
    pub panorama: bool,
}

impl Camera {
    /// The camera as the path tracer takes it. A panorama has the camera's heading in the middle
    /// of the picture and the horizon level across it, whatever the camera's pitch and roll, and
    /// no depth of field; an orthographic camera has none either.
    pub fn traced(&self) -> Camera {
        let mut c = self.clone();
        if c.panorama {
            (c.forward, c.right, c.up) = level_basis(c.forward, c.right, c.up);
        }
        if c.panorama || c.orthographic {
            c.aperture = 0.0;
        }
        c
    }
}

#[derive(Clone)]
pub struct Lighting {
    pub sun_direction: Vec3,
    pub sun_cos_radius: f64,
    pub sun_color: Vec3,
    pub sun_enabled: bool,
    pub sun_disk: bool,
    pub sky_mode: u32, // 0 uniform, 1 atmosphere, 2 hdr
    pub sky_color: Vec3,
    pub rayleigh: Vec3,
    pub mie_color: Vec3,
    pub mie_density: f64,
    pub mie_g: f64,
    pub mie_extinction: f64,
    /// The sun as the atmosphere's scattering sees it (colour × intensity × sky gain).
    pub atmosphere_sun: Vec3,
    pub hdr_intensity: f64,
    pub hdr_rotation: f64,
    pub background: Option<Vec3>,
    pub ground: Option<Vec3>,
    pub horizon_fade: f64,
    pub fog_color: Vec3,
    pub fog_density: f64,
    pub fog_g: f64,
    /// World z of the ground plane. With the ground on, nothing below it is rendered.
    pub ground_height: f64,
    /// How the present pass shows radiance (exposure, tone curve): see `post`.
    pub display: (f64, u32),
}

pub struct Frame {
    pub camera: Camera,
    pub lighting: Lighting,
    pub max_bounces: u32,
    pub sampling: Sampling,
    pub shape: Shape,
    /// Motion blur: where the camera has got to when the shutter closes (`camera` is where it is
    /// when it opens). Each sample takes a moment in between. None: the camera stands still.
    pub camera_close: Option<Camera>,
    pub matte: Matte,
    /// Lines painted on the voxels' faces (`grid.*`); None when off, or with a shape other than cubes.
    pub grid: Option<GridLines>,
}

/// MagicaVoxel's Grid: lines on the faces where the world's voxel boundaries cross them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLines {
    /// Voxels from line to line, counted from the world's origin.
    pub spacing: u32,
    /// How wide a line is, in voxels.
    pub width: f64,
    pub color: Vec3,
}

fn grid_lines(s: &Snapshot) -> Option<GridLines> {
    (s.boolean("grid.enabled", false) && shape(s).mode == 0).then(|| GridLines {
        spacing: s.num("grid.spacing", 1.0).round().clamp(1.0, 256.0) as u32,
        width: s.num("grid.width", 0.06).clamp(0.02, 0.5),
        color: s.vec("grid.color", [0.03; 3]),
    })
}

/// What stands behind the picture.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Matte {
    /// Transparent where the camera sees only the sky or the background (`out.alpha`).
    pub alpha: bool,
    /// The ground is transparent too, but for the shadows on it (`ground.shadowCatcher`, with the
    /// ground and `alpha` on).
    pub shadow_catcher: bool,
}

pub fn matte(s: &Snapshot) -> Matte {
    let alpha = s.boolean("out.alpha", false);
    Matte { alpha, shadow_catcher: alpha && s.boolean("ground.enabled", true) && s.boolean("ground.shadowCatcher", false) }
}

/// The render passes (`out.passes`: their names, with commas between), in the order they are shown.
pub const PASSES: [&str; 5] = ["depth", "normal", "albedo", "material", "object"];

/// The passes asked for, each once, in the order of PASSES; names that aren't one are left out.
pub fn passes(s: &Snapshot) -> Vec<&'static str> {
    let text = s.string("out.passes", "");
    PASSES.into_iter().filter(|p| text.split(',').any(|t| t.trim() == *p)).collect()
}

/// The shapes voxels can be rendered as (`shape.mode`), in the order of SHAPE in shapes.wgsl.
pub const SHAPES: [&str; 7] = ["cube", "round", "sphere", "cylinder", "lego", "marching", "clay"];

/// The shapes made from a voxel and its neighbours, which need near.wgsl's pass first.
pub const NEAR_SHAPES: [&str; 2] = ["marching", "clay"];

/// What the voxels are rendered as.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Shape {
    /// Index into SHAPES; 0 is cubes.
    pub mode: usize,
    /// Round: the radius of the edges in voxels, up to 0.5 (a sphere).
    pub radius: f64,
}

fn shape(s: &Snapshot) -> Shape {
    let name = s.string("shape.mode", "cube");
    let mode = SHAPES.iter().position(|n| *n == name).unwrap_or(0);
    let radius = s.num("shape.round", 0.5).clamp(0.0, 1.0) * 0.5;
    // Too little rounding to see: plain cubes.
    if SHAPES[mode] == "round" && radius < 0.005 {
        return Shape::default();
    }
    Shape { mode, radius }
}

#[derive(Clone)]
pub struct Post {
    pub exposure: f64,
    pub tonemap: u32,
    pub gamma: f64,
    pub vignette: f64,
    pub bloom_mix: f64,
    pub bloom_scale: f64,
    pub bloom_aspect: f64,
    pub bloom_threshold: f64,
    /// Denoiser strength; 0 = off.
    pub denoise: f64,
    pub look: Look,
}

/// The stylised looks and finishing touches, all applied after tracing (look.rs has their order).
/// None, or 0, is off. Sizes are in pixels of the full-size output.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// Pixels being rendered per pixel of the output (`out.previewScale`), which the sizes go by.
    pub scale: f64,
    /// The frame being rendered: the film grain's seed.
    pub frame: i32,
    pub toon: Option<Toon>,
    /// White balance: what each channel of the light is multiplied by.
    pub balance: Option<Vec3>,
    /// -0.5 (barrel) to 0.5 (pincushion).
    pub distortion: f64,
    /// How far red and blue are apart from green at the picture's corners.
    pub chromatic: f64,
    pub outline: Option<Outline>,
    pub lut: Option<(std::sync::Arc<crate::lut::Lut>, f64)>,
    pub pixel: Option<PixelArt>,
    /// Film grain: how strong, 0-1, and how big.
    pub grain: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toon {
    pub bands: u32,
    pub softness: f64,
}

/// Ink lines: which edges get one, how wide, and in what (linear) colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f64,
    pub color: Vec3,
    pub objects: bool,
    pub depth: bool,
    pub creases: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PixelArt {
    pub size: f64,
    pub dither: f64,
    /// The colours to snap to; none leaves the blocks their average.
    pub colours: Vec<[u8; 3]>,
}

fn look(s: &Snapshot) -> Look {
    let unit = |v: f64| v.clamp(0.0, 1.0);
    let outline = Outline {
        width: s.num("outline.width", 1.5).clamp(0.5, 8.0),
        color: s.vec("outline.color", [0.0; 3]),
        objects: s.boolean("outline.objects", true),
        depth: s.boolean("outline.depth", true),
        creases: s.boolean("outline.creases", false),
    };
    let grain = unit(s.num("post.grain", 0.0));
    let strength = unit(s.num("post.lutStrength", 1.0));
    Look {
        scale: s.num("out.previewScale", 0.5).max(1e-3),
        frame: s.num("anim.frame", 0.0) as i32,
        toon: s.boolean("toon.enabled", false).then(|| Toon { bands: s.num("toon.bands", 3.0).round().clamp(2.0, 8.0) as u32, softness: unit(s.num("toon.softness", 0.1)) }),
        balance: white_balance(s.num("post.temperature", 0.0).clamp(-1.0, 1.0), s.num("post.tint", 0.0).clamp(-1.0, 1.0)),
        distortion: s.num("post.distortion", 0.0).clamp(-0.5, 0.5),
        chromatic: s.num("post.chromatic", 0.0).clamp(0.0, 8.0),
        outline: (s.boolean("outline.enabled", false) && (outline.objects || outline.depth || outline.creases)).then_some(outline),
        lut: if strength > 0.0 { crate::lut::cached(&s.string("post.lut", "")).map(|l| (l, strength)) } else { None },
        pixel: s.boolean("pixel.enabled", false).then(|| PixelArt { size: s.num("pixel.size", 4.0).round().clamp(1.0, 32.0), dither: unit(s.num("pixel.dither", 0.5)), colours: crate::palettes::chosen(s) }),
        grain: (grain > 0.0).then(|| (grain, s.num("post.grainSize", 1.0).clamp(1.0, 4.0))),
    }
}

/// What each channel is multiplied by for a temperature (-1 cooler to 1 warmer) and a tint (-1
/// greener to 1 more magenta): grey keeps its luminance.
fn white_balance(temperature: f64, tint: f64) -> Option<Vec3> {
    if temperature == 0.0 && tint == 0.0 {
        return None;
    }
    let g = [0.45 * temperature + 0.2 * tint, 0.05 * temperature - 0.3 * tint, -0.7 * temperature + 0.2 * tint].map(f64::exp2);
    let l = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
    Some(g.map(|v| v / l))
}

fn rad(d: f64) -> f64 {
    d * std::f64::consts::PI / 180.0
}
fn norm(v: Vec3) -> Vec3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let l = if l == 0.0 { 1.0 } else { l };
    [v[0] / l, v[1] / l, v[2] / l]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn scale(v: Vec3, k: f64) -> Vec3 {
    [v[0] * k, v[1] * k, v[2] * k]
}
/// Turn the camera's right and up vectors about its forward axis by `roll` degrees: positive
/// turns the picture counter-clockwise, as a positive Roll in MagicaVoxel's camera panel does
/// (checked side by side in MagicaVoxel 0.99.7; the file stores the panel's value with the sign
/// flipped, like yaw: see vox_settings).
pub fn roll_basis(right: Vec3, up: Vec3, roll: f64) -> (Vec3, Vec3) {
    if roll == 0.0 {
        return (right, up);
    }
    let (s, c) = rad(roll).sin_cos();
    ([0, 1, 2].map(|i| right[i] * c - up[i] * s), [0, 1, 2].map(|i| up[i] * c + right[i] * s))
}

/// The aperture's sides (`cam.blades`): 3 to 12, or 0 for round, which 1 and 2 are too.
fn blades(s: &Snapshot) -> u32 {
    let n = s.num("cam.blades", 0.0).round();
    if n >= 3.0 { n.min(12.0) as u32 } else { 0 }
}

/// A panorama's axes (`Camera::traced`). Straight down (or up), the heading is where the top (or
/// bottom) of the ordinary picture points.
fn level_basis(forward: Vec3, right: Vec3, up: Vec3) -> (Vec3, Vec3, Vec3) {
    let mut f = [forward[0], forward[1], 0.0];
    if f[0].hypot(f[1]) < 1e-6 {
        let top = if forward[2] < 0.0 { up } else { scale(up, -1.0) };
        f = [top[0], top[1], 0.0];
    }
    if f[0].hypot(f[1]) < 1e-6 {
        f = [-right[1], right[0], 0.0];
    }
    let f = norm(f);
    ([f[0], f[1], 0.0], [f[1], -f[0], 0.0], [0.0, 0.0, 1.0])
}

pub fn orbit_direction(yaw: f64, pitch: f64) -> Vec3 {
    let (y, p) = (rad(yaw), rad(pitch));
    [p.cos() * y.cos(), p.cos() * y.sin(), p.sin()]
}

/// The setting that fixes the ground's height (world z) for the scene: Magic Mirror keeps its
/// ground where the scene opened, so a model moved down sinks into it instead of taking it along.
/// Absent (every scene whose ground is where it always was), the ground is at `lowest`, the
/// scene's lowest voxel over the animation.
pub const GROUND_HEIGHT: &str = "ground.height";

/// The ground's height: the `ground.height` setting if there is one, else `lowest` (the scene's
/// lowest voxel over the animation, the grid's floor).
pub fn ground_height(s: &Snapshot, lowest: f64) -> f64 {
    s.0.get(GROUND_HEIGHT).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).unwrap_or(lowest)
}

/// The renderer's inputs for settings `s`. `lowest` is the scene's lowest voxel over the
/// animation (the grid's floor), where the ground goes unless `ground.height` says otherwise
/// (see `ground_height`). With the ground on, the path tracer leaves out every voxel below it.
pub fn frame(s: &Snapshot, lowest: f64) -> Frame {
    let ground_height = ground_height(s, lowest);
    let target = s.vec("cam.target", [0.0; 3]);
    let dist = s.num("cam.distance", 100.0);
    let back = orbit_direction(s.num("cam.yaw", -135.0), s.num("cam.pitch", 30.0));
    let position = [target[0] + back[0] * dist, target[1] + back[1] * dist, target[2] + back[2] * dist];
    let forward = scale(back, -1.0);
    let mut right = cross(forward, [0.0, 0.0, 1.0]);
    if right[0].hypot(right[1]).hypot(right[2]) < 1e-6 {
        right = [1.0, 0.0, 0.0];
    }
    let right = norm(right);
    let up = norm(cross(right, forward));
    let (right, up) = roll_basis(right, up, s.num("cam.roll", 0.0));
    let projection = s.string("cam.projection", "pers");
    let ortho = projection == "orth";
    let panorama = projection == "pano";
    let focus = live_focus(s);
    let bg = s.string("bg.mode", "sky");
    let sky = match s.string("sky.mode", "uniform").as_str() {
        "uniform" => 0,
        "hdr" => 2,
        _ => 1,
    };
    Frame {
        camera: Camera {
            position,
            forward,
            right,
            up,
            scale: if ortho { s.num("cam.orthoSize", 100.0) / 2.0 } else { (rad(s.num("cam.fov", 45.0)) / 2.0).tan() },
            orthographic: ortho,
            aperture: live_aperture(s),
            focus_distance: if focus > 0.0 { focus } else { dist },
            blades: blades(s),
            blade_rotation: s.num("cam.bladeRotation", 0.0),
            panorama,
        },
        lighting: Lighting {
            // Sun yaw is in MagicaVoxel units; its 0 is our -90° (src/render/params.ts SUN_YAW_OFFSET).
            sun_direction: orbit_direction(s.num("sun.yaw", 50.0) - 90.0, s.num("sun.pitch", 50.0)),
            sun_cos_radius: (rad(s.num("sun.size", 3.0).max(0.01)) / 2.0).cos(),
            sun_color: mul(scale(s.vec("sun.color", [1.0; 3]), s.num("sun.intensity", 0.7)), sun_strength(s)),
            sun_enabled: s.boolean("sun.enabled", true),
            sun_disk: s.boolean("sun.disk", false),
            sky_mode: sky,
            sky_color: scale(s.vec("sky.color", [1.0; 3]), s.num("sky.intensity", 0.6) * UNIFORM_SKY),
            atmosphere_sun: scale(
                s.vec("sun.color", [1.0; 3]),
                if s.boolean("sun.enabled", true) && s.num("sun.pitch", 50.0) >= 0.0 { s.num("sun.intensity", 0.7) * s.num("atm.intensity", 1.0) * ATM_SKY } else { 0.0 },
            ),
            rayleigh: scale(s.vec("atm.rayleighColor", [0.176, 0.408, 1.0]), rayleigh_depth(s.num("atm.rayleighDensity", 0.4))),
            mie_color: s.vec("atm.mieColor", [1.0; 3]),
            mie_density: mie_depth(s.num("atm.mieDensity", 0.4)),
            mie_g: s.num("atm.mieG", 0.85),
            mie_extinction: ATM_MIE_EXTINCTION,
            hdr_intensity: s.num("hdr.intensity", 1.0),
            hdr_rotation: rad(s.num("hdr.rotation", 0.0)),
            background: if bg == "color" { Some(s.vec("bg.color", [0.5; 3])) } else { None },
            ground: if s.boolean("ground.enabled", true) { Some(s.vec("ground.color", [0.078; 3])) } else { None },
            horizon_fade: s.num("ground.horizon", 1.0),
            fog_color: s.vec("fog.color", [1.0; 3]),
            // 0.001: src/render/params.ts FOG_SCALE.
            fog_density: s.num("fog.density", 0.0) * 0.001,
            fog_g: s.num("fog.g", 0.0),
            ground_height,
            display: { let p = post(s); (p.exposure, p.tonemap) },
        },
        shape: shape(s),
        camera_close: None,
        matte: matte(s),
        grid: grid_lines(s),
        max_bounces: (s.num("rt.diffuse", 2.0) + s.num("rt.specular", 5.0) + s.num("rt.scatter", 5.0) + 2.0) as u32,
        sampling: Sampling {
            diffuse: s.num("rt.diffuse", 2.0),
            specular: s.num("rt.specular", 5.0),
            scatter: s.num("rt.scatter", 5.0),
            energy: s.num("rt.energy", 3.0),
            clamp: s.num("rt.clamp", 0.0).max(0.0),
            flags: [
                s.boolean("rt.stochastic", true),
                s.boolean("rt.misReflect", false),
                s.boolean("rt.misScatter", false),
                s.boolean("rt.pixelated", false),
                s.boolean("rt.antiAliasing", true),
                s.boolean("rt.shadow", true),
                s.boolean("rt.trShadow", false),
            ]
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, on)| if *on { a | (1 << i) } else { a }),
        },
    }
}

pub fn post(s: &Snapshot) -> Post {
    Post {
        // 0.756: EV 0 matches MagicaVoxel (src/render/params.ts MV_EXPOSURE).
        exposure: 2f64.powf(s.num("post.exposure", 0.0)) * 0.756,
        tonemap: match s.string("post.tonemap", "aces").as_str() {
            "none" => 0,
            "reinhard" => 2,
            _ => 1,
        },
        gamma: s.num("post.gamma", 2.2),
        vignette: s.num("post.vignette", 0.0),
        bloom_mix: s.num("bloom.mix", 0.0),
        bloom_scale: s.num("bloom.scale", 0.4),
        bloom_aspect: s.num("bloom.aspect", 0.5),
        bloom_threshold: s.num("bloom.threshold", 0.0),
        denoise: if s.boolean("dn.enabled", true) { s.num("dn.strength", 1.0) } else { 0.0 },
        look: look(s),
    }
}

/// The background colour (`bg.color`) as the picture shows it, 0-255: what backgroundRadiance in
/// pathtrace.wgsl and the present pass make of it.
pub fn background_shown(s: &Snapshot) -> [u8; 3] {
    let p = post(s);
    s.vec("bg.color", [0.5; 3]).map(|c| {
        let v = match p.tonemap {
            1 => { let x = c * 0.6; (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14) }
            2 => c / (1.0 + c),
            _ => c,
        };
        (v.clamp(0.0, 1.0).powf(1.0 / p.gamma) * 255.0).round() as u8
    })
}

/// Output size for the resolution preset (the "viewport" preset falls back to 1920×1080).
pub fn output_size(s: &Snapshot) -> (u32, u32) {
    let preset = s.string("out.resolution", "1080x1920");
    let base = preset
        .split_once('x')
        .and_then(|(a, b)| Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?)))
        .unwrap_or((1920.0, 1080.0));
    let k = s.num("out.previewScale", 0.5);
    let r = |v: f64| ((v * k + 0.5).floor()).max(1.0) as u32; // Math.round
    (r(base.0), r(base.1))
}

/// Camera keyframes (the `cam.keys` setting, JSON). Mirrors src/anim/camera.ts: holds before
/// the first and after the last key; between keys position and angles move as the earlier key's
/// ease says ("smooth" by default; see `scene::ease`), distance and ortho size
/// geometrically, aperture and focus distance (optional per key) linearly into KEYED_APERTURE /
/// KEYED_FOCUS. Writes the result into the camera settings for `frame`.
pub fn apply_camera_keys(s: &mut Snapshot, frame: f64) {
    let keys: Vec<Value> = match s.0.get("cam.keys").and_then(|v| v.as_str()).and_then(|t| serde_json::from_str::<Value>(t).ok()) {
        Some(Value::Array(a)) => a,
        _ => return,
    };
    let mut keys: Vec<&Value> = keys.iter().filter(|k| k.get("frame").and_then(|f| f.as_f64()).is_some()).collect();
    if keys.is_empty() {
        return;
    }
    keys.sort_by(|a, b| a["frame"].as_f64().unwrap().partial_cmp(&b["frame"].as_f64().unwrap()).unwrap());
    let fr = |k: &Value| k["frame"].as_f64().unwrap();
    let (mut a, mut b) = (keys[0], keys[0]);
    if frame <= fr(keys[0]) {
    } else if frame >= fr(keys[keys.len() - 1]) {
        a = keys[keys.len() - 1];
        b = a;
    } else {
        for i in 0..keys.len() - 1 {
            if frame >= fr(keys[i]) && frame < fr(keys[i + 1]) {
                a = keys[i];
                b = keys[i + 1];
                break;
            }
        }
    }
    let mut t = if std::ptr::eq(a, b) { 0.0 } else { (frame - fr(a)) / (fr(b) - fr(a)) };
    t = crate::scene::ease(a.get("ease").and_then(|e| e.as_str()).unwrap_or("smooth"), t);
    let n = |k: &Value, f: &str| k.get(f).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let lerp = |x: f64, y: f64| x + (y - x) * t;
    let glerp = |x: f64, y: f64| (x.max(1e-3).ln() + (y.max(1e-3).ln() - x.max(1e-3).ln()) * t).exp();
    let tv = |k: &Value, i: usize| k.get("target").and_then(|v| v.get(i)).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let target: Vec<f64> = (0..3).map(|i| lerp(tv(a, i), tv(b, i))).collect();
    let yaw = lerp(n(a, "yaw"), n(b, "yaw"));
    let wrapped = (((yaw + 180.0) % 360.0) + 360.0) % 360.0 - 180.0;
    s.set("cam.target", serde_json::json!(target));
    s.set("cam.yaw", serde_json::json!(wrapped));
    s.set("cam.pitch", serde_json::json!(lerp(n(a, "pitch"), n(b, "pitch"))));
    s.set("cam.roll", serde_json::json!(lerp(n(a, "roll"), n(b, "roll"))));
    s.set("cam.distance", serde_json::json!(glerp(n(a, "distance"), n(b, "distance"))));
    s.set("cam.fov", serde_json::json!(lerp(n(a, "fov"), n(b, "fov"))));
    s.set("cam.orthoSize", serde_json::json!(glerp(n(a, "orthoSize"), n(b, "orthoSize"))));
    // Aperture and focus distance: optional on each key. While no key has one, the camera uses
    // the scene's setting (cam.aperture, cam.focus) as before and nothing is written. Once a key
    // has one, the result goes into KEYED_APERTURE / KEYED_FOCUS (never into the scene's own
    // settings, which are saved with the scene); a key without the value counts as having the
    // scene's setting, so mixing old and new keys is continuous. Both move with the same eased
    // `t` as the rest of the key.
    let has = |f: &str| keys.iter().any(|k| k.get(f).and_then(|v| v.as_f64()).is_some());
    let own = |k: &Value, f: &str, d: f64| k.get(f).and_then(|v| v.as_f64()).unwrap_or(d);
    if has("aperture") {
        let base = s.num("cam.aperture", 0.0);
        let ap = |k: &Value| own(k, "aperture", base).max(0.0);
        s.set(KEYED_APERTURE, serde_json::json!(lerp(ap(a), ap(b)).max(0.0)));
    } else {
        s.0.remove(KEYED_APERTURE);
    }
    if has("focus") {
        // Focus 0 is "on the target": a key's 0 stands for that key's own orbit distance, and the
        // distances are interpolated linearly (never the raw 0). Both ends 0 stays 0, so the
        // focus follows the interpolated orbit distance exactly.
        let base = s.num("cam.focus", 0.0);
        let (fa, fb) = (own(a, "focus", base), own(b, "focus", base));
        let at = |f: f64, k: &Value| if f > 0.0 { f } else { n(k, "distance").max(1e-3) };
        let v = if fa <= 0.0 && fb <= 0.0 { 0.0 } else { lerp(at(fa, a), at(fb, b)) };
        s.set(KEYED_FOCUS, serde_json::json!(v));
    } else {
        s.0.remove(KEYED_FOCUS);
    }
}

/// Motion blur (`mb.enabled`): how long the shutter is open, as a share of a frame, and how many
/// moments of it the moving objects are drawn at. None when off.
pub fn motion_blur(s: &Snapshot) -> Option<(f64, u32)> {
    let shutter = s.num("mb.shutter", 0.5).clamp(0.0, 1.0);
    (s.boolean("mb.enabled", false) && shutter > 0.0).then(|| (shutter, s.num("mb.steps", 4.0).round().clamp(1.0, 16.0) as u32))
}

/// The camera at times `from` and `to` (frames, fractions too) as its keys have it. The second
/// is None when it is the same: no keys, or none that move it in between.
pub fn camera_between(s: &Snapshot, from: f64, to: f64) -> (Camera, Option<Camera>) {
    let at = |t: f64| {
        let mut k = Snapshot(s.0.clone());
        apply_camera_keys(&mut k, t);
        frame(&k, 0.0).camera
    };
    let (open, close) = (at(from), at(to));
    let moved = open.traced() != close.traced();
    (open, moved.then_some(close))
}

/// When a shutter that opens at `frame` closes: `shutter` of a frame later, but never quite at
/// the next frame, where a key's Hold would already have jumped to the next key.
fn shutter_close(frame: f64, shutter: f64) -> f64 {
    frame + shutter.min(1.0 - 1e-6)
}

/// The camera over the whole shutter of `frame`, for the app's live view, which blurs the
/// camera's moves but not the objects': as `camera_between`, None with motion blur off.
pub fn camera_over_shutter(s: &Snapshot, frame: f64) -> Option<(Camera, Camera)> {
    let (shutter, _) = motion_blur(s)?;
    let (open, close) = camera_between(s, frame, shutter_close(frame, shutter));
    Some((open, close?))
}

/// One part of a frame's exposure.
pub struct Slice {
    /// The moment the objects and lights are drawn at (frames, a fraction): the slice's middle.
    pub time: f64,
    /// The camera from its start to its end (as in `Frame`).
    pub camera: Camera,
    pub camera_close: Option<Camera>,
    pub samples: u32,
}

/// A frame's `samples` shared out over the shutter: `mb.steps` equal slices of time, each with
/// its share. None with motion blur off. The camera's keys must be applied by the caller for the
/// frame itself as usual; each slice's camera comes from them again.
pub fn slices(s: &Snapshot, frame: f64, samples: u32) -> Option<Vec<Slice>> {
    let (shutter, steps) = motion_blur(s)?;
    let n = steps.min(samples.max(1));
    let at = |i: u32| shutter_close(frame, shutter * i as f64 / n as f64);
    let share = |i: u32| (samples as u64 * i as u64 / n as u64) as u32;
    Some(
        (0..n)
            .map(|i| {
                let (camera, camera_close) = camera_between(s, at(i), at(i + 1));
                Slice { time: (at(i) + at(i + 1)) / 2.0, camera, camera_close, samples: share(i + 1) - share(i) }
            })
            .collect(),
    )
}

/// Where `apply_camera_keys` puts the aperture and focus distance the camera keys give for the
/// frame, when any key has them (absent otherwise). Not saved: the scene's own `cam.aperture` and
/// `cam.focus` stay as they are, and keys without the values fall back to them.
pub const KEYED_APERTURE: &str = "cam.keyedAperture";
/// See KEYED_APERTURE. 0 = on the target, as `cam.focus`.
pub const KEYED_FOCUS: &str = "cam.keyedFocus";

/// The setting holding the aperture (`cam.aperture`) or focus (`cam.focus`) the camera uses now:
/// the keyed one while the camera keys set it, else the scene's own.
pub fn lens_key(s: &Snapshot, key: &str) -> &'static str {
    match key {
        "cam.aperture" if s.0.contains_key(KEYED_APERTURE) => KEYED_APERTURE,
        "cam.aperture" => "cam.aperture",
        _ if s.0.contains_key(KEYED_FOCUS) => KEYED_FOCUS,
        _ => "cam.focus",
    }
}

/// The aperture the camera uses now (keyed or the scene's).
pub fn live_aperture(s: &Snapshot) -> f64 {
    s.num(lens_key(s, "cam.aperture"), 0.0)
}

/// The focus distance the camera uses now, as set (0 = on the target).
pub fn live_focus(s: &Snapshot) -> f64 {
    s.num(lens_key(s, "cam.focus"), 0.0)
}

/// The focus distance the camera uses now, with 0 ("on the target") as the orbit distance.
pub fn focus_distance(s: &Snapshot) -> f64 {
    let f = live_focus(s);
    if f > 0.0 { f } else { s.num("cam.distance", 100.0) }
}

/// Take out the keyed aperture or focus when no camera key has it any more (keys deleted or
/// undone): the camera goes back to the scene's own setting. `apply_camera_keys` does this
/// itself while there are keys; with none it leaves the camera as it is (a still render of the
/// live camera clears the keys), so call this after changing the keys.
pub fn forget_unkeyed_lens(s: &mut Snapshot) {
    let keys: Vec<Value> = s.0.get("cam.keys").and_then(|v| v.as_str()).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
    for (field, key) in [("aperture", KEYED_APERTURE), ("focus", KEYED_FOCUS)] {
        if !keys.iter().any(|k| k.get("frame").and_then(|f| f.as_f64()).is_some() && k.get(field).and_then(|v| v.as_f64()).is_some()) {
            s.0.remove(key);
        }
    }
}

// Mirrors src/render/params.ts (UNIFORM_SKY, SUN_UNIFORM and the ATM_* constants; see there).
const UNIFORM_SKY: f64 = 0.6 / 0.756;
const SUN_UNIFORM: f64 = std::f64::consts::PI / UNIFORM_SKY;
const ATM_RAYLEIGH: f64 = 1.303;
const ATM_RAYLEIGH_POWER: f64 = 2.5;
const ATM_MIE: f64 = 0.0616;
const ATM_MIE_POWER: f64 = 2.0;
const ATM_MIE_EXTINCTION: f64 = 1.76;
const ATM_HORIZON: f64 = 0.00086;
const ATM_SUN: f64 = 7.85;
const ATM_SKY: f64 = 9.05;
fn rayleigh_depth(density: f64) -> f64 { ATM_RAYLEIGH * density.max(0.0).powf(ATM_RAYLEIGH_POWER) }
fn mie_depth(density: f64) -> f64 { ATM_MIE * density.max(0.0).powf(ATM_MIE_POWER) }

/// The sun's irradiance per unit of its colour × intensity (mirrors sunStrength in
/// src/render/params.ts): through the atmosphere a low sun is dimmer and redder.
fn sun_strength(s: &Snapshot) -> Vec3 {
    let mode = s.string("sky.mode", "uniform");
    if mode == "uniform" {
        return [SUN_UNIFORM; 3];
    }
    if mode != "atmosphere" {
        return [std::f64::consts::PI; 3];
    }
    // Below the horizon MagicaVoxel has no sun at all (its render is black, sky included).
    if s.num("sun.pitch", 50.0) < 0.0 {
        return [0.0; 3];
    }
    let air = 1.0 / (rad(s.num("sun.pitch", 50.0)).sin().max(0.0) + ATM_HORIZON);
    let ray = s.vec("atm.rayleighColor", [0.176, 0.408, 1.0]);
    let mie = s.vec("atm.mieColor", [1.0; 3]);
    let rd = s.num("atm.rayleighDensity", 0.4);
    let md = s.num("atm.mieDensity", 0.4);
    let f = |i: usize| ATM_SUN * (-(ray[i] * rayleigh_depth(rd) + mie[i] * mie_depth(md) * ATM_MIE_EXTINCTION) * air).exp();
    [f(0), f(1), f(2)]
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// MagicaVoxel's sampling settings (Bounce and Sample); flags as in FLAG_* in the path tracer.
#[derive(Clone, Copy, Debug)]
pub struct Sampling {
    pub diffuse: f64,
    pub specular: f64,
    pub scatter: f64,
    pub energy: f64,
    /// The most luminance one sample may bring by indirect light (`rt.clamp`); 0 = no limit.
    pub clamp: f64,
    pub flags: u32,
}
