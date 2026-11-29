//! The timeline panel (After Effects style): a camera row, then one row per layer (the same
//! layers as the left column, with the same eye), opening into its top-level objects; a group is
//! one row until it's opened. Diamonds are keys; a closed row shows the keys of everything inside
//! it as ticks. Rows are drawn only as they scroll into view, and objects without keys are hidden
//! unless "All objects" is on, so a group of thousands of pieces costs one row.

use crate::app::MirrorApp;
use crate::{icons, theme};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use magic_prism::vox::{Node, VoxFile};
use std::collections::{BTreeSet, HashMap, HashSet};

const ROW: f32 = 22.0;
const NAMES: f32 = 230.0;

/// What a row is about; also the key for remembering which rows are open.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RowKey {
    Camera,
    Layer(i32),
    Node(i32),
}

/// Key frames of the scene graph, worked out once per graph change.
#[derive(Default)]
pub struct Cache {
    generation: u64,
    built: bool,
    /// Per transform: its own key frames (position keys, and flipbook frames of its shape).
    own: HashMap<i32, Vec<i32>>,
    /// Per transform: key frames of it and everything inside it.
    all: HashMap<i32, Vec<i32>>,
    /// Per transform: keys kept aside while its stopwatch is off.
    parked: HashMap<i32, Vec<i32>>,
    /// Per transform: the transforms directly inside it (when it holds a group).
    children: HashMap<i32, Vec<i32>>,
    /// Per transform: the transforms around it, outermost first (not the root).
    ancestors: HashMap<i32, Vec<i32>>,
    /// Layers in order: id, name, and its top-level objects.
    layers: Vec<(i32, String, Vec<i32>)>,
    /// Per layer: key frames of everything on it.
    layer_frames: HashMap<i32, Vec<i32>>,
}

pub struct State {
    pub open: HashSet<RowKey>,
    /// Selected keys: row and frame.
    pub keys: HashSet<(RowKey, i32)>,
    /// Dragging selected keys: where the drag started (x) and how many frames they've moved.
    pub key_drag: Option<(f32, i32)>,
    /// Copied keys: source row, frames after the first copied key, and the value.
    pub clip: Vec<(RowKey, i32, KeyValue)>,
    /// Show objects without keys too.
    pub all_objects: bool,
    pub cache: Cache,
    /// Bumped whenever the scene graph changes, to rebuild the cache.
    pub generation: u64,
}

impl Default for State {
    fn default() -> Self {
        State { open: HashSet::from([RowKey::Camera]), keys: HashSet::new(), key_drag: None, clip: vec![], all_objects: false, cache: Cache::default(), generation: 1 }
    }
}

fn frames_of(file: &VoxFile, id: i32) -> Vec<i32> {
    let mut out = BTreeSet::new();
    if let Some(Node::Transform { frames, child, .. }) = file.nodes.get(&id) {
        out.extend(frames.iter().filter_map(|f| f.frame));
        if let Some(Node::Shape { models, .. }) = file.nodes.get(child) {
            if models.len() > 1 {
                out.extend(models.iter().filter_map(|m| m.1));
            }
        }
    }
    out.into_iter().collect()
}

