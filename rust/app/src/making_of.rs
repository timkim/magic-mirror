//! The making-of intro: a few seconds built from the numbered saves beside the open scene
//! (`noir bar scene v1.vox` … `v27.vox`), each drawn in the Model view's flat editor look from
//! the animation's first camera, one after another, then dissolving into the path-traced first
//! frame of the animation, so the real animation follows with no seam.
//!
//! Plain parts (tested here): which files are saves of the scene (`saves_among`), how the
//! intro's frames are shared out (`Plan`), and blending. The GPU parts run on the export's
//! worker thread (export.rs): `draw_stages` draws each save once into a temporary file, and
//! `write_intro` writes the frames once frame 0 has been path traced.

use magic_prism::renderer::Renderer;
use magic_prism::settings::Snapshot;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const DEFAULT_SECONDS: f64 = 3.0;
pub const MIN_SECONDS: f64 = 1.0;
pub const MAX_SECONDS: f64 = 15.0;

/// How the saves are drawn, the same for every intro whatever the view toolbar's switches are
/// now: the Model view's flat shading with voxel edges, the ground and its grid on, no sun
/// shadows, nothing dimmed, no selection, outlines or axes (those are drawn by the window over
/// the image, never into it). `world::model_view_bits` with grid, ground and edges on and
/// shadows off is 0. (The shader draws the world's origin lines with the grid: they can't be
/// left out without changing preview.wgsl.)
pub const LOOK_BITS: u32 = 0;
pub const LOOK_FOCUS: Option<([f32; 3], [f32; 3])> = None;

/// Why the intro can't be made, in the Output section.
pub const NEEDS_SAVES: &str = "needs numbered saves beside this file, like name v1.vox, name v2.vox";

/// The scene's intro settings, kept in its sidecar (`<name>.vox.mm.json`), not in the .vox.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    pub seconds: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { on: false, seconds: DEFAULT_SECONDS }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Settings::default()
    }

    pub fn seconds(&self) -> f64 {
        if self.seconds.is_finite() { self.seconds.clamp(MIN_SECONDS, MAX_SECONDS) } else { DEFAULT_SECONDS }
    }
}

/// The intro settings a scene opens with: as saved in its sidecar, else the defaults (a new
/// scene, no sidecar, or one from before the intro). The app keeps this as both the current and
/// the saved value, so opening a scene is never an unsaved change.
pub fn saved_for(vox: &Path, untitled: bool) -> Settings {
    if untitled {
        return Settings::default();
    }
    crate::sidecar::load(vox).ok().flatten().and_then(|s| s.making_of).unwrap_or_default()
}

/// A file name's scene name and version: `noir bar scene v27.vox` is ("noir bar scene", 27).
/// Version markers at the end of the name: ` v3`, `_v3`, `-v3`, `v3` straight after the name,
/// ` 3`, `_3`, `-3`, `(3)` (with or without a space before it), leading zeros allowed, `v` in
/// either case. A name with none (or nothing left before it) has no version: (name, None).
pub fn split_version(file_name: &str) -> (String, Option<u64>) {
    let stem = strip_vox(file_name);
    let whole = (stem.to_string(), None);
    // `(3)`
    if let Some(inner) = stem.strip_suffix(')') {
        if let Some(open) = inner.rfind('(') {
            let digits = &inner[open + 1..];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                let name = inner[..open].trim_end();
                return if name.is_empty() { whole } else { (name.to_string(), Some(number(digits))) };
            }
        }
        return whole;
    }
    let digits_at = stem.len() - stem.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
    if digits_at == stem.len() {
        return whole;
    }
    let digits = &stem[digits_at..];
    let mut rest = &stem[..digits_at];
    let v = rest.ends_with(['v', 'V']);
    if v {
        rest = &rest[..rest.len() - 1];
    }
    let sep = rest.ends_with([' ', '_', '-']);
    if sep {
        rest = &rest[..rest.len() - 1];
    } else if !v {
        // `scene3` isn't a marker (only `scenev3` is).
        return whole;
    }
    let name = rest.trim_end();
    if name.is_empty() { whole } else { (name.to_string(), Some(number(digits))) }
}

fn number(digits: &str) -> u64 {
    digits.parse().unwrap_or(u64::MAX)
}

fn strip_vox(name: &str) -> &str {
    if name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".vox") { &name[..name.len() - 4] } else { name }
}

fn is_vox(name: &str) -> bool {
    name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".vox")
}

/// One save of the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub name: String,
    /// None: no version marker (the open file without one: the final).
    pub version: Option<u64>,
    pub modified: SystemTime,
}

impl Save {
    /// "v3", or "this file" for an unmarked one.
    pub fn label(&self) -> String {
        match self.version {
            Some(v) => format!("v{v}"),
            None => "this file".into(),
        }
    }
}

