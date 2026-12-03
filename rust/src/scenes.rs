//! `prism scenes <dir>`: the generated test scenes. Each isolates one part of the look so it
//! can be compared against a MagicaVoxel render of the same file.
//!
//! `<dir>/01-diffuse.vox` … `05-fog-media.vox` and `test-sky.hdr` are the feature scenes
//! (tools/make-test-scenes.ts); `<dir>/match/*.vox` are the calibration scenes
//! (tools/make-match-scenes.ts), which carry their own camera in slot 0 so MagicaVoxel and Magic
//! Prism render the same view: open one in MagicaVoxel, load camera slot 0, render, save the
//! image, then save the file (so it holds MagicaVoxel's full settings) and put both in
//! test-scenes/reference/match/. The files are byte for byte what the TypeScript tools write.

use crate::vox_write::{write_new, NewObject, NewScene, Pairs};
use std::path::Path;

type V = [u8; 4];
type Rgb = [u8; 3];

fn kv(d: &[(&str, &str)]) -> Pairs {
    d.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn cuboid(sx: u8, sy: u8, sz: u8, c: u8) -> Vec<V> {
    let mut v = vec![];
    for z in 0..sz {
        for y in 0..sy {
            for x in 0..sx {
                v.push([x, y, z, c]);
            }
        }
    }
    v
}

fn obj(name: &str, size: [i32; 3], voxels: Vec<V>, translation: [i32; 3]) -> NewObject {
    NewObject { name: name.into(), size, voxels, translation: Some(translation), rotation: None }
}

/// A solid box of one colour.
fn block(name: &str, size: [u8; 3], c: u8, translation: [i32; 3]) -> NewObject {
    obj(name, size.map(|v| v as i32), cuboid(size[0], size[1], size[2], c), translation)
}

fn sphere(name: &str, r: u8, c: u8, translation: [i32; 3]) -> NewObject {
    let d = r * 2;
    let rf = r as f64;
    let mut v = vec![];
    for z in 0..d {
        for y in 0..d {
            for x in 0..d {
                let (dx, dy, dz) = (x as f64 - rf + 0.5, y as f64 - rf + 0.5, z as f64 - rf + 0.5);
                if dx * dx + dy * dy + dz * dz <= rf * rf {
                    v.push([x, y, z, c]);
                }
            }
        }
    }
    obj(name, [d as i32; 3], v, translation)
}

const PALETTE: [(usize, Rgb); 9] = [
    (1, [235, 235, 235]), // white
    (2, [220, 60, 50]),   // red
    (3, [60, 170, 80]),   // green
    (4, [60, 100, 220]),  // blue
    (5, [240, 190, 40]),  // yellow
    (6, [200, 200, 210]), // metal grey
    (7, [255, 170, 60]),  // emissive orange
    (8, [120, 220, 255]), // emissive cyan
    (9, [90, 90, 95]),    // dark floor
];

fn with(base: &[(usize, Rgb)], more: &[(usize, Rgb)]) -> Vec<(usize, Rgb)> {
    base.iter().chain(more).copied().collect()
}

/// The five feature scenes, by name.
pub fn test_scenes() -> Vec<(&'static str, NewScene)> {
    let mut scenes = vec![];

    // 1. Diffuse + sky/sun: coloured blocks, a staircase and a sphere on a slab.
    {
        let mut stairs = vec![];
        for s in 0..6u8 {
            stairs.extend(cuboid(4, 12, s * 2 + 2, 5).into_iter().map(|[x, y, z, c]| [x + s * 4, y, z, c]));
        }
        scenes.push((
            "01-diffuse",
            NewScene {
                objects: vec![
                    block("slab", [64, 64, 2], 1, [0, 0, 1]),
                    block("red", [12, 12, 12], 2, [-16, -14, 8]),
                    block("green", [8, 8, 20], 3, [14, -16, 12]),
                    block("blue", [16, 6, 6], 4, [-12, 16, 5]),
                    obj("stairs", [24, 12, 12], stairs, [12, 14, 8]),
                    sphere("ball", 7, 1, [0, 0, 9]),
                ],
                palette: PALETTE.to_vec(),
                render_objects: vec![
                    kv(&[("_type", "_inf"), ("_i", "0.7"), ("_k", "255 255 255"), ("_angle", "50 50"), ("_area", "0.07"), ("_disk", "0")]),
                    kv(&[("_type", "_uni"), ("_i", "0.6"), ("_k", "255 255 255")]),
                ],
                ..Default::default()
            },
        ));
    }

    // 2. Materials: diffuse, smooth metal, rough metal, two emitters.
    {
        let mut objects = vec![block("floor", [80, 40, 1], 9, [0, 0, 0])];
        for (name, c, x) in [("diffuse", 1, -30), ("metal-smooth", 6, -12), ("metal-rough", 2, 6), ("emit-orange", 7, 22)] {
            objects.push(sphere(name, 7, c, [x, 0, 7]));
        }
        objects.push(block("emit-cyan", [4, 4, 4], 8, [34, 10, 2]));
        scenes.push((
            "02-materials",
            NewScene {
                objects,
                palette: PALETTE.to_vec(),
                materials: vec![
                    (6, kv(&[("_type", "_metal"), ("_metal", "1"), ("_rough", "0.02")])),
                    (2, kv(&[("_type", "_metal"), ("_metal", "1"), ("_rough", "0.4")])),
                    (7, kv(&[("_type", "_emit"), ("_emit", "1"), ("_flux", "1")])),
                    (8, kv(&[("_type", "_emit"), ("_emit", "1"), ("_flux", "2")])),
                ],
                ..Default::default()
            },
        ));
    }

    // 3. Scene graph rotations: one L-shaped piece placed at 0°, 90°, 180° and 270° around Z.
    {
        let mut l = cuboid(10, 3, 3, 2);
        l.extend(cuboid(3, 6, 3, 4).into_iter().map(|[x, y, z, c]| [x, y + 3, z, c]));
        l.push([9, 0, 3, 5]);
        let mut objects = vec![block("floor", [48, 48, 1], 1, [0, 0, 0])];
        for (r, x, y) in [(4u8, 10, 10), (17, -10, 10), (52, -10, -10), (33, 10, -10)] {
            objects.push(NewObject { name: format!("L-r{r}"), size: [10, 9, 4], voxels: l.clone(), translation: Some([x, y, 3]), rotation: Some(r) });
        }
        scenes.push(("03-rotations", NewScene { objects, palette: PALETTE.to_vec(), ..Default::default() }));
    }

    // 4. Glass: a clear block, a tinted pane in front of a coloured wall, a frosted block, and a
    //    see-through "blend" block. Sun from the side so light through glass is visible.
    scenes.push((
        "04-glass",
        NewScene {
            objects: vec![
                block("floor", [72, 48, 1], 1, [0, 0, 0]),
                block("wall", [72, 2, 20], 3, [0, 14, 10]),
                block("clear-block", [12, 12, 12], 10, [-24, 0, 7]),
                block("tinted-pane", [16, 1, 16], 11, [-4, 2, 9]),
                block("frosted", [10, 10, 10], 12, [14, 0, 6]),
                block("blend", [10, 10, 10], 13, [28, 0, 6]),
                block("red-behind", [6, 6, 6], 2, [-4, 8, 4]),
            ],
            palette: with(&PALETTE, &[(10, [240, 250, 255]), (11, [80, 160, 255]), (12, [255, 255, 255]), (13, [255, 200, 120])]),
            materials: vec![
                (10, kv(&[("_type", "_glass"), ("_trans", "1"), ("_rough", "0"), ("_ri", "1.5"), ("_d", "0")])),
                (11, kv(&[("_type", "_glass"), ("_trans", "0.9"), ("_rough", "0"), ("_ri", "1.05"), ("_d", "0.05")])),
                (12, kv(&[("_type", "_glass"), ("_trans", "1"), ("_rough", "0.3"), ("_ri", "1.3"), ("_d", "0.01")])),
                (13, kv(&[("_type", "_blend"), ("_trans", "0.6"), ("_rough", "0.1"), ("_ri", "1.4"), ("_sp", "1"), ("_d", "0.02")])),
            ],
            render_objects: vec![
                kv(&[("_type", "_inf"), ("_i", "0.9"), ("_k", "255 255 255"), ("_angle", "35 120"), ("_area", "0.05"), ("_disk", "0")]),
                kv(&[("_type", "_env"), ("_mode", "1")]),
            ],
            ..Default::default()
        },
    ));

    // 5. Fog and media: a cloud of scattering medium, a waxy subsurface blend sphere, a solid
    //    reference sphere, in light fog with the sun low behind them.
    {
        let mut cloud = vec![];
        for z in 0..14u8 {
            for y in 0..18u8 {
                for x in 0..26u8 {
                    let (dx, dy, dz) = ((x as f64 - 13.0) / 13.0, (y as f64 - 9.0) / 9.0, (z as f64 - 7.0) / 7.0);
                    if dx * dx + dy * dy + dz * dz < 1.0 {
                        cloud.push([x, y, z, 14]);
                    }
                }
            }
        }
        scenes.push((
            "05-fog-media",
            NewScene {
                objects: vec![
                    block("floor", [90, 50, 1], 1, [0, 0, 0]),
                    obj("cloud", [26, 18, 14], cloud, [-24, 0, 16]),
                    sphere("wax", 8, 15, [8, 0, 8]),
                    sphere("solid", 8, 5, [30, 0, 8]),
                ],
                palette: with(&PALETTE, &[(14, [245, 245, 250]), (15, [255, 210, 170])]),
                materials: vec![
                    (14, kv(&[("_type", "_media"), ("_media_type", "_scatter"), ("_d", "0.05"), ("_g", "0.3")])),
                    (15, kv(&[("_type", "_blend"), ("_media_type", "_sss"), ("_trans", "0.6"), ("_rough", "0.2"), ("_ri", "1.4"), ("_sp", "0.5"), ("_d", "0.1"), ("_g", "0")])),
                ],
                render_objects: vec![
                    kv(&[("_type", "_inf"), ("_i", "1"), ("_k", "255 240 220"), ("_angle", "25 70"), ("_area", "0.05"), ("_disk", "0")]),
                    kv(&[("_type", "_env"), ("_mode", "1")]),
                    kv(&[("_type", "_fog_uni"), ("_d", "0.15"), ("_k", "255 255 255"), ("_g", "0.5")]),
                ],
                ..Default::default()
            },
        ));
    }
    scenes
}

/// A test sky image (Radiance .hdr, 512×256): blue zenith, warm horizon, dark ground and a
/// small bright sun.
pub fn test_sky() -> Vec<u8> {
    let (w, h) = (512usize, 256usize);
    let mut rgb = vec![0f32; w * h * 3];
    let sun = [0.6f64.cos() * 2.2f64.cos(), 0.6f64.cos() * 2.2f64.sin(), 0.6f64.sin()];
    let pi = std::f64::consts::PI;
    for y in 0..h {
        for x in 0..w {
            let theta = (y as f64 + 0.5) / h as f64 * pi;
            let phi = ((x as f64 + 0.5) / w as f64 - 0.5) * 2.0 * pi;
            let d = [theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos()];
            let up = d[2];
            let mut c = if up >= 0.0 {
                let t = (1.0 - up).powf(3.0);
                [0.25 + 0.75 * t, 0.45 + 0.4 * t, 1.0 - 0.3 * t]
            } else {
                [0.2, 0.17, 0.14]
            };
            let mu = d[0] * sun[0] + d[1] * sun[1] + d[2] * sun[2];
            if mu > 0.9995 {
                c = c.map(|v| v + 400.0);
            } else {
                let glow = mu.max(0.0).powf(64.0);
                c = [c[0] + glow * 2.0, c[1] + glow * 1.6, c[2] + glow];
            }
            for i in 0..3 {
                rgb[(y * w + x) * 3 + i] = c[i] as f32;
            }
        }
    }
    write_hdr(w, h, &rgb)
}

/// A Radiance .hdr file (run-length encoded RGBE) from linear RGB floats; writeHdr in
/// src/render/hdr.ts.
pub fn write_hdr(width: usize, height: usize, rgb: &[f32]) -> Vec<u8> {
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n").into_bytes();
    let mut ch = vec![vec![0u8; width]; 4];
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 3;
            let p = [rgb[i] as f64, rgb[i + 1] as f64, rgb[i + 2] as f64];
            let m = p[0].max(p[1]).max(p[2]);
            if m < 1e-32 {
                for c in ch.iter_mut() {
                    c[x] = 0;
                }
                continue;
            }
            let e = (m.log2() + 1e-9).ceil();
            let s = 256.0 / 2f64.powf(e);
            for k in 0..3 {
                ch[k][x] = (p[k] * s).floor().min(255.0) as u8;
            }
            ch[3][x] = (e + 128.0) as u8;
        }
        out.extend_from_slice(&[2, 2, ((width >> 8) & 255) as u8, (width & 255) as u8]);
        for c in &ch {
            let mut x = 0;
            while x < width {
                let mut run = 1;
                while x + run < width && run < 127 && c[x + run] == c[x] {
                    run += 1;
                }
                if run >= 3 {
                    out.extend_from_slice(&[128 + run as u8, c[x]]);
                    x += run;
                    continue;
                }
                let start = x;
                while x < width && x - start < 128 && !(x + 2 < width && c[x] == c[x + 1] && c[x] == c[x + 2]) {
                    x += 1;
                }
                out.push((x - start) as u8);
                out.extend_from_slice(&c[start..x]);
            }
        }
    }
    out
}

