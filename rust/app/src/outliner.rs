//! The scene tree, by layer: one row per layer in use (its name, how many objects it holds, its
//! eye and lock), opening into its objects; a group opens into what it holds. Click selects;
//! double-click opens a group or starts editing a model, like double-clicking it in the Model
//! view. Which rows are open is view state (`View`): never saved, never a change to the scene.
//!
//! Which layer an object is under: a top-level object or group is under its own layer;
//! everything inside a group stays under that group, whatever its own layer id (as MagicaVoxel
//! and `move_selected_to_layer` have it: objects inside a group follow the group's layer). A layer
//! is listed when something is on it, when it has a name (added with the timeline's +, or named
//! by hand), or when it's the current layer; MagicaVoxel's 16 unnamed, empty layers are left out
//! (the same rule as the timeline's layer rows, plus the current layer).
//!
//! Clicking a layer row makes it the current layer (layers.rs: Paste goes onto it); its triangle
//! or a double-click opens it. Rows can be dragged up and down (reorder.rs): objects between rows
//! to reorder them, into or out of an open group, or onto another layer (between its rows, or on
//! its row to go at its end); layers between layers to reorder the layers.

use crate::theme;
use eframe::egui;
use magic_prism::vox::{Node, VoxFile};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Item {
    /// The transform node (what MagicaVoxel names and moves).
    pub id: i32,
    pub name: String,
    pub children: Vec<Item>,
    /// Hidden itself (its eye); a hidden layer or group above it is shown on the row as dimmed.
    pub hidden: bool,
    /// Its transform node's layer id.
    pub layer: i32,
    /// A group (it gets a triangle once it holds something).
    pub group: bool,
}

pub fn build(file: &VoxFile) -> Vec<Item> {
    fn under(file: &VoxFile, id: i32, depth: u32) -> Vec<Item> {
        match file.nodes.get(&id) {
            Some(Node::Group { children, .. }) if depth < 256 => children.iter().filter_map(|&c| item(file, c, depth + 1)).collect(),
            _ => vec![],
        }
    }
    fn item(file: &VoxFile, id: i32, depth: u32) -> Option<Item> {
        let Some(Node::Transform { attrs, child, layer, .. }) = file.nodes.get(&id) else { return None };
        let children = under(file, *child, depth + 1);
        let group = matches!(file.nodes.get(child), Some(Node::Group { .. }));
        let fallback = match file.nodes.get(child) {
            Some(Node::Group { .. }) => "group".to_string(),
            Some(Node::Shape { models, .. }) => format!("model {}", models.first().map(|m| m.0).unwrap_or(0)),
            _ => "node".into(),
        };
        Some(Item {
            id,
            name: attrs.get("_name").filter(|n| !n.is_empty()).cloned().unwrap_or(fallback),
            children,
            hidden: attrs.get("_hidden").map(|v| v == "1").unwrap_or(false),
            layer: *layer,
            group,
        })
    }
    if file.nodes.is_empty() {
        return (0..file.models.len()).map(|i| Item { id: -1 - i as i32, name: format!("model {i}"), children: vec![], hidden: false, layer: 0, group: false }).collect();
    }
    match file.nodes.get(&0) {
        Some(Node::Transform { child, .. }) => under(file, *child, 0),
        _ => vec![],
    }
}

pub fn count(items: &[Item]) -> usize {
    items.iter().map(|i| 1 + count(&i.children)).sum()
}

/// A layer's name as the app shows it everywhere: its MagicaVoxel name, or "Layer 3".
pub fn layer_name(file: &VoxFile, id: i32) -> String {
    file.layers.iter().find(|l| l.0 == id).and_then(|l| l.1.get("_name").cloned()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Layer {id}"))
}

/// A layer holding more objects than this starts closed, so a huge scene opens on a short list.
pub const BIG_LAYER: usize = 200;
/// Row height, and the indent per level (three levels still leave most of the row for the name).
pub const ROW: f32 = 20.0;
pub const INDENT: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Layer(i32),
    /// An object: its transform node.
    Node(i32),
}

/// One row of the list as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    /// 0 a layer, 1 a top-level object, 2 inside a group, ...
    pub depth: usize,
    pub name: String,
    /// A layer: how many objects it holds, at every level. An object: 0.
    pub count: usize,
    pub can_open: bool,
    pub open: bool,
    /// Hidden itself (an object's eye, or the layer's).
    pub hidden: bool,
    /// Drawn dimmed: hidden itself, or by its layer or a group above it.
    pub dim: bool,
    /// An object: its transform nodes from the top level down to it (what Select and Enter
    /// take). A layer: empty.
    pub path: Vec<i32>,
    /// The layer it's listed under (a layer: itself).
    pub layer: i32,
}

