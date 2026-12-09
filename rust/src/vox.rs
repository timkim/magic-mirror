//! MagicaVoxel .vox reader (mirrors src/vox/parser.ts). Reads models, palette, materials,
//! scene graph and layers; render settings come from the app's settings snapshot instead.

use std::collections::HashMap;

pub type Dict = HashMap<String, String>;
/// Row-major 3×3 rotation with entries -1, 0, 1.
pub type Rot3 = [i32; 9];
pub const IDENTITY: Rot3 = [1, 0, 0, 0, 1, 0, 0, 0, 1];

#[derive(Clone)]
pub struct Model {
    pub size: [i32; 3],
    /// Packed voxels: x, y, z, colour index.
    pub voxels: Vec<[u8; 4]>,
}

#[derive(Clone)]
pub struct TransformFrame {
    pub rotation: Rot3,
    pub translation: [i32; 3],
    pub frame: Option<i32>,
    /// The frame's dictionary as read (keeps keys this reader doesn't use).
    pub raw: Dict,
}

#[derive(Clone)]
pub enum Node {
    Transform { attrs: Dict, child: i32, layer: i32, frames: Vec<TransformFrame> },
    Group { attrs: Dict, children: Vec<i32> },
    Shape { attrs: Dict, models: Vec<(i32, Option<i32>)>, model_attrs: Vec<Dict> },
}

impl Node {
    pub fn attrs(&self) -> &Dict {
        match self {
            Node::Transform { attrs, .. } | Node::Group { attrs, .. } | Node::Shape { attrs, .. } => attrs,
        }
    }

    pub fn attrs_mut(&mut self) -> &mut Dict {
        match self {
            Node::Transform { attrs, .. } | Node::Group { attrs, .. } | Node::Shape { attrs, .. } => attrs,
        }
    }
}

#[derive(Clone)]
pub struct VoxFile {
    pub models: Vec<Model>,
    /// palette[i] is the RGBA colour used by voxel colour index i (entry 0 unused).
    pub palette: [[u8; 4]; 256],
    pub materials: HashMap<i32, Dict>,
    pub nodes: HashMap<i32, Node>,
    pub hidden_layers: Vec<i32>,
    /// LAYR chunks: id and dictionary (`_name`, `_hidden`, `_color`).
    pub layers: Vec<(i32, Dict)>,
    /// rOBJ render settings, each a dictionary with a `_type` (e.g. `_inf` for the sun).
    pub render_objects: Vec<Dict>,
    /// rCAM camera slots (0-9) as stored.
    pub cameras: Vec<(i32, Dict)>,
    /// Every chunk inside MAIN, in file order, so a save can copy what it doesn't change.
    pub chunks: Vec<ChunkSpan>,
    pub version: i32,
}

/// Where one chunk (header included) sits in the original bytes.
#[derive(Clone, Debug)]
pub struct ChunkSpan {
    pub id: [u8; 4],
    pub start: usize,
    pub end: usize,
    /// For SIZE and XYZI: the model they describe.
    pub model: Option<usize>,
}

