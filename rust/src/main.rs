//! Magic Prism: the native renderer and render farm worker behind Magic Mirror.
//!
//!   prism http://192.168.1.20:8080 [--name office-pc] [--once]
//!       Join a render farm: take frames from the coordinator, render, send PNGs back.
//!
//!   prism coordinator [--port 8080] [--out farm-output] [--lease 600]
//!       Run the farm: hand frames to workers, save their PNGs, stitch a video (with ffmpeg).
//!
//!   prism render scene.vox out.png --settings snapshot.json [--frame N | --frames A-B]
//!             [--samples N] [--hdr sky.hdr] [--set key=value ...]
//!       Render frames locally. `snapshot.json` is the app's settings (Magic Prism farm panel →
//!       "Save settings"). With --frames, `####` in the output name becomes the frame number.

use magic_prism::renderer::Renderer;
use magic_prism::settings::Snapshot;
use magic_prism::{farm, Session};
use serde_json::Value;
use std::time::Instant;

fn parse_value(v: &str) -> Value {
    if let Ok(n) = v.parse::<f64>() {
        return serde_json::json!(n);
    }
    if v == "true" || v == "false" {
        return Value::Bool(v == "true");
    }
    if v.contains(',') {
        let parts: Option<Vec<f64>> = v.trim_matches(|c| c == '[' || c == ']').split(',').map(|p| p.trim().parse().ok()).collect();
        if let Some(p) = parts {
            return serde_json::json!(p);
        }
    }
    Value::String(v.to_string())
}

fn render_cmd(args: &[String]) -> Result<(), String> {
    let mut pos = vec![];
    let (mut samples, mut frame, mut frames) = (128u32, 0i32, None::<(i32, i32)>);
    let (mut settings_path, mut hdr_path) = (None::<String>, None::<String>);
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
            "--hdr" => hdr_path = Some(next()?),
            "--set" => sets.push(next()?),
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    if pos.len() < 2 {
        return Err("usage: prism render <scene.vox> <out.png> --settings snapshot.json [--frame N | --frames A-B] [--samples N] [--hdr sky.hdr] [--set key=value]".into());
    }
    let mut snap = match &settings_path {
        Some(p) => {
            let text = std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?;
            match serde_json::from_str::<Value>(&text).map_err(|e| format!("{p}: {e}"))? {
                Value::Object(m) => Snapshot(m),
                _ => return Err(format!("{p}: expected a JSON object")),
            }
        }
        None => Snapshot(Default::default()),
    };
    // Like the Node renderer: an HDR on the command line switches the sky to it unless --set says otherwise.
    if hdr_path.is_some() && !sets.iter().any(|s| s.starts_with("sky.mode=")) {
        snap.set("sky.mode", Value::String("hdr".into()));
    }
    for s in &sets {
        let (k, v) = s.split_once('=').ok_or(format!("--set {s}: expected key=value"))?;
        snap.set(k, parse_value(v));
    }
    let vox_bytes = std::fs::read(&pos[0]).map_err(|e| format!("{}: {e}", pos[0]))?;
    // Without --settings, use the file's own render settings and camera, as the app does.
    if settings_path.is_none() {
        let file = magic_prism::vox::parse(&vox_bytes)?;
        for (k, v) in magic_prism::vox_settings::settings_from_vox(&file) {
            if !snap.0.contains_key(&k) {
                snap.set(&k, v);
            }
        }
    }
    let hdr_bytes = hdr_path.as_ref().map(std::fs::read).transpose().map_err(|e| e.to_string())?;
    let (first, last) = frames.unwrap_or((frame, frame));
    let t0 = Instant::now();
    let renderer = Renderer::new()?;
    eprintln!("GPU: {}", renderer.adapter_name);
    let mut session = Session::new(renderer, &vox_bytes, snap, hdr_bytes.as_deref(), first)?;
    eprintln!("loaded in {:.2}s: {}×{}, {} voxels", t0.elapsed().as_secs_f64(), session.renderer.width, session.renderer.height, session.baker.grid.voxel_count);
    for f in first..=last {
        let t = Instant::now();
        let png = session.render_frame(f, samples)?;
        let out = if frames.is_some() {
            let n = format!("{f:04}");
            if pos[1].contains("####") { pos[1].replace("####", &n) } else { pos[1].trim_end_matches(".png").to_string() + "_" + &n + ".png" }
        } else {
            pos[1].clone()
        };
        if let Some(dir) = std::path::Path::new(&out).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(&out, png).map_err(|e| format!("{out}: {e}"))?;
        println!("{out}: {} samples in {:.2}s", samples, t.elapsed().as_secs_f64());
    }
    Ok(())
}

fn coordinator_cmd(args: &[String]) -> Result<(), String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let port = get("--port").map(|p| p.parse().map_err(|_| "bad --port")).transpose()?.unwrap_or(8080);
    let lease = get("--lease").map(|p| p.parse().map_err(|_| "bad --lease")).transpose()?.unwrap_or(600);
    let out = std::path::PathBuf::from(get("--out").unwrap_or_else(|| "farm-output".into()));
    let _c = magic_prism::coordinator::Coordinator::start(port, out, lease, std::sync::Arc::new(|l| println!("{l}")))?;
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
        Some(url) if url.starts_with("http://") || url.starts_with("https://") => farm::run(url, &args[1..]),
        _ => Err("usage:\n  prism <coordinator-url> [--name NAME] [--once]\n  prism coordinator [--port 8080] [--out farm-output] [--lease 600]\n  prism render <scene.vox> <out.png> --settings snapshot.json [options]".into()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
