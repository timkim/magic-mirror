//! The Selection panel's object fields: rename, position, quarter turns, resizing a model with
//! an anchor, and the size of the next new model. The scene graph operations are plain functions
//! (tested below); the panel collects what was asked and the actions each make one undo step.

use crate::app::MirrorApp;
use crate::objects;
use crate::{edit, icons, theme};
use eframe::egui;
use magic_prism::scene::{apply, mul_rot};
use magic_prism::vox::{Node, Rot3, VoxFile, IDENTITY};

/// Where a model's voxels sit in its box after a resize.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Anchor {
    /// At the low corner: the box grows or shrinks on its far sides.
    Corner,
    /// Centred in X and Y, kept on the floor: room is added all round and on top.
    Bottom,
    /// Centred on every axis: room is added (or cut) evenly on both sides. The default.
    #[default]
    Centre,
}

impl Anchor {
    pub const ALL: [Anchor; 3] = [Anchor::Corner, Anchor::Bottom, Anchor::Centre];

    pub fn label(self) -> &'static str {
        match self {
            Anchor::Corner => "Corner",
            Anchor::Bottom => "Bottom",
            Anchor::Centre => "Centre",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Anchor::Corner => "The voxels stay at the low corner: the box grows or shrinks on its far sides",
            Anchor::Bottom => "The voxels stay centred on the floor: room is added all round and on top",
            Anchor::Centre => "The voxels stay centred: room is added on every side",
        }
    }
}

/// The shift of a model's voxels inside its new box for an anchor (the `offset` of
/// `objects::resize_model`): half the change, rounded down, on the centred axes.
pub fn anchor_offset(anchor: Anchor, old: [i32; 3], new: [i32; 3]) -> [i32; 3] {
    [0, 1, 2].map(|i| match anchor {
        Anchor::Corner => 0,
        Anchor::Bottom if i == 2 => 0,
        _ => (new[i] - old[i]).div_euclid(2),
    })
}

fn transpose(r: &Rot3) -> Rot3 {
    [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]]
}

/// A quarter turn about Z, counter-clockwise from above.
const TURN_Z: Rot3 = [0, -1, 0, 1, 0, 0, 0, 0, 1];

/// Where the object's pivot is in the world at `time` (a model's pivot is the middle of its box,
/// a group's is the group's own position).
pub fn world_position(file: &VoxFile, path: &[i32], time: i32) -> Option<[i32; 3]> {
    let (rot, tr) = objects::parent_pose(file, path, time);
    let (_, t) = objects::pose(file, *path.last()?, time)?;
    let d = apply(&rot, t);
    Some([tr[0] + d[0], tr[1] + d[1], tr[2] + d[2]])
}

/// Turn an object (or a group, with everything in it) by quarter turns about the world's Z axis
/// through its pivot (positive = counter-clockwise from above). Only its rotation changes, at
/// every key, so the pivot stays where it is and the voxels land where MagicaVoxel puts them.
pub fn rotate_world_z(file: &mut VoxFile, path: &[i32], quarters: i32, time: i32) {
    let Some(&node) = path.last() else { return };
    let mut turn = IDENTITY;
    for _ in 0..quarters.rem_euclid(4) {
        turn = mul_rot(&TURN_Z, &turn);
    }
    if turn == IDENTITY {
        return;
    }
    // The same turn seen from inside the object's parent (which may itself be turned).
    let (parent, _) = objects::parent_pose(file, path, time);
    let local = mul_rot(&transpose(&parent), &mul_rot(&turn, &parent));
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
        for f in frames.iter_mut() {
            f.rotation = mul_rot(&local, &f.rotation);
        }
    }
}

/// Put a group's pivot in the middle of the objects in it (the middle of their pivots), without
/// moving anything: turning the group then turns it on the spot, and its position reads as where
/// it is. (`objects::group` leaves a new group's pivot at its parent's origin.)
pub fn centre_group_pivot(file: &mut VoxFile, group: i32) {
    let Some(Node::Transform { child, .. }) = file.nodes.get(&group) else { return };
    let Some(Node::Group { children, .. }) = file.nodes.get(child) else { return };
    let children = children.clone();
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for c in &children {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get(c) {
            if let Some(f) = frames.first() {
                for i in 0..3 {
                    lo[i] = lo[i].min(f.translation[i]);
                    hi[i] = hi[i].max(f.translation[i]);
                }
            }
        }
    }
    if lo[0] > hi[0] {
        return;
    }
    let c = [0, 1, 2].map(|i| (lo[i] + hi[i]).div_euclid(2));
    if c == [0; 3] {
        return;
    }
    for id in &children {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(id) {
            for f in frames.iter_mut() {
                for i in 0..3 {
                    f.translation[i] -= c[i];
                }
            }
        }
    }
    if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&group) {
        for f in frames.iter_mut() {
            let d = apply(&f.rotation, c);
            for i in 0..3 {
                f.translation[i] += d[i];
            }
        }
    }
}

