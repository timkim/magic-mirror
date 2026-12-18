//! Rearranging objects and layers: dragging rows in the Outliner or on the timeline, and the
//! Move up / Move down buttons, menu items and keys (Ctrl+[ and Ctrl+]).
//!
//! What the order is, and what changing it changes in the file:
//! - Objects are listed in their group's child order (the nGRP's child list; at the top level,
//!   the root group's, split up by layer). Reordering rewrites that list, which is saved in the
//!   .vox and read by MagicaVoxel. It also decides which object wins where voxels of two objects
//!   overlap: the scene is baked in child order and the last one placed wins, so the lower row
//!   is the one drawn (scene.rs), in the app, the render, the farm and exports alike.
//! - Layers are listed in id order, as MagicaVoxel lists them, so reordering layers renumbers
//!   them: the layers listed (named, in use, or current) swap ids, and every node, the layer's
//!   name, colour and hidden flag (its LAYR dictionary), its lock (the sidecar .mm.json), the
//!   current layer and which rows are open go with it. MagicaVoxel's unnamed empty layers that
//!   aren't listed keep their ids.
//!
//! The pure part (`resolve`, `plan_drop`, `plan_step`, `plan_layers`, `apply`) works on the
//! file alone and is tested here; both panels turn their rows into `Line`s and use it.

use crate::objects;
use magic_prism::scene::{apply as rotate, mul_rot};
use magic_prism::vox::{Node, Rot3, VoxFile, IDENTITY};

/// One row of a panel's list, as far as dragging goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Layer(i32),
    /// An object: its path (open groups, then its transform node) and the layer it's under.
    Object { path: Vec<i32>, layer: i32 },
    /// Anything else (the timeline's Lights and Voxels rows): not dragged, not dropped on.
    Other,
}

/// What is being dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum Dragged {
    /// Objects in one group (`from`: its path; empty for the top level).
    Objects { nodes: Vec<i32>, from: Vec<i32> },
    Layer(i32),
}

/// Where a drop would land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    /// Between rows: before line `index` (`lines.len()`: after the last), at `depth` (the level
    /// the insertion line is drawn at: 0 between layers, 1 the top level, 2 inside a group...).
    Gap { index: usize, depth: usize },
    /// On a layer's row: to the end of that layer.
    OnLayer(i32),
}

/// Where in the scene a gap is.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The group the objects would go in (its path; empty: the top level).
    pub parent: Vec<i32>,
    pub anchor: Anchor,
    /// The layer listed there.
    pub layer: i32,
    /// The level it's at (1: the top level).
    pub depth: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Before(i32),
    After(i32),
    /// After the last object on the layer (top level).
    End,
}

/// A change to one group's children.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectMove {
    /// The objects moved, in the order they end up in.
    pub nodes: Vec<i32>,
    /// The group they were in, and the group they go to (paths; empty: the top level).
    pub from: Vec<i32>,
    pub to: Vec<i32>,
    /// `to`'s children afterwards.
    pub children: Vec<i32>,
    /// The layer they're put on (moving to another layer or into or out of a group).
    pub layer: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// Nothing would change.
    Nothing,
    /// Can't be done (why, in the status line's words).
    Refuse(String),
    Objects(ObjectMove),
    /// Layer ids renumbered: (old, new) for each layer that changes id.
    Layers(Vec<(i32, i32)>),
}

/// A layer id after a renumbering.
pub fn remap(map: &[(i32, i32)], id: i32) -> i32 {
    map.iter().find(|m| m.0 == id).map(|m| m.1).unwrap_or(id)
}

/// The layer a renumbering moved, by its new id (`plan_layers` puts it first).
pub fn moved_layer(map: &[(i32, i32)]) -> i32 {
    map.first().map(|m| m.1).unwrap_or(0)
}

/// The layers both panels list, in order: in use by a top-level object, named, or current.
pub fn listed_layers(file: &VoxFile, current: Option<i32>) -> Vec<i32> {
    let mut ids = objects::layers_in_use(file);
    if let Some(c) = current {
        if !ids.contains(&c) {
            ids.push(c);
            ids.sort_unstable();
        }
    }
    ids
}

/// The gap at line `index` as a place in the scene: before the object below it, or after the
/// object above it (at the level `depth` asks for, when the row above is deeper than the row
/// below, so a drop under a group's last child can go in the group or after it), or at the end
/// of the layer above. None above the first layer.
pub fn resolve(lines: &[Line], index: usize, depth: usize) -> Option<Spot> {
    let below = lines.iter().skip(index).find(|l| !matches!(l, Line::Other));
    let above = lines[..index.min(lines.len())].iter().rev().find(|l| !matches!(l, Line::Other));
    let lowest = match below {
        Some(Line::Object { path, .. }) => path.len(),
        _ => 1,
    };
    match (above, below) {
        (Some(Line::Object { path: a, layer }), _) if a.len() > lowest || !matches!(below, Some(Line::Object { .. })) => {
            let d = depth.clamp(lowest, a.len());
            if d == lowest {
                if let Some(Line::Object { path: b, layer }) = below {
                    return Some(Spot { parent: b[..b.len() - 1].to_vec(), anchor: Anchor::Before(*b.last()?), layer: *layer, depth: b.len() });
                }
            }
            Some(Spot { parent: a[..d - 1].to_vec(), anchor: Anchor::After(a[d - 1]), layer: *layer, depth: d })
        }
        (_, Some(Line::Object { path: b, layer })) => Some(Spot { parent: b[..b.len() - 1].to_vec(), anchor: Anchor::Before(*b.last()?), layer: *layer, depth: b.len() }),
        (Some(Line::Layer(l)), _) => Some(Spot { parent: vec![], anchor: Anchor::End, layer: *l, depth: 1 }),
        _ => None,
    }
}

/// Where a drag over line `row` (`frac`: how far down the row the pointer is, 0 to 1; `depth`:
/// the level under the pointer's x) would drop. Objects: the gap above or below an object row,
/// on a layer row's middle, or the gap above or below it near its edges. Layers: before or after
/// the layer the row belongs to (never between a layer and its objects).
pub fn hover(lines: &[Line], what: &Dragged, row: usize, frac: f32, depth: usize) -> Option<At> {
    if lines.is_empty() {
        return None;
    }
    let row = row.min(lines.len() - 1);
    match what {
        Dragged::Objects { .. } => match &lines[row] {
            Line::Layer(l) if (0.25..=0.75).contains(&frac) => Some(At::OnLayer(*l)),
            _ => {
                let index = if frac < 0.5 { row } else { row + 1 };
                resolve(lines, index, depth).map(|s| At::Gap { index, depth: s.depth })
            }
        },
        Dragged::Layer(_) => {
            // The layer this row is under, and where its rows end.
            let start = lines[..=row].iter().rposition(|l| matches!(l, Line::Layer(_)))?;
            let end = lines.iter().enumerate().skip(start + 1).find(|(_, l)| matches!(l, Line::Layer(_))).map(|(i, _)| i).unwrap_or(lines.len());
            let upper = row == start && frac < 0.5;
            Some(At::Gap { index: if upper { start } else { end }, depth: 0 })
        }
    }
}

