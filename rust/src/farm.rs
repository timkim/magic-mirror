//! Magic Prism render farm client: the same protocol as tools/worker.ts, but the GPU and the scene stay
//! loaded between frames, so only the first frame of a job pays for loading.

use crate::renderer::Renderer;
use crate::settings::Snapshot;
use crate::Session;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn read_all(r: ureq::Response) -> Result<Vec<u8>, String> {
    let mut buf = vec![];
    r.into_reader().take(1 << 30).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

pub fn host_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "rust-worker".into())
}

/// `prism <url> [--name NAME] [--once]`: work for the farm until stopped.
pub fn run(base: &str, args: &[String]) -> Result<(), String> {
    let once = args.iter().any(|a| a == "--once");
    let name = args.iter().position(|a| a == "--name").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(host_name);
    work(base, &name, once, &AtomicBool::new(false), &|line| println!("{line}"))
}

/// The controller's build, while this PC is on a different one and so isn't rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutOfSync {
    pub prism: String,
    pub render: String,
}

/// How often a worker on a different build than the controller checks again.
const RECHECK_SECS: u64 = 30;

/// What the controller's `GET /api/version` said.
#[derive(Debug, PartialEq)]
enum VersionCheck {
    Same(String),
    Different(OutOfSync),
    /// A controller from before the version check (404): it can't say.
    OldController,
    Unreachable(String),
}

fn check_version(agent: &ureq::Agent, base: &str) -> VersionCheck {
    match agent.get(&format!("{base}/api/version")).call() {
        Ok(r) => match r.into_json::<Value>() {
            Ok(v) => {
                let prism = v["prism"].as_str().unwrap_or("?").to_string();
                let render = v["render"].as_str().unwrap_or("").to_string();
                if render == crate::version::render() {
                    VersionCheck::Same(prism)
                } else {
                    VersionCheck::Different(OutOfSync { prism, render })
                }
            }
            Err(e) => VersionCheck::Unreachable(e.to_string()),
        },
        Err(ureq::Error::Status(404, _)) => VersionCheck::OldController,
        Err(e) => VersionCheck::Unreachable(e.to_string()),
    }
}

/// The worker's line for being on a different build than the controller.
pub fn out_of_sync_line(name: &str, c: &OutOfSync) -> String {
    format!(
        "[worker {name}] this PC has prism {} (render {}), the controller has prism {} (render {}): this PC needs the same build as the controller. Not rendering; checking again every {RECHECK_SECS} s",
        crate::version::PRISM,
        crate::version::render(),
        c.prism,
        c.render
    )
}

/// What a reply to `POST /api/work` means.
#[derive(Debug, PartialEq)]
pub enum Reply {
    Work(Value),
    Nothing,
    /// The controller turned this worker away: it's on another build (the controller's is given).
    OutOfDate(OutOfSync),
}

/// Read a reply to `POST /api/work`: 200 is a frame; any other success is nothing to do, except
/// a body saying this worker is out of date (coordinator.rs TURNED_AWAY_STATUS).
pub fn read_reply(status: u16, body: Option<Value>) -> Reply {
    match (status, body) {
        (200, Some(v)) => Reply::Work(v),
        (_, Some(v)) if v["outOfDate"].as_bool() == Some(true) => {
            Reply::OutOfDate(OutOfSync { prism: v["prism"].as_str().unwrap_or("?").into(), render: v["render"].as_str().unwrap_or("").into() })
        }
        _ => Reply::Nothing,
    }
}

