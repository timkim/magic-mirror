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

/// Move an object by a world offset. An animated object gets a key at `time` (made or changed),
/// as in After Effects; a still one just moves.
pub fn translate(file: &mut VoxFile, path: &[i32], world: [i32; 3], time: i32) {
    let Some(&node) = path.last() else { return };
    if !is_animated(file, node) {
        return translate_all(file, path, world, time);
    }
    let (rot, _) = parent_pose(file, path, time);
    let local = apply(&transpose(&rot), world);
    let Some((r, t)) = pose(file, node, time) else { return };
    put_key(file, node, time, [t[0] + local[0], t[1] + local[1], t[2] + local[2]], r);
}

// ---------- keyframes ----------

/// Whether an object has position keys (MagicaVoxel: frames with `_f`).
pub fn is_animated(file: &VoxFile, node: i32) -> bool {
    matches!(file.nodes.get(&node), Some(Node::Transform { frames, .. }) if frames.iter().any(|f| f.frame.is_some()))
}

/// An object's own key frames, sorted.
pub fn key_frames(file: &VoxFile, node: i32) -> Vec<i32> {
    match file.nodes.get(&node) {
        Some(Node::Transform { frames, .. }) => {
            let mut v: Vec<i32> = frames.iter().filter_map(|f| f.frame).collect();
            v.sort();
            v.dedup();
            v
        }
        _ => vec![],
    }
}

/// An object's rotation and position (in its parent's frame) at a frame.
pub fn pose(file: &VoxFile, node: i32, time: i32) -> Option<(Rot3, [i32; 3])> {
    match file.nodes.get(&node) {
        Some(Node::Transform { frames, .. }) if !frames.is_empty() => Some(pose_at(frames, time)),
        _ => None,
    }
}

/// Set the key at `time` (adding it, or replacing one already there).
pub fn put_key(file: &mut VoxFile, node: i32, time: i32, translation: [i32; 3], rotation: Rot3) {
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) else { return };
    // A still object becomes animated: its one pose is dropped for the new key.
    if !frames.iter().any(|f| f.frame.is_some()) {
        frames.clear();
    }
    match frames.iter_mut().find(|f| f.frame == Some(time)) {
        Some(f) => {
            f.translation = translation;
            f.rotation = rotation;
        }
        None => {
            let mut raw = Dict::new();
            raw.insert("_f".into(), time.to_string());
            frames.push(TransformFrame { rotation, translation, frame: Some(time), raw });
        }
    }
    frames.sort_by_key(|f| f.frame);
}

/// Key the object's current pose at `time` (the + key button).
pub fn add_key(file: &mut VoxFile, node: i32, time: i32) {
    if let Some((r, t)) = pose(file, node, time) {
        put_key(file, node, time, t, r);
    }
}

/// How the object moves from its key at `frame` to the next ("linear" unless set).
pub fn key_ease(file: &VoxFile, node: i32, frame: i32) -> Option<String> {
    match file.nodes.get(&node) {
        Some(Node::Transform { frames, .. }) => frames.iter().find(|f| f.frame == Some(frame)).map(|f| magic_prism::scene::frame_ease(f).to_string()),
        _ => None,
    }
}

/// Set how the object moves from its key at `frame` to the next (`_ease` in the frame; linear
/// is the default and isn't written). Returns whether there was a key there.
pub fn set_key_ease(file: &mut VoxFile, node: i32, frame: i32, ease: &str) -> bool {
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) else { return false };
    let Some(f) = frames.iter_mut().find(|f| f.frame == Some(frame)) else { return false };
    if ease == "linear" {
        f.raw.remove("_ease");
    } else {
        f.raw.insert("_ease".into(), ease.into());
    }
    true
}

/// MagicaVoxel moves objects linearly between keys, so for it an eased move is written as a
/// key every frame (marked `_baked`, which MagicaVoxel ignores). Returns the file to save, or
/// None when nothing eases.
pub fn bake_eases(file: &VoxFile) -> Option<VoxFile> {
    let eased = |frames: &[TransformFrame]| frames.iter().filter(|f| f.frame.is_some()).count() > 1 && frames.iter().any(|f| f.frame.is_some() && magic_prism::scene::frame_ease(f) != "linear");
    if !file.nodes.values().any(|n| matches!(n, Node::Transform { frames, .. } if eased(frames))) {
        return None;
    }
    let mut out = file.clone();
    for n in out.nodes.values_mut() {
        let Node::Transform { frames, .. } = n else { continue };
        if !eased(frames) {
            continue;
        }
        let mut keyed: Vec<TransformFrame> = frames.iter().filter(|f| f.frame.is_some()).cloned().collect();
        keyed.sort_by_key(|f| f.frame);
        let mut baked = vec![];
        for w in keyed.windows(2) {
            let (a, b) = (w[0].frame.unwrap(), w[1].frame.unwrap());
            if magic_prism::scene::frame_ease(&w[0]) == "linear" {
                continue;
            }
            for t in a + 1..b {
                let (r, p) = magic_prism::scene::pose_at(&keyed, t);
                let mut raw = Dict::new();
                raw.insert("_baked".into(), "1".into());
                baked.push(TransformFrame { rotation: r, translation: p, frame: Some(t), raw });
            }
        }
        frames.extend(baked);
        frames.sort_by_key(|f| f.frame);
    }
    Some(out)
}

/// Drop the keys `bake_eases` wrote (the eases they were made from are on the real keys).
pub fn strip_baked(file: &mut VoxFile) {
    for n in file.nodes.values_mut() {
        if let Node::Transform { frames, .. } = n {
            if frames.iter().any(|f| f.raw.contains_key("_baked")) && frames.iter().any(|f| !f.raw.contains_key("_baked")) {
                frames.retain(|f| !f.raw.contains_key("_baked"));
            }
        }
    }
}

/// Remove the key at `time`. Removing the last key leaves the object still, where it was.
pub fn delete_key(file: &mut VoxFile, node: i32, time: i32) {
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) else { return };
    if !frames.iter().any(|f| f.frame == Some(time)) {
        return;
    }
    if frames.len() == 1 {
        let f = &mut frames[0];
        f.frame = None;
        f.raw.remove("_f");
        return;
    }
    frames.retain(|f| f.frame != Some(time));
}

