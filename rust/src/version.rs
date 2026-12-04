//! Which build of Magic Prism this is, for the render farm's version check: the crate version
//! and a short fingerprint of the WGSL shaders the renderer hands to the GPU. Two builds with
//! different shaders get different fingerprints even when nobody bumped the version, and a
//! Windows checkout (CRLF) and a Linux checkout (LF) of the same commit get the same one.

use std::sync::OnceLock;

/// The crate version (Cargo.toml).
pub const PRISM: &str = env!("CARGO_PKG_VERSION");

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

/// This build's render fingerprint (worked out once).
pub fn render() -> &'static str {
    static FP: OnceLock<String> = OnceLock::new();
    FP.get_or_init(|| {
        let sources = crate::renderer::shader_sources();
        fingerprint(sources.iter().map(|(name, src)| (*name, src.as_str())))
    })
}

/// FNV-1a, 64 bit: the same on every platform and Rust version (unlike DefaultHasher).
pub fn fnv1a64(hash: u64, bytes: &[u8]) -> u64 {
    let mut h = hash;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// A short fingerprint of named shader sources: each name and its text with CRLF read as LF.
pub fn fingerprint<'a>(sources: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut h = FNV_OFFSET;
    for (name, src) in sources {
        h = fnv1a64(h, name.as_bytes());
        h = fnv1a64(h, &[0]);
        h = fnv1a64(h, src.replace("\r\n", "\n").as_bytes());
        h = fnv1a64(h, &[0]);
    }
    format!("{:016x}", h)[..12].to_string()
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

    #[test]
    fn this_build_has_an_id() {
        let id = build_id();
        assert_eq!(id.prism, env!("CARGO_PKG_VERSION"));
        assert_eq!(id.render.len(), 12);
        assert_eq!(id.render, render());
    }
}