/// The top-level objects of each layer in use, in layer id order (and file order within one).
fn by_layer(items: &[Item]) -> BTreeMap<i32, Vec<&Item>> {
    let mut out: BTreeMap<i32, Vec<&Item>> = BTreeMap::new();
    for it in items {
        out.entry(it.layer).or_default().push(it);
    }
    out
}

fn layer_count(its: &[&Item]) -> usize {
    its.iter().map(|i| 1 + count(&i.children)).sum()
}

fn open_by_default(key: Key, count: usize) -> bool {
    match key {
        Key::Layer(_) => count <= BIG_LAYER,
        Key::Node(_) => false,
    }
}

/// The rows to show: each layer in use, and when it's open its objects, and the contents of
/// each open group, indented. `set` holds the rows opened or closed by hand (true: open); the
/// others are as they start (layers open unless they're big, groups closed). Only open parts
/// are walked.
pub fn rows(file: &VoxFile, items: &[Item], set: &HashMap<Key, bool>, current: Option<i32>) -> Vec<Row> {
    fn add(file: &VoxFile, it: &Item, depth: usize, dim: bool, layer: i32, path: &mut Vec<i32>, set: &HashMap<Key, bool>, out: &mut Vec<Row>) {
        path.push(it.id);
        let key = Key::Node(it.id);
        let can_open = it.group && !it.children.is_empty();
        let open = can_open && set.get(&key).copied().unwrap_or(open_by_default(key, 0));
        let dim = dim || it.hidden || file.hidden_layers.contains(&it.layer);
        out.push(Row { key, depth, name: it.name.clone(), count: 0, can_open, open, hidden: it.hidden, dim, path: path.clone(), layer });
        if open && depth < 256 {
            for c in &it.children {
                add(file, c, depth + 1, dim, layer, path, set, out);
            }
        }
        path.pop();
    }
    let mut out = vec![];
    let mut layers = by_layer(items);
    for (id, d) in &file.layers {
        if d.get("_name").is_some_and(|n| !n.is_empty()) {
            layers.entry(*id).or_default();
        }
    }
    if let Some(c) = current {
        layers.entry(c).or_default();
    }
    for (id, its) in layers {
        let key = Key::Layer(id);
        let count = layer_count(&its);
        let open = set.get(&key).copied().unwrap_or_else(|| open_by_default(key, count));
        let hidden = file.hidden_layers.contains(&id);
        out.push(Row { key, depth: 0, name: layer_name(file, id), count, can_open: count > 0, open, hidden, dim: hidden, path: vec![], layer: id });
        if open {
            let mut path = vec![];
            for it in its {
                add(file, it, 1, hidden, id, &mut path, set, &mut out);
            }
        }
    }
    out
}

/// The outliner's view state: which rows are open, and the rows as last built. Kept for the
/// session (keyed by node and layer id, so it survives edits and selection changes) and reset
/// when another file is opened.
#[derive(Default)]
pub struct View {
    /// Rows opened (true) or closed by hand. Stored as the state itself, not as a flip from
    /// the default, so a layer doesn't open or close on its own when its count crosses
    /// BIG_LAYER.
    set: HashMap<Key, bool>,
    /// Bumped whenever `set` changes (the rows are rebuilt).
    flips: u64,
    /// What `rows` was built from: the scene's generation (timeline.rs, bumped on every change
    /// to the scene graph or layers), `flips` and the current layer.
    built: Option<(u64, u64, Option<i32>)>,
    pub rows: Vec<Row>,
    /// The selection the outliner last saw (a new one is revealed).
    pub last_selection: Option<Vec<i32>>,
    /// A row to scroll into view.
    scroll_to: Option<Key>,
    /// The list's scroll offset and height last frame (to tell whether a row is in view).
    seen: (f32, f32),
    /// The current layer (layers.rs), set by the panel before `refresh`: listed even when
    /// empty, and marked.
    pub current: Option<i32>,
    /// Objects have been copied (the menus' Paste), set by the panel before `show`.
    pub can_paste: bool,
    /// Rows being dragged up or down (reorder.rs).
    pub drag: Option<crate::reorder::RowDrag>,
    /// Whether the selection can move up / down (the menus' Move up / Move down), set by the
    /// panel before `show`.
    pub can_move: [bool; 2],
    /// The list's rect last frame (scrolling while dragging near its edges).
    list: Option<egui::Rect>,
}

/// A row as reorder.rs sees it.
pub fn line(row: &Row) -> crate::reorder::Line {
    match row.key {
        Key::Layer(l) => crate::reorder::Line::Layer(l),
        Key::Node(_) => crate::reorder::Line::Object { path: row.path.clone(), layer: row.layer },
    }
}

impl View {
    /// Open or close a row.
    pub fn toggle(&mut self, key: Key) {
        // Its state as shown (toggles come from drawn rows); a row not built yet is as it starts.
        let now = self.set.get(&key).copied().or_else(|| self.rows.iter().find(|r| r.key == key).map(|r| r.open)).unwrap_or(open_by_default(key, 0));
        self.set.insert(key, !now);
        self.flips += 1;
    }

