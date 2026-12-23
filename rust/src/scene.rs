//! Scene graph evaluation and the animation-wide voxel grid (mirrors src/vox/scene.ts).

use crate::vox::{Node, Rot3, VoxFile, IDENTITY};
use std::collections::HashMap;

#[derive(Clone, PartialEq)]
pub struct Placed {
    pub model: usize,
    pub rotation: Rot3,
    pub translation: [i32; 3],
    /// Its render flags (NO_CAMERA, NO_SHADOW), its groups' included.
    pub flags: u8,
}

/// Render flags of an object or group, and of a voxel (two bits of `Grid::flags`): the camera
/// doesn't see it (it still casts shadows, shows in reflections and gives light)...
pub const NO_CAMERA: u8 = 1;
/// ...and it doesn't keep light from anything else (it is still visible).
pub const NO_SHADOW: u8 = 2;
/// The keys each is stored under ("1" when on) in the object's nTRN dictionary, next to
/// MagicaVoxel's `_name` and `_hidden`, so they go wherever the object goes: copies, groups, undo,
/// saved files, farm jobs. MagicaVoxel doesn't know them.
pub const FLAG_KEYS: [(u8, &str); 2] = [(NO_CAMERA, "_mm_no_camera"), (NO_SHADOW, "_mm_no_shadow")];

/// A node's own render flags.
pub fn node_flags(attrs: &crate::vox::Dict) -> u8 {
    if attrs.is_empty() {
        return 0;
    }
    FLAG_KEYS.iter().fold(0, |f, (bit, key)| if attrs.get(*key).is_some_and(|v| v == "1") { f | bit } else { f })
}

/// A sparse voxel grid, the same layout as src/vox/grid.ts: `map` has one entry per 8×8×8
/// brick (0 = empty, else 1 + its slot), `pool` 512 palette indices per slot (x fastest).
pub struct Grid {
    pub origin: [i32; 3],
    pub dims: [usize; 3],
    pub bdims: [usize; 3],
    pub map: Vec<u32>,
    pub pool: Vec<u8>,
    pub voxel_count: usize,
    /// The voxels' render flags, two bits each in the pool's order (32 words per slot). None while
    /// no object in the scene has any.
    pub flags: Option<Vec<u32>>,
    counts: Vec<u16>,
    free: Vec<u32>,
}

impl Grid {
    pub fn new(origin: [i32; 3], dims: [usize; 3]) -> Result<Self, String> {
        let bdims = dims.map(|d| d.div_ceil(8).max(1));
        let n = bdims[0] * bdims[1] * bdims[2];
        if n > 128 << 20 {
            return Err(format!("scene bounds {}×{}×{} are too large", dims[0], dims[1], dims[2]));
        }
        Ok(Grid { origin, dims, bdims, map: vec![0; n], pool: vec![], voxel_count: 0, flags: None, counts: vec![], free: vec![] })
    }

    /// The lamp list for the path tracer (`lamps` in pathtrace.wgsl.ts): glowing voxels with at
    /// least one face open to air or a see-through voxel, picked in proportion to their power.
    /// Entry 0 is (count, total power, lamp tree start, 0), then (cell x, y, z, cumulative power
    /// fraction), then the lamp tree (see `add_lamp_tree`).
    pub fn lamps(&self, materials: &[f32]) -> Vec<f32> {
        let (cells, powers) = self.lamp_cells(materials);
        lamp_list(&cells, &powers, 0)
    }

