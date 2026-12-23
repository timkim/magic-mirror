//! MagicaVoxel's stored render settings (rOBJ) and camera slots (rCAM) as Magic Mirror setting
//! values, so a scene opens looking the way it was set up (mirrors src/vox/renderSettings.ts).

use crate::vox::{Dict, VoxFile};
use serde_json::{json, Map, Value};

fn nums(s: Option<&String>) -> Vec<f64> {
    s.map(|s| s.split_whitespace().filter_map(|p| p.parse::<f64>().ok()).filter(|v| v.is_finite()).collect()).unwrap_or_default()
}

/// Colour stored as "r g b" (0-255 or 0-1) → 0-1 floats.
fn colour(s: Option<&String>) -> Option<Value> {
    let n = nums(s);
    if n.len() < 3 {
        return None;
    }
    let k = if n.iter().any(|&v| v > 1.0) { 1.0 / 255.0 } else { 1.0 };
    Some(json!([n[0] * k, n[1] * k, n[2] * k]))
}

/// A colour MagicaVoxel picks in its colour picker (sun, sky, ground, fog, background), as the
/// linear light the renderer works in. Fitted against its render of a pink sun on a lavender
/// ground: read as plain 0-1 values the ground came out far too green and pale.
fn light_colour(s: Option<&String>) -> Option<Value> {
    let c = colour(s)?;
    let lin = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    Some(json!([0, 1, 2].map(|i| lin(c[i].as_f64().unwrap_or(0.0)))))
}

/// Offset between MagicaVoxel's stored yaw and our orbit yaw.
pub const YAW_OFFSET: f64 = -90.0;

fn wrap(d: f64) -> f64 {
    (((d + 180.0) % 360.0) + 360.0) % 360.0 - 180.0
}

pub fn settings_from_vox(file: &VoxFile) -> Map<String, Value> {
    let mut out = Map::new();
    let num = |out: &mut Map<String, Value>, key: &str, s: Option<&String>, f: &dyn Fn(f64) -> f64| {
        if let Some(&v) = nums(s).first() {
            out.insert(key.into(), json!(f(v)));
        }
    };
    let id = |v: f64| v;
    if let Some(sun) = file.render_object("_inf") {
        num(&mut out, "sun.intensity", sun.get("_i"), &id);
        if let Some(c) = light_colour(sun.get("_k")) {
            out.insert("sun.color".into(), c);
        }
        let a = nums(sun.get("_angle"));
        if a.len() >= 2 {
            out.insert("sun.pitch".into(), json!(a[0]));
            out.insert("sun.yaw".into(), json!(a[1]));
        }
        num(&mut out, "sun.size", sun.get("_area"), &|v| v * 30.0);
        if let Some(d) = sun.get("_disk") {
            out.insert("sun.disk".into(), json!(d == "1"));
        }
    }
    if let Some(sky) = file.render_object("_uni") {
        num(&mut out, "sky.intensity", sky.get("_i"), &id);
        if let Some(c) = light_colour(sky.get("_k")) {
            out.insert("sky.color".into(), c);
        }
    }
    if let Some(mode) = file.render_object("_env").and_then(|e| e.get("_mode")) {
        let m = match mode.as_str() {
            "0" => "uniform",
            "2" => "hdr",
            _ => "atmosphere",
        };
        out.insert("sky.mode".into(), json!(m));
    }
    if let Some(atm) = file.render_object("_atm") {
        for (setting, key) in ATM_NUMS {
            num(&mut out, setting, atm.get(key), &id);
        }
        for (setting, key) in ATM_COLOURS {
            if let Some(c) = colour(atm.get(key)) {
                out.insert(setting.into(), c);
            }
        }
    }
    if let Some(ibl) = file.render_object("_ibl") {
        num(&mut out, "hdr.intensity", ibl.get("_i"), &id);
        num(&mut out, "hdr.rotation", ibl.get("_angle"), &id);
    }
    if let Some(fog) = file.render_object("_fog_uni") {
        num(&mut out, "fog.density", fog.get("_d"), &id);
        num(&mut out, "fog.g", fog.get("_g"), &id);
        if let Some(c) = light_colour(fog.get("_k")) {
            out.insert("fog.color".into(), c);
        }
    }
    if let Some(b) = file.render_object("_bloom") {
        num(&mut out, "bloom.mix", b.get("_mix"), &id);
        num(&mut out, "bloom.scale", b.get("_scale"), &id);
        // MagicaVoxel's _aspect 0 is a round glow; ours is 0.5 (higher = wider).
        num(&mut out, "bloom.aspect", b.get("_aspect"), &|v| (0.5 + v * 0.5).clamp(0.0, 1.0));
        num(&mut out, "bloom.threshold", b.get("_threshold"), &id);
    }
    if let Some(lens) = file.render_object("_lens") {
        num(&mut out, "cam.fov", lens.get("_fov"), &id);
        num(&mut out, "cam.aperture", lens.get("_aperture").or(lens.get("_dof")), &id);
    }
    if let Some(film) = file.render_object("_film") {
        num(&mut out, "post.exposure", film.get("_expo"), &|v| if v > 0.0 { v.log2() } else { 0.0 });
        num(&mut out, "post.vignette", film.get("_vig"), &id);
        num(&mut out, "post.gamma", film.get("_gam"), &id);
        if let Some(a) = film.get("_aces") {
            out.insert("post.tonemap".into(), json!(if a == "1" { "aces" } else { "none" }));
        }
    }
    if let Some(b) = file.render_object("_bounce") {
        num(&mut out, "rt.diffuse", b.get("_diffuse"), &id);
        num(&mut out, "rt.specular", b.get("_specular"), &id);
        num(&mut out, "rt.scatter", b.get("_scatter"), &id);
        num(&mut out, "rt.energy", b.get("_energy"), &id);
    }
    if let Some(st) = file.render_object("_setting") {
        if let Some(g) = st.get("_ground") {
            out.insert("ground.enabled".into(), json!(g == "1"));
        }
        if let Some(b) = st.get("_bg_c") {
            out.insert("bg.mode".into(), json!(if b == "1" { "color" } else { "sky" }));
        }
    }
    if let Some(c) = file.render_object("_bg").and_then(|bg| light_colour(bg.get("_color"))) {
        out.insert("bg.color".into(), c);
    }
    if let Some(g) = file.render_object("_ground") {
        if let Some(c) = light_colour(g.get("_color")) {
            out.insert("ground.color".into(), c);
        }
        // MagicaVoxel's _hor 0.1 (its default) is our fade 1.
        num(&mut out, "ground.horizon", g.get("_hor"), &|v| v * 10.0);
    }
    out.extend(camera_from_slot(file, 0));
    // Camera keyframes and the timeline end, kept in an rOBJ MagicaVoxel ignores.
    if let Some(d) = file.render_object(KEYS_ROBJ) {
        out.insert("cam.keys".into(), json!(d.get("_cam_keys").cloned().unwrap_or_else(|| "[]".into())));
        out.insert("anim.end".into(), json!(d.get("_end").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0)));
        // And the render settings MagicaVoxel has no place for.
        for slot in SLOTS.iter().filter(|s| s.kind == KEYS_ROBJ) {
            let Some(text) = d.get(slot.key) else { continue };
            match slot.codec {
                Codec::Flag => {
                    out.insert(slot.setting.into(), json!(text == "1"));
                }
                // Reinhard is ours alone: MagicaVoxel's `_aces` is off for it, and if
                // MagicaVoxel has switched ACES back on since, that wins.
                Codec::Is(what) => {
                    if text == "1" && out.get(slot.setting).is_none_or(|v| v == "none") {
                        out.insert(slot.setting.into(), json!(what));
                    }
                }
                // A name this version doesn't know reads as unset.
                Codec::Name(names) => {
                    if names.contains(&text.as_str()) {
                        out.insert(slot.setting.into(), json!(text));
                    }
                }
                Codec::Names(names) => {
                    out.insert(slot.setting.into(), json!(some_of(names, text)));
                }
                Codec::Text => {
                    out.insert(slot.setting.into(), json!(text));
                }
                Codec::Light => {
                    if let Some(c) = light_colour(Some(text)) {
                        out.insert(slot.setting.into(), c);
                    }
                }
                _ => num(&mut out, slot.setting, Some(text), &id),
            }
        }
    }
    out
}

