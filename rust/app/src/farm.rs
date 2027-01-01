//! Magic Prism render farm, from the app: send the open scene to a coordinator as a job, watch
//! its progress, and let this PC work for the farm too. Same coordinator and protocol as the web
//! app and `prism` workers (tools/coordinator.ts), so all three can share one farm.

use crate::theme;
use eframe::egui;
use magic_prism::settings::Snapshot;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Worker {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
    /// The controller's build while this PC is on a different one (and so not rendering).
    sync: Arc<Mutex<Option<magic_prism::farm::OutOfSync>>>,
}

/// Warnings in the farm panel: the colour of the assistant's warnings (assistant.rs).
const WARN: egui::Color32 = egui::Color32::from_rgb(0xf0, 0x80, 0x70);

/// One row of the farm panel's worker list, from the coordinator's status: its text, its hover
/// text, and whether it's marked as a warning (a different build, or no version given).
fn worker_row(w: &Value) -> (String, String, bool) {
    let name = w["name"].as_str().filter(|n| !n.is_empty()).or(w["id"].as_str()).unwrap_or("worker");
    let prism = w["prism"].as_str();
    let offline = w["online"].as_bool() == Some(false);
    let (mut text, hover, warn) = match (w["version"].as_str(), prism) {
        (Some("same"), p) => (format!("{name} · prism {}", p.unwrap_or("?")), "On the farm's build".to_string(), false),
        (Some("different"), p) => (
            format!("{} {name} · prism {}, not the farm's build", crate::icons::WARNING, p.unwrap_or("?")),
            format!("Gets no frames: render {} differs from the farm's. It needs the same build as the farm.", w["render"].as_str().unwrap_or("?")),
            true,
        ),
        (Some(_), _) => (
            format!("{} {name} · unknown version", crate::icons::WARNING),
            if w["allowed"].as_bool() == Some(true) {
                "Doesn't say which version it is (an older prism, or the web app); the farm lets it render anyway".to_string()
            } else {
                "Doesn't say which version it is (an older prism, or the web app), so it gets no frames".to_string()
            },
            true,
        ),
        // A coordinator from before the version check.
        (None, _) => (name.to_string(), "The coordinator doesn't check versions".to_string(), false),
    };
    if offline {
        text.push_str(" · offline");
    }
    (text, hover, warn && !offline)
}

/// The panel's line while this PC is working for a farm on a different build.
fn out_of_sync_text(c: &magic_prism::farm::OutOfSync) -> String {
    format!("{} Not rendering: the farm has prism {}, this PC {}. Both need the same build.", crate::icons::WARNING, c.prism, magic_prism::version::PRISM)
}

/// What the app hands over when sending a job.
pub struct JobScene<'a> {
    pub name: &'a str,
    pub vox: &'a [u8],
    pub settings: &'a Snapshot,
    /// The timeline's length (`MirrorApp::timeline_end`): the panel's frames default to 0 to
    /// `frames::last_frame(last_frame)`, one before it, and go no further.
    pub last_frame: i32,
    /// The HDR sky, when the scene uses one.
    pub hdr: Option<&'a [u8]>,
}

pub struct Farm {
    url: String,
    name: String,
    first: i32,
    last: i32,
    samples: u32,
    worker: Option<Worker>,
    log: Arc<Mutex<VecDeque<String>>>,
    status: Arc<Mutex<Result<Value, String>>>,
    polling: Arc<AtomicBool>,
    last_poll: Option<Instant>,
    sending: Option<Receiver<Result<String, String>>>,
    message: Option<String>,
    /// The scene (name) and timeline end the frame range was last set for.
    scene_frames: (String, i32),
    /// The coordinator, when this PC runs the farm.
    coordinator: Option<magic_prism::coordinator::Coordinator>,
    port: u16,
    out: std::path::PathBuf,
}

