//! Settings the user sees in other terms than the renderer keeps them, and output sizes.
//!
//! Exposure: the `post.exposure` setting is kept in EV stops, as the renderer, `prism render
//! --set`, the reference `.settings.json` files and the web app take it. The user (the Image
//! section, the assistant's settings tools) sees MagicaVoxel's Film exposure instead: a
//! multiplier, 1 = as rendered, 2 = twice as bright, the number MagicaVoxel shows for the same
//! file (`_film _expo`). 2 here is +1 EV in the setting.
//!
//! Output size: `out.resolution` is "WxH" text, a preset or any custom size from `MIN_SIDE` up to
//! what this GPU can hold (`set_gpu_limits`, from the device's limits when the app starts).

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

pub const EXPOSURE: &str = "post.exposure";
pub const RESOLUTION: &str = "out.resolution";

/// MagicaVoxel's exposure range as the app's control offers it.
pub const EXPOSURE_MIN: f64 = 0.01;
pub const EXPOSURE_MAX: f64 = 16.0;

/// The exposure setting (EV) as MagicaVoxel's multiplier, rounded as a file stores it.
pub fn exposure_shown(ev: f64) -> f64 {
    let m = 2f64.powf(ev);
    if m.is_finite() { (m * 1e6).round() / 1e6 } else { 1.0 }
}

/// MagicaVoxel's multiplier as the exposure setting (EV). Kept above 0 (log2 of 0 is -inf).
pub fn exposure_setting(m: f64) -> f64 {
    m.max(EXPOSURE_MIN).log2()
}

/// The smallest output side.
pub const MIN_SIDE: u32 = 16;

/// Bytes the renderer keeps per output pixel (renderer.rs `resize`): accumulation 16, denoise
/// guides 32 and two denoise buffers 16 each, the 8-bit output 4, bloom at a sixteenth.
const BYTES_PER_PIXEL: u64 = 16 + 32 + 16 + 16 + 4 + 3;
/// The largest single buffer per pixel (the denoise guides): what the GPU's buffer limit caps.
const LARGEST_BUFFER_PER_PIXEL: u64 = 32;

/// Before the GPU is known (tests, or a limit of 0): the common desktop limits.
static MAX_SIDE: AtomicU64 = AtomicU64::new(16384);
static MAX_BUFFER: AtomicU64 = AtomicU64::new(1 << 31);

/// What the GPU allows: its largest 2D texture side and its largest storage buffer.
pub fn set_gpu_limits(max_texture_side: u32, max_buffer_bytes: u64) {
    if max_texture_side > 0 {
        MAX_SIDE.store(max_texture_side as u64, Ordering::Relaxed);
    }
    if max_buffer_bytes > 0 {
        MAX_BUFFER.store(max_buffer_bytes, Ordering::Relaxed);
    }
}

pub fn max_side() -> u32 {
    MAX_SIDE.load(Ordering::Relaxed).clamp(MIN_SIDE as u64, u32::MAX as u64) as u32
}

pub fn max_pixels() -> u64 {
    (MAX_BUFFER.load(Ordering::Relaxed) / LARGEST_BUFFER_PER_PIXEL).max(MIN_SIDE as u64 * MIN_SIDE as u64)
}

/// "1080x1920", "1080 x 1920", "1080×1920" or "1080X1920": the two sides, both whole numbers
/// above 0. Anything else is None.
pub fn parse_size(text: &str) -> Option<(u32, u32)> {
    let t = text.trim().replace(['×', 'X'], "x");
    let (a, b) = t.split_once('x')?;
    let side = |s: &str| s.trim().parse::<u32>().ok().filter(|&v| v > 0);
    Some((side(a)?, side(b)?))
}

pub fn size_text(w: u32, h: u32) -> String {
    format!("{w}x{h}")
}

/// A size brought within `MIN_SIDE`..`max_side` per side and `max_pixels` in all, with a
/// message saying what was changed (None when it fits as asked).
pub fn fit_size(w: u32, h: u32) -> (u32, u32, Option<String>) {
    fit_size_within(w, h, max_side(), max_pixels())
}

