//! The sparse voxel grid (8×8×8 bricks) and the lamp list built from it: the Rust side of
//! test/grid.test.ts.

use magic_prism::scene::{Grid, GridBox};

fn bricks_used(g: &Grid) -> usize {
    g.map.iter().filter(|&&m| m != 0).count()
}

#[test]
fn stores_only_bricks_with_voxels_frees_them_and_reuses_slots() {
    let mut g = Grid::new([-5, 0, 0], [100, 40, 20]).unwrap();
    assert_eq!(g.bdims, [13, 5, 3]);
    g.set(0, 0, 0, 7);
    g.set(99, 39, 19, 9);
    g.set(1, 0, 0, 7);
    assert_eq!(g.voxel_count, 3);
    assert_eq!(bricks_used(&g), 2);
    assert_eq!(g.get(99, 39, 19), 9);
    // World (-5, 0, 0) is the grid's first cell.
    assert_eq!(g.get((-5 - g.origin[0]) as usize, 0, 0), 7);
    assert_eq!(g.get(100, 0, 0), 0); // outside
    g.set(100, 0, 0, 4); // outside: ignored
    assert_eq!(g.voxel_count, 3);
    g.set(99, 39, 19, 0);
    assert_eq!(bricks_used(&g), 1);
    assert_eq!(g.voxel_count, 2);
    g.set(50, 20, 10, 3); // reuses the freed slot
    assert_eq!(g.slots(), 2);
    assert_eq!(g.pool.len(), 2 * 512);
    assert_eq!(g.get(50, 20, 10), 3);
}

#[test]
fn clears_boxes_whole_bricks_and_partial_ones() {
    let mut g = Grid::new([0, 0, 0], [32, 32, 32]).unwrap();
    for z in 0..32 {
        for y in 0..32 {
            for x in 0..32 {
                if (x + y + z) % 3 == 0 {
                    g.set(x, y, z, 1 + (x % 200) as u8);
                }
            }
        }
    }
    let dense = g.to_dense();
    let before = g.voxel_count;
    assert_eq!(before, dense.iter().filter(|&&c| c != 0).count());
    g.clear_box(&GridBox { min: [3, 0, 0], max: [20, 31, 9] });
    let mut expected = 0;
    for (i, &c) in dense.iter().enumerate() {
        let (x, y, z) = (i % 32, (i / 32) % 32, i / 1024);
        let cleared = (3..=20).contains(&x) && z <= 9;
        if c != 0 && !cleared {
            expected += 1;
        }
        assert_eq!(g.get(x, y, z), if cleared { 0 } else { c }, "cell {x},{y},{z}");
    }
    assert_eq!(g.voxel_count, expected);
    assert!(before > expected);
    // Bricks cleared whole are handed back: fewer bricks in use than before.
    assert!(bricks_used(&g) < 64);
}

#[test]
fn grows_its_pool() {
    let mut g = Grid::new([0, 0, 0], [512, 512, 8]).unwrap();
    for y in (0..512).step_by(8) {
        for x in (0..512).step_by(8) {
            g.set(x, y, 0, 1);
        }
    }
    assert_eq!(bricks_used(&g), 64 * 64);
    assert!(g.pool.len() >= 4096 * 512);
    assert_eq!(g.get(504, 504, 0), 1);
    assert_eq!(g.voxel_count, 4096);
}

#[test]
fn refuses_scene_bounds_too_large_to_index() {
    assert!(Grid::new([0; 3], [1 << 13, 1 << 13, 1 << 13]).is_err());
}

/// The lamp list of a grid (glowing voxels open to the air) ends in a tree the tracer can walk
/// down to every lamp: at each node it goes right when the lamp's cell sorts at or after the
/// node's split cell (compared from the split axis round), exactly as `lampPick` in the shader.
#[test]
fn builds_a_lamp_tree_the_tracer_can_walk_down_to_every_lamp() {
    let mut g = Grid::new([0, 0, 0], [40, 40, 40]).unwrap();
    let mut mats = vec![0f32; 256 * 16];
    for id in [2usize, 3] {
        mats[id * 16] = 1.0;
        mats[id * 16 + 1] = 1.0;
        mats[id * 16 + 2] = 1.0;
        mats[id * 16 + 4] = 3.0; // emissive
        mats[id * 16 + 7] = id as f32; // its strength
    }
    let mut k = 0;
    for z in (0..30).step_by(3) {
        for y in (0..30).step_by(7) {
            for x in (0..30).step_by(5) {
                g.set(x, y, z, 2 + (k % 2) as u8);
                k += 1;
            }
        }
    }
    let l = g.lamps(&mats);
    let n = l[0] as usize;
    assert_eq!(n, k);
    let root = l[2] as usize;
    assert_eq!(root, n + 1);
    // The root holds all the power.
    assert!((l[root * 4 + 3] - l[1]).abs() < 0.05 * l[1].max(1.0), "{} vs {}", l[root * 4 + 3], l[1]);
    // The cumulative power fractions rise to 1.
    assert_eq!(l[n * 4 + 3], 1.0);
    assert!((1..n).all(|e| l[e * 4 + 3] <= l[(e + 1) * 4 + 3]));
    let right = |c: &[f32], s: &[f32], a: usize| {
        for i in [a, (a + 1) % 3, (a + 2) % 3] {
            if c[i] != s[i] {
                return c[i] > s[i];
            }
        }
        true
    };
    for e in 1..=n {
        let c = &l[e * 4..e * 4 + 3];
        let mut node = root;
        let mut depth = 0;
        while l[(node + 2) * 4 + 3] >= 0.0 {
            let s = &l[(node + 2) * 4..(node + 2) * 4 + 3];
            node = if right(c, s, l[(node + 2) * 4 + 3] as usize) { l[(node + 1) * 4 + 3] as usize } else { node + 3 };
            depth += 1;
            assert!(depth < 64, "lamp {e}: the walk doesn't end");
        }
        assert_eq!(&l[node * 4..node * 4 + 3], c, "lamp {e}");
    }
}

/// A glowing voxel walled in on all six sides by solid voxels lights nothing and is left out;
/// behind glass it still counts.
#[test]
fn lamps_buried_in_solid_voxels_are_left_out() {
    let mut mats = vec![0f32; 256 * 16];
    for i in 0..3 {
        mats[2 * 16 + i] = 1.0;
    }
    mats[2 * 16 + 4] = 3.0;
    mats[2 * 16 + 7] = 1.0;
    mats[5 * 16 + 11] = 1.0; // colour 5 is see-through
    let build = |wall: u8| {
        let mut g = Grid::new([0; 3], [8, 8, 8]).unwrap();
        for z in 2..5 {
            for y in 2..5 {
                for x in 2..5 {
                    g.set(x, y, z, wall);
                }
            }
        }
        g.set(3, 3, 3, 2);
        g.lamps(&mats)[0]
    };
    assert_eq!(build(1), 0.0);
    assert_eq!(build(5), 1.0);
}