impl Cache {
    fn build(&mut self, file: &VoxFile) {
        *self = Cache { generation: self.generation, built: true, ..Default::default() };
        // Walk from the root, depth first, without recursion (deep files).
        let root_children = match file.nodes.get(&0) {
            Some(Node::Transform { child, .. }) => match file.nodes.get(child) {
                Some(Node::Group { children, .. }) => children.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        let mut order = vec![];
        let mut stack: Vec<(i32, Vec<i32>)> = root_children.iter().rev().map(|&c| (c, vec![])).collect();
        let mut seen = HashSet::new();
        while let Some((id, anc)) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(Node::Transform { child, .. }) = file.nodes.get(&id) else { continue };
            let kids: Vec<i32> = match file.nodes.get(child) {
                Some(Node::Group { children, .. }) => children.iter().copied().filter(|c| matches!(file.nodes.get(c), Some(Node::Transform { .. }))).collect(),
                _ => vec![],
            };
            let mut inner = anc.clone();
            inner.push(id);
            for &k in kids.iter().rev() {
                stack.push((k, inner.clone()));
            }
            self.own.insert(id, frames_of(file, id));
            let parked: Vec<i32> = crate::objects::parked_keys(file, id).into_iter().map(|k| k.0).collect();
            if !parked.is_empty() {
                self.parked.insert(id, parked);
            }
            self.children.insert(id, kids);
            self.ancestors.insert(id, anc);
            order.push(id);
        }
        // Children come after their parents in `order`: fold keys upwards from the end.
        for &id in order.iter().rev() {
            let mut set: BTreeSet<i32> = self.own[&id].iter().copied().collect();
            for k in &self.children[&id] {
                if let Some(f) = self.all.get(k) {
                    set.extend(f.iter().copied());
                }
            }
            self.all.insert(id, set.into_iter().collect());
        }
        // Layers: the file's, in id order, that something is on or that have a name.
        let mut by_layer: HashMap<i32, Vec<i32>> = HashMap::new();
        for &c in &root_children {
            if let Some(Node::Transform { layer, .. }) = file.nodes.get(&c) {
                by_layer.entry(*layer).or_default().push(c);
            }
        }
        let mut ids: BTreeSet<i32> = by_layer.keys().copied().collect();
        for (id, d) in &file.layers {
            if d.get("_name").is_some_and(|n| !n.is_empty()) {
                ids.insert(*id);
            }
        }
        for id in ids {
            let name = file.layers.iter().find(|l| l.0 == id).and_then(|l| l.1.get("_name").cloned()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Layer {id}"));
            let objects = by_layer.remove(&id).unwrap_or_default();
            let set: BTreeSet<i32> = objects.iter().flat_map(|o| self.all.get(o).cloned().unwrap_or_default()).collect();
            self.layer_frames.insert(id, set.into_iter().collect());
            self.layers.push((id, name, objects));
        }
    }
}

/// A copied key's value.
#[derive(Clone)]
pub enum KeyValue {
    Object([i32; 3], magic_prism::vox::Rot3),
    Camera(serde_json::Value),
}

/// One visible row.
struct Row {
    key: RowKey,
    depth: usize,
    name: String,
    /// Keys to draw as diamonds (the row's own).
    keys: Vec<i32>,
    /// Keys of what's inside, drawn as ticks while the row is closed.
    summary: Vec<i32>,
    can_open: bool,
    hidden: Option<bool>,
    /// Keys kept aside while the stopwatch is off (drawn hollow).
    parked: Vec<i32>,
}

impl MirrorApp {
    /// The bottom timeline panel: transport on top, then the rows.
    pub fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        self.timeline(ui);
        ui.add_space(4.0);
        self.tracks(ui);
    }

    fn visible_rows(&self) -> Vec<Row> {
        let st = &self.tl;
        let c = &st.cache;
        let mut rows = vec![];
        let cam: Vec<i32> = self.camera_keys().iter().filter_map(|k| k["frame"].as_f64()).map(|f| f as i32).collect();
        rows.push(Row { key: RowKey::Camera, depth: 0, name: "Camera".into(), keys: cam, summary: vec![], can_open: false, hidden: None, parked: vec![] });
        let Some(s) = &self.scene else { return rows };
        let file = &s.baker.file;
        for (id, name, objects) in &c.layers {
            let open = st.open.contains(&RowKey::Layer(*id));
            rows.push(Row {
                key: RowKey::Layer(*id),
                depth: 0,
                name: name.clone(),
                keys: vec![],
                summary: c.layer_frames.get(id).cloned().unwrap_or_default(),
                can_open: !objects.is_empty(),
                hidden: Some(file.hidden_layers.contains(id)),
                parked: vec![],
            });
            if !open {
                continue;
            }
            // Depth-first through the open objects.
            let mut stack: Vec<(i32, usize)> = objects.iter().rev().map(|&o| (o, 1)).collect();
            while let Some((id, depth)) = stack.pop() {
                let all = c.all.get(&id).cloned().unwrap_or_default();
                let parked = c.parked.get(&id).cloned().unwrap_or_default();
                if !st.all_objects && all.is_empty() && parked.is_empty() && !self.editor.objects().contains(&id) {
                    continue;
                }
                let kids = c.children.get(&id).cloned().unwrap_or_default();
                let open = st.open.contains(&RowKey::Node(id));
                rows.push(Row {
                    key: RowKey::Node(id),
                    depth,
                    name: crate::edit::name_of(file, id),
                    keys: c.own.get(&id).cloned().unwrap_or_default(),
                    summary: if open { vec![] } else { all },
                    can_open: !kids.is_empty(),
                    hidden: None,
                    parked,
                });
                if open {
                    for &k in kids.iter().rev() {
                        stack.push((k, depth + 1));
                    }
                }
            }
        }
        rows
    }

    fn tracks(&mut self, ui: &mut egui::Ui) {
        if self.tl.cache.generation != self.tl.generation || !self.tl.cache.built {
            if let Some(s) = &self.scene {
                self.tl.cache.build(&s.baker.file);
            }
            self.tl.cache.generation = self.tl.generation;
        }
        let end = self.timeline_end().max(1);
        let area = ui.available_rect_before_wrap();
        let track = Rect::from_min_max(Pos2::new(area.left() + NAMES, area.top()), area.right_bottom());
        let geo = Geo { track, end, width: area.width() };
        let x_of = |f: f32| geo.x_of(f);
        let frame_at = |x: f32| geo.frame_at(x);

        // Ruler: frame numbers, and click or drag to scrub.
        let ruler = Rect::from_min_size(Pos2::new(area.left(), area.top()), egui::vec2(area.width(), 20.0));
        ui.allocate_rect(ruler, Sense::hover());
        let painter = ui.painter_at(area);
        painter.rect_filled(Rect::from_min_max(Pos2::new(track.left(), ruler.top()), ruler.right_bottom()), 0.0, theme::SLAB);
        let step = [1, 2, 5, 10, 20, 25, 50, 100, 200, 500, 1000].into_iter().find(|s| (track.width() - 16.0) * (*s as f32) / end as f32 >= 48.0).unwrap_or(1000);
        let mut f = 0;
        while f <= end {
            let x = x_of(f as f32);
            painter.line_segment([Pos2::new(x, ruler.bottom() - 5.0), Pos2::new(x, ruler.bottom())], Stroke::new(1.0, theme::DIM));
            painter.text(Pos2::new(x + 3.0, ruler.top() + 3.0), egui::Align2::LEFT_TOP, f.to_string(), egui::FontId::proportional(10.0), theme::DIM);
            f += step;
        }
        // Names-column header: show objects without keys.
        let mut toggle_all = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(ruler.min + egui::vec2(6.0, 0.0), egui::vec2(NAMES - 12.0, 20.0))), |ui| {
            ui.horizontal_centered(|ui| {
                let mut all = self.tl.all_objects;
                if ui.checkbox(&mut all, egui::RichText::new("All objects").size(11.0)).on_hover_text("Also list objects that have no keys").changed() {
                    toggle_all = true;
                }
            });
        });
        if toggle_all {
            self.tl.all_objects = !self.tl.all_objects;
        }
        let scrub = ui.interact(Rect::from_min_max(Pos2::new(track.left(), ruler.top()), ruler.right_bottom()), ui.make_persistent_id("timeline").with("ruler"), Sense::click_and_drag());
        if let Some(p) = scrub.interact_pointer_pos().filter(|_| scrub.clicked() || scrub.dragged()) {
            self.set_time(frame_at(p.x));
        }

