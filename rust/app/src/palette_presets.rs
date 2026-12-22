//! The palette switcher: the built-in palettes, palette files (Lospec's download formats), the
//! imported palettes kept between runs, and the "Palettes" list at the top of the palette column.
//!
//! Applying a palette recolours the scene without touching a voxel: each palette slot in use
//! takes the nearest colour of the new palette (in Oklab) and keeps its material, and the free
//! slots take the palette's own colours in order, to paint with. One undo step.

use crate::app::MirrorApp;
use crate::{column_fit, icons, theme};
use eframe::egui::{self, Color32, Rect, RichText, Sense};
use magic_prism::vox::VoxFile;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The most colours a palette can have: MagicaVoxel's slots 1-255.
pub const MAX: usize = 255;
/// Palette files bigger than this are refused unread.
const MAX_FILE: u64 = 20 * 1024 * 1024;
/// What "Import palette file…" opens.
const EXTENSIONS: [&str; 5] = ["hex", "gpl", "txt", "pal", "png"];

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub name: String,
    /// Who made it ("Imported" for a palette file).
    pub credit: String,
    pub colours: Vec<[u8; 3]>,
}

const BUILT_IN: [(&str, &str, &str); 4] = [
    ("PICO-8", "Lexaloffle Games", "000000 1D2B53 7E2553 008751 AB5236 5F574F C2C3C7 FFF1E8 FF004D FFA300 FFEC27 00E436 29ADFF 83769C FF77A8 FFCCAA"),
    (
        "Resurrect 64",
        "Kerrie Lake",
        "2e222f 3e3546 625565 966c6c ab947a 694f62 7f708a 9babb2 c7dcd0 ffffff 6e2727 b33831 ea4f36 f57d4a ae2334 e83b3b \
         fb6b1d f79617 f9c22b 7a3045 9e4539 cd683d e6904e fbb954 4c3e24 676633 a2a947 d5e04b fbff86 165a4c 239063 1ebc73 \
         91db69 cddf6c 313638 374e4a 547e64 92a984 b2ba90 0b5e65 0b8a8f 0eaf9b 30e1b9 8ff8e2 323353 484a77 4d65b4 4d9be6 \
         8fd3ff 45293f 6b3e75 905ea9 a884f3 eaaded 753c54 a24b6f cf657f ed8099 831c5d c32454 f04f78 f68181 fca790 fdcbb0",
    ),
    ("Sweetie 16", "GrafxKid", "1a1c2c 5d275d b13e53 ef7d57 ffcd75 a7f070 38b764 257179 29366f 3b5dc9 41a6f6 73eff7 f4f4f4 94b0c2 566c86 333c57"),
    (
        "mulfok32",
        "mulfok",
        "5ba675 6bc96c abdd64 fcef8d ffb879 ea6262 cc425e a32858 751756 390947 611851 873555 a6555f c97373 f2ae99 ffc3f2 \
         ee8fcb d46eb3 873e84 1f102a 4a3052 7b5480 a6859f d9bdc8 ffffff aee2ff 8db7ff 6d80fa 8465ec 834dc4 7d2da0 4e187c",
    ),
];

/// The built-in palettes, in the list's order.
pub static PRESETS: LazyLock<Vec<Palette>> =
    LazyLock::new(|| BUILT_IN.iter().map(|(name, credit, hex)| Palette { name: name.to_string(), credit: credit.to_string(), colours: hex.split_whitespace().filter_map(hex6).collect() }).collect());

// ---- Recolouring ----

