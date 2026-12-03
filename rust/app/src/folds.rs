//! Which of the columns' sections (Sun, Sampling, Library, ...) are open, remembered between
//! runs in preferences.json under "sections".
//!
//! egui keeps a header's open state only while the app runs, so the app keeps its own list: the
//! sections' widgets read it when they are first drawn and note every change in it, and
//! prefs.rs saves it. It lives in the egui context, so a section can be drawn from anywhere
//! without the app being borrowed. A section that isn't drawn in a run (the Render view's
//! sections while the app stays in the Model view) keeps what was saved.

use eframe::egui;
use std::collections::BTreeMap;

#[derive(Clone, Default)]
struct Folds {
    open: BTreeMap<String, bool>,
    /// Something changed since `changes` last looked.
    dirty: bool,
}

fn id() -> egui::Id {
    egui::Id::unique("magic-mirror-section-folds")
}

/// Start from what was saved (once, when the app starts).
pub fn seed(ctx: &egui::Context, saved: &BTreeMap<String, bool>) {
    ctx.data_mut(|d| d.insert_temp(id(), Folds { open: saved.clone(), dirty: false }));
}

/// Whether the section `key` was left open (None: never seen, so the section's own default).
pub fn saved(ctx: &egui::Context, key: &str) -> Option<bool> {
    ctx.data(|d| d.get_temp::<Folds>(id())).and_then(|f| f.open.get(key).copied())
}

/// The section `key` is open or folded now.
pub fn note(ctx: &egui::Context, key: &str, open: bool) {
    ctx.data_mut(|d| {
        let f = d.get_temp_mut_or_default::<Folds>(id());
        if f.open.get(key) != Some(&open) {
            f.open.insert(key.to_string(), open);
            f.dirty = true;
        }
    });
}

/// The sections' states, if any changed since the last call (once a frame, from prefs.rs).
pub fn changes(ctx: &egui::Context) -> Option<BTreeMap<String, bool>> {
    ctx.data_mut(|d| {
        let f = d.get_temp_mut_or_default::<Folds>(id());
        std::mem::take(&mut f.dirty).then(|| f.open.clone())
    })
}

/// Draw a folding header that is remembered under `key`: open as it was left, else `default`.
pub fn show<R>(ui: &mut egui::Ui, key: &str, header: egui::CollapsingHeader, default: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::CollapsingResponse<R> {
    let r = header.default_open(saved(ui.ctx(), key).unwrap_or(default)).show(ui, body);
    // Noted once it has finished opening or folding (in between it is animating).
    if r.fully_open() {
        note(ui.ctx(), key, true);
    } else if r.fully_closed() {
        note(ui.ctx(), key, false);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of a column with two sections; which bodies were drawn.
    fn frame(ctx: &egui::Context) -> (bool, bool) {
        let mut drawn = (false, false);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            show(ui, "Library", egui::CollapsingHeader::new("Library"), false, |_| drawn.0 = true);
            show(ui, "Outliner", egui::CollapsingHeader::new("Outliner"), true, |_| drawn.1 = true);
        });
        // (No window to hand the font texture to.)
        out.textures_delta.clear();
        drawn
    }

    #[test]
    fn a_first_run_uses_each_sections_default_and_notes_it() {
        let ctx = egui::Context::default();
        seed(&ctx, &BTreeMap::new());
        assert_eq!(frame(&ctx), (false, true));
        let c = changes(&ctx).unwrap();
        assert_eq!((c["Library"], c["Outliner"]), (false, true));
        // Nothing changed since: nothing to save.
        assert_eq!(frame(&ctx), (false, true));
        assert!(changes(&ctx).is_none());
    }

    #[test]
    fn sections_open_as_they_were_left() {
        // Left open and folded the other way round from the defaults.
        let saved: BTreeMap<String, bool> = [("Library".to_string(), true), ("Outliner".to_string(), false), ("Sampling".to_string(), true)].into();
        let ctx = egui::Context::default();
        seed(&ctx, &saved);
        assert_eq!(frame(&ctx), (true, false));
        // That is what was saved, so there is nothing new; and a section that wasn't drawn
        // (Sampling, in the other view) is still there.
        assert!(changes(&ctx).is_none());
        assert_eq!(super::saved(&ctx, "Sampling"), Some(true));
    }

    #[test]
    fn a_change_is_reported_once_with_everything() {
        let ctx = egui::Context::default();
        seed(&ctx, &[("Sampling".to_string(), true)].into());
        note(&ctx, "Library", true);
        note(&ctx, "Library", true);
        let c = changes(&ctx).unwrap();
        assert_eq!(c.len(), 2);
        assert!(c["Library"] && c["Sampling"]);
        assert!(changes(&ctx).is_none());
        note(&ctx, "Library", false);
        assert_eq!(changes(&ctx).unwrap()["Library"], false);
    }

    /// The whole way: fold state noted in one run is in preferences.json and opens the same
    /// sections in the next.
    #[test]
    fn folds_survive_a_restart() {
        use crate::prefs::Prefs;
        let dir = std::env::temp_dir().join(format!("mm-folds-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("preferences.json");
        // First run: the user opens Library and folds Outliner.
        let ctx = egui::Context::default();
        let mut prefs = Prefs::load_from(&file, Prefs::default());
        seed(&ctx, &prefs.sections);
        frame(&ctx);
        note(&ctx, "Library", true);
        note(&ctx, "Outliner", false);
        prefs.sections = changes(&ctx).unwrap();
        prefs.save_to(&file).unwrap();
        // Second run.
        let ctx = egui::Context::default();
        let prefs = Prefs::load_from(&file, Prefs::default());
        seed(&ctx, &prefs.sections);
        assert_eq!(frame(&ctx), (true, false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
