//! The Magic Mirror window, laid out like the web app:
//!
//!   ┌ toolbar ─────────────────────────────────────────────────┐
//!   ├ timeline ────────────────────────────────────────────────┤
//!   │ palette, │ tools │        viewport          │ outliner,   │
//!   │ sun, sky,│       │   (Model or Render)      │ selection,  │
//!   │ sampling │       ├ camera rail ─────────────┤ output, farm│
//!   └ status ──────────────────────────────────────────────────┘
//!
//! Every column folds away towards its own edge (toolbar buttons).

use crate::edit::Editor;
use crate::farm::Farm;
use crate::outliner::{self, Item};
use crate::schema;
use crate::theme;
use eframe::egui::{self, TextureId};
use magic_prism::materials::build_material_table;
use magic_prism::renderer::Renderer;
use magic_prism::scene::{animation_length, node_bounds, GridBox, SceneBaker};
use magic_prism::settings::{self, Snapshot};
use magic_prism::vox_settings;
use magic_prism::vox_write::{self, Changes};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub type Bounds = HashMap<i32, ([i32; 3], [i32; 3])>;

#[derive(PartialEq, Clone, Copy)]
pub enum View {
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

pub struct Scene {
    pub path: PathBuf,
    pub name: String,
    /// The bytes the scene was read from (or last saved as): saves copy what didn't change.
    pub bytes: Vec<u8>,
    pub baker: SceneBaker,
    pub outline: Vec<Item>,
    pub bounds: Bounds,
    pub frames: i32,
    pub load_seconds: f64,
    /// The ground's height, fixed when the scene opened (world::opening_ground): moving or
    /// editing things never moves it. Both views use it; the Render view leaves out what is below
    /// it. Saved as `ground.height` when it isn't the scene's lowest voxel (world::sync_ground).
    pub ground: i32,
}

struct Loading {
    path: PathBuf,
    rx: Receiver<Result<Loaded, String>>,
    started: Instant,
    /// A new scene, not a file: it has no place on disk until it's saved.
    untitled: bool,
}

/// A renderer output shown in the UI, re-registered when its texture is recreated.
#[derive(Default)]
pub struct Shown {
    pub id: Option<TextureId>,
    pub size: (u32, u32),
    /// The texture `id` points at. The renderer can make a new one of the same size (the
    /// assistant's render_preview draws at its own size, then goes back), so the size alone
    /// can't tell that egui must be pointed at the new one.
    pub texture: Option<eframe::wgpu::Texture>,
}

#[derive(Default)]
pub struct Folded {
    pub history: bool,
    pub left: bool,
    pub tools: bool,
    pub right: bool,
    pub rail: bool,
    pub timeline: bool,
}

pub struct Moving {
    pub snapshot: crate::edit::Snapshot,
    /// Every object being moved (open groups, then the object).
    pub paths: Vec<Vec<i32>>,
    /// Dragging one of the move arrows: the world axis, and screen points per voxel along it
    /// (its on-screen direction). None: sliding on the ground plane, or up and down with Alt.
    pub axis: Option<(usize, egui::Vec2)>,
    /// Height of the horizontal plane the object slides on, and where it was grabbed on it.
    pub z: f64,
    pub grab: [f64; 2],
    pub moved: [i32; 3],
    pub start: egui::Pos2,
}

type HdrResult = Result<(std::path::PathBuf, Vec<u8>, magic_prism::hdr::Environment), String>;

pub struct MirrorApp {
    pub renderer: Renderer,
    pub settings: Snapshot,
    pub scene: Option<Scene>,
    loading: Option<Loading>,
    pub error: Option<String>,
    pub view: View,
    pub time: i32,
    pub model_dirty: bool,
    pub image_dirty: bool,
    pub model_tex: Shown,
    pub render_tex: Shown,
    pub per_frame: f32,
    last_update: Instant,
    pub frame_ms: f32,
    pub rate_window: (Instant, u32),
    pub samples_per_second: f32,
    pub farm: Farm,
    pub connect: crate::connect::Connect,
    pub editor: Editor,
    pub playing: bool,
    pub play_clock: Instant,
    /// The HDR sky in use: file name and bytes (sent with farm jobs).
    pub hdr: Option<(String, Vec<u8>)>,
    /// Where the loaded HDR image is (saved in the sidecar so the scene opens with it).
    pub hdr_path: Option<std::path::PathBuf>,
    /// A different HDR image was picked since the scene was saved.
    pub hdr_dirty: bool,
    /// The HDR now loading, and whether it's the one the opened scene asked for (no change).
    hdr_loading: Option<(Receiver<HdrResult>, bool)>,
    /// The camera slot last loaded or stored (None = auto framed).
    pub slot: Option<i32>,
    /// The Output panel under its toolbar button is open.
    pub output_open: bool,
    pub palette_dirty: bool,
    pub materials_dirty: bool,
    pub cameras_dirty: bool,
    pub layers_dirty: bool,
    pub keys_dirty: bool,
    /// The lights changed since the last save (they go in the sidecar).
    pub lights_dirty: bool,
    /// The light selected in the Lights panel (index into the `lights` setting).
    pub light_sel: Option<usize>,
    /// A light being dragged in the Model view.
    pub light_drag: Option<usize>,
    /// Ctrl+C on a selected light.
    pub light_clip: Option<magic_prism::lights::Light>,
    /// Dragging a rotate ring: the axis, the pointer's angle round it when the drag started, and
    /// the turn's angles then.
    pub ring_drag: Option<(usize, f64, [f64; 3])>,
    /// Dragging the camera gizmo: 0-2 an axis arrow (pan along it), 3-5 a ring (orbit about it).
    pub cam_drag: Option<usize>,
    /// The Lights layer is locked in the timeline (its markers can't be picked).
    pub lights_locked: bool,
    /// The Turn fields' Smooth switch (also used by the rotate rings).
    pub turn_smooth: bool,
    /// The timeline panel's open rows and key cache.
    pub tl: crate::timeline::State,
    /// Cut, copy and paste (clip.rs).
    pub clips: crate::clip::Clips,
    pub pal: crate::palette::PaletteUi,
    pub lib: crate::library::LibraryUi,
    pub log: crate::log::Log,
    pub log_open: bool,
    /// The Report a bug form, while it's open: title, what happened, expected, steps (one a line).
    pub bug_form: Option<[String; 4]>,
    /// Whether the camera was off its keys last frame (to log the change).
    pub cam_was_off: bool,
    /// An object was moved outside the grid during a drag: rebuild it when the drag ends.
    pub regrid_pending: bool,
    pub message: Option<(String, Instant)>,
    pub folded: Folded,
    /// An object being dragged in the world view: the snapshot for undo, the plane height and
    /// the grab point, and how far it has moved so far.
    pub moving: Option<Moving>,
    pub export: Option<crate::export::Export>,
    /// The mouse is over the viewport (keyboard shortcuts for voxels apply).
    pub over_view: bool,
    pub newer: std::sync::Arc<std::sync::Mutex<Option<crate::update::Newer>>>,
    /// The last export's file or folder, for "Show".
    pub exported: Option<PathBuf>,
    pub export_range: (i32, i32),
    /// A Select-mode drag: where it started and the selection before it.
    /// A rectangle being dragged out to select with (view.rs).
    pub marquee: Option<crate::view::Marquee>,
    /// What the Model view's selection highlight was last made from (editor version, model).
    pub sel_shown: Option<(u64, Option<i32>, i32)>,
    title: String,
    confirm_close: bool,
    /// What the Scene info section last gathered about the open file.
    pub info: crate::scene_info::InfoCache,
    /// The Selection panel's fields in progress and the new-model size (selection.rs).
    pub sel_ui: crate::selection::SelectionUi,
    /// The open scene is a new one that hasn't been saved anywhere yet (Save asks where).
    pub untitled: bool,
    /// What's remembered between runs (prefs.rs).
    pub prefs: crate::prefs::Store,
    /// Where the primary button last went down (view.rs `press_in`): where a click is.
    pub press_at: Option<egui::Pos2>,
    /// The way the pointer has gone with the button down (view.rs).
    pub held: crate::view::Held,
    /// The render settings that are saved in the .vox, as they were when the scene was opened or
    /// last saved (`vox_settings::settings_fingerprint`): different now means unsaved.
    saved_look: String,
    /// The scene was unsaved last frame (to log what first made it so).
    was_unsaved: bool,
    /// The outliner's open layers and groups, and its rows (outliner.rs): view state only.
    pub outl: crate::outliner::View,
    /// The History panel (history.rs): view state only.
    pub history: crate::history::HistoryPanel,
    /// Watching the open file for changes made by other programs (watch.rs).
    pub watch: crate::watch::Watch,
    /// The making-of intro's settings (making_of.rs; kept in the sidecar), as saved, and the
    /// saves last found beside the open file (scene, when, what).
    pub making_of: crate::making_of::Settings,
    pub making_of_saved: crate::making_of::Settings,
    pub making_of_found: Option<(PathBuf, Instant, Vec<crate::making_of::Save>)>,
    /// The Render view's picture so far has the camera's motion blur (view.rs traced_frame).
    pub live_blur: bool,
    /// The renderer's `changes` that pixel art's scene colours were last worked out at (sync_looks).
    pub looks_of: u64,
}

fn load(path: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    load_bytes(bytes)
}

/// The name a new scene has until it's saved.
pub const UNTITLED: &str = "untitled.vox";

fn load_bytes(bytes: Vec<u8>) -> Result<Loaded, String> {
    let t = Instant::now();
    let mut file = magic_prism::vox::parse(&bytes)?;
    // Keys written for MagicaVoxel to play eases (see objects::bake_eases) aren't real keys.
    crate::objects::strip_baked(&mut file);
    let frames = animation_length(&file);
    let outline = outliner::build(&file);
    let bounds = node_bounds(&file, 0);
    let baker = SceneBaker::new(file, 0)?;
    let materials = build_material_table(&baker.file);
    Ok(Loaded { bytes, baker, materials, outline, bounds, frames, seconds: t.elapsed().as_secs_f64() })
}

impl MirrorApp {
    pub fn new(cc: &eframe::CreationContext, path: Option<String>, render: bool) -> Result<Self, String> {
        theme::install(&cc.egui_ctx);
        let rs = cc.wgpu_render_state.as_ref().ok_or("Magic Mirror needs the wgpu renderer")?;
        let info = rs.adapter.get_info();
        let mut renderer = Renderer::with_device(rs.device.clone(), rs.queue.clone(), format!("{} ({:?})", info.name, info.backend));
        // The largest output size this GPU can render (the Output panel's custom size).
        let limits = rs.device.limits();
        crate::units::set_gpu_limits(limits.max_texture_dimension_2d, (limits.max_storage_buffer_binding_size as u64).min(limits.max_buffer_size));
        let settings = schema::defaults();
        let (w, h) = settings::output_size(&settings);
        renderer.resize(w, h);
        let mut app = MirrorApp {
            renderer,
            settings,
            scene: None,
            loading: None,
            error: None,
            view: if render { View::Render } else { View::Model },
            time: 0,
            model_dirty: true,
            image_dirty: false,
            model_tex: Shown::default(),
            render_tex: Shown::default(),
            per_frame: 1.0,
            last_update: Instant::now(),
            frame_ms: 16.0,
            rate_window: (Instant::now(), 0),
            samples_per_second: 0.0,
            farm: Farm::new(),
            connect: crate::connect::Connect::new(Some(cc.egui_ctx.clone())),
            editor: Editor::new(),
            playing: false,
            play_clock: Instant::now(),
            hdr: None,
            hdr_path: None,
            hdr_dirty: false,
            hdr_loading: None,
            slot: None,
            output_open: false,
            palette_dirty: false,
            materials_dirty: false,
            cameras_dirty: false,
            layers_dirty: false,
            keys_dirty: false,
            lights_dirty: false,
            light_sel: None,
            light_drag: None,
            light_clip: None,
            ring_drag: None,
            cam_drag: None,
            lights_locked: false,
            turn_smooth: false,
            tl: Default::default(),
            pal: Default::default(),
            lib: Default::default(),
            log: Default::default(),
            log_open: false,
            bug_form: None,
            cam_was_off: false,
            regrid_pending: false,
            message: None,
            // The History column starts folded on smaller screens.
            folded: Folded { history: cc.egui_ctx.input(|i| i.viewport().monitor_size).is_none_or(|m| m.x < 1800.0), ..Default::default() },
            moving: None,
            export: None,
            over_view: false,
            clips: Default::default(),
            newer: crate::update::check(),
            exported: None,
            export_range: (0, -1),
            marquee: None,
            sel_shown: None,
            title: String::new(),
            confirm_close: false,
            info: Default::default(),
            sel_ui: Default::default(),
            untitled: false,
            prefs: crate::prefs::Store::at(PathBuf::new(), Default::default()),
            press_at: None,
            held: Default::default(),
            saved_look: String::new(),
            was_unsaved: false,
            outl: Default::default(),
            history: Default::default(),
            watch: Default::default(),
            making_of: Default::default(),
            making_of_saved: Default::default(),
            making_of_found: None,
            live_blur: false,
            looks_of: u64::MAX,
        };
        app.prefs = crate::prefs::Store::load(app.prefs_defaults());
        app.prefs_apply();
        crate::folds::seed(&cc.egui_ctx, &app.prefs.prefs.sections);
        match path {
            Some(p) => app.open(PathBuf::from(p)),
            // No file given: a new scene to build in, rather than a blank view.
            None => app.start_empty(),
        }
        Ok(app)
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.log.add("note", &text);
        self.message = Some((text, Instant::now()));
    }

