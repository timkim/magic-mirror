//! The palette grid's swatches and how the brush colour, the other selected colours and the
//! colour under the pointer are marked on them.
//!
//! The brush colour must show at a glance on any colour (white, yellow and black included) and
//! among 255 swatches, so it never rests on one contrast: a two-tone ring (dark, light, dark)
//! that also covers the edges of the swatches around it, and the swatch itself drawn a little
//! bigger than its cell, last, so it looks raised. The other selected colours get a lighter
//! version of the ring inside their cell, and the colour under the pointer a thin one. Cells and
//! hit areas don't move: only the painting changes.

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, StrokeKind};
use magic_prism::vox::Dict;
use std::collections::{BTreeSet, HashMap, HashSet};

/// The ring's dark and light tones.
pub const DARK: Color32 = Color32::from_rgb(0x06, 0x07, 0x09);
pub const LIGHT: Color32 = Color32::WHITE;

/// How a swatch is marked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// The brush colour: the raised swatch in a thick ring.
    Brush,
    /// Another selected colour: a lighter ring inside the cell.
    Selected,
    /// Under the pointer: a thin ring inside the cell.
    Hover,
}

/// One band of a ring: a stroke of `width` just inside `rect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub rect: Rect,
    pub width: f32,
    pub dark: bool,
    /// How opaque (1: fully).
    pub alpha: f32,
}

/// Where a marked swatch's paint goes. Fixed-size, so marking costs no allocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// The bands, outermost first; `n` of them are used.
    pub bands: [Band; 3],
    pub n: usize,
    /// For the brush colour, the swatch's colour drawn over its cell (bigger than it, inside
    /// the bands); `None` where the cell's own fill shows.
    pub fill: Option<Rect>,
}

impl Ring {
    pub fn bands(&self) -> &[Band] {
        &self.bands[..self.n]
    }
    /// The whole area the ring paints.
    #[cfg(test)]
    pub fn outer(&self) -> Rect {
        self.bands[0].rect
    }
}

/// How much bigger than its cell the brush colour's swatch is drawn, on each side.
pub fn lift(size: f32) -> f32 {
    (size * 0.08).clamp(1.0, 3.0)
}

/// The brush ring's bands: dark, light, dark (the light one thinner on very small cells).
fn brush_widths(size: f32) -> [f32; 3] {
    [1.0, if size < 10.0 { 1.5 } else { 2.0 }, 1.0]
}

/// The ring for a swatch in `cell` marked `mark`, on a grid of `size`-point cells, painting no
/// further out than `bounds` (what the panel shows of the grid and its margin). The brush ring
/// reaches `lift + ring width` past the cell on each side; where `bounds` stops it sooner (a
/// first or last row or column against a clipped edge), that side comes in so the whole ring
/// still shows, over the cell's own edge instead of the neighbour's.
pub fn ring(mark: Mark, cell: Rect, size: f32, bounds: Rect) -> Ring {
    let band = |rect: Rect, width: f32, dark: bool, alpha: f32| Band { rect, width, dark, alpha };
    let none = band(Rect::NOTHING, 0.0, false, 0.0);
    match mark {
        Mark::Brush => {
            let w = brush_widths(size);
            let want = lift(size) + w.iter().sum::<f32>();
            let outer = Rect::from_min_max(
                Pos2::new(cell.left() - want.min(cell.left() - bounds.left()).max(0.0), cell.top() - want.min(cell.top() - bounds.top()).max(0.0)),
                Pos2::new(cell.right() + want.min(bounds.right() - cell.right()).max(0.0), cell.bottom() + want.min(bounds.bottom() - cell.bottom()).max(0.0)),
            );
            // Where there's no room outside and the cells are tiny, thinner bands, so the swatch
            // keeps at least a third of its size.
            let room = (outer.width().min(outer.height()) - size / 3.0) / 2.0;
            let w = w.map(|x| x * (room / w.iter().sum::<f32>()).clamp(0.25, 1.0));
            let b1 = outer.shrink(w[0]);
            let b2 = b1.shrink(w[1]);
            Ring { bands: [band(outer, w[0], true, 1.0), band(b1, w[1], false, 1.0), band(b2, w[2], true, 1.0)], n: 3, fill: Some(b2.shrink(w[2])) }
        }
        Mark::Selected => {
            // Inside the cell (as its own fill is drawn, half a point in), so a run of selected
            // colours doesn't cover itself.
            let o = cell.shrink(0.5);
            let w = if size < 10.0 { [0.75, 1.0, 0.5] } else { [1.0, 1.5, 0.75] };
            let b1 = o.shrink(w[0]);
            Ring { bands: [band(o, w[0], true, 0.9), band(b1, w[1], false, 0.9), band(b1.shrink(w[1]), w[2], true, 0.9)], n: 3, fill: None }
        }
        Mark::Hover => {
            let o = cell.shrink(0.5);
            Ring { bands: [band(o, 1.0, false, 0.7), band(o.shrink(1.0), 1.0, true, 0.5), none], n: 2, fill: None }
        }
    }
}

