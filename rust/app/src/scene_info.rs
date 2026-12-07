//! The Scene info section of the right-hand column: what's in the open file (the web app's
//! SceneInfo.svelte and FileRenderSettings.svelte). The facts come from the renderer crate's
//! `inspect::gather`, the same code `prism inspect` prints from, and are gathered when the scene
//! changes and the section is open, never every frame.

use crate::app::{MirrorApp, Scene};
use crate::theme;
use eframe::egui::{self, RichText};
use magic_prism::inspect::{self, Info};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

/// How long the scene must hold still before its info is gathered again, so a brush stroke or a
/// playing animation (a change every frame) doesn't gather every frame.
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct InfoCache {
    /// Which load of which file `info` is for, and the scene's state it was gathered from.
    file: u64,
    state: u64,
    /// A newer state seen, and since when.
    newer: Option<(u64, Instant)>,
    pub info: Option<Info>,
    /// The whole report, as `prism inspect` prints it (file line included).
    pub text: String,
    /// The rOBJ and rCAM lines of the report.
    pub render_settings: String,
}

impl InfoCache {
    /// Whether to gather now. Another file (or nothing gathered yet): at once. The same file in
    /// a new state: once that state has lasted SETTLE.
    pub fn due(&mut self, file: u64, state: u64, now: Instant) -> bool {
        if self.info.is_none() || self.file != file {
            return true;
        }
        if self.state == state {
            self.newer = None;
            return false;
        }
        match self.newer {
            Some((s, since)) if s == state => now.duration_since(since) >= SETTLE,
            _ => {
                self.newer = Some((state, now));
                false
            }
        }
    }

    /// Waiting for the scene to settle before gathering again.
    pub fn waiting(&self) -> bool {
        self.newer.is_some()
    }

    pub fn store(&mut self, file: u64, state: u64, path: &str, info: Info) {
        self.text = inspect::with_file(path, &info.text());
        self.render_settings = info.render_settings_text();
        self.info = Some(info);
        self.file = file;
        self.state = state;
        self.newer = None;
    }
}

/// Which load of which file this is: it changes on Open, New and Save as.
fn file_key(s: &Scene) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.path.hash(&mut h);
    s.load_seconds.to_bits().hash(&mut h);
    h.finish()
}

/// A number that changes whenever something the report shows may have: `edits` is the editor's
/// version (every voxel, object and palette edit bumps it). The small dictionaries (layers,
/// render settings, camera slots) are hashed as they are; nothing here walks the objects.
fn state_key(s: &Scene, edits: u64) -> u64 {
    let f = &s.baker.file;
    let g = &s.baker.grid;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (edits, s.baker.time, s.bytes.len(), f.nodes.len(), f.models.len(), f.materials.len(), g.voxel_count, g.slots(), g.origin, g.dims).hash(&mut h);
    f.hidden_layers.hash(&mut h);
    let mut dict = |d: &magic_prism::vox::Dict| {
        // An unchanged map walks in the same order, so its hash holds still.
        for (k, v) in d {
            (k, v).hash(&mut h);
        }
    };
    f.layers.iter().for_each(|(_, d)| dict(d));
    f.render_objects.iter().for_each(&mut dict);
    f.cameras.iter().for_each(|(_, d)| dict(d));
    h.finish()
}

/// The line about a sky image the scene wants but the app doesn't have: `mode` is the Sky
/// setting now, `loaded` whether an HDR image is open.
pub fn hdr_note(info: &Info, mode: &str, loaded: bool) -> Option<String> {
    if loaded || !(info.sky_is_hdr || mode == "hdr") {
        return None;
    }
    Some(match &info.hdr_path {
        Some(p) => format!("This scene's sky uses HDR file {p} (not loaded)"),
        None => "This scene's sky is an HDR image (none loaded)".to_string(),
    })
}

