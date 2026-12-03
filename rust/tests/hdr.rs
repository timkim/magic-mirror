//! Radiance .hdr reading: the Rust side of test/hdr.test.ts. The renderer crate only reads
//! .hdr files, so the RLE writer the TypeScript test used (src/render/hdr.ts `writeHdr`) lives
//! here as a test helper.

mod support;

use magic_prism::hdr::{downsample, load_environment, parse, sampling_table, HdrImage};

/// RGB floats -> shared-exponent RGBE bytes.
fn rgbe(rgb: [f32; 3]) -> [u8; 4] {
    let m = rgb[0].max(rgb[1]).max(rgb[2]);
    if m < 1e-32 {
        return [0; 4];
    }
    let e = ((m as f64).log2() + 1e-9).ceil() as i32;
    let s = 256.0 / 2f64.powi(e);
    let b = |v: f32| (v as f64 * s).floor().min(255.0) as u8;
    [b(rgb[0]), b(rgb[1]), b(rgb[2]), (e + 128) as u8]
}

/// A new-style run-length encoded .hdr: each scanline starts 2, 2, width (big endian), then the
/// four channels one after another as runs (128 + n, value) and literals (n, bytes...).
fn write_hdr(img: &HdrImage) -> Vec<u8> {
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {} +X {}\n", img.height, img.width).into_bytes();
    let w = img.width;
    for y in 0..img.height {
        let px: Vec<[u8; 4]> = (0..w).map(|x| rgbe([0, 1, 2].map(|c| img.rgb[(y * w + x) * 3 + c]))).collect();
        out.extend_from_slice(&[2, 2, (w >> 8) as u8, w as u8]);
        for ch in 0..4 {
            let c: Vec<u8> = px.iter().map(|p| p[ch]).collect();
            let mut x = 0;
            while x < w {
                let mut run = 1;
                while x + run < w && run < 127 && c[x + run] == c[x] {
                    run += 1;
                }
                if run >= 3 {
                    out.extend_from_slice(&[128 + run as u8, c[x]]);
                    x += run;
                    continue;
                }
                let start = x;
                while x < w && x - start < 128 && !(x + 2 < w && c[x] == c[x + 1] && c[x] == c[x + 2]) {
                    x += 1;
                }
                out.push((x - start) as u8);
                out.extend_from_slice(&c[start..x]);
            }
        }
    }
    out
}

/// An uncompressed .hdr (scanlines under 8 pixels wide are never run-length encoded).
fn flat_hdr(width: usize, height: usize, px: &[[u8; 4]]) -> Vec<u8> {
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n").into_bytes();
    px.iter().for_each(|p| out.extend_from_slice(p));
    out
}

#[test]
fn reads_rle_encoded_rgbe_within_1_percent() {
    let (w, h) = (64, 8);
    let mut rgb = vec![0f32; w * h * 3];
    for i in 0..w * h {
        rgb[i * 3] = (i % w) as f32 / 8.0;
        rgb[i * 3 + 1] = 0.5;
        rgb[i * 3 + 2] = if i < 20 { 40.0 } else { 0.01 };
    }
    let bytes = write_hdr(&HdrImage { width: w, height: h, rgb: rgb.clone() });
    // The helper really does run-length encode: far smaller than 4 bytes a pixel.
    assert!(bytes.len() < w * h * 4, "{} bytes", bytes.len());
    let back = parse(&bytes).unwrap();
    assert_eq!((back.width, back.height), (w, h));
    for i in 0..rgb.len() {
        let p = i - i % 3;
        let max = rgb[p].max(rgb[p + 1]).max(rgb[p + 2]);
        assert!((back.rgb[i] - rgb[i]).abs() <= max * 0.01 + 1e-6, "value {i}: {} vs {}", back.rgb[i], rgb[i]);
    }
}

