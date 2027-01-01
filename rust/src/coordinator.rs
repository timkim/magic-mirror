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
    /// For the stats (JobStats), all in the controller's clock, kept in memory only (a restarted
    /// controller starts with no jobs): when the first frame was handed out and the last one came
    /// back, when each worker got each frame it holds or held (frame, worker id), frames each
    /// worker lost (its lease ran out or it reported a failure), and the image size (from the
    /// first PNG).
    pub started: Option<u64>,
    pub last_done: Option<u64>,
    pub handed: BTreeMap<(i32, String), u64>,
    pub lost: BTreeMap<String, u32>,
    pub size: Option<(u32, u32)>,
}

impl Job {
    /// A job for frames `first..=last`, waiting for its scene.
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: String, name: String, first: i32, last: i32, samples: u32, scale: f64, settings: Value, has_hdr: bool, created: u64, dir: PathBuf) -> Job {
        Job {
            id,
            name,
            first,
            last,
            samples,
            scale,
            settings,
            has_hdr,
            status: "uploading",
            created,
            finished: None,
            frames: (first..=last).map(|f| (f, FrameState::Todo)).collect(),
            video: None,
            dir,
            scene: None,
            hdr: None,
            started: None,
            last_done: None,
            handed: BTreeMap::new(),
            lost: BTreeMap::new(),
            size: None,
        }
    }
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
                job.frames.iter().find(|(_, s)| matches!(s, FrameState::Leased { since, .. } if now.saturating_sub(*since) > lease)).map(|(f, _)| *f)
            });
            if let Some(f) = pick {
                // A lease that ran out: that worker's frame is handed out again.
                if let Some(FrameState::Leased { worker: gone, .. }) = job.frames.get(&f) {
                    *job.lost.entry(gone.clone()).or_default() += 1;
                }
                job.started.get_or_insert(now);
                job.handed.insert((f, worker.to_string()), now);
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
        // Timed from when this worker got the frame (a late result after its lease ran out
        // isn't timed from someone else's hand-out).
        let since = job.handed.remove(&(frame, worker.to_string())).unwrap_or(since);
        job.handed.retain(|(f, _), _| *f != frame);
        job.frames.insert(frame, FrameState::Done { worker: worker.into(), ms: now.saturating_sub(since) });
        job.last_done = Some(now);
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
                job.handed.remove(&(frame, worker.to_string()));
                *job.lost.entry(worker.to_string()).or_default() += 1;
            }
        }
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == worker) {
            w.current = None;
        }
    }

    /// Cancel a job that isn't done; true when it was cancelled now.
    pub fn cancel(&mut self, job_id: &str, now: u64) -> bool {
        let Some(job) = self.job(job_id) else { return false };
        if job.status == "done" || job.status == "cancelled" {
            return false;
        }
        job.status = "cancelled";
        job.finished = Some(now);
        true
    }

    /// How a job went (so far): see JobStats.
    pub fn job_stats(&self, job_id: &str, now: u64) -> Option<JobStats> {
        let j = self.jobs.iter().find(|j| j.id == job_id)?;
        let name_of = |id: &str| self.workers.iter().find(|w| w.id == id).map(|w| w.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(id).to_string();
        let mut per: BTreeMap<&str, WorkerStats> = BTreeMap::new();
        for s in j.frames.values() {
            if let FrameState::Done { worker, ms } = s {
                let w = per.entry(worker.as_str()).or_insert_with(|| WorkerStats { name: name_of(worker), ..Default::default() });
                w.frames += 1;
                w.ms += ms;
            }
        }
        for (worker, n) in &j.lost {
            per.entry(worker.as_str()).or_insert_with(|| WorkerStats { name: name_of(worker), ..Default::default() }).reissued += n;
        }
        let mut workers: Vec<WorkerStats> = per.into_values().collect();
        workers.sort_by(|a, b| b.frames.cmp(&a.frames).then(a.name.cmp(&b.name)));
        let done = workers.iter().map(|w| w.frames).sum();
        // Until the end: to the last frame back (done), the cancel, or now (still running).
        let end = match j.status {
            "done" => j.last_done.or(j.finished).unwrap_or(now),
            _ => j.finished.unwrap_or(now),
        };
        Some(JobStats {
            name: j.name.clone(),
            status: j.status,
            first: j.first,
            last: j.last,
            total: j.frames.len() as u32,
            done,
            size: j.size,
            samples: j.samples,
            wall_ms: j.started.map(|s| end.saturating_sub(s)),
            since_created_ms: end.saturating_sub(j.created),
            reissued: j.lost.values().sum(),
            workers,
        })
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
                    // How it went (JobStats): times in ms, null until the first frame is handed out.
                    "stats": self.job_stats(&j.id, now).map(|s| s.json()),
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

/// One computer's part in a job.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkerStats {
    pub name: String,
    pub frames: u32,
    /// Sum of its frames' times, each from hand-out to upload as the controller saw them (so
    /// workers that report nothing, older builds and the web app, are timed too). Includes
    /// fetching and loading the scene for its first frame, and the network.
    pub ms: u64,
    /// Frames it held that were handed out again: its lease ran out, or it reported a failure.
    pub reissued: u32,
}

impl WorkerStats {
    pub fn avg_ms(&self) -> Option<u64> {
        (self.frames > 0).then(|| self.ms / self.frames as u64)
    }
}

/// How a farm job went: logged when its last frame arrives (or it is cancelled), written to
/// `<name>_stats.txt` in its folder, and in /api/status for the farm panel.
#[derive(Clone, Debug, PartialEq)]
pub struct JobStats {
    pub name: String,
    pub status: &'static str,
    pub first: i32,
    pub last: i32,
    pub total: u32,
    pub done: u32,
    pub size: Option<(u32, u32)>,
    pub samples: u32,
    /// From the first frame handed out to the last one back (or the cancel, or now); None before
    /// any frame was handed out.
    pub wall_ms: Option<u64>,
    /// The same end, from when the job was sent.
    pub since_created_ms: u64,
    pub reissued: u32,
    /// Most frames first.
    pub workers: Vec<WorkerStats>,
}

/// `12.3s`, `2m 05s`, `1h 02m 03s`.
pub fn format_duration(ms: u64) -> String {
    if ms < 59_950 {
        return format!("{:.1}s", ms as f64 / 1000.0);
    }
    let s = (ms + 500) / 1000;
    if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60)
    }
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl JobStats {
    /// Wall time per frame for the farm as a whole (its throughput).
    pub fn per_frame_ms(&self) -> Option<u64> {
        self.wall_ms.filter(|_| self.done > 0).map(|w| w / self.done as u64)
    }

    /// Computers that rendered at least one frame.
    pub fn computers(&self) -> u32 {
        self.workers.iter().filter(|w| w.frames > 0).count() as u32
    }

    /// The farm panel's line: "30 frames in 4m 12s · 8.4s per frame · 2 computers".
    pub fn summary(&self) -> String {
        let frames = if self.status == "done" { plural(self.done, "frame", "frames") } else { format!("{} of {} frames", self.done, self.total) };
        let mut s = match self.wall_ms {
            Some(w) => format!("{frames} in {}", format_duration(w)),
            None => frames,
        };
        if let Some(p) = self.per_frame_ms() {
            s += &format!(" · {} per frame", format_duration(p));
        }
        s += &format!(" · {}", plural(self.computers(), "computer", "computers"));
        if self.reissued > 0 {
            s += &format!(" · {} re-issued", self.reissued);
        }
        s
    }

    /// The per-computer table, aligned for a monospace font, header first.
    pub fn table(&self) -> Vec<String> {
        let width = self.workers.iter().map(|w| w.name.chars().count()).max().unwrap_or(0).max(8);
        let mut out = vec![format!("{:<width$}  {:>6}  {:>5}  {:>11}  {:>9}  {:>9}", "computer", "frames", "share", "render time", "per frame", "re-issued")];
        for w in &self.workers {
            let share = if self.done > 0 { format!("{:.0}%", w.frames as f64 * 100.0 / self.done as f64) } else { "-".into() };
            let avg = w.avg_ms().map(format_duration).unwrap_or_else(|| "-".into());
            let total = if w.frames > 0 { format_duration(w.ms) } else { "-".into() };
            out.push(format!("{:<width$}  {:>6}  {:>5}  {:>11}  {:>9}  {:>9}", w.name, w.frames, share, total, avg, w.reissued));
        }
        out
    }

    /// The summary as log lines: the first starts with `[prism] name:`, the rest are indented
    /// two spaces (the farm panel shows those in a monospace font so the table lines up).
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![];
        let size = self.size.map(|(w, h)| format!("{w}×{h}, ")).unwrap_or_default();
        if self.status == "cancelled" {
            out.push(format!("[prism] {}: cancelled: {}", self.name, self.summary()));
            let who: Vec<String> = self.workers.iter().filter(|w| w.frames > 0).map(|w| format!("{} {}", w.name, w.frames)).collect();
            if !who.is_empty() {
                out.push(format!("  frames from {}", who.join(", ")));
            }
            return out;
        }
        out.push(format!("[prism] {}: {}: {}", self.name, if self.status == "done" { "finished" } else { "so far" }, self.summary()));
        out.push(format!("  frames {}-{}, {size}{} samples", self.first, self.last, self.samples));
        if let Some(w) = self.wall_ms {
            let mut t = format!("  {} from the first frame handed out to the last one back", format_duration(w));
            // The upload and any wait for a free worker before the first frame.
            if self.since_created_ms >= w + 1000 {
                t += &format!(" ({} since the job was sent)", format_duration(self.since_created_ms));
            }
            out.push(t);
        }
        out.extend(self.table().into_iter().map(|l| format!("  {l}")));
        if self.reissued > 0 {
            out.push(format!("  {} handed out again (a lease ran out or a render failed); render times count only the frames that came back", plural(self.reissued, "frame", "frames")));
        }
        out
    }

    /// For /api/status: times in ms.
    pub fn json(&self) -> Value {
        json!({
            "wallMs": self.wall_ms,
            "sinceCreatedMs": self.since_created_ms,
            "perFrameMs": self.per_frame_ms(),
            "size": self.size.map(|(w, h)| [w, h]),
            "samples": self.samples,
            "computers": self.computers(),
            "reissued": self.reissued,
            "workers": self.workers.iter().map(|w| json!({
                "name": w.name, "frames": w.frames, "renderMs": w.ms, "avgMs": w.avg_ms(),
                "share": if self.done > 0 { w.frames as f64 / self.done as f64 } else { 0.0 },
                "reissued": w.reissued,
            })).collect::<Vec<_>>(),
            "summary": self.summary(),
            "text": self.lines().join("\n"),
        })
    }
}