    /// The glowing voxels with an open face (see `lamps`): their grid cells and powers, in the
    /// lamp list's order.
    pub fn lamp_cells(&self, materials: &[f32]) -> (Vec<[f32; 3]>, Vec<f32>) {
        let mat = |i: u8| &materials[i as usize * 16..i as usize * 16 + 16];
        let mut power = [0f32; 256];
        let mut clear = [false; 256];
        for i in 1..256 {
            let m = mat(i as u8);
            if m[4] == 3.0 && m[7] > 0.0 {
                power[i] = (0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2]) * m[7] * flux_scale(m[9]);
            }
            clear[i] = m[11] > 0.0;
        }
        let mut cells = vec![];
        let mut powers = vec![];
        const MAX: usize = 2_000_000;
        let [bx, by, bz] = self.bdims;
        'all: for k in 0..bz {
            for j in 0..by {
                for i in 0..bx {
                    let m = self.map[i + bx * (j + by * k)];
                    if m == 0 {
                        continue;
                    }
                    let base = (m as usize - 1) * 512;
                    for v in 0..512 {
                        let id = self.pool[base + v];
                        if id == 0 || power[id as usize] <= 0.0 {
                            continue;
                        }
                        let (x, y, z) = (i * 8 + (v & 7), j * 8 + ((v >> 3) & 7), k * 8 + (v >> 6));
                        let open = |dx: i64, dy: i64, dz: i64| {
                            let (nx, ny, nz) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                            if nx < 0 || ny < 0 || nz < 0 {
                                return true;
                            }
                            let n = self.get(nx as usize, ny as usize, nz as usize);
                            n == 0 || clear[n as usize]
                        };
                        if !(open(-1, 0, 0) || open(1, 0, 0) || open(0, -1, 0) || open(0, 1, 0) || open(0, 0, -1) || open(0, 0, 1)) {
                            continue;
                        }
                        powers.push(power[id as usize]);
                        cells.push([x as f32, y as f32, z as f32]);
                        if cells.len() >= MAX {
                            break 'all;
                        }
                    }
                }
            }
        }
        (cells, powers)
    }

    /// Slots handed out so far (the pool is slots × 512 bytes).
    pub fn slots(&self) -> usize {
        self.counts.len()
    }

    fn brick(&self, x: usize, y: usize, z: usize) -> usize {
        (x >> 3) + self.bdims[0] * ((y >> 3) + self.bdims[1] * (z >> 3))
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> u8 {
        if x >= self.dims[0] || y >= self.dims[1] || z >= self.dims[2] {
            return 0;
        }
        match self.map[self.brick(x, y, z)] {
            0 => 0,
            m => self.pool[(m as usize - 1) * 512 + ((x & 7) | ((y & 7) << 3) | ((z & 7) << 6))],
        }
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, c: u8) {
        self.put(x, y, z, c, 0);
    }

    /// `set`, with the voxel's render flags (kept only while `flags` is there).
    fn put(&mut self, x: usize, y: usize, z: usize, c: u8, flags: u8) {
        if x >= self.dims[0] || y >= self.dims[1] || z >= self.dims[2] {
            return;
        }
        let bi = self.brick(x, y, z);
        let mut m = self.map[bi];
        if m == 0 {
            if c == 0 {
                return;
            }
            let slot = match self.free.pop() {
                Some(s) => s,
                None => {
                    self.counts.push(0);
                    self.pool.resize(self.counts.len() * 512, 0);
                    if let Some(f) = &mut self.flags {
                        f.resize(self.counts.len() * 32, 0);
                    }
                    (self.counts.len() - 1) as u32
                }
            };
            m = slot + 1;
            self.map[bi] = m;
        }
        let slot = (m - 1) as usize;
        let i = slot * 512 + ((x & 7) | ((y & 7) << 3) | ((z & 7) << 6));
        if let Some(f) = &mut self.flags {
            let bits = if c == 0 { 0 } else { flags as u32 & 3 };
            f[i >> 4] = f[i >> 4] & !(3 << ((i & 15) * 2)) | bits << ((i & 15) * 2);
        }
        let old = self.pool[i];
        if old == c {
            return;
        }
        self.pool[i] = c;
        if old == 0 {
            self.voxel_count += 1;
            self.counts[slot] += 1;
        } else if c == 0 {
            self.voxel_count -= 1;
            self.counts[slot] -= 1;
            if self.counts[slot] == 0 {
                self.map[bi] = 0;
                self.free.push(slot as u32);
            }
        }
    }

    pub fn clear_box(&mut self, b: &GridBox) {
        for bz in b.min[2] >> 3..=b.max[2] >> 3 {
            for by in b.min[1] >> 3..=b.max[1] >> 3 {
                for bx in b.min[0] >> 3..=b.max[0] >> 3 {
                    let bi = bx + self.bdims[0] * (by + self.bdims[1] * bz);
                    let m = self.map[bi];
                    if m == 0 {
                        continue;
                    }
                    let (x0, y0, z0) = (bx * 8, by * 8, bz * 8);
                    if x0 >= b.min[0] && y0 >= b.min[1] && z0 >= b.min[2] && x0 + 7 <= b.max[0] && y0 + 7 <= b.max[1] && z0 + 7 <= b.max[2] {
                        let slot = (m - 1) as usize;
                        self.voxel_count -= self.counts[slot] as usize;
                        self.counts[slot] = 0;
                        self.pool[slot * 512..(slot + 1) * 512].fill(0);
                        if let Some(f) = &mut self.flags {
                            f[slot * 32..(slot + 1) * 32].fill(0);
                        }
                        self.map[bi] = 0;
                        self.free.push(slot as u32);
                        continue;
                    }
                    for z in z0.max(b.min[2])..=(z0 + 7).min(b.max[2]) {
                        for y in y0.max(b.min[1])..=(y0 + 7).min(b.max[1]) {
                            for x in x0.max(b.min[0])..=(x0 + 7).min(b.max[0]) {
                                self.set(x, y, z, 0);
                            }
                        }
                    }
                }
            }
        }
    }

    /// A dense copy, x fastest (tests).
    pub fn to_dense(&self) -> Vec<u8> {
        let [dx, dy, dz] = self.dims;
        let mut out = vec![0; dx * dy * dz];
        for z in 0..dz {
            for y in 0..dy {
                for x in 0..dx {
                    out[x + dx * (y + dy * z)] = self.get(x, y, z);
                }
            }
        }
        out
    }
}

/// Inclusive box in grid cells.
#[derive(Clone, Copy, Debug)]
pub struct GridBox {
    pub min: [usize; 3],
    pub max: [usize; 3],
}

pub fn mul_rot(a: &Rot3, b: &Rot3) -> Rot3 {
    let mut o = [0; 9];
    for i in 0..3 {
        for j in 0..3 {
            o[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j];
        }
    }
    o
}

pub fn apply(m: &Rot3, v: [i32; 3]) -> [i32; 3] {
    [0, 1, 2].map(|i| m[i * 3] * v[0] + m[i * 3 + 1] * v[1] + m[i * 3 + 2] * v[2])
}

/// Highest keyframe number in the scene.
pub fn animation_length(file: &VoxFile) -> i32 {
    let mut max = 0;
    for n in file.nodes.values() {
        match n {
            Node::Transform { frames, .. } => frames.iter().for_each(|f| max = max.max(f.frame.unwrap_or(0))),
            Node::Shape { models, .. } => models.iter().for_each(|m| max = max.max(m.1.unwrap_or(0))),
            _ => {}
        }
    }
    max
}

/// The ways a value can move from one key to the next.
pub const EASES: [(&str, &str); 5] = [("linear", "Linear"), ("smooth", "Ease in and out"), ("in", "Ease in"), ("out", "Ease out"), ("hold", "Hold")];

/// Progress `t` (0..1) between two keys, shaped by the earlier key's ease: "linear", "smooth"
/// (smoothstep: slow, fast, slow), "in" (starts slow), "out" (ends slow) or "hold" (stays at the
/// earlier key until the next one). Unknown names are linear. Mirrors `ease` in src/anim/ease.ts.
pub fn ease(name: &str, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match name {
        "smooth" => t * t * (3.0 - 2.0 * t),
        "in" => t * t,
        "out" => 1.0 - (1.0 - t) * (1.0 - t),
        "hold" => 0.0,
        _ => t,
    }
}

/// An object key's ease (stored as `_ease` in the nTRN frame, which MagicaVoxel ignores: it
/// always moves objects linearly).
pub fn frame_ease(f: &crate::vox::TransformFrame) -> &str {
    f.raw.get("_ease").map(String::as_str).unwrap_or("linear")
}

pub fn pose_at(frames: &[crate::vox::TransformFrame], time: i32) -> (Rot3, [i32; 3]) {
    pose_between(frames, time as f64)
}

