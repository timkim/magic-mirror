//! Colour grades: 3D lookup tables from `.cube` files, kept inside the scene's settings
//! (`post.lut`) so a farm PC needs nothing else.
//!
//! The setting is JSON: {"name", "size": N, "data"} and "min"/"max" when the file has a DOMAIN of
//! its own. "data" has two base64 characters (12 bits: 1/4095 steps, finer than the picture's
//! 1/255) for each of the N x N x N x 3 numbers, red changing fastest, as in the file.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// The most points a side that are kept; a bigger table is resampled to this.
pub const MAX_SIZE: usize = 33;
/// Files bigger than this are refused unread (a table of 129 points a side is about 60 MB).
pub const MAX_FILE: u64 = 80 * 1024 * 1024;
const TOP: f64 = 4095.0;
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub name: String,
    pub size: usize,
    /// The input colours the table's first and last points stand for (DOMAIN_MIN, DOMAIN_MAX).
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// size^3 colours of 0-4095, red fastest.
    pub data: Vec<[u16; 3]>,
}

/// A name fit to be kept in a setting and shown in a row.
fn tidy_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || c == '|' { ' ' } else { c }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

/// The colour at `at` (0-1 across the table) between the eight points around it.
fn trilinear(size: usize, at: [f64; 3], get: impl Fn(usize) -> [f64; 3]) -> [f64; 3] {
    let p = at.map(|v| v.clamp(0.0, 1.0) * (size - 1) as f64);
    let lo = p.map(|v| (v.floor() as usize).min(size - 2));
    let f = [0, 1, 2].map(|i| p[i] - lo[i] as f64);
    let mut out = [0.0; 3];
    for c in 0..8 {
        let o = [c & 1, c >> 1 & 1, c >> 2 & 1];
        let w: f64 = (0..3).map(|i| if o[i] == 1 { f[i] } else { 1.0 - f[i] }).product();
        let v = get((lo[0] + o[0]) + size * ((lo[1] + o[1]) + size * (lo[2] + o[2])));
        (0..3).for_each(|i| out[i] += w * v[i]);
    }
    out
}

/// Read a `.cube` file's text. `fallback`: the name when it has no TITLE. Returns the table and,
/// when it was changed to fit, a sentence about that.
pub fn parse_cube(text: &str, fallback: &str) -> Result<(Lut, Option<String>), String> {
    let mut size = None::<usize>;
    let (mut min, mut max) = ([0.0; 3], [1.0; 3]);
    let mut name = String::new();
    let mut rows: Vec<[f64; 3]> = vec![];
    for (n, line) in text.trim_start_matches('\u{feff}').lines().flat_map(|l| l.split('\r')).enumerate() {
        let line = line.trim();
        let at = |what: &str| format!("line {}: {what}", n + 1);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let word = line.split_whitespace().next().unwrap_or("");
        if word.eq_ignore_ascii_case("TITLE") {
            let rest = line[word.len()..].trim();
            name = tidy_name(rest.strip_prefix('"').map_or(rest, |r| r.split('"').next().unwrap_or("")));
            continue;
        }
        let line = line.split('#').next().unwrap_or("");
        let numbers = |s: &str| s.split_whitespace().map(|w| w.parse::<f64>().ok().filter(|v| v.is_finite())).collect::<Option<Vec<f64>>>();
        if word.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let rest = numbers(&line[word.len()..]);
            let three = || rest.as_ref().filter(|r| r.len() == 3).map(|r| [r[0], r[1], r[2]]);
            match word.to_ascii_uppercase().as_str() {
                "LUT_3D_SIZE" => {
                    let v = rest.as_ref().filter(|r| r.len() == 1 && r[0].fract() == 0.0).map(|r| r[0]).ok_or_else(|| at("LUT_3D_SIZE needs a whole number"))?;
                    if !(2.0..=256.0).contains(&v) {
                        return Err(at("LUT_3D_SIZE must be 2 to 256"));
                    }
                    size = Some(v as usize);
                }
                "LUT_1D_SIZE" => return Err("it is a 1D table (curves only); a 3D one (LUT_3D_SIZE) is needed".into()),
                "DOMAIN_MIN" => min = three().ok_or_else(|| at("DOMAIN_MIN needs three numbers"))?,
                "DOMAIN_MAX" => max = three().ok_or_else(|| at("DOMAIN_MAX needs three numbers"))?,
                "LUT_3D_INPUT_RANGE" => {
                    let r = rest.as_ref().filter(|r| r.len() == 2).ok_or_else(|| at("LUT_3D_INPUT_RANGE needs two numbers"))?;
                    (min, max) = ([r[0]; 3], [r[1]; 3]);
                }
                // (Anything else a program adds about itself.)
                _ => {}
            }
            continue;
        }
        match numbers(line) {
            Some(r) if r.len() == 3 => rows.push([r[0], r[1], r[2]]),
            _ => return Err(at("expected three numbers")),
        }
        if rows.len() > size.map_or(256 * 256 * 256, |s| s * s * s) {
            break;
        }
    }
    let size = size.ok_or("it has no LUT_3D_SIZE line, so it isn't a 3D .cube table")?;
    let want = size * size * size;
    if rows.len() != want {
        return Err(if rows.len() > want { format!("its size is {size}, which is {want} rows of colours, but it has more") } else { format!("its size is {size}, which is {want} rows of colours, but it has {}", rows.len()) });
    }
    if (0..3).any(|i| max[i] <= min[i]) {
        return Err("its DOMAIN_MAX isn't above its DOMAIN_MIN".into());
    }
    let mut note = None;
    let kept = size.min(MAX_SIZE);
    if kept != size {
        let step = |i: usize| i as f64 / (kept - 1) as f64;
        rows = (0..kept * kept * kept).map(|i| trilinear(size, [step(i % kept), step(i / kept % kept), step(i / kept / kept)], |k| rows[k])).collect();
        note = Some(format!("it was {size} points a side: resampled to {kept}, the most that is kept with a scene"));
    }
    if name.is_empty() {
        name = tidy_name(fallback);
    }
    let data = rows.iter().map(|r| r.map(|v| (v.clamp(0.0, 1.0) * TOP).round() as u16)).collect();
    Ok((Lut { name, size: kept, min, max, data }, note))
}