/// The pose of the frame inside the group at the end of `path` (the top level: the root's), if
/// it doesn't change over time; else the name of the group that moves.
fn still_pose(file: &VoxFile, path: &[i32]) -> Result<(Rot3, [i32; 3]), String> {
    let mut rot = IDENTITY;
    let mut tr = [0; 3];
    for &id in std::iter::once(&0).chain(path) {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get(&id) {
            let Some(f) = frames.first() else { continue };
            if frames.iter().any(|g| g.rotation != f.rotation || g.translation != f.translation) {
                return Err(crate::edit::name_of(file, id));
            }
            let t = rotate(&rot, f.translation);
            tr = [tr[0] + t[0], tr[1] + t[1], tr[2] + t[2]];
            rot = mul_rot(&rot, &f.rotation);
        }
    }
    Ok((rot, tr))
}

fn transpose(r: &Rot3) -> Rot3 {
    [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]]
}

fn layer_of(file: &VoxFile, node: i32) -> Option<i32> {
    crate::layers::layer_of(file, node)
}

/// What dropping `what` at `at` would do.
pub fn plan_drop(file: &VoxFile, lines: &[Line], what: &Dragged, at: At) -> Plan {
    match (what, at) {
        (Dragged::Layer(id), At::Gap { index, .. }) => {
            let listed: Vec<i32> = lines.iter().filter_map(|l| if let Line::Layer(l) = l { Some(*l) } else { None }).collect();
            let to = lines[..index.min(lines.len())].iter().filter(|l| matches!(l, Line::Layer(_))).count();
            plan_layers(&listed, *id, to)
        }
        (Dragged::Layer(_), At::OnLayer(_)) => Plan::Nothing,
        (Dragged::Objects { nodes, from }, At::OnLayer(l)) => plan_objects(file, nodes, from, &Spot { parent: vec![], anchor: Anchor::End, layer: l, depth: 1 }),
        (Dragged::Objects { nodes, from }, At::Gap { index, depth }) => match resolve(lines, index, depth) {
            Some(spot) => plan_objects(file, nodes, from, &spot),
            None => Plan::Nothing,
        },
    }
}

/// Put `nodes` (in the group `from`) at `spot`.
pub fn plan_objects(file: &VoxFile, nodes: &[i32], from: &[i32], spot: &Spot) -> Plan {
    let old = objects::children_at(file, from);
    let moving: Vec<i32> = old.iter().copied().filter(|c| nodes.contains(c)).collect();
    if moving.is_empty() {
        return Plan::Nothing;
    }
    if spot.parent.iter().any(|p| moving.contains(p)) {
        return Plan::Refuse("A group can't go inside itself".into());
    }
    let target = if spot.parent == from { old.clone() } else { objects::children_at(file, &spot.parent) };
    let pos = |n: i32| target.iter().position(|&c| c == n);
    let at = match spot.anchor {
        Anchor::Before(b) => pos(b),
        Anchor::After(a) => pos(a).map(|i| i + 1),
        Anchor::End => Some(target.iter().rposition(|&c| !moving.contains(&c) && spot.parent.is_empty() && layer_of(file, c) == Some(spot.layer)).map(|i| i + 1).unwrap_or(target.len())),
    };
    let Some(at) = at else { return Plan::Nothing };
    let before = target[..at].iter().filter(|c| !moving.contains(c)).count();
    let mut children: Vec<i32> = target.iter().copied().filter(|c| !moving.contains(c)).collect();
    children.splice(before..before, moving.iter().copied());
    let moved_group = spot.parent != from;
    let layer = (spot.parent.is_empty() || moved_group).then_some(spot.layer);
    let relayer = layer.is_some_and(|l| moving.iter().any(|&n| layer_of(file, n) != Some(l)));
    if !moved_group && children == old && !relayer {
        return Plan::Nothing;
    }
    if moved_group {
        for path in [from, &spot.parent[..]] {
            if let Err(name) = still_pose(file, path) {
                return Plan::Refuse(format!("\"{name}\" moves over time, so the objects can't keep their place going into or out of it: ungroup or move them another way"));
            }
        }
    }
    Plan::Objects(ObjectMove { nodes: moving, from: from.to_vec(), to: spot.parent.clone(), children, layer })
}

/// Move up (or down): each of `nodes` (in the group `parent`) swaps with the object listed above
/// (below) it, within its layer at the top level. Objects already at the top (bottom) stay, so
/// nothing changes once they're all there.
pub fn plan_step(file: &VoxFile, nodes: &[i32], parent: &[i32], up: bool) -> Plan {
    let old = objects::children_at(file, parent);
    let picked: Vec<i32> = old.iter().copied().filter(|c| nodes.contains(c)).collect();
    if picked.is_empty() {
        return Plan::Nothing;
    }
    let mut children = old.clone();
    // The rows listed together: at the top level, one run per layer, kept in their places.
    let runs: Vec<Vec<usize>> = if parent.is_empty() {
        let mut by: Vec<(Option<i32>, Vec<usize>)> = vec![];
        for (i, &c) in old.iter().enumerate() {
            let l = layer_of(file, c);
            match by.iter_mut().find(|b| b.0 == l) {
                Some(b) => b.1.push(i),
                None => by.push((l, vec![i])),
            }
        }
        by.into_iter().map(|b| b.1).collect()
    } else {
        vec![(0..old.len()).collect()]
    };
    for slots in runs {
        let mut seq: Vec<i32> = slots.iter().map(|&i| old[i]).collect();
        let sel = |n: i32| picked.contains(&n);
        if up {
            for i in 1..seq.len() {
                if sel(seq[i]) && !sel(seq[i - 1]) {
                    seq.swap(i - 1, i);
                }
            }
        } else {
            for i in (0..seq.len().saturating_sub(1)).rev() {
                if sel(seq[i]) && !sel(seq[i + 1]) {
                    seq.swap(i, i + 1);
                }
            }
        }
        for (k, &i) in slots.iter().enumerate() {
            children[i] = seq[k];
        }
    }
    if children == old {
        return Plan::Nothing;
    }
    Plan::Objects(ObjectMove { nodes: children.iter().copied().filter(|c| picked.contains(c)).collect(), from: parent.to_vec(), to: parent.to_vec(), children, layer: None })
}

/// Move layer `id` to position `to` among `listed` (an insertion index in the list as it is:
/// 0 first, `listed.len()` last). The listed ids (in id order) are handed out again in the new
/// order.
pub fn plan_layers(listed: &[i32], id: i32, to: usize) -> Plan {
    let Some(k) = listed.iter().position(|&l| l == id) else { return Plan::Nothing };
    let mut order: Vec<i32> = listed.iter().copied().filter(|&l| l != id).collect();
    let at = if to > k { to - 1 } else { to }.min(order.len());
    order.insert(at, id);
    let mut map: Vec<(i32, i32)> = order.iter().zip(listed).filter(|(a, b)| a != b).map(|(&a, &b)| (a, b)).collect();
    // The layer moved first (`moved_layer`).
    map.sort_by_key(|m| m.0 != id);
    if map.is_empty() {
        Plan::Nothing
    } else {
        Plan::Layers(map)
    }
}