/// `pose_at` a moment between two frames as well (motion blur): positions are still whole
/// voxels, and a rotation holds until the next key.
pub fn pose_between(frames: &[crate::vox::TransformFrame], time: f64) -> (Rot3, [i32; 3]) {
    if frames.len() == 1 || frames[0].frame.is_none() {
        return (frames[0].rotation, frames[0].translation);
    }
    let mut sorted: Vec<_> = frames.to_vec();
    // An eased move is saved with a key every frame for MagicaVoxel, marked _baked (the app's
    // objects::bake_eases). Between frames the real keys' ease says where things are: a straight
    // line from one baked key to the next would start a Hold's jump a frame early.
    let baked = |f: &crate::vox::TransformFrame| f.raw.contains_key("_baked");
    if time.fract() != 0.0 && sorted.iter().any(|f| !baked(f)) {
        sorted.retain(|f| !baked(f));
    }
    sorted.sort_by_key(|f| f.frame.unwrap_or(0));
    if time <= sorted[0].frame.unwrap_or(0) as f64 {
        return (sorted[0].rotation, sorted[0].translation);
    }
    for w in sorted.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let (fa, fb) = (a.frame.unwrap_or(0), b.frame.unwrap_or(0));
        if time >= fa as f64 && time < fb as f64 {
            let k = ease(frame_ease(a), (time - fa as f64) / (fb - fa) as f64);
            // Round like JavaScript's Math.round (halves go up).
            let t = [0, 1, 2].map(|j| (a.translation[j] as f64 + (b.translation[j] - a.translation[j]) as f64 * k + 0.5).floor() as i32);
            return (a.rotation, t);
        }
    }
    let last = sorted.last().unwrap();
    (last.rotation, last.translation)
}

/// The model a shape shows at `time` (a flipbook picks the latest frame at or before it).
pub fn shape_model_at(attrs: &crate::vox::Dict, models: &[(i32, Option<i32>)], time: i32) -> Option<i32> {
    if models.is_empty() {
        return None;
    }
    if models.len() == 1 || models[0].1.is_none() {
        return Some(models[0].0);
    }
    let mut sorted = models.to_vec();
    sorted.sort_by_key(|m| m.1.unwrap_or(0));
    let mut t = time;
    if attrs.get("_loop").map(|v| v == "1").unwrap_or(false) {
        let span = sorted.last().unwrap().1.unwrap_or(0) + 1;
        t = ((time % span) + span) % span;
    }
    let mut pick = sorted[0].0;
    for m in &sorted {
        if m.1.unwrap_or(0) <= t {
            pick = m.0;
        }
    }
    Some(pick)
}

/// Every visible model with its world transform at `time`, in scene order.
pub fn place_models(file: &VoxFile, time: i32) -> Vec<Placed> {
    place_models_between(file, time as f64)
}

/// `place_models` a moment between two frames as well (motion blur). A flipbook shows the frame
/// the moment falls in.
pub fn place_models_between(file: &VoxFile, time: f64) -> Vec<Placed> {
    let mut out = vec![];
    if file.nodes.is_empty() {
        for i in 0..file.models.len() {
            out.push(Placed { model: i, rotation: IDENTITY, translation: [0; 3], flags: 0 });
        }
        return out;
    }
    #[allow(clippy::too_many_arguments)]
    fn visit(file: &VoxFile, id: i32, rot: Rot3, tr: [i32; 3], flags: u8, depth: u32, time: f64, out: &mut Vec<Placed>) {
        let Some(node) = file.nodes.get(&id) else { return };
        if depth > 256 || node.attrs().get("_hidden").map(|v| v == "1").unwrap_or(false) {
            return;
        }
        match node {
            Node::Transform { child, layer, frames, .. } => {
                if file.hidden_layers.contains(layer) {
                    return;
                }
                let (r, t) = pose_between(frames, time);
                let tt = apply(&rot, t);
                visit(file, *child, mul_rot(&rot, &r), [tr[0] + tt[0], tr[1] + tt[1], tr[2] + tt[2]], flags | node_flags(node.attrs()), depth + 1, time, out);
            }
            Node::Group { children, .. } => {
                for c in children {
                    visit(file, *c, rot, tr, flags, depth + 1, time, out);
                }
            }
            Node::Shape { attrs, models, .. } => {
                if let Some(m) = shape_model_at(attrs, models, time.floor() as i32) {
                    if (m as usize) < file.models.len() && m >= 0 {
                        out.push(Placed { model: m as usize, rotation: rot, translation: tr, flags });
                    }
                }
            }
        }
    }
    visit(file, 0, IDENTITY, [0; 3], 0, 0, time, &mut out);
    out
}

