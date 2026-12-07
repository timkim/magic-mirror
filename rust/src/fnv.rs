// FNV-1a (64 bit) and the fingerprint of named texts, shared by the crate (version.rs) and
// build.rs through `include!`, so the build script hashes the Rust sources exactly the way the
// crate hashes its shaders. Not a module of its own: keep it free of `use` lines and attributes.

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

/// The full 64-bit hash of named texts: each name and its text with CRLF read as LF, in the
/// order given.
pub fn hash_texts<'a>(texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> u64 {
    let mut h = FNV_OFFSET;
    for (name, text) in texts {
        h = fnv1a64(h, name.as_bytes());
        h = fnv1a64(h, &[0]);
        h = fnv1a64(h, text.replace("\r\n", "\n").as_bytes());
        h = fnv1a64(h, &[0]);
    }
    h
}
