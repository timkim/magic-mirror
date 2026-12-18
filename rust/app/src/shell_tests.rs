//! New scene, the way the app uses it (app.rs `start_empty` and `save`): the new scene opens in
//! the world view, its solid model (filled with the palette's first colour) can be opened for editing and built
//! in, and it saves through the normal save
//! path into a file that reads back the same and keeps MagicaVoxel's node order.

use crate::edit::{Editor, Undone};
use crate::objects;
use magic_prism::scene::{placements, SceneBaker};
use magic_prism::vox::{self, Node};
use magic_prism::vox_write::{new_scene, save, Changes};

/// The ids of the node chunks, in file order.
fn node_ids(bytes: &[u8]) -> Vec<i32> {
    let file = vox::parse(bytes).unwrap();
    file.chunks.iter().filter(|c| matches!(&c.id, b"nTRN" | b"nGRP" | b"nSHP")).map(|c| i32::from_le_bytes(bytes[c.start + 12..c.start + 16].try_into().unwrap())).collect()
}

#[test]
fn a_new_scene_opens_in_the_world_view_with_its_model_selected() {
    let bytes = new_scene();
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    // One object at the top level, named "model", in the outliner and on layer 0.
    let top = objects::children_at(&baker.file, &[]);
    assert_eq!(top, vec![2]);
    assert_eq!(crate::edit::name_of(&baker.file, 2), "model");
    assert_eq!(crate::outliner::build(&baker.file).len(), 1);
    assert!(matches!(baker.file.nodes.get(&2), Some(Node::Transform { layer: 0, .. })));
    assert_eq!(magic_prism::scene::animation_length(&baker.file), 0);
    // Its model is a solid 40-cube of colour 1: 64,000 voxels (the status bar's count).
    assert_eq!(baker.grid.voxel_count, 64_000);
    assert_eq!(baker.file.models[0].voxels.len(), 64_000);
    assert!(baker.file.models[0].voxels.iter().all(|v| v[3] == 1));
    // It has MagicaVoxel's render settings at their defaults and no stored camera or camera
    // keys, so the app frames the model itself.
    let from_file = magic_prism::vox_settings::settings_from_vox(&baker.file);
    assert_eq!(from_file["sky.mode"], "uniform");
    assert!(!from_file.contains_key("cam.target") && !from_file.contains_key("cam.keys"));
    assert!(magic_prism::vox_settings::stored_camera_slots(&baker.file).is_empty());
    // It opens in the world view with the model selected, not being edited (app.rs
    // `finish_loading`); a double-click then opens it for editing like any model.
    let mut ed = Editor::new();
    crate::world::open_in_world(&mut ed, &baker, true);
    assert!(ed.editing.is_none() && ed.selected == Some(2));
    ed.enter(&baker, 2);
    assert_eq!(ed.editing.as_ref().map(|e| e.node), Some(2));
    // Opening it isn't a change to save.
    assert!(ed.changed_models.is_empty() && !ed.changed_graph);
    assert!(objects::bake_eases(&baker.file).is_none());
}

#[test]
fn building_in_a_new_scene_saves_and_reads_back() {
    let bytes = new_scene();
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    let model = placements(&baker.file, 0)[0].1.model;
    // Carve out a corner, repaint the opposite one and one in the middle of the floor; a cell
    // set to the colour it already has is no change.
    let cells = [([0, 0, 0], 0u8), ([39, 39, 39], 216), ([20, 20, 0], 37), ([5, 5, 5], 1)];
    assert_eq!(ed.set_cells(&mut baker, model, &cells).1, 3);
    assert_eq!(baker.grid.voxel_count, 63_999);
    assert!(ed.changed_models.contains(&model));
    // The save the app makes (app.rs `save`): only what changed.
    let saved = save(&bytes, &baker.file, &Changes { models: ed.changed_models.clone(), graph: ed.changed_graph, ..Default::default() });
    let again = vox::parse(&saved).unwrap();
    assert_eq!(again.models.len(), 1);
    assert_eq!(again.models[0].size, [40, 40, 40]);
    assert_eq!(again.models[0].voxels.len(), 63_999);
    let colour = |p: [u8; 3]| again.models[0].voxels.iter().find(|v| v[..3] == p).map(|v| v[3]);
    assert_eq!((colour([0, 0, 0]), colour([39, 39, 39]), colour([20, 20, 0]), colour([5, 5, 5])), (None, Some(216), Some(37), Some(1)));
    assert_eq!(again.palette, baker.file.palette);
    assert_eq!(node_ids(&saved), vec![0, 1, 2, 3]);
    // The same world, voxel for voxel.
    let b2 = SceneBaker::new(again, 0).unwrap();
    assert!(b2.grid.to_dense() == baker.grid.to_dense());
    assert_eq!(b2.grid.origin, baker.grid.origin);
    // Saving the saved file with nothing changed gives the same bytes (later saves copy from it).
    assert!(save(&saved, &vox::parse(&saved).unwrap(), &Changes::default()) == saved);
    // Undo takes the scene back to the solid cube it opened as.
    assert!(matches!(ed.undo(&mut baker), Undone::Voxels(_)));
    assert_eq!(baker.grid.voxel_count, 64_000);
    assert!(baker.file.models[0].voxels.iter().all(|v| v[3] == 1));
}

