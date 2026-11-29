//! The Magic Mirror window: outliner on the left, the viewport (Model or Render) in the middle,
//! render settings and the render farm on the right, status along the bottom.

use crate::camera;
use crate::farm::{Farm, JobScene};
use crate::outliner::{self, Item};
use crate::theme;
use eframe::egui::{self, Color32, PointerButton, Rect, Sense, TextureId};
use magic_prism::materials::build_material_table;
use magic_prism::renderer::Renderer;
use magic_prism::scene::{animation_length, node_bounds, SceneBaker};
use magic_prism::settings::{self, Snapshot};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

type Bounds = HashMap<i32, ([i32; 3], [i32; 3])>;

#[derive(PartialEq, Clone, Copy)]
enum View {
    Model,
    Render,
}

/// Everything about a scene that's worked out off the UI thread.
struct Loaded {
    bytes: Vec<u8>,
    baker: SceneBaker,
    materials: Vec<f32>,
    outline: Vec<Item>,
    bounds: Bounds,
    frames: i32,
    seconds: f64,
}

struct Scene {
    path: PathBuf,
    name: String,
    bytes: Vec<u8>,
    baker: SceneBaker,
    outline: Vec<Item>,
    bounds: Bounds,
    frames: i32,
    load_seconds: f64,
}

struct Loading {
    path: PathBuf,
    rx: Receiver<Result<Loaded, String>>,
    started: Instant,
}

/// A renderer output shown in the UI, re-registered when its texture is recreated.
#[derive(Default)]
struct Shown {
    id: Option<TextureId>,
    size: (u32, u32),
}

pub struct MirrorApp {
    renderer: Renderer,
    settings: Snapshot,
    scene: Option<Scene>,
    loading: Option<Loading>,
    error: Option<String>,
    view: View,
    selected: Option<i32>,
    time: i32,
    model_dirty: bool,
    model_tex: Shown,
    render_tex: Shown,
    max_samples: u32,
    per_frame: f32,
    last_update: Instant,
    frame_ms: f32,
    rate_window: (Instant, u32),
    samples_per_second: f32,
    farm: Farm,
}

fn load(path: &Path) -> Result<Loaded, String> {
    let t = Instant::now();
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = magic_prism::vox::parse(&bytes)?;
    let frames = animation_length(&file);
    let outline = outliner::build(&file);
    let bounds = node_bounds(&file, 0);
    let baker = SceneBaker::new(file, 0)?;
    let materials = build_material_table(&baker.file);
    Ok(Loaded { bytes, baker, materials, outline, bounds, frames, seconds: t.elapsed().as_secs_f64() })
}

/// The settings the web app starts with (src/features/core.ts), as far as this prototype uses them.
fn default_settings() -> Snapshot {
    let mut s = Snapshot(Default::default());
    for (k, v) in [
        ("cam.yaw", json!(-135.0)),
        ("cam.pitch", json!(30.0)),
        ("cam.fov", json!(45.0)),
        ("cam.projection", json!("pers")),
        ("sun.yaw", json!(50.0)),
        ("sun.pitch", json!(50.0)),
        ("sun.intensity", json!(0.7)),
        ("sky.mode", json!("uniform")),
        ("sky.intensity", json!(0.6)),
        ("out.resolution", json!("1080x1920")),
        ("out.previewScale", json!(0.5)),
        ("rt.misReflect", json!(true)),
        ("rt.misScatter", json!(true)),
        ("rt.trShadow", json!(true)),
    ] {
        s.set(k, v);
    }
    s
}

impl MirrorApp {
    pub fn new(cc: &eframe::CreationContext, path: Option<String>, render: bool) -> Result<Self, String> {
        theme::install(&cc.egui_ctx);
        let rs = cc.wgpu_render_state.as_ref().ok_or("Magic Mirror needs the wgpu renderer")?;
        let info = rs.adapter.get_info();
        let mut renderer = Renderer::with_device(rs.device.clone(), rs.queue.clone(), format!("{} ({:?})", info.name, info.backend));
        let settings = default_settings();
        let (w, h) = settings::output_size(&settings);
        renderer.resize(w, h);
        let mut app = MirrorApp {
            renderer,
            settings,
            scene: None,
            loading: None,
            error: None,
            view: if render { View::Render } else { View::Model },
            selected: None,
            time: 0,
            model_dirty: true,
            model_tex: Shown::default(),
            render_tex: Shown::default(),
            max_samples: 1024,
            per_frame: 1.0,
            last_update: Instant::now(),
            frame_ms: 16.0,
            rate_window: (Instant::now(), 0),
            samples_per_second: 0.0,
            farm: Farm::new(),
        };
        if let Some(p) = path {
            app.open(PathBuf::from(p));
        }
        Ok(app)
    }

