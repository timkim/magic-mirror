//! Rendering to files: a still (PNG) or an animation (numbered PNGs, then an MP4 when ffmpeg is
//! installed). Exports run on their own GPU device in a background thread, so the window keeps
//! working, and they render the scene as it is in memory, unsaved edits included.

use magic_prism::renderer::Renderer;
use magic_prism::settings::Snapshot;
use magic_prism::Session;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

pub enum Target {
    Image(PathBuf),
    /// Folder, file name stem, first and last frame.
    Animation { dir: PathBuf, name: String, first: i32, last: i32 },
    /// The making-of intro alone (making_of.rs), ending on frame `first`: `<name>_intro_####.png`
    /// and `<name>_intro.mp4` in the folder.
    Intro { dir: PathBuf, name: String, first: i32 },
}

enum Msg {
    Progress(f32, String),
    Done(Result<(String, PathBuf), String>),
    /// A line for the log (a save the making-of intro skipped).
    Note(String),
}

pub struct Export {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Msg>,
    pub fraction: f32,
    pub label: String,
    pub started: Instant,
    /// Lines for the log, taken by the app.
    pub notes: Vec<String>,
}

/// How an export ended: a message, and the file or folder to show.
pub type Finished = Result<(String, PathBuf), String>;

impl Export {
    /// Render at the full output size (`out.resolution`), whatever the preview scale. (The app
    /// goes through `start_with`.)
    #[cfg(test)]
    pub fn start(vox: Vec<u8>, settings: Snapshot, hdr: Option<Vec<u8>>, target: Target, samples: u32) -> Export {
        Export::start_with(vox, settings, hdr, target, samples, None)
    }