/// The atmosphere settings as `_atm` holds them: (setting, `_atm` key), numbers then colours.
/// `_o3_d` and `_o3_k` (ozone) are in the file too; the renderer doesn't model ozone, so they are
/// neither read nor written, only kept.
const ATM_NUMS: [(&str, &str); 3] = [("atm.rayleighDensity", "_ray_d"), ("atm.mieDensity", "_mie_d"), ("atm.mieG", "_mie_g")];
const ATM_COLOURS: [(&str, &str); 2] = [("atm.rayleighColor", "_ray_k"), ("atm.mieColor", "_mie_k")];

/// The render settings MagicaVoxel 0.99.7 saves (rOBJ), in its order, each with its keys in its
/// order and its default text. A new scene carries exactly these (`vox_write::new_scene`), and
/// a setting saved into a file that lacks its rOBJ gets the whole entry, since MagicaVoxel keeps
/// the previously opened scene's value for anything a file leaves out.
/// One value isn't MagicaVoxel's own: its default `_lens` `_aperture` is 0.25, which does nothing
/// there while its depth of field switch is off (the switch isn't in the file) but would blur
/// the picture here, so it is 0, as in the calibration scenes.
pub const MAGICAVOXEL_ROBJ: &[(&str, &[(&str, &str)])] = &[
    ("_bounce", &[("_diffuse", "2"), ("_specular", "5"), ("_scatter", "5"), ("_energy", "3")]),
    ("_env", &[("_mode", "0")]),
    ("_inf", &[("_i", "0.7"), ("_k", "255 255 255"), ("_angle", "50 50"), ("_area", "0.07"), ("_disk", "0")]),
    ("_uni", &[("_i", "0.7"), ("_k", "255 255 255")]),
    ("_ibl", &[("_path", "HDR_041_Path_Env.hdr"), ("_i", "1"), ("_angle", "0 0")]),
    ("_atm", &[("_ray_d", "0.4"), ("_ray_k", "45 104 255"), ("_mie_d", "0.4"), ("_mie_k", "255 255 255"), ("_mie_g", "0.85"), ("_o3_d", "0"), ("_o3_k", "105 255 110")]),
    ("_fog_uni", &[("_d", "0"), ("_k", "255 255 255"), ("_g", "0")]),
    ("_lens", &[("_proj", "0"), ("_fov", "45"), ("_aperture", "0"), ("_blade_n", "0"), ("_blade_r", "0")]),
    ("_film", &[("_expo", "1"), ("_vig", "0"), ("_aces", "1"), ("_gam", "2.2")]),
    ("_bloom", &[("_mix", "0.5"), ("_scale", "0"), ("_aspect", "0"), ("_threshold", "1")]),
    ("_ground", &[("_color", "80 80 80"), ("_hor", "0.1")]),
    ("_bg", &[("_color", "0 0 0")]),
    ("_edge", &[("_color", "0 0 0"), ("_width", "0.2")]),
    ("_grid", &[("_color", "0 0 0"), ("_spacing", "1"), ("_width", "0.02"), ("_display", "0")]),
    ("_setting", &[("_ground", "1"), ("_grid", "0"), ("_edge", "0"), ("_bg_c", "0"), ("_bg_a", "0"), ("_scale", "1 1 1"), ("_cell", "1")]),
];

/// The order MagicaVoxel writes the keys of one kind of rOBJ in (after `_type`), if it has one.
pub fn robj_key_order(kind: &str) -> Option<&'static [(&'static str, &'static str)]> {
    MAGICAVOXEL_ROBJ.iter().find(|(t, _)| *t == kind).map(|(_, keys)| *keys)
}

/// How a setting's value becomes the text of an rOBJ key: each is the exact inverse of how
/// `settings_from_vox` reads that key.
#[derive(Clone, Copy)]
enum Codec {
    /// A number: the file holds the setting times this (sun size is `_area` × 30, so 1/30).
    Num(f64),
    /// One number of several in the text ("pitch yaw"): this position, the others kept.
    Part(usize),
    /// Exposure: the file holds the multiplier, the setting is in stops.
    Expo,
    /// Bloom stretch: the file's 0 (round) is our 0.5.
    Aspect,
    /// A colour as it is, "r g b" 0-255.
    Colour,
    /// A colour from MagicaVoxel's colour picker: sRGB in the file, linear light here.
    Light,
    /// A switch: "1" or "0".
    Flag,
    /// A choice: "1" when the setting is this text, otherwise "0".
    Is(&'static str),
    /// The sky: "0" uniform, "1" atmosphere, "2" HDR image.
    Sky,
    /// A number that is only there when it matters: no setting, no key (and the other way
    /// round). Its text is "" when unset; saving "" takes the key out.
    Opt,
    /// One of a list of names, as it is.
    Name(&'static [&'static str]),
    /// Some of a list of names, with commas between; none, no key.
    Names(&'static [&'static str]),
    /// Any text; empty, no key.
    Text,
}

/// The names in `text` (with commas between) that are in the list, in its order.
fn some_of(names: &[&str], text: &str) -> String {
    names.iter().filter(|n| text.split(',').any(|t| t.trim() == **n)).copied().collect::<Vec<_>>().join(",")
}

struct Slot {
    setting: &'static str,
    /// The rOBJ `_type` and the key in it.
    kind: &'static str,
    key: &'static str,
    codec: Codec,
}

const fn slot(setting: &'static str, kind: &'static str, key: &'static str, codec: Codec) -> Slot {
    Slot { setting, kind, key, codec }
}

