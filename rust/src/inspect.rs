//! `prism inspect file.vox`: what's in a .vox file (models, layers, materials, render settings,
//! cameras, bounds), as text. The Rust twin of tools/inspect-vox.ts.
//!
//! `gather` collects it all into an `Info` once; `Info::text` is what `prism inspect` prints and
//! `Info::rows` is the same information as label/value pairs for the app's Scene info panel, so
//! the two can't disagree.

use crate::scene::{animation_length, placements, Grid, SceneBaker};
use crate::vox::{Dict, Node, VoxFile};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

/// A dictionary as JSON with its keys sorted (`_type` first, since that says what it is).
fn dict(d: &Dict) -> String {
    let mut keys: Vec<&String> = d.keys().collect();
    keys.sort_by_key(|k| (k.as_str() != "_type", k.as_str()));
    let q = |s: &str| serde_json::Value::String(s.to_string()).to_string();
    format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", q(k), q(&d[*k]))).collect::<Vec<_>>().join(","))
}

/// The chunk ids this reader understands; anything else is copied through saves untouched.
const KNOWN: [&[u8; 4]; 10] = [b"SIZE", b"XYZI", b"RGBA", b"MATL", b"nTRN", b"nGRP", b"nSHP", b"LAYR", b"rOBJ", b"rCAM"];

/// How many object names `text` lists.
const NAMES: usize = 40;
/// How many non-diffuse materials `text` lists in full.
const MATERIALS: usize = 30;

pub struct Layer {
    pub id: i32,
    pub name: String,
    pub hidden: bool,
}

/// Everything `prism inspect` and the app's Scene info panel say about a scene.
pub struct Info {
    pub version: i32,
    pub models: usize,
    /// Models placed in the world at the frame looked at (hidden ones left out).
    pub placed: usize,
    pub nodes: usize,
    /// Shape nodes: the things the outliner lists as objects.
    pub objects: usize,
    /// Group nodes, not counting the root group every file has.
    pub groups: usize,
    pub layers: Vec<Layer>,
    /// Layers at least one node is on.
    pub layers_in_use: usize,
    /// The first distinct names of placed models (the nearest named transform above each).
    pub names: Vec<String>,
    /// Voxels in the world at `frame`.
    pub voxels: usize,
    /// Palette indices used by at least one voxel of any model.
    pub colours_in_use: usize,
    /// Non-diffuse palette materials by `_type`, sorted by type.
    pub material_types: Vec<(String, usize)>,
    /// The non-diffuse materials themselves, by palette index.
    pub special: Vec<(i32, Dict)>,
    /// The last frame any object key sits on (0 = no object animation).
    pub last_frame: i32,
    /// Transforms with more than one key (objects or groups that move or turn).
    pub moving: usize,
    /// Shapes that swap between models over time.
    pub flipbooks: usize,
    /// Magic Mirror's camera keys stored in the file, and its timeline end.
    pub camera_keys: usize,
    pub timeline_end: i32,
    /// rOBJ dictionaries as stored, in file order.
    pub render_objects: Vec<Dict>,
    /// rCAM slots someone stored (unused slots are all zeros apart from the lens).
    pub cameras: Vec<(i32, Dict)>,
    /// The world grid: its lowest corner and size in voxels (covers the whole animation).
    pub origin: [i32; 3],
    pub dims: [usize; 3],
    /// 8³ bricks holding voxels, and the bytes the grid takes (bricks and the brick map).
    pub bricks: usize,
    pub storage_bytes: usize,
    /// Chunk ids in the file this reader doesn't understand.
    pub other_chunks: Vec<String>,
    /// The HDR sky image the file names (`_ibl` `_path`), if any.
    pub hdr_path: Option<String>,
    /// The file's own sky mode is an HDR image (`_env` `_mode` 2).
    pub sky_is_hdr: bool,
    /// The frame `grid` was baked at.
    pub frame: i32,
}

