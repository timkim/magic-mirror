//! The asset library's working parts, with no window in them (the Library panel in library.rs
//! and the assistant's asset tools in tools.rs both use these):
//!
//! - matching an asset's (or pasted objects') colours into the scene's palette and putting it
//!   into the scene, standing on a point;
//! - a library folder on disk: index.json, saving the selected objects as a new asset (.vox,
//!   picture, index entry) and removing one;
//! - the starter set built into the program;
//! - where a dragged asset lands under the pointer.
//!
//! A library folder is `index.json` plus the assets it lists: `{ "assets": [ { "id", "name",
//! "category", "file", "size": [x, y, z], "voxels", "animated" } ] }`, `file` being the .vox's
//! path inside the folder ('/' between folders) with its picture next to it (same name, .ppm).
//! Anything else in index.json is kept as it is.

use crate::edit::Editor;
use crate::library::Entry;
use crate::objects::{self, Fragment};
use magic_prism::scene::{placements, transform_voxel, Grid};
use magic_prism::vox::{Dict, Node, VoxFile};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

// ---- Colours ----

/// Where each of a fragment's colours goes in a scene's palette.
pub struct ColourMatch {
    /// Old colour index -> new (identity for colours that stay).
    pub map: [u8; 256],
    /// Palette entries to set first (unused slots taking the incoming colours).
    pub new_entries: Vec<(u8, [u8; 4], Option<Dict>)>,
    /// How many colours found no room and use the nearest colour instead.
    pub nearest: usize,
}

/// A material that looks like no material at all.
pub fn plain(m: Option<&Dict>) -> bool {
    m.is_none_or(|d| d.get("_type").is_none_or(|t| t == "_diffuse"))
}

pub fn same_material(a: Option<&Dict>, b: Option<&Dict>) -> bool {
    (plain(a) && plain(b)) || a == b
}

/// Fit incoming colours (index, colour, material, as they were where they came from) into
/// `file`'s palette so they keep their look: an index that already looks the same here stays;
/// otherwise an entry that looks the same anywhere in the palette is used; the rest go into
/// slots no voxel uses, side by side in their old order when there's a run of free slots long
/// enough (so a block of colours stays a block), else one by one; and when the palette is full,
/// onto the nearest colour. Slots a palette switch cleared go first, so the new palette's own
/// unused colours are kept while there are any.
pub fn match_colours(file: &VoxFile, incoming: &[(u8, [u8; 4], Option<Dict>)]) -> ColourMatch {
    let mut map = [0u8; 256];
    for (i, m) in map.iter_mut().enumerate() {
        *m = i as u8;
    }
    let same = |i: usize, rgba: &[u8; 4], mat: &Option<Dict>| file.palette[i] == *rgba && same_material(file.materials.get(&(i as i32)), mat.as_ref());
    let mut incoming: Vec<&(u8, [u8; 4], Option<Dict>)> = incoming.iter().filter(|c| c.0 != 0).collect();
    incoming.sort_by_key(|c| c.0);
    incoming.dedup_by_key(|c| c.0);
    if incoming.iter().all(|c| same(c.0 as usize, &c.1, &c.2)) {
        return ColourMatch { map, new_entries: vec![], nearest: 0 };
    }
    // Slots that are spoken for: used by the scene's voxels, or matched below.
    let mut taken: BTreeSet<u8> = file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
    let mut homeless = vec![];
    for c in &incoming {
        if same(c.0 as usize, &c.1, &c.2) {
            taken.insert(c.0);
        } else if let Some(i) = (1..=255usize).find(|&i| same(i, &c.1, &c.2)) {
            map[c.0 as usize] = i as u8;
            taken.insert(i as u8);
        } else {
            homeless.push(*c);
        }
    }
    let n = homeless.len();
    let cleared: BTreeSet<u8> = (1..=255u8).filter(|&i| !taken.contains(&i) && file.palette[i as usize] == crate::palette_presets::CLEARED && plain(file.materials.get(&(i as i32)))).collect();
    let find_run = |free: &dyn Fn(u8) -> bool| (1..=256usize.saturating_sub(n)).find(|&s| n > 0 && (s..s + n).all(|i| free(i as u8)));
    let run = find_run(&|i| cleared.contains(&i)).or_else(|| if cleared.is_empty() { find_run(&|i| !taken.contains(&i)) } else { None });
    let mut new_entries = vec![];
    let mut nearest = 0;
    for (k, c) in homeless.into_iter().enumerate() {
        let slot = run.map(|s| (s + k) as u8).or_else(|| cleared.iter().copied().find(|i| !taken.contains(i))).or_else(|| (1..=255u8).find(|i| !taken.contains(i)));
        match slot {
            Some(i) => {
                taken.insert(i);
                new_entries.push((i, c.1, c.2.clone()));
                map[c.0 as usize] = i;
            }
            None => {
                let d = |i: usize| (0..3).map(|k| (file.palette[i][k] as i32 - c.1[k] as i32).pow(2)).sum::<i32>();
                map[c.0 as usize] = (1..=255usize).min_by_key(|&i| d(i)).unwrap() as u8;
                nearest += 1;
            }
        }
    }
    ColourMatch { map, new_entries, nearest }
}

// ---- Into the scene ----

/// What `insert_matched` and `place` did.
#[derive(Debug)]
pub struct Inserted {
    /// The new objects' transform nodes (one, for an asset).
    pub roots: Vec<i32>,
    /// Palette entries added, and colours that had to use the nearest one.
    pub added: usize,
    pub nearest: usize,
}

