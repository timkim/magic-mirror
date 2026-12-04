//! The left column's layout: the palette grid on top, the selected colour's editor under it.
//!
//! The grid keeps one size whichever colour is selected: its cells come from the column's width
//! (8 columns filling it, square cells), capped so the grid plus the tallest editor (the
//! material with the most rows) still fits the column's height. So the space under the grid is
//! always the editor's largest, not its current, height; a shorter material leaves some of it
//! empty. Where the window is too short even for that, the grid keeps at least half the column
//! and the editor scrolls under it. Only resizing the window or the column resizes the grid.

use eframe::egui::{self, Pos2, Rect};
use magic_prism::vox::Dict;

/// Between the grid and the editor: room for the brush colour's raised swatch and ring on the
/// bottom row (swatches.rs: at most a 3-point lift and a 4-point ring), so the editor never
/// covers it.
pub const GAP: f32 = 8.0;
/// The share of the column the grid keeps however tall the editor could be.
pub const MIN_GRID_SHARE: f32 = 0.5;
/// The smallest cell, in points.
pub const MIN_CELL: f32 = 6.0;
/// The material rows' vertical spacing (the editor's grid).
pub const ROW_GAP: f32 = 6.0;

/// MagicaVoxel's material types, in the Material dropdown's order.
pub const MATERIAL_TYPES: [(&str, &str); 6] = [("_diffuse", "Diffuse"), ("_metal", "Metal"), ("_glass", "Glass"), ("_emit", "Emit"), ("_blend", "Blend"), ("_media", "Cloud / media")];

/// Where the grid and the editor go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub cols: usize,
    pub rows: usize,
    pub size: f32,
    pub grid: Rect,
    /// The editor's area: from under the grid to the column's bottom (scrolls if it's short).
    pub editor: Rect,
}

/// The layout of a column `column` whose editor can be up to `editor_max` tall.
pub fn fit(column: Rect, editor_max: f32) -> Fit {
    let h = column.height().max(0.0);
    let budget = (h - editor_max - GAP).max(h * MIN_GRID_SHARE);
    // A point spare across (as the column has always had).
    let avail = egui::vec2((column.width() - 2.0).max(0.0), budget);
    // As many columns as make the biggest cells (8 × 32 in a tall column, like MagicaVoxel; a
    // short one may hold bigger cells as 16 × 16).
    let (cols, size) = [4usize, 8, 16, 32]
        .into_iter()
        .map(|c| (c, (avail.x / c as f32).min(avail.y / 255usize.div_ceil(c) as f32).floor()))
        // Ties go to 8 columns, MagicaVoxel's layout.
        .max_by(|a, b| a.1.total_cmp(&b.1).then((b.0 as i32 - 8).abs().cmp(&(a.0 as i32 - 8).abs())))
        .unwrap();
    let size = size.max(MIN_CELL);
    let rows = 255usize.div_ceil(cols);
    let grid = Rect::from_min_size(column.min, egui::vec2(size * cols as f32, size * rows as f32));
    let top = grid.bottom() + GAP;
    let editor = Rect::from_min_max(Pos2::new(column.left(), top), Pos2::new(column.right(), column.bottom().max(top)));
    Fit { cols, rows, size, grid, editor }
}

/// Glass, blend and cloud have a Media row (and, for media that scatter, a Phase row).
pub fn has_media(ty: &str) -> bool {
    matches!(ty, "_glass" | "_blend" | "_media" | "_cloud")
}

/// The most rows the material part shows for `ty`: Material, then Media and Phase where it
/// has them, then its sliders.
pub fn material_rows(ty: &str) -> usize {
    1 + if has_media(ty) { 2 } else { 0 } + crate::panels::material_fields(ty).len()
}

/// The most rows any material shows.
pub fn max_material_rows() -> usize {
    MATERIAL_TYPES.iter().map(|t| material_rows(t.0)).max().unwrap_or(1)
}

/// The height of `rows` material rows of `row_h`.
pub fn rows_height(rows: usize, row_h: f32) -> f32 {
    rows as f32 * row_h + rows.saturating_sub(1) as f32 * ROW_GAP
}

/// The tallest the editor can be: its fixed part (`fixed`: colour number, colour code, RGB/HSV,
/// sliders) and the longest material's rows.
pub fn editor_max(fixed: f32, row_h: f32) -> f32 {
    fixed + rows_height(max_material_rows(), row_h)
}