/// A position being scrubbed or typed: the scene before it, for one undo step when it ends.
struct Scrub {
    snapshot: edit::Snapshot,
    moved: [i32; 3],
}

/// What the Selection panel keeps between frames (for the session; nothing is saved).
pub struct SelectionUi {
    /// The name being typed, and whose it is.
    name: Option<(i32, String)>,
    scrub: Option<Scrub>,
    /// The size being typed for a resize, and the model and size it started from.
    resize: Option<(usize, [i32; 3], [i32; 3])>,
    pub anchor: Anchor,
    /// The size of the next new model.
    pub new_size: [i32; 3],
}

impl Default for SelectionUi {
    fn default() -> Self {
        SelectionUi { name: None, scrub: None, resize: None, anchor: Anchor::default(), new_size: [32; 3] }
    }
}

impl SelectionUi {
    /// A position field is being dragged (the grid is rebuilt when it is let go, not on the way).
    pub fn scrubbing(&self) -> bool {
        self.scrub.is_some()
    }
}

fn raw_name(file: &VoxFile, node: i32) -> String {
    file.nodes.get(&node).and_then(|n| n.attrs().get("_name")).cloned().unwrap_or_default()
}

impl MirrorApp {
    /// Rename an object or group as one undo step. An empty name takes the name away (the
    /// outliner then shows "model 3" or "group", as MagicaVoxel does).
    pub fn rename_object(&mut self, node: i32, name: &str) {
        let name = name.trim();
        let Some(s) = &mut self.scene else { return };
        if !matches!(s.baker.file.nodes.get(&node), Some(Node::Transform { .. })) || raw_name(&s.baker.file, node) == name {
            return;
        }
        let old = edit::name_of(&s.baker.file, node);
        let snap = self.editor.snapshot(&s.baker.file);
        objects::set_name(&mut s.baker.file, node, name);
        self.editor.commit_graph(snap, &s.baker.file);
        let shown = edit::name_of(&s.baker.file, node);
        self.editor.name(format!("Rename {old} to {shown}"));
        self.graph_changed(true);
        self.log.add("edit", format!("Renamed object {node} to \"{name}\""));
        self.say(if name.is_empty() { format!("Name removed: it shows as {shown}") } else { format!("Renamed to {shown}") });
    }

    /// Turn the selected objects a quarter turn about Z, each about its own pivot
    /// (positive = counter-clockwise from above). One undo step.
    pub fn rotate_selected(&mut self, quarters: i32) {
        if self.editor.selected.is_none() || self.editor.editing.is_some() {
            return;
        }
        let time = self.time;
        let objs = self.editor.objects();
        let what = self.picked_name();
        self.with_selected(false, |f, path| {
            rotate_world_z(f, path, quarters, time);
            None
        });
        self.editor.name(format!("Turn {what}"));
        let way = if quarters.rem_euclid(4) == 3 { "clockwise" } else { "counter-clockwise" };
        self.log.add("edit", format!("Turned objects {objs:?} by {quarters} quarter turn(s) about Z"));
        self.say(format!("Turned 90° {way}"));
    }

    /// Move the selected objects by a world offset without recording it (the caller holds the
    /// snapshot): a position drag is many of these and one undo step.
    fn move_selected_unrecorded(&mut self, d: [i32; 3]) {
        let paths = self.selected_paths();
        let time = self.time;
        let Some(s) = &mut self.scene else { return };
        for p in &paths {
            objects::translate(&mut s.baker.file, p, d, time);
        }
        self.graph_changed(false);
    }

    /// End a position drag or typed entry: one undo step for all of it.
    fn finish_scrub(&mut self) {
        let Some(sc) = self.sel_ui.scrub.take() else { return };
        let Some(s) = &self.scene else { return };
        self.editor.commit_graph(sc.snapshot, &s.baker.file);
        let what = self.picked_name();
        self.editor.name(format!("Move {what}"));
        if self.regrid_pending {
            self.regrid();
        }
        let objs = self.editor.objects();
        self.log.add("edit", format!("Moved objects {objs:?} by {:?}", sc.moved));
    }

    /// Resize the model of the selected object (or the one being edited), keeping its voxels
    /// where they are in the world, placed in the new box by `anchor`. One undo step, which also
    /// brings back voxels that no longer fitted.
    pub fn resize_selected(&mut self, size: [i32; 3], anchor: Anchor) {
        let time = self.time;
        let Some(s) = &mut self.scene else { return };
        let model = match &self.editor.editing {
            Some(e) => Some(e.model),
            None => self.editor.selected.and_then(|n| objects::voxel_model_at(&s.baker.file, n, time)),
        };
        let Some(m) = model.filter(|&m| m < s.baker.file.models.len()) else { return };
        let size = size.map(|v| v.clamp(1, 256));
        let before = s.baker.file.models[m].clone();
        if before.size == size {
            return;
        }
        let offset = anchor_offset(anchor, before.size, size);
        let snap = self.editor.snapshot(&s.baker.file);
        objects::resize_model(&mut s.baker.file, m, size, offset);
        let cut = before.voxels.len() - s.baker.file.models[m].voxels.len();
        self.editor.commit_model(snap, m, before, &s.baker.file);
        self.editor.name(format!("Resize model {m} to {} × {} × {}", size[0], size[1], size[2]));
        self.regrid();
        if let Some(s) = &self.scene {
            self.editor.reenter(&s.baker);
        }
        self.graph_changed(false);
        self.log.add("edit", format!("Resized model {m} to {size:?} (anchor {}, {cut} voxels cut)", anchor.label()));
        let to = format!("Resized to {} × {} × {}", size[0], size[1], size[2]);
        self.say(if cut > 0 { format!("{to}; {cut} voxel{} outside the new box cut (undo brings them back)", if cut == 1 { " was" } else { "s were" }) } else { to });
    }