/// Every render setting that is saved in the .vox, and where. The first block is MagicaVoxel's
/// own rOBJ keys, which it reads back; the second is settings MagicaVoxel has no place for, kept
/// in Magic Mirror's own rOBJ (`_magic_mirror`, which MagicaVoxel ignores) next to the camera
/// keys. Not here, on purpose: the camera (`cam.*` apart from aperture and focus; it is saved by
/// storing a camera slot or as camera keys), lights (the sidecar file), the output size, preview
/// and sample counts, playback and Denoise on/off (the app's own, kept from scene to scene), and
/// the seven sampling settings that are app preferences: the bounce counts and energy
/// (`rt.diffuse`, `rt.specular`, `rt.scatter`, `rt.energy`) and MIS-Reflect, MIS-Scatter and
/// TR-Shadow. The app shows the user's own values for those whatever the file says, so they
/// never make a scene unsaved and a file's `_bounce` is never rewritten: it stays as
/// MagicaVoxel (or a new scene's defaults) left it.
static SLOTS: &[Slot] = &[
    slot("sky.mode", "_env", "_mode", Codec::Sky),
    slot("sun.intensity", "_inf", "_i", Codec::Num(1.0)),
    slot("sun.color", "_inf", "_k", Codec::Light),
    slot("sun.pitch", "_inf", "_angle", Codec::Part(0)),
    slot("sun.yaw", "_inf", "_angle", Codec::Part(1)),
    slot("sun.size", "_inf", "_area", Codec::Num(1.0 / 30.0)),
    slot("sun.disk", "_inf", "_disk", Codec::Flag),
    slot("sky.intensity", "_uni", "_i", Codec::Num(1.0)),
    slot("sky.color", "_uni", "_k", Codec::Light),
    slot("hdr.intensity", "_ibl", "_i", Codec::Num(1.0)),
    slot("hdr.rotation", "_ibl", "_angle", Codec::Part(0)),
    slot("atm.rayleighDensity", "_atm", "_ray_d", Codec::Num(1.0)),
    slot("atm.rayleighColor", "_atm", "_ray_k", Codec::Colour),
    slot("atm.mieDensity", "_atm", "_mie_d", Codec::Num(1.0)),
    slot("atm.mieColor", "_atm", "_mie_k", Codec::Colour),
    slot("atm.mieG", "_atm", "_mie_g", Codec::Num(1.0)),
    slot("fog.density", "_fog_uni", "_d", Codec::Num(1.0)),
    slot("fog.color", "_fog_uni", "_k", Codec::Light),
    slot("fog.g", "_fog_uni", "_g", Codec::Num(1.0)),
    slot("cam.aperture", "_lens", "_aperture", Codec::Num(1.0)),
    slot("post.exposure", "_film", "_expo", Codec::Expo),
    slot("post.vignette", "_film", "_vig", Codec::Num(1.0)),
    slot("post.tonemap", "_film", "_aces", Codec::Is("aces")),
    slot("post.gamma", "_film", "_gam", Codec::Num(1.0)),
    slot("bloom.mix", "_bloom", "_mix", Codec::Num(1.0)),
    slot("bloom.scale", "_bloom", "_scale", Codec::Num(1.0)),
    slot("bloom.aspect", "_bloom", "_aspect", Codec::Aspect),
    slot("bloom.threshold", "_bloom", "_threshold", Codec::Num(1.0)),
    slot("ground.color", "_ground", "_color", Codec::Light),
    slot("ground.horizon", "_ground", "_hor", Codec::Num(0.1)),
    slot("bg.color", "_bg", "_color", Codec::Light),
    slot("ground.enabled", "_setting", "_ground", Codec::Flag),
    slot("bg.mode", "_setting", "_bg_c", Codec::Is("color")),
    // Magic Mirror's own.
    slot("sun.enabled", KEYS_ROBJ, "_sun_on", Codec::Flag),
    slot("atm.intensity", KEYS_ROBJ, "_atm_i", Codec::Num(1.0)),
    slot("cam.focus", KEYS_ROBJ, "_focus", Codec::Num(1.0)),
    slot("post.tonemap", KEYS_ROBJ, "_reinhard", Codec::Is("reinhard")),
    slot("dn.strength", KEYS_ROBJ, "_dn_strength", Codec::Num(1.0)),
    slot("rt.stochastic", KEYS_ROBJ, "_stochastic", Codec::Flag),
    slot("rt.shadow", KEYS_ROBJ, "_shadow", Codec::Flag),
    slot("rt.antiAliasing", KEYS_ROBJ, "_aa", Codec::Flag),
    slot("rt.pixelated", KEYS_ROBJ, "_pixelated", Codec::Flag),
    slot("shape.mode", KEYS_ROBJ, "_shape", Codec::Name(&crate::settings::SHAPES)),
    slot("shape.round", KEYS_ROBJ, "_shape_round", Codec::Num(1.0)),
    // (MagicaVoxel's _lens has _blade_n and _blade_r. They aren't read: they never
    // did anything here, and a scene that has them must keep rendering as it did.)
    slot("cam.blades", KEYS_ROBJ, "_blades", Codec::Num(1.0)),
    slot("cam.bladeRotation", KEYS_ROBJ, "_blade_turn", Codec::Num(1.0)),
    slot("rt.clamp", KEYS_ROBJ, "_clamp", Codec::Num(1.0)),
    slot("mb.enabled", KEYS_ROBJ, "_mb", Codec::Flag),
    slot("mb.shutter", KEYS_ROBJ, "_mb_shutter", Codec::Num(1.0)),
    slot("mb.steps", KEYS_ROBJ, "_mb_steps", Codec::Num(1.0)),
    slot("out.alpha", KEYS_ROBJ, "_alpha", Codec::Flag),
    slot("ground.shadowCatcher", KEYS_ROBJ, "_shadow_catcher", Codec::Flag),
    slot("out.passes", KEYS_ROBJ, "_passes", Codec::Names(&crate::settings::PASSES)),
    slot("grid.enabled", KEYS_ROBJ, "_lines", Codec::Flag),
    slot("grid.spacing", KEYS_ROBJ, "_lines_spacing", Codec::Num(1.0)),
    slot("grid.width", KEYS_ROBJ, "_lines_width", Codec::Num(1.0)),
    slot("grid.color", KEYS_ROBJ, "_lines_color", Codec::Light),
    slot("outline.enabled", KEYS_ROBJ, "_outline", Codec::Flag),
    slot("outline.width", KEYS_ROBJ, "_outline_width", Codec::Num(1.0)),
    slot("outline.color", KEYS_ROBJ, "_outline_color", Codec::Light),
    slot("outline.objects", KEYS_ROBJ, "_outline_objects", Codec::Flag),
    slot("outline.depth", KEYS_ROBJ, "_outline_depth", Codec::Flag),
    slot("outline.creases", KEYS_ROBJ, "_outline_creases", Codec::Flag),
    slot("toon.enabled", KEYS_ROBJ, "_toon", Codec::Flag),
    slot("toon.bands", KEYS_ROBJ, "_toon_bands", Codec::Num(1.0)),
    slot("toon.softness", KEYS_ROBJ, "_toon_soft", Codec::Num(1.0)),
    slot("post.temperature", KEYS_ROBJ, "_temperature", Codec::Num(1.0)),
    slot("post.tint", KEYS_ROBJ, "_tint", Codec::Num(1.0)),
    slot("post.distortion", KEYS_ROBJ, "_distortion", Codec::Num(1.0)),
    slot("post.chromatic", KEYS_ROBJ, "_chromatic", Codec::Num(1.0)),
    slot("post.lut", KEYS_ROBJ, "_lut", Codec::Text),
    slot("post.lutStrength", KEYS_ROBJ, "_lut_strength", Codec::Num(1.0)),
    slot("pixel.enabled", KEYS_ROBJ, "_pixel", Codec::Flag),
    slot("pixel.size", KEYS_ROBJ, "_pixel_size", Codec::Num(1.0)),
    slot("pixel.palette", KEYS_ROBJ, "_pixel_palette", Codec::Text),
    slot("pixel.colors", KEYS_ROBJ, "_pixel_colors", Codec::Text),
    slot("pixel.dither", KEYS_ROBJ, "_pixel_dither", Codec::Num(1.0)),
    slot("post.grain", KEYS_ROBJ, "_grain", Codec::Num(1.0)),
    slot("post.grainSize", KEYS_ROBJ, "_grain_size", Codec::Num(1.0)),
    // The ground's height when it isn't the scene's lowest voxel (settings::GROUND_HEIGHT).
    slot(crate::settings::GROUND_HEIGHT, KEYS_ROBJ, "_ground_z", Codec::Opt),
];

/// A number the way MagicaVoxel writes one: up to six decimals, no trailing zeros.
fn num_text(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    format!("{}", if r == 0.0 || !r.is_finite() { 0.0 } else { r })
}

/// A 0-1 colour as "r g b", 0-255.
fn colour_text(c: [f64; 3]) -> String {
    let mut b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as i64);
    // "0 0 1" would read back as 0-1 values (full blue): the darkest colours are black.
    if b.iter().all(|&v| v <= 1) {
        b = [0; 3];
    }
    format!("{} {} {}", b[0], b[1], b[2])
}

