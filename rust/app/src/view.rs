//! The viewport. Model view: MagicaVoxel's world view (click selects, double-click goes in,
//! Esc goes out) and voxel editing with the brush. Render view: the path tracer through the
//! camera's frame; only the camera moves there, apart from click to focus and Alt + click to take a colour. Both: right-drag rotates, middle-drag or
//! Shift + right-drag pans, the wheel zooms.

use crate::app::{MirrorApp, View};
use crate::camera;
use crate::edit;
use crate::theme;
use eframe::egui::{self, Color32, PointerButton, Pos2, Rect, Sense, Stroke};
use magic_prism::scene::transform_voxel;
use magic_prism::settings::{self, Camera};

/// The camera as the shaders see it, for rays from the mouse and drawing outlines.
pub(crate) struct Lens {
    pub(crate) cam: Camera,
    pub(crate) rect: Rect,
}

/// How far back an orthographic screen ray starts, in voxels.
const ORTHO_BACK: f64 = 65536.0;

impl Lens {
    fn ndc(&self, p: Pos2) -> (f64, f64, f64) {
        let x = ((p.x - self.rect.left()) / self.rect.width()) as f64 * 2.0 - 1.0;
        let y = 1.0 - ((p.y - self.rect.top()) / self.rect.height()) as f64 * 2.0;
        (x, y, (self.rect.width() / self.rect.height()) as f64)
    }

    /// World ray under a screen point (same as previewRay in the Model view shader).
    pub(crate) fn ray(&self, p: Pos2) -> ([f64; 3], [f64; 3]) {
        let (x, y, aspect) = self.ndc(p);
        let c = &self.cam;
        if c.panorama {
            // As the path tracer's cameraRay: x is all the way round, y from straight down to up.
            let c = c.traced();
            let ((sx, cx), (sy, cy)) = ((x * std::f64::consts::PI).sin_cos(), (y * std::f64::consts::FRAC_PI_2).sin_cos());
            return (c.position, camera::clean([0, 1, 2].map(|i| (c.forward[i] * cx + c.right[i] * sx) * cy + c.up[i] * sy)));
        }
        let k = c.scale;
        let side = |i: usize| c.right[i] * x * k * aspect + c.up[i] * y * k;
        if c.orthographic {
            // The eye is a plane and nothing is behind it: start well back, so a short orbit
            // distance never puts the near part of the scene behind the ray's start (as in the
            // Model view shader).
            let f = camera::clean(c.forward);
            ([0, 1, 2].map(|i| c.position[i] + side(i) - f[i] * ORTHO_BACK), f)
        } else {
            let d = [0, 1, 2].map(|i| c.forward[i] + side(i));
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            (c.position, camera::clean(d.map(|v| v / l)))
        }
    }

    pub(crate) fn project(&self, w: [f64; 3]) -> Option<Pos2> {
        let c = &self.cam;
        let d = [0, 1, 2].map(|i| w[i] - c.position[i]);
        let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        if c.panorama {
            let c = c.traced();
            let (f, r, u) = (dot(c.forward), dot(c.right), dot(c.up));
            let (x, y) = (r.atan2(f) / std::f64::consts::PI, u.atan2(f.hypot(r)) / std::f64::consts::FRAC_PI_2);
            return Some(Pos2::new(self.rect.left() + ((x + 1.0) / 2.0) as f32 * self.rect.width(), self.rect.top() + ((1.0 - y) / 2.0) as f32 * self.rect.height()));
        }
        let aspect = (self.rect.width() / self.rect.height()) as f64;
        let (x, y) = if c.orthographic {
            (dot(c.right) / (c.scale * aspect), dot(c.up) / c.scale)
        } else {
            let z = dot(c.forward);
            if z < 0.05 {
                return None;
            }
            (dot(c.right) / (z * c.scale * aspect), dot(c.up) / (z * c.scale))
        };
        Some(Pos2::new(self.rect.left() + ((x + 1.0) / 2.0) as f32 * self.rect.width(), self.rect.top() + ((1.0 - y) / 2.0) as f32 * self.rect.height()))
    }

    /// Outline a world box [lo, hi + 1).
    fn cube(&self, painter: &egui::Painter, lo: [f64; 3], hi: [f64; 3], stroke: Stroke) {
        let c = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
        for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
            if let (Some(p), Some(q)) = (self.project(c(a)), self.project(c(b))) {
                painter.line_segment([p, q], stroke);
            }
        }
    }

    fn cells(&self, painter: &egui::Painter, lo: [i32; 3], hi: [i32; 3], stroke: Stroke) {
        self.cube(painter, lo.map(|v| v as f64), hi.map(|v| v as f64 + 1.0), stroke);
    }

    /// An object's box when it isn't selected (Frame): a thin light line over a soft dark one,
    /// so it reads on dark and white voxels and over the ground grid. Boxes off screen or only a
    /// few pixels across are skipped.
    fn faint_cells(&self, painter: &egui::Painter, lo: [i32; 3], hi: [i32; 3]) {
        let (a, b) = (lo.map(|v| v as f64), hi.map(|v| v as f64 + 1.0));
        let pts: Vec<Pos2> = (0..8).filter_map(|i| self.project([if i & 1 == 0 { a[0] } else { b[0] }, if i & 2 == 0 { a[1] } else { b[1] }, if i & 4 == 0 { a[2] } else { b[2] }])).collect();
        let Some(r) = (!pts.is_empty()).then(|| Rect::from_points(&pts)) else { return };
        if !r.intersects(self.rect) || r.width().max(r.height()) < 4.0 {
            return;
        }
        self.cube(painter, a, b, Stroke::new(2.5, Color32::from_black_alpha(70)));
        self.cube(painter, a, b, Stroke::new(1.0, Color32::from_white_alpha(90)));
    }

    /// The editing cursor: a red outline on one face (four world corners, in order), over a thin
    /// dark edge so it shows on any voxel colour.
    fn face_mark(&self, painter: &egui::Painter, quad: [[f64; 3]; 4]) {
        let pts: Option<Vec<Pos2>> = quad.iter().map(|c| self.project(*c)).collect();
        let Some(pts) = pts else { return };
        let [r, g, b] = crate::cursor::RED;
        painter.add(egui::Shape::closed_line(pts.clone(), Stroke::new(3.5, Color32::from_black_alpha(150))));
        painter.add(egui::Shape::closed_line(pts, Stroke::new(1.75, Color32::from_rgb(r, g, b))));
    }
}

/// The shortest a move handle is on screen, in points.
const ARROW_MIN: f32 = 28.0;
/// How opaque the selected object's axes are when not hovered or dragged: they run through the
/// middle of the model, over its voxels, so the voxels behind them stay readable.
const AXIS_ALPHA: f32 = 0.7;
const AXIS_COLOURS: [Color32; 3] = [Color32::from_rgb(0xe8, 0x4a, 0x4a), Color32::from_rgb(0x5c, 0xc8, 0x5c), Color32::from_rgb(0x4a, 0x84, 0xf0)];

/// One move handle: the selected object's X, Y or Z axis through its centre. Its world axis (what
/// dragging it moves along), where it starts and ends on screen (the end is the plus side), screen points per voxel along that world axis, and
/// which of the object's own axes it is (its colour).
struct Arrow {
    axis: usize,
    from: Pos2,
    to: Pos2,
    per_voxel: egui::Vec2,
    colour: usize,
}

impl Arrow {
    fn near(&self, p: Pos2) -> bool {
        let (a, b) = (self.from, self.to + (self.to - self.from).normalized() * 16.0);
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0);
        // Generous, so a grab near the arrow takes the arrow rather than the object behind it.
        (a + ab * t).distance(p) < 14.0
    }
}

/// The camera gizmo (see `cam_gizmo`): the target, its place on screen, each axis arrow's
/// screen vector per voxel (None when it points at the viewer), and each ring as screen points.
struct CamGizmo {
    target: [f64; 3],
    centre: Pos2,
    arrows: [Option<egui::Vec2>; 3],
    rings: [Vec<Pos2>; 3],
}

/// The rotate rings (see `rings`): where they turn about, the model's axes in the world, +1 or
/// -1 for a mirrored model, and each ring as screen points.
struct Rings {
    centre: [f64; 3],
    axes: [[f64; 3]; 3],
    sign: f64,
    pts: [Vec<Pos2>; 3],
}

/// How far a point is from an arrow (to pick the nearest of two that overlap).
fn seg_dist(a: &Arrow, p: Pos2) -> f32 {
    let ab = a.to - a.from;
    let t = ((p - a.from).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a.from + ab * t).distance(p)
}

/// The move handles for a selected box (first corner and three sides, see `selected_frame`):
/// its X, Y and Z axes through its centre (world::centre_axes), each at least ARROW_MIN long on
/// screen (centred) so a small object's can still be grabbed. Axes pointing almost straight at
/// the camera are left out.
fn handles(lens: &Lens, (o, axes): ([f64; 3], [[f64; 3]; 3])) -> Vec<Arrow> {
    let lines = crate::world::centre_axes(o, axes);
    let centre = [0, 1, 2].map(|j| (lines[0].0[j] + lines[0].1[j]) / 2.0);
    let Some(mid) = lens.project(centre) else { return vec![] };
    let all: Vec<Arrow> = (0..3)
        .filter_map(|colour| {
            let axis = crate::world::world_axis(axes[colour]);
            let (from, to) = (lens.project(lines[colour].0)?, lens.project(lines[colour].1)?);
            let mut e = centre;
            e[axis] += 1.0;
            let v = lens.project(e)? - mid;
            let along = to - from;
            let (from, to) = if along.length() < ARROW_MIN { (mid - along.normalized() * ARROW_MIN / 2.0, mid + along.normalized() * ARROW_MIN / 2.0) } else { (from, to) };
            (v.length() > 1e-4 && along.length() > 1e-4).then_some(Arrow { axis, from, to, per_voxel: v, colour })
        })
        .collect();
    let longest = all.iter().map(|a| a.per_voxel.length()).fold(0.0, f32::max);
    all.into_iter().filter(|a| a.per_voxel.length() > 0.2 * longest).collect()
}

/// The move handle a press at `p` takes: the nearest of those it is near, if any.
fn grab(arrows: Vec<Arrow>, p: Pos2) -> Option<Arrow> {
    arrows.into_iter().filter(|a| a.near(p)).min_by(|a, b| seg_dist(a, p).total_cmp(&seg_dist(b, p)))
}

/// A selection rectangle being dragged out on screen: where it started, and what was selected
/// then (Shift adds to that, Ctrl takes away from it).
pub struct Marquee {
    start: Pos2,
    voxels: std::collections::HashSet<[i32; 3]>,
    objects: Vec<i32>,
}

/// Where a selection rectangle being dragged ends: the same point for drawing it and for what
/// it takes when let go.
fn marquee_end(response: &egui::Response) -> Option<Pos2> {
    response.interact_pointer_pos().or(response.hover_pos())
}

/// Whether a ray passes through a world box [lo, hi].
fn ray_hits_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for i in 0..3 {
        if d[i].abs() < 1e-12 {
            if o[i] < lo[i] || o[i] > hi[i] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[i] - o[i]) / d[i], (hi[i] - o[i]) / d[i]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    t0 <= t1
}

/// Where a ray meets the horizontal plane at height z.
fn plane_hit(o: [f64; 3], d: [f64; 3], z: f64) -> Option<[f64; 2]> {
    if d[2].abs() < 1e-6 {
        return None;
    }
    let t = (z - o[2]) / d[2];
    (t > 0.0).then(|| [o[0] + d[0] * t, o[1] + d[1] * t])
}

/// Where the primary button went down in this frame's events, if it did (the last time, if more
/// than once). The press carries its own position, so this is right even when the pointer was
/// never seen moving there first (a tablet, a touch, a click sent by another program) and when
/// it has already moved on or gone by the time the frame is drawn.
pub fn press_in(events: &[egui::Event]) -> Option<Pos2> {
    events.iter().rev().find_map(|e| match e {
        egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => Some(*pos),
        _ => None,
    })
}

/// The remembered press after a frame's events: a new press replaces it, and it is forgotten
/// once the button is up and its release has been seen (`held`: still down, or let go in this
/// very frame, which is the frame the click is reported in).
fn press_kept(before: Option<Pos2>, press: Option<Pos2>, held: bool) -> Option<Pos2> {
    press.or(before.filter(|_| held))
}

/// The way the pointer has gone with the primary button down, for the brushes (edit/stroke.rs):
/// every place the mouse reported, not only where it is when a frame is drawn.
#[derive(Default)]
pub struct Held {
    down: bool,
    path: Vec<[f32; 2]>,
    /// The press was on the view (not on something over it), and egui has made it a drag.
    on: bool,
    dragged: bool,
    /// A drag over so quickly that egui reports neither a drag nor a click: pressed, moved and
    /// let go again before the next frame. True in the frame it ends.
    flicked: bool,
}

impl Held {
    /// A frame's events. `down`: whether egui has the button down after them.
    fn follow(&mut self, events: &[egui::Event], down: bool) {
        if !self.down {
            self.path.clear();
        }
        for e in events {
            match e {
                egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                    if *pressed {
                        self.path.clear();
                        (self.on, self.dragged) = (false, false);
                    }
                    if *pressed || self.down {
                        self.path.push([pos.x, pos.y]);
                    }
                    self.down = *pressed;
                }
                egui::Event::PointerMoved(pos) if self.down => self.path.push([pos.x, pos.y]),
                _ => {}
            }
        }
        self.down &= down;
    }

    /// After `follow`: what egui makes of the button on the view.
    fn note(&mut self, view: &egui::Response, released: bool) {
        self.on |= view.is_pointer_button_down_on();
        self.dragged |= view.drag_started_by(PointerButton::Primary);
        let far = self.path.first().is_some_and(|a| self.path.iter().any(|b| (a[0] - b[0]).hypot(a[1] - b[1]) > 6.0));
        self.flicked = released && self.on && !self.dragged && far && !view.clicked_by(PointerButton::Primary);
        if released && !self.down {
            self.on = false;
        }
    }

    /// The way gone since the last take, starting where that one ended.
    fn take(&mut self) -> Vec<[f32; 2]> {
        let rest = self.path.last().copied().into_iter().collect();
        std::mem::replace(&mut self.path, rest)
    }
}

/// Where a click on the view is: where the button went down (a click is a press let go without
/// moving away), else wherever egui has the pointer.
fn click_pos(click: bool, press_at: Option<Pos2>, hover: Option<Pos2>, interact: Option<Pos2>) -> Option<Pos2> {
    press_at.filter(|_| click).or(hover).or(interact)
}

impl crate::app::Shown {
    /// Whether egui has to be pointed at `texture` (of `size`) again: the first time, and
    /// whenever the renderer made a new texture, also one of the same size as before. (Going by
    /// the size alone left the Render view showing an old picture for good once render_preview
    /// had made a new output texture at the same size.)
    pub fn stale(&self, texture: &eframe::wgpu::Texture, size: (u32, u32)) -> bool {
        self.id.is_none() || self.size != size || self.texture.as_ref() != Some(texture)
    }
}

impl MirrorApp {
    /// Point egui at a renderer texture, re-registering it when it was recreated.
    fn show_texture(frame: &eframe::Frame, shown: &mut crate::app::Shown, view: Option<eframe::wgpu::TextureView>, size: (u32, u32), filter: eframe::wgpu::FilterMode) -> Option<egui::TextureId> {
        let view = view?;
        let rs = frame.wgpu_render_state()?;
        if shown.stale(view.texture(), size) {
            let mut r = rs.renderer.write();
            match shown.id {
                Some(id) => r.update_egui_texture_from_wgpu_texture(&rs.device, &view, filter, id),
                None => shown.id = Some(r.register_native_texture(&rs.device, &view, filter)),
            }
            shown.size = size;
            shown.texture = Some(view.texture().clone());
        }
        shown.id
    }

    /// The renderer's inputs for the Render view as it is now. With motion blur on, the camera's
    /// keyed move at this frame blurs it while the view is at rest: not while playing, nor with
    /// the camera moved off its keys. Moving objects are blurred only in saved renders (the grid
    /// here is the one being edited, which only ever shows whole frames).
    pub fn traced_frame(&self) -> settings::Frame {
        let mut f = settings::frame(&self.settings, self.ground());
        if !self.playing && settings::motion_blur(&self.settings).is_some() && !self.camera_off_keys() {
            if let Some((open, close)) = settings::camera_over_shutter(&self.settings, self.time as f64) {
                (f.camera, f.camera_close) = (open, Some(close));
            }
        }
        f
    }