/// Put copied objects into the group at the end of `focus`, their colours matched into the
/// file's palette first (see `match_colours`), as one undo step. None when the file has no
/// group to put them in. The caller refreshes the palette (when `added` > 0) and the scene.
pub fn insert_matched(editor: &mut Editor, file: &mut VoxFile, focus: &[i32], frag: &Fragment, shift: [i32; 3]) -> Option<Inserted> {
    let mut probe = focus.to_vec();
    probe.push(-1);
    objects::parent_group(file, &probe)?;
    let m = match_colours(file, &frag.palette);
    let moved = m.map.iter().enumerate().any(|(i, &to)| i != to as usize);
    let recoloured;
    let frag = if moved {
        let mut f = frag.clone();
        f.remap_colours(&m.map);
        recoloured = f;
        &recoloured
    } else {
        frag
    };
    let len = editor.undo_len();
    let added = m.new_entries.len();
    for (i, c, mat) in m.new_entries {
        editor.seal_palette();
        editor.set_palette(file, i as usize, c, mat);
    }
    editor.seal_palette();
    let snap = editor.snapshot(file);
    let roots = objects::insert(file, focus, frag);
    objects::offset_roots(file, &roots, shift);
    editor.commit_graph(snap, file);
    editor.join_since(len);
    Some(Inserted { roots, added, nearest: m.nearest })
}

/// The bounds of everything shown in a file at frame 0 (its voxels, not its models' boxes).
pub fn voxel_bounds(file: &VoxFile) -> Option<([i32; 3], [i32; 3])> {
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for (_, p) in placements(file, 0) {
        for v in &file.models[p.model].voxels {
            let w = transform_voxel(file, &p, v[0] as i32, v[1] as i32, v[2] as i32);
            for k in 0..3 {
                lo[k] = lo[k].min(w[k]);
                hi[k] = hi[k].max(w[k]);
            }
        }
    }
    (lo[0] != i32::MAX).then_some((lo, hi))
}

/// An asset file as read from disk, ready to place: baked keys dropped, and a scene graph made
/// for a file from before MagicaVoxel had one.
pub fn parse_asset(bytes: &[u8]) -> Result<VoxFile, String> {
    let mut f = magic_prism::vox::parse(bytes).map_err(|e| e.to_string())?;
    objects::strip_baked(&mut f);
    crate::assets::ensure_graph(&mut f);
    Ok(f)
}

/// Put an asset into the scene (into the group at the end of `focus`) as one object, centred
/// on `at`'s x and y with its lowest voxels at `at`'s z, turned `quarters` quarter turns about
/// z; its colours keep their look (see `match_colours`). An asset of several objects goes in as
/// a group called `name`. One undo step, palette changes included. The caller refreshes the
/// palette (when `added` > 0) and the scene.
pub fn place(editor: &mut Editor, file: &mut VoxFile, focus: &[i32], asset: &VoxFile, name: &str, at: [i32; 3], quarters: i32) -> Result<Inserted, String> {
    let roots = objects::children_at(asset, &[]);
    let (lo, hi) = voxel_bounds(asset).ok_or("That asset has no voxels")?;
    let frag = objects::extract(asset, &roots);
    // Its middle (x, y) and its base (z), as assets.rs centres them.
    let centre = [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]];
    let len = editor.undo_len();
    let single = roots.len() == 1;
    // One object goes straight to its place; several are gathered round the origin first, so
    // the group that takes them can sit (and turn) at the asset's middle.
    let shift = if single { [at[0] - centre[0], at[1] - centre[1], at[2] - centre[2]] } else { centre.map(|c| -c) };
    let mut done = insert_matched(editor, file, focus, &frag, shift).ok_or("This scene has no object list to add to: save it from MagicaVoxel 0.99+ first")?;
    if done.roots.is_empty() {
        return Err("That asset has no objects".into());
    }
    if !single || quarters.rem_euclid(4) != 0 {
        let snap = editor.snapshot(file);
        if !single {
            let g = objects::group(file, focus, &done.roots).ok_or("Couldn't group the asset's objects")?;
            objects::set_name(file, g, name);
            objects::offset_roots(file, &[g], at);
            done.roots = vec![g];
        }
        objects::rotate_z(file, done.roots[0], quarters);
        editor.commit_graph(snap, file);
        editor.join_since(len);
    }
    Ok(done)
}

/// Where something dragged onto the view lands: on top of the voxel under the ray, beside it
/// (down on whatever is below) when the ray meets its side, or on the floor plane where the ray
/// meets nothing. The point is the x, y to centre on and the z to stand on.
pub fn drop_point(grid: &Grid, origin: [f64; 3], dir: [f64; 3], floor: i32) -> Option<[i32; 3]> {
    let lo = grid.origin;
    let hi = [0, 1, 2].map(|i| lo[i] + grid.dims[i] as i32 - 1);
    let inside = |c: [i32; 3]| (0..3).all(|i| c[i] >= lo[i] && c[i] <= hi[i]);
    let solid = |c: [i32; 3]| inside(c) && grid.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize) != 0;
    if let Some((cell, n)) = crate::edit::march(origin, dir, lo, hi, solid) {
        if n[2] > 0 {
            return Some([cell[0], cell[1], cell[2] + 1]);
        }
        if n != [0; 3] {
            // The empty cell the ray came through: fall from there.
            let (x, y) = (cell[0] + n[0], cell[1] + n[1]);
            let top = (lo[2]..=(cell[2] + n[2]).min(hi[2])).rev().find(|&z| solid([x, y, z]));
            return Some([x, y, top.map(|z| z + 1).unwrap_or(floor)]);
        }
    }
    if dir[2].abs() < 1e-6 {
        return None;
    }
    let t = (floor as f64 - origin[2]) / dir[2];
    (t > 0.0).then(|| [(origin[0] + dir[0] * t).floor() as i32, (origin[1] + dir[1] * t).floor() as i32, floor])
}

// ---- A library folder ----

fn entry_of(a: &Value) -> Option<Entry> {
    let size = a["size"].as_array().map(|s| [0, 1, 2].map(|i| s.get(i).and_then(|x| x.as_i64()).unwrap_or(0))).unwrap_or([0; 3]);
    Some(Entry {
        id: a["id"].as_str()?.into(),
        name: a["name"].as_str()?.into(),
        category: a["category"].as_str().unwrap_or("Other").into(),
        file: a["file"].as_str()?.into(),
        size,
        animated: a["animated"].as_bool().unwrap_or(false),
        description: a["description"].as_str().unwrap_or("").into(),
    })
}