    fn set_open(&mut self, key: Key, open: bool, default: bool) {
        if self.set.get(&key).copied().unwrap_or(default) != open {
            self.set.insert(key, open);
            self.flips += 1;
        }
    }

    /// Layers were renumbered (reorder.rs): their open or closed state goes with them.
    pub fn relabel_layers(&mut self, map: &[(i32, i32)]) {
        self.set = self.set.drain().map(|(k, v)| (if let Key::Layer(l) = k { Key::Layer(crate::reorder::remap(map, l)) } else { k }, v)).collect();
        self.flips += 1;
    }

    /// Scroll a row into view (once it's listed).
    pub fn show_key(&mut self, key: Key) {
        self.scroll_to = Some(key);
    }

    #[cfg(test)]
    pub fn is_open(&self, key: Key) -> Option<bool> {
        self.rows.iter().find(|r| r.key == key).map(|r| r.open)
    }

    /// Rebuild the rows if the scene or the open rows changed since they were built.
    pub fn refresh(&mut self, generation: u64, file: &VoxFile, items: &[Item]) {
        if self.built != Some((generation, self.flips, self.current)) {
            if self.built.map(|b| b.0) != Some(generation) {
                // Forget groups that are gone, so a new group that reuses a deleted one's node
                // id starts closed.
                fn groups(items: &[Item], out: &mut HashSet<i32>) {
                    for it in items {
                        if it.group {
                            out.insert(it.id);
                            groups(&it.children, out);
                        }
                    }
                }
                let mut live = HashSet::new();
                groups(items, &mut live);
                self.set.retain(|k, _| match k {
                    Key::Layer(_) => true,
                    Key::Node(n) => live.contains(n),
                });
            }
            self.rows = rows(file, items, &self.set, self.current);
            self.built = Some((generation, self.flips, self.current));
        }
    }

