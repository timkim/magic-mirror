//! The columns and bars around the viewport.

use crate::app::{MirrorApp, View};
use crate::edit::Tool;
use crate::farm::JobScene;
use crate::icons;
use crate::outliner;
use crate::schema::{self, Changed};
use crate::theme;
use eframe::egui::{self, RichText, Sense};
use serde_json::json;
use std::time::Instant;

/// A square icon button; `on` draws it pressed.
pub fn icon(ui: &mut egui::Ui, glyph: &str, tip: &str, on: bool) -> egui::Response {
    let text = RichText::new(glyph).size(16.0).color(if on { theme::WELL } else { theme::INK });
    let mut b = egui::Button::new(text).min_size(egui::vec2(30.0, 28.0));
    if on {
        b = b.fill(theme::LIVE);
    }
    ui.add(b).on_hover_text(tip)
}

/// One button of a `button_rows` grid: label (an icon glyph or a short word), tip, enabled, on.
pub struct Btn {
    pub label: String,
    pub tip: String,
    pub ok: bool,
    pub on: bool,
}

pub fn btn(label: impl Into<String>, tip: impl Into<String>) -> Btn {
    Btn { label: label.into(), tip: tip.into(), ok: true, on: false }
}

impl Btn {
    pub fn ok(mut self, ok: bool) -> Self {
        self.ok = ok;
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
}

/// The tool column's buttons: three to a row, each a third of the column wide. Returns the
/// index of the one clicked.
pub fn button_rows(ui: &mut egui::Ui, items: Vec<Btn>) -> Option<usize> {
    let gap = ui.spacing().item_spacing.x;
    let w = ((ui.available_width() - 2.0 * gap) / 3.0).floor().max(24.0);
    let mut clicked = None;
    for (r, row) in items.chunks(3).enumerate() {
        ui.horizontal(|ui| {
            for (i, b) in row.iter().enumerate() {
                let icon = !b.label.is_ascii();
                let text = RichText::new(&b.label).size(if icon { 16.0 } else { 12.5 }).color(if b.on { theme::WELL } else { theme::INK });
                let mut button = egui::Button::new(text).min_size(egui::vec2(w, 28.0));
                if b.on {
                    button = button.fill(theme::LIVE);
                }
                if ui.add_enabled(b.ok, button).on_hover_text(&b.tip).clicked() {
                    clicked = Some(r * 3 + i);
                }
            }
        });
    }
    clicked
}

/// Gap between the buttons of a `button_row`, and the padding inside each.
const ROW_GAP: f32 = 3.0;
const ROW_PAD: f32 = 1.0;

/// For `n` buttons side by side in `available` points: each one's width and its icon's size.
/// The icon is made smaller when the column is narrow, so the row never needs a second line.
pub fn row_fit(available: f32, n: usize) -> (f32, f32) {
    let n = n.max(1) as f32;
    let w = ((available - (n - 1.0) * ROW_GAP) / n).floor().max(14.0);
    let icon = (w - 2.0 * ROW_PAD - 2.0).clamp(11.0, 16.0);
    (w, icon)
}

/// Buttons that belong together as one choice, all on one row however narrow the column is
/// (the Region tool's four kinds). Returns the index of the one clicked.
pub fn button_row(ui: &mut egui::Ui, items: Vec<Btn>) -> Option<usize> {
    let (w, icon_size) = row_fit(ui.available_width(), items.len());
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_GAP;
        ui.spacing_mut().button_padding.x = ROW_PAD;
        for (i, b) in items.iter().enumerate() {
            let icon = !b.label.is_ascii();
            let text = RichText::new(&b.label).size(if icon { icon_size } else { 12.5 }).color(if b.on { theme::WELL } else { theme::INK });
            let mut button = egui::Button::new(text).min_size(egui::vec2(w, 28.0));
            if b.on {
                button = button.fill(theme::LIVE);
            }
            if ui.add_enabled(b.ok, button).on_hover_text(&b.tip).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

#[cfg(test)]
mod row_tests {
    use super::*;

    #[test]
    fn four_buttons_fit_one_row_of_the_tool_column() {
        // From narrower than the column ever is (about 90 points of content at its narrowest)
        // to its widest.
        for available in [70.0f32, 90.0, 124.0, 140.0, 300.0] {
            let (w, icon) = row_fit(available, 4);
            // The row is no wider than the column...
            assert!(4.0 * w + 3.0 * ROW_GAP <= available, "{available}: {w}");
            // ...and no button has to grow past its share to hold its icon.
            assert!(icon + 2.0 * ROW_PAD <= w, "{available}: icon {icon} in {w}");
            assert!((11.0..=16.0).contains(&icon));
        }
        // Full-size icons once there is room, as in the other rows.
        assert_eq!(row_fit(140.0, 4).1, 16.0);
        assert!(row_fit(90.0, 4).1 >= 14.0);
    }
}

/// The brush size, fitted to the narrow tool column.
fn size_slider(ui: &mut egui::Ui, size: &mut i32) {
    ui.spacing_mut().slider_width = (ui.available_width() - 52.0).max(40.0);
    ui.add(egui::Slider::new(size, 1..=64).update_while_editing(false)).on_hover_text("Brush size: how many voxels across (- and +)");
}

fn section(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    // Open as it was left last time (folds.rs), else as `open` says.
    crate::folds::show(ui, title, egui::CollapsingHeader::new(RichText::new(title).text_style(egui::TextStyle::Heading)), open, body);
}

impl MirrorApp {
    fn apply(&mut self, c: Changed) {
        if c.render {
            self.changed();
        }
        if c.image {
            self.image_dirty = true;
        }
    }

    pub fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("Magic Mirror").text_style(egui::TextStyle::Heading));
            ui.add_space(10.0);
            if icon(ui, icons::FILE, "New scene: one solid model to build in (Ctrl+N)", false).clicked() {
                self.new_scene();
            }
            if icon(ui, icons::FOLDER_OPEN, "Open a .vox (Ctrl+O). You can also drop one on the window.", false).clicked() {
                self.pick_file();
            }
            self.recent_menu(ui);
            let has = self.scene.is_some();
            let over = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
            let save_tip = if self.untitled { "Save this new scene as a file (Ctrl+S)".to_string() } else { format!("Save over {over} (Ctrl+S)") };
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::FLOPPY_DISK).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(save_tip).clicked() {
                self.save(false);
            }
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::FILE_PLUS).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Save as a new file\u{2026} (Ctrl+Shift+S). Magic Mirror then works on the new file; the original is left as it was.").clicked() {
                self.save(true);
            }
            if let Some(s) = &self.scene {
                let name = if self.unsaved() { format!("{} •", s.name) } else { s.name.clone() };
                ui.label(theme::dim(name)).on_hover_text(if self.untitled { "A new scene, not saved yet".to_string() } else { s.path.display().to_string() });
            }
            ui.add_space(16.0);
            ui.selectable_value(&mut self.view, View::Model, "Model").on_hover_text("Look around, select and edit (1)");
            ui.selectable_value(&mut self.view, View::Render, "Render").on_hover_text("The path tracer, through the camera (2). Only the camera moves here.");
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            self.view_toolbar(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Fold buttons, right to left.
                let f = &mut self.folded;
                for (flag, glyph, tip) in [
                    (&mut f.right, icons::SIDEBAR_SIMPLE, "Show or hide the right column"),
                    (&mut f.history, icons::CLOCK_COUNTER_CLOCKWISE, "Show or hide the History (what you and Claude did, step by step)"),
                    (&mut f.rail, icons::CAMERA, "Show or hide the camera rail"),
                    (&mut f.timeline, icons::FILM_STRIP, "Show or hide the timeline"),
                    (&mut f.tools, icons::WRENCH, "Show or hide the tools"),
                    (&mut f.left, icons::PALETTE, "Show or hide the palette column"),
                ] {
                    if icon(ui, glyph, tip, !*flag).clicked() {
                        *flag = !*flag;
                    }
                }
            });
        });
    }

    /// The files opened or saved lately, as a small menu next to Open.
    fn recent_menu(&mut self, ui: &mut egui::Ui) {
        let mut pick = None;
        ui.menu_button(RichText::new(icons::CLOCK_COUNTER_CLOCKWISE).size(16.0), |ui| {
            ui.set_min_width(220.0);
            let files = self.recent_files();
            if files.is_empty() {
                ui.label(theme::dim("No recent files yet"));
            }
            for (name, path) in files {
                if ui.button(name).on_hover_text(&path).clicked() {
                    pick = Some(path);
                    ui.close();
                }
            }
            self.reload_pref_ui(ui);
        })
        .response
        .on_hover_text("Recent files");
        if let Some(p) = pick {
            self.open_recent(&p);
        }
    }

    pub fn timeline(&mut self, ui: &mut egui::Ui) {
        let end = self.timeline_end();
        // The last frame: one before the length (frames.rs); nothing plays, scrubs or steps past it.
        let last = crate::frames::last_frame(end);
        if self.time > last {
            // (The length got shorter, or the keys it came from went.)
            self.set_time(last);
        }
        ui.horizontal(|ui| {
            if icon(ui, icons::SKIP_BACK, "First frame", false).clicked() {
                self.set_time(0);
            }
            if icon(ui, icons::CARET_LEFT, "Previous frame (,)", false).clicked() {
                self.set_time(self.time - 1);
            }
            let play = if self.playing { icons::PAUSE } else { icons::PLAY };
            if icon(ui, play, "Play or pause (Space)", self.playing).clicked() && last > 0 {
                self.playing = !self.playing;
                self.play_clock = Instant::now();
            }
            if icon(ui, icons::CARET_RIGHT, "Next frame (.)", false).clicked() {
                self.set_time(self.time + 1);
            }
            if icon(ui, icons::SKIP_FORWARD, &format!("Last frame ({last})"), false).clicked() {
                self.set_time(last);
            }
            // Current frame / last frame, then the length in frames, and the playback settings,
            // as their own group.
            ui.add_space(16.0);
            let mut t = self.time;
            if ui.add(egui::DragValue::new(&mut t).range(0..=last).speed(0.25)).on_hover_text(format!("Current frame: 0 to {last}, the last frame (one before the length)")).changed() {
                self.set_time(t);
            }
            ui.label(theme::dim(format!("/ {last}"))).on_hover_text("The last frame: playback, scrubbing and rendering stop here");
            ui.add_space(8.0);
            // (A scene with no animation has length 0: shown as 1, and not saved as a change.)
            let mut e = end.max(1);
            let unit = if e == 1 { " frame" } else { " frames" };
            let tip = if e == 1 {
                "Length of the animation in frames, for playback and rendering. Frames count from 0, so a length of 1 is frame 0 only (a still)".to_string()
            } else {
                format!("Length of the animation in frames, for playback and rendering. Frames count from 0, so {e} frames are 0 to {}. A key at frame {e} (as in a loop that repeats frame 0 there) stays on the timeline and shapes the motion up to frame {}, but the playhead doesn't go there and it isn't rendered: to see or render it, make the length {}", e - 1, e - 1, e + 1)
            };
            if ui.add(egui::DragValue::new(&mut e).range(1..=100_000).speed(0.25).suffix(unit)).on_hover_text(tip).changed() && e != end.max(1) {
                self.settings.set("anim.end", json!(e));
                self.keys_dirty = true;
                if self.time > crate::frames::last_frame(e) {
                    self.set_time(crate::frames::last_frame(e));
                }
            }
            ui.menu_button(RichText::new(icons::DOTS_THREE).size(16.0), |ui| {
                ui.set_min_width(260.0);
                let c = schema::show(ui, &mut self.settings, &schema::ANIMATION);
                self.apply(c);
            })
            .response
            .on_hover_text("Playback settings");

            // Editing keys, on the right: + and − (as in MagicaVoxel) for the selected objects,
            // or the camera when its row is selected; then cut, copy and paste of selected keys.
            let objs = self.editor.objects();
            // Selecting an object anywhere hands + and − back to the objects.
            if !objs.is_empty() {
                self.tl.camera_selected = false;
            }
            // With no object selected they key the camera (selecting the Camera row isn't needed).
            // While editing a model they key its voxels (MagicaVoxel's model frames).
            let voxels = self.editor.editing.as_ref().map(|e| e.node);
            // A selected light (with no object selected) takes + and −: all its properties.
            let light_list = magic_prism::lights::from_settings(&self.settings);
            let light = self.light_sel.filter(|&i| voxels.is_none() && objs.is_empty() && i < light_list.len());
            let cam = voxels.is_none() && light.is_none() && (self.tl.camera_selected || objs.is_empty());
            let keyed = match &self.scene {
                _ if light.is_some() => light_list[light.unwrap()].key_frames().contains(&self.time),
                Some(s) if voxels.is_some() => crate::objects::voxel_keys(&s.baker.file, voxels.unwrap()).contains(&self.time),
                _ if cam => self.camera_keys().iter().any(|k| k["frame"].as_f64() == Some(self.time as f64)),
                Some(s) => objs.iter().any(|&n| crate::objects::key_frames(&s.baker.file, n).contains(&self.time)),
                None => false,
            };
            let can = self.scene.is_some() && (cam || light.is_some() || !objs.is_empty()) && !(light.is_some() && self.lights_locked);
            let what = if let Some(i) = light { format!("every property of {}", light_list[i].name) } else if voxels.is_some() { "the model's voxels".to_string() } else if cam { "the camera".to_string() } else if objs.len() == 1 { "the selected object".to_string() } else { format!("the {} selected objects", objs.len()) };
            let tip = if !can { "Open a scene to key the camera or objects".to_string() } else if keyed { format!("Update the key of {what} at this frame") } else { format!("Key {what} at this frame") };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right to left: paste, copy, cut, then −, +.
                use crate::clip::{Area, Cmd};
                let sel = !self.tl.keys.is_empty();
                let copied = !self.tl.clip.is_empty();
                if ui.add_enabled_ui(copied, |ui| icon(ui, icons::CLIPBOARD, "Paste the copied keys at the current frame (Ctrl+V over the timeline)", false)).inner.clicked() {
                    // (Keys only: Ctrl+V over the timeline may paste objects, clip.rs.)
                    self.paste_keys();
                }
                if ui.add_enabled_ui(sel, |ui| icon(ui, icons::COPY, "Copy the selected keys (Ctrl+C over the timeline)", false)).inner.clicked() {
                    self.clipboard(Area::Timeline, Cmd::Copy, None);
                }
                if ui.add_enabled_ui(sel, |ui| icon(ui, icons::SCISSORS, "Cut the selected keys (Ctrl+X over the timeline)", false)).inner.clicked() {
                    self.clipboard(Area::Timeline, Cmd::Cut, None);
                }
                ui.add_space(10.0);
                if ui.add_enabled(can && keyed, egui::Button::new(RichText::new(icons::MINUS).size(15.0)).min_size(egui::vec2(28.0, 28.0))).on_hover_text(format!("Remove the key of {what} at this frame")).clicked() {
                    if let Some(i) = light {
                        let mut ls = light_list.clone();
                        let props = ls[i].props();
                        for p in props {
                            if ls[i].has_key(p, self.time) {
                                ls[i].remove_key(p, self.time);
                            }
                        }
                        self.set_lights(&ls);
                        self.editor.name(format!("Delete light keys at frame {}", self.time));
                    } else if voxels.is_some() {
                        self.voxel_key(false);
                    } else if cam {
                        self.delete_camera_key();
                    } else {
                        self.log.add("key", format!("Removed the keys of objects {objs:?} at frame {}", self.time));
                        self.edit_keys(|file, t| objs.iter().for_each(|&n| crate::objects::delete_key(file, n, t)));
                        self.editor.name(format!("Delete keys at frame {}", self.time));
                    }
                }
                if ui.add_enabled(can, egui::Button::new(RichText::new(icons::PLUS).size(15.0)).min_size(egui::vec2(28.0, 28.0))).on_hover_text(tip).clicked() {
                    if let Some(i) = light {
                        let mut ls = light_list.clone();
                        let now = ls[i].at(self.time as f64);
                        for p in now.props() {
                            ls[i].put_key(p, self.time, now.get(p));
                        }
                        let name = ls[i].name.clone();
                        self.set_lights(&ls);
                        self.editor.name(format!("Key {name} at frame {}", self.time));
                        self.tl.open.insert(crate::timeline::RowKey::Lights);
                        self.tl.open.insert(crate::timeline::RowKey::Light(i));
                        self.say(format!("Keyed every property of {name} at frame {}", self.time));
                    } else if voxels.is_some() {
                        self.voxel_key(true);
                    } else if cam {
                        self.key_camera();
                    } else {
                        self.log.add("key", format!("Keyed objects {objs:?} at frame {}", self.time));
                        self.edit_keys(|file, t| objs.iter().for_each(|&n| crate::objects::add_key(file, n, t)));
                        let names: Vec<String> = self.scene.as_ref().map(|s| objs.iter().map(|&n| crate::edit::name_of(&s.baker.file, n)).collect()).unwrap_or_default();
                        let what = if names.len() <= 3 { names.join(", ") } else { format!("{} objects", names.len()) };
                        self.editor.name(format!("Key {what} at frame {}", self.time));
                        self.say(format!("Keyed {what} at frame {}", self.time));
                    }
                }
            });
        });
    }

    /// The first column, like MagicaVoxel's: the palette, as big as the space allows, with the
    /// selected colour's material under it. The grid keeps one size whichever colour is
    /// selected (palette_fit.rs): the room under it is the tallest editor's.
    pub fn left_column(&mut self, ui: &mut egui::Ui) {
        self.clips.hover(ui, crate::clip::Area::Palette);
        if self.scene.is_none() {
            ui.label(theme::dim("Open a scene to see its palette"));
            return;
        }
        self.palettes_button(ui);
        let fit = crate::palette_fit::fit_in(ui, self.pal.editor_fixed.unwrap_or_else(|| crate::palette_fit::fixed_estimate(ui)));
        self.palette(ui, &fit);
        // Its rows lay themselves out in the column's width (column_fit.rs).
        crate::palette_fit::editor_area(ui, &fit, |ui| self.material_editor(ui));
    }

    /// The Image section's colour grade: the loaded table's name, with Load and Clear. True if it
    /// changed.
    fn grade_row(&mut self, ui: &mut egui::Ui) -> bool {
        let name = magic_prism::lut::Lut::name_in(&self.settings.string("post.lut", ""));
        let mut changed = false;
        ui.label(theme::dim("Colour grade (LUT)")).on_hover_text("Changes all the colours by a table from a 3D .cube file, as colour grading programs export. Kept in the scene, so the farm has it too");
        ui.horizontal(|ui| {
            if ui.button("Load…").on_hover_text("Open a .cube file").clicked() {
                changed = self.load_grade();
            }
            if ui.add_enabled(name.is_some(), egui::Button::new("Clear")).clicked() {
                self.settings.set("post.lut", json!(""));
                changed = true;
            }
            ui.add(egui::Label::new(theme::dim(name.as_deref().unwrap_or("none"))).truncate());
        });
        changed
    }

    /// Ask for a .cube file and put its table in the scene's settings.
    fn load_grade(&mut self) -> bool {
        let Some(path) = self.prefs.dialog("lut").add_filter("Colour grade", &["cube"]).pick_file() else { return false };
        self.prefs.used("lut", &path);
        match magic_prism::lut::read_cube(&path) {
            Ok((lut, note)) => {
                self.settings.set("post.lut", json!(lut.to_setting()));
                self.say(format!("Colour grade: {}{}", lut.name, note.map(|n| format!(" ({n})")).unwrap_or_default()));
                true
            }
            Err(e) => {
                self.say(format!("Couldn't load {}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
                false
            }
        }
    }

    /// Light and sampling settings (the second column, in the Render view).
    fn settings_sections(&mut self, ui: &mut egui::Ui) {
        let mut c = Changed::default();
        section(ui, "Sun", true, |ui| c |= schema::show(ui, &mut self.settings, &schema::SUN));
        section(ui, "Sky", true, |ui| {
            c |= schema::show(ui, &mut self.settings, &schema::SKY);
            if self.settings.string("sky.mode", "uniform") == "hdr" {
                ui.horizontal(|ui| {
                    if ui.button("Open HDR…").clicked() {
                        self.open_hdr();
                    }
                    let name = self.hdr.as_ref().map(|h| h.0.clone()).unwrap_or_else(|| "none (atmosphere until one is open)".into());
                    ui.label(theme::dim(name));
                });
            }
        });
        section(ui, "Ground and fog", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::GROUND));
        section(ui, "Shape", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::SHAPE));
        section(ui, "Style", false, |ui| {
            for g in [&schema::GRID, &schema::OUTLINE, &schema::TOON, &schema::PIXEL] {
                c |= schema::show(ui, &mut self.settings, g);
            }
        });
        section(ui, "Sampling", false, |ui| {
            ui.label(theme::dim("Bounce"));
            c |= schema::show(ui, &mut self.settings, &schema::BOUNCE);
            ui.label(theme::dim("Sample"));
            c |= schema::show(ui, &mut self.settings, &schema::SAMPLE);
        });
        section(ui, "Image", false, |ui| {
            c |= schema::show(ui, &mut self.settings, &schema::POST);
            c.image |= self.grade_row(ui);
            c |= schema::show(ui, &mut self.settings, &schema::GRADE);
        });
        self.apply(c);
        let last_frame = self.timeline_end();
        section(ui, "Render farm", false, |ui| {
            let scene = self.scene.as_ref().map(|sc| JobScene {
                name: &sc.name,
                vox: &sc.bytes,
                settings: &self.settings,
                last_frame,
                hdr: self.hdr.as_ref().filter(|_| self.settings.string("sky.mode", "uniform") == "hdr").map(|h| h.1.as_slice()),
            });
            if self.unsaved() {
                ui.label(theme::dim("The farm renders the file as last saved."));
            }
            if self.making_of.on {
                ui.label(theme::dim("The farm renders the animation without the making-of intro (Output: Render the intro only)."));
            }
            self.farm.ui(ui, scene);
        });
    }

    fn palette(&mut self, ui: &mut egui::Ui, fit: &crate::palette_fit::Fit) {
        let Some(scene) = &mut self.scene else {
            ui.label(theme::dim("Open a scene to see its palette"));
            return;
        };
        let file = &mut scene.baker.file;
        let used: std::collections::HashSet<u8> = match &self.editor.editing {
            Some(e) if self.pal.mask => file.models[e.model].voxels.iter().map(|v| v[3]).collect(),
            _ => crate::palette_presets::used_colours(file),
        };
        // Its place and cell size (palette_fit.rs): the same whichever colour is selected.
        let (cols, rows, size) = (fit.cols, fit.rows, fit.size);
        let (rect, response) = (fit.grid, ui.allocate_rect(fit.grid, Sense::click_and_drag()));
        let painter = ui.painter_at(rect);
        let mut picked = None;
        let cell_at = |p: egui::Pos2| -> Option<usize> {
            // Rows count up from the bottom, as in MagicaVoxel (colour 1 bottom-left).
            let (x, y) = (((p.x - rect.left()) / size).floor(), ((p.y - rect.top()) / size).floor());
            if x < 0.0 || y < 0.0 || x as usize >= cols || y as usize >= rows {
                return None;
            }
            let k = (rows - 1 - y as usize) * cols + x as usize;
            (k < 255).then_some(k + 1)
        };
        // The swatches, then the colour under the pointer and the brush colour marked on top
        // (swatches.rs); the brush ring may reach a little past the grid, into the margin.
        let over = ui.painter().with_clip_rect(rect.expand(crate::swatches::lift(size) + 4.0).intersect(ui.clip_rect()));
        let hover = response.hover_pos().and_then(cell_at).map(|i| i as u8);
        let look = crate::swatches::Look { palette: &file.palette, materials: &file.materials, used: &used, mask: self.pal.mask, brush: self.editor.color, sel: &self.pal.sel, hover };
        crate::swatches::draw(&painter, &over, &crate::swatches::Grid { rect, cols, rows, size }, &look);
        // Click picks a colour (Shift: a run, Ctrl: add or take out); right click opens the menu
        // (on a colour not selected, it picks it first).
        let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        if response.clicked() {
            picked = response.interact_pointer_pos().and_then(cell_at).map(|i| (i as u8, shift, ctrl));
        }
        if response.secondary_clicked() {
            if let Some(i) = response.interact_pointer_pos().and_then(cell_at).map(|i| i as u8) {
                if !self.palette_targets().contains(&i) {
                    picked = Some((i, false, false));
                }
            }
        }
        if let Some((i, shift, ctrl)) = picked {
            self.palette_click(i, shift, ctrl);
        }
        // Drag a box across the palette to select the colours in it (Shift or Ctrl: add to the
        // selection). The brush takes the colour the drag started on.
        let grid_of = |i: u8| (((i - 1) as usize) % cols, ((i - 1) as usize) / cols);
        if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(i) = ui.input(|i| i.pointer.press_origin()).and_then(cell_at).map(|i| i as u8) {
                let base = if shift || ctrl { self.palette_targets().into_iter().collect() } else { Default::default() };
                self.pal.drag = Some((i, base));
                self.editor.color = i;
                self.pal.anchor = i;
                self.editor.seal_palette();
            }
        }
        if let (Some((start, base)), Some(p)) = (self.pal.drag.clone(), response.interact_pointer_pos()) {
            let clamped = egui::pos2(p.x.clamp(rect.left(), rect.right() - 1.0), p.y.clamp(rect.top(), rect.bottom() - 1.0));
            if let Some(end) = cell_at(clamped).map(|i| i as u8) {
                let (a, b) = (grid_of(start), grid_of(end));
                let (c0, c1, r0, r1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
                let mut sel = base;
                for r in r0..=r1 {
                    for c in c0..=c1 {
                        let k = r * cols + c;
                        if k < 255 {
                            sel.insert(k as u8 + 1);
                        }
                    }
                }
                self.pal.sel = sel;
                let box_rect = egui::Rect::from_min_max(rect.min + egui::vec2(c0 as f32 * size, (rows - 1 - r1) as f32 * size), rect.min + egui::vec2((c1 + 1) as f32 * size, (rows - r0) as f32 * size));
                ui.painter().rect_stroke(box_rect, 1.0, egui::Stroke::new(1.5, theme::INK), egui::StrokeKind::Outside);
            }
        }
        if response.drag_stopped() {
            self.pal.drag = None;
        }
        let response = match response.hover_pos().and_then(cell_at) {
            Some(i) => response.on_hover_text(format!("Colour {i}{}. Shift/Ctrl + click: select several; right-click: menu", if used.contains(&(i as u8)) { "" } else { " (unused)" })),
            None => response,
        };
        response.context_menu(|ui| self.palette_menu(ui));
    }

    /// The selected palette colour: its RGB and material (the second column).
    fn material_editor(&mut self, ui: &mut egui::Ui) {
        if self.scene.is_none() {
            ui.label(theme::dim("Open a scene to edit its colours"));
            return;
        }
        let i = self.editor.color as usize;
        let (mut color, mut mat) = {
            let file = &self.scene.as_ref().unwrap().baker.file;
            (file.palette[i], file.materials.get(&(i as i32)).cloned().unwrap_or_default())
        };
        let n = self.palette_targets().len();
        let top = ui.cursor().top();
        // One line (the full text on hover), so this part is the same height for every colour.
        ui.add(egui::Label::new(theme::dim(if n > 1 { format!("Colour {i} ({n} selected: the menu's paste and sort act on all)") } else { format!("Colour {i}") })).truncate());
        let mut changed = self.colour_editor(ui, &mut color);
        ui.add_space(4.0);
        // How tall this part is, so the column keeps room for it and the longest material.
        self.pal.editor_fixed = Some(ui.cursor().top() - top);
        let (c, done) = crate::palette_fit::material_grid(ui, &mut mat);
        changed |= c;
        if changed {
            let material = if mat.get("_type").is_none_or(|t| t == "_diffuse") && mat.len() <= 1 { None } else { Some(mat) };
            self.editor.set_palette(&mut self.scene.as_mut().unwrap().baker.file, i, color, material);
            self.palette_changed();
        }
        if done {
            self.editor.seal_palette();
        }
    }

    /// The second column, like MagicaVoxel's: in the Model view the object and voxel tools, in
    /// the Render view the light settings. (Layers are on the timeline.)
    pub fn tool_column(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().button_padding = egui::vec2(4.0, 4.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.view == crate::app::View::Render {
                self.settings_sections(ui);
            } else {
                self.edit_tools(ui);
            }
        });
    }

    fn edit_tools(&mut self, ui: &mut egui::Ui) {
        let editing = self.editor.editing.is_some();
        if !editing {
            ui.label(RichText::new("Objects").text_style(egui::TextStyle::Heading));
            let has = self.scene.is_some();
            let sel = self.editor.selected.is_some();
            let mut enter = false;
            let group = self.editor.objects().iter().any(|&n| self.scene.as_ref().is_some_and(|s| crate::edit::is_group(&s.baker.file, n)));
            let hidden = self.editor.selected.zip(self.scene.as_ref()).is_some_and(|(n, s)| crate::objects::is_hidden(&s.baker.file, n));
            match button_rows(
                ui,
                vec![
                    btn(icons::PLUS, "New model: an empty one (size below) standing on the ground where the middle of the view looks, beside anything already there; it opens for editing so you can draw straight away").ok(has),
                    btn(icons::PENCIL_SIMPLE, "Edit the selected model's voxels, or open the selected group (double-click)").ok(sel),
                    btn(icons::CARDS, "Duplicate (Ctrl+D)").ok(sel),
                    btn(icons::FOLDER_PLUS, "Group the selected objects (Ctrl+G)").ok(sel),
                    btn(icons::FOLDER_MINUS, "Ungroup: take the objects out of the selected group (Ctrl+Shift+G)").ok(group),
                    btn(if hidden { icons::EYE_SLASH } else { icons::EYE }, "Hide or show (H)").ok(sel),
                    btn(icons::TRASH, "Delete (Del)").ok(sel),
                ],
            ) {
                Some(0) => self.new_model(),
                Some(1) => enter = true,
                Some(2) => self.duplicate_selected(),
                Some(3) => self.group_selected(),
                Some(4) => self.ungroup_selected(),
                Some(5) => self.toggle_hidden(),
                Some(6) => self.delete_selected(),
                _ => {}
            }
            if enter {
                if let (Some(n), Some(s)) = (self.editor.selected, &self.scene) {
                    self.editor.enter(&s.baker, n);
                    self.model_dirty = true;
                }
            }
        }
        if editing {
            self.edit_panel(ui);
        }
        if editing {
            ui.label(theme::dim("Model"));
            let square = self.editor.editing.as_ref().is_some_and(|e| e.size[0] == e.size[1]);
            let mut run = None;
            {
                use crate::edit::Command;
                let cmds = [
                    (Command::Fill, icons::PAINT_BUCKET, "Fill: every empty cell gets the brush colour", true),
                    (Command::PaintAll, icons::PAINT_ROLLER, "Paint all: every voxel gets the brush colour", true),
                    (Command::Clear, icons::TRASH, "Clear: remove every voxel", true),
                    (Command::Hollow, icons::CUBE_TRANSPARENT, "Hollow: keep only the outer shell", true),
                    (Command::RotateZ, icons::ARROW_CLOCKWISE, "Turn 90° around Z (square models)", square),
                ];
                if let Some(i) = button_rows(ui, cmds.iter().map(|(_, g, tip, ok)| btn(*g, *tip).ok(*ok)).collect()) {
                    run = Some(cmds[i].0);
                }
                let axes = ["X", "Y", "Z"];
                if let Some(i) = button_rows(ui, axes.iter().map(|n| btn(format!("Flip {n}"), format!("Mirror the model along {n}"))).collect()) {
                    run = Some(Command::Flip(i));
                }
                if let Some(i) = button_rows(ui, axes.iter().map(|n| btn(format!("Loop {n}"), format!("Shift everything one voxel along {n}, wrapping around"))).collect()) {
                    run = Some(Command::Loop(i));
                }
            }
            if let Some(cmd) = run {
                self.run_command(cmd);
            }
            self.turn_fields(ui);
        }
        ui.separator();
        match button_rows(ui, vec![btn(icons::ARROW_U_UP_LEFT, "Undo (Ctrl+Z)").ok(self.editor.can_undo()), btn(icons::ARROW_U_UP_RIGHT, "Redo (Ctrl+Y)").ok(self.editor.can_redo())]) {
            Some(0) => self.undo(),
            Some(1) => self.redo(),
            _ => {}
        }
        if editing {
            ui.separator();
            if ui.button("Done").on_hover_text("Stop editing (Esc)").clicked() {
                self.editor.exit();
                self.model_dirty = true;
            }
        }
    }

    /// The voxel editing panel, like MagicaVoxel's: four drawing modes with Attach / Erase / Paint,
    /// six editing tools, and the options of whichever is in use.
    fn edit_panel(&mut self, ui: &mut egui::Ui) {
        use crate::edit::{Brush, MarqueeKind, Shape, TransformKind};
        let draws = self.editor.tool.draws();
        ui.label(RichText::new("Mode").text_style(egui::TextStyle::Heading));
        {
            let mut modes = vec![
                (Brush::Box, icons::CUBE, "Box (B): drag a flat box out on a face, corner to corner"),
                (Brush::Face, icons::ARROW_FAT_LINES_UP, "Face (F): a flat face of the model; drag to pull it out (Attach) or push it in (Erase)"),
                (Brush::Voxel, icons::SQUARE, "Voxel (V): a brush of any size, square or round, flat or solid. - and + change its size"),
                (Brush::Geometry, icons::LINE_SEGMENT, "Geometry (L): lines, rectangles and circles"),
            ];
            if self.editor.clip.is_some() {
                modes.push((Brush::Pattern, icons::STAMP, "Pattern (T): stamp the copied voxels (Ctrl+C, then Ctrl+V)"));
            }
            if let Some(i) = button_rows(ui, modes.iter().map(|(b, g, tip)| btn(*g, *tip).on(draws && self.editor.brush == *b)).collect()) {
                self.editor.brush = modes[i].0;
                if !self.editor.tool.draws() {
                    self.editor.tool = Tool::Attach;
                }
            }
        }
        {
            let tools = [(Tool::Attach, "Attach", "Attach (A): add voxels. Hold Shift to erase for one stroke"), (Tool::Erase, "Erase", "Erase (E): remove voxels. Hold Shift to attach for one stroke"), (Tool::Paint, "Paint", "Paint (P): recolour voxels")];
            if let Some(i) = button_rows(ui, tools.iter().map(|(t, n, tip)| btn(*n, *tip).on(self.editor.tool == *t)).collect()) {
                self.editor.tool = tools[i].0;
            }
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Tools").text_style(egui::TextStyle::Heading));
        {
            let tools = [
                (Tool::Transform, icons::ARROWS_OUT_CARDINAL, "Transform: move / loop, scale, wrap or rotate the selection (or the whole model)"),
                (Tool::Marquee, icons::SELECTION, "Marquee select (M): a rectangle, the voxel brush, or a box through the model. Shift adds, Shift + Alt takes away"),
                (Tool::RegionSelect, icons::MAGIC_WAND, "Region select (N): a colour's voxels, a connected piece, or a flat face. Shift adds, Shift + Alt takes away"),
                (Tool::Pick, icons::EYEDROPPER, "Pick a voxel's colour (Alt + click, with any tool)"),
                (Tool::RegionRemove, icons::TRASH, "Region remove: delete a colour's voxels, a connected piece, or a flat face"),
                (Tool::RegionReplace, icons::PAINT_BUCKET, "Region replace: recolour a colour's voxels, a connected piece, or a flat face, with the brush colour"),
            ];
            if let Some(i) = button_rows(ui, tools.iter().map(|(t, g, tip)| btn(*g, *tip).on(self.editor.tool == *t)).collect()) {
                self.editor.tool = tools[i].0;
            }
        }
        ui.add_space(4.0);
        // The options of what's in use.
        let o = &mut self.editor.opts;
        let mut pattern = false;
        match self.editor.tool {
            Tool::Attach | Tool::Erase | Tool::Paint => match self.editor.brush {
                Brush::Geometry => {
                    ui.label(theme::dim("Geometry"));
                    let shapes = [(Shape::Line, icons::LINE_SEGMENT, "Line"), (Shape::Rect, icons::SQUARE, "Rectangle"), (Shape::Circle, icons::CIRCLE, "Circle, from its middle")];
                    if let Some(i) = button_rows(ui, shapes.iter().map(|(sh, g, tip)| btn(*g, *tip).on(o.shape == *sh)).collect()) {
                        o.shape = shapes[i].0;
                    }
                    ui.checkbox(&mut o.project, "Project onto the model").on_hover_text("Draw on the model's surface as you see it, instead of flat on the face you started on");
                    if o.shape != Shape::Line {
                        ui.checkbox(&mut o.fill, "Fill").on_hover_text("Fill the rectangle or circle in instead of drawing its outline");
                    }
                    if o.shape == Shape::Rect {
                        ui.checkbox(&mut o.from_centre, "From centre").on_hover_text("Drag a square out from its middle instead of a rectangle from corner to corner");
                    }
                }
                Brush::Voxel => {
                    ui.label(theme::dim("Voxel"));
                    size_slider(ui, &mut o.size);
                    match button_rows(ui, vec![btn(icons::SQUARE, "Square").on(!o.round), btn(icons::CIRCLE, "Round").on(o.round)]) {
                        Some(0) => o.round = false,
                        Some(1) => o.round = true,
                        _ => {}
                    }
                    let surface_tip = "Surface: only the model's outside layer within the brush. Attach adds one layer on it, Erase peels one off, Paint recolours it";
                    match button_rows(ui, vec![btn("2D", "Flat on the face").on(!o.solid && !o.surface), btn("3D", "A solid ball or cube").on(o.solid && !o.surface), btn(icons::CIRCLE_DASHED, surface_tip).on(o.surface)]) {
                        Some(0) => (o.solid, o.surface) = (false, false),
                        Some(1) => (o.solid, o.surface) = (true, false),
                        Some(2) => o.surface = true,
                        _ => {}
                    }
                }
                Brush::Face => {
                    ui.label(theme::dim("Face"));
                    match button_rows(ui, vec![btn("Colour", "Only the face's colour joins the region").on(o.face_colour), btn("Geo", "Any colour joins: the face's shape alone").on(!o.face_colour)]) {
                        Some(0) => o.face_colour = true,
                        Some(1) => o.face_colour = false,
                        _ => {}
                    }
                    match button_rows(ui, vec![btn("4", "Joined through edges").on(!o.face_eight), btn("8", "Joined through corners too").on(o.face_eight)]) {
                        Some(0) => o.face_eight = false,
                        Some(1) => o.face_eight = true,
                        _ => {}
                    }
                }
                Brush::Box => {
                    ui.label(theme::dim("Drag from corner to corner on a face"));
                }
                Brush::Pattern => pattern = true,
            },
            Tool::Transform => {
                ui.label(theme::dim("Transform"));
                {
                    let kinds = [
                        (TransformKind::Move, icons::ARROWS_OUT_CARDINAL, "Move: drag across the face (Shift: along it). What goes past an edge comes back on the other side"),
                        (TransformKind::Scale, icons::ARROWS_OUT, "Scale: drag to stretch (Shift: from both sides)"),
                        (TransformKind::Rotate, icons::ARROW_CLOCKWISE, "Rotate: drag one of the three rings to turn by any angle (Shift: 15° steps), or drag round a face to turn a quarter at a time"),
                    ];
                    if let Some(i) = button_rows(ui, kinds.iter().map(|(k, g, tip)| btn(*g, *tip).on(o.transform == *k)).collect()) {
                        o.transform = kinds[i].0;
                    }
                }
                ui.label(theme::dim("Works on the selection, or the whole model. Drag from a face; Ctrl+Z undoes."));
            }
            Tool::Marquee => {
                ui.label(theme::dim("Marquee"));
                let kinds = [(MarqueeKind::Rect, icons::RECTANGLE_DASHED, "Rectangle (R): every voxel with a face you can see inside it, even in part (not the ones hidden behind)"), (MarqueeKind::Brush, icons::PAINT_BRUSH, "Brush: paint the selection with the voxel brush"), (MarqueeKind::Box, icons::CUBE_TRANSPARENT, "Box: a rectangle on a face, all the way through the model")];
                if let Some(i) = button_rows(ui, kinds.iter().map(|(k, g, tip)| btn(*g, *tip).on(o.marquee == *k)).collect()) {
                    o.marquee = kinds[i].0;
                }
                if o.marquee == MarqueeKind::Brush {
                    size_slider(ui, &mut o.size);
                }
            }
            Tool::RegionSelect | Tool::RegionRemove | Tool::RegionReplace => {
                ui.label(theme::dim("Region"));
                use crate::edit::RegionKind;
                let colour = o.region == RegionKind::Colour;
                // Four kinds, one choice: on one row.
                match button_row(
                    ui,
                    vec![
                        btn(icons::PALETTE, "Same palette colour: every voxel of that colour").on(colour && o.same_colour),
                        btn(icons::SHARE_NETWORK, "Connected region: the voxels of that colour joined to the one clicked").on(colour && !o.same_colour),
                        btn(icons::CUBE, "Volume: the whole connected piece, whatever its colours").on(o.region == RegionKind::Volume),
                        btn(icons::ARROW_FAT_LINES_UP, "Face: the flat face you click, whatever its colours (what the Face brush takes with Geo)").on(o.region == RegionKind::Face),
                    ],
                ) {
                    Some(0) => (o.region, o.same_colour) = (RegionKind::Colour, true),
                    Some(1) => (o.region, o.same_colour) = (RegionKind::Colour, false),
                    Some(2) => o.region = RegionKind::Volume,
                    Some(3) => o.region = RegionKind::Face,
                    _ => {}
                }
            }
            Tool::Pick => {
                ui.label(theme::dim("Click a voxel to take its colour (Alt + click does it with any tool)"));
            }
        }
        if pattern {
            match &self.editor.clip {
                Some(c) => {
                    let s = c.rotated(self.editor.pattern_rot).size();
                    ui.label(theme::dim(format!("Pattern {} × {} × {}", s[0], s[1], s[2])));
                }
                None => {
                    ui.label(theme::dim("Copy voxels first (select, then Ctrl+C)"));
                }
            }
            if let Some(axis) = button_rows(ui, ["X", "Y", "Z"].iter().map(|n| btn(format!("{} {n}", icons::ARROW_CLOCKWISE), format!("Turn the pattern a quarter turn about {n}"))).collect()) {
                self.editor.pattern_rot[axis] = (self.editor.pattern_rot[axis] + 1) % 4;
            }
            ui.checkbox(&mut self.editor.pattern_brush_colour, "Brush colour").on_hover_text("Stamp in the brush colour instead of the copied colours");
        }
        // The selection's commands, when there is one or a selecting tool is in use.
        if !self.editor.selection.is_empty() || matches!(self.editor.tool, Tool::Marquee | Tool::RegionSelect) {
            ui.add_space(4.0);
            ui.label(theme::dim(format!("Selection: {}", self.editor.selection.len())));
            let act = button_rows(ui, vec![btn("All", "Select every voxel (Ctrl+A)"), btn("None", "Deselect (Ctrl+Shift+A, Esc)"), btn("Invert", "Swap selected and unselected (Ctrl+I)"), btn("Delete", "Delete the selected voxels (Del)")]);
            match act {
                Some(0) => {
                    if let Some(s) = &self.scene {
                        self.editor.select_all(&s.baker.file);
                    }
                }
                Some(1) => {
                    self.editor.selection.clear();
                    self.editor.version += 1;
                }
                Some(2) => {
                    if let Some(s) = &self.scene {
                        self.editor.invert_selection(&s.baker.file);
                    }
                }
                Some(3) => self.run_command(crate::edit::Command::Clear),
                _ => {}
            }
        }
        ui.add_space(4.0);
        ui.label(theme::dim("Mirror"));
        if let Some(axis) = button_rows(ui, ["X", "Y", "Z"].iter().enumerate().map(|(i, n)| btn(*n, format!("Mirror across the model's middle along {n}")).on(self.editor.mirror[i])).collect()) {
            self.editor.mirror[axis] = !self.editor.mirror[axis];
        }
        ui.label(theme::dim("Repeat along"));
        if let Some(axis) = button_rows(ui, ["X", "Y", "Z"].iter().enumerate().map(|(i, n)| btn(*n, format!("Repeat every stroke along the whole model in {n} (Ctrl+{})", i + 1)).on(self.editor.axis_repeat[i])).collect()) {
            self.editor.axis_repeat[axis] = !self.editor.axis_repeat[axis];
        }
        self.clip_buttons(ui, crate::clip::Area::View, true, self.editor.clip.is_some(), "voxels (the selection, or the whole model)");
    }

    /// How the Model view draws the scene (MagicaVoxel's display switches).
    /// Cut, Copy and Paste buttons for `area` (what they act on is named in the tips).
    fn clip_buttons(&mut self, ui: &mut egui::Ui, area: crate::clip::Area, can_copy: bool, can_paste: bool, what: &str) {
        use crate::clip::Cmd;
        let cmds = [(Cmd::Cut, icons::SCISSORS, "Cut", "X", can_copy), (Cmd::Copy, icons::COPY, "Copy", "C", can_copy), (Cmd::Paste, icons::CLIPBOARD, "Paste", "V", can_paste)];
        let cmd = button_rows(ui, cmds.iter().map(|(_, g, name, key, ok)| btn(*g, format!("{name} {what} (Ctrl+{key})")).ok(*ok)).collect()).map(|i| cmds[i].0);
        if let Some(c) = cmd {
            self.clipboard(area, c, None);
        }
    }

    pub fn right_column(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            section(ui, "Outliner", true, |ui| self.outliner(ui));
            section(ui, "Selection", true, |ui| self.selection(ui));
            section(ui, "Lights", false, |ui| self.lights_panel(ui));
            section(ui, "Library", false, |ui| self.library_panel(ui));
            let mut c = Changed::default();
            section(ui, "Camera", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::CAMERA));
            section(ui, "Motion blur", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::MOTION));
            self.apply(c);
            section(ui, "Scene info", false, |ui| self.scene_info_panel(ui));
        });
    }

    /// Next to Model / Render: the Model view's display switches, or the Render view's
    /// overlays, Output menu, Save image and Render animation.
    /// Turn by any angle: X, Y and Z in degrees and Smooth. Works on the selection, or the whole
    /// model with none. While the turn is open each new angle starts from the voxels as they were
    /// before it, so you can keep adjusting; any other edit makes it final.
    fn turn_fields(&mut self, ui: &mut egui::Ui) {
        let Some((e, s)) = self.editor.editing.as_ref().zip(self.scene.as_ref()) else { return };
        let open = self.editor.open_turn(&s.baker.file);
        let id = ui.make_persistent_id(("turn", e.model));
        // The switch stays as set (a drag previews without smoothing, then smooths on release).
        let mut smooth = self.turn_smooth;
        let mut angles: [f64; 3] = ui.data(|d| d.get_temp(id)).unwrap_or(open.map(|o| o.0).unwrap_or([0.0; 3]));
        let what = if self.editor.selection.is_empty() { "the whole model (it grows to fit)" } else { "the selected voxels" };
        let (mut done, mut busy, mut live) = (false, false, false);
        ui.horizontal(|ui| {
            ui.label(theme::dim("Turn")).on_hover_text(format!("Turn {what} by any angle, in degrees about X, then Y, then Z (drag a number to watch it turn, or type one). Until you make another edit, each new angle starts from the voxels as they were before turning, so nothing degrades; 0 0 0 puts them back."));
            for (v, axis) in angles.iter_mut().zip(["X", "Y", "Z"]) {
                let r = ui.add(egui::DragValue::new(v).speed(0.5).max_decimals(1).suffix("°")).on_hover_text(format!("Degrees about {axis}"));
                // Keep going round: past 360 comes back to 0.
                *v = schema::wrap_angle(*v, 0.0);
                done |= r.drag_stopped() || r.lost_focus();
                busy |= r.dragged() || r.has_focus();
                live |= r.dragged() && r.changed();
            }
        });
        let toggled = ui.checkbox(&mut smooth, "Smooth").on_hover_text("Round off the stair steps a turn leaves (samples each voxel 27 times and keeps it when most samples land inside)").changed();
        self.turn_smooth = smooth;
        let now = open.map(|o| o.0).unwrap_or([0.0; 3]);
        if live {
            // Follow the drag (without smoothing, which is slower); the release does it properly.
            ui.data_mut(|d| d.insert_temp(id, angles));
            self.turn_editing(angles, false, true);
        } else if (done && (angles != now || self.editor.turning())) || (toggled && (open.is_some() || angles != [0.0; 3])) {
            ui.data_mut(|d| d.remove::<[f64; 3]>(id));
            self.turn_editing(angles, smooth, false);
        } else if busy {
            ui.data_mut(|d| d.insert_temp(id, angles));
        } else {
            ui.data_mut(|d| d.remove::<[f64; 3]>(id));
        }
    }

    /// While editing a model: its size, one field per axis. A new value takes effect when you let
    /// go of the field (or press Enter); voxels outside a smaller size are deleted.
    fn size_fields(&mut self, ui: &mut egui::Ui) {
        let Some(e) = &self.editor.editing else { return };
        let (model, now) = (e.model, e.size);
        let id = ui.make_persistent_id(("top-size", model));
        let mut size: [i32; 3] = ui.data(|d| d.get_temp(id)).unwrap_or(now);
        let mut done = false;
        let mut busy = false;
        ui.label(theme::dim("Size")).on_hover_text("The model's size in voxels (1 to 256 per side). Room is added or cut evenly on both sides, unless the Selection panel's resize anchor says otherwise. Shrinking deletes the voxels that no longer fit.");
        for (v, axis) in size.iter_mut().zip(["X", "Y", "Z"]) {
            let r = ui.add(egui::DragValue::new(v).range(1..=256).speed(0.2)).on_hover_text(format!("{axis} size"));
            done |= r.drag_stopped() || r.lost_focus();
            busy |= r.dragged() || r.has_focus();
        }
        if done && size != now {
            self.resize_editing(size);
            ui.data_mut(|d| d.remove::<[i32; 3]>(id));
        } else if busy {
            ui.data_mut(|d| d.insert_temp(id, size));
        } else {
            ui.data_mut(|d| d.remove::<[i32; 3]>(id));
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
    }

    fn view_toolbar(&mut self, ui: &mut egui::Ui) {
        let has = self.scene.is_some();
        // A switch for a boolean setting, drawn as a highlighted button when on.
        let toggle = |ui: &mut egui::Ui, s: &mut magic_prism::settings::Snapshot, key: &str, default: bool, glyph: &str, label: &str, tip: &str| -> bool {
            let on = s.boolean(key, default);
            let text = RichText::new(format!("{glyph} {label}")).color(if on { theme::WELL } else { theme::INK });
            let b = egui::Button::new(text).fill(if on { theme::LIVE } else { theme::SLAB }).min_size(egui::vec2(0.0, 28.0));
            if ui.add(b).on_hover_text(tip).clicked() {
                s.set(key, json!(!on));
                return true;
            }
            false
        };
        match self.view {
            View::Model => {
                self.size_fields(ui);
                let mut changed = false;
                // The Model view's switches: one tight group of icons, named in their tips, so
                // the toolbar fits at 1456 points wide even while editing with a long file name.
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().button_padding.x = 6.0;
                    for (key, default, glyph, tip) in MODEL_SWITCHES {
                        let on = self.settings.boolean(key, default);
                        let b = egui::Button::new(RichText::new(glyph).size(16.0).color(if on { theme::WELL } else { theme::INK })).fill(if on { theme::LIVE } else { theme::SLAB }).min_size(egui::vec2(30.0, 28.0));
                        if ui.add(b).on_hover_text(tip).clicked() {
                            self.settings.set(key, json!(!on));
                            changed = true;
                        }
                    }
                });
                if changed {
                    self.model_dirty = true;
                }
                ui.add_space(10.0);
                self.save_image_button(ui);
            }
            View::Render => {
                toggle(ui, &mut self.settings, "view.ruler", false, icons::RULER, "Ruler", "Pixel rulers along the top and left of the render, in output pixels, with the pointer's position");
                toggle(ui, &mut self.settings, "view.thirds", false, icons::GRID_NINE, "Thirds", "A 3 × 3 grid over the render, to help with layout (not part of the image)");
                ui.add_space(10.0);
                let (w, h) = magic_prism::settings::output_size(&{
                    let mut s = magic_prism::settings::Snapshot(self.settings.0.clone());
                    s.set("out.previewScale", json!(1.0));
                    s
                });
                let mut c = Changed::default();
                // A floating panel rather than a menu or popup: its dropdowns are popups of
                // their own, which a menu would close on and a popup can't hold.
                let b = ui.add(egui::Button::new(format!("{} Output  {w} × {h}", icons::SLIDERS_HORIZONTAL)).selected(self.output_open)).on_hover_text("Output: image size, preview size, samples and frames");
                if b.clicked() {
                    self.output_open = !self.output_open;
                }
                if self.output_open {
                    let ctx = ui.ctx().clone();
                    // Before drawing: a click on an open dropdown's list is a choice, not a click away.
                    let dropdown_was_open = egui::Popup::is_any_open(&ctx);
                    let area = egui::Area::new(egui::Id::unique("output-panel")).order(egui::Order::Foreground).fixed_pos(b.rect.left_bottom() + egui::vec2(0.0, 4.0)).show(&ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_min_width(300.0);
                            c |= schema::show(ui, &mut self.settings, &schema::OUTPUT);
                            self.export_ui(ui);
                        });
                    });
                    // Close on Escape, or a click outside it (not in one of its dropdowns).
                    if crate::fields::app_esc(&ctx) || schema::clicked_away(&ctx, area.response.rect, b.rect, dropdown_was_open) {
                        self.output_open = false;
                    }
                }
                self.apply(c);
                let busy = self.export.is_some();
                self.save_image_button(ui);
                if ui.add_enabled(has && !busy && self.timeline_end() > 0, egui::Button::new(RichText::new(icons::FILM_STRIP).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Render animation: the frames (Output) to numbered PNGs in a folder, then an MP4 if ffmpeg is installed").clicked() {
                    self.render_animation();
                }
            }
        }
        if let Some(e) = &self.export {
            ui.add(egui::ProgressBar::new(e.fraction).text(e.status()).desired_width(180.0).desired_height(18.0));
            if icon(ui, icons::X, "Cancel the export", false).clicked() {
                e.cancel();
            }
        }
    }

    /// Save image: in the Model view, the view as it's drawn; in the Render view, the
    /// path-traced frame at the output size.
    fn save_image_button(&mut self, ui: &mut egui::Ui) {
        let can = self.scene.is_some() && self.export.is_none();
        let tip = if self.view == View::Model { "Save image: the Model view as it is now, at its size on screen, as a PNG" } else { "Save image: render this frame through the camera at the output size (Output) and save a PNG" };
        if ui.add_enabled(can, egui::Button::new(RichText::new(icons::CAMERA).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(tip).clicked() {
            self.save_image();
        }
    }

    fn export_ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("export").num_columns(2).spacing([12.0, 6.0]).min_col_width(92.0).show(ui, |ui| {
            let end = self.timeline_end();
            if end > 0 {
                ui.label(theme::dim("Frames"));
                ui.horizontal(|ui| {
                    // (0 to the last frame, one before the length: frames.rs.)
                    let to = crate::frames::last_frame(end);
                    let (mut a, mut b) = (self.export_range.0.clamp(0, to), if self.export_range.1 < 0 { to } else { self.export_range.1.min(to) });
                    ui.add(egui::DragValue::new(&mut a).range(0..=to));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut b).range(a..=to));
                    self.export_range = (a, if b == to { -1 } else { b });
                });
                ui.end_row();
            }
        });
        let (w, h) = magic_prism::settings::output_size(&{
            let mut s = magic_prism::settings::Snapshot(self.settings.0.clone());
            s.set("out.previewScale", json!(1.0));
            s
        });
        ui.label(theme::dim(format!("Exports are {w} × {h} pixels")));
        crate::ffmpeg::missing_ui(ui, "ffmpeg-output");
        self.making_of_ui(ui);
        if let Some(e) = &self.export {
            ui.add(egui::ProgressBar::new(e.fraction).text(e.status()).desired_height(18.0));
        } else if let Some(p) = self.exported.clone() {
            if ui.button("Show the last export").clicked() {
                let dir = if p.is_dir() { p } else { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) };
                crate::farm::reveal(&dir);
            }
        }
    }

    fn outliner(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.scene else {
            ui.label(theme::dim("No scene open"));
            return;
        };
        let current: Vec<i32> = match &self.editor.editing {
            Some(e) => vec![e.node],
            None => self.editor.objects(),
        };
        // A new selection (here, in the view or the timeline) opens its layer and groups and
        // scrolls its row into view.
        if self.outl.last_selection.as_ref() != Some(&current) {
            for &n in &current {
                self.outl.reveal(&s.outline, n);
            }
            self.outl.last_selection = Some(current.clone());
        }
        self.outl.current = self.tl.current_layer;
        self.outl.can_paste = self.clips.objects.is_some();
        self.outl.refresh(self.tl.generation, &s.baker.file, &s.outline);
        let layers = self.outl.rows.iter().filter(|r| r.depth == 0).count();
        let count = outliner::count(&s.outline);
        let can = self.can_move();
        self.outl.can_move = can;
        let mut step = None;
        ui.horizontal(|ui| {
            // The count (cut short in a narrow column), then ▲ ▼ at the right.
            let width = (ui.available_width() - 40.0).max(20.0);
            ui.allocate_ui(egui::vec2(width, 18.0), |ui| ui.add(egui::Label::new(theme::dim(format!("{count} objects on {layers} layer{} · double-click to open or edit", if layers == 1 { "" } else { "s" }))).truncate()))
                .inner
                .on_hover_text("The scene by layer (unnamed layers with nothing on them are left out). Click a layer to make it the current layer (Paste goes onto it); double-click it or click its triangle to open or close it. Click an object to select it (Shift adds a range, Ctrl adds or takes out), double-click to open a group or edit a model, right-click for Rename, Cut, Copy, Paste, Duplicate, Delete, Hide and Move up / down. Drag rows up or down to reorder them: between rows of another layer or on a layer's row to move them there, between the rows of an open group to put them in it (keeping their place in the world), a layer row between layers to reorder the layers. Where objects overlap, the lower one in the list is drawn");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                step = crate::reorder::arrows(ui, can, true);
            });
        });
        if let Some(up) = step {
            self.move_step(up);
        }
        let Some(s) = &self.scene else { return };
        let mut action = None;
        let shown = outliner::show(ui, &mut self.outl, &s.baker.file, &current, &self.editor.locked_layers, &mut action);
        self.clips.hover_rect(ui, shown, crate::clip::Area::Outliner);
        self.rename_window(ui.ctx());
        let Some(action) = action else { return };
        let s = self.scene.as_ref().unwrap();
        match action {
            outliner::Action::Select(path) => {
                self.editor.editing = None;
                let focus = path[..path.len() - 1].to_vec();
                let node = *path.last().unwrap();
                // Shift + click adds, Ctrl + click adds or takes out (within one group, as in the view).
                let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
                if focus == self.editor.focus && ctrl {
                    self.editor.select_toggle(node);
                } else if focus == self.editor.focus && shift {
                    // The range as the list shows it (by layer), not in file order.
                    let sibs: Vec<i32> = self.outl.rows.iter().filter(|r| r.path.len() == focus.len() + 1 && r.path.starts_with(&focus)).map(|r| *r.path.last().unwrap()).collect();
                    self.editor.select_range(&sibs, node);
                } else {
                    self.editor.focus = focus;
                    self.editor.select_only(Some(node));
                }
            }
            // Right-clicking one of several selected objects acts on them all (layers.rs).
            outliner::Action::Command(path, c, at) => self.row_command(crate::layers::Target::Node(path), c, at),
            outliner::Action::Enter(path) => {
                self.editor.editing = None;
                self.editor.focus = path[..path.len() - 1].to_vec();
                self.editor.enter(&s.baker, *path.last().unwrap());
                self.frame_selected();
            }
            outliner::Action::ToggleHidden(path) => self.toggle_hidden_node(*path.last().unwrap()),
            outliner::Action::HideLayer(id, hidden) => self.set_layer_hidden(id, hidden),
            outliner::Action::LockLayer(id, on) => self.set_layer_locked(id, on),
            outliner::Action::PickLayer(id) => self.pick_layer(id),
            outliner::Action::LayerCommand(id, c, at) => self.row_command(crate::layers::Target::Layer(id), c, at),
            outliner::Action::Drop(d) => self.drop_rows(d),
        }
        self.model_dirty = true;
    }

    fn selection(&mut self, ui: &mut egui::Ui) {
        // The object's fields and the new-model size: selection.rs.
        self.selection_panel(ui);
    }

    pub fn camera_rail(&mut self, ui: &mut egui::Ui) {
        let has = self.scene.is_some();
        // Everything from the left, in groups with a gap between them; it wraps when narrow.
        const GAP: f32 = 18.0;
        // A group goes on to the next line whole when it wouldn't fit.
        fn fit(ui: &mut egui::Ui, width: f32) {
            if ui.available_size_before_wrap().x < width {
                ui.end_row();
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.horizontal(|ui| {
            // Projection.
            let projection = self.settings.string("cam.projection", "pers");
            let (pers, pano) = (projection == "pers", projection == "pano");
            let yaw = self.settings.num("cam.yaw", -135.0);
            let iso = !pers && !pano && (self.settings.num("cam.pitch", 30.0) - 35.26).abs() < 0.1 && ((yaw.rem_euclid(90.0)) - 45.0).abs() < 0.1;
            if icon(ui, icons::PERSPECTIVE, "Perspective: things further away look smaller", pers).clicked() {
                self.settings.set("cam.projection", json!("pers"));
                self.changed();
            }
            if icon(ui, icons::SQUARE, "Orthographic: parallel lines stay parallel", !pers && !pano && !iso).clicked() {
                self.settings.set("cam.projection", json!("orth"));
                self.changed();
            }
            if icon(ui, icons::CUBE, "Isometric: orthographic from a 45° corner", iso).clicked() {
                let y = ((yaw - 45.0) / 90.0).round() * 90.0 + 45.0;
                self.settings.set("cam.projection", json!("orth"));
                self.settings.set("cam.pitch", json!(35.26));
                self.settings.set("cam.yaw", json!(if y > 180.0 { y - 360.0 } else { y }));
                self.changed();
            }
            if icon(ui, icons::PANORAMA, "Panorama: everything around the camera, 360° across and 180° up and down, with the horizon level. Made for a size twice as wide as tall (Output). The Model view shows the ordinary perspective view", pano).clicked() {
                self.settings.set("cam.projection", json!("pano"));
                self.changed();
            }
            });
            ui.add_space(GAP);
            fit(ui, 70.0);
            ui.horizontal(|ui| {
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::CORNERS_OUT).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Frame the scene").clicked() {
                self.frame_all();
            }
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::SELECTION).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Frame the selection (F)").clicked() {
                self.frame_selected();
            }
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::ARROW_COUNTER_CLOCKWISE).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Reset the camera: the view a newly opened scene gets, the whole scene from the front left (yaw -135, pitch 30, no roll); the lens stays").clicked() {
                self.reset_camera();
            }
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::CUBE_FOCUS).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Straight on (5): look square at the nearest side, or from straight above or below when looking down or up more than 45°; no roll. Zoom, target and projection stay").clicked() {
                self.square_view();
            }
            });
            ui.add_space(GAP);
            fit(ui, 150.0);
            ui.horizontal(|ui| {
            if icon(ui, icons::FILE_ARROW_DOWN, "Export the camera (and its keys) to a .json file", false).clicked() {
                self.export_camera();
            }
            if icon(ui, icons::FILE_ARROW_UP, "Import a camera: a .json from Export, or a MagicaVoxel camera .txt (its ten slots)", false).clicked() {
                self.import_camera();
            }
            if icon(ui, icons::COPY, "Copy the camera (and its keys) as text (Ctrl+C over this bar)", false).clicked() {
                self.copy_camera();
            }
            if icon(ui, icons::CLIPBOARD, "Paste a copied camera (Ctrl+V over this bar)", false).clicked() {
                let text = clipboard_text();
                self.paste_camera(text.as_deref());
            }
            });
            // Slots on the right (on a line of their own when there isn't room).
            fit(ui, 300.0 + GAP);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.camera_slots(ui, has));
        });
        self.camera_values(ui);
    }

    /// Camera slots 0-9, laid out right to left (so they read 0 … 9). Click: go to the slot (an
    /// empty one is the all-zero camera); Shift+click or right-click: store the view there.
    fn camera_slots(&mut self, ui: &mut egui::Ui, has: bool) {
        // Slots 0-9, stored in the .vox like MagicaVoxel's.
        let stored: Vec<i32> = self.scene.as_ref().map(|s| magic_prism::vox_settings::stored_camera_slots(&s.baker.file)).unwrap_or_default();
        ui.spacing_mut().item_spacing.x = 2.0;
        for id in (0..10).rev() {
            let on = self.slot == Some(id);
            let has_slot = stored.contains(&id);
            // Bright: a stored view; dim: empty. The current slot has an outline.
            let color = if has_slot { theme::INK } else { theme::DIM.gamma_multiply(0.6) };
            let mut b = egui::Button::new(RichText::new(id.to_string()).color(color)).min_size(egui::vec2(24.0, 28.0));
            if on {
                b = b.stroke(egui::Stroke::new(1.5, theme::LIVE));
            }
            let tip = if has_slot { format!("Camera slot {id}: click to go there; Shift+click or right-click stores the view here (7 stores, 8 goes back)") } else { format!("Camera slot {id} is empty: click for the all-zero camera; Shift+click or right-click stores the view here") };
            let r = ui.add_enabled(has, b).on_hover_text(tip);
            if r.secondary_clicked() || (r.clicked() && ui.input(|i| i.modifiers.shift)) {
                self.store_slot(id);
            } else if r.clicked() {
                self.load_slot(id);
            }
        }
    }

    /// Yaw, pitch, zoom, target, aperture and focus, from the left with a gap between groups.
    fn camera_values(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        #[allow(clippy::too_many_arguments)]
        fn scrub(ui: &mut egui::Ui, glyph: &str, tip: &str, key: &str, d: f64, speed: f64, range: std::ops::RangeInclusive<f64>, s: &mut magic_prism::settings::Snapshot) -> bool {
            ui.label(RichText::new(glyph).size(15.0).color(theme::DIM)).on_hover_text(tip);
            let mut v = s.num(key, d);
            let (lo, hi) = (*range.start(), *range.end());
            let angle = (hi - lo - 360.0).abs() < 1e-9;
            let dv = egui::DragValue::new(&mut v).speed(speed).max_decimals(1);
            let c = ui.add(if angle { dv } else { dv.range(range).clamp_existing_to_range(false) }).on_hover_text(tip).changed();
            if c {
                s.set(key, json!(if angle { schema::wrap_angle(v, lo) } else { v }));
            }
            c
        }
        const GAP: f32 = 18.0;
        fn fit(ui: &mut egui::Ui, width: f32) {
            if ui.available_size_before_wrap().x < width {
                ui.end_row();
            }
        }
        // (A panorama too: its Model view is the perspective one.)
        let pers = self.settings.string("cam.projection", "pers") != "orth";
        let s = &mut self.settings;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // Turning: yaw and pitch.
            ui.horizontal(|ui| {
                changed |= scrub(ui, icons::ARROWS_CLOCKWISE, "Yaw (turn around)", "cam.yaw", -135.0, 0.5, -180.0..=180.0, s);
                changed |= scrub(ui, icons::ARROWS_VERTICAL, "Pitch (look up or down)", "cam.pitch", 30.0, 0.5, -89.0..=89.0, s);
                changed |= scrub(ui, icons::ARROW_ARC_RIGHT, "Roll (tilt the picture; positive is counter-clockwise, as in MagicaVoxel)", "cam.roll", 0.0, 0.5, -180.0..=180.0, s);
            });
            ui.add_space(GAP);
            // Lens: distance and field of view, or orthographic zoom.
            fit(ui, if pers { 160.0 } else { 80.0 });
            ui.horizontal(|ui| {
                if pers {
                    changed |= scrub(ui, icons::MAGNIFYING_GLASS_PLUS, "Distance from the target", "cam.distance", 100.0, 1.0, 1.0..=50000.0, s);
                    changed |= scrub(ui, icons::EYE, "Field of view (vertical, degrees)", "cam.fov", 45.0, 0.5, 5.0..=120.0, s);
                } else {
                    changed |= scrub(ui, icons::MAGNIFYING_GLASS_PLUS, "Zoom (height of the view, in voxels)", "cam.orthoSize", 100.0, 1.0, 1.0..=20000.0, s);
                }
            });
            ui.add_space(GAP);
            // Target.
            fit(ui, 170.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::CROSSHAIR).size(15.0).color(theme::DIM)).on_hover_text("Target X, Y, Z");
                let mut t = s.vec("cam.target", [0.0; 3]);
                let mut moved = false;
                for c in t.iter_mut() {
                    moved |= ui.add(egui::DragValue::new(c).speed(0.5).max_decimals(1)).changed();
                }
                if moved {
                    s.set("cam.target", json!(t));
                    changed = true;
                }
            });
            ui.add_space(GAP);
            // Depth of field.
            fit(ui, 130.0);
            ui.horizontal(|ui| {
                // While camera keys hold them, these show and change the keyed values (lens.rs).
                let (ap, fo) = (magic_prism::settings::lens_key(s, "cam.aperture"), magic_prism::settings::lens_key(s, "cam.focus"));
                let keyed = |tip: &str, k: &str| if k.starts_with("cam.keyed") { format!("{tip}; from the camera keys at this frame (press K to key a change)") } else { tip.to_string() };
                changed |= scrub(ui, icons::APERTURE, &keyed("Aperture (depth of field; 0 = everything sharp)", ap), ap, 0.0, 0.02, 0.0..=10.0, s);
                changed |= scrub(ui, icons::CIRCLE_HALF, &keyed("Focus distance (0 = the target; click a voxel in the Render view to focus there)", fo), fo, 0.0, 1.0, 0.0..=5000.0, s);
            });
        });
        if changed {
            self.changed();
        }
    }

    /// The camera fields saved by Export camera.
    const CAMERA_KEYS: [&'static str; 12] = ["cam.projection", "cam.target", "cam.yaw", "cam.pitch", "cam.roll", "cam.distance", "cam.fov", "cam.orthoSize", "cam.aperture", "cam.focus", "cam.blades", "cam.bladeRotation"];

    /// The camera (and its keys) as the JSON that Export camera saves and Copy camera copies.
    pub fn camera_doc(&self) -> serde_json::Value {
        let mut cam = serde_json::Map::new();
        for k in Self::CAMERA_KEYS {
            if let Some(v) = self.settings.0.get(k) {
                cam.insert(k.trim_start_matches("cam.").into(), v.clone());
            }
        }
        json!({ "magic_mirror_camera": 1, "camera": cam, "keys": self.camera_keys() })
    }

    /// Save the camera (and its keys) as JSON.
    pub fn export_camera(&mut self) {
        let doc = self.camera_doc();
        let stem = self.scene.as_ref().map(|s| s.name.trim_end_matches(".vox").to_string()).unwrap_or_else(|| "camera".into());
        let Some(p) = rfd::FileDialog::new().add_filter("Camera", &["json"]).set_file_name(format!("{stem}-camera.json")).save_file() else { return };
        match std::fs::write(&p, serde_json::to_string_pretty(&doc).unwrap_or_default()) {
            Ok(()) => self.say(format!("Saved the camera to {}", p.display())),
            Err(e) => self.say(format!("Couldn't save {}: {e}", p.display())),
        }
    }

    /// Load a camera saved by Export camera: the view, and its keys if the file has any.
    pub fn import_camera(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Camera", &["json", "txt"]).pick_file() else { return };
        // MagicaVoxel's exported camera text: its ten slots, into this file's slots.
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")) {
            let text = match std::fs::read_to_string(&p) {
                Ok(t) => t,
                Err(e) => return self.say(format!("Couldn't read {}: {e}", p.display())),
            };
            let slots = magic_prism::vox_settings::parse_camera_text(&text);
            let Some(scene) = &mut self.scene else { return };
            if slots.is_empty() {
                return self.say(format!("{} has no MagicaVoxel camera slots", p.display()));
            }
            let before = scene.baker.file.cameras.clone();
            for (id, d) in slots {
                scene.baker.file.cameras.retain(|c| c.0 != id);
                scene.baker.file.cameras.push((id, d));
            }
            scene.baker.file.cameras.sort_by_key(|c| c.0);
            let after = scene.baker.file.cameras.clone();
            self.editor.push_camera_slots(before, after);
            self.editor.name("Import camera slots");
            self.cameras_dirty = true;
            let stored = magic_prism::vox_settings::stored_camera_slots(&scene.baker.file);
            let list = stored.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
            if let Some(&first) = stored.first() {
                self.load_slot(first);
            }
            return self.say(format!("Imported MagicaVoxel camera slots ({list}); saved with the .vox"));
        }
        let doc: serde_json::Value = match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
            Ok(v) => v,
            Err(e) => return self.say(format!("Couldn't read {}: {e}", p.display())),
        };
        if !doc["camera"].is_object() {
            return self.say(format!("{} isn't a Magic Mirror camera file", p.display()));
        }
        self.apply_camera_doc(&doc);
    }

    /// Use a camera from Export / Copy camera: the view, and its keys if it has any.
    pub fn apply_camera_doc(&mut self, doc: &serde_json::Value) {
        let Some(cam) = doc["camera"].as_object() else { return };
        for k in Self::CAMERA_KEYS {
            if let Some(v) = cam.get(k.trim_start_matches("cam.")) {
                self.settings.set(k, v.clone());
            }
        }
        let keys = doc["keys"].as_array().cloned().unwrap_or_default();
        let n = keys.len();
        if n > 0 {
            self.set_camera_keys(keys);
            self.editor.name("Load camera keys");
        }
        self.slot = None;
        self.changed();
        self.say(if n > 0 { format!("Loaded the camera and {n} camera keys") } else { "Loaded the camera".to_string() });
    }

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            if let Some((m, t)) = &self.message {
                if t.elapsed().as_secs() < 6 {
                    ui.label(RichText::new(m.clone()).small().color(theme::LIVE));
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                } else {
                    self.message = None;
                }
            }
            if let Some(s) = &self.scene {
                ui.label(theme::dim(format!("{} voxels · loaded in {:.2}s", group_digits(s.baker.grid.voxel_count), s.load_seconds)));
            }
            let newer = self.newer.lock().unwrap().clone();
            if let Some(n) = newer {
                if ui.link(RichText::new(format!("Magic Mirror {} is out: download", n.version)).small()).on_hover_text(&n.url).clicked() {
                    crate::update::open_url(&n.url);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Log").on_hover_text("What the app has been doing (also readable by Claude apps, with get_app_log)").clicked() {
                    self.log_open = !self.log_open;
                }
                ui.label(theme::dim(self.renderer.adapter_name.clone()));
                ui.label(theme::dim(concat!("v", env!("CARGO_PKG_VERSION"))));
                if self.frame_ms < 100.0 {
                    ui.label(theme::dim(format!("{:.0} fps", 1000.0 / self.frame_ms.max(0.1))));
                }
                if self.view == View::Render && self.scene.is_some() {
                    let max = self.settings.num("rt.maxSamples", 1024.0) as u32;
                    ui.label(theme::dim(format!("{} / {max} samples · {:.0}/s", self.renderer.samples, self.samples_per_second)));
                }
                if let Some(e) = &self.export {
                    ui.add(egui::ProgressBar::new(e.fraction).desired_width(160.0).text(RichText::new(format!("Exporting {:.0}%", e.fraction * 100.0)).small()));
                }
                if self.farm.hosting() {
                    ui.label(RichText::new("Running the farm").small().color(theme::LIVE));
                }
                if self.farm.working() {
                    ui.label(RichText::new("Working for the farm").small().color(theme::LIVE));
                }
            });
        });
    }
}

