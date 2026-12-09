//! Reading .vox files and placing their models in the world: the Rust side of test/vox.test.ts,
//! test/serialize.test.ts and the SceneBaker case, ported so the checks outlive the web app.

mod support;

use magic_prism::scene::{place_models, placements, to_local, transform_voxel, SceneBaker};
use magic_prism::vox::{self, decode_rotation, encode_rotation, Node, TransformFrame, VoxFile};
use magic_prism::vox_settings::settings_from_vox;
use magic_prism::vox_write::{save, Changes};
use support::{write_vox, Obj, SceneSpec};

fn apply(r: u8, v: [i32; 3]) -> [i32; 3] {
    let m = decode_rotation(r);
    [0, 1, 2].map(|i| m[i * 3] * v[0] + m[i * 3 + 1] * v[1] + m[i * 3 + 2] * v[2])
}

/// The 48 `_r` bytes MagicaVoxel can write: bits 0-1 and 2-3 name the columns of rows 0 and 1
/// (two different values out of 0, 1, 2), bits 4-6 the signs of the three rows.
fn rotation_bytes() -> Vec<u8> {
    (0u8..128).filter(|b| b & 3 <= 2 && (b >> 2) & 3 <= 2 && b & 3 != (b >> 2) & 3).collect()
}

fn two_objects() -> Vec<u8> {
    write_vox(&SceneSpec {
        objects: vec![
            Obj { name: "a", size: [2, 2, 2], voxels: vec![[0, 0, 0, 3], [1, 1, 1, 5]], translation: Some([10, 0, 1]), rotation: None },
            Obj { name: "b", size: [3, 1, 1], voxels: vec![[0, 0, 0, 7], [2, 0, 0, 7]], translation: Some([0, 0, 0]), rotation: Some(17) },
        ],
        palette: vec![(3, [255, 0, 0, 255]), (5, [0, 255, 0, 255])],
        materials: vec![(7, vec![("_type", "_metal"), ("_rough", "0.2")])],
        render_objects: vec![vec![("_type", "_inf"), ("_i", "0.9"), ("_k", "255 128 0"), ("_angle", "40 60")]],
        cameras: vec![(0, vec![("_mode", "pers"), ("_focus", "1 2 3"), ("_angle", "30 20 0"), ("_radius", "50"), ("_fov", "45")])],
    })
}

fn world_at(b: &SceneBaker, x: i32, y: i32, z: i32) -> u8 {
    let o = b.grid.origin;
    if x < o[0] || y < o[1] || z < o[2] {
        return 0;
    }
    b.grid.get((x - o[0]) as usize, (y - o[1]) as usize, (z - o[2]) as usize)
}

/// MagicaVoxel's documented z rotations: `_r` 4 is 0°, 17 is 90°, 52 is 180°, 33 is 270°, and
/// none of them moves the z axis.
#[test]
fn rotation_byte_decodes_the_documented_z_rotations() {
    assert_eq!(apply(4, [1, 0, 0]), [1, 0, 0]);
    assert_eq!(apply(17, [1, 0, 0]), [0, 1, 0]);
    assert_eq!(apply(52, [1, 0, 0]), [-1, 0, 0]);
    assert_eq!(apply(33, [1, 0, 0]), [0, -1, 0]);
    for r in [4, 17, 52, 33] {
        assert_eq!(apply(r, [0, 0, 1]), [0, 0, 1], "rotation {r}");
    }
}

/// There are exactly 48 rotation bytes (24 turns and 24 mirrors); each decodes to a signed
/// permutation matrix and encodes back to the same byte.
#[test]
fn all_48_rotation_bytes_decode_to_signed_permutations_and_encode_back() {
    let bytes = rotation_bytes();
    assert_eq!(bytes.len(), 48);
    let mut seen = std::collections::HashSet::new();
    for b in bytes {
        let m = decode_rotation(b);
        for i in 0..3 {
            assert_eq!((0..3).filter(|&j| m[i * 3 + j] != 0).count(), 1, "rotation {b}: row {i}");
            assert_eq!((0..3).filter(|&j| m[j * 3 + i] != 0).count(), 1, "rotation {b}: column {i}");
        }
        assert!(m.iter().all(|v| (-1..=1).contains(v)), "rotation {b}");
        assert_eq!(encode_rotation(&m), b);
        assert!(seen.insert(m), "rotation {b} repeats a matrix");
    }
}

