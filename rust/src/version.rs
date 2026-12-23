//! Which build of Magic Prism this is, for the render farm's version check: the crate version
//! and a short render fingerprint. The fingerprint covers everything that can change the pixels
//! of a farm frame: the WGSL shaders the path tracer hands to the GPU, and the renderer's Rust
//! sources (worked out at build time by build.rs, which lists which files count and why). Two
//! builds that could render a frame differently get different fingerprints even when nobody
//! bumped the version, and a Windows checkout (CRLF) and a Linux checkout (LF) of the same
//! commit get the same one. The Model view's shader (preview.wgsl) is left out: farm frames
//! never use it.

use std::sync::OnceLock;

include!("fnv.rs");

/// The crate version (Cargo.toml).
pub const PRISM: &str = env!("CARGO_PKG_VERSION");

/// The Rust half of the fingerprint: FNV-1a of the covered src/ files (build.rs), 16 hex digits.
pub const RUST_SOURCES: &str = env!("PRISM_RUST_FINGERPRINT");

/// The src/ files in that hash, in hash order, separated by spaces (build.rs `COVERED`).
pub const RUST_FILES: &str = env!("PRISM_RUST_FILES");

/// Shaders that only draw the Model view: not in the fingerprint.
const MODEL_VIEW_ONLY: &[&str] = &["preview"];

/// This build's identity, as the controller and workers exchange it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildId {
    /// The crate version, e.g. "0.2.10".
    pub prism: String,
    /// The render fingerprint: 12 hex digits.
    pub render: String,
}

/// This build: its version and render fingerprint.
pub fn build_id() -> BuildId {
    BuildId { prism: PRISM.into(), render: render().into() }
}

/// This build's render fingerprint (worked out once): the farm-frame shaders, then the Rust
/// sources' hash.
pub fn render() -> &'static str {
    static FP: OnceLock<String> = OnceLock::new();
    FP.get_or_init(|| {
        let sources = frame_shaders();
        fingerprint(sources.iter().map(|(name, src)| (*name, src.as_str())).chain([("rust", RUST_SOURCES)]))
    })
}

/// The shaders a farm frame goes through, by name, as handed to the GPU.
fn frame_shaders() -> Vec<(&'static str, String)> {
    crate::renderer::shader_sources().into_iter().filter(|(name, _)| !MODEL_VIEW_ONLY.contains(name)).collect()
}

/// A short fingerprint of named sources: each name and its text with CRLF read as LF.
pub fn fingerprint<'a>(sources: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    format!("{:016x}", hash_texts(sources))[..12].to_string()
}

/// The Rust sources' hash as build.rs works it out, with `read` giving each covered file's text
/// (by its name in src/).
pub fn rust_sources_hash(read: impl Fn(&str) -> String) -> String {
    let texts: Vec<(String, String)> = RUST_FILES.split(' ').map(|n| (format!("src/{n}"), read(n))).collect();
    format!("{:016x}", hash_texts(texts.iter().map(|(n, t)| (n.as_str(), t.as_str()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_known_values() {
        assert_eq!(fnv1a64(FNV_OFFSET, b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(FNV_OFFSET, b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(fnv1a64(FNV_OFFSET, b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn fingerprint_ignores_crlf() {
        let lf = fingerprint([("a", "fn main() {\n  x;\n}\n"), ("b", "y\n")]);
        let crlf = fingerprint([("a", "fn main() {\r\n  x;\r\n}\r\n"), ("b", "y\r\n")]);
        assert_eq!(lf, crlf);
        assert_eq!(lf.len(), 12);
        // A change to any shader, or moving text between them, changes it.
        assert_ne!(lf, fingerprint([("a", "fn main() {\n  z;\n}\n"), ("b", "y\n")]));
        assert_ne!(lf, fingerprint([("a", "fn main() {\n  x;\n}\ny\n"), ("b", "")]));
    }

    fn read_src(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name)).unwrap()
    }

    #[test]
    fn rust_hash_matches_build_rs() {
        assert_eq!(rust_sources_hash(read_src), RUST_SOURCES);
        assert_eq!(RUST_SOURCES.len(), 16);
    }

    #[test]
    fn rust_hash_ignores_crlf() {
        let lf = rust_sources_hash(|n| read_src(n).replace("\r\n", "\n"));
        let crlf = rust_sources_hash(|n| read_src(n).replace("\r\n", "\n").replace('\n', "\r\n"));
        assert_eq!(lf, crlf);
        assert_eq!(lf, RUST_SOURCES);
    }

    #[test]
    fn rust_hash_covers_the_renderer_only() {
        let files: Vec<&str> = RUST_FILES.split(' ').collect();
        for f in ["farm.rs", "hdr.rs", "lib.rs", "lights.rs", "materials.rs", "renderer.rs", "scene.rs", "settings.rs", "vox.rs"] {
            assert!(files.contains(&f), "{f} should be covered");
            // Any edit to a covered file, even a comment, changes the hash.
            let edited = rust_sources_hash(|n| if n == f { read_src(n) + "// edit\n" } else { read_src(n) });
            assert_ne!(edited, RUST_SOURCES, "{f}");
        }
        for f in ["coordinator.rs", "main.rs", "version.rs", "fnv.rs", "inspect.rs", "scenes.rs", "setting_defs.rs", "vox_settings.rs", "vox_write.rs"] {
            assert!(!files.contains(&f), "{f} should be left out");
            // An edited left-out file doesn't change it.
            let edited = rust_sources_hash(|n| if n == f { read_src(n) + "// edit\n" } else { read_src(n) });
            assert_eq!(edited, RUST_SOURCES, "{f}");
        }
    }

    #[test]
    fn fingerprint_covers_rust_and_frame_shaders_only() {
        let shaders = frame_shaders();
        let names: Vec<&str> = shaders.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["pathtrace", "near", "present", "bloom", "denoise", "present alpha", "passes", "guide", "lines", "tone", "finish"]);
        let shader_only = fingerprint(shaders.iter().map(|(n, s)| (*n, s.as_str())));
        assert_ne!(render(), shader_only);
        // A different Rust hash gives a different fingerprint.
        let other = fingerprint(shaders.iter().map(|(n, s)| (*n, s.as_str())).chain([("rust", "0000000000000000")]));
        assert_ne!(render(), other);
        // The Model view's shader isn't in it: the fingerprint without it is this build's.
        let all = crate::renderer::shader_sources();
        assert!(all.iter().any(|(n, _)| *n == "preview"));
        let without = fingerprint(all.iter().filter(|(n, _)| *n != "preview").map(|(n, s)| (*n, s.as_str())).chain([("rust", RUST_SOURCES)]));
        assert_eq!(render(), without);
    }

    #[test]
    fn this_build_has_an_id() {
        let id = build_id();
        assert_eq!(id.prism, env!("CARGO_PKG_VERSION"));
        assert_eq!(id.render.len(), 12);
        assert_eq!(id.render, render());
    }
}
