//! The renderer's settings by name: which keys exist, what kind of value each takes and its
//! default. This is what `prism render --set key=value` checks against and what
//! `--dump-settings` writes. The keys and defaults are the ones the web app's features declare
//! (src/features/core.ts) and the ones `settings.rs` and `lights.rs` fall back to.

use crate::settings::Snapshot;
use crate::vox::VoxFile;
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Num,
    Bool,
    /// Free text or one of a few named choices.
    Text,
    /// Three numbers: a position or a colour.
    Vec3,
}

pub struct Def {
    pub key: &'static str,
    pub kind: Kind,
    /// The default, as JSON.
    pub default: &'static str,
}

const fn d(key: &'static str, kind: Kind, default: &'static str) -> Def {
    Def { key, kind, default }
}

use Kind::{Bool, Num, Text, Vec3};

/// Every setting `prism render` knows, in the order the web app declares them. `cam.roll`,
/// `lights` and `lights.on` exist only on the Rust side; the web app's `rt.samplesPerFrame`
/// (how fast its viewport refines) has no meaning here and is left out.
pub static DEFS: &[Def] = &[
    d("cam.slot", Text, "\"auto\""),
    d("cam.projection", Text, "\"pers\""),
    d("cam.target", Vec3, "[0,0,0]"),
    d("cam.yaw", Num, "-135"),
    d("cam.pitch", Num, "30"),
    d("cam.roll", Num, "0"),
    d("cam.distance", Num, "100"),
    d("cam.fov", Num, "45"),
    d("cam.orthoSize", Num, "100"),
    d("cam.aperture", Num, "0"),
    d("cam.focus", Num, "0"),
    d("cam.blades", Num, "0"),
    d("cam.bladeRotation", Num, "0"),
    d("mb.enabled", Bool, "false"),
    d("mb.shutter", Num, "0.5"),
    d("mb.steps", Num, "4"),
    d("sun.enabled", Bool, "true"),
    d("sun.intensity", Num, "0.7"),
    d("sun.color", Vec3, "[1,1,1]"),
    d("sun.yaw", Num, "50"),
    d("sun.pitch", Num, "50"),
    d("sun.size", Num, "3"),
    d("sun.disk", Bool, "false"),
    d("sky.mode", Text, "\"uniform\""),
    d("sky.intensity", Num, "0.6"),
    d("sky.color", Vec3, "[1,1,1]"),
    d("atm.intensity", Num, "1"),
    d("atm.rayleighDensity", Num, "0.4"),
    d("atm.rayleighColor", Vec3, "[0.176,0.408,1]"),
    d("atm.mieDensity", Num, "0.4"),
    d("atm.mieColor", Vec3, "[1,1,1]"),
    d("atm.mieG", Num, "0.85"),
    d("hdr.intensity", Num, "1"),
    d("hdr.rotation", Num, "0"),
    d("bg.mode", Text, "\"sky\""),
    d("bg.color", Vec3, "[0.5,0.5,0.5]"),
    d("ground.enabled", Bool, "true"),
    d("ground.color", Vec3, "[0.078,0.078,0.078]"),
    d("fog.density", Num, "0"),
    d("fog.color", Vec3, "[1,1,1]"),
    d("fog.g", Num, "0"),
    d("ground.horizon", Num, "1"),
    d("shape.mode", Text, "\"cube\""),
    d("shape.round", Num, "0.5"),
    d("grid.enabled", Bool, "false"),
    d("grid.spacing", Num, "1"),
    d("grid.width", Num, "0.06"),
    d("grid.color", Vec3, "[0.03,0.03,0.03]"),
    d("rt.diffuse", Num, "2"),
    d("rt.specular", Num, "5"),
    d("rt.scatter", Num, "5"),
    d("rt.energy", Num, "3"),
    d("rt.clamp", Num, "0"),
    d("rt.stochastic", Bool, "true"),
    d("rt.misReflect", Bool, "false"),
    d("rt.misScatter", Bool, "false"),
    d("rt.pixelated", Bool, "false"),
    d("rt.antiAliasing", Bool, "true"),
    d("rt.shadow", Bool, "true"),
    d("rt.trShadow", Bool, "false"),
    d("out.resolution", Text, "\"1080x1920\""),
    d("out.previewScale", Num, "0.5"),
    d("out.alpha", Bool, "false"),
    d("ground.shadowCatcher", Bool, "false"),
    d("out.passes", Text, "\"\""),
    d("rt.maxSamples", Num, "1024"),
    d("anim.frame", Num, "0"),
    d("anim.fps", Num, "30"),
    d("anim.playSamples", Num, "4"),
    d("anim.loop", Bool, "true"),
    d("anim.exportSamples", Num, "256"),
    d("anim.end", Num, "0"),
    d("cam.keys", Text, "\"[]\""),
    d("post.exposure", Num, "0"),
    d("post.tonemap", Text, "\"aces\""),
    d("post.gamma", Num, "2.2"),
    d("post.vignette", Num, "0"),
    d("dn.enabled", Bool, "true"),
    d("dn.strength", Num, "1"),
    d("bloom.mix", Num, "0"),
    d("bloom.scale", Num, "0.4"),
    d("bloom.aspect", Num, "0.5"),
    d("bloom.threshold", Num, "0"),
    d("outline.enabled", Bool, "false"),
    d("outline.width", Num, "1.5"),
    d("outline.color", Vec3, "[0,0,0]"),
    d("outline.objects", Bool, "true"),
    d("outline.depth", Bool, "true"),
    d("outline.creases", Bool, "false"),
    d("toon.enabled", Bool, "false"),
    d("toon.bands", Num, "3"),
    d("toon.softness", Num, "0.1"),
    d("post.temperature", Num, "0"),
    d("post.tint", Num, "0"),
    d("post.distortion", Num, "0"),
    d("post.chromatic", Num, "0"),
    d("post.lut", Text, "\"\""),
    d("post.lutStrength", Num, "1"),
    d("pixel.enabled", Bool, "false"),
    d("pixel.size", Num, "4"),
    d("pixel.palette", Text, "\"scene\""),
    d("pixel.colors", Text, "\"\""),
    d("pixel.dither", Num, "0.5"),
    d("post.grain", Num, "0"),
    d("post.grainSize", Num, "1"),
    d("lights", Text, "\"[]\""),
    d("lights.on", Bool, "true"),
];