/// Bytes outside the 48 still decode to something; encoding that settles on one byte.
#[test]
fn encoding_a_decoded_rotation_is_stable() {
    for r in [4u8, 17, 52, 33, 2, 9, 40, 100, 24] {
        let once = encode_rotation(&decode_rotation(r));
        assert_eq!(encode_rotation(&decode_rotation(once)), once, "rotation {r}");
    }
}

#[test]
fn reads_models_palette_and_materials() {
    let file = vox::parse(&two_objects()).unwrap();
    assert_eq!(file.version, 200);
    assert_eq!(file.models.len(), 2);
    assert_eq!(file.models[0].size, [2, 2, 2]);
    assert_eq!(file.models[1].voxels, vec![[0, 0, 0, 7], [2, 0, 0, 7]]);
    // The RGBA chunk's first entry is colour index 1: palette[i] is the colour of index i.
    assert_eq!(file.palette[3], [255, 0, 0, 255]);
    assert_eq!(file.palette[5], [0, 255, 0, 255]);
    assert_eq!(file.materials[&7]["_type"], "_metal");
    assert_eq!(file.render_object("_inf").unwrap()["_i"], "0.9");
    assert!(file.render_object("_fog_uni").is_none());
}

#[test]
fn rejects_what_is_not_a_vox_file() {
    assert!(vox::parse(b"PNG \x00\x00\x00\x00").is_err());
    assert!(vox::parse(b"").is_err());
}