/// MagicaVoxel's material properties per type: key, label, range and default (as in the web
/// app's palette panel).
pub fn material_fields(ty: &str) -> &'static [(&'static str, &'static str, f64, f64, f64)] {
    match ty {
        "_metal" => &[("_metal", "Metal", 0.0, 1.0, 1.0), ("_rough", "Rough", 0.0, 1.0, 0.1), ("_sp", "Specular", 0.0, 1.0, 0.5)],
        "_glass" => &[("_trans", "Transparent", 0.0, 1.0, 1.0), ("_rough", "Rough", 0.0, 1.0, 0.1), ("_ri", "IOR", 1.0, 3.0, 1.3), ("_d", "Density", 0.0, 1.0, 0.0)],
        "_emit" => &[("_emit", "Emission", 0.0, 1.0, 0.5), ("_flux", "Power", 0.0, 4.0, 1.0), ("_ldr", "LDR", 0.0, 1.0, 0.0)],
        "_blend" => &[("_trans", "Transparent", 0.0, 1.0, 0.5), ("_rough", "Rough", 0.0, 1.0, 0.1), ("_metal", "Metal", 0.0, 1.0, 0.0), ("_sp", "Specular", 0.0, 2.0, 0.5), ("_ri", "IOR", 1.0, 3.0, 1.3), ("_d", "Density", 0.0, 1.0, 0.0)],
        "_media" | "_cloud" => &[("_d", "Density", 0.0, 1.0, 0.5)],
        _ => &[],
    }
}