pub fn def(key: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.key == key)
}

impl Def {
    pub fn default_value(&self) -> Value {
        serde_json::from_str(self.default).expect("setting default is JSON")
    }
}

/// The value of one `--set key=value`, read the way the key's kind says: numbers as numbers,
/// `true`/`1` and `false`/`0` for switches, `x,y,z` for positions and colours, anything for text.
pub fn parse_set(arg: &str) -> Result<(&'static Def, Value), String> {
    let (key, text) = arg.split_once('=').ok_or(format!("--set {arg}: expected key=value"))?;
    let def = def(key).ok_or(format!("unknown setting {key}"))?;
    let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let value = match def.kind {
        Kind::Num => json!(number(text).ok_or(format!("--set {arg}: {key} takes a number"))?),
        Kind::Bool => match text.trim() {
            "true" | "1" => json!(true),
            "false" | "0" => json!(false),
            _ => return Err(format!("--set {arg}: {key} takes true or false")),
        },
        Kind::Vec3 => {
            let parts: Option<Vec<f64>> = text.trim().trim_matches(|c| c == '[' || c == ']').split(',').map(number).collect();
            match parts {
                Some(p) if p.len() == 3 => json!(p),
                _ => return Err(format!("--set {arg}: {key} takes three numbers, like 1,2,3")),
            }
        }
        Kind::Text => json!(text),
    };
    Ok((def, value))
}

/// The camera that shows the whole scene (frameScene in src/render/params.ts and the web app's
/// "Auto frame"): looking at the middle of the scene's box from the front left, above.
pub fn auto_frame(file: &VoxFile, fov: f64) -> Map<String, Value> {
    let (lo, hi) = crate::scene::animation_bounds(file).unwrap_or(([0; 3], [0; 3]));
    let dims = [0, 1, 2].map(|i| (hi[i] - lo[i] + 1) as f64);
    let target = [0, 1, 2].map(|i| lo[i] as f64 + dims[i] / 2.0);
    let radius = dims[0].hypot(dims[1]).hypot(dims[2]) / 2.0;
    let distance = (radius / (fov.to_radians() / 2.0).sin() * 0.8).max(4.0);
    let mut out = Map::new();
    out.insert("cam.projection".into(), json!("pers"));
    out.insert("cam.target".into(), json!(target));
    out.insert("cam.distance".into(), json!(distance));
    out.insert("cam.orthoSize".into(), json!(distance * 0.8));
    out.insert("cam.yaw".into(), json!(-135.0));
    out.insert("cam.pitch".into(), json!(30.0));
    out
}

