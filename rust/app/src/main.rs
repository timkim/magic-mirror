#![recursion_limit = "512"]
//! Magic Mirror, native: a MagicaVoxel viewer and path tracer on the same WGSL shaders as the
//! web app, drawn with egui on the window's own wgpu device.
//!
//!   magic-mirror [scene.vox] [--render]
//!   magic-mirror --claude-bridge   (started by Claude desktop: see bridge.rs)
//!
//! Scenes load on a background thread, so the window never freezes while a big file is parsed
//! and baked. The render farm is built in: send the open scene to a coordinator, or join one
//! as a worker (Farm panel).

// No console window behind the app in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod camera;
mod clip;
mod edit;
mod export;
mod farm;
mod icons;
mod bugs;
mod library;
mod libstore;
mod log;
mod objects;
mod outliner;
mod palette;
mod panels;
mod prefs;
mod schema;
mod scene_info;
mod connect;
mod bridge;
mod history;
mod theme;
mod timeline;
mod tools;
mod turn;
mod sidecar;
mod update;
mod view;
mod folds;
mod brush;
mod selection;
mod fields;
mod units;
mod cursor;
mod swatches;
mod palette_fit;
mod column_fit;
mod world;
mod layers;
mod marquee;
mod frames;
mod reorder;
mod watch;
mod lens;
mod making_of;
mod ffmpeg;
mod palette_presets;
#[cfg(test)]
mod ported_tests;
#[cfg(test)]
mod shell_tests;

use eframe::egui;
use std::sync::Arc;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Claude desktop's way in (bridge.rs): MCP over stdin and stdout, passed on to the app's
    // server. First, before any window or GPU work.
    if args.first().map(String::as_str) == Some(bridge::FLAG) {
        bridge::main();
        return Ok(());
    }
    // Command-line tools for building the asset library (no window).
    if args.first().map(String::as_str) == Some("--assets") {
        if let Err(e) = assets::run(&args[1..]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let render = args.iter().any(|a| a == "--render");
    let path = args.into_iter().find(|a| !a.starts_with("--"));
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    // The path tracer needs the GPU's real limits (big storage buffers, 3D textures), not
    // the conservative defaults.
    setup.device_descriptor = Arc::new(|adapter: &wgpu::Adapter| wgpu::DeviceDescriptor {
        label: Some("magic-mirror"),
        required_limits: adapter.limits(),
        ..Default::default()
    });
    // The window as it was left (prefs.rs; its place is put back by the app once it can tell
    // that place is still on a screen).
    let window = prefs::saved_window();
    let wgpu_options = egui_wgpu::WgpuConfiguration { wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup), ..Default::default() };
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_title("Magic Mirror")
            .with_app_id("magic-mirror")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default())
            .with_inner_size(window.size)
            .with_maximized(window.maximised)
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native("Magic Mirror", options, Box::new(move |cc| Ok(Box::new(app::MirrorApp::new(cc, path, render)?))))
}
