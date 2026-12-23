//! The stylised looks and finishing touches: grid lines, outlines, toon shading, pixel art, white
//! balance, lens distortion, colour fringes, film grain and the colour grade. All off by default,
//! and off they change nothing.

mod support;

use magic_prism::lut::Lut;
use magic_prism::palettes;
use magic_prism::renderer::Renderer;
use magic_prism::settings::{frame, post, Look, Snapshot};
use magic_prism::vox;
use magic_prism::vox_settings::{settings_differ, settings_fingerprint, settings_from_vox, settings_to_vox};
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

fn scene(objects: Vec<Obj>) -> Vec<u8> {
    write_vox(&SceneSpec { objects, palette: vec![(1, [200, 200, 200, 255]), (2, [210, 60, 40, 255]), (3, [60, 160, 70, 255])], ..Default::default() })
}

/// A table that does `f`.
fn table(size: usize, f: impl Fn(f64) -> f64) -> Lut {
    let v = |i: usize| (f(i as f64 / (size - 1) as f64) * 4095.0).round() as u16;
    let data = (0..size.pow(3)).map(|i| [v(i % size), v(i / size % size), v(i / size / size)]).collect();
    Lut { name: "test".into(), size, min: [0.0; 3], max: [1.0; 3], data }
}

/// Every new setting at a value of its own.
fn everything() -> Vec<(&'static str, Value)> {
    vec![
        ("grid.enabled", json!(true)),
        ("grid.spacing", json!(4)),
        ("grid.width", json!(0.12)),
        ("grid.color", json!([0.2, 0.05, 0.4])),
        ("outline.enabled", json!(true)),
        ("outline.width", json!(2.5)),
        ("outline.color", json!([0.1, 0.0, 0.2])),
        ("outline.objects", json!(false)),
        ("outline.depth", json!(false)),
        ("outline.creases", json!(true)),
        ("toon.enabled", json!(true)),
        ("toon.bands", json!(5)),
        ("toon.softness", json!(0.4)),
        ("post.temperature", json!(0.3)),
        ("post.tint", json!(-0.2)),
        ("post.distortion", json!(-0.1)),
        ("post.chromatic", json!(1.5)),
        ("post.lut", json!(table(33, |v| v * v).to_setting())),
        ("post.lutStrength", json!(0.7)),
        ("pixel.enabled", json!(true)),
        ("pixel.size", json!(3)),
        ("pixel.palette", json!("My | own")),
        ("pixel.colors", json!("102030 ffeedd 00ff00")),
        ("pixel.dither", json!(0.8)),
        ("post.grain", json!(0.4)),
        ("post.grainSize", json!(2)),
    ]
}

