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
    !pers(s)
}
fn bg_colour(s: &Snapshot) -> bool {
    s.string("bg.mode", "sky") == "color"
}
fn bloom_on(s: &Snapshot) -> bool {
    s.num("bloom.mix", 0.0) > 0.0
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
        flag("ground.enabled", "Ground", || json!(true), ""),
        Field { key: "ground.color", label: "Ground colour", kind: Kind::Color, default: || json!([0.078, 0.078, 0.078]), help: "", resets: true, when: None },
        num("ground.horizon", "Horizon fade", || json!(1.0), 0.0, 20.0, 0.05, "1 = like MagicaVoxel, 0 = off"),
        num("fog.density", "Fog", || json!(0.0), 0.0, 1.0, 0.005, ""),
        Field { key: "fog.color", label: "Fog colour", kind: Kind::Color, default: || json!([1.0, 1.0, 1.0]), help: "", resets: true, when: None },
        num("fog.g", "Fog glow", || json!(0.0), -0.9, 0.9, 0.01, "Positive scatters light forwards"),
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
        Field { key: "cam.projection", label: "Projection", kind: Kind::Select(&[("pers", "Perspective"), ("orth", "Orthographic")]), default: || json!("pers"), help: "", resets: true, when: None },
        Field { key: "cam.target", label: "Target", kind: Kind::Vec3 { step: 0.5 }, default: || json!([0.0, 0.0, 0.0]), help: "", resets: true, when: None },
        num("cam.yaw", "Yaw", || json!(-135.0), -180.0, 180.0, 0.5, ""),
        num("cam.pitch", "Pitch", || json!(30.0), -89.0, 89.0, 0.5, ""),
        num("cam.roll", "Roll", || json!(0.0), -180.0, 180.0, 0.5, "Tilts the picture; positive is counter-clockwise, as in MagicaVoxel"),
        when(num("cam.distance", "Distance", || json!(100.0), 1.0, 50000.0, 1.0, ""), pers),
        when(num("cam.fov", "Field of view", || json!(45.0), 5.0, 120.0, 0.5, "Vertical, degrees"), pers),
        when(num("cam.orthoSize", "Zoom", || json!(100.0), 1.0, 20000.0, 1.0, "Height of the view, in voxels"), orth),
        num("cam.aperture", "Aperture", || json!(0.0), 0.0, 10.0, 0.05, "Depth of field; 0 = everything sharp"),
        num("cam.focus", "Focus distance", || json!(0.0), 0.0, 5000.0, 1.0, "0 = the target"),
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
    ],
};

pub static ANIMATION: Group = Group {
    title: "Animation",
    fields: &[
        Field { key: "anim.fps", label: "FPS", kind: Kind::Num { min: 1.0, max: 60.0, step: 1.0 }, default: || json!(30), help: "", resets: false, when: None },
        Field { key: "anim.loop", label: "Loop", kind: Kind::Bool, default: || json!(true), help: "", resets: false, when: None },
        Field { key: "anim.playSamples", label: "Samples while playing", kind: Kind::Num { min: 1.0, max: 4096.0, step: 1.0 }, default: || json!(4), help: "Render view: samples per frame before moving on", resets: false, when: None },
    ],
};

pub static ALL: [&Group; 9] = [&SUN, &SKY, &GROUND, &BOUNCE, &SAMPLE, &CAMERA, &OUTPUT, &POST, &ANIMATION];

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
            ui.horizontal(|ui| {
                for c in v.iter_mut() {
                    changed |= ui.add(egui::DragValue::new(c).speed(*step).max_decimals(1).update_while_editing(false)).changed();
                }
            });
            if changed {
                s.set(f.key, json!(v));
            }
            changed
        }
        Kind::Size(options) => size_field(ui, s, f.key, options, default.as_str().unwrap_or("1080x1920")),
    }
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
    ui.vertical(|ui| {
        let text = if custom { format!("Custom {cw} × {ch}") } else { preset.map(|o| o.1.to_string()).unwrap_or_default() };
        egui::ComboBox::from_id_salt(key).selected_text(text).show_ui(ui, |ui| {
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
            }
        });
        if custom {
            let (mut w, mut h) = (cw, ch);
            // No range on the fields: fit_size brings a size into range and says why.
            let tip = format!("{} to {} pixels", units::MIN_SIDE, units::max_side());
            let r = ui.horizontal(|ui| {
                let a = ui.add(egui::DragValue::new(&mut w).speed(1.0).update_while_editing(false)).on_hover_text(format!("Width: {tip}"));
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
