//! The world view's objects as boxes (MagicaVoxel's object frames): picking an object by its box
//! grown by a voxel, the selected model's box and centre axes, and where a new model goes. Plain
//! functions, so they can be tested without a window; view.rs, edit.rs and app.rs use them.

use magic_prism::scene::{apply, mul_rot, pose_at, Placed};
use magic_prism::vox::{Node, Rot3, VoxFile, IDENTITY};

/// How far a ray travels inside a world box [lo, hi] (continuous corners): where it enters and
/// leaves, both at or in front of the origin. None when it misses or the box is behind.
pub fn ray_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if o[i] < lo[i] || o[i] > hi[i] {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo[i] - o[i]) / d[i], (hi[i] - o[i]) / d[i]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    (t0 <= t1).then_some((t0, t1))
}

/// An object's box for picking: its cells [lo, hi] (inclusive) grown by one voxel on every side,
/// as continuous corners.
pub fn grown_box(lo: [i32; 3], hi: [i32; 3]) -> ([f64; 3], [f64; 3]) {
    (lo.map(|v| v as f64 - 1.0), hi.map(|v| v as f64 + 2.0))
}

/// Which object a click picks, from what the ray met:
/// - `solid`: the first solid voxel it hit, as (the object at this level it belongs to, or None
///   for a voxel outside the open group; how far along the ray);
/// - `boxes`: every object at this level whose grown box it passes through, as (object, enter,
///   leave).
///
/// The solid voxel's object wins, unless the ray went right through another object's box before
/// reaching that voxel (it was over that object's empty space or its margin): then the nearest
/// such box wins. With no solid voxel, the nearest box the ray enters wins. So an empty or sparse
/// model is picked anywhere in its box, a click just off a model's edge doesn't fall through to
/// the model behind, and a small model inside a big one's box is still picked by its voxels.
pub fn pick(solid: Option<(Option<i32>, f64)>, boxes: &[(i32, f64, f64)]) -> Option<i32> {
    let nearest = |limit: f64, skip: Option<i32>| boxes.iter().filter(|b| Some(b.0) != skip && b.2 < limit).min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0))).map(|b| b.0);
    match solid {
        Some((owner, t)) => nearest(t, owner).or(owner),
        None => nearest(f64::INFINITY, None),
    }
}

/// Where a model sits in the world at `time`: the object at the end of `path` (transform node
/// ids, outermost first), with every transform above it. None for a group, a hidden object, or an
/// object with no model at this frame. Walks only the path, not the scene.
pub fn model_placement(file: &VoxFile, path: &[i32], time: i32) -> Option<Placed> {
    let &node = path.last()?;
    let (mut rot, mut tr): (Rot3, [i32; 3]) = (IDENTITY, [0; 3]);
    for id in std::iter::once(0).chain(path.iter().copied()) {
        let Some(Node::Transform { frames, attrs, layer, .. }) = file.nodes.get(&id) else { continue };
        if attrs.get("_hidden").is_some_and(|v| v == "1") || (id != 0 && file.hidden_layers.contains(layer)) {
            return None;
        }
        let (r, t) = pose_at(frames, time);
        let tt = apply(&rot, t);
        tr = [tr[0] + tt[0], tr[1] + tt[1], tr[2] + tt[2]];
        rot = mul_rot(&rot, &r);
    }
    let model = crate::objects::voxel_model_at(file, node, time)?;
    (model < file.models.len()).then_some(Placed { model, rotation: rot, translation: tr })
}

/// One edge of an object's box: its two world ends, and for the three edges from the box's first
/// corner which of the object's axes it runs along (0 X, 1 Y, 2 Z).
pub type Edge = ([f64; 3], [f64; 3], Option<usize>);