impl VoxFile {
    /// The rOBJ dictionary of one kind (`_inf`, `_uni`, `_lens`, ...).
    pub fn render_object(&self, kind: &str) -> Option<&Dict> {
        self.render_objects.iter().find(|d| d.get("_type").map(|t| t == kind).unwrap_or(false))
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
    end: usize,
}

impl<'a> Reader<'a> {
    fn need(&self, n: usize) -> Result<(), String> {
        if self.pos + n > self.end { Err(format!("unexpected end of .vox data at byte {}", self.pos)) } else { Ok(()) }
    }
    fn i32(&mut self) -> Result<i32, String> {
        self.need(4)?;
        let v = i32::from_le_bytes(self.b[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }
    fn id(&mut self) -> Result<[u8; 4], String> {
        self.need(4)?;
        let v = self.b[self.pos..self.pos + 4].try_into().unwrap();
        self.pos += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.i32()?.max(0) as usize;
        self.need(n)?;
        let s = String::from_utf8_lossy(&self.b[self.pos..self.pos + n]).into_owned();
        self.pos += n;
        Ok(s)
    }
    fn dict(&mut self) -> Result<Dict, String> {
        let n = self.i32()?;
        let mut d = Dict::new();
        for _ in 0..n.max(0) {
            let k = self.string()?;
            let v = self.string()?;
            d.insert(k, v);
        }
        Ok(d)
    }
}

/// Decode the nTRN `_r` byte (bits 0-1 and 2-3: columns of rows 0 and 1; bits 4-6: signs).
pub fn decode_rotation(r: u8) -> Rot3 {
    let c0 = (r & 3) as usize;
    let c1 = ((r >> 2) & 3) as usize;
    let c2 = (3 - c0 as i32 - c1 as i32).clamp(0, 2) as usize;
    let mut m = [0; 9];
    m[c0] = if r & 16 != 0 { -1 } else { 1 };
    m[3 + c1] = if r & 32 != 0 { -1 } else { 1 };
    m[6 + c2] = if r & 64 != 0 { -1 } else { 1 };
    m
}

fn vec3(s: Option<&String>) -> [i32; 3] {
    let mut out = [0; 3];
    if let Some(s) = s {
        for (i, p) in s.split_whitespace().take(3).enumerate() {
            out[i] = p.parse::<f64>().map(|v| v as i32).unwrap_or(0);
        }
    }
    out
}

/// The nTRN `_r` byte for a rotation matrix (the inverse of decode_rotation).
pub fn encode_rotation(m: &Rot3) -> u8 {
    let col = |row: usize| (0..3).find(|&c| m[row * 3 + c] != 0).unwrap_or(row);
    let neg = |row: usize| m[row * 3 + col(row)] < 0;
    (col(0) as u8) | ((col(1) as u8) << 2) | if neg(0) { 16 } else { 0 } | if neg(1) { 32 } else { 0 } | if neg(2) { 64 } else { 0 }
}

pub fn parse(bytes: &[u8]) -> Result<VoxFile, String> {
    let mut r = Reader { b: bytes, pos: 0, end: bytes.len() };
    if &r.id()? != b"VOX " {
        return Err("not a MagicaVoxel .vox file".into());
    }
    let version = r.i32()?;
    let mut file = VoxFile {
        models: vec![],
        palette: default_palette(),
        materials: HashMap::new(),
        nodes: HashMap::new(),
        hidden_layers: vec![],
        layers: vec![],
        render_objects: vec![],
        cameras: vec![],
        chunks: vec![],
        version,
    };
    let mut pending_size = [0; 3];

    // Chunks nest (MAIN holds everything); walk linearly and step into children.
    while r.pos + 12 <= r.end {
        let id = r.id()?;
        let content = r.i32()?.max(0) as usize;
        let _children = r.i32()?;
        let header = r.pos - 12;
        let start = r.pos;
        let end = (start + content).min(bytes.len());
        if &id != b"MAIN" {
            let model = match &id {
                b"SIZE" => Some(file.models.len()),
                b"XYZI" => Some(file.models.len()),
                _ => None,
            };
            file.chunks.push(ChunkSpan { id, start: header, end, model });
        }
        let mut c = Reader { b: bytes, pos: start, end };
        match &id {
            b"SIZE" => pending_size = [c.i32()?, c.i32()?, c.i32()?],
            b"XYZI" => {
                let n = c.i32()?.max(0) as usize;
                c.need(n * 4)?;
                let voxels = bytes[c.pos..c.pos + n * 4].chunks_exact(4).map(|v| [v[0], v[1], v[2], v[3]]).collect();
                file.models.push(Model { size: pending_size, voxels });
            }
            b"RGBA" => {
                let raw = &bytes[start..end];
                let mut pal = [[0u8; 4]; 256];
                for k in 0..255.min(raw.len() / 4) {
                    pal[k + 1] = [raw[k * 4], raw[k * 4 + 1], raw[k * 4 + 2], raw[k * 4 + 3]];
                }
                file.palette = pal;
            }
            b"MATL" => {
                let mid = c.i32()?;
                file.materials.insert(mid, c.dict()?);
            }
            b"nTRN" => {
                let nid = c.i32()?;
                let attrs = c.dict()?;
                let child = c.i32()?;
                c.i32()?;
                let layer = c.i32()?;
                let n = c.i32()?;
                let mut frames = vec![];
                for _ in 0..n.max(0) {
                    let f = c.dict()?;
                    frames.push(TransformFrame {
                        rotation: f.get("_r").and_then(|v| v.parse::<u8>().ok()).map(decode_rotation).unwrap_or(IDENTITY),
                        translation: vec3(f.get("_t")),
                        frame: f.get("_f").and_then(|v| v.parse().ok()),
                        raw: f,
                    });
                }
                if frames.is_empty() {
                    frames.push(TransformFrame { rotation: IDENTITY, translation: [0; 3], frame: None, raw: Dict::new() });
                }
                file.nodes.insert(nid, Node::Transform { attrs, child, layer, frames });
            }
            b"nGRP" => {
                let nid = c.i32()?;
                let attrs = c.dict()?;
                let n = c.i32()?;
                let mut children = vec![];
                for _ in 0..n.max(0) {
                    children.push(c.i32()?);
                }
                file.nodes.insert(nid, Node::Group { attrs, children });
            }
            b"nSHP" => {
                let nid = c.i32()?;
                let attrs = c.dict()?;
                let n = c.i32()?;
                let mut models = vec![];
                let mut model_attrs = vec![];
                for _ in 0..n.max(0) {
                    let m = c.i32()?;
                    let d = c.dict()?;
                    models.push((m, d.get("_f").and_then(|v| v.parse().ok())));
                    model_attrs.push(d);
                }
                file.nodes.insert(nid, Node::Shape { attrs, models, model_attrs });
            }
            b"rOBJ" => file.render_objects.push(c.dict()?),
            b"rCAM" => {
                let cid = c.i32()?;
                file.cameras.push((cid, c.dict()?));
            }
            b"LAYR" => {
                let lid = c.i32()?;
                let attrs = c.dict()?;
                if attrs.get("_hidden").map(|v| v == "1").unwrap_or(false) {
                    file.hidden_layers.push(lid);
                }
                file.layers.push((lid, attrs));
            }
            _ => {}
        }
        // MAIN's content is empty and its children follow directly, so just continue after content.
        r.pos = end;
    }
    check_scene_graph(&file.nodes)?;
    Ok(file)
}

/// The scene graph must have no loops, and must not unfold into an absurd number of objects.
/// MagicaVoxel writes trees, and older files (version 150) also let several transforms share one
/// shape, which is fine. A loop (from a damaged or crafted file) would make every walk over the
/// graph never end, and a deep chain of shared groups would make it repeat work exponentially,
/// so both are refused here. Links to nodes that don't exist are left for the walkers, which skip
/// them.
fn check_scene_graph(nodes: &HashMap<i32, Node>) -> Result<(), String> {
    /// Far beyond any real scene (the largest have tens of thousands of objects).
    const MAX_UNFOLDED: u64 = 10_000_000;
    let kids = |n: &Node| -> Vec<i32> {
        match n {
            Node::Transform { child, .. } => vec![*child],
            Node::Group { children, .. } => children.clone(),
            Node::Shape { .. } => vec![],
        }
    };
    // Depth-first from every node, without recursion: 1 = on the current path, 2 = done. Each
    // finished node knows how many nodes it unfolds into (itself plus its children's, shared
    // children counted once per use), capped so the sum can't overflow.
    let mut state: HashMap<i32, u8> = HashMap::new();
    let mut size: HashMap<i32, u64> = HashMap::new();
    let mut ids: Vec<i32> = nodes.keys().copied().collect();
    ids.sort_unstable();
    for root in ids {
        if state.contains_key(&root) {
            continue;
        }
        let mut stack: Vec<(i32, bool)> = vec![(root, false)];
        while let Some((id, finished)) = stack.pop() {
            let ks: Vec<i32> = nodes.get(&id).map(kids).unwrap_or_default().into_iter().filter(|k| nodes.contains_key(k)).collect();
            if finished {
                let total = ks.iter().fold(1u64, |a, k| a.saturating_add(size.get(k).copied().unwrap_or(1))).min(MAX_UNFOLDED + 1);
                if total > MAX_UNFOLDED {
                    return Err(format!("damaged scene graph: node {id} unfolds into more than {MAX_UNFOLDED} objects"));
                }
                size.insert(id, total);
                state.insert(id, 2);
                continue;
            }
            match state.get(&id) {
                Some(2) => continue,
                Some(_) => return Err(format!("damaged scene graph: node {id} is part of a loop")),
                None => {}
            }
            state.insert(id, 1);
            stack.push((id, true));
            for k in ks {
                match state.get(&k) {
                    Some(1) => return Err(format!("damaged scene graph: node {k} is part of a loop")),
                    Some(_) => {}
                    None => stack.push((k, false)),
                }
            }
        }
    }
    Ok(())
}

fn default_palette() -> [[u8; 4]; 256] {
    let mut p = [[0u8; 4]; 256];
    for (i, c) in p.iter_mut().enumerate().skip(1) {
        let v = (255 - ((i - 1) as f32 / 254.0 * 200.0).round() as i32) as u8;
        *c = [v, v, v, 255];
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(r: u8, v: [i32; 3]) -> [i32; 3] {
        let m = decode_rotation(r);
        [0, 1, 2].map(|i| m[i * 3] * v[0] + m[i * 3 + 1] * v[1] + m[i * 3 + 2] * v[2])
    }

    #[test]
    fn rotation_bytes_round_trip() {
        for r in [4u8, 17, 52, 33, 4 | 16, 4 | 64, 9, 24, 98] {
            let m = decode_rotation(r);
            assert_eq!(decode_rotation(encode_rotation(&m)), m, "{r}");
        }
    }

    fn trn(child: i32) -> Node {
        Node::Transform { attrs: Dict::new(), child, layer: 0, frames: vec![] }
    }
    fn grp(children: Vec<i32>) -> Node {
        Node::Group { attrs: Dict::new(), children }
    }
    fn shp() -> Node {
        Node::Shape { attrs: Dict::new(), models: vec![(0, None)], model_attrs: vec![Dict::new()] }
    }
    fn graph(nodes: Vec<(i32, Node)>) -> Result<(), String> {
        check_scene_graph(&nodes.into_iter().collect())
    }

    #[test]
    fn scene_graph_trees_pass() {
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![2, 4])), (2, trn(3)), (3, shp()), (4, trn(5)), (5, shp())]).is_ok());
        // A link to a missing node is tolerated.
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![2, 99])), (2, trn(3)), (3, shp())]).is_ok());
        assert!(graph(vec![]).is_ok());
    }

    #[test]
    fn scene_graph_shared_shapes_pass() {
        // Older files (version 150) let several transforms use one shape.
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![2, 4])), (2, trn(3)), (4, trn(3)), (3, shp())]).is_ok());
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![2, 2])), (2, trn(3)), (3, shp())]).is_ok());
    }

    #[test]
    fn scene_graph_that_unfolds_exponentially_is_refused() {
        // 40 levels of a group using the level below twice: 2^40 objects.
        let mut nodes = vec![(0, trn(1)), (1, grp(vec![2, 2]))];
        for l in 0..40 {
            let (t, g) = (2 + 2 * l, 3 + 2 * l);
            nodes.push((t, trn(g)));
            nodes.push((g, if l == 39 { shp() } else { grp(vec![g + 1, g + 1]) }));
        }
        let e = graph(nodes).unwrap_err();
        assert!(e.contains("unfolds"), "{e}");
    }

    #[test]
    fn scene_graph_loops_are_refused() {
        // Back to the root.
        let e = graph(vec![(0, trn(1)), (1, grp(vec![2])), (2, trn(0))]).unwrap_err();
        assert!(e.contains("loop"), "{e}");
        // A node that is its own child.
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![])), (5, trn(5))]).unwrap_err().contains("node 5"));
        // A loop cut off from the root.
        assert!(graph(vec![(0, trn(1)), (1, grp(vec![])), (7, trn(8)), (8, grp(vec![7]))]).is_err());
    }

    #[test]
    fn rotation_bytes() {
        assert_eq!(apply(4, [1, 0, 0]), [1, 0, 0]);
        assert_eq!(apply(17, [1, 0, 0]), [0, 1, 0]);
        assert_eq!(apply(52, [1, 0, 0]), [-1, 0, 0]);
        assert_eq!(apply(33, [1, 0, 0]), [0, -1, 0]);
    }
}