        // Rows: the camera pinned under the ruler, then the layers, scrolling.
        let mut rows = self.visible_rows();
        let camera = rows.remove(0);
        let mut actions: Vec<Action> = vec![];
        let selected: HashSet<i32> = self.editor.objects().into_iter().collect();
        let time = self.time;
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(area.left(), ruler.bottom()), egui::vec2(area.width(), ROW))), |ui| {
            self.row_ui(ui, &camera, &geo, &selected, &mut actions);
        });
        let body = Rect::from_min_max(Pos2::new(area.left(), ruler.bottom() + ROW), area.right_bottom());
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, rows.len(), |ui, range| {
                for row in &rows[range] {
                    self.row_ui(ui, row, &geo, &selected, &mut actions);
                }
            });
        });
        // Playhead over the ruler and rows.
        let x = x_of(time as f32);
        let ph = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), area.top()), area.right_bottom()));
        ph.line_segment([Pos2::new(x, area.top()), Pos2::new(x, area.bottom())], Stroke::new(1.5, Color32::from_rgb(0xff, 0x5a, 0x4a)));
        ph.add(egui::Shape::convex_polygon(vec![Pos2::new(x - 5.0, area.top()), Pos2::new(x + 5.0, area.top()), Pos2::new(x, area.top() + 7.0)], Color32::from_rgb(0xff, 0x5a, 0x4a), Stroke::NONE));

        for a in actions {
            match a {
                Action::Toggle(k) => {
                    if !self.tl.open.remove(&k) {
                        self.tl.open.insert(k);
                    }
                }
                Action::Hide(id, h) => {
                    self.set_layer_hidden(id, h);
                    self.tl.generation += 1;
                }
                Action::Seek(f) => self.set_time(f),
                Action::Stopwatch(n) => {
                    let animated = crate::objects::is_animated(&self.scene.as_ref().unwrap().baker.file, n);
                    self.edit_keys(|file, t| {
                        if animated {
                            crate::objects::park_keys(file, n, t);
                        } else if !crate::objects::unpark_keys(file, n) {
                            crate::objects::add_key(file, n, t);
                        }
                    });
                    self.tl.keys.retain(|k| k.0 != RowKey::Node(n));
                }
                Action::ClearKeys(n) => {
                    // The clicks before the triple-click toggled it; whatever state that left, clear it.
                    self.edit_keys(|file, t| {
                        crate::objects::unpark_keys(file, n);
                        crate::objects::clear_keys(file, n, t);
                    });
                    self.tl.keys.retain(|k| k.0 != RowKey::Node(n));
                    self.say("Deleted the keys");
                }
                Action::CameraBack => self.camera_back_to_keys(),
                Action::ToggleKey(RowKey::Camera) => {
                    // Moved off the keys: the diamond keys the new view (adding or updating).
                    if self.camera_off_keys() {
                        self.key_camera();
                    } else if self.camera_keys().iter().any(|k| k["frame"].as_f64() == Some(self.time as f64)) {
                        self.delete_camera_key();
                    } else {
                        self.key_camera();
                    }
                }
                Action::ToggleKey(RowKey::Node(n)) => {
                    let here = crate::objects::key_frames(&self.scene.as_ref().unwrap().baker.file, n).contains(&self.time);
                    self.edit_keys(|file, t| if here { crate::objects::delete_key(file, n, t) } else { crate::objects::add_key(file, n, t) });
                }
                Action::ToggleKey(_) => {}
                Action::KeyPick(r, f, add) => {
                    if add {
                        if !self.tl.keys.remove(&(r, f)) {
                            self.tl.keys.insert((r, f));
                        }
                    } else {
                        self.tl.keys = HashSet::from([(r, f)]);
                    }
                }
                Action::KeysClear => self.tl.keys.clear(),
                Action::KeyGrab(r, f, x, add) => {
                    if !self.tl.keys.contains(&(r, f)) {
                        if !add {
                            self.tl.keys.clear();
                        }
                        self.tl.keys.insert((r, f));
                    }
                    self.tl.key_drag = Some((x, 0));
                }
                Action::KeyDrag(d) => {
                    if let Some(k) = &mut self.tl.key_drag {
                        k.1 = d;
                    }
                }
                Action::KeyDrop => {
                    let d = self.tl.key_drag.take().map(|k| k.1).unwrap_or(0);
                    self.move_selected_keys(d);
                }
                Action::Select(n) => {
                    let anc = self.tl.cache.ancestors.get(&n).cloned().unwrap_or_default();
                    self.editor.editing = None;
                    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
                    let same_level = anc == self.editor.focus;
                    if !same_level {
                        self.editor.focus = anc;
                        self.editor.select_only(Some(n));
                    } else if ctrl {
                        self.editor.select_toggle(n);
                    } else if shift {
                        self.editor.select_add(n);
                    } else {
                        self.editor.select_only(Some(n));
                    }
                    self.model_dirty = true;
                }
            }
        }
    }
}

