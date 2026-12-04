//! Magic Prism render farm coordinator, native: hands animation frames to workers on the
//! network, saves the PNGs they send back, and stitches a video with ffmpeg when a job is done.
//! The same HTTP API as tools/coordinator.ts and the same queue rules as src/farm/queue.ts, so
//! the web app, the native app and `prism` workers all work with either coordinator.
//!
//! There is no login: run it on a trusted home network only.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn base36(mut n: u64) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = vec![];
    loop {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn new_id() -> String {
    format!("{}{}", base36(now_ms()), base36(COUNTER.fetch_add(1, Ordering::Relaxed)))
}

/// File-name-safe version of a job name (like safeName in the Node coordinator).
pub fn safe_name(s: &str) -> String {
    let s = s.strip_suffix(".vox").or_else(|| s.strip_suffix(".VOX")).unwrap_or(s);
    let mut out = String::new();
    let mut last_us = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
            out.push(c);
            last_us = false;
        } else if !last_us {
            out.push('_');
            last_us = true;
        }
    }
    let out: String = out.chars().take(60).collect();
    if out.is_empty() { "job".into() } else { out }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FrameState {
    Todo,
    Leased { worker: String, since: u64 },
    Done { worker: String, ms: u64 },
}

pub struct Job {
    pub id: String,
    pub name: String,
    pub first: i32,
    pub last: i32,
    pub samples: u32,
    pub scale: f64,
    pub settings: Value,
    pub has_hdr: bool,
    /// uploading, active, done, cancelled
    pub status: &'static str,
    pub created: u64,
    pub finished: Option<u64>,
    pub frames: BTreeMap<i32, FrameState>,
    pub video: Option<String>,
    pub dir: PathBuf,
    scene: Option<Arc<Vec<u8>>>,
    hdr: Option<Arc<Vec<u8>>>,
}

pub struct WorkerInfo {
    pub id: String,
    pub name: String,
    pub last_seen: u64,
    pub frames_done: u32,
    pub current: Option<(String, i32)>,
    /// The worker's Magic Prism version and render fingerprint (None: it didn't say: an older
    /// prism, or a web app / Node worker).
    pub prism: Option<String>,
    pub render: Option<String>,
    /// Turned away for its version, and already logged as such (logged once, not every poll).
    pub turned_away: bool,
}

/// How a worker's build compares with the controller's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Same render fingerprint: renders the same pixels.
    Same,
    /// A different render fingerprint.
    Different,
    /// The worker didn't send its version.
    Unknown,
}

impl Fit {
    pub fn of(controller_render: &str, worker_render: Option<&str>) -> Fit {
        match worker_render {
            None | Some("") => Fit::Unknown,
            Some(r) if r == controller_render => Fit::Same,
            Some(_) => Fit::Different,
        }
    }

    /// As the status JSON shows it ("version" of each worker).
    pub fn label(self) -> &'static str {
        match self {
            Fit::Same => "same",
            Fit::Different => "different",
            Fit::Unknown => "unknown",
        }
    }
}

/// What a worker gets when it asks for work.
#[derive(Debug)]
pub enum Ask {
    Work(Work),
    /// Nothing to do right now.
    Idle,
    /// Not on the controller's build: no frames. `first` is true the first time in a row (log it).
    TurnedAway { fit: Fit, first: bool },
}

/// The frame queue (src/farm/queue.ts).
pub struct Queue {
    pub jobs: Vec<Job>,
    pub workers: Vec<WorkerInfo>,
    pub lease_ms: u64,
    /// The controller's own version and render fingerprint (this build's, version.rs).
    pub prism: String,
    pub render: String,
    /// Give frames to workers that don't say which version they are.
    pub allow_unversioned: bool,
}

#[derive(Debug)]
pub struct Work {
    pub job: String,
    pub frame: i32,
    pub samples: u32,
    pub scale: f64,
}

impl Queue {
    pub fn new(lease_ms: u64) -> Self {
        let id = crate::version::build_id();
        Queue { jobs: vec![], workers: vec![], lease_ms, prism: id.prism, render: id.render, allow_unversioned: false }
    }

    /// How a worker with render fingerprint `render` compares with this controller.
    pub fn fit(&self, render: Option<&str>) -> Fit {
        Fit::of(&self.render, render)
    }

    /// Whether a worker of this fit gets frames.
    pub fn allowed(&self, fit: Fit) -> bool {
        fit == Fit::Same || (fit == Fit::Unknown && self.allow_unversioned)
    }