impl MirrorApp {
    /// The Scene info section's body (only run while the section is open).
    pub fn scene_info_panel(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.scene else {
            ui.label(theme::dim("No scene open."));
            return;
        };
        let (file, state) = (file_key(s), state_key(s, self.editor.version));
        if self.info.due(file, state, Instant::now()) {
            let info = inspect::gather(&s.baker.file, &s.baker.grid, s.baker.time);
            self.info.store(file, state, &s.path.display().to_string(), info);
        } else if self.info.waiting() {
            ui.ctx().request_repaint_after(SETTLE);
        }
        let Some(info) = &self.info.info else { return };
        let read = |text: RichText| egui::Label::new(text).selectable(true).wrap();
        ui.add(read(RichText::new(&s.name).strong()));
        ui.add(read(theme::dim(s.path.display().to_string())));
        ui.add_space(4.0);
        let value_width = (ui.available_width() - 84.0).max(80.0);
        egui::Grid::new("scene-info").num_columns(2).spacing([12.0, 4.0]).min_col_width(60.0).max_col_width(value_width).show(ui, |ui| {
            for (label, value) in info.rows() {
                ui.label(theme::dim(label));
                ui.add(read(RichText::new(value)));
                ui.end_row();
            }
        });
        let mut open_hdr = false;
        if let Some(note) = hdr_note(info, &self.settings.string("sky.mode", "uniform"), self.hdr.is_some()) {
            ui.add_space(4.0);
            ui.add(read(RichText::new(note).small().color(theme::LIVE)));
            open_hdr = ui.button("Open HDR…").clicked();
        }
        ui.add_space(4.0);
        crate::folds::show(ui, "File render settings", egui::CollapsingHeader::new("File render settings").id_salt("scene-info-render-settings"), false, |ui| {
            let text = if self.info.render_settings.is_empty() { "(none stored)" } else { self.info.render_settings.trim_end() };
            egui::ScrollArea::vertical().id_salt("scene-info-render-settings-text").max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(read(RichText::new(text).monospace().size(11.0)));
            });
        });
        ui.add_space(4.0);
        if ui.button(format!("{} Copy", crate::icons::COPY)).on_hover_text("Copy all of this as text (what `prism inspect` prints for the file)").clicked() {
            ui.ctx().copy_text(self.info.text.clone());
        }
        if open_hdr {
            self.open_hdr();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    fn scene(name: &str) -> (Vec<u8>, SceneBaker) {
        let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-scenes").join(name)).unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        (bytes, baker)
    }

    /// What the panel shows and copies is what `prism inspect` prints, for every test scene.
    #[test]
    fn panel_text_is_the_prism_inspect_text() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-scenes");
        let mut seen = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|x| x != "vox") {
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let (bytes, baker) = scene(&name);
            let mut cache = InfoCache::default();
            assert!(cache.due(1, 1, Instant::now()), "{name}");
            cache.store(1, 1, &p.display().to_string(), inspect::gather(&baker.file, &baker.grid, baker.time));
            // `prism inspect <path>` prints exactly this (rust/src/main.rs inspect_cmd).
            assert_eq!(cache.text, inspect::with_file(&p.display().to_string(), &inspect::report(&bytes).unwrap()), "{name}");
            assert!(cache.text.contains(&cache.render_settings), "{name}");
            // Every row's facts are in the text too: the voxel count, for one.
            assert!(cache.text.contains(&format!(" voxels {}\n", baker.grid.voxel_count)), "{name}");
            seen += 1;
        }
        assert!(seen >= 7, "only {seen} test scenes found in {}", dir.display());
    }

    /// Gathered at once for a new file, and for a change only after it has settled.
    #[test]
    fn gathers_once_per_settled_change() {
        let (_, baker) = scene("01-diffuse.vox");
        let info = || inspect::gather(&baker.file, &baker.grid, 0);
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut c = InfoCache::default();
        assert!(c.due(1, 10, t));
        c.store(1, 10, "a.vox", info());
        // Nothing changed: never again, however long it's left.
        assert!(!c.due(1, 10, ms(16)) && !c.due(1, 10, ms(60_000)) && !c.waiting());
        // A stroke: a new state every frame, so nothing is gathered until it stops.
        for k in 0..30 {
            assert!(!c.due(1, 11 + k, ms(100 + k * 16)), "frame {k}");
            assert!(c.waiting());
        }
        assert!(!c.due(1, 40, ms(100 + 29 * 16 + 200)));
        assert!(c.due(1, 40, ms(100 + 29 * 16 + 300)));
        c.store(1, 40, "a.vox", info());
        assert!(!c.due(1, 40, ms(2000)) && !c.waiting());
        // An undo back to the gathered state while waiting drops the wait.
        assert!(!c.due(1, 41, ms(2100)) && c.waiting());
        assert!(!c.due(1, 40, ms(2116)) && !c.waiting());
        // Another file (or the same one opened again): at once.
        assert!(c.due(2, 40, ms(2200)));
    }

    #[test]
    fn state_follows_edits_and_the_small_dictionaries() {
        let (bytes, baker) = scene("lamp-test.vox");
        let mut s = Scene { path: "x/lamp-test.vox".into(), name: "lamp-test.vox".into(), bytes, baker, outline: vec![], bounds: Default::default(), frames: 0, load_seconds: 0.25, ground: 0 };
        let (file, state) = (file_key(&s), state_key(&s, 7));
        assert_eq!((file, state), (file_key(&s), state_key(&s, 7)));
        assert_ne!(state, state_key(&s, 8));
        s.baker.file.cameras[0].1.insert("_radius".into(), "123".into());
        let moved = state_key(&s, 7);
        assert_ne!(state, moved);
        s.baker.file.render_objects[0].insert("_i".into(), "0.3".into());
        assert_ne!(moved, state_key(&s, 7));
        assert_eq!(file, file_key(&s));
        s.path = "y/other.vox".into();
        assert_ne!(file, file_key(&s));
    }

    #[test]
    fn hdr_note_only_when_an_image_is_wanted_and_missing() {
        let (_, baker) = scene("01-diffuse.vox");
        let mut info = inspect::gather(&baker.file, &baker.grid, 0);
        assert_eq!(hdr_note(&info, "uniform", false), None);
        assert_eq!(hdr_note(&info, "hdr", false).as_deref(), Some("This scene's sky is an HDR image (none loaded)"));
        info.hdr_path = Some("skies/dusk.hdr".into());
        assert_eq!(hdr_note(&info, "hdr", false).as_deref(), Some("This scene's sky uses HDR file skies/dusk.hdr (not loaded)"));
        assert_eq!(hdr_note(&info, "hdr", true), None);
        // The file names an image but its sky isn't in HDR mode: nothing is missing.
        assert_eq!(hdr_note(&info, "atmosphere", false), None);
        info.sky_is_hdr = true;
        assert!(hdr_note(&info, "atmosphere", false).is_some());
    }
}