    /// The outliner's eye: hide or show one object without changing the selection. One undo step.
    pub fn toggle_hidden_node(&mut self, node: i32) {
        let Some(s) = &mut self.scene else { return };
        if !s.baker.file.nodes.contains_key(&node) {
            return;
        }
        let hide = !objects::is_hidden(&s.baker.file, node);
        if hide {
            // (It may be the model being edited, or a group around it.)
            self.editor.editing = None;
        }
        let snap = self.editor.snapshot(&s.baker.file);
        objects::set_hidden(&mut s.baker.file, node, hide);
        self.editor.commit_graph(snap, &s.baker.file);
        let name = edit::name_of(&s.baker.file, node);
        self.editor.name(format!("{} {name}", if hide { "Hide" } else { "Show" }));
        let layer_hidden = matches!(s.baker.file.nodes.get(&node), Some(Node::Transform { layer, .. }) if s.baker.file.hidden_layers.contains(layer));
        self.graph_changed(true);
        self.log.add("edit", format!("{} object {node}", if hide { "Hid" } else { "Showed" }));
        self.say(match (hide, layer_hidden) {
            (true, _) => format!("Hid {name}"),
            (false, true) => format!("{name} is no longer hidden itself, but its layer is hidden"),
            (false, false) => format!("Showing {name}"),
        });
    }

    /// Set or clear a render flag of the selected objects. One undo step.
    pub fn set_render_flag(&mut self, flag: u8, on: bool) {
        if self.editor.selected.is_none() {
            return;
        }
        let what = self.picked_name();
        let objs = self.editor.objects();
        self.with_selected(false, |f, path| {
            objects::set_render_flag(f, *path.last()?, flag, on);
            None
        });
        let camera = flag == magic_prism::scene::NO_CAMERA;
        self.editor.name(match (camera, on) {
            (true, true) => format!("Hide {what} from the camera"),
            (true, false) => format!("Show {what} to the camera"),
            (false, true) => format!("No shadow for {what}"),
            (false, false) => format!("A shadow for {what}"),
        });
        self.log.add("edit", format!("Objects {objs:?}: {} {on}", if camera { "hidden from camera" } else { "no shadow" }));
        self.say(match (camera, on) {
            (true, true) => format!("Renders won't show {what}; its shadow, reflections and light stay"),
            (true, false) => format!("Renders show {what} again"),
            (false, true) => format!("{what} casts no shadow in renders"),
            (false, false) => format!("{what} casts a shadow again"),
        });
    }

    /// The Selection panel.
    pub fn selection_panel(&mut self, ui: &mut egui::Ui) {
        if self.scene.is_none() {
            return;
        }
        let editing = self.editor.editing.as_ref().map(|e| (e.node, e.model));
        let node = editing.map(|e| e.0).or(self.editor.selected);
        // A name still being typed for something no longer shown here is kept, not lost.
        let pending = self.sel_ui.name.take();
        let mut rename: Option<(i32, String)> = None;
        let mut typed = None;
        match pending {
            Some((n, t)) if Some(n) == node => typed = Some(t),
            Some(other) => rename = Some(other),
            None => {}
        }
        if let Some(node) = node {
            self.object_fields(ui, node, editing, typed, &mut rename);
        } else {
            ui.label(theme::dim("Nothing selected. Click something in the Model view or the outliner."));
            self.finish_scrub();
        }
        if let Some((n, t)) = rename {
            self.rename_object(n, &t);
        }
        ui.add_space(4.0);
        ui.separator();
        // The next new model's size (the tool column's New model button uses it too).
        let mut add = false;
        ui.horizontal(|ui| {
            ui.label(theme::dim("New model")).on_hover_text("The size of the next new model, in voxels (1 to 256 per side)");
            for (v, axis) in self.sel_ui.new_size.iter_mut().zip(["X", "Y", "Z"]) {
                ui.add(egui::DragValue::new(v).range(1..=256).speed(0.2).update_while_editing(false)).on_hover_text(format!("{axis} size"));
            }
            add = ui.add_enabled(self.editor.editing.is_none(), egui::Button::new("Add")).on_hover_text("Add an empty model of this size, standing on the ground where the middle of the view looks (beside anything already there), and open it for editing").clicked();
        });
        if add {
            self.new_model();
        }
    }