/// 1234567 → "1,234,567".
fn digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Collect everything about `file`, whose world at `frame` is `grid`. One pass over the nodes,
/// the placements and the models' voxels: call it when the scene changes, not every frame.
pub fn gather(file: &VoxFile, grid: &Grid, frame: i32) -> Info {
    let mut other_chunks: Vec<String> = vec![];
    for c in &file.chunks {
        if !KNOWN.contains(&&c.id) {
            let id = String::from_utf8_lossy(&c.id).into_owned();
            if !other_chunks.contains(&id) {
                other_chunks.push(id);
            }
        }
    }
    let placed = placements(file, frame);
    let mut names: Vec<String> = vec![];
    let mut seen: HashSet<&str> = HashSet::new();
    for (path, _) in &placed {
        if names.len() >= NAMES {
            break;
        }
        let name = path.iter().rev().find_map(|id| match file.nodes.get(id) {
            Some(Node::Transform { attrs, .. }) => attrs.get("_name").map(|s| s.as_str()),
            _ => None,
        });
        let name = name.unwrap_or("");
        if seen.insert(name) {
            names.push(name.to_string());
        }
    }
    // The root group is the child of the root transform (node 0).
    let root_group = match file.nodes.get(&0) {
        Some(Node::Transform { child, .. }) => Some(*child),
        _ => None,
    };
    let (mut objects, mut groups, mut moving, mut flipbooks) = (0, 0, 0, 0);
    let mut on_layer: HashSet<i32> = HashSet::new();
    for (id, n) in &file.nodes {
        match n {
            Node::Transform { layer, frames, .. } => {
                if *layer >= 0 {
                    on_layer.insert(*layer);
                }
                if frames.len() > 1 {
                    moving += 1;
                }
            }
            Node::Group { .. } => {
                if Some(*id) != root_group {
                    groups += 1;
                }
            }
            Node::Shape { models, .. } => {
                objects += 1;
                if models.len() > 1 {
                    flipbooks += 1;
                }
            }
        }
    }
    let mut used = [false; 256];
    for m in &file.models {
        for v in &m.voxels {
            used[v[3] as usize] = true;
        }
    }
    let mut special: Vec<(i32, Dict)> = file.materials.iter().filter(|(_, d)| d.get("_type").is_some_and(|t| t != "_diffuse")).map(|(i, d)| (*i, d.clone())).collect();
    special.sort_by_key(|(i, _)| *i);
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    for (_, d) in &special {
        *types.entry(d["_type"].clone()).or_default() += 1;
    }
    let keys = file.render_object(crate::vox_settings::KEYS_ROBJ);
    let camera_keys = keys.and_then(|d| d.get("_cam_keys")).and_then(|k| serde_json::from_str::<Vec<serde_json::Value>>(k).ok()).map(|k| k.len()).unwrap_or(0);
    let timeline_end = keys.and_then(|d| d.get("_end")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).max(0.0) as i32;
    let positive = |d: &Dict, k: &str| d.get(k).and_then(|v| v.parse::<f64>().ok()).is_some_and(|v| v > 0.0);
    let bricks = grid.slots();
    Info {
        version: file.version,
        models: file.models.len(),
        placed: placed.len(),
        nodes: file.nodes.len(),
        objects,
        groups,
        layers: file.layers.iter().map(|(id, d)| Layer { id: *id, name: d.get("_name").cloned().unwrap_or_default(), hidden: file.hidden_layers.contains(id) }).collect(),
        layers_in_use: on_layer.len(),
        names,
        voxels: grid.voxel_count,
        colours_in_use: used.iter().filter(|u| **u).count(),
        material_types: types.into_iter().collect(),
        special,
        last_frame: animation_length(file),
        moving,
        flipbooks,
        camera_keys,
        timeline_end,
        render_objects: file.render_objects.clone(),
        cameras: file.cameras.iter().filter(|(_, d)| positive(d, "_radius") || positive(d, "_frustum")).cloned().collect(),
        origin: grid.origin,
        dims: grid.dims,
        bricks,
        storage_bytes: bricks * 512 + grid.map.len() * 4,
        other_chunks,
        hdr_path: file.render_object("_ibl").and_then(|d| d.get("_path")).filter(|p| !p.trim().is_empty()).cloned(),
        sky_is_hdr: file.render_object("_env").and_then(|d| d.get("_mode")).is_some_and(|m| m == "2"),
        frame,
    }
}

