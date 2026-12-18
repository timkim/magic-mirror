//! The History panel, like Photoshop's: one row per undo step, oldest at the top, the current
//! state highlighted and the steps undone dimmed below it. A click on a row goes to that state
//! (as one action: edit/history.rs `jump`); Ctrl+Z and Ctrl+Y undo and redo one step, which is
//! one row, as Step back and Step forward do. Each row says who made the step: you, or Claude
//! (a Claude app using the tool server, connect.rs). Steps Claude made one after another are
//! bracketed under a header that folds, and right-clicking them offers to undo them together
//! while they are the latest.
//!
//! Selection changes are rows too ("Select tower", "Select 3 objects", "Deselect", "Select 12
//! voxels", "Open group trees"), drawn quieter than the edits; more than `FOLD_OVER` of them in a
//! row by the same maker fold into one row that shows the last one and opens to list them (the
//! fold holding the current row, other than at its last, opens by itself). The panel's header has
//! the switch that lets Claude apps on this PC use the app, the connection's state, Claude's
//! latest tool call that changed nothing ("Claude activity": it flashes when a new one comes) and
//! how to connect; its foot has Step back / Step forward. Nothing here marks the scene unsaved,
//! the rows are only rebuilt when the history changes, and nothing here repaints the app when
//! nothing changes (the times shown ask for one when they would read differently, about once a
//! second at most).

use crate::connect::{self, Serving};
use crate::edit::{Actor, Meta};
use crate::icons;
use crate::theme;
use eframe::egui::{self, RichText};
use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime};

/// Claude's colour in the panel.
pub const CLAUDE: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x8a, 0x5f);
/// Steps further apart than this aren't one run of Claude's.
const RUN_GAP: Duration = Duration::from_secs(10 * 60);
/// How many of the activity rows are listed when the activity line is opened.
const ACTIVITY_SHOWN: usize = 5;
/// Runs of more selection changes than this fold into one row.
pub const FOLD_OVER: usize = 3;
/// How long a new activity line stays tinted.
const FLASH: Duration = Duration::from_millis(1000);
/// The longest Claude app name shown in a group's header (when two apps have steps).
const CLIENT_CHARS: usize = 18;

/// Steps Claude made one after another (its selection changes included).
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The first and last of its steps (indexes into the steps).
    pub first: usize,
    pub last: usize,
    /// How many rows it has.
    pub steps: usize,
    pub client: Option<String>,
}

/// More than `FOLD_OVER` selection changes in a row by the same maker (indexes into the steps).
#[derive(Clone, Debug, PartialEq)]
pub struct Fold {
    pub first: usize,
    pub last: usize,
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
    /// A run of selection changes (its index in the folds): closed, it stands for the last of
    /// them; open, it heads their rows.
    Fold { i: usize, run: Option<usize> },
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

/// The runs of more than `FOLD_OVER` selection changes by the same maker (for Claude, the same
/// app, without a long pause).
pub fn folds(steps: &[Meta]) -> Vec<Fold> {
    let same = |a: &Meta, b: &Meta| client_of(a) == client_of(b) && (!b.actor.is_claude() || b.at.duration_since(a.at).unwrap_or_default() <= RUN_GAP);
    let mut out = vec![];
    let mut k = 0;
    while k < steps.len() {
        if !steps[k].selection {
            k += 1;
            continue;
        }
        let mut end = k;
        while end + 1 < steps.len() && steps[end + 1].selection && same(&steps[end], &steps[end + 1]) {
            end += 1;
        }
        if end - k + 1 > FOLD_OVER {
            out.push(Fold { first: k, last: end });
        }
        k = end + 1;
    }
    out
}

/// The rows: the top row, then every step; a folded run of Claude's shows only its header, a
/// closed fold only its own row. `folded` holds the ids of the first steps of folded runs,
/// `open` those of open folds.
pub fn rows(steps: &[Meta], runs: &[Run], folded: &HashSet<u64>, folds: &[Fold], open: &HashSet<u64>) -> Vec<Row> {
    let mut out = vec![Row::Top];
    let mut run_at = runs.iter().enumerate().peekable();
    let mut fold_at = folds.iter().enumerate().peekable();
    for (k, _) in steps.iter().enumerate() {
        while run_at.peek().is_some_and(|(_, r)| r.last < k) {
            run_at.next();
        }
        while fold_at.peek().is_some_and(|(_, f)| f.last < k) {
            fold_at.next();
        }
        let run = run_at.peek().filter(|(_, r)| r.first <= k && k <= r.last).map(|(i, _)| *i);
        if let Some(r) = run.map(|i| &runs[i]).filter(|r| r.steps >= 2) {
            if k == r.first {
                out.push(Row::Header(run.unwrap()));
            }
            if folded.contains(&steps[r.first].id) {
                continue;
            }
        }
        match fold_at.peek().filter(|(_, f)| f.first <= k && k <= f.last) {
            Some(&(i, f)) => {
                if k == f.first {
                    out.push(Row::Fold { i, run });
                }
                if open.contains(&steps[f.first].id) {
                    out.push(Row::Step { k, run });
                }
            }
            None => out.push(Row::Step { k, run }),
        }
    }
    out
}

/// How many steps are done in the state a row stands for (`None`: the top row).
pub fn target(k: Option<usize>) -> usize {
    k.map_or(0, |k| k + 1)
}

/// The step of the current state (`None`: the top row) when `done` steps are done.
pub fn current(steps: &[Meta], done: usize) -> Option<usize> {
    done.min(steps.len()).checked_sub(1)
}

/// Step back: one step undone, as Ctrl+Z.
pub fn back(steps: &[Meta], done: usize) -> Option<usize> {
    done.min(steps.len()).checked_sub(1)
}

/// Step forward: one step redone, as Ctrl+Y.
pub fn forward(steps: &[Meta], done: usize) -> Option<usize> {
    (done < steps.len()).then_some(done + 1)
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
        id => Some(Some(steps.iter().position(|m| m.id == id)?)),
    }
}