    fn object_fields(&mut self, ui: &mut egui::Ui, node: i32, editing: Option<(i32, usize)>, typed: Option<String>, rename: &mut Option<(i32, String)>) {
        let time = self.time;
        let objs = self.editor.objects();
        let several = editing.is_none() && objs.len() > 1;
        let mut path = self.editor.focus.clone();
        path.push(node);
        // Read everything shown first, so the widgets below borrow nothing from the scene.
        let Some(s) = &self.scene else { return };
        let file = &s.baker.file;
        let current = raw_name(file, node);
        let fallback = edit::name_of(file, node);
        let group = edit::is_group(file, node);
        let animated = objects::is_animated(file, node);
        let bounds = s.bounds.get(&node).copied();
        let shown = world_position(file, &path, time);
        let model = editing.map(|e| e.1).or_else(|| objects::voxel_model_at(file, node, time)).filter(|&m| m < file.models.len() && !several);
        let model_size = model.map(|m| file.models[m].size);
        let voxels = editing.map(|e| file.models[e.1].voxels.len());
        use magic_prism::scene::{NO_CAMERA, NO_SHADOW};
        let flags = [NO_CAMERA, NO_SHADOW].map(|f| objects::has_render_flag(file, node, f));
        let above = path[..path.len() - 1].iter().fold(0, |all, n| all | file.nodes.get(n).map_or(0, |n| magic_prism::scene::node_flags(n.attrs())));
        let mut set_flag = None;

        let was_typing = typed.is_some();
        let mut text = typed.unwrap_or_else(|| current.clone());
        let mut pos = shown.unwrap_or([0; 3]);
        let (mut dragged, mut turn) = (false, 0);
        egui::Grid::new("sel").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(theme::dim("Name"));
            let hint = if several { "(several)".to_string() } else { fallback.clone() };
            let tip = if several { "Select one object to rename it" } else { "The object's name. Enter or clicking away sets it; Esc leaves it as it was" };
            let r = ui.add_enabled(!several, egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(150.0)).on_hover_text(tip).on_disabled_hover_text(tip);
            if !several {
                match crate::fields::text_edit(r.has_focus(), was_typing, ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                    crate::fields::Edit::Typing => self.sel_ui.name = Some((node, text.clone())),
                    crate::fields::Edit::Commit => *rename = Some((node, text.clone())),
                    // Esc: the typed name is dropped; next frame the field shows the old one.
                    crate::fields::Edit::Cancel | crate::fields::Edit::Idle => {}
                }
            }
            ui.end_row();
            ui.label(theme::dim("Kind"));
            let kind = if several { format!("{} objects", objs.len()) } else { (if group { "Group" } else { "Model" }).to_string() };
            ui.label(if animated { format!("{kind} · animated") } else { kind });
            ui.end_row();
            if shown.is_some() {
                let can = editing.is_none();
                let why = "Stop editing (Esc) to move or turn the object";
                ui.label(theme::dim("Position")).on_hover_text("Where its middle (its pivot) is in the world, in voxels. Drag a number or type one. An animated object gets a key at this frame, as when you drag it in the view");
                ui.horizontal(|ui| {
                    for (v, axis) in pos.iter_mut().zip(["X", "Y", "Z"]) {
                        let tip = if several { format!("{axis} of the last one picked; the others move by the same amount") } else { format!("{axis} position") };
                        let r = ui.add_enabled(can, egui::DragValue::new(v).speed(0.25).update_while_editing(false)).on_hover_text(tip).on_disabled_hover_text(why);
                        dragged |= r.dragged();
                    }
                });
                ui.end_row();
                ui.label(theme::dim("Turn"));
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(can, |ui| {
                        if crate::panels::icon(ui, icons::ARROW_COUNTER_CLOCKWISE, "Turn 90° counter-clockwise about Z (Shift+R)", false).on_disabled_hover_text(why).clicked() {
                            turn = 1;
                        }
                        if crate::panels::icon(ui, icons::ARROW_CLOCKWISE, "Turn 90° clockwise about Z (R)", false).on_disabled_hover_text(why).clicked() {
                            turn = -1;
                        }
                    });
                });
                ui.end_row();
            }
            if editing.is_none() {
                // (A group's holds for everything in it: shown as on, and can't be taken off here.)
                ui.label(theme::dim("Render")).on_hover_text("How renders treat it. The Model view always shows it as usual");
                ui.vertical(|ui| {
                    for (i, (flag, label, tip)) in [
                        (NO_CAMERA, "Hidden from camera", "Renders don't show it, but it still casts shadows, appears in reflections and gives light"),
                        (NO_SHADOW, "No shadow", "Renders show it, but it keeps no light from anything: no shadow, no darkening where it touches"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let from_group = above & flag != 0;
                        let mut on = flags[i] || from_group;
                        let r = ui.add_enabled(!from_group, egui::Checkbox::new(&mut on, label)).on_hover_text(tip).on_disabled_hover_text(format!("{tip}. Set on the group it is in"));
                        if r.changed() {
                            set_flag = Some((flag, on));
                        }
                    }
                });
                ui.end_row();
            }
            if let Some((lo, hi)) = bounds {
                ui.label(theme::dim("Size"));
                ui.label(format!("{} × {} × {}", hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1));
                ui.end_row();
                ui.label(theme::dim("From"));
                ui.label(format!("{}, {}, {}", lo[0], lo[1], lo[2]));
                ui.end_row();
            }
            if let Some(n) = voxels {
                ui.label(theme::dim("Voxels"));
                ui.label(format!("{n}"));
                ui.end_row();
            }
        });

        // Position: a drag moves the objects as it goes and is one undo step when let go.
        if let Some(shown) = shown.filter(|_| editing.is_none()) {
            let d = [pos[0] - shown[0], pos[1] - shown[1], pos[2] - shown[2]];
            if d != [0; 3] {
                if self.sel_ui.scrub.is_none() {
                    if let Some(s) = &self.scene {
                        self.sel_ui.scrub = Some(Scrub { snapshot: self.editor.snapshot(&s.baker.file), moved: [0; 3] });
                    }
                }
                if let Some(sc) = &mut self.sel_ui.scrub {
                    for i in 0..3 {
                        sc.moved[i] += d[i];
                    }
                }
                self.move_selected_unrecorded(d);
            }
        }
        if !dragged {
            self.finish_scrub();
        }
        if turn != 0 {
            self.rotate_selected(turn);
        }
        if let Some((flag, on)) = set_flag {
            self.set_render_flag(flag, on);
        }

        // Resizing a model (selected, or being edited).
        let Some((m, now)) = model.zip(model_size) else {
            self.sel_ui.resize = None;
            return;
        };
        let mut size = match self.sel_ui.resize {
            Some((rm, from, typed)) if rm == m && from == now => typed,
            _ => now,
        };
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.label(theme::dim("Resize")).on_hover_text("The model's own box, in voxels (1 to 256 per side). Set the new size, choose where the voxels stay, then Apply");
            for (v, axis) in size.iter_mut().zip(["X", "Y", "Z"]) {
                ui.add(egui::DragValue::new(v).range(1..=256).speed(0.2).update_while_editing(false)).on_hover_text(format!("{axis} size"));
            }
        });
        ui.horizontal(|ui| {
            ui.label(theme::dim("Keep at")).on_hover_text("Where the voxels sit in the new box. They stay where they are in the scene; the box changes around them");
            egui::ComboBox::from_id_salt("resize-anchor").width(80.0).selected_text(self.sel_ui.anchor.label()).show_ui(ui, |ui| {
                for a in Anchor::ALL {
                    ui.selectable_value(&mut self.sel_ui.anchor, a, a.label()).on_hover_text(a.tip());
                }
            });
            apply = ui.add_enabled(size != now, egui::Button::new("Apply")).on_hover_text("Change the model's size. Voxels that no longer fit are cut (undo brings them back)").clicked();
        });
        self.sel_ui.resize = (size != now).then_some((m, now, size));
        if apply {
            self.sel_ui.resize = None;
            self.resize_selected(size, self.sel_ui.anchor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Editor, Undone};
    use magic_prism::scene::{placements, rotation_cell_shift, transform_voxel, SceneBaker};
    use magic_prism::vox::{self, decode_rotation, encode_rotation};
    use magic_prism::vox_write::{save, write_new, Changes, NewScene};

    /// Every `_r` byte MagicaVoxel can write: the 24 turns and their 24 mirror images.
    fn rotation_bytes() -> Vec<u8> {
        let all: Vec<u8> = (0u8..128).filter(|r| (r & 3) < 3 && ((r >> 2) & 3) < 3 && (r & 3) != ((r >> 2) & 3) && r & 0x80 == 0).collect();
        assert_eq!(all.len(), 48);
        all
    }

    fn world_at(file: &VoxFile, t: i32) -> Vec<[i32; 3]> {
        let mut v = vec![];
        for (_, p) in placements(file, t) {
            for vx in &file.models[p.model].voxels {
                v.push(transform_voxel(file, &p, vx[0] as i32, vx[1] as i32, vx[2] as i32));
            }
        }
        v.sort();
        v
    }

    fn world(file: &VoxFile) -> Vec<[i32; 3]> {
        world_at(file, 0)
    }

    fn empty() -> VoxFile {
        vox::parse(&write_new(&NewScene::default())).unwrap()
    }

    /// A lopsided model (no symmetry, so every rotation gives different cells), odd and even sides.
    fn add_lopsided(file: &mut VoxFile, focus: &[i32], size: [i32; 3], at: [i32; 3], rotation: u8) -> i32 {
        let node = objects::add_model(file, focus, size, at, 0).unwrap();
        let m = file.models.len() - 1;
        let s = size.map(|v| (v - 1) as u8);
        file.models[m].voxels = vec![[0, 0, 0, 1], [s[0], 0, 0, 2], [s[0], s[1], 0, 3], [0, 1, s[2], 4], [1, 0, 1, 5]];
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            frames[0].rotation = decode_rotation(rotation);
        }
        node
    }

    /// Where a quarter turn (counter-clockwise from above) about the vertical line through
    /// `pivot` puts a world cell, turning it as a unit cube the way MagicaVoxel does.
    fn turned(cell: [i32; 3], pivot: [i32; 3], quarters: i32) -> [i32; 3] {
        let mut c = cell;
        for _ in 0..quarters.rem_euclid(4) {
            // The cube [x, x+1] × [y, y+1] about the pivot: (x, y) -> (-y, x), low corner of the result.
            let (x, y) = (c[0] - pivot[0], c[1] - pivot[1]);
            c = [pivot[0] - y - 1, pivot[1] + x, c[2]];
        }
        c
    }

    fn turned_all(cells: &[[i32; 3]], pivot: [i32; 3], quarters: i32) -> Vec<[i32; 3]> {
        let mut v: Vec<[i32; 3]> = cells.iter().map(|&c| turned(c, pivot, quarters)).collect();
        v.sort();
        v
    }

    fn reload(file: &VoxFile) -> VoxFile {
        let bytes = write_new(&NewScene::default());
        vox::parse(&save(&bytes, file, &Changes { graph: true, models: (0..file.models.len()).collect(), ..Default::default() })).unwrap()
    }

    #[test]
    fn the_test_turn_matches_the_renderers_cube_rule() {
        // `turned` is the cube rule written out by hand; check it against rotation_cell_shift.
        let r = TURN_Z;
        let w = apply(&r, [3, 5, 7]);
        let c = rotation_cell_shift(&r);
        assert_eq!(turned([3, 5, 7], [0; 3], 1), [w[0] + c[0], w[1] + c[1], w[2] + c[2]]);
    }

    #[test]
    fn turning_from_every_rotation_turns_the_voxels_about_the_pivot() {
        for size in [[5, 3, 4], [4, 6, 2], [3, 3, 3]] {
            for r in rotation_bytes() {
                let mut file = empty();
                let node = add_lopsided(&mut file, &[], size, [7, -4, 2], r);
                let pivot = world_position(&file, &[node], 0).unwrap();
                let before = world(&file);
                for q in [1, -1, 2, 3] {
                    let mut f = file.clone();
                    rotate_world_z(&mut f, &[node], q, 0);
                    assert_eq!(world(&f), turned_all(&before, pivot, q), "size {size:?} byte {r} turn {q}");
                    // The pivot has not moved, and the rotation is still one MagicaVoxel can store.
                    assert_eq!(world_position(&f, &[node], 0), Some(pivot));
                    let Some(Node::Transform { frames, .. }) = f.nodes.get(&node) else { panic!() };
                    let byte = encode_rotation(&frames[0].rotation);
                    assert!(rotation_bytes().contains(&byte));
                    assert_eq!(decode_rotation(byte), frames[0].rotation);
                    // And it is the same after a save and a load.
                    assert_eq!(world(&reload(&f)), world(&f), "saved: byte {r} turn {q}");
                }
                // Four quarter turns: back exactly.
                let mut f = file.clone();
                for _ in 0..4 {
                    rotate_world_z(&mut f, &[node], 1, 0);
                }
                assert_eq!(world(&f), before);
                // Clockwise undoes counter-clockwise.
                rotate_world_z(&mut f, &[node], 1, 0);
                rotate_world_z(&mut f, &[node], -1, 0);
                assert_eq!(world(&f), before);
            }
        }
    }

    #[test]
    fn turning_inside_a_turned_group_is_still_about_the_worlds_z() {
        for g in rotation_bytes() {
            let mut file = empty();
            let a = add_lopsided(&mut file, &[], [5, 3, 4], [6, 2, 0], 17);
            let b = add_lopsided(&mut file, &[], [2, 4, 3], [-3, 9, 5], 0);
            let grp = objects::group(&mut file, &[], &[a, b]).unwrap();
            if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&grp) {
                frames[0].rotation = decode_rotation(g);
                frames[0].translation = [11, -2, 3];
            }
            let before = world(&file);
            // One object in the group: only its voxels turn, about its own pivot, about world Z
            // whichever way the group faces.
            let mut f = file.clone();
            let only_b = {
                let mut x = file.clone();
                objects::delete(&mut x, &[grp, a]);
                world(&x)
            };
            let only_a = {
                let mut x = file.clone();
                objects::delete(&mut x, &[grp, b]);
                world(&x)
            };
            let pivot = world_position(&file, &[grp, a], 0).unwrap();
            rotate_world_z(&mut f, &[grp, a], 1, 0);
            let mut want = turned_all(&only_a, pivot, 1);
            want.extend(only_b.iter().copied());
            want.sort();
            assert_eq!(world(&f), want, "object in group with byte {g}");
            assert_eq!(world_position(&f, &[grp, a], 0), Some(pivot));
            // The group: everything in it turns about the group's pivot.
            let mut f = file.clone();
            rotate_world_z(&mut f, &[grp], -1, 0);
            assert_eq!(world(&f), turned_all(&before, [11, -2, 3], -1), "group with byte {g}");
            assert_eq!(world(&reload(&f)), world(&f));
        }
    }

    #[test]
    fn turning_an_animated_object_turns_every_key() {
        let mut file = empty();
        let node = add_lopsided(&mut file, &[], [5, 3, 4], [0, 0, 0], 0);
        objects::set_animation(&mut file, node, &[(0, [0, 0, 2], None), (10, [20, 0, 2], Some(decode_rotation(17)))]);
        let (at0, at10) = (world_at(&file, 0), world_at(&file, 10));
        rotate_world_z(&mut file, &[node], 1, 0);
        assert_eq!(world_at(&file, 0), turned_all(&at0, [0, 0, 2], 1));
        assert_eq!(world_at(&file, 10), turned_all(&at10, [20, 0, 2], 1));
        assert_eq!(objects::key_frames(&file, node), vec![0, 10]);
    }

    #[test]
    fn a_new_groups_pivot_goes_to_the_middle_without_moving_anything() {
        let mut file = empty();
        let a = add_lopsided(&mut file, &[], [5, 3, 4], [40, 20, 0], 17);
        let b = add_lopsided(&mut file, &[], [2, 4, 3], [51, 31, 6], 40);
        objects::set_animation(&mut file, b, &[(0, [51, 31, 7], None), (8, [60, 31, 7], None)]);
        let (at0, at8) = (world_at(&file, 0), world_at(&file, 8));
        let grp = objects::group(&mut file, &[], &[a, b]).unwrap();
        assert_eq!(world_position(&file, &[grp], 0), Some([0, 0, 0]));
        centre_group_pivot(&mut file, grp);
        assert_eq!((world_at(&file, 0), world_at(&file, 8)), (at0.clone(), at8));
        let pivot = world_position(&file, &[grp], 0).unwrap();
        assert_eq!(pivot, [45, 25, 4]);
        // Turning it now turns it on the spot: it stays within reach of where it was.
        rotate_world_z(&mut file, &[grp], 1, 0);
        assert_eq!(world_at(&file, 0), turned_all(&at0, pivot, 1));
        // Ungrouping afterwards leaves everything where the turn put it.
        let turned = world_at(&file, 0);
        objects::ungroup(&mut file, &[grp]).unwrap();
        assert_eq!(world_at(&file, 0), turned);
    }

    #[test]
    fn each_anchor_keeps_the_voxels_where_they_are() {
        for r in rotation_bytes() {
            for anchor in Anchor::ALL {
                for new in [[9, 8, 7], [6, 3, 5], [5, 4, 9]] {
                    let mut file = empty();
                    let node = add_lopsided(&mut file, &[], [5, 3, 4], [7, -4, 2], r);
                    let before = world(&file);
                    let old = file.models[0].size;
                    let off = anchor_offset(anchor, old, new);
                    objects::resize_model(&mut file, 0, new, off);
                    assert_eq!(file.models[0].size, new);
                    // Growing (or the same) on every axis cuts nothing: every voxel is where it was.
                    assert_eq!(world(&file), before, "byte {r} {anchor:?} to {new:?}");
                    assert_eq!(world(&reload(&file)), before);
                    let _ = node;
                }
            }
        }
    }

    #[test]
    fn anchors_place_the_old_box_in_the_new_one() {
        let (old, new) = ([4, 4, 4], [8, 9, 10]);
        assert_eq!(anchor_offset(Anchor::Corner, old, new), [0, 0, 0]);
        assert_eq!(anchor_offset(Anchor::Bottom, old, new), [2, 2, 0]);
        assert_eq!(anchor_offset(Anchor::Centre, old, new), [2, 2, 3]);
        // Shrinking rounds down like the web app's Math.floor: -3 / 2 -> -2.
        assert_eq!(anchor_offset(Anchor::Centre, [7, 7, 7], [4, 4, 4]), [-2, -2, -2]);
        assert_eq!(anchor_offset(Anchor::Bottom, [7, 7, 7], [4, 4, 4]), [-2, -2, 0]);
    }

    #[test]
    fn shrinking_cuts_what_no_longer_fits_and_undo_brings_it_back() {
        for anchor in Anchor::ALL {
            let mut file = empty();
            add_lopsided(&mut file, &[], [6, 6, 6], [0, 0, 0], 17);
            file.models[0].voxels.extend([[3, 3, 3, 6], [3, 3, 0, 7]]);
            let mut baker = SceneBaker::new(file, 0).unwrap();
            let mut ed = Editor::new();
            let before_world = world(&baker.file);
            let before = baker.file.models[0].clone();
            let new = [3, 3, 3];
            let off = anchor_offset(anchor, before.size, new);
            let snap = ed.snapshot(&baker.file);
            objects::resize_model(&mut baker.file, 0, new, off);
            ed.commit_model(snap, 0, before.clone(), &baker.file);
            let after = world(&baker.file);
            // What is left is a part of what was there, exactly where it was.
            assert!(!after.is_empty() && after.len() < before_world.len(), "{anchor:?} kept {} of {}", after.len(), before_world.len());
            assert!(after.iter().all(|c| before_world.contains(c)), "{anchor:?} moved a voxel");
            // The corner anchor keeps the voxel at the low corner; the others cut it.
            assert_eq!(baker.file.models[0].voxels.contains(&[0, 0, 0, 1]), anchor == Anchor::Corner);
            assert!(matches!(ed.undo(&mut baker), Undone::Graph));
            assert_eq!(baker.file.models[0].voxels, before.voxels);
            assert_eq!(world(&baker.file), before_world);
            assert!(matches!(ed.redo(&mut baker), Undone::Graph));
            assert_eq!(world(&baker.file), after);
        }
    }

    #[test]
    fn names_and_positions_survive_a_save_and_a_load() {
        let mut file = empty();
        let a = add_lopsided(&mut file, &[], [5, 3, 4], [7, -4, 2], 17);
        let b = add_lopsided(&mut file, &[], [2, 4, 3], [-3, 9, 5], 0);
        let grp = objects::group(&mut file, &[], &[b]).unwrap();
        objects::set_name(&mut file, a, "Tower, north");
        objects::set_name(&mut file, grp, "Garden");
        // No name: the entry is taken out, as MagicaVoxel writes an unnamed object.
        objects::set_name(&mut file, b, "");
        assert!(matches!(file.nodes.get(&b), Some(Node::Transform { attrs, .. }) if !attrs.contains_key("_name")));
        let at = world_position(&file, &[a], 0).unwrap();
        objects::translate(&mut file, &[a], [12 - at[0], 34 - at[1], -5 - at[2]], 0);
        objects::translate(&mut file, &[grp], [4, 0, 0], 0);
        objects::translate(&mut file, &[grp, b], [0, -6, 1], 0);
        let again = reload(&file);
        // Ids are renumbered on saving: find the objects by where they are in the tree.
        let top = objects::children_at(&again, &[]);
        assert_eq!(top.len(), 2);
        let (a2, g2) = (top[0], top[1]);
        let b2 = objects::children_at(&again, &[g2])[0];
        assert_eq!(raw_name(&again, a2), "Tower, north");
        assert_eq!(raw_name(&again, g2), "Garden");
        assert_eq!(raw_name(&again, b2), "");
        assert_eq!(edit::name_of(&again, b2), edit::name_of(&file, b));
        assert_eq!(world_position(&again, &[a2], 0), Some([12, 34, -5]));
        assert_eq!(world_position(&again, &[g2], 0), Some([4, 0, 0]));
        assert_eq!(world_position(&again, &[g2, b2], 0), world_position(&file, &[grp, b], 0));
        assert_eq!(world(&again), world(&file));
    }

    #[test]
    fn rename_and_move_are_one_undo_step_each() {
        let mut file = empty();
        let a = add_lopsided(&mut file, &[], [5, 3, 4], [7, -4, 2], 17);
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        let was = raw_name(&baker.file, a);
        let snap = ed.snapshot(&baker.file);
        objects::set_name(&mut baker.file, a, "Tower");
        ed.commit_graph(snap, &baker.file);
        // A drag: many small moves, one snapshot, one step.
        let at = world_position(&baker.file, &[a], 0).unwrap();
        let snap = ed.snapshot(&baker.file);
        for _ in 0..25 {
            objects::translate(&mut baker.file, &[a], [1, 0, 0], 0);
        }
        ed.commit_graph(snap, &baker.file);
        assert_eq!(world_position(&baker.file, &[a], 0), Some([at[0] + 25, at[1], at[2]]));
        assert!(matches!(ed.undo(&mut baker), Undone::Graph));
        assert_eq!(world_position(&baker.file, &[a], 0), Some(at));
        assert_eq!(raw_name(&baker.file, a), "Tower");
        assert!(matches!(ed.undo(&mut baker), Undone::Graph));
        assert_eq!(raw_name(&baker.file, a), was);
        assert!(!ed.can_undo());
    }

    #[test]
    fn moving_several_moves_each_by_the_same_world_amount() {
        let mut file = empty();
        let a = add_lopsided(&mut file, &[], [5, 3, 4], [6, 2, 0], 17);
        let b = add_lopsided(&mut file, &[], [2, 4, 3], [-3, 9, 5], 0);
        let grp = objects::group(&mut file, &[], &[a, b]).unwrap();
        // Inside a turned group a world move is still a world move.
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&grp) {
            frames[0].rotation = decode_rotation(17);
        }
        let before = world(&file);
        for n in [a, b] {
            objects::translate(&mut file, &[grp, n], [3, -2, 5], 0);
        }
        let mut want: Vec<[i32; 3]> = before.iter().map(|c| [c[0] + 3, c[1] - 2, c[2] + 5]).collect();
        want.sort();
        assert_eq!(world(&file), want);
    }
}