/// Adding a second model and a layer to a new scene (a whole-graph save) keeps the ids in
/// MagicaVoxel's order: sequential, depth-first.
#[test]
fn a_new_scene_grows_in_magicavoxels_node_order() {
    let bytes = new_scene();
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    let snap = ed.snapshot(&baker.file);
    let node = objects::add_model(&mut baker.file, &[], [8, 8, 8], [60, 0, 0], 0).unwrap();
    ed.commit_graph(snap, &baker.file);
    assert!(objects::add_layer(&mut baker.file).is_some());
    let mut baker = baker.rebuild_all().unwrap();
    let model = placements(&baker.file, 0).iter().find(|p| p.0 == vec![node]).unwrap().1.model;
    ed.set_cells(&mut baker, model, &[([0, 0, 0], 5)]);
    let saved = save(&bytes, &baker.file, &Changes { models: ed.changed_models.clone(), graph: true, layers: true, ..Default::default() });
    assert_eq!(node_ids(&saved), vec![0, 1, 2, 3, 4, 5]);
    let again = vox::parse(&saved).unwrap();
    assert_eq!(again.models.len(), 2);
    // (All 16 of MagicaVoxel's layers are in the file; adding one names the next free one.)
    assert_eq!(again.layers.len(), 16);
    assert_eq!(again.layers[1].1.get("_name").map(|s| s.as_str()), Some("Layer 1"));
    assert_eq!(objects::children_at(&again, &[]).len(), 2);
    // Each transform is followed by its own shape (depth-first).
    for t in [2, 4] {
        assert!(matches!(again.nodes.get(&t), Some(Node::Transform { child, .. }) if *child == t + 1));
        assert!(matches!(again.nodes.get(&(t + 1)), Some(Node::Shape { .. })));
    }
    assert_eq!(SceneBaker::new(again, 0).unwrap().grid.voxel_count, 64_001);
}

/// The save the app makes for render settings (app.rs `save`): a new scene whose sky was
/// switched to Atmosphere, with a lower sun and some fog, opens again that way, and the file
/// still has MagicaVoxel's whole set of chunks with only those three render settings rewritten.
/// The bounce counts (an app preference) are not part of it.
#[test]
fn a_new_scene_keeps_its_render_settings() {
    use magic_prism::vox_settings::{settings_fingerprint, settings_from_vox, settings_to_vox};
    let bytes = new_scene();
    let mut file = vox::parse(&bytes).unwrap();
    // As finish_loading does: the schema's defaults, then the file's values.
    let open = |file: &magic_prism::vox::VoxFile| {
        let mut s = crate::schema::defaults();
        for (k, v) in settings_from_vox(file) {
            s.set(&k, v);
        }
        s
    };
    let mut s = open(&file);
    let opened = settings_fingerprint(&s);
    // Only opened: nothing to save, nothing written.
    assert!(!settings_to_vox(&mut file, &s));
    s.set("sky.mode", serde_json::json!("atmosphere"));
    s.set("sun.pitch", serde_json::json!(20.0));
    s.set("fog.density", serde_json::json!(0.25));
    assert!(settings_fingerprint(&s) != opened);
    let look = settings_fingerprint(&s);
    s.set("rt.diffuse", serde_json::json!(10.0));
    s.set("rt.trShadow", serde_json::json!(true));
    assert_eq!(settings_fingerprint(&s), look);
    assert!(settings_to_vox(&mut file, &s));
    let saved = save(&bytes, &file, &Changes { render_objects: true, ..Default::default() });
    let again = vox::parse(&saved).unwrap();
    let back = open(&again);
    let value = |k: &str| back.0[k].clone();
    assert_eq!((value("sky.mode"), value("sun.pitch"), value("sun.yaw"), value("fog.density")), (serde_json::json!("atmosphere"), serde_json::json!(20.0), serde_json::json!(50.0), serde_json::json!(0.25)));
    // The file's bounces are still MagicaVoxel's defaults.
    assert_eq!(again.render_object("_bounce").unwrap()["_diffuse"], "2");
    assert_eq!(settings_fingerprint(&back), settings_fingerprint(&s));
    assert_eq!(saved.len(), bytes.len() + 3, "only fog's \"_d\" grew, from 0 to 0.25");
    let differing = again.chunks.iter().zip(&file.chunks).filter(|(a, b)| saved[a.start..a.end] != bytes[b.start..b.end]).count();
    assert_eq!((again.chunks.len(), differing), (file.chunks.len(), 3));
    // The camera moving (orbiting, or camera keys playing) is not a render setting to save.
    let mut moved = open(&again);
    moved.set("cam.yaw", serde_json::json!(10.0));
    moved.set("cam.fov", serde_json::json!(60.0));
    assert_eq!(settings_fingerprint(&moved), settings_fingerprint(&back));
}