struct Geo {
    track: Rect,
    end: i32,
    width: f32,
}

impl Geo {
    fn x_of(&self, f: f32) -> f32 {
        self.track.left() + 12.0 + (self.track.width() - 24.0) * (f / self.end as f32)
    }
    fn frame_at(&self, x: f32) -> i32 {
        (((x - self.track.left() - 12.0) / (self.track.width() - 24.0)) * self.end as f32).round().clamp(0.0, self.end as f32) as i32
    }
}

impl MirrorApp {
    fn row_ui(&self, ui: &mut egui::Ui, row: &Row, geo: &Geo, selected: &HashSet<i32>, actions: &mut Vec<Action>) {
        let track = geo.track;
        let x_of = |f: f32| geo.x_of(f);
        let frame_at = |x: f32| geo.frame_at(x);
        let time = self.time;
        let area_width = geo.width;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(area_width, ROW), Sense::click_and_drag());
        let p = ui.painter();
        let sel = matches!(row.key, RowKey::Node(n) if selected.contains(&n));
        if sel {
            p.rect_filled(rect, 0.0, theme::LIVE.gamma_multiply(0.18));
        } else if resp.hovered() {
            p.rect_filled(rect, 0.0, Color32::from_white_alpha(8));
        }
        p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, theme::RULE));
        // Name side.
        let mut x = rect.left() + 6.0 + row.depth as f32 * 14.0;
        let cy = rect.center().y;
        if row.can_open {
            let open = self.tl.open.contains(&row.key);
            let r = Rect::from_center_size(Pos2::new(x + 6.0, cy), egui::vec2(14.0, ROW));
            p.text(r.center(), egui::Align2::CENTER_CENTER, if open { icons::CARET_DOWN } else { icons::CARET_RIGHT }, egui::FontId::proportional(11.0), theme::DIM);
            if ui.interact(r, ui.make_persistent_id("timeline").with(("open", row.key)), Sense::click()).clicked() {
                actions.push(Action::Toggle(row.key));
            }
        }
        x += 16.0;
        if let Some(hidden) = row.hidden {
            let r = Rect::from_center_size(Pos2::new(x + 7.0, cy), egui::vec2(16.0, ROW));
            p.text(r.center(), egui::Align2::CENTER_CENTER, if hidden { icons::EYE_SLASH } else { icons::EYE }, egui::FontId::proportional(13.0), if hidden { theme::DIM } else { theme::INK });
            if ui.interact(r, ui.make_persistent_id("timeline").with(("eye", row.key)), Sense::click()).on_hover_text("Show or hide this layer").clicked() {
                if let RowKey::Layer(id) = row.key {
                    actions.push(Action::Hide(id, !hidden));
                }
            }
            x += 20.0;
        }
        // Object rows: the stopwatch turns animation on (a key at this frame) or off.
        if let RowKey::Node(n) = row.key {
            let animated = !row.keys.is_empty();
            let r = Rect::from_center_size(Pos2::new(x + 7.0, cy), egui::vec2(16.0, ROW));
            let colour = if animated { Color32::from_rgb(0xff, 0xe0, 0x60) } else if !row.parked.is_empty() { Color32::from_rgb(0xff, 0xe0, 0x60).gamma_multiply(0.45) } else { theme::DIM.gamma_multiply(0.7) };
            p.text(r.center(), egui::Align2::CENTER_CENTER, icons::TIMER, egui::FontId::proportional(13.0), colour);
            let tip = if animated {
                "Animation on. Click: switch off (the keys are kept). Triple-click: delete every key"
            } else if !row.parked.is_empty() {
                "Animation off, keys kept. Click: switch back on. Triple-click: delete the keys"
            } else {
                "Animate: key the position at this frame; moving it then keys the frame you're on"
            };
            let w = ui.interact(r, ui.make_persistent_id("timeline").with(("watch", row.key)), Sense::click()).on_hover_text(tip);
            if w.triple_clicked() {
                actions.push(Action::ClearKeys(n));
            } else if w.clicked() {
                actions.push(Action::Stopwatch(n));
            }
            x += 20.0;
        }
        let (glyph, colour) = match row.key {
            RowKey::Camera => (icons::CAMERA, theme::LIVE),
            RowKey::Layer(_) => (icons::STACK, theme::INK),
            RowKey::Node(_) => (if row.can_open { icons::FOLDER } else { icons::CUBE }, theme::DIM),
        };
        p.text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, glyph, egui::FontId::proportional(12.0), colour);
        x += 18.0;
        // Key navigator for rows that hold keys: previous key, key at this frame, next key.
        let nav = matches!(row.key, RowKey::Camera) || (matches!(row.key, RowKey::Node(_)) && !row.keys.is_empty());
        // The camera row says when the view has been moved away from its keys, with a button to
        // go back; the diamond keys the new view.
        let cam_off = row.key == RowKey::Camera && !row.keys.is_empty() && self.camera_off_keys();
        let amber = Color32::from_rgb(0xff, 0xb8, 0x3a);
        let mut name_end = if nav { rect.left() + NAMES - 58.0 } else { rect.left() + NAMES - 4.0 };
        if cam_off {
            let r = Rect::from_center_size(Pos2::new(name_end - 8.0, cy), egui::vec2(16.0, ROW));
            p.text(r.center(), egui::Align2::CENTER_CENTER, icons::ARROW_COUNTER_CLOCKWISE, egui::FontId::proportional(12.0), amber);
            if ui.interact(r, ui.make_persistent_id("timeline").with("cam-back"), Sense::click()).on_hover_text("Back to keys: drop this camera move").clicked() {
                actions.push(Action::CameraBack);
            }
            name_end -= 18.0;
        }
        if nav {
            let here = row.keys.contains(&time);
            let prev = row.keys.iter().rev().find(|&&f| f < time).copied();
            let next = row.keys.iter().find(|&&f| f > time).copied();
            let base = rect.left() + NAMES - 54.0;
            let items: [(&str, f32, Option<i32>, &str, i32); 3] = [
                (icons::CARET_LEFT, 0.0, prev, "Previous key", 0),
                (icons::DIAMOND, 17.0, Some(time), if cam_off && here { "Update the key at this frame with the current view" } else if cam_off { "Key the current view at this frame" } else if here { "Remove the key at this frame" } else { "Add a key at this frame" }, 1),
                (icons::CARET_RIGHT, 34.0, next, "Next key", 2),
            ];
            for (glyph, dx, target, tip, which) in items {
                let r = Rect::from_center_size(Pos2::new(base + dx + 8.0, cy), egui::vec2(16.0, ROW));
                let enabled = target.is_some();
                let col = if which == 1 && cam_off { amber } else if which == 1 && here { Color32::from_rgb(0xff, 0xe0, 0x60) } else if enabled { theme::INK } else { theme::DIM.gamma_multiply(0.5) };
                p.text(r.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(if which == 1 { 11.0 } else { 12.0 }), col);
                let r = ui.interact(r, ui.make_persistent_id("timeline").with(("nav", row.key, which)), Sense::click());
                if enabled && r.on_hover_text(tip).clicked() {
                    actions.push(if which == 1 { Action::ToggleKey(row.key) } else { Action::Seek(target.unwrap()) });
                }
            }
        }
        let name_clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(name_end, rect.bottom()));
        let label = if cam_off { format!("{} · moved", row.name) } else { row.name.clone() };
        let name_colour = if cam_off { amber } else if matches!(row.key, RowKey::Layer(_) | RowKey::Camera) { theme::INK } else { theme::INK.gamma_multiply(0.85) };
        ui.painter_at(name_clip).text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), name_colour);
        p.line_segment([Pos2::new(rect.left() + NAMES, rect.top()), Pos2::new(rect.left() + NAMES, rect.bottom())], Stroke::new(1.0, theme::RULE));
        // Track side: ticks for what's inside, diamonds for the row's own keys.
        let tp = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), rect.top()), rect.right_bottom()));
        for f in &row.parked {
            let c = Pos2::new(x_of(*f as f32), cy);
            let d = 4.0;
            tp.add(egui::Shape::closed_line(vec![c + egui::vec2(0.0, -d), c + egui::vec2(d, 0.0), c + egui::vec2(0.0, d), c + egui::vec2(-d, 0.0)], Stroke::new(1.0, theme::DIM)));
        }
        for f in &row.summary {
            let x = x_of(*f as f32);
            tp.line_segment([Pos2::new(x, cy - 4.0), Pos2::new(x, cy + 4.0)], Stroke::new(1.5, theme::DIM));
        }
        let dense = row.keys.len() as f32 * 9.0 > track.width();
        let mut hit_key = None;
        let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
        let shift = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        let dragging = self.tl.key_drag.map(|d| d.1);
        for f in &row.keys {
            let picked = self.tl.keys.contains(&(row.key, *f));
            let shown = if picked { f + dragging.unwrap_or(0) } else { *f };
            let c = Pos2::new(x_of(shown as f32), cy);
            let on = *f == time;
            let base = match row.key {
                RowKey::Camera => theme::LIVE,
                _ => theme::INK,
            };
            let col = if picked { Color32::from_rgb(0xff, 0xb8, 0x3a) } else if on { Color32::from_rgb(0xff, 0xe0, 0x60) } else { base };
            if dense && !picked {
                tp.line_segment([c - egui::vec2(0.0, 5.0), c + egui::vec2(0.0, 5.0)], Stroke::new(2.0, col));
            } else {
                let d = if picked { 6.0 } else { 4.5 };
                tp.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, -d), c + egui::vec2(d, 0.0), c + egui::vec2(0.0, d), c + egui::vec2(-d, 0.0)], col, Stroke::new(1.0, Color32::from_black_alpha(160))));
            }
            if pointer.is_some_and(|h| (h.x - c.x).abs() < 5.0 && h.x > track.left()) {
                hit_key = Some(*f);
            }
        }
        if let (Some(f), None) = (hit_key, dragging) {
            resp.clone().on_hover_text(format!("Key at frame {f}: drag to move, Shift/Ctrl + click to select more, Delete to remove"));
        }
        let pos = resp.interact_pointer_pos();
        let on_track = pos.is_some_and(|p| p.x > track.left());
        // A drag starts once the pointer has moved a little: look for a key where it was pressed.
        let pressed_key = ui.input(|i| i.pointer.press_origin()).and_then(|o| {
            row.keys.iter().copied().find(|f| (x_of(*f as f32) - o.x).abs() < 6.0 && o.x > track.left())
        });
        if resp.drag_started() && on_track {
            match pressed_key {
                Some(f) => actions.push(Action::KeyGrab(row.key, f, pos.unwrap().x, shift)),
                None => actions.push(Action::Seek(frame_at(pos.unwrap().x))),
            }
        } else if resp.dragged() && on_track {
            match self.tl.key_drag {
                Some((x0, _)) => actions.push(Action::KeyDrag(frame_at(pos.unwrap().x) - frame_at(x0))),
                None => actions.push(Action::Seek(frame_at(pos.unwrap().x))),
            }
        }
        if resp.drag_stopped() && self.tl.key_drag.is_some() {
            actions.push(Action::KeyDrop);
        }
        if resp.clicked() {
            if let Some(p) = pos {
                if p.x > track.left() {
                    match hit_key {
                        Some(f) => {
                            actions.push(Action::KeyPick(row.key, f, shift));
                            actions.push(Action::Seek(f));
                        }
                        None => {
                            actions.push(Action::KeysClear);
                            actions.push(Action::Seek(frame_at(p.x)));
                        }
                    }
                }
                if let RowKey::Node(n) = row.key {
                    actions.push(Action::Select(n));
                } else if p.x <= track.left() && row.can_open {
                    actions.push(Action::Toggle(row.key));
                }
            }
        }
    }
}