const BASE: [(usize, Rgb); 6] = [(1, [235, 235, 235]), (2, [220, 60, 50]), (3, [60, 170, 80]), (4, [60, 100, 220]), (5, [240, 190, 40]), (9, [90, 90, 95])];

/// Camera slot 0. Angles are as stored in the file (pitch negative looking down; yaw negated
/// panel yaw).
fn cam(focus: &str, pitch: i32, yaw: i32, radius: i32) -> (i32, Pairs) {
    (0, kv(&[("_mode", "pers"), ("_focus", focus), ("_angle", &format!("{pitch} {yaw} 0")), ("_radius", &radius.to_string()), ("_frustum", "0.414214"), ("_fov", "45")]))
}

fn sun(pitch: i32, yaw: i32, i: i32, colour: &str) -> Pairs {
    kv(&[("_type", "_inf"), ("_i", &i.to_string()), ("_k", colour), ("_angle", &format!("{pitch} {yaw}")), ("_area", "0.05"), ("_disk", "0")])
}

/// White slab with a few coloured blocks and a sphere; long shadows fall on the slab. The
/// camera sees the horizon and some sky.
fn sky_objects() -> Vec<NewObject> {
    vec![
        block("slab", [80, 80, 2], 1, [0, 0, 1]),
        block("red", [12, 12, 12], 2, [-18, -12, 8]),
        block("green", [8, 8, 24], 3, [16, -14, 14]),
        block("blue", [16, 6, 6], 4, [-12, 18, 5]),
        block("white", [10, 10, 16], 1, [16, 16, 10]),
        sphere("ball", 7, 1, [0, 0, 9]),
    ]
}

