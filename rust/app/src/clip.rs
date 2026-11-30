//! Cut, copy and paste, for whatever the mouse is over: voxels while editing a model, objects in
//! the view or the outliner, a palette colour, timeline keys, or the camera. Ctrl+C / X / V and
//! the Cut / Copy / Paste buttons and menus all come here. Text fields keep their own (the app
//! doesn't take the keys while one is being typed in).
//!
//! Colours and cameras also go onto the system clipboard as text (#rrggbb, camera JSON), so they
//! can be pasted into other programs or another Magic Mirror. For the rest the system clipboard
//! just gets a short note, which is what makes the next Ctrl+V arrive as a paste.

use crate::app::MirrorApp;
use crate::objects::Fragment;
use eframe::egui;
use magic_prism::vox::Dict;

/// The part of the window the mouse is over, which decides what the clipboard keys act on.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Area {
    #[default]
    Other,
    View,
    Outliner,
    Palette,
    Timeline,
    Camera,
}

/// What was copied last in the view (voxels and objects share Ctrl+V there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Last {
    Voxels,
    Objects,
}

#[derive(Default)]
pub struct Clips {
    pub objects: Option<Fragment>,
    pub colour: Option<([u8; 4], Option<Dict>)>,
    pub last: Option<Last>,
    /// The area under the mouse last frame, and the one being found this frame.
    pub area: Area,
    next: Area,
    /// Text to put on the system clipboard at the end of the frame.
    pub outgoing: Option<String>,
}

impl Clips {
    /// Call at the start of a frame.
    pub fn begin_frame(&mut self) {
        self.area = self.next;
        self.next = Area::Other;
    }

    /// Mark `ui`'s area as `area` if the mouse is over it.
    pub fn hover(&mut self, ui: &egui::Ui, area: Area) {
        // The whole space given to `ui` (its min_rect is still empty when this is called first).
        if ui.rect_contains_pointer(ui.max_rect()) {
            self.next = area;
        }
    }

    /// Mark a rectangle as `area` if the mouse is over it.
    pub fn hover_rect(&mut self, ui: &egui::Ui, rect: egui::Rect, area: Area) {
        if ui.rect_contains_pointer(rect) {
            self.next = area;
        }
    }
}

/// The three clipboard commands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Cut,
    Copy,
    Paste,
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// "#rrggbb", "rrggbb", "#rgb" or "r g b" (0-255) as a colour.
pub fn parse_colour(text: &str) -> Option<[u8; 3]> {
    let t = text.trim();
    let h = t.trim_start_matches('#');
    if h.chars().all(|c| c.is_ascii_hexdigit()) {
        let v = |s: &str| u8::from_str_radix(s, 16).ok();
        return match h.len() {
            6 => Some([v(&h[0..2])?, v(&h[2..4])?, v(&h[4..6])?]),
            3 => Some([v(&h[0..1])? * 17, v(&h[1..2])? * 17, v(&h[2..3])? * 17]),
            _ => None,
        };
    }
    let n: Vec<u8> = t.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    (n.len() == 3).then(|| [n[0], n[1], n[2]])
}

impl MirrorApp {
    /// Where the clipboard keys act now.
    pub fn clip_area(&self) -> Area {
        if self.over_view {
            Area::View
        } else {
            self.clips.area
        }
    }

    /// Run a clipboard command on `area`. `text` is what Ctrl+V brought from the system clipboard.
    pub fn clipboard(&mut self, area: Area, cmd: Cmd, text: Option<&str>) {
        let editing = self.editor.editing.is_some();
        match (area, cmd) {
            (Area::View, _) if editing => {
                match cmd {
                    Cmd::Copy => self.copy(),
                    Cmd::Cut => self.cut(),
                    Cmd::Paste => self.paste(),
                }
                if cmd != Cmd::Paste {
                    self.clips.last = Some(Last::Voxels);
                    self.clips.outgoing = Some("Magic Mirror voxels".into());
                }
            }
            (Area::View | Area::Outliner, Cmd::Copy) => self.copy_objects(),
            (Area::View | Area::Outliner, Cmd::Cut) => self.cut_objects(),
            (Area::View | Area::Outliner, Cmd::Paste) => {
                if self.clips.last == Some(Last::Voxels) && self.editor.clip.is_some() {
                    self.paste();
                } else {
                    self.paste_objects();
                }
            }
            (Area::Palette, Cmd::Copy | Cmd::Cut) => self.copy_colour(),
            (Area::Palette, Cmd::Paste) => self.paste_colour(text),
            (Area::Camera, Cmd::Copy | Cmd::Cut) => self.copy_camera(),
            (Area::Camera, Cmd::Paste) => self.paste_camera(text),
            (Area::Timeline | Area::Other, Cmd::Copy) => {
                if !self.tl.keys.is_empty() {
                    self.copy_keys();
                    self.clips.outgoing = Some(format!("{} Magic Mirror keys", self.tl.clip.len()));
                }
            }
            (Area::Timeline | Area::Other, Cmd::Cut) => {
                if !self.tl.keys.is_empty() {
                    self.copy_keys();
                    self.clips.outgoing = Some(format!("{} Magic Mirror keys", self.tl.clip.len()));
                    self.delete_selected_keys();
                }
            }
            (Area::Timeline | Area::Other, Cmd::Paste) => {
                if !self.tl.clip.is_empty() {
                    self.paste_keys();
                } else if area == Area::Timeline {
                    self.say("No keys copied yet: select keys on the timeline, then Ctrl+C");
                }
            }
        }
    }

