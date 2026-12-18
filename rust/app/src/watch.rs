//! Reloading the open file when another program rewrites it (Claude desktop writing the .vox the
//! user has open, a script, MagicaVoxel). About once a second the app looks at the file's
//! modified time and size, and its sidecar's (`<name>.mm.json`: lights, turns, locked layers);
//! no watcher crate, nothing read until something changed.
//!
//! - When they have changed and stayed the same for a look (a writer still busy keeps changing
//!   them), and the scene has no unsaved changes, it is opened again in place, keeping the view:
//!   the camera, Model or Render view, the frame, the open group and the selection (by id and
//!   name, where they still exist) and the current layer. The status line says so.
//! - With unsaved changes nothing is reloaded: a bar under the toolbar offers "Reload (discard
//!   my changes)" or "Keep mine" (which stops asking until the file changes again).
//! - The app's own saves don't count (see `Watch::follow`). A file that can't be read yet (half
//!   written) is tried again at the next looks, and only reported once it has stayed unreadable
//!   for `BROKEN_FOR` seconds. A file that has gone (deleted or renamed) is noted once and the
//!   scene stays open as it is.
//! - A preference (the Recent files menu): "Reload the open file when it changes on disk", on
//!   unless turned off.
//!
//! The decisions are `Watch::look`, `failed` and `keep_mine`, driven by the time and the file's
//! stamps alone, so the tests run them without files, clocks or a window.

use crate::app::MirrorApp;
use crate::edit::Editor;
use eframe::egui;
use magic_prism::scene::SceneBaker;
use magic_prism::vox::{Node, VoxFile};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Seconds between looks at the file.
pub const POLL: f64 = 1.0;
/// How long a changed file may stay unreadable before it is reported.
pub const BROKEN_FOR: f64 = 3.0;
/// The preference's key in the preferences file.
pub const PREF: &str = "reloadOnChange";

/// What a file looks like on disk without reading it: the .vox's modified time (ns) and size,
/// and its sidecar's (None when it has none).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    pub vox: (u128, u64),
    pub side: Option<(u128, u64)>,
}

fn file_stamp(p: &Path) -> Option<(u128, u64)> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Some((t, m.len()))
}

/// The stamp of `path` and its sidecar now; None when the .vox isn't there.
pub fn stamp_of(path: &Path) -> Option<Stamp> {
    Some(Stamp { vox: file_stamp(path)?, side: file_stamp(&crate::sidecar::path_for(path)) })
}

/// What the bar under the toolbar says.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// Changed on disk while the scene has unsaved changes: reload or keep mine?
    Changed,
    /// The file isn't there any more.
    Gone,
    /// Changed on disk, but it can't be read (the reason).
    Broken(String),
}

/// What the app should do after a look.
#[derive(Debug, PartialEq)]
pub enum Act {
    Nothing,
    /// Open it again (no unsaved changes).
    Reload,
    /// Changed, with unsaved changes: the bar now asks.
    Ask,
    /// The file has gone: say so (once).
    Gone,
}

/// The watcher's state (MirrorApp::watch).
#[derive(Default)]
pub struct Watch {
    /// What is being watched: the scene's path, and the address and length of the bytes it was
    /// opened or last saved as. Opening and saving both give the scene new bytes, so a change
    /// here means the app itself has just written or read the file: what's on disk now is
    /// what's open.
    key: Option<(PathBuf, usize, usize)>,
    /// The stamp of what's open.
    known: Option<Stamp>,
    /// A different stamp, and when it was first seen (it must stay put for a look).
    pending: Option<(Stamp, f64)>,
    /// "Keep mine" was chosen for this stamp.
    kept: Option<Stamp>,
    /// A stamp that couldn't be read, and since when.
    broken: Option<(Stamp, f64)>,
    /// Reported as unreadable: not tried again until it changes.
    gave_up: Option<Stamp>,
    pub notice: Option<Notice>,
    last_look: Option<f64>,
    start: Option<Instant>,
}

impl Watch {
    /// Start over on what's open now (`key`, as described there) with its stamp on disk.
    pub fn follow(&mut self, key: Option<(PathBuf, usize, usize)>, known: Option<Stamp>) {
        let start = self.start;
        *self = Watch { key, known, start, ..Default::default() };
    }