/// The settings a render uses: a snapshot when one is given, otherwise what the .vox file
/// stores (its render settings and camera slot 0, or the whole scene framed when it has no
/// stored camera); then each `--set` in order. `cam.slot=N` loads that camera slot of the file
/// and `cam.slot=auto` frames the whole scene, at the point they appear, so later camera
/// settings win. An HDR sky on the command line switches the sky to it unless `sky.mode` is set.
pub fn resolve(file: &VoxFile, snapshot: Option<Map<String, Value>>, sets: &[String], hdr: bool) -> Result<Snapshot, String> {
    let mut snap = match snapshot {
        Some(m) => Snapshot(m),
        None => {
            // Framed whole first, so the settings a stored camera doesn't carry (the
            // orthographic height of a perspective slot, say) still fit the scene.
            let mut m = auto_frame(file, 45.0);
            m.extend(crate::vox_settings::settings_from_vox(file));
            let slot0 = crate::vox_settings::stored_camera_slots(file).contains(&0);
            m.insert("cam.slot".into(), json!(if slot0 { "0" } else { "auto" }));
            Snapshot(m)
        }
    };
    if hdr && !sets.iter().any(|s| s.starts_with("sky.mode=")) {
        snap.set("sky.mode", json!("hdr"));
    }
    for s in sets {
        let (def, value) = parse_set(s)?;
        if def.key == "cam.slot" {
            let text = value.as_str().unwrap_or("");
            if text == "auto" {
                let fov = snap.num("cam.fov", 45.0);
                snap.0.extend(auto_frame(file, fov));
            } else {
                let id: i32 = text.parse().map_err(|_| format!("--set {s}: cam.slot takes auto or a slot number 0-9"))?;
                let cam = crate::vox_settings::camera_from_slot(file, id);
                if cam.is_empty() {
                    eprintln!("warning: the file has no stored camera in slot {id}; camera left as it was");
                }
                snap.0.extend(cam);
            }
        }
        if def.key == "pixel.palette" {
            // Its colours go with it (a palette of the scene's own, by its name, has them already).
            let name = value.as_str().unwrap_or("").to_string();
            if name != snap.string("pixel.palette", "scene") || snap.string("pixel.colors", "").is_empty() {
                crate::palettes::choose(&mut snap, &name).map_err(|e| format!("--set {s}: {e}"))?;
            }
            continue;
        }
        snap.set(def.key, value);
    }
    Ok(snap)
}

/// Whole numbers without a trailing ".0", as JavaScript writes them.
fn tidy(v: &Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => json!(f as i64),
            _ => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(tidy).collect()),
        _ => v.clone(),
    }
}

