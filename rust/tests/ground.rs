//! The fixed ground (`ground.height`): where the path tracer puts the ground, and that with the
//! ground on nothing below it is rendered. A scene without the setting renders exactly as before.

mod support;

use magic_prism::renderer::{ground_cut, Renderer};
use magic_prism::scene::{lamp_list, SceneBaker};
use magic_prism::settings::{frame, ground_height, post, Snapshot, GROUND_HEIGHT};
use magic_prism::vox;
use magic_prism::vox_settings::{settings_differ, settings_fingerprint, settings_from_vox, settings_to_vox};
use serde_json::{json, Map, Value};
use support::{write_vox, Obj, SceneSpec};

/// An 8-cube of glowing red, its box from z `bottom` to `bottom + 7`.
fn red_cube(bottom: i32) -> Vec<u8> {
    let voxels = (0..8u8).flat_map(|x| (0..8u8).flat_map(move |y| (0..8u8).map(move |z| [x, y, z, 1]))).collect();
    write_vox(&SceneSpec {
        objects: vec![Obj { name: "cube", size: [8, 8, 8], voxels, translation: Some([0, 0, bottom + 4]), ..Default::default() }],
        palette: vec![(1, [255, 0, 0, 255])],
        materials: vec![(1, vec![("_type", "_emit"), ("_emit", "1"), ("_flux", "1")])],
        ..Default::default()
    })
}

fn snapshot(pairs: &[(&str, Value)]) -> Snapshot {
    let mut s = Snapshot(Map::new());
    for (k, v) in pairs {
        s.set(k, v.clone());
    }
    s
}

#[test]
fn the_ground_is_the_setting_or_else_the_lowest_voxel() {
    let none = snapshot(&[]);
    assert_eq!(ground_height(&none, -6.0), -6.0);
    assert_eq!(frame(&none, -6.0).lighting.ground_height, -6.0);
    let fixed = snapshot(&[(GROUND_HEIGHT, json!(0))]);
    assert_eq!(ground_height(&fixed, -6.0), 0.0);
    assert_eq!(frame(&fixed, -6.0).lighting.ground_height, 0.0);
    // Through the job's settings JSON (what the farm sends) and back.
    let text = serde_json::to_string(&Value::Object(fixed.0.clone())).unwrap();
    let back = Snapshot(serde_json::from_str::<Value>(&text).unwrap().as_object().unwrap().clone());
    assert_eq!(frame(&back, -6.0).lighting.ground_height, 0.0);
}

/// The cut in grid cells: the ground's height above the grid's floor, only with the ground on;
/// 0 (nothing cut) when the ground is the lowest voxel, off, or below the scene.
#[test]
fn the_cut_is_the_ground_in_the_grid() {
    let at = |pairs: &[(&str, Value)], origin: i32, dims: usize| ground_cut(&frame(&snapshot(pairs), origin as f64).lighting, origin, dims);
    assert_eq!(at(&[], -6, 10), 0, "no setting: the ground is the grid's floor");
    assert_eq!(at(&[(GROUND_HEIGHT, json!(-6))], -6, 10), 0);
    assert_eq!(at(&[(GROUND_HEIGHT, json!(0))], -6, 10), 6);
    assert_eq!(at(&[(GROUND_HEIGHT, json!(20))], -6, 10), 10, "all of it");
    assert_eq!(at(&[(GROUND_HEIGHT, json!(-9))], -6, 10), 0, "a model raised off the ground");
    assert_eq!(at(&[(GROUND_HEIGHT, json!(0)), ("ground.enabled", json!(false))], -6, 10), 0, "ground off: nothing cut");
}

