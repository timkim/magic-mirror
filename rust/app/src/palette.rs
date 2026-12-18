//! The palette: several colours selected at once, MagicaVoxel's right-click menu, and the
//! colour editor (RGB or HSV, numbers as 0-255 or hex, colour codes pasted in).

use crate::app::MirrorApp;
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use magic_prism::vox::Dict;
use std::collections::BTreeSet;

/// How palette colours are ordered by Sort Palette.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SortBy {
    Hue,
    Saturation,
    Brightness,
}

#[derive(Default)]
pub struct PaletteUi {
    /// The palette colours selected (besides the brush colour, which is always one of them).
    pub sel: BTreeSet<u8>,
    /// Where Shift + click selects from.
    pub anchor: u8,
    /// Dim the colours no voxel uses (in the model being edited, else the scene).
    pub mask: bool,
    /// The colour editor's sliders: HSV instead of RGB.
    pub hsv: bool,
    /// The colour editor's numbers in hex instead of 0-255.
    pub hex: bool,
    /// The colour code field, and the colour it was filled from (refilled when that changes).
    pub code: String,
    code_for: Option<[u8; 3]>,
    /// HSV kept while dragging (so hue survives grey).
    hsv_cache: Option<([u8; 3], [u8; 3])>,
    /// A copied material ("Copy material"): None inside means diffuse.
    pub material: Option<Option<Dict>>,
    /// A drag across the palette: the cell it started on, and the selection before it.
    pub drag: Option<(u8, BTreeSet<u8>)>,
    /// The colour editor's fixed part's height (colour number to RGB/HSV sliders), as last
    /// drawn: the left column keeps room for it under the grid (palette_fit.rs).
    pub editor_fixed: Option<f32>,
}