    /// Have ready what the looks take from the scene: pixel art's colours when they are the
    /// scene's own, and which object each voxel is of for outlines. Only while they are on, and
    /// only after the scene has changed.
    pub fn sync_looks(&mut self) {
        let Some(s) = &self.scene else { return };
        if self.settings.boolean("pixel.enabled", false) && self.settings.string("pixel.palette", "scene") == "scene" {
            // (Playing moves objects, but no voxel changes colour.)
            let now = self.renderer.changes();
            if self.settings.string("pixel.colors", "").is_empty() || (self.looks_of != now && !self.playing) {
                self.looks_of = now;
                if magic_prism::palettes::resolve_scene(&mut self.settings, &s.baker.file) {
                    self.image_dirty = true;
                }
            }
        }
        if self.renderer.objects_stale() && settings::post(&self.settings).look.wants_objects() {
            self.renderer.set_objects(&s.baker.object_ids());
            self.image_dirty = true;
        }
    }

    pub fn viewport(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        // Remember where the button went down: that is where a click is (see `press_in`).
        let (press, held) = ui.input(|i| (press_in(&i.events), i.pointer.primary_down() || i.pointer.primary_released()));
        self.press_at = press_kept(self.press_at, press, held);
        ui.input(|i| self.held.follow(&i.events, i.pointer.primary_down()));
        self.held.note(&response, ui.input(|i| i.pointer.primary_released()));
        self.over_view = response.hovered() || response.dragged();
        ui.painter().rect_filled(rect, 0.0, theme::WELL);
        let center_text = |ui: &egui::Ui, t: String| {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(13.0), theme::DIM);
        };
        if self.scene.is_none() {
            let t = self.loading_label().or_else(|| self.error.clone()).unwrap_or_else(|| "Open a .vox file (Ctrl+O), or drop one here".into());
            center_text(ui, t);
            return;
        }

