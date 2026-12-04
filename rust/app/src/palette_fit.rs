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

/// The grid goes 16 × 16 only when 8 columns would fill less than this share of the column's
/// width (their cells held small by the column's height)...
pub const WIDE_ENTER_SHARE: f32 = 0.6;
/// ...and 16 columns make cells at least this much bigger.
pub const WIDE_ENTER_GAIN: f32 = 1.5;
/// Once 16 × 16, it goes back to 8 × 32 only when 8 columns would fill this share or more, or
/// 16 columns no longer gain this much: the gap between the two keeps it from flipping back and
/// forth while the column's edge is dragged.
pub const WIDE_LEAVE_SHARE: f32 = 0.7;
pub const WIDE_LEAVE_GAIN: f32 = 1.3;

/// The layout of a column `column` whose editor can be up to `editor_max` tall.
#[cfg(test)]
pub fn fit(column: Rect, editor_max: f32) -> Fit {
    fit_after(column, editor_max, None)
}

/// Cells for `cols` columns in `avail`.
fn cell(avail: egui::Vec2, cols: usize) -> f32 {
    (avail.x / cols as f32).min(avail.y / 255usize.div_ceil(cols) as f32).floor()
}

/// 8 or 16 columns for `avail`, the grid having had `prev` columns last frame. MagicaVoxel's
/// palette (and Tim's files, organised in rows of 8) is 8 wide, so that's the layout unless the
/// column is clearly made wide for more: 8 columns, capped by the height, would leave most of
/// the width empty and 16 make clearly bigger cells.
pub fn columns_for(avail: egui::Vec2, prev: Option<usize>) -> usize {
    let (s8, s16) = (cell(avail, 8), cell(avail, 16));
    if avail.x <= 0.0 || s8 <= 0.0 {
        return 8;
    }
    let share = 8.0 * s8 / avail.x;
    let gain = s16 / s8;
    let (share_max, gain_min) = if prev == Some(16) { (WIDE_LEAVE_SHARE, WIDE_LEAVE_GAIN) } else { (WIDE_ENTER_SHARE, WIDE_ENTER_GAIN) };
    if share < share_max && gain >= gain_min { 16 } else { 8 }
}

/// `fit`, the grid having had `prev` columns last frame (see `columns_for`).
pub fn fit_after(column: Rect, editor_max: f32, prev: Option<usize>) -> Fit {
    let h = column.height().max(0.0);
    let budget = (h - editor_max - GAP).max(h * MIN_GRID_SHARE);
    // A point spare across (as the column has always had).
    let avail = egui::vec2((column.width() - 2.0).max(0.0), budget);
    let cols = columns_for(avail, prev);
    let size = cell(avail, cols).max(MIN_CELL);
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
    // Last frame's columns, for the gap between going 16 wide and coming back (`columns_for`).
    let id = egui::Id::unique("palette-fit-columns");
    let prev = ui.data(|d| d.get_temp::<usize>(id));
    let f = fit_after(ui.available_rect_before_wrap(), editor_max(fixed, row_height(ui)), prev);
    ui.data_mut(|d| d.insert_temp(id, f.cols));
    f
}

/// Draw `editor` in its area under the grid, scrolling where it's taller than the area. The
/// area is exactly the column's width: what the editor draws can't widen it (column_fit.rs).
pub fn editor_area(ui: &mut egui::Ui, f: &Fit, editor: impl FnOnce(&mut egui::Ui)) {
    ui.advance_cursor_after_rect(f.editor);
    let mut area = ui.new_child(egui::UiBuilder::new().id_salt("colour-editor-area").max_rect(f.editor).layout(*ui.layout()));
    egui::ScrollArea::vertical().id_salt("colour-editor").auto_shrink([false, false]).max_width(f.editor.width()).show(&mut area, |ui| editor(ui));
}