/// Move a layer one place up or down among the listed layers (nothing at the ends).
pub fn plan_layer_step(listed: &[i32], id: i32, up: bool) -> Plan {
    let Some(k) = listed.iter().position(|&l| l == id) else { return Plan::Nothing };
    match up {
        true if k > 0 => plan_layers(listed, id, k - 1),
        false if k + 1 < listed.len() => plan_layers(listed, id, k + 2),
        _ => Plan::Nothing,
    }
}

/// Make the change. Objects moved into or out of a group keep their place in the world: the
/// difference between the two groups' poses (checked still by `plan_objects`) goes into every
/// key of theirs.
pub fn apply(file: &mut VoxFile, plan: &Plan) {
    match plan {
        Plan::Objects(m) => {
            if m.from != m.to {
                let (Ok((rp, tp)), Ok((rq, tq))) = (still_pose(file, &m.from), still_pose(file, &m.to)) else { return };
                let back = transpose(&rq);
                let a = mul_rot(&back, &rp);
                let b = rotate(&back, [tp[0] - tq[0], tp[1] - tq[1], tp[2] - tq[2]]);
                if a != IDENTITY || b != [0; 3] {
                    for n in &m.nodes {
                        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(n) {
                            for f in frames.iter_mut() {
                                let t = rotate(&a, f.translation);
                                f.translation = [t[0] + b[0], t[1] + b[1], t[2] + b[2]];
                                f.rotation = mul_rot(&a, &f.rotation);
                            }
                        }
                    }
                }
                let mut probe = m.from.clone();
                probe.push(-1);
                if let Some(Node::Group { children, .. }) = objects::parent_group(file, &probe).and_then(|g| file.nodes.get_mut(&g)) {
                    children.retain(|c| !m.nodes.contains(c));
                }
            }
            let mut probe = m.to.clone();
            probe.push(-1);
            if let Some(Node::Group { children, .. }) = objects::parent_group(file, &probe).and_then(|g| file.nodes.get_mut(&g)) {
                *children = m.children.clone();
            }
            if let Some(l) = m.layer {
                for &n in &m.nodes {
                    objects::set_layer(file, n, l);
                }
            }
        }
        Plan::Layers(map) => {
            for n in file.nodes.values_mut() {
                if let Node::Transform { layer, .. } = n {
                    *layer = remap(map, *layer);
                }
            }
            for l in file.layers.iter_mut() {
                l.0 = remap(map, l.0);
            }
            file.layers.sort_by_key(|l| l.0);
            for h in file.hidden_layers.iter_mut() {
                *h = remap(map, *h);
            }
        }
        _ => {}
    }
}

/// The text by the pointer while dragging.
pub fn label(file: &VoxFile, what: &Dragged, plan: &Plan) -> String {
    let what_text = match what {
        Dragged::Objects { nodes, .. } if nodes.len() == 1 => format!("\"{}\"", crate::edit::name_of(file, nodes[0])),
        Dragged::Objects { nodes, .. } => format!("{} objects", nodes.len()),
        Dragged::Layer(id) => crate::outliner::layer_name(file, *id),
    };
    match plan {
        Plan::Nothing => format!("{what_text}: drop between rows to move it, on a layer to move it there (Esc cancels)"),
        Plan::Refuse(why) => why.clone(),
        Plan::Layers(_) => format!("Move {what_text} here"),
        Plan::Objects(m) => {
            let place = if m.to != m.from {
                match m.to.last() {
                    Some(&g) => format!(" into \"{}\"", crate::edit::name_of(file, g)),
                    None => " out of the group".into(),
                }
            } else {
                String::new()
            };
            let layer = match m.layer {
                Some(l) if m.to.is_empty() && m.nodes.iter().any(|&n| layer_of(file, n) != Some(l)) => format!(" to {}", crate::outliner::layer_name(file, l)),
                _ => String::new(),
            };
            format!("Move {what_text}{place}{layer}")
        }
    }
}

/// A row drag in progress (either panel).
#[derive(Clone, Debug, PartialEq)]
pub struct RowDrag {
    pub what: Dragged,
    pub at: Option<At>,
    pub plan: Plan,
    pub label: String,
}

impl RowDrag {
    pub fn new(what: Dragged) -> Self {
        RowDrag { what, at: None, plan: Plan::Nothing, label: String::new() }
    }

    /// Follow the pointer: where it would drop now, and what that would do.
    pub fn update(&mut self, file: &VoxFile, lines: &[Line], at: Option<At>) {
        if at != self.at || self.label.is_empty() {
            self.at = at;
            self.plan = at.map(|a| plan_drop(file, lines, &self.what, a)).unwrap_or(Plan::Nothing);
            self.label = label(file, &self.what, &self.plan);
        }
    }
}

/// While dragging rows: how far to scroll the list this frame, with the pointer `y` near the top
/// or bottom of a list spanning `top`..`bottom`.
pub fn edge_scroll(y: f32, top: f32, bottom: f32) -> f32 {
    const EDGE: f32 = 18.0;
    if y < top + EDGE {
        -((top + EDGE - y).min(EDGE * 2.0) * 0.5).max(2.0)
    } else if y > bottom - EDGE {
        ((y - (bottom - EDGE)).min(EDGE * 2.0) * 0.5).max(2.0)
    } else {
        0.0
    }
}

/// Paint the insertion line for a gap at `y`, indented to `x`.
pub fn paint_line(painter: &eframe::egui::Painter, x: f32, right: f32, y: f32) {
    use eframe::egui;
    let c = crate::theme::LIVE;
    painter.line_segment([egui::pos2(x, y), egui::pos2(right, y)], egui::Stroke::new(2.0, c));
    painter.circle_stroke(egui::pos2(x, y), 3.0, egui::Stroke::new(1.5, c));
}

/// The label by the pointer.
pub fn paint_label(ctx: &eframe::egui::Context, text: &str, at: eframe::egui::Pos2, refused: bool) {
    use eframe::egui;
    ctx.set_cursor_icon(if refused { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::Grabbing });
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("row-drag-label")));
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), crate::theme::INK);
    let r = egui::Rect::from_min_size(at + egui::vec2(14.0, 10.0), galley.size() + egui::vec2(12.0, 6.0));
    painter.rect_filled(r, 3.0, crate::theme::SLAB);
    painter.rect_stroke(r, 3.0, egui::Stroke::new(1.0, crate::theme::RULE), egui::StrokeKind::Inside);
    painter.galley(r.min + egui::vec2(6.0, 3.0), galley, crate::theme::INK);
}

/// The hover text of the Move up / Move down buttons and menu items.
pub const UP_TIP: &str = "Move up (Ctrl+[): the selected objects one place up in their group or layer, or with no object selected, the current layer one place up. Where objects overlap, the lower one in the list is drawn";
pub const DOWN_TIP: &str = "Move down (Ctrl+]): the selected objects one place down in their group or layer, or with no object selected, the current layer one place down. Where objects overlap, the lower one in the list is drawn";

