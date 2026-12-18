//! The timeline panel (After Effects style): a camera row, then one row per layer (the same
//! layers as the left column, with the same eye), opening into its top-level objects; a group is
//! one row until it's opened. Diamonds are keys; a closed row shows the keys of everything inside
//! it as ticks. + and − on a row key or unkey it at the current frame, as in MagicaVoxel. The
//! zoom slider in the bar above (or Ctrl + wheel) zooms the frames; Shift + wheel pans. Rows are drawn only as they scroll into view, and objects without keys are hidden
//! unless "All objects" is on (it is by default), so a group of thousands of pieces can cost one row.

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
    /// The Lights layer, its lights (by index) and their properties (index into lights::PROPS).
    Lights,
    Light(usize),
    LightProp(usize, u8),
    Layer(i32),
    Node(i32),
    /// The voxel keys (model frames) of an object, a row under it.
    Voxels(i32),
}

/// Key frames of the scene graph, worked out once per graph change.
#[derive(Default)]
pub struct Cache {
    generation: u64,
    built: bool,
    /// Per transform: its own position keys.
    own: HashMap<i32, Vec<i32>>,
    /// Per transform: its voxel keys (the model frames of its shape).
    voxels: HashMap<i32, Vec<i32>>,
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
    /// Selected keys: row and frame.
    pub keys: HashSet<(RowKey, i32)>,
    /// Dragging selected keys: where the drag started (x) and how many frames they've moved.
    pub key_drag: Option<(f32, i32)>,
    /// Copied keys: source row, frames after the first copied key, and the value.
    pub clip: Vec<(RowKey, i32, KeyValue)>,
    /// The Camera row is selected: the bar's + and − key the camera (while no object is
    /// selected; selecting an object hands them back to the objects).
    pub camera_selected: bool,
    pub cache: Cache,
    /// Bumped whenever the scene graph changes, to rebuild the cache.
    pub generation: u64,
    /// Zoom: 1 shows every frame, 2 half of them, and so on.
    pub zoom: f32,
    /// First frame shown (when zoomed in).
    pub view_start: f32,
    /// The frame the playhead was on last time, to follow it when it moves.
    last_time: i32,
    /// The selection last seen (its rows are opened and shown when it changes).
    last_selection: Vec<i32>,
    /// A row to scroll into view.
    scroll_to: Option<i32>,
    /// The selection was made in the timeline itself: its rows are on screen, so don't scroll.
    selected_here: bool,
    /// A row just opened: scroll so what it holds is in view.
    reveal: Option<RowKey>,
    /// The rows' scroll offset last frame.
    scroll_y: f32,
    /// A layer or object being renamed (from the timeline or the Outliner): its row, the name
    /// typed so far, whether to focus the field, and where its row's name is on screen (the field
    /// goes over it).
    pub rename: Option<(RowKey, String, bool, Pos2)>,
    /// The view follows the camera keys when the frame changes. Off: move the view freely while
    /// editing (renders and exports still use the keys).
    pub camera_follow: bool,
    /// The model being edited last frame (its Voxels row is scrolled into view when it starts).
    last_editing: Option<i32>,
    /// The light row last clicked (the light itself or one of its properties).
    pub light_row: Option<RowKey>,
    /// The current layer: the layer row last clicked, here or in the Outliner (layers.rs).
    pub current_layer: Option<i32>,
    /// The pass the rename field was last drawn in (both panels ask for it).
    rename_pass: u64,
    /// Whether Move up / Move down can do anything now (reorder.rs).
    pub move_cache: crate::reorder::MoveCache,
    /// Rows being dragged up or down by their names (reorder.rs).
    pub row_drag: Option<crate::reorder::RowDrag>,
}

impl Default for State {
    fn default() -> Self {
        State { open: HashSet::from([RowKey::Camera]), keys: HashSet::new(), key_drag: None, clip: vec![], camera_selected: false, cache: Cache::default(), generation: 1, zoom: 1.0, view_start: 0.0, last_time: -1, last_selection: vec![], scroll_to: None, selected_here: false, reveal: None, scroll_y: 0.0, rename: None, camera_follow: true, last_editing: None, light_row: None, current_layer: None, rename_pass: 0, move_cache: Default::default(), row_drag: None }
    }
}

impl State {
    /// Make a layer the current one (or none). Its rows are rebuilt: an empty current layer is
    /// listed in both panels so it can be clicked and dropped on.
    pub fn set_current_layer(&mut self, id: Option<i32>) {
        if self.current_layer != id {
            self.current_layer = id;
            self.generation += 1;
        }
    }

    /// Another file was opened: forget what belonged to the last one's layers.
    pub fn opened(&mut self) {
        self.set_current_layer(None);
        self.rename = None;
        self.row_drag = None;
    }

    /// Scroll an object's row into view (after it moved in the list).
    pub fn show_node(&mut self, n: i32) {
        self.scroll_to = Some(n);
    }
}

fn frames_of(file: &VoxFile, id: i32) -> Vec<i32> {
    let mut out = BTreeSet::new();
    if let Some(Node::Transform { frames, .. }) = file.nodes.get(&id) {
        out.extend(frames.iter().filter_map(|f| f.frame));
    }
    out.into_iter().collect()
}

