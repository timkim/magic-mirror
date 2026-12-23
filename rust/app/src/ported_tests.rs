//! Tests carried over from the web app's vitest suite (test/editor.test.ts, test/brush.test.ts,
//! test/library.test.ts) so the behaviour stays checked once the TypeScript side is gone, and a
//! guard that the app's setting defaults (schema.rs) match the renderer crate's fallbacks.
//!
//! The scenes are built with the same small writer the TypeScript tests used (ported to
//! rust/tests/support): object i is transform node 2 + 2i with shape node 3 + 2i, under group 1.

#[path = "../../tests/support/mod.rs"]
pub mod support;

use crate::edit::{layer_state, Brush, Command, Editor, Mods, Ray, Shape, Target, Undone};
use crate::objects;
use magic_prism::scene::{placements, SceneBaker};
use magic_prism::vox::{self, Node, VoxFile, IDENTITY};
use magic_prism::vox_write::{save, Changes};
use support::{write_vox, Obj, SceneSpec};

/// One 4³ model "box" with two voxels of colour 3, moved to (10, 0, 2) and turned 90° about z.
fn box_scene() -> (Vec<u8>, SceneBaker, Editor) {
    let bytes = write_vox(&SceneSpec {
        objects: vec![Obj { name: "box", size: [4, 4, 4], voxels: vec![[0, 0, 0, 3], [3, 3, 3, 3]], translation: Some([10, 0, 2]), rotation: Some(17) }],
        ..Default::default()
    });
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    (bytes, baker, Editor::new())
}

/// The grid again for the scene as it is now (after objects moved, appeared or went).
fn regrid(baker: SceneBaker) -> SceneBaker {
    baker.rebuild_all().unwrap()
}

/// Every voxel in the world as (cell, colour), sorted.
fn world(b: &SceneBaker) -> Vec<([i32; 3], u8)> {
    let g = &b.grid;
    let mut out = vec![];
    for (i, &c) in g.to_dense().iter().enumerate() {
        if c != 0 {
            out.push(([(i % g.dims[0]) as i32 + g.origin[0], ((i / g.dims[0]) % g.dims[1]) as i32 + g.origin[1], (i / (g.dims[0] * g.dims[1])) as i32 + g.origin[2]], c));
        }
    }
    out.sort();
    out
}

fn count(file: &VoxFile) -> usize {
    SceneBaker::new(file.clone(), 0).unwrap().grid.voxel_count
}

/// A ray straight down onto a world cell.
fn down_on(cell: [i32; 3]) -> ([f64; 3], [f64; 3]) {
    ([cell[0] as f64 + 0.5, cell[1] as f64 + 0.5, 100.0], [0.0, 0.0, -1.0])
}

#[test]
fn edits_a_model_keeps_the_grid_in_step_and_undoes() {
    let (bytes, mut baker, mut ed) = box_scene();
    let (_, n) = ed.set_cells(&mut baker, 0, &[([1, 1, 1], 9), ([2, 2, 2], 9), ([0, 0, 0], 0)]);
    assert_eq!(n, 3);
    assert_eq!(baker.grid.voxel_count, 3);
    // The grid kept in step is the grid a fresh build gives.
    let fresh = SceneBaker::new(baker.file.clone(), 0).unwrap();
    assert!(fresh.grid.to_dense() == baker.grid.to_dense());
    assert!(matches!(ed.undo(&mut baker), Undone::Voxels(_)));
    assert_eq!(baker.grid.voxel_count, 2);
    assert!(matches!(ed.redo(&mut baker), Undone::Voxels(_)));
    assert_eq!(baker.grid.voxel_count, 3);
    let saved = save(&bytes, &baker.file, &Changes { models: ed.changed_models.clone(), ..Default::default() });
    assert_eq!(vox::parse(&saved).unwrap().models[0].voxels.len(), 3);
    // Cells outside the model are skipped, and setting what is already there is no step.
    assert_eq!(ed.set_cells(&mut baker, 0, &[([4, 0, 0], 9), ([1, 1, 1], 9)]).1, 0);
}

#[test]
fn finds_the_owning_object_of_a_voxel_through_its_rotation() {
    let (_, baker, ed) = box_scene();
    let cells = world(&baker);
    assert_eq!(cells.len(), 2);
    for (cell, _) in cells {
        let (o, d) = down_on(cell);
        assert_eq!(ed.pick_object(&baker, o, d), Some(2), "cell {cell:?}");
    }
    // A ray that misses every voxel picks nothing.
    assert_eq!(ed.pick_object(&baker, [500.5, 500.5, 100.0], [0.0, 0.0, -1.0]), None);
}

