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
    /// Show objects without keys too.
    pub all_objects: bool,
    pub cache: Cache,
    /// Bumped whenever the scene graph changes, to rebuild the cache.
    pub generation: u64,
}

impl Default for State {
    fn default() -> Self {
        State { open: HashSet::from([RowKey::Camera]), all_objects: false, cache: Cache::default(), generation: 1 }
    }
}

fn frames_of(file: &VoxFile, id: i32) -> Vec<i32> {
    let mut out = BTreeSet::new();
    if let Some(Node::Transform { frames, child, .. }) = file.nodes.get(&id) {
        if frames.len() > 1 {
            out.extend(frames.iter().filter_map(|f| f.frame));
        }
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
        rows.push(Row { key: RowKey::Camera, depth: 0, name: "Camera".into(), keys: cam, summary: vec![], can_open: false, hidden: None });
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
            });
            if !open {
                continue;
            }
            // Depth-first through the open objects.
            let mut stack: Vec<(i32, usize)> = objects.iter().rev().map(|&o| (o, 1)).collect();
            while let Some((id, depth)) = stack.pop() {
                let all = c.all.get(&id).cloned().unwrap_or_default();
                if !st.all_objects && all.is_empty() {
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
        let (glyph, colour) = match row.key {
            RowKey::Camera => (icons::CAMERA, theme::LIVE),
            RowKey::Layer(_) => (icons::STACK, theme::INK),
            RowKey::Node(_) => (if row.can_open { icons::FOLDER } else { icons::CUBE }, theme::DIM),
        };
        p.text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, glyph, egui::FontId::proportional(12.0), colour);
        x += 18.0;
        let name_clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(rect.left() + NAMES - 4.0, rect.bottom()));
        ui.painter_at(name_clip).text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, &row.name, egui::FontId::proportional(12.0), if matches!(row.key, RowKey::Layer(_) | RowKey::Camera) { theme::INK } else { theme::INK.gamma_multiply(0.85) });
        p.line_segment([Pos2::new(rect.left() + NAMES, rect.top()), Pos2::new(rect.left() + NAMES, rect.bottom())], Stroke::new(1.0, theme::RULE));
        // Track side: ticks for what's inside, diamonds for the row's own keys.
        let tp = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), rect.top()), rect.right_bottom()));
        for f in &row.summary {
            let x = x_of(*f as f32);
            tp.line_segment([Pos2::new(x, cy - 4.0), Pos2::new(x, cy + 4.0)], Stroke::new(1.5, theme::DIM));
        }
        let dense = row.keys.len() as f32 * 9.0 > track.width();
        let mut hit_key = None;
        let hover = resp.hover_pos();
        for f in &row.keys {
            let c = Pos2::new(x_of(*f as f32), cy);
            let on = *f == time;
            let col = match row.key {
                RowKey::Camera => if on { Color32::from_rgb(0xff, 0xe0, 0x60) } else { theme::LIVE },
                _ => if on { Color32::from_rgb(0xff, 0xe0, 0x60) } else { theme::INK },
            };
            if dense {
                tp.line_segment([c - egui::vec2(0.0, 5.0), c + egui::vec2(0.0, 5.0)], Stroke::new(2.0, col));
            } else {
                let d = 4.5;
                tp.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, -d), c + egui::vec2(d, 0.0), c + egui::vec2(0.0, d), c + egui::vec2(-d, 0.0)], col, Stroke::new(1.0, Color32::from_black_alpha(160))));
            }
            if hover.is_some_and(|h| (h.x - c.x).abs() < 5.0 && h.x > track.left()) {
                hit_key = Some(*f);
            }
        }
        if let Some(f) = hit_key {
            resp.clone().on_hover_text(format!("Key at frame {f}"));
        }
        if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if pos.x > track.left() {
                    actions.push(Action::Seek(hit_key.unwrap_or_else(|| frame_at(pos.x))));
                }
                if resp.clicked() {
                    if let RowKey::Node(n) = row.key {
                        actions.push(Action::Select(n));
                    } else if pos.x <= track.left() && row.can_open {
                        actions.push(Action::Toggle(row.key));
                    }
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
}