#[test]
fn places_models_through_the_scene_graph() {
    let file = vox::parse(&two_objects()).unwrap();
    let placed = placements(&file, 0);
    let names: Vec<&str> = placed.iter().map(|(path, _)| file.nodes[path.last().unwrap()].attrs()["_name"].as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(placed[0].1.translation, [10, 0, 1]);
    assert_eq!(placed[1].1.rotation, decode_rotation(17));
    assert!(place_models(&file, 0) == placed.into_iter().map(|p| p.1).collect::<Vec<_>>());
}

/// The cube-rotation pivot rule, for every one of the 48 rotation bytes (turns, 180° and
/// mirrors): MagicaVoxel rotates each voxel as a unit cube about the model's pivot
/// floor(size / 2), so world cell = floor(R * (v + 0.5 - floor(size / 2)) + T). Rotating the
/// voxel's corner instead is off by one cell on every axis the rotation flips.
#[test]
fn rotates_voxels_as_cubes_about_the_pivot_for_every_rotation_byte() {
    for size in [[3, 1, 2], [4, 2, 5]] {
        for b in rotation_bytes() {
            let far = [size[0] as u8 - 1, size[1] as u8 - 1, size[2] as u8 - 1];
            let bytes = write_vox(&SceneSpec {
                objects: vec![Obj { name: "m", size, voxels: vec![[0, 0, 0, 1], [far[0], far[1], far[2], 2]], translation: Some([7, -3, 2]), rotation: Some(b) }],
                ..Default::default()
            });
            let f = vox::parse(&bytes).unwrap();
            let p = place_models(&f, 0).remove(0);
            let r = p.rotation;
            for v in [[0, 0, 0], [size[0] - 1, 0, 1], [1, size[1] - 1, size[2] - 1]] {
                let c = [0, 1, 2].map(|i| v[i] as f64 + 0.5 - (size[i] / 2) as f64);
                let want = [0, 1, 2].map(|i| (r[i * 3] as f64 * c[0] + r[i * 3 + 1] as f64 * c[1] + r[i * 3 + 2] as f64 * c[2] + p.translation[i] as f64).floor() as i32);
                let w = transform_voxel(&f, &p, v[0], v[1], v[2]);
                assert_eq!(w, want, "size {size:?} rotation {b} voxel {v:?}");
                assert_eq!(to_local(&f, &p, w), v, "size {size:?} rotation {b} voxel {v:?}");
            }
            // Rotating a box of cubes about its pivot keeps its extent: both corners stay apart.
            let baker = SceneBaker::new(f, 0).unwrap();
            assert_eq!(baker.grid.voxel_count, 2, "size {size:?} rotation {b}");
        }
    }
}

/// World voxels with the floor(size / 2) pivot and a 90° rotation, cell by cell.
#[test]
fn bakes_world_voxels_with_the_floor_half_size_pivot_and_rotation() {
    let b = SceneBaker::new(vox::parse(&two_objects()).unwrap(), 0).unwrap();
    // Model a: voxel (0,0,0) - pivot (1,1,1) + (10,0,1) = (9,-1,0).
    assert_eq!(world_at(&b, 9, -1, 0), 3);
    assert_eq!(world_at(&b, 10, 0, 1), 5);
    // Model b rotated 90° about z: the cube of voxel (0,0,0) spans x -1..0 about the pivot
    // (1,0,0) and y 0..1; turned, it spans x -1..0, y -1..0: cell (-1,-1,0). Likewise
    // (2,0,0) -> (-1,1,0).
    assert_eq!(world_at(&b, -1, -1, 0), 7);
    assert_eq!(world_at(&b, -1, 1, 0), 7);
    assert_eq!(b.grid.voxel_count, 4);
    // The grid is exactly the box around them.
    assert_eq!(b.grid.origin, [-1, -1, 0]);
    assert_eq!(b.grid.dims, [12, 3, 2]);
}

/// Stored render settings (rOBJ) and camera slot 0 (rCAM) as settings. Camera slot mapping:
/// MagicaVoxel stores pitch negated (`_angle` 30 looks down from above = our pitch -30) and its
/// yaw is ours plus 90° (YAW_OFFSET -90: stored 20 is our -70); `_focus` is the target and
/// `_radius` the distance.
#[test]
fn maps_stored_render_settings_and_camera() {
    let s = settings_from_vox(&vox::parse(&two_objects()).unwrap());
    assert_eq!(s["sun.intensity"], 0.9);
    assert_eq!(s["sun.pitch"], 40.0);
    assert_eq!(s["sun.yaw"], 60.0);
    assert_eq!(s["cam.target"], serde_json::json!([1.0, 2.0, 3.0]));
    assert_eq!(s["cam.distance"], 50.0);
    assert_eq!(s["cam.yaw"], -70.0);
    assert_eq!(s["cam.pitch"], -30.0);
    assert_eq!(s["cam.projection"], "pers");
    assert_eq!(s["cam.fov"], 45.0);
    // Sun colour "255 128 0" is read as sRGB and turned into linear light.
    let c = s["sun.color"].as_array().unwrap();
    assert_eq!(c[0], 1.0);
    assert!((c[1].as_f64().unwrap() - 0.21586).abs() < 1e-4, "{c:?}");
    assert_eq!(c[2], 0.0);
    // Settings the file doesn't hold are left out, so the app's defaults apply.
    assert!(!s.contains_key("fog.density") && !s.contains_key("sky.mode"));
}

/// Saving a file nothing changed in gives the same bytes, for every scene in the repository
/// (the generated test scenes and the ones MagicaVoxel saved after rendering its references).
#[test]
fn unchanged_scenes_save_byte_for_byte() {
    let scenes = support::scene_files();
    assert!(scenes.len() >= 50, "only {} scenes found", scenes.len());
    for path in scenes {
        let bytes = std::fs::read(&path).unwrap();
        let file = vox::parse(&bytes).unwrap();
        assert!(save(&bytes, &file, &Changes::default()) == bytes, "{}", path.display());
    }
}

#[test]
fn writes_edits_that_read_back() {
    let bytes = write_vox(&support::one("", [2, 2, 2], &[[0, 0, 0, 3]]));
    let mut file = vox::parse(&bytes).unwrap();
    file.models[0].voxels = vec![[0, 0, 0, 3], [1, 1, 1, 9]];
    file.palette[9] = [1, 2, 3, 255];
    let out = save(&bytes, &file, &Changes { models: [0].into(), palette: true, ..Default::default() });
    let again = vox::parse(&out).unwrap();
    assert_eq!(again.palette[9], [1, 2, 3, 255]);
    assert_eq!(again.palette[3], file.palette[3]);
    assert_eq!(SceneBaker::new(again, 0).unwrap().grid.voxel_count, 2);
}

/// A scene whose objects move and turn between keys (nTRN frames with `_f`).
fn animated() -> VoxFile {
    let mut file = vox::parse(&write_vox(&SceneSpec {
        objects: vec![
            Obj { name: "mover", size: [3, 2, 4], voxels: vec![[0, 0, 0, 1], [2, 1, 3, 2], [1, 0, 2, 3]], translation: Some([0, 0, 2]), rotation: None },
            Obj { name: "turner", size: [5, 1, 2], voxels: vec![[0, 0, 0, 4], [4, 0, 1, 5]], translation: Some([20, 5, 1]), rotation: None },
            Obj { name: "still", size: [2, 2, 2], voxels: vec![[0, 0, 0, 6], [1, 1, 1, 7]], translation: Some([-9, -9, 1]), rotation: None },
        ],
        ..Default::default()
    }))
    .unwrap();
    let key = |frame: i32, t: [i32; 3], r: u8| TransformFrame { rotation: decode_rotation(r), translation: t, frame: Some(frame), raw: Default::default() };
    let set = |file: &mut VoxFile, node: i32, keys: Vec<TransformFrame>| {
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            *frames = keys;
        }
    };
    set(&mut file, 2, vec![key(0, [0, 0, 2], 4), key(10, [15, -4, 2], 4), key(30, [15, 12, 9], 4)]);
    set(&mut file, 4, vec![key(0, [20, 5, 1], 4), key(15, [20, 5, 1], 17), key(29, [24, 5, 1], 52)]);
    file
}

