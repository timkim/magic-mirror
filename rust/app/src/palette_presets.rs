//! The palette switcher: the built-in palettes, palette files (Lospec's download formats), the
//! imported palettes kept between runs, and the "Palettes" list at the top of the palette column.
//!
//! Applying a palette makes the scene's palette afresh: the new colours in slots 1..N, then a
//! slot for each colour in use that has a material (glass, metal, emit...), and the rest cleared
//! to a neutral grey. Every voxel moves to the slot of the colour nearest its old one (in Oklab).
//! One undo step.

use crate::app::MirrorApp;
use crate::libstore::{plain, same_material};
use crate::{column_fit, icons, theme};
use eframe::egui::{self, Color32, Rect, RichText, Sense};
use magic_prism::vox::{Dict, VoxFile};
use magic_prism::vox_write::Changes;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The most colours a palette can have: MagicaVoxel's slots 1-255.
pub const MAX: usize = 255;
/// The slots after a palette: a dark grey, clear of the panel's own and of black.
pub const CLEARED: [u8; 4] = [0x2b, 0x2b, 0x2e, 255];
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

/// A scene's palette made afresh for another one.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Slots 1-255: colour and material (None: plain diffuse).
    pub entries: Vec<(u8, [u8; 4], Option<Dict>)>,
    /// Old colour index -> new. 0 (empty) stays 0; a slot no voxel uses goes to its nearest
    /// colour (for copied voxels).
    pub map: [u8; 256],
    /// How many colours kept their material, in slots of their own after the palette.
    pub kept: usize,
    /// How many lost it: no slots left.
    pub lost: usize,
}

/// Switch to the colours `to` (1-255 of them): see the top of this file. `used` are the slots
/// voxels use.
pub fn plan(palette: &[[u8; 4]; 256], materials: &HashMap<i32, Dict>, used: &HashSet<u8>, to: &[[u8; 3]]) -> Plan {
    let to = &to[..to.len().min(MAX)];
    let opaque = |c: [u8; 3]| [c[0], c[1], c[2], 255];
    let mut entries: Vec<(u8, [u8; 4], Option<Dict>)> = (1..=255u8).map(|i| (i, to.get(i as usize - 1).map_or(CLEARED, |&c| opaque(c)), None)).collect();
    let mut map = [0u8; 256];
    let (mut kept, mut lost) = (0, 0);
    for i in 1..=255u8 {
        let old = palette[i as usize];
        let Some(k) = nearest([old[0], old[1], old[2]], to) else { continue };
        map[i as usize] = k as u8 + 1;
        let material = materials.get(&(i as i32)).filter(|m| used.contains(&i) && !plain(Some(*m)));
        if let Some(m) = material {
            let slot = to.len() + kept + 1;
            if slot > MAX {
                lost += 1;
                continue;
            }
            entries[slot - 1] = (slot as u8, opaque(to[k]), Some(m.clone()));
            map[i as usize] = slot as u8;
            kept += 1;
        }
    }
    Plan { entries, map, kept, lost }
}

impl Plan {
    /// The entries that differ from the scene's.
    fn changes(&self, file: &VoxFile) -> Vec<(u8, [u8; 4], Option<Dict>)> {
        self.entries.iter().filter(|(i, c, m)| file.palette[*i as usize] != *c || !same_material(file.materials.get(&(*i as i32)), m.as_ref())).cloned().collect()
    }

    /// The brush follows its colour's voxels; a colour none used is gone, so it goes to slot 1.
    fn brush(&self, brush: u8, used: &HashSet<u8>) -> u8 {
        if used.contains(&brush) { self.map[brush as usize] } else { 1 }
    }