/// The saves of the scene `open` (a file name) among the `.vox` files of its folder (`files`:
/// name and modified time, the open file among them or not), oldest first and ending at the open
/// file: those with the same scene name once the version marker is taken off (case ignored),
/// ordered by version, an unmarked one last, ties by modified time and then by name. Saves after
/// the open file's own place are left out (the intro ends at the open scene).
pub fn saves_among(open: &str, modified: SystemTime, files: &[(String, SystemTime)]) -> Vec<Save> {
    let (stem, _) = split_version(open);
    let key = stem.to_lowercase();
    let mut out: Vec<Save> = files
        .iter()
        .filter(|(n, _)| is_vox(n) && n != open)
        .filter_map(|(n, m)| {
            let (s, version) = split_version(n);
            (s.to_lowercase() == key).then(|| Save { name: n.clone(), version, modified: *m })
        })
        .collect();
    out.push(Save { name: open.to_string(), version: split_version(open).1, modified });
    let order = |s: &Save| (s.version.unwrap_or(u64::MAX), s.version.is_none(), s.modified, s.name.clone());
    out.sort_by_key(order);
    let at = out.iter().position(|s| s.name == open).unwrap();
    out.truncate(at + 1);
    out
}

/// The saves of the scene at `open`, read from its folder.
pub fn find_saves(open: &Path) -> Vec<Save> {
    let name = open.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    let dir = open.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let files: Vec<(String, SystemTime)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)))
                .collect()
        })
        .unwrap_or_default();
    saves_among(&name, modified(open), &files)
}

/// What the Output section says about the saves: "27 saves: v1 to v27", or why there's no intro.
pub fn found_text(saves: &[Save]) -> Result<String, String> {
    if saves.len() < 2 {
        return Err(format!("No making-of: {NEEDS_SAVES}"));
    }
    Ok(format!("{} saves: {} to {}", saves.len(), saves[0].label(), saves[saves.len() - 1].label()))
}

/// Which of `n` stages to keep when there's room for `k`: spread evenly, the first and last
/// always kept.
pub fn pick(n: usize, k: usize) -> Vec<usize> {
    let k = k.min(n);
    match k {
        0 => vec![],
        1 => vec![n - 1],
        _ => (0..k).map(|i| (i * (n - 1) + (k - 1) / 2) / (k - 1)).collect(),
    }
}

/// How the intro's frames are shared out.
///
/// - `total` = seconds × fps, rounded.
/// - The last `dissolve` frames dissolve the final save (Model view) into the path-traced frame:
///   one second (fps frames), but no more than a third of the intro; at least 1. Its last frame
///   is the path-traced frame itself.
/// - The frames before it go to the saves, in order: each gets `hold` frames (at least 2; with
///   fewer frames than 2 per save, saves are dropped evenly, first and last kept), and the frames
///   left over go to the last save. A save's first `fade` frames (a third of `hold`, rounded
///   down: none when `hold` is 2) crossfade from the save before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub total: usize,
    pub stages: usize,
    pub hold: usize,
    pub last_hold: usize,
    pub fade: usize,
    pub dissolve: usize,
}

/// What one intro frame shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shot {
    Stage(usize),
    /// From stage a to stage b, `t` of the way.
    Blend(usize, usize, f32),
    /// From the last stage to the path-traced frame, `t` of the way (1: the frame itself).
    Dissolve(f32),
}

impl Plan {
    /// The plan for `seconds` at `fps` with `available` saves (at least 1).
    pub fn new(seconds: f64, fps: f64, available: usize) -> Plan {
        let total = (seconds.max(0.0) * fps.max(1.0)).round().max(1.0) as usize;
        let dissolve = (fps.max(1.0).round() as usize).min(total / 3).max(1).min(total);
        let room = total - dissolve;
        let stages = available.min(room / 2).max(1);
        let hold = if stages > 1 { room / stages } else { room };
        let last_hold = room - (stages - 1) * hold;
        Plan { total, stages, hold, last_hold, fade: hold / 3, dissolve }
    }

    pub fn shot(&self, f: usize) -> Shot {
        let room = self.total - self.dissolve;
        if f >= room {
            return Shot::Dissolve((f - room + 1) as f32 / self.dissolve as f32);
        }
        let i = (f / self.hold.max(1)).min(self.stages - 1);
        let j = f - i * self.hold;
        if i > 0 && j < self.fade {
            Shot::Blend(i - 1, i, (j + 1) as f32 / (self.fade + 1) as f32)
        } else {
            Shot::Stage(i)
        }
    }
}

/// `a` to `b` (RGBA8 of the same size), `t` of the way, into `out`.
pub fn blend(a: &[u8], b: &[u8], t: f32, out: &mut Vec<u8>) {
    let t = t.clamp(0.0, 1.0);
    out.clear();
    out.extend(a.iter().zip(b).map(|(&x, &y)| (x as f32 + (y as f32 - x as f32) * t).round() as u8));
}