pub fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The system clipboard's text, for Paste buttons (Ctrl+V brings it with the key press).
pub fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// The lights and the layer switch as one text, for undo.
pub fn lights_state(s: &magic_prism::settings::Snapshot) -> String {
    json!({ "lights": s.string("lights", "[]"), "on": magic_prism::lights::layer_on(s) }).to_string()
}

pub fn apply_lights_state(s: &mut magic_prism::settings::Snapshot, text: &str) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        s.set("lights", json!(v["lights"].as_str().unwrap_or("[]")));
        s.set("lights.on", json!(v["on"].as_bool().unwrap_or(true)));
    }
}

/// The glyph for a kind of light, in the Lights panel and over the Model view.
pub fn light_glyph(k: magic_prism::lights::Kind) -> &'static str {
    use magic_prism::lights::Kind;
    match k {
        Kind::Point => icons::LIGHTBULB,
        Kind::Sphere => icons::CIRCLE,
        Kind::Spot => icons::FLASHLIGHT,
        Kind::Directional => icons::SUN,
        Kind::Area => icons::RECTANGLE,
    }
}

impl MirrorApp {
    /// Yaw, pitch, roll and the target back to 0 (distance, field of view and zoom stay).
    pub fn reset_camera(&mut self) {
        // Back to the view a newly opened scene gets (camera.rs `reset`), the whole scene in it.
        let Some((lo, hi)) = self.scene_box() else { return };
        let aspect = self.frame_aspect();
        crate::camera::reset(&mut self.settings, lo.map(|v| v as f64), hi.map(|v| v as f64), aspect);
        self.slot = None;
        self.changed();
        self.say("Camera reset: the whole scene from the front left (yaw -135, pitch 30)");
    }