    /// What it did, in words.
    fn summary(&self, name: &str, colours: usize, used: &HashSet<u8>) -> String {
        if used.is_empty() {
            return format!("Palette {name}: its {colours} colours are in the palette (the scene has no voxels to recolour)");
        }
        let now: HashSet<[u8; 4]> = used.iter().map(|&i| self.entries[self.map[i as usize] as usize - 1].1).collect();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let mut out = format!("Palette {name}: the scene used {} colour{}, now {} of the palette's {colours}", used.len(), s(used.len()), now.len());
        if self.kept > 0 {
            out.push_str(&format!(". {} colour{} with a material (glass, metal, emit\u{2026}) kept it, right after the palette", self.kept, s(self.kept)));
        }
        if self.lost > 0 {
            out.push_str(&format!(". {} colour{} lost {} material: no slots left", self.lost, s(self.lost), if self.lost == 1 { "its" } else { "their" }));
        }
        out
    }
}

/// The colours any voxel of any model uses.
pub fn used_colours(file: &VoxFile) -> HashSet<u8> {
    let mut seen = [false; 256];
    file.models.iter().flat_map(|m| &m.voxels).for_each(|v| seen[v[3] as usize] = true);
    (1..=255u8).filter(|&i| seen[i as usize]).collect()
}

// ---- Saving ----

