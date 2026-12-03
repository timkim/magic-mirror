//! The material table the tracer reads (256 materials × 16 floats), with the rules learned from
//! files MagicaVoxel saved. The TypeScript side (src/render/materials.ts) had no unit tests of
//! its own: its rules were pinned only by the reference renders, so they are written down here.
//!
//! Row layout: 0-2 linear colour, 3 alpha, 4 type (0 diffuse, 1 metal, 2 glass, 3 emit,
//! 4 blend, 5 cloud), 5 roughness, 6 metalness, 7 emission, 8 refractive index, 9 flux (power),
//! 10 specular, 11 transparency, 12 density, 13 medium kind (0 absorb, 1 scatter, 2 emit,
//! 3 subsurface), 14 phase, 15 LDR.

mod support;

use magic_prism::materials::{build_material_table, media_kind};
use magic_prism::vox;
use support::{write_vox, Pairs, SceneSpec};

fn table(materials: Vec<(i32, Pairs)>) -> Vec<f32> {
    let bytes = write_vox(&SceneSpec { materials, palette: vec![(1, [255, 255, 255, 255]), (2, [128, 0, 0, 255])], ..support::one("", [1, 1, 1], &[[0, 0, 0, 1]]) });
    build_material_table(&vox::parse(&bytes).unwrap())
}

fn row(t: &[f32], i: usize) -> &[f32] {
    &t[i * 16..i * 16 + 16]
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} is not close to {b}");
}

#[test]
fn palette_colours_become_linear_light() {
    let t = table(vec![]);
    assert_eq!(t.len(), 256 * 16);
    assert_eq!(&row(&t, 1)[..4], [1.0, 1.0, 1.0, 1.0]);
    close(row(&t, 2)[0], 0.21586); // sRGB 128
    assert_eq!(row(&t, 2)[1], 0.0);
}

/// A colour with no MATL chunk is plain diffuse: smooth, no metal, no glow, opaque, and the
/// default index 1.3 (it only matters once the colour is made glass).
#[test]
fn a_colour_without_a_material_is_diffuse() {
    let t = table(vec![]);
    let m = row(&t, 1);
    assert_eq!((m[4], m[5], m[6], m[7], m[11], m[13]), (0.0, 0.0, 0.0, 0.0, 0.0, 0.0));
    close(m[8], 1.3);
    assert_eq!(m[10], 0.5);
}

/// Missing `_rough` = 0: MagicaVoxel leaves `_rough` out of the file when the slider is at 0,
/// so a metal or glass saved without it is perfectly smooth (not some default roughness).
#[test]
fn missing_rough_is_0() {
    let t = table(vec![(1, vec![("_type", "_metal"), ("_metal", "1")]), (2, vec![("_type", "_glass"), ("_trans", "1"), ("_rough", "0.3")])]);
    assert_eq!(row(&t, 1)[5], 0.0);
    close(row(&t, 2)[5], 0.3);
}

/// Index 1 when `_ri` is absent on a material MagicaVoxel saved: it leaves `_ri` (and `_ior`)
/// out at index 1.0, so a see-through material it wrote (one that has `_trans` or `_alpha`)
/// without them bends and reflects nothing. `_ior` is the index minus 1; `_ri` wins when both
/// are there.
#[test]
fn index_is_1_when_ri_is_absent_on_a_material_magicavoxel_saved() {
    let t = table(vec![
        (1, vec![("_type", "_glass"), ("_trans", "0.5")]),
        (2, vec![("_type", "_glass"), ("_trans", "0.5"), ("_ri", "1.5")]),
        (3, vec![("_type", "_glass"), ("_alpha", "0.5")]),
        (4, vec![("_type", "_glass"), ("_trans", "0.5"), ("_ior", "0.45")]),
        (5, vec![("_type", "_glass"), ("_trans", "0.5"), ("_ior", "0.45"), ("_ri", "2.5")]),
        (6, vec![("_type", "_glass")]),
    ]);
    assert_eq!(row(&t, 1)[8], 1.0);
    assert_eq!(row(&t, 2)[8], 1.5);
    assert_eq!(row(&t, 3)[8], 1.0);
    close(row(&t, 4)[8], 1.45);
    assert_eq!(row(&t, 5)[8], 2.5);
    // A hand-written glass with neither transparency nor index gets the default 1.3.
    close(row(&t, 6)[8], 1.3);
}