/// The text of a slot's key (for `Part`, of its one number) for the settings `s`; a setting `s`
/// lacks has its default.
fn slot_text(slot: &Slot, s: &crate::settings::Snapshot) -> String {
    let def = crate::setting_defs::def(slot.setting).map(|d| d.default_value()).unwrap_or(Value::Null);
    let n = || s.num(slot.setting, def.as_f64().unwrap_or(0.0));
    let c = || s.vec(slot.setting, [0, 1, 2].map(|i| def.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0)));
    let text = || s.string(slot.setting, def.as_str().unwrap_or(""));
    let flag = |on: bool| if on { "1".to_string() } else { "0".to_string() };
    match slot.codec {
        Codec::Num(k) => num_text(n() * k),
        Codec::Part(_) => num_text(n()),
        Codec::Expo => num_text(2f64.powf(n())),
        Codec::Aspect => num_text((n() - 0.5) * 2.0),
        Codec::Colour => colour_text(c()),
        Codec::Light => colour_text(c().map(|v| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 })),
        Codec::Flag => flag(s.boolean(slot.setting, def.as_bool().unwrap_or(false))),
        Codec::Is(what) => flag(text() == what),
        Codec::Opt => s.0.get(slot.setting).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).map(num_text).unwrap_or_default(),
        Codec::Name(_) => text(),
        // The scene's own colours are worked out from the scene each time, not saved.
        Codec::Text if slot.setting == "pixel.colors" && s.string("pixel.palette", "scene") == "scene" => String::new(),
        // (No "|": `settings_fingerprint` puts one between settings.)
        Codec::Text => text().replace('|', "/"),
        Codec::Names(names) => some_of(names, &text()),
        Codec::Sky => match text().as_str() {
            "uniform" => "0".into(),
            "hdr" => "2".into(),
            _ => "1".into(),
        },
    }
}

/// The settings that are saved in the .vox, as one text: when it changes, the scene has
/// something to save. (Compared against the text taken when the scene was opened or saved,
/// rather than against the file, so settings the app carries from scene to scene don't make a
/// scene that was only opened look changed.)
pub fn settings_fingerprint(s: &crate::settings::Snapshot) -> String {
    let mut out = String::with_capacity(SLOTS.len() * 8);
    for slot in SLOTS {
        out.push_str(&slot_text(slot, s));
        out.push('|');
    }
    out
}

/// The settings whose part of two fingerprints differs (for the log: what made a scene unsaved).
pub fn fingerprint_changes(before: &str, now: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for (slot, _) in SLOTS.iter().zip(before.split('|').zip(now.split('|'))).filter(|(_, (a, b))| a != b) {
        if !out.contains(&slot.setting) {
            out.push(slot.setting);
        }
    }
    out
}

/// The slots whose text for `s` isn't the text for what the file holds. A key the file lacks (or
/// that can't be read) counts as holding the default, and the comparison is of the text that
/// would be written, so a scene that was only opened never differs and nothing in it is
/// rewritten, whatever way its numbers were spelt.
fn settings_edits(file: &VoxFile, s: &crate::settings::Snapshot) -> Vec<(&'static Slot, String)> {
    let stored = crate::settings::Snapshot(settings_from_vox(file));
    SLOTS.iter().filter_map(|slot| Some((slot, slot_text(slot, s))).filter(|(_, now)| *now != slot_text(slot, &stored))).collect()
}

/// The render settings differ from what the file holds, so a save would write them.
pub fn settings_differ(file: &VoxFile, s: &crate::settings::Snapshot) -> bool {
    !settings_edits(file, s).is_empty()
}

fn put(d: &mut Dict, slot: &Slot, text: String) {
    match slot.codec {
        Codec::Part(i) => {
            let mut parts: Vec<String> = d.get(slot.key).map(|v| v.split_whitespace().map(String::from).collect()).unwrap_or_default();
            // "pitch yaw" needs both to be read back.
            while parts.len() < (i + 1).max(2) {
                parts.push("0".into());
            }
            parts[i] = text;
            d.insert(slot.key.into(), parts.join(" "));
        }
        Codec::Opt | Codec::Names(_) | Codec::Text if text.is_empty() => {
            d.remove(slot.key);
        }
        _ => {
            d.insert(slot.key.into(), text);
        }
    }
}

/// Put changed render settings into the file's rOBJ dictionaries: only the keys whose values
/// changed, leaving every other key (ozone, grid, edges, the HDR path...) and every other rOBJ as
/// it is. An rOBJ the file lacks is made whole: MagicaVoxel's keys with its defaults, and the
/// settings as they are now. True if the file changed, so its rOBJ chunks need writing
/// (`vox_write::save` then rewrites just the ones that differ).
pub fn settings_to_vox(file: &mut VoxFile, s: &crate::settings::Snapshot) -> bool {
    let edits = settings_edits(file, s);
    for (slot, text) in &edits {
        let at = match file.render_objects.iter().position(|d| d.get("_type").is_some_and(|t| t == slot.kind)) {
            Some(i) => i,
            None => {
                let mut d = Dict::new();
                d.insert("_type".into(), slot.kind.into());
                for (k, v) in robj_key_order(slot.kind).unwrap_or(&[]) {
                    d.insert((*k).into(), (*v).into());
                }
                if slot.kind != KEYS_ROBJ {
                    for other in SLOTS.iter().filter(|o| o.kind == slot.kind) {
                        put(&mut d, other, slot_text(other, s));
                    }
                }
                file.render_objects.push(d);
                file.render_objects.len() - 1
            }
        };
        put(&mut file.render_objects[at], slot, text.clone());
        // Taking out the last key of Magic Mirror's own entry takes the entry out.
        if file.render_objects[at].len() <= 1 && slot.kind == KEYS_ROBJ {
            file.render_objects.remove(at);
        }
    }
    !edits.is_empty()
}

/// The rOBJ entry holding what MagicaVoxel has no place for: Magic Mirror's camera keyframes
/// (src/anim/camera.ts), the timeline end and a few render settings (see SLOTS).
pub const KEYS_ROBJ: &str = "_magic_mirror";

/// Put camera keys and the timeline end into the file's render settings (taken out when there
/// are none; the entry itself goes when nothing else is in it).
pub fn keys_to_vox(file: &mut VoxFile, keys: &str, end: f64) {
    let at = file.render_objects.iter().position(|d| d.get("_type").is_some_and(|t| t == KEYS_ROBJ));
    let empty = serde_json::from_str::<Vec<Value>>(keys).map(|k| k.is_empty()).unwrap_or(true);
    if empty && end <= 0.0 {
        if let Some(i) = at {
            let d = &mut file.render_objects[i];
            d.remove("_cam_keys");
            d.remove("_end");
            if d.len() <= 1 {
                file.render_objects.remove(i);
            }
        }
        return;
    }
    let i = at.unwrap_or_else(|| {
        let mut d = Dict::new();
        d.insert("_type".into(), KEYS_ROBJ.into());
        file.render_objects.push(d);
        file.render_objects.len() - 1
    });
    file.render_objects[i].insert("_cam_keys".into(), keys.into());
    file.render_objects[i].insert("_end".into(), format!("{}", end.max(0.0) as i64));
}

fn camera_slot(file: &VoxFile, id: i32) -> Option<&Dict> {
    file.cameras.iter().find(|c| c.0 == id).map(|c| &c.1)
}

/// A slot someone stored: unused ones have radius 0 (and still a frustum, 0.414 in
/// perspective, so that can't tell). Stored orthographic slots keep a far radius too.
fn stored(d: &Dict) -> bool {
    nums(d.get("_radius")).first().is_some_and(|&r| r > 0.0)
}

/// Camera slots from MagicaVoxel's exported camera text (`camera : { _id = '0' _mode = 'orth'
/// … }`, one block per slot), as (id, attributes) in the order given.
pub fn parse_camera_text(text: &str) -> Vec<(i32, Dict)> {
    let mut out = vec![];
    for block in text.split("camera").skip(1) {
        let Some(body) = block.split_once('{').and_then(|(_, b)| b.split_once('}')).map(|(b, _)| b) else { continue };
        let mut d = Dict::new();
        for line in body.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim().trim_matches(|c| c == '\'' || c == '"'));
            if k.starts_with('_') {
                d.insert(k.to_string(), v.to_string());
            }
        }
        if let Some(id) = d.remove("_id").and_then(|v| v.parse::<i32>().ok()) {
            out.push((id, d));
        }
    }
    out
}

