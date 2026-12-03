//! Building the asset library from finished scenes, from the command line:
//!
//!   magic-mirror --assets inventory <scene.vox> <out-dir>
//!       Lists the scene's objects (top level, and the objects inside top-level groups) in
//!       <out-dir>/inventory.json, with a small isometric picture of each (<id>.ppm) and one of
//!       the whole scene (scene.ppm).
//!   magic-mirror --assets extract <scene.vox> <out.vox> <path> [<path>...] [--name <name>]
//!       Writes the objects at those paths (node ids from the top, joined with '/', as listed by
//!       inventory) into a new .vox of their own: animation, palette and materials kept, placed
//!       around the origin on layer 0.

use crate::objects;
use magic_prism::scene::{apply, mul_rot, placements, transform_voxel};
use magic_prism::vox::{Node, VoxFile};
use serde_json::{json, Value};

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("inventory") if args.len() >= 3 => inventory(&args[1], &args[2]),
        Some("extract") if args.len() >= 4 => {
            let mut paths = vec![];
            let mut name = None;
            let mut it = args[3..].iter();
            while let Some(a) = it.next() {
                if a == "--name" {
                    name = it.next().cloned();
                } else if a == "all" {
                    // (an empty list means every shown top-level object)
                } else {
                    paths.push(a.split('/').map(|p| p.parse::<i32>().map_err(|_| format!("bad path {a}"))).collect::<Result<Vec<_>, _>>()?);
                }
            }
            extract(&args[1], &args[2], &paths, name.as_deref())
        }
        _ => Err("usage: --assets inventory <scene.vox> <out-dir> | --assets extract <scene.vox> <out.vox> <path>... [--name N]".into()),
    }
}

fn load(path: &str) -> Result<(Vec<u8>, VoxFile), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let mut file = magic_prism::vox::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
    objects::strip_baked(&mut file);
    ensure_graph(&mut file);
    Ok((bytes, file))
}

/// Old files (before scene graphs): each model becomes an object at the origin.
pub fn ensure_graph(file: &mut VoxFile) {
    if file.nodes.is_empty() {
        let mut attrs = magic_prism::vox::Dict::new();
        let frame = |raw| magic_prism::vox::TransformFrame { rotation: magic_prism::vox::IDENTITY, translation: [0; 3], frame: None, raw };
        file.nodes.insert(0, Node::Transform { attrs: attrs.clone(), child: 1, layer: -1, frames: vec![frame(Default::default())] });
        let mut kids = vec![];
        for m in 0..file.models.len() as i32 {
            let (t, sh) = (2 + m * 2, 3 + m * 2);
            attrs.insert("_name".into(), format!("model {m}"));
            file.nodes.insert(t, Node::Transform { attrs: attrs.clone(), child: sh, layer: 0, frames: vec![frame(Default::default())] });
            file.nodes.insert(sh, Node::Shape { attrs: Default::default(), models: vec![(m, None)], model_attrs: vec![Default::default()] });
            kids.push(t);
        }
        file.nodes.insert(1, Node::Group { attrs: Default::default(), children: kids });
    }
}

fn name_of(file: &VoxFile, id: i32) -> String {
    let own = file.nodes.get(&id).and_then(|n| n.attrs().get("_name")).filter(|s| !s.is_empty()).cloned();
    own.unwrap_or_default()
}

/// The world voxels (with colours) under each listed path prefix, at frame 0.
pub fn voxels_by_object(file: &VoxFile, prefixes: &[Vec<i32>]) -> Vec<Vec<([i32; 3], u8)>> {
    let mut out = vec![vec![]; prefixes.len()];
    for (path, p) in placements(file, 0) {
        let Some(k) = prefixes.iter().position(|pre| path.starts_with(pre)) else { continue };
        for v in &file.models[p.model].voxels {
            out[k].push((transform_voxel(file, &p, v[0] as i32, v[1] as i32, v[2] as i32), v[3]));
        }
    }
    out
}