    /// Seconds since the watcher started (the clock `look` is given).
    pub fn clock(&mut self) -> f64 {
        self.start.get_or_insert_with(Instant::now).elapsed().as_secs_f64()
    }

    /// Whether it's time for the next look.
    pub fn due(&mut self, now: f64) -> bool {
        if self.last_look.is_some_and(|t| now - t < POLL) {
            return false;
        }
        self.last_look = Some(now);
        true
    }

    /// A look at the file: `seen` its stamp now (None: not there), `dirty` whether the scene has
    /// unsaved changes, `on` the preference.
    pub fn look(&mut self, now: f64, seen: Option<Stamp>, dirty: bool, on: bool) -> Act {
        if !on {
            self.pending = None;
            self.notice = None;
            return Act::Nothing;
        }
        let Some(seen) = seen else {
            self.pending = None;
            if self.notice == Some(Notice::Gone) {
                return Act::Nothing;
            }
            self.notice = Some(Notice::Gone);
            return Act::Gone;
        };
        if self.notice == Some(Notice::Gone) {
            self.notice = None;
        }
        if Some(seen) == self.known {
            // (Written back as it was, or the change undone.)
            self.pending = None;
            self.broken = None;
            self.notice = None;
            return Act::Nothing;
        }
        // Changed: wait until it has stayed the same for a look (a writer may be busy).
        match self.pending {
            Some((p, _)) if p == seen => {}
            _ => {
                self.pending = Some((seen, now));
                return Act::Nothing;
            }
        }
        if self.kept == Some(seen) || self.gave_up == Some(seen) {
            return Act::Nothing;
        }
        if dirty {
            if self.notice == Some(Notice::Changed) {
                return Act::Nothing;
            }
            self.notice = Some(Notice::Changed);
            return Act::Ask;
        }
        Act::Reload
    }

    /// Reading the changed file (stamp `seen`) failed with `error`: it's tried again at the next
    /// looks. True when it has been unreadable for `BROKEN_FOR` seconds: report it (once).
    pub fn failed(&mut self, now: f64, seen: Option<Stamp>, error: &str) -> bool {
        let Some(seen) = seen else { return false };
        let since = match self.broken {
            Some((s, t)) if s == seen => t,
            _ => {
                self.broken = Some((seen, now));
                now
            }
        };
        if now - since < BROKEN_FOR {
            return false;
        }
        self.gave_up = Some(seen);
        self.notice = Some(Notice::Broken(error.to_string()));
        true
    }

    /// "Keep mine": stop asking about this change.
    pub fn keep_mine(&mut self) {
        self.kept = self.pending.map(|p| p.0);
        self.notice = None;
    }
}

/// The preference (on unless turned off).
pub fn reload_on(p: &crate::prefs::Prefs) -> bool {
    p.other.get(PREF).and_then(Value::as_bool).unwrap_or(true)
}

/// The camera settings a reload keeps (the live camera, not its keys).
const CAMERA: [&str; 8] = ["cam.target", "cam.yaw", "cam.pitch", "cam.roll", "cam.distance", "cam.fov", "cam.orthoSize", "cam.projection"];

/// An object as remembered over a reload: its id and its name.
type Named = (i32, String);