/// Where a save comes from: its file, or the open scene as it is in memory (unsaved edits
/// included, as Render animation renders it).
#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Open,
}

#[derive(Clone, Debug)]
pub struct Stage {
    pub label: String,
    pub source: Source,
}

/// An intro to make: its saves in order (the last is the open scene), its length, and the
/// ground's height for every save (the open scene's, so the ground doesn't jump between saves).
#[derive(Clone, Debug)]
pub struct Job {
    pub stages: Vec<Stage>,
    pub seconds: f64,
    pub ground: f64,
}

impl Job {
    /// The job for the open scene at `path` with these saves (from `find_saves`).
    pub fn new(path: &Path, saves: &[Save], seconds: f64, ground: f64) -> Job {
        let dir = path.parent().unwrap_or(Path::new(""));
        let last = saves.len().saturating_sub(1);
        let stages = saves.iter().enumerate().map(|(i, s)| Stage { label: s.label(), source: if i == last { Source::Open } else { Source::File(dir.join(&s.name)) } }).collect();
        Job { stages, seconds, ground }
    }
}

/// Saves drawn and waiting in a temporary folder (removed when this is dropped), and the plan
/// for them.
pub struct Drawn {
    dir: PathBuf,
    files: Vec<PathBuf>,
    pub plan: Plan,
    pub width: u32,
    pub height: u32,
}

impl Drop for Drawn {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The progress and cancel hooks of the export's thread.
pub struct Hooks<'a> {
    /// Fraction of this part done, and a label.
    pub progress: &'a mut dyn FnMut(f32, String),
    pub note: &'a mut dyn FnMut(String),
    pub cancelled: &'a dyn Fn() -> bool,
}

