//! Render passes (`out.passes`): pictures of what the camera sees first at each pixel, saved
//! beside a render for compositing: `name.depth.png`, `.normal.png`, `.albedo.png`,
//! `.material.png` and `.object.png`, and `name.passes.json`, one per job, that says what the
//! colours and the depth mean.
//!
//! The GPU follows the camera's rays once more (passes.wgsl): the first of the picture's own
//! samples, so edges, depth of field and motion blur match it. It says which voxel each ray met.
//! Which object that voxel belongs to is worked out here, the way the baker does it: the scene's
//! models are placed in scene order, later ones over earlier ones, but only in the 8×8×8 bricks a
//! ray has met. So the renderer's grid doesn't have to know objects at all.

use crate::renderer::{encode_png_as, Renderer};
use crate::scene::{animation_bounds, node_flags, placements_between, transform_voxel, Grid, SceneBaker, NO_CAMERA};
use crate::settings::{self, Frame, Snapshot};
use crate::vox::{Node, VoxFile};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The most samples per pixel the passes take (edges get this many shades).
const SAMPLES: u32 = 32;
/// The ground's colour in the material and object passes.
const GROUND: [u8; 3] = [255; 3];
const GROUND_ID: u32 = 256;

/// The material pass's colour of a palette slot (1-255): the same in every frame and scene. The
/// colours are points of a 7×7×7 lattice in RGB, so any two differ by at least 42 in some channel;
/// they are handed out furthest from the ones before first, so the low slots differ the most.
/// Never black (the background), nearly black, or white (the ground).
pub fn material_colour(slot: u8) -> [u8; 3] {
    table()[slot as usize]
}

/// The lattice's colours, furthest apart first; entry 0 is black.
fn table() -> &'static [[u8; 3]] {
    static TABLE: std::sync::OnceLock<Vec<[u8; 3]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        const LEVELS: [u8; 7] = [0, 42, 85, 127, 170, 212, 255];
        let all = (0..343).map(|i| [LEVELS[i / 49], LEVELS[i / 7 % 7], LEVELS[i % 7]]);
        let far = |a: [u8; 3], b: [u8; 3]| (0..3).map(|k| (a[k] as i32 - b[k] as i32).pow(2)).sum::<i32>();
        // (How far each is from what's taken, starting with black and white.)
        let mut left: Vec<([u8; 3], i32)> = all.filter(|c| c.iter().any(|&v| v > 42) && *c != GROUND).map(|c| (c, far(c, [0; 3]).min(far(c, GROUND)))).collect();
        let mut out = vec![[0; 3]];
        while !left.is_empty() {
            let best = (0..left.len()).rev().max_by_key(|&i| left[i].1).unwrap();
            let c = left.remove(best).0;
            left.iter_mut().for_each(|(o, d)| *d = (*d).min(far(*o, c)));
            out.push(c);
        }
        out
    })
}