/// What a reload keeps of the view.
pub struct Kept {
    camera: Vec<(&'static str, Option<Value>)>,
    slot: Option<i32>,
    time: i32,
    layer: Option<i32>,
    focus: Vec<Named>,
    selected: Vec<Named>,
    editing: Option<Named>,
}

fn named(file: &VoxFile, n: i32) -> Named {
    (n, crate::edit::name_of(file, n))
}

/// The object a remembered one is now: the same id with the same name, or else the object with
/// that name (the lowest id, if several have it). None when neither is there.
pub fn find_again(file: &VoxFile, (id, name): &Named) -> Option<i32> {
    let is_object = |n: &i32| *n != 0 && matches!(file.nodes.get(n), Some(Node::Transform { .. }));
    if is_object(id) && crate::edit::name_of(file, *id) == *name {
        return Some(*id);
    }
    if name.is_empty() {
        return None;
    }
    file.nodes.keys().filter(|n| is_object(n) && crate::edit::name_of(file, **n) == *name).min().copied()
}

/// The open groups, selection and model being edited, as they were before a reload, put back
/// where they still exist: the groups if they're all still there, one inside the other; the
/// selected objects that are in the innermost of them; the model if it is too.
pub fn restore_selection(editor: &mut Editor, baker: &SceneBaker, focus: &[Named], selected: &[Named], editing: Option<&Named>) {
    let file = &baker.file;
    let groups: Option<Vec<i32>> = focus.iter().map(|g| find_again(file, g).filter(|&n| crate::edit::is_group(file, n))).collect();
    let focus = groups.filter(|g| g.last().is_none_or(|&l| crate::tools::path_of(file, l).ok().as_deref() == Some(&g[..]))).unwrap_or_default();
    let here = |n: i32| crate::tools::path_of(file, n).is_ok_and(|p| p[..p.len() - 1] == focus[..]);
    let picked: Vec<i32> = selected.iter().filter_map(|o| find_again(file, o)).filter(|&n| here(n)).collect();
    editor.focus = focus.clone();
    editor.selected = picked.first().copied();
    editor.also = picked.iter().skip(1).copied().collect();
    if let Some(n) = editing.and_then(|e| find_again(file, e)).filter(|&n| here(n) && !crate::edit::is_group(file, n)) {
        editor.enter(baker, n);
    }
    editor.version += 1;
}

impl MirrorApp {
    /// Once a frame: follow what's open, and about once a second look at the file.
    pub fn watch_tick(&mut self, ctx: &egui::Context) {
        let key = self.scene.as_ref().filter(|_| !self.untitled).map(|s| (s.path.clone(), s.bytes.as_ptr() as usize, s.bytes.len()));
        if self.watch.key != key {
            let known = key.as_ref().and_then(|k| stamp_of(&k.0));
            self.watch.follow(key.clone(), known);
        }
        let Some((path, _, _)) = key else { return };
        // (Not while File > Open is reading another file.)
        if self.loading_label().is_some() {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs_f64(POLL));
        let now = self.watch.clock();
        if !self.watch.due(now) {
            return;
        }
        let on = reload_on(&self.prefs.prefs);
        let dirty = on && self.unsaved();
        let name = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        match self.watch.look(now, stamp_of(&path), dirty, on) {
            Act::Nothing => {}
            Act::Reload => {
                self.reload_from_disk(now);
            }
            Act::Ask => self.log.add("file", format!("{name} changed on disk; the scene has unsaved changes ({}), so it wasn't reloaded", self.unsaved_reasons().join(", "))),
            Act::Gone => self.say(format!("{name} isn't on disk any more (deleted or renamed): the scene stays open; save (Ctrl+S) to write it again")),
        }
    }

    /// What a reload keeps of the view.
    pub fn keep_view(&self) -> Kept {
        let file = self.scene.as_ref().map(|s| &s.baker.file);
        let names = |ids: &[i32]| -> Vec<Named> { file.map(|f| ids.iter().map(|&n| named(f, n)).collect()).unwrap_or_default() };
        Kept {
            camera: CAMERA.iter().map(|&k| (k, self.settings.0.get(k).cloned())).collect(),
            slot: self.slot,
            time: self.time,
            layer: self.tl.current_layer,
            focus: names(&self.editor.focus),
            selected: names(&self.editor.objects()),
            editing: self.editor.editing.as_ref().and_then(|e| file.map(|f| named(f, e.node))),
        }
    }

    /// Put back what `keep_view` kept, where it still fits the scene now open.
    pub fn restore_view(&mut self, k: Kept) {
        if k.time <= self.last_frame() {
            self.set_time(k.time);
        }
        for (key, v) in k.camera {
            match v {
                Some(v) => self.settings.set(key, v),
                None => {
                    self.settings.0.remove(key);
                }
            }
        }
        self.slot = k.slot;
        if let Some(s) = &self.scene {
            if let Some(l) = k.layer.filter(|l| s.baker.file.layers.iter().any(|x| x.0 == *l)) {
                self.tl.set_current_layer(Some(l));
            }
            restore_selection(&mut self.editor, &s.baker, &k.focus, &k.selected, k.editing.as_ref());
        }
        self.changed();
    }

