//! Layers and the rows of the timeline and the Outliner:
//!
//! - The current layer: the layer row last clicked (on the timeline or in the Outliner), shown
//!   with a bar on its row in both. Pasted objects land on it (when nothing is open: pasting
//!   into an open group puts them in the group, whose layer they follow). Picking a layer closes
//!   any open group. Selecting objects leaves it as it is; opening another file clears it.
//! - Moving objects to another layer (the Outliner's drag), as one undo step.
//! - Renaming a layer or an object from its row (writes `_name`, as MagicaVoxel reads it).
//! - The right-click menu of a row, one model (`menu`) for both panels.

use crate::app::MirrorApp;
use crate::edit::Editor;
use crate::objects::{self, Fragment};
use crate::timeline::RowKey;
use eframe::egui;
use magic_prism::vox::{Node, VoxFile};

/// A command from a row's right-click menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowCmd {
    Rename,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Hide,
    Show,
    Lock,
    Unlock,
    /// A layer: select the objects on it.
    SelectObjects,
    /// A layer: move the selected objects onto it.
    MoveSelectedHere,
    /// A layer: stop using it, deleting its objects.
    RemoveLayer,
}

/// What a right-clicked row is, as far as its menu goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuRow {
    /// An object (a model or a group). `locked`: its layer is locked (it can't be selected, so
    /// only Rename and Hide / Show, for it alone).
    Object { hidden: bool, locked: bool, can_paste: bool },
    /// A layer. `has_objects`: something is on it; `selection`: objects are selected.
    Layer { hidden: bool, locked: bool, has_objects: bool, selection: bool, can_paste: bool },
    /// The Lights layer.
    Lights { hidden: bool, locked: bool },
    /// One light.
    Light { hidden: bool },
}

pub struct MenuItem {
    pub cmd: RowCmd,
    pub label: &'static str,
    /// The key that does the same, or "".
    pub shortcut: &'static str,
    pub enabled: bool,
    /// Draw a line above it.
    pub group: bool,
}

fn item(cmd: RowCmd, label: &'static str, shortcut: &'static str, enabled: bool, group: bool) -> MenuItem {
    MenuItem { cmd, label, shortcut, enabled, group }
}

/// The menu of a row. Rows with nothing to offer (the Camera, a light's property rows, voxel
/// rows) have no MenuRow, so no menu.
pub fn menu(row: MenuRow) -> Vec<MenuItem> {
    use RowCmd::*;
    let hide = |hidden: bool, key: &'static str, group: bool| if hidden { item(Show, "Show", key, true, group) } else { item(Hide, "Hide", key, true, group) };
    let lock = |locked: bool| if locked { item(Unlock, "Unlock", "", true, false) } else { item(Lock, "Lock", "", true, false) };
    match row {
        MenuRow::Object { hidden, locked: true, .. } => vec![item(Rename, "Rename\u{2026}", "", true, false), hide(hidden, "", true)],
        MenuRow::Object { hidden, locked: false, can_paste } => vec![
            item(Rename, "Rename\u{2026}", "", true, false),
            item(Cut, "Cut", "Ctrl+X", true, true),
            item(Copy, "Copy", "Ctrl+C", true, false),
            item(Paste, "Paste", "Ctrl+V", can_paste, false),
            item(Duplicate, "Duplicate", "Ctrl+D", true, false),
            item(Delete, "Delete", "Del", true, false),
            hide(hidden, "H", true),
        ],
        MenuRow::Layer { hidden, locked, has_objects, selection, can_paste } => vec![
            item(Rename, "Rename\u{2026}", "", true, false),
            item(Paste, "Paste onto this layer", "Ctrl+V", can_paste, true),
            hide(hidden, "", true),
            lock(locked),
            item(SelectObjects, "Select the objects on this layer", "", has_objects && !locked, true),
            item(MoveSelectedHere, "Move the selected objects here", "", selection, false),
            item(RemoveLayer, "Remove layer", "", true, true),
        ],
        MenuRow::Lights { hidden, locked } => vec![hide(hidden, "", false), lock(locked)],
        MenuRow::Light { hidden } => vec![hide(hidden, "", false)],
    }
}

/// The commands a row's menu offers that can be used now.
#[cfg(test)]
pub fn enabled(row: MenuRow) -> Vec<RowCmd> {
    menu(row).into_iter().filter(|i| i.enabled).map(|i| i.cmd).collect()
}