/// Stepping the baker between frames (rewriting only what moved) gives the same grid as
/// building that frame from scratch, forwards and backwards.
#[test]
fn stepping_between_frames_matches_a_full_rebuild() {
    let file = animated();
    assert_eq!(magic_prism::scene::animation_length(&file), 30);
    let mut baker = SceneBaker::new(file.clone(), 0).unwrap();
    let mut moved = 0;
    for t in [3, 15, 29, 0, 30, 7] {
        let boxes = baker.set_time(t);
        moved += boxes.len();
        let fresh = SceneBaker::new(file.clone(), t).unwrap();
        assert!(baker.grid.to_dense() == fresh.grid.to_dense(), "frame {t}");
        assert_eq!(baker.grid.voxel_count, fresh.grid.voxel_count, "frame {t}");
        assert_eq!(baker.grid.voxel_count, 7, "frame {t}");
        assert_eq!((baker.grid.origin, baker.grid.dims), (fresh.grid.origin, fresh.grid.dims), "frame {t}");
    }
    assert!(moved > 0, "nothing was reported as changed");
    assert!(baker.set_time(7).is_empty(), "staying on a frame changes nothing");
}

/// The loader refuses shared or looping scene graphs; no real file in the repo may trip that.
#[test]
fn every_vox_file_in_the_repo_still_loads() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map(|x| x == "vox").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    for dir in ["../public/library", "app/assets/library", "../test-scenes"] {
        walk(std::path::Path::new(dir), &mut files);
    }
    assert!(files.len() > 50, "found only {} .vox files", files.len());
    for f in files {
        if let Err(e) = vox::parse(&std::fs::read(&f).unwrap()) {
            panic!("{}: {e}", f.display());
        }
    }
}