/// The 12 edges of a box with its first corner at `origin` and sides `axes` (each a full side as
/// a world vector). The three edges from `origin` come first, in axis order.
pub fn box_edges(origin: [f64; 3], axes: [[f64; 3]; 3]) -> [Edge; 12] {
    let corner = |bits: usize| [0, 1, 2].map(|j| origin[j] + (0..3).filter(|i| bits & (1 << i) != 0).map(|i| axes[i][j]).sum::<f64>());
    let mut out = [([0.0; 3], [0.0; 3], None); 12];
    let mut k = 3;
    for bits in 0..8usize {
        for i in 0..3 {
            if bits & (1 << i) == 0 {
                let e = (corner(bits), corner(bits | (1 << i)), (bits == 0).then_some(i));
                if bits == 0 {
                    out[i] = e;
                } else {
                    out[k] = e;
                    k += 1;
                }
            }
        }
    }
    out
}

/// A placed model's box along its own axes: its first corner (the model's voxel 0, 0, 0 corner)
/// in the world and its three sides as world vectors (model X, Y, Z), following its rotation.
/// Matches transform_voxel: model point m goes to R (m - size / 2) + T.
pub fn model_frame(rotation: &Rot3, translation: [i32; 3], size: [i32; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let half = size.map(|v| -(v / 2));
    let o = apply(rotation, half);
    let origin = [0, 1, 2].map(|j| (o[j] + translation[j]) as f64);
    let axes = [0, 1, 2].map(|i| {
        let mut e = [0; 3];
        e[i] = size[i];
        apply(rotation, e).map(|v| v as f64)
    });
    (origin, axes)
}

/// The selected object's X, Y and Z axes (MagicaVoxel's): one line per side of the box with its
/// first corner at `origin` and sides `axes`, through the box's centre, from the middle of one
/// face to the middle of the opposite one (half the side either way), as (negative end, positive
/// end). In the object's axis order, so a rotated model's axes turn with it.
pub fn centre_axes(origin: [f64; 3], axes: [[f64; 3]; 3]) -> [([f64; 3], [f64; 3]); 3] {
    let centre = [0, 1, 2].map(|j| origin[j] + (axes[0][j] + axes[1][j] + axes[2][j]) / 2.0);
    [0, 1, 2].map(|i| ([0, 1, 2].map(|j| centre[j] - axes[i][j] / 2.0), [0, 1, 2].map(|j| centre[j] + axes[i][j] / 2.0)))
}

/// The world axis a side vector runs along (0 X, 1 Y, 2 Z).
pub fn world_axis(v: [f64; 3]) -> usize {
    (0..3).max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs())).unwrap_or(0)
}

/// An inclusive cell box as a frame: first corner at `lo`, world-aligned sides.
pub fn cells_frame(lo: [i32; 3], hi: [i32; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let s = [0, 1, 2].map(|i| (hi[i] - lo[i] + 1) as f64);
    (lo.map(|v| v as f64), [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]]])
}

/// The cells a new model of `size` covers when add_model puts it at `at` (x, y its middle, z its
/// floor).
pub fn new_model_box(at: [i32; 3], size: [i32; 3]) -> ([i32; 3], [i32; 3]) {
    let lo = [at[0] - size[0] / 2, at[1] - size[1] / 2, at[2]];
    (lo, [0, 1, 2].map(|i| lo[i] + size[i] - 1))
}

/// Where the middle of the view meets the ground at height `ground`: the point a new model goes
/// to. None when the view looks level or up, or meets the ground very far away.
pub fn view_on_ground(position: [f64; 3], forward: [f64; 3], ground: f64) -> Option<[f64; 2]> {
    if forward[2] > -1e-3 {
        return None;
    }
    let t = (ground - position[2]) / forward[2];
    (t > 0.0 && t < 4096.0).then(|| [position[0] + forward[0] * t, position[1] + forward[1] * t])
}

