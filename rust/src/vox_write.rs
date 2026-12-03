//! Saving a .vox after edits. Everything that didn't change is copied byte for byte from the
//! original file (scene graph, materials, layers, render settings, notes), so a save only touches
//! the models, palette and camera slots that were actually edited, and MagicaVoxel reads the
//! result exactly as it wrote it.

use crate::vox::{encode_rotation, Dict, Model, Node, VoxFile};
use std::collections::HashMap;
use std::collections::HashSet;

/// What changed since the file was read.
#[derive(Default)]
pub struct Changes {
    /// Models (by index) whose voxels or size changed.
    pub models: HashSet<usize>,
    pub palette: bool,
    pub cameras: bool,
    /// Layers renamed or shown/hidden.
    pub layers: bool,
    /// Render settings (rOBJ) changed, e.g. camera keyframes.
    pub render_objects: bool,
    /// Palette materials (MATL) changed.
    pub materials: bool,
    /// Nodes added, removed, moved or renamed, or models added: the whole scene graph (and all
    /// models) is written again.
    pub graph: bool,
}

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], content: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(content.len() as i32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(content);
}

fn string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as i32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn dict(out: &mut Vec<u8>, d: &Dict) {
    let mut keys: Vec<&String> = d.keys().collect();
    keys.sort();
    out.extend_from_slice(&(keys.len() as i32).to_le_bytes());
    for k in keys {
        string(out, k);
        string(out, &d[k]);
    }
}

fn size_chunk(out: &mut Vec<u8>, m: &Model) {
    let mut c = vec![];
    for v in m.size {
        c.extend_from_slice(&v.to_le_bytes());
    }
    chunk(out, b"SIZE", &c);
}

fn xyzi_chunk(out: &mut Vec<u8>, m: &Model) {
    let mut c = Vec::with_capacity(4 + m.voxels.len() * 4);
    c.extend_from_slice(&(m.voxels.len() as i32).to_le_bytes());
    for v in &m.voxels {
        c.extend_from_slice(v);
    }
    chunk(out, b"XYZI", &c);
}

fn cameras_chunks(out: &mut Vec<u8>, cams: &[(i32, Dict)]) {
    for (id, d) in cams {
        let mut c = id.to_le_bytes().to_vec();
        dict(&mut c, d);
        chunk(out, b"rCAM", &c);
    }
}