/// A job's line in the farm panel when the coordinator sent its stats: the short summary, and
/// the full text (with the per-computer table) for its hover.
fn job_stats_text(job: &Value) -> Option<(String, String)> {
    let st = &job["stats"];
    let summary = st["summary"].as_str()?;
    if !matches!(job["status"].as_str(), Some("done" | "cancelled")) && st["wallMs"].is_null() {
        return None;
    }
    Some((summary.to_string(), st["text"].as_str().unwrap_or(summary).to_string()))
}

fn default_out() -> std::path::PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from).unwrap_or_default();
    let docs = home.join("Documents");
    (if docs.is_dir() { docs } else { home }).join("Magic Mirror farm")
}

/// Show a folder in the system's file browser.
pub fn reveal(dir: &std::path::Path) {
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = magic_prism::coordinator::quiet_command(cmd).arg(dir).spawn();
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(Duration::from_secs(120)).build()
}

impl Farm {
    pub fn new() -> Self {
        Farm {
            url: "http://localhost:8080".into(),
            name: magic_prism::farm::host_name(),
            first: 0,
            last: 0,
            samples: 256,
            worker: None,
            log: Default::default(),
            status: Arc::new(Mutex::new(Err("not checked yet".into()))),
            polling: Default::default(),
            last_poll: None,
            sending: None,
            message: None,
            scene_frames: (String::new(), -1),
            coordinator: None,
            port: 8080,
            out: default_out(),
        }
    }

    /// What's remembered between runs (prefs.rs): the coordinator's address, this PC's worker
    /// name, and the port and output folder of the coordinator the app runs itself.
    pub fn remembered(&self) -> (&str, &str, u16, &std::path::Path) {
        (&self.url, &self.name, self.port, &self.out)
    }

    /// Put back what was remembered (an empty name or folder keeps the default).
    pub fn restore(&mut self, url: &str, name: &str, port: u16, out: &std::path::Path) {
        if !url.trim().is_empty() {
            self.url = url.trim().to_string();
        }
        if !name.trim().is_empty() {
            self.name = name.trim().to_string();
        }
        self.port = port;
        if !out.as_os_str().is_empty() {
            self.out = out.to_path_buf();
        }
    }

    fn base(&self) -> String {
        self.url.trim().trim_end_matches('/').to_string()
    }

    /// Ask the coordinator how things stand, at most every two seconds, off the UI thread.
    fn poll(&mut self) {
        if self.polling.load(Ordering::Relaxed) || self.last_poll.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.last_poll = Some(Instant::now());
        self.polling.store(true, Ordering::Relaxed);
        let (url, status, polling) = (format!("{}/api/status", self.base()), self.status.clone(), self.polling.clone());
        std::thread::spawn(move || {
            let r = agent().get(&url).call().map_err(|e| e.to_string()).and_then(|r| r.into_json::<Value>().map_err(|e| e.to_string()));
            *status.lock().unwrap() = r;
            polling.store(false, Ordering::Relaxed);
        });
    }

    /// The coordinator's address.
    pub fn url(&self) -> String {
        self.base()
    }

    /// The coordinator's last status (jobs and workers), or why it couldn't be reached.
    pub fn status_value(&mut self) -> Value {
        self.last_poll = None;
        self.poll();
        match &*self.status.lock().unwrap() {
            Ok(v) => v.clone(),
            Err(e) => json!({ "error": format!("Can't reach the coordinator at {}: {e}", self.base()) }),
        }
    }

    /// Send a job (for the assistant).
    #[allow(clippy::too_many_arguments)]
    pub fn send_job(&mut self, name: &str, vox: &[u8], settings: &Snapshot, first: i32, last: i32, samples: u32, hdr: Option<Vec<u8>>) {
        let (f, l, sm) = (self.first, self.last, self.samples);
        (self.first, self.last, self.samples) = (first, last.max(first), samples.max(1));
        self.send(&JobScene { name, vox, settings, last_frame: last, hdr: hdr.as_deref() });
        (self.first, self.last, self.samples) = (f, l, sm);
    }

