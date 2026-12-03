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

/// A dictionary's pairs in the order they are stored (None if the bytes aren't a dictionary).
pub(crate) fn stored_pairs(b: &[u8]) -> Option<Pairs> {
    let mut pos = 0;
    let int = |pos: &mut usize| -> Option<usize> {
        let v = i32::from_le_bytes(b.get(*pos..*pos + 4)?.try_into().ok()?);
        *pos += 4;
        usize::try_from(v).ok()
    };
    let n = int(&mut pos)?;
    let mut out = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let text = |pos: &mut usize| -> Option<String> {
            let len = int(pos)?;
            let s = String::from_utf8_lossy(b.get(*pos..pos.checked_add(len)?)?).into_owned();
            *pos += len;
            Some(s)
        };
        let k = text(&mut pos)?;
        out.push((k, text(&mut pos)?));
    }
    Some(out)
}

/// One rOBJ chunk with its keys in the order given first (those it has), then any others sorted.
fn robj_chunk(out: &mut Vec<u8>, d: &Dict, first: &[&str]) {
    let mut keys: Vec<&str> = first.iter().copied().filter(|k| d.contains_key(*k)).collect();
    let mut rest: Vec<&str> = d.keys().map(|k| k.as_str()).filter(|k| !keys.contains(k)).collect();
    rest.sort();
    keys.extend(rest);
    let mut c = vec![];
    c.extend_from_slice(&(keys.len() as i32).to_le_bytes());
    for k in keys {
        string(&mut c, k);
        string(&mut c, &d[k]);
    }
    chunk(out, b"rOBJ", &c);
}

/// A render setting the file didn't have: `_type` first, then MagicaVoxel's order for its kind.
fn new_robj_chunk(out: &mut Vec<u8>, d: &Dict) {
    let mut first = vec!["_type"];
    if let Some(order) = d.get("_type").and_then(|t| crate::vox_settings::robj_key_order(t)) {
        first.extend(order.iter().map(|(k, _)| *k));
    }
    robj_chunk(out, d, &first);
}

/// Writes the rOBJ chunks of a save whose render settings changed. Each chunk of the original
/// is matched to the render setting of the same `_type` (the nth of a type to the nth): one
/// whose keys and values are as stored is copied byte for byte, one that differs is written with
/// its keys in their stored order (new keys after them), and one with no match was removed.
/// Render settings the original didn't have follow its last rOBJ chunk.
struct RenderObjects {
    used: Vec<bool>,
    left: usize,
}

impl RenderObjects {
    fn new(file: &VoxFile) -> Self {
        RenderObjects { used: vec![false; file.render_objects.len()], left: file.chunks.iter().filter(|c| &c.id == b"rOBJ").count() }
    }

