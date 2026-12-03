//! GPU material table (mirrors src/render/materials.ts): 256 materials × 16 floats.
//! c.y (float 13) is the medium kind (see `media_kind`).

use crate::vox::{Dict, VoxFile};

fn srgb_to_linear(c: u8) -> f32 {
    let v = c as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn num(d: Option<&Dict>, key: &str, fallback: f32) -> f32 {
    d.and_then(|d| d.get(key)).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(fallback)
}

/// What fills a see-through voxel (MagicaVoxel's Media options for Glass, Blend and Cloud):
/// 0 absorb (tints light by the colour), 1 scatter, 2 emissive (glows), 3 subsurface. Read from
/// `_media_type`, or `_media` (0-3) in files that only have the number. Absorb is the default for
/// all three (MagicaVoxel leaves `_media_type` out for it). Other materials have no medium.
pub fn media_kind(m: Option<&Dict>, ty: i32) -> u32 {
    if !matches!(ty, 2 | 4 | 5) {
        return 0;
    }
    let named = m.and_then(|d| d.get("_media_type")).and_then(|s| match s.as_str() {
        "_absorb" => Some(0),
        "_scatter" => Some(1),
        "_emit" => Some(2),
        "_sss" => Some(3),
        _ => None,
    });
    let numbered = m.and_then(|d| d.get("_media")).and_then(|s| s.trim().parse::<u32>().ok()).filter(|&k| k <= 3);
    named.or(numbered).unwrap_or(0)
}

pub fn build_material_table(file: &VoxFile) -> Vec<f32> {
    let mut out = vec![0f32; 256 * 16];
    for i in 0..256 {
        let o = i * 16;
        let m = file.materials.get(&(i as i32));
        let c = file.palette[i];
        out[o] = srgb_to_linear(c[0]);
        out[o + 1] = srgb_to_linear(c[1]);
        out[o + 2] = srgb_to_linear(c[2]);
        out[o + 3] = c[3] as f32 / 255.0;
        let ty = match m.and_then(|d| d.get("_type")).map(|s| s.as_str()).unwrap_or("_diffuse") {
            "_metal" => 1,
            "_glass" => 2,
            "_emit" => 3,
            "_blend" => 4,
            "_media" | "_cloud" => 5,
            _ => 0,
        };
        out[o + 4] = ty as f32;
        // MagicaVoxel leaves _rough out of the file when it is 0: missing means smooth.
        out[o + 5] = num(m, "_rough", 0.0);
        out[o + 6] = if ty == 1 { num(m, "_metal", num(m, "_weight", 1.0)) } else { num(m, "_metal", 0.0) };
        out[o + 7] = if ty == 3 { num(m, "_emit", num(m, "_weight", 1.0)) } else { 0.0 };
        // MagicaVoxel leaves _ior and _ri out of the file at index 1: a material it saved (it has
        // _trans) without them bends and reflects nothing. Other files get the default 1.3.
        let no_index = if m.map_or(false, |d| d.contains_key("_trans") || d.contains_key("_alpha")) { 0.0 } else { 0.3 };
        out[o + 8] = num(m, "_ri", num(m, "_ior", no_index) + 1.0);
        out[o + 9] = num(m, "_flux", 0.0);
        out[o + 10] = num(m, "_sp", num(m, "_spec", 0.5));
        out[o + 11] = match ty {
            2 => num(m, "_trans", num(m, "_alpha", 1.0)),
            5 => 1.0,
            4 => num(m, "_trans", num(m, "_alpha", 0.0)),
            _ => 0.0,
        };
        out[o + 12] = num(m, "_d", 0.0);
        out[o + 13] = media_kind(m, ty) as f32;
        out[o + 14] = num(m, "_g", 0.0);
        out[o + 15] = if ty == 3 { num(m, "_ldr", 0.0) } else { 0.0 };
    }
    out
}
