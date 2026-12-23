//! What a render is saved as, for compositing: the transparent background (`out.alpha`) and shadow
//! catcher (`ground.shadowCatcher`), the render passes (`out.passes`), and objects hidden from the
//! camera or without a shadow. All off by default, and off they change nothing.

mod support;

use magic_prism::passes::{material_colour, object_colour};
use magic_prism::renderer::Renderer;
use magic_prism::scene::{place_models, placements, SceneBaker, FLAG_KEYS, NO_CAMERA, NO_SHADOW};
use magic_prism::settings::{matte, passes, Snapshot};
use magic_prism::vox::{self, Node, TransformFrame, IDENTITY};
use magic_prism::vox_settings::{settings_differ, settings_from_vox, settings_to_vox};
use magic_prism::vox_write::{save, Changes};
use magic_prism::Session;
use serde_json::{json, Map, Value};
use support::{one, write_vox, Obj, SceneSpec};

type Pairs<'a> = &'a [(&'a str, Value)];

fn snapshot(pairs: Pairs) -> Snapshot {
    let mut s = Snapshot(Map::new());
    for (k, v) in pairs {
        s.set(k, v.clone());
    }
    s
}

fn block(name: &'static str, size: [u8; 3], id: u8, at: [i32; 3]) -> Obj {
    let voxels = (0..size[2]).flat_map(|z| (0..size[1]).flat_map(move |y| (0..size[0]).map(move |x| [x, y, z, id]))).collect();
    Obj { name, size: size.map(|v| v as i32), voxels, translation: Some(at), ..Default::default() }
}

/// The scene with render flags on some of its objects (object i of write_vox is node 2 + 2i).
fn flagged(bytes: &[u8], flags: &[(i32, u8)]) -> Vec<u8> {
    let mut file = vox::parse(bytes).unwrap();
    for &(object, f) in flags {
        for (bit, key) in FLAG_KEYS {
            if f & bit != 0 {
                file.nodes.get_mut(&(2 + 2 * object)).unwrap().attrs_mut().insert(key.into(), "1".into());
            }
        }
    }
    save(bytes, &file, &Changes { graph: true, ..Default::default() })
}

/// A picture as saved.
#[derive(Clone, PartialEq)]
struct Image {
    w: usize,
    channels: usize,
    /// 0-65535 for 16-bit pictures.
    px: Vec<u16>,
}

impl Image {
    fn read(png: &[u8]) -> Image {
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        let px = if info.bit_depth == png::BitDepth::Sixteen { buf.chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect() } else { buf.iter().map(|&b| b as u16).collect() };
        Image { w: info.width as usize, channels: info.color_type.samples(), px }
    }
    fn at(&self, x: usize, y: usize) -> &[u16] {
        &self.px[(y * self.w + x) * self.channels..][..self.channels]
    }
    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        [0, 1, 2].map(|k| self.at(x, y)[k] as u8)
    }
    fn all(&self) -> impl Iterator<Item = &[u16]> {
        self.px.chunks(self.channels)
    }
}

#[test]
fn off_by_default_and_saved_with_the_scene() {
    let none = snapshot(&[]);
    assert_eq!((matte(&none).alpha, matte(&none).shadow_catcher, passes(&none).len()), (false, false, 0));
    // The shadow catcher is the ground's, and needs somewhere to be transparent.
    let catcher = ("ground.shadowCatcher", json!(true));
    assert!(!matte(&snapshot(&[catcher.clone()])).shadow_catcher);
    let on = [catcher, ("out.alpha", json!(true)), ("out.passes", json!("object, depth,nope,depth"))];
    assert!(matte(&snapshot(&on)).shadow_catcher);
    assert!(!matte(&snapshot(&[&on[..], &[("ground.enabled", json!(false))]].concat())).shadow_catcher);
    assert_eq!(passes(&snapshot(&on)), ["depth", "object"]);

    let bytes = write_vox(&one("a", [1, 1, 1], &[[0, 0, 0, 1]]));
    let file = vox::parse(&bytes).unwrap();
    let with = |pairs: Pairs| {
        let mut s = Snapshot(settings_from_vox(&file));
        pairs.iter().for_each(|(k, v)| s.set(k, v.clone()));
        s
    };
    assert!(!settings_differ(&file, &with(&[("out.alpha", json!(false)), ("ground.shadowCatcher", json!(false)), ("out.passes", json!(""))])), "the defaults are not written");
    let mut f = file.clone();
    assert!(settings_to_vox(&mut f, &with(&on)));
    let back = vox::parse(&save(&bytes, &f, &Changes { render_objects: true, ..Default::default() })).unwrap();
    let again = Snapshot(settings_from_vox(&back));
    assert!(matte(&again).shadow_catcher && !settings_differ(&back, &again));
    assert_eq!(again.string("out.passes", ""), "depth,object");
    // Off again: nothing of the list is left.
    let mut off = Snapshot(again.0.clone());
    off.set("out.passes", json!(""));
    let mut f = back.clone();
    settings_to_vox(&mut f, &off);
    assert!(!f.render_object("_magic_mirror").unwrap().contains_key("_passes"));
}

/// The objects' render flags are part of the scene: kept through a save, taken from the groups
/// above, and in the grid only while there are any, voxel by voxel, moving with the object.
#[test]
fn flags_are_kept_with_the_scene() {
    let bytes = write_vox(&SceneSpec { objects: vec![block("a", [4; 3], 1, [2, 2, 2]), block("b", [4; 3], 2, [20, 2, 2]), block("over", [2; 3], 3, [1, 1, 1])], ..Default::default() });
    let plain = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    assert!(plain.grid.flags.is_none(), "no flags: no memory");
    let mut file = vox::parse(&flagged(&bytes, &[(0, NO_CAMERA), (1, NO_SHADOW | NO_CAMERA)])).unwrap();
    assert_eq!(place_models(&file, 0).iter().map(|p| p.flags).collect::<Vec<_>>(), [NO_CAMERA, NO_SHADOW | NO_CAMERA, 0]);
    assert!(placements(&file, 0).into_iter().map(|p| p.1).eq(place_models(&file, 0)));
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&2) else { panic!() };
    *frames = [0, 5].map(|f| TransformFrame { rotation: IDENTITY, translation: [2 + f, 2, 2], frame: Some(f), raw: Default::default() }).to_vec();
    let mut b = SceneBaker::new(file, 0).unwrap();
    let flag = |b: &SceneBaker, c: [usize; 3]| {
        let g = &b.grid;
        let slot = g.map[(c[0] >> 3) + g.bdims[0] * ((c[1] >> 3) + g.bdims[1] * (c[2] >> 3))] as usize;
        if slot == 0 {
            return 0;
        }
        let i = (slot - 1) * 512 + (c[0] & 7) + (c[1] & 7) * 8 + (c[2] & 7) * 64;
        (g.flags.as_ref().unwrap()[i / 16] >> (i % 16 * 2) & 3) as u8
    };
    assert_eq!(b.grid.flags.as_ref().unwrap().len(), b.grid.slots() * 32, "two bits a voxel");
    assert_eq!([flag(&b, [3, 3, 3]), flag(&b, [0, 0, 0]), flag(&b, [19, 1, 1]), flag(&b, [9, 1, 1])], [NO_CAMERA, 0, 3, 0], "the object on top has no flag");
    b.set_time(5);
    assert_eq!([flag(&b, [3, 3, 3]), flag(&b, [6, 3, 3]), flag(&b, [0, 0, 0])], [0, NO_CAMERA, 0]);
    // On the group: everything in it. (Its flags go when the last object's does.)
    for n in [2, 4] {
        b.file.nodes.get_mut(&n).unwrap().attrs_mut().retain(|k, _| k == "_name");
    }
    b.file.nodes.get_mut(&0).unwrap().attrs_mut().insert(FLAG_KEYS[1].1.into(), "1".into());
    assert!(!b.reposition().unwrap().is_empty());
    assert_eq!([flag(&b, [6, 3, 3]), flag(&b, [0, 0, 0])], [NO_SHADOW; 2]);
    b.file.nodes.get_mut(&0).unwrap().attrs_mut().clear();
    b.reposition().unwrap();
    assert!(b.grid.flags.is_none());
}