    pub fn unsaved(&self) -> bool {
        !self.editor.changed_models.is_empty() || self.editor.changed_graph || self.palette_dirty || self.materials_dirty || self.cameras_dirty || self.layers_dirty || self.keys_dirty || self.lights_dirty || self.hdr_dirty || self.making_of != self.making_of_saved || (self.scene.is_some() && vox_settings::settings_fingerprint(&self.settings) != self.saved_look)
    }

    /// What `unsaved` sees, in words (for the log when a scene becomes unsaved).
    pub fn unsaved_reasons(&self) -> Vec<String> {
        let mut out: Vec<String> = [
            (!self.editor.changed_models.is_empty(), "models"),
            (self.editor.changed_graph, "objects"),
            (self.palette_dirty, "palette"),
            (self.materials_dirty, "materials"),
            (self.cameras_dirty, "camera slots"),
            (self.layers_dirty, "layers"),
            (self.keys_dirty, "camera keys or end frame"),
            (self.lights_dirty, "lights"),
            (self.hdr_dirty, "HDR sky image"),
            (self.making_of != self.making_of_saved, "making-of intro"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, what)| what.to_string())
        .collect();
        if self.scene.is_some() {
            let now = vox_settings::settings_fingerprint(&self.settings);
            out.extend(vox_settings::fingerprint_changes(&self.saved_look, &now).into_iter().map(String::from));
        }
        out
    }

    /// Ask what to do with unsaved edits. False = cancel.
    fn settle_unsaved(&mut self) -> bool {
        if !self.unsaved() {
            return true;
        }
        let name = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let answer = rfd::MessageDialog::new()
            .set_title("Magic Mirror")
            .set_description(format!("Save the changes to {name}?"))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match answer {
            rfd::MessageDialogResult::Yes => self.save(false),
            rfd::MessageDialogResult::No => true,
            _ => false,
        }
    }