    /// The job as the coordinator gets it: the frames and samples, and the render settings as
    /// they are (the ground's height among them, when it isn't the scene's lowest voxel).
    fn job_spec(&self, scene: &JobScene) -> Value {
        json!({
            "name": scene.name,
            "firstFrame": self.first,
            "lastFrame": self.last.max(self.first),
            "samples": self.samples,
            // Always the full output size (out.resolution in the settings).
            "scale": 1.0,
            "settings": Value::Object(scene.settings.0.clone()),
            "hasHdr": scene.hdr.is_some(),
        })
    }

    fn send(&mut self, scene: &JobScene) {
        let base = self.base();
        let spec = self.job_spec(scene);
        let vox = scene.vox.to_vec();
        let hdr = scene.hdr.map(|h| h.to_vec());
        let (tx, rx) = channel();
        self.sending = Some(rx);
        self.message = Some("Sending…".into());
        std::thread::spawn(move || {
            let r = (|| -> Result<String, String> {
                let a = agent();
                let made: Value = a.post(&format!("{base}/api/jobs")).send_json(spec).map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
                let id = made["id"].as_str().ok_or("coordinator didn't return a job id")?.to_string();
                a.put(&format!("{base}/api/jobs/{id}/scene")).set("Content-Type", "application/octet-stream").send_bytes(&vox).map_err(|e| e.to_string())?;
                if let Some(h) = &hdr {
                    a.put(&format!("{base}/api/jobs/{id}/hdr")).set("Content-Type", "application/octet-stream").send_bytes(h).map_err(|e| e.to_string())?;
                }
                a.post(&format!("{base}/api/jobs/{id}/start")).call().map_err(|e| e.to_string())?;
                Ok(id)
            })();
            let _ = tx.send(r);
        });
        self.last_poll = None;
    }

    fn toggle_worker(&mut self) {
        if let Some(w) = self.worker.take() {
            w.stop.store(true, Ordering::Relaxed);
            // The thread finishes its current frame and exits on its own.
            drop(w.thread);
            return;
        }
        let (base, name, log, stop) = (self.base(), self.name.clone(), self.log.clone(), Arc::new(AtomicBool::new(false)));
        let s = stop.clone();
        let sync = Arc::new(Mutex::new(None));
        let sy = sync.clone();
        let thread = std::thread::spawn(move || {
            let push = |line: String| {
                let mut l = log.lock().unwrap();
                l.push_back(line);
                while l.len() > 200 {
                    l.pop_front();
                }
            };
            if let Err(e) = magic_prism::farm::work_with(&base, &name, false, &s, &push, &sy) {
                push(format!("worker stopped: {e}"));
            }
        });
        self.worker = Some(Worker { stop, thread, sync });
    }

    fn push_log(log: &Arc<Mutex<VecDeque<String>>>, line: String) {
        let mut l = log.lock().unwrap();
        l.push_back(line);
        while l.len() > 200 {
            l.pop_front();
        }
    }

    fn toggle_coordinator(&mut self) {
        if let Some(c) = self.coordinator.take() {
            c.stop();
            Self::push_log(&self.log, "[prism] coordinator stopped".into());
            return;
        }
        let log = self.log.clone();
        match magic_prism::coordinator::Coordinator::start(self.port, self.out.clone(), 600, Arc::new(move |l| Self::push_log(&log, l))) {
            Ok(c) => {
                self.coordinator = Some(c);
                self.url = format!("http://localhost:{}", self.port);
                self.last_poll = None;
            }
            Err(e) => self.message = Some(format!("Couldn't start the farm: {e}")),
        }
    }

    pub fn hosting(&self) -> bool {
        self.coordinator.is_some()
    }