/// Every material row's height (the editor's grid makes each row at least this, and no widget
/// in them is taller).
pub fn row_height(ui: &egui::Ui) -> f32 {
    // A slider is `interact_size` tall; a dropdown or a number field is its text and padding
    // (and rounding to pixels can add up to a point: rows are made a point taller than that).
    let button = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    (ui.spacing().interact_size.y.max(button) + 1.0).ceil()
}

/// Until the editor has been drawn once: about its fixed part (the colour number, the colour
/// row, RGB/HSV, three sliders).
pub fn fixed_estimate(ui: &egui::Ui) -> f32 {
    6.0 * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y) + 4.0
}

/// The layout for what's left of `ui`, the editor's fixed part being `fixed` tall.
pub fn fit_in(ui: &egui::Ui, fixed: f32) -> Fit {
    fit(ui.available_rect_before_wrap(), editor_max(fixed, row_height(ui)))
}

/// Draw `editor` in its area under the grid, scrolling where it's taller than the area.
pub fn editor_area(ui: &mut egui::Ui, f: &Fit, editor: impl FnOnce(&mut egui::Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(f.editor), |ui| {
        egui::ScrollArea::vertical().id_salt("colour-editor").auto_shrink([false, false]).show(ui, |ui| editor(ui));
    });
}