fn entries_of(index: &Value) -> Result<Vec<Entry>, String> {
    Ok(index["assets"].as_array().ok_or("index.json has no assets list")?.iter().filter_map(entry_of).collect())
}

/// A folder's index.json as it is (an empty one for a folder that has none yet).
fn read_index_value(dir: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(dir.join("index.json")) {
        Ok(text) => {
            let v: Value = serde_json::from_str(&text).map_err(|e| format!("index.json: {e}"))?;
            if !v["assets"].is_array() {
                return Err("index.json has no assets list".into());
            }
            Ok(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({ "version": 1, "assets": [] })),
        Err(e) => Err(format!("index.json: {e}")),
    }
}

/// The assets a library folder lists (none for a folder with no index.json yet).
pub fn read_index(dir: &Path) -> Result<Vec<Entry>, String> {
    if !dir.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    entries_of(&read_index_value(dir)?)
}

/// Replace a file in one move: written beside it first, then renamed over it, so a crash or a
/// full disk never leaves half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

fn write_index(dir: &Path, index: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(index).map_err(|e| e.to_string())?;
    text.push('\n');
    write_atomic(&dir.join("index.json"), text.as_bytes())
}

/// A name as part of a file name or an id: lower case, letters and digits kept, anything else
/// an underscore.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_string();
    if out.is_empty() { "asset".into() } else { out }
}

/// The folder (inside the library, "" for the library itself) a new asset of `category` goes
/// in: where that category's assets already are; else a folder named after the category when
/// the library keeps its assets in folders (or is empty); else the library itself.
fn category_folder(entries: &[Entry], category: &str) -> String {
    let folder = |e: &Entry| e.file.rsplit_once('/').map(|(d, _)| d.to_string());
    if let Some(e) = entries.iter().find(|e| e.category == category) {
        return folder(e).unwrap_or_default();
    }
    if entries.is_empty() || entries.iter().any(|e| folder(e).is_some()) {
        slug(category)
    } else {
        String::new()
    }
}

/// A path inside the library folder from an index entry's `file`, refusing anything that would
/// leave the folder.
fn inside(dir: &Path, file: &str) -> Result<PathBuf, String> {
    let rel = Path::new(file);
    if file.is_empty() || rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(format!("index.json lists a file outside the library: {file}"));
    }
    Ok(dir.join(rel))
}

/// The bytes of a library folder's asset.
pub fn read_asset(dir: &Path, e: &Entry) -> Result<Vec<u8>, String> {
    std::fs::read(inside(dir, &e.file)?).map_err(|x| format!("Couldn't read {}: {x}", e.file))
}

/// Save the objects at `paths` of a scene as one asset in the library folder `dir`: its .vox
/// (see `assets::build`), its picture and its index.json entry. `bytes` is what `file` was read
/// from and `changes` what has changed in it since. Returns the new entry.
pub fn save_asset(dir: &Path, bytes: &[u8], file: &VoxFile, changes: magic_prism::vox_write::Changes, paths: &[Vec<i32>], name: &str, category: &str) -> Result<Entry, String> {
    let name = name.trim();
    let category = category.trim();
    if name.is_empty() {
        return Err("Give the asset a name".into());
    }
    let category = if category.is_empty() { "My assets" } else { category };
    if !dir.is_dir() {
        return Err(format!("The library folder {} isn't there any more", dir.display()));
    }
    let mut index = read_index_value(dir)?;
    let entries = entries_of(&index)?;
    let built = crate::assets::build(bytes, file, paths, Some(name), changes)?;
    // An id and a file of its own.
    let folder = category_folder(&entries, category);
    let rel = |stem: &str| if folder.is_empty() { format!("{stem}.vox") } else { format!("{folder}/{stem}.vox") };
    let base = slug(name);
    let free = |stem: &str| !entries.iter().any(|e| e.id == stem || e.file.eq_ignore_ascii_case(&rel(stem))) && !dir.join(rel(stem)).exists();
    let stem = std::iter::once(base.clone()).chain((2..).map(|k| format!("{base}_{k}"))).find(|s| free(s)).unwrap();
    let file_rel = rel(&stem);
    let vox_path = dir.join(&file_rel);
    let ppm_path = vox_path.with_extension("ppm");
    if let Some(parent) = vox_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let record = json!({ "id": stem, "name": name, "category": category, "file": file_rel, "size": built.size, "voxels": built.voxels, "animated": built.animated });
    index["assets"].as_array_mut().unwrap().push(record.clone());
    let written = write_atomic(&vox_path, &built.data).and_then(|_| write_atomic(&ppm_path, &built.picture)).and_then(|_| write_index(dir, &index));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&vox_path);
        let _ = std::fs::remove_file(&ppm_path);
        return Err(format!("Couldn't save the asset: {e}"));
    }
    entry_of(&record).ok_or_else(|| "bad entry".into())
}

/// Take an asset out of the library folder: its index.json entry first, then its .vox and
/// picture.
pub fn remove_asset(dir: &Path, id: &str) -> Result<(), String> {
    let mut index = read_index_value(dir)?;
    let list = index["assets"].as_array_mut().unwrap();
    let at = list.iter().position(|a| a["id"].as_str() == Some(id)).ok_or_else(|| format!("No asset {id} in the library"))?;
    let gone = list.remove(at);
    let path = inside(dir, gone["file"].as_str().unwrap_or(""));
    write_index(dir, &index)?;
    if let Ok(path) = path {
        // Another entry may still list the same file (a hand-edited index): leave it then.
        if !index["assets"].as_array().unwrap().iter().any(|a| a["file"] == gone["file"]) {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(path.with_extension("ppm"));
            remove_empty_folders(dir, &path);
        }
    }
    Ok(())
}