impl Cache {
    fn build(&mut self, file: &VoxFile, current: Option<i32>) {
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
            self.voxels.insert(id, crate::objects::voxel_keys(file, id));
            self.children.insert(id, kids);
            self.ancestors.insert(id, anc);
            order.push(id);
        }
        // Children come after their parents in `order`: fold keys upwards from the end.
        for &id in order.iter().rev() {
            let mut set: BTreeSet<i32> = self.own[&id].iter().chain(self.voxels[&id].iter()).copied().collect();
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
        ids.extend(current);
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
    LightProp(magic_prism::lights::PropKey),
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
    /// Layers (and the Lights layer): locked or not.
    locked: Option<bool>,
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
        rows.push(Row { key: RowKey::Camera, depth: 0, name: "Camera".into(), keys: cam, summary: vec![], can_open: false, hidden: None, locked: None });
        let Some(s) = &self.scene else { return rows };
        // The Lights layer: a row per light, and when a light is open, a row per property.
        let lights = magic_prism::lights::from_settings(&self.settings);
        {
            let mut all: Vec<i32> = lights.iter().flat_map(|l| l.key_frames()).collect();
            all.sort_unstable();
            all.dedup();
            let open = st.open.contains(&RowKey::Lights);
            rows.push(Row { key: RowKey::Lights, depth: 0, name: "Lights".into(), keys: vec![], summary: if open { vec![] } else { all }, can_open: !lights.is_empty(), hidden: Some(!magic_prism::lights::layer_on(&self.settings)), locked: Some(self.lights_locked) });
            if open {
                for (i, l) in lights.iter().enumerate() {
                    let lopen = st.open.contains(&RowKey::Light(i));
                    rows.push(Row { key: RowKey::Light(i), depth: 1, name: l.name.clone(), keys: vec![], summary: l.key_frames(), can_open: true, hidden: Some(!l.visible), locked: None });
                    if lopen {
                        for prop in l.props() {
                            let pi = magic_prism::lights::PROPS.iter().position(|p| p.0 == prop).unwrap();
                            let keys = l.keys.get(prop).map(|k| k.iter().map(|k| k.frame).collect()).unwrap_or_default();
                            let label = if prop == "radius" && l.kind == magic_prism::lights::Kind::Directional { "Softness" } else { magic_prism::lights::PROPS[pi].1 };
                            rows.push(Row { key: RowKey::LightProp(i, pi as u8), depth: 2, name: label.into(), keys, summary: vec![], can_open: false, hidden: None, locked: None });
                        }
                    }
                }
            }
        }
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
                locked: Some(self.editor.locked_layers.contains(id)),
            });
            if !open {
                continue;
            }
            // Depth-first through the open objects.
            let mut stack: Vec<(i32, usize)> = objects.iter().rev().map(|&o| (o, 1)).collect();
            while let Some((id, depth)) = stack.pop() {
                let all = c.all.get(&id).cloned().unwrap_or_default();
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
                    locked: None,
                });
                // Its voxel keys, on a row of their own (also while it's being edited, to key them).
                let mut vk = c.voxels.get(&id).cloned().unwrap_or_default();
                let editing_it = self.editor.editing.as_ref().is_some_and(|e| e.node == id);
                if vk.is_empty() && editing_it {
                    // A model's voxels always have a key at frame 0.
                    vk = vec![0];
                }
                if !vk.is_empty() {
                    rows.push(Row { key: RowKey::Voxels(id), depth: depth + 1, name: "Voxels".into(), keys: vk, summary: vec![], can_open: false, hidden: None, locked: None });
                }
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
                self.tl.cache.build(&s.baker.file, self.tl.current_layer);
            }
            self.tl.cache.generation = self.tl.generation;
        }
        // A new selection opens its layer and groups and scrolls its row into view, so keys added
        // to it show where they land.
        let sel = self.editor.objects();
        if sel != self.tl.last_selection {
            if let Some(s) = &self.scene {
                for &o in &sel {
                    let path = self.object_path(o).unwrap_or_default();
                    if let Some(Node::Transform { layer, .. }) = path.first().and_then(|t| s.baker.file.nodes.get(t)) {
                        self.tl.open.insert(RowKey::Layer(*layer));
                    }
                    for &g in path.iter().filter(|&&t| t != o) {
                        self.tl.open.insert(RowKey::Node(g));
                    }
                }
            }
            self.tl.scroll_to = if self.tl.selected_here { None } else { sel.last().copied() };
            self.tl.selected_here = false;
            self.tl.last_selection = sel;
        }
        // The track spans 0 to the length N, so a key at N shows (and can be picked, moved and
        // deleted); the playhead stops at the last frame, N - 1 (frames.rs).
        let end = self.timeline_end().max(1);
        let last_frame = self.last_frame();
        let area = ui.available_rect_before_wrap();
        let track = Rect::from_min_max(Pos2::new(area.left() + NAMES, area.top()), area.right_bottom());
        // Zoom and pan: Ctrl + wheel zooms about the pointer, Shift + wheel (or a sideways
        // swipe) pans, and the view follows the playhead when it moves.
        let max_zoom = (end as f32 / 4.0).max(1.0);
        let st = &mut self.tl;
        st.zoom = st.zoom.clamp(1.0, max_zoom);
        let inner = (track.width() - 24.0).max(1.0);
        let over = ui.rect_contains_pointer(track);
        let (zoom_by, pan, pointer) = ui.input(|i| (i.zoom_delta(), if i.modifiers.shift { i.smooth_scroll_delta.x + i.smooth_scroll_delta.y } else { i.smooth_scroll_delta.x }, i.pointer.hover_pos()));
        if over && zoom_by != 1.0 {
            let span = end as f32 / st.zoom;
            let at = pointer.map(|p| ((p.x - track.left() - 12.0) / inner).clamp(0.0, 1.0)).unwrap_or(0.5);
            let f = st.view_start + at * span;
            st.zoom = (st.zoom * zoom_by).clamp(1.0, max_zoom);
            st.view_start = f - at * end as f32 / st.zoom;
        }
        if over && pan != 0.0 {
            st.view_start -= pan / inner * end as f32 / st.zoom;
        }
        let span = end as f32 / st.zoom;
        if self.time != st.last_time {
            let t = self.time as f32;
            if t < st.view_start || t > st.view_start + span {
                st.view_start = t - span * 0.5;
            }
            st.last_time = self.time;
        }
        st.view_start = st.view_start.clamp(0.0, (end as f32 - span).max(0.0));
        let geo = Geo { track, end, width: area.width(), start: st.view_start, span, last: last_frame };
        let x_of = |f: f32| geo.x_of(f);
        let frame_at = |x: f32| geo.frame_at(x);

        // Ruler: frame numbers, and click or drag to scrub.
        let ruler = Rect::from_min_size(Pos2::new(area.left(), area.top()), egui::vec2(area.width(), 20.0));
        ui.allocate_rect(ruler, Sense::hover());
        let painter = ui.painter_at(area);
        painter.rect_filled(Rect::from_min_max(Pos2::new(track.left(), ruler.top()), ruler.right_bottom()), 0.0, theme::SLAB);
        // Numbered notches every `step` frames, small ones every `minor`, and the same as lines
        // down through the rows so a key can be read off against them.
        let per_frame = inner / span;
        let steps = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 5000, 10000];
        let step = steps.into_iter().find(|s| per_frame * (*s as f32) >= 48.0).unwrap_or(10000);
        let minor = steps.into_iter().find(|m| step % m == 0 && per_frame * (*m as f32) >= 8.0).filter(|m| *m < step);
        let tp = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), area.top()), area.right_bottom()));
        let first = geo.start.floor() as i32;
        let last = (geo.start + span).ceil() as i32;
        let every = minor.unwrap_or(step);
        let mut f = first - first.rem_euclid(every);
        while f <= last.min(end) {
            if f >= 0 {
                let x = x_of(f as f32);
                let major = f % step == 0;
                let (len, grid) = if major { (6.0, theme::RULE) } else { (3.0, theme::RULE.gamma_multiply(0.45)) };
                tp.line_segment([Pos2::new(x, ruler.bottom() - len), Pos2::new(x, ruler.bottom())], Stroke::new(1.0, theme::DIM));
                tp.line_segment([Pos2::new(x, ruler.bottom()), Pos2::new(x, area.bottom())], Stroke::new(1.0, grid));
                if major {
                    tp.text(Pos2::new(x + 3.0, ruler.top() + 2.0), egui::Align2::LEFT_TOP, f.to_string(), egui::FontId::proportional(10.0), theme::DIM);
                }
            }
            f += every;
        }
        // Names-column header: the zoom.
        let mut new_zoom = None;
        let geo_zoom = self.tl.zoom;
        let mut add_layer = false;
        let can_move = self.can_move();
        let mut step = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(ruler.min + egui::vec2(6.0, 0.0), egui::vec2(NAMES - 12.0, 20.0))), |ui| {
            ui.horizontal_centered(|ui| {
                if ui.add(egui::Button::new(egui::RichText::new(icons::STACK_PLUS).size(13.0)).frame(false)).on_hover_text("Add a layer (MagicaVoxel has 16). Right-click a layer to rename or remove it, or to move the selected objects onto it").clicked() {
                    add_layer = true;
                }
                let gap = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 2.0;
                step = crate::reorder::arrows(ui, can_move, false);
                ui.spacing_mut().item_spacing.x = gap;
                // Zoom into the frames (Ctrl + wheel over the keys does the same; Shift + wheel pans).
                ui.label(egui::RichText::new(icons::MAGNIFYING_GLASS).size(12.0).color(theme::DIM)).on_hover_text("Zoom the timeline");
                let mut z = geo_zoom;
                ui.spacing_mut().slider_width = ui.available_width().max(40.0);
                if ui.add_enabled(max_zoom > 1.0, egui::Slider::new(&mut z, 1.0..=max_zoom).logarithmic(true).show_value(false)).on_hover_text("Zoom the timeline: drag right to see fewer frames, larger (Ctrl + wheel over the keys; Shift + wheel pans)").changed() {
                    new_zoom = Some(z);
                }
            });
        });
        if add_layer {
            self.add_layer();
        }
        if let Some(up) = step {
            self.move_step(up);
        }
        self.rename_window(ui.ctx());
        if let Some(z) = new_zoom {
            // Keep the playhead where it is on screen (applied from the next frame).
            let t = self.time as f32;
            let at = ((t - geo.start) / geo.span).clamp(0.0, 1.0);
            self.tl.zoom = z;
            self.tl.view_start = t - at * end as f32 / z;
            ui.ctx().request_repaint();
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
            let mut area_scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
            // Bring a newly selected object's row into view (only once, so scrolling stays free).
            if let Some(t) = self.tl.scroll_to.take() {
                if let Some(i) = rows.iter().position(|r| r.key == RowKey::Node(t)) {
                    // show_rows spaces rows by their height plus the item spacing.
                    let pitch = ROW + ui.spacing().item_spacing.y;
                    area_scroll = area_scroll.vertical_scroll_offset((i as f32 * pitch - (body.height() - ROW) / 2.0).max(0.0));
                }
            }
            // Dragging rows near the top or bottom edge scrolls the list.
            if let (Some(_), Some(p)) = (&self.tl.row_drag, ui.input(|i| i.pointer.latest_pos())) {
                let d = crate::reorder::edge_scroll(p.y, body.top(), body.bottom());
                if d != 0.0 && body.expand(40.0).contains(p) {
                    area_scroll = area_scroll.vertical_scroll_offset((self.tl.scroll_y + d).max(0.0));
                    ui.ctx().request_repaint();
                }
            }
            let editing = self.editor.editing.as_ref().map(|e| e.node);
            if editing != self.tl.last_editing {
                self.tl.last_editing = editing;
                if let Some(n) = editing {
                    self.tl.reveal = Some(RowKey::Node(n));
                }
            }
            // A row just opened near the bottom: scroll its contents into view, keeping the
            // row itself on screen.
            if let Some(k) = self.tl.reveal.take() {
                if let Some(i) = rows.iter().position(|r| r.key == k) {
                    let n = rows[i + 1..].iter().take_while(|r| r.depth > rows[i].depth).count();
                    let pitch = ROW + ui.spacing().item_spacing.y;
                    let bottom = (i + 1 + n) as f32 * pitch;
                    if bottom > self.tl.scroll_y + body.height() {
                        area_scroll = area_scroll.vertical_scroll_offset((bottom - body.height()).min(i as f32 * pitch).max(0.0));
                    }
                }
            }
            let out = area_scroll.show_rows(ui, ROW, rows.len(), |ui, range| {
                for row in &rows[range] {
                    self.row_ui(ui, row, &geo, &selected, &mut actions);
                }
            });
            self.tl.scroll_y = out.state.clamped_offset().y;
        });
        let dropped = self.row_drag_ui(ui, &rows, body);
        // Past the last frame (to the length): shaded, as frames that don't play or render.
        if end > 1 && end > last_frame {
            let shade = Rect::from_min_max(Pos2::new(x_of(last_frame as f32 + 0.5).max(track.left()), area.top()), Pos2::new(x_of(end as f32 + 0.5).min(area.right()), area.bottom()));
            if shade.width() > 0.0 {
                ui.painter_at(track).rect_filled(shade, 0.0, Color32::from_black_alpha(48));
            }
        }
        // Playhead over the ruler and rows.
        let x = x_of(time as f32);
        let ph = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), area.top()), area.right_bottom()));
        ph.line_segment([Pos2::new(x, area.top()), Pos2::new(x, area.bottom())], Stroke::new(1.5, Color32::from_rgb(0xff, 0x5a, 0x4a)));
        ph.add(egui::Shape::convex_polygon(vec![Pos2::new(x - 5.0, area.top()), Pos2::new(x + 5.0, area.top()), Pos2::new(x, area.top() + 7.0)], Color32::from_rgb(0xff, 0x5a, 0x4a), Stroke::NONE));

        if actions.iter().any(|a| matches!(a, Action::Select(_) | Action::SelectLayer(_) | Action::SelectCamera | Action::SelectLight(..))) {
            self.tl.selected_here = true;
        }
        for a in actions {
            match a {
                Action::Toggle(k) => {
                    if !self.tl.open.remove(&k) {
                        self.tl.open.insert(k);
                        self.tl.reveal = Some(k);
                    }
                }
                Action::Hide(id, h) => {
                    self.set_layer_hidden(id, h);
                    self.tl.generation += 1;
                }
                Action::Seek(f) => self.set_time(f),
                Action::LightsLayer(on) => self.set_lights_layer(on),
                Action::LightVisible(i, v) => {
                    let mut lights = magic_prism::lights::from_settings(&self.settings);
                    if let Some(l) = lights.get_mut(i) {
                        l.visible = v;
                        self.set_lights(&lights);
                    }
                }
                Action::Lock(row, on) => {
                    match row {
                        // (Shared with the outliner's layer rows: outliner.rs.)
                        RowKey::Layer(id) => self.lock_layer(id, on),
                        RowKey::Lights => {
                            self.lights_locked = on;
                            if on {
                                self.light_sel = None;
                            }
                        }
                        _ => {}
                    }
                    self.lights_dirty = true;
                    self.model_dirty = true;
                    self.log.add("layer", format!("{} {row:?}", if on { "Locked" } else { "Unlocked" }));
                }
                Action::SelectLight(i, row) => {
                    self.tl.light_row = Some(row);
                    self.light_sel = Some(i);
                    self.tl.camera_selected = false;
                    self.editor.editing = None;
                    self.editor.select_only(None);
                    self.folded.right = false;
                    self.model_dirty = true;
                }
                Action::LightKey(..) if self.lights_locked => self.say("The Lights layer is locked: unlock it to key its lights"),
                Action::LightKey(i, pi, add) => {
                    let prop = magic_prism::lights::PROPS[pi as usize].0;
                    let mut lights = magic_prism::lights::from_settings(&self.settings);
                    if let Some(l) = lights.get_mut(i) {
                        if add {
                            let v = l.at(self.time as f64).get(prop);
                            l.put_key(prop, self.time, v);
                        } else {
                            l.remove_key(prop, self.time);
                        }
                        self.set_lights(&lights);
                        self.editor.name(format!("{} light key at frame {}", if add { "Add" } else { "Delete" }, self.time));
                    }
                }
                Action::Ease(row, f, ease) => self.set_ease(row, f, ease),
                Action::PickLayer(id) => self.pick_layer(id),
                Action::RowDrag(what) => self.tl.row_drag = Some(crate::reorder::RowDrag::new(what)),
                Action::RowMenu(key, cmd, at) => {
                    use crate::layers::{RowCmd, Target};
                    match (key, cmd) {
                        (RowKey::Lights, RowCmd::Hide | RowCmd::Show) => self.set_lights_layer(cmd == RowCmd::Show),
                        (RowKey::Lights, RowCmd::Lock | RowCmd::Unlock) => {
                            self.lights_locked = cmd == RowCmd::Lock;
                            if self.lights_locked {
                                self.light_sel = None;
                            }
                            self.lights_dirty = true;
                            self.model_dirty = true;
                            self.log.add("layer", format!("{} {key:?}", if self.lights_locked { "Locked" } else { "Unlocked" }));
                        }
                        (RowKey::Light(i), RowCmd::Hide | RowCmd::Show) => {
                            let mut lights = magic_prism::lights::from_settings(&self.settings);
                            if let Some(l) = lights.get_mut(i) {
                                l.visible = cmd == RowCmd::Show;
                                self.set_lights(&lights);
                            }
                        }
                        (RowKey::Layer(id), _) => self.row_command(Target::Layer(id), cmd, at),
                        (RowKey::Node(n), _) => {
                            let mut path = self.tl.cache.ancestors.get(&n).cloned().unwrap_or_default();
                            path.push(n);
                            self.row_command(Target::Node(path), cmd, at);
                        }
                        _ => {}
                    }
                }
                Action::Enter(n) => {
                    if let Some(s) = &self.scene {
                        self.editor.focus = self.tl.cache.ancestors.get(&n).cloned().unwrap_or_default();
                        self.editor.enter(&s.baker, n);
                        let what = if self.editor.editing.as_ref().is_some_and(|e| e.node == n) { "Editing the voxels of" } else { "Opened" };
                        self.log.add("edit", format!("{what} object {n} (double-click on the timeline)"));
                        self.model_dirty = true;
                    }
                }
                Action::CameraBack => self.camera_back_to_keys(),
                Action::CameraFollow(on) => {
                    self.tl.camera_follow = on;
                    if on && !self.camera_keys().is_empty() {
                        self.camera_back_to_keys();
                    }
                    self.log.add("camera", if on { "The view follows the camera keys again" } else { "Unlinked the view from the camera keys" });
                    self.say(if on { "The view follows the camera keys" } else { "Camera unlinked: move the view freely; renders still use the keys" });
                }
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
                Action::SelectCamera => {
                    self.tl.camera_selected = true;
                    self.light_sel = None;
                    self.editor.editing = None;
                    self.editor.select_only(None);
                    self.model_dirty = true;
                }
                Action::SelectLayer(id) if self.editor.locked_layers.contains(&id) => {
                    self.pick_layer(id);
                    self.say("This layer is locked: unlock it to select its objects (pasting still goes onto it)");
                }
                Action::SelectLayer(id) => {
                    // It's the current layer (where Paste goes), even when there's nothing on it.
                    self.pick_layer(id);
                    // A layer: all its objects (Shift/Ctrl adds them to the selection); clicked
                    // again while they're all selected, nothing.
                    let objects = self.tl.cache.layers.iter().find(|l| l.0 == id).map(|l| l.2.clone()).unwrap_or_default();
                    let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                    let current = self.editor.objects();
                    if !objects.is_empty() && self.editor.editing.is_none() && objects.iter().all(|o| current.contains(o)) {
                        self.tl.camera_selected = false;
                        if add {
                            for o in &objects {
                                self.editor.select_toggle(*o);
                            }
                        } else {
                            self.editor.select_only(None);
                        }
                        self.model_dirty = true;
                        continue;
                    }
                    self.tl.camera_selected = false;
                    self.editor.editing = None;
                    if !self.editor.focus.is_empty() || !add {
                        self.editor.focus = vec![];
                        self.editor.select_only(None);
                    }
                    for o in objects.into_iter().rev() {
                        self.editor.select_add(o);
                    }
                    self.model_dirty = true;
                }
                Action::Select(n) if self.scene.as_ref().is_some_and(|s| {
                    let top = self.tl.cache.ancestors.get(&n).and_then(|a| a.first().copied()).unwrap_or(n);
                    matches!(s.baker.file.nodes.get(&top), Some(Node::Transform { layer, .. }) if self.editor.locked_layers.contains(layer))
                }) => {
                    self.say("That object's layer is locked: unlock it (the lock on its layer row) to select it");
                }
                Action::Select(n) => {
                    self.tl.camera_selected = false;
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
                        // Shift: everything from the last one clicked to this one, in the
                        // timeline's order.
                        let sibs = self.scene.as_ref().map(|s| crate::objects::children_at(&s.baker.file, &self.editor.focus)).unwrap_or_default();
                        self.editor.select_range(&sibs, n);
                    } else {
                        self.editor.select_only(Some(n));
                    }
                    self.model_dirty = true;
                }
            }
        }
        if let Some(d) = dropped {
            self.drop_rows(d);
        }
    }

    /// Rows being dragged by their names (reorder.rs): follow the pointer, draw where they'd go,
    /// and on letting go return the drag to make. Esc cancels.
    fn row_drag_ui(&mut self, ui: &mut egui::Ui, rows: &[Row], body: Rect) -> Option<crate::reorder::RowDrag> {
        use crate::reorder::{At, Line, Plan};
        let mut d = self.tl.row_drag.take()?;
        let s = self.scene.as_ref()?;
        // The rows as lines: layers, objects (with their path and layer), and the rest.
        let mut layer = 0;
        let lines: Vec<Line> = rows
            .iter()
            .map(|r| match r.key {
                RowKey::Layer(id) => {
                    layer = id;
                    Line::Layer(id)
                }
                RowKey::Node(n) => {
                    let mut path = self.tl.cache.ancestors.get(&n).cloned().unwrap_or_default();
                    path.push(n);
                    Line::Object { path, layer }
                }
                _ => Line::Other,
            })
            .collect();
        let pitch = ROW + ui.spacing().item_spacing.y;
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let at = pointer.filter(|p| body.contains(*p) && !rows.is_empty()).and_then(|p| {
            let y = (p.y - body.top() + self.tl.scroll_y) / pitch;
            let (row, frac) = if y >= rows.len() as f32 { (rows.len() - 1, 1.0) } else { (y.max(0.0) as usize, y.max(0.0).fract()) };
            let depth = ((p.x - body.left() - 6.0) / 14.0).floor().max(0.0) as usize;
            crate::reorder::hover(&lines, &d.what, row, frac, depth)
        });
        d.update(&s.baker.file, &lines, at);
        let (released, down) = ui.input(|i| (i.pointer.primary_released(), i.pointer.primary_down()));
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return None;
        }
        if released || !down {
            return Some(d);
        }
        if let (Some(At::Gap { index, depth }), Plan::Objects(_) | Plan::Layers(_)) = (d.at, &d.plan) {
            let y = body.top() - self.tl.scroll_y + index as f32 * pitch - ui.spacing().item_spacing.y / 2.0;
            let x = body.left() + 6.0 + depth as f32 * 14.0 + if depth > 0 { 8.0 } else { 0.0 };
            crate::reorder::paint_line(&ui.painter_at(body.expand2(egui::vec2(0.0, 2.0))), x, body.left() + NAMES - 4.0, y);
        }
        if let Some(At::OnLayer(l)) = d.at.filter(|_| matches!(d.plan, Plan::Objects(_))) {
            if let Some(i) = rows.iter().position(|r| r.key == RowKey::Layer(l)) {
                let top = body.top() - self.tl.scroll_y + i as f32 * pitch;
                let r = Rect::from_min_size(Pos2::new(body.left(), top), egui::vec2(NAMES, ROW));
                ui.painter_at(body).rect_stroke(r.shrink(0.5), 2.0, Stroke::new(1.5, theme::LIVE), egui::StrokeKind::Inside);
            }
        }
        if let Some(p) = pointer {
            crate::reorder::paint_label(ui.ctx(), &d.label, p, matches!(d.plan, Plan::Refuse(_)));
        }
        self.tl.row_drag = Some(d);
        None
    }
}

