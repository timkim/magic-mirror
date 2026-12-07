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