/// World bounds (inclusive voxel corners) of every visible node's subtree at `time`, for the
/// outliner: selecting a node frames it and dims everything else in the Model view.
pub fn node_bounds(file: &VoxFile, time: i32) -> std::collections::HashMap<i32, ([i32; 3], [i32; 3])> {
    type B = Option<([i32; 3], [i32; 3])>;
    fn join(a: B, b: B) -> B {
        match (a, b) {
            (Some(a), Some(b)) => Some(([0, 1, 2].map(|i| a.0[i].min(b.0[i])), [0, 1, 2].map(|i| a.1[i].max(b.1[i])))),
            (a, None) => a,
            (None, b) => b,
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn visit(file: &VoxFile, id: i32, rot: Rot3, tr: [i32; 3], depth: u32, time: i32, out: &mut std::collections::HashMap<i32, ([i32; 3], [i32; 3])>) -> B {
        let node = file.nodes.get(&id)?;
        if depth > 256 || node.attrs().get("_hidden").map(|v| v == "1").unwrap_or(false) {
            return None;
        }
        let b = match node {
            Node::Transform { child, layer, frames, .. } => {
                if file.hidden_layers.contains(layer) {
                    return None;
                }
                let (r, t) = pose_at(frames, time);
                let tt = apply(&rot, t);
                visit(file, *child, mul_rot(&rot, &r), [tr[0] + tt[0], tr[1] + tt[1], tr[2] + tt[2]], depth + 1, time, out)
            }
            Node::Group { children, .. } => children.iter().fold(None, |acc, c| join(acc, visit(file, *c, rot, tr, depth + 1, time, out))),
            Node::Shape { attrs, models, .. } => shape_model_at(attrs, models, time)
                .filter(|&m| m >= 0 && (m as usize) < file.models.len())
                .map(|m| bounds(file, &Placed { model: m as usize, rotation: rot, translation: tr, flags: 0 })),
        };
        if let Some(b) = b {
            out.insert(id, b);
        }
        b
    }
    let mut out = std::collections::HashMap::new();
    visit(file, 0, IDENTITY, [0; 3], 0, time, &mut out);
    out
}

/// Every visible model at `time` with the transform nodes leading to it (outermost first), for
/// picking: the path says which group or model a click lands in at each level.
pub fn placements(file: &VoxFile, time: i32) -> Vec<(Vec<i32>, Placed)> {
    placements_between(file, time as f64)
}

/// `placements` a moment between two frames as well (motion blur): the same models in the same
/// order as `place_models_between`.
pub fn placements_between(file: &VoxFile, time: f64) -> Vec<(Vec<i32>, Placed)> {
    let mut out = vec![];
    if file.nodes.is_empty() {
        for i in 0..file.models.len() {
            out.push((vec![-1 - i as i32], Placed { model: i, rotation: IDENTITY, translation: [0; 3], flags: 0 }));
        }
        return out;
    }
    #[allow(clippy::too_many_arguments)]
    fn visit(file: &VoxFile, id: i32, rot: Rot3, tr: [i32; 3], flags: u8, depth: u32, time: f64, path: &mut Vec<i32>, out: &mut Vec<(Vec<i32>, Placed)>) {
        let Some(node) = file.nodes.get(&id) else { return };
        if depth > 256 || node.attrs().get("_hidden").map(|v| v == "1").unwrap_or(false) {
            return;
        }
        match node {
            Node::Transform { child, layer, frames, .. } => {
                if file.hidden_layers.contains(layer) {
                    return;
                }
                let (r, t) = pose_between(frames, time);
                let tt = apply(&rot, t);
                if id != 0 {
                    path.push(id);
                }
                visit(file, *child, mul_rot(&rot, &r), [tr[0] + tt[0], tr[1] + tt[1], tr[2] + tt[2]], flags | node_flags(node.attrs()), depth + 1, time, path, out);
                if id != 0 {
                    path.pop();
                }
            }
            Node::Group { children, .. } => {
                for c in children {
                    visit(file, *c, rot, tr, flags, depth + 1, time, path, out);
                }
            }
            Node::Shape { attrs, models, .. } => {
                if let Some(m) = shape_model_at(attrs, models, time.floor() as i32) {
                    if m >= 0 && (m as usize) < file.models.len() {
                        out.push((path.clone(), Placed { model: m as usize, rotation: rot, translation: tr, flags }));
                    }
                }
            }
        }
    }
    visit(file, 0, IDENTITY, [0; 3], 0, 0, time, &mut vec![], &mut out);
    out
}

/// A model-local voxel position from a world cell (the inverse of transform_voxel).
pub fn to_local(file: &VoxFile, p: &Placed, w: [i32; 3]) -> [i32; 3] {
    let s = file.models[p.model].size;
    let c = rotation_cell_shift(&p.rotation);
    let d = [w[0] - p.translation[0] - c[0], w[1] - p.translation[1] - c[1], w[2] - p.translation[2] - c[2]];
    let r = &p.rotation;
    // Rotations are orthonormal, so the inverse is the transpose.
    let v = [0, 1, 2].map(|i| r[i] * d[0] + r[3 + i] * d[1] + r[6 + i] * d[2]);
    [v[0] + s[0] / 2, v[1] + s[1] / 2, v[2] + s[2] / 2]
}

/// The cell shift a rotation causes: MagicaVoxel rotates each voxel as a unit cube about the
/// pivot, so a world axis the rotation flips (its matrix row is negative) takes the cube's far
/// corner as its low corner: one cell less. That is floor(R * 0.5) per axis: 0 or -1.
pub fn rotation_cell_shift(r: &Rot3) -> [i32; 3] {
    [0, 1, 2].map(|i| if r[i * 3] + r[i * 3 + 1] + r[i * 3 + 2] < 0 { -1 } else { 0 })
}

/// Model voxel -> world cell: floor(R * (v + 0.5 - size / 2) + T), as MagicaVoxel places it.
pub fn transform_voxel(file: &VoxFile, p: &Placed, x: i32, y: i32, z: i32) -> [i32; 3] {
    let s = file.models[p.model].size;
    let w = apply(&p.rotation, [x - s[0] / 2, y - s[1] / 2, z - s[2] / 2]);
    let c = rotation_cell_shift(&p.rotation);
    [w[0] + p.translation[0] + c[0], w[1] + p.translation[1] + c[1], w[2] + p.translation[2] + c[2]]
}

pub fn bounds(file: &VoxFile, p: &Placed) -> ([i32; 3], [i32; 3]) {
    let s = file.models[p.model].size;
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for cx in [0, s[0] - 1] {
        for cy in [0, s[1] - 1] {
            for cz in [0, s[2] - 1] {
                let w = transform_voxel(file, p, cx, cy, cz);
                for i in 0..3 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
            }
        }
    }
    (lo, hi)
}

/// World bounds covering every frame of the animation, from the keyframes alone: positions
/// between keys are interpolated, so they stay between the keys' positions, and rotations hold
/// until the next key. Works node by node (keyframes × nodes rather than frames × objects), so
/// long animations with thousands of moving pieces don't slow loading down. When a group and
/// something inside it both move, the result can be a little larger than strictly needed.
pub fn animation_bounds(file: &VoxFile) -> Option<([i32; 3], [i32; 3])> {
    type B = Option<([i32; 3], [i32; 3])>;
    fn join(a: B, b: B) -> B {
        match (a, b) {
            (Some(a), Some(b)) => Some(([0, 1, 2].map(|i| a.0[i].min(b.0[i])), [0, 1, 2].map(|i| a.1[i].max(b.1[i])))),
            (a, None) => a,
            (None, b) => b,
        }
    }
    /// A box under a rotation and offset (exact for axis-aligned boxes).
    fn moved(b: ([i32; 3], [i32; 3]), r: &Rot3, t: [i32; 3]) -> ([i32; 3], [i32; 3]) {
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for k in 0..8 {
            let c = [if k & 1 == 0 { b.0[0] } else { b.1[0] }, if k & 2 == 0 { b.0[1] } else { b.1[1] }, if k & 4 == 0 { b.0[2] } else { b.1[2] }];
            let w = apply(r, c);
            for i in 0..3 {
                lo[i] = lo[i].min(w[i] + t[i]);
                hi[i] = hi[i].max(w[i] + t[i]);
            }
        }
        (lo, hi)
    }
    /// Bounds of a subtree in the coordinates of the node above it.
    fn sub(file: &VoxFile, id: i32, depth: u32, memo: &mut HashMap<i32, B>) -> B {
        if let Some(b) = memo.get(&id) {
            return *b;
        }
        let node = file.nodes.get(&id)?;
        if depth > 256 || node.attrs().get("_hidden").map(|v| v == "1").unwrap_or(false) {
            return None;
        }
        let b = match node {
            Node::Transform { child, layer, frames, .. } => {
                if file.hidden_layers.contains(layer) {
                    return None;
                }
                let inner = sub(file, *child, depth + 1, memo)?;
                frames.iter().fold(None, |acc, f| join(acc, Some(moved(inner, &f.rotation, f.translation))))
            }
            Node::Group { children, .. } => children.iter().fold(None, |acc, c| join(acc, sub(file, *c, depth + 1, memo))),
            Node::Shape { models, .. } => models.iter().fold(None, |acc, &(m, _)| {
                let Some(model) = file.models.get(m as usize).filter(|_| m >= 0) else { return acc };
                let s = model.size;
                // transform_voxel turns the cube of voxel v about the pivot s/2: track the box by
                // its corners (upper bound exclusive), which rotate exactly.
                join(acc, Some(([0, 1, 2].map(|i| -(s[i] / 2)), [0, 1, 2].map(|i| s[i] - s[i] / 2))))
            }),
        };
        memo.insert(id, b);
        b
    }
    if file.nodes.is_empty() {
        return file.models.iter().fold(None, |acc, m| join(acc, Some(([0, 1, 2].map(|i| -(m.size[i] / 2)), [0, 1, 2].map(|i| m.size[i] - 1 - m.size[i] / 2)))));
    }
    // Corner boxes back to inclusive cells.
    sub(file, 0, 0, &mut HashMap::new()).map(|(lo, hi)| (lo, hi.map(|v| v - 1)))
}

/// One grid for the whole animation; moving between frames only rewrites what moved.
pub struct SceneBaker {
    pub file: VoxFile,
    pub grid: Grid,
    placed: Vec<Placed>,
    /// The world bounds of each placement in `placed`, as they were when placed: what to clear
    /// when it moves or goes, even if its model has since changed size or been removed (undoing
    /// an added model drops it from the file).
    placed_bounds: Vec<([i32; 3], [i32; 3])>,
    pub time: i32,
    /// The moment the grid shows: `time`, or later in that frame (motion blur).
    moment: f64,
}

impl SceneBaker {
    pub fn new(file: VoxFile, time: i32) -> Result<Self, String> {
        let (lo, hi) = animation_bounds(&file).unwrap_or(([0; 3], [0; 3]));
        let dims = [0, 1, 2].map(|i| (hi[i] - lo[i] + 1) as usize);
        let placed = place_models(&file, time);
        let placed_bounds = placed.iter().map(|p| bounds(&file, p)).collect();
        let mut baker = SceneBaker { file, grid: Grid::new(lo, dims)?, placed, placed_bounds, time, moment: time as f64 };
        let all = baker.full_box();
        baker.rebuild(&[all]);
        Ok(baker)
    }

    /// Re-place what's inside `boxes` (grid cells) after models changed, e.g. a voxel edit.
    /// Returns the regions to upload to the GPU.
    pub fn refresh(&mut self, boxes: &[GridBox]) -> Vec<GridBox> {
        self.rebuild(boxes)
    }

    /// Grid cells (clamped) covering a world box.
    pub fn grid_box(&self, lo: [i32; 3], hi: [i32; 3]) -> Option<GridBox> {
        let g = &self.grid;
        let a = [0, 1, 2].map(|i| lo[i] - g.origin[i]);
        let b = [0, 1, 2].map(|i| hi[i] - g.origin[i]);
        if (0..3).any(|i| b[i] < 0 || a[i] >= g.dims[i] as i32) {
            return None;
        }
        Some(GridBox { min: a.map(|v| v.max(0) as usize), max: [0, 1, 2].map(|i| (b[i] as usize).min(g.dims[i] - 1)) })
    }

    /// Place everything again after the scene graph changed (objects moved, added, removed,
    /// shown or hidden). Returns the regions to upload, or None when something now lies outside
    /// the grid and the scene needs `rebuild_all`.
    pub fn reposition(&mut self) -> Option<Vec<GridBox>> {
        let next = place_models_between(&self.file, self.moment);
        let g = &self.grid;
        let hi = [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1);
        if next.iter().any(|p| {
            let (a, b) = bounds(&self.file, p);
            (0..3).any(|i| a[i] < g.origin[i] || b[i] > hi[i])
        }) {
            return None;
        }
        let to_grid = |(lo, hi): ([i32; 3], [i32; 3])| GridBox {
            min: [0, 1, 2].map(|i| (lo[i] - g.origin[i]).max(0) as usize),
            max: [0, 1, 2].map(|i| ((hi[i] - g.origin[i]) as usize).min(g.dims[i] - 1)),
        };
        let mut boxes = vec![];
        // Compare as multisets: anything placed before or after that isn't in both changed.
        let mut before: HashMap<(usize, Rot3, [i32; 3], u8), i32> = HashMap::new();
        for p in &self.placed {
            *before.entry((p.model, p.rotation, p.translation, p.flags)).or_default() += 1;
        }
        for p in &next {
            match before.get_mut(&(p.model, p.rotation, p.translation, p.flags)) {
                Some(n) if *n > 0 => *n -= 1,
                _ => boxes.push(to_grid(bounds(&self.file, p))),
            }
        }
        for (p, b) in self.placed.iter().zip(&self.placed_bounds) {
            if let Some(n) = before.get_mut(&(p.model, p.rotation, p.translation, p.flags)) {
                if *n > 0 {
                    *n -= 1;
                    boxes.push(to_grid(*b));
                }
            }
        }
        self.placed_bounds = next.iter().map(|p| bounds(&self.file, p)).collect();
        self.placed = next;
        if boxes.is_empty() {
            return Some(boxes);
        }
        Some(self.rebuild(&boxes))
    }

    /// Start over with a grid sized for the scene as it is now.
    pub fn rebuild_all(self) -> Result<SceneBaker, String> {
        let t = self.time;
        SceneBaker::new(self.file, t)
    }

    /// Which object each voxel of the grid is of, in the pool's order (512 a slot): 1 and up for the
    /// outermost objects in scene order (what a click selects with no group open), 0 for none. It
    /// takes as long as placing every voxel, so only outlines ask for it.
    pub fn object_ids(&self) -> Vec<u16> {
        let g = &self.grid;
        let mut out = vec![0u16; g.slots() * 512];
        let mut numbers: HashMap<i32, u16> = HashMap::new();
        for (path, p) in placements_between(&self.file, self.moment) {
            // (Past 65533 objects the numbers are used again: two that touch would have to be
            // exactly that far apart in the scene for the line between them to be missing.)
            let next = (numbers.len() % 65533) as u16 + 1;
            let id = *numbers.entry(path.first().copied().unwrap_or(0)).or_insert(next);
            for v in &self.file.models[p.model].voxels {
                let w = transform_voxel(&self.file, &p, v[0] as i32, v[1] as i32, v[2] as i32);
                let c = [0, 1, 2].map(|i| w[i] - g.origin[i]);
                if (0..3).any(|i| c[i] < 0 || c[i] as usize >= g.dims[i]) {
                    continue;
                }
                let c = c.map(|v| v as usize);
                let slot = g.map[(c[0] >> 3) + g.bdims[0] * ((c[1] >> 3) + g.bdims[1] * (c[2] >> 3))] as usize;
                if slot > 0 {
                    out[(slot - 1) * 512 + (c[0] & 7) + (c[1] & 7) * 8 + (c[2] & 7) * 64] = id;
                }
            }
        }
        out
    }

    /// The moment the grid shows (see `set_moment`).
    pub fn moment(&self) -> f64 {
        self.moment
    }

    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    fn full_box(&self) -> GridBox {
        let d = self.grid.dims;
        GridBox { min: [0; 3], max: [d[0] - 1, d[1] - 1, d[2] - 1] }
    }

    /// Move to `time`; returns the regions that changed.
    pub fn set_time(&mut self, time: i32) -> Vec<GridBox> {
        self.set_moment(time as f64)
    }

    /// `set_time` to a moment between two frames as well (motion blur). Only what stands on
    /// another voxel than before is baked again.
    pub fn set_moment(&mut self, moment: f64) -> Vec<GridBox> {
        if moment == self.moment {
            return vec![];
        }
        let next = place_models_between(&self.file, moment);
        let g = &self.grid;
        let to_grid = |(lo, hi): ([i32; 3], [i32; 3])| GridBox {
            min: [0, 1, 2].map(|i| (lo[i] - g.origin[i]).max(0) as usize),
            max: [0, 1, 2].map(|i| ((hi[i] - g.origin[i]) as usize).min(g.dims[i] - 1)),
        };
        let mut boxes = vec![];
        if next.len() != self.placed.len() {
            boxes.push(self.full_box());
        } else {
            for ((a, ab), b) in self.placed.iter().zip(&self.placed_bounds).zip(&next) {
                if a != b {
                    boxes.push(to_grid(*ab));
                    boxes.push(to_grid(bounds(&self.file, b)));
                }
            }
        }
        self.placed_bounds = next.iter().map(|p| bounds(&self.file, p)).collect();
        self.placed = next;
        self.time = moment.floor() as i32;
        self.moment = moment;
        if boxes.is_empty() {
            return boxes;
        }
        self.rebuild(&boxes)
    }

    /// Rebuild the 8×8×8 bricks the boxes touch: clear them, then place each model once,
    /// writing only the voxels that land in those bricks. Returns the regions to upload, one
    /// per run of changed bricks along x (or the whole grid when that's simpler).
    ///
    /// Each model is placed once however many pieces moved, so a frame where thousands of
    /// pieces move costs about the same as one where a few do.
    fn rebuild(&mut self, boxes: &[GridBox]) -> Vec<GridBox> {
        let bd = self.grid.bdims;
        let mut dirty = vec![0u64; (bd[0] * bd[1] * bd[2]).div_ceil(64)];
        let is_dirty = |d: &[u64], i: usize| d[i >> 6] & (1 << (i & 63)) != 0;
        let mut list = vec![];
        for b in boxes {
            for bz in b.min[2] >> 3..=b.max[2] >> 3 {
                for by in b.min[1] >> 3..=b.max[1] >> 3 {
                    for bx in b.min[0] >> 3..=b.max[0] >> 3 {
                        let i = bx + bd[0] * (by + bd[1] * bz);
                        if !is_dirty(&dirty, i) {
                            dirty[i >> 6] |= 1 << (i & 63);
                            list.push(i);
                        }
                    }
                }
            }
        }
        // Clear whole bricks (boxes are widened to bricks so neighbours stay consistent).
        let g = &mut self.grid;
        match (self.placed.iter().any(|p| p.flags != 0), g.flags.is_some()) {
            (true, false) => g.flags = Some(vec![0; g.counts.len() * 32]),
            (false, true) => g.flags = None,
            _ => {}
        }
        for &i in &list {
            let m = g.map[i];
            if m != 0 {
                let slot = (m - 1) as usize;
                g.voxel_count -= g.counts[slot] as usize;
                g.counts[slot] = 0;
                g.pool[slot * 512..(slot + 1) * 512].fill(0);
                if let Some(f) = &mut g.flags {
                    f[slot * 32..(slot + 1) * 32].fill(0);
                }
                g.map[i] = 0;
                g.free.push(slot as u32);
            }
        }
        let o = g.origin;
        let dims = g.dims;
        for p in &self.placed {
            let (lo, hi) = bounds(&self.file, p);
            let blo = [0, 1, 2].map(|i| ((lo[i] - o[i]).max(0) as usize) >> 3);
            let bhi = [0, 1, 2].map(|i| (((hi[i] - o[i]).max(0) as usize) >> 3).min(bd[i] - 1));
            let mut touches = false;
            'scan: for bz in blo[2]..=bhi[2] {
                for by in blo[1]..=bhi[1] {
                    for bx in blo[0]..=bhi[0] {
                        if is_dirty(&dirty, bx + bd[0] * (by + bd[1] * bz)) {
                            touches = true;
                            break 'scan;
                        }
                    }
                }
            }
            if !touches {
                continue;
            }
            for v in &self.file.models[p.model].voxels {
                let w = transform_voxel(&self.file, p, v[0] as i32, v[1] as i32, v[2] as i32);
                let (x, y, z) = (w[0] - o[0], w[1] - o[1], w[2] - o[2]);
                if x < 0 || y < 0 || z < 0 || x as usize >= dims[0] || y as usize >= dims[1] || z as usize >= dims[2] {
                    continue;
                }
                let (x, y, z) = (x as usize, y as usize, z as usize);
                if is_dirty(&dirty, (x >> 3) + bd[0] * ((y >> 3) + bd[1] * (z >> 3))) {
                    self.grid.put(x, y, z, v[3], p.flags);
                }
            }
        }
        // Upload regions: runs of consecutive dirty bricks along x.
        list.sort_unstable();
        if list.len() * 4 > bd[0] * bd[1] * bd[2] {
            return vec![self.full_box()];
        }
        let mut out: Vec<GridBox> = vec![];
        let mut run: Option<(usize, usize)> = None;
        let flush = |out: &mut Vec<GridBox>, (a, b): (usize, usize)| {
            let (bx0, by, bz) = (a % bd[0], (a / bd[0]) % bd[1], a / (bd[0] * bd[1]));
            let bx1 = bx0 + (b - a);
            out.push(GridBox { min: [bx0 * 8, by * 8, bz * 8], max: [(bx1 * 8 + 7).min(dims[0] - 1), (by * 8 + 7).min(dims[1] - 1), (bz * 8 + 7).min(dims[2] - 1)] });
        };
        for &i in &list {
            run = match run {
                Some((a, b)) if i == b + 1 && i % bd[0] != 0 => Some((a, i)),
                Some(r) => {
                    flush(&mut out, r);
                    Some((i, i))
                }
                None => Some((i, i)),
            };
        }
        if let Some(r) = run {
            flush(&mut out, r);
        }
        if out.len() > 8192 {
            return vec![self.full_box()];
        }
        out
    }
}

/// The lamp list (see `Grid::lamps`) of the lamps in `cells` (with their `powers`) at grid
/// height `cut` or above: with the ground on, the path tracer leaves out every voxel below the
/// ground (grid z `cut`), so those give no light. `cut` 0 keeps every lamp.
pub fn lamp_list(cells: &[[f32; 3]], powers: &[f32], cut: u32) -> Vec<f32> {
    let mut out = vec![0f32; 4];
    let mut total = 0f64;
    let mut kept = vec![];
    for (c, &p) in cells.iter().zip(powers) {
        if c[2] < cut as f32 {
            continue;
        }
        total += p as f64;
        kept.push(p);
        out.extend_from_slice(&[c[0], c[1], c[2], total as f32]);
    }
    let n = out.len() / 4 - 1;
    for e in out.chunks_mut(4).skip(1) {
        e[3] = (e[3] as f64 / total) as f32;
    }
    if n > 0 {
        let last = out.len() - 1;
        out[last] = 1.0;
    }
    out[0] = n as f32;
    out[1] = total as f32;
    add_lamp_tree(&mut out, &kept);
    out
}

/// A tree over the lamps of a lamp list, appended to it, so the tracer can pick lamps by how much
/// they could light a point rather than by power alone. With thousands of small lamps, power alone
/// rarely picks the few next to a surface, which then lights it in bright specks.
///
/// Each node is 3 entries: (box min cell, power), (box max cell, entry of the right child), (first
/// cell of the right child, split axis), with the left child right after it. The lamps of a node
/// are sorted by (cell[axis], cell[axis+1], cell[axis+2]) and split in half, so the tracer can find
/// the way down to a given lamp by comparing its cell with the split cell. A leaf (one lamp) has
/// axis -1 and its cell as the box. `out[2]` is the root's entry, left 0 when there are too many
/// lamps (then the tracer picks by power).
pub fn add_lamp_tree(out: &mut Vec<f32>, powers: &[f32]) {
    let n = out[0] as usize;
    if n == 0 || n > 1 << 20 || powers.len() != n {
        return;
    }
    let cells: Vec<[i32; 3]> = (1..=n).map(|e| [0, 1, 2].map(|a| out[e * 4 + a] as i32)).collect();
    let mut order: Vec<u32> = (0..n as u32).collect();
    let mut nodes: Vec<[f32; 12]> = Vec::with_capacity(2 * n);
    let start = out.len() / 4;
    build_lamp_node(&mut order, &cells, powers, &mut nodes, start);
    out.reserve(nodes.len() * 12);
    for nd in &nodes {
        out.extend_from_slice(nd);
    }
    out[2] = start as f32;
}

fn build_lamp_node(r: &mut [u32], cells: &[[i32; 3]], powers: &[f32], nodes: &mut Vec<[f32; 12]>, start: usize) -> usize {
    let me = nodes.len();
    nodes.push([0.0; 12]);
    let (mut lo, mut hi, mut power) = ([i32::MAX; 3], [i32::MIN; 3], 0f64);
    for &i in r.iter() {
        let c = cells[i as usize];
        for a in 0..3 {
            lo[a] = lo[a].min(c[a]);
            hi[a] = hi[a].max(c[a]);
        }
        power += powers[i as usize] as f64;
    }
    let (lo, hi) = (lo.map(|v| v as f32), hi.map(|v| v as f32));
    if r.len() == 1 {
        nodes[me] = [lo[0], lo[1], lo[2], power as f32, hi[0], hi[1], hi[2], 0.0, lo[0], lo[1], lo[2], -1.0];
        return start + me * 3;
    }
    let ext = [0, 1, 2].map(|a| hi[a] - lo[a]);
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] { 0 } else if ext[1] >= ext[2] { 1 } else { 2 };
    let key = |i: &u32| {
        let c = cells[*i as usize];
        (c[axis], c[(axis + 1) % 3], c[(axis + 2) % 3])
    };
    r.sort_unstable_by_key(key);
    let mid = r.len() / 2;
    let split = cells[r[mid] as usize].map(|v| v as f32);
    let (left, right) = r.split_at_mut(mid);
    build_lamp_node(left, cells, powers, nodes, start);
    let right_entry = build_lamp_node(right, cells, powers, nodes, start);
    nodes[me] = [lo[0], lo[1], lo[2], power as f32, hi[0], hi[1], hi[2], right_entry as f32, split[0], split[1], split[2], axis as f32];
    start + me * 3
}