/// Small ▲ ▼ buttons (dimmed when there's nothing to move that way); Some(up) when clicked.
/// `rtl`: the ui lays out right to left (▼ is added first, so ▲ still shows first).
pub fn arrows(ui: &mut eframe::egui::Ui, can: [bool; 2], rtl: bool) -> Option<bool> {
    use eframe::egui;
    let mut out = None;
    let mut both = [(true, crate::icons::ARROW_UP, UP_TIP, can[0]), (false, crate::icons::ARROW_DOWN, DOWN_TIP, can[1])];
    if rtl {
        both.reverse();
    }
    for (up, glyph, tip, ok) in both {
        let b = egui::Button::new(egui::RichText::new(glyph).size(12.0)).frame(false);
        if ui.add_enabled(ok, b).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
            out = Some(up);
        }
    }
    out
}

/// The cached answer to "can the selection (or the current layer) move up / down?", kept until
/// the scene, the selection or the current layer changes (so it isn't worked out every frame).
#[derive(Default)]
pub struct MoveCache {
    key: Option<(u64, Vec<i32>, Vec<i32>, Option<i32>, bool)>,
    can: [bool; 2],
}

impl MoveCache {
    /// As of the last `can_move`.
    pub fn can(&self) -> [bool; 2] {
        self.can
    }
}

/// What the Move up / Move down buttons act on now.
pub enum Mover {
    Objects { nodes: Vec<i32>, parent: Vec<i32> },
    Layer(i32),
    None,
}

impl crate::app::MirrorApp {
    fn mover(&self) -> Mover {
        if self.editor.editing.is_none() {
            let nodes = self.editor.objects();
            if !nodes.is_empty() {
                return Mover::Objects { nodes, parent: self.editor.focus.clone() };
            }
        }
        match self.tl.current_layer {
            Some(l) if self.editor.objects().is_empty() => Mover::Layer(l),
            _ => Mover::None,
        }
    }

    fn plan_move(&self, up: bool) -> Plan {
        let Some(s) = &self.scene else { return Plan::Nothing };
        let file = &s.baker.file;
        match self.mover() {
            Mover::Objects { nodes, parent } => plan_step(file, &nodes, &parent, up),
            Mover::Layer(l) => plan_layer_step(&listed_layers(file, self.tl.current_layer), l, up),
            Mover::None => Plan::Nothing,
        }
    }

    /// Whether Move up and Move down would do anything now: [up, down].
    pub fn can_move(&mut self) -> [bool; 2] {
        let key = (self.tl.generation, self.editor.objects(), self.editor.focus.clone(), self.tl.current_layer, self.editor.editing.is_some());
        if self.tl.move_cache.key.as_ref() != Some(&key) {
            let can = [self.plan_move(true) != Plan::Nothing, self.plan_move(false) != Plan::Nothing];
            self.tl.move_cache = MoveCache { key: Some(key), can };
        }
        self.tl.move_cache.can
    }

    /// Move up / Move down (buttons, menus, Ctrl+[ and Ctrl+]): one undo step, nothing at the edge.
    pub fn move_step(&mut self, up: bool) {
        if self.editor.editing.is_some() {
            return self.say("Leave the model (Esc) to move it up or down in the list");
        }
        match self.plan_move(up) {
            Plan::Nothing => match self.mover() {
                Mover::None => self.say("Select objects, or click a layer, to move them up or down"),
                _ => self.say(if up { "Already at the top of its layer or group" } else { "Already at the bottom of its layer or group" }),
            },
            plan => {
                self.apply_plan(plan, if up { "Move up" } else { "Move down" });
            }
        }
    }

    /// A layer row's menu: move that layer up or down.
    pub fn move_layer_step(&mut self, id: i32, up: bool) {
        let Some(s) = &self.scene else { return };
        let plan = plan_layer_step(&listed_layers(&s.baker.file, self.tl.current_layer), id, up);
        if plan == Plan::Nothing {
            return self.say(if up { "Already the first layer" } else { "Already the last layer" });
        }
        self.apply_plan(plan, if up { "Move up" } else { "Move down" });
    }

    /// Do a planned move as one undo step, and have the selection, the current layer, the open
    /// rows and the lists follow it.
    pub fn apply_plan(&mut self, plan: Plan, how: &str) {
        let Some(s) = &mut self.scene else { return };
        match plan {
            Plan::Nothing => {}
            Plan::Refuse(why) => self.say(why),
            Plan::Objects(m) => {
                let snap = self.editor.snapshot(&s.baker.file);
                apply(&mut s.baker.file, &Plan::Objects(m.clone()));
                self.editor.commit_graph(snap, &s.baker.file);
                self.editor.name(format!("Reorder {}", if m.nodes.len() == 1 { "1 object".to_string() } else { format!("{} objects", m.nodes.len()) }));
                // The moved objects stay (or become) the selection, where they are now; on a
                // locked layer they can't be selected.
                let locked = m.layer.is_some_and(|l| self.editor.locked_layers.contains(&l));
                if self.editor.editing.is_some() && m.from != m.to {
                    self.editor.editing = None;
                }
                if self.editor.editing.is_none() {
                    if locked {
                        self.editor.select_only(None);
                    } else {
                        self.editor.focus = m.to.clone();
                        self.editor.select_only(m.nodes.first().copied());
                        self.editor.also = m.nodes.iter().skip(1).copied().collect();
                    }
                }
                self.tl.camera_selected = false;
                self.graph_changed(true);
                // Where voxels overlap, the order decides which is drawn: redraw where they are
                // (the placements are the same, so `graph_changed` found nothing to redraw).
                if let Some(s) = &mut self.scene {
                    let boxes: Vec<_> = m.nodes.iter().filter_map(|n| s.bounds.get(n)).filter_map(|(lo, hi)| s.baker.grid_box(*lo, *hi)).collect();
                    let up = s.baker.refresh(&boxes);
                    self.upload(&up);
                }
                if let (Some(s), Some(&first)) = (&self.scene, m.nodes.first()) {
                    self.outl.reveal(&s.outline, first);
                    self.tl.show_node(first);
                }
                let n = m.nodes.len();
                let what = if n == 1 { "1 object".to_string() } else { format!("{n} objects") };
                let file = &self.scene.as_ref().unwrap().baker.file;
                let place = if m.from != m.to {
                    match m.to.last() {
                        Some(&g) => format!(" into \"{}\"", crate::edit::name_of(file, g)),
                        None => " out of the group".into(),
                    }
                } else {
                    String::new()
                };
                let layer = m.layer.filter(|_| m.to.is_empty()).map(|l| format!(" on {}", crate::outliner::layer_name(file, l))).unwrap_or_default();
                let note = if locked { " (the layer is locked, so they can't be selected)" } else { "" };
                self.log.add("layers", format!("{how}: objects {:?} from {:?} to {:?}, layer {:?}", m.nodes, m.from, m.to, m.layer));
                self.say(format!("Moved {what}{place}{layer}{note}"));
            }
            Plan::Layers(map) => {
                let len = self.editor.undo_len();
                let snap = self.editor.snapshot(&s.baker.file);
                let before = crate::edit::layer_state(&s.baker.file);
                apply(&mut s.baker.file, &Plan::Layers(map.clone()));
                self.editor.commit_graph(snap, &s.baker.file);
                self.editor.push_layers(before, crate::edit::layer_state(&s.baker.file));
                self.editor.push_layer_ids(map.clone());
                self.editor.join_since(len);
                self.editor.name("Reorder layers");
                self.editor.locked_layers = self.editor.locked_layers.iter().map(|&l| remap(&map, l)).collect();
                self.relabel_layers(&map);
                self.layers_dirty = true;
                self.graph_changed(true);
                let moved = moved_layer(&map);
                self.outl.show_key(crate::outliner::Key::Layer(moved));
                let name = crate::outliner::layer_name(&self.scene.as_ref().unwrap().baker.file, moved);
                self.log.add("layers", format!("{how}: layer ids {map:?}"));
                let others = map.len() - 1;
                self.say(format!("Moved {name}: it is layer {moved} now, and {others} other layer{} renumbered (MagicaVoxel lists layers by number)", if others == 1 { " was" } else { "s were" }));
            }
        }
    }