/// Log a finished or cancelled job's stats and write them to `<name>_stats.txt` in its folder.
fn report_stats(queue: &Arc<Mutex<Queue>>, id: &str, log: &Log) {
    let (stats, dir) = {
        let q = queue.lock().unwrap();
        let Some(j) = q.jobs.iter().find(|j| j.id == id) else { return };
        let Some(s) = q.job_stats(id, now_ms()) else { return };
        (s, j.dir.clone())
    };
    let lines = stats.lines();
    let file = dir.join(format!("{}_stats.txt", safe_name(&stats.name)));
    let _ = std::fs::write(&file, lines.join("\n") + "\n");
    for l in lines {
        log(l);
    }
    log(format!("  stats saved to {}", file.display()));
}

/// Width and height from a PNG's header.
fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    (b.len() >= 24 && b.starts_with(b"\x89PNG")).then(|| (u32::from_be_bytes(b[16..20].try_into().unwrap()), u32::from_be_bytes(b[20..24].try_into().unwrap())))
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
pub const EVEN_SIZE: &str = "pad=ceil(iw/2)*2:ceil(ih/2)*2";

/// What the video shows behind frames with a transparent background (H.264 has no transparency):
/// the scene's background colour, or black when it shows the sky. As ffmpeg writes a colour. None:
/// the frames aren't transparent.
pub fn video_background(s: &crate::settings::Snapshot) -> Option<String> {
    if !crate::settings::matte(s).alpha {
        return None;
    }
    let c = if s.string("bg.mode", "sky") == "color" { crate::settings::background_shown(s) } else { [0; 3] };
    Some(format!("0x{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
}

/// Lay a picture with a transparent background (RGBA rows, straight alpha) over the colour of
/// `video_background`, as ffmpeg does.
pub fn flatten(px: &mut [u8], s: &crate::settings::Snapshot) {
    let back = if s.string("bg.mode", "sky") == "color" { crate::settings::background_shown(s) } else { [0; 3] };
    for p in px.chunks_exact_mut(4) {
        for k in 0..3 {
            p[k] = ((p[k] as u32 * p[3] as u32 + back[k] as u32 * (255 - p[3] as u32) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
}

/// ffmpeg's filters that lay transparent frames over a colour.
pub fn over_colour(colour: &str) -> String {
    format!("format=rgba,split[frame][back];[back]drawbox=color={colour}@1:t=fill:replace=1[back];[back][frame]overlay=format=rgb")
}

/// The whole filter for a video of frames in front of `background` (see `video_background`).
fn video_filter(background: Option<&str>) -> String {
    background.map_or(EVEN_SIZE.to_string(), |c| format!("{},{EVEN_SIZE}", over_colour(c)))
}

/// Whether an `ffmpeg` on PATH runs. Magic Mirror doesn't ship one: it is the user's own install.
pub fn has_ffmpeg() -> bool {
    quiet_command("ffmpeg").arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The command that installs ffmpeg on Windows (winget comes with Windows 10 and 11).
pub const FFMPEG_INSTALL: &str = "winget install ffmpeg";

/// What to tell someone whose video was skipped: how to get ffmpeg. A running program keeps the
/// PATH it started with, hence the restart.
pub fn ffmpeg_missing() -> String {
    if cfg!(windows) {
        format!("ffmpeg isn't installed: run \"{FFMPEG_INSTALL}\" in PowerShell, then restart Magic Mirror")
    } else {
        "ffmpeg isn't installed (or isn't on PATH): install it with your package manager".to_string()
    }
}

/// Stitch `dir/name_####.png` (from frame `first`) into `dir/name.mp4` with ffmpeg, when it's
/// installed, over `background` when they are transparent (see `video_background`). Returns the
/// video's path.
pub fn stitch_frames(dir: &Path, name: &str, fps: f64, first: i32, background: Option<&str>) -> Result<PathBuf, String> {
    if !has_ffmpeg() {
        return Err(ffmpeg_missing());
    }
    let video = dir.join(format!("{name}.mp4"));
    let ok = quiet_command("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", &fps.to_string(), "-start_number", &first.to_string(), "-i"])
        .arg(dir.join(format!("{name}_%04d.png")))
        .args(["-vf", &video_filter(background)])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "veryfast"])
        .arg(&video)
        .status()
        .is_ok_and(|s| s.success());
    if ok { Ok(video) } else { Err("ffmpeg failed".into()) }
}

/// Make the job's video, if ffmpeg is installed.
fn stitch(queue: &Arc<Mutex<Queue>>, id: &str, log: &Log) {
    let (dir, name, fps, first, label, background) = {
        let q = queue.lock().unwrap();
        let Some(j) = q.jobs.iter().find(|j| j.id == id) else { return };
        let fps = j.settings.get("anim.fps").and_then(|v| v.as_f64()).filter(|&f| f > 0.0).unwrap_or(30.0);
        let settings = crate::settings::Snapshot(j.settings.as_object().cloned().unwrap_or_default());
        (j.dir.clone(), safe_name(&j.name), fps, j.first, j.name.clone(), video_background(&settings))
    };
    if !has_ffmpeg() {
        log(format!("[prism] {label}: done, frames only (no video: {})", ffmpeg_missing()));
        return;
    }
    let video = format!("{name}.mp4");
    let ok = quiet_command("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", &fps.to_string(), "-start_number", &first.to_string(), "-i"])
        .arg(dir.join(format!("{name}_%04d.png")))
        .args(["-vf", &video_filter(background.as_deref())])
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

/// Save what a worker sent as `<job's name><end>` in the job's folder.
fn save_beside(mut req: tiny_http::Request, queue: &Arc<Mutex<Queue>>, id: &str, end: &str) {
    let b = match body(&mut req, 256 << 20) {
        Ok(b) => b,
        Err(e) => return json_reply(req, 413, json!({ "error": e })),
    };
    let to = queue.lock().unwrap().job(id).map(|j| j.dir.join(format!("{}{end}", safe_name(&j.name))));
    match to.map(|p| std::fs::write(&p, b).map_err(|e| format!("{}: {e}", p.display()))) {
        Some(Ok(())) => respond(req, 204, vec![], "text/plain"),
        Some(Err(e)) => json_reply(req, 500, json!({ "error": e })),
        None => json_reply(req, 404, json!({ "error": "No such job" })),
    }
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
            let samples = spec["samples"].as_u64().unwrap_or(64).max(1) as u32;
            let scale = spec["scale"].as_f64().filter(|&s| s > 0.0).unwrap_or(1.0);
            let settings = spec.get("settings").cloned().unwrap_or(json!({}));
            let job = Job::new(id.clone(), name.clone(), first, last, samples, scale, settings, spec["hasHdr"].as_bool().unwrap_or(false), now, dir);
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
                        // Kept in memory for the workers only: the job's folder holds the frames
                        // and their stats, not copies of the scene and sky.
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
                    let cancelled = queue.lock().unwrap().cancel(&id, now);
                    respond(req, 204, vec![], "text/plain");
                    if cancelled {
                        report_stats(queue, &id, log);
                    }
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
                            if j.size.is_none() {
                                j.size = png_size(&png);
                            }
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
                        report_stats(queue, &id, log);
                        stitch(queue, &id, log);
                    }
                }
                // A frame's render passes, beside it, and what they mean, once for the job.
                ("PUT", ["frames", n, pass]) if crate::settings::PASSES.contains(pass) => {
                    let Ok(frame) = n.parse::<i32>() else { return json_reply(req, 400, json!({ "error": "bad frame" })) };
                    let name = format!("_{frame:04}.{pass}.png");
                    save_beside(req, queue, &id, &name)
                }
                ("PUT", ["passes"]) => save_beside(req, queue, &id, ".passes.json"),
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
        let mut j = Job::new(id.clone(), "t".into(), first, last, 8, 1.0, json!({}), false, created, PathBuf::new());
        j.status = "active";
        q.jobs.push(j);
        id
    }

    /// The message for a skipped video says how to get ffmpeg.
    #[test]
    fn missing_ffmpeg_message_says_how_to_install() {
        let m = ffmpeg_missing();
        assert!(m.starts_with("ffmpeg isn't installed"));
        assert_eq!(m.contains(FFMPEG_INSTALL), cfg!(windows));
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
        let video = stitch_frames(&dir, "odd", 30.0, 0, None).unwrap();
        assert!(std::fs::metadata(&video).unwrap().len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Transparent frames become a video over the background colour, or over black.
    #[test]
    fn transparent_frames_get_a_background_in_the_video() {
        let settings = |pairs: Value| crate::settings::Snapshot(pairs.as_object().unwrap().clone());
        assert_eq!(video_background(&settings(json!({}))), None);
        assert_eq!(video_background(&settings(json!({ "out.alpha": true }))).as_deref(), Some("0x000000"));
        let s = settings(json!({ "out.alpha": true, "bg.mode": "color", "bg.color": [0.0, 0.2, 0.9], "post.tonemap": "none" }));
        let back = crate::settings::background_shown(&s);
        assert_eq!(back, [0, 123, 243]);
        // Half red, clear and solid green, side by side.
        let row = |c: [u8; 4]| std::iter::repeat_n(c, 16).flatten();
        let px: Vec<u8> = (0..16).flat_map(|_| row([255, 0, 0, 128]).chain(row([255, 255, 255, 0])).chain(row([0, 255, 0, 255]))).collect();
        let mut flat = px.clone();
        flatten(&mut flat, &s);
        assert_eq!(([&flat[..4], &flat[64..68], &flat[128..132]]), [&[128, 61, 121, 255], &[0, 123, 243, 255], &[0, 255, 0, 255]]);
        if !has_ffmpeg() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("prism-stitch-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..2 {
            std::fs::write(dir.join(format!("a_{f:04}.png")), crate::renderer::encode_png(48, 16, &px).unwrap()).unwrap();
        }
        let video = stitch_frames(&dir, "a", 30.0, 0, video_background(&s).as_deref()).unwrap();
        let raw = quiet_command("ffmpeg").args(["-loglevel", "error", "-i"]).arg(&video).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout;
        assert_eq!(raw.len(), 48 * 16 * 3);
        for (x, want) in [(8, &flat[..3]), (24, &flat[64..67]), (40, &flat[128..131])] {
            let got = &raw[(8 * 48 + x) * 3..][..3];
            assert!((0..3).all(|k| got[k].abs_diff(want[k]) < 8), "at {x}: {got:?}, not {want:?}");
        }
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

    /// Two workers on a fake clock: frames, times, shares, a failed frame and a lease that ran out.
    fn two_worker_job() -> (Queue, String) {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 0, 3, 0);
        q.jobs[0].name = "city".into();
        q.jobs[0].size = Some((540, 960));
        assert_eq!(q.next_work("a", "pc-a", 5100).unwrap().frame, 0);
        assert_eq!(q.next_work("b", "pc-b", 5100).unwrap().frame, 1);
        assert!(!q.complete(&id, 0, "a", 5600)); // a: 0.5s
        assert_eq!(q.next_work("a", "pc-a", 5600).unwrap().frame, 2);
        q.fail(&id, 1, "b"); // b loses frame 1
        assert_eq!(q.next_work("b", "pc-b", 5700).unwrap().frame, 1);
        assert!(!q.complete(&id, 1, "b", 6500)); // b: 0.8s from its second hand-out
        assert_eq!(q.next_work("b", "pc-b", 6500).unwrap().frame, 3);
        assert!(!q.complete(&id, 3, "b", 6800)); // b: 0.3s
        // a went quiet on frame 2: its lease runs out and b gets it.
        assert_eq!(q.next_work("b", "pc-b", 6800).unwrap().frame, 2);
        assert!(q.complete(&id, 2, "b", 7100)); // b: 0.3s, the last frame
        // a's late upload doesn't count again.
        assert!(!q.complete(&id, 2, "a", 7200));
        (q, id)
    }

    #[test]
    fn job_stats_per_worker() {
        let (q, id) = two_worker_job();
        let s = q.job_stats(&id, 99_999).unwrap();
        assert_eq!((s.status, s.done, s.total, s.reissued, s.computers()), ("done", 4, 4, 2, 2));
        // From the first hand-out (5.1s) to the last frame back (7.1s), whatever `now` is.
        assert_eq!((s.wall_ms, s.since_created_ms, s.per_frame_ms()), (Some(2000), 7100, Some(500)));
        let b = WorkerStats { name: "pc-b".into(), frames: 3, ms: 1400, reissued: 1 };
        let a = WorkerStats { name: "pc-a".into(), frames: 1, ms: 500, reissued: 1 };
        assert_eq!(s.workers, [b.clone(), a]);
        assert_eq!(b.avg_ms(), Some(466));
        assert_eq!(s.summary(), "4 frames in 2.0s · 0.5s per frame · 2 computers · 2 re-issued");
        assert_eq!(
            s.lines(),
            [
                "[prism] city: finished: 4 frames in 2.0s · 0.5s per frame · 2 computers · 2 re-issued",
                "  frames 0-3, 540×960, 8 samples",
                "  2.0s from the first frame handed out to the last one back (7.1s since the job was sent)",
                "  computer  frames  share  render time  per frame  re-issued",
                "  pc-b           3    75%         1.4s       0.5s          1",
                "  pc-a           1    25%         0.5s       0.5s          1",
                "  2 frames handed out again (a lease ran out or a render failed); render times count only the frames that came back",
            ]
        );
        // The same in the status JSON.
        let st = q.status(99_999);
        let j = &st["jobs"][0]["stats"];
        assert_eq!((&j["wallMs"], &j["perFrameMs"], &j["computers"], &j["reissued"], &j["size"]), (&json!(2000), &json!(500), &json!(2), &json!(2), &json!([540, 960])));
        assert_eq!(j["workers"][0], json!({ "name": "pc-b", "frames": 3, "renderMs": 1400, "avgMs": 466, "share": 0.75, "reissued": 1 }));
        assert_eq!(j["summary"], "4 frames in 2.0s · 0.5s per frame · 2 computers · 2 re-issued");
        assert!(j["text"].as_str().unwrap().contains("pc-a           1    25%"));
        // The per-frame average is the controller's measure too.
        assert_eq!(st["jobs"][0]["avgFrameMs"], json!(475));
    }

    #[test]
    fn job_stats_while_running_and_cancelled() {
        let mut q = Queue::new(1000);
        let id = job(&mut q, 0, 9, 0);
        assert_eq!(q.job_stats(&id, 50).unwrap().wall_ms, None);
        assert_eq!(q.status(50)["jobs"][0]["stats"]["summary"], "0 of 10 frames · 0 computers");
        q.next_work("a", "pc-a", 1000);
        q.next_work("b", "", 1000);
        q.complete(&id, 0, "a", 4000);
        q.complete(&id, 1, "b", 5000);
        q.next_work("a", "pc-a", 5000);
        // Still running: timed to now.
        assert_eq!(q.job_stats(&id, 9000).unwrap().wall_ms, Some(8000));
        assert!(q.cancel(&id, 11_000));
        assert!(!q.cancel(&id, 12_000));
        let s = q.job_stats(&id, 60_000).unwrap();
        assert_eq!(s.wall_ms, Some(10_000));
        // A worker without a name is shown by its id.
        assert_eq!(s.lines(), ["[prism] t: cancelled: 2 of 10 frames in 10.0s · 5.0s per frame · 2 computers", "  frames from b 1, pc-a 1"]);
        // A done job can't be cancelled.
        let (mut q, id) = two_worker_job();
        assert!(!q.cancel(&id, 10_000));
    }

    #[test]
    fn durations() {
        let d = format_duration;
        assert_eq!([d(0), d(12_345), d(59_949), d(59_950), d(125_000), d(3_599_499), d(3_723_000), d(36_000_000)], ["0.0s", "12.3s", "59.9s", "1m 00s", "2m 05s", "59m 59s", "1h 02m 03s", "10h 00m 00s"]);
    }

    /// A real coordinator on localhost: a two-frame job from one worker logs its stats, writes
    /// them next to the frames and shows them in /api/status; a cancelled job logs a short line.
    #[test]
    fn http_job_stats() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let out = std::env::temp_dir().join(format!("prism-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let lines = Arc::new(Mutex::new(vec![]));
        let l = lines.clone();
        let c = Coordinator::start(port, out.clone(), 600, Arc::new(move |s| l.lock().unwrap().push(s))).unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let me = crate::version::build_id();
        let send = |name: &str| -> String {
            let made: Value = ureq::post(&format!("{base}/api/jobs")).send_json(json!({ "name": name, "firstFrame": 0, "lastFrame": 1, "samples": 4 })).unwrap().into_json().unwrap();
            let id = made["id"].as_str().unwrap().to_string();
            ureq::put(&format!("{base}/api/jobs/{id}/scene")).send_bytes(b"vox").unwrap();
            ureq::post(&format!("{base}/api/jobs/{id}/start")).call().unwrap();
            id
        };
        let id = send("tiny scene.vox");
        let png = crate::renderer::encode_png(3, 2, &[200u8; 3 * 2 * 4]).unwrap();
        for f in 0..2 {
            let w: Value = ureq::post(&format!("{base}/api/work")).send_json(json!({ "worker": "w1", "name": "pc-one", "prism": me.prism, "render": me.render })).unwrap().into_json().unwrap();
            assert_eq!((w["jobId"].as_str(), w["frame"].as_i64()), (Some(id.as_str()), Some(f)));
            ureq::put(&format!("{base}/api/jobs/{id}/frames/{f}?worker=w1")).send_bytes(&png).unwrap();
        }
        let status: Value = ureq::get(&format!("{base}/api/status")).call().unwrap().into_json().unwrap();
        let stats = &status["jobs"][0]["stats"];
        assert!(stats["summary"].as_str().unwrap().starts_with("2 frames in "), "{stats}");
        assert_eq!((&stats["size"], &stats["computers"], &stats["workers"][0]["name"], &stats["workers"][0]["frames"]), (&json!([3, 2]), &json!(1), &json!("pc-one"), &json!(2)));
        // The stats are logged and saved before the video is made.
        let file = c.queue.lock().unwrap().jobs[0].dir.join("tiny_scene_stats.txt");
        let t0 = std::time::Instant::now();
        while !lines.lock().unwrap().iter().any(|l| l.contains("stats saved")) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let text = std::fs::read_to_string(&file).unwrap();
        // The job's folder has the frames and the stats, not the uploaded scene.
        let mut files: Vec<String> = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        assert!(files.iter().all(|f| !f.ends_with(".vox") && !f.ends_with(".hdr")), "{files:?}");
        assert!(files.contains(&"tiny_scene_0000.png".to_string()), "{files:?}");
        assert!(text.starts_with("[prism] tiny scene.vox: finished: 2 frames in ") && text.contains("  frames 0-1, 3×2, 4 samples\n") && text.contains("  pc-one         2   100%"), "{text}");
        {
            let lines = lines.lock().unwrap();
            let i = lines.iter().position(|l| l.starts_with("[prism] tiny scene.vox: finished:")).unwrap();
            assert_eq!(lines[i..i + text.lines().count()].join("\n") + "\n", text);
            println!("{}", lines.join("\n"));
        }
        // Cancelled after nothing was rendered: a short line, and a file too.
        let id2 = send("other");
        ureq::post(&format!("{base}/api/jobs/{id2}/cancel")).call().unwrap();
        ureq::post(&format!("{base}/api/jobs/{id2}/cancel")).call().unwrap();
        let t0 = std::time::Instant::now();
        while !lines.lock().unwrap().iter().any(|l| l.contains("other_stats.txt")) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(lines.lock().unwrap().iter().filter(|l| l.as_str() == "[prism] other: cancelled: 0 of 2 frames · 0 computers").count(), 1);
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