    pub fn working(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.thread.is_finished())
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, scene: Option<JobScene>) {
        self.poll();
        if let Some(rx) = &self.sending {
            if let Ok(r) = rx.try_recv() {
                self.message = Some(match r {
                    Ok(id) => format!("Job {id} started"),
                    Err(e) => format!("Couldn't send the job: {e}"),
                });
                self.sending = None;
            }
        }
        if let Some(s) = &scene {
            // Another file, or the timeline's end changed: back to the whole animation.
            if (s.name, s.last_frame) != (self.scene_frames.0.as_str(), self.scene_frames.1) {
                self.scene_frames = (s.name.to_string(), s.last_frame);
                self.first = 0;
                self.last = crate::frames::last_frame(s.last_frame);
            }
        }

        theme::heading(ui, "Run the farm on this PC");
        egui::Grid::new("farm-host").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(theme::dim("Port"));
            ui.add_enabled(self.coordinator.is_none(), egui::DragValue::new(&mut self.port).range(1024..=65535));
            ui.end_row();
            ui.label(theme::dim("Frames go to"));
            ui.horizontal(|ui| {
                let name = self.out.display().to_string();
                if ui.add_enabled(self.coordinator.is_none(), egui::Button::new(egui::RichText::new(name.clone()).small()).truncate()).on_hover_text(format!("{name}\nClick to choose another folder")).clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_directory(&self.out).pick_folder() {
                        self.out = d;
                    }
                }
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            let label = if self.coordinator.is_some() { "Stop the farm" } else { "Start the farm" };
            if ui.button(label).on_hover_text("Hand out frames to workers on your network, save the PNGs and make a video (with ffmpeg)").clicked() {
                self.toggle_coordinator();
            }
            if ui.button("Open folder").clicked() {
                let _ = std::fs::create_dir_all(&self.out);
                reveal(&self.out);
            }
        });
        crate::ffmpeg::missing_ui(ui, "ffmpeg-farm");
        if self.coordinator.is_some() {
            let ip = magic_prism::coordinator::lan_address().unwrap_or_else(|| "this-pc".into());
            ui.label(theme::dim(format!("Other PCs: prism http://{ip}:{}", self.port)));
        }
        ui.separator();
        egui::Grid::new("farm-conn").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(theme::dim("Coordinator"));
            ui.add_enabled(self.coordinator.is_none(), egui::TextEdit::singleline(&mut self.url).desired_width(f32::INFINITY));
            ui.end_row();
        });
        let status = self.status.lock().unwrap().clone();
        match &status {
            Ok(v) => {
                let workers = v["workers"].as_array().map(|w| w.len()).unwrap_or(0);
                let build = v["controller"]["prism"].as_str().map(|p| format!(" · prism {p}")).unwrap_or_default();
                ui.label(theme::dim(format!("Connected{build} · {workers} worker{}", if workers == 1 { "" } else { "s" })));
                for w in v["workers"].as_array().into_iter().flatten().take(12) {
                    let (text, hover, warn) = worker_row(w);
                    let text = if warn { egui::RichText::new(text).small().color(WARN) } else { theme::dim(text) };
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(hover);
                }
            }
            Err(e) => {
                ui.label(theme::dim(format!("Not connected: {e}")));
            }
        }

        ui.separator();
        theme::heading(ui, "Send this scene");
        egui::Grid::new("farm-job").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(theme::dim("Frames"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.first).range(0..=self.last.max(0)));
                ui.label("to");
                // (No further than the timeline's last frame: frames.rs.)
                let to = scene.as_ref().map(|s| crate::frames::last_frame(s.last_frame)).unwrap_or(100_000);
                ui.add(egui::DragValue::new(&mut self.last).range(self.first.min(to)..=to));
            });
            ui.end_row();
            ui.label(theme::dim("Samples"));
            ui.add(egui::DragValue::new(&mut self.samples).range(1..=100_000));
            ui.end_row();
            if let Some(sc) = &scene {
                // As output_size reads it at full size (its fallback for text that isn't a size).
                let (w, h) = crate::units::parse_size(&sc.settings.string("out.resolution", "1080x1920")).unwrap_or((1920, 1080));
                ui.label(theme::dim("Size"));
                ui.label(theme::dim(format!("{w} × {h} (the output size)")));
                ui.end_row();
            }
        });
        let ready = scene.is_some() && self.sending.is_none();
        if ui.add_enabled(ready, egui::Button::new("Send to farm")).clicked() {
            if let Some(s) = &scene {
                self.send(s);
            }
        }
        if let Some(m) = &self.message {
            ui.label(theme::dim(m.clone()));
        }

        if let Ok(v) = &status {
            if let Some(jobs) = v["jobs"].as_array().filter(|j| !j.is_empty()) {
                ui.separator();
                theme::heading(ui, "Jobs");
                for j in jobs.iter().rev().take(6) {
                    let (done, total) = (j["done"].as_u64().unwrap_or(0), j["total"].as_u64().unwrap_or(0).max(1));
                    ui.label(format!("{} · {}", j["name"].as_str().unwrap_or("job"), j["status"].as_str().unwrap_or("")));
                    ui.add(egui::ProgressBar::new(done as f32 / total as f32).text(format!("{done} / {total} frames")).desired_height(16.0));
                    if let Some((summary, text)) = job_stats_text(j) {
                        ui.add(egui::Label::new(theme::dim(summary)).truncate()).on_hover_text(egui::RichText::new(text).monospace());
                    }
                }
            }
        }

        ui.separator();
        theme::heading(ui, "This PC");
        egui::Grid::new("farm-worker").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(theme::dim("Name"));
            ui.add_enabled(self.worker.is_none(), egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
            ui.end_row();
        });
        let label = if self.worker.is_some() { "Stop working for the farm" } else { "Work for the farm" };
        if ui.button(label).clicked() {
            self.toggle_worker();
        }
        if self.worker.is_some() && !self.working() {
            self.worker = None;
        }
        if let Some(c) = self.worker.as_ref().and_then(|w| w.sync.lock().unwrap().clone()) {
            let line = out_of_sync_text(&c);
            ui.add(egui::Label::new(egui::RichText::new(line.clone()).small().color(WARN)).truncate()).on_hover_text(line);
        }
        let log = self.log.lock().unwrap();
        if !log.is_empty() {
            egui::ScrollArea::vertical().max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
                for line in log.iter() {
                    // The coordinator's stats table: indented lines, monospace so its columns line up.
                    if line.starts_with("  ") {
                        ui.label(egui::RichText::new(line.clone()).small().monospace().color(ui.visuals().weak_text_color()));
                    } else {
                        ui.label(theme::dim(line.clone()));
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_rows_mark_other_builds() {
        let same = json!({ "name": "pc-a", "online": true, "prism": "0.2.10", "version": "same" });
        assert_eq!(worker_row(&same).0, "pc-a · prism 0.2.10");
        assert!(!worker_row(&same).2);
        let other = json!({ "name": "pc-b", "online": true, "prism": "0.2.9", "render": "abc", "version": "different", "allowed": false });
        let (text, hover, warn) = worker_row(&other);
        assert!(warn && text.contains("pc-b · prism 0.2.9, not the farm's build") && hover.contains("abc"));
        let old = json!({ "name": "pc-c", "online": true, "prism": null, "version": "unknown", "allowed": false });
        assert!(worker_row(&old).2 && worker_row(&old).0.ends_with("pc-c · unknown version"));
        // Offline workers aren't flagged; a coordinator without the check shows just the name.
        let gone = json!({ "name": "pc-d", "online": false, "prism": "0.2.9", "version": "different" });
        assert!(!worker_row(&gone).2 && worker_row(&gone).0.ends_with("· offline"));
        assert_eq!(worker_row(&json!({ "name": "pc-e", "online": true })), ("pc-e".to_string(), "The coordinator doesn't check versions".to_string(), false));
        let line = out_of_sync_text(&magic_prism::farm::OutOfSync { prism: "9.9.9".into(), render: "x".into() });
        assert!(line.contains("the farm has prism 9.9.9") && line.contains(magic_prism::version::PRISM));
    }

    /// Frames count from 0 and the timeline's end is the length: a 30-frame animation renders
    /// 0-29, a still 0-0.
    #[test]
    fn default_frames_end_one_before_the_timeline_end() {
        let settings = crate::schema::defaults();
        let mut farm = Farm::new();
        let ctx = egui::Context::default();
        let show = |farm: &mut Farm, name: &str, end: i32| {
            let mut out = ctx.run_ui(Default::default(), |ui| farm.ui(ui, Some(JobScene { name, vox: &[], settings: &settings, last_frame: end, hdr: None })));
            out.textures_delta.clear();
            (farm.first, farm.last)
        };
        assert_eq!(show(&mut farm, "a.vox", 30), (0, 29));
        assert_eq!(farm.job_spec(&JobScene { name: "a.vox", vox: &[], settings: &settings, last_frame: 30, hdr: None })["lastFrame"], json!(29));
        // What the user typed stays while the scene does (up to the last frame, 29).
        (farm.first, farm.last) = (5, 20);
        assert_eq!(show(&mut farm, "a.vox", 30), (5, 20));
        // Another file (even with the same end) or a new end goes back to the whole animation.
        assert_eq!(show(&mut farm, "b.vox", 30), (0, 29));
        assert_eq!(show(&mut farm, "b.vox", 0), (0, 0));
    }

    #[test]
    fn finished_jobs_show_their_stats() {
        let done = json!({ "status": "done", "stats": { "wallMs": 252000, "summary": "30 frames in 4m 12s · 8.4s per frame · 2 computers", "text": "[prism] a: finished: ...\n  computer ..." } });
        assert_eq!(job_stats_text(&done), Some(("30 frames in 4m 12s · 8.4s per frame · 2 computers".to_string(), "[prism] a: finished: ...\n  computer ...".to_string())));
        // Not before any frame was handed out; nothing from a coordinator without stats.
        assert_eq!(job_stats_text(&json!({ "status": "active", "stats": { "wallMs": null, "summary": "0 of 3 frames · 0 computers" } })), None);
        assert_eq!(job_stats_text(&json!({ "status": "done" })), None);
    }

    /// The job carries the fixed ground (`ground.height`) when the scene has one, so workers,
    /// which bake the .vox afresh, put the ground where the app has it; without one, none.
    #[test]
    fn the_job_carries_the_ground() {
        let farm = Farm::new();
        let mut settings = crate::schema::defaults();
        let job = |s: &Snapshot| farm.job_spec(&JobScene { name: "a.vox", vox: &[], settings: s, last_frame: 0, hdr: None });
        assert!(job(&settings)["settings"].get("ground.height").is_none());
        crate::world::put_ground_setting(&mut settings, 0, -6);
        let spec = job(&settings);
        assert_eq!(spec["settings"]["ground.height"], json!(0));
        // What a worker makes of it: the ground at 0, not at the scene's lowest voxel.
        let worker = Snapshot(spec["settings"].as_object().unwrap().clone());
        assert_eq!(magic_prism::settings::frame(&worker, -6.0).lighting.ground_height, 0.0);
    }

    /// A farm job carries the keys (with their lens values) in its settings, and a worker gets
    /// the keyed lens for each frame from them.
    #[test]
    fn farm_job_settings_carry_the_lens_keys() {
        let keys = json!([{ "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "aperture": 2.0, "focus": 10, "ease": "linear" }, { "frame": 4, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "focus": 90 }]);
        let mut s = crate::schema::defaults();
        s.set("cam.keys", json!(keys.to_string()));
        magic_prism::settings::apply_camera_keys(&mut s, 0.0);
        let farm = Farm::new();
        let spec = farm.job_spec(&JobScene { name: "a.vox", vox: &[], settings: &s, last_frame: 4, hdr: None });
        let mut worker = Snapshot(spec["settings"].as_object().unwrap().clone());
        magic_prism::settings::apply_camera_keys(&mut worker, 2.0);
        let c = magic_prism::settings::frame(&worker, 0.0).camera;
        // (The second key has no aperture: it uses the scene's, 0.)
        assert_eq!((c.aperture, c.focus_distance), (1.0, 50.0));
    }
}
