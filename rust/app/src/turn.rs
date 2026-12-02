//! Turning voxels by any angle, kept editable: a turn remembers the model as it was before the
//! first turn (and which voxels turn), so every new angle is worked out from that original rather
//! than from the last result, and nothing degrades however often you change it. Any other edit to
//! the model ends it (the next turn starts from the model as it is then). Magic Mirror saves open
//! turns in its sidecar file so they stay editable after closing.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// The model (index into the file's models).
    pub model: usize,
    /// Degrees about X, then Y, then Z, through the centre of what turns.
    pub angles: [f64; 3],
    pub smooth: bool,
    /// The whole model turns (and grows to fit); otherwise just `base`, clipped to the model.
    pub whole: bool,
    /// The model before the first turn: its size and voxels (x, y, z, colour).
    pub size: [i32; 3],
    pub before: Vec<[i32; 4]>,
    /// The cells that turn (all of `before` when `whole`).
    pub base: Vec<[i32; 3]>,
    /// Fingerprint of the model the last turn produced: if the model still matches, the turn
    /// is still open.
    pub result: u64,
}

/// A fingerprint of a model's size and voxels (order doesn't matter).
pub fn fingerprint(size: [i32; 3], voxels: &[[u8; 4]]) -> u64 {
    let mut v: Vec<u32> = voxels.iter().map(|v| u32::from_le_bytes(*v)).collect();
    v.sort_unstable();
    // FNV-1a.
    let mut h: u64 = 0xcbf29ce484222325;
    for x in size.iter().map(|&s| s as u32).chain(v) {
        for b in x.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// Rotation matrix for X, then Y, then Z (degrees).
pub fn matrix(a: [f64; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = a[0].to_radians().sin_cos();
    let (sy, cy) = a[1].to_radians().sin_cos();
    let (sz, cz) = a[2].to_radians().sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mul(rz, mul(ry, rx))
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn apply(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// What a turn gives: the model's new size and voxels, and the cells the turned voxels landed in.
pub struct Outcome {
    pub size: [i32; 3],
    pub voxels: Vec<[u8; 4]>,
    pub landed: Vec<[i32; 3]>,
}

/// Turn `t`'s voxels by `angles` from its original. Each cell of the result looks up where it
/// came from (so there are no holes); `smooth` samples 27 points per cell and keeps the cell when
/// most of them land on voxels, which rounds off the stair steps. A whole-model turn grows the
/// model around its centre (up to 256 a side) so nothing is cut off; the model's transform stays
/// the same, so the voxels that don't move stay put in the world.
pub fn turn(t: &Turn, angles: [f64; 3], smooth: bool) -> Outcome {
    let colour: HashMap<[i32; 3], u8> = t.before.iter().map(|v| ([v[0], v[1], v[2]], v[3] as u8)).collect();
    let base: HashMap<[i32; 3], u8> = t.base.iter().filter_map(|p| colour.get(p).map(|&c| (*p, c))).collect();
    let mut size = t.size;
    if base.is_empty() {
        let voxels = t.before.iter().map(|v| [v[0] as u8, v[1] as u8, v[2] as u8, v[3] as u8]).collect();
        return Outcome { size, voxels, landed: vec![] };
    }
    let lo = [0, 1, 2].map(|i| base.keys().map(|p| p[i]).min().unwrap());
    let hi = [0, 1, 2].map(|i| base.keys().map(|p| p[i]).max().unwrap());
    let c = [0, 1, 2].map(|i| (lo[i] + hi[i] + 1) as f64 / 2.0);
    let r = matrix(angles);
    let back = [0, 1, 2].map(|i| [0, 1, 2].map(|j| r[j][i]));
    // Bounds of the turned box.
    let (mut olo, mut ohi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for k in 0..8 {
        let corner = [0, 1, 2].map(|i| if k >> i & 1 == 1 { (hi[i] + 1) as f64 } else { lo[i] as f64 } - c[i]);
        let w = apply(&r, corner);
        for i in 0..3 {
            olo[i] = olo[i].min(w[i] + c[i]);
            ohi[i] = ohi[i].max(w[i] + c[i]);
        }
    }
    let olo = olo.map(|v| (v + 1e-6).floor() as i32);
    let ohi = ohi.map(|v| (v - 1e-6).ceil() as i32 - 1);
    // Grow a whole model around its centre: shifting voxels by floor(new/2) - floor(old/2)
    // keeps them in place in the world without touching the transform.
    let mut off = [0; 3];
    if t.whole {
        for i in 0..3 {
            let mut n = t.size[i];
            while n < 256 {
                let o = n / 2 - t.size[i] / 2;
                if olo[i] + o >= 0 && ohi[i] + o < n {
                    break;
                }
                n += 1;
            }
            size[i] = n;
            off[i] = n / 2 - t.size[i] / 2;
        }
    }
    let steps: &[f64] = if smooth { &[1.0 / 6.0, 0.5, 5.0 / 6.0] } else { &[0.5] };
    let need = if smooth { 14 } else { 1 };
    let mut out: HashMap<[i32; 3], u8> = HashMap::new();
    for z in olo[2]..=ohi[2] {
        for y in olo[1]..=ohi[1] {
            for x in olo[0]..=ohi[0] {
                let mut hits: Vec<u8> = vec![];
                for &dz in steps {
                    for &dy in steps {
                        for &dx in steps {
                            let p = [x as f64 + dx - c[0], y as f64 + dy - c[1], z as f64 + dz - c[2]];
                            let s = apply(&back, p);
                            let cell = [0, 1, 2].map(|i| (s[i] + c[i]).floor() as i32);
                            if let Some(&col) = base.get(&cell) {
                                hits.push(col);
                            }
                        }
                    }
                }
                if hits.len() >= need {
                    // The most common colour among the samples.
                    let mut count = [0u8; 256];
                    for &h in &hits {
                        count[h as usize] = count[h as usize].saturating_add(1);
                    }
                    let col = (1..256).max_by_key(|&k| count[k]).unwrap() as u8;
                    out.insert([x + off[0], y + off[1], z + off[2]], col);
                }
            }
        }
    }
    let inside = |p: &[i32; 3]| (0..3).all(|i| p[i] >= 0 && p[i] < size[i]);
    let mut cells: HashMap<[i32; 3], u8> = t.before.iter().map(|v| [v[0] + off[0], v[1] + off[1], v[2] + off[2]]).zip(t.before.iter().map(|v| v[3] as u8)).collect();
    for p in base.keys() {
        cells.remove(&[p[0] + off[0], p[1] + off[1], p[2] + off[2]]);
    }
    let mut landed = vec![];
    for (p, col) in out {
        if inside(&p) {
            cells.insert(p, col);
            landed.push(p);
        }
    }
    let mut voxels: Vec<[u8; 4]> = cells.into_iter().filter(|(p, _)| inside(p)).map(|(p, c)| [p[0] as u8, p[1] as u8, p[2] as u8, c]).collect();
    voxels.sort_unstable_by_key(|v| (v[2], v[1], v[0]));
    landed.sort_unstable();
    Outcome { size, voxels, landed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> Turn {
        // A 8 × 2 × 2 bar in a 10 × 10 × 4 model.
        let mut before = vec![];
        for x in 1..9 {
            for y in 4..6 {
                for z in 1..3 {
                    before.push([x, y, z, 7]);
                }
            }
        }
        let base = before.iter().map(|v| [v[0], v[1], v[2]]).collect();
        Turn { model: 0, angles: [0.0; 3], smooth: false, whole: false, size: [10, 10, 4], before, base, result: 0 }
    }

    #[test]
    fn zero_turn_changes_nothing() {
        let t = bar();
        let o = turn(&t, [0.0; 3], false);
        assert_eq!(o.size, t.size);
        assert_eq!(o.voxels.len(), t.before.len());
    }

    #[test]
    fn quarter_turn_about_z_is_exact() {
        let t = bar();
        let o = turn(&t, [0.0, 0.0, 90.0], false);
        assert_eq!(o.voxels.len(), 32);
        let xs: Vec<u8> = o.voxels.iter().map(|v| v[0]).collect();
        let ys: Vec<u8> = o.voxels.iter().map(|v| v[1]).collect();
        assert_eq!((xs.iter().min(), xs.iter().max()), (Some(&4), Some(&5)), "now 2 wide in x");
        assert_eq!((ys.iter().min(), ys.iter().max()), (Some(&1), Some(&8)), "now 8 long in y");
    }

    #[test]
    fn whole_model_grows_to_fit() {
        let mut t = bar();
        t.whole = true;
        t.size = [10, 2, 2];
        t.before = t.before.iter().map(|v| [v[0], v[1] - 4, v[2] - 1, v[3]]).collect();
        t.base = t.before.iter().map(|v| [v[0], v[1], v[2]]).collect();
        let o = turn(&t, [0.0, 0.0, 45.0], false);
        assert!(o.size[1] > 2, "grew in y: {:?}", o.size);
        assert!(o.voxels.len() >= 24, "kept most of the bar: {}", o.voxels.len());
    }

    #[test]
    fn same_turn_again_gives_same_model() {
        let t = bar();
        let a = turn(&t, [10.0, 20.0, 33.0], true);
        let b = turn(&t, [10.0, 20.0, 33.0], true);
        assert_eq!(fingerprint(a.size, &a.voxels), fingerprint(b.size, &b.voxels));
    }
}
