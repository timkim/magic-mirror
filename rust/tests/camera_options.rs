//! The camera options: the aperture's shape (`cam.blades`), the panorama (`cam.projection` pano),
//! the indirect light clamp (`rt.clamp`) and motion blur (`mb.*`). All off by default, and off
//! they change nothing.

mod support;

use magic_prism::renderer::Renderer;
use magic_prism::scene::{place_models, place_models_between, pose_between, SceneBaker};
use magic_prism::settings::{camera_over_shutter, frame, motion_blur, post, slices, Snapshot};
use magic_prism::vox::{self, Node, TransformFrame, VoxFile, IDENTITY};
use magic_prism::vox_settings::{camera_from_slot, settings_differ, settings_from_vox, settings_to_vox, slot_from_camera};
use magic_prism::vox_write::{save, Changes};
use magic_prism::Session;
use serde_json::{json, Map, Value};
use support::{one, write_vox, Obj, SceneSpec};

fn snapshot(pairs: &[(&str, Value)]) -> Snapshot {
    let mut s = Snapshot(Map::new());
    for (k, v) in pairs {
        s.set(k, v.clone());
    }
    s
}

fn block(size: u8, id: u8) -> Vec<[u8; 4]> {
    (0..size).flat_map(|z| (0..size).flat_map(move |y| (0..size).map(move |x| [x, y, z, id]))).collect()
}

fn cube(size: u8, id: u8, at: [i32; 3]) -> Obj {
    Obj { size: [size as i32; 3], voxels: block(size, id), translation: Some(at), ..Default::default() }
}

const EMIT: [(&str, &str); 3] = [("_type", "_emit"), ("_emit", "0.5"), ("_flux", "1")];

fn key(frame: i32, translation: [i32; 3], raw: &[(&str, &str)]) -> TransformFrame {
    TransformFrame { rotation: IDENTITY, translation, frame: Some(frame), raw: raw.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}

/// Object `i` of a `write_vox` scene, keyed.
fn animate(file: &mut VoxFile, i: i32, keys: Vec<TransformFrame>) {
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&(2 + 2 * i)) else { panic!("no object {i}") };
    *frames = keys;
}

fn camera_keys(yaw: [f64; 2]) -> Value {
    let k = |frame: i32, yaw: f64| json!({ "frame": frame, "target": [0, 0, 0], "yaw": yaw, "pitch": 0, "distance": 60, "fov": 45, "orthoSize": 60, "ease": "linear" });
    json!(json!([k(0, yaw[0]), k(1, yaw[1])]).to_string())
}

#[test]
fn the_settings_reach_the_renderer() {
    let f = |pairs: &[(&str, Value)]| frame(&snapshot(pairs), 0.0);
    let d = f(&[]);
    assert_eq!((d.camera.blades, d.camera.panorama, d.sampling.clamp, d.camera_close.is_none()), (0, false, 0.0, true));
    assert!(motion_blur(&snapshot(&[])).is_none());
    for (n, want) in [(0, 0), (1, 0), (2, 0), (3, 3), (6, 6), (12, 12), (40, 12), (-3, 0)] {
        assert_eq!(f(&[("cam.blades", json!(n))]).camera.blades, want, "{n}");
    }
    // The dropdown's text is as good as a number.
    assert_eq!(f(&[("cam.blades", json!("5"))]).camera.blades, 5);
    assert_eq!(f(&[("rt.clamp", json!(-1))]).sampling.clamp, 0.0);
    let mb = |shutter: f64, steps: i32| motion_blur(&snapshot(&[("mb.enabled", json!(true)), ("mb.shutter", json!(shutter)), ("mb.steps", json!(steps))]));
    assert_eq!((mb(0.5, 4), mb(3.0, 99), mb(0.2, 0), mb(0.0, 4)), (Some((0.5, 4)), Some((1.0, 16)), Some((0.2, 1)), None));
}