/// After the file at `path` has gone from the library folder `dir`: remove the folder it was in
/// when nothing is left in it (a category whose last asset was removed), and that folder's
/// parents likewise. Never the library folder itself, and never a folder that still holds
/// anything (`remove_dir` refuses those).
fn remove_empty_folders(dir: &Path, path: &Path) {
    let mut folder = path.parent();
    while let Some(d) = folder {
        if d == dir || !d.starts_with(dir) || std::fs::remove_dir(d).is_err() {
            break;
        }
        folder = d.parent();
    }
}

// ---- The starter set ----

/// The starter set that comes with Magic Mirror (rust/app/assets/library, built into the
/// program): SimCity-style tiles, buildings and props. Never shown unless it's chosen.
pub mod starter {
    use super::*;

    const INDEX: &str = include_str!("../assets/library/index.json");

    macro_rules! files {
        ($($name:literal),* $(,)?) => {
            &[$(($name, include_bytes!(concat!("../assets/library/", $name)) as &[u8])),*]
        };
    }

    const FILES: &[(&str, &[u8])] = files![
        "16_com_shop.vox",
        "16_dirt.vox",
        "16_grass.vox",
        "16_meadow.vox",
        "16_park.vox",
        "16_res_house.vox",
        "16_road.vox",
        "16_road_corner.vox",
        "16_road_cross.vox",
        "16_road_t.vox",
        "16_rocks.vox",
        "16_sand.vox",
        "16_sidewalk.vox",
        "16_water.vox",
        "32_com_office.vox",
        "32_ind_factory.vox",
        "32_res_apartment.vox",
        "x_bench.vox",
        "x_car_blue.vox",
        "x_car_red.vox",
        "x_car_white.vox",
        "x_car_yellow.vox",
        "x_hydrant.vox",
        "x_streetlight.vox",
        "x_tree.vox",
        "x_tree_pine.vox",
    ];

    pub fn entries() -> Vec<Entry> {
        serde_json::from_str::<Value>(INDEX).ok().and_then(|v| entries_of(&v).ok()).unwrap_or_default()
    }

    pub fn bytes(file: &str) -> Option<&'static [u8]> {
        FILES.iter().find(|f| f.0 == file).map(|f| f.1)
    }

    #[cfg(test)]
    pub fn file_names() -> Vec<&'static str> {
        FILES.iter().map(|f| f.0).collect()
    }
}

/// A picture of an asset (a PPM) made from its .vox, for assets that have none on disk.
pub fn picture_of(bytes: &[u8]) -> Option<Vec<u8>> {
    let f = parse_asset(bytes).ok()?;
    let vox = crate::assets::voxels_by_object(&f, &[vec![]]);
    Some(crate::assets::picture(&f, &vox[0], 160))
}

/// A name to offer for an asset made of these objects: the first of them that has one.
pub fn default_name(file: &VoxFile, nodes: &[i32]) -> String {
    let named = |n: &i32| match file.nodes.get(n) {
        Some(Node::Transform { attrs, .. }) => attrs.get("_name").filter(|s| !s.is_empty()).cloned(),
        _ => None,
    };
    nodes.iter().find_map(named).unwrap_or_default()
}