    /// Open the layer and groups an object is in, and scroll its row into view. Walks the tree
    /// once (called when the selection changes, not every frame).
    pub fn reveal(&mut self, items: &[Item], node: i32) {
        fn find<'a>(items: &'a [Item], node: i32, path: &mut Vec<&'a Item>) -> bool {
            for it in items {
                path.push(it);
                if it.id == node || (path.len() < 256 && find(&it.children, node, path)) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = vec![];
        if !find(items, node, &mut path) {
            return;
        }
        let layer = path[0].layer;
        let count = layer_count(&items.iter().filter(|i| i.layer == layer).collect::<Vec<_>>());
        self.set_open(Key::Layer(layer), true, open_by_default(Key::Layer(layer), count));
        for g in &path[..path.len() - 1] {
            self.set_open(Key::Node(g.id), true, false);
        }
        self.scroll_to = Some(Key::Node(node));
    }
}

pub enum Action {
    /// Select the node at the end of the path (the rest are its parent groups).
    Select(Vec<i32>),
    /// Open the group, or start editing the model.
    Enter(Vec<i32>),
    /// A command from the item's right-click menu (layers.rs; it acts on the selection when the
    /// item is in it, else on the item), and where its name is.
    Command(Vec<i32>, crate::layers::RowCmd, egui::Pos2),
    /// The row's eye was clicked: hide the object, or show it again.
    ToggleHidden(Vec<i32>),
    /// A layer row's eye: hide the layer (true) or show it.
    HideLayer(i32, bool),
    /// A layer row's lock: lock the layer (true) or unlock it.
    LockLayer(i32, bool),
    /// A layer row clicked (or right-clicked): make it the current layer.
    PickLayer(i32),
    /// A command from a layer row's right-click menu, and where its name is.
    LayerCommand(i32, crate::layers::RowCmd, egui::Pos2),
    /// Rows dragged and let go of (reorder.rs).
    Drop(crate::reorder::RowDrag),
}

/// The name, cut with "…" to fit `width`.
fn elided(ui: &egui::Ui, text: &str, width: f32, colour: egui::Color32, italics: bool) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat { font_id: egui::TextStyle::Body.resolve(ui.style()), color: colour, italics, ..Default::default() });
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// The list: only the rows in view are laid out (it stays quick with thousands of objects). Rows
/// are exactly the column's width, so a long name never widens it. Returns the list's rect.
pub fn show(ui: &mut egui::Ui, view: &mut View, file: &VoxFile, selected: &[i32], locked: &HashSet<i32>, out: &mut Option<Action>) -> egui::Rect {
    use crate::reorder::{At, Plan};
    let rows = std::mem::take(&mut view.rows);
    let mut drag = view.drag.take();
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let on_layer = drag.as_ref().and_then(|d| match (d.at, &d.plan) {
        (Some(At::OnLayer(l)), Plan::Objects(_)) => Some(l),
        _ => None,
    });
    let cx = Cx { selected, locked, current: view.current, can_paste: view.can_paste, rows: &rows, can_move: view.can_move, on_layer };
    let mut toggles = vec![];
    let mut started = None;
    let mut area = egui::ScrollArea::vertical().id_salt("outline").max_height(320.0).auto_shrink([false, true]);
    if let Some(i) = view.scroll_to.take().and_then(|k| rows.iter().position(|r| r.key == k)) {
        // (Before the list has been drawn its height isn't known: take its most.)
        let (offset, height) = if view.seen.1 > 0.0 { view.seen } else { (view.seen.0, 320.0) };
        let (top, bottom) = (i as f32 * ROW, (i + 1) as f32 * ROW);
        if top < offset || bottom > offset + height {
            area = area.vertical_scroll_offset((top - (height - ROW) / 2.0).max(0.0));
        }
    }
    // Dragging near the list's top or bottom edge scrolls it.
    if let (Some(_), Some(p), Some(r)) = (&drag, pointer, view.list) {
        let d = crate::reorder::edge_scroll(p.y, r.top(), r.bottom());
        if d != 0.0 && r.expand(40.0).contains(p) {
            area = area.vertical_scroll_offset((view.seen.0 + d).max(0.0));
            ui.ctx().request_repaint();
        }
    }
    let shown = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            area.show_rows(ui, ROW, rows.len(), |ui, range| {
                for row in &rows[range] {
                    row_ui(ui, row, &cx, &mut started, &mut toggles, out);
                }
            })
        })
        .inner;
    view.seen = (shown.state.clamped_offset().y, shown.inner_rect.height());
    view.list = Some(shown.inner_rect);
    if let Some(what) = started {
        drag = Some(crate::reorder::RowDrag::new(what));
    }
    if let Some(mut d) = drag {
        let inner = shown.inner_rect;
        let offset = shown.state.clamped_offset().y;
        let lines: Vec<crate::reorder::Line> = rows.iter().map(line).collect();
        // The row under the pointer (from its height: only the rows in view are laid out), how
        // far down it the pointer is, and the level its x points at.
        let at = pointer.filter(|p| inner.contains(*p) && !rows.is_empty()).and_then(|p| {
            let y = (p.y - inner.top() + offset) / ROW;
            let (row, frac) = if y >= rows.len() as f32 { (rows.len() - 1, 1.0) } else { (y.max(0.0) as usize, y.max(0.0).fract()) };
            let depth = ((p.x - inner.left() - 2.0) / INDENT).floor().max(0.0) as usize;
            crate::reorder::hover(&lines, &d.what, row, frac, depth)
        });
        d.update(file, &lines, at);
        let (released, down) = ui.input(|i| (i.pointer.primary_released(), i.pointer.primary_down()));
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            // Cancelled.
        } else if released || !down {
            *out = Some(Action::Drop(d));
        } else {
            if let (Some(At::Gap { index, depth }), Plan::Objects(_) | Plan::Layers(_)) = (d.at, &d.plan) {
                let y = inner.top() - offset + index as f32 * ROW;
                let x = inner.left() + 2.0 + depth as f32 * INDENT + if depth > 0 { 8.0 } else { 0.0 };
                crate::reorder::paint_line(&ui.painter_at(inner.expand2(egui::vec2(0.0, 2.0))), x, inner.right() - 4.0, y);
            }
            if let Some(p) = pointer {
                crate::reorder::paint_label(ui.ctx(), &d.label, p, matches!(d.plan, Plan::Refuse(_)));
            }
            view.drag = Some(d);
        }
    }
    view.rows = rows;
    for k in toggles {
        view.toggle(k);
    }
    shown.inner_rect
}

/// What every row needs to know.
struct Cx<'a> {
    selected: &'a [i32],
    locked: &'a HashSet<i32>,
    current: Option<i32>,
    can_paste: bool,
    rows: &'a [Row],
    /// The selection can move up / down.
    can_move: [bool; 2],
    /// Objects being dragged would go to the end of this layer (its row is under the pointer).
    on_layer: Option<i32>,
}

