//! Scene graph operations for the world view: move, duplicate, delete, add and hide objects.
//! Paths are transform node ids from the top level down to the object (as the editor's focus
//! plus the selected node).

use magic_prism::scene::{apply, mul_rot, pose_at};
use magic_prism::vox::{Dict, Model, Node, Rot3, TransformFrame, VoxFile, IDENTITY};

/// The group node holding the object at the end of `path`.
pub fn parent_group(file: &VoxFile, path: &[i32]) -> Option<i32> {
    let parent_transform = if path.len() >= 2 { path[path.len() - 2] } else { 0 };
    match file.nodes.get(&parent_transform)? {
        Node::Transform { child, .. } if matches!(file.nodes.get(child), Some(Node::Group { .. })) => Some(*child),
        _ => None,
    }
}

/// World rotation and translation of the coordinate frame the last node in `path` lives in.
pub fn parent_pose(file: &VoxFile, path: &[i32], time: i32) -> (Rot3, [i32; 3]) {
    let mut rot = IDENTITY;
    let mut tr = [0; 3];
    let chain = std::iter::once(0).chain(path[..path.len().saturating_sub(1)].iter().copied());
    for id in chain {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get(&id) {
            let (r, t) = pose_at(frames, time);
            let tt = apply(&rot, t);
            tr = [tr[0] + tt[0], tr[1] + tt[1], tr[2] + tt[2]];
            rot = mul_rot(&rot, &r);
        }
    }
    (rot, tr)
}

fn transpose(r: &Rot3) -> Rot3 {
    [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]]
}

/// Move an object by a world offset (every keyframe moves with it).
pub fn translate(file: &mut VoxFile, path: &[i32], world: [i32; 3], time: i32) {
    let Some(&node) = path.last() else { return };
    let (rot, _) = parent_pose(file, path, time);
    let local = apply(&transpose(&rot), world);
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
        for f in frames.iter_mut() {
            for (t, d) in f.translation.iter_mut().zip(local) {
                *t += d;
            }
        }
    }
}

fn next_id(file: &VoxFile) -> i32 {
    file.nodes.keys().copied().max().unwrap_or(0) + 1
}

/// Copy a subtree with new ids (and copies of its models). Returns the new root id.
fn copy_subtree(file: &mut VoxFile, id: i32) -> Option<i32> {
    let node = file.nodes.get(&id)?.clone();
    let new = next_id(file);
    // Reserve the id before recursing.
    file.nodes.insert(new, node.clone());
    let copied = match node {
        Node::Transform { attrs, child, layer, frames } => {
            let c = copy_subtree(file, child).unwrap_or(-1);
            Node::Transform { attrs, child: c, layer, frames }
        }
        Node::Group { attrs, children } => {
            let kids = children.iter().filter_map(|&c| copy_subtree(file, c)).collect();
            Node::Group { attrs, children: kids }
        }
        Node::Shape { attrs, models, model_attrs } => {
            let models = models
                .iter()
                .map(|&(m, f)| {
                    let copy = file.models.get(m as usize).cloned();
                    match copy {
                        Some(model) => {
                            file.models.push(model);
                            ((file.models.len() - 1) as i32, f)
                        }
                        None => (m, f),
                    }
                })
                .collect();
            Node::Shape { attrs, models, model_attrs }
        }
    };
    file.nodes.insert(new, copied);
    Some(new)
}

/// Duplicate an object next to the original; returns the copy's node.
pub fn duplicate(file: &mut VoxFile, path: &[i32]) -> Option<i32> {
    let node = *path.last()?;
    let group = parent_group(file, path)?;
    let copy = copy_subtree(file, node)?;
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&group) {
        let at = children.iter().position(|&c| c == node).map(|k| k + 1).unwrap_or(children.len());
        children.insert(at, copy);
    }
    Some(copy)
}

/// Take an object out of the scene (its nodes are dropped when the file is saved).
pub fn delete(file: &mut VoxFile, path: &[i32]) {
    let (Some(&node), Some(group)) = (path.last(), parent_group(file, path)) else { return };
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&group) {
        children.retain(|&c| c != node);
    }
}

