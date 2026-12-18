//! Aperture and focus distance on camera keys: the app's side of
//! `magic_prism::settings::apply_camera_keys` (KEYED_APERTURE / KEYED_FOCUS).
//!
//! While no camera key has an aperture or focus, the Camera panel's fields are the scene's own
//! settings (`cam.aperture`, `cam.focus`, saved with the scene) as before. Once a key has one, the
//! fields show and change the keyed value for the frame (`settings::lens_key`): a change there is
//! an unkeyed camera move like a yaw change, kept by Key camera (K) and dropped when the frame
//! changes.

use magic_prism::settings::{self, Snapshot, KEYED_APERTURE, KEYED_FOCUS};
use serde_json::{json, Value};

/// Set the aperture (`cam.aperture`) or focus (`cam.focus`) the camera uses now: the keyed value
/// while the keys set it, else the scene's setting.
pub fn set_live(s: &mut Snapshot, key: &str, v: f64) {
    let k = settings::lens_key(s, key);
    s.set(k, json!(v));
}

/// After Key camera: the key just made holds the live aperture and focus, so they are keyed
/// values from now on (as `apply_camera_keys` would give at this frame).
pub fn hold_as_keyed(s: &mut Snapshot) {
    let (a, f) = (settings::live_aperture(s), settings::live_focus(s));
    s.set(KEYED_APERTURE, json!(a));
    s.set(KEYED_FOCUS, json!(f));
}

/// Whether the live aperture or focus distance differs from `keyed` (the same settings with the
/// keys applied). Focus is compared as a distance, 0 meaning the orbit distance.
pub fn off_keys(live: &Snapshot, keyed: &Snapshot) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3 * a.abs().max(1.0);
    !near(settings::live_aperture(live), settings::live_aperture(keyed)) || !near(settings::focus_distance(live), settings::focus_distance(keyed))
}