#[test]
fn adds_a_model_to_an_empty_scene_and_undoes_it() {
    let bytes = write_vox(&SceneSpec::default());
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    assert!(placements(&baker.file, 0).is_empty());
    let mut ed = Editor::new();
    let snap = ed.snapshot(&baker.file);
    let node = objects::add_model(&mut baker.file, &[], [8, 8, 8], [0, 0, 0], 0).unwrap();
    objects::set_name(&mut baker.file, node, "tower");
    ed.commit_graph(snap, &baker.file);
    let mut baker = regrid(baker);
    let model = placements(&baker.file, 0)[0].1.model;
    assert_eq!(ed.set_cells(&mut baker, model, &[([0, 0, 0], 5), ([7, 7, 7], 5)]).1, 2);
    assert_eq!(baker.grid.voxel_count, 2);
    // The new model sits on the ground: its lowest voxel is at height 0.
    assert_eq!(world(&baker)[0].0[2], 0);
    let again = vox::parse(&save(&bytes, &baker.file, &Changes { graph: true, ..Default::default() })).unwrap();
    assert_eq!(count(&again), 2);
    assert_eq!(crate::edit::name_of(&again, objects::children_at(&again, &[])[0]), "tower");
    assert!(matches!(ed.undo(&mut baker), Undone::Voxels(_)));
    assert!(matches!(ed.undo(&mut baker), Undone::Graph));
    let baker = regrid(baker);
    assert!(placements(&baker.file, 0).is_empty());
    assert!(baker.file.models.is_empty());
}

#[test]
fn moves_rotates_and_hides_objects_and_edits_layers() {
    let (bytes, mut baker, mut ed) = box_scene();
    let node = 2;
    let before = world(&baker);

    let snap = ed.snapshot(&baker.file);
    objects::translate(&mut baker.file, &[node], [3, -2, 1], 0);
    ed.commit_graph(snap, &baker.file);
    let mut baker = regrid(baker);
    let mut moved: Vec<([i32; 3], u8)> = before.iter().map(|(p, c)| ([p[0] + 3, p[1] - 2, p[2] + 1], *c)).collect();
    moved.sort();
    assert_eq!(world(&baker), moved);
    assert!(matches!(ed.undo(&mut baker), Undone::Graph));
    let mut baker = regrid(baker);
    assert_eq!(world(&baker), before);

    // Half a turn about z moves the voxels; another half turn puts them back.
    objects::rotate_z(&mut baker.file, node, 2);
    assert_ne!(world(&regrid(SceneBaker::new(baker.file.clone(), 0).unwrap())), before);
    objects::rotate_z(&mut baker.file, node, 2);
    let mut baker = regrid(baker);
    assert_eq!(world(&baker), before);

    // Hiding the object takes it out of the world; undo shows it again.
    let snap = ed.snapshot(&baker.file);
    objects::set_hidden(&mut baker.file, node, true);
    ed.commit_graph(snap, &baker.file);
    assert!(placements(&baker.file, 0).is_empty());
    ed.undo(&mut baker);
    assert_eq!(placements(&baker.file, 0).len(), 1);

    // So does hiding its layer, which is saved with the layer's name.
    let layers = layer_state(&baker.file);
    objects::rename_layer(&mut baker.file, 0, "Buildings");
    objects::set_layer_hidden(&mut baker.file, 0, true);
    ed.push_layers(layers, layer_state(&baker.file));
    assert!(placements(&baker.file, 0).is_empty());
    let again = vox::parse(&save(&bytes, &baker.file, &Changes { layers: true, ..Default::default() })).unwrap();
    assert_eq!(again.layers.iter().find(|l| l.0 == 0).unwrap().1["_name"], "Buildings");
    assert!(again.hidden_layers.contains(&0));
    assert!(placements(&again, 0).is_empty());
    assert!(matches!(ed.undo(&mut baker), Undone::Layers));
    assert_eq!(placements(&baker.file, 0).len(), 1);
}

/// Shrinking a model cuts the voxels outside the new box and keeps the rest where they were.
/// (Growing is checked by edit::tests::resize_keeps_voxels_in_place.)
#[test]
fn shrinking_a_model_cuts_what_falls_outside() {
    let (_, mut baker, mut ed) = box_scene();
    let before = world(&baker);
    ed.enter(&baker, 2);
    assert!(ed.resize(&mut baker, [2, 2, 2], crate::selection::Anchor::Corner));
    let baker2 = SceneBaker::new(baker.file.clone(), 0).unwrap();
    let after = world(&baker2);
    assert_eq!(after.len(), 1);
    assert!(after.iter().all(|v| before.contains(v)), "{after:?} not in {before:?}");
    ed.undo(&mut baker);
    assert_eq!(world(&SceneBaker::new(baker.file.clone(), 0).unwrap()), before);
}

