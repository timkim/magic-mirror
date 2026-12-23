//! Every setting, with its label, default and range: the native twin of the settings declared
//! by the web app's features (src/features/core.ts), with the same keys, so snapshots move freely
//! between the two and the render farm.

use crate::theme;
use eframe::egui;
use magic_prism::settings::Snapshot;
use serde_json::{json, Value};

pub enum Kind {
    Num { min: f64, max: f64, step: f64 },
    Bool,
    Select(&'static [(&'static str, &'static str)]),
    Color,
    Vec3 { step: f64 },
    /// An output size, "WxH": the presets as quick picks, or any width and height (units.rs).
    Size(&'static [(&'static str, &'static str)]),
    /// Any of these, each with its own checkbox: the text holds the names that are on, with
    /// commas between.
    Set(&'static [(&'static str, &'static str)]),
    /// Pixel art's palette: the scene's own colours, a built-in palette or an imported one. The
    /// colours go into `pixel.colors` beside the name, for the farm.
    Palette,
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub default: fn() -> Value,
    pub help: &'static str,
    /// False for settings applied after tracing (exposure, bloom...): no need to start over.
    pub resets: bool,
    /// Shown only when this returns true.
    pub when: Option<fn(&Snapshot) -> bool>,
}

pub struct Group {
    pub title: &'static str,
    pub fields: &'static [Field],
}

const fn num(key: &'static str, label: &'static str, default: fn() -> Value, min: f64, max: f64, step: f64, help: &'static str) -> Field {
    Field { key, label, kind: Kind::Num { min, max, step }, default, help, resets: true, when: None }
}
const fn flag(key: &'static str, label: &'static str, default: fn() -> Value, help: &'static str) -> Field {
    Field { key, label, kind: Kind::Bool, default, help, resets: true, when: None }
}
const fn post(mut f: Field) -> Field {
    f.resets = false;
    f
}
const fn when(mut f: Field, w: fn(&Snapshot) -> bool) -> Field {
    f.when = Some(w);
    f
}

fn atmosphere(s: &Snapshot) -> bool {
    s.string("sky.mode", "uniform") == "atmosphere"
}
fn hdr(s: &Snapshot) -> bool {
    s.string("sky.mode", "uniform") == "hdr"
}
fn not_hdr(s: &Snapshot) -> bool {
    !hdr(s)
}
fn pers(s: &Snapshot) -> bool {
    s.string("cam.projection", "pers") == "pers"
}
fn orth(s: &Snapshot) -> bool {
    s.string("cam.projection", "pers") == "orth"
}
fn not_orth(s: &Snapshot) -> bool {
    !orth(s)
}
fn bladed(s: &Snapshot) -> bool {
    s.num("cam.blades", 0.0) >= 3.0
}
fn motion_blur(s: &Snapshot) -> bool {
    s.boolean("mb.enabled", false)
}
fn bg_colour(s: &Snapshot) -> bool {
    s.string("bg.mode", "sky") == "color"
}
fn round_shape(s: &Snapshot) -> bool {
    s.string("shape.mode", "cube") == "round"
}
fn can_catch_shadows(s: &Snapshot) -> bool {
    s.boolean("out.alpha", false) && s.boolean("ground.enabled", true)
}
fn bloom_on(s: &Snapshot) -> bool {
    s.num("bloom.mix", 0.0) > 0.0
}
fn grid_on(s: &Snapshot) -> bool {
    s.boolean("grid.enabled", false)
}
fn outline_on(s: &Snapshot) -> bool {
    s.boolean("outline.enabled", false)
}
fn toon_on(s: &Snapshot) -> bool {
    s.boolean("toon.enabled", false)
}
fn pixel_on(s: &Snapshot) -> bool {
    s.boolean("pixel.enabled", false)
}
fn grain_on(s: &Snapshot) -> bool {
    s.num("post.grain", 0.0) > 0.0
}
fn graded(s: &Snapshot) -> bool {
    !s.string("post.lut", "").is_empty()
}

pub static SUN: Group = Group {
    title: "Sun",
    fields: &[
        flag("sun.enabled", "Sun", || json!(true), ""),
        num("sun.intensity", "Intensity", || json!(0.7), 0.0, 10.0, 0.01, ""),
        Field { key: "sun.color", label: "Colour", kind: Kind::Color, default: || json!([1.0, 1.0, 1.0]), help: "", resets: true, when: None },
        num("sun.yaw", "Yaw", || json!(50.0), -180.0, 180.0, 0.5, "MagicaVoxel's sun angle: 0 faces the front"),
        num("sun.pitch", "Pitch", || json!(50.0), -90.0, 90.0, 0.5, "Height above the horizon"),
        num("sun.size", "Size", || json!(3.0), 0.0, 30.0, 0.1, "Angular diameter in degrees; larger = softer shadows"),
        flag("sun.disk", "Disk", || json!(false), "Show the sun in the sky"),
    ],
};

pub static SKY: Group = Group {
    title: "Sky",
    fields: &[
        Field { key: "sky.mode", label: "Sky", kind: Kind::Select(&[("uniform", "Uniform"), ("atmosphere", "Atmosphere"), ("hdr", "HDR image")]), default: || json!("uniform"), help: "", resets: true, when: None },
        when(num("sky.intensity", "Intensity", || json!(0.6), 0.0, 10.0, 0.01, ""), not_hdr),
        when(Field { key: "sky.color", label: "Colour", kind: Kind::Color, default: || json!([1.0, 1.0, 1.0]), help: "", resets: true, when: None }, not_hdr),
        when(num("atm.intensity", "Brightness", || json!(1.0), 0.0, 10.0, 0.01, ""), atmosphere),
        when(num("atm.rayleighDensity", "Rayleigh", || json!(0.4), 0.0, 2.0, 0.01, "Blue sky scattering"), atmosphere),
        when(Field { key: "atm.rayleighColor", label: "Rayleigh colour", kind: Kind::Color, default: || json!([0.176, 0.408, 1.0]), help: "", resets: true, when: None }, atmosphere),
        when(num("atm.mieDensity", "Haze", || json!(0.4), 0.0, 2.0, 0.01, "Mie scattering"), atmosphere),
        when(Field { key: "atm.mieColor", label: "Mie colour", kind: Kind::Color, default: || json!([1.0, 1.0, 1.0]), help: "Colour of the haze and of the glow around the sun", resets: true, when: None }, atmosphere),
        when(num("atm.mieG", "Glow size", || json!(0.85), 0.0, 0.99, 0.01, "Higher = tighter glow around the sun"), atmosphere),
        when(num("hdr.intensity", "HDR intensity", || json!(1.0), 0.0, 10.0, 0.01, ""), hdr),
        when(num("hdr.rotation", "HDR rotation", || json!(0.0), -180.0, 180.0, 0.5, ""), hdr),
    ],
};

pub static GROUND: Group = Group {
    title: "Ground and fog",
    fields: &[
        Field { key: "bg.mode", label: "Background", kind: Kind::Select(&[("sky", "Sky"), ("color", "Colour")]), default: || json!("sky"), help: "", resets: true, when: None },
        when(Field { key: "bg.color", label: "Background colour", kind: Kind::Color, default: || json!([0.5, 0.5, 0.5]), help: "", resets: true, when: None }, bg_colour),
        flag("ground.enabled", "Ground", || json!(true), "The ground plane, at the height the scene opened with. Nothing below it is rendered; switched off, all of it is"),
        Field { key: "ground.color", label: "Ground colour", kind: Kind::Color, default: || json!([0.078, 0.078, 0.078]), help: "", resets: true, when: None },
        num("ground.horizon", "Horizon fade", || json!(1.0), 0.0, 20.0, 0.05, "1 = like MagicaVoxel, 0 = off"),
        num("fog.density", "Fog", || json!(0.0), 0.0, 1.0, 0.005, ""),
        Field { key: "fog.color", label: "Fog colour", kind: Kind::Color, default: || json!([1.0, 1.0, 1.0]), help: "", resets: true, when: None },
        num("fog.g", "Fog glow", || json!(0.0), -0.9, 0.9, 0.01, "Positive scatters light forwards"),
    ],
};

pub static SHAPE: Group = Group {
    title: "Shape",
    fields: &[
        Field {
            key: "shape.mode",
            label: "Shape",
            kind: Kind::Select(&[("cube", "Cube"), ("round", "Round"), ("sphere", "Sphere"), ("cylinder", "Cylinder"), ("lego", "Lego"), ("marching", "Marching cubes"), ("clay", "Clay")]),
            default: || json!("cube"),
            help: "What each voxel is rendered as, with any material. The Model view always shows cubes",
            resets: true,
            when: None,
        },
        when(num("shape.round", "Round amount", || json!(0.5), 0.0, 1.0, 0.01, "0 = cube, 1 = sphere"), round_shape),
    ],
};

// The Style section: each group is its switch, and its settings once it is on.
pub static GRID: Group = Group {
    title: "Grid lines",
    fields: &[
        flag("grid.enabled", "Grid lines", || json!(false), "Lines painted along the voxels' edges, like MagicaVoxel's Grid. Lit and shadowed like the rest. Cubes only: other shapes (Shape) don't show them"),
        when(num("grid.spacing", "Every", || json!(1.0), 1.0, 256.0, 1.0, "Voxels from one line to the next: 1 = round every voxel"), grid_on),
        when(num("grid.width", "Line width", || json!(0.06), 0.02, 0.5, 0.01, "In voxels"), grid_on),
        when(Field { key: "grid.color", label: "Line colour", kind: Kind::Color, default: || json!([0.03, 0.03, 0.03]), help: "", resets: true, when: None }, grid_on),
    ],
};

pub static OUTLINE: Group = Group {
    title: "Outlines",
    fields: &[
        post(flag("outline.enabled", "Outlines", || json!(false), "Ink lines round things, as in a drawing. With Toon shading: the cel look")),
        post(when(num("outline.width", "Ink width", || json!(1.5), 0.5, 8.0, 0.1, "In pixels of the full-size picture"), outline_on)),
        post(when(Field { key: "outline.color", label: "Ink colour", kind: Kind::Color, default: || json!([0.0, 0.0, 0.0]), help: "", resets: true, when: None }, outline_on)),
        post(when(flag("outline.objects", "Between objects", || json!(true), "A line where one object (or group) meets another or the ground, touching or not"), outline_on)),
        post(when(flag("outline.depth", "At depth jumps", || json!(true), "A line where something stands two voxels or more in front of what is behind it"), outline_on)),
        post(when(flag("outline.creases", "At corners", || json!(false), "A line along every edge where a surface turns sharply"), outline_on)),
    ],
};

pub static TOON: Group = Group {
    title: "Toon shading",
    fields: &[
        post(flag("toon.enabled", "Toon shading", || json!(false), "Light in a few flat steps instead of smoothly. Metal, glass and glowing voxels stay as they are")),
        post(when(num("toon.bands", "Steps", || json!(3.0), 2.0, 8.0, 1.0, "How many brightnesses there are from dark to fully lit. Exposure moves things from one to the next"), toon_on)),
        post(when(num("toon.softness", "Softness", || json!(0.1), 0.0, 1.0, 0.01, "How gradually one step goes over into the next: 0 = a hard edge"), toon_on)),
    ],
};

pub static PIXEL: Group = Group {
    title: "Pixel art",
    fields: &[
        post(flag("pixel.enabled", "Pixel art", || json!(false), "The picture in big square pixels of a few colours")),
        post(when(num("pixel.size", "Block size", || json!(4.0), 1.0, 32.0, 1.0, "Pixels of the full-size picture to a block"), pixel_on)),
        post(when(Field { key: "pixel.palette", label: "Palette", kind: Kind::Palette, default: || json!("scene"), help: "The only colours the picture may have. Scene colours: those the scene's voxels use (the 64 most different at most)", resets: true, when: None }, pixel_on)),
        post(when(num("pixel.dither", "Dither", || json!(0.5), 0.0, 1.0, 0.01, "Mixes two colours in a chequered pattern where the picture's is between them: 0 = never"), pixel_on)),
    ],
};

// Bounces, MIS-Reflect, MIS-Scatter and TR-Shadow are the app's own preferences (prefs.rs
// SAMPLING_*): these defaults are what a fresh install starts with, on purpose not the renderer
// crate's fallbacks (2 / 5 / 5, switches off), and no file changes them.
pub static BOUNCE: Group = Group {
    title: "Bounce",
    fields: &[
        num("rt.diffuse", "Diffuse", || json!(10.0), 0.0, 16.0, 1.0, "Bounces off matte surfaces"),
        num("rt.specular", "Specular", || json!(10.0), 0.0, 32.0, 1.0, "Reflections, and passes through glass"),
        num("rt.scatter", "Scatter", || json!(10.0), 0.0, 32.0, 1.0, "Scattering in fog, clouds and media"),
        num("rt.energy", "Energy", || json!(3.0), 0.0, 64.0, 0.5, "Cap on indirect light per sample (0 = none)"),
        num("rt.clamp", "Clamp", || json!(0.0), 0.0, 64.0, 0.1, "Takes out bright specks: the most brightness one sample may bring by bounced light (0 = off). Try 4, most of all with Energy at 0 or raised; lower is cleaner and a little darker"),
    ],
};

pub static SAMPLE: Group = Group {
    title: "Sample",
    fields: &[
        flag("rt.misReflect", "MIS-Reflect", || json!(true), "Less noise in sun highlights on rough metal and glossy coats"),
        flag("rt.misScatter", "MIS-Scatter", || json!(true), "Fog and media also find the sun by scattering"),
        flag("rt.trShadow", "TR-Shadow", || json!(true), "Sunlight passes through glass, tinted"),
        flag("rt.stochastic", "Stochastic", || json!(true), "Random positions inside each pixel; off uses an even pattern"),
        flag("rt.shadow", "Shadow", || json!(true), "The sun casts shadows"),
        flag("rt.antiAliasing", "Anti-aliasing", || json!(true), "Smooth edges"),
        flag("rt.pixelated", "Pixelated", || json!(false), "Light each voxel face once"),
    ],
};

pub static CAMERA: Group = Group {
    title: "Camera",
    fields: &[
        Field { key: "cam.projection", label: "Projection", kind: Kind::Select(&[("pers", "Perspective"), ("orth", "Orthographic"), ("pano", "Panorama")]), default: || json!("pers"), help: "Panorama is everything around the camera (360° x 180°, horizon level); a size twice as wide as tall suits it. The Model view shows it as Perspective", resets: true, when: None },
        Field { key: "cam.target", label: "Target", kind: Kind::Vec3 { step: 0.5 }, default: || json!([0.0, 0.0, 0.0]), help: "", resets: true, when: None },
        num("cam.yaw", "Yaw", || json!(-135.0), -180.0, 180.0, 0.5, ""),
        num("cam.pitch", "Pitch", || json!(30.0), -89.0, 89.0, 0.5, ""),
        num("cam.roll", "Roll", || json!(0.0), -180.0, 180.0, 0.5, "Tilts the picture; positive is counter-clockwise, as in MagicaVoxel"),
        when(num("cam.distance", "Distance", || json!(100.0), 1.0, 50000.0, 1.0, ""), not_orth),
        when(num("cam.fov", "Field of view", || json!(45.0), 5.0, 120.0, 0.5, "Vertical, degrees"), pers),
        when(num("cam.orthoSize", "Zoom", || json!(100.0), 1.0, 20000.0, 1.0, "Height of the view, in voxels"), orth),
        num("cam.aperture", "Aperture", || json!(0.0), 0.0, 10.0, 0.05, "Depth of field; 0 = everything sharp"),
        num("cam.focus", "Focus distance", || json!(0.0), 0.0, 5000.0, 1.0, "0 = the target"),
        Field {
            key: "cam.blades",
            label: "Bokeh shape",
            kind: Kind::Select(&[("0", "Round"), ("3", "3 sides"), ("4", "4 sides"), ("5", "5 sides"), ("6", "6 sides"), ("7", "7 sides"), ("8", "8 sides"), ("9", "9 sides"), ("10", "10 sides"), ("11", "11 sides"), ("12", "12 sides")]),
            default: || json!(0),
            help: "The shape out-of-focus lights spread into, with Aperture above 0: round, or as many sides as the lens has blades",
            resets: true,
            when: None,
        },
        when(num("cam.bladeRotation", "Bokeh turn", || json!(0.0), -180.0, 180.0, 0.5, "Turns the shape, in degrees; 0 has a corner at the top"), bladed),
    ],
};

pub static MOTION: Group = Group {
    title: "Motion blur",
    fields: &[
        flag("mb.enabled", "Motion blur", || json!(false), "Keyed camera moves and moving objects smear in saved images, animations and farm renders. The Render view shows the camera's part of it, at rest on a frame"),
        when(num("mb.shutter", "Shutter", || json!(0.5), 0.0, 1.0, 0.01, "How much of each frame the shutter is open for, from the frame on: longer smears more. 0.5 is a film camera's"), motion_blur),
        when(num("mb.steps", "Steps", || json!(4.0), 1.0, 16.0, 1.0, "Moments of the shutter that moving objects are drawn at: more is smoother and slower. The camera is always smooth"), motion_blur),
    ],
};

pub static OUTPUT: Group = Group {
    title: "Output",
    fields: &[
        Field {
            key: "out.resolution",
            label: "Size",
            kind: Kind::Size(&[("1080x1920", "1080 × 1920 portrait"), ("1920x1080", "1920 × 1080"), ("1080x1080", "1080 × 1080"), ("1080x1350", "1080 × 1350"), ("2160x3840", "2160 × 3840 portrait"), ("3840x2160", "3840 × 2160")]),
            default: || json!("1080x1920"),
            help: "",
            resets: true,
            when: None,
        },
        Field { key: "out.previewScale", label: "Preview", kind: Kind::Select(&[("0.25", "25%"), ("0.5", "50%"), ("1", "100%")]), default: || json!(0.5), help: "Render at a fraction of the size while working", resets: true, when: None },
        Field { key: "rt.maxSamples", label: "Stop at", kind: Kind::Num { min: 1.0, max: 65536.0, step: 1.0 }, default: || json!(1024), help: "Samples per pixel in the Render view", resets: false, when: None },
        Field { key: "anim.exportSamples", label: "Export samples", kind: Kind::Num { min: 1.0, max: 65536.0, step: 1.0 }, default: || json!(256), help: "Samples per pixel for saved images and animations", resets: false, when: None },
        flag("out.alpha", "Transparent", || json!(false), "Saved pictures are transparent where the camera sees only the sky or the background, to lay over other footage. The Render view shows a checkerboard there. A video can't be transparent: it gets the background colour, or black"),
        when(flag("ground.shadowCatcher", "Shadow catcher", || json!(false), "The ground becomes transparent too, but for the shadows on it"), can_catch_shadows),
        Field {
            key: "out.passes",
            label: "Passes",
            kind: Kind::Set(&[("depth", "Depth"), ("normal", "Normals"), ("albedo", "Albedo"), ("material", "Materials"), ("object", "Objects")]),
            default: || json!(""),
            help: "Extra pictures saved beside each one (Save image, Render animation and the farm), as name.depth.png and so on: how far things are, which way they face, their colours without light, and a flat colour for each palette colour and each object to select by. name.passes.json says which is which",
            resets: false,
            when: None,
        },
    ],
};

pub static POST: Group = Group {
    title: "Image",
    fields: &[
        // Exposure and tone curve restart the render: glowing voxels with _ldr and a background
        // colour are traced to show as fixed colours through them.
        // Kept in EV stops (0 here), shown as MagicaVoxel's multiplier (1): the range is in
        // MagicaVoxel's numbers (units.rs).
        num("post.exposure", "Exposure", || json!(0.0), crate::units::EXPOSURE_MIN, crate::units::EXPOSURE_MAX, 0.01, "As in MagicaVoxel: 1 = as rendered, 2 = twice as bright"),
        Field { key: "post.tonemap", label: "Tone mapping", kind: Kind::Select(&[("aces", "ACES"), ("reinhard", "Reinhard"), ("none", "None")]), default: || json!("aces"), help: "", resets: true, when: None },
        post(num("post.gamma", "Gamma", || json!(2.2), 1.0, 3.0, 0.01, "")),
        post(num("post.vignette", "Vignette", || json!(0.0), 0.0, 1.0, 0.01, "")),
        post(flag("dn.enabled", "Denoise", || json!(true), "Fades out as the image converges")),
        post(num("dn.strength", "Denoise strength", || json!(1.0), 0.1, 4.0, 0.05, "")),
        post(num("bloom.mix", "Bloom", || json!(0.0), 0.0, 1.0, 0.01, "")),
        post(when(num("bloom.scale", "Bloom size", || json!(0.4), 0.0, 1.0, 0.01, ""), bloom_on)),
        post(when(num("bloom.aspect", "Bloom stretch", || json!(0.5), 0.0, 1.0, 0.01, "0.5 = round"), bloom_on)),
        post(when(num("bloom.threshold", "Bloom threshold", || json!(0.0), 0.0, 4.0, 0.01, ""), bloom_on)),
        post(num("post.temperature", "Temperature", || json!(0.0), -1.0, 1.0, 0.01, "White balance: below 0 cooler (bluer), above 0 warmer (more orange)")),
        post(num("post.tint", "Tint", || json!(0.0), -1.0, 1.0, 0.01, "White balance: below 0 greener, above 0 more magenta")),
        post(num("post.distortion", "Distortion", || json!(0.0), -0.5, 0.5, 0.01, "Bends the picture like a lens: below 0 bulges out (barrel), above 0 pinches in (pincushion)")),
        post(num("post.chromatic", "Colour fringes", || json!(0.0), 0.0, 8.0, 0.1, "Red and blue edges towards the corners, as from a cheap lens: how many pixels apart at the very corner")),
        post(num("post.grain", "Film grain", || json!(0.0), 0.0, 1.0, 0.01, "Fine moving specks, strongest in the mid-tones; 0 = none")),
        post(when(num("post.grainSize", "Grain size", || json!(1.0), 1.0, 4.0, 0.1, "In pixels of the full-size picture"), grain_on)),
    ],
};

/// Under the Image section's "Colour grade (LUT)" row (panels.rs), which loads and clears it.
pub static GRADE: Group = Group {
    title: "Colour grade",
    fields: &[post(when(num("post.lutStrength", "Grade strength", || json!(1.0), 0.0, 1.0, 0.01, "How much of the colour grade shows: 0 = none, 1 = all of it"), graded))],
};

pub static ANIMATION: Group = Group {
    title: "Animation",
    fields: &[
        Field { key: "anim.fps", label: "FPS", kind: Kind::Num { min: 1.0, max: 60.0, step: 1.0 }, default: || json!(30), help: "", resets: false, when: None },
        Field { key: "anim.loop", label: "Loop", kind: Kind::Bool, default: || json!(true), help: "", resets: false, when: None },
        Field { key: "anim.playSamples", label: "Samples while playing", kind: Kind::Num { min: 1.0, max: 4096.0, step: 1.0 }, default: || json!(4), help: "Render view: samples per frame before moving on", resets: false, when: None },
    ],
};

pub static ALL: [&Group; 16] = [&SUN, &SKY, &GROUND, &SHAPE, &GRID, &OUTLINE, &TOON, &PIXEL, &BOUNCE, &SAMPLE, &CAMERA, &MOTION, &OUTPUT, &POST, &GRADE, &ANIMATION];

/// Every setting at its default.
pub fn defaults() -> Snapshot {
    let mut s = Snapshot(Default::default());
    for g in ALL {
        for f in g.fields {
            s.set(f.key, (f.default)());
        }
    }
    s
}

/// What a group's widgets changed.
#[derive(Default, Clone, Copy)]
pub struct Changed {
    /// Something that needs the render to start over.
    pub render: bool,
    /// Only the image settings applied after tracing.
    pub image: bool,
}

impl std::ops::BitOrAssign for Changed {
    fn bitor_assign(&mut self, o: Self) {
        self.render |= o.render;
        self.image |= o.image;
    }
}

/// Draw a group's fields as label / control rows.
pub fn show(ui: &mut egui::Ui, s: &mut Snapshot, g: &Group) -> Changed {
    let mut out = Changed::default();
    egui::Grid::new(g.title).num_columns(2).spacing([12.0, 6.0]).min_col_width(92.0).show(ui, |ui| {
        for f in g.fields {
            if f.when.is_some_and(|w| !w(s)) {
                continue;
            }
            let label = ui.label(theme::dim(f.label));
            if !f.help.is_empty() {
                label.on_hover_text(f.help);
            }
            if field(ui, s, f) {
                if f.resets {
                    out.render = true;
                } else {
                    out.image = true;
                }
            }
            ui.end_row();
        }
    });
    out
}

fn as_f32x3(v: [f64; 3]) -> [f32; 3] {
    v.map(|x| x as f32)
}

/// An angle brought round into [min, min + 360).
pub fn wrap_angle(v: f64, min: f64) -> f64 {
    let w = (v - min).rem_euclid(360.0) + min;
    (w * 1000.0).round() / 1000.0
}

pub fn field(ui: &mut egui::Ui, s: &mut Snapshot, f: &Field) -> bool {
    let default = (f.default)();
    match &f.kind {
        Kind::Num { min, max, step } if f.key == crate::units::EXPOSURE => {
            // MagicaVoxel's multiplier on screen, stops in the setting. A file's value past the
            // range is shown as it is (not clamped until it's changed).
            let mut v = crate::units::exposure_shown(s.num(f.key, default.as_f64().unwrap_or(0.0)));
            let r = ui.add(crate::fields::ranged_drag(&mut v, *min..=*max).speed(*step).max_decimals(2).update_while_editing(false));
            if r.changed() {
                s.set(f.key, json!(crate::units::exposure_setting(v)));
            }
            r.changed()
        }
        Kind::Num { min, max, step } => {
            let mut v = s.num(f.key, default.as_f64().unwrap_or(0.0));
            let decimals = if *step >= 1.0 { 0 } else if *step >= 0.1 { 1 } else { 2 };
            // A full turn (yaw, roll, rotation): keep going round instead of stopping at the end.
            let angle = (*max - *min - 360.0).abs() < 1e-9;
            // A typed number is set on Enter or a click elsewhere; Esc leaves the old one (fields.rs).
            let r = if angle { ui.add(egui::DragValue::new(&mut v).speed(*step).max_decimals(decimals).update_while_editing(false)) } else { ui.add(crate::fields::ranged_drag(&mut v, *min..=*max).speed(*step).max_decimals(decimals).update_while_editing(false)) };
            if r.changed() {
                if angle {
                    v = wrap_angle(v, *min);
                }
                s.set(f.key, json!(v));
            }
            r.changed()
        }
        Kind::Bool => {
            let mut v = s.boolean(f.key, default.as_bool().unwrap_or(false));
            let c = ui.checkbox(&mut v, "").changed();
            if c {
                s.set(f.key, json!(v));
            }
            c
        }
        Kind::Select(options) => {
            // Values may be stored as strings or numbers (the preview scale).
            let cur = match s.0.get(f.key).unwrap_or(&default) {
                Value::String(x) => x.clone(),
                Value::Number(n) => n.as_f64().map(|v| format!("{v}")).unwrap_or_default(),
                _ => String::new(),
            };
            let mut pick = cur.clone();
            let text = options.iter().find(|o| o.0 == cur).map(|o| o.1).unwrap_or(cur.as_str()).to_string();
            egui::ComboBox::from_id_salt(f.key).selected_text(text).show_ui(ui, |ui| {
                for (v, label) in options.iter() {
                    ui.selectable_value(&mut pick, v.to_string(), *label);
                }
            });
            if pick != cur {
                let value = if default.is_number() { json!(pick.parse::<f64>().unwrap_or(0.0)) } else { json!(pick) };
                s.set(f.key, value);
                return true;
            }
            false
        }
        Kind::Color => {
            let d = default.as_array().map(|a| [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(1.0))).unwrap_or([1.0; 3]);
            let mut c = as_f32x3(s.vec(f.key, d));
            let r = ui.color_edit_button_rgb(&mut c);
            if r.changed() {
                s.set(f.key, json!(c));
            }
            r.changed()
        }
        Kind::Vec3 { step } => {
            let mut v = s.vec(f.key, [0.0; 3]);
            let mut changed = false;
            // Three equal fields in the width there is (column_fit.rs): a longer number can't
            // widen the column.
            let (sp, h) = (ui.spacing().item_spacing.x, ui.spacing().interact_size.y);
            let w = ((ui.available_width() - 2.0 * sp) / 3.0).floor().max(24.0);
            let (row, _) = ui.allocate_exact_size(egui::vec2(3.0 * w + 2.0 * sp, h), egui::Sense::hover());
            for (i, c) in v.iter_mut().enumerate() {
                let cell = egui::Rect::from_min_size(row.min + egui::vec2(i as f32 * (w + sp), 0.0), egui::vec2(w, h));
                changed |= crate::column_fit::put(ui, cell, |ui| ui.add(egui::DragValue::new(c).speed(*step).max_decimals(1).update_while_editing(false).min_size(egui::vec2(w, h)))).changed();
            }
            if changed {
                s.set(f.key, json!(v));
            }
            changed
        }
        Kind::Set(options) => {
            let now = s.string(f.key, "");
            let on = |name: &str| now.split(',').any(|n| n == name);
            let mut picked: Vec<bool> = options.iter().map(|o| on(o.0)).collect();
            let mut changed = false;
            // (Three to a row, so the panel stays its width.)
            ui.vertical(|ui| {
                for row in (0..options.len()).collect::<Vec<_>>().chunks(3) {
                    ui.horizontal(|ui| {
                        for &i in row {
                            changed |= ui.checkbox(&mut picked[i], options[i].1).on_hover_text(f.help).changed();
                        }
                    });
                }
            });
            if changed {
                let names: Vec<&str> = options.iter().zip(&picked).filter(|(_, on)| **on).map(|(o, _)| o.0).collect();
                s.set(f.key, json!(names.join(",")));
            }
            changed
        }
        Kind::Palette => palette_field(ui, s, f.key),
        Kind::Size(options) => size_field(ui, s, f.key, options, default.as_str().unwrap_or("1080x1920")),
    }
}

/// A floating panel (the Output panel) is clicked away from: a click outside it and its button.
/// Not a click that belongs to a dropdown that was open as the frame began (`dropdown_was_open`,
/// read before the panel is drawn): a choice in its list, which hangs outside the panel, or
/// the click that closes it. By the time the panel is drawn that dropdown has already closed
/// on the click, so the check after it can't see it.
pub fn clicked_away(ctx: &egui::Context, panel: egui::Rect, button: egui::Rect, dropdown_was_open: bool) -> bool {
    let outside = ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p) && !button.contains(p)));
    outside && !dropdown_was_open && !egui::Popup::is_any_open(ctx)
}