/// Where frames go across the track: `span` frames from `start` fill it.
struct Geo {
    track: Rect,
    end: i32,
    width: f32,
    start: f32,
    span: f32,
    /// The last frame the playhead can stand on (one before the length `end`).
    last: i32,
}

impl Geo {
    fn x_of(&self, f: f32) -> f32 {
        self.track.left() + 12.0 + (self.track.width() - 24.0) * ((f - self.start) / self.span)
    }
    fn frame_at(&self, x: f32) -> i32 {
        (self.start + ((x - self.track.left() - 12.0) / (self.track.width() - 24.0)) * self.span).round().clamp(0.0, self.end as f32) as i32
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
        let sel = match row.key {
            RowKey::Node(n) => selected.contains(&n),
            // What + and − key when no object is selected (unless a layer was picked since).
            RowKey::Camera => crate::layers::camera_row_lit(selected.is_empty(), self.tl.camera_selected, self.tl.current_layer),
            RowKey::Layer(_) => false,
            RowKey::Voxels(n) => self.editor.editing.as_ref().is_some_and(|e| e.node == n),
            // Only the row clicked (a light, or one of its properties), not all of them.
            RowKey::Light(i) | RowKey::LightProp(i, _) => self.light_sel == Some(i) && self.tl.light_row.filter(|r| matches!(r, RowKey::Light(j) | RowKey::LightProp(j, _) if *j == i)).unwrap_or(RowKey::Light(i)) == row.key,
            RowKey::Lights => false,
        };
        if sel {
            p.rect_filled(rect, 0.0, theme::LIVE.gamma_multiply(0.18));
        } else if resp.hovered() {
            p.rect_filled(rect, 0.0, Color32::from_white_alpha(8));
        }
        if matches!(row.key, RowKey::Layer(id) if self.tl.current_layer == Some(id)) {
            crate::layers::paint_current(p, Rect::from_min_max(rect.min, Pos2::new(rect.left() + NAMES, rect.bottom())));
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
            let tip = match row.key {
                RowKey::Light(_) => "Show or hide this light (a hidden light lights nothing; its On row is what you key)",
                RowKey::Lights => "Show or hide the Lights layer",
                _ => "Show or hide this layer",
            };
            if ui.interact(r, ui.make_persistent_id("timeline").with(("eye", row.key)), Sense::click()).on_hover_text(tip).clicked() {
                match row.key {
                    RowKey::Layer(id) => actions.push(Action::Hide(id, !hidden)),
                    RowKey::Lights => actions.push(Action::LightsLayer(hidden)),
                    RowKey::Light(i) => actions.push(Action::LightVisible(i, hidden)),
                    _ => {}
                }
            }
            x += 20.0;
        }
        if let Some(locked) = row.locked {
            let r = Rect::from_center_size(Pos2::new(x + 7.0, cy), egui::vec2(16.0, ROW));
            p.text(r.center(), egui::Align2::CENTER_CENTER, if locked { icons::LOCK_SIMPLE } else { icons::LOCK_SIMPLE_OPEN }, egui::FontId::proportional(12.0), if locked { Color32::from_rgb(0xff, 0xb8, 0x3a) } else { theme::DIM.gamma_multiply(0.6) });
            let tip = if locked { "Locked: its objects can't be clicked or moved in the view. Click to unlock" } else { "Lock this layer so its objects can't be clicked or moved in the view (they still show and render)" };
            if ui.interact(r, ui.make_persistent_id("timeline").with(("lock", row.key)), Sense::click()).on_hover_text(tip).clicked() {
                actions.push(Action::Lock(row.key, !locked));
            }
            x += 18.0;
        } else if matches!(row.key, RowKey::Layer(_) | RowKey::Lights) {
            x += 18.0;
        }
        if row.key == RowKey::Camera {
            // Follow the camera keys, or let the view move freely while editing.
            let on = self.tl.camera_follow;
            let r = Rect::from_center_size(Pos2::new(x + 7.0, cy), egui::vec2(16.0, ROW));
            let col = if row.keys.is_empty() { theme::DIM.gamma_multiply(0.5) } else if on { theme::INK } else { Color32::from_rgb(0xff, 0xb8, 0x3a) };
            p.text(r.center(), egui::Align2::CENTER_CENTER, if on { icons::LINK_SIMPLE } else { icons::LINK_SIMPLE_BREAK }, egui::FontId::proportional(13.0), col);
            let tip = if on {
                "The view follows the camera keys as the frame changes. Click to unlink it and move the view freely while you edit (renders and exports still use the keys)"
            } else {
                "Unlinked: the view stays where you put it when the frame changes. Click to follow the camera keys again"
            };
            if ui.interact(r, ui.make_persistent_id("timeline").with("cam-follow"), Sense::click()).on_hover_text(tip).clicked() {
                actions.push(Action::CameraFollow(!on));
            }
            x += 20.0;
        }
        // A property row: a key button (filled when there's a key at this frame).
        if let RowKey::LightProp(i, pi) = row.key {
            let on = row.keys.contains(&time);
            let r = Rect::from_center_size(Pos2::new(x + 7.0, cy), egui::vec2(16.0, ROW));
            let d = 4.5;
            let c = r.center();
            let pts = vec![c + egui::vec2(0.0, -d), c + egui::vec2(d, 0.0), c + egui::vec2(0.0, d), c + egui::vec2(-d, 0.0)];
            if on {
                p.add(egui::Shape::convex_polygon(pts, Color32::from_rgb(0xff, 0xe0, 0x60), Stroke::NONE));
            } else {
                p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, if row.keys.is_empty() { theme::DIM } else { theme::INK })));
            }
            let tip = if on { "Remove this key" } else if row.keys.is_empty() { "Key this property here: from then on it animates, and changing it at another frame adds a key there" } else { "Key this property at this frame" };
            if ui.interact(r, ui.make_persistent_id("timeline").with(("lkey", i, pi)), Sense::click()).on_hover_text(tip).clicked() {
                actions.push(Action::LightKey(i, pi, !on));
            }
            x += 20.0;
        }
        let (glyph, colour) = match row.key {
            RowKey::Camera => (icons::CAMERA, theme::LIVE),
            RowKey::Lights => (icons::LIGHTBULB, theme::INK),
            RowKey::Light(i) => (magic_prism::lights::from_settings(&self.settings).get(i).map(|l| crate::panels::light_glyph(l.kind)).unwrap_or(icons::LIGHTBULB), theme::DIM),
            RowKey::LightProp(..) => ("", theme::DIM),
            RowKey::Layer(_) => (icons::STACK, theme::INK),
            RowKey::Node(_) => (if row.can_open { icons::FOLDER } else { icons::CUBE }, theme::DIM),
            RowKey::Voxels(_) => (icons::CUBE_FOCUS, theme::DIM),
        };
        p.text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, glyph, egui::FontId::proportional(12.0), colour);
        x += 18.0;
        // Previous-key and next-key arrows on the camera and object rows (keying is the + and −
        // on the bar above).
        let nav = matches!(row.key, RowKey::Camera) || (matches!(row.key, RowKey::Node(_) | RowKey::Voxels(_) | RowKey::LightProp(..)) && !row.keys.is_empty());
        // When the view has moved away from the camera keys, the camera row shows a button to go
        // back to them (+ keys the new view; changing frame drops it).
        let cam_off = row.key == RowKey::Camera && !row.keys.is_empty() && self.tl.camera_follow && self.camera_off_keys();
        let amber = Color32::from_rgb(0xff, 0xb8, 0x3a);
        let mut name_end = if nav { rect.left() + NAMES - 38.0 } else { rect.left() + NAMES - 4.0 };
        if cam_off {
            let r = Rect::from_center_size(Pos2::new(name_end - 8.0, cy), egui::vec2(16.0, ROW));
            p.text(r.center(), egui::Align2::CENTER_CENTER, icons::ARROW_COUNTER_CLOCKWISE, egui::FontId::proportional(12.0), amber);
            if ui.interact(r, ui.make_persistent_id("timeline").with("cam-back"), Sense::click()).on_hover_text("The view has moved since the camera keys: + keys it here, changing frame drops it. Click to go back to the keys now.").clicked() {
                actions.push(Action::CameraBack);
            }
            name_end -= 18.0;
        }
        if nav {
            let prev = row.keys.iter().rev().find(|&&f| f < time).copied();
            // (Not a key at the length: the playhead can't go there.)
            let next = row.keys.iter().find(|&&f| f > time && f <= geo.last).copied();
            let base = rect.left() + NAMES - 34.0;
            let items: [(&str, f32, Option<i32>, &str, u8); 2] = [(icons::CARET_LEFT, 0.0, prev, "Previous key", 0), (icons::CARET_RIGHT, 16.0, next, "Next key", 1)];
            for (glyph, dx, target, tip, which) in items {
                let r = Rect::from_center_size(Pos2::new(base + dx + 8.0, cy), egui::vec2(16.0, ROW));
                let col = if target.is_some() { theme::INK } else { theme::DIM.gamma_multiply(0.5) };
                p.text(r.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(12.0), col);
                let r = ui.interact(r, ui.make_persistent_id("timeline").with(("nav", row.key, which)), Sense::click());
                if let Some(f) = target {
                    if r.on_hover_text(tip).clicked() {
                        actions.push(Action::Seek(f));
                    }
                }
            }
        }
        let name_clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(name_end, rect.bottom()));
        let label = row.name.clone();
        let name_colour = if matches!(row.key, RowKey::Layer(_) | RowKey::Camera | RowKey::Lights) { theme::INK } else { theme::INK.gamma_multiply(0.85) };
        ui.painter_at(name_clip).text(Pos2::new(x, cy), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), name_colour);
        p.line_segment([Pos2::new(rect.left() + NAMES, rect.top()), Pos2::new(rect.left() + NAMES, rect.bottom())], Stroke::new(1.0, theme::RULE));
        // Track side: ticks for what's inside, diamonds for the row's own keys.
        let tp = ui.painter_at(Rect::from_min_max(Pos2::new(track.left(), rect.top()), rect.right_bottom()));
        for f in &row.summary {
            let x = x_of(*f as f32);
            tp.line_segment([Pos2::new(x, cy - 4.0), Pos2::new(x, cy + 4.0)], Stroke::new(1.5, theme::DIM));
        }
        let dense = row.keys.len() as f32 * 9.0 > track.width() * geo.span / geo.end as f32;
        let mut hit_key = None;
        let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
        let shift = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        let dragging = self.tl.key_drag.map(|d| d.1);
        // Keys whose ease isn't the row's default get a tiny drawing of the curve after them.
        let default_ease = if row.key == RowKey::Camera { "smooth" } else { "linear" };
        let eases: Vec<Option<String>> = if dense || matches!(row.key, RowKey::Voxels(_) | RowKey::LightProp(_, 0)) { vec![] } else { row.keys.iter().map(|&f| self.key_ease(row.key, f).filter(|e| e != default_ease)).collect() };
        for (i, f) in row.keys.iter().enumerate() {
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
                if matches!(row.key, RowKey::Voxels(_) | RowKey::LightProp(_, 0)) {
                    // Voxel keys are squares: the voxels hold from this frame to the next key.
                    let r = Rect::from_center_size(c, egui::vec2(d * 1.8, d * 1.8));
                    tp.rect(r, 1.0, col, Stroke::new(1.0, Color32::from_black_alpha(160)), egui::StrokeKind::Inside);
                } else {
                    tp.add(egui::Shape::convex_polygon(vec![c + egui::vec2(0.0, -d), c + egui::vec2(d, 0.0), c + egui::vec2(0.0, d), c + egui::vec2(-d, 0.0)], col, Stroke::new(1.0, Color32::from_black_alpha(160))));
                }
            }
            if let Some(Some(e)) = eases.get(i) {
                let next = row.keys.get(i + 1).map(|n| x_of(*n as f32)).unwrap_or(f32::MAX);
                if next - c.x > 26.0 {
                    let (x0, w, h) = (c.x + 8.0, 12.0, 7.0);
                    let pts: Vec<Pos2> = (0..=8).map(|k| {
                        let t = k as f64 / 8.0;
                        Pos2::new(x0 + w * t as f32, cy + h / 2.0 - h * magic_prism::scene::ease(e, t) as f32)
                    }).collect();
                    tp.add(egui::Shape::line(pts, Stroke::new(1.2, col.gamma_multiply(0.8))));
                }
            }
            if pointer.is_some_and(|h| (h.x - c.x).abs() < 5.0 && h.x > track.left()) {
                hit_key = Some(*f);
            }
        }
        if let (Some(f), None) = (hit_key, dragging) {
            let ease = match self.key_ease(row.key, f) {
                Some(e) => format!(", {} to the next", ease_label(&e).to_lowercase()),
                None => String::new(),
            };
            resp.clone().on_hover_text(format!("Key at frame {f}{ease}: drag to move, Shift/Ctrl + click to select more, right-click to change the ease, Delete to remove"));
        }
        // Right-click a key: how it moves to the next key (for every selected key). Anywhere
        // else on a row: the row's menu (layers.rs), the row picked or selected first.
        let menu_id = ui.make_persistent_id("timeline").with(("ease-menu", row.key));
        let row_menu = self.menu_row(row, selected);
        if resp.secondary_clicked() {
            if let Some(f) = hit_key.filter(|_| !matches!(row.key, RowKey::Voxels(_) | RowKey::LightProp(_, 0))) {
                if !self.tl.keys.contains(&(row.key, f)) {
                    actions.push(Action::KeyPick(row.key, f, false));
                }
                ui.ctx().data_mut(|d| d.insert_temp(menu_id, f));
            } else {
                ui.ctx().data_mut(|d| d.remove::<i32>(menu_id));
                match row.key {
                    // (Not on a locked layer: it can't be selected; its menu acts on it alone.)
                    RowKey::Node(n) if !selected.contains(&n) && matches!(row_menu, Some(crate::layers::MenuRow::Object { locked: false, .. })) => actions.push(Action::Select(n)),
                    RowKey::Layer(id) => actions.push(Action::PickLayer(id)),
                    _ => {}
                }
            }
        }
        let name_at = Pos2::new(rect.left() + 40.0, rect.top());
        if ui.ctx().data(|d| d.get_temp::<i32>(menu_id)).is_none() {
            if let Some(m) = row_menu {
                resp.context_menu(|ui| {
                    if let Some(c) = crate::layers::menu_ui(ui, &crate::layers::menu(m)) {
                        actions.push(Action::RowMenu(row.key, c, name_at));
                    }
                });
            }
        }
        if let Some(f) = ui.ctx().data(|d| d.get_temp::<i32>(menu_id)) {
            resp.context_menu(|ui| {
                let now = self.key_ease(row.key, f).unwrap_or_default();
                ui.label(egui::RichText::new("Move to the next key").color(theme::DIM).size(11.0));
                for (name, label) in magic_prism::scene::EASES {
                    if ui.selectable_label(now == name, label).clicked() {
                        actions.push(Action::Ease(row.key, f, name));
                        ui.close();
                    }
                }
            });
        }
        let pos = resp.interact_pointer_pos();
        let on_track = pos.is_some_and(|p| p.x > track.left());
        // A drag starts once the pointer has moved a little: look for a key where it was pressed.
        let pressed_key = ui.input(|i| i.pointer.press_origin()).and_then(|o| {
            row.keys.iter().copied().find(|f| (x_of(*f as f32) - o.x).abs() < 6.0 && o.x > track.left())
        });
        // Dragging a layer's or an object's name moves its row up or down (reorder.rs); keys and
        // scrubbing are on the track only.
        let from_names = ui.input(|i| i.pointer.press_origin()).is_some_and(|o| o.x <= track.left());
        if resp.drag_started() && from_names {
            match row.key {
                RowKey::Layer(id) => actions.push(Action::RowDrag(crate::reorder::Dragged::Layer(id))),
                RowKey::Node(n) if matches!(row_menu, Some(crate::layers::MenuRow::Object { locked: false, .. })) => {
                    // The selection, when this row is in it; else this row alone.
                    let nodes = if selected.contains(&n) { self.editor.objects() } else { vec![n] };
                    let from = self.tl.cache.ancestors.get(&n).cloned().unwrap_or_default();
                    actions.push(Action::RowDrag(crate::reorder::Dragged::Objects { nodes, from }));
                }
                _ => {}
            }
        }
        if resp.drag_started() && on_track && !from_names {
            match pressed_key {
                Some(f) => actions.push(Action::KeyGrab(row.key, f, pos.unwrap().x, shift)),
                None => actions.push(Action::Seek(frame_at(pos.unwrap().x))),
            }
        } else if resp.dragged() && on_track && !from_names {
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
                match row.key {
                    RowKey::Node(n) => actions.push(Action::Select(n)),
                    RowKey::Camera => actions.push(Action::SelectCamera),
                    RowKey::Layer(id) => actions.push(Action::SelectLayer(id)),
                    RowKey::Voxels(n) => actions.push(Action::Select(n)),
                    RowKey::Light(i) | RowKey::LightProp(i, _) => actions.push(Action::SelectLight(i, row.key)),
                    RowKey::Lights => {}
                }
                // Double-click an object's name: go into it (edit a model, open a group).
                if resp.double_clicked() && p.x <= track.left() {
                    if let RowKey::Node(n) | RowKey::Voxels(n) = row.key {
                        actions.push(Action::Enter(n));
                    }
                }
            }
        }
    }
}