    /// A worker asks for work, saying which build it is (None for workers that don't): the next
    /// frame, nothing, or no frames because it isn't on this controller's build.
    pub fn ask(&mut self, worker: &str, name: &str, prism: Option<&str>, render: Option<&str>, now: u64) -> Ask {
        let fit = self.fit(render);
        let allowed = self.allowed(fit);
        let w = self.seen(worker, name, now);
        w.prism = prism.filter(|p| !p.is_empty()).map(str::to_string);
        w.render = render.filter(|r| !r.is_empty()).map(str::to_string);
        if !allowed {
            w.current = None;
            let first = !w.turned_away;
            w.turned_away = true;
            return Ask::TurnedAway { fit, first };
        }
        w.turned_away = false;
        match self.next_work(worker, name, now) {
            Some(work) => Ask::Work(work),
            None => Ask::Idle,
        }
    }

    /// The reply body for a worker turned away for its version. Sent with HTTP 202 (see
    /// TURNED_AWAY_STATUS), which every older worker reads as "nothing to do".
    pub fn turned_away_reply(&self, fit: Fit) -> Value {
        let message = match fit {
            Fit::Unknown => format!(
                "This worker didn't say which version it is. The controller runs prism {} (render {}): run the same build on this PC.",
                self.prism, self.render
            ),
            _ => format!("This worker is out of date: the controller runs prism {} (render {}). This PC needs the same build as the controller.", self.prism, self.render),
        };
        json!({ "outOfDate": true, "version": fit.label(), "prism": self.prism, "render": self.render, "message": message })
    }

    fn job(&mut self, id: &str) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    fn seen(&mut self, id: &str, name: &str, now: u64) -> &mut WorkerInfo {
        let i = match self.workers.iter().position(|w| w.id == id) {
            Some(i) => i,
            None => {
                self.workers.push(WorkerInfo { id: id.into(), name: name.into(), last_seen: now, frames_done: 0, current: None, prism: None, render: None, turned_away: false });
                self.workers.len() - 1
            }
        };
        let w = &mut self.workers[i];
        w.last_seen = now;
        if !name.is_empty() {
            w.name = name.into();
        }
        w
    }

    /// The next frame for a worker: oldest active job first, waiting frames, then expired leases.
    pub fn next_work(&mut self, worker: &str, name: &str, now: u64) -> Option<Work> {
        self.seen(worker, name, now);
        let lease = self.lease_ms;
        let mut order: Vec<usize> = (0..self.jobs.len()).filter(|&i| self.jobs[i].status == "active").collect();
        order.sort_by_key(|&i| self.jobs[i].created);
        for i in order {
            let job = &mut self.jobs[i];
            let pick = job.frames.iter().find(|(_, s)| **s == FrameState::Todo).map(|(f, _)| *f).or_else(|| {
                job.frames.iter().find(|(_, s)| matches!(s, FrameState::Leased { since, .. } if now - since > lease)).map(|(f, _)| *f)
            });
            if let Some(f) = pick {
                job.frames.insert(f, FrameState::Leased { worker: worker.into(), since: now });
                let work = Work { job: job.id.clone(), frame: f, samples: job.samples, scale: job.scale };
                self.seen(worker, name, now).current = Some((work.job.clone(), f));
                return Some(work);
            }
        }
        self.seen(worker, name, now).current = None;
        None
    }

    /// A finished frame; true when it completed the job.
    pub fn complete(&mut self, job_id: &str, frame: i32, worker: &str, now: u64) -> bool {
        let Some(job) = self.job(job_id) else { return false };
        let since = match job.frames.get(&frame) {
            None | Some(FrameState::Done { .. }) => return false,
            Some(FrameState::Leased { since, .. }) => *since,
            Some(FrameState::Todo) => now,
        };
        job.frames.insert(frame, FrameState::Done { worker: worker.into(), ms: now - since });
        let finished = job.status == "active" && job.frames.values().all(|s| matches!(s, FrameState::Done { .. }));
        if finished {
            job.status = "done";
            job.finished = Some(now);
        }
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == worker) {
            w.frames_done += 1;
            w.current = None;
            w.last_seen = now;
        }
        finished
    }

    pub fn fail(&mut self, job_id: &str, frame: i32, worker: &str) {
        if let Some(job) = self.job(job_id) {
            if matches!(job.frames.get(&frame), Some(FrameState::Leased { worker: w, .. }) if w == worker) {
                job.frames.insert(frame, FrameState::Todo);
            }
        }
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == worker) {
            w.current = None;
        }
    }

    pub fn status(&self, now: u64) -> Value {
        let jobs: Vec<Value> = self
            .jobs
            .iter()
            .map(|j| {
                let done: Vec<u64> = j.frames.values().filter_map(|s| if let FrameState::Done { ms, .. } = s { Some(*ms) } else { None }).collect();
                json!({
                    "id": j.id, "name": j.name, "status": j.status, "frames": [j.first, j.last],
                    "total": j.frames.len(), "done": done.len(),
                    "rendering": j.frames.values().filter(|s| matches!(s, FrameState::Leased { .. })).count(),
                    "avgFrameMs": if done.is_empty() { Value::Null } else { json!(done.iter().sum::<u64>() / done.len() as u64) },
                    "video": j.video,
                })
            })
            .collect();
        let workers: Vec<Value> = self
            .workers
            .iter()
            .map(|w| {
                json!({
                    "id": w.id, "name": w.name, "lastSeen": w.last_seen, "framesDone": w.frames_done,
                    "current": w.current.as_ref().map(|c| json!({"jobId": c.0, "frame": c.1})),
                    "online": now - w.last_seen < 30_000,
                    "prism": w.prism, "render": w.render,
                    "version": self.fit(w.render.as_deref()).label(),
                    "allowed": self.allowed(self.fit(w.render.as_deref())),
                })
            })
            .collect();
        json!({
            "jobs": jobs, "workers": workers,
            "controller": { "prism": self.prism, "render": self.render, "allowUnversioned": self.allow_unversioned },
        })
    }
}