/// The focus distance that puts `point` in focus for a camera key (target, yaw, pitch,
/// distance): its depth along the key's view direction, as the path tracer measures focus (a
/// plane, not a sphere). Errors if the point is behind the key's camera.
pub fn focus_on(key: &Value, point: [f64; 3]) -> Result<f64, String> {
    let n = |f: &str, d: f64| key[f].as_f64().unwrap_or(d);
    let t = [0, 1, 2].map(|i| key["target"][i].as_f64().unwrap_or(0.0));
    let back = settings::orbit_direction(n("yaw", -135.0), n("pitch", 30.0));
    let depth = n("distance", 100.0) - (0..3).map(|i| (point[i] - t[i]) * back[i]).sum::<f64>();
    if depth <= 0.0 {
        return Err(format!("focus_on [{}, {}, {}] is behind the camera at frame {}", point[0], point[1], point[2], key["frame"]));
    }
    Ok((depth * 100.0).round() / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(pairs: Value) -> Snapshot {
        Snapshot(pairs.as_object().unwrap().clone())
    }

    #[test]
    fn edits_go_to_the_keyed_value_once_keys_hold_the_lens() {
        let mut s = snap(json!({ "cam.aperture": 1.0, "cam.focus": 0.0 }));
        set_live(&mut s, "cam.aperture", 2.0);
        assert_eq!(s.num("cam.aperture", 0.0), 2.0);
        hold_as_keyed(&mut s);
        set_live(&mut s, "cam.aperture", 3.0);
        set_live(&mut s, "cam.focus", 44.0);
        // The scene's own settings (saved with the scene) are left alone.
        assert_eq!((s.num("cam.aperture", 0.0), s.num("cam.focus", -1.0)), (2.0, 0.0));
        assert_eq!((settings::live_aperture(&s), settings::live_focus(&s)), (3.0, 44.0));
        assert_eq!(settings::frame(&s, 0.0).camera.focus_distance, 44.0);
    }

    #[test]
    fn focus_on_is_the_depth_along_the_keys_view() {
        // Yaw 0, pitch 0: the camera is at +X of the target, looking down -X.
        let key = json!({ "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100 });
        assert_eq!(focus_on(&key, [0.0, 0.0, 0.0]), Ok(100.0));
        assert_eq!(focus_on(&key, [60.0, 25.0, -5.0]), Ok(40.0));
        assert_eq!(focus_on(&key, [-50.0, 0.0, 0.0]), Ok(150.0));
        assert!(focus_on(&key, [120.0, 0.0, 0.0]).is_err());
        // Agrees with the path tracer's camera for an angled key.
        let key = json!({ "frame": 0, "target": [5, -3, 10], "yaw": -135, "pitch": 30, "distance": 80 });
        let s = snap(json!({ "cam.target": [5, -3, 10], "cam.yaw": -135, "cam.pitch": 30, "cam.distance": 80 }));
        let c = settings::frame(&s, 0.0).camera;
        let p = [12.0, 4.0, 2.0];
        let depth: f64 = (0..3).map(|i| (p[i] - c.position[i]) * c.forward[i]).sum();
        assert!((focus_on(&key, p).unwrap() - depth).abs() < 0.01);
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;

    /// A scene's settings as opened, with keys that hold the lens, at `frame`.
    fn opened(keys: Value, frame: f64) -> Snapshot {
        let mut s = crate::schema::defaults();
        s.set("cam.keys", json!(keys.to_string()));
        settings::apply_camera_keys(&mut s, frame);
        s
    }

    /// The Camera panel's fields follow the keys (lens_key names the keyed setting), a change
    /// there is off the keys like a yaw change, and opening or scrubbing never makes the scene
    /// unsaved (the keyed values aren't among the saved settings).
    #[test]
    fn the_panel_follows_keyed_lens_values_and_scrubbing_saves_nothing() {
        let keys = json!([{ "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "aperture": 1.0, "focus": 20, "ease": "linear" }, { "frame": 10, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "aperture": 3.0, "focus": 60 }]);
        let fresh = crate::schema::defaults();
        let look = magic_prism::vox_settings::settings_fingerprint(&fresh);
        let mut s = opened(keys.clone(), 5.0);
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&s), look);
        assert_eq!(settings::lens_key(&s, "cam.aperture"), KEYED_APERTURE);
        assert_eq!(s.num(settings::lens_key(&s, "cam.focus"), 0.0), 40.0);
        let keyed = opened(keys.clone(), 5.0);
        assert!(!off_keys(&s, &keyed));
        set_live(&mut s, "cam.focus", 41.0);
        assert!(off_keys(&s, &keyed));
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&s), look, "an unkeyed lens change isn't a scene change");
        // A scene whose keys have no lens values: the panel edits the scene's own settings.
        let old = opened(json!([{ "frame": 0, "yaw": 10, "distance": 100 }]), 0.0);
        assert_eq!((settings::lens_key(&old, "cam.aperture"), settings::lens_key(&old, "cam.focus")), ("cam.aperture", "cam.focus"));
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&old), look);
    }

    /// What Key camera records (app.rs key_camera): the live aperture and focus, and after it the
    /// lens is keyed and on its keys.
    #[test]
    fn key_camera_records_the_live_lens() {
        let mut s = crate::schema::defaults();
        s.set("cam.aperture", json!(1.5));
        s.set("cam.focus", json!(0.0));
        let key = json!({ "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 30, "distance": 100, "aperture": settings::live_aperture(&s), "focus": settings::live_focus(&s) });
        assert_eq!((key["aperture"].as_f64(), key["focus"].as_f64()), (Some(1.5), Some(0.0)));
        s.set("cam.keys", json!(json!([key]).to_string()));
        hold_as_keyed(&mut s);
        let mut keyed = Snapshot(s.0.clone());
        settings::apply_camera_keys(&mut keyed, 0.0);
        assert!(!off_keys(&s, &keyed));
    }
}
