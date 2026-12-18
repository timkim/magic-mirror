//! What Magic Mirror remembers between runs, in `preferences.json` in its data folder (next to
//! library-folder.txt): which columns are folded, the view toolbar's switches, the farm's addresses and folder, the window's size and place, the folders the file
//! dialogs were last used in and the files opened lately, which sections of the columns are
//! open (folds.rs), the sampling settings (bounces and the MIS / TR-Shadow switches) and the
//! export sample count, which are the app's and not each scene's.
//!
//! The file is read key by key: a key that's missing or of the wrong kind (an older or newer
//! version, a hand edit, a half-written file) keeps its default and nothing else is lost; a file
//! that isn't JSON at all reads as all defaults. Keys this version doesn't know are written back
//! as they were. It's written to a temporary file and renamed into place, so a crash while
//! saving leaves the old file whole. It's saved shortly after something changes and when the
//! app closes, never every frame.

use crate::app::MirrorApp;
use eframe::egui;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The view toolbar's switches: the key here, the setting it is, and its default.
pub const VIEW_OPTIONS: [(&str, &str, bool); 9] = [
    ("grid", "view.grid", true),
    ("ground", "view.ground", true),
    ("edges", "view.edges", true),
    ("camGizmo", "view.camGizmo", true),
    ("ruler", "view.ruler", false),
    ("thirds", "view.thirds", false),
    ("frame", "view.frame", true),
    ("background", "view.background", true),
    ("shadows", "view.shadows", false),
];

/// The columns that fold, in the order of `Prefs::folded`.
pub const FOLDS: [&str; 6] = ["history", "left", "tools", "right", "rail", "timeline"];

/// The sampling switches that are the app's own: the key here, the setting it is, and what a
/// fresh install starts with. (Not the renderer's fallbacks, which stay MagicaVoxel's: these are
/// what Tim always renders with.)
pub const SAMPLING_FLAGS: [(&str, &str, bool); 3] = [("misReflect", "rt.misReflect", true), ("misScatter", "rt.misScatter", true), ("trShadow", "rt.trShadow", true)];

/// The bounce numbers that are the app's own: key, setting, fresh-install value, and the
/// largest value the panel allows (schema.rs BOUNCE).
pub const SAMPLING_NUMBERS: [(&str, &str, f64, f64); 4] = [("diffuse", "rt.diffuse", 10.0, 16.0), ("specular", "rt.specular", 10.0, 32.0), ("scatter", "rt.scatter", 10.0, 32.0), ("energy", "rt.energy", 3.0, 64.0)];

/// The export sample count (samples per pixel for saved images and animations): the setting,
/// what a fresh install starts with, and the range the panel allows (schema.rs).
pub const EXPORT_SAMPLES: (&str, f64, f64, f64) = ("anim.exportSamples", 256.0, 1.0, 65536.0);

/// How many recent files are kept.
pub const RECENT: usize = 10;

/// The smallest window (as in main.rs).
pub const MIN_WINDOW: [f32; 2] = [800.0, 500.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// Inner size in points, while not maximised.
    pub size: [f32; 2],
    /// Top-left corner of the whole window on the desktop, while not maximised (None: unknown,
    /// e.g. on Wayland).
    pub pos: Option<[f32; 2]>,
    pub maximised: bool,
    /// The size of the monitor the window was on, to tell whether `pos` still makes sense.
    pub monitor: Option<[f32; 2]>,
}

impl Default for Window {
    fn default() -> Self {
        Window { size: [1440.0, 900.0], pos: None, maximised: false, monitor: None }
    }
}

impl Window {
    /// Where to put the window on a monitor of this size, if the remembered place is safe: only
    /// when the monitor is the size it was and the window's title bar would be on it. (A window
    /// left on a second monitor opens wherever the system puts it, rather than risk opening it
    /// off screen once that monitor is gone.)
    pub fn place_on(&self, monitor: [f32; 2]) -> Option<[f32; 2]> {
        let (pos, was) = (self.pos?, self.monitor?);
        let same = (was[0] - monitor[0]).abs() <= 1.0 && (was[1] - monitor[1]).abs() <= 1.0;
        let on = pos[0] >= -16.0 && pos[1] >= -16.0 && pos[0] + 120.0 <= monitor[0] && pos[1] + 60.0 <= monitor[1];
        (same && on && !self.maximised).then_some(pos)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FarmPrefs {
    /// The coordinator's address.
    pub url: String,
    /// This PC's name as a worker.
    pub worker: String,
    /// The port and output folder of the coordinator the app can run itself.
    pub port: u16,
    pub out: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// Folded columns, in the order of `FOLDS`.
    pub folded: [bool; 6],
    /// The view toolbar's switches, in the order of `VIEW_OPTIONS`.
    pub view_options: [bool; 9],
    pub farm: FarmPrefs,
    pub window: Window,
    /// The folder each kind of file dialog was last used in ("open", "save", "export", "hdr").
    pub folders: Vec<(String, String)>,
    /// Files opened or saved lately, newest first.
    pub recent: Vec<String>,
    /// Keys from the file that this version doesn't know, kept as they were.
    pub other: Map<String, Value>,
    /// Which sections of the columns are open, by title (folds.rs). One that has never been
    /// drawn isn't here and gets its own default.
    pub sections: std::collections::BTreeMap<String, bool>,
    /// MIS-Reflect, MIS-Scatter and TR-Shadow, in the order of `SAMPLING_FLAGS`.
    pub sampling_flags: [bool; 3],
    /// Diffuse, Specular and Scatter bounces and Energy, in the order of `SAMPLING_NUMBERS`.
    pub sampling_numbers: [f64; 4],
    /// Samples per pixel for saved images and animations (`EXPORT_SAMPLES`).
    pub export_samples: f64,
    /// Let Claude apps on this PC use the app (the tool server, connect.rs).
    pub claude_apps: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            folded: [false; 6],
            view_options: VIEW_OPTIONS.map(|o| o.2),
            farm: FarmPrefs { url: "http://localhost:8080".into(), worker: String::new(), port: 8080, out: String::new() },
            window: Window::default(),
            folders: vec![],
            recent: vec![],
            other: Map::new(),
            sections: Default::default(),
            sampling_flags: SAMPLING_FLAGS.map(|o| o.2),
            sampling_numbers: SAMPLING_NUMBERS.map(|o| o.2),
            export_samples: EXPORT_SAMPLES.1,
            claude_apps: true,
        }
    }
}