impl MirrorApp {
    /// What a row's right-click menu holds (layers.rs); None: no menu (the Camera, voxel and
    /// light property rows).
    fn menu_row(&self, row: &Row, selected: &HashSet<i32>) -> Option<crate::layers::MenuRow> {
        use crate::layers::MenuRow;
        let can_paste = self.clips.objects.is_some();
        let file = &self.scene.as_ref()?.baker.file;
        let hidden = row.hidden.unwrap_or(false);
        match row.key {
            RowKey::Node(n) => {
                let top = self.tl.cache.ancestors.get(&n).and_then(|a| a.first().copied()).unwrap_or(n);
                let locked = crate::layers::layer_of(file, top).is_some_and(|l| self.editor.locked_layers.contains(&l));
                // (A row outside the selection is selected by its right-click: the next frame's
                // menu has its own answer.)
                let [can_up, can_down] = if selected.contains(&n) { self.tl.move_cache.can() } else { [true, true] };
                Some(MenuRow::Object { hidden: crate::objects::is_hidden(file, n), locked, can_paste, can_up, can_down })
            }
            RowKey::Layer(id) => {
                let layers = &self.tl.cache.layers;
                let (can_up, can_down) = (layers.first().is_some_and(|l| l.0 != id), layers.last().is_some_and(|l| l.0 != id));
                Some(MenuRow::Layer { hidden, locked: row.locked.unwrap_or(false), has_objects: row.can_open, selection: !selected.is_empty(), can_paste, can_up, can_down })
            }
            RowKey::Lights => Some(MenuRow::Lights { hidden, locked: row.locked.unwrap_or(false) }),
            RowKey::Light(_) => Some(MenuRow::Light { hidden }),
            _ => None,
        }
    }
}