#[cfg(test)]
mod tests {
    #[test]
    fn lamp_tree_reaches_every_lamp() {
        // A lamp list by hand: cells and powers, then the tree.
        let mut out = vec![0f32; 4];
        let mut powers = vec![];
        let mut total = 0f64;
        for z in (0..30).step_by(3) {
            for y in (0..30).step_by(7) {
                for x in (0..30).step_by(5) {
                    let p = 1.0 + ((x + y + z) % 4) as f32;
                    total += p as f64;
                    powers.push(p);
                    out.extend_from_slice(&[x as f32, y as f32, z as f32, total as f32]);
                }
            }
        }
        let n = powers.len();
        out[0] = n as f32;
        out[1] = total as f32;
        super::add_lamp_tree(&mut out, &powers);
        let root = out[2] as usize;
        assert_eq!(root, n + 1);
        assert!((out[root * 4 + 3] as f64 - total).abs() < 1e-3);
        // The shader's walk (lampPick): right when the cell sorts at or after the split cell.
        for e in 1..=n {
            let c = [out[e * 4], out[e * 4 + 1], out[e * 4 + 2]];
            let mut node = root;
            while out[(node + 2) * 4 + 3] >= 0.0 {
                let s = &out[(node + 2) * 4..(node + 2) * 4 + 3];
                let a = out[(node + 2) * 4 + 3] as usize;
                let key = |v: &[f32]| (v[a], v[(a + 1) % 3], v[(a + 2) % 3]);
                node = if key(&c) >= key(s) { out[(node + 1) * 4 + 3] as usize } else { node + 3 };
            }
            assert_eq!(&out[node * 4..node * 4 + 3], &c);
        }
        for node in (root..out.len() / 4).step_by(3) {
            if out[(node + 2) * 4 + 3] >= 0.0 {
                let (l, r) = (node + 3, out[(node + 1) * 4 + 3] as usize);
                assert!((out[node * 4 + 3] - out[l * 4 + 3] - out[r * 4 + 3]).abs() < 1e-3);
            }
        }
    }