        // While editing, show each frame as soon as it is drawn: a second one queued up behind it
        // is a refresh more between the mouse and what it does. The Render view keeps the queue,
        // for more samples a second.
        frame.set_wgpu_surface_config(if self.view == View::Model { egui_wgpu::SurfaceConfig::LOW_LATENCY } else { egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT });
        self.camera_input(ui, &response, rect);
        // The Model view's camera keeps yaw straight down (camera::frame); the Render view's is
        // the path tracer's own.
        let f = if self.view == View::Model { camera::frame(&self.settings, self.ground()) } else { self.traced_frame() };
        let lens = Lens { cam: f.camera.clone(), rect };
        let ppp = ui.ctx().pixels_per_point();
        match self.view {
            View::Model => {
                if !self.ring_input(ui, &response, &lens) && !self.light_input(ui, &response, &lens) && !self.cam_gizmo_input(ui, &response, &lens) {
                    self.edit_input(ui, &response, &lens);
                }
                let (w, h) = ((rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32);
                if (w, h) != (self.renderer.model_width, self.renderer.model_height) {
                    self.renderer.resize_model(w, h);
                    self.model_dirty = true;
                }
                self.update_selection_highlight();
                if self.model_dirty {
                    let focus = self.focus_box().map(|(lo, hi)| (lo.map(|v| v as f32), hi.map(|v| v as f32)));
                    let hide = crate::world::model_view_bits(&self.settings, self.editor.editing.is_some());
                    // On the Model view's own ground, fixed when the scene opened (the Render view
                    // keeps the scene's lowest voxel).
                    self.renderer.draw_model(&camera::frame(&self.settings, self.model_ground()), focus, hide);
                    self.model_dirty = false;
                }
                let size = (self.renderer.model_width, self.renderer.model_height);
                if let Some(id) = Self::show_texture(frame, &mut self.model_tex, self.renderer.model_view(), size, eframe::wgpu::FilterMode::Nearest) {
                    ui.painter().image(id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                self.overlays(ui, &response, &lens);
                self.light_markers(ui, &lens);
                self.draw_rings(ui, &response, &lens);
                self.draw_cam_gizmo(ui, &response, &lens);
                self.library_drop(ui, &lens);
            }
            View::Render => {
                let (w, h) = settings::output_size(&self.settings);
                self.renderer.resize(w, h);
                self.sync_lights();
                // Camera motion blur comes on when the view comes to rest: start over with it.
                if self.live_blur != f.camera_close.is_some() {
                    self.live_blur = !self.live_blur;
                    self.renderer.samples = 0;
                }
                self.sync_looks();
                let mut post = settings::post(&self.settings);
                post.look.frame = self.time; // (film grain's)
                let max = self.settings.num("rt.maxSamples", 1024.0) as u32;
                if self.renderer.samples < max {
                    // As many samples per screen refresh as keeps the window smooth.
                    let n = (self.per_frame.round() as u32).clamp(1, max - self.renderer.samples);
                    self.renderer.trace(&f, n);
                    // Outlines and toon shading refine along with the picture.
                    self.renderer.look(&f, &post, if self.renderer.samples < max { 4 } else { u32::MAX });
                    self.renderer.present(&post);
                    self.rate_window.1 += n;
                    self.image_dirty = false;
                    ui.ctx().request_repaint();
                } else if self.image_dirty {
                    self.renderer.look(&f, &post, u32::MAX);
                    self.renderer.present(&post);
                    self.image_dirty = false;
                }
                // With the ruler on, leave room for it along the top and left.
                let ruler = self.settings.boolean("view.ruler", false);
                let room = if ruler { Rect::from_min_max(rect.min + egui::vec2(RULER + 4.0, RULER + 4.0), rect.max) } else { rect };
                let aspect = w as f32 / h as f32;
                let fit = if room.width() / room.height() > aspect { egui::vec2(room.height() * aspect, room.height()) } else { egui::vec2(room.width(), room.width() / aspect) };
                let image = Rect::from_center_size(room.center(), fit * 0.96);
                if let Some(id) = Self::show_texture(frame, &mut self.render_tex, self.renderer.output_view(), (w, h), eframe::wgpu::FilterMode::Linear) {
                    ui.painter().image(id, image, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                ui.painter().rect_stroke(image, 0.0, Stroke::new(1.0, theme::RULE), egui::StrokeKind::Outside);
                self.render_click(ui, &response, &Lens { cam: f.camera.clone(), rect: image });
                self.library_drop(ui, &Lens { cam: f.camera.clone(), rect: image });
                if self.settings.boolean("view.thirds", false) {
                    // 3 × 3 rectangles filling the render, with a dark line under a light one so
                    // it shows on any image.
                    let p = ui.painter().with_clip_rect(image);
                    for i in 1..3 {
                        let x = image.left() + image.width() * i as f32 / 3.0;
                        let y = image.top() + image.height() * i as f32 / 3.0;
                        for (w, c) in [(3.0, Color32::from_black_alpha(90)), (1.0, Color32::from_white_alpha(170))] {
                            p.line_segment([Pos2::new(x, image.top()), Pos2::new(x, image.bottom())], Stroke::new(w, c));
                            p.line_segment([Pos2::new(image.left(), y), Pos2::new(image.right(), y)], Stroke::new(w, c));
                        }
                    }
                }
                if ruler {
                    // In the final image's pixels, not the preview's.
                    let k = self.settings.num("out.previewScale", 0.5).max(1e-3);
                    let full = ((w as f64 / k).round() as u32, (h as f64 / k).round() as u32);
                    draw_ruler(ui, image, full, response.hover_pos());
                }
            }
        }
        if let Some(t) = self.loading_label() {
            ui.painter().text(rect.center_bottom() - egui::vec2(0.0, 16.0), egui::Align2::CENTER_BOTTOM, t, egui::FontId::proportional(12.0), theme::DIM);
        }
        self.note_camera_keys();
    }

    /// An asset being dragged here from the Library panel: outline where it would stand (on
    /// the voxel under the pointer, or the floor), and put it there when the button is let go.
    fn library_drop(&mut self, ui: &egui::Ui, lens: &Lens) {
        let Some(e) = self.lib.drag.clone() else { return };
        let (down, released, pos) = ui.input(|i| (i.pointer.any_down(), i.pointer.any_released(), i.pointer.latest_pos()));
        if !down && !released {
            self.lib.drag = None;
            return;
        }
        let Some(p) = pos.filter(|p| lens.rect.contains(*p)) else { return };
        let (o, d) = lens.ray(p);
        let Some(at) = self.scene.as_ref().and_then(|s| crate::libstore::drop_point(&s.baker.grid, o, d, s.ground)) else { return };
        let size = e.size.map(|v| (v as i32).max(1));
        let lo = [at[0] - size[0] / 2, at[1] - size[1] / 2, at[2]];
        let hi = [0, 1, 2].map(|i| lo[i] + size[i] - 1);
        lens.cells(&ui.painter_at(lens.rect), lo, hi, Stroke::new(1.5, theme::LIVE));
        if released {
            self.lib.drag = None;
            self.place_asset_at(&e, at);
            ui.ctx().request_repaint();
        }
    }

    /// Log when the camera moves off its keys or back (the timeline's camera row shows it).
    fn note_camera_keys(&mut self) {
        let off_now = self.camera_off_keys();
        if off_now != self.cam_was_off {
            self.cam_was_off = off_now;
            let st = &self.settings;
            let line = format!("{} (frame {}, yaw {:.1}, pitch {:.1}, distance {:.1})", if off_now { "Camera moved off its keys" } else { "Camera back on its keys" }, self.time, st.num("cam.yaw", 0.0), st.num("cam.pitch", 0.0), st.num("cam.distance", 0.0));
            self.log.add("camera", line);
        }
    }

    fn camera_input(&mut self, ui: &egui::Ui, response: &egui::Response, rect: Rect) {
        let shift = ui.input(|i| i.modifiers.shift);
        let delta = response.drag_delta();
        let mut moved = false;
        if response.dragged_by(PointerButton::Middle) || (shift && response.dragged_by(PointerButton::Secondary)) {
            camera::pan(&mut self.settings, delta.x, delta.y, rect.height());
            moved = true;
        } else if response.dragged_by(PointerButton::Secondary) {
            camera::rotate(&mut self.settings, delta.x, delta.y);
            moved = true;
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            if scroll != 0.0 {
                camera::zoom(&mut self.settings, scroll);
                moved = true;
            }
        }
        if moved {
            self.changed();
        }
    }

    /// Transform > Rotate while editing: three rings round the selection (or the model), one per
    /// axis, that turn it by any angle when dragged (Shift: 15° steps). Uses the same open turn as
    /// the Turn fields.
    fn rings(&self, lens: &Lens) -> Option<Rings> {
        let e = self.editor.editing.as_ref()?;
        if self.editor.tool != edit::Tool::Transform || self.editor.opts.transform != edit::TransformKind::Rotate {
            return None;
        }
        let scene = self.scene.as_ref()?;
        let pl = self.editor.edit_placement(&scene.baker)?;
        let s = e.size;
        let sel = &self.editor.selection;
        let (lo, hi) = if sel.is_empty() {
            ([0.0; 3], s.map(|v| v as f64))
        } else {
            ([0, 1, 2].map(|i| sel.iter().map(|p| p[i]).min().unwrap() as f64), [0, 1, 2].map(|i| sel.iter().map(|p| p[i]).max().unwrap() as f64 + 1.0))
        };
        let mid = [0, 1, 2].map(|i| (lo[i] + hi[i]) / 2.0);
        // Model point (continuous) to world: cells map as transform_voxel does.
        let col = |i: usize| magic_prism::scene::apply(&pl.rotation, [0, 1, 2].map(|j| (j == i) as i32)).map(|v| v as f64);
        let axes = [col(0), col(1), col(2)];
        let q = [0, 1, 2].map(|i| mid[i] - (s[i] / 2) as f64);
        let centre = [0, 1, 2].map(|j| (0..3).map(|i| axes[i][j] * q[i]).sum::<f64>() + pl.translation[j] as f64);
        // About 90 points across on screen.
        let c = lens.project(centre)?;
        let one = lens.project([0, 1, 2].map(|j| centre[j] + lens.cam.right[j]))?;
        let radius = 90.0 / (one.distance(c) as f64).max(1e-3);
        let det = axes[0][0] * (axes[1][1] * axes[2][2] - axes[1][2] * axes[2][1]) - axes[0][1] * (axes[1][0] * axes[2][2] - axes[1][2] * axes[2][0]) + axes[0][2] * (axes[1][0] * axes[2][1] - axes[1][1] * axes[2][0]);
        let pts = [0, 1, 2].map(|k| {
            let (a, b) = (axes[(k + 1) % 3], axes[(k + 2) % 3]);
            (0..=72).filter_map(|n| {
                let t = n as f64 / 72.0 * std::f64::consts::TAU;
                lens.project([0, 1, 2].map(|j| centre[j] + (a[j] * t.cos() + b[j] * t.sin()) * radius))
            }).collect::<Vec<Pos2>>()
        });
        Some(Rings { centre, axes, sign: det.signum(), pts })
    }

    /// The pointer's angle round ring `k` (in the ring's plane), if the ray meets that plane.
    fn ring_angle(r: &Rings, k: usize, o: [f64; 3], d: [f64; 3]) -> Option<f64> {
        let n = r.axes[k];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let dn = dot(d, n);
        if dn.abs() < 1e-6 {
            return None;
        }
        let t = dot([0, 1, 2].map(|j| r.centre[j] - o[j]), n) / dn;
        let p = [0, 1, 2].map(|j| o[j] + d[j] * t - r.centre[j]);
        Some(dot(p, r.axes[(k + 2) % 3]).atan2(dot(p, r.axes[(k + 1) % 3])).to_degrees())
    }

    fn ring_near(r: &Rings, p: Pos2) -> Option<usize> {
        let dist = |pts: &Vec<Pos2>| pts.windows(2).map(|w| {
            let ab = w[1] - w[0];
            let t = ((p - w[0]).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (w[0] + ab * t).distance(p)
        }).fold(f32::MAX, f32::min);
        (0..3).map(|k| (k, dist(&r.pts[k]))).filter(|x| x.1 < 9.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
    }

    /// Drag a rotate ring. True when the pointer was busy with one.
    fn ring_input(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) -> bool {
        let Some(r) = self.rings(lens) else {
            self.ring_drag = None;
            return false;
        };
        if response.drag_started_by(PointerButton::Primary) {
            let Some(p) = ui.input(|i| i.pointer.press_origin()) else { return false };
            let Some(k) = Self::ring_near(&r, p) else { return false };
            let (o, d) = lens.ray(p);
            let Some(a0) = Self::ring_angle(&r, k, o, d) else { return false };
            let start = self.scene.as_ref().and_then(|s| self.editor.open_turn(&s.baker.file)).map(|t| t.0).unwrap_or([0.0; 3]);
            self.ring_drag = Some((k, a0, start));
            return true;
        }
        let Some((k, a0, start)) = self.ring_drag else {
            // A plain click on a ring shouldn't paint or select through it.
            // (egui has forgotten the press by the time it reports the click: `press_at`.)
            return (response.clicked_by(PointerButton::Primary) || self.held.flicked) && self.press_at.is_some_and(|p| Self::ring_near(&r, p).is_some());
        };
        let pos = response.interact_pointer_pos();
        let mut angles = start;
        if let Some(a1) = pos.and_then(|p| {
            let (o, d) = lens.ray(p);
            Self::ring_angle(&r, k, o, d)
        }) {
            let mut delta = (a1 - a0) * r.sign;
            delta = (delta + 540.0).rem_euclid(360.0) - 180.0 + 0.0;
            let mut v = start[k] + delta;
            if ui.input(|i| i.modifiers.shift) {
                v = (v / 15.0).round() * 15.0;
            } else {
                v = (v * 10.0).round() / 10.0;
            }
            angles[k] = crate::schema::wrap_angle(v, 0.0);
        }
        if response.drag_stopped() {
            self.ring_drag = None;
            self.turn_editing(angles, self.turn_smooth, false);
        } else if response.dragged_by(PointerButton::Primary) {
            let now = self.scene.as_ref().and_then(|s| self.editor.open_turn(&s.baker.file)).map(|t| t.0);
            if now != Some(angles) {
                self.turn_editing(angles, false, true);
            }
        }
        true
    }

    fn draw_rings(&self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) {
        let Some(r) = self.rings(lens) else { return };
        let painter = ui.painter().with_clip_rect(lens.rect);
        let hot = self.ring_drag.map(|d| d.0).or_else(|| response.hover_pos().and_then(|p| Self::ring_near(&r, p)));
        for (k, (pts, axis_colour)) in r.pts.iter().zip(AXIS_COLOURS).enumerate() {
            let c = if hot == Some(k) { Color32::from_rgb(0xff, 0xe0, 0x60) } else { axis_colour };
            painter.add(egui::Shape::line(pts.clone(), Stroke::new(6.0, Color32::from_black_alpha(120))));
            painter.add(egui::Shape::line(pts.clone(), Stroke::new(3.5, c)));
        }
        if let (Some((k, _, _)), Some(p)) = (self.ring_drag, response.hover_pos().or(response.interact_pointer_pos())) {
            if let Some(a) = self.scene.as_ref().and_then(|s| self.editor.open_turn(&s.baker.file)) {
                painter.text(p + egui::vec2(16.0, -16.0), egui::Align2::LEFT_BOTTOM, format!("{} {:.1}°", ["X", "Y", "Z"][k], a.0[k]), egui::FontId::proportional(13.0), theme::INK);
            }
        }
    }

    /// The camera gizmo: shown at the orbit point (the view's centre) in the Model view when
    /// nothing is selected or being edited. Arrows along X, Y, Z slide the view along that axis;
    /// rings round X, Y, Z orbit the camera round that axis through the target. Both move the
    /// camera the way you drag (the scene goes the other way).
    fn cam_gizmo(&self, lens: &Lens) -> Option<CamGizmo> {
        if !self.settings.boolean("view.camGizmo", true) || self.editor.editing.is_some() || !self.editor.objects().is_empty() || self.light_sel.is_some() {
            return None;
        }
        let t = self.settings.vec("cam.target", [0.0; 3]);
        let c = lens.project(t)?;
        let one = lens.project([0, 1, 2].map(|j| t[j] + lens.cam.right[j]))?;
        let px = (one.distance(c) as f64).max(1e-4);
        let arrows = [0, 1, 2].map(|k| {
            let mut e = t;
            e[k] += 1.0;
            lens.project(e).map(|p| p - c).filter(|v| v.length() > 0.15 * px as f32)
        });
        let radius = 70.0 / px;
        let unit = |k: usize| [0, 1, 2].map(|j| (j == k) as i32 as f64);
        let rings = [0, 1, 2].map(|k| {
            let (a, b) = (unit((k + 1) % 3), unit((k + 2) % 3));
            (0..=72).filter_map(|n| {
                let s = n as f64 / 72.0 * std::f64::consts::TAU;
                lens.project([0, 1, 2].map(|j| t[j] + (a[j] * s.cos() + b[j] * s.sin()) * radius))
            }).collect::<Vec<Pos2>>()
        });
        Some(CamGizmo { target: t, centre: c, arrows, rings })
    }

    /// Which handle is under `p`: 0-2 an arrow, 3-5 a ring.
    fn cam_handle(g: &CamGizmo, p: Pos2) -> Option<usize> {
        let seg = |a: Pos2, b: Pos2| {
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (a + ab * t).distance(p)
        };
        let mut best: Option<(usize, f32)> = None;
        for (k, v) in g.arrows.iter().enumerate() {
            if let Some(v) = v {
                let d = seg(g.centre + v.normalized() * 14.0, g.centre + v.normalized() * 64.0);
                if d < 10.0 && best.is_none_or(|b| d < b.1) {
                    best = Some((k, d));
                }
            }
        }
        for (k, pts) in g.rings.iter().enumerate() {
            let d = pts.windows(2).map(|w| seg(w[0], w[1])).fold(f32::MAX, f32::min);
            if d < 8.0 && best.is_none_or(|b| d < b.1) {
                best = Some((k + 3, d));
            }
        }
        best.map(|b| b.0)
    }

    fn cam_gizmo_input(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) -> bool {
        let Some(g) = self.cam_gizmo(lens) else {
            self.cam_drag = None;
            return false;
        };
        if response.drag_started_by(PointerButton::Primary) {
            let Some(p) = ui.input(|i| i.pointer.press_origin()) else { return false };
            self.cam_drag = Self::cam_handle(&g, p);
            return self.cam_drag.is_some();
        }
        let Some(h) = self.cam_drag else {
            return (response.clicked_by(PointerButton::Primary) || self.held.flicked) && self.press_at.is_some_and(|p| Self::cam_handle(&g, p).is_some());
        };
        if response.drag_stopped() {
            self.cam_drag = None;
            return true;
        }
        let delta = response.drag_delta();
        let Some(now) = response.interact_pointer_pos() else { return true };
        if delta == egui::Vec2::ZERO {
            return true;
        }
        if h < 3 {
            // Slide along the axis by how far the pointer moved along the arrow.
            if let Some(v) = g.arrows[h] {
                let voxels = (delta.dot(v.normalized()) / v.length()) as f64;
                let mut t = g.target;
                t[h] += voxels;
                self.settings.set("cam.target", serde_json::json!(t.map(|x| (x * 100.0).round() / 100.0)));
                self.changed();
            }
        } else {
            let k = h - 3;
            let angle = |p: Pos2| -> Option<f64> {
                let (o, d) = lens.ray(p);
                if d[k].abs() < 1e-6 {
                    return None;
                }
                let s = (g.target[k] - o[k]) / d[k];
                let q = [0, 1, 2].map(|j| o[j] + d[j] * s - g.target[j]);
                Some(q[(k + 2) % 3].atan2(q[(k + 1) % 3]).to_degrees())
            };
            if let (Some(a0), Some(a1)) = (angle(now - delta), angle(now)) {
                let d = (a1 - a0 + 540.0).rem_euclid(360.0) - 180.0;
                crate::camera::orbit_about(&mut self.settings, k, d);
                self.changed();
            }
        }
        true
    }

    fn draw_cam_gizmo(&self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) {
        let Some(g) = self.cam_gizmo(lens) else { return };
        let painter = ui.painter().with_clip_rect(lens.rect);
        let hot = self.cam_drag.or_else(|| response.hover_pos().and_then(|p| Self::cam_handle(&g, p)));
        let colour = |k: usize, h: usize| if hot == Some(h) { Color32::from_rgb(0xff, 0xe0, 0x60) } else { AXIS_COLOURS[k].gamma_multiply(0.75) };
        for (k, pts) in g.rings.iter().enumerate() {
            painter.add(egui::Shape::line(pts.clone(), Stroke::new(4.0, Color32::from_black_alpha(90))));
            painter.add(egui::Shape::line(pts.clone(), Stroke::new(2.0, colour(k, k + 3))));
        }
        for (k, v) in g.arrows.iter().enumerate() {
            let Some(v) = v else { continue };
            let dir = v.normalized();
            let (a, b) = (g.centre + dir * 14.0, g.centre + dir * 54.0);
            let side = egui::vec2(-dir.y, dir.x);
            let c = colour(k, k);
            painter.line_segment([a, b], Stroke::new(6.0, Color32::from_black_alpha(110)));
            painter.line_segment([a, b], Stroke::new(3.5, c));
            painter.add(egui::Shape::convex_polygon(vec![b + dir * 12.0, b + side * 6.5, b - side * 6.5], c, Stroke::new(1.0, Color32::from_black_alpha(110))));
        }
        painter.circle(g.centre, 4.0, Color32::from_white_alpha(200), Stroke::new(1.0, Color32::from_black_alpha(140)));
    }

    /// Where each light's marker is on screen (lights that are on, with the Lights layer on and
    /// not editing a model).
    fn light_spots(&self, lens: &Lens) -> Vec<(usize, Pos2)> {
        if self.editor.editing.is_some() || !magic_prism::lights::layer_on(&self.settings) {
            return vec![];
        }
        magic_prism::lights::from_settings(&self.settings).iter().enumerate().filter(|(_, l)| l.visible).filter_map(|(i, l)| lens.project(l.at(self.time as f64).position).map(|p| (i, p))).collect()
    }

    /// Model view: click a light's marker to select it, drag it to move the light across the view
    /// (it keeps its distance from the camera). True when the pointer was busy with a light.
    fn light_input(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) -> bool {
        // A locked Lights layer: the markers can't be clicked or dragged.
        if self.lights_locked {
            return false;
        }
        if response.drag_started_by(PointerButton::Primary) || response.clicked_by(PointerButton::Primary) || self.held.flicked {
            // Where the button went down (a drag only starts once the pointer has moved a bit).
            let Some(p) = ui.input(|i| i.pointer.press_origin()).or(self.press_at).or(response.interact_pointer_pos()) else { return false };
            let hit = self.light_spots(lens).into_iter().filter(|(_, q)| q.distance(p) < 12.0).min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)));
            let Some((i, _)) = hit else {
                // Clicking anything else lets go of the light.
                self.light_sel = None;
                return false;
            };
            self.light_sel = Some(i);
            self.editor.select_only(None);
            self.model_dirty = true;
            self.folded.right = false;
            if response.drag_started_by(PointerButton::Primary) {
                self.light_drag = Some(i);
            }
            return true;
        }
        let Some(i) = self.light_drag else { return false };
        if response.dragged_by(PointerButton::Primary) {
            if let Some(p) = response.interact_pointer_pos() {
                let mut lights = magic_prism::lights::from_settings(&self.settings);
                let time = self.time;
                if let Some(base) = lights.get_mut(i) {
                    let now = base.at(time as f64);
                    let (o, d) = lens.ray(p);
                    let f = lens.cam.forward;
                    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                    let t = dot([0, 1, 2].map(|k| now.position[k] - o[k]), f) / dot(d, f).max(1e-6);
                    let mut moved = now.clone();
                    moved.position = [0, 1, 2].map(|k| ((o[k] + d[k] * t) * 10.0).round() / 10.0);
                    base.take_edit(&now, &moved, time);
                    self.set_lights(&lights);
                    self.editor.name("Move light");
                }
            }
        }
        if response.drag_stopped() {
            self.light_drag = None;
        }
        true
    }

    /// Draw the lights over the Model view: a disc with the light's glyph, and for lights that
    /// point somewhere a line the way they shine.
    fn light_markers(&self, ui: &egui::Ui, lens: &Lens) {
        let lights: Vec<_> = magic_prism::lights::from_settings(&self.settings).iter().map(|l| l.at(self.time as f64)).collect();
        let painter = ui.painter().with_clip_rect(lens.rect);
        for (i, at) in self.light_spots(lens) {
            let l = &lights[i];
            let sel = self.light_sel == Some(i);
            let colour = Color32::from_rgb((l.color[0].clamp(0.0, 1.0) * 255.0) as u8, (l.color[1].clamp(0.0, 1.0) * 255.0) as u8, (l.color[2].clamp(0.0, 1.0) * 255.0) as u8);
            // Its size, as it would be in the scene: the sphere's ball, the area's rectangle, the
            // spot's cone (drawn 30 voxels long).
            let shape = Stroke::new(if sel { 1.5 } else { 1.0 }, if sel { theme::LIVE } else { colour.gamma_multiply(0.7) });
            let at_world = |v: [f64; 3]| lens.project(v);
            let add = |a: [f64; 3], b: [f64; 3], k: f64| [0, 1, 2].map(|j| a[j] + b[j] * k);
            let ring = |centre: [f64; 3], u: [f64; 3], w: [f64; 3], r: f64| -> Vec<Pos2> {
                (0..=48).filter_map(|s| {
                    let a = s as f64 / 48.0 * std::f64::consts::TAU;
                    at_world(add(add(centre, u, r * a.cos()), w, r * a.sin()))
                }).collect()
            };
            match l.kind {
                magic_prism::lights::Kind::Sphere => {
                    // A ball looks like a circle from anywhere: across the view's right and up.
                    let pts = ring(l.position, lens.cam.right, lens.cam.up, l.radius.max(0.1));
                    painter.add(egui::Shape::line(pts, shape));
                }
                magic_prism::lights::Kind::Area => {
                    let (r, u) = l.axes();
                    let (w, h) = (l.size[0] / 2.0, l.size[1] / 2.0);
                    let corners: Vec<Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)].iter().filter_map(|&(a, b)| at_world(add(add(l.position, r, a * w), u, b * h))).collect();
                    if corners.len() == 5 {
                        painter.add(egui::Shape::line(corners, shape));
                    }
                }
                magic_prism::lights::Kind::Spot => {
                    let (r, u) = l.axes();
                    let len = 30.0;
                    let end = add(l.position, l.direction(), len);
                    let rad = len * (l.cone.clamp(1.0, 179.0) / 2.0).to_radians().tan().min(200.0);
                    let pts = ring(end, r, u, rad);
                    painter.add(egui::Shape::line(pts, shape));
                    for (a, b) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                        if let Some(q) = at_world(add(add(end, r, a * rad), u, b * rad)) {
                            painter.line_segment([at, q], shape);
                        }
                    }
                }
                _ => {}
            }
            if l.kind.aimed() {
                let d = l.direction();
                let reach = 14.0;
                if let Some(end) = lens.project([0, 1, 2].map(|k| l.position[k] + d[k] * reach)) {
                    painter.line_segment([at, end], Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { theme::LIVE } else { Color32::from_white_alpha(150) }));
                }
            }
            let fill = if l.on { colour } else { Color32::from_gray(70) };
            let fill = if self.lights_locked { fill.gamma_multiply(0.5) } else { fill };
            painter.circle(at, 9.0, Color32::from_black_alpha(170), Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { theme::LIVE } else { fill }));
            painter.text(at, egui::Align2::CENTER_CENTER, crate::panels::light_glyph(l.kind), egui::FontId::proportional(11.0), fill);
        }
    }

    /// The only clicks the Render view takes: a click on a voxel focuses the lens there (the
    /// focus distance becomes that voxel's depth), Alt + click takes its colour.
    fn render_click(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) {
        if !response.clicked_by(PointerButton::Primary) {
            return;
        }
        let Some(p) = click_pos(true, self.press_at, None, response.interact_pointer_pos()).filter(|p| lens.rect.contains(*p)) else { return };
        let Some(scene) = &self.scene else { return };
        let (o, d) = lens.ray(p);
        let g = &scene.baker.grid;
        let (lo, hi) = (g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1));
        let at = |c: [i32; 3]| g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize);
        let Some((cell, _)) = edit::march(o, d, lo, hi, |c| at(c) != 0) else {
            self.say("Nothing under the pointer to focus on");
            return;
        };
        // Alt as it was when the button went down or up: while the render is busy a frame can
        // take long enough that Alt is already released by the time the click is seen.
        let alt = ui.input(|i| i.modifiers.alt || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { button: PointerButton::Primary, modifiers, .. } if modifiers.alt)));
        if alt {
            self.editor.color = at(cell);
            self.editor.seal_palette();
            self.say(format!("Picked colour {} from the voxel at {} {} {}", at(cell), cell[0], cell[1], cell[2]));
            return;
        }
        let c = &lens.cam;
        if c.panorama {
            self.say("A panorama has no focus: everything in it is sharp");
            return;
        }
        let depth: f64 = (0..3).map(|i| (cell[i] as f64 + 0.5 - c.position[i]) * c.forward[i]).sum();
        let depth = (depth * 10.0).round() / 10.0;
        // (The keyed focus while camera keys hold it: lens.rs.)
        crate::lens::set_live(&mut self.settings, "cam.focus", depth.max(0.1));
        self.changed();
        let note = if magic_prism::settings::live_aperture(&self.settings) > 0.0 { "" } else { " (turn Aperture up to see the blur)" };
        self.say(format!("Focused on the voxel at {} {} {}: focus distance {depth}{note}", cell[0], cell[1], cell[2]));
    }

    /// What the Model view dims around: the model being edited, or the open group.
    fn focus_box(&self) -> Option<([i32; 3], [i32; 3])> {
        let s = self.scene.as_ref()?;
        let node = self.editor.editing.as_ref().map(|e| e.node).or_else(|| self.editor.focus.last().copied())?;
        s.bounds.get(&node).copied()
    }

    fn edit_input(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) {
        let arrows = if response.drag_started_by(PointerButton::Primary) { self.arrows(lens) } else { vec![] };
        let starting = response.drag_started_by(PointerButton::Primary) || self.held.flicked;
        // Every model has a voxel key at frame 0. A change at a frame without a key adds one there
        // first, so the frames before keep their voxels; a change at a keyed frame says which key
        // it changes.
        if self.editor.tool.changes_voxels() && !ui.input(|i| i.modifiers.alt) && (starting || (response.clicked_by(PointerButton::Primary) && !self.editor.dragging())) {
            if let (Some(e), Some(s)) = (&self.editor.editing, &self.scene) {
                let keys = crate::objects::voxel_keys(&s.baker.file, e.node);
                let t = self.time;
                if keys.contains(&t) {
                    self.say(format!("Changing the voxel key at frame {t}"));
                } else if !keys.is_empty() || t != 0 {
                    self.voxel_key(true);
                } else {
                    self.say("Changing the voxels at frame 0 (the model's first voxel key)");
                }
            }
        }
        let Some(scene) = &mut self.scene else { return };
        // A click picks where the button went down, not where the pointer was last seen.
        let clicked = response.clicked_by(PointerButton::Primary) || response.double_clicked();
        // So does a drag that starts now (only once the pointer has moved a few points).
        let pointer = click_pos(clicked || starting, self.press_at, response.hover_pos(), response.interact_pointer_pos());
        if let Some(e) = &self.editor.editing {
            // Double-click outside the model's box: back to the world (or the open group).
            if response.double_clicked_by(PointerButton::Primary) {
                let outside = pointer.zip(scene.bounds.get(&e.node)).is_some_and(|(p, (lo, hi))| {
                    let (o, d) = lens.ray(p);
                    !ray_hits_box(o, d, lo.map(|v| v as f64), hi.map(|v| v as f64 + 1.0))
                });
                if outside {
                    self.editor.exit();
                    self.marquee = None;
                    self.model_dirty = true;
                    return;
                }
            }
            let target = pointer.and_then(|p| {
                let (o, d) = lens.ray(p);
                self.editor.target(&scene.baker, o, d)
            });
            let (shift, ctrl, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.command, i.modifiers.alt));
            // MagicaVoxel's keys: Shift adds to a selection, Shift + Alt (or Ctrl) takes away;
            // in Transform, Shift goes along the face's normal (Scale: both sides), Ctrl loops.
            let mods = edit::Mods { add: shift && !alt, remove: ctrl || (shift && alt), axis: shift, two_sided: shift, looped: ctrl, swap: shift && !alt };
            let ray = |p: Pos2| {
                let (o, d) = lens.ray(p);
                edit::Ray { o, d, ortho: lens.cam.orthographic }
            };
            // Alt + click takes the colour under the pointer, whatever the tool.
            if alt && !shift && (response.clicked_by(PointerButton::Primary) || starting) {
                if let (Some(t), Some(e)) = (target, &self.editor.editing) {
                    let c = e.color_at(&scene.baker.file, t.hit);
                    if c != 0 {
                        self.editor.color = c;
                        self.editor.seal_palette();
                    }
                }
                return;
            }
            let tool = self.editor.tool;
            let selecting = matches!(tool, edit::Tool::Marquee | edit::Tool::RegionSelect);
            // Marquee Rect, or a selecting drag that starts off the model: a screen rectangle.
            if starting && selecting && (self.editor.opts.marquee == edit::MarqueeKind::Rect && tool == edit::Tool::Marquee || target.is_none()) {
                // From where the button went down (a drag only starts once the pointer has moved
                // a few points).
                if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(self.press_at).or(response.interact_pointer_pos()) {
                    self.marquee = Some(Marquee { start: p, voxels: self.editor.selection.clone(), objects: vec![] });
                }
            }
            if self.marquee.is_some() {
                if ui.input(|i| i.pointer.primary_released()) {
                    let m = self.marquee.take().unwrap();
                    if let Some(end) = marquee_end(response) {
                        let inside = self.voxels_in(lens, Rect::from_two_pos(m.start, end));
                        let scene = self.scene.as_ref().unwrap();
                        self.editor.select_cells(&scene.baker.file, &m.voxels, inside, mods);
                    }
                }
                return;
            }
            // A click off the model with a selecting tool drops the selection.
            if selecting && target.is_none() && response.clicked_by(PointerButton::Primary) && !shift && !ctrl {
                self.editor.selection.clear();
                self.editor.version += 1;
                return;
            }
            // Brushes draw along the whole way the pointer went since the last frame, up to where
            // the button was let go.
            let mut boxes = vec![];
            let ray = |p: [f32; 2]| ray(Pos2::new(p[0], p[1]));
            if starting || (response.clicked_by(PointerButton::Primary) && !self.editor.dragging()) {
                let mut path = self.held.take();
                if !starting || path.is_empty() {
                    path = pointer.map(|p| [p.x, p.y]).into_iter().collect();
                }
                boxes = self.editor.press_path(&mut scene.baker, &path, &ray, mods);
            } else if self.editor.dragging() && (response.dragged_by(PointerButton::Primary) || ui.input(|i| i.pointer.primary_released())) {
                boxes = self.editor.drag_path(&mut scene.baker, &self.held.take(), &ray, mods);
            }
            if ui.input(|i| i.pointer.primary_released()) {
                self.editor.release();
            }
            self.upload(&boxes);
            return;
        }
        // World and group levels: drag a move arrow to move the selection along that axis, or an
        // object to slide it (and the rest of the selection) on the ground (Alt: up and down).
        let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        // A press on a move arrow that drags moves along it (below). A click or double-click
        // without dragging picks the voxel under the pointer like anywhere else: the arrows run
        // through the middle of the selected model, so they mustn't swallow a double-click on it
        // or a click on the model behind.
        // Alt + click takes the colour under the pointer.
        if ui.input(|i| i.modifiers.alt) && response.clicked_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                let (o, d) = lens.ray(p);
                let g = &scene.baker.grid;
                let (lo, hi) = (g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1));
                let at = |c: [i32; 3]| g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize);
                if let Some((cell, _)) = edit::march(o, d, lo, hi, |c| at(c) != 0) {
                    self.editor.color = at(cell);
                    self.editor.seal_palette();
                }
            }
            return;
        }
        if response.drag_started_by(PointerButton::Primary) {
            if let Some(start) = response.interact_pointer_pos() {
                // The press point (a drag starts only after the pointer has moved a little).
                let at = ui.input(|i| i.pointer.press_origin()).unwrap_or(start);
                let (o, d) = lens.ray(at);
                let arrow = grab(arrows, at);
                let picked = if arrow.is_some() { None } else { self.editor.pick_object(&scene.baker, o, d) };
                if let Some(n) = picked {
                    if !self.editor.objects().contains(&n) {
                        if shift || ctrl {
                            self.editor.select_add(n);
                        } else {
                            self.editor.select_only(Some(n));
                        }
                    }
                }
                let grabbed = arrow.as_ref().map(|a| a.axis).is_some() || picked.is_some();
                if !grabbed {
                    // A drag on empty space selects with a rectangle.
                    let mut objects = self.editor.objects();
                    objects.retain(|_| shift || ctrl);
                    self.marquee = Some(Marquee { start: at, voxels: Default::default(), objects });
                }
                if grabbed {
                    let scene = self.scene.as_ref().unwrap();
                    let z = picked.or(self.editor.selected).and_then(|n| scene.bounds.get(&n)).map(|b| b.0[2] as f64).unwrap_or(0.0);
                    let grab = plane_hit(o, d, z).unwrap_or([0.0; 2]);
                    let paths = self.selected_paths();
                    let axis = arrow.map(|a| (a.axis, a.per_voxel));
                    self.moving = Some(crate::app::Moving { snapshot: self.editor.snapshot(&scene.baker.file), paths, axis, z, grab, moved: [0; 3], start });
                    self.model_dirty = true;
                }
            }
        }
        if let (Some(m), Some(p)) = (&self.moving, response.interact_pointer_pos()) {
            if response.dragged_by(PointerButton::Primary) {
                let alt = ui.input(|i| i.modifiers.alt);
                let mut want = m.moved;
                if let Some((axis, v)) = m.axis {
                    want = [0; 3];
                    want[axis] = ((p - m.start).dot(v) / v.length_sq()).round() as i32;
                } else if alt {
                    // World units per screen point at the grab height, roughly.
                    let per_point = if lens.cam.orthographic { 2.0 * lens.cam.scale / lens.rect.height() as f64 } else { 2.0 * lens.cam.scale * self.settings.num("cam.distance", 100.0) / lens.rect.height() as f64 };
                    want[2] = (-(p.y - m.start.y) as f64 * per_point).round() as i32;
                } else {
                    let (o, d) = lens.ray(p);
                    if let Some(h) = plane_hit(o, d, m.z) {
                        want[0] = (h[0] - m.grab[0]).round() as i32;
                        want[1] = (h[1] - m.grab[1]).round() as i32;
                    }
                }
                let step = [want[0] - m.moved[0], want[1] - m.moved[1], want[2] - m.moved[2]];
                if step != [0; 3] {
                    let paths = m.paths.clone();
                    let time = self.time;
                    for path in &paths {
                        crate::objects::translate(&mut self.scene.as_mut().unwrap().baker.file, path, step, time);
                    }
                    self.moving.as_mut().unwrap().moved = want;
                    self.graph_changed(false);
                }
            }
        }
        if self.marquee.is_some() {
            if ui.input(|i| i.pointer.primary_released()) {
                let m = self.marquee.take().unwrap();
                if let Some(end) = marquee_end(response) {
                    let r = Rect::from_two_pos(m.start, end);
                    let inside = self.objects_in(lens, r);
                    let mut sel = m.objects;
                    for n in inside {
                        if ctrl {
                            sel.retain(|&o| o != n);
                        } else if !sel.contains(&n) {
                            sel.push(n);
                        }
                    }
                    self.editor.select_only(sel.first().copied());
                    self.editor.also = sel.iter().skip(1).copied().collect();
                    self.model_dirty = true;
                    let n = sel.len();
                    self.say(format!("{n} object{} selected", if n == 1 { "" } else { "s" }));
                }
            }
            return;
        }
        if self.moving.is_some() && ui.input(|i| i.pointer.primary_released()) {
            let m = self.moving.take().unwrap();
            if m.moved != [0; 3] {
                let what = self.picked_name();
                let s = self.scene.as_mut().unwrap();
                self.editor.commit_graph(m.snapshot, &s.baker.file);
                self.editor.name(format!("Move {what}"));
                if self.regrid_pending {
                    self.regrid();
                }
            }
            return;
        }
        let Some(scene) = &mut self.scene else { return };
        // Click selects, double-click goes in.
        if response.clicked_by(PointerButton::Primary) || response.double_clicked() {
            let picked = pointer.and_then(|p| {
                let (o, d) = lens.ray(p);
                self.editor.pick_object(&scene.baker, o, d)
            });
            if response.double_clicked() {
                match picked {
                    Some(n) => self.editor.enter(&scene.baker, n),
                    None => self.editor.exit(),
                }
            } else {
                // Shift + click adds, Ctrl + click adds or takes out, a plain click selects just that.
                match picked {
                    Some(n) if ctrl => self.editor.select_toggle(n),
                    Some(n) if shift => self.editor.select_add(n),
                    _ if shift || ctrl => {}
                    p => self.editor.select_only(p),
                }
            }
            self.model_dirty = true;
        }
    }

    fn overlays(&mut self, ui: &egui::Ui, response: &egui::Response, lens: &Lens) {
        let Some(scene) = &self.scene else { return };
        let painter = ui.painter_at(lens.rect);
        if let (Some(m), Some(p)) = (&self.marquee, marquee_end(response)) {
            let r = Rect::from_two_pos(m.start, p);
            let c = if self.editor.editing.is_some() { Color32::from_rgb(0xff, 0xd8, 0x4a) } else { theme::LIVE };
            painter.rect_filled(r, 0.0, c.gamma_multiply(0.08));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, c), egui::StrokeKind::Inside);
        }
        let file = &scene.baker.file;
        // The other objects' boxes (Frame).
        self.object_frames(&painter, lens);
        // The selected objects (the main one brighter), and the move handles.
        if self.editor.editing.is_none() {
            for n in &self.editor.also {
                if let Some((lo, hi)) = scene.bounds.get(n) {
                    lens.cells(&painter, *lo, *hi, Stroke::new(1.0, theme::LIVE.gamma_multiply(0.6)));
                }
            }
            if self.editor.also.is_empty() {
                // One object: its box along its own axes, like MagicaVoxel; its X, Y and Z axes
                // through the centre are drawn in the axis colours below.
                if let Some((o, axes)) = self.selected_frame() {
                    for (a, b, _) in crate::world::box_edges(o, axes).iter() {
                        if let (Some(p), Some(q)) = (lens.project(*a), lens.project(*b)) {
                            painter.line_segment([p, q], Stroke::new(3.0, Color32::from_black_alpha(110)));
                            painter.line_segment([p, q], Stroke::new(1.5, theme::LIVE));
                        }
                    }
                }
            } else if let Some((lo, hi)) = self.editor.selected.and_then(|n| scene.bounds.get(&n)) {
                lens.cells(&painter, *lo, *hi, Stroke::new(1.5, theme::LIVE));
            }
            let dragging = self.moving.as_ref().and_then(|m| m.axis).map(|a| a.0);
            let hover = response.hover_pos();
            // The axes through the centre, on top of the voxels (as MagicaVoxel draws them), see
            // through (AXIS_ALPHA) unless hovered or dragged.
            for a in self.arrows(lens) {
                let hot = dragging == Some(a.axis) || (dragging.is_none() && hover.is_some_and(|p| a.near(p)));
                let alpha = if hot { 1.0 } else { AXIS_ALPHA };
                let c = if hot { Color32::from_rgb(0xff, 0xe0, 0x60) } else { AXIS_COLOURS[a.colour].gamma_multiply(alpha) };
                let dark = Color32::from_black_alpha(140).gamma_multiply(alpha);
                let dir = (a.to - a.from).normalized();
                let side = egui::vec2(-dir.y, dir.x);
                painter.line_segment([a.from, a.to], Stroke::new(5.0, dark));
                painter.line_segment([a.from, a.to], Stroke::new(2.5, c));
                // A small head past the plus end: which way is plus, and that it can be dragged.
                let tip = a.to + dir * 10.0;
                painter.add(egui::Shape::convex_polygon(vec![tip, a.to + side * 5.0, a.to - side * 5.0], c, Stroke::new(1.0, dark)));
            }
            if !self.editor.also.is_empty() {
                painter.text(lens.rect.right_top() + egui::vec2(-14.0, 12.0), egui::Align2::RIGHT_TOP, format!("{} objects selected", self.editor.also.len() + 1), egui::FontId::proportional(12.0), theme::LIVE);
            }
        }
        // The model being edited, the voxel selection, and the brush target.
        if let Some(e) = &self.editor.editing {
            if let Some((lo, hi)) = scene.bounds.get(&e.node) {
                // Over a soft dark line, so an empty model's box shows on any background.
                lens.cells(&painter, *lo, *hi, Stroke::new(2.5, Color32::from_black_alpha(90)));
                lens.cells(&painter, *lo, *hi, Stroke::new(1.0, theme::DIM));
            }
            // Selected voxels are drawn whitened by the Model view itself; just the count here.
            if !self.editor.selection.is_empty() {
                painter.text(lens.rect.right_top() + egui::vec2(-14.0, 12.0), egui::Align2::RIGHT_TOP, format!("{} selected", self.editor.selection.len()), egui::FontId::proportional(12.0), theme::INK);
            }
            if let Some(p) = response.hover_pos() {
                let (o, d) = lens.ray(p);
                if let (Some(t), Some(pl)) = (self.editor.target(&scene.baker, o, d), self.editor.edit_placement(&scene.baker)) {
                    // (Shift swaps Attach and Erase for the stroke; during it the tool already is.)
                    let tool = self.editor.tool_with(!self.editor.dragging() && ui.input(|i| i.modifiers.shift && !i.modifiers.alt));
                    let brush = self.editor.brush;
                    if brush == edit::Brush::Pattern && tool.draws() {
                        // Outline where the pattern would land.
                        let cells = self.editor.brush_cells(file, t);
                        if !cells.is_empty() {
                            let ws: Vec<[i32; 3]> = cells.iter().map(|c| transform_voxel(file, &pl, c[0], c[1], c[2])).collect();
                            let lo = [0, 1, 2].map(|i| ws.iter().map(|p| p[i]).min().unwrap());
                            let hi = [0, 1, 2].map(|i| ws.iter().map(|p| p[i]).max().unwrap());
                            lens.cells(&painter, lo, hi, Stroke::new(3.5, Color32::from_black_alpha(170)));
                            lens.cells(&painter, lo, hi, Stroke::new(1.5, theme::LIVE));
                        }
                    } else if tool.draws() && brush == edit::Brush::Voxel && self.editor.opts.size > 1 {
                        // A bigger Voxel brush also shows its whole footprint, in the tool's colour.
                        let local = if tool == edit::Tool::Attach { t.above() } else { t.hit };
                        let color = if tool == edit::Tool::Erase { Color32::from_rgb(0xf0, 0x60, 0x50) } else { theme::LIVE };
                        let axis = (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
                        // Surface: the box round the layer it would change (small brushes;
                        // big ones show the whole reach, as the other shapes do).
                        let surface = if self.editor.opts.surface && self.editor.opts.size <= 24 { self.editor.voxel_cells(file, local, axis, tool == edit::Tool::Attach) } else { vec![] };
                        let cells = if surface.is_empty() { self.editor.voxel_shape(local, axis) } else { surface };
                        let ws: Vec<[i32; 3]> = cells.iter().map(|c| transform_voxel(file, &pl, c[0], c[1], c[2])).collect();
                        let lo = [0, 1, 2].map(|i| ws.iter().map(|p| p[i]).min().unwrap());
                        let hi = [0, 1, 2].map(|i| ws.iter().map(|p| p[i]).max().unwrap());
                        // A dark edge under the colour keeps it visible on any palette colour.
                        lens.cells(&painter, lo, hi, Stroke::new(3.0, Color32::from_black_alpha(150)));
                        lens.cells(&painter, lo, hi, Stroke::new(1.0, color));
                    }
                    // The cursor itself: MagicaVoxel's red mark on the face under the pointer (the
                    // floor cell on an empty model). Not while a Box, Face or Geometry stroke or a
                    // transform is dragged out (the voxels being reshaped are the preview then), nor
                    // under a rectangle select.
                    let reshaping = (self.editor.dragging() && !(tool.draws() && brush == edit::Brush::Voxel)) || self.marquee.is_some();
                    if !reshaping {
                        lens.face_mark(&painter, crate::cursor::face_quad(&pl, file.models[pl.model].size, t.hit, t.normal));
                    }
                }
            }
        }
        // Where we are: Scene › group › model.
        let mut crumbs = vec![("Scene".to_string(), None::<usize>)];
        for (k, g) in self.editor.focus.iter().enumerate() {
            crumbs.push((edit::name_of(file, *g), Some(k)));
        }
        if let Some(e) = &self.editor.editing {
            crumbs.push((format!("{} (editing)", edit::name_of(file, e.node)), None));
        }
        let mut pos = lens.rect.left_top() + egui::vec2(14.0, 12.0);
        let mut go_to = None;
        let n = crumbs.len();
        for (i, (name, level)) in crumbs.into_iter().enumerate() {
            let last = i + 1 == n;
            let galley = painter.layout_no_wrap(name, egui::FontId::proportional(12.0), if last { theme::INK } else { theme::DIM });
            let r = Rect::from_min_size(pos, galley.size());
            painter.galley(pos, galley, theme::INK);
            if !last && ui.rect_contains_pointer(r) && ui.input(|i| i.pointer.primary_clicked()) {
                go_to = Some(level.map(|k| k + 1).unwrap_or(0));
            }
            pos.x = r.right() + 6.0;
            if !last {
                painter.text(pos, egui::Align2::LEFT_TOP, "›", egui::FontId::proportional(12.0), theme::DIM);
                pos.x += 12.0;
            }
        }
        let hint = if self.editor.editing.is_some() {
            "Left: brush · Right: rotate · Esc: done"
        } else {
            "Click: select what's under the pointer · Shift/Ctrl + click: add/remove · Drag on empty space: rectangle select · Drag a coloured axis: move along it · Double-click: open or edit"
        };
        painter.text(lens.rect.left_bottom() + egui::vec2(14.0, -12.0), egui::Align2::LEFT_BOTTOM, hint, egui::FontId::proportional(11.0), theme::DIM);
        if let Some(depth) = go_to {
            self.editor.editing = None;
            self.editor.focus.truncate(depth);
            self.editor.select_only(None);
            self.model_dirty = true;
        }
    }

    /// Send the voxel selection to the Model view when it changed (it outlines them in light or dark, whichever shows on the colour).
    fn update_selection_highlight(&mut self) {
        let Some(scene) = &self.scene else { return };
        let key = (self.editor.version, self.editor.editing.as_ref().map(|e| e.node), self.time);
        if self.sel_shown == Some(key) {
            return;
        }
        self.sel_shown = Some(key);
        let cells: Vec<[i32; 3]> = match self.editor.edit_placement(&scene.baker) {
            Some(pl) if !self.editor.selection.is_empty() => {
                let file = &scene.baker.file;
                self.editor.selection.iter().map(|c| transform_voxel(file, &pl, c[0], c[1], c[2])).collect()
            }
            _ => vec![],
        };
        self.renderer.set_selection(&cells);
        // While editing a model, only its own voxels are bright: other objects inside its box
        // are dimmed like those outside, so they don't look editable.
        let own: Option<Vec<[i32; 3]>> = match (&self.editor.editing, self.editor.edit_placement(&scene.baker)) {
            // (With no other object's box reaching into its own there is nothing to tell apart, and
            // listing a big model's voxels on every step of a stroke is slow.)
            (Some(_), Some(_)) if self.editor.alone(&scene.baker) => None,
            (Some(e), Some(pl)) => {
                let file = &scene.baker.file;
                Some(file.models[e.model].voxels.iter().map(|v| transform_voxel(file, &pl, v[0] as i32, v[1] as i32, v[2] as i32)).collect())
            }
            _ => None,
        };
        self.renderer.set_focus_cells(own.as_deref());
        self.model_dirty = true;
    }

    /// The edited model's voxels that a screen rectangle takes: every one with any part inside
    /// it, all the way through the model (marquee.rs).
    fn voxels_in(&self, lens: &Lens, r: Rect) -> Vec<[i32; 3]> {
        let Some(scene) = &self.scene else { return vec![] };
        let (Some(e), Some(pl)) = (&self.editor.editing, self.editor.edit_placement(&scene.baker)) else { return vec![] };
        crate::marquee::voxels_in(lens, r, &scene.baker.file, e.model, &pl)
    }

    /// The objects in the open group (or at the top level) that a screen rectangle takes: those
    /// with a voxel you can see inside it, or, with no voxels, whose box meets it (marquee.rs).
    /// Hidden and locked ones are left out.
    fn objects_in(&self, lens: &Lens, r: Rect) -> Vec<i32> {
        let Some(scene) = &self.scene else { return vec![] };
        let file = &scene.baker.file;
        let g = &scene.baker.grid;
        let grid = (g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1));
        let solid = |c: [i32; 3]| (0..3).all(|i| c[i] >= grid.0[i] && c[i] <= grid.1[i]) && g.get((c[0] - grid.0[0]) as usize, (c[1] - grid.0[1]) as usize, (c[2] - grid.0[2]) as usize) != 0;
        let focus = &self.editor.focus;
        // Each model under the object at this level that it belongs to.
        let mut places: std::collections::HashMap<i32, Vec<magic_prism::scene::Placed>> = Default::default();
        for (path, p) in magic_prism::scene::placements(file, scene.baker.time) {
            if path.len() > focus.len() && path[..focus.len()] == focus[..] {
                places.entry(path[focus.len()]).or_default().push(p);
            }
        }
        crate::objects::children_at(file, focus)
            .into_iter()
            .filter(|n| !crate::objects::is_hidden(file, *n) && !self.editor.locked(file, *n))
            .filter(|n| {
                let Some(b) = scene.bounds.get(n) else { return false };
                crate::marquee::object_in(lens, r, file, places.get(n).map_or(&[][..], |v| &v[..]), *b, grid, &solid)
            })
            .collect()
    }

    /// The move handles for the selected objects: their centre axes (see `selected_frame` and
    /// `handles`).
    fn arrows(&self, lens: &Lens) -> Vec<Arrow> {
        self.selected_frame().map(|f| handles(lens, f)).unwrap_or_default()
    }

    /// The selected objects' box as a first corner and three sides (world vectors), in the world
    /// view: one model's own box, following its rotation and the frame's pose; otherwise (a
    /// group, or several objects) the box round them all, along the world axes.
    fn selected_frame(&self) -> Option<([f64; 3], [[f64; 3]; 3])> {
        let scene = self.scene.as_ref()?;
        if self.editor.editing.is_some() {
            return None;
        }
        let objs = self.editor.objects();
        if objs.len() == 1 {
            let file = &scene.baker.file;
            if let Some(p) = self.selected_path().and_then(|path| crate::world::model_placement(file, &path, self.time)) {
                return Some(crate::world::model_frame(&p.rotation, p.translation, file.models[p.model].size));
            }
        }
        let boxes: Vec<_> = objs.iter().filter_map(|n| scene.bounds.get(n).copied()).collect();
        let lo = [0, 1, 2].map(|i| boxes.iter().map(|b| b.0[i]).min());
        let hi = [0, 1, 2].map(|i| boxes.iter().map(|b| b.1[i]).max());
        Some(crate::world::cells_frame([lo[0]?, lo[1]?, lo[2]?], [hi[0]?, hi[1]?, hi[2]?]))
    }

    /// Every other object at this level as a faint box (the Frame switch), so empty and far
    /// objects can be found. While editing, only with Background on (the others are shown). In
    /// the world view an object with no voxels (an empty model, or a group of only empty models)
    /// has its box even with Frame off: without it there would be nothing of it to see or click.
    fn object_frames(&self, painter: &egui::Painter, lens: &Lens) {
        let Some(scene) = &self.scene else { return };
        let editing = self.editor.editing.as_ref().map(|e| e.node);
        let all = crate::world::frames_shown(&self.settings, editing.is_some());
        if !all && editing.is_some() {
            return;
        }
        let file = &scene.baker.file;
        let skip: std::collections::HashSet<i32> = if editing.is_some() { editing.into_iter().collect() } else { self.editor.objects().into_iter().collect() };
        for n in crate::objects::children_at(file, &self.editor.focus) {
            // Hidden objects have no bounds.
            if let Some((lo, hi)) = scene.bounds.get(&n).filter(|_| !skip.contains(&n)) {
                if all || crate::world::frame_drawn(&self.settings, false, !crate::world::has_voxels(file, n, self.time)) {
                    lens.faint_cells(painter, *lo, *hi);
                }
            }
        }
    }
}

