//! The asset library: a folder of .vox assets in category folders, with an index.json listing
//! them (name, category, size, animated) and a small picture of each (<asset>.ppm next to its
//! .vox). The Library panel browses it; clicking an asset puts it into the scene at the
//! camera's target, its colours matched into the scene's palette (exact matches reused, the
//! rest put in unused palette slots, or the nearest colour when the palette is full).

use crate::app::MirrorApp;
use crate::theme;
use eframe::egui::{self, RichText};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub file: String,
    pub size: [i64; 3],
    pub animated: bool,
}

#[derive(Default)]
pub struct LibraryUi {
    pub dir: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub error: String,
    pub category: String,
    pub filter: String,
    loaded: Option<PathBuf>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
}

/// Where Magic Mirror keeps things between runs: %APPDATA%\Magic Mirror on Windows, else
/// ~/.local/share/magic-mirror.
pub fn data_dir() -> PathBuf {
    if let Ok(a) = std::env::var("APPDATA") {
        return PathBuf::from(a).join("Magic Mirror");
    }
    let base = std::env::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local").join("share"));
    base.join("magic-mirror")
}

fn saved_dir() -> Option<PathBuf> {
    let p = std::fs::read_to_string(data_dir().join("library-folder.txt")).ok()?;
    let p = PathBuf::from(p.trim());
    p.is_dir().then_some(p)
}

