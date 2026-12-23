//! The voxel shapes (`shape.mode`): cubes stay as they were, and every other shape renders
//! whole, no larger than the cubes it stands for, with every kind of material.

mod support;

use magic_prism::renderer::Renderer;
use magic_prism::scene::SceneBaker;
use magic_prism::settings::{frame, post, Snapshot, SHAPES};
use magic_prism::vox;
use magic_prism::vox_settings::{settings_differ, settings_fingerprint, settings_from_vox, settings_to_vox};
use serde_json::{json, Map, Value};
use support::{one, write_vox, SceneSpec};

fn snapshot(pairs: &[(&str, Value)]) -> Snapshot {
    let mut s = Snapshot(Map::new());
    for (k, v) in pairs {
        s.set(k, v.clone());
    }
    s
}

fn cells(lo: [u8; 3], hi: [u8; 3], id: u8) -> Vec<[u8; 4]> {
    (lo[2]..hi[2]).flat_map(|z| (lo[1]..hi[1]).flat_map(move |y| (lo[0]..hi[0]).map(move |x| [x, y, z, id]))).collect()
}

#[test]
fn the_shape_settings_reach_the_renderer() {
    let shape = |pairs: &[(&str, Value)]| {
        let s = frame(&snapshot(pairs), 0.0).shape;
        (SHAPES[s.mode], s.radius)
    };
    assert_eq!(shape(&[]).0, "cube");
    for name in SHAPES {
        assert_eq!(shape(&[("shape.mode", json!(name))]).0, name);
    }
    assert_eq!(shape(&[("shape.mode", json!("round"))]), ("round", 0.25));
    assert_eq!(shape(&[("shape.mode", json!("round")), ("shape.round", json!(7))]), ("round", 0.5));
    assert_eq!(shape(&[("shape.mode", json!("round")), ("shape.round", json!(0))]).0, "cube", "no rounding");
    assert_eq!(shape(&[("shape.mode", json!("pyramid"))]).0, "cube", "a name this version doesn't know");
}

/// Saved with the scene in Magic Mirror's own rOBJ, only when changed; reopening gives it back.
#[test]
fn the_shape_is_saved_with_the_scene() {
    let bytes = write_vox(&one("a", [1, 1, 1], &[[0, 0, 0, 1]]));
    let file = vox::parse(&bytes).unwrap();
    let opened = Snapshot(settings_from_vox(&file));
    assert!(!opened.0.contains_key("shape.mode") && !settings_differ(&file, &opened));
    for name in SHAPES {
        let mut s = Snapshot(opened.0.clone());
        s.set("shape.mode", json!(name));
        s.set("shape.round", json!(if name == "round" { 0.8 } else { 0.5 }));
        assert_eq!(settings_differ(&file, &s), name != "cube", "{name}");
        let mut f = file.clone();
        assert_eq!(settings_to_vox(&mut f, &s), name != "cube");
        let saved = magic_prism::vox_write::save(&bytes, &f, &magic_prism::vox_write::Changes { render_objects: true, ..Default::default() });
        let back = vox::parse(&saved).unwrap();
        let reopened = Snapshot(settings_from_vox(&back));
        assert_eq!((reopened.string("shape.mode", "cube").as_str(), reopened.num("shape.round", 0.5)), (name, s.num("shape.round", 0.0)));
        assert!(!settings_differ(&back, &reopened));
        assert_eq!(settings_fingerprint(&reopened), settings_fingerprint(&s));
    }
    // A shape from a later version reads as unset.
    let mut f = file.clone();
    f.render_objects.push([("_type", "_magic_mirror"), ("_shape", "pyramid")].map(|(k, v)| (k.to_string(), v.to_string())).into_iter().collect());
    assert!(!settings_from_vox(&f).contains_key("shape.mode"));
}

const SIZE: u32 = 64;