/// A fold that should open by itself: the one holding the current step, unless that is its last
/// (the closed fold's row stands for that).
pub fn fold_to_open(folds: &[Fold], cur: Option<usize>) -> Option<usize> {
    let c = cur?;
    folds.iter().position(|f| f.first <= c && c < f.last)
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

/// When `ago` will next read differently (at least a second away).
pub fn ago_changes(at: SystemTime, now: SystemTime) -> Duration {
    let d = now.duration_since(at).unwrap_or_default();
    let s = d.as_secs();
    let next = match s {
        0..=9 => 10,
        10..=59 => s + 1,
        60..=3599 => (s / 60 + 1) * 60,
        _ => (s / 3600 + 1) * 3600,
    };
    (Duration::from_secs(next) - d).max(Duration::from_secs(1))
}

/// What a row's hover says about its step.
pub fn step_hover(m: &Meta, now: SystemTime) -> String {
    let when = ago(m.at, now);
    match &m.actor {
        Actor::You => format!("{}\nBy you, {when}", m.label),
        Actor::Claude { tool, client } => format!("{}\nBy Claude{} with the {tool} tool, {when}", m.label, client.as_ref().map(|c| format!(" ({c})")).unwrap_or_default()),
    }
}

/// A Claude app's name, short: without a version at its end, at most `CLIENT_CHARS` long.
pub fn short_client(name: &str) -> String {
    let name = name.trim();
    let is_version = |t: &str| {
        let t = t.trim_start_matches(['v', 'V']);
        t.starts_with(|c: char| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    };
    let base = match name.rfind([' ', '-', '/', '@', '_']) {
        Some(i) if i > 0 && is_version(&name[i + 1..]) => name[..i].trim_end_matches([' ', '-', '/', '@', '_']),
        _ => name,
    };
    if base.chars().count() > CLIENT_CHARS {
        let cut: String = base.chars().take(CLIENT_CHARS - 1).collect();
        format!("{}…", cut.trim_end_matches([' ', '-', '/', '@', '_', '.']))
    } else {
        base.to_string()
    }
}

/// Whether steps by more than one Claude app are in the history (then the headers name them).
pub fn several_clients(runs: &[Run]) -> bool {
    let mut names = runs.iter().filter_map(|r| r.client.as_deref());
    names.next().is_some_and(|first| names.any(|n| n != first))
}

/// A run's header: "Claude · 4 steps", with the app's short name when `several`.
pub fn header_text(run: &Run, several: bool) -> String {
    let app = run.client.as_deref().filter(|_| several).map(|c| format!(" · {}", short_client(c))).unwrap_or_default();
    format!("Claude · {} steps{app}", run.steps)
}

/// A closed fold's row: the last change's name and how many there are.
pub fn fold_text(steps: &[Meta], f: &Fold) -> String {
    format!("{} · {} changes", steps[f.last].label, f.last - f.first + 1)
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
    folds: Vec<Fold>,
    /// Steps by more than one Claude app are in the history.
    several: bool,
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
    /// Ids of the first steps of open folds of selection changes.
    open: HashSet<u64>,
    /// The activity line lists the earlier calls too.
    activity_open: bool,
    /// The newest activity seen (`None`: none looked at yet), and when a newer one came.
    activity_seen: Option<Option<SystemTime>>,
    flash: Option<Instant>,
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
            c.folds = folds(&c.steps);
            c.several = several_clients(&c.runs);
            c.generation = Some(generation);
            // Folds of runs that are gone are forgotten.
            let firsts: HashSet<u64> = c.runs.iter().map(|r| c.steps[r.first].id).collect();
            self.folded.retain(|id| firsts.contains(id));
            let firsts: HashSet<u64> = c.folds.iter().map(|f| c.steps[f.first].id).collect();
            self.open.retain(|id| firsts.contains(id));
        }
        let cur = current(&c.steps, c.done);
        // The current row is always one to see: its fold opens.
        if let Some(i) = fold_to_open(&c.folds, cur) {
            self.open.insert(c.steps[c.folds[i].first].id);
        }
        c.rows = rows(&c.steps, &c.runs, &self.folded, &c.folds, &self.open);
        let (folded, open) = (&self.folded, &self.open);
        c.current_row = c
            .rows
            .iter()
            .position(|r| match (r, cur) {
                (Row::Top, None) => true,
                (Row::Step { k, .. }, Some(x)) => *k == x,
                (Row::Fold { i, .. }, Some(x)) => {
                    let f = &c.folds[*i];
                    !open.contains(&c.steps[f.first].id) && f.first <= x && x <= f.last
                }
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
        self.activity_ui(ui, server, now);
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
        let foot = ui.spacing().interact_size.y + 16.0;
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
            if let Some((id, fold)) = toggle {
                let set = if fold { &mut self.open } else { &mut self.folded };
                if !set.remove(&id) {
                    set.insert(id);
                }
                self.folded_changed = true;
            }
        }

        // The foot.
        ui.separator();
        let (steps, done) = (&self.cache.steps, self.cache.done);
        ui.horizontal(|ui| {
            let b = back(steps, done);
            if ui.add_enabled(b.is_some() && has_scene, egui::Button::new(format!("{} Step back", icons::ARROW_U_UP_LEFT))).on_hover_text("Go to the row above: undo one step (Ctrl+Z)").clicked() {
                act = b.map(Act::Jump);
            }
            let f = forward(steps, done);
            if ui.add_enabled(f.is_some() && has_scene, egui::Button::new(format!("Step forward {}", icons::ARROW_U_UP_RIGHT))).on_hover_text("Go to the row below: redo one step (Ctrl+Y)").clicked() {
                act = f.map(Act::Jump);
            }
        });
        act
    }

    /// Claude's latest tool call that changed nothing, on one line under the connection's
    /// state; tinted for a moment when a new one comes; a click lists the ones before it.
    fn activity_ui(&mut self, ui: &mut egui::Ui, server: &connect::Connect, now: SystemTime) {
        let latest = server.activity.front().map(|a| a.at);
        match self.activity_seen {
            Some(seen) if seen != latest && latest.is_some() => self.flash = Some(Instant::now()),
            _ => {}
        }
        self.activity_seen = Some(latest);
        let Some(first) = server.activity.front() else { return };
        let fade = self.flash.map(|t| t.elapsed()).filter(|e| *e < FLASH).map(|e| 1.0 - e.as_secs_f32() / FLASH.as_secs_f32());
        match fade {
            Some(_) => ui.ctx().request_repaint(),
            None => self.flash = None,
        }
        let shown = server.activity.len().min(ACTIVITY_SHOWN);
        let line = |a: &connect::Activity| {
            let mut text = format!("{}  ·  {}", connect::label(&a.tool), ago(a.at, now));
            if a.error.is_some() {
                text = format!("{} {text}", icons::WARNING);
            }
            text
        };
        let detail = |a: &connect::Activity| {
            let mut s = format!("{}: the {} tool{}, {}", connect::label(&a.tool), a.tool, a.client.as_ref().map(|c| format!(" from {c}")).unwrap_or_default(), ago(a.at, now));
            if let Some(e) = &a.error {
                s += &format!("\nFailed: {e}");
            }
            s
        };
        let mut hover = String::from("Claude's latest tool calls that changed nothing (looking, previews, saving) or failed, newest first:");
        for a in server.activity.iter().take(shown) {
            hover += &format!("\n{}", detail(a));
        }
        if shown > 1 {
            hover += &format!("\nClick to {} them.", if self.activity_open { "hide the earlier ones" } else { "list" });
        }
        let caret = if shown <= 1 { "" } else if self.activity_open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
        let ink = match fade {
            Some(k) => theme::DIM.lerp_to_gamma(CLAUDE, k),
            None => theme::DIM,
        };
        let fill = fade.map_or(egui::Color32::TRANSPARENT, |k| CLAUDE.gamma_multiply(0.25 * k));
        let resp = egui::Frame::new()
            .fill(fill)
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icons::SPARKLE).small().color(CLAUDE));
                    ui.add(egui::Label::new(RichText::new(format!("{caret} {}", line(first)).trim_start().to_string()).small().color(ink)).truncate().selectable(false).sense(egui::Sense::click()))
                })
                .inner
            })
            .inner
            .on_hover_text(hover);
        if resp.clicked() && shown > 1 {
            self.activity_open = !self.activity_open;
        }
        if self.activity_open {
            for a in server.activity.iter().take(shown).skip(1) {
                ui.add(egui::Label::new(RichText::new(format!("      {}", line(a))).small().color(theme::DIM)).truncate()).on_hover_text(detail(a));
            }
        }
        // The times say "… ago": repaint when one of those shown would read differently.
        let listed = if self.activity_open { shown } else { 1 };
        if let Some(d) = server.activity.iter().take(listed).map(|a| ago_changes(a.at, now)).min() {
            ui.ctx().request_repaint_after(d);
        }
    }

    /// One row; `toggle` gets a run's or a fold's id (and whether it is a fold) when its fold is
    /// clicked.
    fn row_ui(&self, ui: &mut egui::Ui, row: &Row, is_current: bool, row_h: f32, now: SystemTime, toggle: &mut Option<(u64, bool)>) -> Option<Act> {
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
        let grouped = |run: &Option<usize>| run.is_some_and(|i| c.runs[i].steps >= 2);
        let bracket = |ui: &egui::Ui| {
            let x = rect.left() + 6.0;
            ui.painter().line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.5, CLAUDE.gamma_multiply(0.5)));
        };
        let actor_glyph = |m: &Meta| if m.actor.is_claude() { (icons::SPARKLE, CLAUDE) } else { (icons::USER, theme::DIM) };
        let mut act = None;
        match row {
            Row::Top => {
                let text = if c.dropped > 0 { "Earlier steps (not kept)".to_string() } else { c.origin.clone() };
                let glyph = if c.dropped > 0 { icons::DOTS_THREE } else { icons::FILE };
                self.line(ui, rect, 0.0, glyph, theme::DIM, &text, theme::INK, saved_mark(None), false);
                let tip = if c.dropped > 0 { format!("{} older step{} fell off the top of the history (it keeps {}). Click to go back to the oldest state kept.", c.dropped, if c.dropped == 1 { "" } else { "s" }, crate::edit::HISTORY_LIMIT) } else { format!("{}: the scene as it was then. Click to go back to it.", c.origin) };
                if resp.on_hover_text(tip).clicked() {
                    act = Some(Act::Jump(target(None)));
                }
            }
            Row::Header(i) => {
                let r = &c.runs[*i];
                let open = !self.folded.contains(&c.steps[r.first].id);
                let all_undone = undone(r.first);
                let text = header_text(r, c.several);
                let caret = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                self.line(ui, rect, 0.0, caret, CLAUDE, &text, if all_undone { theme::DIM } else { CLAUDE }, false, false);
                let resp = resp.on_hover_text(format!("Steps Claude{} made one after another, from {}. Click to fold or unfold; right-click to undo them together.", r.client.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(), ago(c.steps[r.first].at, now)));
                if resp.clicked() {
                    *toggle = Some((c.steps[r.first].id, false));
                }
                act = act.or(self.run_menu(&resp, r));
            }
            Row::Fold { i, run } => {
                let f = &c.folds[*i];
                let open = self.open.contains(&c.steps[f.first].id);
                let m = &c.steps[f.last];
                let indent = if grouped(run) { 14.0 } else { 0.0 };
                if grouped(run) {
                    bracket(ui);
                }
                let (_, gc) = actor_glyph(m);
                let n = f.last - f.first + 1;
                let caret = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                let text = if open { format!("{n} selection changes") } else { fold_text(&c.steps, f) };
                let gone = if open { undone(f.first) } else { undone(f.last) };
                let colour = if gone { theme::DIM.gamma_multiply(0.6) } else { theme::DIM };
                let saved = !open && c.saved.flatten().is_some_and(|s| f.first <= s && s <= f.last);
                self.line(ui, rect, indent, caret, gc.gamma_multiply(0.8), &text, colour, saved, true);
                let who = if m.actor.is_claude() { "Claude" } else { "you" };
                let tip = if open {
                    format!("{n} selection changes by {who}. Click to fold them into one row.")
                } else {
                    format!("{n} selection changes by {who}, the last: {}, {}.\nClick the arrow to list them; click elsewhere to go to the last one.", m.label, ago(m.at, now))
                };
                let resp = resp.on_hover_text(tip);
                if resp.clicked() {
                    let on_caret = resp.interact_pointer_pos().is_some_and(|p| p.x < rect.left() + 8.0 + indent + 18.0);
                    if open || on_caret {
                        *toggle = Some((c.steps[f.first].id, true));
                    } else {
                        act = Some(Act::Jump(target(Some(f.last))));
                    }
                }
                if let Some(i) = run {
                    act = act.or(self.run_menu(&resp, &c.runs[*i]));
                }
            }
            Row::Step { k, run } => {
                let m = &c.steps[*k];
                let in_fold = c.folds.iter().any(|f| f.first <= *k && *k <= f.last);
                let indent = if grouped(run) { 14.0 } else { 0.0 } + if in_fold { 14.0 } else { 0.0 };
                if grouped(run) {
                    bracket(ui);
                }
                let (glyph, gc) = actor_glyph(m);
                let quiet = m.selection;
                let ink = if quiet { theme::DIM } else { theme::INK };
                let colour = if undone(*k) { theme::DIM.gamma_multiply(if quiet { 0.55 } else { 0.7 }) } else { ink };
                self.line(ui, rect, indent, glyph, if undone(*k) { gc.gamma_multiply(0.6) } else { gc }, &m.label, colour, saved_mark(Some(*k)), quiet);
                let mut tip = step_hover(m, now);
                if undone(*k) {
                    tip += "\nUndone: click to bring it back. Changing anything drops it.";
                }
                if saved_mark(Some(*k)) {
                    tip += "\nThe file was last saved here.";
                }
                let resp = resp.on_hover_text(tip);
                if resp.clicked() {
                    act = Some(Act::Jump(target(Some(*k))));
                }
                if let Some(i) = run {
                    act = act.or(self.run_menu(&resp, &c.runs[*i]));
                }
            }
        }
        act
    }

    /// A row's icon and text, cut off at the row's end, and the saved mark; `quiet` rows
    /// (selection changes) have a smaller icon.
    #[allow(clippy::too_many_arguments)]
    fn line(&self, ui: &mut egui::Ui, rect: egui::Rect, indent: f32, glyph: &str, gc: egui::Color32, text: &str, colour: egui::Color32, saved: bool, quiet: bool) {
        let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 8.0 + indent, rect.top()), egui::pos2(rect.right() - 4.0, rect.bottom()));
        crate::column_fit::put(ui, inner, |ui| {
            let g = RichText::new(glyph).color(gc);
            ui.label(if quiet { g.small() } else { g });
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
    use magic_prism::scene::SceneBaker;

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

    /// you, you(select), claude ×3 with its own selection in between, you, claude (another
    /// app), claude half an hour later.
    fn sample() -> Vec<Meta> {
        vec![
            meta(1, "Move slab 42", None, false, 0),
            meta(2, "Select slab 42", None, true, 1),
            meta(3, "Add model", Some("claude-code"), false, 2),
            meta(4, "Draw shapes", Some("claude-code"), false, 3),
            meta(5, "Select tower", Some("claude-code"), true, 4),
            meta(6, "Set palette", Some("claude-code"), false, 5),
            meta(7, "Paint voxels", None, false, 6),
            meta(8, "Set lights", Some("Claude"), false, 7),
            meta(9, "Set lights", Some("Claude"), false, 7 + 1800),
        ]
    }

    fn none() -> HashSet<u64> {
        HashSet::new()
    }

    fn scene() -> (SceneBaker, crate::edit::Editor) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let mut ed = crate::edit::Editor::new();
        ed.set_origin("Open 03-rotations.vox", true);
        (baker, ed)
    }

    /// Every step is a row, selection changes included; Claude's selection sits in its run.
    #[test]
    fn claudes_runs_and_rows() {
        let s = sample();
        let r = runs(&s);
        assert_eq!(r, vec![Run { first: 2, last: 5, steps: 4, client: Some("claude-code".into()) }, Run { first: 7, last: 7, steps: 1, client: Some("Claude".into()) }, Run { first: 8, last: 8, steps: 1, client: Some("Claude".into()) }]);
        let all = rows(&s, &r, &none(), &folds(&s), &none());
        assert_eq!(
            all,
            vec![
                Row::Top,
                Row::Step { k: 0, run: None },
                Row::Step { k: 1, run: None },
                Row::Header(0),
                Row::Step { k: 2, run: Some(0) },
                Row::Step { k: 3, run: Some(0) },
                Row::Step { k: 4, run: Some(0) },
                Row::Step { k: 5, run: Some(0) },
                Row::Step { k: 6, run: None },
                Row::Step { k: 7, run: Some(1) },
                Row::Step { k: 8, run: Some(2) }
            ]
        );
        // Folded: just the header.
        let folded: HashSet<u64> = [3].into();
        assert_eq!(rows(&s, &r, &folded, &[], &none()), vec![Row::Top, Row::Step { k: 0, run: None }, Row::Step { k: 1, run: None }, Row::Header(0), Row::Step { k: 6, run: None }, Row::Step { k: 7, run: Some(1) }, Row::Step { k: 8, run: Some(2) }]);
        // A selection Claude made on its own, right after its edits, stays in the run; one of
        // yours in the middle is yours.
        let mut t = s[..4].to_vec();
        t.push(meta(10, "Select tower", Some("claude-code"), true, 4));
        assert_eq!(runs(&t), vec![Run { first: 2, last: 4, steps: 3, client: Some("claude-code".into()) }]);
        t.push(meta(11, "Deselect", None, true, 5));
        t.push(meta(12, "Set palette", Some("claude-code"), false, 6));
        assert_eq!(runs(&t).len(), 2);
    }

    /// Every row is one step: Step back and forward (and so Ctrl+Z and Ctrl+Y) move one row.
    #[test]
    fn rows_and_states() {
        let s = sample();
        assert_eq!(target(None), 0);
        assert_eq!(target(Some(1)), 2);
        assert_eq!(current(&s, 0), None);
        assert_eq!(current(&s, 2), Some(1), "a selection row can be the current one");
        assert_eq!(back(&s, 5), Some(4));
        assert_eq!(back(&s, 1), Some(0));
        assert_eq!(back(&s, 0), None);
        assert_eq!(forward(&s, 0), Some(1));
        assert_eq!(forward(&s, 4), Some(5));
        assert_eq!(forward(&s, 9), None);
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
        // A selection of yours after the run is a step on top of it.
        let mut s2 = s[..6].to_vec();
        s2.push(meta(10, "Deselect", None, true, 9));
        assert!(undo_run(&s2, 7, r).is_err());
        assert_eq!(undo_run(&s2, 6, r), Ok(2));
    }

    /// More than three selection changes in a row by the same maker fold into one row that shows
    /// the last; the fold holding the current row (but at its last) opens by itself.
    #[test]
    fn long_runs_of_selections_fold() {
        let mut s = vec![meta(1, "Fill", None, false, 0)];
        for (i, l) in ["Select a", "Select b", "Select 2 objects", "Deselect", "Select c"].iter().enumerate() {
            s.push(meta(2 + i as u64, l, None, true, 1 + i as u64));
        }
        // Three are not folded; Claude's selection after them is another maker's.
        s.push(meta(10, "Select d", None, true, 9));
        s.push(meta(11, "Select e", Some("claude-code"), true, 10));
        s.push(meta(12, "Select f", None, true, 11));
        s.push(meta(13, "Select g", None, true, 12));
        s.push(meta(14, "Hollow", None, false, 13));
        let f = folds(&s);
        assert_eq!(f, vec![Fold { first: 1, last: 6 }]);
        assert_eq!(fold_text(&s, &f[0]), "Select d · 6 changes");
        let r = runs(&s);
        let closed = rows(&s, &r, &none(), &f, &none());
        assert_eq!(closed, vec![Row::Top, Row::Step { k: 0, run: None }, Row::Fold { i: 0, run: None }, Row::Step { k: 7, run: Some(0) }, Row::Step { k: 8, run: None }, Row::Step { k: 9, run: None }, Row::Step { k: 10, run: None }]);
        let open: HashSet<u64> = [2].into();
        let opened = rows(&s, &r, &none(), &f, &open);
        assert_eq!(opened.len(), closed.len() + 6);
        assert_eq!(opened[2], Row::Fold { i: 0, run: None });
        assert_eq!(opened[3], Row::Step { k: 1, run: None });
        assert_eq!(fold_to_open(&f, Some(3)), Some(0));
        assert_eq!(fold_to_open(&f, Some(6)), None, "the closed fold's row stands for its last");
        assert_eq!(fold_to_open(&f, Some(9)), None);
    }

    /// The panel's current row follows Ctrl+Z and Ctrl+Y one row at a time over edits and
    /// selections, and opens the fold it lands in; a click on a selection row gives back exactly
    /// that selection.
    #[test]
    fn undo_moves_one_row_and_jumps_restore_selections() {
        let (mut baker, mut ed) = scene();
        let objs = crate::objects::children_at(&baker.file, &[]);
        assert!(objs.len() >= 3);
        ed.record_selection();
        ed.set_cells(&mut baker, 0, &[([0, 0, 0], 9)]);
        ed.record_selection();
        for &o in &[objs[0], objs[1], objs[2], objs[0], objs[1]] {
            ed.select_only(Some(o));
            assert!(ed.record_selection());
        }
        ed.select_add(objs[2]);
        ed.record_selection();
        ed.set_cells(&mut baker, 0, &[([1, 0, 0], 9)]);
        ed.record_selection();
        ed.select_only(None);
        ed.record_selection();
        let mut p = HistoryPanel::default();
        p.refresh(&ed);
        assert_eq!(p.cache.steps.len(), 9);
        assert_eq!(p.cache.folds, vec![Fold { first: 1, last: 6 }]);
        assert_eq!(p.cache.steps[6].label, "Select 2 objects");
        // Rows: top, paint, fold, paint, deselect.
        assert_eq!(p.cache.rows.len(), 5);
        let mut seen = vec![p.cache.current_row];
        let mut labels = vec![];
        for _ in 0..9 {
            ed.undo(&mut baker);
            ed.record_selection();
            p.refresh(&ed);
            seen.push(p.cache.current_row);
            labels.push(match p.cache.rows[p.cache.current_row] {
                Row::Step { k, .. } => p.cache.steps[k].label.clone(),
                Row::Fold { i, .. } => fold_text(&p.cache.steps, &p.cache.folds[i]),
                Row::Top => "top".into(),
                Row::Header(_) => "header".into(),
            });
        }
        // Down the list one row at a time (the fold opened when the current row went into it).
        let sel = |i: usize| format!("Select object {}", objs[i]);
        assert_eq!(labels, vec!["Set voxels".to_string(), "Select 2 objects · 6 changes".into(), sel(1), sel(0), sel(2), sel(1), sel(0), "Set voxels".into(), "top".into()]);
        assert_eq!(p.cache.rows.len(), 11, "the fold is open");
        // Rows once open: top, paint, the fold's head, its 6, paint, deselect. Each undo goes to
        // the row above (over the fold's head, which is no state of its own).
        assert_eq!(seen, [4, 3, 2, 7, 6, 5, 4, 3, 1, 0]);
        let mut down = vec![];
        for _ in 0..9 {
            ed.redo(&mut baker);
            ed.record_selection();
            p.refresh(&ed);
            down.push(p.cache.current_row);
        }
        assert_eq!(down, [1, 3, 4, 5, 6, 7, 8, 9, 10], "one row down each time");
        // A click on the row selecting the third object: exactly that selection.
        let k = p.cache.steps.iter().position(|m| m.label == sel(2)).unwrap();
        ed.jump(&mut baker, target(Some(k)));
        ed.record_selection();
        assert_eq!(ed.objects(), vec![objs[2]]);
        ed.jump(&mut baker, target(Some(6)));
        assert_eq!(ed.objects().len(), 2);
        ed.jump(&mut baker, 9);
        assert!(ed.objects().is_empty());
    }

    /// A tool call that adds an object and leaves it selected is one group of Claude's with
    /// both rows; a call that only selects joins the group before it; a delete's tidying of the
    /// selection and a call that undoes make no selection row.
    #[test]
    fn claudes_selections_are_in_its_group() {
        let (mut baker, mut ed) = scene();
        let claude = |tool: &str| Actor::Claude { tool: tool.into(), client: Some("claude-desktop".into()) };
        ed.record_selection();
        let len = ed.begin_call(claude("add_model"));
        let snap = ed.snapshot(&baker.file);
        let node = crate::objects::add_model(&mut baker.file, &[], [4, 4, 4], [0, 0, 300], 0).unwrap();
        ed.commit_graph(snap, &baker.file);
        ed.select_only(Some(node));
        assert!(ed.record_call_selection(len, Some(&baker.file)));
        assert!(ed.end_call(len, "Add model: \"box\" 4×4×4"));
        ed.seal_name();
        assert!(!ed.record_selection(), "the next frame finds nothing new");
        let len = ed.begin_call(claude("select_objects"));
        ed.select_only(None);
        assert!(ed.record_call_selection(len, Some(&baker.file)));
        assert!(ed.end_call(len, "Select objects: none"), "a selection is a change, not just activity");
        let steps: Vec<Meta> = ed.history_steps().cloned().collect();
        let labels: Vec<&str> = steps.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels[0], "Add model: \"box\" 4×4×4");
        assert!(labels[1].starts_with("Select "), "{labels:?}");
        assert_eq!(labels[2], "Deselect");
        assert!(steps.iter().all(|m| m.actor.is_claude()));
        assert_eq!(runs(&steps), vec![Run { first: 0, last: 2, steps: 3, client: Some("claude-desktop".into()) }]);
        assert_eq!(rows(&steps, &runs(&steps), &none(), &folds(&steps), &none()).iter().filter(|r| matches!(r, Row::Header(_))).count(), 1);
        // A delete drops the deleted object from the selection: no selection row of its own.
        ed.select_only(Some(node));
        ed.record_selection();
        let n = ed.history_steps().count();
        let len = ed.begin_call(claude("delete_object"));
        let snap = ed.snapshot(&baker.file);
        crate::objects::delete(&mut baker.file, &[node]);
        ed.commit_graph(snap, &baker.file);
        ed.select_only(None);
        assert!(!ed.record_call_selection(len, Some(&baker.file)));
        assert!(ed.end_call(len, "Delete object"));
        assert_eq!(ed.history_steps().count(), n + 1);
        assert!(!ed.record_selection());
        // Undo by Claude: the selection comes back with the step, no row.
        let len = ed.begin_call(claude("undo"));
        ed.undo(&mut baker);
        ed.select_only(Some(node));
        assert!(!ed.record_call_selection(len, Some(&baker.file)));
        assert!(!ed.end_call(len, "Undo"));
    }

    /// A group's header says "Claude · N steps"; the app's name goes in only when two apps have
    /// steps here, short.
    #[test]
    fn group_headers_and_app_names() {
        let one = Run { first: 0, last: 1, steps: 2, client: Some("local-agent-mode-Magic Mirror 1.4.2".into()) };
        let other = Run { first: 3, last: 4, steps: 2, client: Some("claude-code".into()) };
        assert!(!several_clients(std::slice::from_ref(&one)));
        assert!(!several_clients(&[one.clone(), one.clone()]));
        assert!(several_clients(&[one.clone(), other.clone()]));
        assert_eq!(header_text(&one, false), "Claude · 2 steps");
        assert_eq!(header_text(&one, true), "Claude · 2 steps · local-agent-mode…");
        assert_eq!(header_text(&other, true), "Claude · 2 steps · claude-code");
        assert_eq!(short_client("claude-ai/0.1.0"), "claude-ai");
        assert_eq!(short_client("Claude v1.2"), "Claude");
        assert_eq!(short_client("claude-code"), "claude-code");
        assert!(short_client("local-agent-mode-Magic Mirror").chars().count() <= 18);
    }

    /// Reading the history, folding a run and building rows change nothing in the editor (so
    /// nothing in the panel marks the scene unsaved), and the panel follows a new history.
    #[test]
    fn the_panel_only_reads() {
        let (mut baker, mut ed) = scene();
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
        // Selection rows, and going to them, don't make the scene unsaved either.
        let objs = crate::objects::children_at(&baker.file, &[]);
        for &o in &objs {
            ed.select_only(Some(o));
            ed.record_selection();
        }
        p.refresh(&ed);
        ed.jump(&mut baker, 3);
        p.refresh(&ed);
        assert!(ed.changed_models.is_empty() && !ed.changed_graph, "selection steps change no models or objects");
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
        assert_eq!(saved_row(&s, Some(5)), Some(Some(4)), "saved after a selection: that row");
        assert_eq!(saved_row(&s, Some(99)), None);
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        assert_eq!(ago(t, t), "just now");
        assert_eq!(ago(t, t + Duration::from_secs(42)), "42 s ago");
        assert_eq!(ago(t, t + Duration::from_secs(600)), "10 min ago");
        assert_eq!(ago(t, t + Duration::from_secs(7300)), "2 h ago");
        assert_eq!(ago_changes(t, t + Duration::from_millis(2500)), Duration::from_millis(7500));
        assert_eq!(ago_changes(t, t + Duration::from_millis(42_300)), Duration::from_secs(1), "at most once a second");
        assert_eq!(ago_changes(t, t + Duration::from_secs(600)), Duration::from_secs(60));
        assert_eq!(step_hover(&s[2], s[2].at), "Add model\nBy Claude (claude-code) with the draw_shapes tool, just now");
        assert_eq!(step_hover(&s[0], s[0].at), "Move slab 42\nBy you, just now");
    }
}