/// Draw a menu (inside a context menu); the command clicked, if any (the menu is closed).
pub fn menu_ui(ui: &mut egui::Ui, items: &[MenuItem]) -> Option<RowCmd> {
    let mut out = None;
    for (i, it) in items.iter().enumerate() {
        if it.group && i > 0 {
            ui.separator();
        }
        let mut b = egui::Button::new(it.label);
        if !it.shortcut.is_empty() {
            b = b.shortcut_text(it.shortcut);
        }
        let r = ui.add_enabled(it.enabled, b);
        let r = if it.cmd == RowCmd::RemoveLayer { r.on_hover_text("Deletes the layer's objects with it; Ctrl+Z brings them back") } else { r };
        if r.clicked() {
            out = Some(it.cmd);
            ui.close();
        }
    }
    out
}

/// What a row command acts on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// An object: its path (open groups, then its transform node).
    Node(Vec<i32>),
    Layer(i32),
}

/// The layer pasted objects go on: the current layer, when pasting at the top level.
pub fn paste_layer(focus: &[i32], current: Option<i32>) -> Option<i32> {
    if focus.is_empty() {
        current
    } else {
        None
    }
}

/// Paste copied objects into the open group (`focus`), on `layer` if one is given. One undo
/// step (with any colours it adds to the palette).
pub fn paste(editor: &mut Editor, file: &mut VoxFile, focus: &[i32], frag: &Fragment, layer: Option<i32>) -> Option<crate::libstore::Inserted> {
    match layer {
        Some(l) => {
            let mut f = frag.clone();
            f.set_root_layers(l);
            crate::libstore::insert_matched(editor, file, focus, &f, [0; 3])
        }
        None => crate::libstore::insert_matched(editor, file, focus, frag, [0; 3]),
    }
}

/// The layer of a top-level object.
pub fn layer_of(file: &VoxFile, node: i32) -> Option<i32> {
    match file.nodes.get(&node) {
        Some(Node::Transform { layer, .. }) => Some(*layer),
        _ => None,
    }
}

/// Move top-level objects onto a layer (their transform nodes' layer id; what's inside a group
/// stays in it and follows the group). One undo step; nothing (no step, no change to save) when
/// they're all on it already. Returns the objects moved.
pub fn move_to_layer(editor: &mut Editor, file: &mut VoxFile, nodes: &[i32], layer: i32) -> Vec<i32> {
    let top = objects::children_at(file, &[]);
    let moving: Vec<i32> = nodes.iter().copied().filter(|n| top.contains(n) && layer_of(file, *n).is_some_and(|l| l != layer)).collect();
    if moving.is_empty() {
        return moving;
    }
    let snap = editor.snapshot(file);
    for &n in &moving {
        objects::set_layer(file, n, layer);
    }
    editor.commit_graph(snap, file);
    moving
}

/// Rename a layer or an object (its `_name`). One undo step; false (no step) when the name is
/// empty or the same.
pub fn rename(editor: &mut Editor, file: &mut VoxFile, key: RowKey, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    match key {
        RowKey::Layer(id) => {
            if crate::outliner::layer_name(file, id) == name && file.layers.iter().any(|l| l.0 == id && l.1.get("_name").is_some_and(|n| n == name)) {
                return false;
            }
            let before = crate::edit::layer_state(file);
            objects::rename_layer(file, id, name);
            editor.push_layers(before, crate::edit::layer_state(file));
            true
        }
        RowKey::Node(n) => {
            if !file.nodes.contains_key(&n) || file.nodes[&n].attrs().get("_name").is_some_and(|v| v == name) {
                return false;
            }
            let snap = editor.snapshot(file);
            objects::set_name(file, n, name);
            editor.commit_graph(snap, file);
            true
        }
        _ => false,
    }
}

/// Whether the timeline's Camera row is lit (what + and − key): nothing selected, and the
/// Camera row clicked last or no layer picked.
pub fn camera_row_lit(nothing_selected: bool, camera_selected: bool, current: Option<i32>) -> bool {
    nothing_selected && (camera_selected || current.is_none())
}

/// The mark of the current layer on its row: a faint fill and a bar at the left edge.
pub fn paint_current(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 0.0, crate::theme::LIVE.gamma_multiply(0.10));
    painter.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())), 0.0, crate::theme::LIVE);
}