/// Width of the Render view's rulers.
const RULER: f32 = 18.0;

/// Pixel rulers along the top and left of the render `image` (output size `out`), in output
/// pixels: a tick every few pixels and a number every fifth tick, the pointer marked on both,
/// and its pixel read out in the corner.
fn draw_ruler(ui: &egui::Ui, image: Rect, out: (u32, u32), pointer: Option<Pos2>) {
    let p = ui.painter();
    let scale = image.width() / out.0 as f32;
    let step = [1u32, 2, 5, 10, 20, 50, 100, 200, 500, 1000].into_iter().find(|s| *s as f32 * scale >= 8.0).unwrap_or(1000);
    let top = Rect::from_min_max(Pos2::new(image.left(), image.top() - RULER), Pos2::new(image.right(), image.top()));
    let left = Rect::from_min_max(Pos2::new(image.left() - RULER, image.top()), Pos2::new(image.left(), image.bottom()));
    let corner = Rect::from_min_max(Pos2::new(image.left() - RULER, image.top() - RULER), image.min);
    for r in [top, left, corner] {
        p.rect_filled(r, 0.0, theme::SLAB);
    }
    let font = egui::FontId::proportional(9.0);
    let (major, minor) = (theme::DIM, theme::DIM.gamma_multiply(0.55));
    let mut px = 0;
    while px <= out.0 {
        let x = image.left() + px as f32 * scale;
        let big = px % (step * 5) == 0;
        p.line_segment([Pos2::new(x, top.bottom() - if big { 12.0 } else { 6.0 }), Pos2::new(x, top.bottom())], Stroke::new(1.0, if big { major } else { minor }));
        if big {
            p.text(Pos2::new(x + 2.0, top.top() + 1.0), egui::Align2::LEFT_TOP, px.to_string(), font.clone(), major);
        }
        px += step;
    }
    let mut py = 0;
    while py <= out.1 {
        let y = image.top() + py as f32 * scale;
        let big = py % (step * 5) == 0;
        p.line_segment([Pos2::new(left.right() - if big { 12.0 } else { 6.0 }, y), Pos2::new(left.right(), y)], Stroke::new(1.0, if big { major } else { minor }));
        if big {
            // Numbers read upwards along the left edge.
            let g = ui.painter().layout_no_wrap(py.to_string(), font.clone(), major);
            let at = Pos2::new(left.left() + 1.0, y + 2.0 + g.size().x);
            p.add(egui::epaint::TextShape::new(at, g, major).with_angle(-std::f32::consts::FRAC_PI_2));
        }
        py += step;
    }
    p.text(corner.center(), egui::Align2::CENTER_CENTER, "px", font.clone(), major);
    if let Some(c) = pointer.filter(|c| image.contains(*c)) {
        p.line_segment([Pos2::new(c.x, top.top()), Pos2::new(c.x, top.bottom())], Stroke::new(1.5, theme::LIVE));
        p.line_segment([Pos2::new(left.left(), c.y), Pos2::new(left.right(), c.y)], Stroke::new(1.5, theme::LIVE));
        let at = [((c.x - image.left()) / scale).floor() as i32, ((c.y - image.top()) / scale).floor() as i32];
        let label = format!("{}, {}", at[0].clamp(0, out.0 as i32 - 1), at[1].clamp(0, out.1 as i32 - 1));
        let g = p.layout_no_wrap(label, egui::FontId::proportional(10.0), theme::INK);
        let r = Rect::from_min_size(image.min + egui::vec2(4.0, 4.0), g.size() + egui::vec2(8.0, 4.0));
        p.rect_filled(r, 3.0, theme::SLAB.gamma_multiply(0.9));
        p.galley(r.min + egui::vec2(4.0, 2.0), g, theme::INK);
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    /// An orthographic camera looking at the world's 0, 0, 0 from above and to the side, at
    /// `per` screen points per voxel, over a 1000 × 800 viewport.
    fn ortho(per: f64) -> Lens {
        let n = |v: [f64; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / l)
        };
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let forward = n([-0.6, 0.8, -0.5]);
        let right = n(cross(forward, [0.0, 0.0, 1.0]));
        let up = cross(right, forward);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0));
        let cam = Camera { position: forward.map(|v| -500.0 * v), forward, right, up, scale: 400.0 / per, orthographic: true, aperture: 0.0, focus_distance: 1.0, ..Default::default() };
        Lens { cam, rect }
    }

    /// The move handles are the selected box's axes through its centre: a turned model's X handle
    /// runs along world Y from face to face, centred on the box's middle, and a press on it
    /// takes it; a press at the box's first corner (where the old edge handles started) takes
    /// none.
    #[test]
    fn the_move_handles_are_the_centre_axes() {
        let lens = ortho(10.0);
        // A 20 × 12 × 8 model turned a quarter about Z: model X along world +Y.
        let frame = ([30.0, -20.0, 0.0], [[0.0, 20.0, 0.0], [-12.0, 0.0, 0.0], [0.0, 0.0, 8.0]]);
        let hs = handles(&lens, frame);
        assert_eq!(hs.len(), 3);
        let centre = lens.project([24.0, -10.0, 4.0]).unwrap();
        let lines = crate::world::centre_axes(frame.0, frame.1);
        for h in &hs {
            assert!((h.from + (h.to - h.from) / 2.0).distance(centre) < 0.01, "handle {} centred", h.colour);
            assert!(h.from.distance(lens.project(lines[h.colour].0).unwrap()) < 0.01);
            assert!(h.to.distance(lens.project(lines[h.colour].1).unwrap()) < 0.01, "plus end last");
        }
        assert_eq!(hs.iter().map(|h| (h.colour, h.axis)).collect::<Vec<_>>(), vec![(0, 1), (1, 0), (2, 2)]);
        // Presses on each axis, near its plus end, take that axis.
        for k in 0..3 {
            let (a, b) = lines[k];
            let p = lens.project([0, 1, 2].map(|j| a[j] + (b[j] - a[j]) * 0.83)).unwrap();
            assert_eq!(grab(handles(&lens, frame), p).map(|h| h.colour), Some(k), "axis {k}");
            // On the minus half too: the whole line is the handle.
            let q = lens.project([0, 1, 2].map(|j| a[j] + (b[j] - a[j]) * 0.17)).unwrap();
            assert_eq!(grab(handles(&lens, frame), q).map(|h| h.colour), Some(k), "axis {k}, minus half");
        }
        // The arrowhead past the plus end still counts.
        let h = &hs[0];
        assert_eq!(grab(handles(&lens, frame), h.to + (h.to - h.from).normalized() * 8.0).map(|h| h.colour), Some(0));
        // Nothing at the box's first corner.
        let corner = lens.project(frame.0).unwrap();
        assert!(grab(handles(&lens, frame), corner).is_none());
        // Dragging along a handle moves along its world axis: one voxel's worth of screen.
        let one = lens.project([24.0, -9.0, 4.0]).unwrap() - centre;
        assert!((hs[0].per_voxel - one).length() < 0.01);
    }

    /// A tiny object's handles are still ARROW_MIN long on screen, centred on its middle.
    #[test]
    fn a_tiny_objects_handles_are_long_enough_to_grab() {
        let lens = ortho(4.0);
        let frame = crate::world::cells_frame([5, 5, 0], [5, 5, 0]);
        let hs = handles(&lens, frame);
        assert_eq!(hs.len(), 3);
        let centre = lens.project([5.5, 5.5, 0.5]).unwrap();
        for h in &hs {
            assert!(((h.to - h.from).length() - ARROW_MIN).abs() < 0.01, "{}", (h.to - h.from).length());
            assert!((h.from + (h.to - h.from) / 2.0).distance(centre) < 0.01);
        }
        // Zoomed in, a big one's handles are its real length.
        let lens = ortho(100.0);
        for h in handles(&lens, frame) {
            assert!((h.to - h.from).length() > ARROW_MIN);
        }
    }

    fn button(x: f32, y: f32, button: PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: Pos2::new(x, y), button, pressed, modifiers: Default::default() }
    }

    /// The brushes get every place the mouse reported while the button was down, joined from
    /// frame to frame, the first few points before egui calls it a drag and the last ones in the
    /// frame the button is let go included.
    #[test]
    fn the_whole_way_of_a_drag_is_kept() {
        let ctx = egui::Context::default();
        let mut held = Held::default();
        let (mut got, mut starts, mut time) = (vec![], 0, 0.0);
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.016;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), events, time: Some(time), ..Default::default() };
            let mut path = vec![];
            let _ = ctx.run_ui(input, |ui| {
                let r = ui.allocate_rect(ui.max_rect(), Sense::click_and_drag());
                ui.input(|i| held.follow(&i.events, i.pointer.primary_down()));
                held.note(&r, ui.input(|i| i.pointer.primary_released()));
                if r.drag_started_by(PointerButton::Primary) || held.flicked {
                    starts += 1;
                    path = held.take();
                } else if r.dragged_by(PointerButton::Primary) || r.drag_stopped() {
                    path = held.take();
                }
            });
            got.push(path.iter().map(|p| p[0]).collect::<Vec<_>>());
        };
        let to = |x: f32| egui::Event::PointerMoved(Pos2::new(x, 50.0));
        frame(vec![to(90.0)]);
        frame(vec![button(100.0, 50.0, PointerButton::Primary, true)]);
        frame(vec![to(102.0)]);
        frame(vec![to(120.0), to(160.0)]);
        frame(vec![to(300.0), to(420.0)]);
        frame(vec![to(500.0), button(510.0, 50.0, PointerButton::Primary, false), to(600.0)]);
        frame(vec![to(700.0)]);
        // A flick that is over by the next frame, then a click, which is no drag.
        frame(vec![button(100.0, 80.0, PointerButton::Primary, true)]);
        frame(vec![to(200.0), button(300.0, 50.0, PointerButton::Primary, false)]);
        frame(vec![button(400.0, 300.0, PointerButton::Primary, true)]);
        frame(vec![button(400.0, 300.0, PointerButton::Primary, false)]);
        assert_eq!(starts, 2);
        assert_eq!(got.concat(), vec![100.0, 102.0, 120.0, 160.0, 160.0, 300.0, 420.0, 420.0, 500.0, 510.0, 100.0, 200.0, 300.0]);
    }

    #[test]
    fn a_press_brings_its_own_position() {
        // A click that arrives with no pointer movement before it, and the pointer gone after.
        let events = [button(300.0, 200.0, PointerButton::Primary, true), button(300.0, 200.0, PointerButton::Primary, false), egui::Event::PointerGone];
        assert_eq!(press_in(&events), Some(Pos2::new(300.0, 200.0)));
        // Other buttons, releases and moves aren't presses.
        assert_eq!(press_in(&[egui::Event::PointerMoved(Pos2::new(5.0, 5.0)), button(1.0, 2.0, PointerButton::Secondary, true), button(3.0, 4.0, PointerButton::Primary, false)]), None);
        // Two presses in one (slow) frame: the last.
        assert_eq!(press_in(&[button(1.0, 1.0, PointerButton::Primary, true), button(1.0, 1.0, PointerButton::Primary, false), button(9.0, 9.0, PointerButton::Primary, true)]), Some(Pos2::new(9.0, 9.0)));
    }

    #[test]
    fn a_click_is_where_the_button_went_down() {
        let (press, elsewhere) = (Pos2::new(300.0, 200.0), Pos2::new(10.0, 700.0));
        // No hover at all (touch, tablet, a click sent by a program): still picked, at the press.
        assert_eq!(click_pos(true, Some(press), None, None), Some(press));
        // The pointer already somewhere else when the frame is drawn: the press, not there.
        assert_eq!(click_pos(true, Some(press), Some(elsewhere), Some(elsewhere)), Some(press));
        // Not a click (hovering, dragging): where the pointer is, as before.
        assert_eq!(click_pos(false, Some(press), Some(elsewhere), None), Some(elsewhere));
        assert_eq!(click_pos(false, Some(press), None, Some(elsewhere)), Some(elsewhere));
        assert_eq!(click_pos(false, Some(press), None, None), None);
    }

    #[test]
    fn the_press_is_remembered_until_its_click_has_been_seen() {
        let p = Pos2::new(300.0, 200.0);
        // Down in one frame, held, let go in a later one (the click's frame), then forgotten.
        let mut at = press_kept(None, Some(p), true);
        at = press_kept(at, None, true);
        assert_eq!(at, Some(p));
        at = press_kept(at, None, true);
        assert_eq!(at, Some(p));
        assert_eq!(press_kept(at, None, false), None);
        // Down and up within one frame: there for that frame.
        assert_eq!(press_kept(None, Some(p), true), Some(p));
        // A new press replaces an old one.
        assert_eq!(press_kept(Some(p), Some(Pos2::new(1.0, 1.0)), true), Some(Pos2::new(1.0, 1.0)));
    }

    /// The whole way through egui: one frame holding only a press and a release (no move before
    /// them) is reported as a click on the view, with nothing to say where but the press.
    #[test]
    fn egui_reports_a_click_that_had_no_hover_first() {
        let ctx = egui::Context::default();
        let mut seen = None;
        let frame = |events: Vec<egui::Event>, seen: &mut Option<(bool, Option<Pos2>)>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let press = ui.input(|i| press_in(&i.events));
                let response = ui.allocate_rect(ui.available_rect_before_wrap(), Sense::click_and_drag());
                if response.clicked_by(PointerButton::Primary) {
                    *seen = Some((true, click_pos(true, press, response.hover_pos(), None)));
                }
            });
            out.textures_delta.clear();
        };
        // A first frame so the view exists, with the pointer never seen.
        frame(vec![], &mut seen);
        frame(vec![button(300.0, 200.0, PointerButton::Primary, true), button(300.0, 200.0, PointerButton::Primary, false), egui::Event::PointerGone], &mut seen);
        frame(vec![], &mut seen);
        assert_eq!(seen, Some((true, Some(Pos2::new(300.0, 200.0)))));
        // Down, up and already moved away within one frame (a slow frame, or a program doing the
        // clicking): egui's own pointer position is the far corner by then; the press is not.
        seen = None;
        frame(vec![button(120.0, 80.0, PointerButton::Primary, true), button(120.0, 80.0, PointerButton::Primary, false), egui::Event::PointerMoved(Pos2::new(700.0, 500.0))], &mut seen);
        assert_eq!(seen, Some((true, Some(Pos2::new(120.0, 80.0)))));
    }
}