    /// Hand the lights to the renderer (it starts over only if they changed).
    pub fn sync_lights(&mut self) {
        if let Some(s) = &self.scene {
            self.renderer.set_lights(&s.baker.grid, magic_prism::lights::pack(&self.settings, self.time as f64));
        }
    }

    /// Store changed lights (one undo step per change, or per drag): the render starts over and
    /// the scene has something to save.
    pub fn set_lights(&mut self, lights: &[magic_prism::lights::Light]) {
        let before = lights_state(&self.settings);
        magic_prism::lights::to_settings(&mut self.settings, lights);
        self.editor.push_lights(before, lights_state(&self.settings));
        self.lights_dirty = true;
        self.changed();
    }

    /// Switch the Lights layer on or off (undoable).
    pub fn set_lights_layer(&mut self, on: bool) {
        let before = lights_state(&self.settings);
        self.settings.set("lights.on", json!(on));
        self.editor.push_lights(before, lights_state(&self.settings));
        self.editor.name(if on { "Lights layer on" } else { "Lights layer off" });
        self.lights_dirty = true;
        self.changed();
    }

    /// A new light where the camera is, shining the way it looks (From camera).
    pub fn add_light(&mut self, kind: magic_prism::lights::Kind) {
        use magic_prism::lights::Light;
        let cam = magic_prism::settings::frame(&self.settings, 0.0).camera;
        let target = self.settings.vec("cam.target", [0.0; 3]);
        let reach = (0..3).map(|i| (target[i] - cam.position[i]).powi(2)).sum::<f64>().sqrt().max(30.0);
        let mut l = Light::new(kind);
        l.position = cam.position.map(|v| (v * 10.0).round() / 10.0);
        l.aim_at([0, 1, 2].map(|i| cam.position[i] + cam.forward[i]));
        // Bright enough to see at the target: about the sun's light there.
        if kind != magic_prism::lights::Kind::Directional {
            let k = if kind == magic_prism::lights::Kind::Area { 4.0 } else { 1.5 };
            l.intensity = ((k * (reach / 30.0) * (reach / 30.0)) * 10.0).round() / 10.0;
        }
        let mut lights = magic_prism::lights::from_settings(&self.settings);
        let n = lights.iter().filter(|x| x.kind == kind).count();
        if n > 0 {
            l.name = format!("{} {}", kind.label(), n + 1);
        }
        lights.push(l);
        self.light_sel = Some(lights.len() - 1);
        self.set_lights(&lights);
        self.editor.name(format!("Add {} light", kind.label().to_lowercase()));
        if !magic_prism::lights::layer_on(&self.settings) {
            self.say("The Lights layer is off: switch it on to see the new light");
        } else {
            self.say(format!("Added a {} light at the camera, shining where it looks. Move the view to see its marker; it lights the Render view (2)", kind.label().to_lowercase()));
        }
        self.editor.select_only(None);
    }