#[test]
fn off_by_default_and_saved_with_the_scene() {
    let none = snapshot(&[]);
    assert!(frame(&none, 0.0).grid.is_none());
    assert_eq!(post(&none).look, Look { scale: 0.5, ..Default::default() });
    // A shape other than cubes has no grid lines.
    assert!(frame(&snapshot(&[("grid.enabled", json!(true)), ("shape.mode", json!("lego"))]), 0.0).grid.is_none());

    let bytes = write_vox(&one("a", [1, 1, 1], &[[0, 0, 0, 1]]));
    let file = vox::parse(&bytes).unwrap();
    let defaults = everything().iter().fold(Snapshot(settings_from_vox(&file)), |mut s, (k, _)| {
        s.set(k, magic_prism::setting_defs::def(k).unwrap().default_value());
        s
    });
    assert!(!settings_differ(&file, &defaults), "the defaults are not written");
    let mut s = Snapshot(settings_from_vox(&file));
    everything().into_iter().for_each(|(k, v)| s.set(k, v));
    let mut f = file.clone();
    assert!(settings_to_vox(&mut f, &s));
    let saved = save(&bytes, &f, &Changes { render_objects: true, ..Default::default() });
    // The table is 33^3 x 3 numbers of two characters: about 210 KB.
    assert!((215_000..220_000).contains(&(saved.len() - bytes.len())), "{}", saved.len() - bytes.len());
    let back = vox::parse(&saved).unwrap();
    let again = Snapshot(settings_from_vox(&back));
    assert!(!settings_differ(&back, &again));
    assert_eq!(settings_fingerprint(&again), settings_fingerprint(&s));
    for (k, v) in everything() {
        match k {
            "pixel.palette" => assert_eq!(again.string(k, ""), "My / own"),
            "grid.color" | "outline.color" => (0..3).for_each(|i| assert!((again.vec(k, [9.0; 3])[i] - v[i].as_f64().unwrap()).abs() < 4e-3, "{k}")),
            _ if v.is_number() => assert_eq!(again.num(k, 9.0), v.as_f64().unwrap(), "{k}"),
            _ => assert_eq!(again.0[k], v, "{k}"),
        }
    }
    assert_eq!(post(&again).look.lut, post(&s).look.lut);
    assert_eq!(post(&again).look.pixel.unwrap().colours, [[0x10, 0x20, 0x30], [0xff, 0xee, 0xdd], [0, 255, 0]]);
    // The scene's own colours are not saved: they are the scene's.
    s.set("pixel.palette", json!("scene"));
    let mut f = file.clone();
    settings_to_vox(&mut f, &s);
    assert!(!f.render_object("_magic_mirror").unwrap().contains_key("_pixel_colors"));
}

#[test]
fn the_command_finds_palettes_by_name() {
    let file = vox::parse(&scene(vec![block("a", [2; 3], 1, [0; 3]), block("b", [2; 3], 2, [9, 0, 0])])).unwrap();
    let set = |v: &str| magic_prism::setting_defs::resolve(&file, None, &["pixel.enabled=1".into(), format!("pixel.palette={v}")], false);
    let s = set("pico-8").unwrap();
    assert_eq!((s.string("pixel.palette", ""), palettes::chosen(&s).len()), ("PICO-8".into(), 16));
    let mut s = set("scene").unwrap();
    assert!(palettes::resolve_scene(&mut s, &file));
    assert_eq!(palettes::chosen(&s), [[200, 200, 200], [210, 60, 40]]);
    assert!(set("nope").err().unwrap().contains("Sweetie 16"));
}

const SIZE: usize = 64;

#[derive(Clone, PartialEq)]
struct Image {
    w: usize,
    channels: usize,
    px: Vec<u8>,
}

impl Image {
    fn read(png: &[u8]) -> Image {
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut px = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut px).unwrap();
        Image { w: info.width as usize, channels: info.color_type.samples(), px }
    }
    fn at(&self, x: usize, y: usize) -> [i32; 3] {
        [0, 1, 2].map(|k| self.px[(y * self.w + x) * self.channels + k] as i32)
    }
    fn alpha(&self, x: usize, y: usize) -> u8 {
        if self.channels == 4 { self.px[(y * self.w + x) * 4 + 3] } else { 255 }
    }
    fn mean(&self) -> [f64; 3] {
        let mut m = [0.0; 3];
        self.px.chunks(self.channels).for_each(|p| (0..3).for_each(|k| m[k] += p[k] as f64));
        m.map(|v| v / (self.px.len() / self.channels) as f64)
    }
    /// The biggest difference in any channel.
    fn off(&self, o: &Image) -> u8 {
        self.px.iter().zip(&o.px).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    }
}

fn lum(c: [i32; 3]) -> i32 {
    (c[0] * 2 + c[1] * 7 + c[2]) / 10
}