/// Paint a ring's bands (and, for the brush colour, its raised swatch in `colour`).
pub fn paint_ring(painter: &Painter, r: &Ring, colour: Color32) {
    if let Some(f) = r.fill {
        // Under the bands, so the inner dark line sits on its edge.
        painter.rect_filled(f.expand(0.5), 0.0, colour);
    }
    for b in r.bands() {
        let c = if b.dark { DARK } else { LIGHT }.gamma_multiply(b.alpha);
        painter.rect_stroke(b.rect, 0.0, Stroke::new(b.width, c), StrokeKind::Inside);
    }
}

/// The palette grid: `cols` × `rows` cells of `size` points from `rect.min`, colour 1 at the
/// bottom left (as in MagicaVoxel).
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub rect: Rect,
    pub cols: usize,
    pub rows: usize,
    pub size: f32,
}

impl Grid {
    /// The cell of palette colour `i` (1-255).
    pub fn cell(&self, i: usize) -> Rect {
        let k = i - 1;
        Rect::from_min_size(self.rect.min + egui::vec2((k % self.cols) as f32 * self.size, (self.rows - 1 - k / self.cols) as f32 * self.size), egui::vec2(self.size, self.size))
    }
}

/// The corner mark of a material other than diffuse, if colour `i` has one.
fn material_mark(materials: &HashMap<i32, Dict>, i: usize) -> Option<Color32> {
    let ty = materials.get(&(i as i32)).and_then(|m| m.get("_type")).map(|t| t.as_str()).unwrap_or("_diffuse");
    match ty {
        "_metal" => Some(Color32::from_rgb(0xd8, 0xdc, 0xe4)),
        "_glass" => Some(Color32::from_rgb(0x7f, 0xe3, 0xff)),
        "_emit" => Some(Color32::from_rgb(0xff, 0xd4, 0x3b)),
        "_blend" => Some(Color32::from_rgb(0xc3, 0x9b, 0xff)),
        "_media" | "_cloud" => Some(Color32::from_rgb(0xff, 0xff, 0xff)),
        _ => None,
    }
}

/// The corner triangle in the top right of `r`.
fn paint_material_mark(painter: &Painter, r: Rect, size: f32, m: Color32) {
    let t = (size * 0.45).max(4.0);
    let tr = r.right_top() + egui::vec2(-0.5, 0.5);
    painter.add(egui::Shape::convex_polygon(vec![tr, tr + egui::vec2(-t, 0.0), tr + egui::vec2(0.0, t)], m, Stroke::new(0.5, Color32::from_black_alpha(160))));
}

/// What the grid shows.
pub struct Look<'a> {
    pub palette: &'a [[u8; 4]; 256],
    pub materials: &'a HashMap<i32, Dict>,
    /// Colours the voxels use (a dot), and whether the unused ones are dimmed.
    pub used: &'a HashSet<u8>,
    pub mask: bool,
    /// The brush colour, the other selected colours, and the colour under the pointer.
    pub brush: u8,
    pub sel: &'a BTreeSet<u8>,
    pub hover: Option<u8>,
}

