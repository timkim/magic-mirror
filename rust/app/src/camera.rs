//! Orbit camera on the settings snapshot (cam.target, cam.yaw, cam.pitch, cam.distance), with
//! MagicaVoxel's mouse: right-drag rotates, middle-drag (or Shift + right-drag) pans, the wheel
//! zooms. Same in the Model and Render views.

use magic_prism::settings::Snapshot;
use serde_json::json;

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A direction component this small is taken as exactly 0 (as preview.wgsl's cleanDir does). The
/// shaders' grid march treats a component under 1e-9 as +1e-9 whatever its sign while stepping
/// by its sign, so a tiny negative one (yaw -90 gives x = -6e-17 from cos 90°) sent every ray of
/// an orthographic view a brick the wrong way: voxels smeared into stripes along that axis.
const TINY: f64 = 1e-7;

pub fn clean(v: [f64; 3]) -> [f64; 3] {
    v.map(|x| if x.abs() < TINY { 0.0 } else { x })
}

/// The camera's forward, right and up for `yaw`, `pitch`, `roll` (degrees), built from the
/// angles rather than from a cross product with world up, so straight down or up (pitch ±90°)
/// still turns with yaw (right is (-sin yaw, cos yaw, 0) at every pitch). The same as the path
/// tracer's camera (`settings::frame`) everywhere it isn't degenerate (within 0.00006° of ±90°,
/// where its right is always +X), with components under `TINY` set to exactly 0.
pub fn basis(yaw: f64, pitch: f64, roll: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    let forward = [-cp * cy, -cp * sy, -sp];
    // Past ±90° the camera is upside down, as settings::frame's cross product has it.
    let flip = if cp < 0.0 { -1.0 } else { 1.0 };
    let right = [-sy * flip, cy * flip, 0.0];
    let up = cross(right, forward);
    let (right, up) = magic_prism::settings::roll_basis(right, up, roll);
    (clean(forward), clean(right), clean(up))
}

/// The renderer's inputs for the Model view: `settings::frame` with the camera's axes from
/// `basis` (so a straight-down view keeps its yaw and draws without stripes). The Lens of the
/// Model view is this camera. The Render view keeps `settings::frame` as it is: that is what the
/// path tracer and the farm render. There is no panorama here: that projection shows the ordinary
/// perspective view.
pub fn frame(s: &Snapshot, ground: f64) -> magic_prism::settings::Frame {
    let mut f = magic_prism::settings::frame(s, ground);
    let (forward, right, up) = basis(s.num("cam.yaw", -135.0), s.num("cam.pitch", 30.0), s.num("cam.roll", 0.0));
    let target = s.vec("cam.target", [0.0; 3]);
    let dist = s.num("cam.distance", 100.0);
    let c = &mut f.camera;
    c.position = [0, 1, 2].map(|i| target[i] - forward[i] * dist);
    (c.forward, c.right, c.up) = (forward, right, up);
    c.panorama = false;
    f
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
    let (_, right, up) = basis(s.num("cam.yaw", -135.0), s.num("cam.pitch", 30.0), s.num("cam.roll", 0.0));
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

/// How much of the frame's narrower extent a framed box may fill (the rest is the margin).
pub const FILL: f64 = 0.9;

/// Width over height of the render output (`out.resolution`), e.g. 0.5625 for 1080 x 1920.
pub fn output_aspect(s: &Snapshot) -> f64 {
    let (w, h) = magic_prism::settings::output_size(s);
    w as f64 / h.max(1) as f64
}

/// Where to look and how far back to stand so a world box (inclusive voxel corners) fits a
/// frame of width / height `aspect`, seen from the snapshot's yaw, pitch and roll: the target is
/// the middle of the box, and every corner of the box lands inside the frame, its widest reach
/// filling `FILL` of the frame's width or height. Returns (target, distance, ortho size).
pub fn fit_box(s: &Snapshot, lo: [f64; 3], hi: [f64; 3], aspect: f64) -> ([f64; 3], f64, f64) {
    let center = [0, 1, 2].map(|i| (lo[i] + hi[i] + 1.0) / 2.0);
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    let cam = frame(s, 0.0).camera;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Half the frame's height and width per unit of depth (perspective), less the margin.
    let ky = (s.num("cam.fov", 45.0).to_radians() / 2.0).tan() * FILL;
    let kx = ky * aspect;
    let (mut distance, mut half_h) = (0.0f64, 0.0f64);
    for c in 0..8 {
        let p = [0, 1, 2].map(|i| if c >> i & 1 == 0 { lo[i] } else { hi[i] + 1.0 });
        let r = [0, 1, 2].map(|i| p[i] - center[i]);
        let (x, y, z) = (dot(r, cam.right).abs(), dot(r, cam.up).abs(), dot(r, cam.forward));
        // The corner is `distance + z` in front of the camera: far enough that it fits across
        // and up, and never behind or right at the camera.
        distance = distance.max(x / kx - z).max(y / ky - z).max(1.0 - z);
        half_h = half_h.max(y / FILL).max(x / (FILL * aspect));
    }
    (center, distance.max(8.0), (2.0 * half_h).max(8.0))
}

/// Look at a world box (inclusive voxel corners) so it fills most of a frame of width /
/// height `aspect`, in both projections (distance and ortho size are both set).
pub fn frame_box(s: &mut Snapshot, lo: [f64; 3], hi: [f64; 3], aspect: f64) {
    let (center, distance, ortho) = fit_box(s, lo, hi, aspect);
    s.set("cam.target", json!(center));
    s.set("cam.distance", json!(distance));
    s.set("cam.orthoSize", json!(ortho));
}

/// The view a newly opened scene gets: from the front left and a little above (yaw -135,
/// pitch 30, no roll), looking at the middle of the box, far enough back to fit it in a frame
/// of width / height `aspect`. The lens (projection, field of view, aperture) stays.
pub fn reset(s: &mut Snapshot, lo: [f64; 3], hi: [f64; 3], aspect: f64) {
    s.set("cam.yaw", json!(-135.0));
    s.set("cam.pitch", json!(30.0));
    s.set("cam.roll", json!(0.0));
    frame_box(s, lo, hi, aspect);
}

/// The pitch of the straight-down (and, negated, straight-up) view. Not quite 90°: the Model
/// view keeps yaw at exactly 90° (`frame`), but the path tracer's camera (settings::frame, also
/// what the farm renders) ignores yaw there (its right is always +X), so the Render view would turn
/// whichever way you were facing; 0.01° short, yaw still decides which way is up on screen and a
/// voxel's sides show less than a thousandth of a pixel at any zoom you'd use.
pub const STRAIGHT_DOWN: f64 = 89.99;

/// The nearest straight-on view to `yaw`, `pitch` (degrees): one of the four sides (pitch 0, yaw
/// a multiple of 90°), or the top or bottom when the pitch is steeper than 45° (exactly 45°
/// stays a side), with the yaw squared up too so the model's axes run along the screen's. Yaw
/// halves go to the larger multiple (-135° to -90°, 135° to 180°, 45° to 90°), and the yaw
/// comes back in (-180°, 180°].
pub fn square_view(yaw: f64, pitch: f64) -> (f64, f64) {
    let y = (yaw / 90.0 + 0.5).floor() * 90.0;
    let y = y.rem_euclid(360.0);
    let y = if y > 180.0 { y - 360.0 } else { y };
    let y = if y == 0.0 { 0.0 } else { y };
    (y, if pitch.abs() > 45.0 { pitch.signum() * STRAIGHT_DOWN } else { 0.0 })
}

/// Turn the camera to the nearest straight-on view (`square_view`) with no roll. Target,
/// distance, zoom and projection stay. The new yaw and pitch, or None when the view already was
/// straight on (then nothing is set).
pub fn square_up(s: &mut Snapshot) -> Option<(f64, f64)> {
    let (yaw, pitch, roll) = (s.num("cam.yaw", -135.0), s.num("cam.pitch", 30.0), s.num("cam.roll", 0.0));
    let (y, p) = square_view(yaw, pitch);
    let same_yaw = ((yaw - y).rem_euclid(360.0)).min((y - yaw).rem_euclid(360.0)) < 1e-6;
    if same_yaw && (pitch - p).abs() < 1e-6 && roll.abs() < 1e-6 {
        return None;
    }
    s.set("cam.yaw", json!(y));
    s.set("cam.pitch", json!(p));
    s.set("cam.roll", json!(0.0));
    Some((y, p))
}

impl crate::app::MirrorApp {
    /// Keys 5 and 6 (and the camera rail's button): look square at the nearest side, or the top
    /// or bottom. A view change only: no undo step, and the scene doesn't become unsaved (the
    /// view isn't part of what Save writes unless you store it in a camera slot or key it).
    pub fn square_view(&mut self) {
        match square_up(&mut self.settings) {
            Some((yaw, pitch)) => {
                self.changed();
                let side = if pitch > 45.0 { "top" } else if pitch < -45.0 { "bottom" } else { "side" };
                self.say(format!("View straight on from the {side} (yaw {yaw:.0}, pitch {pitch:.0})"));
            }
            None => self.say("The view is already straight on"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_view_takes_the_nearest_straight_on_view() {
        let d = STRAIGHT_DOWN;
        for (yaw, pitch, want) in [
            // Sides.
            (-135.0, 30.0, (-90.0, 0.0)),
            (135.0, 30.0, (180.0, 0.0)),
            (45.0, 0.0, (90.0, 0.0)),
            (-45.0, 0.0, (0.0, 0.0)),
            (359.0, 10.0, (0.0, 0.0)),
            (-359.0, 10.0, (0.0, 0.0)),
            (181.0, 0.0, (180.0, 0.0)),
            (-179.0, -20.0, (180.0, 0.0)),
            (-180.0, 0.0, (180.0, 0.0)),
            (44.9, 44.9, (0.0, 0.0)),
            (20.0, -44.0, (0.0, 0.0)),
            // Exactly 45° stays a side.
            (10.0, 45.0, (0.0, 0.0)),
            (10.0, -45.0, (0.0, 0.0)),
            // Top and bottom, the yaw squared up as well.
            (100.0, 45.1, (90.0, d)),
            (-135.0, 60.0, (-90.0, d)),
            (170.0, -60.0, (180.0, -d)),
            (-100.0, 89.0, (-90.0, d)),
            (30.0, 90.0, (0.0, d)),
            (-30.0, -90.0, (0.0, -d)),
            // Already straight on: the same.
            (0.0, 0.0, (0.0, 0.0)),
            (90.0, 0.0, (90.0, 0.0)),
            (-90.0, d, (-90.0, d)),
            (180.0, -d, (180.0, -d)),
        ] {
            assert_eq!(square_view(yaw, pitch), want, "yaw {yaw}, pitch {pitch}");
        }
    }

    /// 5 typed into a text or number field goes into the field: `keys` returns before the view
    /// keys whenever a field has the keyboard (fields::typing), and only then.
    #[test]
    fn five_in_a_field_is_typed_not_a_view_key() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let (mut text, mut size) = (String::new(), 32);
        let (name, number) = (egui::Id::unique("name field"), egui::Id::unique("size field"));
        // One frame as the app runs it: the keys' view of things first, then the fields.
        let frame = |events: Vec<egui::Event>, focus: Option<egui::Id>, text: &mut String, size: &mut i32| {
            let mut seen = (false, false);
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                let ctx = ui.ctx().clone();
                seen = (crate::fields::typing(&ctx), ctx.input(|i| i.key_pressed(egui::Key::Num5)));
                ui.add(egui::TextEdit::singleline(text).id(name));
                ui.push_id(number, |ui| ui.add(egui::DragValue::new(size)));
                match focus {
                    Some(f) => ui.memory_mut(|m| m.request_focus(f)),
                    None => ui.memory_mut(|m| m.stop_text_input()),
                }
            });
            out.textures_delta.clear();
            seen
        };
        let five = || vec![egui::Event::Key { key: egui::Key::Num5, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }, egui::Event::Text("5".into())];
        frame(vec![], Some(name), &mut text, &mut size);
        let (typing, pressed) = frame(five(), Some(name), &mut text, &mut size);
        assert!(typing && pressed, "the key is there, but the app's keys stop at `typing`");
        assert_eq!(text, "5");
        // With no field in focus, 5 reaches the view keys.
        frame(vec![], None, &mut text, &mut size);
        frame(vec![], None, &mut text, &mut size);
        assert_eq!(frame(five(), None, &mut text, &mut size), (false, true));
        assert_eq!(text, "5");
    }

    #[test]
    fn square_up_changes_only_the_turn_and_not_twice() {
        let mut s = snap(-135.0, 30.0, 12.0);
        s.set("cam.target", json!([3.0, 4.0, 5.0]));
        s.set("cam.distance", json!(77.0));
        s.set("cam.orthoSize", json!(21.0));
        s.set("cam.projection", json!("orth"));
        let before = s.0.clone();
        assert_eq!(square_up(&mut s), Some((-90.0, 0.0)));
        assert_eq!(s.num("cam.roll", 9.0), 0.0);
        for (k, v) in &before {
            if !["cam.yaw", "cam.pitch", "cam.roll"].contains(&k.as_str()) {
                assert_eq!(s.0.get(k), Some(v), "{k}");
            }
        }
        // Again: already straight on, nothing changes (no cycling between views).
        let once = s.0.clone();
        assert_eq!(square_up(&mut s), None);
        assert_eq!(s.0, once);
        // -180° is the same as 180°.
        let mut s = snap(-180.0, 0.0, 0.0);
        assert_eq!(square_up(&mut s), None);
        // From above: straight down, with the picture square to the model's axes (right along
        // a world axis, up along the other).
        let mut s = snap(-120.0, 70.0, 0.0);
        assert_eq!(square_up(&mut s), Some((-90.0, STRAIGHT_DOWN)));
        let c = magic_prism::settings::frame(&s, 0.0).camera;
        assert!(c.forward[2] < -0.99999);
        for v in [c.right, c.up] {
            let big = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
            assert!(big > 0.99999 && v[2].abs() < 1e-3, "{v:?}");
        }
        // The view keys aren't saved with the scene: the fingerprint Save compares (what makes
        // the scene unsaved) doesn't change.
        let mut s = snap(-135.0, 30.0, 5.0);
        let saved = magic_prism::vox_settings::settings_fingerprint(&s);
        square_up(&mut s);
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&s), saved);
    }

    #[test]
    fn reset_is_the_view_a_new_scene_opens_with() {
        // A scene that has just been opened: the defaults, framed.
        let (lo, hi) = ([-20.0, -8.0, 0.0], [19.0, 7.0, 39.0]);
        let mut fresh = Snapshot(Default::default());
        for (k, v) in [("cam.yaw", json!(-135.0)), ("cam.pitch", json!(30.0)), ("cam.roll", json!(0.0)), ("cam.fov", json!(45.0))] {
            fresh.set(k, v);
        }
        frame_box(&mut fresh, lo, hi, PORTRAIT);
        // The same scene after the view was turned, rolled, panned and zoomed.
        let mut s = snap(72.0, -40.0, 15.0);
        s.set("cam.fov", json!(45.0));
        s.set("cam.target", json!([300.0, -4.0, 9.0]));
        s.set("cam.distance", json!(7.0));
        s.set("cam.orthoSize", json!(3.0));
        reset(&mut s, lo, hi, PORTRAIT);
        for k in ["cam.yaw", "cam.pitch", "cam.roll", "cam.target", "cam.distance", "cam.orthoSize"] {
            assert_eq!(s.0.get(k), fresh.0.get(k), "{k}");
        }
        // The target is the middle of the scene, not the origin, and the scene fits.
        assert_eq!(s.vec("cam.target", [9.0; 3]), [0.0, 0.0, 20.0]);
        assert_fits(&s, lo, hi, PORTRAIT);
        // The lens is left alone.
        let mut wide = snap(0.0, 0.0, 0.0);
        wide.set("cam.fov", json!(90.0));
        wide.set("cam.projection", json!("orth"));
        reset(&mut wide, lo, hi, PORTRAIT);
        assert_eq!((wide.num("cam.fov", 0.0), wide.string("cam.projection", "pers")), (90.0, "orth".to_string()));
        assert!(wide.num("cam.distance", 0.0) < s.num("cam.distance", 0.0));
    }

    const PORTRAIT: f64 = 1080.0 / 1920.0;
    const SHAPES: [f64; 3] = [PORTRAIT, 1.0, 1920.0 / 1080.0];

    /// Where a world point lands in the frame (-1..1 across and up), as the path tracer's rays
    /// see it (shaders/pathtrace.wgsl: vertical field of view or ortho height, width = height
    /// x aspect).
    fn ndc(s: &Snapshot, p: [f64; 3], aspect: f64) -> (f64, f64) {
        let c = magic_prism::settings::frame(s, 0.0).camera;
        let r = [0, 1, 2].map(|i| p[i] - c.position[i]);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let depth = if c.orthographic {
            1.0
        } else {
            let d = dot(r, c.forward);
            assert!(d > 0.0, "a corner is behind the camera");
            d
        };
        (dot(r, c.right) / (depth * c.scale * aspect), dot(r, c.up) / (depth * c.scale))
    }

    /// Every corner of the box is inside the frame with the margin, and the fit is tight: some
    /// corner reaches the margin across or up.
    fn assert_fits(s: &Snapshot, lo: [f64; 3], hi: [f64; 3], aspect: f64) {
        let mut reach = 0.0f64;
        for c in 0..8 {
            let p = [0, 1, 2].map(|i| if c >> i & 1 == 0 { lo[i] } else { hi[i] + 1.0 });
            let (x, y) = ndc(s, p, aspect);
            reach = reach.max(x.abs()).max(y.abs());
        }
        assert!(reach <= FILL + 1e-9, "cut off or no margin: reach {reach} at aspect {aspect}");
        assert!(reach >= FILL - 1e-6, "framed loosely: reach {reach} at aspect {aspect}");
    }

    #[test]
    fn the_whole_scene_fits_every_output_shape_in_both_projections() {
        let scenes = [
            ([-20.0, -20.0, 0.0], [19.0, 19.0, 39.0]), // a new scene's 40-cube
            ([-100.0, -60.0, 0.0], [99.0, 59.0, 3.0]), // flat and wide
            ([-2.0, -2.0, 0.0], [1.0, 1.0, 119.0]),    // tall and thin
        ];
        for (lo, hi) in scenes {
            for aspect in SHAPES {
                for (yaw, pitch, roll) in [(-135.0, 30.0, 0.0), (20.0, -10.0, 25.0), (90.0, 80.0, 0.0)] {
                    for (projection, fov) in [("pers", 45.0), ("pers", 20.0), ("pers", 100.0), ("orth", 45.0)] {
                        let mut s = snap(yaw, pitch, roll);
                        s.set("cam.projection", json!(projection));
                        s.set("cam.fov", json!(fov));
                        frame_box(&mut s, lo, hi, aspect);
                        assert_fits(&s, lo, hi, aspect);
                    }
                }
            }
        }
    }

    #[test]
    fn the_new_cube_in_portrait_is_not_cut_off_at_the_sides() {
        // The bug: the default camera fitted a 40-cube for a square frame, so a 1080 x 1920
        // render lost its left and right edges. Fitted for portrait it stands further back
        // than for square, and further than for landscape (where height is what limits).
        let (lo, hi) = ([-20.0, -20.0, 0.0], [19.0, 19.0, 39.0]);
        let dist = |aspect| {
            let mut s = snap(-135.0, 30.0, 0.0);
            s.set("cam.fov", json!(45.0));
            reset(&mut s, lo, hi, aspect);
            (s.num("cam.distance", 0.0), s.num("cam.orthoSize", 0.0))
        };
        let (portrait, square, landscape) = (dist(PORTRAIT), dist(1.0), dist(16.0 / 9.0));
        assert!(portrait.0 > square.0 * 1.3 && portrait.1 > square.1 * 1.3, "{portrait:?} {square:?}");
        // The old fit (the bounding sphere for a square frame) stood about 96 back.
        assert!(portrait.0 > 120.0, "{portrait:?}");
        assert!(square.0 >= landscape.0 && square.1 >= landscape.1);
        // A wider frame than needed only adds room at the sides: an even wider one changes nothing.
        assert_eq!(dist(16.0 / 9.0), dist(3.0));
    }

    #[test]
    fn output_aspect_reads_the_output_size() {
        let mut s = Snapshot(Default::default());
        s.set("out.resolution", json!("1080x1920"));
        assert!((output_aspect(&s) - PORTRAIT).abs() < 1e-3);
        s.set("out.resolution", json!("1920x1080"));
        assert!((output_aspect(&s) - 16.0 / 9.0).abs() < 1e-3);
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

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Straight down and straight up, at any yaw (and roll): an orthonormal, right-handed basis
    /// looking along ∓Z whose right is (-sin yaw, cos yaw, 0) turned by roll, with no tiny
    /// leftovers of cos 90° (they made the shaders' grid march draw stripes).
    #[test]
    fn straight_down_and_up_keep_yaw() {
        for pitch in [90.0, -90.0] {
            for yaw in [-180.0, -135.0, -90.0, -30.0, 0.0, 45.0, 90.0, 180.0] {
                for roll in [0.0, 30.0] {
                    let (f, r, u) = basis(yaw, pitch, roll);
                    let what = format!("yaw {yaw} pitch {pitch} roll {roll}");
                    for (a, b) in [(f, r), (r, u), (u, f)] {
                        assert!(dot(a, b).abs() < 1e-12, "{what}");
                    }
                    for v in [f, r, u] {
                        assert!((dot(v, v) - 1.0).abs() < 1e-12, "{what}");
                        assert!(v.iter().all(|x| *x == 0.0 || x.abs() >= TINY), "a tiny component: {v:?}, {what}");
                    }
                    assert_eq!(f, [0.0, 0.0, -pitch.signum()], "{what}");
                    // Right-handed: right × up is backwards (towards the camera).
                    let c = cross(r, u);
                    assert!((0..3).all(|i| (c[i] + f[i]).abs() < 1e-12), "{what}");
                    let (y, k) = (yaw.to_radians(), roll.to_radians());
                    let flat = [-y.sin(), y.cos(), 0.0];
                    assert!((dot(r, flat) - k.cos()).abs() < 1e-12, "yaw ignored: right {r:?}, {what}");
                }
            }
        }
        // Different yaws give different pictures straight down.
        assert_ne!(basis(0.0, 90.0, 0.0).1, basis(-90.0, 90.0, 0.0).1);
    }

    /// Approaching straight down the axes slide smoothly into the straight-down ones (no jump at
    /// the last step, as settings::frame's right had when it fell back to +X), and away from
    /// ±90° they are the path tracer's (settings::frame) to rounding.
    #[test]
    fn basis_is_continuous_and_matches_the_path_tracer() {
        for yaw in [-90.0, 0.0, 37.0, 180.0] {
            let (f0, r0, u0) = basis(yaw, 90.0, 0.0);
            for eps in [1.0, 1e-2, 1e-4, 1e-6, 1e-8] {
                let (f, r, u) = basis(yaw, 90.0 - eps, 0.0);
                let gap = [(f, f0), (r, r0), (u, u0)].iter().map(|(a, b)| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
                assert!(gap <= eps.to_radians() * 1.01 + 1e-9, "yaw {yaw}, 90 - {eps}: gap {gap}");
            }
            for pitch in [-89.99, -45.0, 0.0, 30.0, 89.0, 89.99] {
                let mut s = snap(yaw, pitch, 15.0);
                s.set("cam.target", json!([3.0, -4.0, 5.0]));
                let (a, b) = (magic_prism::settings::frame(&s, 0.0).camera, frame(&s, 0.0).camera);
                for (p, q) in [(a.forward, b.forward), (a.right, b.right), (a.up, b.up), (a.position, b.position)] {
                    assert!((0..3).all(|i| (p[i] - q[i]).abs() < 1e-6), "yaw {yaw} pitch {pitch}: {p:?} {q:?}");
                }
            }
        }
    }

    /// Panning straight down moves the target along the picture's own axes, whatever the yaw
    /// (at exactly 90° it used to divide a 1e-17 vector and barely move sideways).
    #[test]
    fn pan_straight_down_follows_the_picture() {
        for yaw in [-90.0, 0.0, 30.0] {
            let mut s = snap(yaw, 90.0, 0.0);
            s.set("cam.projection", json!("orth"));
            s.set("cam.orthoSize", json!(100.0));
            s.set("cam.target", json!([0.0, 0.0, 0.0]));
            pan(&mut s, 10.0, 0.0, 100.0);
            let t = s.vec("cam.target", [9.0; 3]);
            let (_, r, _) = basis(yaw, 90.0, 0.0);
            // Dragging right by a tenth of the view's height moves the target 10 voxels left.
            assert!((0..3).all(|i| (t[i] + 10.0 * r[i]).abs() < 1e-9), "yaw {yaw}: {t:?}");
        }
    }
}