/// Wait until the controller runs the same build as this PC (or can't say: an older controller).
/// Ok(false) when asked to stop; an error with `once`, or when the version check can't be read.
fn wait_for_sync(agent: &ureq::Agent, base: &str, name: &str, once: bool, stop: &AtomicBool, log: &dyn Fn(String), sync: &Mutex<Option<OutOfSync>>) -> Result<bool, String> {
    let mut told: Option<OutOfSync> = None;
    let mut unreachable_told = false;
    while !stop.load(Ordering::Relaxed) {
        match check_version(agent, base) {
            VersionCheck::Same(prism) => {
                *sync.lock().unwrap() = None;
                log(format!("[worker {name}] in sync with the controller (prism {prism})"));
                return Ok(true);
            }
            VersionCheck::OldController => {
                *sync.lock().unwrap() = None;
                log(format!("[worker {name}] the controller is an older build and can't check versions; carrying on"));
                return Ok(true);
            }
            VersionCheck::Different(c) => {
                if once {
                    return Err(format!("this PC has prism {} (render {}) but the controller has prism {} (render {}); run the same build on both", crate::version::PRISM, crate::version::render(), c.prism, c.render));
                }
                if told.as_ref() != Some(&c) {
                    log(out_of_sync_line(name, &c));
                    told = Some(c.clone());
                }
                *sync.lock().unwrap() = Some(c);
                nap(stop, RECHECK_SECS);
            }
            VersionCheck::Unreachable(e) => {
                if once {
                    return Err(format!("can't reach the coordinator at {base}: {e}"));
                }
                if !unreachable_told {
                    log(format!("[worker {name}] can't reach coordinator ({e}); retrying"));
                    unreachable_told = true;
                }
                nap(stop, 5);
            }
        }
    }
    Ok(false)
}

/// Take frames from the coordinator at `base` until `stop` is set (or, with `once`, until
/// there's nothing left to do). Progress lines go to `log`.
pub fn work(base: &str, name: &str, once: bool, stop: &AtomicBool, log: &dyn Fn(String)) -> Result<(), String> {
    work_with(base, name, once, stop, log, &Mutex::new(None))
}