    /// `start`, with a making-of intro before the animation (or alone, for Target::Intro): its
    /// saves are drawn first, then frame `first` is path traced once and used for both the
    /// intro's last frame and the animation's first.
    pub fn start_with(vox: Vec<u8>, mut settings: Snapshot, hdr: Option<Vec<u8>>, target: Target, samples: u32, intro: Option<crate::making_of::Job>) -> Export {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let c = cancel.clone();
        settings.set("out.previewScale", json!(1.0));
        std::thread::spawn(move || {
            let run = || -> Result<Option<(String, PathBuf)>, String> {
                let (first, last) = match &target {
                    Target::Image(_) => {
                        let f = settings.num("anim.frame", 0.0) as i32;
                        (f, f)
                    }
                    Target::Animation { first, last, .. } => (*first, *last),
                    Target::Intro { first, .. } => (*first, *first),
                };
                // The intro's share of the progress bar: drawing its saves, then writing its
                // frames (a path-traced frame counts as 1).
                let traced = (last - first + 1).max(1) as f32;
                let (draw_part, write_part) = if intro.is_some() { (traced * 0.25 + 0.5, traced * 0.15 + 0.25) } else { (0.0, 0.0) };
                let whole = draw_part + traced + write_part;
                let mut drawn = None;
                if let Some(job) = &intro {
                    let (mut progress, mut note) = (|f: f32, l: String| drop(tx.send(Msg::Progress(f * draw_part / whole, l))), |l: String| drop(tx.send(Msg::Note(l))));
                    let mut hooks = crate::making_of::Hooks { progress: &mut progress, note: &mut note, cancelled: &|| c.load(Ordering::Relaxed) };
                    match crate::making_of::draw_stages(job, &vox, &settings, first, &mut hooks)? {
                        Some(d) => drawn = Some(d),
                        None => return Ok(None),
                    }
                }
                let mut intro_frames = 0;
                let _ = tx.send(Msg::Progress(draw_part / whole, "Loading the scene on the GPU…".into()));
                let mut s = Session::new(Renderer::new()?, &vox, Snapshot(settings.0.clone()), hdr.as_deref(), first)?;
                s.set_job(first, last);
                // What goes behind transparent frames in the video.
                let back = magic_prism::coordinator::video_background(&settings);
                let (w, h) = (s.renderer.width, s.renderer.height);
                for (k, frame) in (first..=last).enumerate() {
                    let label = if first == last { format!("{w}×{h}") } else { format!("Frame {frame} of {first}-{last}, {w}×{h}") };
                    let png = s.render_frame_with(frame, samples, &mut |done| {
                        let _ = tx.send(Msg::Progress((draw_part + k as f32 + done as f32 / samples as f32) / whole, format!("{label}: {done}/{samples} samples")));
                        !c.load(Ordering::Relaxed)
                    })?;
                    let Some(png) = png else { return Ok(None) };
                    // The intro ends on this frame, rendered once for both.
                    if let (Some(d), Target::Animation { dir, name, .. } | Target::Intro { dir, name, .. }) = (drawn.take(), &target) {
                        let mut px = s.renderer.read_pixels(&magic_prism::settings::post(&s.settings));
                        if back.is_some() {
                            // The intro's drawings aren't transparent: they dissolve into the
                            // frame as the video shows it.
                            magic_prism::coordinator::flatten(&mut px, &settings);
                        }
                        let base = draw_part + 1.0;
                        let (mut progress, mut note) = (|f: f32, l: String| drop(tx.send(Msg::Progress((base + f * write_part) / whole, l))), |l: String| drop(tx.send(Msg::Note(l))));
                        let mut hooks = crate::making_of::Hooks { progress: &mut progress, note: &mut note, cancelled: &|| c.load(Ordering::Relaxed) };
                        match crate::making_of::write_intro(&d, &png, &px, dir, name, &mut hooks)? {
                            Some(n) => intro_frames = n,
                            None => return Ok(None),
                        }
                    }
                    let path = match &target {
                        Target::Image(p) => p.clone(),
                        Target::Animation { dir, name, .. } => dir.join(format!("{name}_{frame:04}.png")),
                        Target::Intro { .. } => continue,
                    };
                    std::fs::write(&path, png).map_err(|e| format!("{}: {e}", path.display()))?;
                    magic_prism::passes::write_beside(&path, &s.passes)?;
                }
                // What the passes' colours mean, once for all the frames.
                let doc_at = match &target {
                    Target::Image(p) => Some(magic_prism::passes::beside(p, ".passes.json")),
                    Target::Animation { dir, name, .. } => Some(dir.join(format!("{name}.passes.json"))),
                    Target::Intro { .. } => None,
                };
                if let Some((at, doc)) = doc_at.zip(s.passes_doc()) {
                    std::fs::write(&at, doc).map_err(|e| format!("{}: {e}", at.display()))?;
                }
                Ok(Some(match &target {
                    Target::Image(p) => (format!("Saved {}", p.display()), p.clone()),
                    Target::Intro { dir, name, .. } => {
                        let fps = settings.num("anim.fps", 30.0).max(1.0);
                        let _ = tx.send(Msg::Progress(1.0, "Making the video…".into()));
                        match crate::making_of::stitch(dir, name, fps, intro_frames, None, back.as_deref()) {
                            Ok(v) => (format!("Rendered the making-of intro ({intro_frames} frames) and {}", v.display()), dir.clone()),
                            Err(e) => (format!("Rendered the making-of intro ({intro_frames} frames) to {} (no video: {e})", dir.display()), dir.clone()),
                        }
                    }
                    Target::Animation { dir, name, first, last } if intro_frames > 0 => {
                        let fps = settings.num("anim.fps", 30.0).max(1.0);
                        let _ = tx.send(Msg::Progress(1.0, "Making the video…".into()));
                        match crate::making_of::stitch(dir, name, fps, intro_frames, Some((*first, (*last - *first + 1) as usize)), back.as_deref()) {
                            Ok(v) => (format!("Rendered the making-of intro ({intro_frames} frames), frames {first}-{last} and {}", v.display()), dir.clone()),
                            Err(e) => (format!("Rendered the making-of intro ({intro_frames} frames) and frames {first}-{last} to {} (no video: {e})", dir.display()), dir.clone()),
                        }
                    }
                    Target::Animation { dir, name, first, last } => {
                        let fps = settings.num("anim.fps", 30.0).max(1.0);
                        let _ = tx.send(Msg::Progress(1.0, "Making the video…".into()));
                        match magic_prism::coordinator::stitch_frames(dir, name, fps, *first, back.as_deref()) {
                            Ok(v) => (format!("Rendered frames {first}-{last} and {}", v.display()), dir.clone()),
                            Err(e) => (format!("Rendered frames {first}-{last} to {} (no video: {e})", dir.display()), dir.clone()),
                        }
                    }
                }))
            };
            let r = match run() {
                Ok(Some(done)) => Ok(done),
                Ok(None) => Err("Export cancelled".into()),
                Err(e) => Err(format!("Export failed: {e}")),
            };
            let _ = tx.send(Msg::Done(r));
        });
        Export { cancel, rx, fraction: 0.0, label: "Starting…".into(), started: Instant::now(), notes: vec![] }
    }