/// RGBE: value = mantissa × 2^(exponent − 136); exponent 0 is black whatever the mantissa.
#[test]
fn reads_uncompressed_rgbe() {
    let img = parse(&flat_hdr(2, 2, &[[128, 64, 0, 129], [128, 128, 128, 128], [255, 0, 0, 136], [9, 9, 9, 0]])).unwrap();
    assert_eq!((img.width, img.height), (2, 2));
    assert_eq!(img.rgb, [1.0, 0.5, 0.0, 0.5, 0.5, 0.5, 255.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn rejects_other_files_and_truncated_ones() {
    assert!(parse(b"VOX \x00").is_err());
    assert!(parse(b"#?RADIANCE\nFORMAT=32-bit_rle_xyze\n\n-Y 1 +X 1\n\x00\x00\x00\x00").is_err());
    assert!(parse(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n+Y 1 +X 1\n\x00\x00\x00\x00").is_err());
    let mut cut = flat_hdr(2, 2, &[[1, 1, 1, 128]; 4]);
    cut.truncate(cut.len() - 3);
    assert!(parse(&cut).is_err());
}

/// Downsampling averages whole blocks of pixels (here 2 × 2 to fit a width of 2).
#[test]
fn downsamples_by_averaging() {
    let img = HdrImage { width: 4, height: 2, rgb: vec![1., 1., 1., 3., 3., 3., 0., 0., 0., 0., 0., 0., 1., 1., 1., 3., 3., 3., 0., 0., 0., 0., 0., 0.] };
    let d = downsample(&img, 2);
    assert_eq!((d.width, d.height), (2, 1));
    assert_eq!(d.rgb, [2., 2., 2., 0., 0., 0.]);
    // Already small enough: unchanged.
    let same = downsample(&img, 4);
    assert_eq!((same.width, same.height, &same.rgb), (4, 2, &img.rgb));
}

/// The sky texture is RGBA half floats: 1.0 is 0x3c00, 0.5 is 0x3800, 2.0 is 0x4000, and alpha
/// is always 1.
#[test]
fn converts_to_half_floats() {
    let env = load_environment(&flat_hdr(2, 1, &[[128, 64, 0, 129], [128, 0, 0, 130]])).unwrap();
    assert_eq!((env.width, env.height), (2, 1));
    assert_eq!(env.data, [0x3c00, 0x3800, 0, 0x3c00, 0x4000, 0, 0, 0x3c00]);
}

/// The sampling table (row CDF, per-row CDFs, per-pixel probability) aims at the bright part
/// of the sky: its CDFs end at 1 and the probabilities average 1.
#[test]
fn sampling_table_follows_brightness() {
    let (w, h) = (8, 4);
    let mut rgb = vec![0.01f32; w * h * 3];
    let sun = (1 * w + 5) * 3;
    rgb[sun..sun + 3].fill(500.0);
    let (tw, th, t) = sampling_table(&HdrImage { width: w, height: h, rgb }, 256);
    assert_eq!((tw, th), (w, h));
    assert_eq!(t.len(), h + 1 + h * (w + 1) + w * h);
    assert_eq!(t[0], 0.0);
    assert!((t[h] - 1.0).abs() < 1e-6);
    for y in 0..h {
        assert!((t[h + 1 + y * (w + 1) + w] - 1.0).abs() < 1e-6, "row {y}");
    }
    let pdf = &t[h + 1 + h * (w + 1)..];
    assert!((pdf.iter().sum::<f32>() / (w * h) as f32 - 1.0).abs() < 1e-4);
    let brightest = pdf.iter().cloned().fold(0.0, f32::max);
    assert_eq!(pdf[1 * w + 5], brightest);
    assert!(brightest > 0.9 * (w * h) as f32);
}

/// The repository's test sky loads.
#[test]
fn loads_the_test_sky() {
    let bytes = std::fs::read(support::repo_root().join("test-scenes/test-sky.hdr")).unwrap();
    let img = parse(&bytes).unwrap();
    assert!(img.width == 2 * img.height && img.rgb.len() == img.width * img.height * 3);
    assert!(img.rgb.iter().all(|v| v.is_finite() && *v >= 0.0));
    let env = load_environment(&bytes).unwrap();
    assert_eq!(env.data.len(), (env.width * env.height * 4) as usize);
    assert!(env.sample_w <= 256);
}