enum Action {
    Toggle(RowKey),
    Hide(i32, bool),
    Seek(i32),
    Select(i32),
    /// Double-click on an object's name: edit its voxels, or open it if it's a group.
    Enter(i32),
    /// The Camera row: the bar's + and − then key the camera.
    SelectCamera,
    /// A layer row: select all its objects.
    SelectLayer(i32),
    CameraBack,
    /// Turn following the camera keys on or off.
    CameraFollow(bool),
    /// Select a key (adding to the selection with Shift/Ctrl).
    KeyPick(RowKey, i32, bool),
    KeysClear,
    /// Start dragging keys from this one (x where the drag started).
    KeyGrab(RowKey, i32, f32, bool),
    KeyDrag(i32),
    KeyDrop,
    /// Set the ease of the selected keys (and this one, the key right-clicked).
    Ease(RowKey, i32, &'static str),
    /// The Lights layer's eye (on or off).
    LightsLayer(bool),
    /// A light's eye: shown or hidden.
    LightVisible(usize, bool),
    /// Select a light from its row or one of its property rows.
    SelectLight(usize, RowKey),
    /// Lock or unlock a layer or the Lights layer.
    Lock(RowKey, bool),
    /// Add (true) or remove a light property's key at this frame.
    LightKey(usize, u8, bool),
    /// A layer row right-clicked: it becomes the current layer.
    PickLayer(i32),
    /// A command from a row's right-click menu (where the row's name is, for Rename).
    RowMenu(RowKey, crate::layers::RowCmd, Pos2),
    /// A row's name dragged: start moving it up or down (reorder.rs).
    RowDrag(crate::reorder::Dragged),
}

fn ease_label(name: &str) -> &'static str {
    magic_prism::scene::EASES.iter().find(|e| e.0 == name).map(|e| e.1).unwrap_or("Linear")
}