/// What the app does with what an undo, redo or History jump did to the scene (app.rs
/// `undone`): place the objects again, or rebuild the grid when it has to.
fn show_undone(baker: &mut SceneBaker, ed: &mut Editor, r: Undone) {
    fn graph(r: &Undone) -> bool {
        match r {
            Undone::Graph | Undone::Layers => true,
            Undone::Multi(all) => all.iter().any(graph),
            _ => false,
        }
    }
    if std::mem::take(&mut ed.model_replaced) || (graph(&r) && baker.reposition().is_none()) {
        *baker = SceneBaker::new(baker.file.clone(), 0).unwrap();
    }
    ed.sync_editing(baker);
}

/// The whole scene as a file, everything written (each model's voxels in one order: undo and
/// redo can leave the same voxels listed in another).
fn whole(bytes: &[u8], baker: &SceneBaker) -> Vec<u8> {
    let mut file = baker.file.clone();
    for m in &mut file.models {
        m.voxels.sort_unstable();
    }
    save(bytes, &file, &Changes { models: (0..file.models.len()).collect(), palette: true, cameras: true, layers: true, render_objects: true, materials: true, graph: true })
}

/// History jumps (the History panel's rows, Step back and forward) land on exactly the scene
/// each row stands for, saved byte for byte; a new step after jumping back drops the steps that
/// were undone.
#[test]
fn history_jumps_land_on_the_exact_state() {
    let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    let mut states = vec![whole(&bytes, &baker)];
    let top = objects::children_at(&baker.file, &[]);
    let placed = |baker: &mut SceneBaker| {
        if baker.reposition().is_none() {
            *baker = SceneBaker::new(baker.file.clone(), 0).unwrap();
        }
    };
    // Voxels, a move, a new model drawn in, a colour, a layer name, a delete, voxels again.
    ed.set_cells(&mut baker, 0, &[([0, 0, 0], 9), ([1, 1, 1], 0)]);
    states.push(whole(&bytes, &baker));
    let snap = ed.snapshot(&baker.file);
    objects::translate(&mut baker.file, &[top[0]], [5, 0, 2], 0);
    ed.commit_graph(snap, &baker.file);
    placed(&mut baker);
    states.push(whole(&bytes, &baker));
    let snap = ed.snapshot(&baker.file);
    objects::add_model(&mut baker.file, &[], [6, 6, 6], [40, 40, 3], 0).unwrap();
    ed.commit_graph(snap, &baker.file);
    placed(&mut baker);
    states.push(whole(&bytes, &baker));
    let m = baker.file.models.len() - 1;
    ed.set_cells(&mut baker, m, &[([2, 2, 2], 12), ([3, 3, 3], 12)]);
    states.push(whole(&bytes, &baker));
    ed.set_palette(&mut baker.file, 12, [10, 200, 30, 255], None);
    ed.seal_palette();
    states.push(whole(&bytes, &baker));
    let before = crate::edit::layer_state(&baker.file);
    objects::rename_layer(&mut baker.file, 0, "ground");
    ed.push_layers(before, crate::edit::layer_state(&baker.file));
    states.push(whole(&bytes, &baker));
    let snap = ed.snapshot(&baker.file);
    objects::delete(&mut baker.file, &[*top.last().unwrap()]);
    ed.commit_graph(snap, &baker.file);
    placed(&mut baker);
    states.push(whole(&bytes, &baker));
    ed.set_cells(&mut baker, 0, &[([0, 0, 0], 3)]);
    states.push(whole(&bytes, &baker));
    let n = states.len() - 1;
    assert_eq!(ed.history_steps().count(), n);
    // Back and forth by various amounts.
    for to in [5, 1, 8, 0, 3, n, 2, 7, 4, n] {
        let r = ed.jump(&mut baker, to);
        show_undone(&mut baker, &mut ed, r);
        assert_eq!(ed.history_done(), to);
        assert!(whole(&bytes, &baker) == states[to], "the scene after a jump to {to} isn't the state saved there");
        assert_eq!(baker.grid.voxel_count, SceneBaker::new(baker.file.clone(), 0).unwrap().grid.voxel_count, "the grid follows (jump to {to})");
    }
    // Back 3, then something new: the 3 are gone.
    let r = ed.jump(&mut baker, n - 3);
    show_undone(&mut baker, &mut ed, r);
    ed.set_cells(&mut baker, 0, &[([2, 0, 0], 7)]);
    assert_eq!((ed.history_steps().count(), ed.history_done()), (n - 2, n - 2));
    assert!(!ed.can_redo());
    let r = ed.jump(&mut baker, n - 3);
    show_undone(&mut baker, &mut ed, r);
    assert!(whole(&bytes, &baker) == states[n - 3]);
}