/// `vox_write::save`, with the palette put in when the original has none (an old file on
/// MagicaVoxel's default palette): without it a changed palette would be lost, and the voxels
/// would show the default colours at their new indices.
pub fn save(original: &[u8], file: &VoxFile, changes: &Changes) -> Vec<u8> {
    let mut out = magic_prism::vox_write::save(original, file, changes);
    if changes.palette && !file.chunks.iter().any(|c| &c.id == b"RGBA") {
        out.extend_from_slice(b"RGBA");
        out.extend_from_slice(&1024i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(file.palette[1..].as_flattened());
        out.extend_from_slice(&[0; 4]);
        // MAIN's size: everything after the two headers.
        let size = (out.len() - 20) as i32;
        out[16..20].copy_from_slice(&size.to_le_bytes());
    }
    out
}

/// After a switch, leave MagicaVoxel's display order (IMAP) and its names for the palette's rows
/// (NOTE) out of the next save: both are about the old palette. Without IMAP the order is 1-255.
pub fn forget_old_rows(file: &mut VoxFile) {
    file.chunks.retain(|c| !matches!(&c.id, b"IMAP" | b"NOTE"));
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
    let clicked = r.on_hover_text(format!("{title}\n{n} colour{}. Click: switch the scene to this palette", if n == 1 { "" } else { "s" })).clicked();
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
        let Some(s) = &mut self.scene else { return "Open a scene first".into() };
        let file = &s.baker.file;
        let used = used_colours(file);
        let plan = plan(&file.palette, &file.materials, &used, &p.colours);
        let changes = plan.changes(file);
        if changes.is_empty() && used.iter().all(|&i| plan.map[i as usize] == i) {
            return format!("The scene already has {}'s colours", p.name);
        }
        let boxes = self.editor.switch_palette(&mut s.baker, changes, plan.map);
        self.editor.name(format!("Palette: {}", p.name));
        self.editor.color = plan.brush(self.editor.color, &used);
        self.pal.sel.clear();
        self.pal.anchor = self.editor.color;
        // Objects copied in this file follow (matched by look from now on, so they also paste
        // right after an undo); those from another file are matched as they are.
        if self.clips.objects_from.as_ref() == Some(&s.path) {
            if let Some(f) = &mut self.clips.objects {
                f.follow_palette(&plan.map, &s.baker.file);
            }
            self.clips.objects_from = None;
        }
        self.upload(&boxes);
        self.palette_changed();
        plan.summary(&p.name, p.colours.len(), &used)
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
        std::array::from_fn(|i| [i as u8, i as u8, i as u8, 128])
    }

    fn material(kind: &str) -> Dict {
        [("_type", kind), ("_rough", "0.25"), ("_ior", "0.3")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn opaque(c: [u8; 3]) -> [u8; 4] {
        [c[0], c[1], c[2], 255]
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
    fn the_new_palette_is_first_and_the_rest_is_cleared() {
        for preset in PRESETS.iter() {
            let n = preset.colours.len();
            let p = plan(&greys(), &HashMap::new(), &HashSet::from([3, 77]), &preset.colours);
            assert_eq!(p.entries.len(), 255);
            for (k, (i, c, m)) in p.entries.iter().enumerate() {
                let want = if k < n { opaque(preset.colours[k]) } else { CLEARED };
                assert_eq!((*i as usize, *c, m), (k + 1, want, &None));
            }
            // The grey can't be taken for one of the palette's colours.
            assert!(!preset.colours.contains(&[CLEARED[0], CLEARED[1], CLEARED[2]]));
            assert_eq!((p.kept, p.lost), (0, 0));
        }
    }

    #[test]
    fn voxels_go_to_their_nearest_colour() {
        let mut pal = greys();
        pal[2] = [250, 20, 10, 255];
        pal[90] = [200, 30, 30, 255];
        pal[200] = [10, 10, 220, 255];
        let used = HashSet::from([2, 90, 200]);
        let p = plan(&pal, &HashMap::new(), &used, &RGB);
        // Two reds become one; empty stays empty.
        assert_eq!([p.map[2], p.map[90], p.map[200], p.map[0]], [1, 1, 3, 0]);
        assert!(p.map[1..].iter().all(|&i| (1..=3).contains(&i)));
        // The brush follows its voxels, or goes to the first colour.
        assert_eq!([p.brush(200, &used), p.brush(90, &used), p.brush(50, &used)], [3, 1, 1]);
        assert_eq!(p.summary("RGB", 3, &used), "Palette RGB: the scene used 3 colours, now 2 of the palette's 3");
    }

    #[test]
    fn a_used_material_gets_its_own_slot_after_the_palette() {
        let mut pal = greys();
        pal[9] = [20, 20, 200, 255];
        pal[40] = [240, 10, 10, 255];
        let materials: HashMap<i32, Dict> = [(40, material("_glass")), (9, material("_emit")), (100, material("_metal")), (7, material("_diffuse"))].into();
        let used = HashSet::from([7, 9, 40]);
        let p = plan(&pal, &materials, &used, &RGB);
        // In old-slot order, nearest colour, the whole dictionary; unused metal is gone.
        assert_eq!(p.entries[3], (4, [0, 0, 255, 255], Some(material("_emit"))));
        assert_eq!(p.entries[4], (5, [255, 0, 0, 255], Some(material("_glass"))));
        assert_eq!((p.map[9], p.map[40], p.kept, p.lost), (4, 5, 2, 0));
        assert!(p.entries[5..].iter().all(|e| e.1 == CLEARED && e.2.is_none()));
        assert!(p.entries[..3].iter().all(|e| e.2.is_none()) && p.map[7] <= 3);
        assert_eq!(p.brush(40, &used), 5);
        assert!(p.summary("RGB", 3, &used).contains("2 colours with a material"));
    }

    #[test]
    fn materials_with_no_slot_left_are_lost_and_counted() {
        let to: Vec<[u8; 3]> = (0..254).map(|i| [i as u8, i as u8, i as u8]).collect();
        let materials: HashMap<i32, Dict> = [10, 20, 30].map(|i| (i, material("_glass"))).into();
        let used = HashSet::from([10, 20, 30]);
        let p = plan(&greys(), &materials, &used, &to);
        assert_eq!((p.kept, p.lost), (1, 2));
        assert_eq!([p.map[10], p.map[20], p.map[30]], [255, 21, 31]);
        assert_eq!(p.entries.iter().filter(|e| e.2.is_some()).count(), 1);
        assert!(p.summary("Greys", 254, &used).contains("2 colours lost their material"));
    }

    use crate::ported_tests::support::{write_vox, Obj, SceneSpec};

    /// Two models: a red, a blue and a glass voxel; and a dark red one.
    fn spec() -> SceneSpec {
        SceneSpec {
            objects: vec![
                Obj { name: "a", size: [4, 4, 4], voxels: vec![[0, 0, 0, 20], [1, 0, 0, 30], [2, 0, 0, 40]], translation: Some([10, 0, 2]), rotation: None },
                Obj { name: "b", size: [3, 3, 3], voxels: vec![[1, 1, 1, 21]], translation: Some([-10, 0, 2]), rotation: None },
            ],
            palette: vec![(20, [250, 10, 10, 255]), (21, [160, 10, 10, 255]), (30, [10, 10, 240, 255]), (40, [10, 230, 10, 255])],
            ..Default::default()
        }
    }

    fn scene() -> (Vec<u8>, SceneBaker) {
        let bytes = write_vox(&spec());
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        file.materials.insert(40, material("_glass"));
        (bytes, SceneBaker::new(file, 0).unwrap())
    }

    fn switch(baker: &mut SceneBaker, ed: &mut Editor, to: &[[u8; 3]]) -> Plan {
        let p = plan(&baker.file.palette, &baker.file.materials, &used_colours(&baker.file), to);
        let changes = p.changes(&baker.file);
        ed.switch_palette(baker, changes, p.map);
        ed.name("Palette: RGB");
        p
    }

    /// Each model's voxels, in one order.
    fn voxels(b: &SceneBaker) -> Vec<Vec<[u8; 4]>> {
        b.file.models.iter().map(|m| { let mut v = m.voxels.clone(); v.sort_unstable(); v }).collect()
    }

    fn grid_in_step(b: &SceneBaker) {
        assert!(b.grid.to_dense() == SceneBaker::new(b.file.clone(), 0).unwrap().grid.to_dense());
    }

    #[test]
    fn switching_is_one_undo_step_for_the_palette_and_the_voxels() {
        let (_, mut baker) = scene();
        let mut ed = Editor::new();
        ed.set_cells(&mut baker, 0, &[([3, 3, 3], 20)]);
        ed.set_history_limit(2);
        let (before, old) = (baker.file.clone(), voxels(&baker));
        ed.clip = Some(crate::edit::Clip { cells: vec![([0, 0, 0], 40), ([1, 0, 0], 30)], origin: [0; 3] });
        switch(&mut baker, &mut ed, &RGB);
        let labels: Vec<&str> = ed.history_steps().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["Set voxels", "Palette: RGB"]);
        let new = voxels(&baker);
        assert_eq!(new, [vec![[0, 0, 0, 1], [1, 0, 0, 3], [2, 0, 0, 4], [3, 3, 3, 1]], vec![[1, 1, 1, 1]]]);
        assert_eq!(baker.file.materials.get(&4), Some(&material("_glass")));
        assert_eq!((baker.file.palette[4], baker.file.palette[5], baker.file.palette[40]), ([0, 255, 0, 255], CLEARED, CLEARED));
        assert_eq!(ed.clip.as_ref().unwrap().cells, [([0, 0, 0], 4), ([1, 0, 0], 3)]);
        assert!(ed.plain_order && ed.changed_models.len() == 2);
        grid_in_step(&baker);
        let after = baker.file.clone();
        ed.undo(&mut baker);
        assert_eq!((baker.file.palette, &baker.file.materials, voxels(&baker)), (before.palette, &before.materials, old.clone()));
        assert_eq!(ed.clip.as_ref().unwrap().cells, [([0, 0, 0], 40), ([1, 0, 0], 30)]);
        assert!(!ed.plain_order);
        grid_in_step(&baker);
        ed.redo(&mut baker);
        assert_eq!((baker.file.palette, &baker.file.materials, voxels(&baker)), (after.palette, &after.materials, new.clone()));
        grid_in_step(&baker);
        // From the History panel: back past both steps, and forward again.
        ed.jump(&mut baker, 0);
        assert_eq!(voxels(&baker)[0].len(), 3);
        grid_in_step(&baker);
        ed.jump(&mut baker, 2);
        assert_eq!(voxels(&baker), new);
        grid_in_step(&baker);
        // The same palette again changes nothing.
        let p = plan(&baker.file.palette, &baker.file.materials, &used_colours(&baker.file), &RGB);
        assert!(p.changes(&baker.file).is_empty() && used_colours(&baker.file).iter().all(|&i| p.map[i as usize] == i));
    }

    /// The model being edited and an open turn stay usable, switched and undone.
    #[test]
    fn editing_and_an_open_turn_follow() {
        let (_, mut baker) = scene();
        let mut ed = Editor::new();
        let node = crate::objects::children_at(&baker.file, &[])[0];
        ed.enter(&baker, node);
        ed.turn(&mut baker, [0.0, 0.0, 90.0], false, false);
        assert!(ed.open_turn(&baker.file).is_some());
        for step in 0..3 {
            match step {
                0 => drop(switch(&mut baker, &mut ed, &RGB)),
                1 => drop(ed.undo(&mut baker)),
                _ => drop(ed.redo(&mut baker)),
            }
            assert_eq!(ed.open_turn(&baker.file).map(|t| t.0), Some([0.0, 0.0, 90.0]), "{step}");
            let e = ed.editing.as_ref().unwrap();
            for v in &baker.file.models[e.model].voxels {
                assert_eq!(e.color_at(&baker.file, [v[0] as i32, v[1] as i32, v[2] as i32]), v[3]);
            }
        }
        // Back to 0 from the turn's original: in the new colours.
        ed.turn(&mut baker, [0.0; 3], false, false);
        assert!(baker.file.models[0].voxels.iter().all(|v| [1, 3, 4].contains(&v[3])));
    }

    #[test]
    fn a_switched_scene_saves_with_its_palette_and_without_the_old_rows() {
        let with = |bytes: &[u8], id: &[u8; 4], content: &[u8]| {
            let mut b = bytes.to_vec();
            b.extend_from_slice(id);
            b.extend_from_slice(&(content.len() as i32).to_le_bytes());
            b.extend_from_slice(&[0; 4]);
            b.extend_from_slice(content);
            let n = (b.len() - 20) as i32;
            b[16..20].copy_from_slice(&n.to_le_bytes());
            b
        };
        let order: Vec<u8> = (0..=255).rev().collect();
        let full = with(&with(&scene().0, b"IMAP", &order), b"NOTE", &[0; 4]);
        // The same without its RGBA chunk (12 + 1024 bytes).
        let at = full.windows(4).position(|w| w == b"RGBA").unwrap();
        let mut bare = [&full[..at], &full[at + 1036..]].concat();
        let n = (bare.len() - 20) as i32;
        bare[16..20].copy_from_slice(&n.to_le_bytes());
        for bytes in [full, bare] {
            let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
            let mut ed = Editor::new();
            switch(&mut baker, &mut ed, &RGB);
            assert!(ed.plain_order);
            forget_old_rows(&mut baker.file);
            let saved = save(&bytes, &baker.file, &Changes { models: ed.changed_models.clone(), palette: true, materials: true, ..Default::default() });
            let back = magic_prism::vox::parse(&saved).unwrap();
            assert_eq!(back.palette[1..], baker.file.palette[1..]);
            assert_eq!(back.models.iter().map(|m| &m.voxels).collect::<Vec<_>>(), baker.file.models.iter().map(|m| &m.voxels).collect::<Vec<_>>());
            let count = |id: &[u8; 4]| back.chunks.iter().filter(|c| &c.id == id).count();
            assert_eq!((count(b"RGBA"), count(b"IMAP"), count(b"NOTE")), (1, 0, 0));
        }
    }

    /// Objects copied before the switch, and colours that come with an asset after it.
    #[test]
    fn copied_objects_follow_and_new_colours_take_cleared_slots() {
        let (_, mut baker) = scene();
        let mut ed = Editor::new();
        let roots = crate::objects::children_at(&baker.file, &[]);
        let mut frag = crate::objects::extract(&baker.file, &roots);
        let p = switch(&mut baker, &mut ed, &RGB);
        frag.follow_palette(&p.map, &baker.file);
        assert_eq!(frag.colours().into_iter().collect::<Vec<_>>(), [1, 3, 4]);
        let m = crate::libstore::match_colours(&baker.file, &frag.palette);
        assert!(m.new_entries.is_empty() && m.map[4] == 4);
        // Slot 2 (green) is the palette's but unused: a new colour leaves it alone.
        let m = crate::libstore::match_colours(&baker.file, &[(9, [1, 2, 3, 255], None), (12, [4, 5, 6, 255], None)]);
        assert_eq!(m.new_entries.iter().map(|e| e.0).collect::<Vec<_>>(), [5, 6]);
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