/// Three 14-voxel blocks of one medium at densities 0.01, 0.05 and 0.25 (left to right) in
/// front of a striped wall, lit from the side by the sun under a plain sky. `material` is the
/// medium's dictionary without its density; `_d` goes in after the first `density_after` keys.
fn media_scene(material: &[(&str, &str)], density_after: usize, colour: Rgb) -> NewScene {
    let mut stripes = vec![];
    for z in 0..26u8 {
        for x in 0..84u8 {
            stripes.push([x, 0, z, [2, 1, 4, 1, 3, 1][(x as usize / 4) % 6]]);
            stripes.push([x, 1, z, 1]);
        }
    }
    let mut objects = vec![block("floor", [84, 56, 1], 1, [0, 0, 0]), obj("wall", [84, 2, 26], stripes, [0, 20, 13]), block("post", [3, 3, 20], 9, [0, 12, 10])];
    let mut materials = vec![];
    for (i, d) in ["0.01", "0.05", "0.25"].into_iter().enumerate() {
        objects.push(block(&format!("d{d}"), [14, 14, 14], 20 + i as u8, [-26 + i as i32 * 26, -2, 8]));
        let mut m = material.to_vec();
        m.insert(density_after, ("_d", d));
        materials.push((20 + i as i32, kv(&m)));
    }
    NewScene {
        objects,
        palette: with(&BASE, &[(20, colour), (21, colour), (22, colour)]),
        materials,
        render_objects: vec![sun(40, 150, 1, "255 255 255"), kv(&[("_type", "_uni"), ("_i", "0.7"), ("_k", "255 255 255")]), kv(&[("_type", "_env"), ("_mode", "0")])],
        cameras: vec![cam("0 4 14", -12, 0, 170)],
        ..Default::default()
    }
}

