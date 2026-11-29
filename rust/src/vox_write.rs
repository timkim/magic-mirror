//! Saving a .vox after edits. Everything that didn't change is copied byte for byte from the
//! original file (scene graph, materials, layers, render settings, notes), so a save only touches
//! the models, palette and camera slots that were actually edited, and MagicaVoxel reads the
//! result exactly as it wrote it.

use crate::vox::{Dict, Model, VoxFile};
use std::collections::HashSet;

/// What changed since the file was read.
#[derive(Default)]
pub struct Changes {
    /// Models (by index) whose voxels or size changed.
    pub models: HashSet<usize>,
    pub palette: bool,
    pub cameras: bool,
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

/// The edited file. `original` must be the bytes `file` was parsed from.
pub fn save(original: &[u8], file: &VoxFile, changes: &Changes) -> Vec<u8> {
    let mut body = Vec::with_capacity(original.len() + 1024);
    let mut cameras_written = false;
    for c in &file.chunks {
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let changes = Changes { models: [0].into(), palette: true, cameras: true };
        let again = crate::vox::parse(&save(&bytes, &file, &changes)).unwrap();
        assert_eq!(again.models[0].voxels.len(), file.models[0].voxels.len());
        assert_eq!(again.palette[7], [1, 2, 3, 255]);
        assert_eq!(again.cameras.iter().find(|c| c.0 == 3).unwrap().1["_radius"], "50");
        assert_eq!(again.nodes.len(), file.nodes.len());
    }
}