    fn open(&mut self, path: PathBuf) {
        let (tx, rx) = channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(load(&p));
        });
        self.loading = Some(Loading { path, rx, started: Instant::now() });
        self.error = None;
    }

    fn finish_loading(&mut self) {
        let Some(l) = &self.loading else { return };
        let Ok(result) = l.rx.try_recv() else { return };
        let path = l.path.clone();
        self.loading = None;
        match result {
            Err(e) => self.error = Some(e),
            Ok(d) => {
                let t = Instant::now();
                if let Err(e) = self.renderer.set_scene(&d.baker.grid, &d.materials) {
                    self.error = Some(e);
                    return;
                }
                let g = &d.baker.grid;
                let lo = g.origin.map(|v| v as f64);
                let hi = [0, 1, 2].map(|i| (g.origin[i] + g.dims[i] as i32 - 1) as f64);
                camera::frame_box(&mut self.settings, lo, hi);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.scene = Some(Scene {
                    path,
                    name,
                    bytes: d.bytes,
                    baker: d.baker,
                    outline: d.outline,
                    bounds: d.bounds,
                    frames: d.frames,
                    load_seconds: d.seconds + t.elapsed().as_secs_f64(),
                });
                self.selected = None;
                self.time = 0;
                self.changed();
            }
        }
    }

    /// The camera, scene or a setting changed: start the render over and redraw the Model view.
    fn changed(&mut self) {
        self.renderer.samples = 0;
        self.model_dirty = true;
    }

    fn ground(&self) -> f64 {
        self.scene.as_ref().map(|s| s.baker.grid.origin[2] as f64).unwrap_or(0.0)
    }

    fn set_time(&mut self, t: i32) {
        let Some(s) = &mut self.scene else { return };
        let t = t.clamp(0, s.frames);
        if t == self.time {
            return;
        }
        self.time = t;
        let boxes = s.baker.set_time(t);
        self.renderer.update_regions(&s.baker.grid, &boxes);
        s.bounds = node_bounds(&s.baker.file, t);
        self.changed();
    }

    fn frame_selected(&mut self) {
        let Some(s) = &self.scene else { return };
        let b = self.selected.and_then(|id| s.bounds.get(&id).copied());
        let (lo, hi) = match b {
            Some((lo, hi)) => (lo.map(|v| v as f64), hi.map(|v| v as f64)),
            None => {
                let g = &s.baker.grid;
                (g.origin.map(|v| v as f64), [0, 1, 2].map(|i| (g.origin[i] + g.dims[i] as i32 - 1) as f64))
            }
        };
        camera::frame_box(&mut self.settings, lo, hi);
        self.changed();
    }

    /// Point egui at a renderer texture, re-registering it when it was recreated.
    fn show(frame: &eframe::Frame, shown: &mut Shown, view: Option<eframe::wgpu::TextureView>, size: (u32, u32), filter: eframe::wgpu::FilterMode) -> Option<TextureId> {
        let view = view?;
        let rs = frame.wgpu_render_state()?;
        if shown.id.is_none() || shown.size != size {
            let mut r = rs.renderer.write();
            match shown.id {
                Some(id) => r.update_egui_texture_from_wgpu_texture(&rs.device, &view, filter, id),
                None => shown.id = Some(r.register_native_texture(&rs.device, &view, filter)),
            }
            shown.size = size;
        }
        shown.id
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(egui::RichText::new("Magic Mirror").text_style(egui::TextStyle::Heading));
            ui.add_space(12.0);
            if ui.button("Open…").on_hover_text("Open a .vox file (Ctrl+O). You can also drop one on the window.").clicked() {
                self.pick_file();
            }
            if let Some(s) = &self.scene {
                ui.label(theme::dim(s.name.clone())).on_hover_text(s.path.display().to_string());
            }
            ui.add_space(16.0);
            ui.selectable_value(&mut self.view, View::Model, "Model").on_hover_text("Flat shading for looking around and selecting (1)");
            ui.selectable_value(&mut self.view, View::Render, "Render").on_hover_text("The path tracer, through the camera's frame (2)");
        });
    }

    fn pick_file(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("MagicaVoxel", &["vox"]).pick_file() {
            self.open(p);
        }
    }

    fn outliner(&mut self, ui: &mut egui::Ui) {
        theme::heading(ui, "Outliner");
        let Some(s) = &self.scene else {
            ui.label(theme::dim("No scene open"));
            return;
        };
        ui.label(theme::dim(format!("{} items · double-click to frame", outliner::count(&s.outline))));
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| outliner::show(ui, &s.outline, self.selected, &mut action));
        match action {
            Some(outliner::Action::Select(id)) => {
                self.selected = if self.selected == Some(id) { None } else { Some(id) };
                self.model_dirty = true;
            }
            Some(outliner::Action::Frame(id)) => {
                self.selected = Some(id);
                self.frame_selected();
            }
            None => {}
        }
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let s = &mut self.settings;
            egui::CollapsingHeader::new("Camera").default_open(true).show(ui, |ui| {
                grid(ui, "cam", |ui| {
                    changed |= choice(ui, s, "Projection", "cam.projection", "pers", &[("pers", "Perspective"), ("orth", "Orthographic")]);
                    changed |= num(ui, s, "Field of view", "cam.fov", 45.0, 1.0..=120.0, 0.5);
                    changed |= num(ui, s, "Yaw", "cam.yaw", -135.0, -180.0..=180.0, 0.5);
                    changed |= num(ui, s, "Pitch", "cam.pitch", 30.0, -89.0..=89.0, 0.5);
                    changed |= num(ui, s, "Distance", "cam.distance", 100.0, 1.0..=50000.0, 1.0);
                    changed |= num(ui, s, "Aperture", "cam.aperture", 0.0, 0.0..=10.0, 0.01);
                });
            });
            egui::CollapsingHeader::new("Sun and sky").default_open(true).show(ui, |ui| {
                grid(ui, "sun", |ui| {
                    changed |= check(ui, s, "Sun", "sun.enabled", true);
                    changed |= num(ui, s, "Sun yaw", "sun.yaw", 50.0, -360.0..=360.0, 0.5);
                    changed |= num(ui, s, "Sun pitch", "sun.pitch", 50.0, -90.0..=90.0, 0.5);
                    changed |= num(ui, s, "Sun intensity", "sun.intensity", 0.7, 0.0..=10.0, 0.01);
                    changed |= num(ui, s, "Sun size", "sun.size", 3.0, 0.01..=45.0, 0.1);
                    changed |= choice(ui, s, "Sky", "sky.mode", "uniform", &[("uniform", "Uniform"), ("atmosphere", "Atmosphere")]);
                    changed |= num(ui, s, "Sky intensity", "sky.intensity", 0.6, 0.0..=10.0, 0.01);
                    changed |= num(ui, s, "Fog", "fog.density", 0.0, 0.0..=100.0, 0.1);
                });
            });
            egui::CollapsingHeader::new("Sampling").default_open(false).show(ui, |ui| {
                grid(ui, "samp", |ui| {
                    changed |= num(ui, s, "Diffuse", "rt.diffuse", 2.0, 0.0..=16.0, 0.05);
                    changed |= num(ui, s, "Specular", "rt.specular", 5.0, 0.0..=16.0, 0.05);
                    changed |= num(ui, s, "Scatter", "rt.scatter", 5.0, 0.0..=16.0, 0.05);
                    changed |= num(ui, s, "Energy", "rt.energy", 3.0, 0.0..=16.0, 0.05);
                    changed |= check(ui, s, "MIS Reflect", "rt.misReflect", false);
                    changed |= check(ui, s, "MIS Scatter", "rt.misScatter", false);
                    changed |= check(ui, s, "TR-Shadow", "rt.trShadow", false);
                    changed |= check(ui, s, "Stochastic", "rt.stochastic", true);
                    changed |= check(ui, s, "Shadow", "rt.shadow", true);
                    changed |= check(ui, s, "Anti-aliasing", "rt.antiAliasing", true);
                    changed |= check(ui, s, "Pixelated", "rt.pixelated", false);
                });
            });
            egui::CollapsingHeader::new("Output").default_open(true).show(ui, |ui| {
                grid(ui, "out", |ui| {
                    changed |= choice(
                        ui,
                        s,
                        "Size",
                        "out.resolution",
                        "1080x1920",
                        &[("1080x1920", "1080 × 1920 (portrait)"), ("1920x1080", "1920 × 1080"), ("1080x1080", "1080 × 1080"), ("3840x2160", "3840 × 2160")],
                    );
                    ui.label(theme::dim("Preview"));
                    let mut k = s.num("out.previewScale", 0.5);
                    let before = k;
                    egui::ComboBox::from_id_salt("scale").selected_text(format!("{:.0}%", k * 100.0)).show_ui(ui, |ui| {
                        for v in [0.25, 0.5, 1.0] {
                            ui.selectable_value(&mut k, v, format!("{:.0}%", v * 100.0));
                        }
                    });
                    ui.end_row();
                    if k != before {
                        s.set("out.previewScale", json!(k));
                        changed = true;
                    }
                    changed |= num(ui, s, "Exposure", "post.exposure", 0.0, -8.0..=8.0, 0.02);
                    changed |= check(ui, s, "Denoise", "dn.enabled", true);
                    ui.label(theme::dim("Stop at"));
                    ui.add(egui::DragValue::new(&mut self.max_samples).range(1..=100_000).suffix(" samples"));
                    ui.end_row();
                });
            });
            let _ = s;
            egui::CollapsingHeader::new("Render farm").default_open(false).show(ui, |ui| {
                let scene = self.scene.as_ref().map(|sc| JobScene { name: &sc.name, vox: &sc.bytes, settings: &self.settings, last_frame: sc.frames });
                self.farm.ui(ui, scene);
            });
        });
        if changed {
            self.changed();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(theme::dim(self.renderer.adapter_name.clone()));
            if let Some(s) = &self.scene {
                ui.label(theme::dim(format!("{} voxels · loaded in {:.2}s", group_digits(s.baker.grid.voxel_count), s.load_seconds)));
                if s.frames > 0 {
                    let mut t = self.time;
                    ui.add_space(12.0);
                    ui.label(theme::dim("Frame"));
                    if ui.add(egui::Slider::new(&mut t, 0..=s.frames)).changed() {
                        self.set_time(t);
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.frame_ms < 100.0 {
                    ui.label(theme::dim(format!("{:.0} fps", 1000.0 / self.frame_ms.max(0.1))));
                }
                if self.view == View::Render && self.scene.is_some() {
                    ui.label(theme::dim(format!("{} / {} samples · {:.0} samples/s", self.renderer.samples, self.max_samples, self.samples_per_second)));
                }
                if self.farm.working() {
                    ui.label(egui::RichText::new("Working for the farm").small().color(theme::LIVE));
                }
            });
        });
    }

    fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        ui.painter().rect_filled(rect, 0.0, theme::WELL);

        if let Some(l) = &self.loading {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("Loading {}… {:.1}s", l.path.file_name().unwrap_or_default().to_string_lossy(), l.started.elapsed().as_secs_f32()), egui::FontId::proportional(13.0), theme::DIM);
            if self.scene.is_none() {
                return;
            }
        }
        if self.scene.is_none() {
            let text = self.error.clone().unwrap_or_else(|| "Open a .vox file (Ctrl+O), or drop one here".into());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), theme::DIM);
            return;
        }

        // Camera: right-drag rotates, middle-drag or Shift + right-drag pans, the wheel zooms.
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
        if response.clicked() && self.view == View::Model {
            self.selected = None;
            self.model_dirty = true;
        }
        if moved {
            self.changed();
        }

        let ppp = ui.ctx().pixels_per_point();
        let f = settings::frame(&self.settings, self.ground());
        match self.view {
            View::Model => {
                let (w, h) = ((rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32);
                if (w, h) != (self.renderer.model_width, self.renderer.model_height) {
                    self.renderer.resize_model(w, h);
                    self.model_dirty = true;
                }
                if self.model_dirty {
                    let focus = self.selected.and_then(|id| self.scene.as_ref()?.bounds.get(&id)).map(|(lo, hi)| (lo.map(|v| v as f32), hi.map(|v| v as f32)));
                    self.renderer.draw_model(&f, focus);
                    self.model_dirty = false;
                }
                let size = (self.renderer.model_width, self.renderer.model_height);
                if let Some(id) = Self::show(frame, &mut self.model_tex, self.renderer.model_view(), size, eframe::wgpu::FilterMode::Nearest) {
                    ui.painter().image(id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            View::Render => {
                let (w, h) = settings::output_size(&self.settings);
                self.renderer.resize(w, h);
                if self.renderer.samples < self.max_samples {
                    // Trace as many samples per UI frame as keeps the window near 60 fps.
                    let n = (self.per_frame.round() as u32).clamp(1, self.max_samples - self.renderer.samples);
                    self.renderer.trace(&f, n);
                    self.renderer.present(&settings::post(&self.settings));
                    self.rate_window.1 += n;
                    ui.ctx().request_repaint();
                }
                // Fit the frame inside the viewport.
                let aspect = w as f32 / h as f32;
                let fit = if rect.width() / rect.height() > aspect { egui::vec2(rect.height() * aspect, rect.height()) } else { egui::vec2(rect.width(), rect.width() / aspect) };
                let image = Rect::from_center_size(rect.center(), fit * 0.96);
                if let Some(id) = Self::show(frame, &mut self.render_tex, self.renderer.output_view(), (w, h), eframe::wgpu::FilterMode::Linear) {
                    ui.painter().image(id, image, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                ui.painter().rect_stroke(image, 0.0, egui::Stroke::new(1.0, theme::RULE), egui::StrokeKind::Outside);
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let (open, model, render, frame_it, escape, prev, next) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::O),
                i.key_pressed(egui::Key::Num1),
                i.key_pressed(egui::Key::Num2),
                i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Comma),
                i.key_pressed(egui::Key::Period),
            )
        });
        if open {
            self.pick_file();
        }
        if model {
            self.view = View::Model;
        }
        if render {
            self.view = View::Render;
        }
        if frame_it {
            self.frame_selected();
        }
        if escape && self.selected.is_some() {
            self.selected = None;
            self.model_dirty = true;
        }
        if prev {
            self.set_time(self.time - 1);
        }
        if next {
            self.set_time(self.time + 1);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find(|f| !f.path().as_os_str().is_empty()).map(|f| f.path().to_path_buf()));
        if let Some(p) = dropped {
            self.open(p);
        }
    }

    fn measure(&mut self) {
        let now = Instant::now();
        let ms = now.duration_since(self.last_update).as_secs_f32() * 1000.0;
        self.last_update = now;
        self.frame_ms = self.frame_ms * 0.9 + ms.min(1000.0) * 0.1;
        // More samples per frame while the window keeps up, fewer when it doesn't.
        if self.view == View::Render {
            self.per_frame = if ms < 18.0 { (self.per_frame * 1.15).min(64.0) } else { (self.per_frame / 1.3).max(1.0) };
        }
        let el = self.rate_window.0.elapsed().as_secs_f32();
        if el >= 1.0 {
            self.samples_per_second = self.rate_window.1 as f32 / el;
            self.rate_window = (now, 0);
        }
    }
}

impl eframe::App for MirrorApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.measure();
        self.finish_loading();
        let ctx = ui.ctx().clone();
        self.keys(&ctx);
        if self.loading.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));

        let bar = egui::Frame::new().fill(theme::BENCH).inner_margin(egui::Margin::symmetric(16, 6));
        egui::Panel::top("top").exact_size(44.0).frame(bar).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").exact_size(32.0).frame(bar).show(ui, |ui| self.status_bar(ui));
        let side = egui::Frame::new().fill(theme::BENCH).inner_margin(egui::Margin::same(16)).stroke(egui::Stroke::new(1.0, theme::RULE));
        egui::Panel::left("outliner").default_size(260.0).size_range(200.0..=480.0).frame(side).show(ui, |ui| self.outliner(ui));
        egui::Panel::right("settings").default_size(320.0).size_range(280.0..=520.0).frame(side).show(ui, |ui| self.settings_panel(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui, frame));
    }
}

fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn grid(ui: &mut egui::Ui, id: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([12.0, 8.0]).min_col_width(96.0).show(ui, body);
}

fn num(ui: &mut egui::Ui, s: &mut Snapshot, label: &str, key: &str, default: f64, range: std::ops::RangeInclusive<f64>, speed: f64) -> bool {
    ui.label(theme::dim(label));
    let mut v = s.num(key, default);
    let changed = ui.add(egui::DragValue::new(&mut v).range(range).speed(speed).max_decimals(2)).changed();
    ui.end_row();
    if changed {
        s.set(key, json!(v));
    }
    changed
}

fn check(ui: &mut egui::Ui, s: &mut Snapshot, label: &str, key: &str, default: bool) -> bool {
    ui.label(theme::dim(label));
    let mut v = s.boolean(key, default);
    let changed = ui.checkbox(&mut v, "").changed();
    ui.end_row();
    if changed {
        s.set(key, Value::Bool(v));
    }
    changed
}

fn choice(ui: &mut egui::Ui, s: &mut Snapshot, label: &str, key: &str, default: &str, options: &[(&str, &str)]) -> bool {
    ui.label(theme::dim(label));
    let mut v = s.string(key, default);
    let before = v.clone();
    let shown = options.iter().find(|o| o.0 == v).map(|o| o.1).unwrap_or(&before).to_string();
    egui::ComboBox::from_id_salt(key).selected_text(shown).show_ui(ui, |ui| {
        for (value, text) in options {
            ui.selectable_value(&mut v, value.to_string(), *text);
        }
    });
    ui.end_row();
    if v != before {
        s.set(key, Value::String(v));
        true
    } else {
        false
    }
}
