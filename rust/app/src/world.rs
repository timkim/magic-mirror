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
/// The voxel under the pointer always wins: a ray that hits a voxel picks that voxel's object
/// (or nothing, for a voxel outside the open group), whatever boxes it passed through first, so
/// in a crowded scene a click picks what is drawn under the pointer. Only a ray that hits no
/// voxel at all picks by box: the nearest box it enters. So an empty model is still picked
/// anywhere in its box, and a click just off a model's edge still picks it.
pub fn pick(solid: Option<(Option<i32>, f64)>, boxes: &[(i32, f64, f64)]) -> Option<i32> {
    match solid {
        Some((owner, _)) => owner,
        None => boxes.iter().min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0))).map(|b| b.0),
    }
}

/// The ground height for a scene just opened (both views): the file's saved ground
/// (`ground.height`, from `settings`) if it has one; otherwise z = 0 for a new scene, and for a
/// file where the ground has always been drawn for it (its lowest voxel over the animation, the
/// grid's floor). It stays there for as long as the scene is open: moving, editing, adding,
/// animating, undo and redo don't move it. When it isn't the scene's lowest voxel it is saved
/// with the scene (see `ground_setting`).
pub fn opening_ground(baker: &magic_prism::scene::SceneBaker, untitled: bool, settings: &magic_prism::settings::Snapshot) -> i32 {
    match settings.0.get(magic_prism::settings::GROUND_HEIGHT).and_then(|v| v.as_f64()).filter(|v| v.is_finite()) {
        Some(z) => z.round() as i32,
        None if untitled => 0,
        None => baker.grid.origin[2],
    }
}

/// The `ground.height` setting for a fixed ground at `ground` in a scene whose lowest voxel (the
/// grid's floor) is `lowest`: only when they differ (a model moved down into the ground, or the
/// lowest one up off it). None, when the ground is where it would be anyway: then the scene has
/// no entry, renders and saves exactly as before.
pub fn ground_setting(ground: i32, lowest: i32) -> Option<i32> {
    (ground != lowest).then_some(ground)
}

/// Set or take out `ground.height` in `s` as `ground_setting` says; true if it changed.
pub fn put_ground_setting(s: &mut magic_prism::settings::Snapshot, ground: i32, lowest: i32) -> bool {
    let want = ground_setting(ground, lowest);
    let key = magic_prism::settings::GROUND_HEIGHT;
    if s.0.get(key).and_then(|v| v.as_f64()) == want.map(|z| z as f64) {
        return false;
    }
    match want {
        Some(z) => s.set(key, serde_json::json!(z)),
        None => {
            s.0.remove(key);
        }
    }
    true
}