    /// Keys for the selected light (Model view, not editing): Delete, Ctrl+D duplicate,
    /// Ctrl+C / Ctrl+V copy and paste, arrows and Page Up / Down nudge it (Shift: 10), F looks at
    /// it, Esc lets go of it.
    pub fn light_keys(&mut self, ctx: &egui::Context, cmd: bool, shift: bool) {
        let Some(i) = self.light_sel else { return };
        let k = |key: egui::Key| ctx.input(|inp| inp.key_pressed(key));
        let (copy, paste) = ctx.input(|inp| {
            let ev = |f: &dyn Fn(&egui::Event) -> bool| inp.events.iter().any(f);
            ((cmd && inp.key_pressed(egui::Key::C)) || ev(&|e| matches!(e, egui::Event::Copy)), (cmd && inp.key_pressed(egui::Key::V)) || ev(&|e| matches!(e, egui::Event::Paste(_))))
        });
        let mut lights = magic_prism::lights::from_settings(&self.settings);
        let time = self.time;
        // As it is at this frame (keyed properties from their keys).
        let Some(l) = lights.get(i).map(|l| l.at(time as f64)) else {
            self.light_sel = None;
            return;
        };
        if k(egui::Key::Escape) {
            self.light_sel = None;
            return;
        }
        if !cmd && (k(egui::Key::Delete) || k(egui::Key::Backspace)) {
            lights.remove(i);
            self.light_sel = None;
            self.tl.keys.clear();
            self.set_lights(&lights);
            self.editor.name(format!("Delete {}", l.name));
            self.say(format!("Deleted {}", l.name));
            return;
        }
        if copy {
            self.light_clip = Some(lights[i].clone());
            self.say(format!("Copied {}", l.name));
        }
        let dup = cmd && k(egui::Key::D);
        if dup || (paste && self.light_clip.is_some()) {
            let mut n = if dup { lights[i].clone() } else { self.light_clip.clone().unwrap() };
            n.position[0] += 4.0;
            n.name = format!("{} copy", n.name);
            lights.push(n);
            self.light_sel = Some(lights.len() - 1);
            self.set_lights(&lights);
            self.editor.name("Paste light");
            return;
        }
        if cmd {
            return;
        }
        if k(egui::Key::F) {
            self.settings.set("cam.target", json!(l.position));
            self.changed();
        }
        let yaw = self.settings.num("cam.yaw", -135.0).to_radians();
        let (right, fwd) = ([-yaw.sin(), yaw.cos()], [-yaw.cos(), -yaw.sin()]);
        let snap = |v: [f64; 2]| if v[0].abs() > v[1].abs() { [v[0].signum(), 0.0, 0.0] } else { [0.0, v[1].signum(), 0.0] };
        let step = if shift { 10.0 } else { 1.0 };
        let mut d = [0.0; 3];
        for (key, dir) in [(egui::Key::ArrowRight, snap(right)), (egui::Key::ArrowLeft, snap([-right[0], -right[1]])), (egui::Key::ArrowUp, snap(fwd)), (egui::Key::ArrowDown, snap([-fwd[0], -fwd[1]])), (egui::Key::PageUp, [0.0, 0.0, 1.0]), (egui::Key::PageDown, [0.0, 0.0, -1.0])] {
            if k(key) {
                for j in 0..3 {
                    d[j] += dir[j] * step;
                }
            }
        }
        if d != [0.0; 3] {
            let mut moved = l.clone();
            for (p, dj) in moved.position.iter_mut().zip(d) {
                *p += dj;
            }
            lights[i].take_edit(&l, &moved, time);
            self.set_lights(&lights);
        }
    }

