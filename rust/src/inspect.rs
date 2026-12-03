//! `prism inspect file.vox`: what's in a .vox file (models, layers, materials, render settings,
//! cameras, bounds), as text. The Rust twin of tools/inspect-vox.ts.

use crate::scene::{animation_length, placements, SceneBaker};
use crate::vox::{Dict, Node, VoxFile};
use std::fmt::Write;

/// A dictionary as JSON with its keys sorted (`_type` first, since that says what it is).
fn dict(d: &Dict) -> String {
    let mut keys: Vec<&String> = d.keys().collect();
    keys.sort_by_key(|k| (k.as_str() != "_type", k.as_str()));
    let q = |s: &str| serde_json::Value::String(s.to_string()).to_string();
    format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", q(k), q(&d[*k]))).collect::<Vec<_>>().join(","))
}

/// The name each placed model goes by: the nearest named transform above it.
fn names(file: &VoxFile) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (path, _) in placements(file, 0) {
        let name = path.iter().rev().find_map(|id| match file.nodes.get(id) {
            Some(Node::Transform { attrs, .. }) => attrs.get("_name").cloned(),
            _ => None,
        });
        let name = name.unwrap_or_default();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

pub fn report(bytes: &[u8]) -> Result<String, String> {
    let file = crate::vox::parse(bytes)?;
    let mut o = String::new();
    let known: [&[u8; 4]; 10] = [b"SIZE", b"XYZI", b"RGBA", b"MATL", b"nTRN", b"nGRP", b"nSHP", b"LAYR", b"rOBJ", b"rCAM"];
    let mut other: Vec<String> = vec![];
    for c in &file.chunks {
        let id = String::from_utf8_lossy(&c.id).into_owned();
        if !known.contains(&&c.id) && !other.contains(&id) {
            other.push(id);
        }
    }
    let placed = placements(&file, 0);
    let _ = writeln!(o, "version {} models {} placed {} nodes {} anim frames {} other chunks [{}]", file.version, file.models.len(), placed.len(), file.nodes.len(), animation_length(&file), other.join(", "));
    let layers: Vec<String> = file
        .layers
        .iter()
        .map(|(id, d)| format!("{id}:{}{}", d.get("_name").map(|s| s.as_str()).unwrap_or(""), if file.hidden_layers.contains(id) { "(hidden)" } else { "" }))
        .collect();
    let _ = writeln!(o, "layers {}", layers.join(" "));
    let _ = writeln!(o, "names {}", names(&file).into_iter().take(40).collect::<Vec<_>>().join(", "));
    let mut special: Vec<(&i32, &Dict)> = file.materials.iter().filter(|(_, d)| d.get("_type").is_some_and(|t| t != "_diffuse")).collect();
    special.sort_by_key(|(i, _)| **i);
    let _ = writeln!(o, "non-diffuse materials ({}):", special.len());
    for (i, d) in special.iter().take(30) {
        let _ = writeln!(o, "  {i} {}", dict(d));
    }
    if special.len() > 30 {
        let _ = writeln!(o, "  ... and {} more", special.len() - 30);
    }
    for d in &file.render_objects {
        let _ = writeln!(o, "rOBJ {}", dict(d));
    }
    // Unused camera slots are all zeros apart from the lens; they are left out, as in the Node tool.
    let positive = |d: &Dict, k: &str| d.get(k).and_then(|v| v.parse::<f64>().ok()).is_some_and(|v| v > 0.0);
    for (id, d) in &file.cameras {
        if positive(d, "_radius") || positive(d, "_frustum") {
            let _ = writeln!(o, "rCAM {id} {}", dict(d));
        }
    }
    let t = std::time::Instant::now();
    let baker = SceneBaker::new(file, 0)?;
    let g = &baker.grid;
    let _ = writeln!(o, "grid {}×{}×{} origin {},{},{} voxels {} {}ms", g.dims[0], g.dims[1], g.dims[2], g.origin[0], g.origin[1], g.origin[2], g.voxel_count, t.elapsed().as_millis());
    Ok(o)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports_a_generated_scene() {
        let r = super::report(&std::fs::read("../test-scenes/match/fog-d005.vox").unwrap()).unwrap();
        assert!(r.starts_with("version 200 models 6 placed 6 nodes 14 anim frames 0 other chunks []\n"), "{r}");
        assert!(r.contains("\nnames slab, red, green, blue, white, ball\n"), "{r}");
        assert!(r.contains("rOBJ {\"_type\":\"_fog_uni\",\"_d\":\"0.05\",\"_g\":\"0.5\",\"_k\":\"255 255 255\"}"), "{r}");
        assert!(r.contains("rCAM 0 {\"_angle\":\"-9 35 0\""), "{r}");
        assert!(r.contains("grid 80×80×26 origin -40,-40,0 voxels 19712 "), "{r}");
    }
}