// "view" (Model or Render, remembered by 0.14.0-0.14.3) is known so that it is read and dropped:
// the app always starts in the Model view.
const KNOWN: [&str; 12] = ["version", "view", "folded", "viewOptions", "farm", "window", "folders", "recent", "sections", "sampling", "output", "claudeApps"];

fn pair(v: &Value) -> Option<[f32; 2]> {
    let a = v.as_array()?;
    let (x, y) = (a.first()?.as_f64()?, a.get(1)?.as_f64()?);
    (a.len() == 2 && x.is_finite() && y.is_finite() && x.abs() < 1e6 && y.abs() < 1e6).then_some([x as f32, y as f32])
}

impl Prefs {
    /// The preferences in `text`, over `defaults` for whatever it doesn't say (or says wrongly).
    pub fn parse(text: &str, defaults: Prefs) -> Prefs {
        let mut p = defaults;
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else { return p };
        for (i, name) in FOLDS.iter().enumerate() {
            if let Some(b) = root.get("folded").and_then(|f| f.get(name)).and_then(Value::as_bool) {
                p.folded[i] = b;
            }
        }
        for (i, (name, _, _)) in VIEW_OPTIONS.iter().enumerate() {
            if let Some(b) = root.get("viewOptions").and_then(|f| f.get(name)).and_then(Value::as_bool) {
                p.view_options[i] = b;
            }
        }
        if let Some(f) = root.get("farm") {
            let text = |k: &str| f.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() < 2048).map(String::from);
            if let Some(s) = text("url") {
                p.farm.url = s;
            }
            if let Some(s) = text("worker") {
                p.farm.worker = s;
            }
            if let Some(s) = text("out") {
                p.farm.out = s;
            }
            if let Some(n) = f.get("port").and_then(Value::as_u64).filter(|n| (1024..=65535).contains(n)) {
                p.farm.port = n as u16;
            }
        }
        if let Some(w) = root.get("window") {
            if let Some(s) = w.get("size").and_then(pair).filter(|s| s[0] >= 100.0 && s[1] >= 100.0 && s[0] <= 16384.0 && s[1] <= 16384.0) {
                p.window.size = [s[0].max(MIN_WINDOW[0]), s[1].max(MIN_WINDOW[1])];
            }
            // The place and the monitor it was on go together.
            if let (Some(pos), Some(m)) = (w.get("pos").and_then(pair), w.get("monitor").and_then(pair)) {
                p.window.pos = Some(pos);
                p.window.monitor = Some(m);
            }
            if let Some(b) = w.get("maximised").and_then(Value::as_bool) {
                p.window.maximised = b;
            }
        }
        if let Some(Value::Object(f)) = root.get("folders") {
            for (k, v) in f {
                if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
                    p.set_folder(k, s);
                }
            }
        }
        if let Some(list) = root.get("recent").and_then(Value::as_array) {
            p.recent = vec![];
            for s in list.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()) {
                if !p.recent.iter().any(|r| r == s) && p.recent.len() < RECENT {
                    p.recent.push(s.to_string());
                }
            }
        }
        if let Some(Value::Object(f)) = root.get("sections") {
            for (k, v) in f {
                if let Some(b) = v.as_bool().filter(|_| !k.is_empty() && k.len() < 200) {
                    p.sections.insert(k.clone(), b);
                }
            }
        }
        for (i, (name, _, _)) in SAMPLING_FLAGS.iter().enumerate() {
            if let Some(b) = root.get("sampling").and_then(|f| f.get(name)).and_then(Value::as_bool) {
                p.sampling_flags[i] = b;
            }
        }
        for (i, (name, _, _, max)) in SAMPLING_NUMBERS.iter().enumerate() {
            if let Some(n) = root.get("sampling").and_then(|f| f.get(name)).and_then(Value::as_f64).filter(|n| (0.0..=*max).contains(n)) {
                p.sampling_numbers[i] = n;
            }
        }
        if let Some(n) = root.get("output").and_then(|f| f.get("exportSamples")).and_then(Value::as_f64).filter(|n| (EXPORT_SAMPLES.2..=EXPORT_SAMPLES.3).contains(n)) {
            p.export_samples = n.round();
        }
        if let Some(b) = root.get("claudeApps").and_then(Value::as_bool) {
            p.claude_apps = b;
        }
        for (k, v) in root {
            if !KNOWN.contains(&k.as_str()) {
                p.other.insert(k, v);
            }
        }
        p
    }

    pub fn to_json(&self) -> Value {
        let mut root = self.other.clone();
        root.insert("version".into(), json!(1));
        root.insert("folded".into(), Value::Object(FOLDS.iter().enumerate().map(|(i, n)| (n.to_string(), json!(self.folded[i]))).collect()));
        root.insert("viewOptions".into(), Value::Object(VIEW_OPTIONS.iter().enumerate().map(|(i, o)| (o.0.to_string(), json!(self.view_options[i]))).collect()));
        root.insert("farm".into(), json!({ "url": self.farm.url, "worker": self.farm.worker, "port": self.farm.port, "out": self.farm.out }));
        let w = &self.window;
        let mut win = Map::new();
        win.insert("size".into(), json!(w.size));
        if let (Some(p), Some(m)) = (w.pos, w.monitor) {
            win.insert("pos".into(), json!(p));
            win.insert("monitor".into(), json!(m));
        }
        win.insert("maximised".into(), json!(w.maximised));
        root.insert("window".into(), Value::Object(win));
        root.insert("folders".into(), Value::Object(self.folders.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        root.insert("recent".into(), json!(self.recent));
        root.insert("sections".into(), Value::Object(self.sections.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        let flags = SAMPLING_FLAGS.iter().enumerate().map(|(i, o)| (o.0.to_string(), json!(self.sampling_flags[i])));
        let numbers = SAMPLING_NUMBERS.iter().enumerate().map(|(i, o)| (o.0.to_string(), json!(self.sampling_numbers[i])));
        root.insert("sampling".into(), Value::Object(flags.chain(numbers).collect()));
        root.insert("output".into(), json!({ "exportSamples": self.export_samples }));
        root.insert("claudeApps".into(), json!(self.claude_apps));
        Value::Object(root)
    }

    /// Read the file at `path` over `defaults`; a missing or unreadable file is all defaults.
    pub fn load_from(path: &Path, defaults: Prefs) -> Prefs {
        match std::fs::read_to_string(path) {
            Ok(text) => Prefs::parse(&text, defaults),
            Err(_) => defaults,
        }
    }

    /// Write to `path` by way of a temporary file next to it, renamed into place: the file there
    /// is always a whole one, the old or the new.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let written = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, path)
        })();
        written.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
    }

    pub fn folder(&self, kind: &str) -> Option<&str> {
        self.folders.iter().find(|f| f.0 == kind).map(|f| f.1.as_str())
    }

    /// Remember a dialog's folder. True if that's a change.
    pub fn set_folder(&mut self, kind: &str, dir: &str) -> bool {
        match self.folders.iter_mut().find(|f| f.0 == kind) {
            Some(f) if f.1 == dir => false,
            Some(f) => {
                f.1 = dir.to_string();
                true
            }
            None => {
                self.folders.push((kind.to_string(), dir.to_string()));
                // (Kept in the order they're written in.)
                self.folders.sort();
                true
            }
        }
    }

    /// Put a file at the top of the recent list. True if the list changed.
    pub fn add_recent(&mut self, file: &str) -> bool {
        if file.is_empty() || self.recent.first().is_some_and(|r| r == file) {
            return false;
        }
        self.recent.retain(|r| r != file);
        self.recent.insert(0, file.to_string());
        self.recent.truncate(RECENT);
        true
    }

    pub fn remove_recent(&mut self, file: &str) -> bool {
        let n = self.recent.len();
        self.recent.retain(|r| r != file);
        self.recent.len() != n
    }

    /// Set the view toolbar's switches in `s` to the remembered ones.
    pub fn apply_view_options(&self, s: &mut magic_prism::settings::Snapshot) {
        for (i, (_, key, _)) in VIEW_OPTIONS.iter().enumerate() {
            s.set(key, json!(self.view_options[i]));
        }
    }
}

