//! Orbit camera on the settings snapshot (cam.target, cam.yaw, cam.pitch, cam.distance), with
//! MagicaVoxel's mouse: right-drag rotates, middle-drag (or Shift + right-drag) pans, the wheel
//! zooms. Same in the Model and Render views.

use magic_prism::settings::{orbit_direction, Snapshot};
use serde_json::json;

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn orthographic(s: &Snapshot) -> bool {
    s.string("cam.projection", "pers") == "orth"
}

/// Rotate by a mouse drag in points.
pub fn rotate(s: &mut Snapshot, dx: f32, dy: f32) {
    // With the picture rolled, follow the mouse in the picture's own axes.
    let (sn, c) = (s.num("cam.roll", 0.0).to_radians() as f32).sin_cos();
    let (dx, dy) = (dx * c - dy * sn, dy * c + dx * sn);
    let yaw = s.num("cam.yaw", -135.0) - dx as f64 * 0.4;
    let pitch = (s.num("cam.pitch", 30.0) + dy as f64 * 0.4).clamp(-89.0, 89.0);
    s.set("cam.yaw", json!((((yaw + 180.0) % 360.0) + 360.0) % 360.0 - 180.0));
    s.set("cam.pitch", json!(pitch));
}

/// Orbit the camera by `degrees` about world axis `axis` (0 X, 1 Y, 2 Z) through the target,
/// keeping its distance and its roll (a turntable: orbiting about X or Y doesn't tip the picture
/// over), then read back yaw and pitch. Refused when it would look straight up or down.
pub fn orbit_about(s: &mut Snapshot, axis: usize, degrees: f64) {
    let f = magic_prism::settings::frame(s, 0.0).camera;
    let (sn, c) = degrees.to_radians().sin_cos();
    let rot = |v: [f64; 3]| {
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut o = v;
        o[a] = v[a] * c - v[b] * sn;
        o[b] = v[a] * sn + v[b] * c;
        o
    };
    let fwd = rot(f.forward);
    if fwd[2].abs() > 0.9997 {
        return;
    }
    let back = fwd.map(|v| -v);
    let yaw = back[1].atan2(back[0]).to_degrees();
    let pitch = back[2].asin().to_degrees();
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    s.set("cam.yaw", json!(r3(yaw)));
    s.set("cam.pitch", json!(r3(pitch.clamp(-89.0, 89.0))));
}

/// Move the target so the scene follows the mouse; `height` is the view's height in points.
pub fn pan(s: &mut Snapshot, dx: f32, dy: f32, height: f32) {
    let back = orbit_direction(s.num("cam.yaw", -135.0), s.num("cam.pitch", 30.0));
    let forward = [-back[0], -back[1], -back[2]];
    let right = norm(cross(forward, [0.0, 0.0, 1.0]));
    let up = norm(cross(right, forward));
    let (right, up) = magic_prism::settings::roll_basis(right, up, s.num("cam.roll", 0.0));
    // World units per point at the target.
    let span = if orthographic(s) {
        s.num("cam.orthoSize", 100.0)
    } else {
        2.0 * s.num("cam.distance", 100.0) * (s.num("cam.fov", 45.0).to_radians() / 2.0).tan()
    };
    let k = span / height.max(1.0) as f64;
    let t = s.vec("cam.target", [0.0; 3]);
    let moved = [0, 1, 2].map(|i| t[i] - right[i] * dx as f64 * k + up[i] * dy as f64 * k);
    s.set("cam.target", json!(moved));
}

/// Zoom by wheel steps (positive = closer).
pub fn zoom(s: &mut Snapshot, steps: f32) {
    let f = (-steps as f64 * 0.0025).exp();
    if orthographic(s) {
        s.set("cam.orthoSize", json!((s.num("cam.orthoSize", 100.0) * f).clamp(1.0, 20000.0)));
    } else {
        s.set("cam.distance", json!((s.num("cam.distance", 100.0) * f).clamp(1.0, 50000.0)));
    }
}

/// Look at a world box (inclusive voxel corners) so it fills most of the view.
pub fn frame_box(s: &mut Snapshot, lo: [f64; 3], hi: [f64; 3]) {
    let center = [0, 1, 2].map(|i| (lo[i] + hi[i] + 1.0) / 2.0);
    let size = [0, 1, 2].map(|i| hi[i] - lo[i] + 1.0);
    let radius = (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]).sqrt() / 2.0;
    let half = (s.num("cam.fov", 45.0).to_radians() / 2.0).tan();
    s.set("cam.target", json!(center));
    s.set("cam.distance", json!((radius / half * 1.15).max(8.0)));
    s.set("cam.orthoSize", json!((radius * 2.3).max(8.0)));
}