/// How tall a dropdown's list must be to show `n` entries without scrolling (egui's default,
/// `combo_height`, holds six of this theme's rows).
pub fn list_height(ui: &egui::Ui, n: usize) -> f32 {
    let sp = ui.spacing();
    let row = sp.interact_size.y.max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * sp.button_padding.y);
    // A point a row spare for rounding to pixels.
    (n as f32 * (row + 1.0) + n.saturating_sub(1) as f32 * sp.item_spacing.y).max(sp.combo_height)
}

/// Pixel art's palettes: the scene's colours, the built-in ones with who made them, and the ones
/// imported in the palette column's Palettes list.
fn palette_field(ui: &mut egui::Ui, s: &mut Snapshot, key: &str) -> bool {
    use magic_prism::palettes::{to_text, Palette, PRESETS, SCENE};
    let cur = s.string(key, SCENE);
    let shown = |name: &str| if name == SCENE { "Scene colours".to_string() } else { name.to_string() };
    let mut pick: Option<(String, String)> = None;
    egui::ComboBox::from_id_salt(key).selected_text(shown(&cur)).height(list_height(ui, 12)).show_ui(ui, |ui| {
        // The imported ones are read from disk once each time the list opens.
        type Kept = (u64, std::sync::Arc<Vec<Palette>>);
        let (id, now) = (egui::Id::unique("pixel-palettes"), ui.ctx().cumulative_pass_nr());
        let kept = ui.data(|d| d.get_temp::<Kept>(id)).filter(|(seen, _)| seen + 1 >= now);
        let imported = kept.map_or_else(|| std::sync::Arc::new(crate::palette_presets::list(&crate::palette_presets::folder())), |k| k.1);
        ui.data_mut(|d| d.insert_temp::<Kept>(id, (now, imported.clone())));
        if ui.selectable_label(cur == SCENE, shown(SCENE)).clicked() {
            pick = Some((SCENE.into(), String::new()));
        }
        for p in PRESETS.iter().chain(imported.iter()) {
            if ui.selectable_label(cur == p.name, format!("{} · {}", p.name, p.credit)).clicked() {
                pick = Some((p.name.clone(), to_text(&p.colours)));
            }
        }
    });
    let Some((name, colours)) = pick else { return false };
    let changed = name != cur || s.string("pixel.colors", "") != colours;
    s.set(key, json!(name));
    s.set("pixel.colors", json!(colours));
    changed
}

