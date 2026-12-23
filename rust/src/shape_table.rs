//! The table shapes.wgsl reads the shaped voxels' surfaces from: which materials are
//! see-through, and the Marching shape's planes.
//!
//! Marching looks at the box between the centres of 8 neighbouring voxels. The solid part of the
//! box is the convex hull of its solid corners and, on each edge from a solid to an empty corner,
//! the middle of the edge. There are 256 ways to fill the corners, each with a handful of planes.

/// Entries (4 numbers each) before the planes: two of see-through bits, one with a flag.
pub const HULL_START: usize = 3;
/// Entries per case; unused ones are 0.
pub const HULL_PLANES: usize = 12;

/// The see-through part of the table for a material table (`materials::build_material_table`):
/// one bit per palette index, then whether there is any. The same test as `isClear` in
/// pathtrace.wgsl.
pub fn see_through(materials: &[f32]) -> [[i32; 4]; HULL_START] {
    let mut bits = [0u32; 8];
    for (i, m) in materials.chunks_exact(16).enumerate().take(256).skip(1) {
        if m[11] > 0.0 && (m[4] == 2.0 || m[4] == 4.0 || m[4] == 5.0) {
            bits[i / 32] |= 1 << (i % 32);
        }
    }
    let b = bits.map(|v| v as i32);
    [[b[0], b[1], b[2], b[3]], [b[4], b[5], b[6], b[7]], [bits.iter().any(|&v| v != 0) as i32, 0, 0, 0]]
}

/// The whole table.
pub fn shape_table(materials: &[f32]) -> Vec<[i32; 4]> {
    let mut out = see_through(materials).to_vec();
    for mask in 0..=255u8 {
        let planes = hull_planes(mask);
        assert!(planes.len() <= HULL_PLANES);
        out.extend((0..HULL_PLANES).map(|i| planes.get(i).copied().unwrap_or([0; 4])));
    }
    out
}

/// The hull's corners in half boxes (0 to 2).
fn hull_points(mask: u8) -> Vec<[i32; 3]> {
    let solid = |c: usize| mask >> c & 1 == 1;
    let at = |c: usize| [0, 1, 2].map(|a| 2 * (c >> a & 1) as i32);
    let mut out = vec![];
    for c in (0..8).filter(|&c| solid(c)) {
        out.push(at(c));
        for a in (0..3).filter(|a| !solid(c ^ 1 << a)) {
            let mut p = at(c);
            p[a] = 1;
            out.push(p);
        }
    }
    out
}

/// The planes of the hull that aren't the box's own sides, as (n, w): inside is n . p <= w with p
/// in half boxes, so n . p <= w / 2 with p in boxes.
pub fn hull_planes(mask: u8) -> Vec<[i32; 4]> {
    let pts = hull_points(mask);
    let dot = |a: [i32; 3], b: [i32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let gcd = |mut a: i32, mut b: i32| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.abs()
    };
    let mut out: Vec<[i32; 4]> = vec![];
    for (i, &a) in pts.iter().enumerate() {
        for (j, &b) in pts.iter().enumerate().skip(i + 1) {
            for &c in &pts[j + 1..] {
                let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let g = gcd(gcd(n[0], n[1]), n[2]);
                if g == 0 {
                    continue;
                }
                for n in [n.map(|x| x / g), n.map(|x| -x / g)] {
                    let w = dot(n, a);
                    let side = n.iter().map(|x| x.abs()).sum::<i32>() == 1 && (w == 0 || w == 2);
                    let plane = [n[0], n[1], n[2], w];
                    if !side && !out.contains(&plane) && pts.iter().all(|&p| dot(n, p) <= w) {
                        out.push(plane);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hulls_of_the_plain_cases() {
        assert!(hull_planes(0).is_empty() && hull_planes(255).is_empty());
        // One solid corner: a 45 degree cut across it. All but one: the same cut the other way.
        assert_eq!(hull_planes(1), [[1, 1, 1, 1]]);
        assert_eq!(hull_planes(0x7F), [[1, 1, 1, 5]]);
        // A flat floor, halfway up; a stair edge.
        assert_eq!(hull_planes(0x0F), [[0, 0, 1, 1]]);
        assert_eq!(hull_planes(0x03), [[0, 1, 1, 1]]);
        assert_eq!(hull_planes(0x3F), [[0, 1, 1, 3]]);
        let most = (0..=255).map(|m| hull_planes(m).len()).max().unwrap();
        assert!(most <= HULL_PLANES, "{most}");
    }

    /// No cracks: on a side shared by two boxes the solid depends only on the side's 4 corners.
    #[test]
    fn neighbouring_boxes_agree_on_their_shared_side() {
        let solid = |m: u8, p: [f64; 3]| m != 0 && hull_planes(m).iter().all(|q| q[0] as f64 * p[0] + q[1] as f64 * p[1] + q[2] as f64 * p[2] <= q[3] as f64 / 2.0 + 1e-9);
        for side in 0..16u8 {
            // The side z = 1 of a box below (corners 4-7) and z = 0 of the box above (0-3).
            let grid: Vec<(f64, f64)> = (0..12).flat_map(|i| (0..12).map(move |j| (i as f64 / 11.0 * 0.98 + 0.013, j as f64 / 11.0 * 0.97 + 0.011))).collect();
            let want: Vec<bool> = grid.iter().map(|&(x, y)| solid(side, [x, y, 0.0])).collect();
            for other in 0..16u8 {
                let above: Vec<bool> = grid.iter().map(|&(x, y)| solid(side | other << 4, [x, y, 0.0])).collect();
                let below: Vec<bool> = grid.iter().map(|&(x, y)| solid(side << 4 | other, [x, y, 1.0])).collect();
                // An empty side can still touch the hull only from solids that aren't on it.
                assert!(above == want && below == want, "side {side:04b} other {other:04b}");
            }
        }
    }

    #[test]
    fn see_through_materials() {
        let mut m = vec![0f32; 256 * 16];
        (m[5 * 16 + 4], m[5 * 16 + 11]) = (2.0, 0.5);
        (m[200 * 16 + 4], m[200 * 16 + 11]) = (5.0, 1.0);
        // A metal's transparency means nothing.
        (m[6 * 16 + 4], m[6 * 16 + 11]) = (1.0, 0.5);
        let t = see_through(&m);
        assert_eq!((t[0][0], t[1][2], t[2][0]), (1 << 5, 1 << 8, 1));
        assert_eq!(t[..2].iter().flatten().filter(|&&v| v != 0).count(), 2);
        assert_eq!(see_through(&[])[2][0], 0);
    }
}