fn read_index(dir: &Path) -> Result<Vec<Entry>, String> {
    let text = std::fs::read_to_string(dir.join("index.json")).map_err(|_| format!("No index.json in {}", dir.display()))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("index.json: {e}"))?;
    let list = v["assets"].as_array().ok_or("index.json has no assets list")?;
    Ok(list
        .iter()
        .filter_map(|a| {
            let size = a["size"].as_array().map(|s| [0, 1, 2].map(|i| s.get(i).and_then(|x| x.as_i64()).unwrap_or(0))).unwrap_or([0; 3]);
            Some(Entry {
                id: a["id"].as_str()?.into(),
                name: a["name"].as_str()?.into(),
                category: a["category"].as_str().unwrap_or("Other").into(),
                file: a["file"].as_str()?.into(),
                size,
                animated: a["animated"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

/// A binary PPM (P6) as an egui image.
fn read_ppm(path: &Path) -> Option<egui::ColorImage> {
    let b = std::fs::read(path).ok()?;
    let mut fields = vec![];
    let mut i = 0;
    while fields.len() < 4 && i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let s = i;
        while i < b.len() && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&b[s..i]).to_string());
    }
    if fields.first().map(String::as_str) != Some("P6") {
        return None;
    }
    let (w, h): (usize, usize) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let data = b.get(i + 1..i + 1 + w * h * 3)?;
    Some(egui::ColorImage::from_rgb([w, h], data))
}

impl MirrorApp {
    fn library_load(&mut self) {
        if self.lib.dir.is_none() {
            self.lib.dir = saved_dir();
        }
        let Some(dir) = self.lib.dir.clone() else { return };
        if self.lib.loaded.as_ref() == Some(&dir) {
            return;
        }
        self.lib.loaded = Some(dir.clone());
        self.lib.thumbs.clear();
        match read_index(&dir) {
            Ok(e) => {
                self.lib.entries = e;
                self.lib.error.clear();
            }
            Err(e) => {
                self.lib.entries.clear();
                self.lib.error = e;
            }
        }
    }

    pub fn library_panel(&mut self, ui: &mut egui::Ui) {
        self.library_load();
        ui.horizontal(|ui| {
            let label = self.lib.dir.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "No folder".into());
            ui.label(theme::dim(label)).on_hover_text(self.lib.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default());
            if ui.small_button("Folder\u{2026}").on_hover_text("Choose the asset library folder (the one with index.json)").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    let _ = std::fs::create_dir_all(data_dir());
                    let _ = std::fs::write(data_dir().join("library-folder.txt"), d.display().to_string());
                    self.lib.dir = Some(d);
                    self.lib.loaded = None;
                }
            }
            if ui.small_button("Reload").clicked() {
                self.lib.loaded = None;
            }
        });
        if !self.lib.error.is_empty() {
            ui.label(theme::dim(&self.lib.error));
        }
        if self.lib.entries.is_empty() {
            return;
        }
        let cats: BTreeSet<String> = self.lib.entries.iter().map(|e| e.category.clone()).collect();
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(self.lib.category.is_empty(), "All").clicked() {
                self.lib.category.clear();
            }
            for c in &cats {
                if ui.selectable_label(&self.lib.category == c, c).clicked() {
                    self.lib.category = c.clone();
                }
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.lib.filter).hint_text("Search").desired_width(f32::INFINITY));
        let f = self.lib.filter.to_lowercase();
        let shown: Vec<Entry> = self.lib.entries.iter().filter(|e| (self.lib.category.is_empty() || e.category == self.lib.category) && (f.is_empty() || e.name.to_lowercase().contains(&f))).cloned().collect();
        // Three to a row, filling the column (a button adds its padding round the picture).
        let cols = 3;
        let pad = ui.spacing().button_padding.x * 2.0;
        let size = ((ui.available_width() - 6.0 * (cols as f32 - 1.0)) / cols as f32 - pad - 2.0).max(32.0);
        let mut place = None;
        egui::Grid::new("library-grid").spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, e) in shown.iter().enumerate() {
                let tex = self.thumb(ui.ctx(), e);
                let r = match tex {
                    Some(t) => ui.add(egui::Button::image(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)))),
                    None => ui.add(egui::Button::new(RichText::new(&e.name).size(10.0)).min_size(egui::vec2(size, size))),
                };
                let tip = format!("{}\n{} · {} × {} × {}{}\nClick: put it in the scene at the camera's target", e.name, e.category, e.size[0], e.size[1], e.size[2], if e.animated { " · animated" } else { "" });
                if r.on_hover_text(tip).clicked() {
                    place = Some(e.clone());
                }
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
        if let Some(e) = place {
            self.place_asset(&e);
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureHandle> {
        if let Some(t) = self.lib.thumbs.get(&e.id) {
            return t.clone();
        }
        let dir = self.lib.dir.clone()?;
        let ppm = dir.join(&e.file).with_extension("ppm");
        let t = read_ppm(&ppm).map(|img| ctx.load_texture(format!("asset-{}", e.id), img, egui::TextureOptions::LINEAR));
        self.lib.thumbs.insert(e.id.clone(), t.clone());
        t
    }

    /// Put an asset into the scene (into the open group) at the camera's target, on the ground:
    /// one undo step, palette changes included.
    /// The height an asset of this size should stand on at (x, y): just above the highest voxel
    /// under the middle of its footprint (a 5 × 5 sample up to 4 voxels round the target, so a
    /// tall neighbour at the footprint's edge doesn't lift it), or the bottom of the scene if
    /// there's nothing there.
    fn surface_under(&self, x: i32, y: i32, size: [i64; 3]) -> i32 {
        let floor = self.ground() as i32;
        let Some(s) = &self.scene else { return floor };
        let g = &s.baker.grid;
        let half = [((size[0] / 2) as i32).min(4), ((size[1] / 2) as i32).min(4)];
        let mut top = None;
        for i in 0..5 {
            for j in 0..5 {
                let wx = x - half[0] + half[0] * i / 2;
                let wy = y - half[1] + half[1] * j / 2;
                let (gx, gy) = (wx - g.origin[0], wy - g.origin[1]);
                if gx < 0 || gy < 0 {
                    continue;
                }
                if let Some(z) = (0..g.dims[2]).rev().find(|&z| g.get(gx as usize, gy as usize, z) != 0) {
                    top = top.max(Some(g.origin[2] + z as i32 + 1));
                }
            }
        }
        top.unwrap_or(floor)
    }

    pub fn place_asset(&mut self, e: &Entry) {
        if self.editor.editing.is_some() {
            return self.say("Leave the model (Esc) to add an asset");
        }
        let Some(dir) = self.lib.dir.clone() else { return };
        let path = dir.join(&e.file);
        let asset = match std::fs::read(&path).map_err(|x| x.to_string()).and_then(|b| magic_prism::vox::parse(&b).map_err(|x| x.to_string())) {
            Ok(mut f) => {
                crate::objects::strip_baked(&mut f);
                f
            }
            Err(x) => return self.say(format!("Couldn't read {}: {x}", e.file)),
        };
        if self.scene.is_none() {
            return self.say("Open or start a scene first");
        }
        let roots = crate::objects::children_at(&asset, &[]);
        let mut frag = crate::objects::extract(&asset, &roots);
        // Match its colours into the scene's palette.
        let s = self.scene.as_ref().unwrap();
        let file = &s.baker.file;
        let mut in_use: BTreeSet<u8> = file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
        let mut map = [0u8; 256];
        let mut new_entries = vec![];
        let mut nearest = 0;
        for c in frag.colours() {
            let rgba = asset.palette[c as usize];
            let mat = asset.materials.get(&(c as i32)).cloned();
            let same = |i: usize| file.palette[i] == rgba && file.materials.get(&(i as i32)).cloned() == mat;
            if let Some(i) = (1..=255).find(|&i| same(i) && (in_use.contains(&(i as u8)) || new_entries.iter().any(|(k, _, _)| *k == i as u8))) {
                map[c as usize] = i as u8;
            } else if let Some(i) = (1..=255u8).find(|i| !in_use.contains(i)) {
                in_use.insert(i);
                new_entries.push((i, rgba, mat));
                map[c as usize] = i;
            } else {
                let d = |i: usize| (0..3).map(|k| (file.palette[i][k] as i32 - rgba[k] as i32).pow(2)).sum::<i32>();
                map[c as usize] = (1..=255).min_by_key(|&i| d(i)).unwrap() as u8;
                nearest += 1;
            }
        }
        frag.remap_colours(&map);
        let mut probe = self.editor.focus.clone();
        probe.push(-1);
        if crate::objects::parent_group(file, &probe).is_none() {
            return self.say("This scene has no object list to add to: save it from MagicaVoxel 0.99+ first");
        }
        let t = self.settings.vec("cam.target", [0.0; 3]);
        let (tx, ty) = (t[0].round() as i32, t[1].round() as i32);
        let at = [tx, ty, self.surface_under(tx, ty, e.size)];
        let len = self.editor.undo_len();
        let added = new_entries.len();
        if added > 0 {
            self.set_palette_entries(new_entries);
        }
        let focus = self.editor.focus.clone();
        let s = self.scene.as_mut().unwrap();
        let snap = self.editor.snapshot(&s.baker.file);
        let new = crate::objects::insert(&mut s.baker.file, &focus, &frag);
        crate::objects::offset_roots(&mut s.baker.file, &new, at);
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.join_since(len);
        self.editor.select_only(new.first().copied());
        self.editor.also = new.get(1..).map(|v| v.to_vec()).unwrap_or_default();
        self.graph_changed(true);
        self.log.add("library", format!("Placed {} ({}) at {at:?}: {added} palette colours added, {nearest} matched to the nearest", e.name, e.file));
        let note = if nearest > 0 { format!("; the palette was full, so {nearest} colour{} use the nearest one", if nearest == 1 { "" } else { "s" }) } else { String::new() };
        self.say(format!("Added {}{note}", e.name));
    }
}