/// Ids of the camera slots someone stored (unused slots are all zeros).
pub fn stored_camera_slots(file: &VoxFile) -> Vec<i32> {
    let mut ids: Vec<i32> = file.cameras.iter().filter(|c| stored(&c.1)).map(|c| c.0).collect();
    ids.sort();
    ids
}

/// Camera settings from one of MagicaVoxel's ten camera slots (empty if it was never stored).
pub fn camera_from_slot(file: &VoxFile, id: i32) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(cam) = camera_slot(file, id).filter(|d| nums(d.get("_radius")).first().is_some_and(|&r| r > 0.0)) else { return out };
    let focus = nums(cam.get("_focus"));
    let ang = nums(cam.get("_angle"));
    if focus.len() == 3 {
        out.insert("cam.target".into(), json!(focus));
    }
    // Stored pitch is negative when looking down; stored yaw is the panel yaw negated.
    if ang.len() >= 2 {
        out.insert("cam.pitch".into(), json!((-ang[0]).clamp(-89.0, 89.0)));
        out.insert("cam.yaw".into(), json!(wrap(ang[1] + YAW_OFFSET)));
    }
    // Roll is stored with the sign flipped too (file 98.5 shows as -98.5 in the panel).
    out.insert("cam.roll".into(), json!(0.0 - ang.get(2).copied().unwrap_or(0.0)));
    if let Some(&fov) = nums(cam.get("_fov")).first() {
        out.insert("cam.fov".into(), json!(fov));
    }
    let mode = cam.get("_mode").map(|s| s.as_str()).unwrap_or("pers");
    if mode == "orth" || mode == "iso" {
        out.insert("cam.projection".into(), json!("orth"));
        if let Some(&f) = nums(cam.get("_frustum")).first() {
            out.insert("cam.orthoSize".into(), json!(f * 2.0));
        }
        out.insert("cam.distance".into(), json!(2000.0));
    } else {
        let pano = cam.get(PANO_KEY).is_some_and(|v| v == "1");
        out.insert("cam.projection".into(), json!(if pano { "pano" } else { "pers" }));
        out.insert("cam.distance".into(), json!(nums(cam.get("_radius"))[0]));
    }
    out
}

/// Marks a camera slot as a panorama, which MagicaVoxel's slots have no mode for: it is stored as
/// a perspective camera (what MagicaVoxel shows) with this key beside it.
const PANO_KEY: &str = "_mm_pano";