enum Action {
    Toggle(RowKey),
    Hide(i32, bool),
    Seek(i32),
    Select(i32),
    Stopwatch(i32),
    ClearKeys(i32),
    CameraBack,
    ToggleKey(RowKey),
    /// Select a key (adding to the selection with Shift/Ctrl).
    KeyPick(RowKey, i32, bool),
    KeysClear,
    /// Start dragging keys from this one (x where the drag started).
    KeyGrab(RowKey, i32, f32, bool),
    KeyDrag(i32),
    KeyDrop,
}

impl MirrorApp {
    /// Change object keys with one undo step.
    fn edit_keys(&mut self, f: impl FnOnce(&mut VoxFile, i32)) {
        let time = self.time;
        self.log.detail("key", format!("Key edit at frame {time}"));
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        f(&mut s.baker.file, time);
        self.editor.commit_graph(snap, &s.baker.file);
        self.graph_changed(false);
    }

    /// Delete the selected keys (objects and camera).
    pub fn delete_selected_keys(&mut self) {
        let keys: Vec<(RowKey, i32)> = self.tl.keys.drain().collect();
        let cam: Vec<i32> = keys.iter().filter(|k| k.0 == RowKey::Camera).map(|k| k.1).collect();
        if !cam.is_empty() {
            let mut ck = self.camera_keys();
            ck.retain(|k| !k["frame"].as_f64().is_some_and(|f| cam.contains(&(f as i32))));
            self.set_camera_keys(ck);
        }
        let obj: Vec<(i32, i32)> = keys.iter().filter_map(|k| if let RowKey::Node(n) = k.0 { Some((n, k.1)) } else { None }).collect();
        if !obj.is_empty() {
            self.edit_keys(|file, _| {
                for (n, f) in &obj {
                    crate::objects::delete_key(file, *n, *f);
                }
            });
        }
        self.say(format!("Deleted {} key{}", keys.len(), if keys.len() == 1 { "" } else { "s" }));
    }