/// An isometric picture (looking down from +x, -y, +z) as a binary PPM, at most `max` px wide.
pub fn picture(file: &VoxFile, vox: &[([i32; 3], u8)], max: usize) -> Vec<u8> {
    let (w, h) = (max, max);
    let mut img = vec![40u8; w * h * 3];
    if vox.is_empty() {
        return ppm(w, h, &img);
    }
    let proj = |p: [i32; 3]| -> (f32, f32) { ((p[0] + p[1]) as f32 * 0.866, (p[0] - p[1]) as f32 * 0.5 - p[2] as f32) };
    let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for (p, _) in vox {
        let (x, y) = proj(*p);
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    let scale = ((w as f32 - 8.0) / (x1 - x0 + 2.0)).min((h as f32 - 8.0) / (y1 - y0 + 2.0)).min(12.0);
    let px = scale.max(1.0).ceil() as i32;
    let mut order: Vec<&([i32; 3], u8)> = vox.iter().collect();
    // Far to near: the viewer is toward +x, -y, +z.
    order.sort_by_key(|(p, _)| p[0] - p[1] + p[2]);
    let ox = (w as f32 - (x1 - x0) * scale) / 2.0;
    let oy = (h as f32 - (y1 - y0) * scale) / 2.0;
    for (p, c) in order {
        let (x, y) = proj(*p);
        let sx = ((x - x0) * scale + ox) as i32;
        let sy = ((y - y0) * scale + oy) as i32;
        let col = file.palette[*c as usize];
        for dy in 0..px {
            for dx in 0..px {
                let (xx, yy) = (sx + dx, sy + dy);
                if xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                    continue;
                }
                // The top of each cell lighter, its lower part darker: reads as a shaded cube.
                let shade = if dy < px / 3 { 1.12 } else if dx < px / 2 { 0.92 } else { 0.78 };
                let i = (yy as usize * w + xx as usize) * 3;
                for k in 0..3 {
                    img[i + k] = (col[k] as f32 * shade).min(255.0) as u8;
                }
            }
        }
    }
    ppm(w, h, &img)
}

fn ppm(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend_from_slice(rgb);
    out
}

fn animated(file: &VoxFile, id: i32, depth: u32) -> bool {
    if depth > 64 {
        return false;
    }
    match file.nodes.get(&id) {
        Some(Node::Transform { child, frames, .. }) => frames.iter().filter(|f| f.frame.is_some()).count() > 1 || animated(file, *child, depth + 1),
        Some(Node::Group { children, .. }) => children.iter().any(|&c| animated(file, c, depth + 1)),
        Some(Node::Shape { models, .. }) => models.len() > 1,
        None => false,
    }
}

fn count_objects(file: &VoxFile, id: i32, depth: u32) -> usize {
    if depth > 64 {
        return 0;
    }
    match file.nodes.get(&id) {
        Some(Node::Transform { child, .. }) => count_objects(file, *child, depth + 1),
        Some(Node::Group { children, .. }) => children.iter().map(|&c| count_objects(file, c, depth + 1)).sum(),
        Some(Node::Shape { .. }) => 1,
        None => 0,
    }
}