/// The object pass's colour of an object, from its node id alone: the material pass's colours by
/// id, and past the last of them (334) the same again, each a little to the side.
pub fn object_colour(node: i32) -> [u8; 3] {
    let (id, n) = (node.unsigned_abs().max(1) - 1, table().len() as u32 - 1);
    let (c, round) = (table()[(id % n) as usize + 1], id / n);
    if round == 0 {
        return c;
    }
    // Points that fill a cube evenly: 1/g, 1/g², 1/g³ with g⁴ = g + 1.
    let to = [0.819_172_513_396_164_4, 0.671_043_606_703_789_2, 0.549_700_477_901_970_2].map(|s| (round as f64 * s).fract() * 40.0 - 20.0);
    [0, 1, 2].map(|k| (c[k] as f64 + to[k]).round().clamp(0.0, 254.0) as u8)
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// The object a placement belongs to in the object pass: the outermost one, what a click in the
/// Model view selects with no group open (and the Outliner lists under a layer).
fn owner(path: &[i32]) -> i32 {
    path.first().copied().unwrap_or(0)
}

/// Whether the ground is there to be seen.
fn ground_shown(s: &Snapshot) -> bool {
    s.boolean("ground.enabled", true) && !settings::matte(s).shadow_catcher
}

/// The depth pass's range over a job's frames (first and last), in voxels: from the nearest corner
/// of the scene's box to the furthest, along the way the camera looks, over the whole animation.
pub fn depth_range(file: &VoxFile, s: &Snapshot, job: (i32, i32)) -> (f64, f64) {
    let (lo, hi) = animation_bounds(file).unwrap_or(([0; 3], [0; 3]));
    let (mut near, mut far) = (f64::MAX, f64::MIN);
    let keyed = s.0.get("cam.keys").and_then(Value::as_str).and_then(|t| serde_json::from_str::<Vec<Value>>(t).ok()).is_some_and(|k| !k.is_empty());
    let last = if keyed { job.1 } else { job.0 };
    for f in job.0..=last {
        let mut k = Snapshot(s.0.clone());
        settings::apply_camera_keys(&mut k, f as f64);
        let c = settings::frame(&k, 0.0).camera.traced();
        for i in 0..8 {
            let d = [0, 1, 2].map(|a| (if i >> a & 1 == 0 { lo[a] } else { hi[a] + 1 }) as f64 - c.position[a]);
            let z = if c.panorama { (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() } else { (0..3).map(|a| d[a] * c.forward[a]).sum() };
            near = near.min(z);
            far = far.max(z);
        }
        if c.panorama {
            near = 0.0; // (the camera may be inside the box)
        } else if !c.orthographic {
            near = near.max(0.0);
        }
    }
    // A little further, so nothing in the scene is as black as the background.
    let far = far.max(near + 1.0);
    (near, far + (far - near) * 0.01)
}

/// `<name>.passes.json` for a job: the depth's range, and which colour is what in the material and
/// object passes. It is about the whole scene, not one frame, so it is the same for all of them.
pub fn doc(file: &VoxFile, s: &Snapshot, job: (i32, i32)) -> Option<String> {
    let on = settings::passes(s);
    if on.is_empty() {
        return None;
    }
    let mut out = Map::new();
    if on.contains(&"depth") {
        let (near, far) = depth_range(file, s, job);
        out.insert("depth".into(), json!({ "near": near, "far": far, "unit": "voxels", "near_is": "white", "background": "black" }));
    }
    if on.contains(&"material") {
        let mut used = [false; 256];
        file.models.iter().flat_map(|m| &m.voxels).for_each(|v| used[v[3] as usize] = true);
        let mut m: Map<String, Value> = (1..=255u8).filter(|&i| used[i as usize]).map(|i| (i.to_string(), json!(hex(material_colour(i))))).collect();
        if ground_shown(s) {
            m.insert("ground".into(), json!(hex(GROUND)));
        }
        out.insert("material".into(), Value::Object(m));
    }
    if on.contains(&"object") {
        let mut list: Vec<Value> = objects(file).into_iter().map(|(node, name)| json!({ "color": hex(object_colour(node)), "name": name, "node": node })).collect();
        if ground_shown(s) {
            list.push(json!({ "color": hex(GROUND), "name": "ground" }));
        }
        out.insert("object".into(), Value::Array(list));
    }
    serde_json::to_string_pretty(&Value::Object(out)).ok()
}

/// The top-level objects that can be seen, with the names the Outliner shows.
fn objects(file: &VoxFile) -> Vec<(i32, String)> {
    if file.nodes.is_empty() {
        return (0..file.models.len() as i32).map(|i| (-1 - i, format!("model {i}"))).collect();
    }
    let top = match file.nodes.get(&0) {
        Some(Node::Transform { child, .. }) => match file.nodes.get(child) {
            Some(Node::Group { children, .. }) => children.clone(),
            _ => vec![0],
        },
        _ => vec![],
    };
    let named = |id: i32| -> Option<(i32, String)> {
        let Some(Node::Transform { attrs, child, layer, .. }) = file.nodes.get(&id) else { return None };
        if attrs.get("_hidden").is_some_and(|v| v == "1") || file.hidden_layers.contains(layer) || node_flags(attrs) & NO_CAMERA != 0 {
            return None;
        }
        let fallback = match file.nodes.get(child) {
            Some(Node::Shape { models, .. }) => format!("model {}", models.first().map_or(0, |m| m.0)),
            _ => "group".into(),
        };
        Some((id, attrs.get("_name").filter(|n| !n.is_empty()).cloned().unwrap_or(fallback)))
    };
    top.into_iter().filter_map(named).collect()
}

/// Which object each voxel of the grid belongs to, filled in for the bricks asked about.
struct Owners {
    /// The moment of the scene this is for.
    moment: f64,
    /// Per brick of the grid: 0 not known yet, else 1 + where it is in `bricks`.
    at: Vec<u32>,
    bricks: Vec<[i32; 512]>,
    placed: Vec<(Vec<i32>, crate::scene::Placed)>,
}

fn brick_of(g: &Grid, c: [u32; 3]) -> usize {
    let b = c.map(|v| (v >> 3) as usize);
    b[0] + g.bdims[0] * (b[1] + g.bdims[1] * b[2])
}
fn in_brick(c: [u32; 3]) -> usize {
    ((c[0] & 7) | (c[1] & 7) << 3 | (c[2] & 7) << 6) as usize
}

impl Owners {
    fn new(b: &SceneBaker) -> Owners {
        Owners { moment: b.moment(), at: vec![0; b.grid.map.len()], bricks: vec![], placed: placements_between(&b.file, b.moment()) }
    }

    /// Fill in the bricks of `cells` that aren't known yet, as SceneBaker::rebuild fills the grid.
    fn learn(&mut self, b: &SceneBaker, cells: impl Iterator<Item = [u32; 3]>) {
        let known = self.bricks.len();
        for c in cells {
            let i = brick_of(&b.grid, c);
            if self.at[i] == 0 {
                self.bricks.push([0; 512]);
                self.at[i] = self.bricks.len() as u32;
            }
        }
        if self.bricks.len() == known {
            return;
        }
        let g = &b.grid;
        for (path, p) in &self.placed {
            let (lo, hi) = crate::scene::bounds(&b.file, p);
            let blo = [0, 1, 2].map(|i| ((lo[i] - g.origin[i]).max(0) as usize) >> 3);
            let bhi = [0, 1, 2].map(|i| (((hi[i] - g.origin[i]).max(0) as usize) >> 3).min(g.bdims[i] - 1));
            let new = |i: usize| self.at[i] as usize > known;
            let touches = (blo[2]..=bhi[2]).any(|z| (blo[1]..=bhi[1]).any(|y| (blo[0]..=bhi[0]).any(|x| new(x + g.bdims[0] * (y + g.bdims[1] * z)))));
            if !touches {
                continue;
            }
            let id = owner(path);
            for v in &b.file.models[p.model].voxels {
                let w = transform_voxel(&b.file, p, v[0] as i32, v[1] as i32, v[2] as i32);
                let c = [0, 1, 2].map(|i| w[i] - g.origin[i]);
                if (0..3).any(|i| c[i] < 0 || c[i] as usize >= g.dims[i]) {
                    continue;
                }
                let c = c.map(|v| v as u32);
                let k = self.at[brick_of(g, c)] as usize;
                if k > known {
                    self.bricks[k - 1][in_brick(c)] = id;
                }
            }
        }
    }

    fn of(&self, g: &Grid, c: [u32; 3]) -> i32 {
        match self.at[brick_of(g, c)] {
            0 => 0,
            k => self.bricks[k as usize - 1][in_brick(c)],
        }
    }
}

/// The voxel a ray met. A shaped voxel's surface can be in the cell next to it (a stud, a rounded
/// corner's fill): the nearest one of that colour then, the one below first.
fn settle(g: &Grid, c: [u32; 3], id: u32) -> [u32; 3] {
    let is = |c: [u32; 3]| g.get(c[0] as usize, c[1] as usize, c[2] as usize) as u32 == id;
    if is(c) {
        return c;
    }
    let mut best = (i32::MAX, c);
    for i in 0..27 {
        let d = [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1];
        let n = [0, 1, 2].map(|a| c[a] as i32 + d[a]);
        let far = d.iter().map(|v| v * v).sum::<i32>() * 4 + d[2];
        if far < best.0 && n.iter().all(|&v| v >= 0) && is(n.map(|v| v as u32)) {
            best = (far, n.map(|v| v as u32));
        }
    }
    best.1
}

/// The passes of one frame while it is being rendered.
pub struct Taken {
    on: Vec<&'static str>,
    size: (u32, u32),
    /// The picture's samples, and how many the passes have taken.
    samples: u32,
    taken: u32,
    owners: Option<Owners>,
    /// Per pixel, the sum of its samples' colours in the material and object passes.
    material: Vec<[u16; 3]>,
    object: Vec<[u16; 3]>,
}

impl Taken {
    /// None when no pass is asked for.
    pub fn new(s: &Snapshot, width: u32, height: u32, samples: u32) -> Option<Taken> {
        let on = settings::passes(s);
        let sums = |name: &str| if on.contains(&name) { vec![[0; 3]; (width * height) as usize] } else { vec![] };
        let (material, object) = (sums("material"), sums("object"));
        (!on.is_empty()).then(|| Taken { on, size: (width, height), samples, taken: 0, owners: None, material, object })
    }

    /// Take the passes' share of `count` samples of the picture, from number `from` on, with the
    /// renderer and baker at the moment those are of.
    pub fn take(&mut self, r: &mut Renderer, b: &SceneBaker, f: &Frame, from: u32, count: u32) {
        let n = (count as u64 * self.samples.min(SAMPLES) as u64).div_ceil(self.samples.max(1) as u64) as u32;
        if !self.object.is_empty() && self.owners.as_ref().is_none_or(|o| o.moment != b.moment()) {
            self.owners = Some(Owners::new(b));
        }
        let mats = !self.material.is_empty() || !self.object.is_empty();
        for i in 0..n {
            let mut hits: Vec<(u32, [u32; 3], u32)> = vec![];
            r.trace_pass(f, from + i, self.taken == 0, mats.then_some(&mut |px: usize, cell: [u32; 3], id: u32| hits.push((px as u32, cell, id))));
            self.taken += 1;
            let add = |sum: &mut [u16; 3], c: [u8; 3]| (0..3).for_each(|k| sum[k] += c[k] as u16);
            if !self.material.is_empty() {
                for &(px, _, id) in &hits {
                    add(&mut self.material[px as usize], if id == GROUND_ID { GROUND } else { material_colour(id as u8) });
                }
            }
            if let Some(o) = &mut self.owners {
                hits.iter_mut().filter(|h| h.2 != GROUND_ID).for_each(|h| h.1 = settle(&b.grid, h.1, h.2));
                o.learn(b, hits.iter().filter(|h| h.2 != GROUND_ID).map(|h| h.1));
                for &(px, cell, id) in &hits {
                    add(&mut self.object[px as usize], if id == GROUND_ID { GROUND } else { object_colour(o.of(&b.grid, cell)) });
                }
            }
        }
    }

    /// The passes as PNGs.
    pub fn finish(self, r: &Renderer, range: (f64, f64)) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
        let sums = r.read_passes();
        let of = self.taken.max(1) as f32;
        let mean = |v: &[[u16; 3]]| -> Vec<u8> { v.iter().flat_map(|c| c.map(|v| (v as f32 / of).round() as u8)).collect() };
        let (w, h) = self.size;
        let rgb = |px: Vec<u8>| encode_png_as(w, h, &px, png::ColorType::Rgb, png::BitDepth::Eight);
        self.on
            .iter()
            .map(|&pass| {
                let png = match pass {
                    "depth" => {
                        let px: Vec<u8> = sums
                            .chunks_exact(2)
                            .flat_map(|p| {
                                let n = p[0][3];
                                let z = (p[1][3] / n.max(1.0)) as f64;
                                let v = if n > 0.0 { 1.0 - ((z - range.0) / (range.1 - range.0)).clamp(0.0, 1.0) } else { 0.0 };
                                ((v * 65535.0).round() as u16).to_be_bytes()
                            })
                            .collect();
                        encode_png_as(w, h, &px, png::ColorType::Grayscale, png::BitDepth::Sixteen)
                    }
                    "normal" => rgb(sums
                        .chunks_exact(2)
                        .flat_map(|p| {
                            let n = [p[1][0], p[1][1], p[1][2]];
                            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                            // (Opposite normals can cancel out: towards nothing in particular.)
                            if p[0][3] > 0.0 { n.map(|v| ((v / l.max(1e-6) * 0.5 + 0.5) * 255.0).round() as u8) } else { [0; 3] }
                        })
                        .collect()),
                    "albedo" => rgb(sums
                        .chunks_exact(2)
                        .flat_map(|p| {
                            [0, 1, 2].map(|k| {
                                let v = (p[0][k] / of).clamp(0.0, 1.0);
                                ((if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
                            })
                        })
                        .collect()),
                    "material" => rgb(mean(&self.material)),
                    _ => rgb(mean(&self.object)),
                }?;
                Ok((pass, png))
            })
            .collect()
    }
}

/// `dir/name.png` → `dir/name<end>`.
pub fn beside(picture: &Path, end: &str) -> PathBuf {
    let name = picture.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = if name.to_ascii_lowercase().ends_with(".png") { &name[..name.len() - 4] } else { &name };
    picture.with_file_name(format!("{stem}{end}"))
}

/// Save a frame's passes beside its picture: `name.png` → `name.depth.png` and so on.
pub fn write_beside(picture: &Path, passes: &[(&'static str, Vec<u8>)]) -> Result<(), String> {
    for (pass, png) in passes {
        let to = beside(picture, &format!(".{pass}.png"));
        std::fs::write(&to, png).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matte_colours_are_far_apart() {
        let far = |a: [u8; 3], b: [u8; 3]| (0..3).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap();
        let slots: Vec<[u8; 3]> = (1..=255).map(material_colour).chain([[0; 3], GROUND]).collect();
        for (i, a) in slots.iter().enumerate() {
            assert!(slots[..i].iter().all(|b| far(*a, *b) >= 42), "slot {}", i + 1);
        }
        assert!((1..16).all(|i| (1..i).all(|j| far(material_colour(i), material_colour(j)) >= 85)), "the first slots");
        // Node ids of one kind of object go up in twos, or in fours with groups.
        for step in [1, 2, 4] {
            let objects: Vec<[u8; 3]> = (1..=60).map(|i| object_colour(i * step)).chain([[0; 3], GROUND]).collect();
            for (i, a) in objects.iter().enumerate() {
                assert!(objects[..i].iter().all(|b| far(*a, *b) >= 42), "step {step}, {i}: {a:?}");
            }
        }
        let many: std::collections::HashSet<[u8; 3]> = (1..=5000).map(|i| object_colour(2 * i)).collect();
        assert!(many.len() > 4950, "{}", many.len());
    }

    #[test]
    fn names_beside_a_picture() {
        let at = |p: &str| beside(Path::new(p), ".depth.png").to_string_lossy().replace('\\', "/");
        assert_eq!(at("a/pond_0007.png"), "a/pond_0007.depth.png");
        assert_eq!(at("pond.v2.PNG"), "pond.v2.depth.png");
        assert_eq!(at("pond"), "pond.depth.png");
    }
}