/// The panorama looks along the camera's heading with the horizon level, whatever its pitch and
/// roll, and straight down too; the camera itself keeps its pitch (the app orbits by it).
#[test]
fn a_panorama_is_level() {
    let cam = |pairs: &[(&str, Value)]| frame(&snapshot(&[&[("cam.projection", json!("pano")), ("cam.yaw", json!(180)), ("cam.aperture", json!(2))], pairs].concat()), 0.0).camera;
    for (pitch, roll) in [(0, 0), (40, 0), (-60, 25), (90, 0)] {
        let c = cam(&[("cam.pitch", json!(pitch)), ("cam.roll", json!(roll))]);
        let t = c.traced();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
        assert_eq!((t.up, t.aperture, t.forward[2]), ([0.0, 0.0, 1.0], 0.0, 0.0));
        if pitch != 90 {
            assert!(near(t.forward, [1.0, 0.0, 0.0]) && near(t.right, [0.0, -1.0, 0.0]), "{t:?}");
        }
        assert!((c.forward[2] + (pitch as f64).to_radians().sin()).abs() < 1e-6 && t.position == c.position);
    }
}

/// Saved with the scene only when changed, and read back the same. A camera slot keeps the
/// panorama as a perspective camera with a mark.
#[test]
fn the_settings_are_saved_with_the_scene() {
    let bytes = write_vox(&one("a", [1, 1, 1], &[[0, 0, 0, 1]]));
    let file = vox::parse(&bytes).unwrap();
    let opened = settings_from_vox(&file);
    let defaults = [("cam.blades", json!(0)), ("cam.bladeRotation", json!(0)), ("rt.clamp", json!(0)), ("mb.enabled", json!(false)), ("mb.shutter", json!(0.5)), ("mb.steps", json!(4))];
    let with = |pairs: &[(&str, Value)]| {
        let mut s = Snapshot(opened.clone());
        pairs.iter().for_each(|(k, v)| s.set(k, v.clone()));
        s
    };
    assert!(!settings_differ(&file, &with(&defaults)), "the defaults are not written");
    let set = [("cam.blades", json!(6)), ("cam.bladeRotation", json!(-15.5)), ("rt.clamp", json!(4)), ("mb.enabled", json!(true)), ("mb.shutter", json!(0.25)), ("mb.steps", json!(9))];
    let s = with(&set);
    let mut f = file.clone();
    assert!(settings_to_vox(&mut f, &s));
    let mut slot = with(&[("cam.projection", json!("pano")), ("cam.yaw", json!(20)), ("cam.distance", json!(50))]);
    let stored = slot_from_camera(&slot, None);
    assert_eq!(stored["_mode"], "pers", "what MagicaVoxel shows");
    f.cameras = vec![(0, stored.clone())];
    let back = vox::parse(&save(&bytes, &f, &Changes { render_objects: true, cameras: true, ..Default::default() })).unwrap();
    let again = Snapshot(settings_from_vox(&back));
    for (k, v) in &set[..3] {
        assert_eq!(again.num(k, f64::NAN), v.as_f64().unwrap(), "{k}");
    }
    assert_eq!(motion_blur(&again), Some((0.25, 9)));
    assert!(!settings_differ(&back, &again));
    assert_eq!((again.string("cam.projection", ""), again.num("cam.distance", 0.0)), ("pano".to_string(), 50.0));
    // Storing an ordinary view over it takes the mark out.
    slot.set("cam.projection", json!("pers"));
    let plain = slot_from_camera(&slot, Some(&stored));
    f.cameras = vec![(0, plain)];
    assert_eq!(camera_from_slot(&f, 0)["cam.projection"], json!("pers"));
}