fn i32s(out: &mut Vec<u8>, v: &[i32]) {
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

/// The scene graph, depth-first from the root, with ids renumbered to match chunk order
/// (MagicaVoxel drops subtrees silently otherwise). Unreachable nodes are left out.
fn graph_chunks(out: &mut Vec<u8>, file: &VoxFile) {
    if file.nodes.is_empty() {
        return;
    }
    let mut order = vec![];
    fn visit(file: &VoxFile, id: i32, order: &mut Vec<i32>, depth: u32) {
        if depth > 512 || order.contains(&id) {
            return;
        }
        let Some(n) = file.nodes.get(&id) else { return };
        order.push(id);
        match n {
            Node::Transform { child, .. } => visit(file, *child, order, depth + 1),
            Node::Group { children, .. } => children.iter().for_each(|c| visit(file, *c, order, depth + 1)),
            Node::Shape { .. } => {}
        }
    }
    visit(file, 0, &mut order, 0);
    let ids: HashMap<i32, i32> = order.iter().enumerate().map(|(k, &id)| (id, k as i32)).collect();
    for id in &order {
        let mut c = vec![];
        i32s(&mut c, &[ids[id]]);
        match &file.nodes[id] {
            Node::Transform { attrs, child, layer, frames } => {
                dict(&mut c, attrs);
                i32s(&mut c, &[ids.get(child).copied().unwrap_or(-1), -1, *layer, frames.len() as i32]);
                for f in frames {
                    let mut d = f.raw.clone();
                    let t = f.translation;
                    if t != [0; 3] || d.contains_key("_t") {
                        d.insert("_t".into(), format!("{} {} {}", t[0], t[1], t[2]));
                    }
                    if f.rotation != crate::vox::IDENTITY || d.contains_key("_r") {
                        d.insert("_r".into(), encode_rotation(&f.rotation).to_string());
                    }
                    match f.frame {
                        Some(n) => d.insert("_f".into(), n.to_string()),
                        None => d.remove("_f"),
                    };
                    dict(&mut c, &d);
                }
                chunk(out, b"nTRN", &c);
            }
            Node::Group { attrs, children } => {
                dict(&mut c, attrs);
                let kids: Vec<i32> = children.iter().filter_map(|k| ids.get(k).copied()).collect();
                i32s(&mut c, &[kids.len() as i32]);
                i32s(&mut c, &kids);
                chunk(out, b"nGRP", &c);
            }
            Node::Shape { attrs, models, model_attrs } => {
                dict(&mut c, attrs);
                i32s(&mut c, &[models.len() as i32]);
                for (k, (m, f)) in models.iter().enumerate() {
                    i32s(&mut c, &[*m]);
                    let mut d = model_attrs.get(k).cloned().unwrap_or_default();
                    if let Some(f) = f {
                        d.insert("_f".into(), f.to_string());
                    }
                    dict(&mut c, &d);
                }
                chunk(out, b"nSHP", &c);
            }
        }
    }
}

fn matl_chunks(out: &mut Vec<u8>, file: &VoxFile) {
    let mut ids: Vec<&i32> = file.materials.keys().collect();
    ids.sort();
    for id in ids {
        let mut c = id.to_le_bytes().to_vec();
        dict(&mut c, &file.materials[id]);
        chunk(out, b"MATL", &c);
    }
}

fn robj_chunks(out: &mut Vec<u8>, file: &VoxFile) {
    for d in &file.render_objects {
        let mut c = vec![];
        dict(&mut c, d);
        chunk(out, b"rOBJ", &c);
    }
}

fn layer_chunks(out: &mut Vec<u8>, file: &VoxFile) {
    for (id, d) in &file.layers {
        let mut c = id.to_le_bytes().to_vec();
        dict(&mut c, d);
        i32s(&mut c, &[-1]);
        chunk(out, b"LAYR", &c);
    }
}

/// The edited file. `original` must be the bytes `file` was parsed from.
pub fn save(original: &[u8], file: &VoxFile, changes: &Changes) -> Vec<u8> {
    let mut body = Vec::with_capacity(original.len() + 1024);
    let mut cameras_written = false;
    let mut layers_written = false;
    let mut robj_written = false;
    let mut matl_written = false;
    let had_models = file.chunks.iter().filter(|c| &c.id == b"XYZI").count();
    let graph = changes.graph || had_models != file.models.len();
    if graph {
        // Models first, then the scene graph, then everything else in its original order.
        for m in &file.models {
            size_chunk(&mut body, m);
            xyzi_chunk(&mut body, m);
        }
        graph_chunks(&mut body, file);
    }
    for c in &file.chunks {
        let structural = matches!(&c.id, b"SIZE" | b"XYZI" | b"nTRN" | b"nGRP" | b"nSHP");
        if graph && structural {
            continue;
        }
        if &c.id == b"MATL" && changes.materials {
            if !matl_written {
                matl_chunks(&mut body, file);
                matl_written = true;
            }
            continue;
        }
        if &c.id == b"rOBJ" && changes.render_objects {
            if !robj_written {
                robj_chunks(&mut body, file);
                robj_written = true;
            }
            continue;
        }
        if &c.id == b"LAYR" && changes.layers {
            if !layers_written {
                layer_chunks(&mut body, file);
                layers_written = true;
            }
            continue;
        }
        match (&c.id, c.model) {
            (b"SIZE", Some(m)) if changes.models.contains(&m) => size_chunk(&mut body, &file.models[m]),
            (b"XYZI", Some(m)) if changes.models.contains(&m) => xyzi_chunk(&mut body, &file.models[m]),
            (b"RGBA", _) if changes.palette => {
                let mut p = vec![];
                for k in 0..256 {
                    // Entry k is colour index k+1; the last entry has no index and is kept.
                    let rgba = if k < 255 { file.palette[k + 1] } else { original[c.end - 4..c.end].try_into().unwrap() };
                    p.extend_from_slice(&rgba);
                }
                chunk(&mut body, b"RGBA", &p);
            }
            (b"rCAM", _) if changes.cameras => {
                if !cameras_written {
                    cameras_chunks(&mut body, &file.cameras);
                    cameras_written = true;
                }
            }
            _ => body.extend_from_slice(&original[c.start..c.end]),
        }
    }
    if changes.materials && !matl_written {
        matl_chunks(&mut body, file);
    }
    if changes.render_objects && !robj_written {
        robj_chunks(&mut body, file);
    }
    if changes.layers && !layers_written {
        layer_chunks(&mut body, file);
    }
    if changes.cameras && !cameras_written {
        cameras_chunks(&mut body, &file.cameras);
    }
    let mut out = Vec::with_capacity(body.len() + 20);
    out.extend_from_slice(b"VOX ");
    out.extend_from_slice(&file.version.to_le_bytes());
    out.extend_from_slice(b"MAIN");
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&(body.len() as i32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// A dictionary with its keys in the order given (MagicaVoxel doesn't mind the order; keeping
/// it makes generated files reproducible byte for byte).
pub type Pairs = Vec<(String, String)>;

/// One model and where it sits, for `write_new`.
pub struct NewObject {
    pub name: String,
    pub size: [i32; 3],
    /// x, y, z, colour index.
    pub voxels: Vec<[u8; 4]>,
    pub translation: Option<[i32; 3]>,
    /// The nTRN `_r` byte.
    pub rotation: Option<u8>,
}

/// A scene made from nothing (generated test scenes), for `write_new`.
#[derive(Default)]
pub struct NewScene {
    pub objects: Vec<NewObject>,
    /// Colour index (1-255) → r, g, b. Missing entries are grey.
    pub palette: Vec<(usize, [u8; 3])>,
    pub materials: Vec<(i32, Pairs)>,
    pub render_objects: Vec<Pairs>,
    pub cameras: Vec<(i32, Pairs)>,
}

fn pairs(out: &mut Vec<u8>, d: &[(String, String)]) {
    out.extend_from_slice(&(d.len() as i32).to_le_bytes());
    for (k, v) in d {
        string(out, k);
        string(out, v);
    }
}

/// A new .vox file, laid out the way MagicaVoxel 0.99.7 accepts (and byte for byte what
/// writeVox in src/vox/writer.ts produces): version 200, the models, the scene graph depth-first
/// with ids 0..n-1 (root transform → group → a transform and shape per object), one layer, the
/// palette, materials in index order, render settings, cameras.
pub fn write_new(scene: &NewScene) -> Vec<u8> {
    let mut body = vec![];
    for o in &scene.objects {
        size_chunk(&mut body, &Model { size: o.size, voxels: o.voxels.clone() });
        xyzi_chunk(&mut body, &Model { size: o.size, voxels: o.voxels.clone() });
    }
    let mut c = vec![];
    i32s(&mut c, &[0, 0, 1, -1, -1, 1, 0]);
    chunk(&mut body, b"nTRN", &c);
    let mut c = vec![];
    i32s(&mut c, &[1, 0, scene.objects.len() as i32]);
    for i in 0..scene.objects.len() as i32 {
        i32s(&mut c, &[2 + i * 2]);
    }
    chunk(&mut body, b"nGRP", &c);
    for (i, o) in scene.objects.iter().enumerate() {
        let tid = 2 + i as i32 * 2;
        let mut c = vec![];
        i32s(&mut c, &[tid]);
        let name: Pairs = if o.name.is_empty() { vec![] } else { vec![("_name".into(), o.name.clone())] };
        pairs(&mut c, &name);
        i32s(&mut c, &[tid + 1, -1, 0, 1]);
        let mut frame: Pairs = vec![];
        if let Some(t) = o.translation {
            frame.push(("_t".into(), format!("{} {} {}", t[0], t[1], t[2])));
        }
        if let Some(r) = o.rotation {
            frame.push(("_r".into(), r.to_string()));
        }
        pairs(&mut c, &frame);
        chunk(&mut body, b"nTRN", &c);
        let mut c = vec![];
        i32s(&mut c, &[tid + 1, 0, 1, i as i32, 0]);
        chunk(&mut body, b"nSHP", &c);
    }
    let mut c = vec![];
    i32s(&mut c, &[0, 0, -1]);
    chunk(&mut body, b"LAYR", &c);
    let mut c = vec![];
    for k in 1..=256usize {
        let rgb = scene.palette.iter().rev().find(|(i, _)| *i == k).map(|(_, c)| *c).unwrap_or([128, 128, 128]);
        c.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    chunk(&mut body, b"RGBA", &c);
    let mut materials: Vec<&(i32, Pairs)> = scene.materials.iter().collect();
    materials.sort_by_key(|m| m.0);
    for (id, d) in materials {
        let mut c = id.to_le_bytes().to_vec();
        pairs(&mut c, d);
        chunk(&mut body, b"MATL", &c);
    }
    for d in &scene.render_objects {
        let mut c = vec![];
        pairs(&mut c, d);
        chunk(&mut body, b"rOBJ", &c);
    }
    for (id, d) in &scene.cameras {
        let mut c = id.to_le_bytes().to_vec();
        pairs(&mut c, d);
        chunk(&mut body, b"rCAM", &c);
    }
    let mut out = Vec::with_capacity(body.len() + 20);
    out.extend_from_slice(b"VOX ");
    out.extend_from_slice(&200i32.to_le_bytes());
    out.extend_from_slice(b"MAIN");
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&(body.len() as i32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// MagicaVoxel's default palette layout (the web app's `defaultPalette`): colour indices 1-215
/// are a 6-level colour cube (white first, blue changing fastest), then 10-step ramps of red,
/// green, blue and grey up to index 255.
pub fn magicavoxel_palette() -> Vec<(usize, [u8; 3])> {
    let levels = [255u8, 204, 153, 102, 51, 0];
    let mut out = Vec::with_capacity(255);
    for r in levels {
        for g in levels {
            for b in levels {
                if r != 0 || g != 0 || b != 0 {
                    out.push((out.len() + 1, [r, g, b]));
                }
            }
        }
    }
    let ramp = [238u8, 221, 187, 170, 136, 119, 85, 68, 34, 17];
    for ch in 0..3 {
        for v in ramp {
            let mut c = [0u8; 3];
            c[ch] = v;
            out.push((out.len() + 1, c));
        }
    }
    for v in ramp {
        out.push((out.len() + 1, [v, v, v]));
    }
    out
}

/// The side of the blank model a new scene starts with.
pub const EMPTY_MODEL_SIZE: i32 = 40;

/// A new scene to build in, as .vox bytes (the web app's New scene): one blank 40 × 40 × 40
/// model named "model" standing on the ground (node 2, under the root's group), one layer, and
/// MagicaVoxel's default palette. No materials, render settings or camera slots: both apps fall
/// back to their defaults for those.
pub fn empty_scene() -> Vec<u8> {
    let s = EMPTY_MODEL_SIZE;
    write_new(&NewScene {
        objects: vec![NewObject { name: "model".into(), size: [s, s, s], voxels: vec![], translation: Some([0, 0, s / 2]), rotation: None }],
        palette: magicavoxel_palette(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SceneBaker;

    fn world(file: VoxFile) -> (Vec<u8>, usize) {
        let b = SceneBaker::new(file, 0).unwrap();
        (b.grid.to_dense(), b.grid.voxel_count)
    }

    /// Rewriting the whole graph gives the same scene, with ids in depth-first order.
    #[test]
    fn graph_rewrite_keeps_the_scene() {
        let mut names = vec!["01-diffuse.vox", "02-materials.vox", "03-rotations.vox", "04-glass.vox", "05-fog-media.vox"].into_iter().map(|n| format!("../test-scenes/{n}")).collect::<Vec<_>>();
        if std::path::Path::new("../dist/simcity_v2.vox").exists() {
            names.push("../dist/simcity_v2.vox".into());
        }
        for name in names {
            let bytes = std::fs::read(&name).unwrap();
            let file = crate::vox::parse(&bytes).unwrap();
            let out = save(&bytes, &file, &Changes { graph: true, layers: true, ..Default::default() });
            let again = crate::vox::parse(&out).unwrap();
            assert_eq!(again.nodes.len(), file.nodes.len(), "{name}");
            assert_eq!(again.layers.len(), file.layers.len(), "{name}");
            assert_eq!(again.render_objects.len(), file.render_objects.len(), "{name}");
            // Node chunks appear in id order 0..n-1.
            let mut next = 0;
            for c in &again.chunks {
                if matches!(&c.id, b"nTRN" | b"nGRP" | b"nSHP") {
                    let id = i32::from_le_bytes(out[c.start + 12..c.start + 16].try_into().unwrap());
                    assert_eq!(id, next, "{name}");
                    next += 1;
                }
            }
            assert!(world(again) == world(file), "{name}");
        }
    }

    #[test]
    fn unchanged_saves_are_identical() {
        for name in ["01-diffuse.vox", "02-materials.vox", "03-rotations.vox", "04-glass.vox", "05-fog-media.vox"] {
            let bytes = std::fs::read(format!("../test-scenes/{name}")).unwrap();
            let file = crate::vox::parse(&bytes).unwrap();
            assert!(save(&bytes, &file, &Changes::default()) == bytes, "{name}");
        }
    }

    #[test]
    fn edited_models_and_cameras_round_trip() {
        let bytes = std::fs::read("../test-scenes/03-rotations.vox").unwrap();
        let mut file = crate::vox::parse(&bytes).unwrap();
        file.models[0].voxels.push([0, 0, 0, 7]);
        let mut d = Dict::new();
        d.insert("_mode".into(), "pers".into());
        d.insert("_radius".into(), "50".into());
        file.cameras.retain(|c| c.0 != 3);
        file.cameras.push((3, d));
        file.palette[7] = [1, 2, 3, 255];
        let mut glass = Dict::new();
        glass.insert("_type".into(), "_glass".into());
        glass.insert("_trans".into(), "0.8".into());
        file.materials.insert(7, glass);
        let changes = Changes { models: [0].into(), palette: true, cameras: true, materials: true, ..Default::default() };
        let again = crate::vox::parse(&save(&bytes, &file, &changes)).unwrap();
        assert_eq!(again.models[0].voxels.len(), file.models[0].voxels.len());
        assert_eq!(again.palette[7], [1, 2, 3, 255]);
        assert_eq!(again.materials[&7]["_type"], "_glass");
        assert_eq!(again.materials.len(), file.materials.len());
        assert_eq!(again.cameras.iter().find(|c| c.0 == 3).unwrap().1["_radius"], "50");
        assert_eq!(again.nodes.len(), file.nodes.len());
    }
    /// The ids of the node chunks, in file order.
    fn node_ids(bytes: &[u8]) -> Vec<i32> {
        let file = crate::vox::parse(bytes).unwrap();
        file.chunks.iter().filter(|c| matches!(&c.id, b"nTRN" | b"nGRP" | b"nSHP")).map(|c| i32::from_le_bytes(bytes[c.start + 12..c.start + 16].try_into().unwrap())).collect()
    }

    #[test]
    fn default_palette_is_magicavoxels_layout() {
        let p = magicavoxel_palette();
        assert_eq!(p.len(), 255);
        assert!(p.iter().enumerate().all(|(k, (i, _))| *i == k + 1));
        assert_eq!(p[0].1, [255, 255, 255]);
        assert_eq!(p[1].1, [255, 255, 204]);
        assert_eq!(p[214].1, [0, 0, 51]);
        assert_eq!(p[215].1, [238, 0, 0]);
        assert_eq!(p[225].1, [0, 238, 0]);
        assert_eq!(p[235].1, [0, 0, 238]);
        assert_eq!(p[245].1, [238, 238, 238]);
        assert_eq!(p[254].1, [17, 17, 17]);
    }

    #[test]
    fn empty_scene_is_one_blank_model_ready_to_build_in() {
        let bytes = empty_scene();
        let file = crate::vox::parse(&bytes).unwrap();
        assert_eq!(file.version, 200);
        assert_eq!(file.models.len(), 1);
        assert_eq!(file.models[0].size, [40, 40, 40]);
        assert!(file.models[0].voxels.is_empty());
        assert_eq!(file.nodes.len(), 4);
        assert_eq!(node_ids(&bytes), vec![0, 1, 2, 3]);
        match &file.nodes[&0] {
            Node::Transform { child, layer, .. } => assert_eq!((*child, *layer), (1, -1)),
            _ => panic!("node 0 isn't the root transform"),
        }
        match &file.nodes[&1] {
            Node::Group { children, .. } => assert_eq!(children, &vec![2]),
            _ => panic!("node 1 isn't the root group"),
        }
        match &file.nodes[&2] {
            Node::Transform { attrs, child, layer, frames } => {
                assert_eq!(attrs["_name"], "model");
                assert_eq!((*child, *layer), (3, 0));
                // The model's floor is on the ground (z = 0).
                assert_eq!(frames[0].translation, [0, 0, 20]);
            }
            _ => panic!("node 2 isn't the model's transform"),
        }
        assert!(matches!(&file.nodes[&3], Node::Shape { models, .. } if models == &vec![(0, None)]));
        assert_eq!(file.layers.len(), 1);
        assert_eq!(file.layers[0].0, 0);
        assert!(file.materials.is_empty() && file.render_objects.is_empty() && file.cameras.is_empty());
        for (i, rgb) in magicavoxel_palette() {
            assert_eq!(file.palette[i], [rgb[0], rgb[1], rgb[2], 255], "colour {i}");
        }
        // It bakes: an empty 40-voxel cube standing on z = 0.
        let b = SceneBaker::new(file, 0).unwrap();
        assert_eq!(b.grid.voxel_count, 0);
        assert_eq!(b.grid.dims, [40, 40, 40]);
        assert_eq!(b.grid.origin, [-20, -20, 0]);
    }

    /// Saving an empty scene untouched gives the same bytes; saving it after building in it
    /// (through the normal save path, graph rewritten or not) reads back the same, with the node
    /// ids still in MagicaVoxel's order.
    #[test]
    fn empty_scene_saves_and_reads_back() {
        let bytes = empty_scene();
        let mut file = crate::vox::parse(&bytes).unwrap();
        assert!(save(&bytes, &file, &Changes::default()) == bytes);
        let full = save(&bytes, &file, &Changes { graph: true, layers: true, palette: true, materials: true, cameras: true, render_objects: true, ..Default::default() });
        let again = crate::vox::parse(&full).unwrap();
        assert_eq!(node_ids(&full), vec![0, 1, 2, 3]);
        assert_eq!(again.nodes.len(), 4);
        assert_eq!(again.palette, file.palette);
        assert_eq!(again.layers, file.layers);
        assert_eq!(again.models[0].size, [40, 40, 40]);
        // Build in it.
        file.models[0].voxels = vec![[0, 0, 0, 1], [39, 39, 39, 216]];
        for changes in [Changes { models: [0].into(), ..Default::default() }, Changes { models: [0].into(), graph: true, ..Default::default() }] {
            let out = save(&bytes, &file, &changes);
            let again = crate::vox::parse(&out).unwrap();
            assert_eq!(again.models[0].voxels, file.models[0].voxels);
            assert_eq!(node_ids(&out), vec![0, 1, 2, 3]);
            assert_eq!(again.palette, file.palette);
            assert!(world(again) == world(crate::vox::parse(&save(&bytes, &file, &Changes { models: [0].into(), ..Default::default() })).unwrap()));
            // And a save of that save changes nothing.
            let reread = crate::vox::parse(&out).unwrap();
            assert!(save(&out, &reread, &Changes::default()) == out);
        }
    }
}