#[cfg(test)]
mod stall_tests {
    use magic_prism::materials::build_material_table;
    use magic_prism::renderer::Renderer;
    use magic_prism::scene::SceneBaker;
    use magic_prism::settings::{self, Snapshot};
    use serde_json::json;

    /// A scene on the renderer, as `finish_loading` does it; its ground height.
    fn load(r: &mut Renderer, bytes: &[u8]) -> f64 {
        let baker = SceneBaker::new(magic_prism::vox::parse(bytes).unwrap(), 0).unwrap();
        r.set_scene(&baker.grid, &build_material_table(&baker.file)).unwrap();
        r.samples = 0;
        baker.grid.origin[2] as f64
    }

    /// One Render view frame as `viewport` draws it: size, trace, present, and whether egui has
    /// to be pointed at the output texture again.
    fn render_view_frame(r: &mut Renderer, s: &Snapshot, ground: f64, shown: &mut crate::app::Shown) -> bool {
        let (w, h) = settings::output_size(s);
        r.resize(w, h);
        r.trace(&settings::frame(s, ground), 4);
        r.present(&settings::post(s));
        r.wait();
        let view = r.output_view().unwrap();
        let stale = shown.stale(view.texture(), (w, h));
        if stale {
            shown.id.get_or_insert(eframe::egui::TextureId::User(1));
            shown.size = (w, h);
            shown.texture = Some(view.texture().clone());
        }
        stale
    }