/// Between two frames: positions move on (whole voxels), rotations and flipbooks hold; and at
/// whole frames everything is as it always was.
#[test]
fn the_scene_between_two_frames() {
    let keys = [key(0, [0, 0, 0], &[]), key(2, [16, 0, 0], &[])];
    let x = |k: &[TransformFrame], t: f64| pose_between(k, t).1[0];
    assert_eq!([0.0, 0.125, 0.5, 1.0, 1.9, 2.0, 9.0].map(|t| x(&keys, t)), [0, 1, 4, 8, 15, 16, 16]);
    // A hold saved for MagicaVoxel has a key every frame; the jump is still at its end.
    let hold = [key(0, [0, 0, 0], &[("_ease", "hold")]), key(1, [0, 0, 0], &[("_baked", "1")]), key(2, [16, 0, 0], &[])];
    assert_eq!([1.0, 1.5, 1.99, 2.0].map(|t| x(&hold, t)), [0, 0, 0, 16]);

    let mut file = vox::parse(&write_vox(&SceneSpec { objects: vec![cube(4, 1, [0, 0, 2]), cube(4, 2, [0, 9, 2])], ..Default::default() })).unwrap();
    animate(&mut file, 0, keys.to_vec());
    let Some(Node::Shape { models, .. }) = file.nodes.get_mut(&5) else { panic!() };
    *models = vec![(1, Some(0)), (0, Some(1))];
    for t in 0..3 {
        assert!(place_models(&file, t) == place_models_between(&file, t as f64));
    }
    assert_eq!([0.0, 0.99, 1.0].map(|t| place_models_between(&file, t)[1].model), [1, 1, 0]);
    // The baker moves between moments and back, the same as baked afresh.
    let mut b = SceneBaker::new(file.clone(), 0).unwrap();
    let start = b.grid.to_dense();
    assert!(!b.set_moment(0.5).is_empty() && b.time == 0);
    let mid = b.grid.to_dense();
    assert!(mid != start);
    assert!(b.set_moment(0.51).is_empty(), "the same voxels: nothing to bake");
    b.set_time(1);
    assert!(b.grid.to_dense() == SceneBaker::new(file, 1).unwrap().grid.to_dense());
    b.set_time(0);
    assert!(b.grid.to_dense() == start, "back at the frame it was between");
}

#[test]
fn the_shutter_is_shared_out() {
    let s = snapshot(&[("mb.enabled", json!(true)), ("mb.steps", json!(4)), ("cam.keys", camera_keys([0.0, 40.0]))]);
    let sl = slices(&s, 0.0, 10).unwrap();
    assert_eq!(sl.iter().map(|s| s.samples).collect::<Vec<_>>(), [2, 3, 2, 3]);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-5;
    assert!(sl.iter().zip([0.0625, 0.1875, 0.3125, 0.4375]).all(|(s, t)| near(s.time, t)));
    // Each slice's camera starts where the last one's ended.
    assert!(sl.windows(2).all(|w| w[0].camera_close.as_ref() == Some(&w[1].camera)));
    assert_eq!(slices(&s, 0.0, 3).unwrap().iter().map(|s| s.samples).collect::<Vec<_>>(), [1, 1, 1]);
    // After the last key, or with no keys, the camera stands still.
    assert!(slices(&s, 1.0, 8).unwrap().iter().all(|s| s.camera_close.is_none()));
    assert!(camera_over_shutter(&s, 0.0).is_some() && camera_over_shutter(&s, 1.0).is_none());
    // A key that holds jumps at the next key, not before: no smear even with the shutter open
    // for the whole frame.
    let held = s.string("cam.keys", "").replace("linear", "hold");
    let s = snapshot(&[("mb.enabled", json!(true)), ("mb.shutter", json!(1)), ("cam.keys", json!(held))]);
    assert!(slices(&s, 0.0, 8).unwrap().iter().all(|s| s.camera_close.is_none()));
}

const SIZE: usize = 64;

/// The picture of frame 0 of a scene through `Session`, as the command, the app's exports and the
/// farm render it: RGBA rows.
fn render(r: Renderer, vox_bytes: &[u8], size: (usize, usize), samples: u32, pairs: &[(&str, Value)]) -> (Renderer, Vec<u8>) {
    let mut s = snapshot(&[("out.resolution", json!(format!("{}x{}", size.0, size.1))), ("out.previewScale", json!(1)), ("dn.enabled", json!(false)), ("ground.enabled", json!(false))]);
    pairs.iter().for_each(|(k, v)| s.set(k, v.clone()));
    let mut session = Session::new(r, vox_bytes, s, None, 0).unwrap();
    let png = session.render_frame(0, samples).unwrap();
    if let Ok(dir) = std::env::var("CAMERA_TEST_PNGS") {
        let n = std::fs::read_dir(&dir).unwrap().count();
        std::fs::write(format!("{dir}/{n:02}.png"), png).unwrap();
    }
    let px = session.renderer.read_pixels(&post(&session.settings));
    (session.renderer, px)
}