/// Every setting with the value the render at `frame` uses (defaults, then `snap`, then the
/// camera keyframes at that frame), as JSON in the order of `DEFS`: the same file the Node
/// renderer's `--dump-settings` writes, usable as `--settings` by either renderer.
pub fn dump(snap: &Snapshot, frame: i32) -> String {
    let mut s = Snapshot(snap.0.clone());
    s.set("anim.frame", json!(frame));
    crate::settings::apply_camera_keys(&mut s, frame as f64);
    let mut rows: Vec<(String, Value)> = DEFS.iter().map(|d| (d.key.to_string(), s.0.get(d.key).cloned().unwrap_or_else(|| d.default_value()))).collect();
    // Anything else a snapshot carried (the app's own view settings, say) is kept, sorted.
    let mut extra: Vec<&String> = s.0.keys().filter(|k| def(k).is_none()).collect();
    extra.sort();
    rows.extend(extra.into_iter().map(|k| (k.clone(), s.0[k].clone())));
    let body: Vec<String> = rows
        .iter()
        .map(|(k, v)| {
            let text = serde_json::to_string_pretty(&tidy(v)).unwrap_or_else(|_| "null".into()).replace('\n', "\n  ");
            format!("  {}: {text}", Value::String(k.clone()))
        })
        .collect();
    format!("{{\n{}\n}}", body.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_values_follow_the_kind() {
        let v = |s: &str| parse_set(s).unwrap().1;
        assert_eq!(v("cam.target=-4,1,20"), json!([-4.0, 1.0, 20.0]));
        assert_eq!(v("sun.color=[1, 0.5, 0]"), json!([1.0, 0.5, 0.0]));
        assert_eq!(v("out.resolution=540x960"), json!("540x960"));
        assert_eq!(v("dn.enabled=false"), json!(false));
        assert_eq!(v("dn.enabled=1"), json!(true));
        assert_eq!(v("rt.trShadow=true"), json!(true));
        assert_eq!(v("cam.yaw=-90"), json!(-90.0));
        assert_eq!(v("cam.slot=0"), json!("0"));
        assert_eq!(v("cam.keys=[{\"frame\":0,\"yaw\":1}]"), json!("[{\"frame\":0,\"yaw\":1}]"));
        assert_eq!(v("post.tonemap=none"), json!("none"));
    }

    #[test]
    fn bad_sets_name_the_key() {
        let e = |s: &str| parse_set(s).err().unwrap();
        assert_eq!(e("cam.yawn=3"), "unknown setting cam.yawn");
        assert!(e("cam.yaw=left").contains("cam.yaw takes a number"));
        assert!(e("cam.target=1,2").contains("cam.target takes three numbers"));
        assert!(e("dn.enabled=maybe").contains("dn.enabled takes true or false"));
        assert!(e("cam.yaw").contains("expected key=value"));
    }

    /// The defaults here are the ones the renderer falls back to when a key is missing, so a
    /// dumped file renders the same picture as the settings it was dumped from.
    #[test]
    fn defaults_parse_and_match_their_kind() {
        for d in DEFS {
            let v = d.default_value();
            let ok = match d.kind {
                Kind::Num => v.is_number(),
                Kind::Bool => v.is_boolean(),
                Kind::Text => v.is_string(),
                Kind::Vec3 => v.as_array().is_some_and(|a| a.len() == 3),
            };
            assert!(ok, "{}", d.key);
            assert_eq!(DEFS.iter().filter(|o| o.key == d.key).count(), 1, "{} declared twice", d.key);
        }
        let empty = Snapshot(Default::default());
        let full = Snapshot(DEFS.iter().map(|d| (d.key.to_string(), d.default_value())).collect());
        let (a, b) = (crate::settings::frame(&empty, 0.0), crate::settings::frame(&full, 0.0));
        assert_eq!(a.camera.position, b.camera.position);
        assert_eq!(a.lighting.sun_direction, b.lighting.sun_direction);
        assert_eq!(a.lighting.sun_color, b.lighting.sun_color);
        assert_eq!(a.lighting.sky_color, b.lighting.sky_color);
        assert_eq!(a.lighting.sun_cos_radius, b.lighting.sun_cos_radius);
        assert_eq!(a.lighting.ground, b.lighting.ground);
        assert_eq!(a.max_bounces, b.max_bounces);
        assert_eq!(a.sampling.flags, b.sampling.flags);
        assert_eq!(crate::settings::output_size(&empty), crate::settings::output_size(&full));
        let (p, q) = (crate::settings::post(&empty), crate::settings::post(&full));
        assert_eq!((p.exposure, p.tonemap, p.gamma, p.denoise, p.bloom_scale), (q.exposure, q.tonemap, q.gamma, q.denoise, q.bloom_scale));
    }

    #[test]
    fn slots_and_auto_frame() {
        let bytes = std::fs::read("../test-scenes/match/fog-d005.vox").unwrap();
        let file = crate::vox::parse(&bytes).unwrap();
        // The file's own camera by default; auto frame on request; later sets win.
        let s = resolve(&file, None, &[], false).unwrap();
        assert_eq!(s.num("cam.distance", 0.0), 165.0);
        assert_eq!(s.string("cam.slot", ""), "0");
        let s = resolve(&file, None, &["cam.slot=auto".into(), "cam.pitch=10".into()], false).unwrap();
        assert_eq!(s.vec("cam.target", [9.0; 3]), [0.0, 0.0, 13.0]);
        assert_eq!((s.num("cam.yaw", 0.0), s.num("cam.pitch", 0.0)), (-135.0, 10.0));
        // A file with no stored camera is framed whole.
        let plain = crate::vox::parse(&std::fs::read("../test-scenes/01-diffuse.vox").unwrap()).unwrap();
        let s = resolve(&plain, None, &[], false).unwrap();
        assert_eq!(s.vec("cam.target", [9.0; 3]), [0.0, 0.0, 11.0]);
        assert!((s.num("cam.distance", 0.0) - 97.35989624834073).abs() < 1e-9);
        assert!(resolve(&plain, None, &["nope.key=1".into()], false).is_err());
        let d: Value = serde_json::from_str(&dump(&s, 0)).unwrap();
        assert_eq!(d["sun.size"], json!(2.1));
        assert_eq!(d["rt.diffuse"], json!(2));
        assert_eq!(d.as_object().unwrap().len(), DEFS.len());
    }
}