/// An sRGB colour in Oklab.
pub fn oklab(c: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// Which of `to` looks nearest to `c` (the earlier of two as near). None if `to` is empty.
pub fn nearest(c: [u8; 3], to: &[[u8; 3]]) -> Option<usize> {
    let a = oklab(c);
    let mut best: Option<(usize, f64)> = None;
    for (i, &t) in to.iter().enumerate() {
        let b = oklab(t);
        let d: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
        if best.is_none_or(|(_, least)| d < least) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// What applying a palette does to the slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The slots whose colour changes, with their new colour (alpha kept).
    pub changes: Vec<(u8, [u8; 4])>,
    /// How many slots are in use (each takes its nearest colour).
    pub used: usize,
    /// How many of the palette's colours found a free slot.
    pub placed: usize,
}

/// Switch `palette` to the colours `to`: the slots in use take their nearest colour, the first
/// free ones the colours of `to` in order; the free slots after those stay as they are.
pub fn plan(palette: &[[u8; 4]; 256], in_use: &HashSet<u8>, to: &[[u8; 3]]) -> Plan {
    let mut out = Plan::default();
    let mut rest = to.iter();
    for i in 1..=255u8 {
        let old = palette[i as usize];
        let new = if in_use.contains(&i) {
            out.used += 1;
            nearest([old[0], old[1], old[2]], to).map(|k| to[k])
        } else {
            let c = rest.next().copied();
            out.placed += c.is_some() as usize;
            c
        };
        if let Some([r, g, b]) = new.filter(|c| c[..] != old[..3]) {
            out.changes.push((i, [r, g, b, old[3]]));
        }
    }
    out
}

/// The colours any voxel of any model uses.
pub fn used_colours(file: &VoxFile) -> HashSet<u8> {
    file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect()
}

/// The slots a new palette must recolour rather than replace: those voxels use, and those given a
/// material other than plain diffuse.
pub fn slots_in_use(file: &VoxFile) -> HashSet<u8> {
    let mut s = used_colours(file);
    s.extend(file.materials.iter().filter(|(_, m)| m.get("_type").is_some_and(|t| t != "_diffuse")).filter_map(|(&i, _)| u8::try_from(i).ok()));
    s
}

// ---- Palette files ----

/// Exactly six hex digits.
fn hex6(s: &str) -> Option<[u8; 3]> {
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([v(0)?, v(2)?, v(4)?])
}

/// A file's lines, trimmed, without a byte order mark (Windows, Unix or old Mac line ends).
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_start_matches('\u{feff}').split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty())
}

/// The colours without repeats, each where it first came; an error if there are none.
fn distinct(colours: impl Iterator<Item = [u8; 3]>) -> Result<Vec<[u8; 3]>, String> {
    let mut seen = HashSet::new();
    let v: Vec<[u8; 3]> = colours.filter(|c| seen.insert(*c)).collect();
    if v.is_empty() { Err("no colours found in it".into()) } else { Ok(v) }
}

/// `.hex`: a colour a line, RRGGBB or #RRGGBB.
pub fn parse_hex(text: &str) -> Result<Vec<[u8; 3]>, String> {
    distinct(lines(text).filter_map(|l| hex6(l.strip_prefix('#').unwrap_or(l))))
}

/// `.txt` (paint.net): a colour a line, AARRGGBB (its alpha isn't used); `;` starts a comment.
pub fn parse_paint_net(text: &str) -> Result<Vec<[u8; 3]>, String> {
    distinct(lines(text).filter(|l| l.len() == 8 && l.bytes().all(|b| b.is_ascii_hexdigit())).filter_map(|l| hex6(&l[2..])))
}

/// `.gpl` (GIMP) and `.pal` (JASC): rows of "R G B", with anything after them a name. Their
/// headers, counts and comments don't start with three numbers, so they are passed over.
pub fn parse_rows(text: &str) -> Result<Vec<[u8; 3]>, String> {
    distinct(lines(text).filter_map(|l| {
        let mut n = l.split_whitespace().map(|w| w.parse::<u8>().ok());
        Some([n.next()??, n.next()??, n.next()??])
    }))
}

/// `.png`: the colours of its opaque pixels, row by row.
pub fn parse_png(bytes: &[u8]) -> Result<Vec<[u8; 3]>, String> {
    let image = eframe::icon_data::from_png_bytes(bytes).map_err(|e| format!("not a PNG image that can be read ({e})"))?;
    distinct(image.rgba.chunks_exact(4).filter(|p| p[3] == 255).map(|p| [p[0], p[1], p[2]]))
}

/// A palette file's colours, by its extension: the first 255 different ones, and how many there
/// were.
pub fn parse(extension: &str, bytes: &[u8]) -> Result<(Vec<[u8; 3]>, usize), String> {
    let text = String::from_utf8_lossy(bytes);
    let mut colours = match extension.to_ascii_lowercase().as_str() {
        "hex" => parse_hex(&text),
        "gpl" | "pal" => parse_rows(&text),
        "txt" => parse_paint_net(&text),
        "png" => parse_png(bytes),
        _ => Err("not a palette file (.hex, .gpl, .txt, .pal or .png)".into()),
    }?;
    let found = colours.len();
    colours.truncate(MAX);
    Ok((colours, found))
}