// Voxel keys: MagicaVoxel's model frames. A shape that lists its models with frames (`_f`) is a
// flipbook: each model holds the voxels from its frame until the next one.

/// The shape under the object `node` (None for groups).
pub fn shape_of(file: &VoxFile, node: i32) -> Option<i32> {
    match file.nodes.get(&node) {
        Some(Node::Transform { child, .. }) if matches!(file.nodes.get(child), Some(Node::Shape { .. })) => Some(*child),
        _ => None,
    }
}

/// Frames that have voxel keys, in order (empty when the voxels don't change over time).
pub fn voxel_keys(file: &VoxFile, node: i32) -> Vec<i32> {
    let Some(Node::Shape { models, .. }) = shape_of(file, node).and_then(|s| file.nodes.get(&s)) else { return vec![] };
    if models.len() <= 1 && models.first().is_none_or(|m| m.1.is_none()) {
        return vec![];
    }
    let set: std::collections::BTreeSet<i32> = models.iter().map(|m| m.1.unwrap_or(0)).collect();
    set.into_iter().collect()
}

/// The model the object shows at `time`.
pub fn voxel_model_at(file: &VoxFile, node: i32, time: i32) -> Option<usize> {
    let Some(Node::Shape { attrs, models, .. }) = shape_of(file, node).and_then(|s| file.nodes.get(&s)) else { return None };
    magic_prism::scene::shape_model_at(attrs, models, time).map(|m| m as usize)
}

/// Write a shape's frames back in frame order, keeping each model's other attributes.
fn set_frames(file: &mut VoxFile, node: i32, mut frames: Vec<((i32, Option<i32>), magic_prism::vox::Dict)>) {
    let Some(sid) = shape_of(file, node) else { return };
    frames.sort_by_key(|f| f.0 .1.unwrap_or(0));
    if let Some(Node::Shape { models, model_attrs, .. }) = file.nodes.get_mut(&sid) {
        *models = frames.iter().map(|f| f.0).collect();
        *model_attrs = frames
            .into_iter()
            .map(|(_, mut d)| {
                d.remove("_f");
                d
            })
            .collect();
    }
}

fn frames_of_shape(file: &VoxFile, node: i32) -> Vec<((i32, Option<i32>), magic_prism::vox::Dict)> {
    match shape_of(file, node).and_then(|s| file.nodes.get(&s)) {
        Some(Node::Shape { models, model_attrs, .. }) => models.iter().enumerate().map(|(k, m)| (*m, model_attrs.get(k).cloned().unwrap_or_default())).collect(),
        _ => vec![],
    }
}

/// Key the object's voxels at `time`: a copy of the model it shows there becomes that frame's
/// model (the first key also makes the model it had the key at frame 0). False if already keyed.
pub fn add_voxel_key(file: &mut VoxFile, node: i32, time: i32) -> bool {
    let Some(current) = voxel_model_at(file, node, time) else { return false };
    let mut frames = frames_of_shape(file, node);
    if frames.is_empty() {
        return false;
    }
    let keyed = !voxel_keys(file, node).is_empty();
    if !keyed {
        frames.truncate(1);
        frames[0].0 .1 = Some(0);
        if time == 0 {
            set_frames(file, node, frames);
            return true;
        }
    }
    if frames.iter().any(|f| f.0 .1 == Some(time)) {
        return false;
    }
    let copy = file.models[current].clone();
    file.models.push(copy);
    let id = (file.models.len() - 1) as i32;
    frames.push(((id, Some(time)), Default::default()));
    set_frames(file, node, frames);
    true
}

/// Remove the voxel key at `time`. With one key left, the voxels stop changing over time.
pub fn delete_voxel_key(file: &mut VoxFile, node: i32, time: i32) -> bool {
    let mut frames = frames_of_shape(file, node);
    if voxel_keys(file, node).is_empty() || !frames.iter().any(|f| f.0 .1.unwrap_or(0) == time) || frames.len() <= 1 {
        if frames.len() == 1 && frames[0].0 .1 == Some(time) {
            frames[0].0 .1 = None;
            set_frames(file, node, frames);
            return true;
        }
        return false;
    }
    frames.retain(|f| f.0 .1.unwrap_or(0) != time);
    if frames.len() == 1 {
        frames[0].0 .1 = None;
    }
    set_frames(file, node, frames);
    true
}

/// Move voxel keys in time: `moves` maps old frame -> new frame; a key landing on another
/// replaces it.
pub fn retime_voxel_keys(file: &mut VoxFile, node: i32, moves: &[(i32, i32)]) {
    let frames = frames_of_shape(file, node);
    if voxel_keys(file, node).is_empty() {
        return;
    }
    let landing: Vec<i32> = moves.iter().map(|m| m.1).collect();
    let mut out = vec![];
    for (mut m, d) in frames {
        let f = m.1.unwrap_or(0);
        if let Some(mv) = moves.iter().find(|mv| mv.0 == f) {
            m.1 = Some(mv.1.max(0));
            out.push((m, d));
        } else if !landing.contains(&f) {
            out.push((m, d));
        }
    }
    set_frames(file, node, out);
}

/// A key's position and rotation (for copying).
pub fn key_value(file: &VoxFile, node: i32, frame: i32) -> Option<([i32; 3], Rot3)> {
    match file.nodes.get(&node) {
        Some(Node::Transform { frames, .. }) => frames.iter().find(|f| f.frame == Some(frame)).map(|f| (f.translation, f.rotation)),
        _ => None,
    }
}

/// Move keys in time: `moves` maps old frame -> new frame. Keys landing on a frame that keeps
/// another key replace it.
pub fn retime_keys(file: &mut VoxFile, node: i32, moves: &[(i32, i32)]) {
    let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) else { return };
    let moving: Vec<TransformFrame> = frames.iter().filter(|f| moves.iter().any(|m| Some(m.0) == f.frame)).cloned().collect();
    let landing: Vec<i32> = moves.iter().map(|m| m.1).collect();
    frames.retain(|f| !moves.iter().any(|m| Some(m.0) == f.frame) && !f.frame.is_some_and(|x| landing.contains(&x)));
    for mut f in moving {
        let to = moves.iter().find(|m| Some(m.0) == f.frame).unwrap().1;
        f.frame = Some(to);
        f.raw.insert("_f".into(), to.to_string());
        frames.push(f);
    }
    frames.sort_by_key(|f| f.frame);
}