    use super::*;

    fn load(name: &str) -> VoxFile {
        crate::vox::parse(&std::fs::read(format!("../test-scenes/{name}")).unwrap()).unwrap()
    }

    #[test]
    fn voxel_counts_match_the_typescript_renderer() {
        // Counts printed by `npm run render` for the same files.
        for (name, count) in [("01-diffuse.vox", 15264), ("02-materials.vox", 9040), ("03-rotations.vox", 2884), ("04-glass.vox", 10392), ("05-fog-media.vox", 12201)] {
            let b = SceneBaker::new(load(name), 0).unwrap();
            assert_eq!(b.grid.voxel_count, count, "{name}");
        }
    }

    /// The keyframe bounds hold every frame's voxels.
    #[test]
    fn animation_bounds_cover_every_frame() {
        let mut names: Vec<String> = ["01-diffuse.vox", "02-materials.vox", "03-rotations.vox", "04-glass.vox", "05-fog-media.vox"].iter().map(|n| format!("../test-scenes/{n}")).collect();
        for extra in ["../dist/simcity_v2.vox", "/tmp/bench/fall20k.vox"] {
            if std::path::Path::new(extra).exists() {
                names.push(extra.into());
            }
        }
        for name in names {
            let file = crate::vox::parse(&std::fs::read(&name).unwrap()).unwrap();
            let (lo, hi) = animation_bounds(&file).unwrap();
            let (mut elo, mut ehi) = ([i32::MAX; 3], [i32::MIN; 3]);
            for t in 0..=animation_length(&file) {
                for p in place_models(&file, t) {
                    let (a, b) = bounds(&file, &p);
                    for i in 0..3 {
                        elo[i] = elo[i].min(a[i]);
                        ehi[i] = ehi[i].max(b[i]);
                    }
                }
            }
            for i in 0..3 {
                assert!(lo[i] <= elo[i] && hi[i] >= ehi[i], "{name}: {lo:?}..{hi:?} doesn't cover {elo:?}..{ehi:?}");
            }
            // Flat scenes come out exactly the same.
            if !name.contains("simcity") {
                assert_eq!((lo, hi), (elo, ehi), "{name}");
            }
        }
    }

    #[test]
    fn stepping_frames_matches_a_fresh_build() {
        let Some(bytes) = ["/home/claude/vox-in/simcity_v2.vox", "../dist/simcity_v2.vox"].iter().find_map(|p| std::fs::read(p).ok()) else { return };
        let mut b = SceneBaker::new(crate::vox::parse(&bytes).unwrap(), 0).unwrap();
        for t in [3, 15, 29, 0] {
            b.set_time(t);
            let fresh = SceneBaker::new(crate::vox::parse(&bytes).unwrap(), t).unwrap();
            assert!(b.grid.to_dense() == fresh.grid.to_dense(), "frame {t}");
            assert_eq!(b.grid.voxel_count, fresh.grid.voxel_count);
        }
    }
}

/// Same as fluxScale in pathtrace.wgsl.ts: a lamp's brightness per unit of _emit by its Power.
pub fn flux_scale(flux: f32) -> f32 {
    const T: [f32; 5] = [0.556, 1.362, 2.337, 3.342, 4.342];
    let f = flux.clamp(0.0, 4.0);
    let i = (f as usize).min(3);
    10f32.powf(T[i] + (T[i + 1] - T[i]) * (f - i as f32))
}