/// Where a new model of `size` goes (as add_model's `at`: x, y its middle, z its floor): resting
/// on the ground at `spot` (where the middle of the view meets the ground, else the camera's
/// target), or, if its box there would overlap one of the `taken` boxes (inclusive cells), at
/// the nearest place beside them that is free, a voxel apart. Deterministic: the nearest
/// candidate wins, ties in a fixed order. This is the one place that decides it.
pub fn new_model_spot(spot: [f64; 2], ground: i32, size: [i32; 3], taken: &[([i32; 3], [i32; 3])]) -> [i32; 3] {
    let start = [spot[0].round() as i32, spot[1].round() as i32, ground];
    let overlaps = |at: [i32; 3]| -> Vec<usize> {
        let (lo, hi) = new_model_box(at, size);
        taken.iter().enumerate().filter(|(_, (a, b))| (0..3).all(|i| lo[i] <= b[i] && hi[i] >= a[i])).map(|(k, _)| k).collect()
    };
    let dist = |at: &[i32; 3]| (at[0] - start[0]).pow(2) as i64 + (at[1] - start[1]).pow(2) as i64;
    let mut open = vec![start];
    let mut seen = std::collections::HashSet::from([start]);
    for _ in 0..4096 {
        // The nearest candidate not yet tried (ties: lowest x, then y).
        let Some(k) = (0..open.len()).min_by_key(|&k| (dist(&open[k]), open[k][0], open[k][1])) else { break };
        let at = open.swap_remove(k);
        let hit = overlaps(at);
        if hit.is_empty() {
            return at;
        }
        // Beside each box it overlaps: left, right, in front, behind, a voxel apart.
        for b in hit {
            let (a, z) = taken[b];
            let (lo_off, hi_off) = ([0, 1].map(|i| size[i] / 2), [0, 1].map(|i| size[i] - 1 - size[i] / 2));
            for next in [
                [a[0] - 2 - hi_off[0], at[1], ground],
                [z[0] + 2 + lo_off[0], at[1], ground],
                [at[0], a[1] - 2 - hi_off[1], ground],
                [at[0], z[1] + 2 + lo_off[1], ground],
            ] {
                if seen.insert(next) {
                    open.push(next);
                }
            }
        }
    }
    start
}

/// What the Model view shader leaves out or adds, from the view switches (preview.wgsl `F.lo.w`):
/// 1 no grid, 2 no ground, 4 no voxel edges, 8 sun shadows, 16 only the edited model (Background
/// off, which only means anything while editing a model).
pub fn model_view_bits(s: &magic_prism::settings::Snapshot, editing: bool) -> u32 {
    let mut bits = [("view.grid", 1), ("view.ground", 2), ("view.edges", 4)].iter().filter(|(k, _)| !s.boolean(k, true)).fold(0, |a, (_, b)| a | b);
    if s.boolean("view.shadows", false) {
        bits |= 8;
    }
    if editing && !s.boolean("view.background", true) {
        bits |= 16;
    }
    bits
}

/// Whether the other objects' faint boxes are drawn: with Frame on, and while editing only if
/// the other objects are shown (Background).
pub fn frames_shown(s: &magic_prism::settings::Snapshot, editing: bool) -> bool {
    s.boolean("view.frame", true) && (!editing || s.boolean("view.background", true))
}

