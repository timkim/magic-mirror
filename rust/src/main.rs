//! Magic Prism: the native renderer and render farm worker behind Magic Mirror.
//!
//!   prism http://192.168.1.20:8080 [--name office-pc] [--once]
//!       Join a render farm: take frames from the coordinator, render, send PNGs back.
//!
//!   prism coordinator [--port 8080] [--out farm-output] [--lease 600] [--allow-unversioned]
//!       Run the farm: hand frames to workers, save their PNGs, stitch a video (with ffmpeg).
//!       Only workers on the same build (same render fingerprint) get frames; with
//!       --allow-unversioned, workers that don't say their version (older ones, web app) do too.
//!
//!   prism render scene.vox out.png [--settings snapshot.json] [--frame N | --frames A-B]
//!             [--samples N] [--hdr sky.hdr] [--set key=value ...] [--passes depth,normal,...]
//!             [--lut grade.cube] [--dump-settings out.json]
//!       Render frames locally. Without --settings the file's own render settings and camera
//!       are used; `snapshot.json` is the app's settings (Magic Prism farm panel → "Save
//!       settings") or a file written by --dump-settings. With --frames, `####` in the output
//!       name becomes the frame number. --set takes any setting by name (cam.yaw=-90,
//!       cam.target=-4,1,20, out.resolution=540x960, dn.enabled=false; cam.slot=3 loads the
//!       file's camera slot 3, cam.slot=auto frames the whole scene); an unknown name is an error.
//!       --passes saves depth, normal, albedo, material and object pictures beside out.png, as
//!       out.depth.png and so on (or `--passes none`), and what they mean in out.passes.json;
//!       --set out.alpha=true leaves the background transparent. --lut grades the colours with a
//!       3D .cube table. pixel.palette takes scene, pico-8, resurrect-64, sweetie-16 or mulfok32.
//!
//!   prism inspect scene.vox
//!       Print what's in a .vox file: models, layers, materials, render settings, cameras, bounds.
//!
//!   prism scenes <dir>
//!       Write the generated test scenes (<dir>/*.vox, <dir>/test-sky.hdr, <dir>/match/*.vox).

use magic_prism::renderer::Renderer;
use magic_prism::{farm, setting_defs, Session};
use serde_json::Value;
use std::time::Instant;

const RENDER_USAGE: &str = "usage: prism render <scene.vox> <out.png> [--settings snapshot.json] [--frame N | --frames A-B] [--samples N] [--hdr sky.hdr] [--set key=value] [--passes depth,normal,albedo,material,object] [--lut grade.cube] [--dump-settings out.json]";

/// frames/city_####.png → frames/city_0007.png; without #### the number goes before .png.
fn frame_name(pattern: &str, f: i32) -> String {
    let n = format!("{f:04}");
    if pattern.contains("####") {
        return pattern.replacen("####", &n, 1);
    }
    let stem = if pattern.to_ascii_lowercase().ends_with(".png") { &pattern[..pattern.len() - 4] } else { pattern };
    format!("{stem}_{n}.png")
}

/// `--passes depth,normal` as the setting it stands for.
fn passes_set(list: &str) -> Result<String, String> {
    let names: Vec<&str> = list.split(',').map(str::trim).filter(|n| !n.is_empty() && *n != "none").collect();
    match names.iter().find(|n| !magic_prism::settings::PASSES.contains(n)) {
        Some(n) => Err(format!("--passes: there is no {n} pass; there are {}", magic_prism::settings::PASSES.join(", "))),
        None => Ok(format!("out.passes={}", names.join(","))),
    }
}