fn row_ui(ui: &mut egui::Ui, row: &Row, cx: &Cx, started: &mut Option<crate::reorder::Dragged>, toggles: &mut Vec<Key>, out: &mut Option<Action>) {
    let (selected, locked) = (cx.selected, cx.locked);
    // Rows can be dragged up and down (a drag starts once the pointer has moved a few pixels,
    // so clicks and double-clicks are as before).
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click_and_drag());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let id = ui.make_persistent_id(("outline", row.key));
    let is_sel = matches!(row.key, Key::Node(n) if selected.contains(&n));
    let p = ui.painter();
    if is_sel {
        p.rect_filled(rect, 0.0, theme::LIVE.gamma_multiply(0.18));
    } else if response.hovered() {
        p.rect_filled(rect, 0.0, egui::Color32::from_white_alpha(8));
    } else if matches!(row.key, Key::Layer(_)) {
        p.rect_filled(rect, 0.0, egui::Color32::from_white_alpha(5));
    }
    if row.key == Key::Layer(row.layer) && cx.current == Some(row.layer) {
        crate::layers::paint_current(p, rect);
    }
    // Dropping on a layer's row: it's outlined.
    if row.key == Key::Layer(row.layer) && cx.on_layer == Some(row.layer) {
        p.rect_filled(rect, 0.0, theme::LIVE.gamma_multiply(0.22));
        p.rect_stroke(rect.shrink(0.5), 2.0, egui::Stroke::new(1.5, theme::LIVE), egui::StrokeKind::Inside);
    }
    let cy = rect.center().y;
    let x = rect.left() + 2.0 + row.depth as f32 * INDENT;
    // The disclosure triangle.
    let caret = egui::Rect::from_center_size(egui::pos2(x + 6.0, cy), egui::vec2(14.0, ROW));
    if row.can_open {
        let r = ui.interact(caret, id.with("open"), egui::Sense::click());
        let colour = if r.hovered() { theme::INK } else { theme::DIM };
        ui.painter().text(caret.center(), egui::Align2::CENTER_CENTER, if row.open { crate::icons::CARET_DOWN } else { crate::icons::CARET_RIGHT }, egui::FontId::proportional(11.0), colour);
        if r.clicked() {
            toggles.push(row.key);
        }
    }
    let name_x = x + 14.0;
    let icon = |ui: &egui::Ui, at: f32, part: &str, glyph: &str, colour: egui::Color32, tip: &str| -> bool {
        let r = egui::Rect::from_center_size(egui::pos2(at, cy), egui::vec2(18.0, ROW));
        let resp = ui.interact(r, id.with(part), egui::Sense::click()).on_hover_text(tip);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(13.0), if resp.hovered() { theme::INK } else { colour });
        resp.clicked()
    };
    let text_colour = if is_sel { theme::LIVE } else if row.dim { theme::DIM } else { theme::INK };
    match row.key {
        Key::Layer(layer) => {
            // Right side: count, eye, lock.
            let lock_x = rect.right() - 12.0;
            let eye_x = lock_x - 20.0;
            let count = ui.painter().layout_no_wrap(row.count.to_string(), egui::FontId::proportional(11.0), theme::DIM);
            let count_left = eye_x - 12.0 - count.size().x;
            ui.painter().galley(egui::pos2(count_left, cy - count.size().y / 2.0), count, theme::DIM);
            let name = elided(ui, &row.name, count_left - 6.0 - name_x, text_colour, false);
            let elided_name = name.elided;
            ui.painter().galley(egui::pos2(name_x, cy - name.size().y / 2.0), name, text_colour);
            let is_locked = locked.contains(&layer);
            if icon(ui, eye_x, "eye", if row.hidden { crate::icons::EYE_SLASH } else { crate::icons::EYE }, if row.hidden { theme::DIM } else { theme::INK }, "Show or hide this layer") {
                *out = Some(Action::HideLayer(layer, !row.hidden));
            }
            let lock_tip = if is_locked { "Locked: its objects can't be clicked or moved in the view. Click to unlock" } else { "Lock this layer so its objects can't be clicked or moved in the view (they still show and render)" };
            let lock_colour = if is_locked { egui::Color32::from_rgb(0xff, 0xb8, 0x3a) } else { theme::DIM.gamma_multiply(0.6) };
            if icon(ui, lock_x, "lock", if is_locked { crate::icons::LOCK_SIMPLE } else { crate::icons::LOCK_SIMPLE_OPEN }, lock_colour, lock_tip) {
                *out = Some(Action::LockLayer(layer, !is_locked));
            }
            let objects = if row.count == 1 { "1 object".to_string() } else { format!("{} objects", row.count) };
            let how = "Click to make it the current layer (Paste goes onto it); double-click or the triangle opens or closes it; drag objects onto it to move them to its end; drag it up or down to reorder the layers (MagicaVoxel lists layers by number, so they are renumbered); right-click for more";
            let tip = if elided_name { format!("{}: {objects}. {how}", row.name) } else { format!("{objects}. {how}") };
            let response = response.on_hover_text(tip);
            if response.double_clicked() {
                // (Its first click made it current.)
                if row.can_open {
                    toggles.push(row.key);
                }
            } else if response.clicked() || response.secondary_clicked() {
                *out = Some(Action::PickLayer(layer));
            }
            if response.drag_started() {
                *started = Some(crate::reorder::Dragged::Layer(layer));
            }
            let at = egui::pos2(name_x - 6.0, rect.top() - 2.0);
            let first = cx.rows.iter().find(|r| r.depth == 0).map(|r| r.key);
            let last = cx.rows.iter().rev().find(|r| r.depth == 0).map(|r| r.key);
            let menu = crate::layers::MenuRow::Layer { hidden: row.hidden, locked: is_locked, has_objects: row.count > 0, selection: !selected.is_empty(), can_paste: cx.can_paste, can_up: first != Some(row.key), can_down: last != Some(row.key) };
            response.context_menu(|ui| {
                if let Some(c) = crate::layers::menu_ui(ui, &crate::layers::menu(menu)) {
                    *out = Some(Action::LayerCommand(layer, c, at));
                }
            });
        }
        Key::Node(_) => {
            let eye_x = rect.right() - 12.0;
            let name = elided(ui, &row.name, eye_x - 12.0 - name_x, text_colour, row.dim);
            let elided_name = name.elided;
            ui.painter().galley(egui::pos2(name_x, cy - name.size().y / 2.0), name, text_colour);
            // The eye, at the row's right edge: always there on a hidden row (so hidden things
            // can be found and shown again), and under the pointer on the others.
            if row.hidden || ui.rect_contains_pointer(rect) {
                let tip = if row.hidden { "Hidden: click to show" } else { "Click to hide" };
                if icon(ui, eye_x, "eye", if row.hidden { crate::icons::EYE_SLASH } else { crate::icons::EYE }, theme::DIM, tip) {
                    *out = Some(Action::ToggleHidden(row.path.clone()));
                }
            }
            let response = if elided_name { response.on_hover_text(&row.name) } else { response };
            let row_locked = locked.contains(&row.layer);
            if response.double_clicked() {
                *out = Some(Action::Enter(row.path.clone()));
            } else if response.clicked() {
                *out = Some(Action::Select(row.path.clone()));
            } else if response.secondary_clicked() && !is_sel && !row_locked {
                // Right-click outside the selection: select it first.
                *out = Some(Action::Select(row.path.clone()));
            }
            if response.drag_started() && !row_locked {
                // The selection, when this row is in it; else this row alone. (They're in one
                // group: the selection is made inside the open group.)
                let node = *row.path.last().unwrap();
                let nodes: Vec<i32> = if is_sel { selected.to_vec() } else { vec![node] };
                *started = Some(crate::reorder::Dragged::Objects { nodes, from: row.path[..row.path.len() - 1].to_vec() });
            }
            let at = egui::pos2(name_x - 6.0, rect.top() - 2.0);
            // (A row outside the selection is selected by its right-click: the next frame's
            // menu has its own answer.)
            let [can_up, can_down] = if is_sel { cx.can_move } else { [true, true] };
            let menu = crate::layers::MenuRow::Object { hidden: row.hidden, locked: row_locked, can_paste: cx.can_paste, can_up, can_down };
            response.context_menu(|ui| {
                if let Some(c) = crate::layers::menu_ui(ui, &crate::layers::menu(menu)) {
                    *out = Some(Action::Command(row.path.clone(), c, at));
                }
            });
        }
    }
}