/// The lamp list without a cut is exactly what it always was (every test scene), and with one
/// leaves out the lamps below it.
#[test]
fn lamps_below_the_ground_are_left_out() {
    for path in support::scene_files() {
        let file = vox::parse(&std::fs::read(&path).unwrap()).unwrap();
        let baker = SceneBaker::new(file, 0).unwrap();
        let mats = magic_prism::materials::build_material_table(&baker.file);
        let (cells, powers) = baker.grid.lamp_cells(&mats);
        assert_eq!(lamp_list(&cells, &powers, 0), baker.grid.lamps(&mats), "{}", path.display());
    }
    let baker = SceneBaker::new(vox::parse(&red_cube(-4)).unwrap(), 0).unwrap();
    let mats = magic_prism::materials::build_material_table(&baker.file);
    let (cells, powers) = baker.grid.lamp_cells(&mats);
    let all = lamp_list(&cells, &powers, 0);
    let half = lamp_list(&cells, &powers, 4);
    assert!(all[0] > 0.0);
    // The cube's open voxels: its shell. Above the cut (grid z 4-7): the top and the sides' upper half.
    let n = |l: &[f32]| l[0] as usize;
    assert_eq!(n(&half), cells.iter().filter(|c| c[2] >= 4.0).count());
    assert!(n(&half) < n(&all) && n(&half) > 0);
    assert!(half[4..4 + 4 * n(&half)].chunks(4).all(|e| e[2] >= 4.0));
    assert_eq!(half[4 * n(&half) + 3], 1.0, "the cumulative power ends at 1");
    assert_eq!(n(&lamp_list(&cells, &powers, 8)), 0);
}

/// Saved in Magic Mirror's own rOBJ only when set; reopening gives it back; a file without it
/// has nothing to save and is written byte for byte.
#[test]
fn the_ground_is_saved_with_the_scene() {
    let bytes = red_cube(-4);
    let file = vox::parse(&bytes).unwrap();
    let opened = Snapshot(settings_from_vox(&file));
    assert!(opened.0.get(GROUND_HEIGHT).is_none());
    assert!(!settings_differ(&file, &opened));
    let mut f = file.clone();
    assert!(!settings_to_vox(&mut f, &opened));
    assert!(magic_prism::vox_write::save(&bytes, &f, &Default::default()) == bytes, "byte for byte");

    let mut s = Snapshot(opened.0.clone());
    s.set(GROUND_HEIGHT, json!(0));
    assert!(settings_differ(&file, &s));
    assert!(settings_fingerprint(&s) != settings_fingerprint(&opened));
    let mut f = file.clone();
    assert!(settings_to_vox(&mut f, &s));
    let saved = magic_prism::vox_write::save(&bytes, &f, &magic_prism::vox_write::Changes { render_objects: true, ..Default::default() });
    let back = vox::parse(&saved).unwrap();
    assert_eq!(back.render_object("_magic_mirror").and_then(|d| d.get("_ground_z")).map(String::as_str), Some("0"));
    let reopened = Snapshot(settings_from_vox(&back));
    assert_eq!(reopened.0.get(GROUND_HEIGHT).and_then(|v| v.as_f64()), Some(0.0));
    assert!(!settings_differ(&back, &reopened), "opening it again: nothing to save");
    assert_eq!(settings_fingerprint(&reopened), settings_fingerprint(&s));
    // MagicaVoxel's own entries are untouched by it.
    assert_eq!(back.render_objects.len(), file.render_objects.len() + 1);
    // Taken out again: the key and the then-empty entry go.
    let mut f = back.clone();
    assert!(settings_to_vox(&mut f, &opened));
    assert!(f.render_object("_magic_mirror").is_none());
}

/// Every reference scene: nothing in it sets the ground, so nothing about the ground changes.
#[test]
fn no_test_scene_carries_a_ground() {
    for path in support::scene_files() {
        let file = vox::parse(&std::fs::read(&path).unwrap()).unwrap();
        assert!(settings_from_vox(&file).get(GROUND_HEIGHT).is_none(), "{}", path.display());
    }
}

