//! The History panel, like Photoshop's: one row per undo step, oldest at the top, the current
//! state highlighted and the steps undone dimmed below it. A click on a row goes to that state
//! (as one action: edit/history.rs `jump`); Ctrl+Z and Ctrl+Y still undo and redo one step.
//! Each row says who made the step: you, or Claude (a Claude app using the tool server,
//! connect.rs). Steps Claude made one after another are bracketed under a header that folds,
//! and right-clicking them offers to undo them together while they are the latest steps.
//!
//! Selection changes are undo steps too (Ctrl+Z takes them back) but not rows: each goes with
//! the row above it. The panel's header has the switch that lets Claude apps on this PC use the
//! app, the connection's state and how to connect; its foot has Step back / Step forward and
//! the last few tool calls that changed nothing ("Claude activity"). Nothing here marks the
//! scene unsaved, and the rows are only rebuilt when the history changes.

use crate::connect::{self, Serving};
use crate::edit::{Actor, Meta};
use crate::icons;
use crate::theme;
use eframe::egui::{self, RichText};
use std::collections::HashSet;
use std::time::{Duration, SystemTime};

/// Claude's colour in the panel.
pub const CLAUDE: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x8a, 0x5f);
/// Steps further apart than this aren't one run of Claude's.
const RUN_GAP: Duration = Duration::from_secs(10 * 60);
/// How many of the activity rows are shown.
const ACTIVITY_SHOWN: usize = 5;

/// Steps Claude made one after another (selection changes in between don't break a run).
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The first and last of its steps (indexes into the steps).
    pub first: usize,
    pub last: usize,
    /// How many rows it has.
    pub steps: usize,
    pub client: Option<String>,
}

/// A row of the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// The state the scene was opened or made in (or, once old steps fell off, the oldest kept).
    Top,
    /// A run of Claude's steps (two or more): its index in the runs.
    Header(usize),
    /// A step, and the run of Claude's it belongs to.
    Step { k: usize, run: Option<usize> },
}

fn client_of(m: &Meta) -> Option<&Option<String>> {
    match &m.actor {
        Actor::Claude { client, .. } => Some(client),
        Actor::You => None,
    }
}

/// Claude's runs of steps.
pub fn runs(steps: &[Meta]) -> Vec<Run> {
    let mut out: Vec<Run> = vec![];
    let mut open = false;
    for (k, m) in steps.iter().enumerate() {
        if m.selection {
            continue;
        }
        let Some(client) = client_of(m) else {
            open = false;
            continue;
        };
        if let Some(r) = out.last_mut().filter(|r| open && &r.client == client && m.at.duration_since(steps[r.last].at).unwrap_or_default() <= RUN_GAP) {
            r.last = k;
            r.steps += 1;
        } else {
            out.push(Run { first: k, last: k, steps: 1, client: client.clone() });
            open = true;
        }
    }
    out
}

/// The rows: the top row, then every step that isn't a selection change; a folded run shows only
/// its header. `folded` holds the ids of the first steps of folded runs.
pub fn rows(steps: &[Meta], runs: &[Run], folded: &HashSet<u64>) -> Vec<Row> {
    let mut out = vec![Row::Top];
    let mut run_at = runs.iter().enumerate().peekable();
    for (k, m) in steps.iter().enumerate() {
        if m.selection {
            continue;
        }
        while run_at.peek().is_some_and(|(_, r)| r.last < k) {
            run_at.next();
        }
        let run = run_at.peek().filter(|(_, r)| r.first <= k && k <= r.last).map(|(i, _)| *i);
        match run.map(|i| (i, &runs[i])) {
            Some((i, r)) if r.steps >= 2 => {
                if k == r.first {
                    out.push(Row::Header(i));
                }
                if !folded.contains(&steps[r.first].id) {
                    out.push(Row::Step { k, run: Some(i) });
                }
            }
            _ => out.push(Row::Step { k, run }),
        }
    }
    out
}

/// How many steps are done in the state a row stands for: its step and the selection changes
/// right after it (`None`: the top row).
pub fn target(steps: &[Meta], k: Option<usize>) -> usize {
    let mut t = k.map_or(0, |k| k + 1);
    while t < steps.len() && steps[t].selection {
        t += 1;
    }
    t
}

/// The row of the current state (`None`: the top row) when `done` steps are done.
pub fn current(steps: &[Meta], done: usize) -> Option<usize> {
    (0..done.min(steps.len())).rev().find(|&k| !steps[k].selection)
}