impl MirrorApp {
    /// A layer row was clicked: it becomes the current layer (what Paste goes onto). Closes an
    /// open group (not while editing a model).
    pub fn pick_layer(&mut self, id: i32) {
        self.tl.set_current_layer(Some(id));
        self.tl.camera_selected = false;
        if self.editor.editing.is_none() && !self.editor.focus.is_empty() {
            self.editor.focus.clear();
            self.editor.select_only(None);
        }
        self.model_dirty = true;
    }

    /// Paste the copied objects; at the top level onto `layer` when one is given.
    pub fn paste_target(&self) -> Option<i32> {
        paste_layer(&self.editor.focus, self.tl.current_layer)
    }

    /// Move top-level objects onto a layer (the Outliner's drag): one undo step, nothing when
    /// they're on it already. On a hidden layer they're hidden with it; on a locked one they
    /// are let go of (they can't be selected there).
    pub fn move_nodes_to_layer(&mut self, nodes: &[i32], id: i32) {
        let Some(s) = &mut self.scene else { return };
        let moved = move_to_layer(&mut self.editor, &mut s.baker.file, nodes, id);
        if moved.is_empty() {
            return;
        }
        let name = crate::outliner::layer_name(&s.baker.file, id);
        let hidden = s.baker.file.hidden_layers.contains(&id);
        let locked = self.editor.locked_layers.contains(&id);
        if locked {
            let keep: Vec<i32> = self.editor.objects().into_iter().filter(|n| !moved.contains(n)).collect();
            self.editor.select_only(keep.first().copied());
            self.editor.also = keep.iter().skip(1).copied().collect();
            if self.editor.editing.as_ref().is_some_and(|e| moved.contains(&e.node)) {
                self.editor.editing = None;
            }
        }
        self.graph_changed(true);
        let n = moved.len();
        self.log.add("layers", format!("Moved objects {moved:?} to layer {id} (Outliner drag)"));
        let note = match (hidden, locked) {
            (true, true) => " (the layer is hidden and locked)",
            (true, false) => " (the layer is hidden, so they are too)",
            (false, true) => " (the layer is locked, so they can't be selected)",
            _ => "",
        };
        self.say(format!("Moved {n} object{} to {name}{note}", if n == 1 { "" } else { "s" }));
    }

    /// Open the rename field over a row's name.
    pub fn start_rename(&mut self, key: RowKey, at: egui::Pos2) {
        let Some(s) = &self.scene else { return };
        let name = match key {
            RowKey::Layer(id) => crate::outliner::layer_name(&s.baker.file, id),
            RowKey::Node(n) => crate::edit::name_of(&s.baker.file, n),
            _ => return,
        };
        self.tl.rename = Some((key, name, true, at));
    }

    /// The rename field's Enter: rename (one undo step).
    pub fn commit_rename(&mut self, key: RowKey, name: &str) {
        let Some(s) = &mut self.scene else { return };
        if !rename(&mut self.editor, &mut s.baker.file, key, name) {
            return;
        }
        match key {
            RowKey::Layer(id) => {
                self.layers_dirty = true;
                self.graph_changed(false);
                self.log.add("layers", format!("Renamed layer {id} to {:?}", name.trim()));
            }
            _ => {
                self.graph_changed(true);
                self.log.add("edit", format!("Renamed {key:?} to {:?}", name.trim()));
            }
        }
    }

    /// The objects on a layer (its top-level ones), selected in place of the selection.
    fn select_layer_objects(&mut self, id: i32) {
        let Some(s) = &self.scene else { return };
        let on: Vec<i32> = objects::children_at(&s.baker.file, &[]).into_iter().filter(|&n| layer_of(&s.baker.file, n) == Some(id)).collect();
        self.editor.editing = None;
        self.editor.focus.clear();
        self.editor.select_only(on.first().copied());
        self.editor.also = on.iter().skip(1).copied().collect();
        self.tl.camera_selected = false;
        self.model_dirty = true;
    }