#[test]
fn duplicates_with_its_own_voxels_and_deletes() {
    let (bytes, mut baker, mut ed) = box_scene();
    let node = 2;
    let n = baker.grid.voxel_count;
    let snap = ed.snapshot(&baker.file);
    let dup = objects::duplicate(&mut baker.file, &[node]).unwrap();
    // The copy starts in the same place: move it aside.
    objects::translate(&mut baker.file, &[dup], [0, 40, 0], 0);
    ed.commit_graph(snap, &baker.file);
    let mut baker = regrid(baker);
    assert_eq!(placements(&baker.file, 0).len(), 2);
    assert_eq!(baker.grid.voxel_count, n * 2);
    assert_eq!(baker.file.models.len(), 2); // its own copy of the voxels
    let copy_model = placements(&baker.file, 0).into_iter().find(|(path, _)| path.last() == Some(&dup)).unwrap().1.model;
    ed.set_cells(&mut baker, copy_model, &[([1, 1, 1], 9)]);
    assert_eq!(baker.grid.voxel_count, n * 2 + 1);
    assert_eq!(baker.file.models[0].voxels.len(), n); // the original is untouched

    let snap = ed.snapshot(&baker.file);
    objects::delete(&mut baker.file, &[node]);
    ed.commit_graph(snap, &baker.file);
    assert_eq!(placements(&baker.file, 0).len(), 1);
    let saved = vox::parse(&save(&bytes, &baker.file, &Changes { graph: true, ..Default::default() })).unwrap();
    assert_eq!(count(&saved), n + 1);
    assert!(matches!(ed.undo(&mut baker), Undone::Graph));
    assert_eq!(placements(&baker.file, 0).len(), 2);
}

/// Objects copied out of one file go into another with their colours moved to other palette
/// slots (the app picks the slots: `libstore::match_colours`, tested there; this checks the pieces it uses).
#[test]
fn copied_objects_paste_into_another_file_with_their_colours_remapped() {
    let (_, baker, _) = box_scene();
    let mut frag = objects::extract(&baker.file, &[2]);
    assert_eq!(frag.colours().into_iter().collect::<Vec<u8>>(), [3]);
    let mut map = [0u8; 256];
    for (i, m) in map.iter_mut().enumerate() {
        *m = i as u8;
    }
    map[3] = 41;
    frag.remap_colours(&map);
    assert_eq!(frag.colours().into_iter().collect::<Vec<u8>>(), [41]);

    let (_, other, _) = box_scene();
    let mut file = other.file;
    let before = count(&file);
    let new = objects::insert(&mut file, &[], &frag);
    assert_eq!(new.len(), 1);
    objects::offset_roots(&mut file, &new, [100, 100, 0]);
    assert_eq!(placements(&file, 0).len(), 2);
    assert_eq!(count(&file), before * 2);
    let pasted = placements(&file, 0).into_iter().find(|(path, _)| path.last() == Some(&new[0])).unwrap().1;
    assert!(file.models[pasted.model].voxels.iter().all(|v| v[3] == 41));
    // It keeps its turn and comes with its own model; the file's own object is as it was.
    assert_eq!(pasted.rotation, vox::decode_rotation(17));
    assert_eq!(file.models.len(), 2);
    assert!(file.models[0].voxels.iter().all(|v| v[3] == 3));
}

