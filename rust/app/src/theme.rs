//! The web app's look (src/app.css): dark neutral greys, IBM Plex Sans Condensed, ink buttons
//! and one blue accent for live and selected things.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub const WELL: Color32 = Color32::from_rgb(0x14, 0x15, 0x18);
pub const BENCH: Color32 = Color32::from_rgb(0x1d, 0x1e, 0x22);
pub const SLAB: Color32 = Color32::from_rgb(0x25, 0x27, 0x2c);
pub const RULE: Color32 = Color32::from_rgb(0x31, 0x34, 0x3a);
pub const INK: Color32 = Color32::from_rgb(0xe6, 0xe7, 0xea);
pub const DIM: Color32 = Color32::from_rgb(0x8d, 0x92, 0x9b);
pub const LIVE: Color32 = Color32::from_rgb(0x10, 0xb7, 0xf0);

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("plex".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/PlexCond-Regular.ttf"))));
    fonts.font_data.insert("plex-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/PlexCond-SemiBold.ttf"))));
    fonts.font_data.insert("phosphor".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Phosphor.ttf"))));
    let prop = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
    prop.insert(0, "plex".into());
    prop.push("phosphor".into());
    fonts.families.insert(FontFamily::Name("semibold".into()), vec!["plex-semibold".into(), "plex".into(), "phosphor".into()]);
    ctx.set_fonts(fonts);

    let mut style = (*ctx.global_style()).clone();
    // Type scale: 11 / 12 / 13 px, like the web app.
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Monospace, FontId::monospace(12.0)),
        (TextStyle::Heading, FontId::new(13.0, FontFamily::Name("semibold".into()))),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.window_margin = egui::Margin::same(16);

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BENCH;
    v.window_fill = BENCH;
    v.extreme_bg_color = WELL;
    v.faint_bg_color = SLAB;
    v.override_text_color = Some(INK);
    v.hyperlink_color = LIVE;
    v.selection.bg_fill = LIVE.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, LIVE);
    v.window_stroke = Stroke::new(1.0, RULE);
    let r = CornerRadius::same(4);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, BENCH, RULE),
        (&mut v.widgets.inactive, SLAB, RULE),
        (&mut v.widgets.hovered, Color32::from_rgb(0x2e, 0x31, 0x37), Color32::from_rgb(0x44, 0x48, 0x50)),
        (&mut v.widgets.active, Color32::from_rgb(0x36, 0x3a, 0x41), DIM),
        (&mut v.widgets.open, SLAB, RULE),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.corner_radius = r;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, DIM);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, INK);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, INK);
    v.widgets.active.fg_stroke = Stroke::new(1.0, INK);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|s| *s = style.clone());
}

/// A section heading in a side panel.
pub fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text).text_style(TextStyle::Heading));
}

/// Small grey text.
pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).small().color(DIM)
}
