//! The hover cursor while editing a model, like MagicaVoxel's: a red square on the face the
//! pointer is over (the face of the voxel hit, on the side the ray came in), rather than a wire
//! cube round the voxel.

use magic_prism::scene::Placed;

/// MagicaVoxel's cursor red.
pub const RED: [u8; 3] = [0xff, 0x30, 0x30];

/// The four world-space corners of the face of local cell `hit` whose outward normal is
/// `normal` (one of the six unit axes), for a model of `size` placed by `p`. The corners go
/// round the face in order. `hit` may be outside the model (the floor cell just below it).
///
/// Cells rotate as cubes about the pivot (scene::transform_voxel): a local point q (cell v
/// covers [v, v + 1)) lands at R (q - floor(size / 2)) + T in the world.
pub fn face_quad(p: &Placed, size: [i32; 3], hit: [i32; 3], normal: [i32; 3]) -> [[f64; 3]; 4] {
    let a = (0..3).find(|&i| normal[i] != 0).unwrap_or(2);
    let (b, c) = ((a + 1) % 3, (a + 2) % 3);
    let plane = hit[a] + if normal[a] > 0 { 1 } else { 0 };
    let corner = |db: i32, dc: i32| {
        let mut q = [0; 3];
        q[a] = plane;
        q[b] = hit[b] + db;
        q[c] = hit[c] + dc;
        let r = &p.rotation;
        let v = [0, 1, 2].map(|i| (q[i] - size[i] / 2) as f64);
        [0, 1, 2].map(|i| r[i * 3] as f64 * v[0] + r[i * 3 + 1] as f64 * v[1] + r[i * 3 + 2] as f64 * v[2] + p.translation[i] as f64)
    };
    [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::scene::transform_voxel;
    use magic_prism::vox::{Model, VoxFile};

    const NORMALS: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

    fn file_with(size: [i32; 3]) -> VoxFile {
        let mut f = magic_prism::vox::parse(&std::fs::read("../../test-scenes/03-rotations.vox").unwrap()).unwrap();
        f.models = vec![Model { size, voxels: vec![] }];
        f
    }

    /// The eight world corners of the world cell the local cell `v` becomes.
    fn cube_corners(f: &VoxFile, p: &Placed, v: [i32; 3]) -> Vec<[f64; 3]> {
        let w = transform_voxel(f, p, v[0], v[1], v[2]).map(|x| x as f64);
        (0..8).map(|k| [w[0] + (k & 1) as f64, w[1] + ((k >> 1) & 1) as f64, w[2] + ((k >> 2) & 1) as f64]).collect()
    }

    /// Every rotation and mirror MagicaVoxel can store: the 48 signed axis permutations.
    fn rotations() -> Vec<[i32; 9]> {
        let mut out = vec![];
        for perm in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            for signs in 0..8 {
                let mut r = [0; 9];
                for row in 0..3 {
                    r[row * 3 + perm[row]] = if signs >> row & 1 == 1 { -1 } else { 1 };
                }
                out.push(r);
            }
        }
        out
    }

    fn same(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9)
    }

    #[test]
    fn unrotated_top_face() {
        let f = file_with([4, 4, 4]);
        let p = Placed { model: 0, rotation: [1, 0, 0, 0, 1, 0, 0, 0, 1], translation: [10, 20, 30], flags: 0 };
        // Cell (1, 2, 3) of a 4-cube: world cell (9, 20, 31); its top at z = 32.
        assert_eq!(transform_voxel(&f, &p, 1, 2, 3), [9, 20, 31]);
        let q = face_quad(&p, [4, 4, 4], [1, 2, 3], [0, 0, 1]);
        assert_eq!(q, [[9.0, 20.0, 32.0], [10.0, 20.0, 32.0], [10.0, 21.0, 32.0], [9.0, 21.0, 32.0]]);
        // The bottom face is one lower; a side face stands upright.
        assert!(face_quad(&p, [4, 4, 4], [1, 2, 3], [0, 0, -1]).iter().all(|c| c[2] == 31.0));
        assert!(face_quad(&p, [4, 4, 4], [1, 2, 3], [-1, 0, 0]).iter().all(|c| c[0] == 9.0));
    }

    #[test]
    fn floor_cell_of_an_empty_model() {
        // Pointing at the floor gives the cell below it with an upward normal: the mark lies on
        // the model box's floor, where the new voxel would sit.
        let f = file_with([3, 3, 2]);
        let p = Placed { model: 0, rotation: [1, 0, 0, 0, 1, 0, 0, 0, 1], translation: [0, 0, 0], flags: 0 };
        let q = face_quad(&p, [3, 3, 2], [2, 0, -1], [0, 0, 1]);
        let floor = transform_voxel(&f, &p, 2, 0, 0).map(|v| v as f64);
        assert!(q.iter().all(|c| c[2] == floor[2]));
        assert!(same(q[0], floor));
    }

    #[test]
    fn rotated_models_mark_the_face_between_the_two_cells() {
        // For every rotation, odd and even sizes and all six faces, the four corners are
        // distinct corners of both the hit cell's world cube and the neighbour's on that side,
        // i.e. exactly their shared face, and they go round it (opposite corners are diagonal).
        for size in [[4, 4, 4], [5, 3, 6], [1, 2, 7]] {
            let f = file_with(size);
            for r in rotations() {
                for t in [[0, 0, 0], [7, -3, 12]] {
                    let p = Placed { model: 0, rotation: r, translation: t, flags: 0 };
                    for hit in [[0, 0, 0], [size[0] - 1, size[1] / 2, size[2] - 1]] {
                        for n in NORMALS {
                            let q = face_quad(&p, size, hit, n);
                            let next = [0, 1, 2].map(|i| hit[i] + n[i]);
                            let (a, b) = (cube_corners(&f, &p, hit), cube_corners(&f, &p, next));
                            for c in q {
                                assert!(a.iter().any(|x| same(*x, c)) && b.iter().any(|x| same(*x, c)), "{r:?} {size:?} {hit:?} {n:?}: {q:?}");
                            }
                            let d = |x: [f64; 3], y: [f64; 3]| (0..3).map(|i| (x[i] - y[i]).powi(2)).sum::<f64>();
                            assert!((d(q[0], q[2]) - 2.0).abs() < 1e-9 && (d(q[1], q[3]) - 2.0).abs() < 1e-9);
                            assert!((d(q[0], q[1]) - 1.0).abs() < 1e-9);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_quarter_turn_moves_the_face_with_the_model() {
        // 90 degrees about z (x -> y, y -> -x): the local +x face of a cell faces world +y.
        let size = [4, 4, 4];
        let p = Placed { model: 0, rotation: [0, -1, 0, 1, 0, 0, 0, 0, 1], translation: [0, 0, 0], flags: 0 };
        let q = face_quad(&p, size, [3, 1, 0], [1, 0, 0]);
        let y = q[0][1];
        assert!(q.iter().all(|c| c[1] == y));
        // Local x = 4 - 2 = 2 -> world y = 2.
        assert_eq!(y, 2.0);
    }
}