impl Prefs {
    /// Put the remembered sampling settings into a set of settings (when the app starts and
    /// over every opened file's own: they are the app's, not the scene's).
    pub fn apply_sampling(&self, s: &mut magic_prism::settings::Snapshot) {
        for (i, (_, key, _)) in SAMPLING_FLAGS.iter().enumerate() {
            s.set(key, json!(self.sampling_flags[i]));
        }
        for (i, (_, key, _, _)) in SAMPLING_NUMBERS.iter().enumerate() {
            s.set(key, json!(self.sampling_numbers[i]));
        }
    }

    /// Take the sampling settings as they are now. True if that changed any.
    pub fn take_sampling(&mut self, s: &magic_prism::settings::Snapshot) -> bool {
        let mut changed = false;
        for (i, (_, key, default)) in SAMPLING_FLAGS.iter().enumerate() {
            changed |= put(&mut self.sampling_flags[i], s.boolean(key, *default));
        }
        for (i, (_, key, default, max)) in SAMPLING_NUMBERS.iter().enumerate() {
            changed |= put(&mut self.sampling_numbers[i], s.num(key, *default).clamp(0.0, *max));
        }
        changed
    }

    /// Put the remembered export sample count into a set of settings (when the app starts and
    /// over every opened file's: it's the app's, not the scene's).
    pub fn apply_output(&self, s: &mut magic_prism::settings::Snapshot) {
        s.set(EXPORT_SAMPLES.0, json!(self.export_samples));
    }

    /// Take the export sample count as it is now. True if that changed it.
    pub fn take_output(&mut self, s: &magic_prism::settings::Snapshot) -> bool {
        let (key, default, min, max) = EXPORT_SAMPLES;
        put(&mut self.export_samples, s.num(key, default).clamp(min, max).round())
    }
}

/// The preferences file.
pub fn path() -> PathBuf {
    crate::library::data_dir().join("preferences.json")
}

/// The window to open with (main.rs, before the app exists).
pub fn saved_window() -> Window {
    Prefs::load_from(&path(), Prefs::default()).window
}

/// The app's preferences and when they need saving.
pub struct Store {
    pub prefs: Prefs,
    path: PathBuf,
    /// When the last unsaved change was made.
    changed: Option<Instant>,
    /// The window's remembered place hasn't been tried yet (it waits for the monitor's size), and
    /// how many frames it has waited.
    placing: Option<u32>,
    /// A save failed: said once, not every time.
    complained: bool,
}

/// How long after the last change the file is written (so dragging the window's edge, say, is
/// one save).
const SETTLE: Duration = Duration::from_millis(800);

impl Store {
    pub fn load(defaults: Prefs) -> Store {
        Store::at(path(), defaults)
    }