fn fit_size_within(w: u32, h: u32, max_side: u32, max_pixels: u64) -> (u32, u32, Option<String>) {
    let (mut fw, mut fh) = (w.clamp(MIN_SIDE, max_side), h.clamp(MIN_SIDE, max_side));
    let mut why = None;
    if fw != w || fh != h {
        why = Some(if w < MIN_SIDE || h < MIN_SIDE { format!("each side is at least {MIN_SIDE}") } else { format!("this GPU allows at most {max_side} per side") });
    }
    if fw as u64 * fh as u64 > max_pixels {
        // Smaller in proportion, so the shape stays.
        let k = (max_pixels as f64 / (fw as f64 * fh as f64)).sqrt();
        fw = ((fw as f64 * k).floor() as u32).max(MIN_SIDE);
        fh = ((fh as f64 * k).floor() as u32).max(MIN_SIDE);
        while fw as u64 * fh as u64 > max_pixels {
            if fw >= fh { fw -= 1 } else { fh -= 1 }
        }
        why = Some(format!("this GPU allows at most {:.0} megapixels", max_pixels as f64 / 1e6));
    }
    let note = why.map(|why| format!("Output size {} × {} is too {}: {why}, so it is {fw} × {fh}", w, h, if fw < w.max(MIN_SIDE) || fh < h.max(MIN_SIDE) { "large" } else { "small" }));
    (fw, fh, note)
}

/// Graphics memory the renderer needs for a size, in bytes (roughly).
pub fn gpu_bytes(w: u32, h: u32) -> u64 {
    w as u64 * h as u64 * BYTES_PER_PIXEL
}

/// A note for a size that needs a lot of graphics memory (over 1 GB), or an odd side (the MP4
/// gets a one-pixel black edge, as H.264 needs even sizes; the PNGs are exact).
pub fn size_note(w: u32, h: u32) -> Option<String> {
    let mut notes = vec![];
    let gb = gpu_bytes(w, h) as f64 / 1e9;
    if gb >= 1.0 {
        notes.push(format!("Needs about {gb:.1} GB of graphics memory"));
    }
    if w % 2 == 1 || h % 2 == 1 {
        notes.push("Odd size: the MP4 of an animation gets a 1-pixel black edge (videos need even sizes); the PNGs are exact".to_string());
    }
    (!notes.is_empty()).then(|| notes.join(". "))
}

/// A setting's value as the user sees it (the assistant's list_settings).
pub fn shown(key: &str, v: &Value) -> Value {
    match key {
        EXPOSURE => v.as_f64().map(|ev| json!(exposure_shown(ev))).unwrap_or_else(|| v.clone()),
        _ => v.clone(),
    }
}

