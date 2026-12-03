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
    }
    out
}

/// The atmosphere settings as `_atm` holds them: (setting, `_atm` key), numbers then colours.
/// `_o3_d` and `_o3_k` (ozone) are in the file too; the renderer doesn't model ozone, so they are
/// neither read nor written, only kept.
const ATM_NUMS: [(&str, &str); 3] = [("atm.rayleighDensity", "_ray_d"), ("atm.mieDensity", "_mie_d"), ("atm.mieG", "_mie_g")];
const ATM_COLOURS: [(&str, &str); 2] = [("atm.rayleighColor", "_ray_k"), ("atm.mieColor", "_mie_k")];

/// The atmosphere settings as numbers, in the order of ATM_NUMS then ATM_COLOURS (the fallbacks
/// are the renderer's own, see settings.rs).
fn atm_values(s: &crate::settings::Snapshot) -> ([f64; 3], [[f64; 3]; 2]) {
    ([s.num("atm.rayleighDensity", 0.4), s.num("atm.mieDensity", 0.4), s.num("atm.mieG", 0.85)], [s.vec("atm.rayleighColor", [0.176, 0.408, 1.0]), s.vec("atm.mieColor", [1.0; 3])])
}

/// The `_atm` keys whose stored value isn't what the settings say, with the text to store.
/// A key the file lacks (or can't be read) counts as holding the default, and colours within
/// half a step of 255 count as equal, so a scene that was only opened never differs.
fn atm_edits(file: &VoxFile, s: &crate::settings::Snapshot) -> Vec<(&'static str, String)> {
    let stored = settings_from_vox_atm(file);
    let (nums_now, colours_now) = atm_values(s);
    let (nums_then, colours_then) = atm_values(&stored);
    let mut out = vec![];
    for (i, (_, key)) in ATM_NUMS.iter().enumerate() {
        if (nums_now[i] - nums_then[i]).abs() > 5e-5 {
            out.push((*key, format!("{}", (nums_now[i] * 1e4).round() / 1e4)));
        }
    }
    for (i, (_, key)) in ATM_COLOURS.iter().enumerate() {
        if (0..3).any(|c| (colours_now[i][c] - colours_then[i][c]).abs() > 0.51 / 255.0) {
            let mut b = colours_now[i].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as i64);
            // "0 0 1" would read back as 0-1 values (full blue): the darkest colours are black.
            if b.iter().all(|&v| v <= 1) {
                b = [0; 3];
            }
            out.push((*key, format!("{} {} {}", b[0], b[1], b[2])));
        }
    }
    out
}

/// Just the atmosphere part of `settings_from_vox`.
fn settings_from_vox_atm(file: &VoxFile) -> crate::settings::Snapshot {
    let mut s = crate::settings::Snapshot(Default::default());
    if let Some(atm) = file.render_object("_atm") {
        for (setting, key) in ATM_NUMS {
            if let Some(&v) = nums(atm.get(key)).first() {
                s.set(setting, json!(v));
            }
        }
        for (setting, key) in ATM_COLOURS {
            if let Some(c) = colour(atm.get(key)) {
                s.set(setting, c);
            }
        }
    }
    s
}

/// The atmosphere settings (Rayleigh, Haze, Glow size and the two colours) differ from what the
/// file's `_atm` holds, so a save would write them.
pub fn atm_differs(file: &VoxFile, s: &crate::settings::Snapshot) -> bool {
    !atm_edits(file, s).is_empty()
}

/// Put changed atmosphere settings into the file's `_atm` render settings (made if the file has
/// none), leaving its other keys, such as ozone (`_o3_d`, `_o3_k`), as they are. True if the
/// file changed, so its rOBJ chunks need writing.
pub fn atm_to_vox(file: &mut VoxFile, s: &crate::settings::Snapshot) -> bool {
    let edits = atm_edits(file, s);
    if edits.is_empty() {
        return false;
    }
    let at = match file.render_objects.iter().position(|d| d.get("_type").is_some_and(|t| t == "_atm")) {
        Some(i) => i,
        None => {
            let mut d = Dict::new();
            d.insert("_type".into(), "_atm".into());
            file.render_objects.push(d);
            file.render_objects.len() - 1
        }
    };
    for (key, value) in edits {
        file.render_objects[at].insert(key.into(), value);
    }
    true
}