#[test]
fn opens_groups_one_level_at_a_time_down_to_a_model_and_steps_back_out() {
    let obj = |name: &'static str, colour: u8, x: i32| Obj { name, size: [2, 2, 2], voxels: vec![[0, 0, 0, colour]], translation: Some([x, 0, 1]), rotation: None };
    let mut file = vox::parse(&write_vox(&SceneSpec { objects: vec![obj("house", 1, 0), obj("door", 2, 10), obj("roof", 3, 20)], ..Default::default() })).unwrap();
    // Put door (4) and roof (6) in a group "street" (10 -> 11).
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&1) {
        *children = vec![2, 10];
    }
    let frame = vox::TransformFrame { rotation: IDENTITY, translation: [0; 3], frame: None, raw: Default::default() };
    file.nodes.insert(10, Node::Transform { attrs: [("_name".to_string(), "street".to_string())].into(), child: 11, layer: 0, frames: vec![frame] });
    file.nodes.insert(11, Node::Group { attrs: Default::default(), children: vec![4, 6] });
    let baker = SceneBaker::new(file, 0).unwrap();
    let mut ed = Editor::new();
    // The door's voxel (0,0,0) is at world (9,-1,0).
    let (o, d) = down_on([9, -1, 0]);

    // World view, top level: a click on the door picks the group it is in.
    assert_eq!(ed.pick_object(&baker, o, d), Some(10));
    assert!(crate::edit::is_group(&baker.file, 10) && !crate::edit::is_group(&baker.file, 4));
    assert_eq!(objects::children_at(&baker.file, &[]), [2, 10]);
    ed.select_only(Some(10));
    ed.enter(&baker, 10);
    // A group opens (it can't be voxel-edited); inside it the click picks the door itself.
    assert!(ed.editing.is_none());
    assert_eq!(ed.focus, [10]);
    assert_eq!(objects::children_at(&baker.file, &ed.focus), [4, 6]);
    assert_eq!(ed.pick_object(&baker, o, d), Some(4));
    // The house is outside the open group: it can't be picked from in here.
    let (ho, hd) = down_on([-1, -1, 0]);
    assert_eq!(ed.pick_object(&baker, ho, hd), None);
    ed.select_only(Some(4));
    ed.enter(&baker, 4);
    let e = ed.editing.as_ref().unwrap();
    assert_eq!((e.node, e.model, e.size), (4, 1, [2, 2, 2]));
    // The model being edited spans world (9,-1,0) to (10,0,1).
    let p = ed.edit_placement(&baker).unwrap();
    assert_eq!(magic_prism::scene::bounds(&baker.file, &p), ([9, -1, 0], [10, 0, 1]));

    // Esc: drop the voxel selection, stop editing, close the group (selecting it), deselect.
    ed.select_all(&baker.file);
    assert_eq!(ed.selection.len(), 1);
    ed.exit();
    assert!(ed.selection.is_empty() && ed.editing.is_some());
    ed.exit();
    assert_eq!((ed.editing.is_some(), ed.selected, ed.focus.clone()), (false, Some(4), vec![10]));
    ed.exit();
    assert_eq!((ed.selected, ed.focus.clone()), (Some(10), vec![]));
    ed.exit();
    assert_eq!(ed.selected, None);
}

/// A 4 × 2 × 2 model with two voxels of colour 3, being edited.
fn small_model() -> (SceneBaker, Editor) {
    let bytes = write_vox(&SceneSpec { objects: vec![Obj { name: "m", size: [4, 2, 2], voxels: vec![[0, 0, 0, 3], [3, 1, 1, 3]], translation: Some([0, 0, 1]), rotation: None }], ..Default::default() });
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    ed.enter(&baker, 2);
    (baker, ed)
}

fn colours(b: &SceneBaker) -> Vec<u8> {
    let mut c: Vec<u8> = b.file.models[0].voxels.iter().map(|v| v[3]).collect();
    c.sort();
    c
}

#[test]
fn paints_all_fills_and_undoes_whole_model_commands() {
    let (mut baker, mut ed) = small_model();
    ed.color = 9;
    ed.command(&mut baker, Command::PaintAll);
    assert_eq!(colours(&baker), [9, 9]);
    // Select all, then invert: nothing is selected, so Fill fills the whole model.
    ed.select_all(&baker.file);
    assert_eq!(ed.selection.len(), 2);
    ed.invert_selection(&baker.file);
    assert!(ed.selection.is_empty());
    ed.command(&mut baker, Command::Fill);
    assert_eq!(baker.file.models[0].voxels.len(), 16);
    assert_eq!(baker.grid.voxel_count, 16);
    ed.undo(&mut baker);
    ed.undo(&mut baker);
    assert_eq!(colours(&baker), [3, 3]);
    assert_eq!(baker.grid.voxel_count, 2);
}

/// With a selection, Clear removes only the selected voxels and Fill fills the selection's box.
#[test]
fn commands_work_on_the_selection() {
    let (mut baker, mut ed) = small_model();
    ed.selection = [[0, 0, 0]].into_iter().collect();
    ed.command(&mut baker, Command::Clear);
    assert_eq!(baker.file.models[0].voxels, vec![[3, 1, 1, 3]]);
    ed.undo(&mut baker);
    ed.selection = [[0, 0, 0], [1, 1, 0]].into_iter().collect();
    ed.color = 7;
    ed.command(&mut baker, Command::Fill);
    assert_eq!(colours(&baker), [3, 3, 7, 7, 7]);
}