    /// The next rOBJ chunk of the original (header included).
    fn next(&mut self, out: &mut Vec<u8>, file: &VoxFile, original: &[u8]) {
        let stored = original.get(12..).and_then(stored_pairs);
        let kind = stored.as_ref().and_then(|p| p.iter().find(|(k, _)| k == "_type")).map(|(_, v)| v.as_str());
        let found = (0..self.used.len()).find(|&i| !self.used[i] && file.render_objects[i].get("_type").map(|t| t.as_str()) == kind);
        if let Some(i) = found {
            self.used[i] = true;
            let d = &file.render_objects[i];
            let stored = stored.unwrap_or_default();
            if stored.len() == d.len() && stored.iter().all(|(k, v)| d.get(k) == Some(v)) {
                out.extend_from_slice(original);
            } else {
                robj_chunk(out, d, &stored.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>());
            }
        }
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            self.rest(out, file);
        }
    }

    /// The render settings not written yet.
    fn rest(&mut self, out: &mut Vec<u8>, file: &VoxFile) {
        for (i, d) in file.render_objects.iter().enumerate() {
            if !std::mem::replace(&mut self.used[i], true) {
                new_robj_chunk(out, d);
            }
        }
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
    let mut robj = RenderObjects::new(file);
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
            robj.next(&mut body, file, &original[c.start..c.end]);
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
    if changes.render_objects {
        robj.rest(&mut body, file);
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
    /// LAYR chunks, ids 0 up. None: one bare layer 0.
    pub layers: Option<Vec<Pairs>>,
    /// The texts of a closing NOTE chunk (MagicaVoxel's names for its palette rows), if any.
    pub notes: Option<Vec<String>>,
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
    match &scene.layers {
        None => {
            let mut c = vec![];
            i32s(&mut c, &[0, 0, -1]);
            chunk(&mut body, b"LAYR", &c);
        }
        Some(layers) => {
            for (id, d) in layers.iter().enumerate() {
                let mut c = (id as i32).to_le_bytes().to_vec();
                pairs(&mut c, d);
                i32s(&mut c, &[-1]);
                chunk(&mut body, b"LAYR", &c);
            }
        }
    }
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
    if let Some(notes) = &scene.notes {
        let mut c = (notes.len() as i32).to_le_bytes().to_vec();
        for n in notes {
            string(&mut c, n);
        }
        chunk(&mut body, b"NOTE", &c);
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

/// The side of the solid model a new scene starts with.
pub const NEW_MODEL_SIZE: i32 = 40;

/// The palette index a new scene's model is filled with (the palette's first colour).
pub const NEW_MODEL_COLOUR: u8 = 1;

/// The colours MagicaVoxel gives its 16 layers.
const LAYER_COLOURS: [&str; 16] = ["255 204 153", "255 80 80", "246 129 143", "177 83 200", "86 135 210", "80 85 200", "60 165 163", "144 180 75", "150 150 150", "150 150 150", "150 150 150", "150 150 150", "150 150 150", "150 150 150", "150 150 150", "150 150 150"];

/// The material MagicaVoxel saves for a palette colour nobody has touched (diffuse: no `_type`).
const DIFFUSE: [(&str, &str); 4] = [("_rough", "0.1"), ("_ior", "0.3"), ("_ri", "1.3"), ("_d", "0.05")];

/// A camera slot nobody has stored.
const UNUSED_CAMERA: [(&str, &str); 6] = [("_mode", "pers"), ("_focus", "0 0 0"), ("_angle", "0 0 0"), ("_radius", "0"), ("_frustum", "0.414214"), ("_fov", "45")];

/// A new scene to build in, as .vox bytes: one 40 × 40 × 40 model named "model", filled solid
/// with the palette's first colour (64,000 voxels, to carve, paint and add to), standing on the
/// ground (node 2, under the root's group), on layer 0, and MagicaVoxel's default palette.
/// It carries everything a file saved by MagicaVoxel 0.99.7 does, in its order and with its
/// default text (taken from the files it saved in test-scenes/reference/match): 16 layers, 256
/// diffuse materials, every render setting (`vox_settings::MAGICAVOXEL_ROBJ`), 10 unused camera
/// slots and the palette notes. MagicaVoxel keeps the previously opened scene's values for
/// anything a file leaves out, so a bare file would open there with some other scene's look.
pub fn new_scene() -> Vec<u8> {
    let s = NEW_MODEL_SIZE;
    let n = s as u8;
    let voxels = (0..n).flat_map(|z| (0..n).flat_map(move |y| (0..n).map(move |x| [x, y, z, NEW_MODEL_COLOUR]))).collect();
    let kv = |p: &[(&str, &str)]| p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Pairs>();
    let mut notes = vec![String::new(); 32];
    notes[0] = "NOTE".into();
    write_new(&NewScene {
        objects: vec![NewObject { name: "model".into(), size: [s, s, s], voxels, translation: Some([0, 0, s / 2]), rotation: None }],
        palette: magicavoxel_palette(),
        layers: Some(LAYER_COLOURS.iter().map(|c| kv(&[("_color", c)])).collect()),
        materials: (1..=256).map(|i| (i, kv(&DIFFUSE))).collect(),
        render_objects: crate::vox_settings::MAGICAVOXEL_ROBJ.iter().map(|(kind, keys)| [&[("_type", *kind)][..], keys].concat().iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()).collect(),
        cameras: (0..10).map(|i| (i, kv(&UNUSED_CAMERA))).collect(),
        notes: Some(notes),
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
    fn new_scene_is_one_solid_model_ready_to_build_in() {
        let bytes = new_scene();
        let file = crate::vox::parse(&bytes).unwrap();
        assert_eq!(file.version, 200);
        assert_eq!(file.models.len(), 1);
        assert_eq!(file.models[0].size, [40, 40, 40]);
        // Filled solid with the palette's first colour: every cell, once each.
        assert_eq!(file.models[0].voxels.len(), 64_000);
        assert!(file.models[0].voxels.iter().all(|v| v[3] == 1));
        let cells: std::collections::HashSet<[u8; 3]> = file.models[0].voxels.iter().map(|v| [v[0], v[1], v[2]]).collect();
        assert_eq!(cells.len(), 64_000);
        assert!(cells.iter().all(|c| c.iter().all(|&k| k < 40)));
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
        assert_eq!(file.layers.iter().map(|l| l.0).collect::<Vec<_>>(), (0..16).collect::<Vec<_>>());
        assert!(file.hidden_layers.is_empty());
        for (i, rgb) in magicavoxel_palette() {
            assert_eq!(file.palette[i], [rgb[0], rgb[1], rgb[2], 255], "colour {i}");
        }
        // It bakes: a solid 40-voxel cube standing on z = 0.
        let b = SceneBaker::new(file, 0).unwrap();
        assert_eq!(b.grid.voxel_count, 64_000);
        assert_eq!(b.grid.dims, [40, 40, 40]);
        assert_eq!(b.grid.origin, [-20, -20, 0]);
    }

    /// A new scene has what a file saved by MagicaVoxel 0.99.7 has, in its order: after the
    /// model and scene graph come 16 layers, the palette, 256 materials, 15 render settings, 10
    /// camera slots and the notes. Chunk for chunk they are the bytes of a scene MagicaVoxel
    /// saved (all but the palette, the camera that scene stored in slot 0, and the render
    /// settings that scene set, which are MagicaVoxel's defaults here).
    #[test]
    fn new_scene_carries_what_magicavoxel_saves() {
        let bytes = new_scene();
        let file = crate::vox::parse(&bytes).unwrap();
        let donor_bytes = std::fs::read("../test-scenes/reference/match/sky-atm-sun25.vox").unwrap();
        let donor = crate::vox::parse(&donor_bytes).unwrap();
        let after_graph = |f: &VoxFile, b: &[u8]| f.chunks.iter().filter(|c| !matches!(&c.id, b"SIZE" | b"XYZI" | b"nTRN" | b"nGRP" | b"nSHP")).map(|c| (c.id, b[c.start..c.end].to_vec())).collect::<Vec<_>>();
        let (ours, theirs) = (after_graph(&file, &bytes), after_graph(&donor, &donor_bytes));
        let ids = |v: &[([u8; 4], Vec<u8>)]| v.iter().map(|c| String::from_utf8_lossy(&c.0).into_owned()).collect::<Vec<_>>();
        assert_eq!(ids(&ours), ids(&theirs));
        let count = |id: &[u8; 4]| ours.iter().filter(|c| &c.0 == id).count();
        assert_eq!((count(b"LAYR"), count(b"RGBA"), count(b"MATL"), count(b"rOBJ"), count(b"rCAM"), count(b"NOTE")), (16, 1, 256, 15, 10, 1));
        assert_eq!(ours.len(), 299);
        // The donor set its sky, sun, sky brightness and bloom-free film; the rest is the same.
        let mut different = vec![];
        for (k, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            if a.1 != b.1 {
                different.push(match &a.0 {
                    b"rOBJ" => stored_pairs(&a.1[12..]).unwrap()[0].1.clone(),
                    id => format!("{} {}", String::from_utf8_lossy(id), k),
                });
            }
        }
        assert_eq!(different, vec!["RGBA 16", "_env", "_inf", "rCAM 288"]);
        // The scene graph is laid out as MagicaVoxel lays it out too (the donor's first object).
        let nodes = |f: &VoxFile, b: &[u8]| f.chunks.iter().filter(|c| matches!(&c.id, b"nTRN" | b"nGRP" | b"nSHP")).map(|c| b[c.start..c.end].to_vec()).collect::<Vec<_>>();
        let (ours, theirs) = (nodes(&file, &bytes), nodes(&donor, &donor_bytes));
        assert!(ours[0] == theirs[0] && ours[3] == theirs[3]);
        assert_eq!(ours[2].len(), theirs[2].len() + "model".len() - "slab".len() + "0 0 20".len() - "0 0 1".len());
        // Nothing in it is a stored camera, so the app frames the model; and what the app reads
        // from it is MagicaVoxel's defaults.
        assert!(crate::vox_settings::stored_camera_slots(&file).is_empty());
        let s = crate::settings::Snapshot(crate::vox_settings::settings_from_vox(&file));
        assert_eq!((s.string("sky.mode", ""), s.num("sun.intensity", 0.0), s.num("sun.pitch", 0.0), s.num("sun.yaw", 0.0), s.num("sky.intensity", 0.0)), ("uniform".into(), 0.7, 50.0, 50.0, 0.7));
        assert_eq!((s.num("rt.diffuse", 0.0), s.num("rt.specular", 0.0), s.num("rt.scatter", 0.0), s.num("rt.energy", 0.0), s.num("cam.aperture", 9.0), s.num("fog.density", 9.0)), (2.0, 5.0, 5.0, 3.0, 0.0, 0.0));
        assert!(!s.0.contains_key("cam.target") && !s.0.contains_key("cam.keys"));
    }

    /// `prism inspect` of a new scene shows the layers, render settings and camera slots, and
    /// the file saves again byte for byte: untouched, and with the render settings it was opened
    /// with written back.
    #[test]
    fn new_scene_inspects_and_resaves_the_same() {
        let bytes = new_scene();
        let report = crate::inspect::report(&bytes).unwrap();
        assert!(report.contains("other chunks [NOTE]"), "{report}");
        assert!(report.contains("layers 0: 1: 2: 3: 4: 5: 6: 7: 8: 9: 10: 11: 12: 13: 14: 15:"), "{report}");
        assert!(report.contains("layers in use 1 of 16"), "{report}");
        assert!(report.contains("non-diffuse materials (0):"), "{report}");
        assert_eq!(report.lines().filter(|l| l.starts_with("rOBJ ")).count(), 15);
        assert_eq!(report.lines().filter(|l| l.starts_with("rCAM ")).count(), 10);
        // The solid model: 64,000 voxels of colour 1 on a 40-cube grid standing on z = 0.
        assert!(report.contains("grid 40×40×40 origin -20,-20,0 voxels 64000\n"), "{report}");
        let file = crate::vox::parse(&bytes).unwrap();
        let b = crate::scene::SceneBaker::new(file, 0).unwrap();
        let info = crate::inspect::gather(&b.file, &b.grid, b.time);
        assert_eq!((info.voxels, info.colours_in_use), (64_000, 1));
        assert!(info.rows().iter().any(|(label, value)| *label == "Voxels" && value == "64,000"));
        for line in ["rOBJ {\"_type\":\"_bounce\",\"_diffuse\":\"2\",\"_energy\":\"3\",\"_scatter\":\"5\",\"_specular\":\"5\"}", "rOBJ {\"_type\":\"_env\",\"_mode\":\"0\"}", "rOBJ {\"_type\":\"_inf\",\"_angle\":\"50 50\",\"_area\":\"0.07\",\"_disk\":\"0\",\"_i\":\"0.7\",\"_k\":\"255 255 255\"}", "rOBJ {\"_type\":\"_setting\",\"_bg_a\":\"0\",\"_bg_c\":\"0\",\"_cell\":\"1\",\"_edge\":\"0\",\"_grid\":\"0\",\"_ground\":\"1\",\"_scale\":\"1 1 1\"}"] {
            assert!(report.contains(line), "{line}\n{report}");
        }
        let mut file = crate::vox::parse(&bytes).unwrap();
        assert_eq!(file.materials.len(), 256);
        assert!(save(&bytes, &file, &Changes::default()) == bytes);
        let mut s = crate::settings::Snapshot(Default::default());
        for d in crate::setting_defs::DEFS {
            s.set(d.key, d.default_value());
        }
        for (k, v) in crate::vox_settings::settings_from_vox(&file) {
            s.set(&k, v);
        }
        assert!(!crate::vox_settings::settings_to_vox(&mut file, &s));
        assert!(save(&bytes, &file, &Changes { render_objects: true, ..Default::default() }) == bytes);
    }

    /// Saving a new scene untouched gives the same bytes; saving it after building in it
    /// (through the normal save path, graph rewritten or not) reads back the same, with the node
    /// ids still in MagicaVoxel's order.
    #[test]
    fn new_scene_saves_and_reads_back() {
        let bytes = new_scene();
        let mut file = crate::vox::parse(&bytes).unwrap();
        assert!(save(&bytes, &file, &Changes::default()) == bytes);
        let full = save(&bytes, &file, &Changes { graph: true, layers: true, palette: true, materials: true, cameras: true, render_objects: true, ..Default::default() });
        let again = crate::vox::parse(&full).unwrap();
        assert_eq!(node_ids(&full), vec![0, 1, 2, 3]);
        assert_eq!(again.nodes.len(), 4);
        assert_eq!(again.palette, file.palette);
        assert_eq!(again.layers, file.layers);
        assert_eq!(again.models[0].size, [40, 40, 40]);
        // Build in it: carve it down to two voxels, one repainted.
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