type Passes = Vec<(&'static str, Vec<u8>)>;

/// A frame through `Session`, as the command, the app's exports and the farm render it.
fn render_frame(gpu: &mut Option<Renderer>, vox_bytes: &[u8], at: i32, samples: u32, pairs: &[Pairs]) -> (Image, Passes) {
    let mut s = snapshot(&[("out.resolution", json!(format!("{SIZE}x{SIZE}"))), ("out.previewScale", json!(1))]);
    pairs.concat().iter().for_each(|(k, v)| s.set(k, v.clone()));
    let mut session = Session::new(gpu.take().unwrap(), vox_bytes, s, None, at).unwrap();
    let png = session.render_frame(at, samples).unwrap();
    if let Ok(dir) = std::env::var("LOOK_TEST_PNGS") {
        let n = std::fs::read_dir(&dir).unwrap().count();
        std::fs::write(format!("{dir}/{n:03}.png"), &png).unwrap();
    }
    let passes = std::mem::take(&mut session.passes);
    *gpu = Some(session.renderer);
    (Image::read(&png), passes)
}

#[test]
fn the_looks_render() {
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
    let mut render = |vox: &[u8], samples: u32, pairs: &[Pairs]| render_frame(gpu, vox, 0, samples, pairs).0;
    let on = |k: &'static str| (k, json!(true));
    // Straight down on a scene, 8 pixels to a voxel, no ground, on black.
    let down: Pairs = &[("cam.projection", json!("orth")), ("cam.pitch", json!(90)), ("cam.yaw", json!(-90)), ("cam.orthoSize", json!(8)), ("ground.enabled", json!(false)), ("bg.mode", json!("color")), ("bg.color", json!([0, 0, 0]))];
    let slab = scene(vec![block("a", [6, 6, 2], 1, [4, 4, 1])]); // x and y 1 to 7
    let look_at: Pairs = &[("cam.target", json!([4, 4, 2]))];
    let mixed = scene(vec![block("floor", [20, 20, 1], 3, [0, 0, 0]), block("a", [5, 5, 8], 2, [-3, 0, 5]), block("b", [4, 4, 4], 1, [5, 2, 3])]);
    let near: Pairs = &[("cam.target", json!([0, 0, 3])), ("cam.distance", json!(34)), ("cam.pitch", json!(28))];

    // Off, with every other setting of theirs changed: byte for byte the picture without them.
    let off: Vec<(&str, Value)> = everything().into_iter().filter(|(k, _)| !k.ends_with(".enabled") && !["post.temperature", "post.tint", "post.distortion", "post.chromatic", "post.lut", "post.grain"].contains(k)).collect();
    let mixes: [Pairs; 5] = [
        &[],
        &[("out.alpha", json!(true)), ("ground.shadowCatcher", json!(true)), ("bloom.mix", json!(0.5))],
        &[("shape.mode", json!("lego")), ("post.tonemap", json!("none"))],
        &[on("mb.enabled"), ("cam.keys", json!("[{\"frame\":0,\"yaw\":-135,\"pitch\":30,\"distance\":40,\"target\":[0,0,3],\"fov\":45,\"orthoSize\":40},{\"frame\":2,\"yaw\":-90,\"pitch\":30,\"distance\":40,\"target\":[0,0,3],\"fov\":45,\"orthoSize\":40}]"))],
        &[("dn.enabled", json!(false)), ("cam.aperture", json!(1)), ("post.vignette", json!(0.4))],
    ];
    for (i, mix) in mixes.iter().enumerate() {
        assert!(render(&mixed, 4, &[near, mix]) == render(&mixed, 4, &[near, mix, &off]), "mix {i}");
    }
    let plain = render(&slab, 32, &[down, look_at]);

    // Grid lines: dark where the world's voxel boundaries cross the face, and nowhere else.
    let grid: Pairs = &[on("grid.enabled"), ("grid.width", json!(0.25))];
    let lined = render(&slab, 32, &[down, look_at, grid]);
    for v in 2..=5 {
        let (line, between) = (lum(lined.at(v * 8, 28)), lum(lined.at(v * 8 + 4, 28)));
        assert!(line * 2 < between && (between - lum(plain.at(v * 8 + 4, 28))).abs() < 12, "voxel {v}: {line} {between}");
    }
    let apart = render(&slab, 32, &[down, look_at, grid, &[("grid.spacing", json!(4))]]);
    assert!(lum(apart.at(32, 28)) * 2 < lum(apart.at(28, 28)) && lum(apart.at(24, 28)) > lum(plain.at(24, 28)) - 12, "every fourth voxel's");
    assert!(render(&slab, 32, &[down, look_at, grid, &[("grid.spacing", json!(64))]]) == plain, "none cross it");
    assert!(render(&mixed, 4, &[near, grid, &[("shape.mode", json!("round"))]]) == render(&mixed, 4, &[near, &[("shape.mode", json!("round"))]]), "cubes only");

    // Outlines: a line between two touching objects of one colour, not inside either.
    let pair = scene(vec![block("a", [4, 8, 2], 1, [2, 4, 1]), block("b", [4, 8, 2], 1, [6, 4, 1])]); // x 0-4 and 4-8
    let ink: Pairs = &[on("outline.enabled"), ("outline.width", json!(2))];
    let (bare, drawn) = (render(&pair, 16, &[down, look_at]), render(&pair, 16, &[down, look_at, ink]));
    let row = |i: &Image| (4..60).map(|x| lum(i.at(x, 30))).collect::<Vec<_>>();
    let (b, d) = (row(&bare), row(&drawn));
    assert!(b[28] > 100 && d[27] < 40 && d[28] < 40, "{d:?}");
    assert!((0..56).filter(|x| !(24..32).contains(x)).all(|x| (b[x] - d[x]).abs() <= 1), "{b:?} {d:?}");
    let not_objects = render(&pair, 16, &[down, look_at, ink, &[("outline.objects", json!(false))]]);
    assert!(row(&not_objects).iter().zip(&b).all(|(a, b)| (a - b).abs() <= 1), "they are level: no depth jump");
    // A flat floor almost edge on has none, near or far.
    let floor = scene(vec![block("f", [200, 200, 1], 1, [0, 0, 0])]);
    let low: Pairs = &[("cam.target", json!([0, 0, 1])), ("cam.pitch", json!(3)), ("cam.distance", json!(60)), ("out.alpha", json!(true)), ("ground.enabled", json!(false)), on("outline.creases")];
    let (bare, drawn) = (render(&floor, 8, &[low]), render(&floor, 8, &[low, ink]));
    let mut inside = 0;
    for y in 4..SIZE - 4 {
        for x in 4..SIZE - 4 {
            if (y - 4..=y + 4).all(|v| (x - 4..=x + 4).all(|u| bare.alpha(u, v) == 255)) {
                inside += 1;
                assert!((lum(bare.at(x, y)) - lum(drawn.at(x, y))).abs() <= 2, "{x},{y}");
            }
        }
    }
    assert!(inside > 500, "{inside}");
    // Round a transparent picture the line is opaque, and black.
    let cut = render(&mixed, 8, &[near, ink, &[("out.alpha", json!(true)), ("ground.enabled", json!(false))]]);
    let rim: Vec<i32> = (0..SIZE).filter_map(|y| (0..SIZE).find(|&x| cut.alpha(x, y) == 255).map(|x| lum(cut.at(x, y)))).collect();
    assert!(rim.len() > 20 && rim.iter().filter(|&&l| l < 30).count() * 10 > rim.len() * 9, "{rim:?}");

    // Toon shading: light falling off over a floor comes in as many steps as asked for.
    let lamp = json!(serde_json::to_string(&json!([{ "kind": "point", "position": [0, 0, 24], "intensity": 3.7 }])).unwrap());
    let dim: Pairs = &[("lights", lamp), ("sun.enabled", json!(false)), ("sky.intensity", json!(0)), ("ground.enabled", json!(false)), ("cam.projection", json!("orth")), ("cam.pitch", json!(90)), ("cam.yaw", json!(-90)), ("cam.orthoSize", json!(110)), ("post.tonemap", json!("none"))];
    let levels = |i: &Image| {
        let mut n = [0; 256];
        (4..60).for_each(|y| (4..60).for_each(|x| n[i.at(x, y)[1] as usize] += 1));
        // Values near each other are one level.
        let (mut out, mut last) = (0, -9);
        for v in 0..256 {
            if (v as i32 - 2..=v as i32 + 2).map(|k| n.get(k.max(0) as usize).copied().unwrap_or(0)).sum::<i32>() > 90 {
                out += (v as i32 - last > 3) as i32;
                last = v as i32;
            }
        }
        (out, n.iter().filter(|&&c| c > 0).count())
    };
    let smooth = levels(&render(&floor, 32, &[dim]));
    assert!(smooth.1 > 60, "a smooth ramp to begin with: {smooth:?}");
    for bands in [2, 3, 4] {
        let l = levels(&render(&floor, 32, &[dim, &[on("toon.enabled"), ("toon.bands", json!(bands)), ("toon.softness", json!(0))]]));
        assert_eq!(l.0, bands, "{bands} bands: {l:?}");
    }

    // Pixel art: every block one colour of the palette; alpha all or nothing.
    let pixel: Pairs = &[on("pixel.enabled"), ("pixel.size", json!(5))];
    let colours = palettes::built_in("sweetie16").unwrap().colours.clone();
    let of = [("pixel.palette", json!("Sweetie 16")), ("pixel.colors", json!(palettes::to_text(&colours)))];
    let scenes_own = [[200, 200, 200], [210, 60, 40], [60, 160, 70]];
    for (more, colours) in [(&of[..], &colours[..]), (&[("out.alpha", json!(true)), ("ground.enabled", json!(false))], &scenes_own[..]), (&[("pixel.dither", json!(1)), ink[0].clone()], &scenes_own[..])] {
        let i = render(&mixed, 8, &[near, pixel, more]);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (bx, by) = (x / 5 * 5, y / 5 * 5);
                assert!(i.at(x, y) == i.at(bx, by) && i.alpha(x, y) == i.alpha(bx, by), "{x},{y}");
                assert!(i.alpha(x, y) == 255 || i.alpha(x, y) == 0);
                assert!(i.alpha(x, y) == 0 || colours.iter().any(|c| c.map(|v| v as i32) == i.at(x, y)), "{x},{y}: {:?}", i.at(x, y));
            }
        }
    }

    // White balance: warmer, cooler, greener, more magenta, and grey as bright as it was.
    let grey: Pairs = &[down[0].clone(), down[1].clone(), ("cam.orthoSize", json!(4)), ("cam.target", json!([4, 4, 2])), ("ground.enabled", json!(false)), ("post.tonemap", json!("none")), ("post.exposure", json!(-1))];
    let middle = |i: &Image| i.at(32, 32);
    let was = middle(&render(&slab, 8, &[grey]));
    let mut balanced = |k: &'static str, v: f64| middle(&render(&slab, 8, &[grey, &[(k, json!(v))]]));
    let linear = |c: [i32; 3]| { let l = c.map(|v| (v as f64 / 255.0).powf(2.2)); 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2] };
    let (warm, cool) = (balanced("post.temperature", 0.5), balanced("post.temperature", -0.5));
    let (green, magenta) = (balanced("post.tint", -0.5), balanced("post.tint", 0.5));
    assert!(warm[0] > was[0] && warm[2] < was[2] - 10 && cool[0] < was[0] - 5 && cool[2] > was[2] + 10, "{was:?} {warm:?} {cool:?}");
    assert!(green[1] > was[1] && green[0] < was[0] && magenta[1] < was[1] && magenta[0] > was[0] && magenta[2] > was[2]);
    for c in [warm, cool, green, magenta] {
        assert!((linear(c) / linear(was) - 1.0).abs() < 0.03, "{was:?} {c:?}");
    }

    // Distortion: a straight bar near the top bows out (barrel) or in (pincushion), and there is
    // picture everywhere, to the corners.
    let bar = scene(vec![block("bar", [60, 2, 1], 1, [0, 24, 0])]);
    let sheet: Pairs = &[down[0].clone(), down[1].clone(), down[2].clone(), down[4].clone(), down[5].clone(), ("bg.color", json!([0.1, 0.2, 0.9])), ("cam.orthoSize", json!(64)), ("cam.target", json!([0, 0, 0]))];
    let height = |i: &Image, x: usize| {
        let (mut sum, mut n) = (0.0, 0.0);
        for y in 0..32 {
            let w = (i.at(x, y)[0] - 90).max(0) as f64;
            sum += y as f64 * w;
            n += w;
        }
        sum / n
    };
    let straight = render(&bar, 16, &[sheet]);
    assert!((height(&straight, 32) - height(&straight, 8)).abs() < 0.1);
    for (v, way) in [(-0.4, 1.0), (0.4, -1.0)] {
        let i = render(&bar, 16, &[sheet, &[("post.distortion", json!(v))]]);
        assert!((height(&i, 8) - height(&i, 32)) * way > 1.0, "{v}: {} {}", height(&i, 8), height(&i, 32));
        // (Pinched, the bar itself is in the top corners.)
        for (x, y) in [(0, 63), (63, 63), (0, 32), (32, 63), (0, if v < 0.0 { 0 } else { 40 }), (63, if v < 0.0 { 0 } else { 40 })] {
            assert_eq!(i.at(x, y), straight.at(0, 63), "{v}: {x},{y}");
        }
    }

    // Colour fringes: red and blue come apart at an edge near a corner, not in the middle.
    let (corner, centre) = (scene(vec![block("c", [40, 40, 1], 1, [-46, 46, 0])]), scene(vec![block("c", [40, 40, 1], 1, [20, 20, 0])]));
    let fringe: Pairs = &[("bg.color", json!([0, 0, 0])), ("post.chromatic", json!(4)), ("cam.orthoSize", json!(64)), ("cam.target", json!([0, 0, 0]))];
    let apart = |i: &Image, near: std::ops::Range<usize>| near.clone().flat_map(|y| near.clone().map(move |x| (x, y))).map(|(x, y)| i.at(x, y)).map(|c| (c[0] - c[2]).abs()).max().unwrap();
    let grey_edges: Pairs = &[("sky.color", json!([1, 1, 1]))];
    let c = render(&corner, 16, &[sheet, fringe, grey_edges]);
    assert!(apart(&c, 0..12) > 60, "{}", apart(&c, 0..12));
    let c = render(&centre, 16, &[sheet, fringe, grey_edges]);
    assert!(apart(&c, 30..35) < 40, "{}", apart(&c, 30..35));

    // The colour grade: a table that changes nothing, and one that turns colours round.
    let graded = |f: fn(f64) -> f64, k: f64| [("post.lut", json!(table(17, f).to_setting())), ("post.lutStrength", json!(k))];
    let was = render(&mixed, 8, &[near]);
    assert!(was.off(&render(&mixed, 8, &[near, &graded(|v| v, 1.0)])) <= 1);
    let turned = render(&mixed, 8, &[near, &graded(|v| 1.0 - v, 1.0)]);
    assert!(was.px.chunks(4).zip(turned.px.chunks(4)).all(|(a, b)| (0..3).all(|k| (a[k] as i32 + b[k] as i32 - 255).abs() <= 2)));
    let half = render(&mixed, 8, &[near, &graded(|v| 1.0 - v, 0.5)]);
    assert!(half.px.chunks(4).all(|p| (0..3).all(|k| (p[k] as i32 - 127).abs() <= 2)));

    // Film grain: the same frame the same, another frame different, as bright on average.
    let grain: Pairs = &[("post.grain", json!(0.6))];
    let one = render_frame(gpu, &mixed, 3, 8, &[near, grain]).0;
    assert!(one == render_frame(gpu, &mixed, 3, 8, &[near, grain]).0);
    let other = render_frame(gpu, &mixed, 4, 8, &[near, grain]).0;
    assert!(one.off(&other) > 8);
    let clean = render_frame(gpu, &mixed, 3, 8, &[near]).0;
    assert!(one.off(&clean) > 8);
    for k in 0..3 {
        assert!((one.mean()[k] / clean.mean()[k] - 1.0).abs() < 0.01, "{:?} {:?}", one.mean(), clean.mean());
    }

    // The render passes are of the scene, not of the picture: nothing here changes them.
    let all: Vec<(&str, Value)> = everything().into_iter().chain([on("outline.objects"), on("outline.depth")]).collect();
    let asked: Pairs = &[("out.passes", json!("depth,normal,albedo,material,object"))];
    let (_, before) = render_frame(gpu, &mixed, 0, 4, &[near, asked]);
    let (_, after) = render_frame(gpu, &mixed, 0, 4, &[near, asked, &all]);
    assert_eq!(before.len(), 5);
    assert!(before == after);

    // All of them with everything else there is.
    for (i, mix) in mixes.iter().enumerate() {
        let not_pixels: Pairs = &[("pixel.enabled", json!(false))];
        let a = render_frame(gpu, &mixed, 0, 4, &[near, mix, &all, not_pixels]).0;
        assert!(a.off(&render_frame(gpu, &mixed, 0, 4, &[near, mix]).0) > 60 && a.mean().iter().all(|v| (5.0..250.0).contains(v)), "mix {i}: {:?}", a.mean());
    }

    // The farm: what comes back is what this PC renders on its own.
    let mut settings = snapshot(&[("out.resolution", json!("40x32")), ("cam.keys", json!("[]"))]);
    near.iter().chain(&all).for_each(|(k, v)| settings.set(k, v.clone()));
    settings.set("pixel.palette", json!("scene"));
    settings.set("pixel.colors", json!(""));
    let out = std::env::temp_dir().join(format!("prism-look-farm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c = magic_prism::coordinator::Coordinator::start(port, out.clone(), 600, std::sync::Arc::new(|_| {})).unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let made: Value = ureq::post(&format!("{base}/api/jobs")).send_json(json!({ "name": "looks.vox", "firstFrame": 3, "lastFrame": 4, "samples": 5, "settings": settings.0 })).unwrap().into_json().unwrap();
    let id = made["id"].as_str().unwrap();
    ureq::put(&format!("{base}/api/jobs/{id}/scene")).send_bytes(&mixed).unwrap();
    ureq::post(&format!("{base}/api/jobs/{id}/start")).call().unwrap();
    magic_prism::farm::work(&base, "here", true, &std::sync::atomic::AtomicBool::new(false), &|l| println!("{l}")).unwrap();
    let dir = c.queue.lock().unwrap().jobs[0].dir.clone();
    settings.set("out.previewScale", json!(1));
    let mut local = Session::new(gpu.take().unwrap(), &mixed, settings, None, 3).unwrap();
    local.set_job(3, 4);
    let mut frames = vec![];
    // (The other way round: a frame doesn't depend on the ones before it.)
    for f in [4, 3] {
        let png = local.render_frame(f, 5).unwrap();
        assert!(std::fs::read(dir.join(format!("looks_{f:04}.png"))).unwrap() == png, "frame {f}");
        frames.push(png);
    }
    assert!(frames[0] != frames[1], "the grain moves");
    // (The video, if ffmpeg is here, is still being made.)
    std::thread::sleep(std::time::Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&out);
}