/// Step back: the state of the row above the current one.
pub fn back(steps: &[Meta], done: usize) -> Option<usize> {
    let cur = current(steps, done)?;
    Some(target(steps, (0..cur).rev().find(|&k| !steps[k].selection)))
}

/// Step forward: the state of the row below the current one.
pub fn forward(steps: &[Meta], done: usize) -> Option<usize> {
    let from = current(steps, done).map_or(0, |c| c + 1);
    (from..steps.len()).find(|&k| !steps[k].selection).map(|k| target(steps, Some(k)))
}

/// Undoing a run of Claude's steps together: the state before it, or why not.
pub fn undo_run(steps: &[Meta], done: usize, run: &Run) -> Result<usize, &'static str> {
    match current(steps, done) {
        Some(c) if c == run.last => Ok(run.first),
        Some(c) if c > run.last => Err("Steps made after these would be undone too. Click the last of these steps first (the later ones stay, dimmed, until you change something), then undo these."),
        Some(c) if c >= run.first => Err("Some of these steps are undone already. Click the last of them to bring them back, or the row above them to undo the rest."),
        _ => Err("These steps are undone already."),
    }
}

/// The row the file was saved at: `Some(None)` for the top row.
pub fn saved_row(steps: &[Meta], saved: Option<u64>) -> Option<Option<usize>> {
    match saved? {
        0 => Some(None),
        id => {
            let i = steps.iter().position(|m| m.id == id)?;
            Some((0..=i).rev().find(|&k| !steps[k].selection))
        }
    }
}