pub fn code(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// RGB to HSV, each 0-255 (hue scaled from 0-360°).
pub fn to_hsv(c: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = c.map(|v| v as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    [(h / 360.0 * 255.0).round() as u8, (s * 255.0).round() as u8, (max * 255.0).round() as u8]
}

/// HSV (each 0-255) to RGB.
pub fn from_hsv(hsv: [u8; 3]) -> [u8; 3] {
    let h = hsv[0] as f64 / 255.0 * 360.0;
    let s = hsv[1] as f64 / 255.0;
    let v = hsv[2] as f64 / 255.0;
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|t| ((t + m) * 255.0).round() as u8)
}

/// The order Sort Palette gives `indices` (palette indices with their colours).
pub fn sorted(cols: &[(u8, [u8; 3])], by: SortBy) -> Vec<u8> {
    let mut v: Vec<(u8, [u8; 3])> = cols.to_vec();
    let key = |c: [u8; 3]| {
        let h = to_hsv(c);
        // Greys (no saturation) go last when sorting by hue.
        match by {
            SortBy::Hue => ((h[1] < 16) as u32, h[0] as u32, h[2] as u32),
            SortBy::Saturation => (0, h[1] as u32, h[2] as u32),
            SortBy::Brightness => (0, h[2] as u32, h[0] as u32),
        }
    };
    v.sort_by_key(|&(i, c)| (key(c), i));
    v.into_iter().map(|(i, _)| i).collect()
}

/// Voxel cells and their colours.
type Cells = Vec<([i32; 3], u8)>;

enum MenuAct {
    CopyCode,
    PasteCode,
    CopyColour,
    PasteColour,
    CopyMaterial,
    PasteMaterial,
    SelectAll,
    SelectInverse,
    SelectNone,
    Sort(SortBy),
    RandomVoxels,
    VoxelsByColour,
    FlagColours,
    Mask,
}

impl MirrorApp {
    /// The colours a palette action works on: the selected ones, with the brush colour.
    pub fn palette_targets(&self) -> Vec<u8> {
        let mut s = self.pal.sel.clone();
        s.insert(self.editor.color);
        s.into_iter().filter(|&i| i > 0).collect()
    }

    /// A click on palette colour `i`: Shift selects the run from the last click, Ctrl adds or
    /// takes out, a plain click selects just it. The brush takes the colour clicked.
    pub fn palette_click(&mut self, i: u8, shift: bool, ctrl: bool) {
        if shift {
            let (a, b) = (self.pal.anchor.min(i).max(1), self.pal.anchor.max(i));
            self.pal.sel.extend(a..=b);
        } else if ctrl {
            if !self.pal.sel.remove(&i) {
                self.pal.sel.insert(i);
            }
            self.pal.anchor = i;
        } else {
            self.pal.sel.clear();
            self.pal.anchor = i;
        }
        if !ctrl || self.pal.sel.contains(&i) {
            self.editor.color = i;
        }
        self.editor.seal_palette();
    }

    /// Change several palette entries as one undo step.
    pub fn set_palette_entries(&mut self, entries: Vec<(u8, [u8; 4], Option<Dict>)>) {
        let Some(s) = &mut self.scene else { return };
        let len = self.editor.undo_len();
        for (i, c, m) in entries {
            self.editor.seal_palette();
            self.editor.set_palette(&mut s.baker.file, i as usize, c, m);
        }
        self.editor.seal_palette();
        self.editor.join_since(len);
        self.palette_changed();
    }

    fn palette_menu_act(&mut self, act: MenuAct, ui: &egui::Ui) {
        let Some(s) = &self.scene else { return };
        let file = &s.baker.file;
        let targets = self.palette_targets();
        let n = targets.len();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        match act {
            MenuAct::CopyCode => {
                let c = file.palette[self.editor.color as usize];
                let t = code([c[0], c[1], c[2]]);
                ui.ctx().copy_text(t.clone());
                self.say(format!("Copied {t}"));
            }
            MenuAct::PasteCode => {
                let Some(rgb) = crate::panels::clipboard_text().as_deref().and_then(crate::clip::parse_colour) else {
                    return self.say("The clipboard holds no colour code (#rrggbb, or r, g, b)");
                };
                let e = targets.iter().map(|&i| (i, [rgb[0], rgb[1], rgb[2], file.palette[i as usize][3]], file.materials.get(&(i as i32)).cloned())).collect();
                self.set_palette_entries(e);
                self.editor.name(format!("Paste {} onto {n} colour{}", code(rgb), plural(n)));
                self.say(format!("Pasted {} onto {n} colour{}", code(rgb), plural(n)));
            }
            MenuAct::CopyColour => self.copy_colour(),
            MenuAct::PasteColour => self.paste_colour(None),
            MenuAct::CopyMaterial => {
                let i = self.editor.color;
                let m = file.materials.get(&(i as i32)).cloned();
                let kind = m.as_ref().and_then(|m| m.get("_type")).map(|t| t.trim_start_matches('_').to_string()).unwrap_or_else(|| "diffuse".into());
                self.pal.material = Some(m);
                self.say(format!("Copied colour {i}'s material ({kind}): Paste material puts it on the selected colours"));
            }
            MenuAct::PasteMaterial => {
                let Some(m) = self.pal.material.clone() else { return self.say("No material copied yet: right-click a colour, Copy material") };
                self.set_palette_entries(targets.iter().map(|&i| (i, file.palette[i as usize], m.clone())).collect());
                self.editor.name(format!("Paste material onto {n} colour{}", plural(n)));
                self.say(format!("Pasted the material onto {n} colour{} (their colours kept)", plural(n)));
            }
            MenuAct::SelectAll => {
                self.pal.sel = (1..=255).collect();
            }
            MenuAct::SelectInverse => {
                let cur = self.palette_targets();
                self.pal.sel = (1..=255u8).filter(|i| !cur.contains(i)).collect();
                if let Some(&f) = self.pal.sel.iter().next() {
                    self.editor.color = f;
                }
            }
            MenuAct::SelectNone => self.pal.sel.clear(),
            MenuAct::Sort(by) => self.sort_palette(by),
            MenuAct::RandomVoxels => {
                let Some(e) = &self.editor.editing else { return self.say("Random voxel colours works while editing a model") };
                let m = &file.models[e.model];
                let sel = &self.editor.selection;
                let mut seed = 0x9e3779b97f4a7c15u64 ^ self.editor.version;
                let cells: Vec<([i32; 3], u8)> = m
                    .voxels
                    .iter()
                    .map(|v| [v[0] as i32, v[1] as i32, v[2] as i32])
                    .filter(|p| sel.is_empty() || sel.contains(p))
                    .map(|p| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        (p, targets[(seed % n as u64) as usize])
                    })
                    .collect();
                let model = e.model;
                let count = cells.len();
                let s = self.scene.as_mut().unwrap();
                let (boxes, _) = self.editor.set_cells(&mut s.baker, model, &cells);
                self.editor.name("Random colours");
                self.upload(&boxes);
                self.say(format!("Gave {count} voxel{} random colours from the {n} selected", plural(count)));
            }
            MenuAct::VoxelsByColour => {
                let Some(e) = &self.editor.editing else { return self.say("Select voxels by colour works while editing a model") };
                let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                let cells: Vec<[i32; 3]> = file.models[e.model].voxels.iter().filter(|v| targets.contains(&v[3])).map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
                let count = cells.len();
                if shift && alt {
                    for c in &cells {
                        self.editor.selection.remove(c);
                    }
                } else if shift {
                    self.editor.selection.extend(cells);
                } else {
                    self.editor.selection = cells.into_iter().collect();
                }
                self.editor.version += 1;
                self.say(format!("{} {count} voxel{} of the selected colour{}", if shift && alt { "Deselected" } else { "Selected" }, plural(count), plural(n)));
            }
            MenuAct::FlagColours => {
                let Some(e) = &self.editor.editing else { return self.say("Flag selected voxel colours works while editing a model") };
                let sel = &self.editor.selection;
                let used: BTreeSet<u8> = file.models[e.model].voxels.iter().filter(|v| sel.is_empty() || sel.contains(&[v[0] as i32, v[1] as i32, v[2] as i32])).map(|v| v[3]).collect();
                let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                let count = used.len();
                if shift && alt {
                    self.pal.sel.retain(|c| !used.contains(c));
                } else if shift {
                    self.pal.sel.extend(used);
                } else {
                    self.pal.sel = used;
                }
                if let Some(&f) = self.pal.sel.iter().next() {
                    if !self.pal.sel.contains(&self.editor.color) {
                        self.editor.color = f;
                    }
                }
                self.say(format!("Selected the {count} colour{} the {} use", plural(count), if self.editor.selection.is_empty() { "model's voxels" } else { "selected voxels" }));
            }
            MenuAct::Mask => self.pal.mask = !self.pal.mask,
        }
    }

    /// Reorder the selected colours (all of them when fewer than two are selected) and recolour
    /// every voxel to match, so nothing changes on screen: one undo step.
    pub fn sort_palette(&mut self, by: SortBy) {
        let Some(s) = &self.scene else { return };
        let file = &s.baker.file;
        let mut slots: Vec<u8> = self.palette_targets();
        if slots.len() < 2 {
            slots = (1..=255).collect();
        }
        let cols: Vec<(u8, [u8; 3])> = slots.iter().map(|&i| (i, [file.palette[i as usize][0], file.palette[i as usize][1], file.palette[i as usize][2]])).collect();
        let order = sorted(&cols, by);
        // Slot slots[k] gets the colour that was at order[k]; voxels follow their colour.
        let mut remap = [0u8; 256];
        for (i, r) in remap.iter_mut().enumerate() {
            *r = i as u8;
        }
        let mut entries = vec![];
        for (k, &slot) in slots.iter().enumerate() {
            let from = order[k];
            remap[from as usize] = slot;
            entries.push((slot, file.palette[from as usize], file.materials.get(&(from as i32)).cloned()));
        }
        let changes: Vec<(usize, Cells)> = file
            .models
            .iter()
            .enumerate()
            .map(|(m, model)| (m, model.voxels.iter().filter(|v| remap[v[3] as usize] != v[3]).map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], remap[v[3] as usize])).collect::<Vec<_>>()))
            .filter(|(_, c)| !c.is_empty())
            .collect();
        let len = self.editor.undo_len();
        self.set_palette_entries(entries);
        let s = self.scene.as_mut().unwrap();
        let mut boxes = vec![];
        for (m, cells) in &changes {
            boxes.extend(self.editor.set_cells(&mut s.baker, *m, cells).0);
        }
        self.editor.join_since(len);
        self.editor.name("Sort colours");
        self.upload(&boxes);
        self.editor.color = remap[self.editor.color as usize];
        self.pal.sel = self.pal.sel.iter().map(|&i| remap[i as usize]).collect();
        self.log.add("palette", format!("Sorted {} colours by {by:?}; recoloured voxels in {} models", slots.len(), changes.len()));
        self.say(format!("Sorted {} colours by {}", slots.len(), format!("{by:?}").to_lowercase()));
    }

    /// The palette's right-click menu (MagicaVoxel's, plus materials).
    pub fn palette_menu(&mut self, ui: &mut egui::Ui) {
        let editing = self.editor.editing.is_some();
        let n = self.palette_targets().len();
        let mut act = None;
        let mut item = |ui: &mut egui::Ui, label: &str, tip: &str, ok: bool, a: MenuAct| {
            if ui.add_enabled(ok, egui::Button::new(label)).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                act = Some(a);
                ui.close();
            }
        };
        ui.label(RichText::new(format!("{n} colour{} selected", if n == 1 { "" } else { "s" })).color(theme::DIM).size(11.0));
        item(ui, "Copy colour code", "Copy the colour as #rrggbb", true, MenuAct::CopyCode);
        item(ui, "Paste colour code", "Paste a colour code (#rrggbb or r, g, b) onto the selected colours, keeping their materials", true, MenuAct::PasteCode);
        ui.separator();
        item(ui, "Copy material", "Just the material (type and settings), not the colour", true, MenuAct::CopyMaterial);
        item(ui, "Paste material", "Onto every selected colour, keeping their colours", self.pal.material.is_some(), MenuAct::PasteMaterial);
        item(ui, "Copy colours and materials", "The selected colours, with their materials (Ctrl+C over the palette)", true, MenuAct::CopyColour);
        item(ui, "Paste colours and materials", "One copied colour: onto every selected colour. Several: onto as many selected colours in order, or as a run from the first selected (Ctrl+V over the palette)", !self.clips.colours.is_empty(), MenuAct::PasteColour);
        ui.separator();
        item(ui, "Select all", "Every palette colour", true, MenuAct::SelectAll);
        item(ui, "Select inverse", "The colours not selected", true, MenuAct::SelectInverse);
        item(ui, "Select none", "Just the brush colour", true, MenuAct::SelectNone);
        ui.menu_button("Sort palette", |ui| {
            for (by, label) in [(SortBy::Hue, "By hue"), (SortBy::Saturation, "By saturation"), (SortBy::Brightness, "By brightness")] {
                item(ui, label, "Reorders the selected colours (all, with one selected); voxels keep their look", true, MenuAct::Sort(by));
            }
        });
        ui.separator();
        item(ui, "Random voxel colours", "The selected voxels (or all) get random colours from the selected palette colours", editing, MenuAct::RandomVoxels);
        item(ui, "Select voxels by colour", "Select the voxels with the selected colours. Shift: add, Shift+Alt: remove", editing, MenuAct::VoxelsByColour);
        item(ui, "Flag selected voxel colours", "Select the palette colours the selected voxels (or the model) use. Shift: add, Shift+Alt: remove", editing, MenuAct::FlagColours);
        let mask = if self.pal.mask { "Show unused voxel colours" } else { "Mask unused voxel colours" };
        item(ui, mask, "Dim the colours no voxel uses (in the model being edited, else the scene)", true, MenuAct::Mask);
        if let Some(a) = act {
            self.palette_menu_act(a, ui);
        }
    }

    /// The colour row of the material editor: swatch (its picker follows the RGB / HSV
    /// choice), colour code, RGB or HSV sliders.
    pub fn colour_editor(&mut self, ui: &mut egui::Ui, color: &mut [u8; 4]) -> bool {
        let mut changed = false;
        let rgb = [color[0], color[1], color[2]];
        if self.pal.code_for != Some(rgb) {
            self.pal.code = code(rgb);
            self.pal.code_for = Some(rgb);
        }
        ui.horizontal(|ui| {
            let swatch = ui.add(egui::Button::new("").fill(Color32::from_rgb(rgb[0], rgb[1], rgb[2])).min_size(egui::vec2(40.0, 22.0))).on_hover_text("Pick a colour");
            egui::Popup::menu(&swatch).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_width(240.0);
                if self.picker_2d(ui, color) {
                    changed = true;
                }
                ui.separator();
                self.mode_switch(ui);
                changed |= self.channel_rows(ui, color);
            });
            let r = ui.add(egui::TextEdit::singleline(&mut self.pal.code).desired_width(78.0).font(egui::TextStyle::Monospace)).on_hover_text("Colour code: type or paste #rrggbb (or r, g, b)");
            if r.changed() {
                if let Some(c) = crate::clip::parse_colour(&self.pal.code) {
                    color[..3].copy_from_slice(&c);
                    self.pal.code_for = Some(c);
                    changed = true;
                }
            }
            if r.lost_focus() {
                self.pal.code_for = None;
            }
        });
        self.mode_switch(ui);
        changed |= self.channel_rows(ui, color);
        changed
    }

    /// A saturation / value square and a hue bar (HSV kept across drags, so hue survives grey).
    fn picker_2d(&mut self, ui: &mut egui::Ui, color: &mut [u8; 4]) -> bool {
        let rgb = [color[0], color[1], color[2]];
        let mut hsv = match self.pal.hsv_cache {
            Some((from, h)) if from == rgb => h,
            _ => to_hsv(rgb),
        };
        let mut moved = false;
        let w = 240.0;
        // The square: x saturation, y value (top bright).
        let (rect, r) = ui.allocate_exact_size(egui::vec2(w, w), egui::Sense::click_and_drag());
        let n = 24;
        let mut mesh = egui::Mesh::default();
        for j in 0..=n {
            for i in 0..=n {
                let (sx, vy) = (i as f32 / n as f32, j as f32 / n as f32);
                let c = from_hsv([hsv[0], (sx * 255.0) as u8, ((1.0 - vy) * 255.0) as u8]);
                mesh.colored_vertex(rect.min + egui::vec2(sx * w, vy * w), Color32::from_rgb(c[0], c[1], c[2]));
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = (j * (n + 1) + i) as u32;
                mesh.add_triangle(a, a + 1, a + n as u32 + 1);
                mesh.add_triangle(a + 1, a + n as u32 + 2, a + n as u32 + 1);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        if let Some(p) = r.interact_pointer_pos().filter(|_| r.dragged() || r.clicked()) {
            hsv[1] = (((p.x - rect.left()) / w).clamp(0.0, 1.0) * 255.0).round() as u8;
            hsv[2] = ((1.0 - (p.y - rect.top()) / w).clamp(0.0, 1.0) * 255.0).round() as u8;
            moved = true;
        }
        let dot = rect.min + egui::vec2(hsv[1] as f32 / 255.0 * w, (1.0 - hsv[2] as f32 / 255.0) * w);
        ui.painter().circle_stroke(dot, 6.0, egui::Stroke::new(2.0, Color32::WHITE));
        // The hue bar.
        let (bar, r) = ui.allocate_exact_size(egui::vec2(w, 16.0), egui::Sense::click_and_drag());
        let mut mesh = egui::Mesh::default();
        for i in 0..=36 {
            let t = i as f32 / 36.0;
            let c = from_hsv([(t * 255.0) as u8, 255, 255]);
            let c = Color32::from_rgb(c[0], c[1], c[2]);
            mesh.colored_vertex(egui::pos2(bar.left() + t * w, bar.top()), c);
            mesh.colored_vertex(egui::pos2(bar.left() + t * w, bar.bottom()), c);
            if i > 0 {
                let k = (i * 2) as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k + 1, k);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        if let Some(p) = r.interact_pointer_pos().filter(|_| r.dragged() || r.clicked()) {
            hsv[0] = (((p.x - bar.left()) / w).clamp(0.0, 1.0) * 255.0).round() as u8;
            moved = true;
        }
        let x = bar.left() + hsv[0] as f32 / 255.0 * w;
        ui.painter().rect_stroke(egui::Rect::from_center_size(egui::pos2(x, bar.center().y), egui::vec2(5.0, 18.0)), 1.0, egui::Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Middle);
        if moved {
            let out = from_hsv(hsv);
            self.pal.hsv_cache = Some((out, hsv));
            color[..3].copy_from_slice(&out);
        }
        moved
    }

    fn mode_switch(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (hsv, name) in [(false, "RGB"), (true, "HSV")] {
                if ui.selectable_label(self.pal.hsv == hsv, name).clicked() {
                    self.pal.hsv = hsv;
                }
            }
        });
    }

    /// R, G, B or H, S, V sliders, each with its number (0-255 or hex: click to switch).
    fn channel_rows(&mut self, ui: &mut egui::Ui, color: &mut [u8; 4]) -> bool {
        let rgb = [color[0], color[1], color[2]];
        let mut vals = if self.pal.hsv {
            match self.pal.hsv_cache {
                Some((from, h)) if from == rgb => h,
                _ => to_hsv(rgb),
            }
        } else {
            rgb
        };
        let names = if self.pal.hsv { ["H", "S", "V"] } else { ["R", "G", "B"] };
        let mut moved = false;
        for (k, name) in names.iter().enumerate() {
            let mut v = vals[k] as i32;
            let (changed, clicked) = channel_row(ui, name, &mut v, self.pal.hex);
            if changed {
                vals[k] = v as u8;
                moved = true;
            }
            if clicked {
                self.pal.hex = !self.pal.hex;
            }
        }
        if moved {
            let out = if self.pal.hsv { from_hsv(vals) } else { vals };
            if self.pal.hsv {
                self.pal.hsv_cache = Some((out, vals));
            }
            color[..3].copy_from_slice(&out);
        }
        moved
    }
}