fn render(r: &mut Renderer, scene: &[u8], samples: u32, pairs: &[(&str, Value)]) -> Vec<u8> {
    let baker = SceneBaker::new(vox::parse(scene).unwrap(), 0).unwrap();
    let mut base = vec![
        ("cam.target", json!([0, 0, 0])),
        ("cam.yaw", json!(-60)),
        ("cam.pitch", json!(25)),
        ("cam.distance", json!(26)),
        ("dn.enabled", json!(false)),
        ("post.tonemap", json!("none")),
    ];
    base.extend(pairs.iter().cloned());
    let s = snapshot(&base);
    r.set_scene(&baker.grid, &magic_prism::materials::build_material_table(&baker.file)).unwrap();
    r.resize(SIZE, SIZE);
    r.samples = 0;
    r.trace(&frame(&s, baker.grid.origin[2] as f64), samples);
    r.wait();
    let px = r.read_pixels(&post(&s));
    if let Ok(dir) = std::env::var("SHAPE_TEST_PNGS") {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::fs::write(format!("{dir}/{n:02}-{}.png", s.string("shape.mode", "default")), magic_prism::renderer::encode_png(SIZE, SIZE, &px).unwrap()).unwrap();
    }
    px
}

/// Black pixels: what a NaN shows as, and what light that never gets out of glass looks like.
fn black(px: &[u8]) -> usize {
    px.chunks(4).filter(|p| p[..3].iter().all(|&v| v < 3)).count()
}