    /// Layers were renumbered (a reorder, or its undo or redo): the current layer, the open rows
    /// and a rename in progress follow. (The locks follow in the editor.)
    pub fn relabel_layers(&mut self, map: &[(i32, i32)]) {
        use crate::timeline::RowKey;
        let current = self.tl.current_layer.map(|l| remap(map, l));
        self.tl.set_current_layer(current);
        self.tl.open = self.tl.open.iter().map(|k| if let RowKey::Layer(l) = k { RowKey::Layer(remap(map, *l)) } else { *k }).collect();
        if matches!(self.tl.rename, Some((RowKey::Layer(_), ..))) {
            self.tl.rename = None;
        }
        self.outl.relabel_layers(map);
        self.tl.generation += 1;
    }

    /// A drop from either panel's row drag.
    pub fn drop_rows(&mut self, d: RowDrag) {
        match d.plan {
            Plan::Nothing => {}
            plan => self.apply_plan(plan, "Drag"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Editor;
    use crate::outliner;
    use magic_prism::scene::{place_models, SceneBaker};
    use magic_prism::vox;
    use magic_prism::vox_write::{new_scene, save, Changes};
    use std::collections::HashMap;

    fn top(f: &VoxFile) -> Vec<i32> {
        objects::children_at(f, &[])
    }

    fn model(f: &mut VoxFile, name: &str, layer: i32, at: [i32; 3]) -> i32 {
        let n = objects::add_model(f, &[], [2, 2, 2], at, 0).unwrap();
        objects::set_name(f, n, name);
        objects::set_layer(f, n, layer);
        let m = f.models.len() - 1;
        f.models[m].voxels = vec![[0, 0, 0, (n % 200 + 1) as u8]];
        n
    }

    /// A new scene emptied, then a b c d on layer 0, e f on layer 2, and a group g (holding
    /// x and y, moved to (10, 0, 0)) on layer 0.
    fn scene() -> (Vec<u8>, VoxFile, HashMap<&'static str, i32>) {
        let bytes = new_scene();
        let mut f = vox::parse(&bytes).unwrap();
        for c in top(&f) {
            objects::delete(&mut f, &[c]);
        }
        objects::rename_layer(&mut f, 0, "Ground");
        objects::rename_layer(&mut f, 2, "Fish");
        let mut ids = HashMap::new();
        for (i, name) in ["a", "b", "c", "d"].iter().enumerate() {
            ids.insert(*name, model(&mut f, name, 0, [i as i32 * 4, 0, 0]));
        }
        for (i, name) in ["e", "f"].iter().enumerate() {
            ids.insert(*name, model(&mut f, name, 2, [i as i32 * 4, 20, 0]));
        }
        let x = model(&mut f, "x", 0, [0, 40, 0]);
        let y = model(&mut f, "y", 0, [4, 40, 0]);
        let g = objects::group(&mut f, &[], &[x, y]).unwrap();
        objects::set_name(&mut f, g, "g");
        objects::set_position(&mut f, g, [10, 0, 0], None);
        ids.extend([("x", x), ("y", y), ("g", g)]);
        (bytes, f, ids)
    }

    fn plan_layers_map(listed: &[i32], id: i32, to: usize) -> Vec<(i32, i32)> {
        match plan_layers(listed, id, to) {
            Plan::Layers(m) => m,
            p => panic!("{p:?}"),
        }
    }

    fn names(f: &VoxFile, ids: &[i32]) -> Vec<String> {
        ids.iter().map(|&n| crate::edit::name_of(f, n)).collect()
    }

    /// The outliner's rows as lines (with g open).
    fn lines(f: &VoxFile, open: &[i32]) -> Vec<Line> {
        let set: HashMap<outliner::Key, bool> = open.iter().map(|&g| (outliner::Key::Node(g), true)).collect();
        outliner::rows(f, &outliner::build(f), &set, None).iter().map(outliner::line).collect()
    }

    fn sketch(ls: &[Line], f: &VoxFile) -> Vec<String> {
        ls.iter()
            .map(|l| match l {
                Line::Layer(id) => format!("[{}]", outliner::layer_name(f, *id)),
                Line::Object { path, .. } => format!("{}{}", "  ".repeat(path.len() - 1), crate::edit::name_of(f, *path.last().unwrap())),
                Line::Other => "-".into(),
            })
            .collect()
    }

    fn drop(f: &mut VoxFile, ls: &[Line], what: Dragged, at: At) -> Plan {
        let p = plan_drop(f, ls, &what, at);
        apply(f, &p);
        p
    }

    fn objs(nodes: &[i32], from: &[i32]) -> Dragged {
        Dragged::Objects { nodes: nodes.to_vec(), from: from.to_vec() }
    }

    /// World positions of every placed model, as (model, rotation, translation), sorted.
    fn world(f: &VoxFile) -> Vec<(usize, Rot3, [i32; 3])> {
        let mut v: Vec<_> = place_models(f, 0).into_iter().map(|p| (p.model, p.rotation, p.translation)).collect();
        v.sort();
        v
    }

    #[test]
    fn the_list_is_the_child_order_split_by_layer() {
        let (_, f, _) = scene();
        assert_eq!(sketch(&lines(&f, &[]), &f), vec!["[Ground]", "a", "b", "c", "d", "g", "[Fish]", "e", "f"]);
    }

    #[test]
    fn reorder_within_a_layer_up_down_first_last() {
        let (_, mut f, id) = scene();
        let ls = lines(&f, &[]);
        // d to between a and b (the gap above b: line 2).
        assert!(matches!(drop(&mut f, &ls, objs(&[id["d"]], &[]), At::Gap { index: 2, depth: 1 }), Plan::Objects(_)));
        assert_eq!(sketch(&lines(&f, &[]), &f)[1..6], ["a", "d", "b", "c", "g"]);
        // a to the last place on its layer (the gap above Fish), b to the first (below Ground).
        let ls = lines(&f, &[]);
        drop(&mut f, &ls, objs(&[id["a"]], &[]), At::Gap { index: 6, depth: 1 });
        let ls = lines(&f, &[]);
        drop(&mut f, &ls, objs(&[id["b"]], &[]), At::Gap { index: 1, depth: 1 });
        assert_eq!(sketch(&lines(&f, &[]), &f), vec!["[Ground]", "b", "d", "c", "g", "a", "[Fish]", "e", "f"]);
        // The same layers: nothing else changed.
        assert!([id["a"], id["b"], id["d"]].iter().all(|&n| layer_of(&f, n) == Some(0)));
    }

    #[test]
    fn a_selection_moves_together_keeping_its_order() {
        let (_, mut f, id) = scene();
        let ls = lines(&f, &[]);
        // c and a (picked in that order, not next to each other) after d.
        drop(&mut f, &ls, objs(&[id["c"], id["a"]], &[]), At::Gap { index: 5, depth: 1 });
        assert_eq!(sketch(&lines(&f, &[]), &f)[1..6], ["b", "d", "a", "c", "g"]);
    }

    #[test]
    fn dropping_between_rows_of_another_layer_moves_it_there_at_that_place() {
        let (_, mut f, id) = scene();
        let ls = lines(&f, &[]);
        // b between e and f.
        let p = drop(&mut f, &ls, objs(&[id["b"]], &[]), At::Gap { index: 8, depth: 1 });
        assert!(matches!(p, Plan::Objects(ObjectMove { layer: Some(2), .. })));
        assert_eq!(sketch(&lines(&f, &[]), &f), vec!["[Ground]", "a", "c", "d", "g", "[Fish]", "e", "b", "f"]);
        assert_eq!(layer_of(&f, id["b"]), Some(2));
        // On a layer's row: to the end of that layer.
        let ls = lines(&f, &[]);
        drop(&mut f, &ls, objs(&[id["a"]], &[]), At::OnLayer(2));
        assert_eq!(sketch(&lines(&f, &[]), &f)[4..], ["[Fish]", "e", "b", "f", "a"]);
        // Below the last layer row's objects (the end of the list): the end of Fish.
        let ls = lines(&f, &[]);
        drop(&mut f, &ls, objs(&[id["c"]], &[]), At::Gap { index: ls.len(), depth: 1 });
        assert_eq!(sketch(&lines(&f, &[]), &f).last().unwrap(), "c");
        assert_eq!(layer_of(&f, id["c"]), Some(2));
    }

    #[test]
    fn drops_that_change_nothing_plan_nothing() {
        let (bytes, mut f, id) = scene();
        let before = f.clone();
        let ls = lines(&f, &[]);
        // b just above or just below itself; on its own layer's row when it's last there.
        assert_eq!(plan_drop(&f, &ls, &objs(&[id["b"]], &[]), At::Gap { index: 2, depth: 1 }), Plan::Nothing);
        assert_eq!(plan_drop(&f, &ls, &objs(&[id["b"]], &[]), At::Gap { index: 3, depth: 1 }), Plan::Nothing);
        assert_eq!(plan_drop(&f, &ls, &objs(&[id["f"]], &[]), At::OnLayer(2)), Plan::Nothing);
        // Above the first layer: nowhere.
        assert_eq!(plan_drop(&f, &ls, &objs(&[id["b"]], &[]), At::Gap { index: 0, depth: 1 }), Plan::Nothing);
        // A layer dropped where it is.
        assert_eq!(plan_drop(&f, &ls, &Dragged::Layer(0), At::Gap { index: 0, depth: 0 }), Plan::Nothing);
        assert_eq!(plan_drop(&f, &ls, &Dragged::Layer(0), At::Gap { index: 6, depth: 0 }), Plan::Nothing);
        // Applying nothing changes nothing (the app makes no undo step and no unsaved mark for
        // Plan::Nothing: apply_plan does nothing with it).
        apply(&mut f, &Plan::Nothing);
        let changes = Changes { graph: true, layers: true, ..Default::default() };
        assert_eq!(save(&bytes, &f, &changes), save(&bytes, &before, &changes));
        // An untouched file still saves byte for byte.
        assert_eq!(save(&bytes, &vox::parse(&bytes).unwrap(), &Changes::default()), bytes);
    }

    #[test]
    fn into_and_out_of_a_group_keep_world_position() {
        let (_, mut f, id) = scene();
        let w = world(&f);
        let b0 = objects::pose(&f, id["b"], 0).unwrap().1;
        let ls = lines(&f, &[id["g"]]);
        assert_eq!(sketch(&ls, &f), vec!["[Ground]", "a", "b", "c", "d", "g", "  x", "  y", "[Fish]", "e", "f"]);
        // b between x and y: into g.
        let p = drop(&mut f, &ls, objs(&[id["b"]], &[]), At::Gap { index: 7, depth: 2 });
        assert!(matches!(&p, Plan::Objects(m) if m.to == vec![id["g"]]), "{p:?}");
        assert_eq!(names(&f, &objects::children_at(&f, &[id["g"]])), ["x", "b", "y"]);
        assert_eq!(world(&f), w, "nothing moved in the world");
        assert_eq!(objects::pose(&f, id["b"], 0).unwrap().1, [b0[0] - 10, b0[1], b0[2]], "its place is now relative to the group");
        // Under the group's last child, at the top level's depth: out, after the group.
        let ls = lines(&f, &[id["g"]]);
        let i = ls.iter().position(|l| *l == Line::Layer(2)).unwrap();
        let p = drop(&mut f, &ls, objs(&[id["y"]], &[id["g"]]), At::Gap { index: i, depth: 1 });
        assert!(matches!(&p, Plan::Objects(m) if m.to.is_empty() && m.layer == Some(0)), "{p:?}");
        assert_eq!(sketch(&lines(&f, &[id["g"]]), &f)[1..8], ["a", "c", "d", "g", "  x", "  b", "y"]);
        assert_eq!(world(&f), w);
        // The same gap at the children's depth: the end of the group.
        let ls = lines(&f, &[id["g"]]);
        let at = At::Gap { index: ls.iter().position(|l| matches!(l, Line::Object { path, .. } if path == &vec![id["y"]])).unwrap(), depth: 2 };
        let p = plan_drop(&f, &ls, &objs(&[id["c"]], &[]), at);
        assert!(matches!(&p, Plan::Objects(m) if m.to == vec![id["g"]] && m.children.last() == Some(&id["c"])), "{p:?}");
        // Out between top-level rows of another layer, from a rotated group: still exact.
        objects::rotate_z(&mut f, id["g"], 1);
        let w = world(&f);
        let ls = lines(&f, &[id["g"]]);
        let i = ls.iter().position(|l| matches!(l, Line::Object { path, .. } if path == &vec![id["f"]])).unwrap();
        drop(&mut f, &ls, objs(&[id["x"]], &[id["g"]]), At::Gap { index: i, depth: 1 });
        assert_eq!(layer_of(&f, id["x"]), Some(2));
        assert_eq!(world(&f), w, "rotated group: composed exactly");
        // A group can't go into itself.
        let ls = lines(&f, &[id["g"]]);
        let i = ls.iter().position(|l| matches!(l, Line::Object { path, .. } if path.len() == 2)).unwrap();
        assert!(matches!(plan_drop(&f, &ls, &objs(&[id["g"]], &[]), At::Gap { index: i, depth: 2 }), Plan::Refuse(_)));
    }

    #[test]
    fn an_animated_group_refuses_the_drop() {
        let (_, mut f, id) = scene();
        objects::put_key(&mut f, id["g"], 0, [10, 0, 0], IDENTITY);
        objects::put_key(&mut f, id["g"], 10, [30, 0, 0], IDENTITY);
        let before = f.nodes.len();
        let ls = lines(&f, &[id["g"]]);
        let p = plan_drop(&f, &ls, &objs(&[id["b"]], &[]), At::Gap { index: 7, depth: 2 });
        assert!(matches!(&p, Plan::Refuse(why) if why.contains("\"g\" moves")), "{p:?}");
        assert!(matches!(plan_drop(&f, &ls, &objs(&[id["x"]], &[id["g"]]), At::OnLayer(2)), Plan::Refuse(_)));
        // Reordering inside it is fine (nothing changes place).
        assert!(matches!(plan_drop(&f, &ls, &objs(&[id["y"]], &[id["g"]]), At::Gap { index: 6, depth: 2 }), Plan::Objects(_)));
        apply(&mut f, &p);
        assert_eq!(f.nodes.len(), before);
    }

    #[test]
    fn move_up_and_down_stop_at_the_layer_edges() {
        let (_, mut f, id) = scene();
        let order = |f: &VoxFile| sketch(&lines(f, &[]), f);
        let step = |f: &mut VoxFile, n: &[&str], up: bool| {
            let nodes: Vec<i32> = n.iter().map(|k| id[k]).collect();
            let p = plan_step(f, &nodes, &[], up);
            apply(f, &p);
            p
        };
        assert!(matches!(step(&mut f, &["c"], true), Plan::Objects(_)));
        assert_eq!(order(&f)[1..6], ["a", "c", "b", "d", "g"]);
        // First on its layer: nothing (the button is dimmed), though layer 2 comes after in the file.
        step(&mut f, &["c"], true);
        assert_eq!(step(&mut f, &["c"], true), Plan::Nothing);
        assert_eq!(step(&mut f, &["f"], false), Plan::Nothing, "last on Fish");
        assert_eq!(step(&mut f, &["e"], true), Plan::Nothing, "first on Fish: doesn't cross into Ground");
        // A non-contiguous selection: each moves one place; at the edge the rest still move.
        let before = order(&f);
        assert_eq!(before[1..6], ["c", "a", "b", "d", "g"]);
        step(&mut f, &["a", "d"], false);
        assert_eq!(order(&f)[1..6], ["c", "b", "a", "g", "d"]);
        step(&mut f, &["c", "a"], true);
        assert_eq!(order(&f)[1..6], ["c", "a", "b", "g", "d"]);
        // Selections on two layers move within each.
        step(&mut f, &["d", "f"], true);
        assert_eq!(order(&f), vec!["[Ground]", "c", "a", "b", "d", "g", "[Fish]", "f", "e"]);
        // Inside a group.
        let p = plan_step(&f, &[id["y"]], &[id["g"]], true);
        apply(&mut f, &p);
        assert_eq!(names(&f, &objects::children_at(&f, &[id["g"]])), ["y", "x"]);
        assert_eq!(plan_step(&f, &[id["y"]], &[id["g"]], true), Plan::Nothing);
    }

    #[test]
    fn layers_reorder_by_renumbering() {
        let (_, mut f, id) = scene();
        // An object inside g on a layer of its own (7, not listed): it keeps it.
        objects::set_layer(&mut f, id["x"], 7);
        objects::rename_layer(&mut f, 5, "Sky");
        objects::set_layer_hidden(&mut f, 2, true);
        let listed = listed_layers(&f, None);
        assert_eq!(listed, vec![0, 2, 5]);
        // Fish (2) to the top: Fish becomes 0, Ground 2; Sky stays 5.
        let ls = lines(&f, &[]);
        let p = drop(&mut f, &ls, Dragged::Layer(2), At::Gap { index: 0, depth: 0 });
        assert_eq!(p, Plan::Layers(vec![(2, 0), (0, 2)]));
        assert_eq!(sketch(&lines(&f, &[]), &f), vec!["[Fish]", "e", "f", "[Ground]", "a", "b", "c", "d", "g", "[Sky]"]);
        assert_eq!((layer_of(&f, id["e"]), layer_of(&f, id["a"]), layer_of(&f, id["g"]), layer_of(&f, id["x"])), (Some(0), Some(2), Some(2), Some(7)));
        assert_eq!(f.hidden_layers, vec![0], "Fish stays hidden");
        assert_eq!(f.layers.iter().find(|l| l.0 == 0).unwrap().1.get("_hidden").map(|s| s.as_str()), Some("1"));
        assert!(f.layers.windows(2).all(|w| w[0].0 < w[1].0), "LAYR chunks stay in id order");
        // The view state that keeps ids: remapped through the plan.
        assert_eq!(remap(&[(2, 0), (0, 2)], 2), 0);
        assert_eq!(remap(&[(2, 0), (0, 2)], 5), 5);
        assert_eq!(moved_layer(&plan_layers_map(&[0, 2, 5], 0, 3)), 5, "0 moved to the bottom: now 5");
        // Move down / up at the ends: nothing.
        let listed = listed_layers(&f, None);
        assert_eq!(plan_layer_step(&listed, 0, true), Plan::Nothing);
        assert_eq!(plan_layer_step(&listed, 5, false), Plan::Nothing);
        assert_eq!(plan_layer_step(&listed, 2, false), Plan::Layers(vec![(2, 5), (5, 2)]), "the moved layer first");
        // A layer's row dragged onto its own objects (after itself): nothing.
        assert_eq!(hover(&lines(&f, &[]), &Dragged::Layer(0), 1, 0.2, 0), Some(At::Gap { index: 3, depth: 0 }));
        // The current layer is listed even when empty and unnamed (and takes part).
        assert_eq!(listed_layers(&f, Some(9)), vec![0, 2, 5, 9]);
        assert_eq!(plan_layers(&[0, 2, 5, 9], 9, 0), Plan::Layers(vec![(9, 0), (0, 2), (2, 5), (5, 9)]));
    }

    /// One undo step each; undo and redo bring back the exact order, the layers, and the locks.
    #[test]
    fn undo_and_redo_restore_the_order_and_the_layers() {
        let (_, f, id) = scene();
        let mut baker = SceneBaker::new(f, 0).unwrap();
        let mut ed = Editor::new();
        let order0 = top(&baker.file);
        let ls = lines(&baker.file, &[]);
        let p = plan_drop(&baker.file, &ls, &objs(&[id["a"], id["c"]], &[]), At::Gap { index: 8, depth: 1 });
        let snap = ed.snapshot(&baker.file);
        apply(&mut baker.file, &p);
        ed.commit_graph(snap, &baker.file);
        let order1 = top(&baker.file);
        assert_ne!(order0, order1);
        // A layer reorder: graph, layers and locks, one step.
        ed.locked_layers.insert(2);
        let layers0 = crate::edit::layer_state(&baker.file);
        let len = ed.undo_len();
        let snap = ed.snapshot(&baker.file);
        let map = vec![(2, 0), (0, 2)];
        apply(&mut baker.file, &Plan::Layers(map.clone()));
        ed.commit_graph(snap, &baker.file);
        ed.push_layers(layers0.clone(), crate::edit::layer_state(&baker.file));
        ed.push_layer_ids(map.clone());
        ed.join_since(len);
        ed.locked_layers = ed.locked_layers.iter().map(|&l| remap(&map, l)).collect();
        assert_eq!(ed.undo_len(), 2, "one step each");
        assert!(ed.locked_layers.contains(&0) && !ed.locked_layers.contains(&2), "the lock went with Fish");
        let fish = layer_of(&baker.file, id["e"]);
        let r = ed.undo(&mut baker);
        assert!(matches!(&r, crate::edit::Undone::Multi(all) if all.iter().any(|u| matches!(u, crate::edit::Undone::LayerIds(m) if m == &vec![(0, 2), (2, 0)]))));
        assert_eq!(crate::edit::layer_state(&baker.file), layers0);
        assert!(ed.locked_layers.contains(&2) && !ed.locked_layers.contains(&0), "the lock back on 2");
        assert_eq!(layer_of(&baker.file, id["e"]), Some(2));
        ed.undo(&mut baker);
        assert_eq!(top(&baker.file), order0, "the exact order back");
        ed.redo(&mut baker);
        assert_eq!(top(&baker.file), order1);
        ed.redo(&mut baker);
        assert_eq!(layer_of(&baker.file, id["e"]), fish);
        assert!(ed.locked_layers.contains(&0));
    }

    #[test]
    fn saved_and_reopened_the_order_stays() {
        let (bytes, mut f, id) = scene();
        let ls = lines(&f, &[id["g"]]);
        drop(&mut f, &ls, objs(&[id["d"]], &[]), At::Gap { index: 1, depth: 1 });
        let ls = lines(&f, &[id["g"]]);
        drop(&mut f, &ls, objs(&[id["a"]], &[]), At::Gap { index: 7, depth: 2 });
        let ls = lines(&f, &[]);
        drop(&mut f, &ls, Dragged::Layer(2), At::Gap { index: 0, depth: 0 });
        let want = sketch(&lines(&f, &[id["g"]]), &f);
        let saved = save(&bytes, &f, &Changes { graph: true, layers: true, ..Default::default() });
        let again = vox::parse(&saved).unwrap();
        // (Node ids are renumbered on save: compare by name.)
        let g = top(&again).into_iter().find(|&n| crate::edit::name_of(&again, n) == "g").unwrap();
        assert_eq!(sketch(&lines(&again, &[g]), &again), want);
        assert_eq!(want, vec!["[Fish]", "e", "f", "[Ground]", "d", "b", "c", "g", "  x", "  a", "  y"]);
        assert_eq!(world(&again), world(&f));
    }

    /// The baked grid: where two objects overlap the one later in the list wins, so reordering
    /// changes what's drawn there (the app redraws their boxes).
    #[test]
    fn order_decides_which_overlapping_voxel_is_drawn() {
        let (_, mut f, id) = scene();
        objects::set_position(&mut f, id["b"], [0, 0, 0], None);
        objects::set_position(&mut f, id["a"], [0, 0, 0], None);
        let m = objects::voxel_model_at(&f, id["a"], 0).unwrap();
        let colour = |f: &VoxFile| {
            let b = SceneBaker::new(f.clone(), 0).unwrap();
            let p = b.placed().iter().find(|p| p.model == m).unwrap();
            let w = magic_prism::scene::transform_voxel(f, p, 0, 0, 0);
            let o = b.grid.origin;
            b.grid.get((w[0] - o[0]) as usize, (w[1] - o[1]) as usize, (w[2] - o[2]) as usize)
        };
        let ca = (id["a"] % 200 + 1) as u8;
        let cb = (id["b"] % 200 + 1) as u8;
        assert_eq!(colour(&f), cb, "b is after a");
        let p = plan_step(&f, &[id["a"]], &[], false);
        apply(&mut f, &p);
        assert_eq!(colour(&f), ca, "a moved after b: a is drawn");
    }

    #[test]
    fn five_hundred_objects_plan_quickly() {
        let mut f = vox::parse(&new_scene()).unwrap();
        let ids: Vec<i32> = (0..500).map(|i| model(&mut f, &format!("m{i}"), i % 3, [i * 3, 0, 0])).collect();
        let ls = lines(&f, &[]);
        let t = std::time::Instant::now();
        for k in 0..100 {
            let at = hover(&ls, &objs(&ids[..50], &[]), (k * 5) % ls.len(), 0.7, 1).unwrap();
            let _ = plan_drop(&f, &ls, &objs(&ids[..50], &[]), at);
            let _ = plan_step(&f, &ids[100..200], &[], true);
        }
        let took = t.elapsed();
        assert!(took.as_millis() < 500, "{took:?} for 100 drags and steps");
    }

    #[test]
    fn hover_picks_gaps_layer_rows_and_depth() {
        let (_, f, id) = scene();
        let ls = lines(&f, &[id["g"]]);
        let o = objs(&[id["a"]], &[]);
        assert_eq!(hover(&ls, &o, 0, 0.5, 1), Some(At::OnLayer(0)), "the middle of a layer row");
        assert_eq!(hover(&ls, &o, 0, 0.1, 1), None, "above the first layer");
        assert_eq!(hover(&ls, &o, 2, 0.2, 1), Some(At::Gap { index: 2, depth: 1 }));
        assert_eq!(hover(&ls, &o, 2, 0.8, 1), Some(At::Gap { index: 3, depth: 1 }));
        // Under y (g's last child), the pointer's depth picks the level.
        assert_eq!(hover(&ls, &o, 7, 0.9, 2), Some(At::Gap { index: 8, depth: 2 }));
        assert_eq!(hover(&ls, &o, 7, 0.9, 0), Some(At::Gap { index: 8, depth: 1 }));
        assert_eq!(hover(&ls, &o, 7, 0.9, 9), Some(At::Gap { index: 8, depth: 2 }));
        // Timeline-style lines: Other rows are skipped.
        let tl = vec![Line::Other, Line::Layer(0), Line::Object { path: vec![1], layer: 0 }, Line::Other, Line::Object { path: vec![2], layer: 0 }];
        assert_eq!(resolve(&tl, 3, 1).map(|s| s.anchor), Some(Anchor::Before(2)));
        assert_eq!(resolve(&tl, 1, 1), None);
        assert_eq!(edge_scroll(105.0, 100.0, 300.0) < 0.0, true);
        assert_eq!(edge_scroll(200.0, 100.0, 300.0), 0.0);
        assert!(edge_scroll(299.0, 100.0, 300.0) > 0.0);
    }
}