/// Cloud with no `_media_type` = absorb: MagicaVoxel leaves `_media_type` out for Absorb, the
/// first of its Media options, for Glass, Blend and Cloud alike. (`_type` `_media` is Cloud.)
#[test]
fn cloud_with_no_media_type_is_absorb() {
    let t = table(vec![
        (1, vec![("_type", "_media"), ("_d", "0.05")]),
        (2, vec![("_type", "_media"), ("_media_type", "_scatter"), ("_d", "0.05"), ("_g", "0.3")]),
        (3, vec![("_type", "_media"), ("_media_type", "_emit")]),
        (4, vec![("_type", "_media"), ("_media_type", "_sss")]),
        (5, vec![("_type", "_glass"), ("_trans", "1")]),
        (6, vec![("_type", "_blend"), ("_trans", "0.6"), ("_media_type", "_sss")]),
        (7, vec![("_type", "_cloud")]),
    ]);
    assert_eq!((row(&t, 1)[4], row(&t, 1)[13]), (5.0, 0.0));
    assert_eq!(row(&t, 2)[13], 1.0);
    assert_eq!(row(&t, 3)[13], 2.0);
    assert_eq!(row(&t, 4)[13], 3.0);
    assert_eq!((row(&t, 5)[4], row(&t, 5)[13]), (2.0, 0.0));
    assert_eq!((row(&t, 6)[4], row(&t, 6)[13]), (4.0, 3.0));
    assert_eq!((row(&t, 7)[4], row(&t, 7)[13]), (5.0, 0.0));
    // Density and phase come through; a cloud is always fully see-through.
    close(row(&t, 2)[12], 0.05);
    close(row(&t, 2)[14], 0.3);
    assert_eq!(row(&t, 1)[11], 1.0);
    close(row(&t, 6)[11], 0.6);
}

/// Files that only carry the medium as a number use `_media` 0-3 in the same order; the name
/// wins when both are there, and materials that aren't see-through have no medium at all.
#[test]
fn media_kind_by_number_and_only_for_see_through_materials() {
    let d = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<vox::Dict>();
    assert_eq!(media_kind(Some(&d(&[("_media", "1")])), 2), 1);
    assert_eq!(media_kind(Some(&d(&[("_media", "3")])), 5), 3);
    assert_eq!(media_kind(Some(&d(&[("_media", "7")])), 5), 0);
    assert_eq!(media_kind(Some(&d(&[("_media", "1"), ("_media_type", "_sss")])), 4), 3);
    assert_eq!(media_kind(None, 5), 0);
    for opaque in [0, 1, 3] {
        assert_eq!(media_kind(Some(&d(&[("_media_type", "_scatter")])), opaque), 0);
    }
}

/// Metal takes its amount from `_metal` (or `_weight`, default 1); an emitter its strength from
/// `_emit` (or `_weight`), its power from `_flux` and `_ldr`; other types don't glow.
#[test]
fn metal_and_emit_weights() {
    let t = table(vec![
        (1, vec![("_type", "_metal")]),
        (2, vec![("_type", "_metal"), ("_weight", "0.4")]),
        (3, vec![("_type", "_emit"), ("_emit", "0.7"), ("_flux", "2"), ("_ldr", "0.5")]),
        (4, vec![("_type", "_emit"), ("_weight", "0.25")]),
        (5, vec![("_type", "_diffuse"), ("_emit", "0.7"), ("_ldr", "0.5")]),
    ]);
    assert_eq!((row(&t, 1)[4], row(&t, 1)[6]), (1.0, 1.0));
    close(row(&t, 2)[6], 0.4);
    let e = row(&t, 3);
    assert_eq!(e[4], 3.0);
    close(e[7], 0.7);
    assert_eq!((e[9], e[15]), (2.0, 0.5));
    close(row(&t, 4)[7], 0.25);
    assert_eq!((row(&t, 5)[7], row(&t, 5)[15]), (0.0, 0.0));
}

/// The scenes MagicaVoxel saved for the references follow these rules: glass-ri's three cubes
/// have index 1.0 (no `_ri` in the file), 1.5 and 2.5.
#[test]
fn glass_ri_reference_has_index_1_for_the_cube_saved_without_ri() {
    let bytes = std::fs::read(support::repo_root().join("test-scenes/reference/match/glass-ri.vox")).unwrap();
    let file = vox::parse(&bytes).unwrap();
    let t = build_material_table(&file);
    let mut glass: Vec<(bool, f32)> = file.materials.iter().filter(|(_, d)| d.get("_type").is_some_and(|t| t == "_glass")).map(|(i, d)| (d.contains_key("_ri"), row(&t, *i as usize)[8])).collect();
    glass.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
    let used: std::collections::BTreeSet<u8> = file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
    let mut seen: Vec<f32> = used.iter().filter(|&&i| row(&t, i as usize)[4] == 2.0).map(|&i| row(&t, i as usize)[8]).collect();
    seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(seen, [1.0, 1.5, 2.5], "glass materials: {glass:?}");
    assert!(glass.iter().any(|g| !g.0 && g.1 == 1.0));
}