/// Flip mirrors the model along an axis; Loop shifts it one cell, wrapping round the edge.
#[test]
fn flip_and_loop() {
    let bytes = write_vox(&support::one("m", [4, 2, 1], &[[0, 0, 0, 7]]));
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    ed.enter(&baker, 2);
    ed.command(&mut baker, Command::Flip(0));
    assert_eq!(baker.file.models[0].voxels, vec![[3, 0, 0, 7]]);
    ed.command(&mut baker, Command::Loop(0));
    assert_eq!(baker.file.models[0].voxels, vec![[0, 0, 0, 7]]); // off the far edge, back in at 0
    ed.command(&mut baker, Command::Shift([2, 1, 0]));
    assert_eq!(baker.file.models[0].voxels, vec![[2, 1, 0, 7]]);
    // A quarter turn needs a square model here (any-angle turns are turn.rs's).
    assert!(ed.command(&mut baker, Command::RotateZ).is_empty());
    assert_eq!(baker.file.models[0].voxels, vec![[2, 1, 0, 7]]);
}

/// An empty 10³ model at the origin being edited, and a ray straight down onto its cell (x, y).
fn canvas() -> (SceneBaker, Editor) {
    let bytes = write_vox(&support::one("canvas", [10, 10, 10], &[]));
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    ed.enter(&baker, 2);
    (baker, ed)
}

fn down(x: f64, y: f64) -> Ray {
    // The model is centred on its translation: local 0 is world -5.
    Ray { o: [x - 5.0, y - 5.0, 100.0], d: [0.0, 0.0, -1.0], ortho: true }
}

fn floor(x: i32, y: i32) -> Target {
    Target { hit: [x, y, -1], normal: [0, 0, 1] }
}

fn cells(b: &SceneBaker) -> Vec<[i32; 3]> {
    let mut v: Vec<[i32; 3]> = b.file.models[0].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
    v.sort();
    v
}

/// The pointer's ray finds the floor cell it is over in an empty model.
#[test]
fn an_empty_model_is_built_on_its_floor() {
    let (baker, ed) = canvas();
    let r = down(1.5, 2.5);
    assert_eq!(ed.target(&baker, r.o, r.d), Some(floor(1, 2)));
    assert_eq!(ed.target(&baker, [50.0, 50.0, 100.0], r.d), None);
}

/// Mirror puts every voxel on the other side of the model's middle too: in a model 10 wide,
/// x = 1 mirrors to x = 8.
#[test]
fn mirror_draws_on_both_sides() {
    let (mut baker, mut ed) = canvas();
    ed.mirror = [true, false, false];
    ed.press(&mut baker, floor(1, 2), down(1.5, 2.5), Mods::default());
    ed.release();
    assert_eq!(cells(&baker), [[1, 2, 0], [8, 2, 0]]);
    ed.mirror = [true, true, false];
    ed.press(&mut baker, floor(4, 4), down(4.5, 4.5), Mods::default());
    ed.release();
    assert_eq!(cells(&baker).len(), 6);
    assert!(cells(&baker).contains(&[5, 5, 0]));
    // One stroke, mirrored or not, is one undo step.
    ed.undo(&mut baker);
    assert_eq!(cells(&baker), [[1, 2, 0], [8, 2, 0]]);
}

/// The Voxel brush's shapes: `size` is how many cells across; flat on the face or solid, square
/// or round.
#[test]
fn voxel_brush_shapes() {
    let mut ed = Editor::new();
    let n = |ed: &Editor| ed.voxel_shape([4, 4, 4], 2).len();
    ed.opts.size = 3;
    (ed.opts.round, ed.opts.solid) = (false, true);
    assert_eq!(n(&ed), 27);
    (ed.opts.round, ed.opts.solid) = (false, false);
    assert_eq!(n(&ed), 9);
    assert!(ed.voxel_shape([4, 4, 4], 2).iter().all(|c| c[2] == 4));
    (ed.opts.round, ed.opts.solid) = (true, true);
    assert_eq!(n(&ed), 19); // the cube without its 8 corners
    ed.opts.size = 5;
    (ed.opts.round, ed.opts.solid) = (true, false);
    assert_eq!(n(&ed), 21); // a disc 5 across
    ed.opts.size = 1;
    assert_eq!(ed.voxel_shape([4, 4, 4], 0), [[4, 4, 4]]);
}