/// Renders on the GPU (lavapipe here), when there is one: the scene's red pixels. Ground and
/// camera from `pairs`.
fn red_pixels(r: &mut Renderer, vox_bytes: &[u8], pairs: &[(&str, Value)]) -> (usize, Vec<u8>) {
    let file = vox::parse(vox_bytes).unwrap();
    let baker = SceneBaker::new(file, 0).unwrap();
    let mut base = vec![
        ("out.resolution", json!("48x48")),
        ("out.previewScale", json!(1.0)),
        ("cam.fov", json!(60)),
        ("dn.enabled", json!(false)),
        ("sky.intensity", json!(0.2)),
        ("sun.enabled", json!(false)),
    ];
    base.extend(pairs.iter().cloned());
    let s = snapshot(&base);
    r.set_scene(&baker.grid, &magic_prism::materials::build_material_table(&baker.file)).unwrap();
    r.resize(48, 48);
    r.samples = 0;
    r.trace(&frame(&s, baker.grid.origin[2] as f64), 4);
    r.wait();
    let px = r.read_pixels(&post(&s));
    if let Ok(dir) = std::env::var("GROUND_TEST_PNGS") {
        let name = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("_").replace(['/', '"', '[', ']', ','], "");
        std::fs::write(format!("{dir}/{name}.png"), magic_prism::renderer::encode_png(48, 48, &px).unwrap()).unwrap();
    }
    // The glowing cube itself (the ground it lights is much darker).
    let red = px.chunks(4).filter(|p| p[0] > 200 && p[1] < 80).count();
    (red, px)
}

#[test]
fn nothing_below_the_ground_is_rendered() {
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
    let Ok(mut r) = Renderer::new() else {
        eprintln!("no GPU: skipped");
        return;
    };
    // Half sunk: z -4..3, the ground fixed at 0, seen from the side and above.
    let half = red_cube(-4);
    let side = [("cam.target", json!([0, 0, 0])), ("cam.yaw", json!(-135)), ("cam.pitch", json!(20)), ("cam.distance", json!(30))];
    let (whole, a) = red_pixels(&mut r, &half, &side);
    let (whole2, b) = red_pixels(&mut r, &half, &[side.as_slice(), &[(GROUND_HEIGHT, json!(-4))]].concat());
    assert!(whole > 100, "{whole}");
    assert_eq!((whole, &a), (whole2, &b), "a ground at the lowest voxel renders exactly as no setting");
    let (top, _) = red_pixels(&mut r, &half, &[side.as_slice(), &[(GROUND_HEIGHT, json!(0))]].concat());
    assert!(top * 10 < whole * 7 && top * 10 > whole * 3, "the top half only: {top} of {whole}");
    let (off, _) = red_pixels(&mut r, &half, &[side.as_slice(), &[(GROUND_HEIGHT, json!(0)), ("ground.enabled", json!(false))]].concat());
    // (The whole-cube render also counts the brightest of the ground it lights.)
    assert!(off * 4 > whole * 3 && off * 10 > top * 13, "ground off: all of it ({off}; {whole} standing on the ground, {top} cut)");

    // Wholly sunk (z -14..-7), the camera under the ground looking up at it: with the ground on
    // it isn't there at all; with the ground off it is.
    let deep = red_cube(-14);
    let below = [("cam.target", json!([0, 0, -10])), ("cam.yaw", json!(-135)), ("cam.pitch", json!(-50)), ("cam.distance", json!(30))];
    let (gone, _) = red_pixels(&mut r, &deep, &[below.as_slice(), &[(GROUND_HEIGHT, json!(0))]].concat());
    let (there, _) = red_pixels(&mut r, &deep, &[below.as_slice(), &[(GROUND_HEIGHT, json!(0)), ("ground.enabled", json!(false))]].concat());
    assert_eq!(gone, 0, "below the ground: not rendered");
    assert!(there > 100, "{there}");

    // Orthographic: the picture doesn't depend on the orbit distance. With a short one the eye
    // plane passes through the cube, and the half of it on the near side must still be drawn.
    let standing = red_cube(0);
    let ortho = |d: f64| [("cam.projection", json!("orth")), ("cam.orthoSize", json!(30)), ("cam.target", json!([0, 0, 4])), ("cam.yaw", json!(-135)), ("cam.pitch", json!(20)), ("cam.distance", json!(d))];
    let (far, _) = red_pixels(&mut r, &standing, &ortho(300.0));
    let (near, _) = red_pixels(&mut r, &standing, &ortho(1.0));
    assert!(far > 100, "{far}");
    assert!((near as i64 - far as i64).abs() * 50 <= far as i64, "orthographic at distance 1: {near} red pixels, at 300: {far}");
}