    // ---- Objects ----

    pub fn copy_objects(&mut self) {
        let Some(s) = &self.scene else { return };
        if self.editor.editing.is_some() {
            return self.say("Leave the model (Esc) to copy whole objects");
        }
        let roots = self.editor.objects();
        if roots.is_empty() {
            return self.say("Select objects to copy");
        }
        let frag = crate::objects::extract(&s.baker.file, &roots);
        let n = frag.roots.len();
        self.clips.objects = Some(frag);
        self.clips.last = Some(Last::Objects);
        self.clips.outgoing = Some(format!("{n} Magic Mirror object{}", if n == 1 { "" } else { "s" }));
        self.say(format!("Copied {n} object{}: Ctrl+V pastes {} in the same place (into the open group)", if n == 1 { "" } else { "s" }, if n == 1 { "it" } else { "them" }));
    }

    pub fn cut_objects(&mut self) {
        if self.editor.editing.is_some() || self.editor.objects().is_empty() {
            return self.copy_objects();
        }
        let n = self.editor.objects().len();
        self.copy_objects();
        self.delete_selected();
        self.say(format!("Cut {n} object{}: Ctrl+V puts {} back (into the open group)", if n == 1 { "" } else { "s" }, if n == 1 { "it" } else { "them" }));
    }

    pub fn paste_objects(&mut self) {
        let Some(frag) = self.clips.objects.clone() else {
            return self.say("No objects copied yet: select some, then Ctrl+C");
        };
        if self.editor.editing.is_some() {
            return self.say("Leave the model (Esc) to paste objects");
        }
        let focus = self.editor.focus.clone();
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        let new = crate::objects::insert(&mut s.baker.file, &focus, &frag);
        if new.is_empty() {
            return;
        }
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.select_only(new.first().copied());
        self.editor.also = new[1..].to_vec();
        self.graph_changed(true);
        self.say(format!("Pasted {} object{}: drag or use the arrow keys to move", new.len(), if new.len() == 1 { "" } else { "s" }));
    }

    // ---- Palette ----

    pub fn copy_colour(&mut self) {
        let Some(s) = &self.scene else { return };
        let i = self.editor.color as usize;
        let c = s.baker.file.palette[i];
        let m = s.baker.file.materials.get(&(i as i32)).cloned();
        self.clips.colour = Some((c, m));
        self.clips.outgoing = Some(hex(c));
        self.say(format!("Copied colour {i} ({}) and its material", hex(c)));
    }

    /// Paste onto the selected palette entry: the copied colour and material, or a colour typed
    /// elsewhere (#rrggbb) with the entry's material kept.
    pub fn paste_colour(&mut self, text: Option<&str>) {
        let i = self.editor.color as usize;
        let Some(s) = &mut self.scene else { return };
        let from_text = text.and_then(parse_colour);
        let (color, material) = match (&self.clips.colour, from_text) {
            // The system clipboard still holds what we copied: take its material too.
            (Some((c, m)), Some(rgb)) if rgb == [c[0], c[1], c[2]] => (*c, m.clone()),
            (_, Some(rgb)) => ([rgb[0], rgb[1], rgb[2], s.baker.file.palette[i][3]], s.baker.file.materials.get(&(i as i32)).cloned()),
            (Some((c, m)), None) => (*c, m.clone()),
            (None, None) => return self.say("No colour copied yet"),
        };
        self.editor.set_palette(&mut s.baker.file, i, color, material);
        self.editor.seal_palette();
        self.palette_changed();
        self.say(format!("Pasted {} onto colour {i}", hex(color)));
    }

    // ---- Camera ----

    pub fn copy_camera(&mut self) {
        let doc = self.camera_doc();
        self.clips.outgoing = Some(serde_json::to_string_pretty(&doc).unwrap_or_default());
        let n = doc["keys"].as_array().map(|k| k.len()).unwrap_or(0);
        self.say(if n > 0 { format!("Copied the camera and its {n} keys") } else { "Copied the camera".to_string() });
    }

    pub fn paste_camera(&mut self, text: Option<&str>) {
        let Some(doc) = text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()).filter(|d| d["camera"].is_object()) else {
            return self.say("The clipboard doesn't hold a camera: copy one first (camera bar, or Ctrl+C over it)");
        };
        self.apply_camera_doc(&doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_from_text() {
        assert_eq!(parse_colour("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_colour("FF8000"), Some([255, 128, 0]));
        assert_eq!(parse_colour("#f80"), Some([255, 136, 0]));
        assert_eq!(parse_colour("255, 128, 0"), Some([255, 128, 0]));
        assert_eq!(parse_colour("hello"), None);
    }
}