impl MirrorApp {
    /// Change object keys with one undo step.
    pub(crate) fn edit_keys(&mut self, f: impl FnOnce(&mut VoxFile, i32)) {
        let time = self.time;
        self.log.detail("key", format!("Key edit at frame {time}"));
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        f(&mut s.baker.file, time);
        self.editor.commit_graph(snap, &s.baker.file);
        self.graph_changed(false);
    }

    /// Renaming a layer or an object: a small field over its row's name. Enter (or a click
    /// elsewhere) renames (one undo step), Esc cancels. Called by the timeline and the
    /// Outliner; drawn once a pass.
    pub fn rename_window(&mut self, ctx: &egui::Context) {
        let pass = ctx.cumulative_pass_nr();
        if self.tl.rename.is_none() || self.tl.rename_pass == pass {
            return;
        }
        self.tl.rename_pass = pass;
        let Some((id, mut name, focus, at)) = self.tl.rename.take() else { return };
        let mut done = None;
        let area = egui::Area::new(egui::Id::unique("layer-rename")).fixed_pos(at).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(170.0).margin(egui::vec2(6.0, 3.0)));
                if focus {
                    r.request_focus();
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = Some(false);
                } else if r.lost_focus() {
                    done = Some(true);
                }
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed()) && !area.response.rect.contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default());
        if outside && done.is_none() {
            done = Some(true);
        }
        match done {
            Some(true) => {
                self.commit_rename(id, &name);
            }
            Some(false) => {}
            None => self.tl.rename = Some((id, name, false, at)),
        }
    }

    /// How a key moves to the next: camera keys default to "smooth", object keys to "linear".
    /// None for voxel keys (they hold) and missing keys.
    fn key_ease(&self, row: RowKey, f: i32) -> Option<String> {
        match row {
            RowKey::Camera => self.camera_keys().iter().find(|k| k["frame"].as_f64() == Some(f as f64)).map(|k| k["ease"].as_str().unwrap_or("smooth").to_string()),
            RowKey::Node(n) => crate::objects::key_ease(&self.scene.as_ref()?.baker.file, n, f),
            RowKey::LightProp(i, pi) => {
                let lights = magic_prism::lights::from_settings(&self.settings);
                let k = lights.get(i)?.keys.get(magic_prism::lights::PROPS[pi as usize].0)?.iter().find(|k| k.frame == f)?.clone();
                Some(k.ease.unwrap_or_else(|| "linear".into()))
            }
            _ => None,
        }
    }

    /// Set the ease of the selected keys plus `(row, f)` (one undo step for objects, one for
    /// the camera).
    pub fn set_ease(&mut self, row: RowKey, f: i32, ease: &str) {
        let mut keys: Vec<(RowKey, i32)> = self.tl.keys.iter().copied().collect();
        if !keys.contains(&(row, f)) {
            keys.push((row, f));
        }
        let undo_len = self.editor.undo_len();
        let cam: Vec<i32> = keys.iter().filter(|k| k.0 == RowKey::Camera).map(|k| k.1).collect();
        if !cam.is_empty() {
            let mut ck = self.camera_keys();
            for k in ck.iter_mut() {
                if k["frame"].as_f64().is_some_and(|f| cam.contains(&(f as i32))) {
                    k["ease"] = serde_json::json!(ease);
                }
            }
            self.set_camera_keys(ck);
        }
        let obj: Vec<(i32, i32)> = keys.iter().filter_map(|k| if let RowKey::Node(n) = k.0 { Some((n, k.1)) } else { None }).collect();
        if !obj.is_empty() {
            self.edit_keys(|file, _| {
                for (n, f) in &obj {
                    crate::objects::set_key_ease(file, *n, *f, ease);
                }
            });
        }
        let lk: Vec<(usize, u8, i32)> = keys.iter().filter_map(|k| if let RowKey::LightProp(i, p) = k.0 { Some((i, p, k.1)) } else { None }).collect();
        if !lk.is_empty() {
            self.edit_light_keys(|l, p, f| {
                if let Some(k) = l.keys.get_mut(p).and_then(|ks| ks.iter_mut().find(|k| k.frame == f)) {
                    k.ease = (ease != "linear").then(|| ease.to_string());
                }
            }, &lk);
        }
        // Camera and object keys change in one undo step.
        self.editor.join_since(undo_len);
        self.editor.name(format!("Set key ease to {}", ease_label(ease).to_lowercase()));
        let n = cam.len() + obj.len() + lk.len();
        self.log.add("key", format!("Set the ease of {n} key{} to {ease} ({})", if n == 1 { "" } else { "s" }, keys.iter().map(|(r, f)| format!("{r:?}@{f}")).collect::<Vec<_>>().join(", ")));
        self.say(format!("{} for {n} key{}", ease_label(ease), if n == 1 { "" } else { "s" }));
    }

    /// Change some light property keys (light, property index, frame) in one go.
    fn edit_light_keys(&mut self, mut f: impl FnMut(&mut magic_prism::lights::Light, &str, i32), keys: &[(usize, u8, i32)]) {
        let mut lights = magic_prism::lights::from_settings(&self.settings);
        for &(i, pi, fr) in keys {
            if let Some(l) = lights.get_mut(i) {
                f(l, magic_prism::lights::PROPS[pi as usize].0, fr);
            }
        }
        self.set_lights(&lights);
    }

    /// Delete the selected keys (objects and camera).
    pub fn delete_selected_keys(&mut self) {
        let undo_len = self.editor.undo_len();
        let keys: Vec<(RowKey, i32)> = self.tl.keys.drain().collect();
        let cam: Vec<i32> = keys.iter().filter(|k| k.0 == RowKey::Camera).map(|k| k.1).collect();
        if !cam.is_empty() {
            let mut ck = self.camera_keys();
            ck.retain(|k| !k["frame"].as_f64().is_some_and(|f| cam.contains(&(f as i32))));
            self.set_camera_keys(ck);
        }
        let obj: Vec<(i32, i32)> = keys.iter().filter_map(|k| if let RowKey::Node(n) = k.0 { Some((n, k.1)) } else { None }).collect();
        let vox: Vec<(i32, i32)> = keys.iter().filter_map(|k| if let RowKey::Voxels(n) = k.0 { Some((n, k.1)) } else { None }).collect();
        if !obj.is_empty() || !vox.is_empty() {
            self.edit_keys(|file, _| {
                for (n, f) in &obj {
                    crate::objects::delete_key(file, *n, *f);
                }
                for (n, f) in &vox {
                    crate::objects::delete_voxel_key(file, *n, *f);
                }
            });
        }
        let lk: Vec<(usize, u8, i32)> = keys.iter().filter_map(|k| if let RowKey::LightProp(i, p) = k.0 { Some((i, p, k.1)) } else { None }).collect();
        if !lk.is_empty() {
            self.edit_light_keys(|l, p, f| l.remove_key(p, f), &lk);
        }
        self.editor.join_since(undo_len);
        self.editor.name(format!("Delete {} key{}", keys.len(), if keys.len() == 1 { "" } else { "s" }));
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
                RowKey::LightProp(i, pi) => magic_prism::lights::from_settings(&self.settings).get(*i).and_then(|l| l.keys.get(magic_prism::lights::PROPS[*pi as usize].0)?.iter().find(|k| k.frame == *f).cloned()).map(KeyValue::LightProp),
                _ => None,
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
        let undo_len = self.editor.undo_len();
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
        // Light property keys go back onto their own rows (or the selected light's same
        // property, when they came from one light).
        let light_rows: HashSet<usize> = clip.iter().filter_map(|c| if let RowKey::LightProp(i, _) = c.0 { Some(i) } else { None }).collect();
        let to_light = if light_rows.len() == 1 { self.light_sel } else { None };
        // From one property onto the property row selected (when its values fit), else the same
        // property of the selected light.
        let props_copied: HashSet<u8> = clip.iter().filter_map(|c| if let RowKey::LightProp(_, p) = c.0 { Some(p) } else { None }).collect();
        let to_prop = match self.tl.light_row {
            Some(RowKey::LightProp(i, p)) if props_copied.len() == 1 && Some(i) == self.light_sel => Some(p),
            _ => None,
        };
        let mut lights = magic_prism::lights::from_settings(&self.settings);
        let mut light_pasted = false;
        for (row, off, v) in &clip {
            let (RowKey::LightProp(i, pi), KeyValue::LightProp(k)) = (row, v) else { continue };
            let i = to_light.unwrap_or(*i);
            let pi = &to_prop.filter(|p| magic_prism::lights::Light::default().get(magic_prism::lights::PROPS[*p as usize].0).len() == k.value.len()).unwrap_or(*pi);
            if let Some(l) = lights.get_mut(i) {
                let prop = magic_prism::lights::PROPS[*pi as usize].0;
                l.put_key(prop, t + off, k.value.clone());
                if let Some(nk) = l.keys.get_mut(prop).and_then(|ks| ks.iter_mut().find(|x| x.frame == t + off)) {
                    nk.ease = k.ease.clone();
                }
                pasted.insert((RowKey::LightProp(i, *pi), t + off));
                light_pasted = true;
            }
        }
        if light_pasted {
            self.set_lights(&lights);
        }
        self.editor.join_since(undo_len);
        self.editor.name(format!("Paste {} key{}", pasted.len(), if pasted.len() == 1 { "" } else { "s" }));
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
        let undo_len = self.editor.undo_len();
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
        let mut by_shape: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
        for k in &keys {
            match k.0 {
                RowKey::Node(n) => by_node.entry(n).or_default().push((k.1, k.1 + delta)),
                RowKey::Voxels(n) => by_shape.entry(n).or_default().push((k.1, k.1 + delta)),
                _ => {}
            }
        }
        if !by_node.is_empty() || !by_shape.is_empty() {
            self.edit_keys(|file, _| {
                for (n, moves) in &by_node {
                    crate::objects::retime_keys(file, *n, moves);
                }
                for (n, moves) in &by_shape {
                    crate::objects::retime_voxel_keys(file, *n, moves);
                }
            });
        }
        let lk: Vec<(usize, u8, i32)> = keys.iter().filter_map(|k| if let RowKey::LightProp(i, p) = k.0 { Some((i, p, k.1)) } else { None }).collect();
        if !lk.is_empty() {
            let mut lights = magic_prism::lights::from_settings(&self.settings);
            // Take the moving keys out first, then put them back moved (so they can pass each other).
            let mut lifted = vec![];
            for &(i, pi, f) in &lk {
                let prop = magic_prism::lights::PROPS[pi as usize].0;
                if let Some(ks) = lights.get_mut(i).and_then(|l| l.keys.get_mut(prop)) {
                    if let Some(pos) = ks.iter().position(|k| k.frame == f) {
                        lifted.push((i, prop, ks.remove(pos)));
                    }
                }
            }
            for (i, prop, mut k) in lifted {
                k.frame += delta;
                let ks = lights[i].keys.entry(prop.to_string()).or_default();
                ks.retain(|x| x.frame != k.frame);
                ks.push(k);
                ks.sort_by_key(|x| x.frame);
            }
            self.set_lights(&lights);
        }
        self.editor.join_since(undo_len);
        self.editor.name(format!("Move {} key{}", keys.len(), if keys.len() == 1 { "" } else { "s" }));
        self.tl.keys = keys.into_iter().map(|(r, f)| (r, f + delta)).collect();
    }
}