/// How long a 50-step History jump takes on a big scene (64 tiles of 64 × 64 × 48, about 6
/// million voxels, with a move, a voxel edit and a colour each round), against 50 single undos
/// each followed by what the app does after it. Run with --ignored --nocapture.
#[test]
#[ignore]
fn history_jump_timing_on_a_big_scene() {
    use std::time::Instant;
    let mut objs = vec![];
    for gx in 0..8 {
        for gy in 0..8 {
            let mut voxels = vec![];
            for x in 0..64u8 {
                for y in 0..64u8 {
                    let h = 12 + ((x as i32 * 7 + y as i32 * 3 + gx * 5 + gy) % 36) as u8;
                    for z in 0..h {
                        voxels.push([x, y, z, 1 + ((x / 8 + y / 8 + z / 6) % 200)]);
                    }
                }
            }
            objs.push(magic_prism::vox_write::NewObject { name: format!("tile {gx} {gy}"), size: [64, 64, 48], voxels, translation: Some([gx * 64 + 32 - 256, gy * 64 + 32 - 256, 24]), rotation: None });
        }
    }
    let bytes = magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene { objects: objs, ..Default::default() });
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let voxels = baker.grid.voxel_count;
    let mut ed = Editor::new();
    let top = objects::children_at(&baker.file, &[]);
    let mut i = 0;
    while ed.undo_len() < 50 {
        match i % 3 {
            0 => {
                let snap = ed.snapshot(&baker.file);
                objects::translate(&mut baker.file, &[top[i % top.len()]], [0, 0, 1], 0);
                ed.commit_graph(snap, &baker.file);
                if baker.reposition().is_none() {
                    baker = SceneBaker::new(baker.file.clone(), 0).unwrap();
                }
            }
            1 => {
                ed.set_cells(&mut baker, i % 64, &[([1, 1, 47], 9), ([2, 2, 47], 9), ([3, 3, 0], 0)]);
            }
            _ => {
                ed.set_palette(&mut baker.file, 1 + i % 200, [i as u8, 0, 0, 255], None);
                ed.seal_palette();
            }
        }
        i += 1;
    }
    let state = whole(&bytes, &baker);
    let t = Instant::now();
    let r = ed.jump(&mut baker, 0);
    let jump_back = t.elapsed();
    show_undone(&mut baker, &mut ed, r);
    let back_total = t.elapsed();
    let t = Instant::now();
    let r = ed.jump(&mut baker, 50);
    let jump_fwd = t.elapsed();
    show_undone(&mut baker, &mut ed, r);
    let fwd_total = t.elapsed();
    assert!(whole(&bytes, &baker) == state);
    // The old way: Ctrl+Z 50 times, the app refreshing after each.
    let t = Instant::now();
    for _ in 0..50 {
        let r = ed.undo(&mut baker);
        show_undone(&mut baker, &mut ed, r);
    }
    let singles = t.elapsed();
    println!("{voxels} voxels, 64 objects: 50-step jump back {jump_back:?} (+ the app's refresh: {back_total:?}), forward {jump_fwd:?} ({fwd_total:?}); 50 single undos with a refresh each: {singles:?}");
}