#[test]
fn the_options_render() {
    // GitHub's Windows runners have no GPU, only Windows' software adapter on DirectX 12, whose
    // shader compiler rejects the path tracer (the pipeline is built in Renderer::new, so this
    // has to be asked first). Rendering isn't tested there.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }));
    if let Ok(a) = &adapter {
        let info = a.get_info();
        if info.device_type == wgpu::DeviceType::Cpu && info.backend == wgpu::Backend::Dx12 {
            eprintln!("software adapter ({}): skipped", info.name);
            return;
        }
    }
    let Ok(r) = Renderer::new() else {
        eprintln!("no GPU: skipped");
        return;
    };
    let mut gpu = Some(r);
    let mut shot = |vox_bytes: &[u8], size: (usize, usize), samples: u32, pairs: &[&[(&str, Value)]]| -> Vec<u8> {
        let (r, px) = render(gpu.take().unwrap(), vox_bytes, size, samples, &pairs.concat());
        gpu = Some(r);
        px
    };
    let square = (SIZE, SIZE);
    let count = |px: &[u8]| px.chunks(4).filter(|p| p[..3].iter().any(|&v| v > 8)).count();
    let dark = [("sun.enabled", json!(false)), ("sky.intensity", json!(0)), ("bg.mode", json!("color")), ("bg.color", json!([0, 0, 0]))];

    // The defaults, written out, are the picture without them, in two scenes (one with every
    // option's subject in it: depth of field, glass and lamps, keys).
    let off = [
        ("cam.blades", json!(0)), ("cam.bladeRotation", json!(30)), ("rt.clamp", json!(0)),
        ("mb.enabled", json!(false)), ("mb.shutter", json!(1)), ("mb.steps", json!(16)),
    ];
    let glass = write_vox(&SceneSpec {
        objects: vec![
            Obj { size: [32, 32, 1], voxels: (0..32).flat_map(|x| (0..32).map(move |y| [x, y, 0, 1])).collect(), translation: Some([0, 0, 0]), ..Default::default() },
            cube(8, 2, [-6, 0, 5]), cube(8, 2, [6, 2, 5]), cube(2, 3, [0, 1, 2]), cube(2, 3, [0, -8, 4]),
        ],
        palette: vec![(1, [200, 195, 190, 255]), (2, [230, 240, 240, 255]), (3, [255, 200, 130, 255])],
        materials: vec![(2, vec![("_type", "_glass"), ("_trans", "0.95"), ("_ri", "1.45"), ("_rough", "0.1")]), (3, vec![("_type", "_emit"), ("_emit", "0.8"), ("_flux", "2")])],
        ..Default::default()
    });
    let view = [("cam.distance", json!(50)), ("cam.aperture", json!(1))];
    let plain = shot(&glass, square, 4, &[&view]);
    let corner = std::fs::read(support::repo_root().join("test-scenes/02-materials.vox")).unwrap();
    let keyed = [("cam.keys", camera_keys([0.0, 40.0]))];
    let plain2 = shot(&corner, square, 4, &[&keyed]);
    assert!(plain == shot(&glass, square, 4, &[&view, &off]) && plain2 == shot(&corner, square, 4, &[&keyed, &off]), "off changes nothing");

    // Bokeh: a small lamp far behind the focus spreads into the aperture's shape.
    let lamp = write_vox(&SceneSpec { palette: vec![(3, [255, 255, 255, 255])], materials: vec![(3, EMIT.to_vec())], ..SceneSpec { objects: vec![cube(4, 3, [0, 0, 0])], ..Default::default() } });
    let bokeh = |blades: i32, turn: i32| [("cam.distance", json!(100)), ("cam.focus", json!(30)), ("cam.fov", json!(30)), ("cam.pitch", json!(0)), ("cam.aperture", json!(5)), ("cam.blades", json!(blades)), ("cam.bladeRotation", json!(turn))];
    let disc = shot(&lamp, square, 96, &[&dark, &bokeh(0, 0)]);
    let tri = shot(&lamp, square, 96, &[&dark, &bokeh(3, 0)]);
    let six = shot(&lamp, square, 96, &[&dark, &bokeh(6, 0)]);
    let (d, t, s) = (count(&disc), count(&tri), count(&six));
    // By area a triangle is 0.41 of its circle and a hexagon 0.83 (the lamp's size adds a rim).
    assert!(d > 400 && t * 100 < d * 65 && t * 100 > d * 35, "triangle {t}, disc {d}");
    assert!(s * 100 < d * 96 && s > t, "hexagon {s}, disc {d}");
    // A corner at the top; turned half round, at the bottom.
    let turned = shot(&lamp, square, 96, &[&dark, &bokeh(3, 180)]);
    let halves = |px: &[u8]| -> (usize, usize) {
        let rows: Vec<usize> = px.chunks(SIZE * 4).map(count).filter(|&n| n > 0).collect();
        let (a, b) = rows.split_at(rows.len() / 2);
        (a.iter().sum(), b.iter().sum())
    };
    let ((top, bottom), (top2, bottom2)) = (halves(&tri), halves(&turned));
    assert!(top * 3 < bottom * 2 && top2 * 2 > bottom2 * 3, "{top} over {bottom}, turned {top2} over {bottom2}");

    // Panorama: a lamp of its own colour in each of the six directions.
    let colours = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255]];
    let at = [[30, 0, 0], [-30, 0, 0], [0, 30, 0], [0, -30, 0], [0, 0, 30], [0, 0, -30]];
    let six = write_vox(&SceneSpec {
        objects: at.iter().enumerate().map(|(i, &p)| cube(8, i as u8 + 1, p)).collect(),
        palette: colours.iter().enumerate().map(|(i, c)| (i + 1, [c[0], c[1], c[2], 255])).collect(),
        materials: (1..=6).map(|i| (i, EMIT.to_vec())).collect(),
        ..Default::default()
    });
    // Looking along +X (so -Y is to the right), level and looking down: the same places.
    for pitch in [0, 40] {
        let pano = [("cam.projection", json!("pano")), ("cam.yaw", json!(180)), ("cam.pitch", json!(pitch)), ("cam.distance", json!(1)), ("cam.aperture", json!(3))];
        let (w, h) = (128, 64);
        let px = shot(&six, (w, h), 4, &[&dark, &pano]);
        for (i, (x, y)) in [(w / 2, h / 2), (0, h / 2), (w / 4, h / 2), (w * 3 / 4, h / 2), (w / 3, 0), (w / 3, h - 1)].into_iter().enumerate() {
            let p = &px[(y * w + x) * 4..][..3];
            assert!((0..3).all(|k| (p[k] > 128) == (colours[i][k] > 128)), "pitch {pitch}, direction {:?}: {p:?} at {x},{y}", at[i]);
        }
        assert_eq!(px[(h / 2 * w + w - 1) * 4..][..3].iter().map(|&v| v > 128).collect::<Vec<_>>(), [false, true, false], "both edges are behind");
        assert!(px[(h / 2 * w + w / 8) * 4..][..3].iter().all(|&v| v < 8), "nothing between them");
    }

    // Clamp: far fewer bright specks in a glass and lamp scene, much the same light.
    let lit = [("sun.enabled", json!(false)), ("sky.intensity", json!(1.5)), ("rt.energy", json!(0)), ("rt.diffuse", json!(6)), ("post.exposure", json!(-3)), ("post.tonemap", json!("none")), ("cam.distance", json!(50)), ("bg.mode", json!("color")), ("bg.color", json!([0, 0, 0]))];
    let free = shot(&glass, square, 16, &[&lit]);
    let held = shot(&glass, square, 16, &[&lit, &[("rt.clamp", json!(4))]]);
    let level = |px: &[u8]| px.chunks(4).map(|p| p[..3].iter().map(|&v| v as f64).sum::<f64>()).collect::<Vec<_>>();
    let (a, b) = (level(&free), level(&held));
    // A speck: a pixel far brighter than the middle one of the nine around it.
    let specks = |v: &[f64]| {
        let inside = (1..SIZE - 1).flat_map(|y| (1..SIZE - 1).map(move |x| (x, y)));
        inside.filter(|&(x, y)| {
            let mut near: Vec<f64> = (0..9).map(|i| v[(y + i / 3 - 1) * SIZE + x + i % 3 - 1]).collect();
            near.sort_by(f64::total_cmp);
            v[y * SIZE + x] > near[4] + 120.0
        }).count()
    };
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    println!("clamp: {} specks to {}, mean {:.1} to {:.1}", specks(&a), specks(&b), mean(&a), mean(&b));
    assert!(specks(&b) * 3 < specks(&a), "{} specks, clamped {}", specks(&a), specks(&b));
    assert!(mean(&b) < mean(&a) && mean(&b) > mean(&a) * 0.92, "mean {} clamped {}", mean(&a), mean(&b));
    // What the camera sees directly is never clamped.
    let direct = shot(&lamp, square, 4, &[&dark]);
    assert!(direct == shot(&lamp, square, 4, &[&dark, &[("rt.clamp", json!(0.1))]]));

    // Motion blur of the camera: a turn smears a small lamp sideways; standing still, nothing.
    let small = write_vox(&SceneSpec { objects: vec![cube(2, 3, [24, 0, 0]), cube(1, 1, [0, -20, 0])], palette: vec![(3, [255, 255, 255, 255])], materials: vec![(3, EMIT.to_vec())], ..Default::default() });
    let width = |px: &[u8]| (0..SIZE).filter(|x| (0..SIZE).any(|y| px[(y * SIZE + x) * 4] > 8)).count();
    let blur = [("mb.enabled", json!(true)), ("mb.steps", json!(4))];
    let turn = [("cam.keys", camera_keys([0.0, 40.0]))];
    let sharp = shot(&small, square, 64, &[&dark, &turn]);
    let smeared = shot(&small, square, 64, &[&dark, &turn, &blur]);
    assert!(width(&smeared) > width(&sharp) + 4, "{} then {}", width(&sharp), width(&smeared));
    let still = [("cam.keys", camera_keys([10.0, 10.0]))];
    assert!(shot(&glass, square, 9, &[&still]) == shot(&glass, square, 9, &[&still, &blur]), "a camera that stands still");
    assert!(shot(&glass, square, 9, &[&view]) == shot(&glass, square, 9, &[&view, &blur]), "no keys");
    // Orthographic and panorama cameras blur too.
    for p in ["orth", "pano"] {
        let by = [("cam.projection", json!(p))];
        assert!(width(&shot(&small, square, 64, &[&dark, &turn, &by, &blur])) > width(&shot(&small, square, 64, &[&dark, &turn, &by])), "{p}");
    }

    // Motion blur of an object: 16 voxels in the frame, 8 of them with the shutter open.
    let bytes = write_vox(&SceneSpec { objects: vec![cube(2, 3, [0, -8, 0]), cube(1, 1, [0, 20, 0])], palette: vec![(3, [255, 255, 255, 255])], materials: vec![(3, EMIT.to_vec())], ..Default::default() });
    let mut file = vox::parse(&bytes).unwrap();
    animate(&mut file, 0, vec![key(0, [0, -8, 0], &[]), key(1, [0, 8, 0], &[])]);
    let moving = save(&bytes, &file, &Changes { graph: true, ..Default::default() });
    let side = [("cam.yaw", json!(0)), ("cam.pitch", json!(0)), ("cam.distance", json!(40)), ("cam.fov", json!(45))];
    let sharp = shot(&moving, square, 16, &[&dark, &side]);
    let steps = |n: i32| [("mb.enabled", json!(true)), ("mb.steps", json!(n))];
    let four = shot(&moving, square, 16, &[&dark, &side, &steps(4)]);
    let one = shot(&moving, square, 16, &[&dark, &side, &steps(1)]);
    assert!(width(&four) >= width(&sharp) * 5 / 2, "{} then {}", width(&sharp), width(&four));
    assert!(width(&one).abs_diff(width(&sharp)) <= 1, "one step is one moment: {} then {}", width(&sharp), width(&one));
    // The samples are shared out: each of the four places has about a quarter of the light, and
    // rendering the next picture without blur is back to the sharp one.
    assert!(four.chunks(4).map(|p| p[0]).max() < sharp.chunks(4).map(|p| p[0]).max());
    assert!(sharp == shot(&moving, square, 16, &[&dark, &side]));
}
