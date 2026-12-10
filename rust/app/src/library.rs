//! The asset library: a folder of .vox assets (in category folders or not), with an index.json
//! listing them (name, category, size, animated) and a small picture of each (<asset>.ppm next
//! to its .vox), or the starter set built into the program when that is chosen instead. The
//! Library panel browses it; clicking an asset puts it into the scene at the camera's target and
//! dragging one onto the view drops it under the pointer, its colours matched into the scene's
//! palette (the same ones reused, the rest put in unused palette slots, or the nearest colour
//! when the palette is full). The selected objects can be saved into the folder as a new asset,
//! and an asset removed from it. The working parts are in libstore.rs.

use crate::app::MirrorApp;
use crate::libstore;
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
    pub description: String,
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
    /// Showing the starter set built into the program, not the folder (never the default, and
    /// not remembered between runs).
    pub starter: bool,
    starter_loaded: bool,
    /// The asset being dragged from the panel towards the view.
    pub drag: Option<Entry>,
    /// The "Add selection to library" form while it's open: name and category.
    add: Option<(String, String)>,
    /// Why the last add or remove didn't happen, shown in the panel.
    note: String,
    /// Whether the remembered folder has been looked up this run.
    looked: bool,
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

/// A binary PPM (P6) file as an egui image.
fn read_ppm(path: &Path) -> Option<egui::ColorImage> {
    ppm_image(&std::fs::read(path).ok()?)
}