/// How long ago, in a few words.
pub fn ago(at: SystemTime, now: SystemTime) -> String {
    let s = now.duration_since(at).unwrap_or_default().as_secs();
    match s {
        0..=9 => "just now".into(),
        10..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

/// What a row's hover says about its step.
pub fn step_hover(m: &Meta, now: SystemTime) -> String {
    let when = ago(m.at, now);
    match &m.actor {
        Actor::You => format!("{}\nBy you, {when}", m.label),
        Actor::Claude { tool, client } => format!("{}\nBy Claude{} with the {tool} tool, {when}", m.label, client.as_ref().map(|c| format!(" ({c})")).unwrap_or_default()),
    }
}

/// The history as last read from the editor, and the rows built from it.
#[derive(Default)]
struct Cache {
    generation: Option<u64>,
    steps: Vec<Meta>,
    done: usize,
    origin: String,
    dropped: usize,
    saved: Option<Option<usize>>,
    runs: Vec<Run>,
    rows: Vec<Row>,
    /// The row index of the current state.
    current_row: usize,
}

/// What the panel was asked to do (done by the app after drawing it).
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Go to the state with this many steps done.
    Jump(usize),
    /// Undo a run of Claude's steps: go to the state with this many done.
    UndoRun(usize),
    /// Let Claude apps use this app, or not.
    Serve(bool),
}

#[derive(Default)]
pub struct HistoryPanel {
    cache: Cache,
    /// Ids of the first steps of folded runs.
    folded: HashSet<u64>,
    folded_changed: bool,
    /// Show the current row: it moved.
    follow: bool,
    /// Where to scroll next frame (the current row wasn't in view).
    scroll_to: Option<f32>,
}

/// Connect Claude's Claude desktop part: the entry for claude_desktop_config.json, which starts
/// this executable as the bridge (bridge.rs), and how to put it there.
fn desktop_setup(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.label(theme::dim("Claude desktop"));
    let Ok(exe) = std::env::current_exe() else {
        ui.label(theme::dim("Couldn't tell where this app is, so there's no setup to copy."));
        return;
    };
    for step in [
        "1. In Claude desktop open Settings > Developer > Edit Config.",
        "2. Copy entry and paste it inside \"mcpServers\" (put a comma between it and any server already there). If the file is empty, Copy all and paste that instead.",
        "3. Quit Claude desktop completely (also from the tray) and start it again.",
    ] {
        ui.add(egui::Label::new(theme::dim(step)).wrap());
    }
    let all = crate::bridge::desktop_config(&exe);
    let entry = crate::bridge::desktop_config_entry(&exe);
    let hover = "It starts this magic-mirror.exe. If you move the app or build it to another folder, copy this again and replace the entry.";
    ui.horizontal(|ui| {
        if ui.small_button(format!("{} Copy entry", icons::COPY)).on_hover_text(hover).clicked() {
            ui.ctx().copy_text(entry.clone());
        }
        if ui.small_button(format!("{} Copy all", icons::COPY)).on_hover_text(hover).clicked() {
            ui.ctx().copy_text(all.clone());
        }
        if let Some(dir) = crate::bridge::desktop_config_dir() {
            if ui.small_button("Open the config folder").on_hover_text(dir.display().to_string()).clicked() {
                crate::farm::reveal(&dir);
            }
        }
    });
    ui.add(egui::Label::new(RichText::new(&all).monospace().small()).wrap()).on_hover_text(hover);
}

impl HistoryPanel {
    fn refresh(&mut self, ed: &crate::edit::Editor) {
        let (origin, dropped, saved, generation) = ed.history_head();
        if self.cache.generation == Some(generation) && !std::mem::take(&mut self.folded_changed) {
            return;
        }
        let c = &mut self.cache;
        if c.generation != Some(generation) {
            let done = ed.history_done();
            self.follow |= done != c.done || ed.history_steps().count() != c.steps.len() || c.generation.is_none();
            c.steps = ed.history_steps().cloned().collect();
            c.done = done;
            c.origin = origin.to_string();
            c.dropped = dropped;
            c.saved = saved_row(&c.steps, saved);
            c.runs = runs(&c.steps);
            c.generation = Some(generation);
            // Folds of runs that are gone are forgotten.
            let firsts: HashSet<u64> = c.runs.iter().map(|r| c.steps[r.first].id).collect();
            self.folded.retain(|id| firsts.contains(id));
        }
        c.rows = rows(&c.steps, &c.runs, &self.folded);
        let cur = current(&c.steps, c.done);
        let folded = &self.folded;
        c.current_row = c
            .rows
            .iter()
            .position(|r| match (r, cur) {
                (Row::Top, None) => true,
                (Row::Step { k, .. }, Some(x)) => *k == x,
                (Row::Header(i), Some(x)) => {
                    let run = &c.runs[*i];
                    folded.contains(&c.steps[run.first].id) && run.first <= x && x <= run.last
                }
                _ => false,
            })
            .unwrap_or(0);
    }

    /// The panel. `ed` is read only; what was clicked comes back for the app to do.
    pub fn ui(&mut self, ui: &mut egui::Ui, ed: &crate::edit::Editor, server: &connect::Connect, has_scene: bool) -> Option<Act> {
        self.refresh(ed);
        let mut act = None;
        let now = SystemTime::now();
        // The header: the title and the switch.
        ui.horizontal(|ui| {
            ui.label(RichText::new("History").text_style(egui::TextStyle::Heading));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let on = server.enabled();
                let mut v = on;
                if ui.checkbox(&mut v, "Claude apps").on_hover_text("Let Claude apps on this PC use this app (Claude desktop, Claude Code). Off: the app doesn't listen for them at all.").changed() {
                    act = Some(Act::Serve(v));
                }
            });
        });
        let (glyph, colour) = match server.state {
            Serving::On(_) => (icons::PLUGS_CONNECTED, CLAUDE),
            Serving::Off => (icons::PLUGS, theme::DIM),
            _ => (icons::WARNING, theme::DIM),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(glyph).color(colour));
            ui.label(theme::dim(server.status_text()));
        });
        if matches!(server.state, Serving::Taken(_) | Serving::Failed(_)) && ui.small_button("Try again").clicked() {
            act = Some(Act::Serve(true));
        }
        let port = server.port;
        egui::CollapsingHeader::new("Connect Claude").id_salt("history-connect").default_open(false).show(ui, |ui| {
            for (what, text) in [("The address", connect::address(port)), ("Claude Code: run this once in a terminal", connect::claude_code_command(port))] {
                ui.label(theme::dim(what));
                ui.horizontal(|ui| {
                    if ui.small_button(icons::COPY).on_hover_text("Copy").clicked() {
                        ui.ctx().copy_text(text.clone());
                    }
                    ui.add(egui::Label::new(RichText::new(&text).monospace().small()).truncate()).on_hover_text(&text);
                });
            }
            desktop_setup(ui);
        });
        ui.separator();

        // The foot's height, kept free under the rows.
        let line = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let shown = server.activity.len().min(ACTIVITY_SHOWN);
        let foot = ui.spacing().interact_size.y + 16.0 + if shown > 0 { line * (shown as f32 + 1.0) + 8.0 } else { 0.0 };
        let rows_h = (ui.available_height() - foot).max(60.0);
        let row_h = ui.spacing().interact_size.y;
        let pitch = row_h + ui.spacing().item_spacing.y;

        if !has_scene {
            ui.allocate_ui(egui::vec2(ui.available_width(), rows_h), |ui| {
                ui.label(theme::dim("Open or make a scene: what you and Claude do to it shows here."));
            });
        } else {
            let mut area = egui::ScrollArea::vertical().id_salt("history-rows").max_height(rows_h).auto_shrink([false, false]);
            if let Some(y) = self.scroll_to.take() {
                area = area.vertical_scroll_offset(y);
            }
            let n = self.cache.rows.len();
            let cur_row = self.cache.current_row;
            let follow = std::mem::take(&mut self.follow);
            let mut toggle = None;
            area.show_rows(ui, row_h, n, |ui, range| {
                if follow && !range.contains(&cur_row) {
                    self.scroll_to = Some((cur_row as f32 * pitch - rows_h + 2.0 * pitch).max(0.0));
                    ui.ctx().request_repaint();
                }
                for i in range {
                    let row = self.cache.rows[i].clone();
                    if let Some(a) = self.row_ui(ui, &row, i == cur_row, row_h, now, &mut toggle) {
                        act = Some(a);
                    }
                }
            });
            if let Some(id) = toggle {
                if !self.folded.remove(&id) {
                    self.folded.insert(id);
                }
                self.folded_changed = true;
            }
        }

        // The foot.
        ui.separator();
        let (steps, done) = (&self.cache.steps, self.cache.done);
        ui.horizontal(|ui| {
            let b = back(steps, done);
            if ui.add_enabled(b.is_some() && has_scene, egui::Button::new(format!("{} Step back", icons::ARROW_U_UP_LEFT))).on_hover_text("Go to the row above (Ctrl+Z undoes one step, selection changes included)").clicked() {
                act = b.map(Act::Jump);
            }
            let f = forward(steps, done);
            if ui.add_enabled(f.is_some() && has_scene, egui::Button::new(format!("Step forward {}", icons::ARROW_U_UP_RIGHT))).on_hover_text("Go to the row below (Ctrl+Y redoes one step)").clicked() {
                act = f.map(Act::Jump);
            }
        });
        if shown > 0 {
            ui.label(RichText::new(format!("{} Claude activity", icons::SPARKLE)).small().color(CLAUDE)).on_hover_text("Claude's latest tool calls that changed nothing (looking, previews, saving) or failed, newest first");
            for a in server.activity.iter().take(shown) {
                let mut text = format!("{}  ·  {}", connect::label(&a.tool), ago(a.at, now));
                if a.error.is_some() {
                    text = format!("{} {text}", icons::WARNING);
                }
                let mut hover = format!("The {} tool{}, {}", a.tool, a.client.as_ref().map(|c| format!(" from {c}")).unwrap_or_default(), ago(a.at, now));
                if let Some(e) = &a.error {
                    hover += &format!("\nFailed: {e}");
                }
                ui.add(egui::Label::new(RichText::new(text).small().color(theme::DIM)).truncate()).on_hover_text(hover);
            }
            // The times say "… ago": keep them roughly right.
            ui.ctx().request_repaint_after(Duration::from_secs(15));
        }
        act
    }

    /// One row; `toggle` gets a run's id when its header's fold is clicked.
    fn row_ui(&self, ui: &mut egui::Ui, row: &Row, is_current: bool, row_h: f32, now: SystemTime, toggle: &mut Option<u64>) -> Option<Act> {
        let c = &self.cache;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
        if is_current {
            ui.painter().rect_filled(rect, 3.0, theme::SLAB);
            ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())), 1.0, theme::LIVE);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 3.0, theme::BENCH);
        }
        let undone = |k: usize| k >= c.done;
        let saved_mark = |k: Option<usize>| c.saved == Some(k);
        let mut act = None;
        match row {
            Row::Top => {
                let text = if c.dropped > 0 { "Earlier steps (not kept)".to_string() } else { c.origin.clone() };
                let glyph = if c.dropped > 0 { icons::DOTS_THREE } else { icons::FILE };
                self.line(ui, rect, 0.0, glyph, theme::DIM, &text, theme::INK, saved_mark(None));
                let tip = if c.dropped > 0 { format!("{} older step{} fell off the top of the history (it keeps {}). Click to go back to the oldest state kept.", c.dropped, if c.dropped == 1 { "" } else { "s" }, crate::edit::HISTORY_LIMIT) } else { format!("{}: the scene as it was then. Click to go back to it.", c.origin) };
                if resp.on_hover_text(tip).clicked() {
                    act = Some(Act::Jump(target(&c.steps, None)));
                }
            }
            Row::Header(i) => {
                let r = &c.runs[*i];
                let open = !self.folded.contains(&c.steps[r.first].id);
                let all_undone = undone(r.first);
                let text = format!("Claude · {} steps{}", r.steps, r.client.as_ref().map(|c| format!(" · {c}")).unwrap_or_default());
                let caret = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                self.line(ui, rect, 0.0, caret, CLAUDE, &text, if all_undone { theme::DIM } else { CLAUDE }, false);
                let resp = resp.on_hover_text(format!("Steps Claude{} made one after another, from {}. Click to fold or unfold; right-click to undo them together.", r.client.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(), ago(c.steps[r.first].at, now)));
                if resp.clicked() {
                    *toggle = Some(c.steps[r.first].id);
                }
                act = act.or(self.run_menu(&resp, r));
            }
            Row::Step { k, run } => {
                let m = &c.steps[*k];
                let grouped = run.is_some_and(|i| c.runs[i].steps >= 2);
                let indent = if grouped { 14.0 } else { 0.0 };
                if grouped {
                    // The run's bracket.
                    let x = rect.left() + 6.0;
                    ui.painter().line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.5, CLAUDE.gamma_multiply(0.5)));
                }
                let (glyph, gc) = if m.actor.is_claude() { (icons::SPARKLE, CLAUDE) } else { (icons::USER, theme::DIM) };
                let colour = if undone(*k) { theme::DIM.gamma_multiply(0.7) } else { theme::INK };
                self.line(ui, rect, indent, glyph, if undone(*k) { gc.gamma_multiply(0.6) } else { gc }, &m.label, colour, saved_mark(Some(*k)));
                let mut tip = step_hover(m, now);
                if undone(*k) {
                    tip += "\nUndone: click to bring it back. Changing anything drops it.";
                }
                if saved_mark(Some(*k)) {
                    tip += "\nThe file was last saved here.";
                }
                let resp = resp.on_hover_text(tip);
                if resp.clicked() {
                    act = Some(Act::Jump(target(&c.steps, Some(*k))));
                }
                if let Some(i) = run {
                    act = act.or(self.run_menu(&resp, &c.runs[*i]));
                }
            }
        }
        act
    }

    /// A row's icon and text, cut off at the row's end, and the saved mark.
    #[allow(clippy::too_many_arguments)]
    fn line(&self, ui: &mut egui::Ui, rect: egui::Rect, indent: f32, glyph: &str, gc: egui::Color32, text: &str, colour: egui::Color32, saved: bool) {
        let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 8.0 + indent, rect.top()), egui::pos2(rect.right() - 4.0, rect.bottom()));
        crate::column_fit::put(ui, inner, |ui| {
            ui.label(RichText::new(glyph).color(gc));
            if saved {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} saved", icons::FLOPPY_DISK)).small().color(theme::DIM));
                    ui.add(egui::Label::new(RichText::new(text).color(colour)).truncate().selectable(false));
                });
            } else {
                ui.add(egui::Label::new(RichText::new(text).color(colour)).truncate().selectable(false));
            }
        });
    }

    /// Right-click on a run of Claude's: undo it together, or why not.
    fn run_menu(&self, resp: &egui::Response, run: &Run) -> Option<Act> {
        let mut act = None;
        let c = &self.cache;
        resp.context_menu(|ui| {
            let label = if run.steps == 1 { "Undo this step" } else { "Undo these steps" };
            match undo_run(&c.steps, c.done, run) {
                Ok(t) => {
                    if ui.button(label).on_hover_text("Undo what Claude did here, as one action. Click its last row to bring it back.").clicked() {
                        act = Some(Act::UndoRun(t));
                        ui.close();
                    }
                }
                Err(why) => {
                    ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text(why);
                }
            }
        });
        act
    }
}

