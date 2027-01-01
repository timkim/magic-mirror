//! ffmpeg is the user's own install (Magic Mirror doesn't ship it): a note in the Output section
//! and the farm panel when it's missing, with the command that installs it.

use eframe::egui;
use std::sync::Mutex;
use std::time::Instant;

/// How long an answer is kept before `ffmpeg -version` is run again.
const RECHECK_SECONDS: f32 = 5.0;

/// The last answer and when it was found. Once ffmpeg is found it isn't looked for again.
static FOUND: Mutex<Option<(bool, Instant)>> = Mutex::new(None);

/// Whether the cached answer is still good: "found" for the rest of the run, "missing" for a
/// few seconds (so the note goes away by itself when ffmpeg appears on the PATH the app has).
fn fresh(found: bool, age: f32) -> bool {
    found || age < RECHECK_SECONDS
}

/// Whether ffmpeg is there, without starting a process every frame.
pub fn available() -> bool {
    let mut f = FOUND.lock().unwrap();
    if let Some((found, at)) = *f {
        if fresh(found, at.elapsed().as_secs_f32()) {
            return found;
        }
    }
    let found = magic_prism::coordinator::has_ffmpeg();
    *f = Some((found, Instant::now()));
    found
}

/// The note's text: what is lost without ffmpeg and how to get it.
pub fn note() -> String {
    if cfg!(windows) {
        "No ffmpeg on this PC: you get the frames, not the MP4. To get videos, run this in PowerShell, then restart Magic Mirror:".to_string()
    } else {
        "No ffmpeg here: you get the frames, not the MP4. Install ffmpeg with your package manager, then restart Magic Mirror.".to_string()
    }
}

/// The note, with the install command and a button that copies it (Windows). Draws nothing
/// when ffmpeg is installed. `id` keeps two notes on screen apart.
pub fn missing_ui(ui: &mut egui::Ui, id: &str) {
    if available() {
        return;
    }
    ui.add(egui::Label::new(crate::theme::dim(note())).wrap());
    if cfg!(windows) {
        ui.push_id(id, |ui| {
            ui.horizontal(|ui| {
                let cmd = magic_prism::coordinator::FFMPEG_INSTALL;
                ui.label(egui::RichText::new(cmd).small().monospace());
                if ui.small_button("Copy").on_hover_text("Copy the command").clicked() {
                    ui.ctx().copy_text(cmd.to_string());
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_is_kept_and_missing_is_looked_up_again() {
        assert!(fresh(true, 1.0e6));
        assert!(fresh(false, RECHECK_SECONDS - 0.1));
        assert!(!fresh(false, RECHECK_SECONDS + 0.1));
    }

    #[test]
    fn the_note_says_what_is_lost() {
        assert!(note().contains("frames, not the MP4"));
        assert_eq!(available(), magic_prism::coordinator::has_ffmpeg());
    }
}