    /// Tim's sequence (0.14.4): a scene in the Render view, an animation export, Ctrl+N, the
    /// assistant's render_preview, back to the Render view. The view kept showing the old
    /// picture: render_preview had left a new output texture of the same size, and the view only
    /// pointed egui at a new texture when the size changed.
    /// Needs a GPU (or a software one): cargo test -p magic-mirror -- --ignored
    #[test]
    #[ignore]
    fn the_render_view_shows_the_new_scene_after_an_export_and_a_preview() {
        let mut r = Renderer::new().unwrap();
        let mut s = crate::schema::defaults();
        s.set("out.resolution", json!("48x64"));
        s.set("out.previewScale", json!(1.0));
        let city = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let ground = load(&mut r, &city);
        let mut shown = crate::app::Shown::default();
        assert!(render_view_frame(&mut r, &s, ground, &mut shown), "the first frame registers the texture");
        assert!(!render_view_frame(&mut r, &s, ground, &mut shown), "then it stays");
        let first = r.read_pixels(&settings::post(&s));
        // Render animation of two tiny frames (its own GPU device and thread).
        let dir = std::env::temp_dir().join("mm-stall-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut e = crate::export::Export::start(city.clone(), Snapshot(s.0.clone()), None, crate::export::Target::Animation { dir: dir.clone(), name: "t".into(), first: 0, last: 1 }, 2);
        let done = loop {
            if let Some(d) = e.poll() {
                break d;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert!(done.is_ok(), "{done:?}");
        // Ctrl+N: a new scene, while in the Model view.
        let ground = load(&mut r, &magic_prism::vox_write::new_scene());
        crate::camera::frame_box(&mut s, [-20.0, -20.0, 0.0], [20.0, 20.0, 40.0], 0.75);
        // The assistant's render_preview, at its own size and back.
        let full = settings::output_size(&s);
        let (pw, ph, px) = crate::tools::preview_pixels(&mut r, &settings::frame(&s, ground), &settings::post(&s), 4, full, 32, full);
        assert_eq!((pw, ph, px.len()), (24, 32, 24 * 32 * 4));
        // Back in the Render view: same size as before, but a new texture to show.
        assert_eq!(shown.size, settings::output_size(&s));
        assert!(render_view_frame(&mut r, &s, ground, &mut shown), "the Render view must show the renderer's new output texture");
        assert!(r.samples > 0, "the render runs");
        let now = r.read_pixels(&settings::post(&s));
        assert!(now != first, "the new scene is drawn");
        assert!(!render_view_frame(&mut r, &s, ground, &mut shown));
    }
}

/// Pictures of the Model view's object boxes, selected axes, shadows and Background, and the
/// cost of Shadows on a big scene. Needs a GPU (or a software one):
/// cargo test -p magic-mirror world_shots -- --ignored --nocapture
/// The boxes and axes are egui lines over the image in the app; here they are drawn into the
/// PNG the same way (same corners, colours and widths), so the pictures show what the window does.
#[cfg(test)]
mod world_shots {
    use super::{Lens, AXIS_ALPHA, AXIS_COLOURS};
    use crate::world;
    use eframe::egui::{Color32, Pos2, Rect};
    use magic_prism::materials::build_material_table;
    use magic_prism::renderer::Renderer;
    use magic_prism::scene::{placements, transform_voxel, SceneBaker};
    use magic_prism::settings::{self, Snapshot};
    use magic_prism::vox::{self, Node, VoxFile};
    use serde_json::json;
    use std::time::Instant;

    const W: u32 = 960;
    const H: u32 = 600;

    fn out_dir() -> std::path::PathBuf {
        let d = std::path::PathBuf::from("/tmp/mm-world-shots");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A line `width` points wide in colour `c` (straight alpha), into RGBA8 pixels.
    fn line(px: &mut [u8], a: Pos2, b: Pos2, width: f32, c: Color32) {
        let r = width / 2.0;
        let n = ((b - a).length() * 2.0).ceil().max(1.0) as i32;
        let [cr, cg, cb, ca] = c.to_srgba_unmultiplied();
        let mut done = std::collections::HashSet::new();
        for k in 0..=n {
            let p = a + (b - a) * (k as f32 / n as f32);
            for y in (p.y - r).floor() as i32..=(p.y + r).ceil() as i32 {
                for x in (p.x - r).floor() as i32..=(p.x + r).ceil() as i32 {
                    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 || Pos2::new(x as f32 + 0.5, y as f32 + 0.5).distance(p) > r.max(0.5) || !done.insert((x, y)) {
                        continue;
                    }
                    let i = (y as usize * W as usize + x as usize) * 4;
                    let al = ca as f32 / 255.0;
                    for (j, v) in [cr, cg, cb].into_iter().enumerate() {
                        px[i + j] = (px[i + j] as f32 * (1.0 - al) + v as f32 * al).round() as u8;
                    }
                }
            }
        }
    }

    fn seg(px: &mut [u8], lens: &Lens, a: [f64; 3], b: [f64; 3], width: f32, c: Color32) {
        if let (Some(p), Some(q)) = (lens.project(a), lens.project(b)) {
            line(px, p, q, width, c);
        }
    }

    fn cells(px: &mut [u8], lens: &Lens, lo: [i32; 3], hi: [i32; 3], width: f32, c: Color32) {
        let (o, axes) = world::cells_frame(lo, hi);
        for (a, b, _) in world::box_edges(o, axes) {
            seg(px, lens, a, b, width, c);
        }
    }

    /// The faint box of an unselected object (Lens::faint_cells).
    fn faint(px: &mut [u8], lens: &Lens, lo: [i32; 3], hi: [i32; 3]) {
        cells(px, lens, lo, hi, 2.5, Color32::from_black_alpha(70));
        cells(px, lens, lo, hi, 1.0, Color32::from_white_alpha(90));
    }

    /// The selected model as `overlays` draws it now: its box along its own axes (all 12 edges
    /// in the selection colour), and its X, Y, Z axes through the centre in the axis colours at
    /// AXIS_ALPHA, with a small head at the plus end (`hot`: that axis hovered, drawn opaque).
    fn selected_now(px: &mut [u8], lens: &Lens, o: [f64; 3], axes: [[f64; 3]; 3], hot: Option<usize>) {
        for (a, b, _) in world::box_edges(o, axes) {
            seg(px, lens, a, b, 3.0, Color32::from_black_alpha(110));
            seg(px, lens, a, b, 1.5, crate::theme::LIVE);
        }
        for h in super::handles(lens, (o, axes)) {
            let is_hot = hot == Some(h.colour);
            let alpha = if is_hot { 1.0 } else { AXIS_ALPHA };
            let c = if is_hot { Color32::from_rgb(0xff, 0xe0, 0x60) } else { AXIS_COLOURS[h.colour].gamma_multiply(alpha) };
            let dark = Color32::from_black_alpha(140).gamma_multiply(alpha);
            let (p, q) = (h.from, h.to);
            line(px, p, q, 5.0, dark);
            line(px, p, q, 2.5, c);
            let dir = (q - p).normalized();
            let side = eframe::egui::vec2(-dir.y, dir.x);
            // The head, filled with lines that don't overlap (so its alpha is the line's).
            let tip = q + dir * 10.0;
            let mut head = std::collections::HashSet::new();
            for y in (q.y.min(tip.y) - 6.0) as i32..=(q.y.max(tip.y) + 6.0) as i32 {
                for x in (q.x.min(tip.x) - 6.0) as i32..=(q.x.max(tip.x) + 6.0) as i32 {
                    let r = Pos2::new(x as f32 + 0.5, y as f32 + 0.5) - q;
                    let (along, across) = (r.dot(dir), r.dot(side).abs());
                    if (0.0..=10.0).contains(&along) && across <= 5.0 * (1.0 - along / 10.0) {
                        head.insert((x, y));
                    }
                }
            }
            for (x, y) in head {
                let at = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                line(px, at, at, 1.0, c);
            }
        }
    }

    /// The selected object as it was drawn before (0.14.9): its world box, and three 72-point
    /// arrows from its middle along the world axes.
    fn selected_before(px: &mut [u8], lens: &Lens, lo: [i32; 3], hi: [i32; 3]) {
        cells(px, lens, lo, hi, 1.5, crate::theme::LIVE);
        let c = [0, 1, 2].map(|i| (lo[i] as f64 + hi[i] as f64 + 1.0) / 2.0);
        let Some(from) = lens.project(c) else { return };
        for axis in 0..3 {
            let mut e = c;
            e[axis] += 1.0;
            let Some(p) = lens.project(e) else { continue };
            let to = from + (p - from).normalized() * 72.0;
            line(px, from, to, 7.0, Color32::from_black_alpha(140));
            line(px, from, to, 4.5, AXIS_COLOURS[axis]);
        }
    }

    struct Shot {
        r: Renderer,
        baker: SceneBaker,
        s: Snapshot,
    }

    impl Shot {
        fn new(file: VoxFile) -> Shot {
            let mut r = Renderer::new().unwrap();
            let baker = SceneBaker::new(file, 0).unwrap();
            r.set_scene(&baker.grid, &build_material_table(&baker.file)).unwrap();
            // (draw_model needs the Render view's buffers to exist, as they do in the app.)
            r.resize(64, 64);
            r.resize_model(W, H);
            let mut s = crate::schema::defaults();
            let g = &baker.grid;
            let hi = [0, 1, 2].map(|i| (g.origin[i] + g.dims[i] as i32) as f64);
            crate::camera::frame_box(&mut s, g.origin.map(|v| v as f64), hi, W as f64 / H as f64);
            Shot { r, baker, s }
        }

        fn ground(&self) -> f64 {
            self.baker.grid.origin[2] as f64
        }

        fn lens(&self) -> Lens {
            Lens { cam: crate::camera::frame(&self.s, self.ground()).camera, rect: Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(W as f32, H as f32)) }
        }

        /// One Model view frame as `viewport` draws it, optionally editing `edit` (a level node).
        fn draw(&mut self, edit: Option<i32>) -> Vec<u8> {
            let editing = edit.is_some();
            let mut focus = None;
            let mut own = None;
            if let Some(n) = edit {
                let (lo, hi) = magic_prism::scene::node_bounds(&self.baker.file, 0)[&n];
                focus = Some((lo.map(|v| v as f32), hi.map(|v| v as f32)));
                let file = &self.baker.file;
                let (_, p) = placements(file, 0).into_iter().find(|(path, _)| path.last() == Some(&n)).unwrap();
                own = Some(file.models[p.model].voxels.iter().map(|v| transform_voxel(file, &p, v[0] as i32, v[1] as i32, v[2] as i32)).collect::<Vec<_>>());
            }
            self.r.set_focus_cells(own.as_deref());
            let hide = world::model_view_bits(&self.s, editing);
            self.r.draw_model(&crate::camera::frame(&self.s, self.ground()), focus, hide);
            self.r.wait();
            self.r.read_model_pixels().unwrap().2
        }

        /// Seconds per Model view frame, over `n` frames.
        fn time(&mut self, n: u32) -> f64 {
            self.draw(None);
            let t = Instant::now();
            for _ in 0..n {
                let hide = world::model_view_bits(&self.s, false);
                self.r.draw_model(&crate::camera::frame(&self.s, self.ground()), None, hide);
                self.r.wait();
            }
            t.elapsed().as_secs_f64() / n as f64
        }
    }

    fn save(name: &str, px: &[u8]) -> std::path::PathBuf {
        let p = out_dir().join(name);
        std::fs::write(&p, magic_prism::renderer::encode_png(W, H, px).unwrap()).unwrap();
        println!("wrote {}", p.display());
        p
    }

    /// 03-rotations.vox with an empty model and a white block added beside it.
    fn scene() -> (VoxFile, i32, i32, i32) {
        let mut file = vox::parse(&std::fs::read("../../test-scenes/03-rotations.vox").unwrap()).unwrap();
        let b = magic_prism::scene::animation_bounds(&file).unwrap();
        let empty = crate::objects::add_model(&mut file, &[], [12, 12, 12], [b.1[0] + 12, b.0[1] + 8, b.0[2]], 0).unwrap();
        let white = crate::objects::add_model(&mut file, &[], [10, 10, 6], [b.1[0] + 12, b.1[1] - 6, b.0[2]], 0).unwrap();
        // The brightest palette colour.
        let lum = |c: [u8; 4]| c[0] as u32 * 2 + c[1] as u32 * 7 + c[2] as u32;
        let bright = (1..256).max_by_key(|&i| lum(file.palette[i])).unwrap() as u8;
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..10u8).flat_map(|x| (0..10u8).flat_map(move |y| (0..6u8).map(move |z| [x, y, z, bright]))).collect();
        // The rotated model to select: the first top-level object with a turn.
        let top = crate::objects::children_at(&file, &[]);
        let turned = top
            .iter()
            .copied()
            .find(|n| matches!(file.nodes.get(n), Some(Node::Transform { frames, .. }) if frames[0].rotation != magic_prism::vox::IDENTITY) && crate::objects::shape_of(&file, *n).is_some())
            .unwrap_or(top[0]);
        (file, empty, white, turned)
    }

    #[test]
    #[ignore]
    fn world_shots() {
        let (file, empty, white, turned) = scene();
        let mut shot = Shot::new(file);
        let lens = shot.lens();
        let file = shot.baker.file.clone();
        let bounds = magic_prism::scene::node_bounds(&file, 0);
        let top = crate::objects::children_at(&file, &[]);
        let p = world::model_placement(&file, &[turned], 0).unwrap();
        let (o, axes) = world::model_frame(&p.rotation, p.translation, file.models[p.model].size);
        println!("selected {} rotation {:?}; axes {axes:?}", crate::edit::name_of(&file, turned), p.rotation);

        // Before: what 0.14.9 drew with the rotated model selected.
        let mut px = shot.draw(None);
        let (lo, hi) = bounds[&turned];
        selected_before(&mut px, &lens, lo, hi);
        save("1-before-selected.png", &px);

        // After: every other object's faint box, the selected model's box and centre axes.
        let base = shot.draw(None);
        let mut px = base.clone();
        for n in &top {
            if *n != turned {
                if let Some((lo, hi)) = bounds.get(n) {
                    faint(&mut px, &lens, *lo, *hi);
                }
            }
        }
        selected_now(&mut px, &lens, o, axes, None);
        save("2-after-selected-frames.png", &px);

        // Shadows on.
        shot.s.set("view.shadows", json!(true));
        let shadowed = shot.draw(None);
        assert!(shadowed != base, "shadows change the picture");
        let darker = base.chunks(4).zip(shadowed.chunks(4)).filter(|(a, b)| (b[0] as i32 + b[1] as i32 + b[2] as i32) + 6 < (a[0] as i32 + a[1] as i32 + a[2] as i32)).count();
        let lighter = base.chunks(4).zip(shadowed.chunks(4)).filter(|(a, b)| (b[0] as i32 + b[1] as i32 + b[2] as i32) > (a[0] as i32 + a[1] as i32 + a[2] as i32) + 6).count();
        println!("shadows darken {darker} pixels, lighten {lighter}");
        assert!(darker > 1000 && lighter == 0);
        let mut px = shadowed.clone();
        for n in &top {
            if *n != turned {
                if let Some((lo, hi)) = bounds.get(n) {
                    faint(&mut px, &lens, *lo, *hi);
                }
            }
        }
        selected_now(&mut px, &lens, o, axes, None);
        save("3-after-shadows.png", &px);
        shot.s.set("view.shadows", json!(false));

        // Editing the white block: Background on (others dimmed, their boxes shown) and off.
        let on = shot.draw(Some(white));
        let mut px = on.clone();
        for n in &top {
            if *n != white {
                if let Some((lo, hi)) = bounds.get(n) {
                    faint(&mut px, &lens, *lo, *hi);
                }
            }
        }
        let (lo, hi) = bounds[&white];
        cells(&mut px, &lens, lo, hi, 2.5, Color32::from_black_alpha(90));
        cells(&mut px, &lens, lo, hi, 1.0, crate::theme::DIM);
        save("4-editing-background-on.png", &px);
        shot.s.set("view.background", json!(false));
        let off = shot.draw(Some(white));
        // The world view isn't affected by Background.
        assert!(shot.draw(None) == base, "Background off changes nothing outside editing");
        let mut px = off.clone();
        cells(&mut px, &lens, lo, hi, 2.5, Color32::from_black_alpha(90));
        cells(&mut px, &lens, lo, hi, 1.0, crate::theme::DIM);
        save("5-editing-background-off.png", &px);
        // Only the edited block's pixels are left: where the turned model was is ground or sky now.
        let c = [0, 1, 2].map(|i| (bounds[&turned].0[i] + bounds[&turned].1[i] + 1) as f64 / 2.0);
        let at = lens.project(c).unwrap();
        let i = (at.y as usize * W as usize + at.x as usize) * 4;
        println!("middle of the turned model: on {:?} off {:?}", &on[i..i + 3], &off[i..i + 3]);
        assert!(on[i..i + 3] != off[i..i + 3]);
        // Editing an empty model with Background off and Shadows on: its box shows where to draw.
        shot.s.set("view.shadows", json!(true));
        let px0 = shot.draw(Some(white));
        let mut px = px0;
        let (lo, hi) = bounds[&white];
        cells(&mut px, &lens, lo, hi, 2.5, Color32::from_black_alpha(90));
        cells(&mut px, &lens, lo, hi, 1.0, crate::theme::DIM);
        save("6-editing-background-off-shadows.png", &px);
        let _ = empty;
    }

    /// A scene standing on ground at z = 4 (so not at 0): a white block and a dark block turned
    /// a quarter about Z, both clear of the world's 0, 0, and (with `over`) a white block at
    /// Position 0, 0 on top of the origin. Colour 1 is near-white, 2 near-black.
    fn origin_scene(over: bool) -> VoxFile {
        let block = |name: &str, size: [i32; 3], c: u8, at: [i32; 3], rotation: Option<u8>| magic_prism::vox_write::NewObject {
            name: name.into(),
            size,
            voxels: (0..size[0] as u8).flat_map(|x| (0..size[1] as u8).flat_map(move |y| (0..size[2] as u8).map(move |z| [x, y, z, c]))).collect(),
            translation: Some(at),
            rotation,
        };
        let mut objects = vec![block("white", [16, 10, 8], 1, [26, 14, 8], Some(17)), block("dark", [12, 8, 6], 2, [-22, 20, 7], Some(17))];
        if over {
            objects.push(block("over", [8, 8, 6], 1, [0, 0, 7], None));
        }
        let palette = vec![(1, [236, 236, 232]), (2, [34, 34, 40])];
        vox::parse(&magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene { objects, palette, ..Default::default() })).unwrap()
    }

    /// A pixel's colour (r, g, b).
    fn rgb(px: &[u8], p: Pos2) -> [i32; 3] {
        let i = (p.y as usize * W as usize + p.x as usize) * 4;
        [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
    }

    /// The world origin on the ground: red X and green Y lines through 0, 0 with Grid on, gone
    /// with Grid off, hidden by a model standing on them; and the selected model's centre axes
    /// over white and over dark voxels.
    #[test]
    #[ignore]
    fn origin_shots() {
        let mut shot = Shot::new(origin_scene(false));
        // Frame the scene and the origin: the box round both.
        let g = &shot.baker.grid;
        let lo = [0, 1, 2].map(|i| (g.origin[i] as f64).min(0.0) - 8.0);
        let hi = [0, 1, 2].map(|i| (g.origin[i] + g.dims[i] as i32) as f64 + 8.0);
        crate::camera::frame_box(&mut shot.s, lo, hi, W as f64 / H as f64);
        let ground = shot.ground();
        assert_eq!(ground, 4.0, "the scene's ground is its lowest voxel, not z = 0");
        let lens = shot.lens();
        let on = shot.draw(None);
        save("9-origin.png", &on);
        shot.s.set("view.grid", json!(false));
        let off = shot.draw(None);
        save("10-origin-grid-off.png", &off);
        shot.s.set("view.grid", json!(true));
        // On the X axis (y = 0) the ground is red, on the Y axis (x = 0) green, at the drawn
        // ground's height; half a voxel... a few voxels off the lines it is plain grid again.
        let at = |x: f64, y: f64| lens.project([x, y, ground]).unwrap();
        for x in [-30.0, -12.5, 9.5, 30.0] {
            let (c, base) = (rgb(&on, at(x, 0.0)), rgb(&off, at(x, 0.0)));
            println!("x axis at {x}: {c:?} (grid off {base:?})");
            assert!(c[0] > c[1] + 25 && c[0] > c[2] + 25, "red on the X axis at {x}: {c:?}");
            assert!(c[0] > base[0] + 25);
        }
        for y in [-30.0, -9.5, 12.5, 30.0] {
            let c = rgb(&on, at(0.0, y));
            println!("y axis at {y}: {c:?}");
            assert!(c[1] > c[0] + 20 && c[1] > c[2] + 20, "green on the Y axis at {y}: {c:?}");
        }
        for p in [at(5.5, 3.5), at(-7.5, 6.5)] {
            let c = rgb(&on, p);
            assert!((c[0] - c[1]).abs() < 8 && (c[1] - c[2]).abs() < 8, "plain grey ground off the axes: {c:?}");
        }
        // Grid off: no tint anywhere on the axes.
        for p in [at(-12.5, 0.0), at(0.0, 12.5), at(0.0, 0.0)] {
            let c = rgb(&off, p);
            assert!((c[0] - c[1]).abs() < 8 && (c[1] - c[2]).abs() < 8, "no origin lines with Grid off: {c:?}");
        }
        // Bolder than a major grid line: how many pixels down a screen column, from the line's
        // middle, differ from the ground with Grid off by at least half as much as the middle.
        let width = |p: Pos2| {
            let diff = |d: i32| {
                let q = p + eframe::egui::vec2(0.0, d as f32);
                let (a, b) = (rgb(&on, q), rgb(&off, q));
                (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap()
            };
            let half = diff(0) / 2;
            1 + (1..12).take_while(|&d| diff(d) > half).count() + (1..12).take_while(|&d| diff(-d) > half).count()
        };
        let (red, major) = (width(at(-20.0, 0.0)), width(at(-20.0, 16.0)));
        println!("across the X axis {red} px; across the major line y = 16 {major} px");
        assert!(red > major, "origin line bolder than a major line");

        // A model at Position 0, 0 stands on the crossing and hides it: its pixels are the same
        // with Grid on and off.
        let mut shot = Shot::new(origin_scene(true));
        crate::camera::frame_box(&mut shot.s, lo, hi, W as f64 / H as f64);
        let lens2 = shot.lens();
        assert_eq!(lens2.project([1.0, 2.0, 3.0]), lens.project([1.0, 2.0, 3.0]), "same view");
        let on2 = shot.draw(None);
        let file = shot.baker.file.clone();
        let over = *crate::objects::children_at(&file, &[]).last().unwrap();
        assert_eq!(crate::selection::world_position(&file, &[over], 0).map(|p| [p[0], p[1]]), Some([0, 0]));
        let (blo, bhi) = magic_prism::scene::node_bounds(&file, 0)[&over];
        assert_eq!((blo[0], bhi[0] + 1, blo[1], bhi[1] + 1), (-4, 4, -4, 4), "an even-sized model at Position 0, 0 is centred on the crossing");
        shot.s.set("view.grid", json!(false));
        let off2 = shot.draw(None);
        shot.s.set("view.grid", json!(true));
        let top = lens.project([0.0, 0.0, bhi[2] as f64 + 1.0]).unwrap();
        assert_eq!(rgb(&on2, top), rgb(&off2, top), "the crossing is hidden under the model");
        let mut px = on2.clone();
        let p = world::model_placement(&file, &[over], 0).unwrap();
        let (o, axes) = world::model_frame(&p.rotation, p.translation, file.models[p.model].size);
        selected_now(&mut px, &lens, o, axes, None);
        save("11-origin-under-a-model.png", &px);

        // The selected turned models' centre axes, over white and over dark voxels (and one
        // hovered, opaque).
        let top = crate::objects::children_at(&file, &[]);
        for (k, (name, hot)) in [("12-selected-white.png", None), ("13-selected-dark.png", None), ("14-selected-white-hover-x.png", Some(0))].into_iter().enumerate() {
            let n = top[if k == 1 { 1 } else { 0 }];
            let p = world::model_placement(&file, &[n], 0).unwrap();
            assert_ne!(p.rotation, magic_prism::vox::IDENTITY);
            let (o, axes) = world::model_frame(&p.rotation, p.translation, file.models[p.model].size);
            let mut px = on2.clone();
            for m in &top {
                if *m != n {
                    let (lo, hi) = magic_prism::scene::node_bounds(&file, 0)[m];
                    faint(&mut px, &lens, lo, hi);
                }
            }
            selected_now(&mut px, &lens, o, axes, hot);
            save(name, &px);
        }
    }

    /// A big scene: 64 models of 64 × 64 × 48, rolling solid hills, 12.6 million voxels.
    fn big() -> VoxFile {
        let mut objects = vec![];
        for gx in 0..8 {
            for gy in 0..8 {
                let mut voxels = vec![];
                for x in 0..64u8 {
                    for y in 0..64u8 {
                        let (wx, wy) = ((gx * 64 + x as i32) as f64, (gy * 64 + y as i32) as f64);
                        let h = (24.0 + 12.0 * (wx / 23.0).sin() * (wy / 31.0).cos() + 8.0 * ((wx + wy) / 17.0).sin()).clamp(1.0, 47.0) as u8;
                        for z in 0..h {
                            voxels.push([x, y, z, 1 + ((x / 8 + y / 8 + z / 6) % 200)]);
                        }
                    }
                }
                objects.push(magic_prism::vox_write::NewObject { name: format!("tile {gx} {gy}"), size: [64, 64, 48], voxels, translation: Some([gx * 64 + 32 - 256, gy * 64 + 32 - 256, 24]), rotation: None });
            }
        }
        vox::parse(&magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene { objects, ..Default::default() })).unwrap()
    }

    #[test]
    #[ignore]
    fn shadow_cost_on_a_big_scene() {
        let file = big();
        let voxels: usize = file.models.iter().map(|m| m.voxels.len()).sum();
        let mut shot = Shot::new(file);
        // A view from above and to the side, as one works.
        shot.s.set("cam.pitch", json!(35.0));
        let off = shot.time(5);
        let px = shot.draw(None);
        save("7-big-scene.png", &px);
        shot.s.set("view.shadows", json!(true));
        let on = shot.time(5);
        let px = shot.draw(None);
        save("8-big-scene-shadows.png", &px);
        println!("big scene: {voxels} voxels in 64 models, {W} × {H}: Model view {:.1} ms, with Shadows {:.1} ms ({:.2}×)", off * 1000.0, on * 1000.0, on / off);
        // At about the size of the Model view on Tim's 4K screen.
        shot.r.resize_model(2400, 1500);
        shot.s.set("view.shadows", json!(false));
        let off = shot.time(3);
        shot.s.set("view.shadows", json!(true));
        let on = shot.time(3);
        println!("big scene at 2400 × 1500: Model view {:.1} ms, with Shadows {:.1} ms ({:.2}×)", off * 1000.0, on * 1000.0, on / off);
    }

    /// Tim's aquarium seen from above, rebuilt: a floor disc, a cylinder of blue water, a ring
    /// of 40 tall thin orange slabs round its rim, a few one-voxel reeds standing in the water.
    /// About 180 000 voxels in 46 models. Colour 1 grey, 2 blue, 3 orange, 4 green.
    /// Orthographic, Model view: the picture doesn't depend on the orbit distance. (With a short
    /// one the eye plane cut through the scene and everything on its near side, voxels and ground,
    /// went missing below a straight line across the view.) And a click on that near part finds
    /// its object.
    #[test]
    #[ignore]
    fn orthographic_view_ignores_the_orbit_distance() {
        let mut shot = Shot::new(aquarium());
        shot.s.set("cam.projection", json!("orth"));
        shot.s.set("cam.orthoSize", json!(120.0));
        for (yaw, pitch) in [(-135.0, 19.0), (40.0, 35.0), (-90.0, 60.0)] {
            shot.s.set("cam.yaw", json!(yaw));
            shot.s.set("cam.pitch", json!(pitch));
            shot.s.set("cam.distance", json!(5000.0));
            let far = shot.draw(None);
            for d in [5.0, 40.0, 300.0] {
                shot.s.set("cam.distance", json!(d));
                let near = shot.draw(None);
                let diff = differ(&far, &near, 24);
                if d == 5.0 && yaw == -135.0 {
                    save("ortho-distance-5.png", &near);
                    save("ortho-distance-5000.png", &far);
                }
                assert!(diff < 0.002, "yaw {yaw} pitch {pitch} distance {d}: {:.2}% of the picture differs", diff * 100.0);
                // Screen rays start outside the scene, whatever the distance.
                let lens = shot.lens();
                let (o, dir) = lens.ray(Pos2::new(W as f32 / 2.0, H as f32 - 2.0));
                let (lo, hi) = (shot.baker.grid.origin.map(|v| v as f64), [0, 1, 2].map(|i| (shot.baker.grid.origin[i] + shot.baker.grid.dims[i] as i32) as f64));
                let centre = [0, 1, 2].map(|i| (lo[i] + hi[i]) / 2.0);
                let along: f64 = (0..3).map(|i| (centre[i] - o[i]) * dir[i]).sum();
                assert!(along > 1000.0, "the ray starts before the scene ({along})");
            }
        }
    }

    fn aquarium() -> VoxFile {
        let mut objects = vec![];
        let disc = |r: i32, h: u8, c: u8| -> Vec<[u8; 4]> {
            let mut v = vec![];
            for x in 0..2 * r {
                for y in 0..2 * r {
                    let (dx, dy) = (x as f64 + 0.5 - r as f64, y as f64 + 0.5 - r as f64);
                    if dx.hypot(dy) <= r as f64 {
                        v.extend((0..h).map(|z| [x as u8, y as u8, z, c]));
                    }
                }
            }
            v
        };
        objects.push(magic_prism::vox_write::NewObject { name: "floor".into(), size: [96, 96, 4], voxels: disc(48, 4, 1), translation: Some([0, 0, 2]), rotation: None });
        objects.push(magic_prism::vox_write::NewObject { name: "water".into(), size: [84, 84, 20], voxels: disc(42, 20, 2), translation: Some([0, 0, 14]), rotation: None });
        for k in 0..40 {
            let a = k as f64 / 40.0 * std::f64::consts::TAU;
            let at = [(a.cos() * 46.0).round() as i32, (a.sin() * 46.0).round() as i32, 19];
            let voxels = (0..2u8).flat_map(|x| (0..2u8).flat_map(move |y| (0..30u8).map(move |z| [x, y, z, 3]))).collect();
            objects.push(magic_prism::vox_write::NewObject { name: format!("slab {k}"), size: [2, 2, 30], voxels, translation: Some(at), rotation: None });
        }
        for (k, at) in [[-20, 5], [12, -17], [3, 25], [-9, -30]].into_iter().enumerate() {
            let voxels = (0..40u8).map(|z| [0, 0, z, 4]).collect();
            objects.push(magic_prism::vox_write::NewObject { name: format!("reed {k}"), size: [1, 1, 40], voxels, translation: Some([at[0], at[1], 24]), rotation: None });
        }
        let palette = vec![(1, [128, 128, 128]), (2, [40, 120, 200]), (3, [230, 120, 30]), (4, [40, 180, 60])];
        vox::parse(&magic_prism::vox_write::write_new(&magic_prism::vox_write::NewScene { objects, palette, ..Default::default() })).unwrap()
    }

    /// Every world column (x, y) holding a voxel.
    fn footprint(file: &VoxFile) -> std::collections::HashSet<(i32, i32)> {
        let mut out = std::collections::HashSet::new();
        for (_, p) in placements(file, 0) {
            for v in &file.models[p.model].voxels {
                let w = transform_voxel(file, &p, v[0] as i32, v[1] as i32, v[2] as i32);
                out.insert((w[0], w[1]));
            }
        }
        out
    }

    /// Pixels that aren't grey (a voxel's colour) where no voxel is under them from straight
    /// above (checked a voxel round each pixel's column, so edges aren't counted). For views
    /// from (nearly) straight above.
    fn stray(px: &[u8], lens: &Lens, foot: &std::collections::HashSet<(i32, i32)>) -> usize {
        let mut n = 0;
        for y in 0..H {
            for x in 0..W {
                // Where the ray is half way up the scene (z 20).
                let (o, d) = lens.ray(Pos2::new(x as f32 + 0.5, y as f32 + 0.5));
                let t = (20.0 - o[2]) / d[2];
                let (cx, cy) = ((o[0] + d[0] * t).floor() as i32, (o[1] + d[1] * t).floor() as i32);
                if (-1..=1).any(|i| (-1..=1).any(|j| foot.contains(&(cx + i, cy + j)))) {
                    continue;
                }
                let c = rgb(px, Pos2::new(x as f32, y as f32));
                if (c[0] - c[1]).abs() > 12 || (c[1] - c[2]).abs() > 12 {
                    n += 1;
                }
            }
        }
        n
    }

    /// The share of pixels (0..1) whose colours differ by more than `tol` in some channel.
    fn differ(a: &[u8], b: &[u8], tol: i32) -> f64 {
        let n = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| (0..3).any(|i| (p[i] as i32 - q[i] as i32).abs() > tol)).count();
        n as f64 / (a.len() / 4) as f64
    }

    /// Straight down (and side on) in the Model view, orthographic and perspective, any yaw,
    /// in the world and editing a slab with Background on: no voxel colour where nothing stands
    /// under the pixel, the picture at exactly 90° is the one at 89.99° (and close to 89°), the
    /// picture doesn't jump when the view is nudged off the axes, and Lens puts a reed's top on
    /// the reed. The bug (0.16.1): at yaw -90, 90 or 180 the view direction had a component of
    /// about -1e-17, and the grid march smeared voxels into stripes along that axis.
    #[test]
    #[ignore]
    fn top_down_shots() {
        let file = aquarium();
        let foot = footprint(&file);
        let mut shot = Shot::new(file);
        let top = crate::objects::children_at(&shot.baker.file, &[]);
        let slab = top[5];
        let reed = *top.last().unwrap();
        let (rlo, rhi) = magic_prism::scene::node_bounds(&shot.baker.file, 0)[&reed];
        // The reed's top face, middle.
        let reed_top = [rlo[0] as f64 + 0.5, rlo[1] as f64 + 0.5, rhi[2] as f64 + 1.0];
        shot.s.set("view.grid", json!(false));
        let view = |shot: &mut Shot, proj: &str, yaw: f64, pitch: f64, edit: bool| {
            shot.s.set("cam.projection", json!(proj));
            shot.s.set("cam.yaw", json!(yaw));
            shot.s.set("cam.pitch", json!(pitch));
            shot.draw(edit.then_some(slab))
        };
        for yaw in [-90.0, 0.0, 90.0, 180.0, 30.0, -135.0] {
            for edit in [false, true] {
                let down = view(&mut shot, "orth", yaw, 90.0, edit);
                let lens = shot.lens();
                let what = format!("yaw {yaw} edit {edit}");
                let n = stray(&down, &lens, &foot);
                assert_eq!(n, 0, "voxel colours where nothing stands, straight down, {what}");
                // Lens and the picture agree: the reed's top is green.
                let c = rgb(&down, lens.project(reed_top).unwrap());
                assert!(c[1] > c[0] + 20 && c[1] > c[2] + 10, "reed top {c:?}, {what}");
                // Yaw turns the picture: the axes on screen follow yaw.
                let r = lens.cam.right;
                let y = (yaw as f64).to_radians();
                assert!((r[0] + y.sin()).abs() < 1e-9 && (r[1] - y.cos()).abs() < 1e-9, "right {r:?}, {what}");
                let near = view(&mut shot, "orth", yaw, 89.99, edit);
                let d = differ(&down, &near, 24);
                let tilted = view(&mut shot, "orth", yaw, 89.0, edit);
                let d89 = differ(&down, &tilted, 24);
                // Nudged off the axes (no tiny components): the same picture.
                let off = view(&mut shot, "orth", yaw + 0.001, 89.999, edit);
                let doff = differ(&down, &off, 24);
                println!("{what}: 90 vs 89.99 {:.4}%, vs 89 {:.2}%, vs nudged {:.4}%", d * 100.0, d89 * 100.0, doff * 100.0);
                assert!(d < 0.001 && doff < 0.001, "{what}");
                // At 89° the tall slabs' sides show (half a voxel): only near them.
                assert!(d89 < 0.03, "{what}");
                if edit && (yaw == -90.0 || yaw == 30.0) {
                    save(&format!("top-ortho-yaw{yaw}-90-editing.png"), &down);
                    save(&format!("top-ortho-yaw{yaw}-89-editing.png"), &tilted);
                }
                // Perspective straight down: the same top faces near the middle, no stripes
                // (compared with a nudged view: an exact match apart from rounding).
                let p = view(&mut shot, "pers", yaw, 90.0, edit);
                let poff = view(&mut shot, "pers", yaw + 0.001, 89.999, edit);
                assert!(differ(&p, &poff, 24) < 0.002, "perspective, {what}");
                let plens = { shot.s.set("cam.pitch", json!(90.0)); shot.s.set("cam.yaw", json!(yaw)); shot.lens() };
                let c = rgb(&p, plens.project(reed_top).unwrap());
                assert!(c[1] > c[0] + 20 && c[1] > c[2] + 10, "perspective reed top {c:?}, {what}");
                // Side on, orthographic: as nudged off the axis.
                let side = view(&mut shot, "orth", yaw, 0.0, edit);
                let soff = view(&mut shot, "orth", yaw + 0.001, 0.001, edit);
                let ds = differ(&side, &soff, 24);
                assert!(ds < 0.002, "side on {:.4}%, {what}", ds * 100.0);
                if !edit && yaw == -90.0 {
                    save("side-ortho-yaw-90.png", &side);
                }
            }
        }
        // Straight up from below the ground: no stripes either (nudged off the axis to compare).
        for yaw in [-90.0, 180.0] {
            let up = view(&mut shot, "orth", yaw, -90.0, false);
            let off = view(&mut shot, "orth", yaw + 0.001, -89.999, false);
            assert!(differ(&up, &off, 24) < 0.001, "straight up, yaw {yaw}");
        }
        // Tim's view: zoomed out (ortho height 495) with the grid on, editing a slab.
        shot.s.set("view.grid", json!(true));
        shot.s.set("cam.orthoSize", json!(495.0));
        let px = view(&mut shot, "orth", -90.0, 90.0, true);
        save("top-ortho-zoom495-grid.png", &px);
        // The cost: straight down against an ordinary view, at Tim's Model view size.
        shot.r.resize_model(2400, 1500);
        shot.s.set("cam.projection", json!("orth"));
        for (yaw, pitch) in [(-90.0, 90.0), (-90.0, 89.99), (-135.0, 30.0)] {
            shot.s.set("cam.yaw", json!(yaw));
            shot.s.set("cam.pitch", json!(pitch));
            println!("2400 × 1500 orthographic yaw {yaw} pitch {pitch}: {:.1} ms", shot.time(3) * 1000.0);
        }
    }

    /// The Render view (the path tracer, settings::frame) straight down, orthographic: a report,
    /// not a check (the path tracer is the farm's; see the report).
    #[test]
    #[ignore]
    fn top_down_render_view_report() {
        let file = aquarium();
        let foot = footprint(&file);
        let mut shot = Shot::new(file);
        shot.s.set("cam.projection", json!("orth"));
        shot.r.resize(W, H);
        for (yaw, pitch) in [(-90.0, 89.99), (-90.0, 90.0), (0.0, 89.99), (30.0, 90.0), (-90.0, 0.0)] {
            shot.s.set("cam.yaw", json!(yaw));
            shot.s.set("cam.pitch", json!(pitch));
            for (name, f) in [("settings", settings::frame(&shot.s, shot.ground())), ("app", crate::camera::frame(&shot.s, shot.ground()))] {
                shot.r.samples = 0;
                shot.r.trace(&f, 4);
                shot.r.wait();
                let px = shot.r.read_pixels(&settings::post(&shot.s));
                let lens = Lens { cam: f.camera.clone(), rect: Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(W as f32, H as f32)) };
                let n = if pitch > 89.0 { stray(&px, &lens, &foot) } else { 0 };
                println!("Render view, {name} camera, yaw {yaw} pitch {pitch}: {n} stray pixels; forward {:?} right {:?}", f.camera.forward, f.camera.right);
                save(&format!("render-{name}-yaw{yaw}-pitch{pitch}.png"), &px);
            }
        }
    }
}

