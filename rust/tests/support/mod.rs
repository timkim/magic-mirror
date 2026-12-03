//! Test support shared by the renderer crate's integration tests and the app crate's test
//! modules (which include this file by path).
//!
//! `write_vox` builds a small .vox from a description, the Rust port of the TypeScript test
//! writer (src/vox/writer.ts). The layout is what MagicaVoxel 0.99.7 accepts: version 200, models
//! first, then the scene graph in depth-first order with ids 0..n-1 (0 root transform -> 1 group
//! -> one transform + shape per object: object i is transform 2 + 2i, shape 3 + 2i), then one
//! layer, the palette, materials, render settings and camera slots.
#![allow(dead_code)]

pub type Pairs = Vec<(&'static str, &'static str)>;

#[derive(Clone, Default)]
pub struct Obj {
    pub name: &'static str,
    pub size: [i32; 3],
    /// x, y, z, colour index.
    pub voxels: Vec<[u8; 4]>,
    pub translation: Option<[i32; 3]>,
    /// The nTRN `_r` byte.
    pub rotation: Option<u8>,
}

#[derive(Clone, Default)]
pub struct SceneSpec {
    pub objects: Vec<Obj>,
    /// (colour index 1-255, rgba). Missing entries are grey (128, 128, 128, 255).
    pub palette: Vec<(usize, [u8; 4])>,
    pub materials: Vec<(i32, Pairs)>,
    pub render_objects: Vec<Pairs>,
    pub cameras: Vec<(i32, Pairs)>,
}

fn int(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn string(out: &mut Vec<u8>, s: &str) {
    int(out, s.len() as i32);
    out.extend_from_slice(s.as_bytes());
}

fn dict(out: &mut Vec<u8>, d: &[(&str, String)]) {
    int(out, d.len() as i32);
    for (k, v) in d {
        string(out, k);
        string(out, v);
    }
}

fn owned(d: &[(&'static str, &'static str)]) -> Vec<(&'static str, String)> {
    d.iter().map(|(k, v)| (*k, v.to_string())).collect()
}

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], content: &[u8]) {
    out.extend_from_slice(id);
    int(out, content.len() as i32);
    int(out, 0);
    out.extend_from_slice(content);
}

pub fn write_vox(scene: &SceneSpec) -> Vec<u8> {
    let mut body = vec![];
    for o in &scene.objects {
        let mut c = vec![];
        o.size.iter().for_each(|&v| int(&mut c, v));
        chunk(&mut body, b"SIZE", &c);
        let mut c = vec![];
        int(&mut c, o.voxels.len() as i32);
        o.voxels.iter().for_each(|v| c.extend_from_slice(v));
        chunk(&mut body, b"XYZI", &c);
    }
    let mut c = vec![];
    int(&mut c, 0);
    dict(&mut c, &[]);
    for v in [1, -1, -1, 1] {
        int(&mut c, v);
    }
    dict(&mut c, &[]);
    chunk(&mut body, b"nTRN", &c);
    let mut c = vec![];
    int(&mut c, 1);
    dict(&mut c, &[]);
    int(&mut c, scene.objects.len() as i32);
    (0..scene.objects.len()).for_each(|i| int(&mut c, 2 + i as i32 * 2));
    chunk(&mut body, b"nGRP", &c);
    for (i, o) in scene.objects.iter().enumerate() {
        let tid = 2 + i as i32 * 2;
        let mut frame = vec![];
        if let Some(t) = o.translation {
            frame.push(("_t", format!("{} {} {}", t[0], t[1], t[2])));
        }
        if let Some(r) = o.rotation {
            frame.push(("_r", r.to_string()));
        }
        let mut c = vec![];
        int(&mut c, tid);
        dict(&mut c, &if o.name.is_empty() { vec![] } else { vec![("_name", o.name.to_string())] });
        for v in [tid + 1, -1, 0, 1] {
            int(&mut c, v);
        }
        dict(&mut c, &frame);
        chunk(&mut body, b"nTRN", &c);
        let mut c = vec![];
        int(&mut c, tid + 1);
        dict(&mut c, &[]);
        int(&mut c, 1);
        int(&mut c, i as i32);
        dict(&mut c, &[]);
        chunk(&mut body, b"nSHP", &c);
    }
    let mut c = vec![];
    int(&mut c, 0);
    dict(&mut c, &[]);
    int(&mut c, -1);
    chunk(&mut body, b"LAYR", &c);
    let mut c = vec![];
    for k in 1..=256usize {
        let rgba = scene.palette.iter().find(|p| p.0 == k).map(|p| p.1).unwrap_or([128, 128, 128, 255]);
        c.extend_from_slice(&rgba);
    }
    chunk(&mut body, b"RGBA", &c);
    for (id, d) in &scene.materials {
        let mut c = vec![];
        int(&mut c, *id);
        dict(&mut c, &owned(d));
        chunk(&mut body, b"MATL", &c);
    }
    for d in &scene.render_objects {
        let mut c = vec![];
        dict(&mut c, &owned(d));
        chunk(&mut body, b"rOBJ", &c);
    }
    for (id, d) in &scene.cameras {
        let mut c = vec![];
        int(&mut c, *id);
        dict(&mut c, &owned(d));
        chunk(&mut body, b"rCAM", &c);
    }
    let mut out = b"VOX ".to_vec();
    int(&mut out, 200);
    out.extend_from_slice(b"MAIN");
    int(&mut out, 0);
    int(&mut out, body.len() as i32);
    out.extend_from_slice(&body);
    out
}

/// One object, the common case.
pub fn one(name: &'static str, size: [i32; 3], voxels: &[[u8; 4]]) -> SceneSpec {
    SceneSpec { objects: vec![Obj { name, size, voxels: voxels.to_vec(), ..Default::default() }], ..Default::default() }
}

/// The repository root (the directory holding test-scenes/), from either crate.
pub fn repo_root() -> std::path::PathBuf {
    let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    while !dir.join("test-scenes").is_dir() {
        assert!(dir.pop(), "test-scenes/ not found above {}", env!("CARGO_MANIFEST_DIR"));
    }
    dir
}

/// Every .vox under test-scenes/, sorted (the generated scenes and MagicaVoxel's saved ones).
pub fn scene_files() -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "vox") {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    walk(&repo_root().join("test-scenes"), &mut out);
    out.sort();
    out
}