/// Read a palette file: its palette, named after the file, and how many colours it held.
fn read_file(path: &Path) -> Result<(Palette, usize), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err("too big for a palette file".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (colours, found) = parse(&path.extension().unwrap_or_default().to_string_lossy(), &bytes)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok((Palette { name, credit: "Imported".into(), colours }, found))
}

// ---- The imported palettes, kept in the app's data folder ----

/// Where imported palettes are kept: `palettes` beside the preferences.
pub fn folder() -> PathBuf {
    crate::library::data_dir().join("palettes")
}

fn stored(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.hex"))
}

/// Keep a palette (in place of one with the same name).
pub fn store(dir: &Path, p: &Palette) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text: String = p.colours.iter().map(|c| format!("{:02x}{:02x}{:02x}\n", c[0], c[1], c[2])).collect();
    crate::libstore::write_atomic(&stored(dir, &p.name), text.as_bytes())
}

pub fn forget(dir: &Path, name: &str) -> Result<(), String> {
    let path = stored(dir, name);
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The palettes kept, by name. Files that can't be read are left out.
pub fn list(dir: &Path) -> Vec<Palette> {
    let Ok(files) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<Palette> = files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "hex")).filter_map(|p| read_file(&p).ok()).map(|r| r.0).collect();
    v.sort_by_key(|p| (p.name.to_lowercase(), p.name.clone()));
    v
}

// ---- The list ----

/// What was clicked in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Apply(Palette),
    Forget(String),
    Import,
}

/// The list's width, and each row's margin and name line.
const LIST_W: f32 = 264.0;
const PAD: f32 = 6.0;
const NAME_H: f32 = 17.0;
const ROW_GAP: f32 = 2.0;
/// The line over the imported palettes.
const HEADING_H: f32 = 20.0;

/// How a strip of `n` colours fits `width`: (columns, rows, square size). Up to 16 in a row, up
/// to 64 in rows of 32, more in rows of 64.
fn strip(n: usize, width: f32) -> (usize, usize, f32) {
    let cols = if n <= 16 { 16 } else if n <= 64 { 32 } else { 64 };
    (cols, n.div_ceil(cols), (width / cols as f32).min(12.0))
}

fn row_height(p: &Palette) -> f32 {
    let (_, rows, size) = strip(p.colours.len(), LIST_W - 2.0 * PAD);
    2.0 * PAD + NAME_H + 3.0 + rows as f32 * size
}

/// One palette: its name and credit over its colours, all in a rect of a fixed size. Returns
/// (clicked, its remove button clicked).
fn row(ui: &mut egui::Ui, p: &Palette, can_remove: bool) -> (bool, bool) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(LIST_W, row_height(p)), Sense::click());
    let title = format!("{} · {}", p.name, p.credit);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
    // The remove button, over the row (so a click on it isn't a click on the row).
    let cross = Rect::from_min_size(rect.right_top() + egui::vec2(-PAD - 18.0, 3.0), egui::vec2(18.0, 18.0));
    let x = can_remove.then(|| ui.interact(cross, r.id.with("remove"), Sense::click()));
    let painter = ui.painter_at(rect);
    if r.hovered() || x.as_ref().is_some_and(|x| x.hovered()) {
        painter.rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let inner = rect.shrink(PAD);
    let right = if can_remove { cross.left() - 4.0 } else { inner.right() };
    let small = egui::FontId::proportional(11.0);
    let credit = painter.layout_no_wrap(format!(" · {}", p.credit), small, theme::DIM);
    let room = (right - inner.left() - credit.size().x).max(20.0);
    let name = egui::WidgetText::from(RichText::new(&p.name).color(theme::INK)).into_galley(ui, Some(egui::TextWrapMode::Truncate), room, egui::TextStyle::Body);
    let mid = inner.top() + NAME_H / 2.0 - 1.0;
    let after = inner.left() + name.size().x;
    painter.galley(egui::pos2(inner.left(), mid - name.size().y / 2.0), name, theme::INK);
    painter.galley(egui::pos2(after, mid - credit.size().y / 2.0), credit, theme::DIM);
    let (cols, _, size) = strip(p.colours.len(), inner.width());
    let top = inner.top() + NAME_H + 3.0;
    for (i, c) in p.colours.iter().enumerate() {
        let at = egui::pos2(inner.left() + (i % cols) as f32 * size, top + (i / cols) as f32 * size);
        painter.rect_filled(Rect::from_min_size(at, egui::vec2(size, size)), 0.0, Color32::from_rgb(c[0], c[1], c[2]));
    }
    let mut removed = false;
    if let Some(x) = x {
        let colour = if x.hovered() { theme::INK } else { theme::DIM };
        painter.text(cross.center(), egui::Align2::CENTER_CENTER, icons::X, egui::FontId::proportional(12.0), colour);
        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove {} from the list", p.name)));
        removed = x.on_hover_text("Remove from the list (the scene keeps its colours)").clicked();
    }
    let n = p.colours.len();
    let clicked = r.on_hover_text(format!("{title}\n{n} colour{}. Click: recolour the scene with this palette", if n == 1 { "" } else { "s" })).clicked();
    (clicked, removed)
}