/// Draw the saves the intro has room for, one at a time (one scene loaded at once), each into a
/// raw RGBA file in a temporary folder. `settings`: the export's settings (previewScale 1);
/// `open_vox`: the open scene as Render animation sends it. A save that can't be loaded is
/// skipped (and noted). None: cancelled.
pub fn draw_stages(job: &Job, open_vox: &[u8], settings: &Snapshot, first: i32, hooks: &mut Hooks) -> Result<Option<Drawn>, String> {
    let fps = settings.num("anim.fps", 30.0).max(1.0);
    let (w, h) = magic_prism::settings::output_size(settings);
    let room = Plan::new(job.seconds, fps, job.stages.len()).stages;
    let picked = pick(job.stages.len(), room);
    // The camera of the animation's first frame (keyed, or the live one without keys), as
    // the path tracer will render it.
    let mut cam = Snapshot(settings.0.clone());
    magic_prism::settings::apply_camera_keys(&mut cam, first as f64);
    cam.set(magic_prism::settings::GROUND_HEIGHT, serde_json::json!(job.ground));
    let dir = std::env::temp_dir().join(format!("mm-making-of-{}-{}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut drawn = Drawn { dir, files: vec![], plan: Plan::new(job.seconds, fps, 1), width: w, height: h };
    (hooks.progress)(0.0, "Making-of: starting the GPU…".into());
    let mut r = Renderer::new()?;
    for (k, &i) in picked.iter().enumerate() {
        if (hooks.cancelled)() {
            return Ok(None);
        }
        let stage = &job.stages[i];
        (hooks.progress)(k as f32 / picked.len() as f32, format!("Making-of: stage {} of {} ({})", k + 1, picked.len(), stage.label));
        let px = (|| -> Result<Vec<u8>, String> {
            let read;
            let bytes = match &stage.source {
                Source::Open => open_vox,
                Source::File(p) => {
                    read = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                    &read[..]
                }
            };
            let baker = magic_prism::scene::SceneBaker::new(magic_prism::vox::parse(bytes)?, first)?;
            r.set_scene(&baker.grid, &magic_prism::materials::build_material_table(&baker.file))?;
            // (draw_model needs the Render view's buffers to exist.)
            r.resize(64, 64);
            r.resize_model(w, h);
            r.draw_model(&crate::camera::frame(&cam, baker.grid.origin[2] as f64), LOOK_FOCUS, LOOK_BITS);
            r.wait();
            let (pw, ph, px) = r.read_model_pixels().ok_or("the Model view wasn't drawn")?;
            if (pw, ph) != (w, h) {
                return Err(format!("drawn at {pw}×{ph}, not {w}×{h}"));
            }
            Ok(px)
        })();
        match px {
            Ok(px) => {
                let f = drawn.dir.join(format!("stage_{k:04}.rgba"));
                std::fs::write(&f, &px).map_err(|e| format!("{}: {e}", f.display()))?;
                drawn.files.push(f);
            }
            Err(e) => (hooks.note)(format!("Making-of: skipped {} ({e})", stage.label)),
        }
    }
    if drawn.files.is_empty() {
        return Err("Making-of: none of the saves could be drawn".into());
    }
    drawn.plan = Plan::new(job.seconds, fps, drawn.files.len());
    Ok(Some(drawn))
}

/// The name of intro frame `f`.
pub fn frame_name(name: &str, f: usize) -> String {
    format!("{name}_intro_{f:04}.png")
}

/// Write the intro's frames to `dir/<name>_intro_0000.png…`, given the path-traced first frame
/// (`traced_png` and its pixels). The last is `traced_png` itself. Some(frames written), or
/// None: cancelled.
pub fn write_intro(drawn: &Drawn, traced_png: &[u8], traced: &[u8], dir: &Path, name: &str, hooks: &mut Hooks) -> Result<Option<usize>, String> {
    let plan = drawn.plan;
    let (w, h) = (drawn.width, drawn.height);
    if traced.len() != (w * h * 4) as usize {
        return Err("Making-of: the rendered frame isn't the output size".into());
    }
    // The two stages most recently read (a frame needs at most two).
    let mut cache: Vec<(usize, Vec<u8>)> = vec![];
    let mut get = |i: usize| -> Result<Vec<u8>, String> {
        if let Some((_, px)) = cache.iter().find(|(k, _)| *k == i) {
            return Ok(px.clone());
        }
        let f = &drawn.files[i];
        let px = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        if cache.len() == 2 {
            cache.remove(0);
        }
        cache.push((i, px.clone()));
        Ok(px)
    };
    let mut out = vec![];
    for f in 0..plan.total {
        if (hooks.cancelled)() {
            return Ok(None);
        }
        (hooks.progress)(f as f32 / plan.total as f32, format!("Making-of: frame {} of {}", f + 1, plan.total));
        let path = dir.join(frame_name(name, f));
        let png = match plan.shot(f) {
            Shot::Dissolve(t) if t >= 1.0 => traced_png.to_vec(),
            Shot::Dissolve(t) => {
                blend(&get(plan.stages - 1)?, traced, t, &mut out);
                magic_prism::renderer::encode_png(w, h, &out)?
            }
            Shot::Stage(i) => magic_prism::renderer::encode_png(w, h, &get(i)?)?,
            Shot::Blend(a, b, t) => {
                let (pa, pb) = (get(a)?, get(b)?);
                blend(&pa, &pb, t, &mut out);
                magic_prism::renderer::encode_png(w, h, &out)?
            }
        };
        std::fs::write(&path, png).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(Some(plan.total))
}

fn has_ffmpeg() -> bool {
    magic_prism::coordinator::quiet_command("ffmpeg").arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Make the video: the intro's `intro` frames, then (`anim`: first frame and count) the
/// animation's `<name>_####.png` frames, into `<name>.mp4`; the intro alone into
/// `<name>_intro.mp4`. Only the frames of this render are used (older, longer renders' frames in
/// the folder are left out). `background` goes behind transparent frames
/// (coordinator::video_background).
pub fn stitch(dir: &Path, name: &str, fps: f64, intro: usize, anim: Option<(i32, usize)>, background: Option<&str>) -> Result<PathBuf, String> {
    if !has_ffmpeg() {
        return Err("ffmpeg isn't installed (or isn't on PATH)".into());
    }
    let fps = fps.to_string();
    let over = background.map_or(String::new(), |c| format!(",{}", magic_prism::coordinator::over_colour(c)));
    let even = magic_prism::coordinator::EVEN_SIZE;
    let mut cmd = magic_prism::coordinator::quiet_command("ffmpeg");
    cmd.args(["-y", "-loglevel", "error", "-framerate", &fps, "-start_number", "0", "-i"]).arg(dir.join(format!("{name}_intro_%04d.png")));
    let video = match anim {
        Some((first, count)) => {
            cmd.args(["-framerate", &fps, "-start_number", &first.to_string(), "-i"]).arg(dir.join(format!("{name}_%04d.png")));
            cmd.args([
                "-filter_complex",
                &format!("[0:v]trim=end_frame={intro},setpts=PTS-STARTPTS[a];[1:v]trim=end_frame={count},setpts=PTS-STARTPTS[b];[a][b]concat=n=2:v=1:a=0{over},{even}[v]"),
                "-map",
                "[v]",
            ]);
            dir.join(format!("{name}.mp4"))
        }
        None => {
            cmd.args(["-frames:v", &intro.to_string(), "-vf", &format!("null{over},{even}")]);
            dir.join(format!("{name}_intro.mp4"))
        }
    };
    cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "veryfast"]).arg(&video);
    if cmd.status().is_ok_and(|s| s.success()) { Ok(video) } else { Err("ffmpeg failed".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn t(s: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(s)
    }

    #[test]
    fn version_markers() {
        for (name, stem, v) in [
            ("noir bar scene v27.vox", "noir bar scene", Some(27)),
            ("noir bar scene_v3.vox", "noir bar scene", Some(3)),
            ("noir bar scene-v3.vox", "noir bar scene", Some(3)),
            ("noir bar scene 3.vox", "noir bar scene", Some(3)),
            ("noir bar scene_3.vox", "noir bar scene", Some(3)),
            ("noir bar scene-3.vox", "noir bar scene", Some(3)),
            ("noir bar scene(3).vox", "noir bar scene", Some(3)),
            ("noir bar scene (3).vox", "noir bar scene", Some(3)),
            ("noir bar scene v03.vox", "noir bar scene", Some(3)),
            ("noir bar scenev3.vox", "noir bar scene", Some(3)),
            ("noir bar scene V3.VOX", "noir bar scene", Some(3)),
            ("orb aquarium v7.vox", "orb aquarium", Some(7)),
            // No marker.
            ("noir bar scene.vox", "noir bar scene", None),
            ("scene3.vox", "scene3", None),
            ("v3.vox", "v3", None),
            ("3.vox", "3", None),
            ("(3).vox", "(3)", None),
            ("scene (draft).vox", "scene (draft)", None),
            ("scene v.vox", "scene v", None),
        ] {
            assert_eq!(split_version(name), (stem.to_string(), v), "{name}");
        }
    }

    fn names(s: &[Save]) -> Vec<&str> {
        s.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn finds_the_saves_in_order() {
        let files: Vec<(String, SystemTime)> = [
            ("noir bar scene v10.vox", 10),
            ("noir bar scene v2.vox", 2),
            ("noir bar scene_v1.vox", 1),
            ("noir bar scene (3).vox", 3),
            ("noir bar scene-04.vox", 4),
            ("Noir Bar Scene v5.vox", 5),
            // Look-alikes: a longer name, another scene, not a .vox.
            ("noir bar scene lights v2.vox", 2),
            ("noir bar scenes v6.vox", 6),
            ("noir bar v7.vox", 7),
            ("noir bar scene v8.png", 8),
            ("noir bar scene v9.vox.mm.json", 9),
            // After the open file.
            ("noir bar scene v11.vox", 11),
            ("noir bar scene.vox", 12),
        ]
        .iter()
        .map(|(n, m)| (n.to_string(), t(*m)))
        .collect();
        let s = saves_among("noir bar scene v10.vox", t(10), &files);
        assert_eq!(names(&s), ["noir bar scene_v1.vox", "noir bar scene v2.vox", "noir bar scene (3).vox", "noir bar scene-04.vox", "Noir Bar Scene v5.vox", "noir bar scene v10.vox"]);
        assert_eq!(found_text(&s).unwrap(), "6 saves: v1 to v10");
        // An unmarked open file is the final, after every numbered one.
        let s = saves_among("noir bar scene.vox", t(12), &files);
        assert_eq!(s.len(), 8);
        assert_eq!(names(&s)[6..], ["noir bar scene v11.vox", "noir bar scene.vox"]);
        assert_eq!(found_text(&s).unwrap(), "8 saves: v1 to this file");
        // The open file's version comes first in its folder: nothing before it.
        let s = saves_among("noir bar scene_v1.vox", t(1), &files);
        assert_eq!(names(&s), ["noir bar scene_v1.vox"]);
        assert_eq!(found_text(&s).unwrap_err(), format!("No making-of: {NEEDS_SAVES}"));
        // The look-alike scene has its own saves.
        let s = saves_among("noir bar scene lights v2.vox", t(2), &files);
        assert_eq!(names(&s), ["noir bar scene lights v2.vox"]);
    }

    #[test]
    fn ties_go_by_modified_time() {
        let files: Vec<(String, SystemTime)> = [("a v2.vox", 50), ("a_2.vox", 40), ("a-v2.vox", 60), ("a v1.vox", 99)].iter().map(|(n, m)| (n.to_string(), t(*m))).collect();
        let s = saves_among("a-v2.vox", t(60), &files);
        assert_eq!(names(&s), ["a v1.vox", "a_2.vox", "a v2.vox", "a-v2.vox"]);
        // A tie after the open file is left out.
        let s = saves_among("a v2.vox", t(50), &files);
        assert_eq!(names(&s), ["a v1.vox", "a_2.vox", "a v2.vox"]);
    }

    #[test]
    fn a_single_file_has_no_intro() {
        let s = saves_among("orb aquarium v7.vox", t(1), &[("orb aquarium v7.vox".into(), t(1)), ("other v1.vox".into(), t(0))]);
        assert_eq!(s.len(), 1);
        assert!(found_text(&s).is_err());
    }

    #[test]
    fn finds_saves_on_disk() {
        let dir = std::env::temp_dir().join(format!("mm-making-of-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x v2.vox")).unwrap(); // a folder: ignored
        for n in ["x v1.vox", "x v3.vox", "x v4.vox", "xy v2.vox"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let s = find_saves(&dir.join("x v3.vox"));
        assert_eq!(names(&s), ["x v1.vox", "x v3.vox"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn picks_evenly_keeping_the_ends() {
        assert_eq!(pick(27, 27), (0..27).collect::<Vec<_>>());
        assert_eq!(pick(5, 3), [0, 2, 4]);
        assert_eq!(pick(200, 8).first(), Some(&0));
        assert_eq!(pick(200, 8).last(), Some(&199));
        assert_eq!(pick(4, 1), [3]);
        assert_eq!(pick(2, 9), [0, 1]);
        for (n, k) in [(200, 8), (200, 37), (27, 13), (12, 11)] {
            let p = pick(n, k);
            assert_eq!(p.len(), k);
            assert!(p.windows(2).all(|w| w[0] < w[1]), "{n} {k}: {p:?}");
            assert_eq!((p[0], p[k - 1]), (0, n - 1));
        }
    }

    #[test]
    fn worked_example() {
        // 3 s at 30 fps with 27 saves: 90 frames; the last 30 dissolve; 60 for the saves, 2
        // each (no crossfade), the last save 8.
        let p = Plan::new(3.0, 30.0, 27);
        assert_eq!(p, Plan { total: 90, stages: 27, hold: 2, last_hold: 8, fade: 0, dissolve: 30 });
        assert_eq!(p.shot(0), Shot::Stage(0));
        assert_eq!(p.shot(3), Shot::Stage(1));
        assert_eq!(p.shot(59), Shot::Stage(26));
        assert_eq!(p.shot(60), Shot::Dissolve(1.0 / 30.0));
        assert_eq!(p.shot(89), Shot::Dissolve(1.0));
        // 3 s at 30 fps with 6 saves: 10 frames each, the first 3 crossfading.
        let p = Plan::new(3.0, 30.0, 6);
        assert_eq!((p.hold, p.fade, p.last_hold), (10, 3, 10));
        assert_eq!(p.shot(10), Shot::Blend(0, 1, 0.25));
        assert_eq!(p.shot(12), Shot::Blend(0, 1, 0.75));
        assert_eq!(p.shot(13), Shot::Stage(1));
    }

    #[test]
    fn timing_table() {
        for seconds in [1.0, 3.0, 15.0] {
            for fps in [24.0, 30.0] {
                for n in [2, 12, 27, 200] {
                    let p = Plan::new(seconds, fps, n);
                    let total = (seconds * fps) as usize;
                    assert_eq!(p.total, total);
                    assert_eq!(p.dissolve, (fps as usize).min(total / 3));
                    assert!(p.hold >= 2 && p.last_hold >= p.hold, "{seconds} s {fps} fps {n}: {p:?}");
                    assert!(p.stages <= n && (p.stages == n || p.stages == (total - p.dissolve) / 2));
                    assert_eq!((p.stages - 1) * p.hold + p.last_hold + p.dissolve, total);
                    // Every stage is shown, in order, and the last frame is the traced one.
                    let mut seen = vec![];
                    for f in 0..total {
                        match p.shot(f) {
                            Shot::Stage(i) | Shot::Blend(_, i, _) => {
                                if seen.last() != Some(&i) {
                                    seen.push(i);
                                }
                            }
                            Shot::Dissolve(t) => assert!(t > 0.0 && t <= 1.0),
                        }
                    }
                    assert_eq!(seen, (0..p.stages).collect::<Vec<_>>());
                    assert_eq!(p.shot(total - 1), Shot::Dissolve(1.0));
                    assert!(matches!(p.shot(total - 1 - p.dissolve), Shot::Stage(i) if i == p.stages - 1));
                    let kept = pick(n, p.stages);
                    assert_eq!((kept[0], *kept.last().unwrap()), (0, n - 1));
                }
            }
        }
        // 1 s at 24 fps: 24 frames, 8 dissolving, 16 for the saves: 8 of the 200 at 2 each.
        assert_eq!(Plan::new(1.0, 24.0, 200), Plan { total: 24, stages: 8, hold: 2, last_hold: 2, fade: 0, dissolve: 8 });
        // 15 s at 30 fps, 12 saves: 450 frames, 30 dissolving, 35 each (11 crossfading), 35 left.
        assert_eq!(Plan::new(15.0, 30.0, 12), Plan { total: 450, stages: 12, hold: 35, last_hold: 35, fade: 11, dissolve: 30 });
    }

    #[test]
    fn blends() {
        let (a, b) = ([0u8, 100, 200, 255].repeat(4), [200u8, 100, 0, 255].repeat(4));
        let mut out = vec![];
        blend(&a, &b, 0.5, &mut out);
        assert_eq!(out, [100, 100, 100, 255].repeat(4));
        blend(&a, &b, 0.0, &mut out);
        assert_eq!(out, a);
        blend(&a, &b, 1.0, &mut out);
        assert_eq!(out, b);
        // The dissolve's ends: its first frame is mostly the save, its last the traced frame.
        let p = Plan::new(3.0, 30.0, 27);
        let Shot::Dissolve(first) = p.shot(p.total - p.dissolve) else { panic!() };
        blend(&a, &b, first, &mut out);
        assert_eq!(out[0], 7);
        assert_eq!(p.shot(p.total - 1), Shot::Dissolve(1.0));
    }

    #[test]
    fn opening_is_not_a_change() {
        let dir = std::env::temp_dir().join(format!("mm-making-of-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vox = dir.join("a v2.vox");
        // No sidecar, a new scene, a broken sidecar: the defaults.
        assert_eq!(saved_for(&vox, false), Settings::default());
        assert_eq!(saved_for(&vox, true), Settings::default());
        std::fs::write(crate::sidecar::path_for(&vox), "{not json").unwrap();
        assert_eq!(saved_for(&vox, false), Settings::default());
        // Saved with the scene (with its lights): read back as saved, so current == saved.
        let m = Settings { on: true, seconds: 4.5 };
        crate::sidecar::save(&vox, &crate::sidecar::Sidecar { making_of: Some(m), lights_locked: true, ..Default::default() }).unwrap();
        assert_eq!(saved_for(&vox, false), m);
        let text = std::fs::read_to_string(crate::sidecar::path_for(&vox)).unwrap();
        assert!(text.contains("\"making_of\"") && text.contains("4.5"), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_keep_seconds_in_range() {
        assert_eq!(Settings::default().seconds(), 3.0);
        assert_eq!(Settings { on: true, seconds: 40.0 }.seconds(), 15.0);
        assert_eq!(Settings { on: true, seconds: 0.2 }.seconds(), 1.0);
        assert_eq!(Settings { on: true, seconds: f64::NAN }.seconds(), 3.0);
        let s: Settings = serde_json::from_str(r#"{"on": true}"#).unwrap();
        assert_eq!(s, Settings { on: true, seconds: 3.0 });
    }

    /// Three tiny saves in a temp folder, a 1-second intro before a 2-frame animation, and a
    /// contact sheet of 8 of its frames (with ffmpeg) at /tmp/mm-making-of/contact.png.
    /// With MAKING_OF_CLEAR set, the frames have a transparent background.
    /// Needs a GPU (or a software one): cargo test -p magic-mirror making_of_gpu -- --ignored --nocapture
    #[test]
    #[ignore]
    fn making_of_gpu() {
        use magic_prism::vox_write::{new_scene, save, Changes};
        let dir = PathBuf::from("/tmp/mm-making-of");
        let _ = std::fs::remove_dir_all(&dir);
        let scenes = dir.join("scenes");
        let out = dir.join("frames");
        std::fs::create_dir_all(&scenes).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        // v1: a floor; v2: a tower on it; v3 (open): a second block, and a new palette colour.
        let base = new_scene();
        let mut file = magic_prism::vox::parse(&base).unwrap();
        let floor: Vec<[u8; 4]> = (0..40u8).flat_map(|x| (0..40u8).flat_map(move |y| (0..3u8).map(move |z| [x, y, z, 1]))).collect();
        let tower: Vec<[u8; 4]> = (4..14u8).flat_map(|x| (4..14u8).flat_map(move |y| (3..30u8).map(move |z| [x, y, z, 37]))).collect();
        let block: Vec<[u8; 4]> = (22..36u8).flat_map(|x| (20..34u8).flat_map(move |y| (3..14u8).map(move |z| [x, y, z, 216]))).collect();
        let changes = Changes { models: [0].into_iter().collect(), palette: true, ..Default::default() };
        let mut write = |name: &str, voxels: Vec<[u8; 4]>, red: bool| {
            file.models[0].voxels = voxels;
            if red {
                file.palette[215] = [230, 40, 40, 255];
            }
            let bytes = save(&base, &file, &changes);
            std::fs::write(scenes.join(name), &bytes).unwrap();
            bytes
        };
        write("tiny v1.vox", floor.clone(), false);
        write("tiny v2.vox", [floor.clone(), tower.clone()].concat(), false);
        let open = write("tiny v3.vox", [floor, tower, block].concat(), true);
        std::fs::write(scenes.join("tiny lights v2.vox"), b"not a save").unwrap();
        // A broken save: skipped, with a note.
        std::fs::write(scenes.join("tiny_2.vox"), b"broken").unwrap();
        let saves = find_saves(&scenes.join("tiny v3.vox"));
        assert_eq!(found_text(&saves).unwrap(), "4 saves: v1 to v3");

        let mut s = crate::schema::defaults();
        s.set("out.resolution", json!("108x192"));
        s.set("anim.fps", json!(24));
        if std::env::var("MAKING_OF_CLEAR").is_ok() {
            for (k, v) in [("out.alpha", json!(true)), ("ground.enabled", json!(false)), ("bg.mode", json!("color")), ("bg.color", json!([0.1, 0.3, 0.8]))] {
                s.set(k, v);
            }
        }
        crate::camera::frame_box(&mut s, [0.0, 0.0, 0.0], [40.0, 40.0, 30.0], 108.0 / 192.0);
        let ground = magic_prism::scene::SceneBaker::new(magic_prism::vox::parse(&open).unwrap(), 0).unwrap().grid.origin[2] as f64;
        let job = Job::new(&scenes.join("tiny v3.vox"), &saves, 1.0, ground);
        let wait = |mut e: crate::export::Export| loop {
            if let Some(r) = e.poll() {
                println!("notes: {:?}", e.notes);
                assert_eq!(e.notes.len(), 1);
                assert!(e.notes[0].starts_with("Making-of: skipped v2"));
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let target = crate::export::Target::Animation { dir: out.clone(), name: "tiny".into(), first: 0, last: 1 };
        let r = wait(crate::export::Export::start_with(open.clone(), Snapshot(s.0.clone()), None, target, 16, Some(job.clone())));
        println!("{r:?}");
        assert!(r.is_ok());
        // 24 frames; the last is the animation's frame 0, byte for byte.
        assert!(out.join(frame_name("tiny", 23)).is_file() && !out.join(frame_name("tiny", 24)).exists());
        assert_eq!(std::fs::read(out.join(frame_name("tiny", 23))).unwrap(), std::fs::read(out.join("tiny_0000.png")).unwrap());
        assert!(out.join("tiny_0001.png").is_file());
        // The stages differ from each other and from the traced frame.
        let f = |n: usize| std::fs::read(out.join(frame_name("tiny", n))).unwrap();
        assert!(f(0) != f(7) && f(7) != f(14) && f(14) != f(23));
        // Intro only: its own frames and video.
        let only = dir.join("only");
        std::fs::create_dir_all(&only).unwrap();
        let r = wait(crate::export::Export::start_with(open, Snapshot(s.0.clone()), None, crate::export::Target::Intro { dir: only.clone(), name: "tiny".into(), first: 0 }, 16, Some(job)));
        println!("{r:?}");
        assert!(r.is_ok());
        assert!(only.join(frame_name("tiny", 23)).is_file() && !only.join("tiny_0000.png").exists());
        if has_ffmpeg() {
            assert!(out.join("tiny.mp4").is_file() && only.join("tiny_intro.mp4").is_file());
            // Every third frame of the intro, side by side.
            let sheet = dir.join("contact.png");
            let ok = magic_prism::coordinator::quiet_command("ffmpeg")
                .args(["-y", "-loglevel", "error", "-start_number", "0", "-i"])
                .arg(out.join("tiny_intro_%04d.png"))
                .args(["-vf", "select='not(mod(n\\,3))+eq(n\\,23)',tile=9x1:padding=4:color=white", "-frames:v", "1"])
                .arg(&sheet)
                .status()
                .is_ok_and(|s| s.success());
            assert!(ok);
            println!("contact sheet: {}", sheet.display());
        }
    }

}

/// The Output section's making-of controls (under the export controls).
impl crate::app::MirrorApp {
    /// The saves beside the open file, looked up again every few seconds while the Output
    /// section is open (not every frame).
    fn making_of_saves(&mut self) -> Vec<Save> {
        let Some(s) = self.scene.as_ref().filter(|_| !self.untitled) else { return vec![] };
        let fresh = self.making_of_found.as_ref().is_some_and(|(p, at, _)| *p == s.path && at.elapsed().as_secs_f32() < 3.0);
        if !fresh {
            self.making_of_found = Some((s.path.clone(), std::time::Instant::now(), find_saves(&s.path)));
        }
        self.making_of_found.as_ref().map(|f| f.2.clone()).unwrap_or_default()
    }

    pub fn making_of_ui(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        ui.separator();
        let saves = self.making_of_saves();
        let found = found_text(&saves);
        let mut m = self.making_of;
        ui.horizontal(|ui| {
            ui.checkbox(&mut m.on, "Start with a making-of intro").on_hover_text("Render animation starts with a few seconds of this scene's numbered saves (name v1.vox, name v2.vox…) in the Model view's look, dissolving into the first rendered frame");
            ui.add_enabled(m.on, egui::DragValue::new(&mut m.seconds).range(MIN_SECONDS..=MAX_SECONDS).speed(0.05).max_decimals(1).suffix(" s")).on_hover_text("The intro's length (1 to 15 seconds)");
        });
        match &found {
            Ok(text) => ui.label(crate::theme::dim(text.clone())),
            Err(why) => ui.label(crate::theme::dim(why.clone())),
        };
        if m.on {
            ui.label(crate::theme::dim("On this PC only: the render farm renders the animation without it"));
        }
        let can = found.is_ok() && self.export.is_none();
        if ui.add_enabled(can, egui::Button::new("Render the intro only")).on_hover_text("Just the intro, ending on the first frame: <name>_intro_0000.png… and <name>_intro.mp4 (with ffmpeg) in a folder").clicked() {
            self.render_intro_only();
        }
        self.making_of = Settings { on: m.on, seconds: m.seconds() };
    }
}