/// Mean brightness of a block of the picture (fractions of its size).
fn mean(px: &[u8], x: (f64, f64), y: (f64, f64)) -> f64 {
    let at = |v: f64| (v * SIZE as f64) as usize;
    let (mut sum, mut n) = (0.0, 0.0);
    for j in at(y.0)..at(y.1) {
        for i in at(x.0)..at(x.1) {
            let o = 4 * (j * SIZE as usize + i);
            sum += px[o..o + 3].iter().map(|&v| v as f64).sum::<f64>() / 3.0;
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn every_shape_renders() {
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
    let shape = |name: &str| ("shape.mode", json!(name));

    // Cubes: the same picture, byte for byte, with the settings left out and at their defaults,
    // and after another shape has been rendered. Metal, glass, a lamp and a cloud on a floor.
    let mut v = cells([0, 0, 0], [12, 12, 1], 1);
    v.extend(cells([1, 1, 1], [4, 4, 4], 2));
    v.extend(cells([7, 1, 1], [11, 5, 5], 3));
    v.extend(cells([2, 7, 1], [4, 9, 3], 4));
    v.extend(cells([7, 7, 1], [11, 11, 5], 5));
    let mixed = write_vox(&SceneSpec {
        palette: vec![(1, [200, 190, 180, 255]), (2, [220, 220, 230, 255]), (3, [180, 230, 240, 255]), (4, [255, 200, 120, 255]), (5, [240, 240, 240, 255])],
        materials: vec![
            (2, vec![("_type", "_metal"), ("_metal", "1"), ("_rough", "0.1")]),
            (3, vec![("_type", "_glass"), ("_trans", "0.95"), ("_ri", "1.3"), ("_d", "0.02")]),
            (4, vec![("_type", "_emit"), ("_emit", "0.5"), ("_flux", "1")]),
            (5, vec![("_type", "_media"), ("_media_type", "_scatter"), ("_media", "1"), ("_d", "0.2")]),
        ],
        ..one("mixed", [12, 12, 5], &v)
    });
    let plain = render(&mut r, &mixed, 6, &[]);
    assert!(plain == render(&mut r, &mixed, 6, &[shape("cube"), ("shape.round", json!(0.5))]), "the defaults change nothing");
    for name in &SHAPES[1..] {
        let px = render(&mut r, &mixed, 6, &[shape(name)]);
        assert!(px != plain, "{name} looks like cubes");
    }
    assert!(plain == render(&mut r, &mixed, 6, &[shape("cube"), ("shape.round", json!(0.9))]), "back to cubes");

    // Silhouettes against a black background: a block with a step and a post, straight from the
    // side where the outline is the cubes' own. Nothing pokes out of the cubes and nothing in the
    // shape is black.
    let mut v = cells([0, 0, 0], [6, 6, 4], 1);
    v.extend(cells([0, 0, 4], [6, 3, 6], 1));
    let block = write_vox(&SceneSpec { palette: vec![(1, [230, 230, 230, 255])], ..one("block", [6, 6, 6], &v) });
    let view = |name: &str| {
        vec![shape(name), ("ground.enabled", json!(false)), ("bg.mode", json!("color")), ("bg.color", json!([0, 0, 0])), ("rt.antiAliasing", json!(false)), ("cam.distance", json!(14))]
    };
    let lit = |px: &[u8]| -> Vec<bool> { px.chunks(4).map(|p| p[..3].iter().any(|&v| v > 2)).collect() };
    let cube = lit(&render(&mut r, &block, 4, &view("cube")));
    let n = |m: &[bool]| m.iter().filter(|&&b| b).count();
    assert!(n(&cube) > 600, "{}", n(&cube));
    for name in &SHAPES[1..] {
        let m = lit(&render(&mut r, &block, 4, &view(name)));
        let out = m.iter().zip(&cube).filter(|(a, b)| **a && !**b).count();
        // Lego's studs stand in the empty cells above, and Marching and Clay fill the step's
        // inner corner: seen from here only the studs reach past the cubes' outline.
        assert!(*name == "lego" || out == 0, "{name}: {out} pixels outside the cubes");
        assert!(n(&m) * 10 > n(&cube) * 7, "{name}: {} of {}", n(&m), n(&cube));
        if ["round", "sphere", "cylinder"].contains(name) {
            assert!(n(&m) * 100 < n(&cube) * 98, "{name}: {} of {}", n(&m), n(&cube));
        }
    }

    // A glass block in front of the sky and the ground: light comes through it in every shape,
    // with no black holes.
    let glass = write_vox(&SceneSpec {
        palette: vec![(3, [240, 240, 240, 255])],
        materials: vec![(3, vec![("_type", "_glass"), ("_trans", "1"), ("_ri", "1.3"), ("_d", "0")])],
        ..one("glass", [8, 8, 8], &cells([0, 0, 0], [8, 8, 8], 3))
    });
    for name in SHAPES {
        let px = render(&mut r, &glass, 24, &[shape(name), ("cam.distance", json!(20)), ("ground.color", json!([0.4, 0.4, 0.4])), ("rt.trShadow", json!(true))]);
        let (through, around) = (mean(&px, (0.4, 0.6), (0.4, 0.6)), mean(&px, (0.0, 0.1), (0.4, 0.6)));
        assert!(through > around * 0.3, "{name}: {through} through the glass, {around} beside it");
        if name != "cube" {
            assert!(black(&px) == 0, "{name}: {} black pixels", black(&px));
        }
    }

    // A lamp in the dark lights the floor around it in every shape: not much less or more than a
    // cube does (a smaller lamp gives less light, a Lego one a little more).
    let mut v = cells([0, 0, 0], [16, 16, 1], 1);
    v.extend(cells([6, 6, 1], [10, 10, 5], 4));
    let lamp = write_vox(&SceneSpec {
        palette: vec![(1, [200, 200, 200, 255]), (4, [255, 255, 255, 255])],
        materials: vec![(4, vec![("_type", "_emit"), ("_emit", "0.3"), ("_flux", "1")])],
        ..one("lamp", [16, 16, 5], &v)
    });
    let dark = [("sun.enabled", json!(false)), ("sky.intensity", json!(0)), ("cam.pitch", json!(50))];
    let glow = |r: &mut Renderer, name: &str| {
        let px = render(r, &lamp, 32, &[dark.as_slice(), &[shape(name)]].concat());
        mean(&px, (0.3, 0.7), (0.72, 0.8))
    };
    let cube = glow(&mut r, "cube");
    assert!(cube > 10.0, "{cube}");
    for name in &SHAPES[1..] {
        let g = glow(&mut r, name);
        assert!(g > cube * 0.4 && g < cube * 1.3, "{name}: {g}, cubes {cube}");
    }

    // The ground cut: a slab sunk into the ground shows only what is above it.
    for name in SHAPES {
        let px = render(&mut r, &block, 2, &[shape(name), ("ground.height", json!(20)), ("ground.color", json!([0.2, 0.2, 0.2])), ("cam.target", json!([0, 0, 20]))]);
        assert!(px.chunks(4).all(|p| p[0].abs_diff(px[0]) < 40), "{name}: something shows below the ground");
    }
}