impl Info {
    pub fn animated(&self) -> bool {
        self.last_frame > 0 || self.moving > 0 || self.flipbooks > 0 || self.camera_keys > 0 || self.timeline_end > 0
    }

    /// The highest corner of the world bounds (the lowest is `origin`).
    pub fn top(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| self.origin[i] + self.dims[i] as i32 - 1)
    }

    fn storage(&self) -> String {
        format!("{:.1} MB ({} bricks)", self.storage_bytes as f64 / 1048576.0, digits(self.bricks))
    }

    /// The raw rOBJ and stored rCAM dictionaries, one per line, as `text` lists them.
    pub fn render_settings_text(&self) -> String {
        let mut o = String::new();
        for d in &self.render_objects {
            let _ = writeln!(o, "rOBJ {}", dict(d));
        }
        for (id, d) in &self.cameras {
            let _ = writeln!(o, "rCAM {id} {}", dict(d));
        }
        o
    }

    /// The whole report: what `prism inspect` prints.
    pub fn text(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(o, "version {} models {} placed {} nodes {} anim frames {} other chunks [{}]", self.version, self.models, self.placed, self.nodes, self.last_frame, self.other_chunks.join(", "));
        let layers: Vec<String> = self.layers.iter().map(|l| format!("{}:{}{}", l.id, l.name, if l.hidden { "(hidden)" } else { "" })).collect();
        let _ = writeln!(o, "layers {}", layers.join(" "));
        let _ = writeln!(o, "names {}", self.names.join(", "));
        let _ = writeln!(o, "objects {} groups {} layers in use {} of {} palette colours in use {}", self.objects, self.groups, self.layers_in_use, self.layers.len(), self.colours_in_use);
        if self.animated() {
            let _ = writeln!(o, "animation frames 0-{} moving nodes {} model swaps {} camera keys {} timeline end {}", self.last_frame, self.moving, self.flipbooks, self.camera_keys, self.timeline_end);
        } else {
            let _ = writeln!(o, "animation static");
        }
        if !self.material_types.is_empty() {
            let _ = writeln!(o, "material types {}", self.material_types.iter().map(|(t, n)| format!("{t} {n}")).collect::<Vec<_>>().join(", "));
        }
        let _ = writeln!(o, "non-diffuse materials ({}):", self.special.len());
        for (i, d) in self.special.iter().take(MATERIALS) {
            let _ = writeln!(o, "  {i} {}", dict(d));
        }
        if self.special.len() > MATERIALS {
            let _ = writeln!(o, "  ... and {} more", self.special.len() - MATERIALS);
        }
        o.push_str(&self.render_settings_text());
        let (g, t) = (self, self.top());
        let at = if self.frame != 0 { format!(" at frame {}", self.frame) } else { String::new() };
        let _ = writeln!(o, "grid {}×{}×{} origin {},{},{} voxels {}{at}", g.dims[0], g.dims[1], g.dims[2], g.origin[0], g.origin[1], g.origin[2], g.voxels);
        let _ = writeln!(o, "bounds {},{},{} to {},{},{}", g.origin[0], g.origin[1], g.origin[2], t[0], t[1], t[2]);
        let _ = writeln!(o, "storage {}", self.storage());
        if let Some(p) = &self.hdr_path {
            let _ = writeln!(o, "hdr sky file {p}");
        }
        o
    }

    /// The same facts as label and value, for a panel (the web app's Scene info rows, and more).
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        let t = self.top();
        let plain = |t: &str| t.trim_start_matches('_').to_string();
        let materials = if self.special.is_empty() { "all diffuse".to_string() } else { format!("{} non-diffuse ({})", self.special.len(), self.material_types.iter().map(|(t, n)| format!("{n} {}", plain(t))).collect::<Vec<_>>().join(", ")) };
        let animation = if !self.animated() {
            "static".to_string()
        } else {
            let mut kinds = vec![];
            if self.moving > 0 {
                kinds.push(format!("{} moving", self.moving));
            }
            if self.flipbooks > 0 {
                kinds.push(format!("{} flipbook{}", self.flipbooks, if self.flipbooks == 1 { "" } else { "s" }));
            }
            if self.camera_keys > 0 {
                kinds.push(format!("{} camera keys", self.camera_keys));
            }
            let last = self.last_frame.max(self.timeline_end);
            format!("{} frames{}{}", last + 1, if kinds.is_empty() { "" } else { ": " }, kinds.join(", "))
        };
        let mut r = vec![
            ("Version", self.version.to_string()),
            ("Models", format!("{} ({} placed)", digits(self.models), digits(self.placed))),
            ("Objects", digits(self.objects)),
            ("Groups", digits(self.groups)),
            ("Layers", format!("{} in use of {}", self.layers_in_use, self.layers.len())),
            ("Voxels", format!("{}{}", digits(self.voxels), if self.frame != 0 { format!(" at frame {}", self.frame) } else { String::new() })),
            ("Palette", format!("{} colours in use", self.colours_in_use)),
            ("Materials", materials),
            ("Bounds", format!("{}, {}, {} to {}, {}, {}", self.origin[0], self.origin[1], self.origin[2], t[0], t[1], t[2])),
            ("Size", format!("{} × {} × {}", self.dims[0], self.dims[1], self.dims[2])),
            ("Animation", animation),
            ("Storage", self.storage()),
        ];
        if !self.other_chunks.is_empty() {
            r.push(("Other chunks", format!("{} (not understood; kept as they are on save)", self.other_chunks.join(", "))));
        }
        r
    }
}