/// Geometry: a rectangle is drawn as its outline from corner to corner, a circle is centred
/// where the drag started and passes through where it is now.
#[test]
fn geometry_rectangle_and_circle() {
    let (mut baker, mut ed) = canvas();
    ed.brush = Brush::Geometry;
    ed.opts.project = false;
    ed.opts.shape = Shape::Rect;
    ed.press(&mut baker, floor(1, 1), down(1.5, 1.5), Mods::default());
    ed.drag(&mut baker, None, down(5.5, 4.5), Mods::default());
    ed.release();
    let rect = cells(&baker);
    assert_eq!(rect.len(), 2 * 5 + 2 * 2); // a 5 × 4 outline
    assert!(rect.iter().all(|c| c[2] == 0 && (c[0] == 1 || c[0] == 5 || c[1] == 1 || c[1] == 4)));
    ed.undo(&mut baker);
    assert!(cells(&baker).is_empty());

    ed.opts.shape = Shape::Circle;
    ed.press(&mut baker, floor(5, 5), down(5.5, 5.5), Mods::default());
    ed.drag(&mut baker, None, down(8.5, 5.5), Mods::default());
    ed.release();
    let ring = cells(&baker);
    assert!(ring.contains(&[8, 5, 0]) && ring.contains(&[2, 5, 0]) && ring.contains(&[5, 8, 0]) && ring.contains(&[5, 2, 0]));
    assert!(!ring.contains(&[5, 5, 0]));
    assert!(ring.iter().all(|c| {
        let r2 = (c[0] - 5).pow(2) + (c[1] - 5).pow(2);
        c[2] == 0 && (5..=13).contains(&r2)
    }));
}

/// The Face brush pulls out the flat region of one colour under the pointer; with its colour
/// switch off, neighbours of any colour join in.
#[test]
fn face_brush_extrudes_the_same_coloured_face() {
    let bytes = write_vox(&support::one("m", [6, 6, 6], &[[1, 1, 0, 3], [2, 1, 0, 3], [3, 1, 0, 5]]));
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    ed.enter(&baker, 2);
    ed.brush = Brush::Face;
    ed.color = 3;
    let top = Target { hit: [1, 1, 0], normal: [0, 0, 1] };
    // The model is 6 wide, centred: local 0 is world -3. Press on the face, then drag one layer
    // up (a level ray from the side at height 1.6 above the model's floor).
    let press = Ray { o: [1.5 - 3.0, 1.5 - 3.0, 100.0], d: [0.0, 0.0, -1.0], ortho: true };
    let side = Ray { o: [-50.0, 1.5 - 3.0, 1.6 - 3.0], d: [1.0, 0.0, 0.0], ortho: false };
    ed.press(&mut baker, top, press, Mods::default());
    ed.drag(&mut baker, None, side, Mods::default());
    ed.release();
    let added: Vec<[i32; 3]> = cells(&baker).into_iter().filter(|c| c[2] == 1).collect();
    assert_eq!(added, [[1, 1, 1], [2, 1, 1]]);
    ed.undo(&mut baker);
    ed.opts.face_colour = false;
    ed.press(&mut baker, top, press, Mods::default());
    ed.drag(&mut baker, None, side, Mods::default());
    ed.release();
    assert_eq!(cells(&baker).into_iter().filter(|c| c[2] == 1).count(), 3);
}

/// Region tools: every voxel of the colour, or only the ones touching through faces.
#[test]
fn region_by_colour_or_connected() {
    let bytes = write_vox(&support::one("m", [5, 5, 5], &[[0, 0, 0, 1], [1, 0, 0, 1], [1, 0, 1, 2], [4, 4, 4, 1]]));
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    ed.enter(&baker, 2);
    ed.opts.same_colour = true;
    assert_eq!(ed.region(&baker.file, [0, 0, 0]).len(), 3);
    ed.opts.same_colour = false;
    assert_eq!(ed.region(&baker.file, [0, 0, 0]).len(), 2);
    assert!(ed.region(&baker.file, [2, 2, 2]).is_empty());
}

/// The shipped asset library: every asset in the index parses, holds the voxel count the index
/// says, and survives being copied out and pasted into an empty scene.
#[test]
fn library_assets_are_valid_and_survive_copy_and_paste() {
    let dir = support::repo_root().join("rust/app/assets/library");
    let index: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("index.json")).unwrap()).unwrap();
    let assets = index["assets"].as_array().unwrap();
    assert!(assets.len() >= 20, "{} assets", assets.len());
    for a in assets {
        let id = a["id"].as_str().unwrap();
        let file = vox::parse(&std::fs::read(dir.join(format!("{id}.vox"))).unwrap()).unwrap();
        assert_eq!(count(&file) as u64, a["voxels"].as_u64().unwrap(), "{id}");
        let frag = objects::extract(&file, &objects::children_at(&file, &[]));
        let mut empty = vox::parse(&write_vox(&SceneSpec::default())).unwrap();
        empty.palette = file.palette;
        let new = objects::insert(&mut empty, &[], &frag);
        assert!(!new.is_empty(), "{id}");
        assert_eq!(count(&empty) as u64, a["voxels"].as_u64().unwrap(), "{id}: pasted");
    }
}