/// The calibration scenes, by name.
pub fn match_scenes() -> Vec<(&'static str, NewScene)> {
    let mut scenes = vec![];
    let white = "255 255 255";
    let atmosphere = || kv(&[("_type", "_env"), ("_mode", "1")]);
    let sky_cam = || cam("0 0 22", -9, 35, 165);

    // --- Sky, sun and shadows ---
    let sky = |render_objects: Vec<Pairs>| NewScene { objects: sky_objects(), palette: BASE.to_vec(), render_objects, cameras: vec![sky_cam()], ..Default::default() };
    scenes.push(("sky-atm-sun60", sky(vec![sun(60, 120, 1, white), atmosphere()])));
    scenes.push(("sky-atm-sun25", sky(vec![sun(25, 120, 1, white), atmosphere()])));
    scenes.push(("sky-atm-sun06", sky(vec![sun(6, 120, 1, white), atmosphere()])));
    // Sun in front of the camera, low: the warm horizon and the sky around the sun.
    scenes.push(("sky-atm-sun06-front", sky(vec![sun(6, 215, 1, white), atmosphere()])));
    // Sky light alone (sun off): the colour and strength of shadows' fill light.
    scenes.push(("sky-uni-nosun", sky(vec![sun(60, 120, 0, white), kv(&[("_type", "_uni"), ("_i", "1"), ("_k", white)]), kv(&[("_type", "_env"), ("_mode", "0")])])));

    // --- Media densities ---
    let tint = [255, 150, 60];
    scenes.push(("media-cloud-absorb", media_scene(&[("_type", "_media"), ("_media_type", "_absorb")], 2, tint)));
    scenes.push(("media-cloud-scatter", media_scene(&[("_type", "_media"), ("_media_type", "_scatter"), ("_g", "0")], 2, [245, 245, 250])));
    scenes.push(("media-cloud-emit", media_scene(&[("_type", "_media"), ("_media_type", "_emit")], 2, tint)));
    scenes.push(("media-cloud-sss", media_scene(&[("_type", "_media"), ("_media_type", "_sss"), ("_g", "0")], 2, tint)));
    scenes.push(("media-glass-absorb", media_scene(&[("_type", "_glass"), ("_media_type", "_absorb"), ("_trans", "1"), ("_rough", "0"), ("_ri", "1.3")], 2, [80, 160, 255])));
    scenes.push(("media-glass-scatter", media_scene(&[("_type", "_glass"), ("_media_type", "_scatter"), ("_trans", "1"), ("_rough", "0"), ("_ri", "1.3"), ("_g", "0")], 2, [245, 245, 250])));
    scenes.push(("media-blend-sss", media_scene(&[("_type", "_blend"), ("_media_type", "_sss"), ("_trans", "0.6"), ("_rough", "0.2"), ("_ri", "1.4"), ("_sp", "0.5"), ("_g", "0")], 2, [255, 210, 170])));

    // --- Fog ---
    for (name, d) in [("fog-d005", "0.05"), ("fog-d030", "0.3")] {
        scenes.push((name, sky(vec![sun(20, 200, 1, "255 240 220"), atmosphere(), kv(&[("_type", "_fog_uni"), ("_d", d), ("_k", white), ("_g", "0.5")])])));
    }

    // MagicaVoxel's default lens has a little depth of field (_aperture 0.25). It is switched
    // off here so blur doesn't hide what each scene measures (the -dof references keep the
    // default).
    for (_, s) in scenes.iter_mut() {
        s.render_objects.push(kv(&[("_type", "_lens"), ("_proj", "0"), ("_fov", "45"), ("_aperture", "0"), ("_blade_n", "0"), ("_blade_r", "0")]));
    }
    scenes
}