    /// Copy the selected keys (Ctrl+C over the timeline).
    pub fn copy_keys(&mut self) {
        let Some(s) = &self.scene else { return };
        let base = self.tl.keys.iter().map(|k| k.1).min().unwrap_or(0);
        let cam = self.camera_keys();
        let mut clip = vec![];
        for (row, f) in &self.tl.keys {
            let v = match row {
                RowKey::Camera => cam.iter().find(|k| k["frame"].as_f64() == Some(*f as f64)).cloned().map(KeyValue::Camera),
                RowKey::Node(n) => crate::objects::key_value(&s.baker.file, *n, *f).map(|(t, r)| KeyValue::Object(t, r)),
                RowKey::Layer(_) => None,
            };
            if let Some(v) = v {
                clip.push((*row, f - base, v));
            }
        }
        let n = clip.len();
        self.tl.clip = clip;
        self.say(format!("Copied {n} key{}", if n == 1 { "" } else { "s" }));
    }

    /// Paste copied keys at the current frame (Ctrl+V over the timeline). Keys copied from one
    /// object go onto every selected object (or back onto that object); keys from several rows go
    /// back onto their own rows. Values are pasted as they were (positions, not offsets).
    pub fn paste_keys(&mut self) {
        if self.tl.clip.is_empty() {
            return;
        }
        let t = self.time;
        let sources: HashSet<RowKey> = self.tl.clip.iter().map(|c| c.0).collect();
        let object_sources: Vec<i32> = sources.iter().filter_map(|r| if let RowKey::Node(n) = r { Some(*n) } else { None }).collect();
        let selected = self.editor.objects();
        let retarget = object_sources.len() == 1 && !selected.is_empty();
        let clip = self.tl.clip.clone();
        let mut pasted = HashSet::new();
        // Camera keys.
        let cam: Vec<(i32, serde_json::Value)> = clip.iter().filter_map(|c| if let KeyValue::Camera(v) = &c.2 { Some((t + c.1, v.clone())) } else { None }).collect();
        if !cam.is_empty() {
            let mut keys = self.camera_keys();
            for (f, v) in &cam {
                keys.retain(|k| k["frame"].as_f64() != Some(*f as f64));
                let mut v = v.clone();
                v["frame"] = serde_json::json!(f);
                keys.push(v);
                pasted.insert((RowKey::Camera, *f));
            }
            keys.sort_by(|a, b| a["frame"].as_f64().partial_cmp(&b["frame"].as_f64()).unwrap());
            self.set_camera_keys(keys);
        }
        // Object keys.
        let mut writes: Vec<(i32, i32, [i32; 3], magic_prism::vox::Rot3)> = vec![];
        for (row, off, v) in &clip {
            let (RowKey::Node(src), KeyValue::Object(tr, rot)) = (row, v) else { continue };
            let targets = if retarget { selected.clone() } else { vec![*src] };
            for n in targets {
                writes.push((n, t + off, *tr, *rot));
                pasted.insert((RowKey::Node(n), t + off));
            }
        }
        if !writes.is_empty() {
            self.edit_keys(|file, _| {
                for (n, f, tr, rot) in &writes {
                    crate::objects::put_key(file, *n, *f, *tr, *rot);
                }
            });
        }
        let n = pasted.len();
        self.tl.keys = pasted;
        self.say(format!("Pasted {n} key{} at frame {t}", if n == 1 { "" } else { "s" }));
    }