// ---- Setting defaults: the app's schema against the renderer crate's fallbacks ----

/// One `s.num("key", fallback)` (or `.boolean`, `.string`, `.vec`) in a source file.
#[derive(Debug)]
struct Read {
    key: String,
    fallback: Option<serde_json::Value>,
    place: String,
}

/// The fallback as a JSON value: a number, true / false, a string, `[a, b, c]` or `[a; 3]`.
/// None when it isn't a literal.
fn literal(kind: &str, text: &str) -> Option<serde_json::Value> {
    let t = text.trim();
    let num = |s: &str| s.trim().trim_end_matches("f64").trim_end_matches('_').parse::<f64>().ok();
    match kind {
        "num" => num(t).map(|v| serde_json::json!(v)),
        "boolean" => t.parse::<bool>().ok().map(|v| serde_json::json!(v)),
        "string" => t.strip_prefix('"').and_then(|s| s.strip_suffix('"')).map(|s| serde_json::json!(s)),
        _ => {
            let inner = t.strip_prefix('[')?.strip_suffix(']')?;
            if let Some((v, n)) = inner.split_once(';') {
                let v = num(v)?;
                return (n.trim() == "3").then(|| serde_json::json!([v, v, v]));
            }
            let parts: Option<Vec<f64>> = inner.split(',').map(num).collect();
            parts.filter(|p| p.len() == 3).map(|p| serde_json::json!(p))
        }
    }
}

/// Every settings read with a fallback in the Rust sources of `dir` (test modules left out).
fn settings_reads(dir: &std::path::Path) -> Vec<Read> {
    let mut out = vec![];
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rs")).collect();
    files.sort();
    for path in files {
        if path.file_name().is_some_and(|n| n == "ported_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            for kind in ["num", "boolean", "string", "vec"] {
                let call = format!(".{kind}(\"");
                let mut rest = line;
                while let Some(i) = rest.find(&call) {
                    rest = &rest[i + call.len()..];
                    let Some(q) = rest.find('"') else { break };
                    let key = &rest[..q];
                    let Some(args) = rest[q + 1..].trim_start().strip_prefix(',') else { continue };
                    // The fallback runs to the call's closing bracket.
                    let mut depth = 0;
                    let mut end = args.len();
                    for (k, ch) in args.char_indices() {
                        match ch {
                            '(' | '[' => depth += 1,
                            ')' | ']' if depth == 0 => {
                                end = k;
                                break;
                            }
                            ')' | ']' => depth -= 1,
                            _ => {}
                        }
                    }
                    if key.contains('.') || key == "lights" {
                        out.push(Read { key: key.to_string(), fallback: literal(kind, &args[..end]), place: format!("{}:{}", path.file_name().unwrap().to_string_lossy(), n + 1) });
                    }
                }
            }
        }
    }
    out
}

fn same(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a.as_array(), b.as_array()) {
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-12,
            _ => a == b,
        },
    }
}

/// Settings the renderer crate reads that the app's schema has no field for, so the renderer's
/// fallback is what the app renders with. Add a key here only after checking that is intended.
const RENDERER_ONLY: [&str; 5] = [
    // The lights live in their own panel and the scene's sidecar, not in a schema field.
    "lights",
    "lights.on",
    // Set by the Palette field with `pixel.palette`, and by the Image section's Colour grade row.
    "pixel.colors",
    "post.lut",
    // The frame, for film grain: the app's is its timeline's (`time`), put in for exports.
    "anim.frame",
];