/// The rOBJ entry holding Magic Mirror's camera keyframes (src/anim/camera.ts).
pub const KEYS_ROBJ: &str = "_magic_mirror";

/// Put camera keys and the timeline end into the file's render settings (removed when empty).
pub fn keys_to_vox(file: &mut VoxFile, keys: &str, end: f64) {
    file.render_objects.retain(|d| d.get("_type").map(|t| t != KEYS_ROBJ).unwrap_or(true));
    let empty = serde_json::from_str::<Vec<Value>>(keys).map(|k| k.is_empty()).unwrap_or(true);
    if empty && end <= 0.0 {
        return;
    }
    let mut d = Dict::new();
    d.insert("_type".into(), KEYS_ROBJ.into());
    d.insert("_cam_keys".into(), keys.into());
    d.insert("_end".into(), format!("{}", end.max(0.0) as i64));
    file.render_objects.push(d);
}

fn slot(file: &VoxFile, id: i32) -> Option<&Dict> {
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
    let Some(cam) = slot(file, id).filter(|d| nums(d.get("_radius")).first().is_some_and(|&r| r > 0.0)) else { return out };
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
        out.insert("cam.projection".into(), json!("pers"));
        out.insert("cam.distance".into(), json!(nums(cam.get("_radius"))[0]));
    }
    out
}

/// The other way: a MagicaVoxel camera slot from camera settings, keeping the slot's other keys.
pub fn slot_from_camera(s: &crate::settings::Snapshot, existing: Option<&Dict>) -> Dict {
    let r = |n: f64| format!("{}", (n * 1000.0).round() / 1000.0);
    let orth = s.string("cam.projection", "pers") == "orth";
    let t = s.vec("cam.target", [0.0; 3]);
    let mut out = existing.cloned().unwrap_or_default();
    out.insert("_mode".into(), if orth { "orth".into() } else { "pers".into() });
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
            assert!(!super::atm_differs(&file, &s), "{pairs:?}");
            assert!(!super::atm_to_vox(&mut file, &s), "{pairs:?}");
            assert!(crate::vox_write::save(&bytes, &file, &Default::default()) == bytes, "{pairs:?}");
        }
        // Nor does a file whose settings are the schema's own defaults.
        let (_, file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("atm.rayleighColor", serde_json::json!([0.176, 0.408, 1.0]));
        assert!(!super::atm_differs(&file, &s));
    }

    /// A changed Mie colour is written to `_mie_k` and read back the same; the keys that didn't
    /// change keep their text, and ozone (not modelled) is kept as it was.
    #[test]
    fn mie_colour_round_trips_and_ozone_is_kept() {
        let (bytes, mut file) = atm_file(&ATM);
        let mut s = opened(&file);
        s.set("atm.mieColor", serde_json::json!([1.0, 0.5, 0.2]));
        s.set("atm.mieG", serde_json::json!(0.91));
        assert!(super::atm_differs(&file, &s));
        assert!(super::atm_to_vox(&mut file, &s));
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
        assert!(!super::atm_differs(&again, &back) && !super::atm_differs(&again, &s));
    }

    /// A file with no `_atm` gets one holding just what was changed; a nearly black colour
    /// isn't written as "0 0 1", which would read back as full blue.
    #[test]
    fn atmosphere_is_added_when_the_file_has_none() {
        let (bytes, mut file) = atm_file(&[]);
        let mut s = opened(&file);
        s.set("atm.mieColor", serde_json::json!([0.0, 0.0, 0.004]));
        s.set("atm.mieDensity", serde_json::json!(1.25));
        assert!(super::atm_to_vox(&mut file, &s));
        let again = crate::vox::parse(&crate::vox_write::save(&bytes, &file, &crate::vox_write::Changes { render_objects: true, ..Default::default() })).unwrap();
        let atm = again.render_object("_atm").unwrap();
        assert_eq!((atm["_mie_k"].as_str(), atm["_mie_d"].as_str(), atm.len()), ("0 0 0", "1.25", 3));
        assert_eq!(opened(&again).vec("atm.mieColor", [9.0; 3]), [0.0; 3]);
        assert_eq!(again.render_object("_env").unwrap()["_mode"], "1");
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