    /// A command from a row's right-click menu (timeline or Outliner). `at`: where the row's
    /// name is, for Rename's field.
    pub fn row_command(&mut self, target: Target, cmd: RowCmd, at: egui::Pos2) {
        use crate::clip::{Area, Cmd};
        let Some(s) = &self.scene else { return };
        match target {
            Target::Node(path) => {
                let Some(&node) = path.last() else { return };
                if !s.baker.file.nodes.contains_key(&node) {
                    return;
                }
                let top = path.first().and_then(|&t| layer_of(&s.baker.file, t));
                let locked = top.is_some_and(|l| self.editor.locked_layers.contains(&l));
                if cmd == RowCmd::Rename {
                    return self.start_rename(RowKey::Node(node), at);
                }
                if locked {
                    // Only Hide / Show, for this object alone (it can't be selected).
                    if matches!(cmd, RowCmd::Hide | RowCmd::Show) {
                        self.toggle_hidden_node(node);
                    } else {
                        self.say("That object's layer is locked: unlock it to edit the object");
                    }
                    return;
                }
                // Act on the selection when the row is in it, else on the row (selected first).
                self.editor.editing = None;
                let parent = path[..path.len() - 1].to_vec();
                if self.editor.focus != parent || !self.editor.objects().contains(&node) {
                    self.editor.focus = parent;
                    self.editor.select_only(Some(node));
                }
                self.tl.camera_selected = false;
                match cmd {
                    RowCmd::Cut => self.clipboard(Area::Outliner, Cmd::Cut, None),
                    RowCmd::Copy => self.clipboard(Area::Outliner, Cmd::Copy, None),
                    // Next to it: in its group, or at the top level on its layer.
                    RowCmd::Paste => self.paste_objects_onto(if path.len() == 1 { top } else { None }),
                    RowCmd::Duplicate => self.duplicate_selected(),
                    RowCmd::Delete => self.delete_selected(),
                    RowCmd::Hide | RowCmd::Show => {
                        let hide = cmd == RowCmd::Hide;
                        self.with_selected(true, |f, p| {
                            objects::set_hidden(f, *p.last()?, hide);
                            None
                        });
                    }
                    _ => {}
                }
                self.model_dirty = true;
            }
            Target::Layer(id) => match cmd {
                RowCmd::Rename => self.start_rename(RowKey::Layer(id), at),
                RowCmd::Paste => {
                    self.pick_layer(id);
                    self.paste_objects_onto(Some(id));
                }
                RowCmd::Hide | RowCmd::Show => self.set_layer_hidden(id, cmd == RowCmd::Hide),
                RowCmd::Lock | RowCmd::Unlock => self.set_layer_locked(id, cmd == RowCmd::Lock),
                RowCmd::SelectObjects => self.select_layer_objects(id),
                RowCmd::MoveSelectedHere => self.move_selected_to_layer(id),
                RowCmd::RemoveLayer => {
                    self.remove_layer(id);
                    if self.tl.current_layer == Some(id) {
                        self.tl.set_current_layer(None);
                    }
                }
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outliner::{self, Key};
    use crate::timeline::State;
    use magic_prism::scene::SceneBaker;
    use magic_prism::vox;
    use magic_prism::vox_write::{new_scene, save, Changes};
    use std::collections::HashMap;

    fn layer(file: &VoxFile, n: i32) -> i32 {
        layer_of(file, n).unwrap()
    }

    /// A new scene: its model and two more on layer 0 (A), and a new empty layer (B).
    fn scene() -> (Vec<u8>, SceneBaker, [i32; 3], i32) {
        let bytes = new_scene();
        let mut baker = SceneBaker::new(vox::parse(&bytes).unwrap(), 0).unwrap();
        let a = objects::children_at(&baker.file, &[])[0];
        let b = objects::add_model(&mut baker.file, &[], [4, 4, 4], [60, 0, 0], 0).unwrap();
        let c = objects::add_model(&mut baker.file, &[], [4, 4, 4], [80, 0, 0], 0).unwrap();
        let new_layer = objects::add_layer(&mut baker.file).unwrap();
        (bytes, baker, [a, b, c], new_layer)
    }

    /// Tim's issue: cut objects from one layer, click a new empty layer's row, paste: they go
    /// on the new layer, in one undo step. (Before, nothing remembered the layer clicked, and
    /// the paste kept the objects' own layer: the `None` paste below.)
    #[test]
    fn cut_then_click_an_empty_layer_then_paste_lands_on_it() {
        let (_, mut baker, [_, b, c], new_layer) = scene();
        let mut ed = Editor::new();
        let mut tl = State::default();
        // The new layer is listed (empty, but named) in both panels.
        tl.set_current_layer(None);
        let rows = outliner::rows(&baker.file, &outliner::build(&baker.file), &HashMap::new(), None);
        assert!(rows.iter().any(|r| r.key == Key::Layer(new_layer) && r.count == 0), "the new layer has a row to click");
        // Cut two objects (copy, then delete: clip.rs cut_objects).
        let frag = objects::extract(&baker.file, &[b, c]);
        let snap = ed.snapshot(&baker.file);
        objects::delete(&mut baker.file, &[b]);
        objects::delete(&mut baker.file, &[c]);
        ed.commit_graph(snap, &baker.file);
        // Selecting nothing (as the cut leaves it) doesn't lose the layer picked next.
        ed.select_only(None);
        // Click the new layer's row.
        tl.set_current_layer(Some(new_layer));
        assert_eq!(tl.current_layer, Some(new_layer));
        assert!(!camera_row_lit(true, false, tl.current_layer), "the Camera row isn't what's lit now");
        // The old way: no layer given, they go back on layer 0.
        let mut old = baker.file.clone();
        let back = paste(&mut Editor::new(), &mut old, &[], &frag, None).unwrap().roots;
        assert!(back.iter().all(|&n| layer(&old, n) == 0));
        // Paste (clip.rs paste_objects: layers::paste with paste_layer).
        let steps = ed.undo_len();
        let target = paste_layer(&ed.focus, tl.current_layer);
        assert_eq!(target, Some(new_layer));
        let focus = ed.focus.clone();
        let new = paste(&mut ed, &mut baker.file, &focus, &frag, target).unwrap().roots;
        assert_eq!(new.len(), 2);
        assert!(new.iter().all(|&n| layer(&baker.file, n) == new_layer), "on the layer clicked");
        assert_eq!(ed.undo_len(), steps + 1, "one undo step");
        // Undo takes the paste away; the layer is empty again.
        ed.undo(&mut baker);
        let top = objects::children_at(&baker.file, &[]);
        assert!(!top.iter().any(|n| new.contains(n)));
        assert!(!top.iter().any(|&n| layer(&baker.file, n) == new_layer));
        // Into an open group: no layer (the objects follow the group's).
        assert_eq!(paste_layer(&[7], Some(new_layer)), None);
    }

    #[test]
    fn the_current_layer_survives_selecting_and_is_cleared_by_opening_a_file() {
        let (_, baker, [a, b, _], new_layer) = scene();
        let mut ed = Editor::new();
        let mut tl = State::default();
        let g = tl.generation;
        tl.set_current_layer(Some(new_layer));
        assert!(tl.generation > g, "the rows are rebuilt (an empty current layer gets its row)");
        // Selecting objects (view, Outliner, timeline object rows) leaves it.
        ed.select_only(Some(a));
        ed.select_add(b);
        assert_eq!(tl.current_layer, Some(new_layer));
        assert_eq!(paste_layer(&ed.focus, tl.current_layer), Some(new_layer));
        // An empty, unnamed current layer still has its row (it can be clicked and dropped on).
        let mut f = baker.file.clone();
        objects::rename_layer(&mut f, 9, "");
        let rows = outliner::rows(&f, &outliner::build(&f), &HashMap::new(), Some(9));
        assert!(rows.iter().any(|r| r.key == Key::Layer(9)));
        let rows = outliner::rows(&f, &outliner::build(&f), &HashMap::new(), None);
        assert!(!rows.iter().any(|r| r.key == Key::Layer(9)), "MagicaVoxel's unnamed empty layers stay out");
        // Opening a file (app.rs finish_loading) clears it, and any rename in progress.
        tl.rename = Some((RowKey::Layer(new_layer), "x".into(), true, egui::Pos2::ZERO));
        tl.opened();
        assert_eq!(tl.current_layer, None);
        assert!(tl.rename.is_none());
        assert!(camera_row_lit(true, false, tl.current_layer));
    }

    #[test]
    fn dropping_two_objects_on_another_layer_is_one_step() {
        let (_, mut baker, [a, b, c], new_layer) = scene();
        let mut ed = Editor::new();
        let moved = move_to_layer(&mut ed, &mut baker.file, &[a, b], new_layer);
        assert_eq!(moved, vec![a, b]);
        assert_eq!((layer(&baker.file, a), layer(&baker.file, b), layer(&baker.file, c)), (new_layer, new_layer, 0));
        assert_eq!(ed.undo_len(), 1);
        assert!(ed.changed_graph);
        ed.undo(&mut baker);
        assert_eq!((layer(&baker.file, a), layer(&baker.file, b)), (0, 0));
        // Partly on it already: only the other moves.
        let moved = move_to_layer(&mut ed, &mut baker.file, &[a], new_layer);
        assert_eq!(moved, vec![a]);
        assert_eq!(move_to_layer(&mut ed, &mut baker.file, &[a, b], new_layer), vec![b]);
        // Something inside a group isn't moved by itself (it follows its group).
        let g = objects::group(&mut baker.file, &[], &[c]).unwrap();
        assert!(move_to_layer(&mut ed, &mut baker.file, &[c], new_layer).is_empty());
        assert_eq!(move_to_layer(&mut ed, &mut baker.file, &[g], new_layer), vec![g]);
    }

    #[test]
    fn dropping_on_the_same_layer_changes_nothing() {
        let (_, mut baker, [a, b, _], _) = scene();
        let mut ed = Editor::new();
        assert!(move_to_layer(&mut ed, &mut baker.file, &[a, b], 0).is_empty());
        assert_eq!(ed.undo_len(), 0, "no undo step");
        assert!(!ed.changed_graph, "nothing to save");
        assert_eq!((layer(&baker.file, a), layer(&baker.file, b)), (0, 0));
    }

    #[test]
    fn menus_for_object_layer_and_other_rows() {
        use RowCmd::*;
        assert_eq!(enabled(MenuRow::Object { hidden: false, locked: false, can_paste: true }), vec![Rename, Cut, Copy, Paste, Duplicate, Delete, Hide]);
        assert_eq!(enabled(MenuRow::Object { hidden: true, locked: false, can_paste: false }), vec![Rename, Cut, Copy, Duplicate, Delete, Show]);
        assert_eq!(enabled(MenuRow::Object { hidden: false, locked: true, can_paste: true }), vec![Rename, Hide], "a locked layer's object can't be selected");
        assert_eq!(enabled(MenuRow::Layer { hidden: false, locked: false, has_objects: true, selection: true, can_paste: true }), vec![Rename, Paste, Hide, Lock, SelectObjects, MoveSelectedHere, RemoveLayer]);
        assert_eq!(enabled(MenuRow::Layer { hidden: true, locked: true, has_objects: false, selection: false, can_paste: false }), vec![Rename, Show, Unlock, RemoveLayer]);
        assert_eq!(enabled(MenuRow::Layer { hidden: false, locked: true, has_objects: true, selection: false, can_paste: false }), vec![Rename, Hide, Unlock, RemoveLayer]);
        assert_eq!(enabled(MenuRow::Lights { hidden: false, locked: false }), vec![Hide, Lock]);
        assert_eq!(enabled(MenuRow::Light { hidden: true }), vec![Show]);
        // Shortcuts are shown where there is one.
        let m = menu(MenuRow::Object { hidden: false, locked: false, can_paste: true });
        assert_eq!(m.iter().map(|i| i.shortcut).collect::<Vec<_>>(), vec!["", "Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+D", "Del", "H"]);
    }

    #[test]
    fn renaming_writes_the_name_and_undoes() {
        let (bytes, mut baker, [a, ..], new_layer) = scene();
        let mut ed = Editor::new();
        // Esc (no commit), an empty name, or the same name: nothing.
        assert!(!rename(&mut ed, &mut baker.file, RowKey::Node(a), "   "));
        assert!(!rename(&mut ed, &mut baker.file, RowKey::Node(a), "model"));
        assert!(!rename(&mut ed, &mut baker.file, RowKey::Layer(new_layer), &format!("Layer {new_layer}")));
        assert_eq!(ed.undo_len(), 0);
        assert!(rename(&mut ed, &mut baker.file, RowKey::Node(a), " koi "));
        assert_eq!(baker.file.nodes[&a].attrs().get("_name").map(|s| s.as_str()), Some("koi"));
        assert!(rename(&mut ed, &mut baker.file, RowKey::Layer(new_layer), "Fish"));
        assert_eq!(outliner::layer_name(&baker.file, new_layer), "Fish");
        assert_eq!(ed.undo_len(), 2, "one step each");
        // Saved (graph and layers changed) and read back: the names are there.
        let saved = save(&bytes, &baker.file, &Changes { graph: ed.changed_graph, layers: true, ..Default::default() });
        let again = vox::parse(&saved).unwrap();
        assert_eq!(crate::edit::name_of(&again, a), "koi");
        assert_eq!(outliner::layer_name(&again, new_layer), "Fish");
        // Undo: the layer's name, then the object's.
        ed.undo(&mut baker);
        assert_eq!(outliner::layer_name(&baker.file, new_layer), format!("Layer {new_layer}"));
        ed.undo(&mut baker);
        assert_eq!(crate::edit::name_of(&baker.file, a), "model");
    }
}