/// The Palettes button (one row of the column, exactly its width) and the list it opens, which
/// floats over the window: nothing in it can widen the column. `imported` is filled with `load`
/// each time the list opens.
pub fn switcher(ui: &mut egui::Ui, imported: &mut Option<Vec<Palette>>, load: impl FnOnce() -> Vec<Palette>) -> Option<Act> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(0.0), ui.spacing().interact_size.y), Sense::hover());
    let button = column_fit::put(ui, rect, |ui| ui.add(egui::Button::new(format!("{}  Palettes  {}", icons::SWATCHES, icons::CARET_DOWN)).min_size(rect.size()).truncate()));
    if button.clicked() {
        *imported = None;
    }
    let button = button.on_hover_text("Switch the scene to another palette: the colours in use change to the nearest ones in it");
    let mut act = None;
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let imported = imported.get_or_insert_with(load);
        ui.set_width(LIST_W);
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        // As tall as its rows, up to what the window has room for; then it scrolls.
        let mut h: f32 = PRESETS.iter().chain(imported.iter()).map(|p| row_height(p) + ROW_GAP).sum::<f32>() - ROW_GAP;
        if !imported.is_empty() {
            h += HEADING_H + ROW_GAP;
        }
        let h = h.min((ui.ctx().content_rect().height() - 170.0).max(120.0));
        egui::ScrollArea::vertical().id_salt("palettes-list").auto_shrink([false, false]).max_height(h).min_scrolled_height(h).show(ui, |ui| {
            for p in PRESETS.iter() {
                if row(ui, p, false).0 {
                    act = Some(Act::Apply(p.clone()));
                }
            }
            if !imported.is_empty() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(LIST_W, HEADING_H), Sense::hover());
                ui.painter().text(r.left_center() + egui::vec2(PAD, 0.0), egui::Align2::LEFT_CENTER, "Imported", egui::FontId::proportional(11.0), theme::DIM);
            }
            for p in imported.iter() {
                let (apply, remove) = row(ui, p, true);
                if remove {
                    act = Some(Act::Forget(p.name.clone()));
                } else if apply {
                    act = Some(Act::Apply(p.clone()));
                }
            }
        });
        ui.separator();
        if ui.button("Import palette file\u{2026}").on_hover_text("A palette from lospec.com or another program: .hex, .gpl (GIMP), .txt (paint.net), .pal (JASC) or .png").clicked() {
            act = Some(Act::Import);
        }
        // Removing leaves the list open.
        if matches!(act, Some(Act::Apply(_) | Act::Import)) {
            ui.close();
        }
    });
    act
}

impl MirrorApp {
    /// The Palettes button at the top of the palette column.
    pub fn palettes_button(&mut self, ui: &mut egui::Ui) {
        match switcher(ui, &mut self.pal.imported, || list(&folder())) {
            Some(Act::Apply(p)) => {
                let done = self.apply_palette(&p);
                self.say(done);
            }
            Some(Act::Forget(name)) => {
                self.pal.imported = None;
                self.say(match forget(&folder(), &name) {
                    Ok(()) => format!("Removed {name} from the palettes list"),
                    Err(e) => format!("Couldn't remove {name}: {e}"),
                });
            }
            Some(Act::Import) => self.import_palette(),
            None => {}
        }
    }

