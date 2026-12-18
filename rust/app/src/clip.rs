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
    /// Timeline keys (Ctrl+V over the timeline pastes objects when they were copied last).
    Keys,
}

#[derive(Default)]
pub struct Clips {
    pub objects: Option<Fragment>,
    /// Copied palette colours with their materials, by offset from the first one copied (a run
    /// keeps its gaps when pasted).
    pub colours: Vec<(u8, [u8; 4], Option<Dict>)>,
    pub last: Option<Last>,
    /// The area under the mouse last frame, and the one being found this frame.
    pub area: Area,
    next: Area,
    /// Text to put on the system clipboard at the end of the frame.
    pub outgoing: Option<String>,
    /// The file the copied objects came from: pasted into another file, their colours are
    /// matched into its palette so they keep their look.
    pub objects_from: Option<std::path::PathBuf>,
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
        // While editing a model the clipboard keys act on its voxels wherever the mouse is,
        // except over the palette, the camera bar, and the timeline when keys are what's in play.
        let keys_in_play = match cmd {
            Cmd::Paste => self.clips.last == Some(Last::Keys) && !self.tl.clip.is_empty(),
            _ => !self.tl.keys.is_empty(),
        };
        let voxels = editing
            && (cmd != Cmd::Paste || self.editor.clip.is_some() || self.clips.objects.is_none())
            && match area {
                Area::View | Area::Outliner => true,
                Area::Timeline | Area::Other => !keys_in_play,
                Area::Palette | Area::Camera => false,
            };
        match (area, cmd) {
            (_, _) if voxels => {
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
            // Over the timeline with no keys selected: the selected objects (rows).
            (Area::Timeline, Cmd::Copy) if self.tl.keys.is_empty() && !self.editor.objects().is_empty() => self.copy_objects(),
            (Area::Timeline, Cmd::Cut) if self.tl.keys.is_empty() && !self.editor.objects().is_empty() => self.cut_objects(),
            (Area::Timeline | Area::Other, Cmd::Copy) => {
                if !self.tl.keys.is_empty() {
                    self.copy_keys();
                    self.clips.last = Some(Last::Keys);
                    self.clips.outgoing = Some(format!("{} Magic Mirror keys", self.tl.clip.len()));
                }
            }
            (Area::Timeline | Area::Other, Cmd::Cut) => {
                if !self.tl.keys.is_empty() {
                    self.copy_keys();
                    self.clips.last = Some(Last::Keys);
                    self.clips.outgoing = Some(format!("{} Magic Mirror keys", self.tl.clip.len()));
                    self.delete_selected_keys();
                }
            }
            // Objects copied last (or no keys copied): paste the objects, onto the current layer
            // (cut, click a layer row, Ctrl+V with the mouse still over the timeline).
            (Area::Timeline | Area::Other, Cmd::Paste) if self.clips.objects.is_some() && !editing && (self.clips.last == Some(Last::Objects) || self.tl.clip.is_empty()) => self.paste_objects(),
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
        self.clips.objects_from = Some(s.path.clone());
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

    /// Paste the copied objects into the open group, or at the top level onto the current
    /// layer (layers.rs) when one has been picked.
    pub fn paste_objects(&mut self) {
        self.paste_objects_onto(self.paste_target());
    }

    /// Paste the copied objects; at the top level onto `layer` when one is given (one undo step).
    pub fn paste_objects_onto(&mut self, layer: Option<i32>) {
        let Some(frag) = self.clips.objects.clone() else {
            return self.say("No objects copied yet: select some, then Ctrl+C");
        };
        if self.editor.editing.is_some() {
            return self.say("Leave the model (Esc) to paste objects");
        }
        let focus = self.editor.focus.clone();
        let Some(s) = &mut self.scene else { return };
        // From another file: its colours go where they look the same (see libstore). In the
        // file it was copied in, it keeps its colour indices, as it always has.
        let mut frag = frag;
        if self.clips.objects_from.as_ref() == Some(&s.path) {
            frag.palette.clear();
        }
        let layer = layer.filter(|_| focus.is_empty());
        let Some(done) = crate::layers::paste(&mut self.editor, &mut s.baker.file, &focus, &frag, layer) else { return };
        let new = done.roots;
        if new.is_empty() {
            return;
        }
        s.frames = magic_prism::scene::animation_length(&s.baker.file);
        if done.added > 0 {
            self.palette_changed();
        }
        let (onto, locked) = crate::layers::onto_words(&self.scene.as_ref().unwrap().baker.file, &self.editor.locked_layers, layer);
        if locked {
            // (They can't be selected on a locked layer.)
            self.editor.select_only(None);
        } else {
            self.editor.select_only(new.first().copied());
            self.editor.also = new[1..].to_vec();
        }
        self.graph_changed(true);
        let colours = match (done.added, done.nearest) {
            (0, 0) => String::new(),
            (a, 0) => format!(" ({a} colour{} added to the palette)", if a == 1 { "" } else { "s" }),
            (_, n) => format!(" (the palette was full, so {n} colour{} use the nearest one)", if n == 1 { "" } else { "s" }),
        };
        let then = if locked { " (the layer is locked: unlock it to move them)" } else { ": drag or use the arrow keys to move" };
        self.say(format!("Pasted {} object{}{onto}{colours}{then}", new.len(), if new.len() == 1 { "" } else { "s" }));
    }

    // ---- Palette ----

    /// Copy the selected palette colours (and their materials).
    pub fn copy_colour(&mut self) {
        let Some(s) = &self.scene else { return };
        let targets = self.palette_targets();
        let first = targets[0];
        self.clips.colours = targets.iter().map(|&i| (i - first, s.baker.file.palette[i as usize], s.baker.file.materials.get(&(i as i32)).cloned())).collect();
        self.clips.outgoing = Some(self.clips.colours.iter().map(|c| hex(c.1)).collect::<Vec<_>>().join(" "));
        let n = targets.len();
        self.say(if n == 1 { format!("Copied colour {first} ({}) and its material", hex(self.clips.colours[0].1)) } else { format!("Copied {n} colours and their materials") });
    }

    /// Paste onto the selected palette colours. One copied colour goes onto every selected one;
    /// several go onto the same number of selected colours in order, or else as a run from the
    /// first selected one (keeping their spacing). A colour typed elsewhere (#rrggbb) goes onto
    /// every selected colour, keeping their materials.
    pub fn paste_colour(&mut self, text: Option<&str>) {
        let targets = self.palette_targets();
        let Some(s) = &self.scene else { return };
        let file = &s.baker.file;
        let copied = &self.clips.colours;
        let from_text = text.and_then(parse_colour).filter(|rgb| copied.first().is_none_or(|c| *rgb != [c.1[0], c.1[1], c.1[2]]));
        let entries: Vec<(u8, [u8; 4], Option<Dict>)> = if let Some(rgb) = from_text {
            targets.iter().map(|&i| (i, [rgb[0], rgb[1], rgb[2], file.palette[i as usize][3]], file.materials.get(&(i as i32)).cloned())).collect()
        } else if copied.is_empty() {
            return self.say("No colour copied yet");
        } else if copied.len() == 1 {
            targets.iter().map(|&i| (i, copied[0].1, copied[0].2.clone())).collect()
        } else if targets.len() == copied.len() {
            targets.iter().zip(copied).map(|(&i, c)| (i, c.1, c.2.clone())).collect()
        } else {
            let start = targets[0] as usize;
            copied.iter().filter(|c| start + (c.0 as usize) <= 255).map(|c| ((start + c.0 as usize) as u8, c.1, c.2.clone())).collect()
        };
        let n = entries.len();
        let landed: std::collections::BTreeSet<u8> = entries.iter().map(|e| e.0).collect();
        self.set_palette_entries(entries);
        self.editor.name(format!("Paste {n} colour{}", if n == 1 { "" } else { "s" }));
        self.pal.sel = landed;
        self.say(format!("Pasted onto {n} colour{}", if n == 1 { "" } else { "s" }));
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