/// Write every generated scene under `dir`; returns the files written.
pub fn write_all(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut written = vec![];
    let mut put = |path: std::path::PathBuf, bytes: Vec<u8>| -> Result<(), String> {
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        written.push(path);
        Ok(())
    };
    std::fs::create_dir_all(dir.join("match")).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (name, scene) in test_scenes() {
        put(dir.join(format!("{name}.vox")), write_new(&scene))?;
    }
    put(dir.join("test-sky.hdr"), test_sky())?;
    for (name, scene) in match_scenes() {
        put(dir.join("match").join(format!("{name}.vox")), write_new(&scene))?;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The generators reproduce the scenes in the repository byte for byte (those were written
    /// by the TypeScript tools), so regenerating never changes a file a reference was rendered from.
    #[test]
    fn generated_scenes_match_the_checked_in_files() {
        for (name, scene) in test_scenes() {
            assert!(write_new(&scene) == std::fs::read(format!("../test-scenes/{name}.vox")).unwrap(), "{name}");
        }
        for (name, scene) in match_scenes() {
            assert!(write_new(&scene) == std::fs::read(format!("../test-scenes/match/{name}.vox")).unwrap(), "match/{name}");
        }
        assert!(test_sky() == std::fs::read("../test-scenes/test-sky.hdr").unwrap(), "test-sky.hdr");
    }
}