    pub fn at(path: PathBuf, defaults: Prefs) -> Store {
        Store { prefs: Prefs::load_from(&path, defaults), path, changed: None, placing: Some(0), complained: false }
    }

    pub fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    /// Whether a change has waited long enough to be written.
    pub fn due(&self, now: Instant) -> bool {
        self.changed.is_some_and(|t| now.duration_since(t) >= SETTLE)
    }

    /// Write now if anything changed. The error, the first time one happens.
    pub fn flush(&mut self) -> Option<String> {
        self.changed.take()?;
        match self.prefs.save_to(&self.path) {
            Ok(()) => {
                self.complained = false;
                None
            }
            Err(e) => (!std::mem::replace(&mut self.complained, true)).then_some(e),
        }
    }

    /// A file dialog opening in the folder this kind was last used in (if it's still there).
    pub fn dialog(&self, kind: &str) -> rfd::FileDialog {
        let d = rfd::FileDialog::new();
        match self.prefs.folder(kind).map(Path::new).filter(|p| p.is_dir()) {
            Some(p) => d.set_directory(p),
            None => d,
        }
    }

    /// Remember the folder of a file picked in a dialog of this kind.
    pub fn used(&mut self, kind: &str, file: &Path) {
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            self.used_folder(kind, dir);
        }
    }

    pub fn used_folder(&mut self, kind: &str, dir: &Path) {
        if self.prefs.set_folder(kind, &dir.to_string_lossy()) {
            self.touch();
        }
    }

    /// A file was opened or saved: top of the recent list.
    pub fn opened(&mut self, file: &Path) {
        // The whole path, so the list still works from another folder.
        let full = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        if self.prefs.add_recent(&full.to_string_lossy()) {
            self.touch();
        }
    }

    pub fn forget_recent(&mut self, file: &str) {
        if self.prefs.remove_recent(file) {
            self.touch();
        }
    }
}

/// Set `slot` to `v`. True if that changed it.
fn put<T: PartialEq>(slot: &mut T, v: T) -> bool {
    if *slot == v {
        return false;
    }
    *slot = v;
    true
}

fn put_text(slot: &mut String, v: &str) -> bool {
    if slot == v {
        return false;
    }
    *slot = v.to_string();
    true
}

impl MirrorApp {
    /// The app as it starts, as preferences: what a first run (or a missing key) gets.
    pub fn prefs_defaults(&self) -> Prefs {
        let (url, worker, port, out) = self.farm.remembered();
        let f = &self.folded;
        Prefs {
            folded: [f.history, f.left, f.tools, f.right, f.rail, f.timeline],
            farm: FarmPrefs { url: url.to_string(), worker: worker.to_string(), port, out: out.to_string_lossy().into_owned() },
            ..Default::default()
        }
    }

    /// Put the loaded preferences to work (once, when the app starts). The view isn't one of
    /// them: the app starts in the Model view (or the Render view with --render).
    pub fn prefs_apply(&mut self) {
        let p = &self.prefs.prefs;
        let [history, left, tools, right, rail, timeline] = p.folded;
        self.folded = crate::app::Folded { history, left, tools, right, rail, timeline };
        if let Some(line) = self.connect.set_enabled(p.claude_apps) {
            self.log.add("file", line);
        }
        p.apply_view_options(&mut self.settings);
        p.apply_sampling(&mut self.settings);
        p.apply_output(&mut self.settings);
        self.farm.restore(&p.farm.url, &p.farm.worker, p.farm.port, Path::new(&p.farm.out));
    }

    /// Once a frame: notice what changed (a handful of comparisons; nothing is copied unless it
    /// did), and write the file once the changes have settled.
    pub fn prefs_sync(&mut self, ctx: &egui::Context) {
        self.place_window(ctx);
        let p = &mut self.prefs.prefs;
        let f = &self.folded;
        let mut changed = put(&mut p.folded, [f.history, f.left, f.tools, f.right, f.rail, f.timeline]);
        changed |= put(&mut p.claude_apps, self.connect.enabled());
        for (i, (_, key, default)) in VIEW_OPTIONS.iter().enumerate() {
            changed |= put(&mut p.view_options[i], self.settings.boolean(key, *default));
        }
        changed |= p.take_sampling(&self.settings);
        changed |= p.take_output(&self.settings);
        if let Some(sections) = crate::folds::changes(ctx) {
            changed |= put(&mut p.sections, sections);
        }
        let (url, worker, port, out) = self.farm.remembered();
        changed |= put_text(&mut p.farm.url, url.trim());
        changed |= put_text(&mut p.farm.worker, worker.trim());
        changed |= put(&mut p.farm.port, port);
        if Path::new(&p.farm.out) != out {
            p.farm.out = out.to_string_lossy().into_owned();
            changed = true;
        }
        // The window, once its remembered place has been dealt with.
        if self.prefs.placing.is_none() {
            let (inner, outer, maximised, minimised, fullscreen, monitor) = ctx.input(|i| {
                let v = i.viewport();
                (v.inner_rect, v.outer_rect, v.maximized.unwrap_or(false), v.minimized.unwrap_or(false), v.fullscreen.unwrap_or(false), v.monitor_size)
            });
            if !minimised {
                let w = &mut self.prefs.prefs.window;
                changed |= put(&mut w.maximised, maximised);
                // Size and place are the window's own, not those of the screen it fills.
                if let (false, false, Some(inner)) = (maximised, fullscreen, inner) {
                    let size = [inner.width().round(), inner.height().round()];
                    if size[0] >= MIN_WINDOW[0] - 1.0 && size[1] >= MIN_WINDOW[1] - 1.0 {
                        changed |= put(&mut w.size, size);
                    }
                    if let (Some(outer), Some(m)) = (outer, monitor) {
                        changed |= put(&mut w.pos, Some([outer.min.x.round(), outer.min.y.round()]));
                        changed |= put(&mut w.monitor, Some([m.x.round(), m.y.round()]));
                    }
                }
            }
        }
        if changed {
            self.prefs.touch();
        }
        if self.prefs.due(Instant::now()) {
            self.prefs_flush();
        } else if self.prefs.changed.is_some() {
            ctx.request_repaint_after(SETTLE);
        }
    }