/// The output size: a preset from the list, or "Custom…" for a width and a height of its own.
fn size_field(ui: &mut egui::Ui, s: &mut Snapshot, key: &str, options: &[(&str, &str)], default: &str) -> bool {
    use crate::units;
    let cur = s.string(key, default);
    let preset = options.iter().find(|o| o.0 == cur);
    // "Custom…" stays open (even on a preset's size) until a preset is picked.
    let id = egui::Id::unique(("size-field-custom", key));
    let note_id = id.with("note");
    let mut custom = preset.is_none() || ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let (cw, ch) = units::parse_size(&cur).unwrap_or((1080, 1920));
    let mut changed = false;
    let mut focus_width = false;
    ui.vertical(|ui| {
        let text = if custom { format!("Custom {cw} × {ch}") } else { preset.map(|o| o.1.to_string()).unwrap_or_default() };
        // Tall enough for every preset and "Custom…" without scrolling the list.
        let list_h = list_height(ui, options.len() + 1);
        egui::ComboBox::from_id_salt(key).selected_text(text).height(list_h).show_ui(ui, |ui| {
            for (v, label) in options.iter() {
                if ui.selectable_label(!custom && cur == *v, *label).clicked() {
                    if cur != *v {
                        s.set(key, json!(v));
                        changed = true;
                    }
                    custom = false;
                }
            }
            if ui.selectable_label(custom, "Custom…").clicked() {
                custom = true;
                // Straight into typing the width.
                focus_width = true;
            }
        });
        if custom {
            let (mut w, mut h) = (cw, ch);
            // No range on the fields: fit_size brings a size into range and says why.
            let tip = format!("{} to {} pixels", units::MIN_SIDE, units::max_side());
            let r = ui.horizontal(|ui| {
                let a = ui.add(egui::DragValue::new(&mut w).speed(1.0).update_while_editing(false)).on_hover_text(format!("Width: {tip}"));
                if focus_width {
                    a.request_focus();
                }
                ui.label("×");
                let b = ui.add(egui::DragValue::new(&mut h).speed(1.0).update_while_editing(false)).on_hover_text(format!("Height: {tip}"));
                a.changed() || b.changed()
            });
            if r.inner && (w, h) != (cw, ch) {
                let (w, h, clamped) = units::fit_size(w, h);
                s.set(key, json!(units::size_text(w, h)));
                ui.data_mut(|d| d.insert_temp(note_id, clamped.unwrap_or_default()));
                changed = true;
            }
            let (w, h) = units::parse_size(&s.string(key, default)).unwrap_or((cw, ch));
            let clamped = ui.data(|d| d.get_temp::<String>(note_id)).unwrap_or_default();
            let notes: Vec<String> = [Some(clamped).filter(|n| !n.is_empty()), units::size_note(w, h)].into_iter().flatten().collect();
            if !notes.is_empty() {
                // A fixed width, so a long note wraps instead of widening the panel.
                ui.scope(|ui| {
                    ui.set_max_width(200.0);
                    for note in notes {
                        ui.add(egui::Label::new(theme::dim(note)).wrap());
                    }
                });
            }
        } else {
            ui.data_mut(|d| d.remove::<String>(note_id));
        }
    });
    ui.data_mut(|d| d.insert_temp(id, custom));
    changed
}