const SIZE: usize = 64;

/// Frame 0 through `Session`, as the command, the app's exports and the farm render it: the
/// picture and its passes, with their document.
struct Shot {
    image: Image,
    passes: std::collections::HashMap<&'static str, Image>,
    doc: Value,
}

fn render(gpu: &mut Option<Renderer>, vox_bytes: &[u8], samples: u32, pairs: &[Pairs]) -> Shot {
    let mut s = snapshot(&[("out.resolution", json!(format!("{SIZE}x{SIZE}"))), ("out.previewScale", json!(1))]);
    pairs.concat().iter().for_each(|(k, v)| s.set(k, v.clone()));
    let mut session = Session::new(gpu.take().unwrap(), vox_bytes, s, None, 0).unwrap();
    let png = session.render_frame(0, samples).unwrap();
    let passes: Vec<(&'static str, Vec<u8>)> = std::mem::take(&mut session.passes);
    if let Ok(dir) = std::env::var("OUTPUT_TEST_PNGS") {
        let n = std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "png")).count();
        let to = std::path::PathBuf::from(format!("{dir}/{n:03}.png"));
        std::fs::write(&to, &png).unwrap();
        magic_prism::passes::write_beside(&to, &passes).unwrap();
    }
    let doc = session.passes_doc().map_or(Value::Null, |d| serde_json::from_str(&d).unwrap());
    *gpu = Some(session.renderer);
    Shot { image: Image::read(&png), passes: passes.iter().map(|(n, p)| (*n, Image::read(p))).collect(), doc }
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