/// The app writes every schema default into the settings it renders and sends to the farm with,
/// while the renderer crate (and so `prism render` and the scoreboard) falls back to the default
/// written at each `s.num("key", default)`. The two must agree, or the app renders a different
/// picture from the one that was measured (as happened with `atm.intensity` 0.8 against 1.0).
#[test]
fn schema_defaults_match_the_renderer_fallbacks() {
    let renderer = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src");
    let reads = settings_reads(&renderer);
    assert!(reads.len() > 60, "only {} settings reads found in {}: has the scan gone stale?", reads.len(), renderer.display());
    let defaults = crate::schema::defaults();
    let mut problems = vec![];
    let mut first: std::collections::BTreeMap<&str, &Read> = Default::default();
    for r in &reads {
        let Some(fallback) = &r.fallback else {
            problems.push(format!("{} ({}): the fallback isn't a literal, so it can't be checked", r.key, r.place));
            continue;
        };
        match first.get(r.key.as_str()) {
            Some(f) if !same(f.fallback.as_ref().unwrap(), fallback) => problems.push(format!("{}: renderer falls back to {} at {} but {} at {}", r.key, f.fallback.as_ref().unwrap(), f.place, fallback, r.place)),
            Some(_) => continue,
            None => {
                first.insert(&r.key, r);
            }
        }
        match defaults.0.get(&r.key) {
            // The app's own sampling preferences start differently on purpose (see below).
            Some(d) if app_sampling_defaults().iter().any(|(k, v)| *k == r.key && same(d, v)) => {}
            Some(d) if !same(d, fallback) => problems.push(format!("{}: app default {} but renderer fallback {} ({})", r.key, d, fallback, r.place)),
            Some(_) => {}
            None if RENDERER_ONLY.contains(&r.key.as_str()) => {}
            None => problems.push(format!("{}: read by the renderer (fallback {}, {}) but not in the app's schema", r.key, fallback, r.place)),
        }
    }
    for k in RENDERER_ONLY {
        if !first.contains_key(k) || defaults.0.contains_key(k) {
            problems.push(format!("{k}: listed as renderer-only but no longer is"));
        }
    }
    assert!(problems.is_empty(), "setting defaults disagree:\n  {}", problems.join("\n  "));
}

/// Exempt from the guard above, on purpose (0.14.1): the bounce counts and the MIS-Reflect,
/// MIS-Scatter and TR-Shadow switches are app preferences (prefs.rs), remembered between runs
/// and kept across files, and a fresh install starts with what Tim always renders with rather
/// than MagicaVoxel's. The renderer crate keeps MagicaVoxel's fallbacks (`prism render` and
/// tools/match-score.py pass their own settings), and the app always sends all of these
/// explicitly to the renderer, the exports and the farm, so the two never mix. Only these exact
/// values are exempt: any other difference still fails. (rt.energy, the seventh preference, is
/// 3 on both sides.)
fn app_sampling_defaults() -> [(&'static str, serde_json::Value); 6] {
    use serde_json::json;
    [("rt.diffuse", json!(10.0)), ("rt.specular", json!(10.0)), ("rt.scatter", json!(10.0)), ("rt.misReflect", json!(true)), ("rt.misScatter", json!(true)), ("rt.trShadow", json!(true))]
}

/// The app's own code reads settings with fallbacks too; where the schema has the key, a
/// different fallback is at best dead and at worst a second opinion.
#[test]
fn app_fallbacks_match_the_schema() {
    let defaults = crate::schema::defaults();
    let mut problems = vec![];
    for r in settings_reads(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")) {
        if let (Some(d), Some(f)) = (defaults.0.get(&r.key), &r.fallback) {
            if !same(d, f) && !APP_FALLBACKS_THAT_DIFFER.contains(&(r.key.as_str(), f.to_string().as_str())) {
                problems.push(format!("{}: app default {} but read with fallback {} at {}", r.key, d, f, r.place));
            }
        }
    }
    assert!(problems.is_empty(), "app fallbacks disagree with the schema:\n  {}", problems.join("\n  "));
}

/// (key, fallback) pairs in the app's code that differ from the schema on purpose.
/// These are never used (the app's settings always hold every schema default): they are reads
/// for the log, the camera gizmo and the assistant's state report.
const APP_FALLBACKS_THAT_DIFFER: [(&str, &str); 4] = [("cam.yaw", "0.0"), ("cam.pitch", "0.0"), ("cam.distance", "0.0"), ("out.resolution", "\"\"")];

// ---- Assistant tools (test/assistant.test.ts: "every tool has a schema and a handler") ----

/// Every tool the assistant is offered has an object schema, a description, a name of its own,
/// and a handler: its name is matched somewhere in `run_tool` (which needs the whole app, so
/// the handlers themselves can't be called from a unit test; this reads the source instead).
#[test]
fn every_assistant_tool_has_a_schema_and_a_handler() {
    let defs = crate::tools::defs();
    let defs = defs.as_array().unwrap();
    assert!(defs.len() >= 25);
    let source = include_str!("tools.rs");
    let handlers = &source[source.find("pub fn run_tool").unwrap()..source.find("#[cfg(test)]").unwrap()];
    let mut names = std::collections::BTreeSet::new();
    for d in defs {
        let name = d["name"].as_str().unwrap();
        assert!(names.insert(name), "{name} is defined twice");
        assert_eq!(d["inputSchema"]["type"], "object", "{name}");
        assert!(d["description"].as_str().is_some_and(|t| t.len() > 20), "{name}");
        assert!(handlers.contains(&format!("\"{name}\"")), "{name} has no handler in run_tool");
    }
}