    pub fn open(&mut self, path: PathBuf) {
        if !self.settle_unsaved() {
            return;
        }
        let (tx, rx) = channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(load(&p));
        });
        self.loading = Some(Loading { path, rx, started: Instant::now(), untitled: false });
        self.error = None;
    }

    /// Open a scene from bytes already read, now, on this thread, as File > Open does once the
    /// unsaved changes are settled (the caller settles them): a fresh undo history. The tools'
    /// open_file and new_scene, and the reload of a file changed on disk (watch.rs), come here.
    /// Bytes that aren't a scene change nothing.
    pub(crate) fn open_loaded(&mut self, path: PathBuf, bytes: Vec<u8>, untitled: bool) -> Result<(), String> {
        let d = load_bytes(bytes)?;
        let (tx, rx) = channel();
        let _ = tx.send(Ok(d));
        self.loading = Some(Loading { path, rx, started: Instant::now(), untitled });
        self.error = None;
        self.finish_loading();
        match &self.error {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// New scene (Ctrl+N): one solid model (filled with the palette's first colour) to build in,
    /// not yet a file.
    pub fn new_scene(&mut self) {
        if !self.settle_unsaved() {
            return;
        }
        self.start_empty();
        if self.untitled && self.error.is_none() {
            self.say("New scene: double-click the model to carve and paint it, then save (Ctrl+S) to give it a name");
        }
    }

    /// Show a new scene (it's small, so it's read here rather than on the loading thread),
    /// in the world view with its model selected (double-click it to edit).
    fn start_empty(&mut self) {
        let (tx, rx) = channel();
        let _ = tx.send(load_bytes(vox_write::new_scene()));
        self.loading = Some(Loading { path: PathBuf::from(UNTITLED), rx, started: Instant::now(), untitled: true });
        self.error = None;
        self.finish_loading();
    }

    pub fn loading_label(&self) -> Option<String> {
        self.loading.as_ref().map(|l| format!("Loading {}… {:.1}s", l.path.file_name().unwrap_or_default().to_string_lossy(), l.started.elapsed().as_secs_f32()))
    }

    pub fn pick_file(&mut self) {
        if let Some(p) = self.prefs.dialog("open").add_filter("MagicaVoxel", &["vox"]).pick_file() {
            self.prefs.used("open", &p);
            self.open(p);
        }
    }

    fn finish_loading(&mut self) {
        let Some(l) = &self.loading else { return };
        let Ok(result) = l.rx.try_recv() else { return };
        let path = l.path.clone();
        let untitled = l.untitled;
        self.loading = None;
        match result {
            Err(e) => {
                self.log.add("error", format!("Opening {}: {e}", path.display()));
                self.error = Some(e)
            }
            Ok(d) => {
                let t = Instant::now();
                if let Err(e) = self.renderer.set_scene(&d.baker.grid, &d.materials) {
                    self.log.add("error", format!("Opening {}: {e}", path.display()));
                    self.error = Some(e);
                    return;
                }
                self.log.add("file", format!("Opened {} ({} voxels, {} nodes, {} models, animation 0-{})", path.display(), d.baker.grid.voxel_count, d.baker.file.nodes.len(), d.baker.file.models.len(), d.frames));
                // The file's own render settings and camera (slot 0), over the defaults.
                let from_file = vox_settings::settings_from_vox(&d.baker.file);
                let had_camera = from_file.contains_key("cam.target");
                let mut s = schema::defaults();
                for (k, v) in from_file {
                    s.set(&k, v);
                }
                // Keep this session's output and playback choices.
                for k in ["out.resolution", "out.previewScale", "rt.maxSamples", "dn.enabled", "anim.fps", "anim.loop", "anim.playSamples"] {
                    if let Some(v) = self.settings.0.get(k) {
                        s.set(k, v.clone());
                    }
                }
                // The view toolbar's switches are the app's, not the scene's.
                self.prefs.prefs.apply_view_options(&mut s);
                // So are the sampling settings (bounces, MIS, TR-Shadow): what was last set
                // stays, whatever the file says.
                self.prefs.prefs.apply_sampling(&mut s);
                // And the export sample count.
                self.prefs.prefs.apply_output(&mut s);
                self.settings = s;
                self.untitled = untitled;
                if !untitled {
                    self.prefs.opened(&path);
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let ground = crate::world::opening_ground(&d.baker, untitled, &self.settings);
                self.scene = Some(Scene {
                    path,
                    name,
                    bytes: d.bytes,
                    baker: d.baker,
                    outline: d.outline,
                    bounds: d.bounds,
                    frames: d.frames,
                    load_seconds: d.seconds + t.elapsed().as_secs_f64(),
                    ground,
                });
                self.slot = if had_camera { Some(0) } else { None };
                if !had_camera {
                    self.frame_all();
                }
                // In the world view, nothing being edited (a new scene's model selected).
                crate::world::open_in_world(&mut self.editor, &self.scene.as_ref().unwrap().baker, untitled);
                self.editor.set_origin(if untitled { "New scene".to_string() } else { format!("Open {}", self.scene.as_ref().unwrap().name) }, !untitled);
                self.light_sel = None;
                self.lights_dirty = false;
                self.lights_locked = false;
                let vox_path = self.scene.as_ref().unwrap().path.clone();
                // (A new scene has no file, so no sidecar either.)
                match if untitled { Ok(None) } else { crate::sidecar::load(&vox_path) } {
                    Ok(Some(side)) => {
                        magic_prism::lights::to_settings(&mut self.settings, &side.lights);
                        self.settings.set("lights.on", serde_json::json!(side.lights_on.unwrap_or(true)));
                        self.editor.turns = side.turns.into_iter().map(|t| (t.model, t)).collect();
                        self.editor.locked_layers = side.locked_layers.into_iter().collect();
                        self.lights_locked = side.lights_locked;
                        self.log.add("file", format!("Read {} light(s) and {} open turn(s) from {}", side.lights.len(), self.editor.turns.len(), crate::sidecar::path_for(&vox_path).display()));
                    }
                    Ok(None) => {}
                    Err(e) => self.log.add("error", format!("Ignoring Magic Mirror's sidecar file: {e}")),
                }
                // The making-of intro's settings, as saved (so not an unsaved change).
                self.making_of = crate::making_of::saved_for(&vox_path, untitled);
                self.making_of_saved = self.making_of;
                self.making_of_found = None;
                // The sky's HDR image, as saved with the scene.
                self.hdr_dirty = false;
                if self.settings.string("sky.mode", "uniform") == "hdr" {
                    let saved = if untitled { None } else { crate::sidecar::load(&vox_path).ok().flatten().and_then(|s| s.hdr) };
                    match saved.as_ref().and_then(|h| h.find(&vox_path)) {
                        Some(p) if self.hdr_path.as_deref() == Some(p.as_path()) => {}
                        Some(p) => self.load_hdr(p, true),
                        None => match &saved {
                            Some(h) => self.say(format!("This scene's HDR sky wasn't found ({}): open it under Sky", h.path)),
                            None if self.hdr.is_none() => self.say("This scene uses an HDR sky: open the image under Sky to see it"),
                            None => {}
                        },
                    }
                }
                self.palette_dirty = false;
                self.materials_dirty = false;
                self.cameras_dirty = false;
                self.layers_dirty = false;
                self.keys_dirty = false;
                self.regrid_pending = false;
                self.time = 0;
                self.playing = false;
                self.tl.generation += 1;
                self.tl.opened();
                self.outl = Default::default();
                // A scene with camera keys opens on its keyed view.
                if !self.camera_keys().is_empty() {
                    settings::apply_camera_keys(&mut self.settings, 0.0);
                }
                // The ground's setting as it should be for the scene as opened (normally as the
                // file has it), so opening never makes a scene unsaved.
                self.sync_ground();
                // The render settings as opened: a change from here is something to save.
                self.saved_look = vox_settings::settings_fingerprint(&self.settings);
                self.was_unsaved = false;
                self.changed();
            }
        }
    }

    /// Save over the open file, or (`as_new`) ask where.
    pub fn save(&mut self, as_new: bool) -> bool {
        let Some(scene) = &self.scene else { return false };
        // A new scene has nowhere to be saved over yet.
        let as_new = as_new || self.untitled;
        let path = if as_new {
            // Next to the open file; a new scene, where the last one was saved or opened.
            let dialog = match scene.path.parent().filter(|d| !self.untitled && d.is_dir()) {
                Some(d) => rfd::FileDialog::new().set_directory(d),
                None => self.prefs.dialog(if self.prefs.prefs.folder("save").is_some() { "save" } else { "open" }),
            };
            match dialog.add_filter("MagicaVoxel", &["vox"]).set_file_name(&scene.name).save_file() {
                Some(p) => {
                    self.prefs.used("save", &p);
                    p
                }
                None => return false,
            }
        } else {
            scene.path.clone()
        };
        if self.keys_dirty {
            let keys = self.settings.string("cam.keys", "[]");
            let end = self.settings.num("anim.end", 0.0);
            let file = &mut self.scene.as_mut().unwrap().baker.file;
            vox_settings::keys_to_vox(file, &keys, end);
        }
        // Render settings that differ from the file's (sky type, sun, fog, bounces...) go into
        // its rOBJ entries; only those entries are written again. The ground's height among
        // them, when a model has moved below (or the lowest one above) it.
        self.sync_ground();
        if self.editor.plain_order {
            crate::palette_presets::forget_old_rows(&mut self.scene.as_mut().unwrap().baker.file);
        }
        let look = vox_settings::settings_to_vox(&mut self.scene.as_mut().unwrap().baker.file, &self.settings);
        let scene = self.scene.as_ref().unwrap();
        let mut changes = Changes {
            materials: self.materials_dirty,
            render_objects: self.keys_dirty || look,
            models: self.editor.changed_models.clone(),
            palette: self.palette_dirty,
            cameras: self.cameras_dirty,
            layers: self.layers_dirty,
            graph: self.editor.changed_graph,
        };
        // Eased object moves get a key every frame for MagicaVoxel (it moves linearly).
        let baked = crate::objects::bake_eases(&scene.baker.file);
        if baked.is_some() {
            changes.graph = true;
        }
        let bytes = crate::palette_presets::save(&scene.bytes, baked.as_ref().unwrap_or(&scene.baker.file), &changes);
        if let Err(e) = std::fs::write(&path, &bytes) {
            self.say(format!("Couldn't save: {e}"));
            return false;
        }
        // Lights and open turns go next to it.
        let side = {
            let file = &self.scene.as_ref().unwrap().baker.file;
            let turns = self.editor.turns.values().filter(|t| file.models.get(t.model).is_some_and(|m| crate::turn::fingerprint(m.size, &m.voxels) == t.result)).cloned().collect();
            let mut locked_layers: Vec<i32> = self.editor.locked_layers.iter().copied().collect();
            locked_layers.sort_unstable();
            crate::sidecar::Sidecar {
                version: 1,
                lights: magic_prism::lights::from_settings(&self.settings),
                lights_on: Some(magic_prism::lights::layer_on(&self.settings)),
                turns,
                locked_layers,
                lights_locked: self.lights_locked,
                hdr: self.hdr_path.as_ref().filter(|_| self.hdr.is_some()).map(|h| crate::sidecar::HdrRef::new(&path, h)),
                making_of: Some(self.making_of),
            }
        };
        if let Err(e) = crate::sidecar::save(&path, &side) {
            self.say(format!("Saved the .vox, but couldn't save the lights and turns: {e}"));
        }
        self.lights_dirty = false;
        self.hdr_dirty = false;
        self.making_of_saved = self.making_of;
        self.making_of_found = None;
        // Later saves copy from what's on disk now.
        let chunks = magic_prism::vox::parse(&bytes).map(|f| f.chunks);
        let scene = self.scene.as_mut().unwrap();
        if let Ok(c) = chunks {
            scene.baker.file.chunks = c;
        }
        scene.bytes = bytes;
        scene.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        scene.path = path;
        self.untitled = false;
        self.prefs.opened(&scene.path);
        self.editor.changed_models.clear();
        self.editor.changed_graph = false;
        self.editor.mark_saved();
        self.palette_dirty = false;
        self.materials_dirty = false;
        self.cameras_dirty = false;
        self.layers_dirty = false;
        self.keys_dirty = false;
        self.saved_look = vox_settings::settings_fingerprint(&self.settings);
        let name = scene.name.clone();
        self.say(if as_new { format!("Saved as {name}: you're working on {name} now") } else { format!("Saved {name}") });
        true
    }

    /// The camera, scene or a setting changed: start the render over and redraw the Model view.
    pub fn changed(&mut self) {
        self.renderer.samples = 0;
        self.model_dirty = true;
    }

    /// Grid regions changed (edits, animation): upload them and start over.
    pub fn upload(&mut self, boxes: &[GridBox]) {
        if let Some(s) = &self.scene {
            if !boxes.is_empty() {
                self.renderer.update_regions(&s.baker.grid, boxes);
                self.changed();
            }
        }
        self.model_dirty = true;
    }

    pub fn ground(&self) -> f64 {
        self.scene.as_ref().map(|s| s.baker.grid.origin[2] as f64).unwrap_or(0.0)
    }

    /// The ground's height: fixed when the scene opened (Scene::ground), in both views. (The
    /// renderer gets it through the `ground.height` setting: see world::sync_ground.)
    pub fn model_ground(&self) -> f64 {
        self.scene.as_ref().map(|s| s.ground as f64).unwrap_or(0.0)
    }

    pub fn set_time(&mut self, t: i32) {
        let len = self.timeline_end();
        let Some(s) = &mut self.scene else { return };
        // (0 to the last frame, one before the length: frames.rs.)
        let t = crate::frames::clamp(t, len);
        if t == self.time {
            return;
        }
        let boxes = s.baker.set_time(t);
        s.bounds = node_bounds(&s.baker.file, t);
        // With keys, the camera always goes where they put it: a move that wasn't keyed (with +)
        // is dropped when the frame changes, as in Blender.
        // (Unless the camera row's link is off: then the view stays put while editing.)
        let follow = self.tl.camera_follow && !self.camera_keys().is_empty();
        self.log.detail("frame", format!("Frame {t}{}", if follow { " (camera follows keys)" } else { "" }));
        self.time = t;
        self.upload(&boxes);
        // (Film grain is another frame's, even when nothing moved.)
        self.image_dirty = true;
        if let Some(s) = &self.scene {
            self.editor.sync_editing(&s.baker);
        }
        if follow {
            settings::apply_camera_keys(&mut self.settings, t as f64);
            self.changed();
        }
    }

    /// The camera fields that keys drive.
    const KEYED: [&'static str; 7] = ["cam.target", "cam.yaw", "cam.pitch", "cam.roll", "cam.distance", "cam.fov", "cam.orthoSize"];

    /// Whether the camera differs from where its keys put it at frame `t` (false without keys).
    pub fn camera_off_keys_at(&self, t: i32) -> bool {
        if self.camera_keys().is_empty() {
            return false;
        }
        let mut keyed = settings::Snapshot(Default::default());
        // (With the scene's aperture and focus: keys without them fall back to those.)
        for k in Self::KEYED.iter().chain(["cam.keys", "cam.aperture", "cam.focus"].iter()) {
            if let Some(v) = self.settings.0.get(*k) {
                keyed.set(k, v.clone());
            }
        }
        settings::apply_camera_keys(&mut keyed, t as f64);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-3 * a.abs().max(1.0);
        Self::KEYED.iter().any(|k| match *k {
            "cam.target" => {
                let (a, b) = (self.settings.vec(k, [0.0; 3]), keyed.vec(k, [0.0; 3]));
                (0..3).any(|i| !near(a[i], b[i]))
            }
            "cam.yaw" => {
                let d = (self.settings.num(k, 0.0) - keyed.num(k, 0.0)).rem_euclid(360.0);
                d > 1e-3 && d < 360.0 - 1e-3
            }
            _ => !near(self.settings.num(k, 0.0), keyed.num(k, 0.0)),
        }) || crate::lens::off_keys(&self.settings, &keyed)
    }

    pub fn camera_off_keys(&self) -> bool {
        self.camera_off_keys_at(self.time)
    }

    /// Drop a camera move that wasn't keyed: back to where the keys put it.
    pub fn camera_back_to_keys(&mut self) {
        settings::apply_camera_keys(&mut self.settings, self.time as f64);
        self.changed();
    }

    /// The timeline's length in frames (the N of its end field): the end set in the timeline,
    /// or else the last key in the scene. Frames 0 to N - 1 play and render: see `last_frame`.
    pub fn timeline_end(&self) -> i32 {
        let set = self.settings.num("anim.end", 0.0) as i32;
        if set > 0 {
            return set;
        }
        let last_key = self.camera_keys().iter().filter_map(|k| k["frame"].as_f64()).fold(0.0, f64::max) as i32;
        crate::frames::length(set, self.scene.as_ref().map(|s| s.frames).unwrap_or(0), last_key)
    }

    /// The last frame anywhere in the app (playback, scrubbing, stepping, rendering by default):
    /// one before the timeline's length; 0 for a still (frames.rs).
    pub fn last_frame(&self) -> i32 {
        crate::frames::last_frame(self.timeline_end())
    }

    /// Camera keyframes (the `cam.keys` setting, as in the web app), sorted by frame.
    pub fn camera_keys(&self) -> Vec<serde_json::Value> {
        let mut keys: Vec<serde_json::Value> = serde_json::from_str(&self.settings.string("cam.keys", "[]")).unwrap_or_default();
        keys.retain(|k| k["frame"].as_f64().is_some());
        keys.sort_by(|a, b| a["frame"].as_f64().partial_cmp(&b["frame"].as_f64()).unwrap());
        keys
    }

    /// Set the camera keys (an undo step).
    pub fn set_camera_keys(&mut self, keys: Vec<serde_json::Value>) {
        let before = self.settings.string("cam.keys", "[]");
        let after = serde_json::Value::Array(keys).to_string();
        self.settings.set("cam.keys", serde_json::json!(after.clone()));
        settings::forget_unkeyed_lens(&mut self.settings);
        self.keys_dirty = true;
        self.editor.push_camera_keys(before, after);
    }

    /// Key the current camera at the current frame (replacing a key already there).
    pub fn key_camera(&mut self) {
        let mut keys = self.camera_keys();
        keys.retain(|k| k["frame"].as_f64() != Some(self.time as f64));
        // Unwrap yaw so the camera turns the short way from the previous key.
        let prev = keys.iter().rev().find(|k| k["frame"].as_f64().unwrap() < self.time as f64).and_then(|k| k["yaw"].as_f64());
        let mut yaw = self.settings.num("cam.yaw", -135.0);
        if let Some(p) = prev {
            yaw += ((p - yaw) / 360.0).round() * 360.0;
        }
        let s = &self.settings;
        keys.push(serde_json::json!({
            "frame": self.time, "target": s.vec("cam.target", [0.0; 3]), "yaw": yaw, "pitch": s.num("cam.pitch", 30.0), "roll": s.num("cam.roll", 0.0),
            "distance": s.num("cam.distance", 100.0), "fov": s.num("cam.fov", 45.0), "orthoSize": s.num("cam.orthoSize", 100.0),
            "aperture": settings::live_aperture(s), "focus": settings::live_focus(s),
        }));
        // From now on the keys hold the lens: the Camera panel's Aperture and Focus show and
        // change the keyed values (as for yaw, a change that isn't keyed is dropped).
        crate::lens::hold_as_keyed(&mut self.settings);
        keys.sort_by(|a, b| a["frame"].as_f64().partial_cmp(&b["frame"].as_f64()).unwrap());
        self.set_camera_keys(keys);
        self.editor.name(format!("Key camera at frame {}", self.time));
        self.log.add("key", format!("Keyed the camera at frame {} (yaw {:.1}, pitch {:.1}, distance {:.1})", self.time, self.settings.num("cam.yaw", 0.0), self.settings.num("cam.pitch", 0.0), self.settings.num("cam.distance", 0.0)));
        self.say(format!("Camera key at frame {}", self.time));
    }

    pub fn delete_camera_key(&mut self) {
        self.log.add("key", format!("Removed the camera key at frame {}", self.time));
        let mut keys = self.camera_keys();
        keys.retain(|k| k["frame"].as_f64() != Some(self.time as f64));
        self.set_camera_keys(keys);
        self.editor.name(format!("Delete camera key at frame {}", self.time));
    }

    /// World bounds of the whole scene (inclusive cells).
    pub fn scene_box(&self) -> Option<([i32; 3], [i32; 3])> {
        let g = &self.scene.as_ref()?.baker.grid;
        Some((g.origin, [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1)))
    }

    /// The shape (width / height) the camera frames a scene for: the render output's (the Render
    /// view shows exactly that), and in the Model view the narrower of that and the viewport, so
    /// the scene is whole in both views (they share the camera).
    pub fn frame_aspect(&self) -> f64 {
        let out = crate::camera::output_aspect(&self.settings);
        let (w, h) = (self.renderer.model_width, self.renderer.model_height);
        if matches!(self.view, View::Model) && w > 0 && h > 0 {
            out.min(w as f64 / h as f64)
        } else {
            out
        }
    }

    pub fn frame_all(&mut self) {
        if let Some((lo, hi)) = self.scene_box() {
            let aspect = self.frame_aspect();
            crate::camera::frame_box(&mut self.settings, lo.map(|v| v as f64), hi.map(|v| v as f64), aspect);
            self.slot = None;
            self.changed();
        }
    }

    pub fn frame_selected(&mut self) {
        let node = self.editor.editing.as_ref().map(|e| e.node).or(self.editor.selected);
        match node.and_then(|n| self.scene.as_ref()?.bounds.get(&n).copied()) {
            Some((lo, hi)) => {
                let aspect = self.frame_aspect();
                crate::camera::frame_box(&mut self.settings, lo.map(|v| v as f64), hi.map(|v| v as f64), aspect);
                self.changed();
            }
            None => self.frame_all(),
        }
    }

    /// Load a camera slot from the file.
    /// Go to a camera slot. An empty slot is MagicaVoxel's all-zero camera: target 0, 0, 0 and
    /// pitch and yaw 0 (the distance or zoom stays as it is, since 0 would put the camera on its
    /// target).
    pub fn load_slot(&mut self, id: i32) {
        let Some(s) = &self.scene else { return };
        let mut cam = vox_settings::camera_from_slot(&s.baker.file, id);
        if cam.is_empty() {
            cam.insert("cam.target".into(), serde_json::json!([0.0, 0.0, 0.0]));
            cam.insert("cam.pitch".into(), serde_json::json!(0.0));
            cam.insert("cam.yaw".into(), serde_json::json!(vox_settings::YAW_OFFSET));
        }
        for (k, v) in cam {
            self.settings.set(&k, v);
        }
        self.slot = Some(id);
        self.log.add("camera", format!("Loaded camera slot {id} (yaw {:.1}, pitch {:.1})", self.settings.num("cam.yaw", 0.0), self.settings.num("cam.pitch", 0.0)));
        self.changed();
    }

    /// Store the current view in a camera slot (saved with the .vox, readable by MagicaVoxel).
    pub fn store_slot(&mut self, id: i32) {
        let Some(s) = &mut self.scene else { return };
        let before = s.baker.file.cameras.clone();
        let cams = &mut s.baker.file.cameras;
        let existing = cams.iter().find(|c| c.0 == id).map(|c| c.1.clone());
        let d = vox_settings::slot_from_camera(&self.settings, existing.as_ref());
        cams.retain(|c| c.0 != id);
        cams.push((id, d));
        cams.sort_by_key(|c| c.0);
        let after = cams.clone();
        self.editor.push_camera_slots(before, after);
        self.editor.name(format!("Save camera slot {id}"));
        self.cameras_dirty = true;
        self.slot = Some(id);
        self.log.add("camera", format!("Stored the view in camera slot {id} (yaw {:.1}, pitch {:.1})", self.settings.num("cam.yaw", 0.0), self.settings.num("cam.pitch", 0.0)));
        self.say(format!("Stored the view in camera slot {id} (saved with the .vox)"));
    }

    /// A palette colour or material changed: new material table, and remember to save both.
    pub fn palette_changed(&mut self) {
        if let Some(s) = &self.scene {
            self.renderer.set_materials(&s.baker.grid, &build_material_table(&s.baker.file));
            self.palette_dirty = true;
            self.materials_dirty = true;
            self.changed();
        }
    }

    pub fn open_hdr(&mut self) {
        let Some(p) = self.prefs.dialog("hdr").add_filter("Radiance HDR", &["hdr"]).pick_file() else { return };
        self.prefs.used("hdr", &p);
        self.load_hdr(p, false);
    }

    /// Load an HDR image for the sky in the background. `from_scene`: the one the opened scene
    /// was saved with (not a change to save).
    fn load_hdr(&mut self, p: std::path::PathBuf, from_scene: bool) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display())).and_then(|bytes| {
                let env = magic_prism::hdr::load_environment(&bytes)?;
                Ok((p, bytes, env))
            });
            let _ = tx.send(r);
        });
        self.hdr_loading = Some((rx, from_scene));
    }

    fn finish_hdr(&mut self) {
        let Some((rx, from_scene)) = &self.hdr_loading else { return };
        let Ok(r) = rx.try_recv() else { return };
        let from_scene = *from_scene;
        self.hdr_loading = None;
        match r {
            Ok((path, bytes, env)) => {
                self.renderer.set_environment(&env);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if from_scene {
                    self.log.add("file", format!("Loaded the scene's HDR sky {}", path.display()));
                } else if self.hdr_path.as_ref() != Some(&path) {
                    self.hdr_dirty = true;
                }
                self.hdr = Some((name, bytes));
                self.hdr_path = Some(path);
                self.settings.set("sky.mode", serde_json::json!("hdr"));
                self.changed();
            }
            Err(e) => self.say(format!("Couldn't open the HDR: {e}")),
        }
    }

    pub(crate) fn undone(&mut self, r: crate::edit::Undone) {
        match r {
            crate::edit::Undone::Nothing => {}
            crate::edit::Undone::Voxels(boxes) => self.upload(&boxes),
            crate::edit::Undone::Graph => {
                // A model changed in place (a turn, a resize): rebuild.
                if std::mem::take(&mut self.editor.model_replaced) {
                    self.regrid();
                }
                self.graph_changed(true);
            }
            crate::edit::Undone::Palette => self.palette_changed(),
            crate::edit::Undone::CameraKeys(text) => {
                self.settings.set("cam.keys", serde_json::json!(text));
                settings::forget_unkeyed_lens(&mut self.settings);
                self.keys_dirty = true;
                if self.tl.camera_follow && !self.camera_keys().is_empty() {
                    settings::apply_camera_keys(&mut self.settings, self.time as f64);
                }
                self.changed();
            }
            crate::edit::Undone::CameraSlots => {
                self.cameras_dirty = true;
            }
            crate::edit::Undone::Selection => {
                self.tl.camera_selected = false;
                self.model_dirty = true;
            }
            crate::edit::Undone::Lights(text) => {
                crate::panels::apply_lights_state(&mut self.settings, &text);
                self.lights_dirty = true;
                self.light_sel = self.light_sel.filter(|&i| i < magic_prism::lights::from_settings(&self.settings).len());
                self.changed();
            }
            crate::edit::Undone::Layers => {
                self.layers_dirty = true;
                self.graph_changed(false);
            }
            crate::edit::Undone::Multi(all) => {
                for r in all {
                    self.undone(r);
                }
            }
            crate::edit::Undone::LayerIds(map) => self.relabel_layers(&map),
            crate::edit::Undone::Settings(values) => {
                for (k, v) in values {
                    match v {
                        Some(v) => self.settings.set(&k, v),
                        None => {
                            self.settings.0.remove(&k);
                        }
                    }
                }
                self.image_dirty = true;
                self.changed();
            }
        }
    }

    pub fn undo(&mut self) {
        if let Some(s) = &mut self.scene {
            let r = self.editor.undo(&mut s.baker);
            self.log.add("undo", format!("Undo: {}", undone_name(&r)));
            self.undone(r);
            if let Some(s) = &self.scene {
                self.editor.reenter(&s.baker);
            }
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = &mut self.scene {
            let r = self.editor.redo(&mut s.baker);
            self.log.add("undo", format!("Redo: {}", undone_name(&r)));
            self.undone(r);
            if let Some(s) = &self.scene {
                self.editor.reenter(&s.baker);
            }
        }
    }

    /// A picture of the view as it is (the Model view, or the Render view's current samples),
    /// as a PNG.
    pub fn view_png(&mut self) -> Option<Vec<u8>> {
        let (w, h, px) = if self.view == View::Model {
            self.renderer.read_model_pixels()?
        } else {
            if self.renderer.width == 0 {
                return None;
            }
            (self.renderer.width, self.renderer.height, self.renderer.read_shown(&settings::post(&self.settings)))
        };
        magic_prism::renderer::encode_png(w, h, &px).ok()
    }

    /// The scene graph changed: place everything again (rebuilding the grid if something left
    /// it, unless a drag is still going), and refresh bounds and, for `structure`, the outliner.
    pub fn graph_changed(&mut self, structure: bool) {
        let Some(s) = &mut self.scene else { return };
        match s.baker.reposition() {
            Some(boxes) => self.upload(&boxes),
            None if self.editor_dragging_object() => self.regrid_pending = true,
            None => self.regrid(),
        }
        // (Grouping changes what outlines go round without moving a voxel.)
        self.renderer.forget_objects();
        self.image_dirty = true;
        let s = self.scene.as_mut().unwrap();
        s.bounds = node_bounds(&s.baker.file, self.time);
        self.tl.generation += 1;
        if structure {
            s.outline = outliner::build(&s.baker.file);
        }
        self.model_dirty = true;
        if let Some(s) = &self.scene {
            self.editor.sync_editing(&s.baker);
        }
    }

    /// Key or unkey the voxels of the model being edited at the current frame.
    pub fn voxel_key(&mut self, add: bool) {
        let Some(node) = self.editor.editing.as_ref().map(|e| e.node) else { return };
        let t = self.time;
        let mut done = false;
        self.edit_keys(|file, t| done = if add { crate::objects::add_voxel_key(file, node, t) } else { crate::objects::delete_voxel_key(file, node, t) });
        if done {
            self.editor.name(if add { format!("Key voxels at frame {t}") } else { format!("Remove voxel key at frame {t}") });
            self.log.add("key", format!("{} the voxels of object {node} at frame {t}", if add { "Keyed" } else { "Removed the voxel key of" }));
            self.say(if add { format!("Keyed the voxels at frame {t}") } else { format!("Removed the voxel key at frame {t}") });
        }
    }

    fn editor_dragging_object(&self) -> bool {
        self.moving.is_some() || self.sel_ui.scrubbing()
    }

    /// Size the grid for the scene as it is now (after something moved outside it).
    pub fn regrid(&mut self) {
        self.regrid_pending = false;
        let Some(s) = &mut self.scene else { return };
        match SceneBaker::new(s.baker.file.clone(), self.time) {
            Ok(b) => {
                s.baker = b;
                let materials = build_material_table(&s.baker.file);
                if let Err(e) = self.renderer.set_scene(&s.baker.grid, &materials) {
                    self.say(e);
                }
                self.changed();
            }
            Err(e) => self.say(format!("Couldn't rebuild the scene: {e}")),
        }
    }

    /// The path to the selected object (open groups, then the object).
    pub fn selected_path(&self) -> Option<Vec<i32>> {
        let n = self.editor.selected?;
        let mut p = self.editor.focus.clone();
        p.push(n);
        Some(p)
    }

    /// Paths to every selected object.
    pub fn selected_paths(&self) -> Vec<Vec<i32>> {
        self.editor
            .objects()
            .into_iter()
            .map(|n| {
                let mut p = self.editor.focus.clone();
                p.push(n);
                p
            })
            .collect()
    }

    /// Change the scene graph with undo, once for every selected object: `f` gets the file and
    /// each path, and returns what to select instead (None keeps it).
    pub fn with_selected(&mut self, structure: bool, mut f: impl FnMut(&mut magic_prism::vox::VoxFile, &[i32]) -> Option<i32>) {
        let paths = self.selected_paths();
        let Some(s) = &mut self.scene else { return };
        if paths.is_empty() {
            return;
        }
        let snap = self.editor.snapshot(&s.baker.file);
        let mut picked = vec![];
        for p in &paths {
            picked.push(f(&mut s.baker.file, p).or(p.last().copied()));
        }
        self.editor.commit_graph(snap, &s.baker.file);
        let mut it = picked.into_iter().flatten();
        self.editor.select_only(it.next());
        self.editor.also = it.collect();
        self.graph_changed(structure);
    }

    /// Change the scene graph with undo: `f` gets the file and the selected path.
    pub fn with_graph(&mut self, structure: bool, f: impl FnOnce(&mut magic_prism::vox::VoxFile, &[i32], &[i32]) -> Option<i32>) {
        let path = self.selected_path().unwrap_or_default();
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        let focus = self.editor.focus.clone();
        let select = f(&mut s.baker.file, &path, &focus);
        self.editor.commit_graph(snap, &s.baker.file);
        if let Some(n) = select {
            self.editor.select_only(Some(n));
        }
        self.graph_changed(structure);
    }

    pub fn duplicate_selected(&mut self) {
        if self.editor.selected.is_none() || self.editor.editing.is_some() {
            return;
        }
        let n = self.editor.objects().len();
        let what = self.picked_name();
        self.with_selected(true, crate::objects::duplicate);
        self.editor.name(format!("Duplicate {what}"));
        self.say(if n > 1 { "Duplicated: drag the copies, or use the arrow keys, to move them" } else { "Duplicated: drag it, or use the arrow keys, to move it" });
    }

    /// Ctrl+G: put the selected objects into a new group (selected afterwards).
    pub fn group_selected(&mut self) {
        if self.editor.editing.is_some() {
            return;
        }
        let objs = self.editor.objects();
        if objs.is_empty() {
            self.say("Select the objects to group first");
            return;
        }
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        let focus = self.editor.focus.clone();
        let Some(g) = crate::objects::group(&mut s.baker.file, &focus, &objs) else { return };
        // Its pivot in the middle of what it holds, so turning it turns it on the spot.
        crate::selection::centre_group_pivot(&mut s.baker.file, g);
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.name(format!("Group {} object{}", objs.len(), if objs.len() == 1 { "" } else { "s" }));
        self.editor.select_only(Some(g));
        self.graph_changed(true);
        self.log.add("edit", format!("Grouped objects {objs:?} into group {g}"));
        self.say(format!("Grouped {} object{} (Ctrl+Shift+G ungroups)", objs.len(), if objs.len() == 1 { "" } else { "s" }));
    }

    /// Ctrl+Shift+G: take the objects out of the selected groups (they stay selected).
    pub fn ungroup_selected(&mut self) {
        if self.editor.editing.is_some() {
            return;
        }
        let objs = self.editor.objects();
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        let focus = self.editor.focus.clone();
        let (mut freed, mut errors, mut groups) = (vec![], vec![], 0);
        for o in &objs {
            if !crate::edit::is_group(&s.baker.file, *o) {
                continue;
            }
            let mut path = focus.clone();
            path.push(*o);
            match crate::objects::ungroup(&mut s.baker.file, &path) {
                Ok(k) => {
                    groups += 1;
                    freed.extend(k);
                }
                Err(e) => errors.push(e),
            }
        }
        if groups == 0 {
            self.say(errors.pop().unwrap_or_else(|| "Select a group to ungroup".into()));
            return;
        }
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.name(if groups == 1 { "Ungroup".to_string() } else { format!("Ungroup {groups} groups") });
        let mut it = freed.clone().into_iter();
        self.editor.select_only(it.next());
        self.editor.also = it.collect();
        self.graph_changed(true);
        self.log.add("edit", format!("Ungrouped {groups} group(s) of {objs:?}; objects {freed:?} moved up"));
        self.say(match errors.pop() {
            Some(e) => format!("Ungrouped {groups}; {e}"),
            None => format!("Ungrouped {} object{}", freed.len(), if freed.len() == 1 { "" } else { "s" }),
        });
    }

    pub fn delete_selected(&mut self) {
        if self.editor.selected.is_none() || self.editor.editing.is_some() {
            return;
        }
        let what = self.picked_name();
        self.with_selected(true, |f, path| {
            crate::objects::delete(f, path);
            None
        });
        self.editor.name(format!("Delete {what}"));
        self.editor.select_only(None);
    }

    pub fn toggle_hidden(&mut self) {
        let Some(n) = self.editor.selected else { return };
        let Some(s) = &self.scene else { return };
        // All take the main object's new state.
        let hidden = crate::objects::is_hidden(&s.baker.file, n);
        let what = self.picked_name();
        self.with_selected(true, |f, path| {
            crate::objects::set_hidden(f, *path.last()?, !hidden);
            None
        });
        self.editor.name(format!("{} {what}", if hidden { "Show" } else { "Hide" }));
    }

    pub fn new_model(&mut self) {
        if self.editor.editing.is_some() {
            return;
        }
        let time = self.time;
        let size = self.sel_ui.new_size.map(|v| v.clamp(1, 256));
        // On the ground where the view looks, beside anything already there (world.rs).
        let at = self.new_model_place(size);
        // On the current layer when one has been picked (layers.rs).
        let current = self.tl.current_layer;
        self.with_graph(true, |f, _, focus| crate::layers::add_model_on(f, focus, size, at, time, current));
        self.editor.name(format!("New model {} × {} × {}", size[0], size[1], size[2]));
        let (onto, hidden, locked) = self.new_object_layer();
        // Straight into editing it (selected, one undo step with the add); not on a hidden or
        // locked layer, where it can't be seen or picked.
        if locked {
            self.editor.select_only(None);
        } else if let (false, Some(n), Some(s)) = (hidden, self.editor.selected, &self.scene) {
            self.editor.enter(&s.baker, n);
        }
        self.model_dirty = true;
        let then = if locked { " (the layer is locked: unlock it to edit it)" } else if hidden { " (show the layer to build on it)" } else { ": build on its floor" };
        self.say(format!("New {} × {} × {} model{onto}{then}", size[0], size[1], size[2]));
    }

    /// Move the selected object by whole voxels.
    pub fn nudge(&mut self, d: [i32; 3]) {
        if self.editor.selected.is_none() || self.editor.editing.is_some() {
            return;
        }
        let time = self.time;
        let what = self.picked_name();
        self.with_selected(false, |f, path| {
            crate::objects::translate(f, path, d, time);
            None
        });
        self.editor.name(format!("Nudge {what}"));
    }

    pub fn resize_editing(&mut self, size: [i32; 3]) {
        if let Some(s) = &mut self.scene {
            if self.editor.resize(&mut s.baker, size, self.sel_ui.anchor) {
                self.regrid();
                self.graph_changed(false);
                self.say(format!("Resized to {} × {} × {}", size[0], size[1], size[2]));
            }
        }
    }

    /// Turn the selection (or the model being edited) by any angle; see `Editor::turn`.
    pub fn turn_editing(&mut self, angles: [f64; 3], smooth: bool, live: bool) {
        if let Some(s) = &mut self.scene {
            if let Some(boxes) = self.editor.turn(&mut s.baker, angles, smooth, live) {
                match boxes {
                    Some(b) => {
                        self.upload(&b);
                        self.model_dirty = true;
                    }
                    None => {
                        self.regrid();
                        self.graph_changed(false);
                    }
                }
                if live {
                    return;
                }
                self.say(format!("Turned {:.1}° {:.1}° {:.1}° (X, Y, Z){}", angles[0], angles[1], angles[2], if smooth { ", smoothed" } else { "" }));
            } else {
                self.say("Nothing to turn: select some voxels, or clear the selection to turn the whole model");
            }
        }
    }

    pub fn run_command(&mut self, cmd: crate::edit::Command) {
        if let Some(s) = &mut self.scene {
            let boxes = self.editor.command(&mut s.baker, cmd);
            self.upload(&boxes);
        }
    }

    /// Ctrl+C: the selected voxels (or the whole model) while editing; the selected model in the
    /// world view.
    pub fn copy(&mut self) {
        let Some(s) = &self.scene else { return };
        let n = if self.editor.editing.is_some() {
            self.editor.copy(&s.baker.file)
        } else {
            let model = self.selected_path().and_then(|path| magic_prism::scene::placements(&s.baker.file, self.time).into_iter().find(|(p, _)| *p == path).map(|x| x.1.model));
            match model {
                Some(m) => self.editor.copy_model(&s.baker.file, m),
                None => {
                    self.say("Select a model (not a group) to copy it");
                    return;
                }
            }
        };
        self.say(format!("Copied {n} voxels: Ctrl+V pastes them in place while editing, or as a new model in the world"));
    }

    pub fn cut(&mut self) {
        if self.editor.editing.is_none() || self.editor.selection.is_empty() {
            return self.copy();
        }
        self.copy();
        self.run_command(crate::edit::Command::Clear);
        self.editor.name("Cut voxels");
    }

    /// Ctrl+V: while editing, the copied voxels go back into the edited model where they were
    /// copied from, selected and floating, with the Transform tool on Move to drag them into
    /// place (Flip then flips just them); in the world view, a new model made from them at the
    /// camera's target.
    pub fn paste(&mut self) {
        let Some(clip) = self.editor.clip.clone() else {
            self.say("Nothing copied yet");
            return;
        };
        if self.editor.editing.is_some() {
            let Some(s) = &mut self.scene else { return };
            let (n, boxes) = self.editor.paste_in_place(&mut s.baker);
            self.upload(&boxes);
            if n == 0 {
                self.say("The copied voxels don't fit in this model");
                return;
            }
            self.editor.tool = crate::edit::Tool::Transform;
            self.editor.opts.transform = crate::edit::TransformKind::Move;
            self.say(format!("Pasted {n} voxels in place, selected: drag to move them, Flip flips just them, and what they cover comes back as they move off it"));
            return;
        }
        let size = clip.size().map(|v| v.clamp(1, 256));
        let t = self.settings.vec("cam.target", [0.0; 3]);
        let at = [t[0].round() as i32, t[1].round() as i32, self.model_ground() as i32];
        let time = self.time;
        let current = self.tl.current_layer;
        self.with_graph(true, |f, _, focus| {
            let n = crate::layers::add_model_on(f, focus, size, at, time, current)?;
            let m = f.models.len() - 1;
            f.models[m].voxels = clip.cells.iter().filter(|(p, _)| (0..3).all(|i| p[i] < 256)).map(|(p, c)| [p[0] as u8, p[1] as u8, p[2] as u8, *c]).collect();
            Some(n)
        });
        self.editor.name("Paste as a new model");
        let (onto, _, locked) = self.new_object_layer();
        if locked {
            self.editor.select_only(None);
        }
        self.say(format!("Pasted as a new model{onto}{}", if locked { " (the layer is locked: unlock it to move it)" } else { "" }));
    }

    /// The scene as a .vox in memory, edits included (nothing is written to disk).
    fn current_vox(&self) -> Option<Vec<u8>> {
        let s = self.scene.as_ref()?;
        let changes = Changes {
            models: self.editor.changed_models.clone(),
            palette: self.palette_dirty,
            cameras: false,
            layers: self.layers_dirty,
            graph: self.editor.changed_graph,
            render_objects: false,
            materials: self.materials_dirty,
        };
        Some(crate::palette_presets::save(&s.bytes, &s.baker.file, &changes))
    }

    fn start_export(&mut self, target: crate::export::Target) {
        self.sync_ground();
        let Some(vox) = self.current_vox() else { return };
        let mut settings = Snapshot(self.settings.0.clone());
        settings.set("anim.frame", serde_json::json!(self.time));
        let keys = self.camera_keys().len();
        let off = self.camera_off_keys();
        let camera = match &target {
            // Motion blur needs to know how the camera moves on from here. On its keys, the camera
            // they give is the live one.
            crate::export::Target::Image(_) if keys > 0 && !off && settings::motion_blur(&settings).is_some() => format!("{keys} camera keys, for the motion blur"),
            // A still image is what the Render view shows: the live camera, keyed or not.
            crate::export::Target::Image(_) => {
                settings.set("cam.keys", serde_json::json!("[]"));
                "the live camera".to_string()
            }
            crate::export::Target::Animation { .. } | crate::export::Target::Intro { .. } if keys > 0 => {
                if off {
                    self.say("Note: the camera has a move that isn't keyed; the animation follows the camera keys");
                }
                format!("{keys} camera keys")
            }
            _ => "the live camera".to_string(),
        };
        // Exports are always at the full output size.
        let (w, h) = settings::output_size(&{
            let mut s = Snapshot(settings.0.clone());
            s.set("out.previewScale", serde_json::json!(1.0));
            s
        });
        self.log.add(
            "export",
            format!(
                "Start {} at {}x{}, {} samples, frame {}, using {camera}; camera yaw {:.1} pitch {:.1} distance {:.1} {}",
                match &target {
                    crate::export::Target::Image(p) => format!("image {}", p.display()),
                    crate::export::Target::Animation { dir, first, last, .. } => format!("frames {first}-{last} to {}", dir.display()),
                    crate::export::Target::Intro { dir, first, .. } => format!("the making-of intro alone, ending on frame {first}, to {}", dir.display()),
                },
                w,
                h,
                self.settings.num("anim.exportSamples", 256.0),
                self.time,
                self.settings.num("cam.yaw", 0.0),
                self.settings.num("cam.pitch", 0.0),
                self.settings.num("cam.distance", 0.0),
                self.settings.string("cam.projection", "pers"),
            ),
        );
        let hdr = self.hdr.as_ref().filter(|_| self.settings.string("sky.mode", "uniform") == "hdr").map(|h| h.1.clone());
        let samples = self.settings.num("anim.exportSamples", 256.0).max(1.0) as u32;
        let intro = self.intro_job(&target);
        self.export = Some(crate::export::Export::start_with(vox, settings, hdr, target, samples, intro));
    }

    /// Render the current frame at full size and save it as a PNG.
    pub fn save_image(&mut self) {
        let Some(s) = &self.scene else { return };
        let stem = s.name.trim_end_matches(".vox").to_string();
        let name = if self.timeline_end() > 0 { format!("{stem}_{:04}.png", self.time) } else { format!("{stem}.png") };
        // The Model view saves what it shows (at its size on screen, without the UI drawn over
        // it); the Render view renders the frame at the output size.
        if self.view == View::Model {
            let name = name.replace(".png", "_model.png");
            let Some((w, h, px)) = self.renderer.read_model_pixels() else { return self.say("The Model view hasn't been drawn yet") };
            if let Some(p) = self.prefs.dialog("export").add_filter("PNG image", &["png"]).set_file_name(&name).save_file() {
                self.prefs.used("export", &p);
                match magic_prism::renderer::encode_png(w, h, &px).and_then(|b| std::fs::write(&p, b).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        self.say(format!("Saved the Model view ({w} × {h}) to {}", p.display()));
                        self.exported = Some(p);
                    }
                    Err(e) => self.say(format!("Couldn't save {}: {e}", p.display())),
                }
            }
            return;
        }
        if let Some(p) = self.prefs.dialog("export").add_filter("PNG image", &["png"]).set_file_name(&name).save_file() {
            self.prefs.used("export", &p);
            self.start_export(crate::export::Target::Image(p));
        }
    }

    /// Render frames to numbered PNGs in a folder, then a video.
    pub fn render_animation(&mut self) {
        let Some(s) = &self.scene else { return };
        let name = magic_prism::coordinator::safe_name(&s.name);
        let end = self.timeline_end();
        let (first, last) = crate::export::frame_range(self.export_range, end);
        if let Some(dir) = self.prefs.dialog("frames").set_title("Folder for the frames").pick_folder() {
            self.prefs.used_folder("frames", &dir);
            self.start_export(crate::export::Target::Animation { dir, name, first, last: last.max(first) });
        }
    }

    /// The making-of intro for an export: always for Render the intro only, for Render
    /// animation when it's switched on; none (with the reason) when there aren't saves for it.
    fn intro_job(&mut self, target: &crate::export::Target) -> Option<crate::making_of::Job> {
        let want = match target {
            crate::export::Target::Intro { .. } => true,
            crate::export::Target::Animation { .. } => self.making_of.on,
            crate::export::Target::Image(_) => false,
        };
        let s = self.scene.as_ref().filter(|_| want)?;
        let saves = if self.untitled { vec![] } else { crate::making_of::find_saves(&s.path) };
        match crate::making_of::found_text(&saves) {
            Ok(found) => {
                let job = crate::making_of::Job::new(&s.path, &saves, self.making_of.seconds(), self.model_ground());
                self.log.add("export", format!("Making-of intro: {:.1} s from {found}", job.seconds));
                Some(job)
            }
            Err(why) => {
                self.say(format!("{why}; rendering the animation without it"));
                None
            }
        }
    }

    /// Render just the making-of intro: its frames and `<name>_intro.mp4`, in a folder.
    pub fn render_intro_only(&mut self) {
        let Some(s) = &self.scene else { return };
        let saves = if self.untitled { vec![] } else { crate::making_of::find_saves(&s.path) };
        if let Err(why) = crate::making_of::found_text(&saves) {
            return self.say(why);
        }
        let name = magic_prism::coordinator::safe_name(&s.name);
        let (first, _) = crate::export::frame_range(self.export_range, self.timeline_end());
        if let Some(dir) = self.prefs.dialog("frames").set_title("Folder for the intro's frames").pick_folder() {
            self.prefs.used_folder("frames", &dir);
            self.start_export(crate::export::Target::Intro { dir, name, first });
        }
    }

    fn finish_export(&mut self, ctx: &egui::Context) {
        let Some(e) = &mut self.export else { return };
        ctx.request_repaint_after(Duration::from_millis(200));
        let polled = e.poll();
        for line in std::mem::take(&mut e.notes) {
            self.log.add("export", line);
        }
        if let Some(r) = polled {
            self.export = None;
            match r {
                Ok((msg, path)) => {
                    self.exported = Some(path);
                    self.say(msg);
                }
                Err(e) => {
                    self.log.add("error", format!("Export: {e}"));
                    self.say(e)
                }
            }
        }
    }

    /// Bring the next unused layer into use (MagicaVoxel has 16).
    pub fn add_layer(&mut self) {
        let Some(s) = &mut self.scene else { return };
        let before = crate::edit::layer_state(&s.baker.file);
        let Some(id) = crate::objects::add_layer(&mut s.baker.file) else {
            return self.say("All 16 layers are in use (MagicaVoxel has 16)");
        };
        self.editor.push_layers(before, crate::edit::layer_state(&s.baker.file));
        self.editor.name(format!("Add layer {id}"));
        self.layers_dirty = true;
        // It's the current layer: Paste goes onto it.
        self.tl.set_current_layer(Some(id));
        self.graph_changed(false);
        self.log.add("layers", format!("Added layer {id}"));
        self.say(format!("Added Layer {id}, now the current layer (Paste goes onto it): right-click it to rename it, or drag objects onto it in the Outliner"));
    }

    /// Stop using a layer, deleting its objects (one undo step).
    pub fn remove_layer(&mut self, id: i32) {
        let Some(s) = &mut self.scene else { return };
        let len = self.editor.undo_len();
        let snap = self.editor.snapshot(&s.baker.file);
        let before = crate::edit::layer_state(&s.baker.file);
        let n = crate::objects::remove_layer(&mut s.baker.file, id);
        self.editor.editing = None;
        self.editor.focus.clear();
        self.editor.select_only(None);
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.push_layers(before, crate::edit::layer_state(&s.baker.file));
        self.editor.join_since(len);
        self.editor.name(format!("Remove layer {id}"));
        self.layers_dirty = true;
        self.graph_changed(true);
        self.log.add("layers", format!("Removed layer {id} and its {n} objects"));
        self.say(format!("Removed layer {id} and its {n} object{} (Ctrl+Z brings them back)", if n == 1 { "" } else { "s" }));
    }

    /// Move the selected top-level objects onto a layer.
    pub fn move_selected_to_layer(&mut self, id: i32) {
        if !self.editor.focus.is_empty() {
            return self.say("Objects inside a group follow the group's layer: move the group instead");
        }
        let objs = self.editor.objects();
        if objs.is_empty() {
            return self.say("Select the objects to move onto this layer first");
        }
        let Some(s) = &mut self.scene else { return };
        let snap = self.editor.snapshot(&s.baker.file);
        for &o in &objs {
            crate::objects::set_layer(&mut s.baker.file, o, id);
        }
        self.editor.commit_graph(snap, &s.baker.file);
        self.editor.name(format!("Move {} object{} to layer {id}", objs.len(), if objs.len() == 1 { "" } else { "s" }));
        self.graph_changed(true);
        self.log.add("layers", format!("Moved objects {objs:?} to layer {id}"));
        self.say(format!("Moved {} object{} to layer {id}", objs.len(), if objs.len() == 1 { "" } else { "s" }));
    }

    pub fn set_layer_hidden(&mut self, layer: i32, hidden: bool) {
        if let Some(s) = &mut self.scene {
            crate::objects::set_layer_hidden(&mut s.baker.file, layer, hidden);
            self.layers_dirty = true;
            self.graph_changed(false);
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // (Also on the frame Esc leaves a field: that Esc only cancels the field's edit.)
        let typing = crate::fields::typing(ctx);
        let k = |key: egui::Key| ctx.input(|i| i.key_pressed(key));
        // Ctrl (Cmd): held now, or held for a key pressed this frame (a quick Ctrl+key can land
        // in one frame, with the modifier state not caught up yet).
        let cmd = ctx.input(|i| i.modifiers.command || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, modifiers, .. } if modifiers.command)));
        let shift = ctx.input(|i| i.modifiers.shift || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, modifiers, .. } if modifiers.shift)));
        if cmd && k(egui::Key::O) {
            self.pick_file();
        }
        if cmd && k(egui::Key::N) {
            self.new_scene();
        }
        if cmd && k(egui::Key::S) {
            self.save(shift);
        }
        if typing {
            return;
        }
        if cmd && k(egui::Key::Z) {
            if shift {
                self.redo()
            } else {
                self.undo()
            }
        }
        if cmd && k(egui::Key::Y) {
            self.redo();
        }
        // Ctrl+[ and Ctrl+]: move the selected objects (or the current layer) up or down the list
        // (reorder.rs); held, they repeat.
        if cmd && self.scene.is_some() && (k(egui::Key::OpenBracket) || k(egui::Key::CloseBracket)) {
            self.move_step(k(egui::Key::OpenBracket));
        }
        // A selected light takes Delete, Ctrl+D / C / V, the arrow keys, F and Esc, except over
        // the timeline (where they work on the selected keys), and not while its layer is locked.
        let light = self.light_sel.is_some() && self.editor.editing.is_none() && self.clip_area() != crate::clip::Area::Timeline;
        if light && !self.lights_locked {
            self.light_keys(ctx, cmd, shift);
        }
        // Ctrl+D: duplicate in the world; while editing, select nothing (MagicaVoxel's deselect).
        if cmd && k(egui::Key::D) && !light {
            if self.editor.editing.is_some() {
                self.editor.selection.clear();
                self.editor.version += 1;
                self.model_dirty = true;
            } else {
                self.duplicate_selected();
            }
        }
        if cmd && k(egui::Key::G) {
            if shift {
                self.ungroup_selected();
            } else {
                self.group_selected();
            }
        }
        // Voxel copy and paste only when the mouse is over the view, so Ctrl+C on selected text
        // (the assistant's replies, labels) copies the text.
        // With the clipboard on, egui turns Ctrl+C / X / V into Copy / Cut / Paste events rather
        // than key presses, so look for both.
        let (copy, cut, paste, text) = ctx.input(|i| {
            let ev = |f: &dyn Fn(&egui::Event) -> bool| i.events.iter().any(f);
            let text = i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None });
            (
                (cmd && i.key_pressed(egui::Key::C)) || ev(&|e| matches!(e, egui::Event::Copy)),
                (cmd && i.key_pressed(egui::Key::X)) || ev(&|e| matches!(e, egui::Event::Cut)),
                (cmd && i.key_pressed(egui::Key::V)) || text.is_some(),
                text,
            )
        });
        // They act on whatever the mouse is over (clip.rs).
        let area = self.clip_area();
        let (copy, cut, paste) = if light { (false, false, false) } else { (copy, cut, paste) };
        if copy {
            self.clipboard(area, crate::clip::Cmd::Copy, None);
        }
        if cut {
            self.clipboard(area, crate::clip::Cmd::Cut, None);
        }
        if paste {
            self.clipboard(area, crate::clip::Cmd::Paste, text.as_deref());
        }
        // Ctrl+A in the world: every visible object in the open group (or at the top level);
        // Ctrl+Shift+A: none.
        if let (false, Some(s)) = (self.editor.editing.is_some(), &self.scene) {
            if cmd && k(egui::Key::A) {
                let file = &s.baker.file;
                self.editor.select_only(None);
                if !shift {
                    let all: Vec<i32> = crate::objects::children_at(file, &self.editor.focus)
                        .into_iter()
                        .filter(|n| !crate::objects::is_hidden(file, *n) && !self.editor.locked(file, *n))
                        .filter(|n| !matches!(file.nodes.get(n), Some(magic_prism::vox::Node::Transform { layer, .. }) if file.hidden_layers.contains(layer)))
                        .collect();
                    for n in all.into_iter().rev() {
                        self.editor.select_add(n);
                    }
                }
                self.tl.camera_selected = false;
                self.model_dirty = true;
            }
        }
        if let (true, Some(s)) = (self.editor.editing.is_some(), &self.scene) {
            if cmd && k(egui::Key::A) {
                if shift {
                    self.editor.selection.clear();
                } else {
                    self.editor.select_all(&s.baker.file);
                }
            }
            if cmd && k(egui::Key::I) {
                self.editor.invert_selection(&s.baker.file);
            }
        }
        // Ctrl+1 / 2 / 3 while editing: repeat strokes along X / Y / Z (the Edit panel's toggles).
        if cmd && self.editor.editing.is_some() {
            for (i, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3].into_iter().enumerate() {
                if k(key) {
                    self.editor.axis_repeat[i] = !self.editor.axis_repeat[i];
                    self.say(format!("Repeat along {} {}", ["X", "Y", "Z"][i], if self.editor.axis_repeat[i] { "on" } else { "off" }));
                }
            }
        }
        if cmd {
            return;
        }
        if k(egui::Key::Num1) {
            self.view = View::Model;
        }
        if k(egui::Key::Num2) {
            self.view = View::Render;
        }
        // 7 stores the view in the current camera slot (0 if none picked yet); 8 loads it back.
        if k(egui::Key::Num7) && self.scene.is_some() {
            self.store_slot(self.slot.unwrap_or(0));
        }
        // 5 (and 6, as before) looks square at the nearest side, top or bottom (camera.rs
        // `square_view`); K keys the camera at this frame.
        if (k(egui::Key::Num5) || k(egui::Key::Num6)) && self.scene.is_some() {
            self.square_view();
        }
        if k(egui::Key::K) && self.scene.is_some() {
            self.key_camera();
        }
        if k(egui::Key::Num8) {
            let id = self.slot.unwrap_or(0);
            self.load_slot(id);
            self.say(format!("Loaded camera slot {id}"));
        }
        // F frames the selection; while editing it picks Face mode (MagicaVoxel's key).
        if k(egui::Key::F) && self.editor.editing.is_none() {
            self.frame_selected();
        }
        if k(egui::Key::Escape) && (self.tl.row_drag.is_some() || self.outl.drag.is_some()) {
            // (Cancels a row drag: the panels see the key.)
        } else if k(egui::Key::Escape) && !self.tl.keys.is_empty() {
            self.tl.keys.clear();
        } else if light {
            // (Esc on a light: light_keys.)
        } else if k(egui::Key::Escape) || k(egui::Key::Tab) {
            self.editor.exit();
            self.model_dirty = true;
        }
        if k(egui::Key::Space) {
            self.playing = !self.playing;
            self.play_clock = Instant::now();
        }
        // Delete takes out the selected keys if there are any, else the selected objects.
        if !self.tl.keys.is_empty() && (k(egui::Key::Delete) || k(egui::Key::Backspace)) {
            self.delete_selected_keys();
        } else if self.editor.editing.is_none() && self.editor.selected.is_some() && !light {
            if k(egui::Key::Delete) || k(egui::Key::Backspace) {
                self.delete_selected();
            }
            if k(egui::Key::H) {
                self.toggle_hidden();
            }
            // R turns the selected objects 90° clockwise about Z, Shift+R counter-clockwise
            // (while editing, R is MagicaVoxel's Marquee Rect, below).
            if k(egui::Key::R) {
                self.rotate_selected(if shift { 1 } else { -1 });
            }
            // Arrow keys move along the world axis nearest the screen direction.
            let yaw = self.settings.num("cam.yaw", -135.0).to_radians();
            let (right, fwd) = ([-yaw.sin(), yaw.cos()], [-yaw.cos(), -yaw.sin()]);
            let snap = |v: [f64; 2]| if v[0].abs() > v[1].abs() { [v[0].signum() as i32, 0, 0] } else { [0, v[1].signum() as i32, 0] };
            let step = if shift { 10 } else { 1 };
            let mut d = [0; 3];
            for (key, dir) in [(egui::Key::ArrowRight, snap(right)), (egui::Key::ArrowLeft, snap([-right[0], -right[1]])), (egui::Key::ArrowUp, snap(fwd)), (egui::Key::ArrowDown, snap([-fwd[0], -fwd[1]])), (egui::Key::PageUp, [0, 0, 1]), (egui::Key::PageDown, [0, 0, -1])] {
                if k(key) {
                    for i in 0..3 {
                        d[i] += dir[i] * step;
                    }
                }
            }
            if d != [0; 3] {
                self.nudge(d);
            }
        }
        if k(egui::Key::Comma) {
            self.set_time(self.time - 1);
        }
        if k(egui::Key::Period) {
            self.set_time(self.time + 1);
        }
        // MagicaVoxel's brush keys.
        use crate::edit::{Brush, Tool};
        if self.editor.editing.is_some() {
            if (k(egui::Key::Delete) || k(egui::Key::Backspace)) && !self.editor.selection.is_empty() {
                self.run_command(crate::edit::Command::Clear);
            }
            // Arrow keys (and Page Up / Down) shift the selection, or the whole model, one voxel
            // (Shift: 10) along the axis nearest the screen direction, wrapping round its edges.
            let yaw = self.settings.num("cam.yaw", -135.0).to_radians();
            let (right, fwd) = ([-yaw.sin(), yaw.cos()], [-yaw.cos(), -yaw.sin()]);
            let snap = |v: [f64; 2]| if v[0].abs() > v[1].abs() { [v[0].signum() as i32, 0, 0] } else { [0, v[1].signum() as i32, 0] };
            let step = if shift { 10 } else { 1 };
            let mut d = [0; 3];
            // (Left and right the other way round from object nudges, as asked after testing.)
            for (key, dir) in [(egui::Key::ArrowRight, snap([-right[0], -right[1]])), (egui::Key::ArrowLeft, snap(right)), (egui::Key::ArrowUp, snap(fwd)), (egui::Key::ArrowDown, snap([-fwd[0], -fwd[1]])), (egui::Key::PageUp, [0, 0, 1]), (egui::Key::PageDown, [0, 0, -1])] {
                if k(key) {
                    for i in 0..3 {
                        d[i] += dir[i] * step;
                    }
                }
            }
            if d != [0; 3] {
                self.run_command(crate::edit::Command::Shift(d));
            }
            // MagicaVoxel's keys: A / E / P the actions, L / V / F / B / T the modes, M Marquee,
            // N Region Select, R Marquee Rect, - and + the Voxel brush size.
            for (key, tool) in [(egui::Key::A, Tool::Attach), (egui::Key::E, Tool::Erase), (egui::Key::P, Tool::Paint), (egui::Key::M, Tool::Marquee), (egui::Key::S, Tool::Marquee), (egui::Key::N, Tool::RegionSelect)] {
                if k(key) {
                    self.editor.tool = tool;
                }
            }
            for (key, brush) in [(egui::Key::L, Brush::Geometry), (egui::Key::V, Brush::Voxel), (egui::Key::F, Brush::Face), (egui::Key::B, Brush::Box), (egui::Key::T, Brush::Pattern)] {
                if k(key) {
                    self.editor.brush = brush;
                    if !self.editor.tool.draws() {
                        self.editor.tool = Tool::Attach;
                    }
                }
            }
            if k(egui::Key::R) {
                self.editor.tool = Tool::Marquee;
                self.editor.opts.marquee = crate::edit::MarqueeKind::Rect;
            }
            if k(egui::Key::Minus) {
                self.editor.opts.size = (self.editor.opts.size - 1).max(1);
            }
            if k(egui::Key::Plus) || k(egui::Key::Equals) {
                self.editor.opts.size = (self.editor.opts.size + 1).min(64);
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find(|f| !f.path().as_os_str().is_empty()).map(|f| f.path().to_path_buf()));
        if let Some(p) = dropped {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hdr")) {
                self.say("Use Open HDR under Sky for HDR images");
            } else {
                self.open(p);
            }
        }
    }

    fn measure(&mut self) {
        let now = Instant::now();
        let ms = now.duration_since(self.last_update).as_secs_f32() * 1000.0;
        self.last_update = now;
        self.frame_ms = self.frame_ms * 0.9 + ms.min(1000.0) * 0.1;
        if self.view == View::Render {
            self.per_frame = if ms < 18.0 { (self.per_frame * 1.15).min(64.0) } else { (self.per_frame / 1.3).max(1.0) };
        }
        let el = self.rate_window.0.elapsed().as_secs_f32();
        if el >= 1.0 {
            self.samples_per_second = self.rate_window.1 as f32 / el;
            self.rate_window = (now, 0);
        }
    }

    /// Advance the animation while playing.
    fn play(&mut self, ctx: &egui::Context) {
        if !self.playing || self.scene.is_none() {
            return;
        }
        let last = self.last_frame();
        if last == 0 {
            self.playing = false;
            return;
        }
        let ready = match self.view {
            View::Model => self.play_clock.elapsed().as_secs_f64() >= 1.0 / self.settings.num("anim.fps", 30.0).max(1.0),
            View::Render => self.renderer.samples >= self.settings.num("anim.playSamples", 4.0) as u32,
        };
        if ready {
            self.play_clock = Instant::now();
            // 0 to the last frame (one before the length), then round again or stop.
            let (next, more) = crate::frames::next_played(self.time, last, self.settings.boolean("anim.loop", true));
            self.playing = more;
            self.set_time(next);
        }
        ctx.request_repaint();
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let unsaved = self.unsaved();
        // Say in the log what first made the scene unsaved (an open that shows the mark at once
        // can be told from a real edit).
        if unsaved && !self.was_unsaved {
            let name = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
            self.log.add("edit", format!("{name} has unsaved changes: {}", self.unsaved_reasons().join(", ")));
        }
        self.was_unsaved = unsaved;
        let name = self.scene.as_ref().map(|s| s.name.as_str()).unwrap_or("");
        let t = if name.is_empty() { "Magic Mirror".to_string() } else { format!("{}{name} · Magic Mirror", if unsaved { "• " } else { "" }) };
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.confirm_close && self.unsaved() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.settle_unsaved() {
                self.confirm_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl eframe::App for MirrorApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.clips.begin_frame();
        self.measure();
        self.finish_loading();
        self.watch_tick(ui.ctx());
        self.finish_hdr();
        self.sync_ground();
        let ctx = ui.ctx().clone();
        self.finish_export(&ctx);
        self.handle_close(&ctx);
        self.prefs_sync(&ctx);
        // A step made from here on is a new action's (see Editor::name).
        self.editor.seal_name();
        self.keys(&ctx);
        // Selection changes become undo steps once the pointer is let go (a marquee drag is one).
        if !ctx.input(|i| i.pointer.any_down()) && self.editor.record_selection_in(self.scene.as_ref().map(|s| &s.baker.file)) {
            let objs = self.editor.objects();
            let voxels = self.editor.selection.len();
            self.log.detail("select", if self.editor.editing.is_some() { format!("Selected {voxels} voxels") } else { format!("Selected objects {objs:?}") });
        }
        // Tool calls from Claude apps run here, between frames.
        self.connect_tick();
        self.play(&ctx);
        self.update_title(&ctx);
        if self.loading.is_some() || self.hdr_loading.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        ctx.request_repaint_after(Duration::from_secs(2));

        let bar = egui::Frame::new().fill(theme::BENCH).inner_margin(egui::Margin::symmetric(16, 6)).stroke(egui::Stroke::new(1.0, theme::RULE));
        let side = egui::Frame::new().fill(theme::BENCH).inner_margin(egui::Margin::same(14)).stroke(egui::Stroke::new(1.0, theme::RULE));
        egui::Panel::top("toolbar").exact_size(44.0).frame(bar).show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").exact_size(30.0).frame(bar).show(ui, |ui| self.status_bar(ui));
        self.disk_notice(ui);
        let mut open = !self.folded.left;
        egui::Panel::left("palette").default_size(250.0).size_range(190.0..=460.0).frame(side).show_collapsible(ui, &mut open, |ui| crate::column_fit::within(ui, |ui| self.left_column(ui)));
        let mut open = !self.folded.tools;
        // Model view: a narrow column of tools, three to a row. Render view: the render settings,
        // which need room for their sliders (each keeps its own width).
        let tools = if self.view == View::Render {
            egui::Panel::left("render-settings").default_size(290.0).size_range(220.0..=480.0)
        } else {
            egui::Panel::left("tool-column").default_size(156.0).size_range(140.0..=320.0)
        };
        tools.resizable(true).frame(side).show_collapsible(ui, &mut open, |ui| crate::column_fit::within(ui, |ui| self.tool_column(ui)));
        let mut open = !self.folded.right;
        egui::Panel::right("right").default_size(320.0).size_range(260.0..=520.0).frame(side).show_collapsible(ui, &mut open, |ui| crate::column_fit::within(ui, |ui| self.right_column(ui)));
        let mut open = !self.folded.history;
        let mut history_act = None;
        egui::Panel::right("history").default_size(300.0).size_range(220.0..=600.0).frame(side).show_collapsible(ui, &mut open, |ui| crate::column_fit::within(ui, |ui| history_act = self.history.ui(ui, &self.editor, &self.connect, self.scene.is_some())));
        if let Some(a) = history_act {
            self.history_act(a);
        }
        let mut open = !self.folded.timeline;
        let tl_frame = egui::Frame::new().fill(theme::BENCH).inner_margin(egui::Margin { left: 10, right: 10, top: 6, bottom: 4 }).stroke(egui::Stroke::new(1.0, theme::RULE));
        egui::Panel::bottom("timeline").default_size(230.0).size_range(90.0..=640.0).resizable(true).frame(tl_frame).show_collapsible(ui, &mut open, |ui| {
            self.clips.hover(ui, crate::clip::Area::Timeline);
            self.timeline_panel(ui)
        });
        let mut open = !self.folded.rail;
        egui::Panel::bottom("rail").frame(side).show_collapsible(ui, &mut open, |ui| {
            self.clips.hover(ui, crate::clip::Area::Camera);
            self.camera_rail(ui)
        });
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui, frame));
        self.log_window(&ctx);
        if let Some(t) = self.clips.outgoing.take() {
            ctx.copy_text(t);
        }
        crate::fields::end_frame(&ctx);
    }

    fn on_exit(&mut self) {
        self.prefs_flush();
    }
}