#[test]
fn the_output_options_render() {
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
    let gpu = &mut gpu;
    let alpha: Pairs = &[("out.alpha", json!(true))];
    let no_ground: Pairs = &[("ground.enabled", json!(false))];
    let catcher: Pairs = &[("out.alpha", json!(true)), ("ground.shadowCatcher", json!(true))];
    let raw: Pairs = &[("dn.enabled", json!(false))];
    let magenta: Pairs = &[("bg.mode", json!("color")), ("bg.color", json!([1, 0, 1]))];

    // The defaults, written out, are the picture without them.
    let off: Pairs = &[("out.alpha", json!(false)), ("ground.shadowCatcher", json!(true)), ("out.passes", json!(""))];
    for name in ["02-materials.vox", "04-glass.vox", "lamp-test.vox"] {
        let scene = std::fs::read(support::repo_root().join("test-scenes").join(name)).unwrap();
        let view: Pairs = &[("cam.distance", json!(90)), ("bloom.mix", json!(0.4))];
        let plain = render(gpu, &scene, 3, &[view]).image;
        assert!(plain == render(gpu, &scene, 3, &[view, off]).image, "{name}: off changes nothing");
        assert!(plain.all().all(|p| p[3] == 255));
        // Neither does taking passes, nor having rendered with everything on before.
        let all: Pairs = &[("out.passes", json!("depth,normal,albedo,material,object"))];
        assert!(plain == render(gpu, &scene, 3, &[view, all]).image);
        render(gpu, &scene, 2, &[view, all, catcher]);
        assert!(plain == render(gpu, &scene, 3, &[view, off]).image, "{name}: and nothing is left behind");
    }

    // A grey cube in front of magenta: solid inside, nothing outside, in between on the edges,
    // and none of the magenta in any of it, denoised or not, with bloom or without.
    let cube = write_vox(&SceneSpec { objects: vec![block("cube", [8; 3], 1, [0, 0, 0])], palette: vec![(1, [180, 180, 180, 255])], ..Default::default() });
    let near: Pairs = &[("cam.distance", json!(28))];
    let bloom: Pairs = &[("bloom.mix", json!(0.3))];
    for more in [raw, &[], bloom, &[("shape.mode", json!("sphere"))], &[("cam.aperture", json!(1)), ("cam.focus", json!(15))]] {
        let i = render(gpu, &cube, 32, &[no_ground, magenta, near, alpha, more]).image;
        assert_eq!(i.channels, 4);
        assert!(i.at(32, 32)[3] >= 254, "inside: {:?}", i.at(32, 32));
        if more != bloom {
            assert!([(0, 0), (63, 0), (0, 63), (63, 63)].iter().all(|&(x, y)| i.at(x, y) == [0; 4]), "outside");
        }
        let edges = i.all().filter(|p| p[3] > 0 && p[3] < 255).count();
        assert!(edges > 40, "{edges} pixels on the edge");
        let tinted = i.all().filter(|p| p[3] > 3 && p[0].min(p[2]) > p[1] + 24).count();
        assert_eq!(tinted, 0, "magenta in the picture, {more:?}");
        // The object is as bright at its edge as beside it, not mixed with black.
        assert!(i.all().filter(|p| p[3] > 100).all(|p| p[1] > 60));
    }
    // Over magenta it is the picture with that background, or nearly (gamma at the edges).
    let whole = render(gpu, &cube, 32, &[no_ground, magenta, near, raw]).image;
    let cut = render(gpu, &cube, 32, &[no_ground, magenta, near, raw, alpha]).image;
    let back = whole.at(0, 0).to_vec();
    for (a, b) in whole.all().zip(cut.all()) {
        for k in 0..3 {
            let over = (b[k] as f64 * b[3] as f64 + back[k] as f64 * (255 - b[3]) as f64) / 255.0;
            assert!((over - a[k] as f64).abs() < if b[3] == 255 { 2.0 } else { 60.0 }, "{a:?} from {b:?}");
        }
    }
    // Bloom goes on past the edge, and raises the alpha there.
    let lamp = write_vox(&SceneSpec { objects: vec![block("lamp", [8; 3], 1, [0, 0, 0])], palette: vec![(1, [255, 160, 60, 255])], materials: vec![(1, vec![("_type", "_emit"), ("_emit", "0.6"), ("_flux", "1")])], ..Default::default() });
    let dark: Pairs = &[("bg.mode", json!("color")), ("bg.color", json!([0, 0, 0]))];
    let glowing = render(gpu, &lamp, 8, &[no_ground, near, dark, alpha, bloom]).image;
    let opaque = render(gpu, &lamp, 8, &[no_ground, near, dark, bloom]).image;
    assert!((20..230).contains(&glowing.at(4, 32)[3]), "{:?}", glowing.at(4, 32));
    for x in [2, 5, 58] {
        let (g, o) = (glowing.at(x, 32), opaque.at(x, 32));
        assert!((0..3).all(|k| (g[k] as f64 * g[3] as f64 / 255.0 - o[k] as f64).abs() < 4.0), "over black it looks the same: {g:?} {o:?}");
    }

    // The shadow catcher: the ground itself is gone, its shadows are black.
    let tower = write_vox(&SceneSpec { objects: vec![block("tower", [6, 6, 12], 1, [0, 0, 6])], palette: vec![(1, [180, 180, 180, 255])], ..Default::default() });
    let above: Pairs = &[("cam.pitch", json!(60)), ("cam.yaw", json!(-90)), ("cam.distance", json!(70)), ("sun.yaw", json!(90)), ("sun.pitch", json!(40)), ("ground.color", json!([0, 0.8, 0]))];
    // (Seen from the front with the sun on the right: the shadow is to the left.)
    for more in [raw, &[], &[("sky.mode", json!("atmosphere"))], &[("fog.density", json!(0.2))], &[("ground.color", json!([0, 0, 0]))], &[("shape.mode", json!("clay"))]] {
        let i = render(gpu, &tower, 48, &[above, catcher, more]).image;
        // (In fog the sun casts no shadows: only the sky is kept off.)
        let fog = more.first().is_some_and(|m| m.0 == "fog.density");
        let (shadow, open) = (i.at(20, 34), i.at(60, 60));
        assert!(shadow[3] > if fog { 8 } else { 100 } && shadow[3] < 255, "in the shadow: {shadow:?} {more:?}");
        assert!(open[3] < 6, "far away: {open:?} {more:?}");
        assert!(shadow[..3].iter().all(|&v| v == 0), "black: {shadow:?}");
        assert!(i.at(32, 26)[3] == 255 && i.at(32, 26)[0] > 60, "the tower {:?}", i.at(32, 26));
        // (The ground still sends its green up onto the tower, but isn't there itself.)
        assert!((0..SIZE).all(|y| (0..20).chain(44..SIZE).all(|x| i.at(x, y)[..3] == [0; 3])), "only shadow beside the tower");
    }

    // A lamp on it: its own light is not a shadow, whatever the shape.
    let standing = write_vox(&SceneSpec { objects: vec![block("lamp", [5; 3], 1, [0, 0, 2])], palette: vec![(1, [255, 160, 60, 255])], materials: vec![(1, vec![("_type", "_emit"), ("_emit", "0.6"), ("_flux", "1")])], ..Default::default() });
    for more in [raw, &[], &[("shape.mode", json!("round"))]] {
        let i = render(gpu, &standing, 48, &[above, catcher, &[("sun.enabled", json!(false))], more]).image;
        let worst = (0..SIZE * SIZE).filter(|p| (p % SIZE).abs_diff(32) > 6 || (p / SIZE).abs_diff(32) > 8).map(|p| i.at(p % SIZE, p / SIZE)[3]).max().unwrap();
        assert!(worst < 45, "a dark ring around the lamp: {worst} {more:?}");
    }

    // The passes, on two blocks of different heights that overlap: `low` is red and lies under
    // `high`, which is blue and drawn over it where they share voxels.
    let two = write_vox(&SceneSpec {
        objects: vec![block("low", [16, 8, 4], 3, [0, 0, 2]), block("high", [8, 8, 12], 7, [4, 0, 6])],
        palette: vec![(3, [200, 40, 30, 255]), (7, [20, 60, 220, 255])],
        ..Default::default()
    });
    let top: Pairs = &[("cam.pitch", json!(90)), ("cam.yaw", json!(-90)), ("cam.distance", json!(60)), ("cam.projection", json!("orth")), ("cam.orthoSize", json!(32)), ("cam.target", json!([0, 0, 0])), ("out.passes", json!("depth,normal,albedo,material,object"))];
    // (Straight down: 2 pixels a voxel, +X to the right. low from x 16 to 48, high from 32 to 48.)
    let s = render(gpu, &two, 8, &[top, no_ground]);
    let (low, high, out) = ((22, 32), (40, 32), (5, 5));
    let p = |name: &str, at: (usize, usize)| s.passes[name].at(at.0, at.1).to_vec();
    assert_eq!(s.passes.len(), 5);
    let depth = &s.passes["depth"];
    assert_eq!((depth.channels, depth.w), (1, SIZE));
    assert!(p("depth", high)[0] > p("depth", low)[0] && p("depth", low)[0] > 0 && p("depth", out)[0] == 0, "nearer is whiter");
    let (near_z, far_z) = (s.doc["depth"]["near"].as_f64().unwrap(), s.doc["depth"]["far"].as_f64().unwrap());
    let z = |v: u16| near_z + (1.0 - v as f64 / 65535.0) * (far_z - near_z);
    assert!((z(p("depth", high)[0]) - 48.0).abs() < 0.01 && (z(p("depth", low)[0]) - 56.0).abs() < 0.01, "in voxels: {} {}", z(p("depth", high)[0]), z(p("depth", low)[0]));
    assert_eq!((p("normal", low), p("normal", out)), (vec![128, 128, 255], vec![0, 0, 0]));
    assert_eq!((p("albedo", low), p("albedo", high), p("albedo", out)), (vec![200, 40, 30], vec![20, 60, 220], vec![0; 3]));
    let of = |name: &str, at: (usize, usize)| hex(s.passes[name].rgb(at.0, at.1));
    assert_eq!((of("material", low), of("material", high)), (hex(material_colour(3)), hex(material_colour(7))));
    assert_eq!(s.doc["material"], json!({ "3": of("material", low), "7": of("material", high) }));
    assert_eq!(s.doc["object"], json!([{ "color": of("object", low), "name": "low", "node": 2 }, { "color": of("object", high), "name": "high", "node": 4 }]));
    // From the front the walls face it, and where the two overlap the picture and the object
    // pass agree: the later object's voxels.
    let front: Pairs = &[("cam.pitch", json!(0)), ("cam.target", json!([0, 0, 6]))];
    let s = render(gpu, &two, 8, &[top, front, no_ground]);
    assert_eq!(s.passes["normal"].rgb(22, 42), [128, 0, 128]);
    for y in [24, 42] {
        assert_eq!((s.passes["object"].rgb(40, y), s.passes["albedo"].rgb(40, y)), (object_colour(4), [20, 60, 220]));
    }
    assert_eq!(s.passes["object"].rgb(22, 42), object_colour(2));
    // The ground has a colour of its own, and none as the shadow catcher.
    let s = render(gpu, &two, 8, &[top, &[("ground.color", json!([1, 0, 0]))]]);
    assert_eq!((s.passes["object"].rgb(5, 5), s.passes["albedo"].rgb(5, 5), s.passes["normal"].rgb(5, 5)), ([255; 3], [255, 0, 0], [128, 128, 255]));
    assert_eq!(s.doc["material"]["ground"], "#ffffff");
    let s = render(gpu, &two, 8, &[top, catcher]);
    assert_eq!((s.passes["object"].rgb(5, 5), s.doc["material"].get("ground")), ([0; 3], None));
    // Every other shape: the same objects in the same places.
    for shape in ["round", "sphere", "cylinder", "lego", "marching", "clay"] {
        let s = render(gpu, &two, 8, &[top, no_ground, &[("shape.mode", json!(shape))]]);
        // (Rays pass between round voxels: the colour is as full as the pixel is.)
        let full = |p: &[u16], n: i32| {
            let c = object_colour(n).map(|v| v as f64);
            let share = p.iter().map(|&v| v as f64).sum::<f64>() / c.iter().sum::<f64>();
            if (0..3).all(|k| (p[k] as f64 - c[k] * share).abs() < 3.0) { share } else { -1.0 }
        };
        let o = &s.passes["object"];
        assert!(full(o.at(low.0, low.1), 2) > 0.4 && full(o.at(high.0, high.1), 4) > 0.4, "{shape}: {:?} {:?}", o.at(low.0, low.1), o.at(high.0, high.1));
        assert!(o.all().filter(|p| full(p, 2) >= 0.0 || full(p, 4) >= 0.0).count() > SIZE * SIZE * 95 / 100, "{shape}");
    }
    // Edges are covered by the share of the samples the picture has there.
    let tilt: Pairs = &[("cam.pitch", json!(30)), ("cam.yaw", json!(-120))];
    let s = render(gpu, &cube, 32, &[no_ground, near, tilt, alpha, &[("out.passes", json!("object"))]]);
    let c = object_colour(2);
    for (a, o) in s.image.all().zip(s.passes["object"].all()) {
        assert!((o[0] as f64 - c[0] as f64 * a[3] as f64 / 255.0).abs() < 2.0, "{a:?} {o:?}");
    }

    // An object the camera doesn't see: none of its pixels, but its shadow (and its place in a
    // mirror). One without a shadow: the other way round.
    let show: Pairs = &[("cam.pitch", json!(60)), ("cam.yaw", json!(-90)), ("cam.distance", json!(70)), ("sun.yaw", json!(90)), ("sun.pitch", json!(40)), ("ground.color", json!([0.3, 0.3, 0.3]))];
    let passes: Pairs = &[("out.passes", json!("object"))];
    let shadow_at = |i: &Image| i.at(20, 34)[0];
    let is_tower = |s: &Shot| s.passes["object"].rgb(32, 26) == object_colour(2);
    for shape in ["cube", "round", "marching"] {
        let by: Pairs = &[("shape.mode", json!(shape))];
        let mut shot = |f: u8| render(gpu, &flagged(&tower, &[(0, f)]), 32, &[show, passes, by]);
        let (plain, no_camera, no_shadow, neither) = (shot(0), shot(NO_CAMERA), shot(NO_SHADOW), shot(NO_CAMERA | NO_SHADOW));
        let open = plain.image.at(60, 60)[0];
        assert!(is_tower(&plain) && shadow_at(&plain.image) + 30 < open, "{shape}: {:?} {open}", shadow_at(&plain.image));
        assert!(!is_tower(&no_camera) && shadow_at(&no_camera.image).abs_diff(shadow_at(&plain.image)) < 8, "{shape}: the shadow stays");
        assert!(no_camera.passes["object"].all().all(|p| p == [255; 3]), "{shape}: only the ground is left");
        assert!(is_tower(&no_shadow) && shadow_at(&no_shadow.image).abs_diff(open) < 6, "{shape}: no shadow: {} {open}", shadow_at(&no_shadow.image));
        assert!(neither.image.all().all(|p| p[0].abs_diff(open) < 10), "{shape}: nothing at all");
    }
    // On the shadow catcher too, and only for the object it is set on.
    let pair = write_vox(&SceneSpec { objects: vec![block("tower", [6, 6, 12], 1, [0, 0, 6]), block("wall", [2, 6, 12], 1, [18, 0, 6])], ..Default::default() });
    let i = render(gpu, &flagged(&pair, &[(0, NO_CAMERA)]), 32, &[show, catcher]).image;
    assert!(i.at(20, 34)[3] > 100 && i.at(32, 30)[..3] == [0; 3], "{:?} {:?}", i.at(20, 34), i.at(32, 30));
    let i = render(gpu, &flagged(&pair, &[(0, NO_SHADOW)]), 32, &[show, catcher]).image;
    assert!(i.at(20, 34)[3] < 60 && i.at(32, 26)[3] == 255 && i.at(45, 34)[3] > 100, "{:?} {:?} {:?}", i.at(20, 34), i.at(32, 26), i.at(45, 34));
    // A lamp the camera doesn't see still lights the ground.
    let night: Pairs = &[("sun.enabled", json!(false)), ("sky.intensity", json!(0))];
    let lit = render(gpu, &flagged(&lamp, &[(0, NO_CAMERA)]), 16, &[show, night]).image;
    let shown = render(gpu, &lamp, 16, &[show, night]).image;
    assert!(lit.at(32, 44)[0] > 40 && lit.at(32, 44)[0].abs_diff(shown.at(32, 44)[0]) < 25, "{:?} {:?}", lit.at(32, 44), shown.at(32, 44));

    // In a mirror it is there as ever.
    let mirror = write_vox(&SceneSpec {
        objects: vec![block("mirror", [30, 2, 30], 2, [0, 10, 0]), block("red", [4; 3], 1, [0, -6, 0])],
        palette: vec![(1, [255, 0, 0, 255]), (2, [255, 255, 255, 255])],
        materials: vec![(1, vec![("_type", "_emit"), ("_emit", "0.5"), ("_flux", "0")]), (2, vec![("_type", "_metal"), ("_metal", "1"), ("_rough", "0")])],
        ..Default::default()
    });
    let facing: Pairs = &[("cam.pitch", json!(0)), ("cam.yaw", json!(-90)), ("cam.distance", json!(50))];
    let red = |i: &Image| i.all().filter(|p| p[0] > 150 && p[1] < 60).count();
    let (seen, hidden) = (render(gpu, &mirror, 8, &[no_ground, facing, raw]).image, render(gpu, &flagged(&mirror, &[(1, NO_CAMERA)]), 8, &[no_ground, facing, raw]).image);
    assert!(red(&hidden) > 8 && red(&hidden) * 2 < red(&seen), "only its reflection: {} of {}, {:?}", red(&hidden), red(&seen), hidden.at(32, 32));

    // The farm: what comes back is what this PC renders on its own, picture, passes and document.
    let mut settings = snapshot(&[("out.resolution", json!("40x32")), ("cam.keys", json!("[]")), ("cam.pitch", json!(50)), ("cam.distance", json!(70)), ("out.passes", json!("depth,object"))]);
    catcher.iter().for_each(|(k, v)| settings.set(k, v.clone()));
    let scene = flagged(&pair, &[(1, NO_CAMERA)]);
    let out = std::env::temp_dir().join(format!("prism-output-farm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c = magic_prism::coordinator::Coordinator::start(port, out.clone(), 600, std::sync::Arc::new(|_| {})).unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let made: Value = ureq::post(&format!("{base}/api/jobs")).send_json(json!({ "name": "two towers.vox", "firstFrame": 3, "lastFrame": 4, "samples": 5, "settings": settings.0 })).unwrap().into_json().unwrap();
    let id = made["id"].as_str().unwrap();
    ureq::put(&format!("{base}/api/jobs/{id}/scene")).send_bytes(&scene).unwrap();
    ureq::post(&format!("{base}/api/jobs/{id}/start")).call().unwrap();
    magic_prism::farm::work(&base, "here", true, &std::sync::atomic::AtomicBool::new(false), &|l| println!("{l}")).unwrap();
    let dir = c.queue.lock().unwrap().jobs[0].dir.clone();
    settings.set("out.previewScale", json!(1));
    let mut local = Session::new(gpu.take().unwrap(), &scene, settings, None, 3).unwrap();
    local.set_job(3, 4);
    for f in [3, 4] {
        let png = local.render_frame(f, 5).unwrap();
        assert_eq!(Image::read(&png).channels, 4);
        assert!(std::fs::read(dir.join(format!("two_towers_{f:04}.png"))).unwrap() == png, "frame {f}");
        assert_eq!(local.passes.len(), 2);
        for (pass, png) in &local.passes {
            assert!(std::fs::read(dir.join(format!("two_towers_{f:04}.{pass}.png"))).unwrap() == *png, "frame {f} {pass}");
        }
    }
    assert_eq!(std::fs::read_to_string(dir.join("two_towers.passes.json")).unwrap(), local.passes_doc().unwrap());
    // (The video, if ffmpeg is here, is still being made.)
    std::thread::sleep(std::time::Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&out);
}