/// Every label the material rows show (the label column is as wide as the longest, so the
/// rows don't shift when another material is picked).
fn material_labels() -> impl Iterator<Item = &'static str> {
    ["Material", "Media", "Phase"].into_iter().chain(MATERIAL_TYPES.iter().flat_map(|t| crate::panels::material_fields(t.0).iter().map(|f| f.1)))
}

/// What the material rows' value field must hold: any value in their ranges, two decimals
/// ("-0.00" for Phase, each range's ends). A value from a file far past them (MagicaVoxel
/// doesn't check) is cut off at the field's edge rather than widening the column.
pub fn value_texts() -> Vec<String> {
    let ranges = MATERIAL_TYPES.iter().flat_map(|t| crate::panels::material_fields(t.0).iter()).map(|f| (f.2, f.3)).chain([(-0.9, 0.9)]);
    std::iter::once("-0.00".to_string()).chain(ranges.flat_map(|(a, b)| [format!("{a:.2}"), format!("{b:.2}")])).collect()
}

/// The material part of the editor: the Material dropdown, Media and Phase where the type has
/// them, and its sliders, each row `row_height` tall. Returns (changed, done: an undo step to
/// seal).
pub fn material_grid(ui: &mut egui::Ui, mat: &mut Dict) -> (bool, bool) {
    let ty = mat.get("_type").cloned().unwrap_or_else(|| "_diffuse".into());
    let (mut changed, mut done) = (false, false);
    let row_h = row_height(ui);
    // Each row inside the column's width (column_fit.rs): the label column as wide as the
    // longest label, the value field as wide as the widest value, the slider or dropdown what
    // is left. A value's text can't change a row's width.
    let label_w = crate::column_fit::label_width(ui, material_labels());
    let value_w = crate::column_fit::value_width(ui, &value_texts());
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let label = |ui: &mut egui::Ui, rect: Rect, text: &str| crate::column_fit::put(ui, rect, |ui| ui.add(egui::Label::new(crate::theme::dim(text)).truncate()));
        let r = crate::column_fit::row(ui, row_h, label_w, 0.0);
        label(ui, r.label, "Material");
        let mut pick = ty.clone();
        let shown = MATERIAL_TYPES.iter().find(|t| t.0 == ty || (ty == "_cloud" && t.0 == "_media")).map(|t| t.1).unwrap_or("Diffuse");
        crate::column_fit::put(ui, r.control, |ui| {
            egui::ComboBox::from_id_salt("mat-type").selected_text(shown).width(r.control.width()).truncate().show_ui(ui, |ui| {
                for (v, l) in MATERIAL_TYPES {
                    ui.selectable_value(&mut pick, v.to_string(), l);
                }
            })
        });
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
            let r = crate::column_fit::row(ui, row_h, label_w, 0.0);
            label(ui, r.label, "Media");
            let mut pick = kind;
            crate::column_fit::put(ui, r.control, |ui| {
                egui::ComboBox::from_id_salt("mat-media").selected_text(kinds[kind as usize].1).width(r.control.width()).truncate().show_ui(ui, |ui| {
                    for (k, (_, l, tip)) in kinds.iter().enumerate() {
                        ui.selectable_value(&mut pick, k as u32, *l).on_hover_text(*tip);
                    }
                })
            });
            if pick != kind {
                mat.insert("_media_type".into(), kinds[pick as usize].0.into());
                mat.insert("_media".into(), pick.to_string());
                changed = true;
                done = true;
            }
        }
        let scatters = tyn != 0 && matches!(magic_prism::materials::media_kind(Some(mat), tyn), 1 | 3);
        let extra: &[(&str, &str, f64, f64, f64)] = if scatters { &[("_g", "Phase", -0.9, 0.9, 0.0)] } else { &[] };
        for &(key, text, min, max, def) in crate::panels::material_fields(&now).iter().chain(extra) {
            let r = crate::column_fit::row(ui, row_h, label_w, value_w);
            label(ui, r.label, text);
            let mut v: f64 = mat.get(key).and_then(|x| x.parse().ok()).unwrap_or(def);
            // The slider fills its part; its number is the field at the right, the same width
            // whatever it shows.
            let s = crate::column_fit::put(ui, r.control, |ui| {
                ui.spacing_mut().slider_width = r.control.width();
                ui.add(crate::fields::ranged_slider(&mut v, min..=max).show_value(false).max_decimals(2))
            });
            let d = crate::column_fit::put(ui, r.value, |ui| {
                ui.add(crate::fields::ranged_drag(&mut v, min..=max).speed((max - min) / 200.0).max_decimals(2).min_size(egui::vec2(r.value.width(), ui.spacing().interact_size.y)))
            });
            if s.changed() || d.changed() {
                mat.insert(key.into(), format!("{}", (v * 1000.0).round() / 1000.0));
                changed = true;
            }
            done |= s.drag_stopped() || d.drag_stopped() || d.lost_focus();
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
            // Just tall enough for width-filling cells and the editor.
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

    /// The column at its default width (250 points, 14 of margin each side) and at the width
    /// 0.14.7's bug left it at (about 262), in short and tall windows: 8 × 32 like MagicaVoxel.
    /// 0.14.7 went 16 × 16 at 262 in a 900-point window.
    #[test]
    fn the_grid_stays_eight_wide_unless_the_column_is_made_much_wider() {
        let em = editor_max(150.0, 24.0);
        for panel in [190.0, 250.0, 262.0, 300.0] {
            for h in [800.0, 826.0, 1100.0, 1400.0] {
                let f = fit(column(panel - 28.0, h), em);
                assert_eq!((f.cols, f.rows), (8, 32), "{panel} × {h}: {f:?}");
            }
        }
        // A very short column (a window about 650 points tall): 8 columns would make 8-point
        // cells, 16 make 13-point ones, so 16 × 16, as before.
        let f = fit(column(222.0, 560.0), em);
        assert_eq!((f.cols, f.size), (16, 13.0), "{f:?}");
        // Made wide in a short window: 8 columns would fill a third of it with small cells.
        let f = fit(column(460.0 - 28.0, 826.0), em);
        assert_eq!((f.cols, f.rows), (16, 16), "{f:?}");
        assert!(f.grid.right() <= column(432.0, 826.0).right());
        // Wide but tall enough for 8 columns to fill it: still 8.
        let f = fit(column(432.0, 2000.0), em);
        assert_eq!(f.cols, 8, "{f:?}");
    }

    /// Dragging the column's edge out and back, a point at a time: 8 × 32 turns 16 × 16 once on
    /// the way out and back once on the way in, at a narrower width, so it can't flicker
    /// between the two around one width.
    #[test]
    fn dragging_the_edge_switches_once_each_way_with_a_gap() {
        let em = editor_max(150.0, 24.0);
        for h in [600.0, 826.0, 1000.0] {
            let mut prev = None;
            let mut cols = vec![];
            let widths: Vec<f32> = (162..=432).chain((162..=432).rev()).map(|w| w as f32).collect();
            for &w in &widths {
                let c = column(w, h);
                let f = fit_after(c, em, prev);
                assert!(f.grid.right() <= c.right() + 1e-3 && f.grid.bottom() + GAP <= f.editor.top() + 1e-3, "{w} × {h}: {f:?}");
                prev = Some(f.cols);
                cols.push(f.cols);
            }
            let flips: Vec<(f32, usize)> = cols.windows(2).zip(&widths[1..]).filter(|(p, _)| p[0] != p[1]).map(|(p, w)| (*w, p[1])).collect();
            match flips.as_slice() {
                [] => assert!(cols.iter().all(|&c| c == 8), "{h}"),
                [(out, 16), (back, 8)] => assert!(back + 16.0 <= *out, "{h}: out at {out}, back at {back}"),
                f => panic!("{h}: {f:?}"),
            }
        }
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


/// Tim on 0.14.7: dragging a Cloud colour's Phase slider to the left, and on past its end,
/// widened the whole palette column (and the grid re-flowed from 8 to 16 columns). Through egui
/// with no window, in the app's theme: the palette panel as app.rs makes it, holding the left
/// column as `left_column` lays it out (the colour rows as palette.rs draws them, the real
/// material rows).
#[cfg(test)]
mod panel_width {
    use super::*;
    use egui::{Event, PointerButton};

    const SCREEN: egui::Vec2 = egui::vec2(1400.0, 900.0);

    fn cloud(g: &str, d: &str) -> Dict {
        [("_type", "_media"), ("_media_type", "_scatter"), ("_media", "1"), ("_d", d), ("_g", g)].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// What one frame drew.
    #[derive(Debug, Clone, Copy)]
    struct Seen {
        /// The palette panel's width.
        panel: f32,
        grid: Rect,
        cols: usize,
        /// The editor's area and the rect its rows took.
        area: Rect,
        content: Rect,
        /// The last material row (Phase, for a scattering cloud).
        last_row: Rect,
    }

    /// One frame of the app's palette panel with `mat` selected.
    fn frame(ctx: &egui::Context, mat: &mut Dict, events: Vec<Event>) -> Seen {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)), events, ..Default::default() };
        let mut seen = None;
        ctx.run_ui(input, |ui| {
            // app.rs's side frame and the palette panel's sizes.
            let side = egui::Frame::new().fill(crate::theme::BENCH).inner_margin(egui::Margin::same(14)).stroke(egui::Stroke::new(1.0, crate::theme::RULE));
            let mut open = true;
            let mut inner = None;
            let r = egui::Panel::left("palette").default_size(250.0).size_range(190.0..=460.0).frame(side).show_collapsible(ui, &mut open, |ui| {
                crate::column_fit::within(ui, |ui| {
                    let f = fit_in(ui, fixed_estimate(ui));
                    ui.allocate_rect(f.grid, egui::Sense::click_and_drag());
                    let mut content = Rect::NOTHING;
                    let mut last_row = Rect::NOTHING;
                    editor_area(ui, &f, |ui| {
                        // material_editor: the colour's number (three selected), the colour
                        // row, RGB / HSV, the channels, then the material rows.
                        ui.add(egui::Label::new(crate::theme::dim("Colour 12 (3 selected: the menu's paste and sort act on all)")).truncate());
                        ui.horizontal(|ui| {
                            let _ = ui.add(egui::Button::new("").min_size(egui::vec2(40.0, 22.0)));
                            let mut code = String::from("#ffffff");
                            ui.add(egui::TextEdit::singleline(&mut code).desired_width(78.0).font(egui::TextStyle::Monospace));
                        });
                        ui.horizontal(|ui| {
                            let _ = ui.selectable_label(true, "RGB");
                            let _ = ui.selectable_label(false, "HSV");
                        });
                        for (name, mut v) in [("R", 255), ("G", 8), ("B", 100)] {
                            crate::palette::channel_row(ui, name, &mut v, false);
                        }
                        ui.add_space(4.0);
                        let rows = ui.scope(|ui| material_grid(ui, mat)).response.rect;
                        last_row = Rect::from_min_max(Pos2::new(rows.left(), rows.bottom() - row_height(ui)), rows.max);
                        content = ui.min_rect();
                    });
                    inner = Some((f, content, last_row));
                });
            });
            let (f, content, last_row) = inner.unwrap();
            seen = Some(Seen { panel: r.unwrap().response.rect.width(), grid: f.grid, cols: f.cols, area: f.editor, content, last_row });
        })
        .textures_delta
        .clear();
        seen.unwrap()
    }

    fn same(a: &Seen, b: &Seen, what: &str) {
        assert_eq!(a.panel, b.panel, "{what}: the panel's width changed: {a:?} {b:?}");
        assert_eq!((a.grid, a.cols), (b.grid, b.cols), "{what}: the grid changed: {a:?} {b:?}");
        // Every row inside the column: nothing drawn past its edge.
        assert!(b.content.right() <= b.area.right() + 0.5, "{what}: the editor's rows run past the column: {b:?}");
    }

    #[test]
    fn a_material_value_never_widens_the_palette_column() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut mat = cloud("0", "0.02");
        let mut first = None;
        for _ in 0..3 {
            first = Some(frame(&ctx, &mut mat, vec![]));
        }
        let first = first.unwrap();
        assert_eq!(first.panel, 250.0, "{first:?}");
        assert_eq!(first.cols, 8, "{first:?}");
        // Tim's values, a value past the range, the widest value in one, and a long one from a
        // file: each over several frames.
        for (g, d) in [("-0.82", "0.02"), ("-1", "0.02"), ("-0.9", "100"), ("0.9", "1"), ("-0.82", "123456.789"), ("-123456", "0.02")] {
            mat = cloud(g, d);
            for k in 0..6 {
                let seen = frame(&ctx, &mut mat, vec![]);
                same(&first, &seen, &format!("Phase {g}, Density {d}, frame {k}"));
            }
            // Drawing alone doesn't change a value (fields.rs).
            assert_eq!((mat["_g"].as_str(), mat["_d"].as_str()), (g, d));
        }
    }

    #[test]
    fn dragging_the_phase_slider_past_its_end_keeps_the_column_width() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut mat = cloud("0", "0.02");
        let mut first = frame(&ctx, &mut mat, vec![]);
        for _ in 0..2 {
            first = frame(&ctx, &mut mat, vec![]);
        }
        // Press on the Phase slider (the middle of its row is on the slider), then drag far
        // past the left end of the column and on, a little at a time.
        let row = first.last_row;
        let at = Pos2::new(row.center().x, row.center().y);
        let press = |pos: Pos2, pressed: bool| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let seen = frame(&ctx, &mut mat, vec![Event::PointerMoved(at)]);
        same(&first, &seen, "hover");
        let seen = frame(&ctx, &mut mat, vec![press(at, true)]);
        same(&first, &seen, "press");
        let mut x = at.x;
        for k in 0..40 {
            x -= 25.0;
            let seen = frame(&ctx, &mut mat, vec![Event::PointerMoved(Pos2::new(x, at.y + (k % 3) as f32))]);
            same(&first, &seen, &format!("drag to {x}"));
        }
        // The value went to the slider's end, and no further.
        assert_eq!(mat["_g"], "-0.9");
        let seen = frame(&ctx, &mut mat, vec![press(Pos2::new(x, at.y), false)]);
        same(&first, &seen, "release");
        for _ in 0..3 {
            let seen = frame(&ctx, &mut mat, vec![]);
            same(&first, &seen, "after");
        }
    }

    /// The Camera section's Target (three numbers in a row) in the right column, as app.rs
    /// draws it: long numbers don't widen the column either.
    #[test]
    fn long_camera_numbers_never_widen_the_right_column() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut s = crate::schema::defaults();
        let mut widths = vec![];
        for (k, target) in [[0.0, 0.0, 0.0], [-12345.5, 99999.5, -0.5], [-1234567.5, -1234567.5, -1234567.5]].iter().enumerate() {
            s.set("cam.target", serde_json::json!(target));
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)), ..Default::default() };
                ctx.run_ui(input, |ui| {
                    let side = egui::Frame::new().inner_margin(egui::Margin::same(14));
                    let mut open = true;
                    let r = egui::Panel::right("right").default_size(320.0).size_range(260.0..=520.0).frame(side).show_collapsible(ui, &mut open, |ui| {
                        crate::column_fit::within(ui, |ui| {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| crate::schema::show(ui, &mut s, &crate::schema::CAMERA));
                        })
                    });
                    widths.push((k, r.unwrap().response.rect.width()));
                })
                .textures_delta
                .clear();
            }
        }
        assert!(widths.iter().all(|w| w.1 == 320.0), "{widths:?}");
    }
}