    /// Move the window to where it was last time, once the monitor's size is known (and only if
    /// that place is on it: see `Window::place_on`).
    fn place_window(&mut self, ctx: &egui::Context) {
        let Some(waited) = self.prefs.placing else { return };
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        match monitor {
            Some(m) => {
                if let Some(pos) = self.prefs.prefs.window.place_on([m.x, m.y]) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(pos[0], pos[1])));
                }
                self.prefs.placing = None;
            }
            // Not told the monitor's size (some systems never say): leave the window be.
            None if waited >= 60 => self.prefs.placing = None,
            None => self.prefs.placing = Some(waited + 1),
        }
    }

    /// Write the preferences now if they changed (also when the app closes).
    pub fn prefs_flush(&mut self) {
        if let Some(e) = self.prefs.flush() {
            self.log.add("error", format!("Couldn't save the preferences: {e}"));
        }
    }

    /// The Recent menu's files: name and whole path, newest first.
    pub fn recent_files(&self) -> Vec<(String, String)> {
        self.prefs.prefs.recent.iter().map(|p| (Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone()), p.clone())).collect()
    }

    /// Open a file from the Recent menu (one that's gone is taken off the list).
    pub fn open_recent(&mut self, file: &str) {
        let p = PathBuf::from(file);
        if p.is_file() {
            self.open(p);
        } else {
            self.prefs.forget_recent(file);
            self.say(format!("{file} isn't there any more: taken off the recent list"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mm-prefs-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample() -> Prefs {
        let mut p = Prefs {
            folded: [true, false, true, false, true, false],
            view_options: [false, true, false, true, true, true, false, false, true],
            farm: FarmPrefs { url: "http://192.168.1.20:9000".into(), worker: "attic".into(), port: 9000, out: "D:\\farm out".into() },
            window: Window { size: [1600.0, 1000.0], pos: Some([40.0, 30.0]), maximised: true, monitor: Some([2560.0, 1440.0]) },
            sections: [("Library".to_string(), true), ("Sampling".to_string(), true), ("Outliner".to_string(), false)].into(),
            sampling_flags: [true, false, true],
            sampling_numbers: [4.0, 12.0, 7.0, 0.5],
            export_samples: 1024.0,
            ..Default::default()
        };
        p.set_folder("open", "C:\\scenes");
        p.set_folder("export", "/home/tim/renders");
        p.add_recent("/a/one.vox");
        p.add_recent("/a/two.vox");
        p
    }

    #[test]
    fn saves_and_loads_back_the_same() {
        let dir = scratch("round-trip");
        let file = dir.join("preferences.json");
        let p = sample();
        p.save_to(&file).unwrap();
        assert_eq!(Prefs::load_from(&file, Prefs::default()), p);
        // Nothing left over from the atomic write.
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["preferences.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = scratch("missing");
        let mut d = Prefs::default();
        d.folded[0] = true;
        d.farm.worker = "this-pc".into();
        assert_eq!(Prefs::load_from(&dir.join("nothing-here.json"), d.clone()), d);
        // Saving makes the folder if it isn't there yet (a first run).
        let deep = dir.join("not").join("made").join("yet").join("preferences.json");
        d.save_to(&deep).unwrap();
        assert_eq!(Prefs::load_from(&deep, Prefs::default()), d);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_is_the_defaults() {
        let d = sample();
        for text in ["", "not json", "{\"view\": \"render\", \"folded\": {\"left\": tr", "[1, 2, 3]", "null", "\"view\"", "42", "\u{0}\u{1}\u{2}"] {
            assert_eq!(Prefs::parse(text, d.clone()), d, "{text:?}");
        }
    }

    /// Each key is taken or left on its own: one wrong value doesn't lose the rest.
    #[test]
    fn falls_back_key_by_key() {
        let text = r#"{
            "view": 7,
            "folded": { "left": true, "tools": "yes", "right": null, "unheard-of": true },
            "viewOptions": { "grid": false, "ground": 1, "thirds": true },
            "farm": { "url": "  http://farm:8080  ", "worker": "", "port": 80, "out": 12 },
            "window": { "size": [5, 5], "pos": [10, 20], "maximised": true },
            "folders": { "open": "/scenes", "save": 3, "hdr": "" },
            "recent": ["/a.vox", 5, "/b.vox", "/a.vox", ""]
        }"#;
        let d = Prefs { farm: FarmPrefs { url: "http://localhost:8080".into(), worker: "this-pc".into(), port: 8080, out: "/farm".into() }, ..Default::default() };
        let p = Prefs::parse(text, d.clone());
        assert_eq!(p.folded, [false, true, false, false, false, false]);
        assert_eq!(p.view_options, [false, true, true, true, false, true, true, true, false]);
        assert_eq!(p.farm, FarmPrefs { url: "http://farm:8080".into(), worker: "this-pc".into(), port: 8080, out: "/farm".into() });
        // A silly size is ignored; a place without its monitor is ignored; the rest is kept.
        assert_eq!(p.window, Window { maximised: true, ..Window::default() });
        assert_eq!(p.folders, vec![("open".to_string(), "/scenes".to_string())]);
        assert_eq!(sample().folders.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), vec!["export", "open"]);
        assert_eq!(p.recent, vec!["/a.vox", "/b.vox"]);
        // A whole section of the wrong kind.
        let p = Prefs::parse(r#"{ "folded": 3, "viewOptions": [], "farm": "x", "window": false, "folders": [], "recent": {}, "view": "render" }"#, d.clone());
        assert_eq!(p, d);
    }

    /// A file from an older version (fewer keys) or a newer one (more): what's known is read,
    /// and what isn't is written back untouched.
    #[test]
    fn older_and_newer_files() {
        let old = Prefs::parse(r#"{ "folded": { "left": true } }"#, Prefs::default());
        assert_eq!(old, Prefs { folded: [false, true, false, false, false, false], ..Default::default() });
        let new = Prefs::parse(r#"{ "version": 9, "view": "render", "theme": { "accent": "teal" }, "folded": { "left": true, "inspector": true } }"#, Prefs::default());
        assert!(new.folded[1]);
        let out = new.to_json();
        assert_eq!(out["theme"]["accent"], "teal");
        // The view isn't remembered any more: read without error, and dropped.
        assert!(out.get("view").is_none());
        assert_eq!(Prefs::parse(&out.to_string(), Prefs::default()), new);
    }

    /// Files from before the History panel folded an "assistant" column: they still load (that
    /// fold is ignored: the History column is new), and the switch for Claude apps defaults to
    /// on and is remembered.
    #[test]
    fn files_from_the_assistant_days_load() {
        let old = Prefs::parse(r#"{ "version": 1, "folded": { "assistant": true, "left": true, "tools": false, "right": false, "rail": true, "timeline": false } }"#, Prefs::default());
        assert_eq!(old.folded, [false, true, false, false, true, false]);
        assert!(old.claude_apps);
        assert!(old.other.is_empty(), "nothing unknown at the top level");
        let off = Prefs::parse(r#"{ "claudeApps": false }"#, Prefs::default());
        assert!(!off.claude_apps);
        assert_eq!(off.to_json()["claudeApps"], false);
        assert_eq!(Prefs::parse(&off.to_json().to_string(), Prefs::default()), off);
        assert!(Prefs::parse(r#"{ "claudeApps": "no" }"#, Prefs::default()).claude_apps, "the wrong kind keeps the default");
        assert_eq!(Prefs::default().to_json()["folded"]["history"], false);
    }

    /// The write goes to a temporary file first: when it can't be finished, the file that was
    /// there is still whole, and a stray temporary file from a crash is simply written over.
    #[test]
    fn writes_are_atomic() {
        let dir = scratch("atomic");
        let file = dir.join("preferences.json");
        let first = sample();
        first.save_to(&file).unwrap();
        // A crash half-way through an earlier save left this behind.
        std::fs::write(dir.join("preferences.json.tmp"), "{ \"view\": \"mod").unwrap();
        let mut second = first.clone();
        second.folded[0] = false;
        second.add_recent("/a/three.vox");
        second.save_to(&file).unwrap();
        assert_eq!(Prefs::load_from(&file, Prefs::default()), second);
        assert!(!dir.join("preferences.json.tmp").exists());
        // The temporary file can't be made (a folder is in its way): the save fails and the old
        // file is untouched.
        std::fs::create_dir(dir.join("preferences.json.tmp")).unwrap();
        let before = std::fs::read(&file).unwrap();
        assert!(first.save_to(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_files_are_newest_first_without_repeats() {
        let mut p = Prefs::default();
        for i in 0..14 {
            assert!(p.add_recent(&format!("/s/{i}.vox")));
        }
        assert_eq!(p.recent.len(), RECENT);
        assert_eq!(p.recent[0], "/s/13.vox");
        assert_eq!(p.recent[RECENT - 1], "/s/4.vox");
        // Opening one again moves it to the top; opening the top one again changes nothing.
        assert!(p.add_recent("/s/7.vox"));
        assert_eq!(p.recent[0], "/s/7.vox");
        assert_eq!(p.recent.iter().filter(|r| *r == "/s/7.vox").count(), 1);
        assert_eq!(p.recent.len(), RECENT);
        assert!(!p.add_recent("/s/7.vox"));
        assert!(!p.add_recent(""));
        assert!(p.remove_recent("/s/7.vox") && !p.remove_recent("/s/7.vox"));
    }

    #[test]
    fn folders_are_kept_by_kind() {
        let mut p = Prefs::default();
        assert_eq!(p.folder("open"), None);
        assert!(p.set_folder("open", "/a"));
        assert!(p.set_folder("export", "/b"));
        assert!(!p.set_folder("open", "/a"));
        assert!(p.set_folder("open", "/c"));
        assert_eq!((p.folder("open"), p.folder("export"), p.folder("save")), (Some("/c"), Some("/b"), None));
    }

    #[test]
    fn view_options_go_into_the_settings() {
        let mut s = crate::schema::defaults();
        let p = Prefs { view_options: [false, false, true, true, true, false, false, false, true], ..Default::default() };
        p.apply_view_options(&mut s);
        let got: Vec<bool> = VIEW_OPTIONS.iter().map(|(_, key, default)| s.boolean(key, *default)).collect();
        assert_eq!(got, vec![false, false, true, true, true, false, false, false, true]);
        // The defaults here are the view toolbar's own: Frame and Background on, Shadows off.
        assert_eq!(Prefs::default().view_options, [true, true, true, true, false, false, true, true, false]);
    }

    /// Frame, Background and Shadows are kept like the other view switches; a file from before
    /// them keeps their defaults; and they are view options, not scene settings, so switching
    /// them never makes the scene unsaved.
    #[test]
    fn frame_background_and_shadows_are_remembered() {
        let dir = scratch("frame-bg-shadows");
        let file = dir.join("preferences.json");
        let mut p = Prefs::default();
        for (i, (name, _, _)) in VIEW_OPTIONS.iter().enumerate() {
            match *name {
                "frame" | "background" => p.view_options[i] = false,
                "shadows" => p.view_options[i] = true,
                _ => {}
            }
        }
        p.save_to(&file).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((&v["viewOptions"]["frame"], &v["viewOptions"]["background"], &v["viewOptions"]["shadows"]), (&json!(false), &json!(false), &json!(true)));
        let back = Prefs::load_from(&file, Prefs::default());
        assert_eq!(back, p);
        let mut s = crate::schema::defaults();
        back.apply_view_options(&mut s);
        assert_eq!((s.boolean("view.frame", true), s.boolean("view.background", true), s.boolean("view.shadows", false)), (false, false, true));
        // Older files: the new switches at their defaults.
        let old = Prefs::parse(r#"{ "viewOptions": { "grid": false } }"#, Prefs::default());
        assert_eq!(old.view_options, [false, true, true, true, false, false, true, true, false]);
        // Not part of what a scene saves.
        let before = magic_prism::vox_settings::settings_fingerprint(&s);
        for key in ["view.frame", "view.background", "view.shadows"] {
            let on = s.boolean(key, false);
            s.set(key, json!(!on));
        }
        assert_eq!(magic_prism::vox_settings::settings_fingerprint(&s), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window goes back where it was only when that's surely on the screen.
    #[test]
    fn the_window_is_only_put_back_on_screen() {
        let w = Window { size: [1440.0, 900.0], pos: Some([100.0, 80.0]), maximised: false, monitor: Some([2560.0, 1440.0]) };
        assert_eq!(w.place_on([2560.0, 1440.0]), Some([100.0, 80.0]));
        // Another monitor now (a laptop undocked).
        assert_eq!(w.place_on([1920.0, 1080.0]), None);
        // It was on a monitor to the left of, or past the edge of, the main one.
        assert_eq!(Window { pos: Some([-1800.0, 80.0]), ..w.clone() }.place_on([2560.0, 1440.0]), None);
        assert_eq!(Window { pos: Some([2600.0, 80.0]), ..w.clone() }.place_on([2560.0, 1440.0]), None);
        assert_eq!(Window { pos: Some([100.0, 1430.0]), ..w.clone() }.place_on([2560.0, 1440.0]), None);
        // Minimised windows report a place far off screen on Windows.
        assert_eq!(Window { pos: Some([-32000.0, -32000.0]), ..w.clone() }.place_on([2560.0, 1440.0]), None);
        // Maximised, or never recorded: the system places it.
        assert_eq!(Window { maximised: true, ..w.clone() }.place_on([2560.0, 1440.0]), None);
        assert_eq!(Window::default().place_on([2560.0, 1440.0]), None);
    }

    /// Changes are written once they've settled, and only if there were any.
    #[test]
    fn the_store_saves_after_changes_settle() {
        let dir = scratch("store");
        let file = dir.join("preferences.json");
        let mut s = Store::at(file.clone(), Prefs::default());
        let now = Instant::now();
        assert!(!s.due(now + SETTLE * 10));
        assert_eq!(s.flush(), None);
        assert!(!file.exists(), "nothing changed, nothing written");
        s.opened(Path::new("/scenes/pond.vox"));
        s.used("open", Path::new("/scenes/pond.vox"));
        assert!(!s.due(Instant::now()));
        assert!(s.due(Instant::now() + SETTLE));
        assert_eq!(s.flush(), None);
        assert!(!s.due(Instant::now() + SETTLE * 10));
        let back = Store::at(file.clone(), Prefs::default());
        assert_eq!(back.prefs.recent.len(), 1);
        assert!(back.prefs.recent[0].ends_with("pond.vox"));
        assert_eq!(back.prefs.folder("open"), Some("/scenes"));
        // The same again isn't a change.
        s.opened(Path::new("/scenes/pond.vox"));
        s.used("open", Path::new("/scenes/pond.vox"));
        assert!(!s.due(Instant::now() + SETTLE * 10));
        // A save that fails is reported once, not every time.
        let mut bad = Store::at(dir.join("preferences.json").join("under-a-file.json"), Prefs::default());
        bad.touch();
        assert!(bad.flush().is_some());
        bad.touch();
        assert_eq!(bad.flush(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn section_folds_are_kept_by_title() {
        let p = Prefs::parse(&sample().to_json().to_string(), Prefs::default());
        assert_eq!(p.sections.get("Library"), Some(&true));
        assert_eq!(p.sections.get("Sampling"), Some(&true));
        assert_eq!(p.sections.get("Outliner"), Some(&false));
        // A section this file doesn't name has no entry (it gets its own default); a value of
        // the wrong kind is skipped and the rest are read.
        let p = Prefs::parse(r#"{ "sections": { "Library": true, "Sun": "yes", "Image": false } }"#, Prefs::default());
        assert_eq!(p.sections, [("Library".to_string(), true), ("Image".to_string(), false)].into());
        // A file from 0.14.0 (no "sections"): none, and everything else as it was.
        assert!(Prefs::parse(r#"{ "view": "render" }"#, Prefs::default()).sections.is_empty());
    }

    #[test]
    fn a_fresh_install_samples_the_way_tim_renders() {
        let p = Prefs::default();
        let mut s = magic_prism::settings::Snapshot(Default::default());
        p.apply_sampling(&mut s);
        for k in ["rt.misReflect", "rt.misScatter", "rt.trShadow"] {
            assert!(s.boolean(k, false), "{k}");
        }
        assert_eq!([s.num("rt.diffuse", 0.0), s.num("rt.specular", 0.0), s.num("rt.scatter", 0.0), s.num("rt.energy", 0.0)], [10.0, 10.0, 10.0, 3.0]);
        // The schema (what the panel and a settings list start from) says the same.
        let d = crate::schema::defaults();
        for (_, key, v) in SAMPLING_FLAGS {
            assert_eq!(d.boolean(key, !v), v, "{key}");
        }
        for (_, key, v, max) in SAMPLING_NUMBERS {
            assert_eq!(d.num(key, -1.0), v, "{key}");
            let field = crate::schema::BOUNCE.fields.iter().find(|f| f.key == key).unwrap();
            assert!(matches!(field.kind, crate::schema::Kind::Num { max: m, .. } if m == max), "{key}");
        }
    }

    #[test]
    fn sampling_is_the_apps_and_what_was_last_set_wins() {
        // The user turns MIS-Scatter off and sets Diffuse to 4: remembered.
        let mut p = Prefs::default();
        let mut s = crate::schema::defaults();
        assert!(!p.take_sampling(&s));
        s.set("rt.misScatter", json!(false));
        s.set("rt.diffuse", json!(4.0));
        assert!(p.take_sampling(&s));
        assert!(!p.take_sampling(&s));
        // Saved, and read back the next time the app starts.
        let back = Prefs::parse(&p.to_json().to_string(), Prefs::default());
        assert_eq!(back.sampling_flags, [true, false, true]);
        assert_eq!(back.sampling_numbers, [4.0, 10.0, 10.0, 3.0]);
        // Opening a file that says otherwise (as finish_loading does: defaults, then the file's
        // own settings, then the app's) leaves them as the user set them.
        let mut opened = crate::schema::defaults();
        for (k, v) in [("rt.diffuse", json!(2.0)), ("rt.specular", json!(5.0)), ("rt.misScatter", json!(true)), ("rt.trShadow", json!(false)), ("rt.energy", json!(8.0))] {
            opened.set(k, v);
        }
        back.apply_sampling(&mut opened);
        assert_eq!([opened.num("rt.diffuse", 0.0), opened.num("rt.specular", 0.0), opened.num("rt.scatter", 0.0), opened.num("rt.energy", 0.0)], [4.0, 10.0, 10.0, 3.0]);
        assert_eq!([opened.boolean("rt.misReflect", false), opened.boolean("rt.misScatter", true), opened.boolean("rt.trShadow", false)], [true, false, true]);
        // The other Sample switches are still the file's.
        assert!(opened.boolean("rt.shadow", false));
    }

    #[test]
    fn sampling_falls_back_value_by_value() {
        let p = Prefs::parse(r#"{ "sampling": { "misReflect": false, "trShadow": 1, "diffuse": 6, "specular": -3, "scatter": 900, "energy": "lots" } }"#, Prefs::default());
        assert_eq!(p.sampling_flags, [false, true, true]);
        assert_eq!(p.sampling_numbers, [6.0, 10.0, 10.0, 3.0]);
        // A file from 0.14.0 has no "sampling": the fresh-install values.
        let p = Prefs::parse(r#"{ "view": "render" }"#, Prefs::default());
        assert_eq!((p.sampling_flags, p.sampling_numbers), ([true; 3], [10.0, 10.0, 10.0, 3.0]));
    }

    #[test]
    fn export_samples_are_the_apps_and_kept_across_opens() {
        // A fresh install: 256, as the schema says.
        let mut p = Prefs::default();
        let (key, default, min, max) = EXPORT_SAMPLES;
        assert_eq!(p.export_samples, 256.0);
        assert_eq!(crate::schema::defaults().num(key, -1.0), default);
        let field = crate::schema::OUTPUT.fields.iter().find(|f| f.key == key).unwrap();
        assert!(matches!(field.kind, crate::schema::Kind::Num { min: a, max: b, .. } if a == min && b == max));
        // The user sets 2048: remembered (once), saved, and read back the next time the app starts.
        let mut s = crate::schema::defaults();
        assert!(!p.take_output(&s));
        s.set(key, json!(2048.0));
        assert!(p.take_output(&s));
        assert!(!p.take_output(&s));
        let back = Prefs::parse(&p.to_json().to_string(), Prefs::default());
        assert_eq!(back.export_samples, 2048.0);
        // Opening a file (as finish_loading does: defaults, then the file's own settings, then
        // the app's) keeps it.
        let mut opened = crate::schema::defaults();
        back.apply_output(&mut opened);
        assert_eq!(opened.num(key, 0.0), 2048.0);
        // A value out of the panel's range is held to it.
        s.set(key, json!(0.0));
        assert!(p.take_output(&s));
        assert_eq!(p.export_samples, 1.0);
    }

    #[test]
    fn export_samples_fall_back_on_their_own() {
        // A file from 0.14.1 has no "output": 256, and the rest is read as before.
        let p = Prefs::parse(r#"{ "view": "render", "sampling": { "diffuse": 6 } }"#, Prefs::default());
        assert_eq!((p.export_samples, p.sampling_numbers[0]), (256.0, 6.0));
        assert!(p.other.is_empty());
        // Wrong kinds and silly numbers keep the default.
        for text in [r#"{ "output": 5 }"#, r#"{ "output": { "exportSamples": "lots" } }"#, r#"{ "output": { "exportSamples": 0 } }"#, r#"{ "output": { "exportSamples": 1e9 } }"#, r#"{ "output": { "exportSamples": null } }"#] {
            assert_eq!(Prefs::parse(text, Prefs::default()).export_samples, 256.0, "{text}");
        }
        assert_eq!(Prefs::parse(r#"{ "output": { "exportSamples": 64 } }"#, Prefs::default()).export_samples, 64.0);
    }

    /// The view (Model or Render) is no longer remembered: a file that says "render" reads
    /// as the defaults, without error, and the key is not written back.
    #[test]
    fn the_view_is_not_remembered() {
        for text in [r#"{ "view": "render" }"#, r#"{ "view": "model" }"#, r#"{ "view": 7 }"#] {
            let p = Prefs::parse(text, Prefs::default());
            assert_eq!(p, Prefs::default(), "{text}");
            assert!(p.to_json().get("view").is_none(), "{text}");
        }
    }
}