impl MirrorApp {
    /// The Log window (status bar → Log).
    fn log_window(&mut self, ctx: &egui::Context) {
        if !self.log_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Log").open(&mut open).default_size([640.0, 360.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut v = self.log.verbose;
                if ui.checkbox(&mut v, "Verbose").on_hover_text("Also log frame changes, camera moves, key edits and Claude's tool calls").changed() {
                    self.log.verbose = v;
                    self.log.add("app", format!("Verbose log {}", if v { "on" } else { "off" }));
                }
                if ui.button("Copy all").clicked() {
                    ui.ctx().copy_text(self.log.tail(usize::MAX).join("\n"));
                }
                if ui.button(format!("{} Report a bug…", crate::icons::BUG)).on_hover_text("Write a bug report with the app's state, this log and a picture of the view, and add it to the bug list").clicked() {
                    self.bug_form = Some(Default::default());
                }
                if ui.button("Bug folder").on_hover_text(crate::bugs::dir().display().to_string()).clicked() {
                    let d = crate::bugs::dir();
                    let _ = std::fs::create_dir_all(&d);
                    crate::farm::reveal(&d);
                }
                ui.label(theme::dim(self.log.path.display().to_string()));
            });
            ui.separator();
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                for l in self.log.tail(1000) {
                    ui.add(egui::Label::new(egui::RichText::new(l).monospace().size(11.0)).selectable(true));
                }
            });
        });
        if !open {
            self.log_open = false;
        }
        self.bug_window(ctx);
    }

    /// Report a bug: the user's words, saved with the state, the log and a picture of the view.
    fn bug_window(&mut self, ctx: &egui::Context) {
        let Some(form) = &mut self.bug_form else { return };
        let mut open = true;
        let mut submit = false;
        egui::Window::new("Report a bug").open(&mut open).default_width(460.0).show(ctx, |ui| {
            let labels = ["Title (what's wrong, in a few words)", "What happened", "What you expected", "Steps to make it happen (one a line)"];
            for (i, l) in labels.iter().enumerate() {
                ui.label(theme::dim(*l));
                if i == 0 {
                    ui.text_edit_singleline(&mut form[i]);
                } else {
                    ui.add(egui::TextEdit::multiline(&mut form[i]).desired_rows(if i == 3 { 4 } else { 2 }).desired_width(f32::INFINITY));
                }
            }
            ui.label(theme::dim("The report also gets the app's state, the last 300 log lines (turn on Verbose and do it again for more detail) and a picture of the view."));
            ui.horizontal(|ui| {
                if ui.add_enabled(!form[0].trim().is_empty(), egui::Button::new("Save report")).clicked() {
                    submit = true;
                }
            });
        });
        if submit {
            let f = self.bug_form.take().unwrap_or_default();
            let r = crate::bugs::Report { title: f[0].clone(), happened: f[1].clone(), expected: f[2].clone(), steps: f[3].lines().map(String::from).collect(), notes: String::new(), by: "user".into() };
            let png = self.view_png();
            match self.file_bug(&r, 300, png) {
                Ok(p) => self.say(format!("Saved the bug report: {}", p.display())),
                Err(e) => self.say(e),
            }
        } else if !open {
            self.bug_form = None;
        }
    }
}

fn undone_name(r: &crate::edit::Undone) -> &'static str {
    match r {
        crate::edit::Undone::Nothing => "nothing to undo",
        crate::edit::Undone::Voxels(_) => "voxel edit",
        crate::edit::Undone::Graph => "object change",
        crate::edit::Undone::Palette => "palette change",
        crate::edit::Undone::Selection => "selection",
        crate::edit::Undone::CameraKeys(_) => "camera keys",
        crate::edit::Undone::CameraSlots => "camera slots",
        crate::edit::Undone::Multi(_) => "change",
        crate::edit::Undone::Layers => "layers",
        crate::edit::Undone::Lights(_) => "lights",
        crate::edit::Undone::Settings(_) => "settings",
        crate::edit::Undone::LayerIds(_) => "layer order",
    }
}