/// A new empty model inside the group at the end of `focus` (or the top level), standing on
/// `ground` at world (x, y). Returns its transform node.
pub fn add_model(file: &mut VoxFile, focus: &[i32], size: [i32; 3], at: [i32; 3], time: i32) -> Option<i32> {
    // The group to add to: the open group, or the top level.
    let mut probe = focus.to_vec();
    probe.push(-1);
    let group = parent_group(file, &probe)?;
    let (rot, tr) = parent_pose(file, &probe, time);
    // The model's centre in world, then in the group's frame.
    let centre = [at[0], at[1], at[2] + size[2] / 2];
    let d = [centre[0] - tr[0], centre[1] - tr[1], centre[2] - tr[2]];
    let local = apply(&transpose(&rot), d);
    file.models.push(Model { size, voxels: vec![] });
    let model = (file.models.len() - 1) as i32;
    let shape = next_id(file);
    file.nodes.insert(shape, Node::Shape { attrs: Dict::new(), models: vec![(model, None)], model_attrs: vec![Dict::new()] });
    let transform = next_id(file);
    let mut attrs = Dict::new();
    attrs.insert("_name".into(), format!("model {model}"));
    let mut raw = Dict::new();
    raw.insert("_t".into(), format!("{} {} {}", local[0], local[1], local[2]));
    file.nodes.insert(transform, Node::Transform { attrs, child: shape, layer: 0, frames: vec![TransformFrame { rotation: IDENTITY, translation: local, frame: None, raw }] });
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&group) {
        children.push(transform);
    }
    Some(transform)
}

pub fn is_hidden(file: &VoxFile, node: i32) -> bool {
    file.nodes.get(&node).is_some_and(|n| n.attrs().get("_hidden").is_some_and(|v| v == "1"))
}

pub fn set_hidden(file: &mut VoxFile, node: i32, hidden: bool) {
    if let Some(n) = file.nodes.get_mut(&node) {
        if hidden {
            n.attrs_mut().insert("_hidden".into(), "1".into());
        } else {
            n.attrs_mut().remove("_hidden");
        }
    }
}

pub fn set_layer_hidden(file: &mut VoxFile, layer: i32, hidden: bool) {
    file.hidden_layers.retain(|&l| l != layer);
    if hidden {
        file.hidden_layers.push(layer);
    }
    if let Some((_, d)) = file.layers.iter_mut().find(|(id, _)| *id == layer) {
        d.insert("_hidden".into(), if hidden { "1" } else { "0" }.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    const SCENE: &str = "../../test-scenes/03-rotations.vox";

    fn load() -> VoxFile {
        magic_prism::vox::parse(&std::fs::read(SCENE).unwrap()).unwrap()
    }

    fn top_level(file: &VoxFile) -> Vec<i32> {
        match (file.nodes.get(&0), file.nodes.get(&1)) {
            (Some(Node::Transform { .. }), Some(Node::Group { children, .. })) => children.clone(),
            _ => vec![],
        }
    }

    #[test]
    fn move_duplicate_delete_add() {
        let mut f = load();
        let count = |f: &VoxFile| SceneBaker::new(f.clone(), 0).unwrap().grid.voxel_count;
        let base = count(&f);
        let obj = top_level(&f)[2];
        let before = magic_prism::scene::node_bounds(&f, 0)[&obj];
        translate(&mut f, &[obj], [3, -2, 1], 0);
        let after = magic_prism::scene::node_bounds(&f, 0)[&obj];
        assert_eq!(after.0, [before.0[0] + 3, before.0[1] - 2, before.0[2] + 1]);

        let copy = duplicate(&mut f, &[obj]).unwrap();
        translate(&mut f, &[copy], [0, 40, 0], 0);
        let saved = magic_prism::vox_write::save(&std::fs::read(SCENE).unwrap(), &f, &magic_prism::vox_write::Changes { graph: true, ..Default::default() });
        let again = magic_prism::vox::parse(&saved).unwrap();
        assert_eq!(count(&again), count(&f));
        let models = f.models.len();
        assert!(count(&f) > base);

        delete(&mut f, &[copy]);
        assert_eq!(count(&f), base);

        let added = add_model(&mut f, &[], [8, 8, 8], [0, 0, 0], 0).unwrap();
        assert_eq!(f.models.len(), models + 1);
        assert!(top_level(&f).contains(&added));

        set_hidden(&mut f, obj, true);
        assert!(count(&f) < base);
    }
}