    /// The Lights layer: switch it on or off, add lights, pick one and set it up.
    pub fn lights_panel(&mut self, ui: &mut egui::Ui) {
        use magic_prism::lights::{self as lt, Kind};
        // The panel shows and edits each light as it is at this frame; a change to a keyed
        // property keys it here (Light::take_edit).
        let t = self.time;
        let mut base = lt::from_settings(&self.settings);
        let mut lights: Vec<lt::Light> = base.iter().map(|l| l.at(t as f64)).collect();
        let mut shown = lights.clone();
        let mut changed = false;
        let locked = self.lights_locked;
        if locked {
            ui.label(theme::dim(format!("{} The Lights layer is locked: unlock it in the timeline to add or change lights.", icons::LOCK_SIMPLE)));
        }
        ui.horizontal(|ui| {
            let on = lt::layer_on(&self.settings);
            if icon(ui, if on { icons::EYE } else { icons::EYE_SLASH }, "Show or hide the Lights layer (hidden lights don't light the render)", on).clicked() {
                self.set_lights_layer(!on);
            }
            ui.label(theme::dim("Add"));
            for k in Kind::ALL {
                let tip = match k {
                    Kind::Point => "Point light: shines every way from one spot (sharp shadows)",
                    Kind::Sphere => "Sphere light: a glowing ball (soft shadows)",
                    Kind::Spot => "Spot light: a cone of light",
                    Kind::Directional => "Directional light: parallel light from far away, like a second sun",
                    Kind::Area => "Area light: a glowing rectangle that shines out of its front",
                };
                if ui.add_enabled_ui(!locked, |ui| icon(ui, light_glyph(k), tip, false)).inner.clicked() {
                    self.add_light(k);
                    base = lt::from_settings(&self.settings);
                    lights = base.iter().map(|l| l.at(t as f64)).collect();
                    shown = lights.clone();
                }
            }
        });
        if lights.is_empty() {
            ui.label(theme::dim("No lights yet. They have no body: they light the voxels without being seen."));
            return;
        }
        let mut remove = None;
        for (i, l) in lights.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                if icon(ui, if l.visible { icons::EYE } else { icons::EYE_SLASH }, "Show or hide this light (a hidden light lights nothing; switching it on and off over time is its On row in the timeline)", l.visible).clicked() {
                    l.visible = !l.visible;
                    changed = true;
                }
                let sel = self.light_sel == Some(i);
                if ui.selectable_label(sel, format!("{} {}", light_glyph(l.kind), l.name)).clicked() {
                    self.light_sel = if sel { None } else { Some(i) };
                    if !sel {
                        self.editor.select_only(None);
                        self.model_dirty = true;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled_ui(!locked, |ui| icon(ui, icons::TRASH, "Delete this light", false)).inner.clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            base.remove(i);
            self.light_sel = match self.light_sel {
                Some(s) if s == i => None,
                Some(s) if s > i => Some(s - 1),
                s => s,
            };
            self.tl.keys.clear();
            self.set_lights(&base);
            self.editor.name("Delete light");
            return;
        }
        if let Some(l) = self.light_sel.and_then(|i| lights.get_mut(i)) {
            ui.separator();
            let cam = magic_prism::settings::frame(&self.settings, 0.0).camera;
            let target = self.settings.vec("cam.target", [0.0; 3]);
            ui.add_enabled_ui(!locked, |ui| egui::Grid::new("light-props").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(theme::dim("On")).on_hover_text("Whether the light shines at this frame. Key its On row in the timeline to switch it on and off over time (then changing this keys it here)");
                changed |= ui.checkbox(&mut l.on, "").changed();
                ui.end_row();
                ui.label(theme::dim("Name"));
                changed |= ui.text_edit_singleline(&mut l.name).lost_focus();
                ui.end_row();
                ui.label(theme::dim("Kind"));
                egui::ComboBox::from_id_salt("light-kind").selected_text(l.kind.label()).show_ui(ui, |ui| {
                    for k in Kind::ALL {
                        changed |= ui.selectable_value(&mut l.kind, k, format!("{} {}", light_glyph(k), k.label())).changed();
                    }
                });
                ui.end_row();
                if l.kind != Kind::Directional {
                    ui.label(theme::dim("Position"));
                    ui.horizontal(|ui| {
                        for v in l.position.iter_mut() {
                            changed |= ui.add(egui::DragValue::new(v).speed(0.5).max_decimals(1)).changed();
                        }
                    });
                    ui.end_row();
                }
                if l.kind.aimed() {
                    ui.label(theme::dim("Yaw")).on_hover_text("Turns it about the vertical (degrees)");
                    if ui.add(egui::DragValue::new(&mut l.yaw).speed(0.5).max_decimals(1).suffix("°")).changed() {
                        l.yaw = schema::wrap_angle(l.yaw, -180.0);
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(theme::dim("Pitch")).on_hover_text("Tilts it down (90 = straight down, -90 = straight up)");
                    changed |= ui.add(crate::fields::ranged_drag(&mut l.pitch, -90.0..=90.0).speed(0.5).max_decimals(1).suffix("°")).changed();
                    ui.end_row();
                    if l.kind == Kind::Area {
                        ui.label(theme::dim("Roll")).on_hover_text("Spins the rectangle about the way it shines");
                        if ui.add(egui::DragValue::new(&mut l.roll).speed(0.5).max_decimals(1).suffix("°")).changed() {
                        l.roll = schema::wrap_angle(l.roll, -180.0);
                        changed = true;
                    }
                        ui.end_row();
                    }
                }
                ui.label(theme::dim("Colour"));
                let mut c = l.color.map(|v| v as f32);
                if egui::color_picker::color_edit_button_rgb(ui, &mut c).changed() {
                    l.color = c.map(|v| v as f64);
                    changed = true;
                }
                ui.end_row();
                ui.label(theme::dim("Intensity")).on_hover_text(if l.kind == Kind::Directional { "Like the sun's intensity" } else { "How bright a surface 30 voxels away gets (for an area light: a 10 × 10 one); it falls off with distance" });
                changed |= ui.add(crate::fields::ranged_drag(&mut l.intensity, 0.0..=1000.0).speed(0.01).max_decimals(2)).changed();
                ui.end_row();
                match l.kind {
                    Kind::Sphere => {
                        ui.label(theme::dim("Radius")).on_hover_text("Bigger = softer shadows");
                        changed |= ui.add(crate::fields::ranged_drag(&mut l.radius, 0.1..=200.0).speed(0.1).max_decimals(1)).changed();
                        ui.end_row();
                    }
                    Kind::Directional => {
                        ui.label(theme::dim("Softness")).on_hover_text("The source's size in degrees: bigger = softer shadows");
                        changed |= ui.add(crate::fields::ranged_drag(&mut l.radius, 0.0..=30.0).speed(0.1).max_decimals(1).suffix("°")).changed();
                        ui.end_row();
                    }
                    Kind::Spot => {
                        ui.label(theme::dim("Cone")).on_hover_text("The cone's full angle");
                        changed |= ui.add(crate::fields::ranged_drag(&mut l.cone, 1.0..=179.0).speed(0.5).max_decimals(1).suffix("°")).changed();
                        ui.end_row();
                        ui.label(theme::dim("Edge")).on_hover_text("How much of the cone fades out: 0 = a hard edge");
                        changed |= ui.add(crate::fields::ranged_slider(&mut l.softness, 0.0..=1.0)).changed();
                        ui.end_row();
                    }
                    Kind::Area => {
                        ui.label(theme::dim("Size"));
                        ui.horizontal(|ui| {
                            for v in l.size.iter_mut() {
                                changed |= ui.add(crate::fields::ranged_drag(v, 0.5..=500.0).speed(0.2).max_decimals(1)).changed();
                            }
                        });
                        ui.end_row();
                    }
                    Kind::Point => {}
                }
            }));
            ui.add_enabled_ui(!locked, |ui| ui.horizontal(|ui| {
                if ui.button(format!("{} From camera", icons::CAMERA)).on_hover_text("Put the light where the camera is, shining the way it looks").clicked() {
                    l.position = cam.position.map(|v| (v * 10.0).round() / 10.0);
                    l.aim_at([0, 1, 2].map(|i| cam.position[i] + cam.forward[i]));
                    changed = true;
                }
                if l.kind.aimed() && ui.button(format!("{} Aim at target", icons::CROSSHAIR)).on_hover_text("Point it at the camera's target").clicked() {
                    l.aim_at(target);
                    changed = true;
                }
            }));
        }
        if changed {
            for (i, l) in lights.iter().enumerate() {
                if *l != shown[i] {
                    base[i].take_edit(&shown[i], l, t);
                }
            }
            self.set_lights(&base);
        }
    }
}