/// `text` under a line naming the file: what `prism inspect` prints and the panel's Copy copies.
pub fn with_file(path: &str, text: &str) -> String {
    format!("file {path}\n{text}")
}

pub fn report(bytes: &[u8]) -> Result<String, String> {
    let baker = SceneBaker::new(crate::vox::parse(bytes)?, 0)?;
    Ok(gather(&baker.file, &baker.grid, 0).text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vox_write::{write_new, NewObject, NewScene, Pairs};

    fn kv(p: &[(&str, &str)]) -> Pairs {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn info(bytes: &[u8]) -> Info {
        let baker = SceneBaker::new(crate::vox::parse(bytes).unwrap(), 0).unwrap();
        gather(&baker.file, &baker.grid, 0)
    }

    fn scene(name: &str) -> Info {
        info(&std::fs::read(format!("../test-scenes/{name}")).unwrap())
    }

    #[test]
    fn reports_a_generated_scene() {
        let r = super::report(&std::fs::read("../test-scenes/match/fog-d005.vox").unwrap()).unwrap();
        assert!(r.starts_with("version 200 models 6 placed 6 nodes 14 anim frames 0 other chunks []\n"), "{r}");
        assert!(r.contains("\nnames slab, red, green, blue, white, ball\n"), "{r}");
        assert!(r.contains("rOBJ {\"_type\":\"_fog_uni\",\"_d\":\"0.05\",\"_g\":\"0.5\",\"_k\":\"255 255 255\"}"), "{r}");
        assert!(r.contains("rCAM 0 {\"_angle\":\"-9 35 0\""), "{r}");
        assert!(r.contains("grid 80×80×26 origin -40,-40,0 voxels 19712\n"), "{r}");
        assert!(r.contains("\nbounds -40,-40,0 to 39,39,25\n"), "{r}");
    }

    /// Counts, bounds and storage of the hand-made test scenes.
    #[test]
    fn gathers_the_test_scenes() {
        // (file, models, objects, voxels, origin, dims, non-diffuse materials)
        let expect: [(&str, usize, usize, usize, [i32; 3], [usize; 3], usize); 7] = [
            ("01-diffuse.vox", 6, 6, 15264, [-32, -32, 0], [64, 64, 22], 0),
            ("02-materials.vox", 6, 6, 9040, [-40, -20, 0], [80, 40, 14], 4),
            ("03-rotations.vox", 5, 5, 2884, [-24, -24, 0], [48, 48, 5], 0),
            ("04-glass.vox", 7, 7, 10392, [-36, -24, 0], [72, 48, 20], 4),
            ("05-fog-media.vox", 4, 4, 12201, [-45, -25, 0], [90, 50, 23], 2),
            ("lamp-flux.vox", 1, 1, 36720, [-63, -30, 0], [126, 60, 22], 5),
            ("lamp-test.vox", 1, 1, 12744, [-63, -30, 0], [126, 60, 26], 3),
        ];
        for (name, models, objects, voxels, origin, dims, special) in expect {
            let i = scene(name);
            assert_eq!((i.version, i.models, i.placed, i.objects, i.groups), (200, models, models, objects, 0), "{name}");
            assert_eq!(i.nodes, 2 + objects * 2, "{name}");
            assert_eq!((i.voxels, i.origin, i.dims), (voxels, origin, dims), "{name}");
            assert_eq!(i.top(), [0, 1, 2].map(|k| origin[k] + dims[k] as i32 - 1), "{name}");
            assert_eq!(i.special.len(), special, "{name}");
            assert_eq!(i.material_types.iter().map(|t| t.1).sum::<usize>(), special, "{name}");
            assert!(i.other_chunks.is_empty() && !i.animated() && i.hdr_path.is_none(), "{name}");
            assert!(i.colours_in_use >= 1 && i.colours_in_use <= 255, "{name}");
            // Every voxel sits in a brick of 512 cells, and the brick map is counted too.
            assert!(i.bricks * 512 >= voxels && i.storage_bytes > i.bricks * 512, "{name}");
            // The rows say the same as the fields.
            let rows = i.rows();
            let row = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.clone()).unwrap_or_default();
            assert_eq!(row("Models"), format!("{models} ({models} placed)"), "{name}");
            assert_eq!(row("Voxels"), digits(voxels), "{name}");
            assert_eq!(row("Size"), format!("{} × {} × {}", dims[0], dims[1], dims[2]), "{name}");
            assert_eq!(row("Animation"), "static", "{name}");
            assert_eq!(row("Other chunks"), "", "{name}");
        }
        let m = scene("02-materials.vox");
        assert_eq!(m.material_types, vec![("_emit".to_string(), 2), ("_metal".to_string(), 2)]);
        assert_eq!(m.rows().iter().find(|r| r.0 == "Materials").unwrap().1, "4 non-diffuse (2 emit, 2 metal)");
        assert_eq!(scene("01-diffuse.vox").layers_in_use, 1);
        assert_eq!(scene("lamp-test.vox").cameras.len(), 1);
    }

    fn cube(name: &str, colour: u8, at: [i32; 3]) -> NewObject {
        NewObject { name: name.into(), size: [2, 2, 2], voxels: (0..8).map(|k| [k & 1, (k >> 1) & 1, (k >> 2) & 1, colour]).collect(), translation: Some(at), rotation: None }
    }

    /// A chunk inside MAIN this reader has never heard of, added to a file's bytes.
    fn with_chunk(mut bytes: Vec<u8>, id: &[u8; 4], content: &[u8]) -> Vec<u8> {
        bytes.extend_from_slice(id);
        bytes.extend_from_slice(&(content.len() as i32).to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(content);
        let main = (bytes.len() - 20) as i32;
        bytes[16..20].copy_from_slice(&main.to_le_bytes());
        bytes
    }

    #[test]
    fn unknown_chunks_hdr_path_and_camera_keys() {
        let new = NewScene {
            objects: vec![cube("a", 1, [0, 0, 1]), cube("b", 2, [10, 0, 1]), cube("a", 2, [20, 0, 1])],
            render_objects: vec![
                kv(&[("_type", "_env"), ("_mode", "2")]),
                kv(&[("_type", "_ibl"), ("_path", "skies/dusk.hdr"), ("_i", "1")]),
                kv(&[("_type", crate::vox_settings::KEYS_ROBJ), ("_cam_keys", "[{\"f\":0},{\"f\":12}]"), ("_end", "24")]),
            ],
            ..Default::default()
        };
        let bytes = with_chunk(with_chunk(with_chunk(write_new(&new), b"NOTE", &[0; 4]), b"IMAP", &[1; 8]), b"NOTE", &[]);
        let i = info(&bytes);
        assert_eq!(i.other_chunks, vec!["NOTE".to_string(), "IMAP".to_string()]);
        assert_eq!(i.hdr_path.as_deref(), Some("skies/dusk.hdr"));
        assert!(i.sky_is_hdr && !scene("04-glass.vox").sky_is_hdr);
        assert_eq!((i.objects, i.groups, i.models, i.placed, i.voxels, i.colours_in_use), (3, 0, 3, 3, 24, 2));
        assert_eq!(i.names, vec!["a".to_string(), "b".to_string()]);
        assert_eq!((i.camera_keys, i.timeline_end, i.last_frame, i.moving, i.flipbooks), (2, 24, 0, 0, 0));
        assert!(i.animated());
        let rows = i.rows();
        assert_eq!(rows.iter().find(|r| r.0 == "Animation").unwrap().1, "25 frames: 2 camera keys");
        assert!(rows.iter().find(|r| r.0 == "Other chunks").unwrap().1.starts_with("NOTE, IMAP "));
        let t = i.text();
        assert!(t.starts_with("version 200 models 3 placed 3 nodes 8 anim frames 0 other chunks [NOTE, IMAP]\n"), "{t}");
        assert!(t.contains("\nanimation frames 0-0 moving nodes 0 model swaps 0 camera keys 2 timeline end 24\n"), "{t}");
        assert!(t.ends_with("\nhdr sky file skies/dusk.hdr\n"), "{t}");
        // The render settings block is part of the report, word for word.
        assert!(t.contains(&i.render_settings_text()) && i.render_settings_text().lines().count() == 3, "{t}");
        assert_eq!(t, report(&bytes).unwrap());
    }

    /// Keys on objects and model swaps are counted from the scene graph.
    #[test]
    fn object_animation_kinds() {
        let bytes = write_new(&NewScene { objects: vec![cube("a", 1, [0, 0, 1]), cube("b", 2, [10, 0, 1])], ..Default::default() });
        let mut baker = SceneBaker::new(crate::vox::parse(&bytes).unwrap(), 0).unwrap();
        for n in baker.file.nodes.values_mut() {
            match n {
                Node::Transform { frames, attrs, .. } if attrs.get("_name").is_some_and(|n| n == "a") => {
                    let mut f = frames[0].clone();
                    f.frame = Some(9);
                    frames.push(f);
                }
                Node::Shape { models, model_attrs, .. } if models[0].0 == 1 => {
                    models[0].1 = Some(0);
                    models.push((0, Some(5)));
                    model_attrs.push(Dict::new());
                }
                _ => {}
            }
        }
        let i = gather(&baker.file, &baker.grid, 0);
        assert_eq!((i.last_frame, i.moving, i.flipbooks), (9, 1, 1));
        assert_eq!(i.rows().iter().find(|r| r.0 == "Animation").unwrap().1, "10 frames: 1 moving, 1 flipbook");
    }

    #[test]
    fn digit_groups() {
        assert_eq!([0, 999, 1000, 1234567].map(digits), ["0", "999", "1,000", "1,234,567"]);
    }
}