    /// Open the file again from disk, keeping the view. A file that can't be read leaves the
    /// scene as it is (and is reported once it has stayed unreadable a while).
    pub fn reload_from_disk(&mut self, now: f64) -> bool {
        let Some(s) = &self.scene else { return false };
        let (path, name) = (s.path.clone(), s.name.clone());
        let seen = stamp_of(&path);
        let read = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| {
            // Still being written while it was read: try again later.
            if stamp_of(&path) != seen {
                Err("it was still being written".to_string())
            } else {
                Ok(b)
            }
        });
        let kept = self.keep_view();
        match read.and_then(|b| self.open_loaded(path.clone(), b, false)) {
            Ok(()) => {
                self.restore_view(kept);
                self.log.add("file", format!("Reloaded {}: changed on disk", path.display()));
                self.say(format!("Reloaded {name}: changed on disk"));
                true
            }
            Err(e) => {
                self.log.detail("file", format!("Couldn't read {} yet: {e}", path.display()));
                if self.watch.failed(now, seen, &e) {
                    self.log.add("error", format!("{} changed on disk but can't be read: {e}", path.display()));
                    self.say(format!("{name} changed on disk but can't be read: the open scene is unchanged"));
                }
                false
            }
        }
    }

    /// The bar under the toolbar, while there is something to say about the file on disk.
    pub fn disk_notice(&mut self, ui: &mut egui::Ui) {
        let Some(n) = self.watch.notice.clone() else { return };
        let name = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let bar = egui::Frame::new().fill(crate::theme::BENCH).inner_margin(egui::Margin::symmetric(16, 4)).stroke(egui::Stroke::new(1.0, crate::theme::RULE));
        egui::Panel::top("disk-notice").frame(bar).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(crate::icons::WARNING).color(crate::theme::LIVE));
                match &n {
                    Notice::Changed => {
                        ui.label(format!("{name} changed on disk, and you have unsaved changes."));
                        if ui.button("Reload (discard my changes)").on_hover_text("Open the file as it is on disk now; your changes since the last save are lost").clicked() {
                            let now = self.watch.clock();
                            self.reload_from_disk(now);
                        }
                        if ui.button("Keep mine").on_hover_text("Keep working on your version (saving writes it over the file). Asks again if the file changes again.").clicked() {
                            self.watch.keep_mine();
                        }
                    }
                    Notice::Gone => {
                        ui.label(format!("{name} isn't on disk any more (deleted or renamed). The scene stays open: save (Ctrl+S) to write it again."));
                        if ui.small_button("OK").clicked() {
                            self.watch.notice = None;
                        }
                    }
                    Notice::Broken(e) => {
                        ui.label(format!("{name} changed on disk but can't be read ({e}). The open scene is unchanged."));
                        if ui.small_button("OK").clicked() {
                            self.watch.notice = None;
                        }
                    }
                }
            });
        });
    }

    /// The preference, at the foot of the Recent files menu.
    pub fn reload_pref_ui(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        let mut on = reload_on(&self.prefs.prefs);
        if ui.checkbox(&mut on, "Reload the open file when it changes on disk").on_hover_text("When another program (Claude, a script, MagicaVoxel) rewrites the open .vox, open it again, keeping the view. With unsaved changes it asks first.").changed() {
            self.prefs.prefs.other.insert(PREF.into(), json!(on));
            self.prefs.touch();
            if !on {
                self.watch.notice = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(t: u128, size: u64) -> Option<Stamp> {
        Some(Stamp { vox: (t, size), side: None })
    }

    /// A watcher following a file opened with stamp (1, 100).
    fn watching() -> Watch {
        let mut w = Watch::default();
        w.follow(Some((PathBuf::from("/s/pond.vox"), 1, 100)), st(1, 100));
        w
    }

    #[test]
    fn a_clean_scene_reloads_once_the_file_has_settled() {
        let mut w = watching();
        assert_eq!(w.look(0.0, st(1, 100), false, true), Act::Nothing);
        // Written: seen once, then the same a look later.
        assert_eq!(w.look(1.0, st(2, 150), false, true), Act::Nothing);
        assert_eq!(w.look(2.0, st(2, 150), false, true), Act::Reload);
        assert_eq!(w.notice, None);
        // The reload opens it: the app follows the new scene (new bytes) with its stamp.
        w.follow(Some((PathBuf::from("/s/pond.vox"), 2, 150)), st(2, 150));
        assert_eq!(w.look(3.0, st(2, 150), false, true), Act::Nothing);
        // The sidecar alone changing counts too.
        let side = Some(Stamp { vox: (2, 150), side: Some((9, 40)) });
        assert_eq!(w.look(4.0, side, false, true), Act::Nothing);
        assert_eq!(w.look(5.0, side, false, true), Act::Reload);
    }

    #[test]
    fn a_file_still_being_written_waits() {
        let mut w = watching();
        // Growing at every look: never reloaded while it changes.
        for (k, size) in [120u64, 140, 160, 180].iter().enumerate() {
            assert_eq!(w.look(k as f64, st(2 + k as u128, *size), false, true), Act::Nothing);
        }
        assert_eq!(w.look(5.0, st(5, 180), false, true), Act::Reload);
    }

    #[test]
    fn a_dirty_scene_asks_once_and_keep_mine_stops_asking_until_it_changes_again() {
        let mut w = watching();
        assert_eq!(w.look(0.0, st(2, 150), true, true), Act::Nothing);
        assert_eq!(w.look(1.0, st(2, 150), true, true), Act::Ask);
        assert_eq!(w.notice, Some(Notice::Changed));
        // Asked once, not at every look.
        assert_eq!(w.look(2.0, st(2, 150), true, true), Act::Nothing);
        w.keep_mine();
        assert_eq!(w.notice, None);
        assert_eq!(w.look(3.0, st(2, 150), true, true), Act::Nothing);
        assert_eq!(w.look(4.0, st(2, 150), false, true), Act::Nothing, "kept even once the scene is clean");
        assert_eq!(w.notice, None);
        // Changed again: asks again.
        assert_eq!(w.look(5.0, st(3, 170), true, true), Act::Nothing);
        assert_eq!(w.look(6.0, st(3, 170), true, true), Act::Ask);
    }

    #[test]
    fn the_apps_own_save_is_not_a_change() {
        let mut w = watching();
        // Ctrl+S or save_vox: the scene gets new bytes, so the app follows it with the new stamp
        // before looking (watch_tick does this first, every frame).
        w.follow(Some((PathBuf::from("/s/pond.vox"), 7, 160)), st(4, 160));
        assert_eq!(w.look(0.0, st(4, 160), false, true), Act::Nothing);
        assert_eq!(w.look(1.0, st(4, 160), false, true), Act::Nothing);
        assert_eq!(w.notice, None);
    }

    #[test]
    fn an_unreadable_file_is_retried_and_reported_only_once_it_stays_broken() {
        let mut w = watching();
        w.look(0.0, st(2, 150), false, true);
        assert_eq!(w.look(1.0, st(2, 150), false, true), Act::Reload);
        assert!(!w.failed(1.0, st(2, 150), "truncated"));
        assert_eq!(w.look(2.0, st(2, 150), false, true), Act::Reload, "tried again");
        assert!(!w.failed(2.0, st(2, 150), "truncated"));
        assert_eq!(w.notice, None);
        assert_eq!(w.look(4.0, st(2, 150), false, true), Act::Reload);
        assert!(w.failed(4.0, st(2, 150), "truncated"), "broken for 3 s: report");
        assert_eq!(w.notice, Some(Notice::Broken("truncated".into())));
        // Not tried again until it changes...
        assert_eq!(w.look(5.0, st(2, 150), false, true), Act::Nothing);
        // ...and then it is (a fixed file reloads).
        w.look(6.0, st(3, 200), false, true);
        assert_eq!(w.look(7.0, st(3, 200), false, true), Act::Reload);
        // A file finished between two tries: the next stamp starts its own clock.
        let mut w = watching();
        w.look(0.0, st(2, 150), false, true);
        w.look(1.0, st(2, 150), false, true);
        assert!(!w.failed(1.0, st(2, 150), "x"));
        w.look(2.0, st(3, 300), false, true);
        w.look(3.0, st(3, 300), false, true);
        assert!(!w.failed(4.5, st(3, 300), "x"));
    }

    #[test]
    fn a_deleted_file_is_noted_once_and_the_scene_kept() {
        let mut w = watching();
        assert_eq!(w.look(0.0, None, false, true), Act::Gone);
        assert_eq!(w.notice, Some(Notice::Gone));
        assert_eq!(w.look(1.0, None, false, true), Act::Nothing);
        // Back as it was: nothing to do.
        assert_eq!(w.look(2.0, st(1, 100), false, true), Act::Nothing);
        assert_eq!(w.notice, None);
        // Back changed (written again under its name): reloaded like any change.
        w.look(3.0, None, false, true);
        assert_eq!(w.look(4.0, st(5, 90), false, true), Act::Nothing);
        assert_eq!(w.look(5.0, st(5, 90), false, true), Act::Reload);
    }

    #[test]
    fn the_preference_turns_it_off() {
        let mut w = watching();
        for t in 0..4 {
            assert_eq!(w.look(t as f64, st(2, 150), false, false), Act::Nothing);
            assert_eq!(w.look(t as f64 + 0.5, None, true, false), Act::Nothing);
        }
        assert_eq!(w.notice, None);
        let mut p = crate::prefs::Prefs::default();
        assert!(reload_on(&p), "on by default");
        p.other.insert(PREF.into(), json!(false));
        assert!(!reload_on(&p));
        // It survives the preferences file.
        let back = crate::prefs::Prefs::parse(&p.to_json().to_string(), crate::prefs::Prefs::default());
        assert!(!reload_on(&back));
    }

    #[test]
    fn looks_are_about_a_second_apart() {
        let mut w = watching();
        assert!(w.due(0.0));
        assert!(!w.due(0.5));
        assert!(w.due(1.0));
    }

    /// A reload keeps the open group, the selection and the model being edited by id and name,
    /// where they still exist.
    #[test]
    fn a_reload_keeps_the_selection_where_it_still_exists() {
        use crate::tools::support::{write_vox, Obj, SceneSpec};
        let obj = |name: &'static str, x: i32| Obj { name, size: [2, 2, 2], voxels: vec![[0, 0, 0, 3]], translation: Some([x, 0, 1]), ..Default::default() };
        let bytes = write_vox(&SceneSpec { objects: vec![obj("rock", 0), obj("tree", 10), obj("bench", 20)], ..Default::default() });
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let top = crate::objects::children_at(&baker.file, &[]);
        let (rock, tree, bench) = (top[0], top[1], top[2]);
        let mut ed = Editor::new();
        ed.select_only(Some(tree));
        ed.select_add(rock);
        let sel: Vec<Named> = ed.objects().iter().map(|&n| named(&baker.file, n)).collect();
        // The same file again: the same objects.
        let mut ed2 = Editor::new();
        restore_selection(&mut ed2, &baker, &[], &sel, None);
        assert_eq!(ed2.objects(), vec![rock, tree]);
        // Rewritten without the rock, with the objects in another order (new ids): found by name.
        let bytes = write_vox(&SceneSpec { objects: vec![obj("bench", 20), obj("tree", 10)], ..Default::default() });
        let again = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let top2 = crate::objects::children_at(&again.file, &[]);
        let tree2 = *top2.iter().find(|&&n| crate::edit::name_of(&again.file, n) == "tree").unwrap();
        let mut ed3 = Editor::new();
        restore_selection(&mut ed3, &again, &[], &sel, None);
        assert_eq!(ed3.objects(), vec![tree2]);
        // Editing a model: opened again.
        let mut ed4 = Editor::new();
        restore_selection(&mut ed4, &baker, &[], &[], Some(&named(&baker.file, bench)));
        assert_eq!(ed4.editing.as_ref().map(|e| e.node), Some(bench));
        // An open group that has gone: back at the top level, and nothing from inside it.
        let mut ed5 = Editor::new();
        restore_selection(&mut ed5, &again, &[(999, "gone group".into())], &sel, None);
        assert!(ed5.focus.is_empty());
        assert_eq!(ed5.objects(), vec![tree2]);
    }
}
