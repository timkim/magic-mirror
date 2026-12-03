//! Camera keyframes and MagicaVoxel camera slots: the Rust side of test/camera.test.ts and the
//! camera-slot case of test/editor.test.ts.

mod support;

use magic_prism::settings::{apply_camera_keys, Snapshot};
use magic_prism::vox;
use magic_prism::vox_settings::{camera_from_slot, keys_to_vox, settings_from_vox, slot_from_camera, stored_camera_slots, KEYS_ROBJ};
use magic_prism::vox_write::{save, Changes};
use serde_json::{json, Value};
use support::{one, write_vox, SceneSpec};

fn key(frame: i32, yaw: f64) -> Value {
    json!({ "frame": frame, "target": [0, 0, 0], "yaw": yaw, "pitch": 30, "distance": 100, "fov": 45, "orthoSize": 50 })
}

fn with(mut k: Value, extra: Value) -> Value {
    for (name, v) in extra.as_object().unwrap() {
        k[name] = v.clone();
    }
    k
}

/// The camera settings at `frame` for these keys.
fn at(keys: &Value, frame: f64) -> Snapshot {
    let mut s = Snapshot(Default::default());
    s.set("cam.keys", json!(keys.to_string()));
    apply_camera_keys(&mut s, frame);
    s
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 5e-3, "{a} is not close to {b}");
}

/// Before the first key and after the last the camera holds; between keys it moves as the
/// earlier key's ease says ("smooth", a smoothstep, unless the key names another), and distance
/// changes geometrically so a zoom feels even.
#[test]
fn camera_keys_hold_ease_and_interpolate() {
    let keys = json!([key(10, 0.0), with(key(20, 100.0), json!({ "distance": 400, "ease": "linear" })), with(key(30, 200.0), json!({ "distance": 100 }))]);
    assert_eq!(at(&keys, 0.0).num("cam.yaw", -1.0), 0.0);
    close(at(&keys, 15.0).num("cam.yaw", -1.0), 50.0); // smoothstep midpoint
    assert!(at(&keys, 12.0).num("cam.yaw", 99.0) < 20.0); // eased: slow start
    close(at(&keys, 25.0).num("cam.yaw", -1.0), 150.0); // linear
    close(at(&keys, 15.0).num("cam.distance", -1.0), 200.0); // geometric between 100 and 400
    // Past the last key it stays there. Keys keep yaw unwrapped (0 -> 360 is a full orbit); the
    // setting it is written to is wrapped into -180..180, so 200 reads as -160.
    assert_eq!(at(&keys, 99.0).num("cam.yaw", -1.0), -160.0);
    close(at(&keys, 99.0).num("cam.distance", -1.0), 100.0);
    assert_eq!(at(&keys, 15.0).num("cam.pitch", -1.0), 30.0);
    assert_eq!(at(&keys, 15.0).num("cam.fov", -1.0), 45.0);
}

/// Keys are sorted by frame whatever order they were stored in.
#[test]
fn camera_keys_are_used_in_frame_order() {
    let keys = json!([key(30, 90.0), with(key(10, 0.0), json!({ "ease": "linear" }))]);
    close(at(&keys, 20.0).num("cam.yaw", -1.0), 45.0);
}

/// Without keys (or with text that isn't a key list) the camera is left alone.
#[test]
fn no_camera_keys_leaves_the_camera_alone() {
    for text in ["[]", "", "nonsense", "{}"] {
        let mut s = Snapshot(Default::default());
        s.set("cam.keys", json!(text));
        s.set("cam.yaw", json!(12.0));
        apply_camera_keys(&mut s, 5.0);
        assert_eq!(s.num("cam.yaw", 0.0), 12.0, "{text:?}");
        assert!(!s.0.contains_key("cam.distance"), "{text:?}");
    }
}

/// Camera keys and the timeline end are saved in the .vox as an extra render-settings entry
/// (rOBJ `_magic_mirror`) that MagicaVoxel ignores, and read back as the `cam.keys` and
/// `anim.end` settings; with no keys and no end the entry is removed.
#[test]
fn camera_keys_save_in_the_vox_and_read_back() {
    let bytes = write_vox(&one("", [1, 1, 1], &[[0, 0, 0, 1]]));
    let mut file = vox::parse(&bytes).unwrap();
    let keys = json!([key(0, 0.0), key(59, 360.0)]).to_string();
    keys_to_vox(&mut file, &keys, 59.0);
    let out = save(&bytes, &file, &Changes { render_objects: true, ..Default::default() });
    let back = settings_from_vox(&vox::parse(&out).unwrap());
    let read: Value = serde_json::from_str(back["cam.keys"].as_str().unwrap()).unwrap();
    assert_eq!(read.as_array().unwrap().len(), 2);
    assert_eq!(read[1]["yaw"], 360.0);
    assert_eq!(back["anim.end"], 59.0);

    keys_to_vox(&mut file, "[]", 0.0);
    assert!(file.render_object(KEYS_ROBJ).is_none());
    let out = save(&bytes, &file, &Changes { render_objects: true, ..Default::default() });
    let back = settings_from_vox(&vox::parse(&out).unwrap());
    assert!(!back.contains_key("cam.keys") && !back.contains_key("anim.end"));
}