/// Draw the grid: the swatches with `painter` (clipped to the grid), then the marks of the
/// pointer and the brush colour on top with `over` (whose clip reaches a little past the grid,
/// so the brush ring shows whole on the outer rows and columns).
pub fn draw(painter: &Painter, over: &Painter, g: &Grid, look: &Look) {
    let fill_of = |i: usize| {
        let c = look.palette[i];
        let fill = Color32::from_rgb(c[0], c[1], c[2]);
        if look.mask && !look.used.contains(&(i as u8)) { fill.gamma_multiply(0.15) } else { fill }
    };
    let brush = look.brush as usize;
    for i in 1..256usize {
        let cell = g.cell(i);
        painter.rect_filled(cell.shrink(0.5), 1.0, fill_of(i));
        if i != brush && look.sel.contains(&(i as u8)) {
            paint_ring(painter, &ring(Mark::Selected, cell, g.size, g.rect), Color32::TRANSPARENT);
        }
        if let Some(m) = material_mark(look.materials, i) {
            paint_material_mark(painter, cell, g.size, m);
        }
        if look.used.contains(&(i as u8)) && i != brush {
            painter.rect_filled(Rect::from_min_size(cell.right_bottom() - egui::vec2(3.5, 3.5), egui::vec2(3.0, 3.0)), 0.0, Color32::from_black_alpha(150));
        }
    }
    if let Some(h) = look.hover.map(|h| h as usize).filter(|&h| (1..256).contains(&h) && h != brush) {
        paint_ring(painter, &ring(Mark::Hover, g.cell(h), g.size, g.rect), Color32::TRANSPARENT);
    }
    if (1..256).contains(&brush) {
        let r = ring(Mark::Brush, g.cell(brush), g.size, over.clip_rect());
        paint_ring(over, &r, fill_of(brush));
        if let (Some(m), Some(f)) = (material_mark(look.materials, brush), r.fill) {
            paint_material_mark(over, f, g.size, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: f32, y: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), egui::vec2(15.0, 15.0))
    }

    const WIDE: Rect = Rect { min: Pos2::new(-1000.0, -1000.0), max: Pos2::new(1000.0, 1000.0) };

    #[test]
    fn the_brush_ring_is_two_tone_and_reaches_past_the_cell() {
        let c = cell(100.0, 100.0);
        let r = ring(Mark::Brush, c, 15.0, WIDE);
        let tones: Vec<bool> = r.bands().iter().map(|b| b.dark).collect();
        assert_eq!(tones, vec![true, false, true]);
        // Light band at least 2 points, dark ones 1, all opaque.
        assert!(r.bands()[1].width >= 2.0 && r.bands()[0].width >= 1.0 && r.bands()[2].width >= 1.0);
        assert!(r.bands().iter().all(|b| b.alpha == 1.0));
        // The outside reaches lift + 4 past the cell on every side; the raised swatch is bigger
        // than the cell.
        let out = lift(15.0) + 4.0;
        assert!((r.outer().left() - (c.left() - out)).abs() < 1e-4 && (r.outer().bottom() - (c.bottom() + out)).abs() < 1e-4);
        let f = r.fill.unwrap();
        assert!(f.contains_rect(c) && f.width() > c.width());
        // Bands nest, outermost first.
        assert!(r.bands[0].rect.contains_rect(r.bands[1].rect) && r.bands[1].rect.contains_rect(r.bands[2].rect) && r.bands[2].rect.contains_rect(f));
    }

    #[test]
    fn the_lift_grows_with_the_cells_within_one_to_three_points() {
        assert_eq!(lift(6.0), 1.0);
        assert!(lift(15.0) > 1.0 && lift(15.0) < 2.0);
        assert_eq!(lift(60.0), 3.0);
    }

    #[test]
    fn at_a_clipped_edge_the_ring_comes_in_and_stays_whole() {
        // A grid from (0,0), clipped 2 points left of it and flush at the top; the cell is in
        // the top left corner.
        let bounds = Rect::from_min_max(Pos2::new(-2.0, 0.0), Pos2::new(120.0, 480.0));
        let c = cell(0.0, 0.0);
        let r = ring(Mark::Brush, c, 15.0, bounds);
        assert!(bounds.contains_rect(r.outer()));
        assert_eq!((r.outer().left(), r.outer().top()), (-2.0, 0.0));
        // The free sides still reach out fully.
        assert!((r.outer().right() - (c.right() + lift(15.0) + 4.0)).abs() < 1e-4);
        // All three bands are still there at full width, and the swatch keeps most of its cell.
        assert_eq!(r.n, 3);
        let f = r.fill.unwrap();
        assert!(f.width() >= 12.0 && f.height() >= 12.0);
        // Bottom-right corner the same way.
        let c = cell(105.0, 465.0);
        let r = ring(Mark::Brush, c, 15.0, bounds);
        assert!(bounds.contains_rect(r.outer()));
        assert_eq!((r.outer().right(), r.outer().bottom()), (120.0, 480.0));
    }

    #[test]
    fn a_ring_never_turns_inside_out_on_tiny_cells() {
        let c = Rect::from_min_size(Pos2::ZERO, egui::vec2(6.0, 6.0));
        for mark in [Mark::Brush, Mark::Selected, Mark::Hover] {
            let r = ring(mark, c, 6.0, c);
            for b in r.bands() {
                assert!(b.rect.width() > 0.0 && b.rect.height() > 0.0, "{mark:?}");
            }
            if let Some(f) = r.fill {
                assert!(f.width() > 0.0, "{mark:?}");
            }
        }
    }

    #[test]
    fn selected_and_hover_rings_stay_in_their_cell_and_are_weaker() {
        let c = cell(30.0, 45.0);
        let sel = ring(Mark::Selected, c, 15.0, WIDE);
        let hov = ring(Mark::Hover, c, 15.0, WIDE);
        let brush = ring(Mark::Brush, c, 15.0, WIDE);
        for r in [&sel, &hov] {
            assert!(c.contains_rect(r.outer()) && r.fill.is_none());
            // Both tones, so neither vanishes on a light or a dark colour.
            assert!(r.bands().iter().any(|b| b.dark) && r.bands().iter().any(|b| !b.dark));
        }
        let weight = |r: &Ring| r.bands().iter().map(|b| b.width * b.alpha).sum::<f32>();
        assert!(weight(&brush) > weight(&sel) && weight(&sel) > weight(&hov));
    }

    #[test]
    fn cells_count_up_from_the_bottom_left() {
        let g = Grid { rect: Rect::from_min_size(Pos2::new(10.0, 20.0), egui::vec2(120.0, 480.0)), cols: 8, rows: 32, size: 15.0 };
        assert_eq!(g.cell(1).min, Pos2::new(10.0, 20.0 + 31.0 * 15.0));
        assert_eq!(g.cell(8).min, Pos2::new(10.0 + 7.0 * 15.0, 20.0 + 31.0 * 15.0));
        assert_eq!(g.cell(249).min, Pos2::new(10.0, 20.0));
        assert_eq!(g.cell(255).min, Pos2::new(10.0 + 6.0 * 15.0, 20.0));
    }

    /// Through egui with no window: the grid draws for a brush colour in each corner (and
    /// the last colour, on the top row's short end), with selections, a hover and material
    /// marks, and the brush ring is painted last, inside its clip, whole.
    #[test]
    fn the_grid_draws_with_the_brush_colour_in_each_corner() {
        let mut palette = [[0u8; 4]; 256];
        for (i, c) in palette.iter_mut().enumerate() {
            *c = [i as u8, 255 - i as u8, 255, 255];
        }
        palette[1] = [255, 255, 255, 255];
        let mut materials: HashMap<i32, Dict> = HashMap::new();
        for i in [1, 8, 249, 255] {
            materials.insert(i, [("_type".to_string(), "_metal".to_string())].into());
        }
        let used: HashSet<u8> = (1..=40).collect();
        let sel: BTreeSet<u8> = (1..=20).chain(240..=255).collect();
        let ctx = egui::Context::default();
        // 1: bottom left, 8: bottom right, 249: top left, 255 and 248: the top row's end and the
        // last column's top.
        for brush in [1u8, 8, 249, 255, 248] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 700.0))), ..Default::default() };
            let mut grid_rect = Rect::NOTHING;
            let mut out = ctx.run_ui(input, |ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 480.0), egui::Sense::click_and_drag());
                grid_rect = rect;
                let g = Grid { rect, cols: 8, rows: 32, size: 15.0 };
                let painter = ui.painter_at(rect);
                let over = ui.painter().with_clip_rect(rect.expand(6.0).intersect(ui.clip_rect()));
                let look = Look { palette: &palette, materials: &materials, used: &used, mask: true, brush, sel: &sel, hover: Some(100) };
                draw(&painter, &over, &g, &look);
            });
            out.textures_delta.clear();
            let shapes = &out.shapes;
            assert!(shapes.len() > 255, "{brush}: {}", shapes.len());
            // The last shapes are the brush colour's: its fill, three bands, and its metal mark
            // (colours 1, 8, 249 and 255 are metal).
            let rects: Vec<_> = shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some((s.clip_rect, r.rect, r.stroke.width)) } else { None }).collect();
            let (clip, outer, w) = rects[rects.len() - 3];
            assert_eq!(w, 1.0, "{brush}");
            assert!(clip.contains_rect(outer), "{brush}: {outer:?} outside {clip:?}");
            // At least the free sides reach fully out (this grid sits against the window's
            // left edge, so the left column's ring comes in).
            assert!(outer.width() >= 15.0 + lift(15.0) + 4.0 - 0.01 && outer.height() >= 15.0 + lift(15.0) + 4.0 - 0.01, "{brush}: {outer:?}");
            let cell = Grid { rect: grid_rect, cols: 8, rows: 32, size: 15.0 }.cell(brush as usize);
            assert!(outer.contains_rect(cell), "{brush}");
            let marked = brush != 248;
            assert_eq!(matches!(shapes.last().unwrap().shape, egui::Shape::Path(_)), marked, "{brush}");
        }
    }
}