impl crate::app::MirrorApp {
    /// Where the New model buttons put a model of `size` (add_model's `at`): see
    /// `new_model_spot`. The ground is the Model view's (the scene's lowest z; 0 in a new scene).
    pub fn new_model_place(&self, size: [i32; 3]) -> [i32; 3] {
        let ground = self.ground();
        let t = self.settings.vec("cam.target", [0.0; 3]);
        let cam = magic_prism::settings::frame(&self.settings, ground).camera;
        let spot = view_on_ground(cam.position, cam.forward, ground).unwrap_or([t[0], t[1]]);
        let taken: Vec<([i32; 3], [i32; 3])> = match &self.scene {
            Some(s) => magic_prism::scene::placements(&s.baker.file, self.time).iter().map(|(_, p)| magic_prism::scene::bounds(&s.baker.file, p)).collect(),
            None => vec![],
        };
        new_model_spot(spot, ground as i32, size, &taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Editor;
    use magic_prism::scene::{bounds, transform_voxel, SceneBaker};
    use magic_prism::vox;

    fn empty() -> VoxFile {
        vox::parse(&magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene::default())).unwrap()
    }

    /// Background off hides the other objects (and their boxes) only while a model is edited;
    /// Shadows and the old switches go to the shader as before.
    #[test]
    fn background_hides_other_models_only_while_editing() {
        let mut s = crate::schema::defaults();
        assert_eq!((model_view_bits(&s, false), model_view_bits(&s, true)), (0, 0), "defaults draw everything, no shadows");
        assert!(frames_shown(&s, false) && frames_shown(&s, true));
        s.set("view.background", serde_json::json!(false));
        assert_eq!(model_view_bits(&s, false), 0, "no effect in the world view");
        assert_eq!(model_view_bits(&s, true), 16);
        assert!(frames_shown(&s, false), "the world view still shows every box");
        assert!(!frames_shown(&s, true), "while editing, the hidden objects' boxes go too");
        s.set("view.frame", serde_json::json!(false));
        s.set("view.background", serde_json::json!(true));
        assert!(!frames_shown(&s, false) && !frames_shown(&s, true));
        s.set("view.shadows", serde_json::json!(true));
        s.set("view.grid", serde_json::json!(false));
        s.set("view.edges", serde_json::json!(false));
        assert_eq!(model_view_bits(&s, false), 1 | 4 | 8);
    }

    #[test]
    fn a_solid_voxel_beats_a_box_it_is_inside() {
        // A small model's voxel (t 12) inside a big sparse model's box (entered at 5, left at 40).
        assert_eq!(pick(Some((Some(2), 12.0)), &[(7, 5.0, 40.0), (2, 11.0, 15.0)]), Some(2));
        // The same with nothing else: the voxel's object.
        assert_eq!(pick(Some((Some(2), 12.0)), &[(2, 11.0, 15.0)]), Some(2));
    }

    #[test]
    fn a_box_passed_right_through_before_a_voxel_wins() {
        // Just off model 4's edge (through its margin, out again at 9), then a voxel of model 2
        // behind it: model 4, not the one behind.
        assert_eq!(pick(Some((Some(2), 30.0)), &[(4, 8.0, 9.0), (2, 29.0, 35.0)]), Some(4));
    }

    #[test]
    fn an_empty_model_is_picked_by_its_box() {
        assert_eq!(pick(None, &[(5, 10.0, 26.0)]), Some(5));
        assert_eq!(pick(None, &[]), None);
    }

    #[test]
    fn the_nearest_box_wins() {
        assert_eq!(pick(None, &[(5, 10.0, 26.0), (6, 3.0, 8.0), (8, 4.0, 30.0)]), Some(6));
        // A tie goes to the lower id, so the pick never flickers.
        assert_eq!(pick(None, &[(9, 3.0, 8.0), (6, 3.0, 8.0)]), Some(6));
    }

    #[test]
    fn a_voxel_outside_the_open_group_blocks_boxes_behind_it() {
        assert_eq!(pick(Some((None, 10.0)), &[(3, 20.0, 30.0)]), None);
        assert_eq!(pick(Some((None, 10.0)), &[(3, 2.0, 4.0)]), Some(3));
    }

    /// The editor's pick in a real scene: an empty model is picked anywhere in its grown box, a
    /// solid one still by its voxels, hidden ones never.
    #[test]
    fn picking_objects_by_their_boxes_in_a_scene() {
        let mut file = empty();
        // An empty 10-cube at x 0..9, and a solid 4-cube at x 40..43.
        let empty_model = crate::objects::add_model(&mut file, &[], [10, 10, 10], [5, 5, 0], 0).unwrap();
        let solid = crate::objects::add_model(&mut file, &[], [4, 4, 4], [42, 2, 0], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..4u8).flat_map(|x| (0..4u8).flat_map(move |y| (0..4u8).map(move |z| [x, y, z, 1]))).collect();
        let baker = SceneBaker::new(file, 0).unwrap();
        let ed = Editor::new();
        let down = [0.0, 0.0, -1.0];
        // Straight down through the empty model's middle, and through the margin just outside it.
        assert_eq!(ed.pick_object(&baker, [5.5, 5.5, 50.0], down), Some(empty_model));
        assert_eq!(ed.pick_object(&baker, [-0.5, 5.5, 50.0], down), Some(empty_model), "the voxel of margin round its box");
        assert_eq!(ed.pick_object(&baker, [-1.5, 5.5, 50.0], down), None, "two voxels off is a miss");
        // The solid one by a voxel, and by its margin.
        assert_eq!(ed.pick_object(&baker, [41.5, 1.5, 50.0], down), Some(solid));
        assert_eq!(ed.pick_object(&baker, [44.5, 1.5, 50.0], down), Some(solid));
        // Along x from the far side: through the solid model first.
        assert_eq!(ed.pick_object(&baker, [100.0, 1.5, 1.5], [-1.0, 0.0, 0.0]), Some(solid));
        // A hidden model can't be picked, by voxels or box.
        let mut file = baker.file.clone();
        crate::objects::set_hidden(&mut file, empty_model, true);
        let baker = SceneBaker::new(file, 0).unwrap();
        assert_eq!(ed.pick_object(&baker, [5.5, 5.5, 50.0], down), None);
    }

    #[test]
    fn box_edges_start_with_the_axes() {
        let e = box_edges([1.0, 2.0, 3.0], [[4.0, 0.0, 0.0], [0.0, 5.0, 0.0], [0.0, 0.0, 6.0]]);
        assert_eq!(e[0], ([1.0, 2.0, 3.0], [5.0, 2.0, 3.0], Some(0)));
        assert_eq!(e[1], ([1.0, 2.0, 3.0], [1.0, 7.0, 3.0], Some(1)));
        assert_eq!(e[2], ([1.0, 2.0, 3.0], [1.0, 2.0, 9.0], Some(2)));
        assert!(e[3..].iter().all(|x| x.2.is_none()));
        // Every edge is one side long, and every corner has three edges.
        for x in e {
            let len: f64 = (0..3).map(|j| (x.1[j] - x.0[j]).abs()).sum();
            assert!([4.0, 5.0, 6.0].contains(&len));
        }
        let mut count = std::collections::HashMap::new();
        for x in e {
            for c in [x.0, x.1] {
                *count.entry(c.map(|v| v as i64)).or_insert(0) += 1;
            }
        }
        assert_eq!(count.len(), 8);
        assert!(count.values().all(|&n| n == 3));
    }

    /// A model turned a quarter about Z: its X edge runs along world +Y and its Y edge along
    /// world -X, each the model's length on that side, from the corner where its voxel 0, 0, 0
    /// lies; the box covers exactly the cells its voxels land in.
    #[test]
    fn axis_edges_follow_a_rotated_model() {
        let mut file = empty();
        let node = crate::objects::add_model(&mut file, &[], [6, 4, 2], [10, 20, 0], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = vec![[0, 0, 0, 1], [5, 3, 1, 2]];
        // Quarter turn about Z: x -> y, y -> -x.
        let quarter: Rot3 = [0, -1, 0, 1, 0, 0, 0, 0, 1];
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            frames[0].rotation = quarter;
        }
        let p = model_placement(&file, &[node], 0).unwrap();
        assert_eq!(p.rotation, quarter);
        let (o, axes) = model_frame(&p.rotation, p.translation, file.models[m].size);
        assert_eq!(axes, [[0.0, 6.0, 0.0], [-4.0, 0.0, 0.0], [0.0, 0.0, 2.0]]);
        assert_eq!((world_axis(axes[0]), world_axis(axes[1]), world_axis(axes[2])), (1, 0, 2));
        let e = box_edges(o, axes);
        // Voxel 0,0,0 is the cell just inside the first corner; voxel 5,3,1 the far one.
        let first = transform_voxel(&file, &p, 0, 0, 0);
        let far = transform_voxel(&file, &p, 5, 3, 1);
        let inside = |c: [i32; 3], corner: [f64; 3]| (0..3).all(|j| (c[j] as f64 - corner[j]).abs() <= 1.0 && ((c[j] as f64 + 0.5) - corner[j]).abs() < 1.0);
        assert!(inside(first, o), "{first:?} next to {o:?}");
        let opposite = [0, 1, 2].map(|j| o[j] + axes[0][j] + axes[1][j] + axes[2][j]);
        assert!(inside(far, opposite), "{far:?} next to {opposite:?}");
        // The edges' corners are the box the scene uses for this model.
        let (lo, hi) = bounds(&file, &p);
        let xs: Vec<[f64; 3]> = e.iter().flat_map(|x| [x.0, x.1]).collect();
        for j in 0..3 {
            assert_eq!(xs.iter().map(|c| c[j]).fold(f64::MAX, f64::min), lo[j] as f64);
            assert_eq!(xs.iter().map(|c| c[j]).fold(f64::MIN, f64::max), hi[j] as f64 + 1.0);
        }
        assert_eq!(e[0], (o, [o[0], o[1] + 6.0, o[2]], Some(0)));
        assert_eq!(e[1], (o, [o[0] - 4.0, o[1], o[2]], Some(1)));
    }

    /// The selected model's axes pass through the middle of its box along its own (turned) axes,
    /// each from face to face: a model turned a quarter about Z has its X axis along world Y,
    /// the model's full length, half of it either side of the centre.
    #[test]
    fn centre_axes_of_a_rotated_model() {
        let mut file = empty();
        let node = crate::objects::add_model(&mut file, &[], [6, 4, 2], [10, 20, 0], 0).unwrap();
        let quarter: Rot3 = [0, -1, 0, 1, 0, 0, 0, 0, 1];
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            frames[0].rotation = quarter;
        }
        let p = model_placement(&file, &[node], 0).unwrap();
        let m = p.model;
        let (o, axes) = model_frame(&p.rotation, p.translation, file.models[m].size);
        let lines = centre_axes(o, axes);
        // The box's centre, from the scene's own box for this model.
        let (lo, hi) = bounds(&file, &p);
        let centre = [0, 1, 2].map(|j| (lo[j] as f64 + hi[j] as f64 + 1.0) / 2.0);
        for (k, (a, b)) in lines.iter().enumerate() {
            let mid = [0, 1, 2].map(|j| (a[j] + b[j]) / 2.0);
            assert_eq!(mid, centre, "axis {k} through the centre");
            assert_eq!([0, 1, 2].map(|j| b[j] - a[j]), axes[k], "axis {k} spans the model's whole side, plus end last");
        }
        // Model X (6 long) runs along world +Y, model Y (4 long) along world -X, Z stays up.
        assert_eq!(lines[0], ([centre[0], centre[1] - 3.0, centre[2]], [centre[0], centre[1] + 3.0, centre[2]]));
        assert_eq!(lines[1], ([centre[0] + 2.0, centre[1], centre[2]], [centre[0] - 2.0, centre[1], centre[2]]));
        assert_eq!(lines[2], ([centre[0], centre[1], centre[2] - 1.0], [centre[0], centre[1], centre[2] + 1.0]));
        // Every end is the middle of a face of the box.
        for (a, b) in lines {
            for e in [a, b] {
                let on_face = (0..3).filter(|&j| e[j] == lo[j] as f64 || e[j] == hi[j] as f64 + 1.0).count();
                assert_eq!(on_face, 1, "{e:?}");
            }
        }
        // A model at Position 0, 0 with an even size is centred on the world's 0, 0 (where the
        // origin lines cross); an odd size puts the centre half a voxel off, as in MagicaVoxel.
        let even = crate::objects::add_model(&mut file, &[], [8, 6, 4], [0, 0, 0], 0).unwrap();
        let odd = crate::objects::add_model(&mut file, &[], [7, 5, 4], [0, 0, 0], 0).unwrap();
        for (n, want) in [(even, [0.0, 0.0]), (odd, [0.5, 0.5])] {
            if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&n) {
                frames[0].translation = [0, 0, frames[0].translation[2]];
            }
            assert_eq!(crate::selection::world_position(&file, &[n], 0).map(|p| [p[0], p[1]]), Some([0, 0]));
            let p = model_placement(&file, &[n], 0).unwrap();
            let (o, axes) = model_frame(&p.rotation, p.translation, file.models[p.model].size);
            let (a, b) = centre_axes(o, axes)[2];
            assert_eq!([a[0], a[1]], want);
            assert_eq!([b[0], b[1]], want);
        }
    }

    /// Showing the origin lines and the selected model's axes changes nothing that is saved:
    /// Grid is a view switch outside the scene's settings, and selecting a model and working out
    /// its axes leaves the scene as it was.
    #[test]
    fn origin_lines_and_axes_never_mark_the_scene_unsaved() {
        let mut s = crate::schema::defaults();
        let look = magic_prism::vox_settings::settings_fingerprint(&s);
        assert_eq!(model_view_bits(&s, false) & 1, 0, "Grid on: the shader draws the grid and the origin lines");
        s.set("view.grid", serde_json::json!(false));
        assert_eq!(model_view_bits(&s, false) & 1, 1, "Grid off: neither");
        assert_eq!(model_view_bits(&s, true) & 1, 1, "the same while editing");
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&s), look);
        let mut file = empty();
        let node = crate::objects::add_model(&mut file, &[], [6, 4, 2], [10, 20, 0], 0).unwrap();
        let baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.select_only(Some(node));
        let p = model_placement(&baker.file, &[node], 0).unwrap();
        let (o, axes) = model_frame(&p.rotation, p.translation, baker.file.models[p.model].size);
        let _ = (centre_axes(o, axes), box_edges(o, axes));
        assert!(ed.changed_models.is_empty() && !ed.changed_graph);
    }

    /// The edges follow the frame's pose: a model keyed to move between frames 0 and 10 has its
    /// box where it is at frame 5.
    #[test]
    fn axis_edges_follow_the_animation() {
        let mut file = empty();
        let node = crate::objects::add_model(&mut file, &[], [4, 4, 4], [0, 0, 0], 0).unwrap();
        let mut start = None;
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            let mut a = frames[0].clone();
            a.frame = Some(0);
            let mut b = a.clone();
            b.frame = Some(10);
            b.translation[0] += 20;
            start = Some(a.translation);
            *frames = vec![a, b];
        }
        let p0 = model_placement(&file, &[node], 0).unwrap();
        let p5 = model_placement(&file, &[node], 5).unwrap();
        assert_eq!(p0.translation, start.unwrap());
        assert_eq!(p5.translation[0], p0.translation[0] + 10);
        let (o0, _) = model_frame(&p0.rotation, p0.translation, [4, 4, 4]);
        let (o5, _) = model_frame(&p5.rotation, p5.translation, [4, 4, 4]);
        assert_eq!(o5[0] - o0[0], 10.0);
        // A hidden one has no box to draw.
        crate::objects::set_hidden(&mut file, node, true);
        assert!(model_placement(&file, &[node], 0).is_none());
    }

    #[test]
    fn a_new_model_stands_on_the_ground_where_the_view_looks() {
        assert_eq!(new_model_spot([10.4, -3.6], 0, [8, 8, 8], &[]), [10, -4, 0]);
        let (lo, hi) = new_model_box([10, -4, 0], [8, 8, 8]);
        assert_eq!((lo, hi), ([6, -8, 0], [13, -1, 7]));
        // Looking down at 45°, from 20 up: 20 along.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let at = view_on_ground([0.0, 0.0, 20.0], [s, 0.0, -s], 0.0).unwrap();
        assert!((at[0] - 20.0).abs() < 1e-9 && at[1].abs() < 1e-9);
        // Level or up: nowhere (the camera's target is used instead).
        assert_eq!(view_on_ground([0.0, 0.0, 20.0], [1.0, 0.0, 0.0], 0.0), None);
        assert_eq!(view_on_ground([0.0, 0.0, 20.0], [0.0, 0.6, 0.8], 0.0), None);
    }

    /// The New model buttons' sequence (MirrorApp::new_model): placed by new_model_spot, added
    /// with undo (with_graph), selected, and opened for editing; all one undo step.
    #[test]
    fn a_new_model_is_selected_and_edited_in_one_undo_step() {
        let mut baker = SceneBaker::new(vox::parse(&magic_prism::vox_write::new_scene()).unwrap(), 0).unwrap();
        let mut ed = Editor::new();
        ed.record_selection();
        let before = ed.undo_len();
        let ground = baker.grid.origin[2];
        let taken: Vec<_> = magic_prism::scene::placements(&baker.file, 0).iter().map(|(_, p)| bounds(&baker.file, p)).collect();
        let size = [10, 10, 10];
        // Looking at the middle of the new scene's 40-cube: it goes beside it.
        let at = new_model_spot([0.0, 0.0], ground, size, &taken);
        let snap = ed.snapshot(&baker.file);
        let n = crate::objects::add_model(&mut baker.file, &[], size, at, 0).unwrap();
        ed.commit_graph(snap, &baker.file);
        ed.select_only(Some(n));
        if baker.reposition().is_none() {
            baker = baker.rebuild_all().unwrap();
        }
        ed.enter(&baker, n);
        ed.record_selection();
        assert_eq!(ed.undo_len(), before + 1, "one step");
        assert_eq!(ed.selected, Some(n));
        assert_eq!(ed.editing.as_ref().map(|e| e.node), Some(n));
        let (lo, hi) = magic_prism::scene::node_bounds(&baker.file, 0)[&n];
        assert_eq!(lo[2], ground, "resting on the ground");
        assert_eq!((lo, hi), new_model_box(at, size));
        for t in &taken {
            assert!((0..3).any(|i| lo[i] > t.1[i] || hi[i] < t.0[i]), "overlaps {t:?}");
        }
        // One undo takes it away again, and editing with it.
        ed.undo(&mut baker);
        assert!(ed.editing.is_none());
        assert!(!crate::objects::children_at(&baker.file, &[]).contains(&n));
    }

    #[test]
    fn a_new_model_moves_beside_what_is_there() {
        let size = [8, 8, 8];
        let taken = [([-10, -10, 0], [9, 9, 19])];
        let at = new_model_spot([0.0, 0.0], 0, size, &taken);
        let (lo, hi) = new_model_box(at, size);
        assert!((0..3).any(|i| lo[i] > taken[0].1[i] || hi[i] < taken[0].0[i]), "no overlap: {lo:?} {hi:?}");
        // Right beside it, a voxel apart, on the nearest side (all four are as near: the fixed
        // order picks the lowest x).
        assert_eq!(hi[0], -12);
        assert_eq!(lo[2], 0);
        // With the left side taken too, the next nearest free side.
        let taken2 = [taken[0], ([-40, -10, 0], [-11, 9, 19])];
        let at2 = new_model_spot([0.0, 0.0], 0, size, &taken2);
        let (lo2, hi2) = new_model_box(at2, size);
        for t in &taken2 {
            assert!((0..3).any(|i| lo2[i] > t.1[i] || hi2[i] < t.0[i]));
        }
        assert!((at2[0] - 0).abs() + (at2[1] - 0).abs() <= 16, "{at2:?}");
        // Same input, same answer.
        assert_eq!(new_model_spot([0.0, 0.0], 0, size, &taken2), at2);
        // Something high above doesn't count.
        assert_eq!(new_model_spot([0.0, 0.0], 0, size, &[([-10, -10, 50], [9, 9, 60])]), [0, 0, 0]);
    }
}