/// Opening a scene must not make it unsaved: nothing the settings columns draw may change a
/// value the file holds (egui's number fields used to clamp one outside their range as soon as
/// they were drawn, which counted as an edit).
#[cfg(test)]
mod open_tests {
    use super::*;
    use magic_prism::vox_settings::{settings_fingerprint, settings_from_vox};

    /// The settings as `finish_loading` makes them: defaults, the file's, then the app's own.
    fn opened(bytes: &[u8]) -> Snapshot {
        let file = magic_prism::vox::parse(bytes).unwrap();
        let mut s = defaults();
        for (k, v) in settings_from_vox(&file) {
            s.set(&k, v);
        }
        let p = crate::prefs::Prefs::default();
        p.apply_view_options(&mut s);
        p.apply_sampling(&mut s);
        p.apply_output(&mut s);
        s
    }

    /// Two frames of every settings group, all sections open, as the Render view's settings
    /// column, the Camera section, the Output panel and the timeline's menu draw them.
    fn draw_all(s: &mut Snapshot) -> bool {
        let ctx = egui::Context::default();
        let mut changed = false;
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 2000.0))), ..Default::default() };
            ctx.run_ui(input, |ui| {
                for g in ALL {
                    let c = show(ui, s, g);
                    changed |= c.render || c.image;
                }
            })
            .textures_delta
            .clear();
        }
        changed
    }

    fn assert_untouched(name: &str, bytes: &[u8]) {
        let mut s = opened(bytes);
        let (before, look) = (s.0.clone(), settings_fingerprint(&s));
        let changed = draw_all(&mut s);
        let moved: Vec<&String> = s.0.iter().filter(|(k, v)| before.get(*k) != Some(*v)).map(|(k, _)| k).collect();
        assert!(!changed && moved.is_empty(), "{name}: drawing the settings changed {moved:?}");
        assert_eq!(settings_fingerprint(&s), look, "{name}: unsaved after opening");
    }

    #[test]
    fn the_test_scenes_open_unchanged() {
        let mut n = 0;
        for dir in ["../../test-scenes", "../../test-scenes/match"] {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.extension().is_some_and(|x| x == "vox") {
                    assert_untouched(&p.display().to_string(), &std::fs::read(&p).unwrap());
                    n += 1;
                }
            }
        }
        assert!(n >= 20, "{n} scenes");
    }

    /// Values MagicaVoxel can store that are outside the ranges of our fields (and some with six
    /// decimals, more than the fields show), under each sky (each shows its own fields), with
    /// bloom on (its fields show only then) and camera slots past the camera fields' ranges.
    #[test]
    fn values_outside_the_field_ranges_open_unchanged() {
        use magic_prism::vox_write::{write_new, NewObject, NewScene};
        let kv = |p: &[(&str, &str)]| p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        for mode in ["0", "1", "2"] {
            for expo in ["1.74", "20", "0.001"] {
                let render_objects = vec![
                    kv(&[("_type", "_env"), ("_mode", mode)]),
                    kv(&[("_type", "_inf"), ("_i", "15"), ("_k", "255 240 200"), ("_angle", "95 400"), ("_area", "1.5"), ("_disk", "1")]),
                    kv(&[("_type", "_uni"), ("_i", "0.737519"), ("_k", "255 255 255")]),
                    kv(&[("_type", "_ibl"), ("_path", "sky.hdr"), ("_i", "1.234567"), ("_angle", "400 0")]),
                    kv(&[("_type", "_atm"), ("_ray_d", "3"), ("_ray_k", "45 104 255"), ("_mie_d", "2.5"), ("_mie_k", "255 255 255"), ("_mie_g", "1"), ("_o3_d", "0"), ("_o3_k", "105 255 110")]),
                    kv(&[("_type", "_fog_uni"), ("_d", "1.5"), ("_k", "255 255 255"), ("_g", "0.95")]),
                    kv(&[("_type", "_lens"), ("_proj", "0"), ("_fov", "150"), ("_aperture", "12"), ("_blade_n", "0"), ("_blade_r", "0")]),
                    kv(&[("_type", "_film"), ("_expo", expo), ("_vig", "1.5"), ("_aces", "1"), ("_gam", "4")]),
                    kv(&[("_type", "_bloom"), ("_mix", "1.5"), ("_scale", "2"), ("_aspect", "3"), ("_threshold", "6")]),
                    kv(&[("_type", "_ground"), ("_color", "120 90 60"), ("_hor", "3")]),
                    kv(&[("_type", "_bg"), ("_color", "10 20 30")]),
                    kv(&[("_type", "_setting"), ("_ground", "1"), ("_grid", "0"), ("_edge", "0"), ("_bg_c", "0"), ("_bg_a", "0"), ("_scale", "1 1 1"), ("_cell", "1")]),
                    kv(&[("_type", "_magic_mirror"), ("_dn_strength", "5"), ("_focus", "6000"), ("_atm_i", "12"), ("_end", "30")]),
                ];
                let cameras = (0..10).map(|i| (i, kv(&[("_mode", "pers"), ("_focus", "0 0 0"), ("_angle", "-95 30 0"), ("_radius", "60000"), ("_frustum", "0.4"), ("_fov", "150")]))).collect();
                let bytes = write_new(&NewScene { objects: vec![NewObject { name: "a".into(), size: [2, 2, 2], voxels: vec![[0, 0, 0, 1]], translation: None, rotation: None }], render_objects, cameras, ..Default::default() });
                assert_untouched(&format!("sky {mode}, exposure {expo}"), &bytes);
            }
        }
    }
}