/// One R, G, B or H, S, V row: its letter, a slider and the number (0-255, or hex if `hex`;
/// click it to switch), each in a fixed place inside the column's width (column_fit.rs), so no
/// number can widen it.
/// Returns (the slider moved, the number was clicked).
pub fn channel_row(ui: &mut egui::Ui, name: &str, v: &mut i32, hex: bool) -> (bool, bool) {
    let label_w = crate::column_fit::label_width(ui, ["R", "G", "B", "H", "S", "V"]);
    let value_w = crate::column_fit::text_width(ui, "255", egui::TextStyle::Monospace).ceil();
    let r = crate::column_fit::row(ui, ui.spacing().interact_size.y, label_w, value_w);
    crate::column_fit::put(ui, r.label, |ui| ui.label(theme::dim(name)));
    let moved = crate::column_fit::put(ui, r.control, |ui| {
        ui.spacing_mut().slider_width = r.control.width();
        ui.add(egui::Slider::new(v, 0..=255).show_value(false))
    })
    .changed();
    let text = if hex { format!("{:02x}", *v) } else { format!("{}", *v) };
    let clicked = crate::column_fit::put(ui, r.value, |ui| ui.add(egui::Label::new(RichText::new(text).monospace().color(Color32::from_gray(220))).sense(egui::Sense::click())))
        .on_hover_text("Click: show the numbers as 0-255 or hex")
        .clicked();
    (moved, clicked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for c in [[255, 0, 0], [12, 200, 99], [128, 128, 128], [0, 0, 0], [255, 255, 255], [250, 120, 5]] {
            let back = from_hsv(to_hsv(c));
            for i in 0..3 {
                assert!((back[i] as i32 - c[i] as i32).abs() <= 3, "{c:?} -> {:?} -> {back:?}", to_hsv(c));
            }
        }
    }

    #[test]
    fn sort_by_hue_puts_greys_last() {
        let cols = [(1, [128, 128, 128]), (2, [0, 0, 255]), (3, [255, 0, 0]), (4, [0, 255, 0])];
        assert_eq!(sorted(&cols, SortBy::Hue), vec![3, 4, 2, 1]);
    }
}