/// A scene as it opens (new, launched or from a file): nothing being edited, at the top level
/// (the world, breadcrumb "Scene"); a new scene's model is selected, ready for a double-click.
pub fn open_in_world(editor: &mut crate::edit::Editor, baker: &magic_prism::scene::SceneBaker, untitled: bool) {
    editor.reset();
    if untitled {
        if let Some(&n) = crate::objects::children_at(&baker.file, &[]).first() {
            editor.select_only(Some(n));
        }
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
    (model < file.models.len()).then_some(Placed { model, rotation: rot, translation: tr, flags: 0 })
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

/// Whether an object has a voxel to show at `time`: a visible model with voxels in it, or a
/// group holding one. Walks the object's own nodes and stops at the first voxel found, so a
/// solid object costs a lookup or two.
pub fn has_voxels(file: &VoxFile, node: i32, time: i32) -> bool {
    // `seen`: a node already walked (or being walked) has no voxel to add, so a file whose
    // nodes are shared or loop back (a crafted .vox) costs one visit per node, not one per path.
    fn visit(file: &VoxFile, id: i32, time: i32, depth: u32, seen: &mut std::collections::HashSet<i32>) -> bool {
        if depth > 256 || !seen.insert(id) {
            return false;
        }
        match file.nodes.get(&id) {
            Some(n) if n.attrs().get("_hidden").is_some_and(|v| v == "1") => false,
            Some(Node::Transform { child, layer, .. }) => !file.hidden_layers.contains(layer) && visit(file, *child, time, depth + 1, seen),
            Some(Node::Group { children, .. }) => children.iter().any(|&c| visit(file, c, time, depth + 1, seen)),
            Some(Node::Shape { attrs, models, .. }) => magic_prism::scene::shape_model_at(attrs, models, time).and_then(|m| file.models.get(m as usize)).is_some_and(|m| !m.voxels.is_empty()),
            None => false,
        }
    }
    if file.nodes.is_empty() {
        // A file with no scene graph: its objects are its models (-1 - index).
        return file.models.get((-1 - node) as usize).is_some_and(|m| !m.voxels.is_empty());
    }
    visit(file, node, time, 0, &mut Default::default())
}

/// Whether an unselected object's faint box is drawn: with Frame on (see `frames_shown`), and
/// in the world view always for an object with no voxels (an empty model, or a group of only
/// empty models), which would otherwise be nothing at all on screen.
pub fn frame_drawn(s: &magic_prism::settings::Snapshot, editing: bool, empty: bool) -> bool {
    frames_shown(s, editing) || (!editing && empty)
}

impl crate::app::MirrorApp {
    /// Keep the `ground.height` setting in step with the fixed ground (Scene::ground) and the
    /// scene's lowest voxel, so the Render view, Save image, Render animation, the farm's job
    /// and a save all put the ground where the Model view has it (see `ground_setting`). Cheap:
    /// called every frame and before those.
    pub fn sync_ground(&mut self) {
        let Some(s) = &self.scene else { return };
        let (ground, lowest) = (s.ground, s.baker.grid.origin[2]);
        if put_ground_setting(&mut self.settings, ground, lowest) {
            self.changed();
        }
    }

    /// Where the New model buttons put a model of `size` (add_model's `at`): see
    /// `new_model_spot`. The ground is the Model view's (fixed when the scene opened; 0 in a new
    /// scene).
    pub fn new_model_place(&self, size: [i32; 3]) -> [i32; 3] {
        let ground = self.model_ground();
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
    use magic_prism::settings::Snapshot;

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

    /// 0.15.0 let a box the ray went right through win over the voxel behind it; now the voxel
    /// under the pointer always wins.
    #[test]
    fn the_voxel_under_the_pointer_beats_a_box_passed_right_through() {
        // Through model 4's margin (in at 8, out again at 9), then a voxel of model 2 behind it.
        assert_eq!(pick(Some((Some(2), 30.0)), &[(4, 8.0, 9.0), (2, 29.0, 35.0)]), Some(2));
        // Through several boxes first, as over a crowded pond: still the voxel's.
        assert_eq!(pick(Some((Some(7), 50.0)), &[(1, 2.0, 10.0), (3, 12.0, 20.0), (5, 30.0, 49.0), (7, 49.5, 60.0)]), Some(7));
    }

    #[test]
    fn an_empty_model_is_picked_by_its_box() {
        assert_eq!(pick(None, &[(5, 10.0, 26.0)]), Some(5));
        assert_eq!(pick(None, &[]), None);
    }

    /// An empty model's outline in the world view is its SIZE box at its transform (as a solid
    /// model's is), drawn even with Frame off; a click inside that box picks it. A group of only
    /// empty models is outlined the same way, and a group with a voxel in it is not.
    #[test]
    fn an_empty_model_has_its_outline_and_is_picked_inside_it() {
        let mut file = empty();
        let e = crate::objects::add_model(&mut file, &[], [6, 8, 10], [20, 30, 0], 0).unwrap();
        let solid = crate::objects::add_model(&mut file, &[], [4, 4, 4], [60, 0, 0], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = vec![[1, 1, 1, 1]];
        let p = model_placement(&file, &[e], 0).unwrap();
        assert!(file.models[p.model].voxels.is_empty());
        let size_box = magic_prism::scene::bounds(&file, &p);
        assert_eq!(size_box, ([17, 26, 0], [22, 33, 9]), "the 6 × 8 × 10 box, centred at x 20, y 30, standing on z 0");
        let b = magic_prism::scene::node_bounds(&file, 0);
        assert_eq!(b[&e], size_box, "the outline drawn (object_frames) is the size box");
        // The selected outline (one model: its own frame) is the same box.
        let (o, axes) = model_frame(&p.rotation, p.translation, file.models[p.model].size);
        assert_eq!(o, [17.0, 26.0, 0.0]);
        assert_eq!(axes, [[6.0, 0.0, 0.0], [0.0, 8.0, 0.0], [0.0, 0.0, 10.0]]);
        // Empty: drawn with Frame off in the world view; the solid one only with Frame on.
        let mut s = crate::schema::defaults();
        s.set("view.frame", serde_json::json!(false));
        assert!(!has_voxels(&file, e, 0) && has_voxels(&file, solid, 0));
        assert!(frame_drawn(&s, false, true) && !frame_drawn(&s, false, false));
        assert!(!frame_drawn(&s, true, true), "while editing, the Frame and Background switches decide");
        s.set("view.frame", serde_json::json!(true));
        assert!(frame_drawn(&s, false, false));
        // A group of only empty models has no voxels; with the solid one in it, it has.
        let mut g = file.clone();
        let e2 = crate::objects::add_model(&mut g, &[], [3, 3, 3], [0, 0, 0], 0).unwrap();
        let grp = crate::objects::group(&mut g, &[], &[e, e2]).unwrap();
        assert!(!has_voxels(&g, grp, 0));
        assert!(magic_prism::scene::node_bounds(&g, 0).contains_key(&grp), "and it has a box to draw");
        let grp2 = crate::objects::group(&mut g, &[], &[grp, solid]).unwrap();
        assert!(has_voxels(&g, grp2, 0));
        // Hidden voxels don't count: a group whose only solid model is hidden still shows its box.
        crate::objects::set_hidden(&mut g, solid, true);
        assert!(!has_voxels(&g, grp2, 0));
        // A click inside the empty box picks it, even right in the middle (no voxel there).
        let baker = SceneBaker::new(file, 0).unwrap();
        let ed = Editor::new();
        assert_eq!(ed.pick_object(&baker, [20.5, 30.5, 5.0], [1.0, 0.0, 0.0]), Some(e), "from inside the box");
        assert_eq!(ed.pick_object(&baker, [20.5, 30.5, 50.0], [0.0, 0.0, -1.0]), Some(e), "from above");
    }

    #[test]
    fn the_nearest_box_wins() {
        assert_eq!(pick(None, &[(5, 10.0, 26.0), (6, 3.0, 8.0), (8, 4.0, 30.0)]), Some(6));
        // A tie goes to the lower id, so the pick never flickers.
        assert_eq!(pick(None, &[(9, 3.0, 8.0), (6, 3.0, 8.0)]), Some(6));
    }

    /// A voxel outside the open group is under the pointer: nothing at this level is picked,
    /// whatever boxes are in front of it or behind.
    #[test]
    fn a_voxel_outside_the_open_group_picks_nothing() {
        assert_eq!(pick(Some((None, 10.0)), &[(3, 20.0, 30.0)]), None);
        assert_eq!(pick(Some((None, 10.0)), &[(3, 2.0, 4.0)]), None);
    }

    /// A pond like Tim's pond_lights.vox: a big flat glass "water" model with many sparse models
    /// standing on it whose boxes overlap each other and cover most of the water, a wide canopy
    /// (a ring of voxels round a big box) above, a hidden model and one on a locked layer. Every
    /// voxel the Model view draws under the pointer, from above and at an angle, picks its own
    /// model; boxes only count where the ray meets no voxel.
    #[test]
    fn every_visible_voxel_picks_its_own_model_in_a_crowded_scene() {
        let mut file = empty();
        let fill = |file: &mut VoxFile, size: [i32; 3], keep: &dyn Fn(i32, i32, i32) -> bool, c: u8| {
            let m = file.models.len() - 1;
            let mut v = vec![];
            for z in 0..size[2] {
                for y in 0..size[1] {
                    for x in 0..size[0] {
                        if keep(x, y, z) {
                            v.push([x as u8, y as u8, z as u8, c]);
                        }
                    }
                }
            }
            file.models[m].voxels = v;
        };
        // The water: 64 × 64 × 2 at z 0-1, a glass colour.
        let water = crate::objects::add_model(&mut file, &[], [64, 64, 2], [0, 0, 0], 0).unwrap();
        fill(&mut file, [64, 64, 2], &|_, _, _| true, 10);
        file.materials.insert(10, [("_type".to_string(), "_glass".to_string())].into());
        // Plants: 16-cube boxes 10 apart (so they overlap), each only a 2 × 2 stem and a leaf.
        let mut plants = vec![];
        for i in 0..5 {
            for j in 0..5 {
                let n = crate::objects::add_model(&mut file, &[], [16, 16, 16], [-20 + 10 * i, -20 + 10 * j, 2], 0).unwrap();
                fill(&mut file, [16, 16, 16], &|x, y, z| ((7..9).contains(&x) && (7..9).contains(&y) && z < 8) || (z == 8 && (7..12).contains(&x) && y == 7), 20 + (i * 5 + j) as u8);
                plants.push(n);
            }
        }
        // A canopy: 48 × 48 × 4 high above, only its rim filled.
        let canopy = crate::objects::add_model(&mut file, &[], [48, 48, 4], [0, 0, 30], 0).unwrap();
        fill(&mut file, [48, 48, 4], &|x, y, _| x == 0 || y == 0 || x == 47 || y == 47, 50);
        // A hidden one and one on a locked layer, both solid, over the water.
        let hidden = crate::objects::add_model(&mut file, &[], [6, 6, 6], [-26, 26, 12], 0).unwrap();
        fill(&mut file, [6, 6, 6], &|_, _, _| true, 60);
        crate::objects::set_hidden(&mut file, hidden, true);
        let locked = crate::objects::add_model(&mut file, &[], [6, 6, 6], [26, -26, 12], 0).unwrap();
        fill(&mut file, [6, 6, 6], &|_, _, _| true, 61);
        let layer = crate::objects::add_layer(&mut file).unwrap();
        crate::objects::set_layer(&mut file, locked, layer);
        let baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.locked_layers.insert(layer);

        // What is drawn: every placed voxel in the world, the later placement over the earlier
        // (as the grid is baked); hidden ones aren't placed.
        let mut drawn: std::collections::HashMap<[i32; 3], i32> = Default::default();
        for (path, p) in magic_prism::scene::placements(&baker.file, 0) {
            for v in &baker.file.models[p.model].voxels {
                drawn.insert(transform_voxel(&baker.file, &p, v[0] as i32, v[1] as i32, v[2] as i32), path[0]);
            }
        }
        assert!(!drawn.values().any(|&n| n == hidden));
        let g = &baker.grid;
        let (lo, hi) = (g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1));
        // The first drawn voxel along the ray that isn't on the locked layer (those are clicked
        // through), and how far along it is.
        let under = |o: [f64; 3], d: [f64; 3]| {
            crate::edit::march(o, d, lo, hi, |c| drawn.get(&c).is_some_and(|&n| n != locked)).map(|(c, _)| (drawn[&c], ray_box(o, d, c.map(|v| v as f64), c.map(|v| v as f64 + 1.0)).unwrap().0))
        };
        let boxes: Vec<(i32, ([f64; 3], [f64; 3]))> = magic_prism::scene::node_bounds(&baker.file, 0).into_iter().filter(|(n, _)| *n != locked && *n != hidden && objects_top(&baker.file).contains(n)).map(|(n, (a, b))| (n, grown_box(a, b))).collect();
        let s = (1.0f64 / 3.0).sqrt();
        let mut picked = std::collections::HashMap::<i32, usize>::new();
        let (mut through_a_box_first, mut rays) = (0, 0);
        for dir in [[0.0, 0.0, -1.0], [s, s, -s], [-0.8, 0.3, -0.52], [0.2, -0.95, -0.24]] {
            let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
            let d = dir.map(|v| v / len);
            for y in -40..40 {
                for x in -40..40 {
                    // From a point above, back along the ray from (x, y) on the water.
                    let at = [x as f64 + 0.37, y as f64 + 0.61, 2.0];
                    let o = [0, 1, 2].map(|i| at[i] - d[i] * 80.0);
                    let Some((owner, t)) = under(o, d) else { continue };
                    rays += 1;
                    assert_eq!(ed.pick_object(&baker, o, d), Some(owner), "ray from {o:?} along {d:?}");
                    *picked.entry(owner).or_default() += 1;
                    // Rays that went right through another model's box before reaching the voxel:
                    // where 0.15.0 picked that box instead.
                    if boxes.iter().any(|(n, (a, b))| *n != owner && ray_box(o, d, *a, *b).is_some_and(|(_, out)| out < t)) {
                        through_a_box_first += 1;
                    }
                }
            }
        }
        assert!(rays > 10_000, "{rays}");
        assert!(through_a_box_first > 1000, "the test covers the old box-first case: {through_a_box_first}");
        // The water, every plant, and the canopy were all picked by their voxels.
        assert!(picked.contains_key(&water) && picked.contains_key(&canopy));
        assert!(plants.iter().all(|n| picked.contains_key(n)), "{picked:?}");
        // The water under the locked model and under the hidden one is still the water's.
        for c in [[26.5, -26.5], [-26.5, 26.5]] {
            assert_eq!(ed.pick_object(&baker, [c[0], c[1], 80.0], [0.0, 0.0, -1.0]), Some(water));
        }
        // No voxel at all, only boxes: the nearest box. Inside the canopy's box, between its
        // rim and the plants: the canopy (its box is the only one there).
        assert_eq!(ed.pick_object(&baker, [0.5, 0.5, 33.5], [1.0, 0.0, 0.0]), Some(canopy));
        // Through a plant's empty box sideways above the water and out past everything: the
        // plant boxes it passes, nearest first.
        let o = [-60.0, -20.5, 14.5];
        let first = ed.pick_object(&baker, o, [1.0, 0.0, 0.0]);
        let nearest = boxes.iter().filter_map(|(n, (a, b))| ray_box(o, [1.0, 0.0, 0.0], *a, *b).map(|(t, _)| (t, *n))).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))).map(|x| x.1);
        assert!(under(o, [1.0, 0.0, 0.0]).is_none(), "this ray meets no voxel");
        assert_eq!(first, nearest);
        assert!(plants.contains(&first.unwrap()));
    }

    fn objects_top(file: &VoxFile) -> Vec<i32> {
        crate::objects::children_at(file, &[])
    }

    /// A model moved below the ground is drawn in the Model view (darker below the ground), so
    /// it is picked, hit by the edit cursor and Alt+clicked like any other: by its buried voxels
    /// from the side or from below, and from above through the ground. (0.15.2 hid and refused
    /// them; the Render view is where they are left out.)
    #[test]
    fn below_the_ground_is_drawn_and_picked() {
        let mut file = empty();
        let base = crate::objects::add_model(&mut file, &[], [4, 4, 4], [40, 0, 0], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..4u8).flat_map(|x| (0..4u8).flat_map(move |y| (0..4u8).map(move |z| [x, y, z, 1]))).collect();
        // Half sunk: z -5..4; and one right under the ground: z -20..-11.
        let half = crate::objects::add_model(&mut file, &[], [10, 10, 10], [0, 0, -5], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..10u8).flat_map(|x| (0..10u8).flat_map(move |y| (0..10u8).map(move |z| [x, y, z, 2]))).collect();
        let sunk = crate::objects::add_model(&mut file, &[], [10, 10, 10], [-30, 0, -20], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..10u8).flat_map(|x| (0..10u8).flat_map(move |y| (0..10u8).map(move |z| [x, y, z, 3]))).collect();
        let baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        let (down, side) = ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        assert_eq!(ed.pick_object(&baker, [0.5, 0.5, 50.0], down), Some(half), "its top, above the ground");
        assert_eq!(ed.pick_object(&baker, [-100.0, 0.5, -2.5], side), Some(half), "sideways through its buried half");
        assert_eq!(ed.pick_object(&baker, [-29.5, 0.5, 50.0], down), Some(sunk), "down through the ground onto the sunk one");
        assert_eq!(ed.pick_object(&baker, [0.5, 0.5, -50.0], [0.0, 0.0, 1.0]), Some(half), "from below");
        assert_eq!(ed.pick_object(&baker, [41.5, 0.5, 50.0], down), Some(base));
        // Editing the half-sunk model: the pointer finds its voxels below the ground too.
        ed.select_only(Some(half));
        ed.enter(&baker, half);
        let t = ed.target(&baker, [-100.0, 0.5, -2.5], side).expect("under the ground: drawn, so hit");
        assert_eq!((t.hit[0], t.hit[2]), (0, 2), "the buried voxel at world z -3");
        assert!(ed.target(&baker, [-100.0, 0.5, 2.5], side).is_some(), "above the ground");
        // And Alt+click's colour pick (view.rs) walks the grid the same way: the sunk model's
        // colour is found under the ground.
        let g = &baker.grid;
        let (lo, hi) = (g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1));
        let at = |c: [i32; 3]| g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize);
        let (cell, _) = crate::edit::march([-29.5, 0.5, 50.0], down, lo, hi, |c| at(c) != 0).unwrap();
        assert_eq!(at(cell), 3);
    }

    /// The ground is fixed when the scene opens: z 0 for a new scene, the grid's floor for a
    /// file (where it was always drawn), or the file's saved ground. Moving a model down,
    /// editing below the ground and undo grow and shrink the scene's grid, but the ground, and so
    /// where new models go, stays where it opened. The moved model can still be clicked.
    #[test]
    fn the_ground_stays_where_the_scene_opened() {
        let defaults = crate::schema::defaults();
        let new = SceneBaker::new(vox::parse(&magic_prism::vox_write::new_scene()).unwrap(), 0).unwrap();
        assert_eq!(opening_ground(&new, true, &defaults), 0);
        // A file standing at z 4.
        let mut file = empty();
        let n = crate::objects::add_model(&mut file, &[], [4, 4, 4], [0, 0, 4], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = vec![[0, 0, 0, 1], [3, 3, 3, 1]];
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let ground = opening_ground(&baker, false, &defaults);
        assert_eq!(ground, 4, "where the ground has always been drawn for it");
        let mut saved = crate::schema::defaults();
        saved.set("ground.height", serde_json::json!(-3));
        assert_eq!(opening_ground(&baker, false, &saved), -3, "a saved ground wins");
        assert_eq!(opening_ground(&new, true, &saved), -3);
        let mut ed = Editor::new();
        // Drag it 10 down (as the view's move does: translate, then one undo step).
        let snap = ed.snapshot(&baker.file);
        crate::objects::translate(&mut baker.file, &[n], [0, 0, -10], 0);
        ed.commit_graph(snap, &baker.file);
        if baker.reposition().is_none() {
            baker = baker.rebuild_all().unwrap();
        }
        assert_eq!(baker.grid.origin[2], -6, "the scene's lowest z (the old ground) went down");
        assert_eq!(ground_setting(ground, baker.grid.origin[2]), Some(4), "so the ground is saved");
        // The ground the app keeps is the one it opened with: a new model still stands on it,
        // and the moved model, now under it, is still picked.
        assert_eq!(new_model_spot([20.0, 20.0], ground, [4, 4, 4], &[])[2], 4);
        let picker = Editor::new();
        assert_eq!(picker.pick_object(&baker, [0.5, 0.5, 50.0], [0.0, 0.0, -1.0]), Some(n), "under the ground, still picked");
        // Editing a voxel further below and undoing it all leaves the ground alone too.
        let (boxes, k) = ed.set_cells(&mut baker, m, &[([1, 1, 0], 2)]);
        assert_eq!(k, 1);
        let _ = boxes;
        ed.undo(&mut baker);
        ed.undo(&mut baker);
        if baker.reposition().is_none() {
            baker = baker.rebuild_all().unwrap();
        }
        assert_eq!(magic_prism::scene::node_bounds(&baker.file, 0)[&n].0[2], 4, "back where it was");
        assert_eq!(ground_setting(ground, baker.grid.origin[2]), None, "back on the ground: nothing to save");
        assert_eq!(picker.pick_object(&baker, [0.5, 0.5, 50.0], [0.0, 0.0, -1.0]), Some(n));
    }

    /// The ground travels with the scene only when it matters: a scene whose ground is its
    /// lowest voxel has no `ground.height`, so opening it, switching the view's Ground or
    /// picking change nothing that is saved (byte for byte) or that marks it unsaved. Sinking a
    /// model sets it (one change to save), saving writes it into Magic Mirror's own rOBJ and
    /// reopening the file brings the same ground back; raising it again takes it out.
    #[test]
    fn the_ground_is_saved_only_when_it_is_not_the_lowest_voxel() {
        use magic_prism::vox_settings::{settings_fingerprint, settings_from_vox, settings_to_vox};
        let bytes = magic_prism::vox_write::new_scene();
        let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
        let mut s = crate::schema::defaults();
        for (k, v) in settings_from_vox(&baker.file) {
            s.set(&k, v);
        }
        let ground = opening_ground(&baker, true, &s);
        assert_eq!((ground, baker.grid.origin[2]), (0, 0), "a new scene stands on z 0");
        assert!(!put_ground_setting(&mut s, ground, baker.grid.origin[2]), "opening sets nothing");
        let look = settings_fingerprint(&s);
        let mut ed = Editor::new();
        open_in_world(&mut ed, &baker, true);
        let _ = ed.pick_object(&baker, [0.5, 0.5, 80.0], [0.0, 0.0, -1.0]);
        let mut view = Snapshot(s.0.clone());
        view.set("view.ground", serde_json::json!(false));
        assert_eq!(model_view_bits(&view, false) & 2, 2);
        assert_eq!(settings_fingerprint(&view), look, "Ground in the toolbar is a view switch");
        assert!(ed.changed_models.is_empty() && !ed.changed_graph && !ed.can_undo());
        let mut file = baker.file.clone();
        assert!(!settings_to_vox(&mut file, &s));
        let saved = magic_prism::vox_write::save(&bytes, &file, &magic_prism::vox_write::Changes::default());
        assert!(saved == bytes, "nothing to write");

        // Sink the model 6 into the ground.
        let n = ed.selected.unwrap();
        let snap = ed.snapshot(&baker.file);
        crate::objects::translate(&mut baker.file, &[n], [0, 0, -6], 0);
        ed.commit_graph(snap, &baker.file);
        if baker.reposition().is_none() {
            baker = baker.rebuild_all().unwrap();
        }
        assert!(put_ground_setting(&mut s, ground, baker.grid.origin[2]));
        assert_eq!(s.0.get("ground.height"), Some(&serde_json::json!(0)));
        assert!(!put_ground_setting(&mut s, ground, baker.grid.origin[2]), "once");
        assert!(settings_fingerprint(&s) != look, "a setting to save, as well as the move");
        assert_eq!(magic_prism::vox_settings::fingerprint_changes(&look, &settings_fingerprint(&s)), vec!["ground.height"]);
        // The Render view and every render: the ground at 0, not at the lowest voxel (-6).
        assert_eq!(magic_prism::settings::frame(&s, baker.grid.origin[2] as f64).lighting.ground_height, 0.0);
        // Save and reopen.
        let mut file = baker.file.clone();
        assert!(settings_to_vox(&mut file, &s));
        let changes = magic_prism::vox_write::Changes { render_objects: true, graph: true, ..Default::default() };
        let saved = magic_prism::vox_write::save(&bytes, &file, &changes);
        let back = vox::parse(&saved).unwrap();
        assert_eq!(back.render_object("_magic_mirror").and_then(|d| d.get("_ground_z")).map(String::as_str), Some("0"));
        let reopened = SceneBaker::new(back, 0).unwrap();
        let mut s2 = crate::schema::defaults();
        for (k, v) in settings_from_vox(&reopened.file) {
            s2.set(&k, v);
        }
        assert_eq!(reopened.grid.origin[2], -6);
        assert_eq!(opening_ground(&reopened, false, &s2), 0, "the same ground");
        assert!(!put_ground_setting(&mut s2, 0, reopened.grid.origin[2]), "opening it changes nothing");
        assert_eq!(settings_fingerprint(&s2), settings_fingerprint(&s), "not unsaved after opening");
        // Raise it back up: the setting goes, and saving takes the key (and the empty entry) out.
        let mut f2 = reopened.file.clone();
        assert!(put_ground_setting(&mut s2, 0, 0));
        assert!(s2.0.get("ground.height").is_none());
        assert!(settings_to_vox(&mut f2, &s2));
        assert!(f2.render_object("_magic_mirror").is_none());
    }

    /// A new scene (New, or the app's launch) and an opened file start in the world view:
    /// nothing being edited, no group open. The new scene's model is selected.
    #[test]
    fn scenes_open_in_the_world_view() {
        let new = SceneBaker::new(vox::parse(&magic_prism::vox_write::new_scene()).unwrap(), 0).unwrap();
        let mut ed = Editor::new();
        open_in_world(&mut ed, &new, true);
        assert!(ed.editing.is_none() && ed.focus.is_empty());
        assert_eq!(ed.selected, Some(2));
        // A double-click on it (or Enter) then edits it, as any model.
        ed.enter(&new, 2);
        assert_eq!(ed.editing.as_ref().map(|e| e.node), Some(2));
        // Opening a file from there (still editing the last scene's model): the world view,
        // nothing selected.
        let mut file = empty();
        crate::objects::add_model(&mut file, &[], [4, 4, 4], [0, 0, 0], 0).unwrap();
        let opened = SceneBaker::new(file, 0).unwrap();
        open_in_world(&mut ed, &opened, false);
        assert!(ed.editing.is_none() && ed.focus.is_empty() && ed.selected.is_none());
    }

    /// The Model view shader is valid WGSL, and draws voxels below the ground (no cut of its own).
    #[test]
    fn the_model_view_shader_is_valid() {
        use eframe::wgpu::naga;
        let src = magic_prism::renderer::shader_sources().into_iter().find(|(n, _)| *n == "preview").unwrap().1;
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(src.contains("BELOW_GROUND") && !src.contains("fn traceShown(ro: vec3f, rd: vec3f, tLimit: f32) -> Hit {\n  var none"));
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