/// A binary PPM (P6) as an egui image.
fn ppm_image(b: &[u8]) -> Option<egui::ColorImage> {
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
    /// Read the library's list when its source changed (the folder, or the starter set). Needs
    /// no window: the assistant's asset tools call it too.
    pub(crate) fn library_load(&mut self) {
        if self.lib.dir.is_none() && !self.lib.looked {
            self.lib.dir = saved_dir();
        }
        self.lib.looked = true;
        if self.lib.starter {
            if !self.lib.starter_loaded {
                self.lib.starter_loaded = true;
                self.lib.loaded = None;
                self.lib.thumbs.clear();
                self.lib.entries = libstore::starter::entries();
                self.lib.error.clear();
            }
            return;
        }
        if std::mem::take(&mut self.lib.starter_loaded) {
            self.lib.loaded = None;
        }
        let Some(dir) = self.lib.dir.clone() else {
            self.lib.entries.clear();
            return;
        };
        if self.lib.loaded.as_ref() == Some(&dir) {
            return;
        }
        self.lib.loaded = Some(dir.clone());
        self.lib.thumbs.clear();
        match libstore::read_index(&dir) {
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

    /// An asset's .vox, from the folder or the starter set.
    fn library_bytes(&self, e: &Entry) -> Result<Vec<u8>, String> {
        if self.lib.starter {
            return libstore::starter::bytes(&e.file).map(|b| b.to_vec()).ok_or_else(|| format!("No {} in the starter set", e.file));
        }
        let dir = self.lib.dir.as_ref().ok_or("No library folder is chosen")?;
        libstore::read_asset(dir, e)
    }

    /// The library folder assets can be saved into and removed from, or why there is none.
    fn library_folder(&mut self) -> Result<PathBuf, String> {
        self.library_load();
        if self.lib.starter {
            return Err("The starter set can't be changed: choose your own library folder first (Library panel, Folder\u{2026})".into());
        }
        self.lib.dir.clone().ok_or_else(|| "No library folder is chosen: choose one first (Library panel, Folder\u{2026})".into())
    }

    pub fn library_panel(&mut self, ui: &mut egui::Ui) {
        self.library_load();
        // A drag that ended somewhere other than the view.
        if self.lib.drag.is_some() && ui.input(|i| !i.pointer.any_down() && !i.pointer.any_released()) {
            self.lib.drag = None;
        }
        let mut pick = false;
        ui.horizontal(|ui| {
            let label = if self.lib.starter { "Starter set".to_string() } else { self.lib.dir.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "No folder".into()) };
            let tip = if self.lib.starter { "The pieces that come with Magic Mirror".to_string() } else { self.lib.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default() };
            ui.label(theme::dim(label)).on_hover_text(tip);
            ui.menu_button("Folder\u{2026}", |ui| {
                if ui.button("Choose folder\u{2026}").on_hover_text("Your asset library folder. Its assets are listed in its index.json, which is made when you add the first one.").clicked() {
                    pick = true;
                    ui.close();
                }
                if self.lib.starter {
                    if let Some(name) = self.lib.dir.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()) {
                        if ui.button(format!("Back to {name}")).clicked() {
                            self.lib.starter = false;
                            ui.close();
                        }
                    }
                }
                if ui.add_enabled(!self.lib.starter, egui::Button::new("Starter set")).on_hover_text("Browse the pieces that come with Magic Mirror (tiles, roads, buildings, trees, cars). Nothing is copied into your folder, and your folder stays the one that's remembered.").clicked() {
                    self.lib.starter = true;
                    self.lib.category.clear();
                    self.lib.add = None;
                    ui.close();
                }
            });
            if !self.lib.starter && ui.small_button("Reload").on_hover_text("Read the folder's index.json again").clicked() {
                self.lib.loaded = None;
            }
        });
        if pick {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                let _ = std::fs::create_dir_all(data_dir());
                let _ = std::fs::write(data_dir().join("library-folder.txt"), d.display().to_string());
                self.lib.dir = Some(d);
                self.lib.loaded = None;
                self.lib.starter = false;
                self.lib.category.clear();
                self.lib.note.clear();
            }
        }
        if !self.lib.error.is_empty() {
            ui.label(theme::dim(&self.lib.error));
        }
        let cats: BTreeSet<String> = self.lib.entries.iter().map(|e| e.category.clone()).collect();
        if !self.lib.starter {
            self.library_add_form(ui, &cats);
        }
        if !self.lib.note.is_empty() {
            ui.label(theme::dim(&self.lib.note));
        }
        if self.lib.entries.is_empty() {
            if self.lib.error.is_empty() {
                let t = if self.lib.dir.is_none() && !self.lib.starter { "Choose the folder your assets are kept in (Folder\u{2026}). Nothing goes into it, or into a scene, unless you put it there." } else { "No assets here yet: select objects in the scene and add them." };
                ui.label(theme::dim(t));
            }
            return;
        }
        if !self.lib.category.is_empty() && !cats.contains(&self.lib.category) {
            self.lib.category.clear();
        }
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
        ui.add(egui::TextEdit::singleline(&mut self.lib.filter).id_salt("library-search").hint_text("Search").desired_width(f32::INFINITY));
        let f = self.lib.filter.to_lowercase();
        let shown: Vec<Entry> = self.lib.entries.iter().filter(|e| (self.lib.category.is_empty() || e.category == self.lib.category) && (f.is_empty() || e.name.to_lowercase().contains(&f))).cloned().collect();
        // Three to a row, filling the column (a button adds its padding round the picture).
        let cols = 3;
        let pad = ui.spacing().button_padding.x * 2.0;
        let size = ((ui.available_width() - 6.0 * (cols as f32 - 1.0)) / cols as f32 - pad - 2.0).max(32.0);
        let mut place = None;
        let mut remove = None;
        let can_remove = !self.lib.starter;
        egui::Grid::new("library-grid").spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, e) in shown.iter().enumerate() {
                let tex = self.thumb(ui.ctx(), e);
                let sense = egui::Sense::click_and_drag();
                let r = match tex {
                    Some(t) => ui.add(egui::Button::image(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size))).sense(sense)),
                    None => ui.add(egui::Button::new(RichText::new(&e.name).size(10.0)).min_size(egui::vec2(size, size)).sense(sense)),
                };
                if r.drag_started_by(egui::PointerButton::Primary) {
                    self.lib.drag = Some(e.clone());
                }
                r.context_menu(|ui| {
                    if ui.button("Put in the scene").clicked() {
                        place = Some(e.clone());
                        ui.close();
                    }
                    if can_remove {
                        // The second click, on Remove, is the confirmation.
                        ui.menu_button("Remove from library\u{2026}", |ui| {
                            ui.label(format!("Delete {} and its picture from the library folder?\nScenes that already use it keep their copies.", e.file));
                            if ui.button(format!("Remove {}", e.name)).clicked() {
                                remove = Some(e.clone());
                                ui.close();
                            }
                        });
                    }
                });
                if self.lib.drag.is_none() {
                    let tip = format!(
                        "{}\n{} · {} × {} × {}{}\nClick: put it in the scene at the camera's target\nDrag onto the view: drop it where you point{}",
                        e.name,
                        e.category,
                        e.size[0],
                        e.size[1],
                        e.size[2],
                        if e.animated { " · animated" } else { "" },
                        if can_remove { "\nRight-click: remove it from the library\u{2026}" } else { "" }
                    );
                    if r.on_hover_text(tip).clicked() {
                        place = Some(e.clone());
                    }
                }
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
        // The name of the asset being dragged, by the pointer.
        if let (Some(e), Some(p)) = (&self.lib.drag, ui.ctx().pointer_latest_pos()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("library-drag")));
            painter.text(p + egui::vec2(14.0, 14.0), egui::Align2::LEFT_TOP, &e.name, egui::FontId::proportional(12.0), theme::LIVE);
        }
        if let Some(e) = place {
            self.place_asset(&e);
        }
        if let Some(e) = remove {
            self.library_remove(&e);
        }
    }

    /// The "Add selection to library" button and, once clicked, its form: a name and a category
    /// (the library's categories offered, a new one typed).
    fn library_add_form(&mut self, ui: &mut egui::Ui, cats: &BTreeSet<String>) {
        let nodes = if self.scene.is_some() && self.editor.editing.is_none() { self.editor.objects() } else { vec![] };
        let n = nodes.len();
        let Some((mut name, mut category)) = self.lib.add.take() else {
            let r = ui.add_enabled(n > 0, egui::Button::new("Add selection to library"));
            let r = r.on_hover_text("Save the selected objects as one asset in the library folder").on_disabled_hover_text("Select one or more objects (not while editing a model's voxels) to save them as an asset");
            if r.clicked() {
                match self.library_folder() {
                    Ok(_) => {
                        self.lib.note.clear();
                        let name = self.scene.as_ref().map(|s| libstore::default_name(&s.baker.file, &nodes)).unwrap_or_default();
                        self.lib.add = Some((name, self.lib.category.clone()));
                    }
                    Err(e) => {
                        self.lib.note = e.clone();
                        self.say(e);
                    }
                }
            }
            return;
        };
        let mut keep = true;
        ui.group(|ui| {
            ui.label(if n == 1 { "Add the selected object as an asset".to_string() } else { format!("Add the {n} selected objects as one asset") });
            ui.add(egui::TextEdit::singleline(&mut name).id_salt("library-add-name").hint_text("Name").desired_width(f32::INFINITY));
            ui.add(egui::TextEdit::singleline(&mut category).id_salt("library-add-category").hint_text("Category (pick one below, or type a new one)").desired_width(f32::INFINITY));
            if !cats.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for c in cats {
                        if ui.selectable_label(&category == c, c).clicked() {
                            category = c.clone();
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                let ok = n > 0 && !name.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new("Save")).on_disabled_hover_text("It needs a name, and objects selected").clicked() {
                    let paths = self.selected_paths();
                    match self.save_asset(&paths, &name, &category) {
                        Ok(e) => {
                            keep = false;
                            self.lib.note.clear();
                            self.say(format!("Added {} to the library ({})", e.name, e.file));
                        }
                        Err(x) => {
                            self.lib.note = x.clone();
                            self.say(x);
                        }
                    }
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep {
            self.lib.add = Some((name, category));
        }
    }

    /// Save the objects at `paths` as one asset in the library folder (see
    /// `libstore::save_asset`). The scene is not changed.
    pub fn save_asset(&mut self, paths: &[Vec<i32>], name: &str, category: &str) -> Result<Entry, String> {
        let dir = self.library_folder()?;
        let s = self.scene.as_ref().ok_or("Open a scene first")?;
        // Everything edited since the scene was read goes into the asset's file.
        let changes = magic_prism::vox_write::Changes { models: self.editor.changed_models.clone(), palette: true, materials: true, layers: true, graph: true, cameras: false, render_objects: false };
        let e = libstore::save_asset(&dir, &s.bytes, &s.baker.file, changes, paths, name, category)?;
        self.lib.loaded = None;
        self.log.add("library", format!("Saved {} object(s) as asset {} ({}) in {}", paths.len(), e.id, e.file, dir.display()));
        Ok(e)
    }

    fn library_remove(&mut self, e: &Entry) {
        let done = self.library_folder().and_then(|dir| libstore::remove_asset(&dir, &e.id).map(|_| dir));
        self.lib.loaded = None;
        match done {
            Ok(dir) => {
                self.lib.note.clear();
                self.log.add("library", format!("Removed asset {} ({}) from {}", e.id, e.file, dir.display()));
                self.say(format!("Removed {} from the library", e.name));
            }
            Err(x) => {
                self.lib.note = x.clone();
                self.say(x);
            }
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureHandle> {
        if let Some(t) = self.lib.thumbs.get(&e.id) {
            return t.clone();
        }
        // Its picture from the folder; without one (and for the starter set), made from the .vox.
        let drawn = || self.library_bytes(e).ok().and_then(|b| libstore::picture_of(&b)).and_then(|p| ppm_image(&p));
        let img = if self.lib.starter {
            drawn()
        } else {
            let dir = self.lib.dir.clone()?;
            read_ppm(&dir.join(&e.file).with_extension("ppm")).or_else(drawn)
        };
        let t = img.map(|img| ctx.load_texture(format!("asset-{}", e.id), img, egui::TextureOptions::LINEAR));
        self.lib.thumbs.insert(e.id.clone(), t.clone());
        t
    }

    /// The height an asset of this size should stand on at (x, y): just above the highest voxel
    /// under the middle of its footprint (a 5 × 5 sample up to 4 voxels round the target, so a
    /// tall neighbour at the footprint's edge doesn't lift it), or the ground (fixed where the
    /// scene opened) if there's nothing there.
    fn surface_under(&self, x: i32, y: i32, size: [i64; 3]) -> i32 {
        let floor = self.model_ground() as i32;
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

    /// Put an asset into the scene at the camera's target, on whatever is there (a click in the
    /// Library panel).
    pub fn place_asset(&mut self, e: &Entry) {
        let t = self.settings.vec("cam.target", [0.0; 3]);
        let (tx, ty) = (t[0].round() as i32, t[1].round() as i32);
        let at = [tx, ty, self.surface_under(tx, ty, e.size)];
        self.place_asset_at(e, at);
    }

    /// Put an asset into the scene centred on `at`'s x and y, standing on its z (a click, or a
    /// drop on the view), and say so.
    pub fn place_asset_at(&mut self, e: &Entry, at: [i32; 3]) {
        match self.place_entry(e, at, false, 0) {
            Ok((_, note)) => self.say(note),
            Err(x) => self.say(x),
        }
    }

    /// Put an asset into the scene as one object (into the open group, or the top level),
    /// centred on `at`'s x and y and standing on its z, turned `quarters` quarter turns: one
    /// undo step, palette changes included. Returns the new object and a line saying what
    /// happened.
    pub fn place_entry(&mut self, e: &Entry, at: [i32; 3], top_level: bool, quarters: i32) -> Result<(i32, String), String> {
        if self.editor.editing.is_some() {
            return Err("Leave the model (Esc) to add an asset".into());
        }
        if self.scene.is_none() {
            return Err("Open or start a scene first".into());
        }
        let asset = self.library_bytes(e).and_then(|b| libstore::parse_asset(&b).map_err(|x| format!("Couldn't read {}: {x}", e.file)))?;
        let focus = if top_level { vec![] } else { self.editor.focus.clone() };
        // On the current layer when one has been picked (at the top level: layers.rs).
        let current = self.tl.current_layer;
        let s = self.scene.as_mut().unwrap();
        let done = crate::layers::place_on(&mut self.editor, &mut s.baker.file, &focus, &asset, &e.name, at, quarters, current)?;
        let (onto, locked) = crate::layers::onto_words(&s.baker.file, &self.editor.locked_layers, crate::layers::paste_layer(&focus, current));
        s.frames = magic_prism::scene::animation_length(&s.baker.file);
        if done.added > 0 {
            self.palette_changed();
        }
        let root = done.roots[0];
        if locked {
            // (It can't be selected on a locked layer.)
            if focus == self.editor.focus {
                self.editor.select_only(None);
            }
        } else if focus == self.editor.focus {
            self.editor.select_only(Some(root));
        }
        self.graph_changed(true);
        self.log.add("library", format!("Placed {} ({}) at {at:?}: {} palette colours added, {} matched to the nearest", e.name, e.file, done.added, done.nearest));
        let note = if done.nearest > 0 { format!("; the palette was full, so {} colour{} use the nearest one", done.nearest, if done.nearest == 1 { "" } else { "s" }) } else { String::new() };
        let then = if locked { " (the layer is locked: unlock it to move it)" } else { "" };
        Ok((root, format!("Added {}{onto}{note}{then}", e.name)))
    }
}