    /// Switch the scene to a palette, as one undo step. Returns what happened, to show.
    fn apply_palette(&mut self, p: &Palette) -> String {
        let Some(s) = &self.scene else { return "Open a scene first".into() };
        let file = &s.baker.file;
        let plan = plan(&file.palette, &slots_in_use(file), &p.colours);
        if plan.changes.is_empty() {
            return format!("The scene already has {}'s colours", p.name);
        }
        let entries = plan.changes.iter().map(|&(i, c)| (i, c, file.materials.get(&(i as i32)).cloned())).collect();
        self.set_palette_entries(entries);
        self.editor.name(format!("Palette: {}", p.name));
        let left = p.colours.len() - plan.placed;
        let full = if left > 0 { format!(" ({left} of its colours had no free slot)") } else { String::new() };
        format!("Palette {}: {} colour{} in use matched to it, {} added to paint with{full}", p.name, plan.used, if plan.used == 1 { "" } else { "s" }, plan.placed)
    }

    /// Ask for a palette file, apply it and keep it in the list.
    fn import_palette(&mut self) {
        let Some(path) = self.prefs.dialog("palette").add_filter("Palette", &EXTENSIONS).pick_file() else { return };
        self.prefs.used("palette", &path);
        let (p, found) = match read_file(&path) {
            Ok(r) => r,
            Err(e) => return self.say(format!("Couldn't import {}: {e}", path.file_name().unwrap_or_default().to_string_lossy())),
        };
        let mut done = self.apply_palette(&p);
        if found > MAX {
            done.push_str(&format!(". The file has {found} colours: only the first {MAX} were taken"));
        }
        if let Err(e) = store(&folder(), &p) {
            done.push_str(&format!(". It couldn't be kept in the list: {e}"));
        }
        self.pal.imported = None;
        self.say(done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Editor;
    use egui::{Event, PointerButton, Pos2};
    use magic_prism::scene::SceneBaker;

    const RGB: [[u8; 3]; 3] = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];

    fn greys() -> [[u8; 4]; 256] {
        std::array::from_fn(|i| [i as u8, i as u8, i as u8, 255])
    }

    fn apply(palette: &mut [[u8; 4]; 256], plan: &Plan) {
        for &(i, c) in &plan.changes {
            palette[i as usize] = c;
        }
    }

    #[test]
    fn presets_have_their_colours() {
        let seen: Vec<(&str, &str, usize)> = PRESETS.iter().map(|p| (p.name.as_str(), p.credit.as_str(), p.colours.len())).collect();
        assert_eq!(seen, [("PICO-8", "Lexaloffle Games", 16), ("Resurrect 64", "Kerrie Lake", 64), ("Sweetie 16", "GrafxKid", 16), ("mulfok32", "mulfok", 32)]);
        assert_eq!(PRESETS[0].colours[1], [0x1d, 0x2b, 0x53]);
        assert_eq!(PRESETS[1].colours[63], [0xfd, 0xcb, 0xb0]);
    }

    #[test]
    fn oklab_matches_known_values() {
        for (c, want) in [([255, 255, 255], [1.0, 0.0, 0.0]), ([0, 0, 0], [0.0; 3]), ([255, 0, 0], [0.62796, 0.22486, 0.12585]), ([0, 0, 255], [0.45201, -0.03246, -0.31153])] {
            let got = oklab(c);
            assert!((0..3).all(|k| (got[k] - want[k]).abs() < 1e-3), "{c:?}: {got:?}");
        }
    }

    #[test]
    fn nearest_is_the_closest_looking_and_the_earlier_of_a_tie() {
        assert_eq!(nearest([200, 30, 20], &RGB), Some(0));
        assert_eq!(nearest([20, 30, 160], &RGB), Some(2));
        assert_eq!(nearest([9, 9, 9], &[[0, 0, 0], [9, 9, 9], [9, 9, 9]]), Some(1));
        assert_eq!(nearest([9, 9, 9], &[]), None);
    }

    #[test]
    fn used_slots_take_their_nearest_and_free_ones_the_palette_in_order() {
        let mut pal = greys();
        pal[2] = [250, 20, 10, 128];
        pal[200] = [10, 10, 220, 255];
        let used = HashSet::from([2, 200]);
        let p = plan(&pal, &used, &RGB);
        assert_eq!((p.used, p.placed), (2, 3));
        let before = pal;
        apply(&mut pal, &p);
        // In place, alpha kept.
        assert_eq!(pal[2], [255, 0, 0, 128]);
        assert_eq!(pal[200], [0, 0, 255, 255]);
        assert_eq!([pal[1], pal[3], pal[4]], [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
        // Every other slot as it was.
        assert!((0..256).filter(|i| ![1, 2, 3, 4, 200].contains(i)).all(|i| pal[i] == before[i]));
        // Again: nothing to do.
        assert!(plan(&pal, &used, &RGB).changes.is_empty());
    }

    #[test]
    fn with_nothing_in_use_the_palette_fills_the_first_slots() {
        let mut pal = greys();
        apply(&mut pal, &plan(&greys(), &HashSet::new(), &PRESETS[1].colours));
        assert!((0..64).all(|i| pal[i + 1][..3] == PRESETS[1].colours[i]));
        assert_eq!((pal[0], pal[65]), (greys()[0], greys()[65]));
    }

    #[test]
    fn a_palette_bigger_than_the_free_slots_fills_what_is_free() {
        let mut pal = greys();
        let used: HashSet<u8> = (1..=253).collect();
        let p = plan(&pal, &used, &RGB);
        assert_eq!((p.used, p.placed), (253, 2));
        apply(&mut pal, &p);
        assert_eq!((pal[254], pal[255]), ([255, 0, 0, 255], [0, 255, 0, 255]));
        let full: HashSet<u8> = (1..=255).collect();
        assert_eq!(plan(&pal, &full, &RGB).placed, 0);
    }

    fn scene() -> SceneBaker {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap()
    }

    #[test]
    fn a_slot_with_a_material_counts_as_in_use() {
        let mut file = scene().file;
        let voxels = used_colours(&file);
        let free: Vec<u8> = (1..=255).filter(|i| !voxels.contains(i)).take(2).collect();
        file.materials.clear();
        file.materials.insert(free[0] as i32, [("_type".to_string(), "_glass".to_string())].into());
        file.materials.insert(free[1] as i32, [("_type".to_string(), "_diffuse".to_string())].into());
        let used = slots_in_use(&file);
        assert!(used.contains(&free[0]) && !used.contains(&free[1]));
        assert_eq!(used.len(), voxels.len() + 1);
    }

    /// Through the editor, as `set_palette_entries` does it: one named step that takes one undo,
    /// materials kept, voxels untouched, older steps still there in a full history.
    #[test]
    fn applying_a_palette_is_one_undo_step() {
        let mut baker = scene();
        let mut ed = Editor::new();
        ed.set_history_limit(3);
        ed.set_palette(&mut baker.file, 250, [1, 2, 3, 255], Some([("_type".to_string(), "_glass".to_string())].into()));
        let (before, voxels) = (baker.file.clone(), baker.file.models[0].voxels.clone());
        let entries = |f: &VoxFile| plan(&f.palette, &slots_in_use(f), &PRESETS[1].colours).changes.iter().map(|&(i, c)| (i, c, f.materials.get(&(i as i32)).cloned())).collect::<Vec<_>>();
        let e = entries(&baker.file);
        assert!(e.len() > 3);
        ed.set_palettes(&mut baker.file, e);
        ed.name("Palette: Resurrect 64");
        let labels: Vec<&str> = ed.history_steps().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["Set material 250", "Palette: Resurrect 64"]);
        assert_eq!(baker.file.materials, before.materials);
        assert_eq!(baker.file.models[0].voxels, voxels);
        let after = baker.file.palette;
        assert!(slots_in_use(&baker.file).iter().all(|&i| PRESETS[1].colours.iter().any(|c| c[..] == after[i as usize][..3])));
        // A second time changes nothing and makes no step.
        let again = entries(&baker.file);
        assert!(again.is_empty());
        ed.set_palettes(&mut baker.file, again);
        assert_eq!(ed.undo_len(), 2);
        ed.undo(&mut baker);
        assert_eq!(baker.file.palette, before.palette);
        ed.redo(&mut baker);
        assert_eq!(baker.file.palette, after);
    }

    // ---- Palette files ----

    #[test]
    fn hex_files() {
        assert_eq!(parse_hex("\u{feff}FF0000\r\n#00ff00  \r\n\r\nnot a colour\r\n0000fF\r\nff0000\r\n12345\r\n1234567\r\nééé\r\n").unwrap(), RGB);
        assert!(parse_hex("").is_err() && parse_hex("hello\nworld").is_err());
    }

    #[test]
    fn paint_net_files() {
        assert_eq!(parse_paint_net("\u{feff};paint.net Palette File\r\n;Colors: 3\r\nFFFF0000\r\nff00FF00 \r\n;FF123456\r\nFF0000FF\r\nFFFF0000\r\nxyz\r\n").unwrap(), RGB);
        assert!(parse_paint_net(";only a comment").is_err());
    }

    #[test]
    fn gimp_files() {
        let text = "\u{feff}GIMP Palette\r\nName: 12 34 56\r\nColumns: 8\r\n#Colors: 3\r\n# 1 2 3\r\n255 0   0\tred 1\r\n  0\t255\t0\t00ff00\r\n0 0 255  \r\n300 0 0 too big\r\n1 2\r\n255 0 0 again\r\n";
        assert_eq!(parse_rows(text).unwrap(), RGB);
        assert!(parse_rows("GIMP Palette\nName: Empty\n#\n").is_err());
    }

    #[test]
    fn jasc_files() {
        assert_eq!(parse_rows("JASC-PAL\r\n0100\r\n4\r\n255 0 0\r\n0 255 0 \r\n0 0 255\r\n0 0 255\r\n").unwrap(), RGB);
        assert!(parse_rows("JASC-PAL\r\n0100\r\n0\r\n").is_err());
    }

    #[test]
    fn png_files() {
        // Two rows of three, with a see-through and a half see-through pixel, and a repeat.
        let px: [[u8; 4]; 6] = [[255, 0, 0, 255], [9, 9, 9, 0], [0, 255, 0, 255], [255, 0, 0, 255], [8, 8, 8, 128], [0, 0, 255, 255]];
        let png = magic_prism::renderer::encode_png(3, 2, px.as_flattened()).unwrap();
        assert_eq!(parse_png(&png).unwrap(), RGB);
        assert!(parse_png(b"not a png").is_err() && parse_png(&png[..20]).is_err());
        let clear = magic_prism::renderer::encode_png(1, 1, &[1, 2, 3, 0]).unwrap();
        assert!(parse_png(&clear).is_err());
    }

    #[test]
    fn a_file_is_read_by_its_extension_and_capped_at_255() {
        let many: String = (0..300).map(|i| format!("{i:06x}\n")).collect();
        let (c, found) = parse("HEX", many.as_bytes()).unwrap();
        assert_eq!((c.len(), found, c[254]), (255, 300, [0, 0, 254]));
        assert_eq!(parse("txt", b"FFFF0000").unwrap().0, [[255, 0, 0]]);
        assert_eq!(parse("gpl", b"255 0 0 \xff\xfe").unwrap().0, [[255, 0, 0]]);
        assert!(parse("vox", b"FF0000").is_err());
        assert!(parse("pal", b"RIFF\x10\x04\x00\x00PAL data").is_err());
    }

    #[test]
    fn imported_palettes_are_kept_replaced_and_removed() {
        let dir = std::env::temp_dir().join(format!("mm-palettes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(list(&dir).is_empty());
        let p = |name: &str, colours: &[[u8; 3]]| Palette { name: name.into(), credit: "Imported".into(), colours: colours.to_vec() };
        store(&dir, &p("zinc v1.2", &RGB)).unwrap();
        store(&dir, &p("Autumn", &RGB[..1])).unwrap();
        std::fs::write(dir.join("broken.hex"), "nothing").unwrap();
        assert_eq!(list(&dir), [p("Autumn", &RGB[..1]), p("zinc v1.2", &RGB)]);
        store(&dir, &p("Autumn", &RGB[1..])).unwrap();
        assert_eq!(list(&dir)[0], p("Autumn", &RGB[1..]));
        forget(&dir, "Autumn").unwrap();
        assert_eq!(list(&dir), [p("zinc v1.2", &RGB)]);
        assert!(forget(&dir, "Autumn").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ---- The list, through egui with no window ----

    struct Rig {
        ctx: egui::Context,
        imported: Option<Vec<Palette>>,
        disk: Vec<Palette>,
    }

    impl Rig {
        fn new(disk: Vec<Palette>) -> Rig {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut r = Rig { ctx, imported: None, disk };
            (0..3).for_each(|_| drop(r.frame(vec![])));
            r
        }

        /// One frame of the palette column as app.rs and `left_column` lay it out: (the panel's
        /// width, the grid, what was clicked, the texts drawn and where).
        fn frame(&mut self, events: Vec<Event>) -> (f32, Rect, Option<Act>, Vec<(String, Rect)>) {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
            let (mut grid, mut act, mut width) = (Rect::NOTHING, None, 0.0);
            let mut out = self.ctx.run_ui(input, |ui| {
                let side = egui::Frame::new().inner_margin(egui::Margin::same(14));
                let mut open = true;
                let r = egui::Panel::left("palette").default_size(250.0).size_range(190.0..=460.0).frame(side).show_collapsible(ui, &mut open, |ui| {
                    column_fit::within(ui, |ui| {
                        if let Some(a) = switcher(ui, &mut self.imported, || self.disk.clone()) {
                            act = Some(a);
                        }
                        let f = crate::palette_fit::fit_in(ui, crate::palette_fit::fixed_estimate(ui));
                        grid = f.grid;
                        ui.allocate_rect(f.grid, Sense::click_and_drag());
                        crate::palette_fit::editor_area(ui, &f, |_| {});
                    })
                });
                width = r.unwrap().response.rect.width();
            });
            out.textures_delta.clear();
            let texts = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect().intersect(s.clip_rect))) } else { None }).collect();
            (width, grid, act, texts)
        }

        /// Where the `n`th text containing `text` is drawn.
        fn find(&mut self, text: &str, n: usize) -> Pos2 {
            let texts = self.frame(vec![]).3;
            texts.iter().filter(|t| t.0.contains(text)).nth(n).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).1.center()
        }

        fn click(&mut self, pos: Pos2) -> Option<Act> {
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            let mut act = self.frame(vec![Event::PointerMoved(pos)]).2;
            for e in [vec![button(true)], vec![button(false)], vec![], vec![]] {
                act = act.or(self.frame(e).2);
            }
            act
        }

        fn open(&mut self) {
            let at = self.find("Palettes", 0);
            assert_eq!(self.click(at), None);
            assert!(egui::Popup::is_any_open(&self.ctx));
        }
    }

    fn long(name: &str, n: usize) -> Palette {
        Palette { name: name.into(), credit: "Imported".into(), colours: (0..n).map(|i| [i as u8, 0, 99]).collect() }
    }

    #[test]
    fn the_list_never_widens_the_column_or_moves_the_grid() {
        let mut rig = Rig::new(vec![long(&"A very long palette name ".repeat(20), 255), long("Tiny", 1)]);
        let (w, grid, ..) = rig.frame(vec![]);
        assert_eq!(w, 250.0);
        rig.open();
        for _ in 0..8 {
            let now = rig.frame(vec![]);
            assert_eq!((now.0, now.1), (w, grid));
        }
        // Open, the strips and rows keep to the list's width.
        for n in [1, 16, 17, 32, 64, 65, 255] {
            let (cols, rows, size) = strip(n, LIST_W - 2.0 * PAD);
            assert!(cols * rows >= n && cols as f32 * size <= LIST_W - 2.0 * PAD + 1e-3, "{n}");
        }
    }

    #[test]
    fn a_click_on_a_row_applies_it_and_closes_the_list() {
        let mut rig = Rig::new(vec![]);
        for p in PRESETS.iter() {
            rig.open();
            let at = rig.find(&p.name, 0);
            assert_eq!(rig.click(at), Some(Act::Apply(p.clone())));
            assert!(!egui::Popup::is_any_open(&rig.ctx));
        }
        rig.open();
        let at = rig.find("Import palette file", 0);
        assert_eq!(rig.click(at), Some(Act::Import));
        assert!(!egui::Popup::is_any_open(&rig.ctx));
    }

    #[test]
    fn the_cross_removes_an_imported_palette_and_leaves_the_list_open() {
        let mut rig = Rig::new(vec![long("First", 4), long("Second", 20)]);
        rig.open();
        let at = rig.find(icons::X, 1);
        assert_eq!(rig.click(at), Some(Act::Forget("Second".into())));
        assert!(egui::Popup::is_any_open(&rig.ctx));
        // Gone from disk and re-read, as palettes_button does: the list follows at once.
        rig.disk.pop();
        rig.imported = None;
        rig.frame(vec![]);
        assert!(!rig.frame(vec![]).3.iter().any(|t| t.0.contains("Second")));
        // Clicking the rest of an imported row applies it.
        let at = rig.find("First", 0);
        assert_eq!(rig.click(at), Some(Act::Apply(long("First", 4))));
    }
}