/// The other way: a MagicaVoxel camera slot from camera settings, keeping the slot's other keys.
pub fn slot_from_camera(s: &crate::settings::Snapshot, existing: Option<&Dict>) -> Dict {
    let r = |n: f64| format!("{}", (n * 1000.0).round() / 1000.0);
    let orth = s.string("cam.projection", "pers") == "orth";
    let t = s.vec("cam.target", [0.0; 3]);
    let mut out = existing.cloned().unwrap_or_default();
    out.insert("_mode".into(), if orth { "orth".into() } else { "pers".into() });
    if s.string("cam.projection", "pers") == "pano" {
        out.insert(PANO_KEY.into(), "1".into());
    } else {
        out.remove(PANO_KEY);
    }
    out.insert("_focus".into(), t.iter().map(|&v| r(v)).collect::<Vec<_>>().join(" "));
    out.insert("_angle".into(), format!("{} {} {}", r(-s.num("cam.pitch", 30.0)), r(wrap(s.num("cam.yaw", -135.0) - YAW_OFFSET)), r(0.0 - s.num("cam.roll", 0.0))));
    let keep = existing.and_then(|e| e.get("_radius")).filter(|v| v.parse::<f64>().is_ok_and(|x| x > 1.0)).cloned();
    out.insert("_radius".into(), if orth { keep.unwrap_or_else(|| "2000".into()) } else { r(s.num("cam.distance", 100.0)) });
    // Orthographic: half the view's height. Perspective: tan(fov / 2) (writing the ortho value
    // here made MagicaVoxel open the slot with a ~180° lens).
    out.insert("_frustum".into(), if orth { r(s.num("cam.orthoSize", 100.0) / 2.0) } else { format!("{}", ((s.num("cam.fov", 45.0).to_radians() / 2.0).tan() * 1e6).round() / 1e6) });
    out.insert("_fov".into(), r(s.num("cam.fov", 45.0)));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn camera_text_slots() {
        let t = "camera : {\n    _id = '0'\n    _mode = 'orth'\n    _focus = '-1.8 12.5 3.1'\n    _angle = '-54.1 316.8 0'\n    _radius = '3282.07'\n    _frustum = '60.6'\n    _fov = '45'\n}\ncamera : {\n    _id = '2'\n    _mode = 'pers'\n    _focus = '0 0 0'\n    _angle = '0 0 0'\n    _radius = '0'\n    _frustum = '0.414214'\n    _fov = '45'\n}\n";
        let slots = super::parse_camera_text(t);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].0, 0);
        assert_eq!(slots[0].1["_frustum"], "60.6");
        assert!(super::stored(&slots[0].1));
        assert!(!super::stored(&slots[1].1));
    }

    fn atm_file(pairs: &[(&str, &str)]) -> (Vec<u8>, crate::vox::VoxFile) {
        use crate::vox_write::{write_new, NewObject, NewScene};
        let kv = |p: &[(&str, &str)]| p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let mut render_objects = vec![kv(&[("_type", "_env"), ("_mode", "1")])];
        if !pairs.is_empty() {
            render_objects.push(kv(pairs));
        }
        let bytes = write_new(&NewScene { objects: vec![NewObject { name: "a".into(), size: [1, 1, 1], voxels: vec![[0, 0, 0, 1]], translation: None, rotation: None }], render_objects, ..Default::default() });
        let file = crate::vox::parse(&bytes).unwrap();
        (bytes, file)
    }

    /// What the app renders with after opening: every default, then the file's values.
    fn opened(file: &crate::vox::VoxFile) -> crate::settings::Snapshot {
        let mut s = crate::settings::Snapshot(Default::default());
        for d in crate::setting_defs::DEFS {
            s.set(d.key, d.default_value());
        }
        for (k, v) in super::settings_from_vox(file) {
            s.set(&k, v);
        }
        s
    }

    const ATM: [(&str, &str); 8] = [("_type", "_atm"), ("_ray_d", "0.3"), ("_ray_k", "45 104 255"), ("_mie_d", "0.55"), ("_mie_k", "255 200 150"), ("_mie_g", "0.7"), ("_o3_d", "0.25"), ("_o3_k", "105 255 110")];

    /// Every `_atm` key the renderer models is read; Mie colour among them.
    #[test]
    fn atmosphere_is_read() {
        let (_, file) = atm_file(&ATM);
        let s = opened(&file);
        assert_eq!((s.num("atm.rayleighDensity", 0.0), s.num("atm.mieDensity", 0.0), s.num("atm.mieG", 0.0)), (0.3, 0.55, 0.7));
        let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
        assert!(close(s.vec("atm.mieColor", [0.0; 3]), [1.0, 200.0 / 255.0, 150.0 / 255.0]));
        assert!(close(s.vec("atm.rayleighColor", [0.0; 3]), [45.0 / 255.0, 104.0 / 255.0, 1.0]));
        // Without the key, Mie colour is the default white.
        let (_, plain) = atm_file(&[("_type", "_atm"), ("_mie_d", "0.2")]);
        assert_eq!(opened(&plain).vec("atm.mieColor", [0.0; 3]), [1.0; 3]);
    }

    /// A scene that was only opened saves byte for byte, with or without `_atm` (the default
    /// Rayleigh colour 0.176, 0.408, 1 is "45 104 255" to within rounding).
    #[test]
    fn untouched_atmosphere_is_not_rewritten() {
        for pairs in [&ATM[..], &[], &[("_type", "_atm"), ("_ray_k", "45 104 255")], &[("_type", "_atm"), ("_mie_k", "oops")]] {
            let (bytes, mut file) = atm_file(pairs);
            let s = opened(&file);
            assert!(!super::settings_differ(&file, &s), "{pairs:?}");
            assert!(!super::settings_to_vox(&mut file, &s), "{pairs:?}");
            assert!(crate::vox_write::save(&bytes, &file, &Default::default()) == bytes, "{pairs:?}");
        }
        // Nor does a file whose settings are the schema's own defaults.
        let (_, file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("atm.rayleighColor", serde_json::json!([0.176, 0.408, 1.0]));
        assert!(!super::settings_differ(&file, &s));
    }

    /// A changed Mie colour is written to `_mie_k` and read back the same; the keys that didn't
    /// change keep their text, and ozone (not modelled) is kept as it was.
    #[test]
    fn mie_colour_round_trips_and_ozone_is_kept() {
        let (bytes, mut file) = atm_file(&ATM);
        let mut s = opened(&file);
        s.set("atm.mieColor", serde_json::json!([1.0, 0.5, 0.2]));
        s.set("atm.mieG", serde_json::json!(0.91));
        assert!(super::settings_differ(&file, &s));
        assert!(super::settings_to_vox(&mut file, &s));
        let saved = crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() });
        let again = crate::vox::parse(&saved).unwrap();
        let atm = again.render_object("_atm").unwrap();
        let expect = [("_ray_d", "0.3"), ("_ray_k", "45 104 255"), ("_mie_d", "0.55"), ("_mie_k", "255 128 51"), ("_mie_g", "0.91"), ("_o3_d", "0.25"), ("_o3_k", "105 255 110")];
        assert_eq!(atm.len(), expect.len() + 1);
        for (k, v) in expect {
            assert_eq!(atm[k], v, "{k}");
        }
        assert_eq!(again.render_objects.len(), 2);
        let back = opened(&again);
        let (want, got) = ([1.0, 0.5, 0.2], back.vec("atm.mieColor", [0.0; 3]));
        assert!((0..3).all(|i| (want[i] - got[i]).abs() <= 0.5 / 255.0), "{got:?}");
        assert_eq!(back.num("atm.mieG", 0.0), 0.91);
        // Saved and reopened, nothing is left to write.
        assert!(!super::settings_differ(&again, &back) && !super::settings_differ(&again, &s));
    }

    /// A file with no `_atm` gets a whole one, holding what was changed; a nearly black colour
    /// isn't written as "0 0 1", which would read back as full blue.
    #[test]
    fn atmosphere_is_added_when_the_file_has_none() {
        let (bytes, mut file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("atm.mieColor", serde_json::json!([0.0, 0.0, 0.004]));
        s.set("atm.mieDensity", serde_json::json!(1.25));
        assert!(super::settings_to_vox(&mut file, &s));
        let again = crate::vox::parse(&crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() })).unwrap();
        let atm = again.render_object("_atm").unwrap();
        assert_eq!((atm["_mie_k"].as_str(), atm["_mie_d"].as_str()), ("0 0 0", "1.25"));
        // The rest of it is MagicaVoxel's defaults (the Rayleigh colour the app shows is the same).
        assert_eq!((atm["_ray_d"].as_str(), atm["_ray_k"].as_str(), atm["_mie_g"].as_str(), atm["_o3_d"].as_str(), atm["_o3_k"].as_str(), atm.len()), ("0.4", "45 104 255", "0.85", "0", "105 255 110", 8));
        assert_eq!(opened(&again).vec("atm.mieColor", [9.0; 3]), [0.0; 3]);
        assert_eq!(again.render_object("_env").unwrap()["_mode"], "1");
    }

    /// The scenes MagicaVoxel 0.99.7 saved (test-scenes/reference/match), as (name, bytes).
    fn references() -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir("../test-scenes/reference/match")
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "vox"))
            .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
            .collect();
        out.sort();
        assert!(out.len() >= 30, "the reference scenes are missing");
        out
    }

    /// Each chunk of a file, header included.
    fn chunks<'a>(bytes: &'a [u8], file: &crate::vox::VoxFile) -> Vec<(&'a [u8], &'a [u8])> {
        file.chunks.iter().map(|c| (&bytes[c.start..c.start + 4], &bytes[c.start..c.end])).collect()
    }

    /// The `_type` of an rOBJ chunk (header included).
    fn kind(chunk: &[u8]) -> String {
        let d = crate::vox::parse(&[b"VOX \xc8\0\0\0MAIN\0\0\0\0".as_slice(), &(chunk.len() as i32).to_le_bytes(), chunk].concat()).unwrap();
        d.render_objects[0]["_type"].clone()
    }

    /// A value for a slot's setting other than `now`, that its control could give.
    fn another(slot: &super::Slot, s: &crate::settings::Snapshot) -> serde_json::Value {
        use super::Codec::*;
        use serde_json::json;
        match slot.codec {
            Num(_) | Part(_) | Expo | Aspect => json!(((s.num(slot.setting, 0.0) * 0.5 + 0.11) * 1e4).round() / 1e4),
            Colour | Light => {
                let c = s.vec(slot.setting, [0.0; 3]);
                json!([0.2 + c[0] * 0.5, 0.9 - c[1] * 0.5, 0.35])
            }
            Flag => json!(!s.boolean(slot.setting, false)),
            Opt => json!(s.num(slot.setting, 0.0).round() - 7.0),
            Is(what) => json!(if s.string(slot.setting, "") == what { "none" } else { what }),
            Names(names) => json!(if s.string(slot.setting, "").is_empty() { names[1..3].join(",") } else { String::new() }),
            Name(names) => json!(names.iter().find(|n| **n != s.string(slot.setting, names[0])).unwrap()),
            Text => json!(format!("{}x", s.string(slot.setting, ""))),
            Sky => json!(match s.string(slot.setting, "").as_str() {
                "uniform" => "atmosphere",
                "atmosphere" => "hdr",
                _ => "uniform",
            }),
        }
    }

    /// Two settings values are the same to within what the file's text can hold.
    fn same(a: &serde_json::Value, b: &serde_json::Value) -> bool {
        match (a.as_array(), b.as_array()) {
            (Some(x), Some(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| (p.as_f64().unwrap() - q.as_f64().unwrap()).abs() < 0.012),
            _ => match (a.as_f64(), b.as_f64()) {
                // (Sun size is stored as a thirtieth, to six decimals.)
                (Some(x), Some(y)) => (x - y).abs() < 5e-5,
                _ => a == b,
            },
        }
    }

    /// The table is whole: every setting it names exists, no key is given two meanings, and
    /// every MagicaVoxel key it writes is one MagicaVoxel has, in an rOBJ it has.
    #[test]
    fn slots_name_real_settings_and_magicavoxel_keys() {
        for (i, slot) in super::SLOTS.iter().enumerate() {
            // (An optional setting has no default, so `prism render --set` doesn't know it.)
            assert!(crate::setting_defs::def(slot.setting).is_some() || matches!(slot.codec, super::Codec::Opt), "{}", slot.setting);
            if slot.kind != super::KEYS_ROBJ {
                let keys = super::robj_key_order(slot.kind).unwrap_or_else(|| panic!("{}", slot.kind));
                assert!(keys.iter().any(|(k, _)| *k == slot.key), "{} {}", slot.kind, slot.key);
            }
            for other in &super::SLOTS[..i] {
                let parts = matches!((slot.codec, other.codec), (super::Codec::Part(a), super::Codec::Part(b)) if a != b);
                assert!(parts || (slot.kind, slot.key) != (other.kind, other.key), "{} {} twice", slot.kind, slot.key);
            }
        }
    }

    /// What MagicaVoxel wrote is what would be written: for every reference file and every key
    /// the app saves, the text made from the value that was read is the file's own text. So is
    /// the default text a new scene carries.
    #[test]
    fn written_text_is_magicavoxels_own() {
        let mut files: Vec<(String, crate::vox::VoxFile)> = references().into_iter().map(|(n, b)| (n, crate::vox::parse(&b).unwrap())).collect();
        files.push(("a new scene".into(), crate::vox::parse(&crate::vox_write::new_scene()).unwrap()));
        for (name, file) in &files {
            let s = opened(file);
            for slot in super::SLOTS.iter().filter(|s| s.kind != super::KEYS_ROBJ) {
                let stored = &file.render_object(slot.kind).unwrap()[slot.key];
                let stored = match slot.codec {
                    super::Codec::Part(i) => stored.split_whitespace().nth(i).unwrap().to_string(),
                    _ => stored.clone(),
                };
                assert_eq!(super::slot_text(slot, &s), stored, "{name} {} {}", slot.kind, slot.key);
            }
        }
    }

    /// The render settings a new scene carries are the ones MagicaVoxel saved, kind for kind and
    /// key for key in its order, with its text; the values that differ are the ones those
    /// scenes were made to test (sun, sky, fog), which a new scene has at MagicaVoxel's defaults.
    #[test]
    fn default_render_settings_are_the_donors() {
        let set_per_scene = [("_env", "_mode"), ("_inf", "_i"), ("_inf", "_k"), ("_inf", "_angle"), ("_inf", "_area"), ("_uni", "_i"), ("_uni", "_k"), ("_atm", "_ray_d"), ("_atm", "_mie_d"), ("_fog_uni", "_d"), ("_fog_uni", "_g"), ("_film", "_expo")];
        for (name, bytes) in references() {
            let file = crate::vox::parse(&bytes).unwrap();
            let stored: Vec<Vec<(String, String)>> = chunks(&bytes, &file).iter().filter(|c| c.0 == b"rOBJ").map(|c| crate::vox_write::stored_pairs(&c.1[12..]).unwrap()).collect();
            assert_eq!(stored.len(), super::MAGICAVOXEL_ROBJ.len(), "{name}");
            for (d, (kind, keys)) in stored.iter().zip(super::MAGICAVOXEL_ROBJ) {
                assert_eq!(d[0], ("_type".to_string(), kind.to_string()), "{name}");
                assert_eq!(d[1..].iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), keys.iter().map(|k| k.0).collect::<Vec<_>>(), "{name} {kind}");
                for ((k, v), (_, default)) in d[1..].iter().zip(keys.iter()) {
                    assert!(v == default || set_per_scene.contains(&(*kind, k.as_str())), "{name} {kind} {k}: {v} is not {default}");
                }
            }
        }
    }

    /// A scene MagicaVoxel saved, opened and saved without a change, is the same file byte for
    /// byte, even when the save is told the render settings changed.
    #[test]
    fn reference_scenes_save_untouched_byte_for_byte() {
        for (name, bytes) in references() {
            let mut file = crate::vox::parse(&bytes).unwrap();
            let s = opened(&file);
            assert!(!super::settings_differ(&file, &s), "{name}");
            assert!(!super::settings_to_vox(&mut file, &s), "{name}");
            assert!(crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() }) == bytes, "{name}");
        }
    }

    /// One setting changed in a scene MagicaVoxel saved, then saved and opened again: the new
    /// value is there, every other setting is as it was, and the only bytes of the file that
    /// changed are that setting's rOBJ chunk (plus Magic Mirror's own, added for settings
    /// MagicaVoxel has no place for). Every setting the app saves, in three of the scenes.
    #[test]
    fn each_setting_round_trips_through_a_reference_scene() {
        let all = references();
        for (name, bytes) in all.iter().filter(|(n, _)| ["sky-atm-sun25.vox", "fog-d030.vox", "sky-uni-blue-sun.vox"].contains(&n.as_str())) {
            let original = crate::vox::parse(bytes).unwrap();
            let before = opened(&original);
            // (Pixel art's colours are saved only with a palette other than the scene's own: tests/look.rs.)
            for slot in super::SLOTS.iter().filter(|s| s.setting != "pixel.colors") {
                let at = format!("{name} {}", slot.setting);
                let mut file = original.clone();
                let mut s = crate::settings::Snapshot(before.0.clone());
                let value = another(slot, &before);
                s.set(slot.setting, value.clone());
                assert!(super::settings_differ(&file, &s), "{at}");
                assert!(super::settings_fingerprint(&s) != super::settings_fingerprint(&before), "{at}");
                assert!(super::settings_to_vox(&mut file, &s), "{at}");
                let saved = crate::vox_write::save(bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() });
                let again = crate::vox::parse(&saved).unwrap();
                let after = opened(&again);
                for d in crate::setting_defs::DEFS {
                    let want = if d.key == slot.setting { &value } else { &before.0[d.key] };
                    assert!(same(&after.0[d.key], want), "{at}: {} is {} not {}", d.key, after.0[d.key], want);
                }
                // Nothing is left to save, and saving again changes nothing.
                assert!(!super::settings_differ(&again, &after) && !super::settings_differ(&again, &s), "{at}");
                assert_eq!(super::settings_fingerprint(&after), super::settings_fingerprint(&s), "{at}");
                assert!(crate::vox_write::save(&saved, &again, &crate::vox_write::Changes { render_objects: true, ..Default::default() }) == saved, "{at}");
                // Chunk by chunk: only the rOBJ chunks this setting lives in differ.
                let (old, new) = (chunks(bytes, &original), chunks(&saved, &again));
                let touched: Vec<&str> = super::SLOTS.iter().filter(|o| o.setting == slot.setting).map(|o| o.kind).collect();
                let mut changed = vec![];
                // (Magic Mirror's own chunk is new, after MagicaVoxel's last rOBJ.)
                let ours = |c: &(&[u8], &[u8])| c.0 == b"rOBJ" && kind(c.1) == super::KEYS_ROBJ;
                if let Some(i) = new.iter().position(ours) {
                    assert!(new[i - 1].0 == b"rOBJ" && new[i + 1].0 == b"rCAM", "{at}");
                    changed.push(super::KEYS_ROBJ.to_string());
                }
                let theirs: Vec<_> = new.iter().filter(|c| !ours(c)).collect();
                assert_eq!(theirs.len(), old.len(), "{at}");
                for (o, n) in old.iter().zip(&theirs) {
                    if o.1 != n.1 {
                        assert!(o.0 == b"rOBJ" && n.0 == b"rOBJ" && kind(o.1) == kind(n.1), "{at}");
                        changed.push(kind(n.1));
                    }
                }
                assert!(!changed.is_empty() && changed.iter().all(|k| touched.contains(&k.as_str())), "{at}: {changed:?}");
                // MagicaVoxel's chunks keep their place and their key order.
                for (i, (kind, keys)) in super::MAGICAVOXEL_ROBJ.iter().enumerate() {
                    let first = new.iter().position(|c| c.0 == b"rOBJ").unwrap();
                    let pairs = crate::vox_write::stored_pairs(&new[first + i].1[12..]).unwrap();
                    assert_eq!(pairs[0].1, *kind, "{at}");
                    assert_eq!(pairs[1..].iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), keys.iter().map(|k| k.0).collect::<Vec<_>>(), "{at}");
                }
            }
        }
    }

    /// The bounce counts, energy and the MIS and TR-Shadow switches are app preferences: the
    /// app shows the user's values over the file's, so they are never a change to save and the
    /// file's `_bounce` stays as it is.
    #[test]
    fn fingerprint_changes_name_the_settings() {
        let (_, file) = atm_file(&ATM);
        let mut s = opened(&file);
        let before = super::settings_fingerprint(&s);
        assert!(super::fingerprint_changes(&before, &before).is_empty());
        s.set("sun.size", serde_json::json!(12.5));
        s.set("post.tonemap", serde_json::json!("reinhard"));
        assert_eq!(super::fingerprint_changes(&before, &super::settings_fingerprint(&s)), vec!["sun.size", "post.tonemap"]);
    }

    #[test]
    fn sampling_preferences_are_not_saved() {
        let (_, bytes) = references().remove(0);
        let mut file = crate::vox::parse(&bytes).unwrap();
        let mut s = opened(&file);
        let before = super::settings_fingerprint(&s);
        for (k, v) in [("rt.diffuse", 10.0), ("rt.specular", 10.0), ("rt.scatter", 10.0), ("rt.energy", 7.0)] {
            s.set(k, serde_json::json!(v));
        }
        for k in ["rt.misReflect", "rt.misScatter", "rt.trShadow"] {
            s.set(k, serde_json::json!(true));
        }
        assert_eq!(super::settings_fingerprint(&s), before);
        assert!(!super::settings_differ(&file, &s) && !super::settings_to_vox(&mut file, &s));
        // Saved for another reason (fog), `_bounce` is still MagicaVoxel's bytes.
        s.set("fog.density", serde_json::json!(0.2));
        assert!(super::settings_to_vox(&mut file, &s));
        let saved = crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() });
        let again = crate::vox::parse(&saved).unwrap();
        let bounce = again.render_object("_bounce").unwrap();
        assert_eq!((bounce["_diffuse"].as_str(), bounce["_specular"].as_str(), bounce["_scatter"].as_str(), bounce["_energy"].as_str()), ("2", "5", "5", "3"));
        let differing: Vec<String> = chunks(&saved, &again).iter().zip(chunks(&bytes, &file)).filter(|(a, b)| a.1 != b.1).map(|(a, _)| kind(a.1)).collect();
        assert_eq!(differing, vec!["_fog_uni"]);
        assert!(super::SLOTS.iter().all(|s| s.kind != "_bounce" && !["rt.misReflect", "rt.misScatter", "rt.trShadow"].contains(&s.setting)));
    }

    /// The observed bug: a scene saved with the Atmosphere sky reopened as Uniform.
    #[test]
    fn sky_type_is_saved() {
        let (bytes, mut file) = atm_file(&[]);
        file.render_objects[0].insert("_mode".into(), "0".into());
        let bytes = crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() });
        let mut file = crate::vox::parse(&bytes).unwrap();
        let mut s = opened(&file);
        assert_eq!(s.string("sky.mode", ""), "uniform");
        for (mode, text) in [("atmosphere", "1"), ("hdr", "2"), ("uniform", "0")] {
            s.set("sky.mode", serde_json::json!(mode));
            assert!(super::settings_to_vox(&mut file, &s));
            let again = crate::vox::parse(&crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() })).unwrap();
            assert_eq!(again.render_object("_env").unwrap()["_mode"], text);
            assert_eq!(opened(&again).string("sky.mode", ""), mode);
        }
    }

    /// A file with none of MagicaVoxel's render settings (one the web app or `prism scenes`
    /// wrote): a changed setting brings its whole rOBJ, MagicaVoxel's keys in its order, holding
    /// the values on screen; the rOBJs nothing changed in are not made up.
    #[test]
    fn a_missing_render_setting_is_added_whole() {
        let (bytes, mut file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("sun.pitch", serde_json::json!(12.5));
        s.set("fog.density", serde_json::json!(0.02));
        assert!(super::settings_to_vox(&mut file, &s));
        let saved = crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() });
        let again = crate::vox::parse(&saved).unwrap();
        let stored: Vec<Vec<(String, String)>> = chunks(&saved, &again).iter().filter(|c| c.0 == b"rOBJ").map(|c| crate::vox_write::stored_pairs(&c.1[12..]).unwrap()).collect();
        let text = |d: &Vec<(String, String)>| d.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
        assert_eq!(stored.len(), 3);
        assert_eq!(text(&stored[0]), "_type=_env _mode=1");
        // The app's own defaults where the file said nothing: sun 0.7, yaw 50, size 3° (0.1).
        assert_eq!(text(&stored[1]), "_type=_inf _i=0.7 _k=255 255 255 _angle=12.5 50 _area=0.1 _disk=0");
        assert_eq!(text(&stored[2]), "_type=_fog_uni _d=0.02 _k=255 255 255 _g=0");
        let back = opened(&again);
        assert_eq!((back.num("sun.pitch", 0.0), back.num("sun.yaw", 0.0), back.num("fog.density", 0.0)), (12.5, 50.0, 0.02));
        assert!(!super::settings_differ(&again, &back));
    }

    /// Settings MagicaVoxel has no place for go in Magic Mirror's own rOBJ, next to the camera
    /// keys, and each survives the other being written or cleared.
    #[test]
    fn magic_mirrors_own_settings_share_the_camera_keys_entry() {
        let (bytes, mut file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("sun.enabled", serde_json::json!(false));
        s.set("post.tonemap", serde_json::json!("reinhard"));
        s.set("rt.pixelated", serde_json::json!(true));
        assert!(super::settings_to_vox(&mut file, &s));
        super::keys_to_vox(&mut file, "[{\"frame\":0}]", 24.0);
        let save = |file: &crate::vox::VoxFile| crate::vox::parse(&crate::vox_write::save(&bytes, file, &crate::vox_write::Changes { render_objects: true, ..Default::default() })).unwrap();
        let again = save(&file);
        let d = again.render_object(super::KEYS_ROBJ).unwrap();
        assert_eq!((d["_sun_on"].as_str(), d["_reinhard"].as_str(), d["_pixelated"].as_str(), d["_end"].as_str(), d.len()), ("0", "1", "1", "24", 6));
        // Reinhard is "ACES off" to MagicaVoxel.
        assert_eq!(again.render_object("_film").unwrap()["_aces"], "0");
        let back = opened(&again);
        assert_eq!((back.boolean("sun.enabled", true), back.string("post.tonemap", ""), back.boolean("rt.pixelated", false), back.num("anim.end", 0.0)), (false, "reinhard".into(), true, 24.0));
        assert!(!super::settings_differ(&again, &back));
        // Clearing the camera keys keeps the settings; the entry goes only when it is empty.
        super::keys_to_vox(&mut file, "[]", 0.0);
        let d = save(&file);
        let d = d.render_object(super::KEYS_ROBJ).unwrap();
        assert!(d.len() == 4 && !d.contains_key("_cam_keys") && d["_sun_on"] == "0");
        // MagicaVoxel switching ACES back on wins over a stale Reinhard.
        let at = file.render_objects.iter().position(|d| d["_type"] == "_film").unwrap();
        file.render_objects[at].insert("_aces".into(), "1".into());
        assert_eq!(opened(&file).string("post.tonemap", ""), "aces");
        file.render_objects[at].insert("_aces".into(), "0".into());
        assert_eq!(opened(&file).string("post.tonemap", ""), "reinhard");
    }

    /// The numbers are written the way MagicaVoxel writes them.
    #[test]
    fn numbers_are_written_plainly() {
        assert_eq!(super::num_text(0.30000000000000004), "0.3");
        assert_eq!(super::num_text(3.0 / 30.0), "0.1");
        assert_eq!(super::num_text(-0.0000001), "0");
        assert_eq!(super::num_text(2.0), "2");
        assert_eq!(super::num_text((22.5f64.to_radians()).tan()), "0.414214");
        assert_eq!(super::colour_text([0.0, 0.0, 0.004]), "0 0 0");
        assert_eq!(super::colour_text([1.0, 0.5, 0.2]), "255 128 51");
    }

    /// A perspective slot's _frustum is tan(fov / 2), as MagicaVoxel writes it, and roll is
    /// stored with the panel's sign flipped.
    #[test]
    fn perspective_slot() {
        let mut s = crate::settings::Snapshot(Default::default());
        s.set("cam.projection", serde_json::json!("pers"));
        s.set("cam.fov", serde_json::json!(45.0));
        s.set("cam.orthoSize", serde_json::json!(108.3));
        s.set("cam.roll", serde_json::json!(15.0));
        let d = super::slot_from_camera(&s, None);
        assert_eq!(d["_frustum"], "0.414214");
        assert!(d["_angle"].ends_with(" -15"), "{}", d["_angle"]);
    }
}