/// The Output panel's Size dropdown, through egui with no window and in the app's theme: the
/// list shows every entry unscrolled, and choosing one (Custom… included) leaves the panel
/// open, with the width field ready to type in after Custom….
#[cfg(test)]
mod output_tests {
    use super::*;
    use egui::{Pos2, Rect};

    struct Panel {
        ctx: egui::Context,
        s: Snapshot,
        open: bool,
    }

    impl Panel {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            Panel { ctx, s: defaults(), open: true }
        }

        /// One frame of the panel as panels.rs draws it, with `events`; the text shapes drawn
        /// (text, where, clipped to).
        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect, Rect)> {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 900.0))), events, ..Default::default() };
            let (s, open) = (&mut self.s, &mut self.open);
            let mut out = self.ctx.run_ui(input, |ui| {
                let ctx = ui.ctx().clone();
                let button = Rect::from_min_size(Pos2::new(600.0, 0.0), egui::vec2(60.0, 20.0));
                let was_open = egui::Popup::is_any_open(&ctx);
                let area = egui::Area::new(egui::Id::new("output-panel")).order(egui::Order::Foreground).fixed_pos(Pos2::new(10.0, 30.0)).show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(300.0);
                        show(ui, s, &OUTPUT);
                    });
                });
                if clicked_away(&ctx, area.response.rect, button, was_open) {
                    *open = false;
                }
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()), c.clip_rect)) } else { None })
                .collect()
        }

        fn click(&mut self, p: Pos2) -> Vec<(String, Rect, Rect)> {
            let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(p), button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
            self.frame(vec![])
        }
    }

    fn find<'a>(texts: &'a [(String, Rect, Rect)], what: &str) -> Option<&'a (String, Rect, Rect)> {
        texts.iter().find(|t| t.0 == what)
    }

    #[test]
    fn the_size_list_shows_custom_unscrolled() {
        let n = OUTPUT.fields.iter().find_map(|f| if let Kind::Size(o) = f.kind { Some(o.len()) } else { None }).unwrap();
        assert_eq!(n, 6);
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut h = 0.0;
        ctx.run_ui(Default::default(), |ui| h = list_height(ui, n + 1)).textures_delta.clear();
        // More than egui's default list, which this theme's rows overflow at seven.
        assert!(h > 200.0, "{h}");
    }

    #[test]
    fn choosing_custom_keeps_the_panel_open_with_the_width_field_focused() {
        let mut p = Panel::new();
        p.frame(vec![]);
        let texts = p.frame(vec![]);
        // The Size dropdown shows the default preset; open it.
        let (_, combo, _) = find(&texts, "1080 × 1920 portrait").expect("the Size dropdown").clone();
        let texts = p.click(combo.center());
        assert!(egui::Popup::is_any_open(&p.ctx), "the list opened");
        // All seven entries are drawn whole inside the list's clip: nothing to scroll to.
        for label in ["1080 × 1920 portrait", "3840 × 2160", "Custom…"] {
            let all: Vec<_> = texts.iter().filter(|t| t.0 == label).collect();
            assert!(all.iter().any(|(_, r, clip)| clip.contains_rect(*r)), "{label}: {all:?}");
        }
        let (_, custom, _) = find(&texts, "Custom…").unwrap().clone();
        let texts = p.click(custom.center());
        // The list closed, the panel stayed open, and the width × height fields are there with
        // the width field focused (a focused number field is a text field: typing replaces it).
        assert!(!egui::Popup::is_any_open(&p.ctx));
        assert!(p.open, "the Output panel closed on Custom…");
        assert!(find(&texts, "×").is_some(), "no width × height fields");
        assert!(p.ctx.memory(|m| m.focused()).is_some(), "the width field isn't focused");
        assert!(find(&texts, "Custom 1080 × 1920").is_some());
    }

    #[test]
    fn passes_are_ticked_on_and_off() {
        let mut p = Panel::new();
        p.frame(vec![]);
        for (label, want) in [("Objects", "object"), ("Depth", "depth,object"), ("Albedo", "depth,albedo,object"), ("Depth", "albedo,object")] {
            let texts = p.frame(vec![]);
            let at = find(&texts, label).unwrap().1.center();
            p.click(at);
            assert_eq!(p.s.string("out.passes", ""), want, "{label}");
        }
        assert!(find(&p.frame(vec![]), "Shadow catcher").is_none());
        p.s.set("out.alpha", json!(true));
        assert!(find(&p.frame(vec![]), "Shadow catcher").is_some());
    }

    #[test]
    fn choosing_a_preview_size_keeps_the_panel_open() {
        let mut p = Panel::new();
        p.frame(vec![]);
        let texts = p.frame(vec![]);
        let (_, combo, _) = find(&texts, "50%").expect("the Preview dropdown").clone();
        let texts = p.click(combo.center());
        // The list's entry (the one not on the button): 100%, below the panel's Preview row.
        let (_, full, _) = find(&texts, "100%").expect("the list").clone();
        p.click(full.center());
        assert!(p.open, "the Output panel closed on a Preview choice");
        assert_eq!(p.s.0.get("out.previewScale").and_then(|v| v.as_f64()), Some(1.0));
        // A click away still closes it (with no dropdown open).
        p.click(Pos2::new(700.0, 850.0));
        assert!(!p.open);
    }
}