/// A value the user (the assistant's set_settings) gave, as the setting keeps it, with a note
/// when it was brought into range; Err when it can't be used at all.
pub fn from_user(key: &str, v: &Value) -> Result<(Value, Option<String>), String> {
    match key {
        EXPOSURE => {
            let m = v.as_f64().filter(|m| m.is_finite() && *m > 0.0).ok_or_else(|| format!("{EXPOSURE} is MagicaVoxel's exposure, a number above 0 (1 = as rendered, 2 = twice as bright); got {v}"))?;
            let kept = m.clamp(EXPOSURE_MIN, EXPOSURE_MAX);
            let note = (kept != m).then(|| format!("Exposure {m} is outside {EXPOSURE_MIN}-{EXPOSURE_MAX}, so it is {kept}"));
            Ok((json!(exposure_setting(kept)), note))
        }
        RESOLUTION => {
            let (w, h) = match v {
                Value::String(t) => parse_size(t),
                Value::Array(a) if a.len() == 2 => a[0].as_u64().zip(a[1].as_u64()).filter(|&(w, h)| w > 0 && h > 0 && w <= u32::MAX as u64 && h <= u32::MAX as u64).map(|(w, h)| (w as u32, h as u32)),
                _ => None,
            }
            .ok_or_else(|| format!("{RESOLUTION} is the output size as \"WIDTHxHEIGHT\" in pixels, e.g. \"1080x1920\" or \"1500x1000\"; got {v}"))?;
            let (w, h, note) = fit_size(w, h);
            Ok((json!(size_text(w, h)), note))
        }
        _ => Ok((v.clone(), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_is_magicavoxels_multiplier() {
        // MagicaVoxel's default 1 is 0 EV; Tim's 2 is +1 EV, not +2.
        assert_eq!(exposure_setting(1.0), 0.0);
        assert_eq!(exposure_setting(2.0), 1.0);
        assert_eq!(exposure_setting(4.0), 2.0);
        assert_eq!(exposure_shown(0.0), 1.0);
        assert_eq!(exposure_shown(1.0), 2.0);
        assert_eq!(exposure_shown(-1.0), 0.5);
        // Round trips show the number typed, as the file would store it.
        for m in [0.01, 0.3, 1.0, 1.3, 2.0, 2.5, 7.77, 16.0] {
            assert_eq!(exposure_shown(exposure_setting(m)), m, "{m}");
        }
        // 0 or below can't be a number of stops: kept at the smallest.
        assert_eq!(exposure_setting(0.0), EXPOSURE_MIN.log2());
        assert!(exposure_setting(-3.0).is_finite());
    }

    #[test]
    fn exposure_from_the_assistant() {
        assert_eq!(from_user(EXPOSURE, &json!(2)).unwrap(), (json!(1.0), None));
        assert_eq!(from_user(EXPOSURE, &json!(1)).unwrap(), (json!(0.0), None));
        let (v, note) = from_user(EXPOSURE, &json!(100)).unwrap();
        assert_eq!(v, json!(4.0));
        assert!(note.unwrap().contains("16"));
        for bad in [json!(0), json!(-1), json!("bright"), json!(null)] {
            assert!(from_user(EXPOSURE, &bad).is_err(), "{bad}");
        }
        assert_eq!(shown(EXPOSURE, &json!(1.0)), json!(2.0));
        assert_eq!(shown(EXPOSURE, &json!(0.0)), json!(1.0));
        // Other settings pass through as they are.
        assert_eq!(shown("cam.yaw", &json!(12)), json!(12));
        assert_eq!(from_user("cam.yaw", &json!(12)).unwrap(), (json!(12), None));
    }

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_size("1080x1920"), Some((1080, 1920)));
        assert_eq!(parse_size(" 1500 x 1000 "), Some((1500, 1000)));
        assert_eq!(parse_size("1500×1000"), Some((1500, 1000)));
        assert_eq!(parse_size("1500X1000"), Some((1500, 1000)));
        assert_eq!(parse_size("17x23"), Some((17, 23)));
        for bad in ["", "1080", "x1920", "1080x", "0x100", "100x0", "-5x100", "10.5x20", "axb", "1080x1920x3", "viewport"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
        assert_eq!(size_text(1500, 1000), "1500x1000");
    }

    #[test]
    fn sizes_are_brought_into_range() {
        // Fits: as asked, no message.
        assert_eq!(fit_size_within(1500, 1000, 16384, 1 << 26), (1500, 1000, None));
        assert_eq!(fit_size_within(16, 16, 16384, 1 << 26), (16, 16, None));
        assert_eq!(fit_size_within(16384, 16, 16384, 1 << 26), (16384, 16, None));
        // Too small.
        let (w, h, note) = fit_size_within(4, 100, 16384, 1 << 26);
        assert_eq!((w, h), (16, 100));
        assert!(note.unwrap().contains("too small"));
        // A side past the texture limit.
        let (w, h, note) = fit_size_within(20000, 1000, 16384, 1 << 30);
        assert_eq!((w, h), (16384, 1000));
        assert!(note.unwrap().contains("16384 per side"));
        // Too many pixels: smaller in proportion, within the cap.
        let (w, h, note) = fit_size_within(16000, 9000, 16384, 50_000_000);
        assert!(w as u64 * h as u64 <= 50_000_000 && w > 9000 && h > 5000, "{w} {h}");
        assert!(((w as f64 / h as f64) - 16.0 / 9.0).abs() < 0.01);
        assert!(note.unwrap().contains("megapixels"));
    }

    #[test]
    fn resolution_from_the_assistant() {
        assert_eq!(from_user(RESOLUTION, &json!("1500 x 1000")).unwrap(), (json!("1500x1000"), None));
        assert_eq!(from_user(RESOLUTION, &json!([800, 600])).unwrap(), (json!("800x600"), None));
        assert_eq!(from_user(RESOLUTION, &json!("1080x1920")).unwrap(), (json!("1080x1920"), None));
        let (v, note) = from_user(RESOLUTION, &json!("8x8")).unwrap();
        assert_eq!((v, note.is_some()), (json!("16x16"), true));
        for bad in [json!("big"), json!(1080), json!([1, 2, 3]), json!([0, 5]), json!(null)] {
            assert!(from_user(RESOLUTION, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_renderer_reads_a_custom_size() {
        // prism render --set out.resolution=WxH and the farm worker read it with output_size.
        let mut s = magic_prism::settings::Snapshot(Default::default());
        s.set(RESOLUTION, json!("1500x1001"));
        s.set("out.previewScale", json!(1.0));
        assert_eq!(magic_prism::settings::output_size(&s), (1500, 1001));
        s.set("out.previewScale", json!(0.5));
        assert_eq!(magic_prism::settings::output_size(&s), (750, 501));
    }

    #[test]
    fn notes_for_big_and_odd_sizes() {
        assert_eq!(size_note(1080, 1920), None);
        assert!(size_note(1081, 1920).unwrap().contains("Odd"));
        assert!(size_note(8000, 8000).unwrap().contains("GB"));
    }
}