/// The view a newly opened scene gets: from the front left and a little above (yaw -135,
/// pitch 30, no roll), looking at the middle of the box, far enough back to fit it. The lens
/// (projection, field of view, aperture) stays.
pub fn reset(s: &mut Snapshot, lo: [f64; 3], hi: [f64; 3]) {
    s.set("cam.yaw", json!(-135.0));
    s.set("cam.pitch", json!(30.0));
    s.set("cam.roll", json!(0.0));
    frame_box(s, lo, hi);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_is_the_view_a_new_scene_opens_with() {
        // A scene that has just been opened: the defaults, framed.
        let (lo, hi) = ([-20.0, -8.0, 0.0], [19.0, 7.0, 39.0]);
        let mut fresh = Snapshot(Default::default());
        for (k, v) in [("cam.yaw", json!(-135.0)), ("cam.pitch", json!(30.0)), ("cam.roll", json!(0.0)), ("cam.fov", json!(45.0))] {
            fresh.set(k, v);
        }
        frame_box(&mut fresh, lo, hi);
        // The same scene after the view was turned, rolled, panned and zoomed.
        let mut s = snap(72.0, -40.0, 15.0);
        s.set("cam.fov", json!(45.0));
        s.set("cam.target", json!([300.0, -4.0, 9.0]));
        s.set("cam.distance", json!(7.0));
        s.set("cam.orthoSize", json!(3.0));
        reset(&mut s, lo, hi);
        for k in ["cam.yaw", "cam.pitch", "cam.roll", "cam.target", "cam.distance", "cam.orthoSize"] {
            assert_eq!(s.0.get(k), fresh.0.get(k), "{k}");
        }
        // The target is the middle of the scene, not the origin, and the scene fits.
        assert_eq!(s.vec("cam.target", [9.0; 3]), [0.0, 0.0, 20.0]);
        let radius = (40.0f64 * 40.0 + 16.0 * 16.0 + 40.0 * 40.0).sqrt() / 2.0;
        assert!(s.num("cam.distance", 0.0) * (22.5f64).to_radians().tan() > radius);
        // The lens is left alone.
        let mut wide = snap(0.0, 0.0, 0.0);
        wide.set("cam.fov", json!(90.0));
        wide.set("cam.projection", json!("orth"));
        reset(&mut wide, lo, hi);
        assert_eq!((wide.num("cam.fov", 0.0), wide.string("cam.projection", "pers")), (90.0, "orth".to_string()));
        assert!(wide.num("cam.distance", 0.0) < s.num("cam.distance", 0.0));
    }

    fn snap(yaw: f64, pitch: f64, roll: f64) -> Snapshot {
        let mut s = Snapshot(Default::default());
        s.set("cam.yaw", json!(yaw));
        s.set("cam.pitch", json!(pitch));
        s.set("cam.roll", json!(roll));
        s
    }

    #[test]
    fn orbit_about_z_is_yaw() {
        let mut s = snap(-135.0, 30.0, 0.0);
        orbit_about(&mut s, 2, 20.0);
        assert!((s.num("cam.yaw", 0.0) + 115.0).abs() < 1e-3, "{}", s.num("cam.yaw", 0.0));
        assert!((s.num("cam.pitch", 0.0) - 30.0).abs() < 1e-3);
        assert!(s.num("cam.roll", 9.0).abs() < 1e-3);
    }

    #[test]
    fn orbit_keeps_roll() {
        let mut s = snap(-135.0, 30.0, 10.0);
        orbit_about(&mut s, 0, 25.0);
        assert_eq!(s.num("cam.roll", 0.0), 10.0);
    }

    #[test]
    fn orbit_about_x_round_trip() {
        let mut s = snap(-135.0, 30.0, 10.0);
        orbit_about(&mut s, 0, 25.0);
        orbit_about(&mut s, 0, -25.0);
        for (k, v) in [("cam.yaw", -135.0), ("cam.pitch", 30.0), ("cam.roll", 10.0)] {
            assert!((s.num(k, 0.0) - v).abs() < 1e-2, "{k} {}", s.num(k, 0.0));
        }
    }
}
