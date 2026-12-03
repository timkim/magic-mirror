//! New scene, the way the app uses it (app.rs `start_empty` and `save`): the empty scene opens,
//! its blank model can be opened for editing and built in, and it saves through the normal save
//! path into a file that reads back the same and keeps MagicaVoxel's node order.

use crate::edit::{Editor, Undone};
use crate::objects;
use magic_prism::scene::{placements, SceneBaker};
use magic_prism::vox::{self, Node};
use magic_prism::vox_write::{empty_scene, save, Changes};

/// The ids of the node chunks, in file order.
fn node_ids(bytes: &[u8]) -> Vec<i32> {
    let file = vox::parse(bytes).unwrap();
    file.chunks.iter().filter(|c| matches!(&c.id, b"nTRN" | b"nGRP" | b"nSHP")).map(|c| i32::from_le_bytes(bytes[c.start + 12..c.start + 16].try_into().unwrap())).collect()
}

#[test]
fn a_new_scene_opens_with_its_model_ready_to_edit() {
    let bytes = empty_scene();
    let baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    // One object at the top level, named "model", in the outliner and on layer 0.
    let top = objects::children_at(&baker.file, &[]);
    assert_eq!(top, vec![2]);
    assert_eq!(crate::edit::name_of(&baker.file, 2), "model");
    assert_eq!(crate::outliner::build(&baker.file).len(), 1);
    assert!(matches!(baker.file.nodes.get(&2), Some(Node::Transform { layer: 0, .. })));
    assert_eq!(magic_prism::scene::animation_length(&baker.file), 0);
    // Nothing in it reads as render settings or a camera: the app's defaults apply.
    assert!(magic_prism::vox_settings::settings_from_vox(&baker.file).is_empty());
    // It opens for editing like any model.
    let mut ed = Editor::new();
    ed.select_only(Some(2));
    ed.enter(&baker, 2);
    assert_eq!(ed.editing.as_ref().map(|e| e.node), Some(2));
    // Opening it isn't a change to save.
    assert!(ed.changed_models.is_empty() && !ed.changed_graph);
    assert!(objects::bake_eases(&baker.file).is_none());
}

#[test]
fn building_in_a_new_scene_saves_and_reads_back() {
    let bytes = empty_scene();
    let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
    let mut ed = Editor::new();
    let model = placements(&baker.file, 0)[0].1.model;
    // Voxels in the corners of the model and one in the middle, in palette colours.
    let cells = [([0, 0, 0], 1u8), ([39, 39, 39], 216), ([20, 20, 0], 37)];
    assert_eq!(ed.set_cells(&mut baker, model, &cells).1, 3);
    assert_eq!(baker.grid.voxel_count, 3);
    assert!(ed.changed_models.contains(&model));
    // The save the app makes (app.rs `save`): only what changed.
    let saved = save(&bytes, &baker.file, &Changes { models: ed.changed_models.clone(), graph: ed.changed_graph, ..Default::default() });
    let again = vox::parse(&saved).unwrap();
    assert_eq!(again.models.len(), 1);
    assert_eq!(again.models[0].size, [40, 40, 40]);
    assert_eq!(again.models[0].voxels.len(), 3);
    assert_eq!(again.palette, baker.file.palette);
    assert_eq!(node_ids(&saved), vec![0, 1, 2, 3]);
    // The same world, voxel for voxel.
    let b2 = SceneBaker::new(again, 0).unwrap();
    assert!(b2.grid.to_dense() == baker.grid.to_dense());
    assert_eq!(b2.grid.origin, baker.grid.origin);
    // Saving the saved file with nothing changed gives the same bytes (later saves copy from it).
    assert!(save(&saved, &vox::parse(&saved).unwrap(), &Changes::default()) == saved);
    // Undo takes the scene back to empty.
    assert!(matches!(ed.undo(&mut baker), Undone::Voxels(_)));
    assert_eq!(baker.grid.voxel_count, 0);
}

/// Adding a second model and a layer to a new scene (a whole-graph save) keeps the ids in
/// MagicaVoxel's order: sequential, depth-first.
#[test]
fn a_new_scene_grows_in_magicavoxels_node_order() {
    let bytes = empty_scene();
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
    assert_eq!(again.layers.len(), 2);
    assert_eq!(objects::children_at(&again, &[]).len(), 2);
    // Each transform is followed by its own shape (depth-first).
    for t in [2, 4] {
        assert!(matches!(again.nodes.get(&t), Some(Node::Transform { child, .. }) if *child == t + 1));
        assert!(matches!(again.nodes.get(&(t + 1)), Some(Node::Shape { .. })));
    }
    assert_eq!(SceneBaker::new(again, 0).unwrap().grid.voxel_count, 1);
}