/// `work`, also keeping `sync` set to the controller's build while this PC is on a different
/// one (and so not rendering), for the app's farm panel.
pub fn work_with(base: &str, name: &str, once: bool, stop: &AtomicBool, log: &dyn Fn(String), sync: &Mutex<Option<OutOfSync>>) -> Result<(), String> {
    let base = base.trim_end_matches('/');
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let id = format!("rust-{:x}-{}", nanos, std::process::id());
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(600)).build();
    let me = crate::version::build_id();

    // Check the controller runs the same build before loading the GPU.
    if !wait_for_sync(&agent, base, name, once, stop, log, sync)? {
        log(format!("[worker {name}] stopped"));
        return Ok(());
    }
    let mut renderer = Some(Renderer::new()?);
    log(format!("[worker {name}] GPU: {}; connected to {base}", renderer.as_ref().unwrap().adapter_name));
    let mut session: Option<(String, Session)> = None;

    while !stop.load(Ordering::Relaxed) {
        let ask = json!({ "worker": id, "name": name, "prism": me.prism, "render": me.render });
        let reply = match agent.post(&format!("{base}/api/work")).send_json(ask) {
            Ok(r) => {
                let status = r.status();
                let body = match status {
                    200 => Some(r.into_json::<Value>().map_err(|e| e.to_string())?),
                    _ => r.into_json::<Value>().ok(),
                };
                read_reply(status, body)
            }
            Err(e) => {
                log(format!("[worker {name}] can't reach coordinator ({e}); retrying"));
                nap(stop, 5);
                continue;
            }
        };
        let work = match reply {
            Reply::Work(w) => w,
            Reply::Nothing => {
                if once {
                    return Ok(());
                }
                nap(stop, 2);
                continue;
            }
            Reply::OutOfDate(c) => {
                // The controller was restarted on another build: wait for the same one again
                // (wait_for_sync says so in the log). The loaded job is dropped.
                *sync.lock().unwrap() = Some(c);
                if let Some((_, s)) = session.take() {
                    renderer = Some(s.renderer);
                }
                if !wait_for_sync(&agent, base, name, once, stop, log, sync)? {
                    break;
                }
                nap(stop, 2);
                continue;
            }
        };
        let job_id = work["jobId"].as_str().unwrap_or_default().to_string();
        let frame = work["frame"].as_i64().unwrap_or(0) as i32;
        let samples = work["samples"].as_u64().unwrap_or(64) as u32;
        let scale = work["scale"].as_f64().unwrap_or(1.0);

        let result = (|| -> Result<(), String> {
            if session.as_ref().map(|(j, _)| j != &job_id).unwrap_or(true) {
                let t = Instant::now();
                let job: Value = agent.get(&format!("{base}/api/jobs/{job_id}")).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
                let scene = read_all(agent.get(&format!("{base}/api/jobs/{job_id}/scene")).call().map_err(|e| e.to_string())?)?;
                let hdr = if job["hasHdr"].as_bool().unwrap_or(false) {
                    Some(read_all(agent.get(&format!("{base}/api/jobs/{job_id}/hdr")).call().map_err(|e| e.to_string())?)?)
                } else {
                    None
                };
                let mut snap = Snapshot(job["settings"].as_object().cloned().unwrap_or_default());
                snap.set("out.previewScale", json!(scale));
                // Reuse the GPU device from the previous job.
                let r = match session.take() {
                    Some((_, s)) => s.renderer,
                    None => renderer.take().ok_or("GPU renderer unavailable")?,
                };
                let mut s = Session::new(r, &scene, snap, hdr.as_deref(), frame)?;
                let ends = |k: &str| job[k].as_i64().map_or(frame, |v| v as i32);
                s.set_job(ends("firstFrame"), ends("lastFrame"));
                log(format!(
                    "[worker {name}] job {}: {}×{}, {} voxels, loaded in {:.1}s",
                    job["name"].as_str().unwrap_or("?"), s.renderer.width, s.renderer.height, s.baker.grid.voxel_count, t.elapsed().as_secs_f64()
                ));
                session = Some((job_id.clone(), s));
            }
            let (_, s) = session.as_mut().unwrap();
            let t = Instant::now();
            // Lights can be animated, so they are set again for each frame (render_frame_with).
            let png = s.render_frame_with(frame, samples, &mut |_| true)?.ok_or("render stopped")?;
            // The render passes first: the frame itself says it is done.
            let doc = if s.passes.is_empty() { None } else { s.passes_doc() };
            let beside = s.passes.iter().map(|(pass, png)| (format!("frames/{frame}/{pass}"), "image/png", png.as_slice()));
            for (at, kind, body) in beside.chain(doc.iter().map(|d| ("passes".to_string(), "application/json", d.as_bytes()))) {
                agent
                    .put(&format!("{base}/api/jobs/{job_id}/{at}?worker={id}"))
                    .set("Content-Type", kind)
                    .send_bytes(body)
                    .map_err(|e| format!("upload of the render passes failed: {e}"))?;
            }
            let r = agent
                .put(&format!("{base}/api/jobs/{job_id}/frames/{frame}?worker={id}"))
                .set("Content-Type", "image/png")
                .send_bytes(&png)
                .map_err(|e| format!("upload failed: {e}"))?;
            if r.status() >= 300 {
                return Err(format!("upload failed: HTTP {}", r.status()));
            }
            log(format!("[worker {name}] frame {frame} in {:.2}s", t.elapsed().as_secs_f64()));
            Ok(())
        })();

        if let Err(e) = result {
            log(format!("[worker {name}] frame {frame} failed: {e}"));
            let _ = agent.post(&format!("{base}/api/jobs/{job_id}/frames/{frame}/fail?worker={id}")).call();
            // Keep the GPU device but drop the job so it's reloaded next time.
            if let Some((_, s)) = session.take() {
                renderer = Some(s.renderer);
            }
            if renderer.is_none() {
                renderer = Some(Renderer::new()?);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    log(format!("[worker {name}] stopped"));
    Ok(())
}

/// Sleep for `secs`, waking early when asked to stop.
fn nap(stop: &AtomicBool, secs: u64) {
    for _ in 0..secs * 10 {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