fn render_cmd(args: &[String]) -> Result<(), String> {
    let mut pos = vec![];
    let (mut samples, mut frame, mut frames) = (128u32, 0i32, None::<(i32, i32)>);
    let (mut settings_path, mut hdr_path, mut dump_path) = (None::<String>, None::<String>, None::<String>);
    let mut sets = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut next = || {
            i += 1;
            args.get(i).cloned().ok_or(format!("{a} needs a value"))
        };
        match a.as_str() {
            "--samples" => samples = next()?.parse().map_err(|_| "bad --samples")?,
            "--frame" => frame = next()?.parse().map_err(|_| "bad --frame")?,
            "--frames" => {
                let v = next()?;
                let (x, y) = v.split_once('-').unwrap_or((&v, &v));
                frames = Some((x.parse().map_err(|_| "bad --frames")?, y.parse().map_err(|_| "bad --frames")?));
            }
            "--settings" => settings_path = Some(next()?),
            "--dump-settings" => dump_path = Some(next()?),
            "--hdr" => hdr_path = Some(next()?),
            "--set" => sets.push(next()?),
            "--lut" => {
                let p = next()?;
                let (lut, note) = magic_prism::lut::read_cube(std::path::Path::new(&p)).map_err(|e| format!("{p}: {e}"))?;
                if let Some(n) = note {
                    eprintln!("{p}: {n}");
                }
                sets.push(format!("post.lut={}", lut.to_setting()));
            }
            "--passes" => sets.push(passes_set(&next()?)?),
            _ if a.starts_with("--") => return Err(format!("unknown option {a}\n{RENDER_USAGE}")),
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    if pos.len() != 2 {
        return Err(RENDER_USAGE.into());
    }
    let snapshot = match &settings_path {
        Some(p) => {
            let text = std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?;
            match serde_json::from_str::<Value>(&text).map_err(|e| format!("{p}: {e}"))? {
                Value::Object(m) => Some(m),
                _ => return Err(format!("{p}: expected a JSON object")),
            }
        }
        None => None,
    };
    let vox_bytes = std::fs::read(&pos[0]).map_err(|e| format!("{}: {e}", pos[0]))?;
    let file = magic_prism::vox::parse(&vox_bytes)?;
    let snap = setting_defs::resolve(&file, snapshot, &sets, hdr_path.is_some())?;
    drop(file);
    let (first, last) = frames.unwrap_or((frame, frame));
    // The settings this render uses (file, --settings, --set), for other runs and renderers.
    if let Some(p) = &dump_path {
        std::fs::write(p, setting_defs::dump(&snap, first)).map_err(|e| format!("{p}: {e}"))?;
    }
    let hdr_bytes = hdr_path.as_ref().map(|p| std::fs::read(p).map_err(|e| format!("{p}: {e}"))).transpose()?;
    let t0 = Instant::now();
    let renderer = Renderer::new()?;
    eprintln!("GPU: {}", renderer.adapter_name);
    let mut session = Session::new(renderer, &vox_bytes, snap, hdr_bytes.as_deref(), first)?;
    eprintln!("loaded in {:.2}s: {}×{}, {} voxels", t0.elapsed().as_secs_f64(), session.renderer.width, session.renderer.height, session.baker.grid.voxel_count);
    session.set_job(first, last);
    for f in first..=last {
        let t = Instant::now();
        let png = session.render_frame_with(f, samples, &mut |_| true)?.ok_or("render stopped")?;
        let out = if frames.is_some() { frame_name(&pos[1], f) } else { pos[1].clone() };
        if let Some(dir) = std::path::Path::new(&out).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(&out, png).map_err(|e| format!("{out}: {e}"))?;
        magic_prism::passes::write_beside(std::path::Path::new(&out), &session.passes)?;
        println!("{out}: {} samples in {:.2}s", samples, t.elapsed().as_secs_f64());
    }
    if let Some(doc) = session.passes_doc() {
        // One for all the frames, by the name without the number.
        let stem = pos[1].strip_suffix(".png").or(pos[1].strip_suffix(".PNG")).unwrap_or(&pos[1]).replacen("####", "", 1);
        let out = format!("{}.passes.json", stem.trim_end_matches(['_', '-', '.']));
        std::fs::write(&out, doc).map_err(|e| format!("{out}: {e}"))?;
        println!("{out}: what the passes mean");
    }
    Ok(())
}

fn inspect_cmd(args: &[String]) -> Result<(), String> {
    let [path] = args else { return Err("usage: prism inspect <scene.vox>".into()) };
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    print!("{}", magic_prism::inspect::with_file(path, &magic_prism::inspect::report(&bytes).map_err(|e| format!("{path}: {e}"))?));
    Ok(())
}

fn scenes_cmd(args: &[String]) -> Result<(), String> {
    let [dir] = args else { return Err("usage: prism scenes <dir>   (the repository's are in test-scenes)".into()) };
    for f in magic_prism::scenes::write_all(std::path::Path::new(dir))? {
        println!("{}", f.display());
    }
    Ok(())
}

fn coordinator_cmd(args: &[String]) -> Result<(), String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let port = get("--port").map(|p| p.parse().map_err(|_| "bad --port")).transpose()?.unwrap_or(8080);
    let lease = get("--lease").map(|p| p.parse().map_err(|_| "bad --lease")).transpose()?.unwrap_or(600);
    let out = std::path::PathBuf::from(get("--out").unwrap_or_else(|| "farm-output".into()));
    let allow = args.iter().any(|a| a == "--allow-unversioned");
    let c = magic_prism::coordinator::Coordinator::start(port, out, lease, std::sync::Arc::new(|l| println!("{l}")))?;
    if allow {
        c.queue.lock().unwrap().allow_unversioned = true;
        println!("[prism] workers that don't say their version get frames too (--allow-unversioned)");
    }
    if let Some(ip) = magic_prism::coordinator::lan_address() {
        println!("[prism] other PCs: prism http://{ip}:{port}");
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(|s| s.as_str()) {
        Some("render") => render_cmd(&args[1..]),
        Some("coordinator") => coordinator_cmd(&args[1..]),
        Some("inspect") => inspect_cmd(&args[1..]),
        Some("scenes") => scenes_cmd(&args[1..]),
        Some(url) if url.starts_with("http://") || url.starts_with("https://") => farm::run(url, &args[1..]),
        _ => Err("usage:\n  prism <coordinator-url> [--name NAME] [--once]\n  prism coordinator [--port 8080] [--out farm-output] [--lease 600] [--allow-unversioned]\n  prism render <scene.vox> <out.png> [--settings snapshot.json] [--set key=value] [options]\n  prism inspect <scene.vox>\n  prism scenes <dir>".into()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