/// The Model view toolbar's switches: setting, default, icon and tip (the tip names it). Kept
/// between runs with the other view switches (prefs.rs VIEW_OPTIONS).
const MODEL_SWITCHES: [(&str, bool, &str, &str); 7] = [
    ("view.grid", true, icons::GRID_FOUR, "Grid: lines on the ground every voxel and every 16 (counted from 0, 0), and the world's X axis (red) and Y axis (green), crossing at 0, 0"),
    ("view.ground", true, icons::SQUARE_HALF, "Ground: the ground plane under the scene, at the height it had when the scene opened (moving things doesn't move it). A model moved below it still shows here, darker under the ground, and can be clicked and edited; the render leaves out everything below the ground (Ground under Ground and fog switches the render's ground)"),
    ("view.edges", true, icons::SQUARES_FOUR, "Edges: thin dark lines between voxels"),
    ("view.camGizmo", true, icons::COMPASS, "Orbit gizmo: the camera's arrows and rings in the middle of the view when nothing is selected. Drag an arrow to move the camera along that axis, a ring to orbit round it"),
    ("view.frame", true, icons::BOUNDING_BOX, "Frame: a faint box round every object, so far-off models are easy to find and click. Empty models (no voxels yet) keep theirs in the world view even with Frame off, and the selected object's box always shows"),
    ("view.background", true, icons::STACK, "Background: while editing a model, show the other objects, dimmed. Off: only the model being edited is drawn"),
    ("view.shadows", false, icons::CLOUD_SUN, "Shadows: the sun casts simple shadows in the Model view (the Render view has its own)"),
];