/// The panorama (`cam.projection` pano): the Render view's clicks go through its own mapping,
/// and everything that works by the camera's direction sees an ordinary perspective camera.
#[cfg(test)]
mod panorama_tests {
    use super::*;
    use serde_json::json;

    fn settings_with(projection: &str) -> settings::Snapshot {
        let mut s = crate::schema::defaults();
        for (k, v) in [("cam.projection", json!(projection)), ("cam.yaw", json!(180)), ("cam.pitch", json!(35)), ("cam.roll", json!(10)), ("cam.distance", json!(40)), ("cam.aperture", json!(2))] {
            s.set(k, v);
        }
        s
    }

    #[test]
    fn clicks_in_a_panorama_go_where_it_shows() {
        let lens = Lens { cam: settings::frame(&settings_with("pano"), 0.0).camera, rect: Rect::from_min_size(Pos2::new(10.0, 20.0), egui::vec2(400.0, 200.0)) };
        let look = |x: f32, y: f32| lens.ray(Pos2::new(10.0 + x, 20.0 + y)).1;
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
        // Level along +X in the middle, whatever the pitch and roll; +Y to the left.
        assert!(near(look(200.0, 100.0), [1.0, 0.0, 0.0]) && near(look(100.0, 100.0), [0.0, 1.0, 0.0]) && near(look(300.0, 100.0), [0.0, -1.0, 0.0]));
        assert!(near(look(0.0, 100.0), [-1.0, 0.0, 0.0]) && near(look(77.0, 0.0), [0.0, 0.0, 1.0]) && near(look(77.0, 200.0), [0.0, 0.0, -1.0]));
        for (x, y) in [(20.0, 30.0), (200.0, 100.0), (390.0, 170.0), (133.0, 5.0)] {
            let p = Pos2::new(10.0 + x, 20.0 + y);
            let (o, d) = lens.ray(p);
            let q = lens.project([0, 1, 2].map(|i| o[i] + d[i] * 25.0)).unwrap();
            assert!((p - q).length() < 0.01, "{p:?} {q:?}");
        }
    }

    #[test]
    fn the_model_view_shows_it_as_perspective() {
        let (pano, pers) = (settings_with("pano"), settings_with("pers"));
        assert_eq!(camera::frame(&pano, 0.0).camera, camera::frame(&pers, 0.0).camera);
        assert!(!camera::orthographic(&pano));
        // Orbiting, panning and zooming do what they do in perspective.
        let (mut a, mut b) = (pano, pers);
        for s in [&mut a, &mut b] {
            camera::orbit_about(s, 2, 20.0);
            camera::orbit_about(s, 0, 5.0);
            camera::rotate(s, 12.0, -7.0);
            camera::pan(s, 30.0, 4.0, 500.0);
            camera::zoom(s, 40.0);
        }
        a.set("cam.projection", json!("pers"));
        assert!(a.0 == b.0);
        assert!(b.num("cam.pitch", 0.0).abs() > 10.0);
    }
}