/// The HTTP status of the reply to a worker turned away for its version: a 2xx that isn't 200,
/// so older workers (prism, tools/worker.ts, the web app) take it as "no work" and idle, rather
/// than an error they would log as "can't reach the coordinator".
pub const TURNED_AWAY_STATUS: u16 = 202;

pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// A running coordinator; dropping it (or `stop`) shuts the server down.
pub struct Coordinator {
    pub port: u16,
    pub out: PathBuf,
    pub queue: Arc<Mutex<Queue>>,
    server: Arc<tiny_http::Server>,
    stopped: Arc<AtomicBool>,
}

impl Coordinator {
    pub fn start(port: u16, out: PathBuf, lease_seconds: u64, log: Log) -> Result<Coordinator, String> {
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let server = Arc::new(tiny_http::Server::http(("0.0.0.0", port)).map_err(|e| format!("can't listen on port {port}: {e}"))?);
        let queue = Arc::new(Mutex::new(Queue::new(lease_seconds * 1000)));
        let stopped = Arc::new(AtomicBool::new(false));
        let (s, q, st, o, l) = (server.clone(), queue.clone(), stopped.clone(), out.clone(), log.clone());
        std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match s.recv_timeout(Duration::from_millis(500)) {
                    Ok(Some(req)) => {
                        let (q, o, l) = (q.clone(), o.clone(), l.clone());
                        std::thread::spawn(move || handle(req, &q, &o, &l));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });
        log(format!("[prism] coordinator on port {port} (prism {}, render {}); output in {}", crate::version::PRISM, crate::version::render(), out.display()));
        Ok(Coordinator { port, out, queue, server, stopped })
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.server.unblock();
    }
}

impl Drop for Coordinator {
    fn drop(&mut self) {
        self.stop();
    }
}

/// This PC's address on the local network (for telling other PCs where to connect).
pub fn lan_address() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // No packets are sent: connecting a UDP socket only picks the outgoing interface.
    s.connect("192.168.0.1:80").or_else(|_| s.connect("10.0.0.1:80")).ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

fn respond(req: tiny_http::Request, status: u16, body: Vec<u8>, content_type: &str) {
    let mut r = tiny_http::Response::from_data(body).with_status_code(status);
    for (k, v) in [("Content-Type", content_type), ("Access-Control-Allow-Origin", "*"), ("Access-Control-Allow-Methods", "GET, POST, PUT, OPTIONS"), ("Access-Control-Allow-Headers", "Content-Type")] {
        r.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
    }
    let _ = req.respond(r);
}

fn json_reply(req: tiny_http::Request, status: u16, v: Value) {
    respond(req, status, v.to_string().into_bytes(), "application/json");
}

fn body(req: &mut tiny_http::Request, limit: u64) -> Result<Vec<u8>, String> {
    let mut b = vec![];
    req.as_reader().take(limit + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
    if b.len() as u64 > limit {
        return Err("Request too large".into());
    }
    Ok(b)
}

/// A child process that never opens a console window of its own. On Windows a program without
/// a console (the Magic Mirror app) otherwise gets a new console window, taking the focus, for
/// every console program it starts (claude, ffmpeg). Does nothing on other systems. Output
/// that is piped or inherited still arrives.
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows' process creation flag CREATE_NO_WINDOW (winbase.h).
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// H.264 in yuv420p needs even sizes: an odd side gets one black pixel added (a no-op for even
/// sizes), so any output size makes a video. The PNG frames stay exact.
const EVEN_SIZE: [&str; 2] = ["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"];

fn has_ffmpeg() -> bool {
    quiet_command("ffmpeg").arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Stitch `dir/name_####.png` (from frame `first`) into `dir/name.mp4` with ffmpeg, when it's
/// installed. Returns the video's path.
pub fn stitch_frames(dir: &Path, name: &str, fps: f64, first: i32) -> Result<PathBuf, String> {
    if !has_ffmpeg() {
        return Err("ffmpeg isn't installed (or isn't on PATH)".into());
    }
    let video = dir.join(format!("{name}.mp4"));
    let ok = quiet_command("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", &fps.to_string(), "-start_number", &first.to_string(), "-i"])
        .arg(dir.join(format!("{name}_%04d.png")))
        .args(EVEN_SIZE)
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "veryfast"])
        .arg(&video)
        .status()
        .is_ok_and(|s| s.success());
    if ok { Ok(video) } else { Err("ffmpeg failed".into()) }
}

