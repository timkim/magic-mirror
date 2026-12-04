//! The side columns keep the width the user gave them: only dragging a column's edge resizes it.
//!
//! egui's side panel remembers the width of what was drawn in it, so a row wider than the column
//! (a slider sized from the column's width plus a value field that grows with its text, "-0.82"
//! being wider than "0.00") made the column wider, the next frame's slider wider again, and so
//! on while the value was being dragged. `within` draws a column's contents in a child that
//! tells the panel exactly the column's current width, whatever is drawn in it; `row` and `put`
//! lay out label / control / value rows inside that width, each part in a fixed place, so
//! nothing is drawn past the column's edge either.

use eframe::egui::{self, Pos2, Rect, Ui, UiBuilder};

/// Draw a side column's contents in exactly the width it has now: whatever they draw, the panel
/// is told only that width (and the height used), so its remembered width never changes.
pub fn within<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let mut child = ui.new_child(UiBuilder::new().id_salt("column-fit").max_rect(rect).layout(*ui.layout()));
    let r = add(&mut child);
    let h = child.min_rect().height().clamp(0.0, rect.height().max(0.0));
    ui.advance_cursor_after_rect(Rect::from_min_size(rect.min, egui::vec2(rect.width(), h)));
    r
}

/// Draw `add` in `rect` (left to right, centred up and down) without the parent seeing its
/// size: a widget wider than `rect` can't widen anything around it, and is cut off a couple of
/// points past it (room for a hovered widget's outline).
pub fn put<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.shrink_clip_rect(rect.expand(2.0));
    add(&mut child)
}

/// Where a row's parts go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowRects {
    pub label: Rect,
    /// The slider or dropdown: what's left between the label and the value.
    pub control: Rect,
    /// The value field at the right (zero wide in rows without one).
    pub value: Rect,
}

/// Between the label and the control, and between the control and the value.
pub const LABEL_GAP: f32 = 10.0;
pub const VALUE_GAP: f32 = 6.0;

/// The parts of a row `row`: a label `label_w` wide (at most 40% of the row), a value `value_w`
/// wide at the right (none if 0), the control in between. All inside `row`.
pub fn row_rects(row: Rect, label_w: f32, value_w: f32) -> RowRects {
    let w = row.width().max(0.0);
    let label_w = label_w.min(w * 0.4).max(0.0);
    let value_w = value_w.min((w - label_w - LABEL_GAP).max(0.0));
    let value_gap = if value_w > 0.0 { VALUE_GAP } else { 0.0 };
    let (top, bottom) = (row.top(), row.bottom());
    let label = Rect::from_min_max(Pos2::new(row.left(), top), Pos2::new(row.left() + label_w, bottom));
    let value = Rect::from_min_max(Pos2::new(row.right() - value_w, top), Pos2::new(row.right(), bottom));
    let c0 = (label.right() + LABEL_GAP).min(row.right());
    let c1 = (value.left() - value_gap).max(c0);
    RowRects { label, control: Rect::from_min_max(Pos2::new(c0, top), Pos2::new(c1, bottom)), value }
}

/// Take one row `h` tall across the whole of `ui`'s width and say where its parts go.
pub fn row(ui: &mut Ui, h: f32, label_w: f32, value_w: f32) -> RowRects {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(0.0), h), egui::Sense::hover());
    row_rects(rect, label_w, value_w)
}

/// How wide `text` is in `style`.
pub fn text_width(ui: &Ui, text: &str, style: egui::TextStyle) -> f32 {
    egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style).size().x
}

/// The widest of `labels` in the body text.
pub fn label_width(ui: &Ui, labels: impl IntoIterator<Item = &'static str>) -> f32 {
    labels.into_iter().map(|l| text_width(ui, l, egui::TextStyle::Body)).fold(0.0, f32::max).ceil()
}

/// A number field wide enough for each of `texts` (e.g. "-0.00", "4.00") with its padding.
pub fn value_width<S: AsRef<str>>(ui: &Ui, texts: &[S]) -> f32 {
    let style = ui.style().drag_value_text_style.clone();
    let text = texts.iter().map(|t| text_width(ui, t.as_ref(), style.clone())).fold(0.0, f32::max);
    (text + 2.0 * ui.spacing().button_padding.x).max(ui.spacing().interact_size.x).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rows_parts_stay_inside_it() {
        for w in [0.0, 30.0, 120.0, 162.0, 232.0, 432.0] {
            let row = Rect::from_min_size(Pos2::new(14.0, 100.0), egui::vec2(w, 25.0));
            for (lw, vw) in [(0.0, 0.0), (70.0, 46.0), (300.0, 46.0), (70.0, 500.0), (12.0, 0.0)] {
                let r = row_rects(row, lw, vw);
                for part in [r.label, r.control, r.value] {
                    assert!(part.left() >= row.left() - 1e-3 && part.right() <= row.right() + 1e-3 && part.width() >= 0.0, "{w} {lw} {vw}: {r:?}");
                    assert_eq!((part.top(), part.bottom()), (row.top(), row.bottom()));
                }
                assert!(r.label.right() <= r.control.left() && r.control.right() <= r.value.left() + 1e-3, "{w} {lw} {vw}: {r:?}");
                // The label never takes more than 40% of the row.
                assert!(r.label.width() <= w * 0.4 + 1e-3);
            }
        }
        // No value: the control runs to the row's end.
        let row = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 25.0));
        assert_eq!(row_rects(row, 60.0, 0.0).control.right(), 200.0);
    }

    /// The parts depend on the row's width only, never on what is drawn in them.
    #[test]
    fn put_does_not_widen_its_parent() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let mut seen = Rect::NOTHING;
        let narrow = Rect::from_min_size(Pos2::new(10.0, 10.0), egui::vec2(100.0, 200.0));
        ctx.run_ui(input, |ui| {
            let r = ui
                .scope_builder(UiBuilder::new().max_rect(narrow), |ui| {
                    let row = row(ui, 25.0, 40.0, 40.0);
                    put(ui, row.value, |ui| ui.add(egui::Label::new("a value much wider than its field").extend()));
                })
                .response;
            seen = r.rect;
        })
        .textures_delta
        .clear();
        assert_eq!(seen.width(), 100.0, "{seen:?}");
    }
}