impl crate::app::MirrorApp {
    /// What is selected, for a step's name: the object's name, or how many objects.
    pub fn picked_name(&self) -> String {
        let objs = self.editor.objects();
        match (objs.as_slice(), &self.scene) {
            ([one], Some(s)) => crate::edit::name_of(&s.baker.file, *one),
            (many, _) => format!("{} objects", many.len()),
        }
    }

    /// Go to the state with `done` steps done, as one action (a History row, Step back or
    /// forward, undoing a run of Claude's).
    pub fn history_jump(&mut self, done: usize) {
        let Some(s) = &mut self.scene else { return };
        let from = self.editor.history_done();
        let t = std::time::Instant::now();
        let r = self.editor.jump(&mut s.baker, done);
        if matches!(r, crate::edit::Undone::Nothing) {
            return;
        }
        self.undone(r);
        if let Some(s) = &self.scene {
            self.editor.reenter(&s.baker);
        }
        let n = done.abs_diff(from);
        self.log.add("undo", format!("History: {} {n} step{} ({:.0} ms)", if done < from { "back" } else { "forward" }, if n == 1 { "" } else { "s" }, t.elapsed().as_secs_f64() * 1000.0));
    }

    /// Do what the History panel was asked to.
    pub fn history_act(&mut self, act: Act) {
        match act {
            Act::Jump(t) => self.history_jump(t),
            Act::UndoRun(t) => {
                self.history_jump(t);
                self.say("Undid Claude's steps (click the last of them in History to bring them back)");
            }
            Act::Serve(on) => {
                if let Some(line) = self.connect.set_enabled(on) {
                    self.log.add("file", line);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(id: u64, label: &str, claude: Option<&str>, selection: bool, at: u64) -> Meta {
        Meta {
            id,
            label: label.into(),
            actor: match claude {
                Some(c) => Actor::Claude { tool: "draw_shapes".into(), client: (!c.is_empty()).then(|| c.to_string()) },
                None => Actor::You,
            },
            at: SystemTime::UNIX_EPOCH + Duration::from_secs(at),
            selection,
        }
    }

    /// you, you(select), claude ×3 (a selection in between), you, claude (another app), claude
    /// half an hour later.
    fn sample() -> Vec<Meta> {
        vec![
            meta(1, "Move slab 42", None, false, 0),
            meta(2, "Select", None, true, 1),
            meta(3, "Add model", Some("claude-code"), false, 2),
            meta(4, "Draw shapes", Some("claude-code"), false, 3),
            meta(5, "Select", None, true, 4),
            meta(6, "Set palette", Some("claude-code"), false, 5),
            meta(7, "Paint voxels", None, false, 6),
            meta(8, "Set lights", Some("Claude"), false, 7),
            meta(9, "Set lights", Some("Claude"), false, 7 + 1800),
        ]
    }

    #[test]
    fn claudes_runs_and_rows() {
        let s = sample();
        let r = runs(&s);
        assert_eq!(r, vec![Run { first: 2, last: 5, steps: 3, client: Some("claude-code".into()) }, Run { first: 7, last: 7, steps: 1, client: Some("Claude".into()) }, Run { first: 8, last: 8, steps: 1, client: Some("Claude".into()) }]);
        let all = rows(&s, &r, &HashSet::new());
        assert_eq!(
            all,
            vec![Row::Top, Row::Step { k: 0, run: None }, Row::Header(0), Row::Step { k: 2, run: Some(0) }, Row::Step { k: 3, run: Some(0) }, Row::Step { k: 5, run: Some(0) }, Row::Step { k: 6, run: None }, Row::Step { k: 7, run: Some(1) }, Row::Step { k: 8, run: Some(2) }]
        );
        // Folded: just the header.
        let folded: HashSet<u64> = [3].into();
        assert_eq!(rows(&s, &r, &folded), vec![Row::Top, Row::Step { k: 0, run: None }, Row::Header(0), Row::Step { k: 6, run: None }, Row::Step { k: 7, run: Some(1) }, Row::Step { k: 8, run: Some(2) }]);
    }

    /// A row's state includes the selection changes right after it; the current row skips them.
    #[test]
    fn rows_and_states() {
        let s = sample();
        assert_eq!(target(&s, None), 0);
        assert_eq!(target(&s, Some(0)), 2, "the move and the selection after it");
        assert_eq!(target(&s, Some(3)), 5);
        assert_eq!(target(&s, Some(8)), 9);
        assert_eq!(current(&s, 0), None);
        assert_eq!(current(&s, 1), Some(0));
        assert_eq!(current(&s, 2), Some(0));
        assert_eq!(current(&s, 5), Some(3));
        assert_eq!(back(&s, 5), Some(3), "to the state of row 2");
        assert_eq!(back(&s, 1), Some(0));
        assert_eq!(back(&s, 0), None);
        assert_eq!(forward(&s, 0), Some(2));
        assert_eq!(forward(&s, 5), Some(6));
        assert_eq!(forward(&s, 9), None);
        let sel_first = vec![meta(1, "Select", None, true, 0), meta(2, "Fill", None, false, 1)];
        assert_eq!(target(&sel_first, None), 1, "a selection before any step goes with the top row");
        assert_eq!(current(&sel_first, 1), None);
    }

    /// Claude's run can be undone together only while it is the latest.
    #[test]
    fn undoing_claudes_run() {
        let s = sample();
        let r = &runs(&s)[0];
        assert!(undo_run(&s, 9, r).is_err(), "later steps on top");
        assert_eq!(undo_run(&s, 6, r), Ok(2));
        assert_eq!(undo_run(&s, 5, r).unwrap_err(), "Some of these steps are undone already. Click the last of them to bring them back, or the row above them to undo the rest.");
        assert_eq!(undo_run(&s, 2, r).unwrap_err(), "These steps are undone already.");
        // A selection after the run doesn't bury it.
        let mut s2 = s[..6].to_vec();
        s2.push(meta(10, "Select", None, true, 9));
        assert_eq!(undo_run(&s2, 7, r), Ok(2));
    }

    /// Reading the history, folding a run and building rows change nothing in the editor (so
    /// nothing in the panel marks the scene unsaved), and the panel follows a new history.
    #[test]
    fn the_panel_only_reads() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = magic_prism::scene::SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let mut ed = crate::edit::Editor::new();
        ed.set_origin("Open 03-rotations.vox", true);
        let len = ed.begin_call(Actor::Claude { tool: "set_voxels".into(), client: None });
        ed.set_cells(&mut baker, 0, &[([0, 0, 0], 9)]);
        ed.set_cells(&mut baker, 0, &[([1, 0, 0], 9)]);
        ed.end_call(len, "Set voxels");
        ed.changed_models.clear();
        ed.changed_graph = false;
        let version = ed.version;
        let mut p = HistoryPanel::default();
        p.refresh(&ed);
        assert_eq!(p.cache.rows, vec![Row::Top, Row::Header(0), Row::Step { k: 0, run: Some(0) }, Row::Step { k: 1, run: Some(0) }]);
        assert_eq!(p.cache.current_row, 3);
        p.folded.insert(p.cache.steps[0].id);
        p.folded_changed = true;
        p.refresh(&ed);
        assert_eq!(p.cache.rows, vec![Row::Top, Row::Header(0)]);
        assert_eq!(p.cache.current_row, 1, "the folded run's header stands for its steps");
        assert!(ed.changed_models.is_empty() && !ed.changed_graph && ed.version == version);
        ed.mark_saved();
        assert!(ed.changed_models.is_empty() && !ed.changed_graph);
        // Another scene: a new history.
        crate::world::open_in_world(&mut ed, &baker, false);
        ed.set_origin("Open pond.vox", true);
        p.refresh(&ed);
        assert_eq!(p.cache.rows, vec![Row::Top]);
        assert_eq!(p.cache.origin, "Open pond.vox");
        assert_eq!(p.cache.saved, Some(None));
    }

    #[test]
    fn saved_rows_and_times() {
        let s = sample();
        assert_eq!(saved_row(&s, None), None);
        assert_eq!(saved_row(&s, Some(0)), Some(None));
        assert_eq!(saved_row(&s, Some(5)), Some(Some(3)), "saved after a selection: the row above it");
        assert_eq!(saved_row(&s, Some(99)), None);
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        assert_eq!(ago(t, t), "just now");
        assert_eq!(ago(t, t + Duration::from_secs(42)), "42 s ago");
        assert_eq!(ago(t, t + Duration::from_secs(600)), "10 min ago");
        assert_eq!(ago(t, t + Duration::from_secs(7300)), "2 h ago");
        assert_eq!(step_hover(&s[2], s[2].at), "Add model\nBy Claude (claude-code) with the draw_shapes tool, just now");
        assert_eq!(step_hover(&s[0], s[0].at), "Move slab 42\nBy you, just now");
    }
}