/// Make the job's video, if ffmpeg is installed.
fn stitch(queue: &Arc<Mutex<Queue>>, id: &str, log: &Log) {
    let (dir, name, fps, first, label) = {
        let q = queue.lock().unwrap();
        let Some(j) = q.jobs.iter().find(|j| j.id == id) else { return };
        let fps = j.settings.get("anim.fps").and_then(|v| v.as_f64()).filter(|&f| f > 0.0).unwrap_or(30.0);
        (j.dir.clone(), safe_name(&j.name), fps, j.first, j.name.clone())
    };
    if !has_ffmpeg() {
        log(format!("[prism] {label}: done (install ffmpeg to get an .mp4 automatically)"));
        return;
    }
    let video = format!("{name}.mp4");
    let ok = quiet_command("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", &fps.to_string(), "-start_number", &first.to_string(), "-i"])
        .arg(dir.join(format!("{name}_%04d.png")))
        .args(EVEN_SIZE)
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "veryfast"])
        .arg(dir.join(&video))
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        if let Some(j) = queue.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
            j.video = Some(video.clone());
        }
        log(format!("[prism] {label}: video saved to {}", dir.join(video).display()));
    } else {
        log(format!("[prism] {label}: ffmpeg failed"));
    }
}

/// The controller's log line for a worker it turns away (once per worker).
fn turned_away_line(q: &Queue, worker: &str, fit: Fit) -> String {
    let w = q.workers.iter().find(|w| w.id == worker);
    let name = w.map(|w| w.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(worker);
    let theirs = match (fit, w) {
        (Fit::Unknown, _) => "no version (an older prism, or a web app or Node worker)".to_string(),
        (_, Some(w)) => format!("prism {} (render {})", w.prism.as_deref().unwrap_or("?"), w.render.as_deref().unwrap_or("?")),
        _ => "?".into(),
    };
    let hint = if fit == Fit::Unknown { "; `prism coordinator --allow-unversioned` lets such workers render" } else { "; it needs the same build as the controller" };
    format!("[prism] worker {name} gets no frames: it has {theirs}, the controller has prism {} (render {}){hint}", q.prism, q.render)
}

fn handle(mut req: tiny_http::Request, queue: &Arc<Mutex<Queue>>, out: &Path, log: &Log) {
    let method = req.method().as_str().to_string();
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let worker_param = query.split('&').find_map(|kv| kv.strip_prefix("worker=")).unwrap_or("unknown").to_string();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if method == "OPTIONS" {
        return respond(req, 204, vec![], "text/plain");
    }
    if parts.first() != Some(&"api") {
        return respond(req, 200, b"Magic Prism coordinator (native) is running.".to_vec(), "text/plain");
    }
    let now = now_ms();
    match (method.as_str(), &parts[1..]) {
        ("GET", ["version"]) => {
            let q = queue.lock().unwrap();
            let v = json!({ "prism": q.prism, "render": q.render });
            drop(q);
            json_reply(req, 200, v)
        }
        ("GET", ["status"]) => {
            let s = queue.lock().unwrap().status(now);
            json_reply(req, 200, s)
        }
        ("POST", ["jobs"]) => {
            let spec: Value = match body(&mut req, 16 << 20).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())) {
                Ok(v) => v,
                Err(e) => return json_reply(req, 400, json!({ "error": e })),
            };
            let name = spec["name"].as_str().unwrap_or("job").to_string();
            let first = spec["firstFrame"].as_i64().unwrap_or(0) as i32;
            let last = spec["lastFrame"].as_i64().unwrap_or(0) as i32;
            if last < first {
                return json_reply(req, 400, json!({ "error": "lastFrame must be ≥ firstFrame" }));
            }
            let id = new_id();
            let dir = out.join(format!("{}-{id}", safe_name(&name)));
            let _ = std::fs::create_dir_all(&dir);
            let mut saved = spec.clone();
            saved["id"] = json!(id);
            let _ = std::fs::write(dir.join("job.json"), serde_json::to_string_pretty(&saved).unwrap_or_default());
            let job = Job {
                id: id.clone(),
                name: name.clone(),
                first,
                last,
                samples: spec["samples"].as_u64().unwrap_or(64).max(1) as u32,
                scale: spec["scale"].as_f64().filter(|&s| s > 0.0).unwrap_or(1.0),
                settings: spec.get("settings").cloned().unwrap_or(json!({})),
                has_hdr: spec["hasHdr"].as_bool().unwrap_or(false),
                status: "uploading",
                created: now,
                finished: None,
                frames: (first..=last).map(|f| (f, FrameState::Todo)).collect(),
                video: None,
                dir,
                scene: None,
                hdr: None,
            };
            log(format!("[prism] new job {name} ({id}): frames {first}-{last}, {} samples", job.samples));
            queue.lock().unwrap().jobs.push(job);
            json_reply(req, 201, json!({ "id": id }))
        }
        ("POST", ["work"]) => {
            let v: Value = body(&mut req, 64 << 10).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
            let Some(worker) = v["worker"].as_str() else { return json_reply(req, 400, json!({ "error": "worker id required" })) };
            let name = v["name"].as_str().unwrap_or("");
            let (ask, refusal) = {
                let mut q = queue.lock().unwrap();
                let ask = q.ask(worker, name, v["prism"].as_str(), v["render"].as_str(), now);
                let refusal = match &ask {
                    Ask::TurnedAway { fit, first } => {
                        let line = first.then(|| turned_away_line(&q, worker, *fit));
                        Some((q.turned_away_reply(*fit), line))
                    }
                    _ => None,
                };
                (ask, refusal)
            };
            if let Some((reply, line)) = refusal {
                if let Some(l) = line {
                    log(l);
                }
                return json_reply(req, TURNED_AWAY_STATUS, reply);
            }
            match ask {
                Ask::Work(w) => json_reply(req, 200, json!({ "jobId": w.job, "frame": w.frame, "samples": w.samples, "scale": w.scale })),
                _ => respond(req, 204, vec![], "text/plain"),
            }
        }
        (m, ["jobs", id, rest @ ..]) => {
            let id = id.to_string();
            let exists = queue.lock().unwrap().jobs.iter().any(|j| j.id == id);
            if !exists {
                return json_reply(req, 404, json!({ "error": "No such job" }));
            }
            match (m, rest) {
                ("GET", []) => {
                    let q = queue.lock().unwrap();
                    let j = q.jobs.iter().find(|j| j.id == id).unwrap();
                    let v = json!({
                        "id": j.id, "name": j.name, "firstFrame": j.first, "lastFrame": j.last, "samples": j.samples,
                        "scale": j.scale, "settings": j.settings, "hasHdr": j.has_hdr, "status": j.status, "created": j.created, "video": j.video,
                    });
                    drop(q);
                    json_reply(req, 200, v)
                }
                ("PUT", [what @ ("scene" | "hdr")]) => match body(&mut req, 512 << 20) {
                    Ok(b) => {
                        let mut q = queue.lock().unwrap();
                        let j = q.job(&id).unwrap();
                        let file = if *what == "scene" { "scene.vox" } else { "sky.hdr" };
                        let _ = std::fs::write(j.dir.join(file), &b);
                        if *what == "scene" {
                            j.scene = Some(Arc::new(b));
                        } else {
                            j.hdr = Some(Arc::new(b));
                        }
                        drop(q);
                        respond(req, 204, vec![], "text/plain")
                    }
                    Err(e) => json_reply(req, 413, json!({ "error": e })),
                },
                ("GET", [what @ ("scene" | "hdr")]) => {
                    let b = {
                        let mut q = queue.lock().unwrap();
                        let j = q.job(&id).unwrap();
                        if *what == "scene" { j.scene.clone() } else { j.hdr.clone() }
                    };
                    match b {
                        Some(b) => respond(req, 200, b.to_vec(), "application/octet-stream"),
                        None => json_reply(req, 404, json!({ "error": format!("No {what}") })),
                    }
                }
                ("POST", ["start"]) => {
                    let mut q = queue.lock().unwrap();
                    let j = q.job(&id).unwrap();
                    if j.scene.is_none() {
                        drop(q);
                        return json_reply(req, 400, json!({ "error": "Upload the scene first" }));
                    }
                    if j.has_hdr && j.hdr.is_none() {
                        drop(q);
                        return json_reply(req, 400, json!({ "error": "Upload the HDR first" }));
                    }
                    if j.status == "uploading" {
                        j.status = "active";
                    }
                    drop(q);
                    respond(req, 204, vec![], "text/plain")
                }
                ("POST", ["cancel"]) => {
                    let mut q = queue.lock().unwrap();
                    let j = q.job(&id).unwrap();
                    if j.status != "done" {
                        j.status = "cancelled";
                    }
                    drop(q);
                    respond(req, 204, vec![], "text/plain")
                }
                ("PUT", ["frames", n]) => {
                    let Ok(frame) = n.parse::<i32>() else { return json_reply(req, 400, json!({ "error": "bad frame" })) };
                    let png = match body(&mut req, 256 << 20) {
                        Ok(b) => b,
                        Err(e) => return json_reply(req, 413, json!({ "error": e })),
                    };
                    let (finished, line) = {
                        let mut q = queue.lock().unwrap();
                        let (dir, name) = {
                            let j = q.job(&id).unwrap();
                            (j.dir.clone(), j.name.clone())
                        };
                        let _ = std::fs::write(dir.join(format!("{}_{frame:04}.png", safe_name(&name))), &png);
                        let finished = q.complete(&id, frame, &worker_param, now);
                        let who = q.workers.iter().find(|w| w.id == worker_param).map(|w| w.name.clone()).unwrap_or(worker_param.clone());
                        let j = q.jobs.iter().find(|j| j.id == id).unwrap();
                        let done = j.frames.values().filter(|s| matches!(s, FrameState::Done { .. })).count();
                        (finished, format!("[prism] {name} frame {frame} from {who} ({done}/{})", j.frames.len()))
                    };
                    log(line);
                    respond(req, 204, vec![], "text/plain");
                    if finished {
                        stitch(queue, &id, log);
                    }
                }
                ("POST", ["frames", n, "fail"]) => {
                    if let Ok(frame) = n.parse::<i32>() {
                        queue.lock().unwrap().fail(&id, frame, &worker_param);
                    }
                    respond(req, 204, vec![], "text/plain")
                }
                ("GET", ["output", file]) => {
                    let dir = queue.lock().unwrap().job(&id).unwrap().dir.clone();
                    let f = dir.join(file.replace(['/', '\\'], ""));
                    match std::fs::read(&f) {
                        Ok(b) => {
                            let ct = if file.ends_with(".png") { "image/png" } else if file.ends_with(".mp4") { "video/mp4" } else { "application/octet-stream" };
                            respond(req, 200, b, ct)
                        }
                        Err(_) => json_reply(req, 404, json!({ "error": "Not found" })),
                    }
                }
                _ => json_reply(req, 404, json!({ "error": "Unknown endpoint" })),
            }
        }
        _ => json_reply(req, 404, json!({ "error": "Unknown endpoint" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(q: &mut Queue, first: i32, last: i32, created: u64) -> String {
        let id = new_id();
        q.jobs.push(Job {
            id: id.clone(),
            name: "t".into(),
            first,
            last,
            samples: 8,
            scale: 1.0,
            settings: json!({}),
            has_hdr: false,
            status: "active",
            created,
            finished: None,
            frames: (first..=last).map(|f| (f, FrameState::Todo)).collect(),
            video: None,
            dir: PathBuf::new(),
            scene: None,
            hdr: None,
        });
        id
    }

    /// Any output size makes a video: odd sides are padded to even for H.264 (skipped without
    /// ffmpeg).
    #[test]
    fn stitches_odd_sized_frames() {
        if !has_ffmpeg() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("prism-stitch-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..3u8 {
            let px: Vec<u8> = (0..17 * 9).flat_map(|i| [f * 80, (i % 255) as u8, 40, 255]).collect();
            std::fs::write(dir.join(format!("odd_{f:04}.png")), crate::renderer::encode_png(17, 9, &px).unwrap()).unwrap();
        }
        let video = stitch_frames(&dir, "odd", 30.0, 0).unwrap();
        assert!(std::fs::metadata(&video).unwrap().len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hands_out_frames_in_order_and_finishes() {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 3, 5, 0);
        let a = q.next_work("w1", "one", 0).unwrap();
        let b = q.next_work("w2", "two", 0).unwrap();
        assert_eq!((a.frame, b.frame), (3, 4));
        assert!(!q.complete(&id, 3, "w1", 10));
        q.fail(&id, 4, "w2");
        assert_eq!(q.next_work("w2", "two", 20).unwrap().frame, 4);
        assert_eq!(q.next_work("w1", "one", 20).unwrap().frame, 5);
        assert!(q.next_work("w3", "", 30).is_none());
        // An expired lease goes to someone else.
        assert_eq!(q.next_work("w3", "", 2000).unwrap().frame, 4);
        assert!(!q.complete(&id, 4, "w3", 2001));
        assert!(q.complete(&id, 5, "w1", 2002));
        assert_eq!(q.jobs[0].status, "done");
    }

    #[test]
    fn oldest_job_first() {
        let mut q = Queue::new(1000);
        let newer = job(&mut q, 0, 0, 50);
        let older = job(&mut q, 0, 0, 10);
        assert_eq!(q.next_work("w", "", 100).unwrap().job, older);
        assert_eq!(q.next_work("w", "", 100).unwrap().job, newer);
    }

    // The version check: only workers on the controller's build (render fingerprint) get frames.

    #[test]
    fn a_worker_on_the_same_build_gets_frames() {
        let mut q = Queue::new(1000);
        job(&mut q, 0, 1, 0);
        let r = q.render.clone();
        assert!(matches!(q.ask("a", "pc-a", Some("9.9.9"), Some(&r), 1), Ask::Work(Work { frame: 0, .. })));
        let st = q.status(1);
        assert_eq!(st["workers"][0]["version"], "same");
        assert_eq!(st["workers"][0]["prism"], "9.9.9");
        assert_eq!(st["workers"][0]["allowed"], true);
        assert_eq!(st["controller"]["render"], json!(r));
    }

    #[test]
    fn a_worker_on_another_build_gets_none_and_is_flagged() {
        let mut q = Queue::new(1000);
        job(&mut q, 0, 1, 0);
        assert!(matches!(q.ask("b", "pc-b", Some("0.0.1"), Some("000000000000"), 1), Ask::TurnedAway { fit: Fit::Different, first: true }));
        // Logged once, not on every poll.
        assert!(matches!(q.ask("b", "pc-b", Some("0.0.1"), Some("000000000000"), 2), Ask::TurnedAway { first: false, .. }));
        assert!(q.jobs[0].frames.values().all(|f| *f == FrameState::Todo));
        let st = q.status(2);
        let w = &st["workers"][0];
        assert_eq!((w["name"].as_str(), w["version"].as_str(), w["prism"].as_str(), w["allowed"].as_bool()), (Some("pc-b"), Some("different"), Some("0.0.1"), Some(false)));
        let reply = q.turned_away_reply(Fit::Different);
        assert_eq!(reply["outOfDate"], true);
        assert_eq!(reply["render"], json!(q.render));
        // Once on the right build (its new process asks again), it renders.
        let r = q.render.clone();
        assert!(matches!(q.ask("b", "pc-b", Some("0.2.0"), Some(&r), 3), Ask::Work(_)));
    }

    #[test]
    fn unversioned_workers_get_frames_only_when_allowed() {
        let mut q = Queue::new(1000);
        job(&mut q, 0, 1, 0);
        assert!(matches!(q.ask("old", "old-pc", None, None, 1), Ask::TurnedAway { fit: Fit::Unknown, first: true }));
        assert_eq!(q.status(1)["workers"][0]["version"], "unknown");
        assert_eq!(q.status(1)["workers"][0]["prism"], Value::Null);
        q.allow_unversioned = true;
        assert!(matches!(q.ask("old", "old-pc", None, None, 2), Ask::Work(Work { frame: 0, .. })));
        assert_eq!(q.status(2)["workers"][0]["allowed"], true);
        // Allowing unversioned workers doesn't let a different build in.
        assert!(matches!(q.ask("x", "x", Some("0.0.1"), Some("abc"), 3), Ask::TurnedAway { fit: Fit::Different, .. }));
    }

    /// The reply to a turned-away worker is a 2xx other than 200, so the worker code from before
    /// the check (`Ok(r) if r.status() == 200 => work, Ok(_) => none`; tools/worker.ts and the
    /// web app: `status === 200 ? work : null`) idles instead of failing; this build reads it as
    /// out of date.
    #[test]
    fn a_turned_away_reply_is_no_work_to_older_workers() {
        let s = TURNED_AWAY_STATUS;
        assert!((201..300).contains(&s));
        let q = Queue::new(1000);
        let body = q.turned_away_reply(Fit::Different);
        let old_worker_gets_work = s == 200;
        assert!(!old_worker_gets_work);
        assert!(body.get("jobId").is_none());
        assert!(matches!(crate::farm::read_reply(s, Some(body)), crate::farm::Reply::OutOfDate(c) if c.render == q.render));
        assert_eq!(crate::farm::read_reply(204, None), crate::farm::Reply::Nothing);
    }

    /// A real coordinator on localhost: /api/version, and /api/work for each kind of worker.
    #[test]
    fn http_version_check() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let out = std::env::temp_dir().join(format!("prism-version-{}", std::process::id()));
        let lines = Arc::new(Mutex::new(vec![]));
        let l = lines.clone();
        let c = Coordinator::start(port, out.clone(), 600, Arc::new(move |s| l.lock().unwrap().push(s))).unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let v: Value = ureq::get(&format!("{base}/api/version")).call().unwrap().into_json().unwrap();
        assert_eq!(v, json!({ "prism": crate::version::PRISM, "render": crate::version::render() }));
        // An old worker: no version. ureq gives Ok (not an error), with a status that isn't 200.
        let post = |body: Value| ureq::post(&format!("{base}/api/work")).send_json(body);
        let r = post(json!({ "worker": "w-old", "name": "old" })).unwrap();
        assert_eq!(r.status(), TURNED_AWAY_STATUS);
        let r = post(json!({ "worker": "w-old", "name": "old" })).unwrap();
        assert_eq!(r.status(), TURNED_AWAY_STATUS);
        // Another build.
        let r = post(json!({ "worker": "w-b", "name": "other", "prism": "0.0.1", "render": "000000000000" })).unwrap();
        let st = r.status();
        assert!(matches!(crate::farm::read_reply(st, r.into_json().ok()), crate::farm::Reply::OutOfDate(_)));
        // This build: nothing to do yet.
        let me = crate::version::build_id();
        let r = post(json!({ "worker": "w-a", "name": "same", "prism": me.prism, "render": me.render })).unwrap();
        assert_eq!(r.status(), 204);
        let status: Value = ureq::get(&format!("{base}/api/status")).call().unwrap().into_json().unwrap();
        let versions: Vec<&str> = status["workers"].as_array().unwrap().iter().map(|w| w["version"].as_str().unwrap()).collect();
        assert_eq!(versions, ["unknown", "different", "same"]);
        // One line per turned-away worker, however often it asks.
        let lines = lines.lock().unwrap();
        assert_eq!(lines.iter().filter(|l| l.contains("gets no frames")).count(), 2, "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("worker other gets no frames") && l.contains("prism 0.0.1")));
        c.stop();
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("claude metro fall.vox"), "claude_metro_fall");
        assert_eq!(safe_name("???"), "_");
    }

    // The four cases of test/farm.test.ts (the TypeScript FarmQueue), on this queue.

    /// A job still uploading its scene has frames but hands none out until it is active.
    #[test]
    fn only_hands_out_frames_once_a_job_has_started() {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 0, 3, 0);
        q.job(&id).unwrap().status = "uploading";
        assert!(q.next_work("a", "pc-a", 1).is_none());
        // Asking still registers the worker, with nothing to do.
        assert_eq!(q.workers.len(), 1);
        assert_eq!((q.workers[0].name.as_str(), q.workers[0].current.is_none()), ("pc-a", true));
        q.job(&id).unwrap().status = "active";
        let w = q.next_work("a", "pc-a", 2).unwrap();
        assert_eq!((w.frame, w.samples, w.job.as_str()), (0, 8, id.as_str()));
    }

    #[test]
    fn spreads_frames_across_workers_and_finishes_the_job() {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 0, 3, 0);
        let got: Vec<i32> = ["a", "b", "a", "b"].iter().map(|w| q.next_work(w, w, 10).unwrap().frame).collect();
        assert_eq!(got, [0, 1, 2, 3]);
        assert!(q.next_work("c", "c", 11).is_none());
        assert!(!q.complete(&id, 0, "a", 20));
        assert!(!q.complete(&id, 1, "b", 20));
        assert!(!q.complete(&id, 2, "a", 20));
        assert!(q.complete(&id, 3, "b", 20));
        assert_eq!(q.jobs[0].status, "done");
        assert_eq!(q.jobs[0].finished, Some(20));
        let st = q.status(20);
        let a = st["workers"].as_array().unwrap().iter().find(|w| w["id"] == "a").unwrap();
        assert_eq!(a["framesDone"], 2);
        assert_eq!(a["online"], true);
        assert_eq!((&st["jobs"][0]["done"], &st["jobs"][0]["total"], &st["jobs"][0]["avgFrameMs"]), (&json!(4), &json!(4), &json!(10)));
        // A frame reported twice doesn't finish the job again.
        assert!(!q.complete(&id, 3, "b", 30));
    }

    #[test]
    fn reassigns_a_frame_whose_lease_expired_and_requeues_failures() {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 0, 1, 0);
        assert_eq!(q.next_work("a", "a", 0).unwrap().frame, 0);
        assert_eq!(q.next_work("b", "b", 0).unwrap().frame, 1);
        assert!(q.next_work("c", "c", 500).is_none());
        assert_eq!(q.next_work("c", "c", 1500).unwrap().frame, 0); // a went quiet
        q.fail(&id, 1, "b");
        assert_eq!(q.next_work("d", "d", 1600).unwrap().frame, 1);
        // A failure reported by a worker that no longer holds the frame changes nothing.
        q.fail(&id, 1, "b");
        assert!(matches!(q.jobs[0].frames[&1], FrameState::Leased { ref worker, .. } if worker == "d"));
        // A late result from the original worker still counts.
        assert!(!q.complete(&id, 0, "a", 1700));
        assert!(q.complete(&id, 1, "d", 1700));
        assert_eq!(q.jobs[0].status, "done");
    }

    #[test]
    fn serves_the_oldest_job_first_and_skips_cancelled_ones() {
        let mut q = Queue::new(1000);
        let j1 = job(&mut q, 0, 0, 0);
        let j2 = job(&mut q, 0, 0, 1);
        assert_eq!(q.next_work("a", "a", 2).unwrap().job, j1);
        q.job(&j2).unwrap().status = "cancelled";
        assert!(q.next_work("b", "b", 3).is_none());
        // Finishing the last frame of a cancelled job doesn't mark it done.
        assert!(!q.complete(&j2, 0, "b", 4));
        assert_eq!(q.job(&j2).unwrap().status, "cancelled");
    }
}
