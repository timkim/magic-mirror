//! Works out the Rust half of the render fingerprint (version.rs): an FNV-1a hash of the
//! renderer's Rust sources that can change the pixels of a farm frame, so a change to CPU-side
//! code (light packing, settings maths, scene baking, vox parsing, materials…) turns away
//! workers on the old build even when no shader changed. Text is read with CRLF as LF, so a
//! Windows and a Linux checkout of the same commit agree. Test code inside a covered file
//! (`#[cfg(test)]`) is hashed with it.
//!
//! Every file in src/ must be in one of the two lists below; a new file fails the build until
//! it is put in one.

include!("src/fnv.rs");

/// Files that can change a farm frame's pixels: in the fingerprint, hashed in this order.
const COVERED: &[(&str, &str)] = &[
    ("farm.rs", "the worker: turns a job (settings, scale, samples, scene, HDR) into a Session; also its side of the farm protocol, which needs every worker rebuilt anyway"),
    ("hdr.rs", "loads the HDR environment the worker renders with"),
    ("lib.rs", "Session: loads the scene and renders each frame (order of camera keys, lights, post)"),
    ("lights.rs", "packs the lights the shader reads"),
    ("look.rs", "the GPU passes of the stylised looks and finishing touches"),
    ("lut.rs", "reads the colour grade a job's settings carry"),
    ("materials.rs", "builds the material table the shader reads"),
    ("palettes.rs", "the colours pixel art snaps to"),
    ("passes.rs", "the render passes a farm frame can have beside it"),
    ("renderer.rs", "the GPU passes, buffers, uniforms and pixel readback"),
    ("scene.rs", "bakes the voxel grid and animates it per frame"),
    ("settings.rs", "settings maths: camera, frame, post, output size, camera keys"),
    ("shape_table.rs", "the table the shaped voxels' surfaces are read from"),
    ("vox.rs", "parses the .vox scene the worker is sent"),
];

/// Files that cannot change a worker's pixels: left out, so editing them doesn't force every
/// PC to be rebuilt.
const LEFT_OUT: &[(&str, &str)] = &[
    ("coordinator.rs", "the controller: hands out frames and passes the job's settings on as is, the same to every worker"),
    ("fnv.rs", "the hash itself"),
    ("inspect.rs", "`prism inspect` and the app's Scene info panel: reads a file, renders nothing"),
    ("main.rs", "the command line; farm frames go through farm.rs and lib.rs"),
    ("scenes.rs", "`prism scenes`: writes the test scenes"),
    ("setting_defs.rs", "setting names and defaults for `prism render --set`/`--dump-settings` and the app; the worker gets the job's settings JSON as is"),
    ("version.rs", "the version check itself"),
    ("vox_settings.rs", "turns a .vox's stored settings into settings JSON on the sending side; workers get that JSON as is"),
    ("vox_write.rs", "saving .vox files; workers never save"),
];

fn main() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");

    let mut found: Vec<String> = std::fs::read_dir(&dir)
        .expect("build.rs: can't list src/")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".rs"))
        .collect();
    found.sort();
    for name in &found {
        let listed = COVERED.iter().chain(LEFT_OUT).any(|(n, _)| n == name);
        assert!(listed, "build.rs: src/{name} is new; add it to COVERED (it can change a farm frame's pixels) or LEFT_OUT");
    }

    let mut names: Vec<&str> = COVERED.iter().map(|(n, _)| *n).collect();
    names.sort();
    let texts: Vec<(String, String)> = names
        .iter()
        .map(|n| {
            let path = dir.join(n);
            println!("cargo:rerun-if-changed=src/{n}");
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("build.rs: can't read src/{n}: {e}"));
            (format!("src/{n}"), text)
        })
        .collect();
    let h = hash_texts(texts.iter().map(|(n, t)| (n.as_str(), t.as_str())));
    println!("cargo:rustc-env=PRISM_RUST_FINGERPRINT={h:016x}");
    println!("cargo:rustc-env=PRISM_RUST_FILES={}", names.join(" "));
}