#[cfg(test)]
#[path = "../../tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod tests {
    use super::support::{write_vox, Obj, SceneSpec};
    use super::*;
    use crate::edit::Undone;
    use magic_prism::scene::SceneBaker;
    use magic_prism::vox;
    use magic_prism::vox_write::Changes;

    /// Every voxel shown in a file as (cell, colour as it looks: rgba), sorted.
    fn world(file: &VoxFile, under: &[i32]) -> Vec<([i32; 3], [u8; 4])> {
        let mut out = vec![];
        for (path, p) in placements(file, 0) {
            if !under.is_empty() && !path.iter().any(|n| under.contains(n)) {
                continue;
            }
            for v in &file.models[p.model].voxels {
                out.push((transform_voxel(file, &p, v[0] as i32, v[1] as i32, v[2] as i32), file.palette[v[3] as usize]));
            }
        }
        out.sort();
        out
    }

    fn moved(mut w: Vec<([i32; 3], [u8; 4])>, d: [i32; 3]) -> Vec<([i32; 3], [u8; 4])> {
        for (p, _) in &mut w {
            for k in 0..3 {
                p[k] += d[k];
            }
        }
        w.sort();
        w
    }

    fn count(file: &VoxFile) -> usize {
        SceneBaker::new(file.clone(), 0).unwrap().grid.voxel_count
    }

    /// The web test's scene: one flat object using palette slots 1-40 with colours of its own.
    fn busy_scene() -> (Vec<u8>, VoxFile) {
        let palette = (1..=40usize).map(|i| (i, [(i * 3) as u8, 200, 100, 255])).collect();
        let voxels = (1..=40u8).map(|i| [i % 8, i / 8, 0, i]).collect();
        let bytes = write_vox(&SceneSpec { objects: vec![Obj { name: "mine", size: [8, 8, 1], voxels, translation: None, rotation: None }], palette, ..Default::default() });
        let file = vox::parse(&bytes).unwrap();
        (bytes, file)
    }

    fn starter(id: &str) -> VoxFile {
        parse_asset(starter::bytes(&format!("{id}.vox")).unwrap()).unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mm-libstore-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// test/library.test.ts "places with the base on the ground, keeping the asset colours
    /// together in free slots".
    #[test]
    fn library_place_on_the_ground_in_free_palette_slots() {
        let (bytes, file) = busy_scene();
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        let before = baker.grid.voxel_count;
        let src = starter("16_res_house");
        let floor = baker.grid.origin[2];
        assert_eq!(floor, 0);
        let done = place(&mut ed, &mut baker.file, &[], &src, "House", [100, 50, floor], 0).unwrap();
        assert_eq!(done.roots.len(), 1);
        let mut baker = baker.rebuild_all().unwrap();
        let file = &baker.file;
        let (_, p) = placements(file, 0).into_iter().find(|(path, _)| path.last() == Some(&done.roots[0])).unwrap();
        let m = &file.models[p.model];
        assert_eq!(baker.grid.voxel_count - before, m.voxels.len());
        // Colours moved to free slots above 40, side by side in their original order.
        let used: Vec<u8> = m.voxels.iter().map(|v| v[3]).collect::<BTreeSet<u8>>().into_iter().collect();
        assert!(used[0] > 40, "{used:?}");
        assert_eq!((used[used.len() - 1] - used[0]) as usize, used.len() - 1);
        assert_eq!(done.added, used.len());
        assert_eq!(done.nearest, 0);
        // And they look the same as in the library.
        let orig: Vec<u8> = src.models[0].voxels.iter().map(|v| v[3]).collect::<BTreeSet<u8>>().into_iter().collect();
        assert_eq!(orig.len(), used.len());
        for (o, u) in orig.iter().zip(&used) {
            assert_eq!(file.palette[*u as usize], src.palette[*o as usize]);
            assert!(same_material(file.materials.get(&(*u as i32)), src.materials.get(&(*o as i32))));
        }
        // Base on the ground, centred on the point.
        assert_eq!(baker.grid.origin[2], 0);
        let (lo, hi) = magic_prism::scene::node_bounds(file, 0)[&done.roots[0]];
        assert_eq!(lo[2], 0);
        assert_eq!(([lo[0], hi[0]], [lo[1], hi[1]]), ([92, 107], [42, 57]));
        // Saves and reopens.
        let saved = vox::parse(&magic_prism::vox_write::save(&bytes, file, &Changes { graph: true, palette: true, materials: true, ..Default::default() })).unwrap();
        assert_eq!(count(&saved), baker.grid.voxel_count);
        // One undo step takes the object and the palette entries away again.
        let palette_then = busy_scene().1.palette;
        assert!(matches!(ed.undo(&mut baker), Undone::Multi(_)));
        assert!(!ed.can_undo());
        assert_eq!(count(&baker.file), before);
        assert_eq!(baker.file.palette, palette_then);
    }

    #[test]
    fn colours_that_already_look_the_same_are_shared_and_a_full_palette_takes_the_nearest() {
        let (_, mut file) = busy_scene();
        // The same colour at the same index stays; the same colour at another index is reused.
        let m = match_colours(&file, &[(5, [15, 200, 100, 255], None), (90, [30, 200, 100, 255], None)]);
        assert_eq!((m.map[5], m.map[90], m.new_entries.len(), m.nearest), (5, 10, 0, 0));
        // A colour that looks different goes to a slot no voxel uses, with its material; a
        // glass red is not the same as a plain red.
        let glass: Dict = [("_type".to_string(), "_glass".to_string())].into();
        file.palette[60] = [255, 0, 0, 255];
        let m = match_colours(&file, &[(7, [255, 0, 0, 255], Some(glass.clone())), (8, [255, 0, 0, 255], None)]);
        assert_eq!(m.map[8], 60);
        assert_eq!(m.new_entries.len(), 1);
        assert!(m.new_entries[0].0 > 40 && m.new_entries[0].0 != 60 && m.new_entries[0].2 == Some(glass));
        assert_eq!(m.map[7], m.new_entries[0].0);
        // No free run long enough: the free slots are used one by one.
        file.models[0].voxels = (1..=255u8).filter(|i| i % 2 == 1).map(|i| [0, 0, 0, i]).collect();
        let m = match_colours(&file, &[(1, [1, 2, 3, 255], None), (2, [4, 5, 6, 255], None)]);
        assert_eq!(m.new_entries.iter().map(|e| e.0).collect::<Vec<_>>(), [2, 4]);
        // Every slot in use: the nearest colour.
        file.models[0].voxels = (1..=255u8).map(|i| [0, 0, 0, i]).collect();
        let m = match_colours(&file, &[(1, [29, 199, 101, 255], None)]);
        assert_eq!((m.map[1], m.new_entries.len(), m.nearest), (10, 0, 1));
    }

    /// Objects copied in one file and pasted into a file with another palette keep their look
    /// (the web's VoxelEditor.paste; natively they used to keep their indices).
    #[test]
    fn pasting_into_a_file_with_another_palette_keeps_the_colours() {
        let a = vox::parse(&write_vox(&SceneSpec {
            objects: vec![Obj { name: "flag", size: [2, 1, 2], voxels: vec![[0, 0, 0, 3], [1, 0, 0, 4], [0, 0, 1, 5]], translation: Some([7, 0, 1]), rotation: None }],
            palette: vec![(3, [200, 0, 0, 255]), (4, [0, 200, 0, 255]), (5, [0, 0, 200, 255])],
            ..Default::default()
        }))
        .unwrap();
        let frag = objects::extract(&a, &[2]);
        let (_, file) = busy_scene();
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        let done = insert_matched(&mut ed, &mut baker.file, &[], &frag, [0; 3]).unwrap();
        assert_eq!((done.added, done.nearest), (3, 0));
        // Same cells, same look, in slots the scene's own object doesn't use.
        assert_eq!(world(&baker.file, &done.roots), world(&a, &[]));
        let (_, p) = placements(&baker.file, 0).into_iter().find(|(path, _)| path.last() == Some(&done.roots[0])).unwrap();
        assert!(baker.file.models[p.model].voxels.iter().all(|v| v[3] > 40));
        assert_eq!(world(&baker.file, &[2]), world(&busy_scene().1, &[]));
        // Pasted back where it came from, nothing is remapped or added.
        let mut home = SceneBaker::new(a.clone(), 0).unwrap();
        let mut ed2 = Editor::new();
        let again = insert_matched(&mut ed2, &mut home.file, &[], &frag, [0; 3]).unwrap();
        assert_eq!((again.added, again.nearest), (0, 0));
        assert_eq!(home.file.palette, a.palette);
        assert!(matches!(ed2.undo(&mut home), Undone::Graph));
        // One undo step for the paste with its palette entries.
        ed.undo(&mut baker);
        assert!(!ed.can_undo());
        assert_eq!(baker.file.palette, busy_scene().1.palette);
    }

    /// A scene with a tree (trunk and leaves in a group that is itself moved and turned), a rock
    /// and a house; with materials on two colours.
    fn garden() -> (Vec<u8>, VoxFile) {
        let obj = |name, size, voxels, t| Obj { name, size, voxels, translation: Some(t), rotation: None };
        let bytes = write_vox(&SceneSpec {
            objects: vec![
                obj("trunk", [1, 1, 3], vec![[0, 0, 0, 10], [0, 0, 1, 10], [0, 0, 2, 10]], [20, 30, 6]),
                obj("leaves", [3, 3, 2], vec![[0, 0, 0, 11], [1, 1, 0, 11], [2, 2, 1, 12], [1, 1, 1, 11]], [20, 30, 9]),
                obj("rock", [2, 2, 1], vec![[0, 0, 0, 13], [1, 1, 0, 13]], [40, 40, 5]),
                obj("house", [4, 4, 4], vec![[0, 0, 0, 14], [3, 3, 3, 14]], [-30, 0, 7]),
            ],
            palette: vec![(10, [90, 60, 30, 255]), (11, [30, 140, 40, 255]), (12, [240, 80, 80, 255]), (13, [120, 120, 130, 255]), (14, [200, 180, 150, 255])],
            materials: vec![(12, vec![("_type", "_emit"), ("_emit", "0.5")]), (13, vec![("_type", "_metal"), ("_rough", "0.3")])],
            ..Default::default()
        });
        let mut file = vox::parse(&bytes).unwrap();
        // trunk (2) and leaves (4) into a group "tree" that is moved and turned a quarter.
        let g = objects::group(&mut file, &[], &[2, 4]).unwrap();
        objects::set_name(&mut file, g, "tree");
        objects::rotate_z(&mut file, g, 1);
        objects::offset_roots(&mut file, &[g], [5, -3, 0]);
        (bytes, file)
    }

    /// Save selection -> load the asset -> place it: the world voxels and their colours equal
    /// the original selection's, moved to the new place. With a group (children and their
    /// relative transforms kept) and a loose object saved together as one asset.
    #[test]
    fn saved_selection_round_trips_through_the_library() {
        let (bytes, file) = garden();
        let tree = objects::children_at(&file, &[]).into_iter().find(|&n| crate::edit::is_group(&file, n)).unwrap();
        let rock = 6;
        let dir = tmp("roundtrip");
        // A library folder with nothing in it yet: the first save makes index.json.
        assert!(read_index(&dir).unwrap().is_empty());
        let changes = || Changes { graph: true, palette: true, materials: true, ..Default::default() };
        let e = save_asset(&dir, &bytes, &file, changes(), &[vec![tree], vec![rock]], "Tree & rock", "Plants").unwrap();
        assert_eq!((e.id.as_str(), e.file.as_str(), e.category.as_str()), ("tree_rock", "plants/tree_rock.vox", "Plants"));
        assert!(dir.join("plants/tree_rock.vox").is_file() && dir.join("plants/tree_rock.ppm").is_file());
        assert!(std::fs::read(dir.join("plants/tree_rock.ppm")).unwrap().starts_with(b"P6\n160 160\n255\n"));
        assert!(!dir.join("index.json.tmp").exists());
        let listed = read_index(&dir).unwrap();
        assert_eq!(listed.len(), 1);
        let original = world(&file, &[tree, rock]);
        assert_eq!(original.len(), 9);
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for (p, _) in &original {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        assert_eq!(listed[0].size, [0, 1, 2].map(|k| (hi[k] - lo[k] + 1) as i64));
        // The asset alone: the selection's voxels, centred on x and y, standing on z = 0, as one
        // named group that still holds the tree group.
        let asset = parse_asset(&read_asset(&dir, &listed[0]).unwrap()).unwrap();
        let centre = [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]];
        assert_eq!(world(&asset, &[]), moved(original.clone(), centre.map(|c| -c)));
        let top = objects::children_at(&asset, &[]);
        assert_eq!(top.len(), 1);
        assert_eq!(crate::edit::name_of(&asset, top[0]), "Tree & rock");
        let inner = objects::children_at(&asset, &[top[0]]);
        assert_eq!(inner.len(), 2);
        assert_eq!(inner.iter().filter(|&&n| crate::edit::is_group(&asset, n)).count(), 1);
        assert_eq!(asset.materials.get(&12).and_then(|m| m.get("_type")).map(String::as_str), Some("_emit"));

        // Placed into another scene (its palette busy with other colours) at a point.
        let (_, other) = busy_scene();
        let mut baker = SceneBaker::new(other, 0).unwrap();
        let mut ed = Editor::new();
        let at = [-12, 77, 3];
        let done = place(&mut ed, &mut baker.file, &[], &asset, &listed[0].name, at, 0).unwrap();
        assert_eq!(done.roots.len(), 1);
        assert_eq!(world(&baker.file, &done.roots), moved(original.clone(), [at[0] - centre[0], at[1] - centre[1], at[2] - centre[2]]));
        // Its materials came along with its colours.
        let red = (1..=255usize).find(|&i| baker.file.palette[i] == [240, 80, 80, 255]).unwrap();
        assert_eq!(baker.file.materials.get(&(red as i32)).and_then(|m| m.get("_type")).map(String::as_str), Some("_emit"));
        // One undo step.
        assert!(matches!(ed.undo(&mut baker), Undone::Multi(_)));
        assert!(!ed.can_undo());
        assert_eq!(world(&baker.file, &[]), world(&busy_scene().1, &[]));

        // And back into the scene it came from: no palette entries are added.
        let mut home = SceneBaker::new(file.clone(), 0).unwrap();
        let mut ed = Editor::new();
        let done = place(&mut ed, &mut home.file, &[], &asset, "Tree & rock", centre, 0).unwrap();
        assert_eq!((done.added, done.nearest), (0, 0));
        assert_eq!(world(&home.file, &done.roots), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turned_asset_stays_on_its_point() {
        let (bytes, file) = garden();
        let tree = objects::children_at(&file, &[]).into_iter().find(|&n| crate::edit::is_group(&file, n)).unwrap();
        let dir = tmp("turn");
        let e = save_asset(&dir, &bytes, &file, Changes::default(), &[vec![tree], vec![6]], "pair", "").unwrap();
        assert_eq!(e.category, "My assets");
        let asset = parse_asset(&read_asset(&dir, &e).unwrap()).unwrap();
        let (_, other) = busy_scene();
        let mut baker = SceneBaker::new(other, 0).unwrap();
        let mut ed = Editor::new();
        let straight = place(&mut ed, &mut baker.file, &[], &asset, "pair", [50, 50, 0], 0).unwrap();
        let turned = place(&mut ed, &mut baker.file, &[], &asset, "pair", [50, 50, 0], 2).unwrap();
        let b = magic_prism::scene::node_bounds(&baker.file, 0);
        let (a, t) = (b[&straight.roots[0]], b[&turned.roots[0]]);
        // Half a turn about the point: the same height, mirrored through it (cells turn as
        // cubes, so cell c lands on 2 * 50 - 1 - c).
        assert_eq!((a.0[2], a.1[2]), (t.0[2], t.1[2]));
        assert_eq!([t.0[0], t.1[0]], [99 - a.1[0], 99 - a.0[0]]);
        assert_eq!([t.0[1], t.1[1]], [99 - a.1[1], 99 - a.0[1]]);
        ed.undo(&mut baker);
        ed.undo(&mut baker);
        assert!(!ed.can_undo());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn library_folder_keeps_its_shape_names_apart_and_removes_cleanly() {
        let (bytes, file) = garden();
        let dir = tmp("folder");
        // A flat library with fields of its own in index.json.
        std::fs::write(dir.join("old.vox"), starter::bytes("x_tree.vox").unwrap()).unwrap();
        std::fs::write(dir.join("index.json"), r#"{ "version": 1, "palette": "mine", "assets": [ { "id": "old", "name": "Old", "category": "Props", "tags": ["a"], "size": [5, 5, 9], "voxels": 100, "file": "old.vox" } ] }"#).unwrap();
        let c = Changes::default;
        // Flat stays flat; a taken name gets a number.
        let a = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Old", "Props").unwrap();
        assert_eq!((a.id.as_str(), a.file.as_str()), ("old_2", "old_2.vox"));
        let b = save_asset(&dir, &bytes, &file, c(), &[vec![8]], "  House  ", "Buildings").unwrap();
        assert_eq!((b.name.as_str(), b.file.as_str()), ("House", "house.vox"));
        let index: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
        assert_eq!(index["palette"], "mine");
        assert_eq!(index["assets"][0]["tags"][0], "a");
        assert_eq!(index["assets"].as_array().unwrap().len(), 3);
        assert_eq!(index["assets"][2], json!({ "id": "house", "name": "House", "category": "Buildings", "file": "house.vox", "size": [4, 4, 4], "voxels": 2, "animated": false }));
        // Refusals: no name, nothing to save, a folder that's gone.
        assert!(save_asset(&dir, &bytes, &file, c(), &[vec![6]], " ", "x").is_err());
        assert!(save_asset(&dir, &bytes, &file, c(), &[], "x", "x").is_err());
        assert!(save_asset(&dir.join("nowhere"), &bytes, &file, c(), &[vec![6]], "x", "x").is_err());
        assert_eq!(read_index(&dir).unwrap().len(), 3);
        // Removing takes the entry, the .vox and the picture, and leaves the rest.
        remove_asset(&dir, "old_2").unwrap();
        assert!(!dir.join("old_2.vox").exists() && !dir.join("old_2.ppm").exists());
        assert!(dir.join("old.vox").exists() && dir.join("house.vox").exists() && dir.join("house.ppm").exists());
        assert_eq!(read_index(&dir).unwrap().iter().map(|e| e.id.clone()).collect::<Vec<_>>(), ["old", "house"]);
        assert!(remove_asset(&dir, "old_2").is_err());
        // An index entry pointing outside the folder is never read or deleted.
        std::fs::write(dir.join("index.json"), r#"{ "assets": [ { "id": "evil", "name": "Evil", "file": "../x.vox" } ] }"#).unwrap();
        let evil = read_index(&dir).unwrap();
        assert!(read_asset(&dir, &evil[0]).is_err());
        remove_asset(&dir, "evil").unwrap();
        // A library in category folders: a known category goes where its assets are, a new one
        // into a folder of its own.
        std::fs::create_dir_all(dir.join("Animals")).unwrap();
        std::fs::write(dir.join("index.json"), r#"{ "assets": [ { "id": "cat", "name": "Cat", "category": "animals", "file": "Animals/cat.vox" } ] }"#).unwrap();
        let d = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Dog", "animals").unwrap();
        assert_eq!(d.file, "Animals/dog.vox");
        let p = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Big Rock", "Rocks & stones").unwrap();
        assert_eq!(p.file, "rocks_stones/big_rock.vox");
        assert!(dir.join("rocks_stones/big_rock.ppm").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing a category's last asset removes its folder too; a folder that still holds
    /// something, and the library folder itself, always stay.
    #[test]
    fn removing_the_last_asset_of_a_category_removes_its_empty_folder() {
        let (bytes, file) = garden();
        let dir = tmp("empty-folder");
        let c = Changes::default;
        let rock = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Rock", "Rocks").unwrap();
        let stone = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Stone", "Rocks").unwrap();
        let cat = save_asset(&dir, &bytes, &file, c(), &[vec![6]], "Cat", "Animals").unwrap();
        assert_eq!((rock.file.as_str(), stone.file.as_str(), cat.file.as_str()), ("rocks/rock.vox", "rocks/stone.vox", "animals/cat.vox"));
        // Not the last one: the folder stays, with the other asset in it.
        remove_asset(&dir, &rock.id).unwrap();
        assert!(dir.join("rocks/stone.vox").is_file() && !dir.join("rocks/rock.vox").exists());
        // The last one: the folder goes, the other category and the library stay.
        remove_asset(&dir, &stone.id).unwrap();
        assert!(!dir.join("rocks").exists());
        assert!(dir.join("animals/cat.vox").is_file() && dir.join("index.json").is_file());
        // A folder with anything else in it (the user's own file) is left alone.
        std::fs::write(dir.join("animals/notes.txt"), "mine").unwrap();
        remove_asset(&dir, &cat.id).unwrap();
        assert!(!dir.join("animals/cat.vox").exists() && !dir.join("animals/cat.ppm").exists());
        assert_eq!(std::fs::read_to_string(dir.join("animals/notes.txt")).unwrap(), "mine");
        // Folders inside folders go one by one, up to the library folder, which stays.
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/deep.vox"), b"x").unwrap();
        std::fs::write(dir.join("index.json"), r#"{ "assets": [ { "id": "deep", "name": "Deep", "category": "A", "file": "a/b/deep.vox" } ] }"#).unwrap();
        remove_asset(&dir, "deep").unwrap();
        assert!(!dir.join("a").exists());
        assert!(dir.is_dir() && dir.join("index.json").is_file());
        // A flat library: removing its only asset never removes the library folder.
        let flat = tmp("empty-flat");
        std::fs::write(flat.join("one.vox"), b"x").unwrap();
        std::fs::write(flat.join("index.json"), r#"{ "assets": [ { "id": "one", "name": "One", "file": "one.vox" } ] }"#).unwrap();
        remove_asset(&flat, "one").unwrap();
        assert!(flat.is_dir() && !flat.join("one.vox").exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&flat);
    }

    #[test]
    fn starter_set_is_whole_and_every_asset_places() {
        let entries = starter::entries();
        assert_eq!(entries.len(), 26);
        let mut names = starter::file_names();
        names.sort();
        let mut listed: Vec<&str> = entries.iter().map(|e| e.file.as_str()).collect();
        listed.sort();
        assert_eq!(names, listed);
        let index: Value = serde_json::from_str(include_str!("../assets/library/index.json")).unwrap();
        for (e, a) in entries.iter().zip(index["assets"].as_array().unwrap()) {
            let bytes = starter::bytes(&e.file).unwrap();
            let asset = parse_asset(bytes).unwrap();
            assert_eq!(count(&asset) as u64, a["voxels"].as_u64().unwrap(), "{}", e.id);
            let (lo, hi) = voxel_bounds(&asset).unwrap();
            // (The index gives the model's box, which the voxels may not fill to the top.)
            assert!((0..3).all(|k| (hi[k] - lo[k] + 1) as i64 <= e.size[k]) && (hi[0] - lo[0] + 1) as i64 == e.size[0], "{}", e.id);
            assert_eq!((lo[2], (lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2), (0, 0, 0), "{}", e.id);
            assert!(picture_of(bytes).unwrap().starts_with(b"P6\n160 160\n255\n"));
            // Into an empty scene, standing on the point.
            let mut file = vox::parse(&write_vox(&SceneSpec::default())).unwrap();
            let mut ed = Editor::new();
            let done = place(&mut ed, &mut file, &[], &asset, &e.name, [8, -8, 2], 1).unwrap();
            assert_eq!(done.roots.len(), 1, "{}", e.id);
            assert_eq!(count(&file) as u64, a["voxels"].as_u64().unwrap(), "{}: placed", e.id);
            let (lo, _) = magic_prism::scene::node_bounds(&file, 0)[&done.roots[0]];
            assert_eq!(lo[2], 2, "{}", e.id);
        }
    }

    #[test]
    fn dropping_lands_on_top_beside_or_on_the_floor() {
        // A 3 x 3 slab one voxel thick at z = 0 with a post two higher on its middle.
        let mut voxels: Vec<[u8; 4]> = (0..9u8).map(|i| [i % 3, i / 3, 0, 1]).collect();
        voxels.extend([[1, 1, 1, 2], [1, 1, 2, 2]]);
        let file = vox::parse(&write_vox(&SceneSpec { objects: vec![Obj { name: "slab", size: [3, 3, 3], voxels, translation: Some([1, 1, 1]), rotation: None }], ..Default::default() })).unwrap();
        let baker = SceneBaker::new(file, 0).unwrap();
        let g = &baker.grid;
        assert_eq!(g.origin, [0, 0, 0]);
        let down = |x: f64, y: f64| drop_point(g, [x, y, 50.0], [0.0, 0.0, -1.0], 0);
        // On the slab, on the post, and past the scene on the floor.
        assert_eq!(down(0.5, 0.5), Some([0, 0, 1]));
        assert_eq!(down(1.5, 1.5), Some([1, 1, 3]));
        assert_eq!(down(20.5, -7.5), Some([20, -8, 0]));
        // Sideways into the post: beside it, down on the slab.
        assert_eq!(drop_point(g, [-10.0, 1.5, 2.5], [1.0, 0.0, 0.0], 0), Some([0, 1, 1]));
        // Sideways into the slab's edge from outside: beside it, on the floor.
        assert_eq!(drop_point(g, [1.5, -10.0, 0.5], [0.0, 1.0, 0.0], 0), Some([1, -1, 0]));
        // Looking up at the sky: nowhere.
        assert_eq!(drop_point(g, [1.5, 1.5, 50.0], [0.0, 0.0, 1.0], 0), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Oak Tree (big)"), "oak_tree_big");
        assert_eq!(slug("  ../..\\x  "), "x");
        assert_eq!(slug("***"), "asset");
    }
}