/// Move an object by a world offset, every keyframe with it.
pub fn translate_all(file: &mut VoxFile, path: &[i32], world: [i32; 3], time: i32) {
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

/// Put `nodes` (objects directly in the group at the end of `focus`) into a new group, in the
/// place of the first of them. The group sits at the origin, so nothing moves. Returns the new
/// group's transform node.
pub fn group(file: &mut VoxFile, focus: &[i32], nodes: &[i32]) -> Option<i32> {
    let mut probe = focus.to_vec();
    probe.push(-1);
    let parent = parent_group(file, &probe)?;
    let Some(Node::Group { children, .. }) = file.nodes.get(&parent) else { return None };
    let picked: Vec<i32> = children.iter().copied().filter(|c| nodes.contains(c)).collect();
    if picked.is_empty() {
        return None;
    }
    let at = children.iter().position(|c| picked.contains(c)).unwrap();
    let layer = match file.nodes.get(&picked[0]) {
        Some(Node::Transform { layer, .. }) => *layer,
        _ => 0,
    };
    let grp = next_id(file);
    file.nodes.insert(grp, Node::Group { attrs: Dict::new(), children: picked.clone() });
    let trn = next_id(file);
    let groups = file.nodes.values().filter(|n| matches!(n, Node::Group { .. })).count();
    let mut attrs = Dict::new();
    attrs.insert("_name".into(), format!("group {}", groups - 1));
    file.nodes.insert(trn, Node::Transform { attrs, child: grp, layer, frames: vec![TransformFrame { rotation: IDENTITY, translation: [0; 3], frame: None, raw: Dict::new() }] });
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&parent) {
        children.retain(|c| !picked.contains(c));
        children.insert(at.min(children.len()), trn);
    }
    Some(trn)
}

/// Take the objects out of the group at the end of `path` and drop the group, keeping them where
/// they are: the group's position and rotation go into each object's keys. A group with keys of
/// its own has its motion merged into every object's: keys at all the group's and the object's
/// frames, plus a key every frame where either eases (so the motion stays exact and plays the
/// same in MagicaVoxel). Returns the objects that were in it.
pub fn ungroup(file: &mut VoxFile, path: &[i32]) -> Result<Vec<i32>, String> {
    let node = *path.last().ok_or("nothing selected")?;
    let parent = parent_group(file, path).ok_or("no parent group")?;
    let (grp, frame) = match file.nodes.get(&node) {
        Some(Node::Transform { child, frames, .. }) if matches!(file.nodes.get(child), Some(Node::Group { .. })) => (*child, frames[0].clone()),
        _ => return Err("Not a group".into()),
    };
    let kids = match file.nodes.get(&grp) {
        Some(Node::Group { children, .. }) => children.clone(),
        _ => vec![],
    };
    if is_animated(file, node) {
        let Some(Node::Transform { frames: gframes, .. }) = file.nodes.get(&node).cloned() else { unreachable!() };
        for &k in &kids {
            let Some(Node::Transform { frames: kframes, .. }) = file.nodes.get(&k).cloned() else { continue };
            let mut times: Vec<i32> = gframes.iter().chain(kframes.iter()).filter_map(|f| f.frame).collect();
            times.sort();
            times.dedup();
            // Where either side eases (or either has a key) between two times, key every frame.
            let eased = |frames: &[TransformFrame], a: i32| {
                let keyed: Vec<&TransformFrame> = frames.iter().filter(|f| f.frame.is_some()).collect();
                keyed.iter().rev().find(|f| f.frame.unwrap() <= a).is_some_and(|f| magic_prism::scene::frame_ease(f) != "linear" && keyed.iter().any(|g| g.frame.unwrap() > a))
            };
            let world = |t: i32| {
                let (gr, gt) = magic_prism::scene::pose_at(&gframes, t);
                let (kr, kt) = magic_prism::scene::pose_at(&kframes, t);
                let p = apply(&gr, kt);
                (mul_rot(&gr, &kr), [p[0] + gt[0], p[1] + gt[1], p[2] + gt[2]])
            };
            let mut all = vec![];
            for (i, &a) in times.iter().enumerate() {
                all.push(a);
                if let Some(&b) = times.get(i + 1) {
                    // Every frame between, where an ease or rounding means two keys wouldn't
                    // play it exactly.
                    let two = [world(a), world(b)];
                    let frames: Vec<TransformFrame> = [a, b].iter().zip(two).map(|(&f, (r, t))| TransformFrame { rotation: r, translation: t, frame: Some(f), raw: Dict::new() }).collect();
                    if eased(&gframes, a) || eased(&kframes, a) || (a + 1..b).any(|t| magic_prism::scene::pose_at(&frames, t).1 != world(t).1) {
                        all.extend(a + 1..b);
                    }
                }
            }
            let keys: Vec<(i32, [i32; 3], Option<Rot3>)> = all.iter().map(|&t| (t, world(t).1, Some(world(t).0))).collect();
            set_animation(file, k, &keys);
        }
    } else {
        for &k in &kids {
            if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&k) {
                for f in frames.iter_mut() {
                    let t = apply(&frame.rotation, f.translation);
                    f.translation = [t[0] + frame.translation[0], t[1] + frame.translation[1], t[2] + frame.translation[2]];
                    f.rotation = mul_rot(&frame.rotation, &f.rotation);
                    if f.translation != [0; 3] {
                        f.raw.insert("_t".into(), format!("{} {} {}", f.translation[0], f.translation[1], f.translation[2]));
                    }
                }
            }
        }
    }
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&parent) {
        if let Some(at) = children.iter().position(|&c| c == node) {
            children.splice(at..=at, kids.iter().copied());
        }
    }
    Ok(kids)
}