/// A file with other render settings keeps them when the keys are added and removed.
#[test]
fn camera_keys_leave_other_render_settings_alone() {
    let bytes = write_vox(&SceneSpec { render_objects: vec![vec![("_type", "_inf"), ("_i", "0.9")]], ..one("", [1, 1, 1], &[[0, 0, 0, 1]]) });
    let mut file = vox::parse(&bytes).unwrap();
    keys_to_vox(&mut file, &json!([key(0, 0.0)]).to_string(), 0.0);
    let again = vox::parse(&save(&bytes, &file, &Changes { render_objects: true, ..Default::default() })).unwrap();
    assert_eq!(again.render_objects.len(), 2);
    assert_eq!(again.render_object("_inf").unwrap()["_i"], "0.9");
}

fn view(projection: &str) -> Snapshot {
    let mut s = Snapshot(Default::default());
    for (k, v) in [("cam.target", json!([10.0, -4.0, 8.0])), ("cam.pitch", json!(30.0)), ("cam.yaw", json!(-135.0)), ("cam.distance", json!(120.0)), ("cam.fov", json!(40.0)), ("cam.orthoSize", json!(90.0)), ("cam.projection", json!(projection))] {
        s.set(k, v);
    }
    s
}

/// The view stored in one of MagicaVoxel's camera slots, saved and reopened, loads back the same.
#[test]
fn a_view_stored_in_a_camera_slot_loads_back_the_same() {
    let bytes = write_vox(&one("box", [4, 4, 4], &[[0, 0, 0, 3]]));
    let mut file = vox::parse(&bytes).unwrap();
    let v = view("pers");
    file.cameras.push((3, slot_from_camera(&v, None)));
    let again = vox::parse(&save(&bytes, &file, &Changes { cameras: true, ..Default::default() })).unwrap();
    assert_eq!(stored_camera_slots(&again), [3]);
    let back = camera_from_slot(&again, 3);
    for k in ["cam.target", "cam.pitch", "cam.yaw", "cam.distance", "cam.fov", "cam.projection"] {
        assert_eq!(back[k], v.0[k], "{k}");
    }
    // Slot 0 was never stored, so the file gives no camera of its own.
    assert!(camera_from_slot(&again, 0).is_empty());
}

/// `_frustum` -> ortho size: in an orthographic slot MagicaVoxel's `_frustum` is half the
/// visible height in voxels (the panel's zoom is 2 × `_frustum`), and `_radius` keeps a far
/// distance that says nothing about zoom. So an orthographic view keeps its zoom through a slot.
#[test]
fn an_orthographic_slot_keeps_its_zoom_in_frustum() {
    let v = view("orth");
    let pers = slot_from_camera(&view("pers"), None);
    let slot = slot_from_camera(&v, Some(&pers));
    assert_eq!(slot["_mode"], "orth");
    assert_eq!(slot["_frustum"], "45");
    // The perspective slot's radius (120) is kept as the far distance.
    assert_eq!(slot["_radius"], "120");
    assert_eq!(slot_from_camera(&v, None)["_radius"], "2000");
    let bytes = write_vox(&one("box", [4, 4, 4], &[[0, 0, 0, 3]]));
    let mut file = vox::parse(&bytes).unwrap();
    file.cameras.push((3, slot));
    let back = camera_from_slot(&file, 3);
    assert_eq!(back["cam.orthoSize"], 90.0);
    assert_eq!(back["cam.projection"], "orth");
    assert_eq!(back["cam.distance"], 2000.0);
}

/// MagicaVoxel's "iso" mode is orthographic too.
#[test]
fn an_iso_slot_is_orthographic() {
    let bytes = write_vox(&SceneSpec {
        cameras: vec![(0, vec![("_mode", "iso"), ("_focus", "0 0 0"), ("_angle", "-35 45 0"), ("_radius", "3000"), ("_frustum", "60.6"), ("_fov", "45")])],
        ..one("", [1, 1, 1], &[[0, 0, 0, 1]])
    });
    let s = settings_from_vox(&vox::parse(&bytes).unwrap());
    assert_eq!(s["cam.projection"], "orth");
    assert_eq!(s["cam.orthoSize"], 121.2);
    assert_eq!(s["cam.pitch"], 35.0);
    assert_eq!(s["cam.yaw"], -45.0);
}

/// Unused slots are all zeros except a perspective `_frustum` of 0.414 (tan of half the 45°
/// lens), so only `_radius` > 0 says a slot was stored.
#[test]
fn slots_with_radius_0_were_never_stored() {
    let unused = vec![("_mode", "pers"), ("_focus", "0 0 0"), ("_angle", "0 0 0"), ("_radius", "0"), ("_frustum", "0.414214"), ("_fov", "45")];
    let used = vec![("_mode", "pers"), ("_focus", "0 0 0"), ("_angle", "0 0 0"), ("_radius", "80"), ("_frustum", "0.414214"), ("_fov", "45")];
    let bytes = write_vox(&SceneSpec { cameras: vec![(0, unused.clone()), (1, unused), (5, used)], ..one("", [1, 1, 1], &[[0, 0, 0, 1]]) });
    let file = vox::parse(&bytes).unwrap();
    assert_eq!(stored_camera_slots(&file), [5]);
    assert!(camera_from_slot(&file, 0).is_empty());
    assert!(!settings_from_vox(&file).contains_key("cam.distance"));
    assert_eq!(camera_from_slot(&file, 5)["cam.distance"], 80.0);
}