    /// "37%, 1m 20s left" style text.
    pub fn status(&self) -> String {
        let el = self.started.elapsed().as_secs_f32();
        let fmt = |s: f32| if s >= 90.0 { format!("{}m {:02}s", (s / 60.0) as u32, (s % 60.0) as u32) } else { format!("{:.0}s", s) };
        if self.fraction > 0.02 {
            format!("{} · {} left", self.label, fmt(el * (1.0 - self.fraction) / self.fraction))
        } else {
            format!("{} · {}", self.label, fmt(el))
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Take new progress; Some when the export has finished.
    pub fn poll(&mut self) -> Option<Finished> {
        let mut out = None;
        for m in self.rx.try_iter() {
            match m {
                Msg::Progress(f, l) => {
                    self.fraction = f;
                    self.label = l;
                }
                Msg::Done(r) => out = Some(r),
                Msg::Note(l) => self.notes.push(l),
            }
        }
        out
    }
}

/// Render animation's frames for a timeline `end` frames long: the range chosen in the Output
/// section, where a last frame of -1 means the default, the timeline's last frame (one before
/// its length: a length of 30 renders 0-29; a still, 0-0). A range typed in goes no further
/// than that last frame either (frames.rs).
pub fn frame_range(chosen: (i32, i32), end: i32) -> (i32, i32) {
    let last_frame = crate::frames::last_frame(end);
    let first = chosen.0.clamp(0, last_frame);
    let last = if chosen.1 < 0 { last_frame } else { chosen.1.clamp(0, last_frame) };
    (first, last.max(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_animation_defaults_to_one_before_the_end() {
        assert_eq!(frame_range((0, -1), 30), (0, 29));
        assert_eq!(frame_range((0, -1), 0), (0, 0));
        // A range typed in is kept, up to the last frame (one before the length).
        assert_eq!(frame_range((3, 30), 30), (3, 29));
        assert_eq!(frame_range((3, 12), 30), (3, 12));
        assert_eq!(frame_range((30, -1), 30), (29, 29));
    }

    fn wait(mut e: Export) -> Finished {
        loop {
            if let Some(r) = e.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Needs a GPU (or a software one): cargo test --release -p magic-mirror -- --ignored
    #[test]
    #[ignore]
    fn renders_an_animation_and_a_still() {
        let vox = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let dir = std::env::temp_dir().join("mm-export-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::schema::defaults();
        // A small custom size of odd sides (exports are always at the full output size, and
        // the preview scale doesn't shrink them).
        s.set("out.resolution", json!("107x191"));
        s.set("out.previewScale", json!(0.25));
        // Camera keys make the frames differ.
        s.set("cam.keys", json!(json!([{ "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 30, "distance": 90, "fov": 45, "orthoSize": 100 }, { "frame": 2, "target": [0, 0, 0], "yaw": 90, "pitch": 30, "distance": 90, "fov": 45, "orthoSize": 100 }]).to_string()));
        let r = wait(Export::start(vox.clone(), Snapshot(s.0.clone()), None, Target::Animation { dir: dir.clone(), name: "t".into(), first: 0, last: 2 }, 4));
        assert!(r.is_ok(), "{r:?}");
        let a = std::fs::read(dir.join("t_0000.png")).unwrap();
        let b = std::fs::read(dir.join("t_0002.png")).unwrap();
        assert!(a != b, "camera keys should change the frames");
        // PNG width and height (IHDR) are the output size.
        assert_eq!((u32::from_be_bytes(a[16..20].try_into().unwrap()), u32::from_be_bytes(a[20..24].try_into().unwrap())), (107, 191));
        let still = dir.join("still.png");
        assert!(wait(Export::start(vox, Snapshot(s.0), None, Target::Image(still.clone()), 4)).is_ok());
        assert!(std::fs::metadata(still).unwrap().len() > 1000);
    }
}