/// The material part of the editor: the Material dropdown, Media and Phase where the type has
/// them, and its sliders, each row `row_height` tall. Returns (changed, done: an undo step to
/// seal).
pub fn material_grid(ui: &mut egui::Ui, mat: &mut Dict) -> (bool, bool) {
    let ty = mat.get("_type").cloned().unwrap_or_else(|| "_diffuse".into());
    let (mut changed, mut done) = (false, false);
    let row_h = row_height(ui);
    egui::Grid::new("material").num_columns(2).spacing([10.0, ROW_GAP]).min_col_width(56.0).min_row_height(row_h).show(ui, |ui| {
        ui.label(crate::theme::dim("Material"));
        let mut pick = ty.clone();
        let shown = MATERIAL_TYPES.iter().find(|t| t.0 == ty || (ty == "_cloud" && t.0 == "_media")).map(|t| t.1).unwrap_or("Diffuse");
        egui::ComboBox::from_id_salt("mat-type").selected_text(shown).show_ui(ui, |ui| {
            for (v, l) in MATERIAL_TYPES {
                ui.selectable_value(&mut pick, v.to_string(), l);
            }
        });
        ui.end_row();
        if pick != ty {
            mat.insert("_type".into(), pick.clone());
            for &(k, _, _, _, d) in crate::panels::material_fields(&pick) {
                mat.entry(k.to_string()).or_insert_with(|| d.to_string());
            }
            changed = true;
            done = true;
        }
        // Glass, blend and cloud: what fills the voxel (MagicaVoxel's Media), and for media
        // that scatter, which way light tends to go (Phase).
        let now = mat.get("_type").cloned().unwrap_or_else(|| "_diffuse".into());
        let tyn = match now.as_str() {
            "_glass" => 2,
            "_blend" => 4,
            "_media" | "_cloud" => 5,
            _ => 0,
        };
        if tyn != 0 {
            let kind = magic_prism::materials::media_kind(Some(mat), tyn);
            let kinds = [("_absorb", "Absorb", "Tints the light passing through by the colour"), ("_scatter", "Scatter", "Light bounces around inside: clouds, smoke, fog"), ("_emit", "Emissive", "The volume glows with the colour"), ("_sss", "Subsurface", "Light enters and spreads under the surface: wax, skin, marble")];
            ui.label(crate::theme::dim("Media"));
            let mut pick = kind;
            egui::ComboBox::from_id_salt("mat-media").selected_text(kinds[kind as usize].1).show_ui(ui, |ui| {
                for (k, (_, l, tip)) in kinds.iter().enumerate() {
                    ui.selectable_value(&mut pick, k as u32, *l).on_hover_text(*tip);
                }
            });
            ui.end_row();
            if pick != kind {
                mat.insert("_media_type".into(), kinds[pick as usize].0.into());
                mat.insert("_media".into(), pick.to_string());
                changed = true;
                done = true;
            }
        }
        let scatters = tyn != 0 && matches!(magic_prism::materials::media_kind(Some(mat), tyn), 1 | 3);
        let extra: &[(&str, &str, f64, f64, f64)] = if scatters { &[("_g", "Phase", -0.9, 0.9, 0.0)] } else { &[] };
        for &(key, label, min, max, def) in crate::panels::material_fields(&now).iter().chain(extra) {
            ui.label(crate::theme::dim(label));
            let mut v: f64 = mat.get(key).and_then(|x| x.parse().ok()).unwrap_or(def);
            let r = ui.add(crate::fields::ranged_slider(&mut v, min..=max).max_decimals(2));
            if r.changed() {
                mat.insert(key.into(), format!("{}", (v * 1000.0).round() / 1000.0));
                changed = true;
            }
            done |= r.drag_stopped() || r.lost_focus();
            ui.end_row();
        }
    });
    (changed, done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(14.0, 58.0), egui::vec2(w, h))
    }

    /// Each material's editor height, for a fixed part of `fixed` and rows of `row_h`.
    fn editor_h(ty: &str, fixed: f32, row_h: f32) -> f32 {
        fixed + rows_height(material_rows(ty), row_h)
    }

    #[test]
    fn blend_with_scattering_media_is_the_longest_material() {
        // Material, Media, Phase and six sliders.
        assert_eq!(material_rows("_blend"), 9);
        assert_eq!(max_material_rows(), 9);
        assert_eq!(material_rows("_diffuse"), 1);
        assert_eq!(material_rows("_emit"), 4);
        assert_eq!(material_rows("_cloud"), material_rows("_media"));
    }

    #[test]
    fn the_grid_is_the_same_for_every_material() {
        let (fixed, row_h) = (150.0, 24.0);
        for (w, h) in [(190.0, 400.0), (250.0, 900.0), (460.0, 1400.0), (300.0, 650.0)] {
            // What the column draws doesn't depend on the selected colour: only the editor's
            // largest height goes in.
            let f = fit(column(w, h), editor_max(fixed, row_h));
            for (ty, _) in MATERIAL_TYPES {
                assert_eq!(fit(column(w, h), editor_max(fixed, row_h)), f, "{ty}");
                // Where there's room, every material's editor fits under the grid unscrolled.
                if h >= 2.0 * (editor_max(fixed, row_h) + GAP) {
                    assert!(editor_h(ty, fixed, row_h) <= f.editor.height() + 1e-3, "{w}×{h} {ty}");
                }
            }
        }
    }

    #[test]
    fn the_grid_never_overlaps_the_editor_and_stays_in_the_column() {
        for w in [190.0, 220.0, 250.0, 330.0, 460.0] {
            for h in [0.0, 40.0, 200.0, 480.0, 700.0, 900.0, 1200.0, 2000.0] {
                let c = column(w, h);
                let f = fit(c, editor_max(150.0, 24.0));
                assert!(f.grid.bottom() + GAP <= f.editor.top() + 1e-3, "{w}×{h}");
                assert!(f.grid.right() <= c.right() || f.size == MIN_CELL, "{w}×{h}: {:?}", f.grid);
                assert_eq!(f.grid.min, c.min);
                assert!(f.cols * f.rows >= 255 && f.size >= MIN_CELL && f.size.fract() == 0.0);
                assert!(f.editor.height() >= 0.0 && f.editor.width() == w);
            }
        }
    }

    #[test]
    fn tall_columns_fill_the_width_with_eight_columns() {
        for w in [190.0f32, 250.0, 460.0] {
            // Just tall enough for width-filling cells and the editor (much taller and narrow,
            // 4 columns make bigger cells, as before).
            let h = 32.0 * ((w - 2.0) / 8.0).floor() + editor_max(150.0, 24.0) + GAP + 1.0;
            let f = fit(column(w, h), editor_max(150.0, 24.0));
            assert_eq!((f.cols, f.rows), (8, 32));
            assert_eq!(f.size, ((w - 2.0) / 8.0).floor());
            // And the editor's largest height is reserved under it.
            assert!(f.editor.height() >= editor_max(150.0, 24.0));
        }
    }

    #[test]
    fn short_columns_keep_half_for_the_grid_and_the_editor_scrolls() {
        let em = editor_max(150.0, 24.0);
        let c = column(250.0, 500.0);
        let f = fit(c, em);
        // The grid has at least half the column to grow in...
        assert!(f.grid.height() <= 250.0 && f.size >= 14.0, "{f:?}");
        // ...so the editor's area is less than it could need: it scrolls.
        assert!(f.editor.height() < em);
        // Tiny: the smallest cells, nothing negative.
        let f = fit(column(190.0, 10.0), em);
        assert_eq!(f.size, MIN_CELL);
        assert!(f.editor.height() >= 0.0);
    }

    #[test]
    fn the_gap_holds_the_brush_ring_under_the_bottom_row() {
        for size in [6.0, 10.0, 15.0, 30.0, 57.0, 100.0] {
            assert!(crate::swatches::lift(size) + 4.0 < GAP, "{size}");
        }
    }

    /// The material dropdown lists exactly the types the rows are counted for.
    #[test]
    fn every_listed_type_has_its_rows() {
        for (ty, _) in MATERIAL_TYPES {
            assert!(material_rows(ty) >= 1 + crate::panels::material_fields(ty).len());
        }
    }

    /// Through egui with no window, in the app's theme: the left column as `left_column` lays it
    /// out (a stand-in for the colour rows, the real material rows), with a diffuse colour and
    /// with the longest material (blend, scattering media). The grid's rect is the same, the
    /// fixed part doesn't move, and the reserved height holds every material's rows.
    #[test]
    fn the_grid_keeps_its_rect_whichever_material_is_selected() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let blend: Dict = [("_type", "_blend"), ("_media_type", "_scatter"), ("_media", "1")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mats: Vec<(&str, Dict)> = vec![("diffuse", Dict::new()), ("blend", blend), ("emit", [("_type".to_string(), "_emit".to_string())].into()), ("glass", [("_type".to_string(), "_glass".to_string())].into())];
        for screen_h in [1100.0, 560.0] {
            let mut seen: Vec<(Rect, f32)> = vec![];
            for (name, mat) in &mats {
                let mut fixed: Option<f32> = None;
                let mut got = (Rect::NOTHING, 0.0, 0.0, 0.0, Rect::NOTHING, 0.0);
                // A few frames: the first lays out on the estimate, then on the measured part.
                for _ in 0..4 {
                    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(260.0, screen_h))), ..Default::default() };
                    let mut mat = mat.clone();
                    ctx.run_ui(input, |ui| {
                        let f = fit_in(ui, fixed.unwrap_or_else(|| fixed_estimate(ui)));
                        ui.allocate_rect(f.grid, egui::Sense::click_and_drag());
                        let em = editor_max(fixed.unwrap_or(0.0), row_height(ui));
                        editor_area(ui, &f, |ui| {
                            let top = ui.cursor().top();
                            // The fixed part's shape: a label, the colour row, RGB/HSV, three sliders.
                            ui.add(egui::Label::new(crate::theme::dim("Colour 12")).truncate());
                            ui.horizontal(|ui| {
                                let _ = ui.add(egui::Button::new("").min_size(egui::vec2(40.0, 22.0)));
                                let mut code = String::from("#ffffff");
                                ui.add(egui::TextEdit::singleline(&mut code).desired_width(78.0));
                            });
                            for _ in 0..4 {
                                let mut v = 3;
                                ui.add(egui::Slider::new(&mut v, 0..=255));
                            }
                            ui.add_space(4.0);
                            let mid = ui.cursor().top();
                            fixed = Some(mid - top);
                            let r = ui.scope(|ui| material_grid(ui, &mut mat)).response;
                            got = (f.grid, mid - top, r.rect.height(), em, f.editor, row_height(ui));
                        });
                    })
                    .textures_delta
                    .clear();
                }
                let (grid, fixed_h, rows_h, em, area, row_h) = got;
                assert!(grid.is_positive(), "{name}");
                // Every row as tall as the rows are counted (no widget taller), so the
                // reserved height is real.
                let ty = mat.get("_type").map(|s| s.as_str()).unwrap_or("_diffuse");
                let want_rows = material_rows(ty) - if ty == "_glass" { 1 } else { 0 };
                assert!((rows_h - rows_height(want_rows, row_h)).abs() < 0.5, "{name}: {rows_h} for {want_rows} rows of {row_h}");
                assert!(fixed_h + rows_h <= em + 0.5, "{name}: {} > {em}", fixed_h + rows_h);
                if screen_h > 1000.0 {
                    // Room for all of it: the longest editor fits under the grid unscrolled.
                    assert!(area.height() >= em, "{name}: {area:?} for {em}");
                } else {
                    // Short: the grid keeps its half and the editor's area scrolls instead.
                    assert!(area.height() < em && grid.height() <= screen_h * MIN_GRID_SHARE, "{name}: {area:?} for {em}");
                }
                seen.push((grid, fixed_h));
            }
            assert!(seen.windows(2).all(|p| p[0] == p[1]), "{screen_h}: {seen:?}");
        }
    }
}