    /// Move the selected keys by `delta` frames (not before frame 0).
    fn move_selected_keys(&mut self, delta: i32) {
        if delta == 0 || self.tl.keys.is_empty() {
            return;
        }
        let lowest = self.tl.keys.iter().map(|k| k.1).min().unwrap_or(0);
        let delta = delta.max(-lowest);
        let keys: Vec<(RowKey, i32)> = self.tl.keys.iter().copied().collect();
        let cam: Vec<i32> = keys.iter().filter(|k| k.0 == RowKey::Camera).map(|k| k.1).collect();
        if !cam.is_empty() {
            let mut ck = self.camera_keys();
            let moved: Vec<i32> = cam.iter().map(|f| f + delta).collect();
            ck.retain(|k| {
                let f = k["frame"].as_f64().unwrap_or(-1.0) as i32;
                cam.contains(&f) || !moved.contains(&f)
            });
            for k in ck.iter_mut() {
                let f = k["frame"].as_f64().unwrap_or(-1.0) as i32;
                if cam.contains(&f) {
                    k["frame"] = serde_json::json!(f + delta);
                }
            }
            self.set_camera_keys(ck);
        }
        let mut by_node: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
        for k in &keys {
            if let RowKey::Node(n) = k.0 {
                by_node.entry(n).or_default().push((k.1, k.1 + delta));
            }
        }
        if !by_node.is_empty() {
            self.edit_keys(|file, _| {
                for (n, moves) in &by_node {
                    crate::objects::retime_keys(file, *n, moves);
                }
            });
        }
        self.tl.keys = keys.into_iter().map(|(r, f)| (r, f + delta)).collect();
    }
}