impl crate::app::MirrorApp {
    /// Lock or unlock a layer (the timeline's and the outliner's lock). Locking lets go of its
    /// selected objects. Not a change to the .vox: locks are kept in the sidecar file.
    pub fn lock_layer(&mut self, id: i32, on: bool) {
        if on {
            self.editor.locked_layers.insert(id);
            // Let go of its objects.
            if let Some(s) = &self.scene {
                let file = &s.baker.file;
                let keep: Vec<i32> = self.editor.objects().into_iter().filter(|&n| !self.editor.locked(file, n)).collect();
                self.editor.select_only(keep.first().copied());
                self.editor.also = keep.iter().skip(1).copied().collect();
                // And stop editing a model on it.
                if self.editor.editing.as_ref().is_some_and(|e| self.editor.locked(file, e.node)) {
                    self.editor.editing = None;
                }
            }
        } else {
            self.editor.locked_layers.remove(&id);
        }
    }

    /// The outliner's lock: as the timeline's (lock_layer, then the same redraw and log line).
    pub fn set_layer_locked(&mut self, id: i32, on: bool) {
        self.lock_layer(id, on);
        self.lights_dirty = true;
        self.model_dirty = true;
        self.log.add("layer", format!("{} {:?}", if on { "Locked" } else { "Unlocked" }, crate::timeline::RowKey::Layer(id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects;
    use magic_prism::vox;
    use std::time::Instant;

    fn empty() -> VoxFile {
        vox::parse(&magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene::default())).unwrap()
    }

    fn model(file: &mut VoxFile, name: &str, layer: i32) -> i32 {
        let n = objects::add_model(file, &[], [4, 4, 4], [0, 0, 0], 0).unwrap();
        objects::set_name(file, n, name);
        objects::set_layer(file, n, layer);
        n
    }

    /// Rows as (depth, name, open) for the tests to read.
    fn sketch(rows: &[Row]) -> Vec<(usize, String, bool)> {
        rows.iter().map(|r| (r.depth, r.name.clone(), r.open)).collect()
    }

    /// Two named layers, an unnamed one, an empty named one; a group holding a nested group;
    /// an object whose layer differs from its group's.
    fn scene() -> (VoxFile, [i32; 6]) {
        let mut f = empty();
        // (The new scene's own model, on layer 0, goes.)
        for c in objects::children_at(&f, &[]) {
            objects::delete(&mut f, &[c]);
        }
        objects::rename_layer(&mut f, 0, "Ground");
        objects::rename_layer(&mut f, 2, "Fish");
        objects::rename_layer(&mut f, 5, "Empty one");
        let rock = model(&mut f, "rock", 0);
        let fin = model(&mut f, "fin", 2);
        let tail = model(&mut f, "tail", 2);
        let eye = model(&mut f, "eye", 7);
        let inner = objects::group(&mut f, &[], &[tail, eye]).unwrap();
        objects::set_name(&mut f, inner, "head");
        objects::set_layer(&mut f, inner, 2);
        let outer = objects::group(&mut f, &[], &[fin, inner]).unwrap();
        objects::set_name(&mut f, outer, "koi");
        objects::set_layer(&mut f, outer, 2);
        let lily = model(&mut f, "lily", 3);
        (f, [rock, outer, inner, eye, lily, fin])
    }

    #[test]
    fn rows_are_layers_then_objects_then_group_contents() {
        let (f, [rock, outer, inner, eye, lily, _]) = scene();
        let items = build(&f);
        let r = rows(&f, &items, &HashMap::new(), None);
        // Layers in id order, named or "Layer 3"; the empty but named "Empty one" listed (to be
        // clicked and dropped on), the unnamed empty layers 1, 4, ... left out; the eye is under
        // its group on layer 2 though its own layer is 7.
        assert_eq!(
            sketch(&r),
            vec![(0, "Ground".into(), true), (1, "rock".into(), false), (0, "Fish".into(), true), (1, "koi".into(), false), (0, "Layer 3".into(), true), (1, "lily".into(), false), (0, "Empty one".into(), true)]
        );
        assert!(!r[6].can_open && r[6].count == 0, "an empty layer has no triangle");
        assert_eq!((r[1].layer, r[3].layer, r[5].layer), (0, 2, 3), "object rows know their layer (drop targets)");
        assert_eq!(r[2].count, 5, "koi, fin, head, tail and eye");
        assert_eq!((r[1].key, r[3].key, r[5].key), (Key::Node(rock), Key::Node(outer), Key::Node(lily)));
        assert!(r[3].can_open && !r[3].open, "groups start closed");
        assert!(!r[1].can_open, "a model has no triangle");
        // Opening the group and the group in it lists their contents, indented.
        let opened = HashMap::from([(Key::Node(outer), true), (Key::Node(inner), true)]);
        let r = rows(&f, &items, &opened, None);
        assert_eq!(
            sketch(&r)[2..7].to_vec(),
            vec![(0, "Fish".into(), true), (1, "koi".into(), true), (2, "fin".into(), false), (2, "head".into(), true), (3, "tail".into(), false)]
        );
        let e = r.iter().find(|r| r.key == Key::Node(eye)).unwrap();
        assert_eq!((e.depth, e.path.clone()), (3, vec![outer, inner, eye]), "the eye: path through its groups, for Select");
        // Closing a layer leaves just its row.
        let r = rows(&f, &items, &HashMap::from([(Key::Layer(2), false)]), None);
        assert_eq!(sketch(&r)[2..4].to_vec(), vec![(0, "Fish".into(), false), (0, "Layer 3".into(), true)]);
    }

    #[test]
    fn hidden_layers_and_objects_are_dimmed() {
        let (mut f, [rock, outer, inner, eye, lily, _]) = scene();
        objects::set_layer_hidden(&mut f, 0, true);
        objects::set_hidden(&mut f, lily, true);
        objects::set_layer_hidden(&mut f, 7, true);
        let items = build(&f);
        let r = rows(&f, &items, &HashMap::from([(Key::Node(outer), true), (Key::Node(inner), true)]), None);
        let get = |k: Key| r.iter().find(|r| r.key == k).unwrap().clone();
        assert!(get(Key::Layer(0)).hidden && get(Key::Node(rock)).dim && !get(Key::Node(rock)).hidden, "under a hidden layer: dimmed, its own eye still open");
        assert!(get(Key::Node(lily)).hidden && get(Key::Node(lily)).dim);
        assert!(get(Key::Node(eye)).dim, "its own layer is hidden, so it is (scene.rs hides it)");
        assert!(!get(Key::Node(outer)).dim);
    }

    /// Opening and closing rows is view state: the scene, its undo and its saved bytes don't change.
    #[test]
    fn opening_and_closing_rows_changes_only_the_list() {
        let (f, [_, outer, ..]) = scene();
        let items = build(&f);
        let bytes = magic_prism::vox_write::save(&magic_prism::vox_write::write_new(&Default::default()), &f, &magic_prism::vox_write::Changes { graph: true, layers: true, ..Default::default() });
        let ed = crate::edit::Editor::new();
        let mut v = View::default();
        v.refresh(1, &f, &items);
        let before = v.rows.len();
        v.toggle(Key::Node(outer));
        v.refresh(1, &f, &items);
        assert_eq!(v.rows.len(), before + 2, "koi opened: fin and head");
        v.toggle(Key::Layer(2));
        v.refresh(1, &f, &items);
        assert_eq!(v.rows.len(), before - 1, "Fish closed: koi gone");
        assert_eq!(v.is_open(Key::Layer(2)), Some(false));
        // Kept across a change to the scene (a new generation): the group is still open.
        v.toggle(Key::Layer(2));
        v.refresh(2, &f, &items);
        assert_eq!(v.is_open(Key::Node(outer)), Some(true));
        let again = magic_prism::vox_write::save(&magic_prism::vox_write::write_new(&Default::default()), &f, &magic_prism::vox_write::Changes { graph: true, layers: true, ..Default::default() });
        assert!(bytes == again);
        assert!(!ed.changed_graph && ed.changed_models.is_empty() && ed.undo_len() == 0);
        // Another file opened: a fresh view (app.rs resets it), everything as it starts.
        let v = View::default();
        assert!(v.rows.is_empty() && v.last_selection.is_none());
    }

    #[test]
    fn selecting_a_nested_object_reveals_it() {
        let (f, [_, outer, inner, eye, ..]) = scene();
        let items = build(&f);
        let mut v = View::default();
        // Fish closed by hand first.
        v.toggle(Key::Layer(2));
        v.refresh(1, &f, &items);
        assert!(!v.rows.iter().any(|r| r.key == Key::Node(eye)));
        v.reveal(&items, eye);
        v.refresh(1, &f, &items);
        let i = v.rows.iter().position(|r| r.key == Key::Node(eye)).expect("the eye's row is listed");
        assert_eq!(v.rows[i].depth, 3);
        assert_eq!((v.is_open(Key::Layer(2)), v.is_open(Key::Node(outer)), v.is_open(Key::Node(inner))), (Some(true), Some(true), Some(true)));
        assert_eq!(v.scroll_to, Some(Key::Node(eye)), "and it's scrolled to");
        // Revealing again changes nothing (no toggling back).
        v.reveal(&items, eye);
        v.refresh(1, &f, &items);
        assert!(v.rows.iter().any(|r| r.key == Key::Node(eye)));
    }

    #[test]
    fn a_scene_with_hundreds_of_objects_builds_its_rows_quickly() {
        let mut f = empty();
        let mut groups = vec![];
        for g in 0..10 {
            let ids: Vec<i32> = (0..50).map(|i| model(&mut f, &format!("fish {}", g * 50 + i), g % 5)).collect();
            groups.push(objects::group(&mut f, &[], &ids).unwrap());
        }
        let items = build(&f);
        assert_eq!(count(&items), 510, "500 models in 10 groups");
        let open: HashMap<Key, bool> = groups.iter().map(|&g| (Key::Node(g), true)).collect();
        let t = Instant::now();
        let r = rows(&f, &items, &open, None);
        let took = t.elapsed();
        assert_eq!(r.len(), 5 + 510);
        assert!(took.as_millis() < 50, "{took:?}");
        // A layer with more than BIG_LAYER objects starts closed.
        let mut big = empty();
        for i in 0..(BIG_LAYER + 1) {
            model(&mut big, &format!("m{i}"), 1);
        }
        let r = rows(&big, &build(&big), &HashMap::new(), None);
        assert_eq!(sketch(&r), vec![(0, "Layer 1".into(), false)]);
        assert_eq!(r[0].count, BIG_LAYER + 1);
        // Opened by hand, it stays open when deletes take it under BIG_LAYER.
        let mut v = View::default();
        v.refresh(1, &big, &build(&big));
        v.toggle(Key::Layer(1));
        v.refresh(1, &big, &build(&big));
        assert_eq!(v.is_open(Key::Layer(1)), Some(true));
        for c in objects::children_at(&big, &[]).into_iter().take(2) {
            objects::delete(&mut big, &[c]);
        }
        v.refresh(2, &big, &build(&big));
        assert_eq!(v.is_open(Key::Layer(1)), Some(true), "not closed by the count crossing BIG_LAYER");
    }
}