/// The objects directly in the group at the end of `focus` (or the top level).
pub fn children_at(file: &VoxFile, focus: &[i32]) -> Vec<i32> {
    let mut probe = focus.to_vec();
    probe.push(-1);
    match parent_group(file, &probe).and_then(|g| file.nodes.get(&g)) {
        Some(Node::Group { children, .. }) => children.clone(),
        _ => vec![],
    }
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

/// Resize a model (1-256 per side). `offset` shifts the existing voxels inside the new box;
/// every object using the model is moved so its voxels stay where they are in the world.
pub fn resize_model(file: &mut VoxFile, m: usize, size: [i32; 3], offset: [i32; 3]) {
    let size = size.map(|v| v.clamp(1, 256));
    let old = file.models[m].size;
    let model = &mut file.models[m];
    model.size = size;
    model.voxels = model
        .voxels
        .iter()
        .filter_map(|v| {
            let p = [v[0] as i32 + offset[0], v[1] as i32 + offset[1], v[2] as i32 + offset[2]];
            (0..3).all(|i| p[i] >= 0 && p[i] < size[i]).then(|| [p[0] as u8, p[1] as u8, p[2] as u8, v[3]])
        })
        .collect();
    // w = R(v - s/2) + t must not change for v' = v + offset: t' = t + R(s'/2 - s/2 - offset).
    let shift = [0, 1, 2].map(|i| size[i] / 2 - old[i] / 2 - offset[i]);
    let users: Vec<i32> = file
        .nodes
        .iter()
        .filter_map(|(id, n)| match n {
            Node::Transform { child, .. } => match file.nodes.get(child) {
                Some(Node::Shape { models, .. }) if models.iter().any(|x| x.0 as usize == m) => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for id in users {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&id) {
            for f in frames.iter_mut() {
                let d = apply(&f.rotation, shift);
                for (t, x) in f.translation.iter_mut().zip(d) {
                    *t += x;
                }
            }
        }
    }
}

/// Name an object. An empty name takes the entry out, as MagicaVoxel writes an unnamed object.
pub fn set_name(file: &mut VoxFile, node: i32, name: &str) {
    if let Some(n) = file.nodes.get_mut(&node) {
        if name.is_empty() {
            n.attrs_mut().remove("_name");
        } else {
            n.attrs_mut().insert("_name".into(), name.into());
        }
    }
}

pub fn set_layer(file: &mut VoxFile, node: i32, layer: i32) {
    if let Some(Node::Transform { layer: l, .. }) = file.nodes.get_mut(&node) {
        *l = layer.clamp(0, 15);
    }
}

/// Quarter turns about Z (positive = counter-clockwise from above), in place.
pub fn rotate_z(file: &mut VoxFile, node: i32, quarters: i32) {
    let q = quarters.rem_euclid(4);
    let turn: Rot3 = [0, -1, 0, 1, 0, 0, 0, 0, 1];
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
        for f in frames.iter_mut() {
            for _ in 0..q {
                f.rotation = mul_rot(&turn, &f.rotation);
            }
        }
    }
}

/// Place an object at a position (in its parent's frame), dropping its keyframes.
pub fn set_position(file: &mut VoxFile, node: i32, pos: [i32; 3], rotation: Option<Rot3>) {
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
        let mut f = frames.first().cloned().unwrap_or(TransformFrame { rotation: IDENTITY, translation: [0; 3], frame: None, raw: Dict::new() });
        f.translation = pos;
        f.frame = None;
        f.raw.remove("_f");
        if let Some(r) = rotation {
            f.rotation = r;
        }
        *frames = vec![f];
    }
}

/// Position keyframes: (frame, position, rotation).
pub fn set_animation(file: &mut VoxFile, node: i32, keys: &[(i32, [i32; 3], Option<Rot3>)]) {
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
        let base = frames.first().cloned();
        let mut out: Vec<TransformFrame> = keys
            .iter()
            .map(|&(frame, pos, rot)| TransformFrame {
                rotation: rot.or(base.as_ref().map(|b| b.rotation)).unwrap_or(IDENTITY),
                translation: pos,
                frame: Some(frame),
                raw: Dict::new(),
            })
            .collect();
        out.sort_by_key(|f| f.frame);
        out.dedup_by_key(|f| f.frame);
        if !out.is_empty() {
            *frames = out;
        }
    }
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

/// A render flag of an object or group (magic_prism::scene NO_CAMERA, NO_SHADOW), its own: what
/// the groups above it have counts for it as well.
pub fn has_render_flag(file: &VoxFile, node: i32, flag: u8) -> bool {
    file.nodes.get(&node).is_some_and(|n| magic_prism::scene::node_flags(n.attrs()) & flag != 0)
}

pub fn set_render_flag(file: &mut VoxFile, node: i32, flag: u8, on: bool) {
    let Some(n) = file.nodes.get_mut(&node) else { return };
    for (_, key) in magic_prism::scene::FLAG_KEYS.iter().filter(|k| k.0 & flag != 0) {
        if on {
            n.attrs_mut().insert((*key).into(), "1".into());
        } else {
            n.attrs_mut().remove(*key);
        }
    }
}

/// MagicaVoxel always has 16 layers (0-15). The ones in use: a top-level object is on it, or it
/// has a name.
pub fn layers_in_use(file: &VoxFile) -> Vec<i32> {
    let mut ids: std::collections::BTreeSet<i32> = children_at(file, &[]).iter().filter_map(|c| match file.nodes.get(c) {
        Some(Node::Transform { layer, .. }) => Some(*layer),
        _ => None,
    }).collect();
    for (id, d) in &file.layers {
        if d.get("_name").is_some_and(|n| !n.is_empty()) {
            ids.insert(*id);
        }
    }
    ids.into_iter().collect()
}

fn layer_dict(file: &mut VoxFile, id: i32) -> &mut Dict {
    if !file.layers.iter().any(|(l, _)| *l == id) {
        file.layers.push((id, Dict::new()));
        file.layers.sort_by_key(|l| l.0);
    }
    &mut file.layers.iter_mut().find(|(l, _)| *l == id).unwrap().1
}

/// Bring the first unused of the 16 layers into use, named "Layer N". None when all 16 are used.
pub fn add_layer(file: &mut VoxFile) -> Option<i32> {
    let used = layers_in_use(file);
    let id = (0..16).find(|i| !used.contains(i))?;
    layer_dict(file, id).insert("_name".into(), format!("Layer {id}"));
    Some(id)
}

pub fn rename_layer(file: &mut VoxFile, id: i32, name: &str) {
    layer_dict(file, id).insert("_name".into(), name.into());
}

/// Stop using a layer, deleting the objects on it; it loses its name and hidden flag. Returns
/// how many top-level objects went with it.
pub fn remove_layer(file: &mut VoxFile, id: i32) -> usize {
    let on: Vec<i32> = children_at(file, &[]).into_iter().filter(|c| matches!(file.nodes.get(c), Some(Node::Transform { layer, .. }) if *layer == id)).collect();
    for &c in &on {
        delete(file, &[c]);
    }
    let d = layer_dict(file, id);
    d.remove("_name");
    d.remove("_hidden");
    file.hidden_layers.retain(|&l| l != id);
    on.len()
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
    /// Writes /tmp/voxel_keys_demo.vox (for checking in MagicaVoxel): the tallest model of
    /// 01-diffuse.vox loses its top third at frame 10 and its top two thirds at frame 20.
    #[test]
    #[ignore]
    fn make_voxel_key_demo() {
        let bytes = std::fs::read("../../test-scenes/01-diffuse.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = children_at(&file, &[]).into_iter().filter(|&n| shape_of(&file, n).is_some()).max_by_key(|&n| file.models[voxel_model_at(&file, n, 0).unwrap()].size[2]).unwrap();
        for (f, keep) in [(10, 2.0 / 3.0), (20, 1.0 / 3.0)] {
            assert!(add_voxel_key(&mut file, node, f));
            let m = voxel_model_at(&file, node, f).unwrap();
            let h = file.models[m].size[2] as f64;
            file.models[m].voxels.retain(|v| (v[2] as f64) < h * keep);
        }
        let changes = magic_prism::vox_write::Changes { graph: true, ..Default::default() };
        std::fs::write("/tmp/voxel_keys_demo.vox", magic_prism::vox_write::save(&bytes, &file, &changes)).unwrap();
        let back = magic_prism::vox::parse(&std::fs::read("/tmp/voxel_keys_demo.vox").unwrap()).unwrap();
        assert_eq!(voxel_keys(&back, node), vec![0, 10, 20]);
        println!("node {node}, models {:?}", (0..3).map(|i| back.models[voxel_model_at(&back, node, i * 10).unwrap()].voxels.len()).collect::<Vec<_>>());
    }

    /// The render flags go where the object goes: into copies, groups and out again, and saved
    /// files.
    #[test]
    fn render_flags_go_with_the_object() {
        use magic_prism::scene::{NO_CAMERA, NO_SHADOW};
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut f = magic_prism::vox::parse(&bytes).unwrap();
        let nodes = children_at(&f, &[]);
        set_render_flag(&mut f, nodes[0], NO_SHADOW, true);
        set_render_flag(&mut f, nodes[1], NO_CAMERA | NO_SHADOW, true);
        set_render_flag(&mut f, nodes[1], NO_SHADOW, false);
        let of = |f: &VoxFile, n: i32| [NO_CAMERA, NO_SHADOW].map(|flag| has_render_flag(f, n, flag));
        assert_eq!((of(&f, nodes[0]), of(&f, nodes[1]), of(&f, nodes[2])), ([false, true], [true, false], [false; 2]));
        let copy = duplicate(&mut f, &[nodes[0]]).unwrap();
        assert_eq!(of(&f, copy), [false, true]);
        let pasted = { let frag = extract(&f, &nodes[..2]); insert(&mut f, &[], &frag) };
        assert_eq!(pasted.iter().map(|&n| of(&f, n)).collect::<Vec<_>>(), [[false, true], [true, false]]);
        let back = magic_prism::vox::parse(&magic_prism::vox_write::save(&bytes, &f, &magic_prism::vox_write::Changes { graph: true, ..Default::default() })).unwrap();
        // (Saving numbers the nodes again; the order stays.)
        let flags = |f: &VoxFile| magic_prism::scene::place_models(f, 0).iter().map(|p| p.flags).collect::<Vec<_>>();
        assert!(flags(&f).iter().filter(|v| **v != 0).count() >= 5 && flags(&back) == flags(&f));
        // Taken off, nothing of it is left in the file.
        set_render_flag(&mut f, nodes[0], NO_SHADOW, false);
        assert!(!f.nodes[&nodes[0]].attrs().keys().any(|k| k.starts_with("_mm")));
    }

    /// Voxel keys: the first key makes the model frame 0 and copies it at the new frame; edits
    /// to one frame's model leave the others; removing keys goes back to one still model.
    #[test]
    fn voxel_keys_flipbook() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = children_at(&file, &[]).into_iter().find(|&n| shape_of(&file, n).is_some()).unwrap();
        assert!(voxel_keys(&file, node).is_empty());
        let m0 = voxel_model_at(&file, node, 0).unwrap();
        let models = file.models.len();
        assert!(add_voxel_key(&mut file, node, 10));
        assert_eq!(voxel_keys(&file, node), vec![0, 10]);
        assert_eq!(file.models.len(), models + 1);
        let m10 = voxel_model_at(&file, node, 10).unwrap();
        assert_ne!(m0, m10);
        assert_eq!(voxel_model_at(&file, node, 5), Some(m0));
        assert_eq!(voxel_model_at(&file, node, 25), Some(m10));
        assert!(!add_voxel_key(&mut file, node, 10));
        retime_voxel_keys(&mut file, node, &[(10, 12)]);
        assert_eq!(voxel_keys(&file, node), vec![0, 12]);
        assert!(delete_voxel_key(&mut file, node, 12));
        assert!(voxel_keys(&file, node).is_empty());
        assert_eq!(voxel_model_at(&file, node, 30), Some(m0));
    }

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

    #[test]
    fn cut_and_paste_objects() {
        let mut f = load();
        let count = |f: &VoxFile| SceneBaker::new(f.clone(), 0).unwrap().grid.voxel_count;
        let base = count(&f);
        let objs = top_level(&f)[..2].to_vec();
        let bounds = |f: &VoxFile, n: i32| magic_prism::scene::node_bounds(f, 0)[&n];
        let was = bounds(&f, objs[0]);
        let frag = extract(&f, &objs);
        for &o in &objs {
            delete(&mut f, &[o]);
        }
        assert!(count(&f) < base);
        let new = insert(&mut f, &[], &frag);
        assert_eq!(new.len(), 2);
        assert_eq!(count(&f), base);
        assert_eq!(bounds(&f, new[0]), was);
        // Pasting again makes a second copy with its own ids and models.
        let models = f.models.len();
        let again = insert(&mut f, &[], &frag);
        assert!(again.iter().all(|n| !new.contains(n)));
        assert!(f.models.len() > models);
        // In the same place as the first paste, so the voxels overlap.
        assert!(again.iter().all(|n| top_level(&f).contains(n)));
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn scene() -> VoxFile {
        let bytes = std::fs::read("../../test-scenes/01-diffuse.vox").unwrap();
        magic_prism::vox::parse(&bytes).unwrap()
    }

    fn first_object(f: &VoxFile) -> i32 {
        let Some(Node::Transform { child, .. }) = f.nodes.get(&0) else { panic!() };
        let Some(Node::Group { children, .. }) = f.nodes.get(child) else { panic!() };
        children[1]
    }

    #[test]
    fn keys_add_move_retime_delete() {
        let mut f = scene();
        let n = first_object(&f);
        let (_, start) = pose(&f, n, 0).unwrap();
        assert!(!is_animated(&f, n));
        // A still object moves whole.
        translate(&mut f, &[n], [1, 0, 0], 5);
        assert!(!is_animated(&f, n));
        add_key(&mut f, n, 0);
        assert_eq!(key_frames(&f, n), vec![0]);
        // Animated: moving at frame 20 keys frame 20 and leaves frame 0.
        translate(&mut f, &[n], [0, 10, 0], 20);
        assert_eq!(key_frames(&f, n), vec![0, 20]);
        assert_eq!(pose(&f, n, 0).unwrap().1, [start[0] + 1, start[1], start[2]]);
        assert_eq!(pose(&f, n, 20).unwrap().1, [start[0] + 1, start[1] + 10, start[2]]);
        assert_eq!(pose(&f, n, 10).unwrap().1, [start[0] + 1, start[1] + 5, start[2]]);
        retime_keys(&mut f, n, &[(20, 30)]);
        assert_eq!(key_frames(&f, n), vec![0, 30]);
        delete_key(&mut f, n, 0);
        delete_key(&mut f, n, 30);
        assert!(!is_animated(&f, n));
        assert_eq!(pose(&f, n, 99).unwrap().1, [start[0] + 1, start[1] + 10, start[2]]);
    }

}

/// Objects taken out of a scene for the clipboard: their nodes and the models they use, with the
/// ids they had. Pasting gives them new ids, so one copy can be pasted any number of times.
#[derive(Clone, Default)]
pub struct Fragment {
    nodes: std::collections::HashMap<i32, Node>,
    models: Vec<Model>,
    /// The copied objects' transform nodes, in order.
    pub roots: Vec<i32>,
    /// The palette entries its voxels use, as they looked where it was copied (index, colour,
    /// material), so it can keep its look in a file with another palette (libstore.rs).
    pub palette: Vec<(u8, [u8; 4], Option<Dict>)>,
}

impl Fragment {
    /// Put the copied objects (its top-level transforms) on `layer`, so they paste onto it.
    /// What's inside a group stays as it is: it follows the group's layer.
    pub fn set_root_layers(&mut self, layer: i32) {
        for r in &self.roots {
            if let Some(Node::Transform { layer: l, .. }) = self.nodes.get_mut(r) {
                *l = layer.clamp(0, 15);
            }
        }
    }

    /// The colours its voxels use.
    pub fn colours(&self) -> std::collections::BTreeSet<u8> {
        self.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect()
    }

    /// Recolour every voxel through `map` (old colour index -> new).
    pub fn remap_colours(&mut self, map: &[u8; 256]) {
        for m in &mut self.models {
            for v in &mut m.voxels {
                v[3] = map[v[3] as usize];
            }
        }
    }

    /// Follow a switch of palette in the file it was copied in: `map` gives its new colour
    /// indices, `file` how those look now.
    pub fn follow_palette(&mut self, map: &[u8; 256], file: &VoxFile) {
        self.remap_colours(map);
        self.palette = self.colours().into_iter().map(|i| (i, file.palette[i as usize], file.materials.get(&(i as i32)).cloned())).collect();
    }
}

/// Move objects (every key) by `d`.
pub fn offset_roots(file: &mut VoxFile, roots: &[i32], d: [i32; 3]) {
    for r in roots {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(r) {
            for f in frames.iter_mut() {
                for (t, s) in f.translation.iter_mut().zip(d) {
                    *t += s;
                }
            }
        }
    }
}

/// Copy objects (and everything under them) out of the scene.
pub fn extract(file: &VoxFile, roots: &[i32]) -> Fragment {
    let mut frag = Fragment { roots: roots.to_vec(), ..Default::default() };
    let mut model_map = std::collections::HashMap::new();
    let mut stack: Vec<(i32, u32)> = roots.iter().map(|&r| (r, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if depth > 256 || frag.nodes.contains_key(&id) {
            continue;
        }
        let Some(node) = file.nodes.get(&id) else { continue };
        let node = match node.clone() {
            Node::Transform { attrs, child, layer, frames } => {
                stack.push((child, depth + 1));
                Node::Transform { attrs, child, layer, frames }
            }
            Node::Group { attrs, children } => {
                stack.extend(children.iter().map(|&c| (c, depth + 1)));
                Node::Group { attrs, children }
            }
            Node::Shape { attrs, models, model_attrs } => {
                let models = models
                    .iter()
                    .map(|&(m, f)| {
                        let k = *model_map.entry(m).or_insert_with(|| {
                            frag.models.push(file.models.get(m as usize).cloned().unwrap_or(Model { size: [1, 1, 1], voxels: vec![] }));
                            (frag.models.len() - 1) as i32
                        });
                        (k, f)
                    })
                    .collect();
                Node::Shape { attrs, models, model_attrs }
            }
        };
        frag.nodes.insert(id, node);
    }
    frag.palette = frag.colours().into_iter().map(|c| (c, file.palette[c as usize], file.materials.get(&(c as i32)).cloned())).collect();
    frag
}

/// Put copied objects into the group at the end of `focus` (or the top level), where they were
/// relative to their old group. Returns their new transform nodes.
pub fn insert(file: &mut VoxFile, focus: &[i32], frag: &Fragment) -> Vec<i32> {
    let mut probe = focus.to_vec();
    probe.push(-1);
    let Some(group) = parent_group(file, &probe) else { return vec![] };
    let base = file.models.len() as i32;
    file.models.extend(frag.models.iter().cloned());
    fn put(file: &mut VoxFile, frag: &Fragment, id: i32, base: i32, depth: u32) -> Option<i32> {
        if depth > 256 {
            return None;
        }
        let node = frag.nodes.get(&id)?.clone();
        let new = next_id(file);
        file.nodes.insert(new, node.clone());
        let node = match node {
            Node::Transform { attrs, child, layer, frames } => {
                let c = put(file, frag, child, base, depth + 1).unwrap_or(-1);
                Node::Transform { attrs, child: c, layer, frames }
            }
            Node::Group { attrs, children } => {
                let kids = children.iter().filter_map(|&c| put(file, frag, c, base, depth + 1)).collect();
                Node::Group { attrs, children: kids }
            }
            Node::Shape { attrs, models, model_attrs } => Node::Shape { attrs, models: models.iter().map(|&(m, f)| (m + base, f)).collect(), model_attrs },
        };
        file.nodes.insert(new, node);
        Some(new)
    }
    let new: Vec<i32> = frag.roots.iter().filter_map(|&r| put(file, frag, r, base, 0)).collect();
    if let Some(Node::Group { children, .. }) = file.nodes.get_mut(&group) {
        children.extend(new.iter().copied());
    }
    new

}

#[cfg(test)]
mod nest_demo {
    use super::*;
    use magic_prism::vox::Node;

    /// Writes /tmp/nest.vox: 01-diffuse.vox with the floor's box grown upward so the other
    /// objects sit inside it (voxels unchanged), for testing picks and edits on nested boxes.
    #[test]
    #[ignore]
    fn make_nest_demo() {
        let bytes = std::fs::read("../../test-scenes/01-diffuse.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let shapes: Vec<i32> = children_at(&file, &[]).into_iter().filter(|&n| shape_of(&file, n).is_some()).collect();
        for &n in &shapes {
            let m = voxel_model_at(&file, n, 0).unwrap();
            println!("node {n} model {m} size {:?} voxels {}", file.models[m].size, file.models[m].voxels.len());
        }
        let floor = *shapes.iter().max_by_key(|&&n| { let s = file.models[voxel_model_at(&file, n, 0).unwrap()].size; s[0] * s[1] }).unwrap();
        let m = voxel_model_at(&file, floor, 0).unwrap();
        let tallest = shapes.iter().filter(|&&n| n != floor).map(|&n| file.models[voxel_model_at(&file, n, 0).unwrap()].size[2]).max().unwrap();
        let old = file.models[m].size[2];
        let new = old + tallest + 4;
        file.models[m].size[2] = new;
        let shift = new / 2 - old / 2;
        let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&floor) else { panic!("node {floor} isn't a transform") };
        for f in frames.iter_mut() {
            f.translation[2] += shift;
            f.raw.insert("_t".into(), format!("{} {} {}", f.translation[0], f.translation[1], f.translation[2]));
        }
        println!("floor node {floor}: model {m} height {old} -> {new}, moved up {shift}");
        let changes = magic_prism::vox_write::Changes { graph: true, models: [m].into(), ..Default::default() };
        std::fs::write("/tmp/nest.vox", magic_prism::vox_write::save(&bytes, &file, &changes)).unwrap();
        let back = magic_prism::vox::parse(&std::fs::read("/tmp/nest.vox").unwrap()).unwrap();
        assert_eq!(back.models[m].size[2], new);
    }
}

#[cfg(test)]
mod ease_tests {
    use super::*;

    /// An object key's ease shapes the move to the next key and survives a save.
    #[test]
    fn object_key_ease() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = children_at(&file, &[]).into_iter().find(|&n| shape_of(&file, n).is_some()).unwrap();
        set_animation(&mut file, node, &[(0, [0, 0, 0], None), (10, [100, 0, 0], None)]);
        assert_eq!(pose(&file, node, 5).unwrap().1[0], 50);
        assert!(set_key_ease(&mut file, node, 0, "in"));
        assert_eq!(pose(&file, node, 5).unwrap().1[0], 25);
        set_key_ease(&mut file, node, 0, "out");
        assert_eq!(pose(&file, node, 5).unwrap().1[0], 75);
        set_key_ease(&mut file, node, 0, "hold");
        assert_eq!(pose(&file, node, 9).unwrap().1[0], 0);
        assert_eq!(pose(&file, node, 10).unwrap().1[0], 100);
        let changes = magic_prism::vox_write::Changes { graph: true, ..Default::default() };
        let back = magic_prism::vox::parse(&magic_prism::vox_write::save(&bytes, &file, &changes)).unwrap();
        assert_eq!(key_ease(&back, node, 0).as_deref(), Some("hold"));
        set_key_ease(&mut file, node, 0, "linear");
        assert_eq!(key_ease(&file, node, 0).as_deref(), Some("linear"));
    }

    /// Baked eases play the same with every ease ignored (as MagicaVoxel plays them), survive a
    /// save, and are dropped again on load.
    #[test]
    fn baked_eases_play_linearly_the_same() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = children_at(&file, &[]).into_iter().find(|&n| shape_of(&file, n).is_some()).unwrap();
        set_animation(&mut file, node, &[(0, [0, 0, 0], None), (10, [100, 0, 0], None), (16, [100, 30, 0], None)]);
        set_key_ease(&mut file, node, 0, "out");
        set_key_ease(&mut file, node, 10, "hold");
        let eased: Vec<[i32; 3]> = (0..=18).map(|t| pose(&file, node, t).unwrap().1).collect();
        let baked = bake_eases(&file).unwrap();
        let changes = magic_prism::vox_write::Changes { graph: true, ..Default::default() };
        let saved = magic_prism::vox::parse(&magic_prism::vox_write::save(&bytes, &baked, &changes)).unwrap();
        // MagicaVoxel: linear everywhere.
        let mut linear = saved.clone();
        if let Some(Node::Transform { frames, .. }) = linear.nodes.get_mut(&node) {
            for f in frames.iter_mut() {
                f.raw.remove("_ease");
            }
        }
        for t in 0..=18 {
            assert_eq!(pose(&linear, node, t).unwrap().1, eased[t as usize], "frame {t}");
        }
        let mut loaded = saved;
        strip_baked(&mut loaded);
        assert_eq!(key_frames(&loaded, node), vec![0, 10, 16]);
        assert_eq!(key_ease(&loaded, node, 0).as_deref(), Some("out"));
        assert!(bake_eases(&magic_prism::vox::parse(&bytes).unwrap()).is_none());
    }
}

#[cfg(test)]
mod ease_demo {
    use super::*;

    /// Writes /tmp/ease.vox: nest.vox's green bar sliding 40 voxels over frames 0-30.
    #[test]
    #[ignore]
    fn make_ease_demo() {
        let bytes = std::fs::read("/tmp/nest.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = children_at(&file, &[]).into_iter().find(|&n| file.nodes[&n].attrs().get("_name").map(String::as_str) == Some("green")).unwrap();
        let (_, t) = pose(&file, node, 0).unwrap();
        set_animation(&mut file, node, &[(0, t, None), (30, [t[0] - 40, t[1], t[2]], None)]);
        let changes = magic_prism::vox_write::Changes { graph: true, ..Default::default() };
        std::fs::write("/tmp/ease.vox", magic_prism::vox_write::save(&bytes, &file, &changes)).unwrap();
        // The same with Ease out, as Magic Mirror saves it (baked for MagicaVoxel).
        set_key_ease(&mut file, node, 0, "out");
        let baked = bake_eases(&file).unwrap();
        std::fs::write("/tmp/ease_out_baked.vox", magic_prism::vox_write::save(&bytes, &baked, &changes)).unwrap();
        for t in [0, 5, 10, 15, 30] {
            println!("frame {t}: x {}", pose(&file, node, t).unwrap().1[0]);
        }
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use magic_prism::scene::placements;

    fn world(file: &VoxFile) -> Vec<[i32; 3]> {
        world_at(file, 0)
    }

    fn world_at(file: &VoxFile, t: i32) -> Vec<[i32; 3]> {
        let mut v = vec![];
        for (_, p) in placements(file, t) {
            for vx in &file.models[p.model].voxels {
                v.push(magic_prism::scene::transform_voxel(file, &p, vx[0] as i32, vx[1] as i32, vx[2] as i32));
            }
        }
        v.sort();
        v
    }

    /// Ungrouping a group with keys (and an ease) merges its motion into its objects' keys:
    /// every voxel is where it was at every frame.
    #[test]
    fn ungroup_keyed_group_keeps_motion() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let top = children_at(&file, &[]);
        let picked = vec![top[0], top[top.len() - 1]];
        // One object moves on its own too.
        let p0 = pose(&file, picked[0], 0).unwrap().1;
        set_animation(&mut file, picked[0], &[(0, p0, None), (12, [7, 3, 1], None)]);
        let g = group(&mut file, &[], &picked).unwrap();
        set_animation(&mut file, g, &[(0, [0, 0, 0], None), (10, [20, -4, 6], None), (20, [-5, 9, 0], Some([0, -1, 0, 1, 0, 0, 0, 0, 1]))]);
        set_key_ease(&mut file, g, 10, "out");
        let before: Vec<_> = (0..=24).map(|t| world_at(&file, t)).collect();
        let kids = ungroup(&mut file, &[g]).unwrap();
        assert_eq!(kids, picked);
        for t in 0..=24 {
            assert_eq!(world_at(&file, t), before[t as usize], "frame {t}");
        }
    }

    /// Grouping and ungrouping keep every voxel in place, even with a moved and turned group.
    #[test]
    fn group_and_ungroup_keep_voxels() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let before = world(&file);
        let top = children_at(&file, &[]);
        let picked = vec![top[0], top[top.len() - 1]];
        let g = group(&mut file, &[], &picked).unwrap();
        assert_eq!(children_at(&file, &[g]), picked);
        assert_eq!(world(&file), before);
        // Move and turn the group, then ungroup: the objects keep the group's placement.
        set_position(&mut file, g, [5, -3, 2], None);
        rotate_z(&mut file, g, 1);
        let moved = world(&file);
        assert_ne!(moved, before);
        let kids = ungroup(&mut file, &[g]).unwrap();
        assert_eq!(kids, picked);
        assert!(!children_at(&file, &[]).contains(&g));
        assert_eq!(world(&file), moved);
        let _ = placements(&file, 0);
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    #[test]
    fn add_and_remove_layers() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let used = layers_in_use(&file);
        let id = add_layer(&mut file).unwrap();
        assert!(!used.contains(&id));
        assert_eq!(layers_in_use(&file).len(), used.len() + 1);
        // Move an object onto the new layer, then remove the layer: the object goes with it.
        let obj = children_at(&file, &[])[0];
        set_layer(&mut file, obj, id);
        let n = children_at(&file, &[]).len();
        assert_eq!(remove_layer(&mut file, id), 1);
        assert!(!children_at(&file, &[]).contains(&obj));
        assert_eq!(children_at(&file, &[]).len(), n - 1);
        assert_eq!(layers_in_use(&file), used);
        // All 16 in use: no more.
        for _ in 0..16 {
            add_layer(&mut file);
        }
        assert_eq!(layers_in_use(&file).len(), 16);
        assert!(add_layer(&mut file).is_none());
    }
}
