//! The columns and bars around the viewport.

use crate::app::{MirrorApp, View};
use crate::edit::{self, Tool};
use crate::farm::JobScene;
use crate::icons;
use crate::outliner;
use crate::schema::{self, Changed};
use crate::theme;
use eframe::egui::{self, Color32, RichText, Sense};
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

fn section(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).text_style(egui::TextStyle::Heading)).default_open(open).show(ui, body);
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
            if icon(ui, icons::FOLDER_OPEN, "Open a .vox (Ctrl+O). You can also drop one on the window.", false).clicked() {
                self.pick_file();
            }
            let has = self.scene.is_some();
            if ui.add_enabled(has, egui::Button::new(RichText::new(icons::FLOPPY_DISK).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Save (Ctrl+S). Ctrl+Shift+S saves as a new file.").clicked() {
                self.save(false);
            }
            if let Some(s) = &self.scene {
                let name = if self.unsaved() { format!("{} •", s.name) } else { s.name.clone() };
                ui.label(theme::dim(name)).on_hover_text(s.path.display().to_string());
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
                    (&mut f.assistant, icons::CHAT_CIRCLE, "Show or hide the assistant"),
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

    pub fn timeline(&mut self, ui: &mut egui::Ui) {
        let end = self.timeline_end();
        ui.horizontal(|ui| {
            if icon(ui, icons::SKIP_BACK, "First frame", false).clicked() {
                self.set_time(0);
            }
            if icon(ui, icons::CARET_LEFT, "Previous frame (,)", false).clicked() {
                self.set_time(self.time - 1);
            }
            let play = if self.playing { icons::PAUSE } else { icons::PLAY };
            if icon(ui, play, "Play or pause (Space)", self.playing).clicked() && end > 0 {
                self.playing = !self.playing;
                self.play_clock = Instant::now();
            }
            if icon(ui, icons::CARET_RIGHT, "Next frame (.)", false).clicked() {
                self.set_time(self.time + 1);
            }
            if icon(ui, icons::SKIP_FORWARD, "Last frame", false).clicked() {
                self.set_time(end);
            }
            // Current frame / end frame, and the playback settings, as their own group.
            ui.add_space(16.0);
            let mut t = self.time;
            if ui.add(egui::DragValue::new(&mut t).range(0..=end).speed(0.25)).on_hover_text("Current frame").changed() {
                self.set_time(t);
            }
            ui.label(theme::dim("/"));
            let mut e = end;
            if ui.add(egui::DragValue::new(&mut e).range(1..=100_000).speed(0.25)).on_hover_text("End frame: the last frame of the animation, for playback and rendering").changed() {
                self.settings.set("anim.end", json!(e));
                self.keys_dirty = true;
                if self.time > e {
                    self.set_time(e);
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
            let cam = voxels.is_none() && (self.tl.camera_selected || objs.is_empty());
            let keyed = match &self.scene {
                Some(s) if voxels.is_some() => crate::objects::voxel_keys(&s.baker.file, voxels.unwrap()).contains(&self.time),
                _ if cam => self.camera_keys().iter().any(|k| k["frame"].as_f64() == Some(self.time as f64)),
                Some(s) => objs.iter().any(|&n| crate::objects::key_frames(&s.baker.file, n).contains(&self.time)),
                None => false,
            };
            let can = self.scene.is_some() && (cam || !objs.is_empty());
            let what = if voxels.is_some() { "the model's voxels".to_string() } else if cam { "the camera".to_string() } else if objs.len() == 1 { "the selected object".to_string() } else { format!("the {} selected objects", objs.len()) };
            let tip = if !can { "Open a scene to key the camera or objects".to_string() } else if keyed { format!("Update the key of {what} at this frame") } else { format!("Key {what} at this frame") };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right to left: paste, copy, cut, then −, +.
                use crate::clip::{Area, Cmd};
                let sel = !self.tl.keys.is_empty();
                let copied = !self.tl.clip.is_empty();
                if ui.add_enabled_ui(copied, |ui| icon(ui, icons::CLIPBOARD, "Paste the copied keys at the current frame (Ctrl+V over the timeline)", false)).inner.clicked() {
                    self.clipboard(Area::Timeline, Cmd::Paste, None);
                }
                if ui.add_enabled_ui(sel, |ui| icon(ui, icons::COPY, "Copy the selected keys (Ctrl+C over the timeline)", false)).inner.clicked() {
                    self.clipboard(Area::Timeline, Cmd::Copy, None);
                }
                if ui.add_enabled_ui(sel, |ui| icon(ui, icons::SCISSORS, "Cut the selected keys (Ctrl+X over the timeline)", false)).inner.clicked() {
                    self.clipboard(Area::Timeline, Cmd::Cut, None);
                }
                ui.add_space(10.0);
                if ui.add_enabled(can && keyed, egui::Button::new(RichText::new(icons::MINUS).size(15.0)).min_size(egui::vec2(28.0, 28.0))).on_hover_text(format!("Remove the key of {what} at this frame")).clicked() {
                    if voxels.is_some() {
                        self.voxel_key(false);
                    } else if cam {
                        self.delete_camera_key();
                    } else {
                        self.log.add("key", format!("Removed the keys of objects {objs:?} at frame {}", self.time));
                        self.edit_keys(|file, t| objs.iter().for_each(|&n| crate::objects::delete_key(file, n, t)));
                    }
                }
                if ui.add_enabled(can, egui::Button::new(RichText::new(icons::PLUS).size(15.0)).min_size(egui::vec2(28.0, 28.0))).on_hover_text(tip).clicked() {
                    if voxels.is_some() {
                        self.voxel_key(true);
                    } else if cam {
                        self.key_camera();
                    } else {
                        self.log.add("key", format!("Keyed objects {objs:?} at frame {}", self.time));
                        self.edit_keys(|file, t| objs.iter().for_each(|&n| crate::objects::add_key(file, n, t)));
                        let names: Vec<String> = self.scene.as_ref().map(|s| objs.iter().map(|&n| crate::edit::name_of(&s.baker.file, n)).collect()).unwrap_or_default();
                        let what = if names.len() <= 3 { names.join(", ") } else { format!("{} objects", names.len()) };
                        self.say(format!("Keyed {what} at frame {}", self.time));
                    }
                }
            });
        });
    }

    /// The first column, like MagicaVoxel's: the palette, as big as the space allows, with the
    /// selected colour's material under it.
    pub fn left_column(&mut self, ui: &mut egui::Ui) {
        self.clips.hover(ui, crate::clip::Area::Palette);
        egui::Panel::bottom("colour-editor").resizable(false).frame(egui::Frame::NONE.inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 120.0).max(60.0);
            self.material_editor(ui);
        });
        self.palette(ui);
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
        section(ui, "Sampling", false, |ui| {
            ui.label(theme::dim("Bounce"));
            c |= schema::show(ui, &mut self.settings, &schema::BOUNCE);
            ui.label(theme::dim("Sample"));
            c |= schema::show(ui, &mut self.settings, &schema::SAMPLE);
        });
        section(ui, "Image", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::POST));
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
            self.farm.ui(ui, scene);
        });
    }

    fn palette(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &mut self.scene else {
            ui.label(theme::dim("Open a scene to see its palette"));
            return;
        };
        let file = &mut scene.baker.file;
        let used: std::collections::HashSet<u8> = file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
        // As many columns as make the biggest cells in the space (8 × 32 in a tall column, like
        // MagicaVoxel).
        let avail = ui.available_size() - egui::vec2(2.0, 4.0);
        let (cols, size) = [4usize, 8, 16, 32]
            .into_iter()
            .map(|c| (c, (avail.x / c as f32).min(avail.y / 255usize.div_ceil(c) as f32).floor()))
            // Ties go to 8 columns, MagicaVoxel's layout.
            .max_by(|a, b| a.1.total_cmp(&b.1).then((b.0 as i32 - 8).abs().cmp(&(a.0 as i32 - 8).abs())))
            .unwrap();
        let size = size.max(6.0);
        let rows = 255usize.div_ceil(cols);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(size * cols as f32, size * rows as f32), Sense::click());
        let painter = ui.painter_at(rect);
        let mut picked = None;
        let cell_at = |p: egui::Pos2| -> Option<usize> {
            let (x, y) = (((p.x - rect.left()) / size).floor(), ((p.y - rect.top()) / size).floor());
            let k = y as usize * cols + x as usize;
            (x >= 0.0 && y >= 0.0 && (x as usize) < cols && k < 255).then_some(k + 1)
        };
        #[allow(clippy::needless_range_loop)]
        for i in 1..256usize {
            let k = i - 1;
            let cell = egui::Rect::from_min_size(rect.min + egui::vec2((k % cols) as f32 * size, (k / cols) as f32 * size), egui::vec2(size, size));
            let c = file.palette[i];
            painter.rect_filled(cell.shrink(0.5), 1.0, Color32::from_rgb(c[0], c[1], c[2]));
            // A corner mark for materials other than diffuse.
            let ty = file.materials.get(&(i as i32)).and_then(|m| m.get("_type")).map(|t| t.as_str()).unwrap_or("_diffuse");
            let mark = match ty {
                "_metal" => Some(Color32::from_rgb(0xd8, 0xdc, 0xe4)),
                "_glass" => Some(Color32::from_rgb(0x7f, 0xe3, 0xff)),
                "_emit" => Some(Color32::from_rgb(0xff, 0xd4, 0x3b)),
                "_blend" => Some(Color32::from_rgb(0xc3, 0x9b, 0xff)),
                "_media" | "_cloud" => Some(Color32::from_rgb(0xff, 0xff, 0xff)),
                _ => None,
            };
            if let Some(m) = mark {
                let t = (size * 0.45).max(4.0);
                let tr = cell.right_top() + egui::vec2(-0.5, 0.5);
                painter.add(egui::Shape::convex_polygon(vec![tr, tr + egui::vec2(-t, 0.0), tr + egui::vec2(0.0, t)], m, egui::Stroke::new(0.5, Color32::from_black_alpha(160))));
            }
            if used.contains(&(i as u8)) && self.editor.color as usize != i {
                painter.rect_filled(egui::Rect::from_min_size(cell.right_bottom() - egui::vec2(3.5, 3.5), egui::vec2(3.0, 3.0)), 0.0, Color32::from_black_alpha(150));
            }
            if self.editor.color as usize == i {
                painter.rect_stroke(cell.shrink(0.5), 1.0, egui::Stroke::new(2.0, theme::INK), egui::StrokeKind::Inside);
            }
        }
        // Left or right click picks a colour; right click also opens Copy / Paste.
        if response.clicked() || response.secondary_clicked() {
            picked = response.interact_pointer_pos().and_then(cell_at).map(|i| i as u8);
        }
        if let Some(i) = picked {
            self.editor.color = i;
            self.editor.seal_palette();
        }
        let mut menu = None;
        let response = match response.hover_pos().and_then(cell_at) {
            Some(i) => response.on_hover_text(format!("Colour {i}{}", if used.contains(&(i as u8)) { "" } else { " (unused)" })),
            None => response,
        };
        response.context_menu(|ui| {
            if ui.add(egui::Button::new("Copy colour").shortcut_text("Ctrl+C")).clicked() {
                menu = Some(crate::clip::Cmd::Copy);
                ui.close();
            }
            if ui.add(egui::Button::new("Paste colour").shortcut_text("Ctrl+V")).clicked() {
                menu = Some(crate::clip::Cmd::Paste);
                ui.close();
            }
        });
        if let Some(cmd) = menu {
            let text = if cmd == crate::clip::Cmd::Paste { clipboard_text() } else { None };
            self.clipboard(crate::clip::Area::Palette, cmd, text.as_deref());
        }
    }

    /// The selected palette colour: its RGB and material (the second column).
    fn material_editor(&mut self, ui: &mut egui::Ui) {
        if self.scene.is_none() {
            ui.label(theme::dim("Open a scene to edit its colours"));
            return;
        }
        {
            use crate::clip::{Area, Cmd};
            let mut cmd = None;
            ui.horizontal(|ui| {
                if icon(ui, icons::COPY, "Copy this colour and its material (Ctrl+C over the palette)", false).clicked() {
                    cmd = Some(Cmd::Copy);
                }
                if icon(ui, icons::CLIPBOARD, "Paste a copied colour (and material) onto this one (Ctrl+V over the palette); #rrggbb text works too", false).clicked() {
                    cmd = Some(Cmd::Paste);
                }
            });
            if let Some(c) = cmd {
                let text = if c == Cmd::Paste { clipboard_text() } else { None };
                self.clipboard(Area::Palette, c, text.as_deref());
            }
        }
        let file = &mut self.scene.as_mut().unwrap().baker.file;
        let i = self.editor.color as usize;
        let mut color = file.palette[i];
        let mut mat = file.materials.get(&(i as i32)).cloned().unwrap_or_default();
        let ty = mat.get("_type").cloned().unwrap_or_else(|| "_diffuse".into());
        let mut changed = false;
        let mut done = false;
        egui::Grid::new("material").num_columns(2).spacing([10.0, 6.0]).min_col_width(56.0).show(ui, |ui| {
            ui.label(theme::dim(format!("Colour {i}")));
            ui.horizontal(|ui| {
                let mut rgb = [color[0], color[1], color[2]];
                let r = ui.color_edit_button_srgb(&mut rgb).on_hover_text("Change this palette colour (saved with the .vox)");
                if r.changed() {
                    color = [rgb[0], rgb[1], rgb[2], color[3]];
                    changed = true;
                }
                ui.label(theme::dim(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])));
            });
            ui.end_row();
            ui.label(theme::dim("Material"));
            let mut pick = ty.clone();
            let types = [("_diffuse", "Diffuse"), ("_metal", "Metal"), ("_glass", "Glass"), ("_emit", "Emit"), ("_blend", "Blend"), ("_media", "Cloud / media")];
            let shown = types.iter().find(|t| t.0 == ty || (ty == "_cloud" && t.0 == "_media")).map(|t| t.1).unwrap_or("Diffuse");
            egui::ComboBox::from_id_salt("mat-type").selected_text(shown).show_ui(ui, |ui| {
                for (v, l) in types {
                    ui.selectable_value(&mut pick, v.to_string(), l);
                }
            });
            ui.end_row();
            if pick != ty {
                mat.insert("_type".into(), pick.clone());
                for &(k, _, _, _, d) in material_fields(&pick) {
                    mat.entry(k.to_string()).or_insert_with(|| d.to_string());
                }
                changed = true;
                done = true;
            }
            for &(key, label, min, max, def) in material_fields(mat.get("_type").map(|s| s.as_str()).unwrap_or("_diffuse")) {
                ui.label(theme::dim(label));
                let mut v: f64 = mat.get(key).and_then(|x| x.parse().ok()).unwrap_or(def);
                let r = ui.add(egui::Slider::new(&mut v, min..=max).max_decimals(2));
                if r.changed() {
                    mat.insert(key.into(), format!("{}", (v * 1000.0).round() / 1000.0));
                    changed = true;
                }
                done |= r.drag_stopped() || r.lost_focus();
                ui.end_row();
            }
        });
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
            ui.horizontal_wrapped(|ui| {
                let button = |ui: &mut egui::Ui, ok: bool, g: &str, tip: &str| ui.add_enabled(ok, egui::Button::new(RichText::new(g).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(tip).clicked();
                if button(ui, has, icons::PLUS, "New model, at the camera's target") {
                    self.new_model();
                }
                if button(ui, sel, icons::PENCIL_SIMPLE, "Edit the selected model's voxels, or open the selected group (double-click)") {
                    enter = true;
                }
                if button(ui, sel, icons::CARDS, "Duplicate (Ctrl+D)") {
                    self.duplicate_selected();
                }
                if button(ui, sel, icons::FOLDER_PLUS, "Group the selected objects (Ctrl+G)") {
                    self.group_selected();
                }
                let group = self.editor.objects().iter().any(|&n| self.scene.as_ref().is_some_and(|s| crate::edit::is_group(&s.baker.file, n)));
                if button(ui, group, icons::FOLDER_MINUS, "Ungroup: take the objects out of the selected group (Ctrl+Shift+G)") {
                    self.ungroup_selected();
                }
                let hidden = self.editor.selected.zip(self.scene.as_ref()).is_some_and(|(n, s)| crate::objects::is_hidden(&s.baker.file, n));
                if button(ui, sel, if hidden { icons::EYE_SLASH } else { icons::EYE }, "Hide or show (H)") {
                    self.toggle_hidden();
                }
                if button(ui, sel, icons::TRASH, "Delete (Del)") {
                    self.delete_selected();
                }
            });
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
            ui.horizontal_wrapped(|ui| {
                use crate::edit::Command;
                for (cmd, g, tip, ok) in [
                    (Command::Fill, icons::PAINT_BUCKET, "Fill: every empty cell gets the brush colour", true),
                    (Command::PaintAll, icons::PAINT_ROLLER, "Paint all: every voxel gets the brush colour", true),
                    (Command::Clear, icons::TRASH, "Clear: remove every voxel", true),
                    (Command::Hollow, icons::CUBE_TRANSPARENT, "Hollow: keep only the outer shell", true),
                    (Command::RotateZ, icons::ARROW_CLOCKWISE, "Turn 90° around Z (square models)", square),
                ] {
                    if ui.add_enabled(ok, egui::Button::new(RichText::new(g).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(tip).clicked() {
                        run = Some(cmd);
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                use crate::edit::Command;
                for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
                    if ui.add(egui::Button::new(format!("Flip {name}")).min_size(egui::vec2(0.0, 28.0))).on_hover_text(format!("Mirror the model along {name}")).clicked() {
                        run = Some(Command::Flip(axis));
                    }
                }
                for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
                    if ui.add(egui::Button::new(format!("Loop {name}")).min_size(egui::vec2(0.0, 28.0))).on_hover_text(format!("Shift everything one voxel along {name}, wrapping around")).clicked() {
                        run = Some(Command::Loop(axis));
                    }
                }
            });
            if let Some(cmd) = run {
                self.run_command(cmd);
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(self.editor.can_undo(), egui::Button::new(RichText::new(icons::ARROW_U_UP_LEFT).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Undo (Ctrl+Z)").clicked() {
                self.undo();
            }
            if ui.add_enabled(self.editor.can_redo(), egui::Button::new(RichText::new(icons::ARROW_U_UP_RIGHT).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text("Redo (Ctrl+Y)").clicked() {
                self.redo();
            }
        });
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
        let choice = |ui: &mut egui::Ui, g: &str, tip: &str, on: bool| icon(ui, g, tip, on).clicked();
        ui.label(RichText::new("Mode").text_style(egui::TextStyle::Heading));
        ui.horizontal_wrapped(|ui| {
            let mut modes = vec![
                (Brush::Geometry, icons::LINE_SEGMENT, "Geometry (L): lines, rectangles and circles"),
                (Brush::Voxel, icons::SQUARE, "Voxel (V): a brush of any size, square or round, flat or solid. - and + change its size"),
                (Brush::Face, icons::ARROW_FAT_LINES_UP, "Face (F): a flat face of the model; drag to pull it out (Attach) or push it in (Erase)"),
                (Brush::Box, icons::CUBE, "Box (B): drag a flat box out on a face, corner to corner"),
            ];
            if self.editor.clip.is_some() {
                modes.push((Brush::Pattern, icons::STAMP, "Pattern (T): stamp the copied voxels (Ctrl+C, then Ctrl+V)"));
            }
            for (b, g, tip) in modes {
                if choice(ui, g, tip, draws && self.editor.brush == b) {
                    self.editor.brush = b;
                    if !self.editor.tool.draws() {
                        self.editor.tool = Tool::Attach;
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            for (t, name, tip) in [(Tool::Attach, "Attach", "Attach (A): add voxels"), (Tool::Erase, "Erase", "Erase (E): remove voxels"), (Tool::Paint, "Paint", "Paint (P): recolour voxels")] {
                let on = self.editor.tool == t;
                let mut b = egui::Button::new(RichText::new(name).color(if on { theme::WELL } else { theme::INK })).min_size(egui::vec2(64.0, 28.0));
                if on {
                    b = b.fill(theme::LIVE);
                }
                if ui.add(b).on_hover_text(tip).clicked() {
                    self.editor.tool = t;
                }
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Tools").text_style(egui::TextStyle::Heading));
        ui.horizontal_wrapped(|ui| {
            for (t, g, tip) in [
                (Tool::Transform, icons::ARROWS_OUT_CARDINAL, "Transform: move / loop, scale, wrap or rotate the selection (or the whole model)"),
                (Tool::Marquee, icons::SELECTION, "Marquee select (M): a rectangle, the voxel brush, or a box through the model. Shift adds, Shift + Alt takes away"),
                (Tool::RegionSelect, icons::MAGIC_WAND, "Region select (N): a colour's voxels, or the connected voxels of one colour. Shift adds, Shift + Alt takes away"),
                (Tool::Pick, icons::EYEDROPPER, "Pick a voxel's colour (Alt + click, with any tool)"),
                (Tool::RegionRemove, icons::TRASH, "Region remove: delete a colour's voxels, or the connected voxels of one colour"),
                (Tool::RegionReplace, icons::PAINT_BUCKET, "Region replace: recolour a colour's voxels, or the connected voxels of one colour, with the brush colour"),
            ] {
                if choice(ui, g, tip, self.editor.tool == t) {
                    self.editor.tool = t;
                }
            }
        });
        ui.add_space(4.0);
        // The options of what's in use.
        let o = &mut self.editor.opts;
        let mut pattern = false;
        match self.editor.tool {
            Tool::Attach | Tool::Erase | Tool::Paint => match self.editor.brush {
                Brush::Geometry => {
                    ui.label(theme::dim("Geometry"));
                    ui.horizontal(|ui| {
                        for (s, g, tip) in [(Shape::Line, icons::LINE_SEGMENT, "Line"), (Shape::Rect, icons::SQUARE, "Rectangle"), (Shape::Circle, icons::CIRCLE, "Circle, from its middle")] {
                            if choice(ui, g, tip, o.shape == s) {
                                o.shape = s;
                            }
                        }
                    });
                    ui.checkbox(&mut o.project, "Project onto the model").on_hover_text("Draw on the model's surface as you see it, instead of flat on the face you started on");
                }
                Brush::Voxel => {
                    ui.label(theme::dim("Voxel"));
                    ui.add(egui::Slider::new(&mut o.size, 1..=64).text("size")).on_hover_text("How many voxels across (- and +)");
                    ui.horizontal(|ui| {
                        if choice(ui, icons::SQUARE, "Square", !o.round) {
                            o.round = false;
                        }
                        if choice(ui, icons::CIRCLE, "Round", o.round) {
                            o.round = true;
                        }
                        ui.add_space(8.0);
                        for (solid, name, tip) in [(false, "2D", "Flat on the face"), (true, "3D", "A solid ball or cube")] {
                            if ui.selectable_label(o.solid == solid, name).on_hover_text(tip).clicked() {
                                o.solid = solid;
                            }
                        }
                    });
                }
                Brush::Face => {
                    ui.label(theme::dim("Face"));
                    ui.horizontal(|ui| {
                        for (c, name, tip) in [(true, "Colour", "Only the face's colour joins the region"), (false, "Geo", "Any colour joins: the face's shape alone")] {
                            if ui.selectable_label(o.face_colour == c, name).on_hover_text(tip).clicked() {
                                o.face_colour = c;
                            }
                        }
                        ui.add_space(8.0);
                        for (e, name, tip) in [(false, "4", "Joined through edges"), (true, "8", "Joined through corners too")] {
                            if ui.selectable_label(o.face_eight == e, name).on_hover_text(tip).clicked() {
                                o.face_eight = e;
                            }
                        }
                    });
                }
                Brush::Box => {
                    ui.label(theme::dim("Drag from corner to corner on a face"));
                }
                Brush::Pattern => pattern = true,
            },
            Tool::Transform => {
                ui.label(theme::dim("Transform"));
                ui.horizontal(|ui| {
                    for (k, g, tip) in [
                        (TransformKind::Move, icons::ARROWS_OUT_CARDINAL, "Move: drag across the face (Shift: along it; Ctrl: loop round the model's edges)"),
                        (TransformKind::Scale, icons::ARROWS_OUT, "Scale: drag to stretch (Shift: from both sides)"),
                        (TransformKind::Wrap, icons::REPEAT, "Wrap: drag to shift, wrapping round the model's edges (Shift: along the face)"),
                        (TransformKind::Rotate, icons::ARROW_CLOCKWISE, "Rotate: drag round to turn a quarter at a time about the face's axis"),
                    ] {
                        if choice(ui, g, tip, o.transform == k) {
                            o.transform = k;
                        }
                    }
                });
                ui.label(theme::dim("Works on the selection, or the whole model. Drag from a face; Ctrl+Z undoes."));
            }
            Tool::Marquee => {
                ui.label(theme::dim("Marquee"));
                ui.horizontal(|ui| {
                    for (k, g, tip) in [(MarqueeKind::Rect, icons::RECTANGLE_DASHED, "Rectangle (R): everything inside it on screen, front to back"), (MarqueeKind::Brush, icons::PAINT_BRUSH, "Brush: paint the selection with the voxel brush"), (MarqueeKind::Box, icons::CUBE_TRANSPARENT, "Box: a rectangle on a face, all the way through the model")] {
                        if choice(ui, g, tip, o.marquee == k) {
                            o.marquee = k;
                        }
                    }
                });
                if o.marquee == MarqueeKind::Brush {
                    ui.add(egui::Slider::new(&mut o.size, 1..=64).text("size"));
                }
            }
            Tool::RegionSelect | Tool::RegionRemove | Tool::RegionReplace => {
                ui.label(theme::dim("Region"));
                ui.horizontal(|ui| {
                    if choice(ui, icons::PALETTE, "Same palette colour: every voxel of that colour", o.same_colour) {
                        o.same_colour = true;
                    }
                    if choice(ui, icons::SHARE_NETWORK, "Connected region: the voxels of that colour joined to the one clicked", !o.same_colour) {
                        o.same_colour = false;
                    }
                });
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
            ui.horizontal_wrapped(|ui| {
                for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
                    if ui.add(egui::Button::new(format!("{} {name}", icons::ARROW_CLOCKWISE)).min_size(egui::vec2(0.0, 28.0))).on_hover_text(format!("Turn the pattern a quarter turn about {name}")).clicked() {
                        self.editor.pattern_rot[axis] = (self.editor.pattern_rot[axis] + 1) % 4;
                    }
                }
            });
            ui.checkbox(&mut self.editor.pattern_brush_colour, "Brush colour").on_hover_text("Stamp in the brush colour instead of the copied colours");
        }
        // The selection's commands, when there is one or a selecting tool is in use.
        if !self.editor.selection.is_empty() || matches!(self.editor.tool, Tool::Marquee | Tool::RegionSelect) {
            ui.add_space(4.0);
            ui.label(theme::dim(format!("Selection: {}", self.editor.selection.len())));
            let mut act = None;
            ui.horizontal_wrapped(|ui| {
                for (name, tip, k) in [("All", "Select every voxel (Ctrl+A)", 0), ("None", "Deselect (Ctrl+Shift+A, Esc)", 1), ("Invert", "Swap selected and unselected (Ctrl+I)", 2), ("Delete", "Delete the selected voxels (Del)", 3)] {
                    if ui.add(egui::Button::new(name).min_size(egui::vec2(0.0, 26.0))).on_hover_text(tip).clicked() {
                        act = Some(k);
                    }
                }
            });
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
        ui.horizontal_wrapped(|ui| {
            for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
                let on = self.editor.mirror[axis];
                let mut b = egui::Button::new(RichText::new(*name).color(if on { theme::WELL } else { theme::INK })).min_size(egui::vec2(30.0, 28.0));
                if on {
                    b = b.fill(theme::LIVE);
                }
                if ui.add(b).on_hover_text(format!("Mirror across the model's middle along {name}")).clicked() {
                    self.editor.mirror[axis] = !on;
                }
            }
        });
        self.clip_buttons(ui, crate::clip::Area::View, true, self.editor.clip.is_some(), "voxels (the selection, or the whole model)");
    }

    /// How the Model view draws the scene (MagicaVoxel's display switches).
    /// Cut, Copy and Paste buttons for `area` (what they act on is named in the tips).
    fn clip_buttons(&mut self, ui: &mut egui::Ui, area: crate::clip::Area, can_copy: bool, can_paste: bool, what: &str) {
        use crate::clip::Cmd;
        let mut cmd = None;
        ui.horizontal_wrapped(|ui| {
            for (c, g, name, key, ok) in [(Cmd::Cut, icons::SCISSORS, "Cut", "X", can_copy), (Cmd::Copy, icons::COPY, "Copy", "C", can_copy), (Cmd::Paste, icons::CLIPBOARD, "Paste", "V", can_paste)] {
                if ui.add_enabled(ok, egui::Button::new(RichText::new(g).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(format!("{name} {what} (Ctrl+{key})")).clicked() {
                    cmd = Some(c);
                }
            }
        });
        if let Some(c) = cmd {
            self.clipboard(area, c, None);
        }
    }

    pub fn right_column(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            section(ui, "Outliner", true, |ui| self.outliner(ui));
            section(ui, "Selection", true, |ui| self.selection(ui));
            let mut c = Changed::default();
            section(ui, "Camera", false, |ui| c |= schema::show(ui, &mut self.settings, &schema::CAMERA));
            self.apply(c);
        });
    }

    /// Next to Model / Render: the Model view's display switches, or the Render view's
    /// overlays, Output menu, Save image and Render animation.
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
                let mut changed = false;
                changed |= toggle(ui, &mut self.settings, "view.grid", true, icons::GRID_FOUR, "Grid", "Lines on the ground every voxel and every 16");
                changed |= toggle(ui, &mut self.settings, "view.ground", true, icons::SQUARE_HALF, "Ground", "The ground plane under the scene (the render has its own, under Ground and fog)");
                changed |= toggle(ui, &mut self.settings, "view.edges", true, icons::SQUARES_FOUR, "Edges", "Thin dark lines between voxels");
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
                let b = ui.add(egui::Button::new(format!("{} Output  {w} × {h}", icons::SLIDERS_HORIZONTAL)).selected(self.output_open)).on_hover_text("Output: image size, preview size, samples, export size and frames");
                if b.clicked() {
                    self.output_open = !self.output_open;
                }
                if self.output_open {
                    let ctx = ui.ctx().clone();
                    let area = egui::Area::new(egui::Id::unique("output-panel")).order(egui::Order::Foreground).fixed_pos(b.rect.left_bottom() + egui::vec2(0.0, 4.0)).show(&ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_min_width(300.0);
                            c |= schema::show(ui, &mut self.settings, &schema::OUTPUT);
                            self.export_ui(ui);
                        });
                    });
                    // Close on Escape, or a click outside it (not in one of its dropdowns).
                    let outside = ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p) && !b.rect.contains(p)));
                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || (outside && !egui::Popup::is_any_open(&ctx)) {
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
    /// path-traced frame at the export size.
    fn save_image_button(&mut self, ui: &mut egui::Ui) {
        let can = self.scene.is_some() && self.export.is_none();
        let tip = if self.view == View::Model { "Save image: the Model view as it is now, at its size on screen, as a PNG" } else { "Save image: render this frame through the camera at the export size (Output) and save a PNG" };
        if ui.add_enabled(can, egui::Button::new(RichText::new(icons::CAMERA).size(16.0)).min_size(egui::vec2(30.0, 28.0))).on_hover_text(tip).clicked() {
            self.save_image();
        }
    }

    fn export_ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("export").num_columns(2).spacing([12.0, 6.0]).min_col_width(92.0).show(ui, |ui| {
            ui.label(theme::dim("Export size"));
            egui::ComboBox::from_id_salt("export-scale").selected_text(format!("{:.0}%", self.export_scale * 100.0)).show_ui(ui, |ui| {
                for k in [0.25, 0.5, 1.0, 2.0] {
                    ui.selectable_value(&mut self.export_scale, k, format!("{:.0}%", k * 100.0));
                }
            });
            ui.end_row();
            let end = self.timeline_end();
            if end > 0 {
                ui.label(theme::dim("Frames"));
                ui.horizontal(|ui| {
                    let (mut a, mut b) = (self.export_range.0.clamp(0, end), if self.export_range.1 < 0 { end } else { self.export_range.1.min(end) });
                    ui.add(egui::DragValue::new(&mut a).range(0..=end));
                    ui.label("to");
                    ui.add(egui::DragValue::new(&mut b).range(a..=end));
                    self.export_range = (a, if b == end { -1 } else { b });
                });
                ui.end_row();
            }
        });
        let (w, h) = magic_prism::settings::output_size(&{
            let mut s = magic_prism::settings::Snapshot(self.settings.0.clone());
            s.set("out.previewScale", json!(self.export_scale));
            s
        });
        ui.label(theme::dim(format!("{w} × {h} pixels")));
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
        ui.label(theme::dim(format!("{} items · double-click to open or edit", outliner::count(&s.outline))));
        let current: Vec<i32> = match &self.editor.editing {
            Some(e) => vec![e.node],
            None => self.editor.objects(),
        };
        let mut action = None;
        let shown = egui::ScrollArea::vertical().id_salt("outline").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| outliner::show(ui, &s.outline, &current, &mut vec![], &mut action));
        self.clips.hover_rect(ui, shown.inner_rect, crate::clip::Area::Outliner);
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
                    self.editor.select_add(node);
                } else {
                    self.editor.focus = focus;
                    self.editor.select_only(Some(node));
                }
            }
            outliner::Action::Command(path, c) => {
                self.editor.editing = None;
                self.editor.focus = path[..path.len() - 1].to_vec();
                // Right-clicking one of several selected objects acts on them all.
                let last = *path.last().unwrap();
                if !self.editor.objects().contains(&last) {
                    self.editor.select_only(Some(last));
                }
                use crate::clip::{Area, Cmd};
                match c {
                    outliner::Command::Cut => self.clipboard(Area::Outliner, Cmd::Cut, None),
                    outliner::Command::Copy => self.clipboard(Area::Outliner, Cmd::Copy, None),
                    outliner::Command::Paste => self.clipboard(Area::Outliner, Cmd::Paste, None),
                    outliner::Command::Duplicate => self.duplicate_selected(),
                    outliner::Command::Delete => self.delete_selected(),
                }
            }
            outliner::Action::Enter(path) => {
                self.editor.editing = None;
                self.editor.focus = path[..path.len() - 1].to_vec();
                self.editor.enter(&s.baker, *path.last().unwrap());
                self.frame_selected();
            }
        }
        self.model_dirty = true;
    }

    fn selection(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.scene else { return };
        let node = self.editor.editing.as_ref().map(|e| e.node).or(self.editor.selected);
        let Some(node) = node else {
            ui.label(theme::dim("Nothing selected. Click something in the Model view."));
            return;
        };
        let file = &s.baker.file;
        egui::Grid::new("sel").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(theme::dim("Name"));
            ui.label(edit::name_of(file, node));
            ui.end_row();
            ui.label(theme::dim("Kind"));
            ui.label(if edit::is_group(file, node) { "Group" } else { "Model" });
            ui.end_row();
            if let Some((lo, hi)) = s.bounds.get(&node) {
                ui.label(theme::dim("Size"));
                ui.label(format!("{} × {} × {}", hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1));
                ui.end_row();
                ui.label(theme::dim("From"));
                ui.label(format!("{}, {}, {}", lo[0], lo[1], lo[2]));
                ui.end_row();
            }
            if let Some(e) = &self.editor.editing {
                ui.label(theme::dim("Voxels"));
                ui.label(format!("{}", file.models[e.model].voxels.len()));
                ui.end_row();
            }
        });
        // Resizing the model being edited.
        if let Some(e) = &self.editor.editing {
            let id = ui.make_persistent_id(("resize", e.model));
            let mut size: [i32; 3] = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || e.size));
            if ui.data(|d| d.get_temp::<usize>(id.with("m"))) != Some(e.model) {
                size = e.size;
                ui.data_mut(|d| d.insert_temp(id.with("m"), e.model));
            }
            let mut apply = false;
            ui.horizontal(|ui| {
                ui.label(theme::dim("Resize"));
                for v in size.iter_mut() {
                    ui.add(egui::DragValue::new(v).range(1..=256));
                }
                apply = ui.add_enabled(size != e.size, egui::Button::new("Apply")).on_hover_text("Change the model's size (up to 256). It grows or shrinks on the far side; voxels stay where they are.").clicked();
            });
            ui.data_mut(|d| d.insert_temp(id, size));
            if apply {
                self.resize_editing(size);
            }
        }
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
            let pers = self.settings.string("cam.projection", "pers") == "pers";
            let yaw = self.settings.num("cam.yaw", -135.0);
            let iso = !pers && (self.settings.num("cam.pitch", 30.0) - 35.26).abs() < 0.1 && ((yaw.rem_euclid(90.0)) - 45.0).abs() < 0.1;
            if icon(ui, icons::PERSPECTIVE, "Perspective: things further away look smaller", pers).clicked() {
                self.settings.set("cam.projection", json!("pers"));
                self.changed();
            }
            if icon(ui, icons::SQUARE, "Orthographic: parallel lines stay parallel", !pers && !iso).clicked() {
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
            let c = ui.add(egui::DragValue::new(&mut v).speed(speed).range(range).max_decimals(1)).on_hover_text(tip).changed();
            if c {
                s.set(key, json!(v));
            }
            c
        }
        const GAP: f32 = 18.0;
        fn fit(ui: &mut egui::Ui, width: f32) {
            if ui.available_size_before_wrap().x < width {
                ui.end_row();
            }
        }
        let pers = self.settings.string("cam.projection", "pers") == "pers";
        let s = &mut self.settings;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // Turning: yaw and pitch.
            ui.horizontal(|ui| {
                changed |= scrub(ui, icons::ARROWS_CLOCKWISE, "Yaw (turn around)", "cam.yaw", -135.0, 0.5, -180.0..=180.0, s);
                changed |= scrub(ui, icons::ARROWS_VERTICAL, "Pitch (look up or down)", "cam.pitch", 30.0, 0.5, -89.0..=89.0, s);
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
                changed |= scrub(ui, icons::APERTURE, "Aperture (depth of field; 0 = everything sharp)", "cam.aperture", 0.0, 0.02, 0.0..=10.0, s);
                changed |= scrub(ui, icons::CIRCLE_HALF, "Focus distance (0 = the target)", "cam.focus", 0.0, 1.0, 0.0..=5000.0, s);
            });
        });
        if changed {
            self.changed();
        }
    }

    /// The camera fields saved by Export camera.
    const CAMERA_KEYS: [&'static str; 9] = ["cam.projection", "cam.target", "cam.yaw", "cam.pitch", "cam.distance", "cam.fov", "cam.orthoSize", "cam.aperture", "cam.focus"];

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
                if ui.small_button("Log").on_hover_text("What the app has been doing (also readable by the assistant)").clicked() {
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
        "_emit" => &[("_emit", "Emission", 0.0, 1.0, 0.5), ("_flux", "Power", 0.0, 4.0, 1.0)],
        "_blend" => &[("_trans", "Transparent", 0.0, 1.0, 0.5), ("_rough", "Rough", 0.0, 1.0, 0.1), ("_metal", "Metal", 0.0, 1.0, 0.0), ("_ri", "IOR", 1.0, 3.0, 1.3), ("_d", "Density", 0.0, 1.0, 0.0)],
        "_media" | "_cloud" => &[("_d", "Density", 0.0, 1.0, 0.5), ("_g", "Glow", -0.9, 0.9, 0.0)],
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