fn inventory(src: &str, out_dir: &str) -> Result<(), String> {
    let (_, file) = load(src)?;
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    // Candidates: each top-level object, and each object inside a top-level group.
    let mut cands: Vec<Vec<i32>> = vec![];
    for t in objects::children_at(&file, &[]) {
        cands.push(vec![t]);
        if crate::edit::is_group(&file, t) {
            for c in objects::children_at(&file, &[t]) {
                cands.push(vec![t, c]);
            }
        }
    }
    let all = voxels_by_object(&file, &[vec![]]);
    std::fs::write(format!("{out_dir}/scene.ppm"), picture(&file, &all[0], 512)).map_err(|e| e.to_string())?;
    let vox = voxels_by_object(&file, &cands);
    let mut list = vec![];
    for (i, path) in cands.iter().enumerate() {
        let v = &vox[i];
        let id = path.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("/");
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for (p, _) in v {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let node = *path.last().unwrap();
        let fname = format!("{}.ppm", id.replace('/', "_"));
        if !v.is_empty() {
            std::fs::write(format!("{out_dir}/{fname}"), picture(&file, v, 160)).map_err(|e| e.to_string())?;
        }
        let colours: std::collections::BTreeSet<u8> = v.iter().map(|x| x.1).collect();
        list.push(json!({
            "path": id,
            "name": name_of(&file, node),
            "group": crate::edit::is_group(&file, node),
            "objects": count_objects(&file, node, 0),
            "voxels": v.len(),
            "size": if v.is_empty() { json!(null) } else { json!([hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1]) },
            "animated": animated(&file, node, 0),
            "colours": colours.len(),
            "picture": if v.is_empty() { Value::Null } else { json!(fname) },
        }));
    }
    let doc = json!({ "file": src, "models": file.models.len(), "candidates": list });
    std::fs::write(format!("{out_dir}/inventory.json"), serde_json::to_string_pretty(&doc).unwrap()).map_err(|e| e.to_string())
}

fn extract(src: &str, out: &str, paths: &[Vec<i32>], name: Option<&str>) -> Result<(), String> {
    let (bytes, file) = load(src)?;
    // "all": every top-level object that's shown (on a shown layer, not hidden).
    let all_top: Vec<Vec<i32>>;
    let paths: &[Vec<i32>] = if paths.is_empty() {
        let shown: std::collections::BTreeSet<i32> = placements(&file, 0).iter().filter_map(|(p, _)| p.first().copied()).collect();
        all_top = objects::children_at(&file, &[]).into_iter().filter(|t| shown.contains(t)).map(|t| vec![t]).collect();
        &all_top
    } else {
        paths
    };
    let changes = magic_prism::vox_write::Changes { graph: true, layers: true, ..Default::default() };
    let b = build(&bytes, &file, paths, name, changes)?;
    std::fs::write(out, &b.data).map_err(|e| e.to_string())?;
    println!("{}", json!({ "out": out, "voxels": b.voxels, "size": b.size, "models": b.models }));
    Ok(())
}

/// An asset made by `build`: the .vox, what it holds, and its picture (a PPM).
pub struct Built {
    pub data: Vec<u8>,
    pub voxels: usize,
    pub size: [i32; 3],
    pub models: usize,
    pub animated: bool,
    pub picture: Vec<u8>,
}

/// The objects at `paths` of `file` as an asset .vox of their own (`bytes` is what `file` was
/// read from; `changes` says what else of `file` differs from them): animation, palette and
/// materials kept, groups with their members, on layer 0, centred on x and y and standing on
/// z = 0. One object takes `name`; several go into a group called `name`.
pub fn build(bytes: &[u8], file: &VoxFile, paths: &[Vec<i32>], name: Option<&str>, mut changes: magic_prism::vox_write::Changes) -> Result<Built, String> {
    if paths.is_empty() || paths.iter().any(|p| p.is_empty()) {
        return Err("no objects to save".into());
    }
    let roots: Vec<i32> = paths.iter().map(|p| *p.last().unwrap()).collect();
    let frag = objects::extract(file, &roots);
    // A file of just these objects: the scene's root kept, everything else gone.
    let mut f = file.clone();
    let group = objects::parent_group(&f, &[-1]).ok_or("no root group")?;
    f.nodes.retain(|&id, _| id == 0 || id == group);
    if let Some(Node::Group { children, .. }) = f.nodes.get_mut(&group) {
        children.clear();
    }
    f.models.clear();
    let new = objects::insert(&mut f, &[], &frag);
    // Each keeps its place in the scene (its groups' frame-0 pose folded in), on layer 0, shown.
    for (k, &n) in new.iter().enumerate() {
        let (ar, at) = objects::parent_pose(file, &paths[k], 0);
        if let Some(Node::Transform { frames, layer, attrs, .. }) = f.nodes.get_mut(&n) {
            *layer = 0;
            attrs.remove("_hidden");
            for fr in frames.iter_mut() {
                let t = apply(&ar, fr.translation);
                fr.translation = [t[0] + at[0], t[1] + at[1], t[2] + at[2]];
                fr.rotation = mul_rot(&ar, &fr.rotation);
            }
        }
    }
    f.hidden_layers.clear();
    for (_, d) in f.layers.iter_mut() {
        d.remove("_hidden");
    }
    // Then the whole set moves so it stands on z = 0, centred on x and y (at frame 0).
    let vox = voxels_by_object(&f, &[vec![]]);
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for (p, _) in &vox[0] {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if vox[0].is_empty() {
        return Err("those objects have no voxels".into());
    }
    let shift = [-(lo[0] + hi[0]) / 2, -(lo[1] + hi[1]) / 2, -lo[2]];
    for &n in &new {
        if let Some(Node::Transform { frames, .. }) = f.nodes.get_mut(&n) {
            for fr in frames.iter_mut() {
                for (t, s) in fr.translation.iter_mut().zip(shift) {
                    *t += s;
                }
            }
        }
    }
    // One object: name it; several: put them in a named group, as one asset.
    if let Some(nm) = name {
        if new.len() == 1 {
            objects::set_name(&mut f, new[0], nm);
        } else if let Some(g) = objects::group(&mut f, &[], &new) {
            objects::set_name(&mut f, g, nm);
        }
    }
    let animated = objects::children_at(&f, &[]).iter().any(|&n| animated(&f, n, 0));
    // Eased moves get a key every frame, as in a saved scene (dropped again when it's opened).
    let baked = objects::bake_eases(&f);
    changes.graph = true;
    changes.layers = true;
    let data = magic_prism::vox_write::save(bytes, baked.as_ref().unwrap_or(&f), &changes);
    // Check it reads back with the same voxels.
    let back = magic_prism::vox::parse(&data).map_err(|e| format!("written file doesn't read back: {e}"))?;
    let back_vox = voxels_by_object(&back, &[vec![]]);
    let n_back: usize = back_vox[0].len();
    if n_back != vox[0].len() {
        return Err(format!("wrote {} voxels, read back {n_back}", vox[0].len()));
    }
    Ok(Built { data, voxels: n_back, size: [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1], models: back.models.len(), animated, picture: picture(&back, &back_vox[0], 160) })
}
