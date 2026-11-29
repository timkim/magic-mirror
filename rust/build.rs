// The WGSL shaders live in the TypeScript app (src/render/shaders/*.wgsl.ts) as template
// strings. Extract them at build time so the browser, Node and Rust renderers all run
// exactly the same shader code.

use std::{env, fs, path::Path};

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let dir = Path::new("../src/render/shaders");
    for name in ["pathtrace", "present", "bloom", "denoise"] {
        let path = dir.join(format!("{name}.wgsl.ts"));
        println!("cargo:rerun-if-changed={}", path.display());
        let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
        let start = src.find("/* wgsl */ `").expect("shader start marker") + "/* wgsl */ `".len();
        let end = src.rfind("`;").expect("shader end marker");
        let body = &src[start..end];
        assert!(!body.contains("${"), "{name}: template interpolation is not supported");
        fs::write(Path::new(&out).join(format!("{name}.wgsl")), body.replace("\\`", "`")).unwrap();
    }
    // The Model view shader is the path tracer's header and traversal plus its own entry point
    // (PREVIEW_WGSL in preview.wgsl.ts).
    let path = dir.join("preview.wgsl.ts");
    println!("cargo:rerun-if-changed={}", path.display());
    let src = fs::read_to_string(&path).unwrap();
    let mark = "// ---------- materials ----------";
    assert!(src.contains(&format!("const MARK = '{mark}';")), "preview: materials marker changed");
    let start = src.find("const PREVIEW_MAIN = /* wgsl */ `").expect("preview start") + "const PREVIEW_MAIN = /* wgsl */ `".len();
    let end = start + src[start..].find("`;").expect("preview end");
    let pathtrace = fs::read_to_string(Path::new(&out).join("pathtrace.wgsl")).unwrap();
    let head = &pathtrace[..pathtrace.find(mark).expect("pathtrace materials marker")];
    fs::write(Path::new(&out).join("preview.wgsl"), format!("{head}{}", &src[start..end])).unwrap();
}