/// Read a `.cube` file (see `parse_cube`).
pub fn read_cube(path: &std::path::Path) -> Result<(Lut, Option<String>), String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_FILE {
        return Err("too big for a .cube file".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    parse_cube(&String::from_utf8_lossy(&bytes), &path.file_stem().unwrap_or_default().to_string_lossy())
}

impl Lut {
    /// The text of the `post.lut` setting.
    pub fn to_setting(&self) -> String {
        let data: String = self.data.iter().flatten().flat_map(|v| [DIGITS[(v >> 6 & 63) as usize] as char, DIGITS[(v & 63) as usize] as char]).collect();
        let mut out = json!({ "name": self.name, "size": self.size, "data": data });
        if self.min != [0.0; 3] || self.max != [1.0; 3] {
            out["min"] = json!(self.min);
            out["max"] = json!(self.max);
        }
        out.to_string()
    }

    /// The table in a `post.lut` setting; None if there is none or it is damaged.
    pub fn from_setting(text: &str) -> Option<Lut> {
        let v: Value = serde_json::from_str(text).ok()?;
        let size = v["size"].as_u64().filter(|s| (2..=MAX_SIZE as u64).contains(s))? as usize;
        let digit = |b: u8| match b {
            b'A'..=b'Z' => Some((b - b'A') as u16),
            b'a'..=b'z' => Some((b - b'a') as u16 + 26),
            b'0'..=b'9' => Some((b - b'0') as u16 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        };
        let digits: Vec<u16> = v["data"].as_str()?.bytes().map(digit).collect::<Option<_>>()?;
        if digits.len() != size * size * size * 6 {
            return None;
        }
        let ends = |k: &str, d: f64| match v[k].as_array() {
            Some(a) if a.len() == 3 => [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(d)),
            _ => [d; 3],
        };
        let (min, max) = (ends("min", 0.0), ends("max", 1.0));
        if (0..3).any(|i| max[i] <= min[i]) {
            return None;
        }
        let data = digits.chunks_exact(6).map(|c| [0, 2, 4].map(|i| c[i] << 6 | c[i + 1])).collect();
        Some(Lut { name: v["name"].as_str().unwrap_or("LUT").into(), size, min, max, data })
    }

    /// The name in a `post.lut` setting, without reading the table.
    pub fn name_in(text: &str) -> Option<String> {
        cached(text).map(|l| l.name.clone())
    }

    /// The graded colour of a displayed one, as finish.wgsl works it out.
    pub fn sample(&self, c: [f64; 3]) -> [f64; 3] {
        let at = [0, 1, 2].map(|i| (c[i] - self.min[i]) / (self.max[i] - self.min[i]));
        trilinear(self.size, at, |k| self.data[k].map(|v| v as f64 / TOP))
    }

    /// The table for the shader: one vec4 a point, 0-1.
    pub fn table(&self) -> Vec<[f32; 4]> {
        self.data.iter().map(|c| [c[0] as f32 / TOP as f32, c[1] as f32 / TOP as f32, c[2] as f32 / TOP as f32, 0.0]).collect()
    }
}

/// `Lut::from_setting`, remembering the last one: the app asks on every refresh.
pub fn cached(text: &str) -> Option<Arc<Lut>> {
    static LAST: Mutex<Option<(String, Arc<Lut>)>> = Mutex::new(None);
    if text.is_empty() {
        return None;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, l)) = &*last {
        if t == text {
            return Some(l.clone());
        }
    }
    let lut = Arc::new(Lut::from_setting(text)?);
    *last = Some((text.into(), lut.clone()));
    Some(lut)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of `n` points a side of f, as a .cube file's rows.
    fn rows(n: usize, f: impl Fn([f64; 3]) -> [f64; 3]) -> String {
        let s = |i: usize| i as f64 / (n - 1) as f64;
        (0..n * n * n).map(|i| f([s(i % n), s(i / n % n), s(i / n / n)])).map(|c| format!("{:.6} {:.6} {:.6}\n", c[0], c[1], c[2])).collect()
    }

    #[test]
    fn a_messy_file_reads_the_same_as_a_tidy_one() {
        let table = rows(2, |c| [c[2], c[0], c[1] * 0.5]);
        let tidy = parse_cube(&format!("LUT_3D_SIZE 2\n{table}"), "Warm").unwrap().0;
        assert_eq!((tidy.name.as_str(), tidy.size, tidy.data[1], tidy.data[4]), ("Warm", 2, [0, 4095, 0], [4095, 0, 0]));
        let spaced = table.replace(' ', " \t  ").replace('\n', "  # a colour\n\n");
        let messy = format!("\u{feff}# made by hand\n\nTITLE \"Teal | and #orange\"\n  lut_3d_size   2  \nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1.0 1.0 1.0\nLUT_IN_VIDEO_RANGE\n{spaced}\n\n# end").replace('\n', "\r\n");
        let (messy, note) = parse_cube(&messy, "x").unwrap();
        assert_eq!((messy.name.as_str(), &messy.data, note), ("Teal and #orange", &tidy.data, None));
        // Old Mac line ends, numbers with exponents and signs, and values past the ends.
        let odd = "LUT_3D_SIZE 2\r+0 -0 0\r1e0 0 0\r0 1 0\r1 1 0\r0 0 1\r1 0 1\r-0.2 1 1\r1.5 1.0E+0 1";
        assert_eq!(parse_cube(odd, "x").unwrap().0.data[6..], [[0, 4095, 4095], [4095; 3]]);
    }

    #[test]
    fn a_domain_moves_the_ends() {
        let (l, _) = parse_cube(&format!("LUT_3D_SIZE 3\nDOMAIN_MIN -1 0 0\nDOMAIN_MAX 1 2 1\n{}", rows(3, |c| c)), "d").unwrap();
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
        assert!(near(l.sample([0.0, 1.0, 0.25]), [0.5, 0.5, 0.25]));
        assert_eq!(Lut::from_setting(&l.to_setting()).unwrap(), l);
        let r = parse_cube(&format!("LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 2\n{}", rows(2, |c| c)), "d").unwrap().0;
        assert_eq!(r.max, [2.0; 3]);
    }

    #[test]
    fn bad_files_say_what_is_wrong() {
        let e = |t: &str| parse_cube(t, "x").unwrap_err();
        let two = rows(2, |c| c);
        assert!(e("").contains("no LUT_3D_SIZE"));
        assert!(e(&two).contains("no LUT_3D_SIZE"));
        assert!(e(&format!("LUT_3D_SIZE 3\n{two}")).contains("27 rows of colours, but it has 8"));
        assert!(e(&format!("LUT_3D_SIZE 2\n{two}0 0 0\n")).contains("has more"));
        assert!(e("LUT_1D_SIZE 16\n").contains("1D"));
        assert!(e("LUT_3D_SIZE two").contains("line 1"));
        assert!(e("LUT_3D_SIZE 1").contains("2 to 256"));
        assert!(e("LUT_3D_SIZE 2\n0 0 0\n0 0\n").contains("line 3"));
        assert!(e("LUT_3D_SIZE 2\n0,1 0,2 0,3\n").contains("line 2"));
        assert!(e(&format!("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0\n{two}")).contains("DOMAIN_MIN"));
        assert!(e(&format!("LUT_3D_SIZE 2\nDOMAIN_MAX 0 1 1\n{two}")).contains("isn't above"));
    }

    #[test]
    fn a_big_table_is_resampled_and_survives_the_setting() {
        let f = |c: [f64; 3]| [c[0] * c[0], 1.0 - c[1], c[2]];
        let (l, note) = parse_cube(&format!("LUT_3D_SIZE 40\n{}", rows(40, f)), "big").unwrap();
        assert_eq!(l.size, MAX_SIZE);
        assert!(note.unwrap().contains("40"));
        for c in [[0.0, 0.0, 0.0], [0.3, 0.7, 0.11], [1.0, 0.5, 0.9]] {
            let (got, want) = (l.sample(c), f(c));
            assert!((0..3).all(|i| (got[i] - want[i]).abs() < 2e-3), "{c:?}: {got:?} {want:?}");
        }
        let text = l.to_setting();
        assert!(text.len() < 33 * 33 * 33 * 6 + 60, "{}", text.len());
        assert_eq!(Lut::from_setting(&text).unwrap(), l);
        assert_eq!(cached(&text).unwrap().name, "big");
        assert!(Lut::from_setting(&text[..text.len() - 9]).is_none() && Lut::from_setting("").is_none() && Lut::from_setting("{}").is_none());
        assert!(Lut::from_setting(&text.replacen("33", "32", 1)).is_none());
    }
}
