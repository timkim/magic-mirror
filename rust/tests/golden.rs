//! Golden values for every scene under test-scenes/: what the file's render settings and camera
//! map to, the baked voxel grid, and the materials its voxels use.
//!
//! These were checked against the TypeScript implementation (src/vox/renderSettings.ts,
//! src/vox/scene.ts, src/render/materials.ts) before the web app was retired, scene by scene and
//! key by key, and then frozen from the Rust side into fixtures/scenes.json. They are the record
//! of what the two implementations agreed on, so a change here is a change in how MagicaVoxel
//! files are read: look twice before blessing it.
//!
//! To regenerate after an intended change:
//!     MAGIC_PRISM_BLESS=1 cargo test --offline --test golden

mod support;

use magic_prism::materials::build_material_table;
use magic_prism::scene::{animation_length, SceneBaker};
use magic_prism::vox;
use magic_prism::vox_settings::{settings_from_vox, stored_camera_slots};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// FNV-1a, 64 bit.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf29ce484222325)
    }
    fn add(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    fn hex(&self) -> String {
        format!("{:016x}", self.0)
    }
}

/// The grid's occupied cells, x fastest then y then z: each adds its world x, y, z (i32, little
/// endian) and its palette index to the hash.
fn grid_hash(b: &SceneBaker) -> String {
    let g = &b.grid;
    let mut h = Fnv::new();
    for z in 0..g.dims[2] {
        for y in 0..g.dims[1] {
            for x in 0..g.dims[0] {
                let c = g.get(x, y, z);
                if c != 0 {
                    for (i, v) in [x, y, z].into_iter().enumerate() {
                        h.add(&(v as i32 + g.origin[i]).to_le_bytes());
                    }
                    h.add(&[c]);
                }
            }
        }
    }
    h.hex()
}

fn scene(path: &std::path::Path) -> Value {
    let file = vox::parse(&std::fs::read(path).unwrap()).unwrap();
    let settings: Map<String, Value> = settings_from_vox(&file).into_iter().collect::<std::collections::BTreeMap<_, _>>().into_iter().collect();
    let table = build_material_table(&file);
    let used: BTreeSet<u8> = file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
    let materials: Map<String, Value> = used.iter().map(|&i| (i.to_string(), json!(table[i as usize * 16..i as usize * 16 + 16].iter().map(|&v| v as f64).collect::<Vec<f64>>()))).collect();
    let length = animation_length(&file);
    let slots = stored_camera_slots(&file);
    let models = file.models.len();
    let baker = SceneBaker::new(file, 0).unwrap();
    json!({
        "settings": settings,
        "storedCameraSlots": slots,
        "models": models,
        "animationLength": length,
        "grid": { "dims": baker.grid.dims, "origin": baker.grid.origin, "voxels": baker.grid.voxel_count, "hash": grid_hash(&baker) },
        "materials": materials,
    })
}

fn sky() -> Value {
    let img = magic_prism::hdr::parse(&std::fs::read(support::repo_root().join("test-scenes/test-sky.hdr")).unwrap()).unwrap();
    let mut h = Fnv::new();
    img.rgb.iter().for_each(|v| h.add(&v.to_bits().to_le_bytes()));
    json!({ "width": img.width, "height": img.height, "hash": h.hex() })
}

fn current() -> Value {
    let root = support::repo_root();
    let mut scenes = Map::new();
    for path in support::scene_files() {
        let name = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        scenes.insert(name, scene(&path));
    }
    json!({ "scenes": scenes, "hdr": { "test-scenes/test-sky.hdr": sky() } })
}

/// Where two values differ: numbers may differ by rounding in the last places (the colour
/// curves use `powf`, which isn't the same to the last bit on every platform).
fn diff(path: &str, want: &Value, got: &Value, tolerance: f64, out: &mut Vec<String>) {
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                match (a.get(k), b.get(k)) {
                    (Some(x), Some(y)) => diff(&format!("{path}/{k}"), x, y, if k == "materials" { 1e-6 } else { tolerance }, out),
                    (Some(x), None) => out.push(format!("{path}/{k}: expected {x}, now missing")),
                    (None, Some(y)) => out.push(format!("{path}/{k}: not expected, now {y}")),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().for_each(|(i, (x, y))| diff(&format!("{path}[{i}]"), x, y, tolerance, out)),
        (Value::Number(a), Value::Number(b)) => {
            let (x, y) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if (x - y).abs() > tolerance * x.abs().max(1.0) {
                out.push(format!("{path}: expected {x}, got {y}"));
            }
        }
        _ if want == got => {}
        _ => out.push(format!("{path}: expected {want}, got {got}")),
    }
}

#[test]
fn scenes_read_as_they_did_when_checked_against_the_typescript_renderer() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenes.json");
    let now = current();
    if std::env::var_os("MAGIC_PRISM_BLESS").is_some() {
        std::fs::write(&fixture, serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        return;
    }
    let golden: Value = serde_json::from_slice(&std::fs::read(&fixture).expect("tests/fixtures/scenes.json is missing")).unwrap();
    assert!(golden["scenes"].as_object().unwrap().len() >= 50);
    let mut out = vec![];
    diff("", &golden, &now, 1e-9, &mut out);
    assert!(out.is_empty(), "{} differences from tests/fixtures/scenes.json:\n  {}", out.len(), out.join("\n  "));
}

/// The golden data really holds the rules it is there to keep (so a careless bless shows up
/// here too): spot checks against MagicaVoxel's own files.
#[test]
fn golden_data_holds_the_rules_learned_from_magicavoxel() {
    let now = current();
    let s = |scene: &str| now["scenes"][format!("test-scenes/reference/match/{scene}.vox")].clone();
    // cam-orth: an orthographic slot's `_frustum` is half the visible height.
    let orth = s("cam-orth");
    assert_eq!(orth["settings"]["cam.projection"], "orth");
    assert!(orth["settings"]["cam.orthoSize"].as_f64().unwrap() > 1.0);
    assert_eq!(orth["settings"]["cam.distance"], 2000.0);
    assert_eq!(orth["storedCameraSlots"], json!([0]));
    // Every reference was rendered from camera slot 0, which each file stores.
    for (name, v) in now["scenes"].as_object().unwrap() {
        if name.contains("reference/match/") {
            assert!(v["storedCameraSlots"].as_array().unwrap().contains(&json!(0)), "{name}");
            assert!(v["settings"]["cam.target"].is_array(), "{name}");
        }
    }
    // media-cloud-absorb: the clouds have no `_media_type` in the file and are absorbing (13).
    let cloud = s("media-cloud-absorb");
    let clouds: Vec<&Value> = cloud["materials"].as_object().unwrap().values().filter(|m| m[4] == 5.0).collect();
    assert_eq!(clouds.len(), 3);
    assert!(clouds.iter().all(|m| m[13] == 0.0 && m[11] == 1.0));
    // media-cloud-scatter says `_scatter`.
    assert!(s("media-cloud-scatter")["materials"].as_object().unwrap().values().filter(|m| m[4] == 5.0).all(|m| m[13] == 1.0));
    // glass-rough: three roughnesses, none of them the missing-means-0 case; glass-ri has the
    // cube saved without `_ri`: index 1.
    let ri: BTreeSet<String> = s("glass-ri")["materials"].as_object().unwrap().values().filter(|m| m[4] == 2.0).map(|m| format!("{:.1}", m[8].as_f64().unwrap())).collect();
    assert_eq!(ri.into_iter().collect::<Vec<_>>(), ["1.0", "1.5", "2.5"]);
}
