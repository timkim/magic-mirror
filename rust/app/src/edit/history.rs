//! The history behind undo, redo and the History panel (history.rs): every undo step carries a
//! short name given where it is made ("Move object", "Paint voxels"), who made it (you, or
//! Claude through the tool server, with the tool's name) and when.
//!
//! Steps done are kept oldest first; steps undone wait to be redone. A new step drops the undone
//! ones, as before. `jump` goes to any point of the history as one action: the steps between are
//! applied without the app redrawing in between, and the app is told once what to refresh.
//! At most `LIMIT` steps are kept; older ones fall off the top (`dropped` counts them).
//!
//! Selection changes are steps like any other, each named after what is selected afterwards
//! (`selection_label`). A selection a Claude tool call leaves behind (select_objects, the new
//! object after add_model) is a step of that call, Claude's, recorded as the call ends
//! (`record_call_selection`).

use super::{Command, Editor, LayerState, SelectionState, Step, Undone};
use magic_prism::scene::SceneBaker;
use magic_prism::vox::VoxFile;
use std::time::SystemTime;

/// Setting keys with their values (None = not set), for `Step::Settings`.
pub type SettingValues = Vec<(String, Option<serde_json::Value>)>;

/// How many steps the history keeps (there was no limit before the History panel; a step that
/// changes objects keeps two copies of the scene graph, so an endless history grows without end).
pub const LIMIT: usize = 500;

/// Who made a step.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Actor {
    /// The person at the window.
    #[default]
    You,
    /// A Claude app on this PC, through the tool server: the tool it called, and the name the
    /// app gave when it connected (if it did).
    Claude { tool: String, client: Option<String> },
}

impl Actor {
    pub fn is_claude(&self) -> bool {
        matches!(self, Actor::Claude { .. })
    }
}

/// A step's name, maker and time.
#[derive(Clone, Debug)]
pub struct Meta {
    /// Unique for the run of the app (never 0, which stands for the history's top row).
    pub id: u64,
    pub label: String,
    pub actor: Actor,
    pub at: SystemTime,
    /// A selection change (or opening or leaving a group): a row of its own in the History
    /// panel, drawn quieter than the edits.
    pub selection: bool,
}

pub(super) struct Entry {
    pub(super) step: Step,
    pub(super) meta: Meta,
}

/// The history's bookkeeping.
pub(super) struct Book {
    /// Steps that fell off the top of the history.
    pub(super) dropped: usize,
    /// A step was pushed since the last `name` (or `seal_name`): `name` may rename it.
    pub(super) fresh: bool,
    /// Bumped on every change to the history, so the panel knows to rebuild its rows.
    pub(super) generation: u64,
    next_id: u64,
    /// The top row: "Open pond.vox", "New scene".
    origin: String,
    /// The step the file was last saved at (0: the top row).
    saved: Option<u64>,
    limit: usize,
    /// During a jump: the voxel regions changed (model, lo, hi), for the grid at the end.
    pub(super) deferred: Option<Vec<(usize, [i32; 3], [i32; 3])>>,
    /// Counts undos, redos and jumps.
    moves: u64,
    /// `moves` and the selection when the tool call going on began.
    call_moves: u64,
    call_sel: Option<SelectionState>,
}

impl Default for Book {
    fn default() -> Self {
        Book { dropped: 0, fresh: false, generation: 0, next_id: 0, origin: "Start".into(), saved: None, limit: LIMIT, deferred: None, moves: 0, call_moves: 0, call_sel: None }
    }
}

impl Book {
    /// A new history (another scene), keeping the ids and the generation counting up.
    pub(super) fn restart(&self) -> Book {
        Book { generation: self.generation + 1, next_id: self.next_id, limit: self.limit, ..Default::default() }
    }

    /// Undo or redo moved the current point.
    pub(super) fn moved(&mut self) {
        self.fresh = false;
        self.generation += 1;
        self.moves += 1;
    }
}

/// The name of a whole-model command's step.
pub(super) fn command_label(cmd: Command) -> String {
    const AXES: [&str; 3] = ["X", "Y", "Z"];
    match cmd {
        Command::Fill => "Fill".into(),
        Command::Clear => "Clear voxels".into(),
        Command::PaintAll => "Paint all".into(),
        Command::Flip(a) => format!("Flip {}", AXES[a.min(2)]),
        Command::RotateZ => "Rotate model".into(),
        Command::Loop(a) => format!("Loop {}", AXES[a.min(2)]),
        Command::Hollow => "Hollow".into(),
        Command::Shift(_) => "Nudge voxels".into(),
    }
}

/// The name of a change to the layers: what changed, for the first layer it changed.
pub(super) fn layers_label(before: &LayerState, after: &LayerState) -> String {
    let name = |s: &LayerState, id: i32| s.0.iter().find(|l| l.0 == id).and_then(|l| l.1.get("_name").cloned()).unwrap_or_default();
    let ids: Vec<i32> = before.0.iter().chain(after.0.iter()).map(|l| l.0).chain(before.1.iter().chain(after.1.iter()).copied()).collect();
    for &id in &ids {
        if name(before, id) != name(after, id) {
            return format!("Rename layer {id}");
        }
    }
    for &id in &ids {
        let (was, is) = (before.1.contains(&id), after.1.contains(&id));
        if was != is {
            return format!("{} layer {id}", if is { "Hide" } else { "Show" });
        }
    }
    if after.0.len() > before.0.len() {
        return "Add layer".into();
    }
    "Change layers".into()
}

/// The name of a selection step, from what is selected after it: "Select tower", "Select 3
/// objects", "Deselect"; inside a model being edited "Select 12 voxels", "Deselect voxels";
/// "Open group trees" and "Leave trees" for going into and out of a group. Names come from
/// `file` ("object 7" without it).
pub(super) fn selection_label(before: &SelectionState, now: &SelectionState, file: Option<&VoxFile>) -> String {
    let name = |n: i32| file.map(|f| super::name_of(f, n)).unwrap_or_else(|| format!("object {n}"));
    let objects: Vec<i32> = now.selected.iter().chain(now.also.iter()).copied().collect();
    if now.focus.len() > before.focus.len() && now.focus.starts_with(&before.focus) && objects.is_empty() {
        return format!("Open group {}", name(*now.focus.last().unwrap()));
    }
    if now.focus.len() < before.focus.len() && before.focus.starts_with(&now.focus) && objects == [before.focus[now.focus.len()]] {
        return format!("Leave {}", name(before.focus[now.focus.len()]));
    }
    if now.editing.is_some() && now.editing == before.editing && now.voxels != before.voxels {
        return match now.voxels.len() {
            0 => "Deselect voxels".into(),
            1 => "Select 1 voxel".into(),
            n => format!("Select {n} voxels"),
        };
    }
    match objects.as_slice() {
        [] => "Deselect".into(),
        [one] => format!("Select {}", name(*one)),
        many => format!("Select {} objects", many.len()),
    }
}

/// Whether `now` only lost things `before` had (objects deleted, a group gone): what a step
/// that deletes does to the selection, not a choice of its own.
fn only_pruned(before: &SelectionState, now: &SelectionState) -> bool {
    let objs = |s: &SelectionState| s.selected.iter().chain(s.also.iter()).copied().collect::<Vec<i32>>();
    let had = objs(before);
    now.focus.iter().all(|n| before.focus.contains(n)) && objs(now).iter().all(|n| had.contains(n)) && now.voxels.is_subset(&before.voxels)
}

/// The name and maker of steps joined into one: the first that was named, or the first.
pub(super) fn joined(parts: &[Entry]) -> Meta {
    let first = &parts[0].meta;
    let mut m = first.clone();
    m.selection = parts.iter().all(|e| e.meta.selection);
    if let Some(e) = parts.iter().find(|e| !e.meta.selection) {
        m.label = e.meta.label.clone();
        m.actor = e.meta.actor.clone();
    }
    m
}

/// Whether undoing or redoing a step changed the objects (so the baker has to place them again).
fn moved_objects(r: &Undone) -> bool {
    match r {
        Undone::Graph | Undone::Layers => true,
        Undone::Multi(all) => all.iter().any(moved_objects),
        _ => false,
    }
}

/// Sort what the steps of a jump did: grid regions into `boxes`, object changes noted in
/// `objects`, everything else (once each for those that carry nothing) into `rest`.
fn sort_out(r: Undone, boxes: &mut Vec<magic_prism::scene::GridBox>, rest: &mut Vec<Undone>) {
    match r {
        Undone::Nothing | Undone::Graph => {}
        Undone::Voxels(b) => boxes.extend(b),
        Undone::Multi(all) => all.into_iter().for_each(|r| sort_out(r, boxes, rest)),
        Undone::Palette | Undone::Selection | Undone::CameraSlots | Undone::Layers => {
            if !rest.iter().any(|x| std::mem::discriminant(x) == std::mem::discriminant(&r)) {
                rest.push(r);
            }
        }
        other => rest.push(other),
    }
}

impl Editor {
    /// Add a step made just now, under `label` (callers can rename it with `name`), and drop
    /// the steps that were undone.
    pub(super) fn push(&mut self, step: Step, label: impl Into<String>) {
        self.hist.next_id += 1;
        let selection = matches!(step, Step::Selection(_));
        let meta = Meta { id: self.hist.next_id, label: label.into(), actor: self.actor.clone(), at: SystemTime::now(), selection };
        self.undo.push(Entry { step, meta });
        self.redo.clear();
        self.hist.fresh = !selection;
        self.hist.generation += 1;
        let limit = self.hist.limit.max(1);
        if self.undo.len() > limit {
            let n = self.undo.len() - limit;
            let gone: Vec<u64> = self.undo.drain(..n).map(|e| e.meta.id).collect();
            self.hist.dropped += n;
            // The top row now stands for the state after the last step that fell off.
            self.hist.saved = match self.hist.saved {
                Some(id) if id == *gone.last().unwrap() => Some(0),
                Some(id) if id == 0 || gone.contains(&id) => None,
                s => s,
            };
        }
    }

    /// Name the step the action now going on has just made (nothing when it made none: a
    /// step made before the action is never renamed, see `seal_name`).
    pub fn name(&mut self, label: impl Into<String>) {
        if !std::mem::take(&mut self.hist.fresh) {
            return;
        }
        if let Some(e) = self.undo.last_mut() {
            e.meta.label = label.into();
            self.hist.generation += 1;
        }
    }

    /// The steps made so far are named as they are (called once a frame, and before each tool
    /// call, so `name` can't reach back to an earlier action's step).
    pub fn seal_name(&mut self) {
        self.hist.fresh = false;
    }

    /// A tool call from Claude starts: the steps it makes are `actor`'s. Returns where the
    /// history was, for `end_call`.
    pub fn begin_call(&mut self, actor: Actor) -> usize {
        self.seal_name();
        self.hist.call_moves = self.hist.moves;
        self.hist.call_sel = Some(self.selection_state());
        self.actor = actor;
        self.undo_len()
    }

    /// The tool call that started at `len` is ending: the selection it left (select_objects, or
    /// the object add_model made) becomes a step of the call's, named after what is selected.
    /// Not when the call undid (the selection is the undone state's) or a step it made only
    /// dropped deleted things from the selection. True when it made a step.
    pub fn record_call_selection(&mut self, len: usize, file: Option<&VoxFile>) -> bool {
        let Some(b) = self.hist.call_sel.take() else { return false };
        let now = self.selection_state();
        if b.focus == now.focus && b.selected == now.selected && b.also == now.also && b.voxels == now.voxels {
            // The call didn't change the selection (one the person made is recorded as theirs).
            return false;
        }
        let made = self.undo_len() > len;
        let only_editing = now.editing != b.editing && b.focus == now.focus && b.selected == now.selected && b.also == now.also;
        if only_editing || self.hist.moves != self.hist.call_moves || self.active.is_some() || (made && only_pruned(&b, &now)) {
            self.sel_base = now;
            self.sel_depths = (self.undo_len(), self.redo.len());
            return false;
        }
        self.sel_base = now.clone();
        let label = selection_label(&b, &now, file);
        let before = b;
        self.push(Step::Selection(Box::new((before, now))), label);
        self.sel_depths = (self.undo_len(), 0);
        true
    }

    /// The tool call that started at `len` (`begin_call`) has ended: every step it made is named
    /// `label` (a call can make several), except selection steps, which keep their own names.
    /// False when it made none (it only looked, rendered, saved, undid or failed).
    pub fn end_call(&mut self, len: usize, label: &str) -> bool {
        self.actor = Actor::You;
        let made = self.undo_len() > len;
        if made {
            self.name_since(len, label);
        }
        made
    }

    /// Name every step made since `undo_len` was `len` (the steps of one tool call), but the
    /// selection changes.
    pub fn name_since(&mut self, len: usize, label: &str) {
        let at = len.saturating_sub(self.hist.dropped).min(self.undo.len());
        for e in self.undo[at..].iter_mut().filter(|e| !e.meta.selection) {
            e.meta.label = label.to_string();
        }
        self.hist.fresh = false;
        self.hist.generation += 1;
    }

    /// The name of the stroke going on, from the tool doing it.
    pub(super) fn stroke_label(&self) -> String {
        use super::{Tool, TransformKind};
        match self.tool {
            Tool::Attach => "Attach voxels",
            Tool::Erase => "Erase voxels",
            Tool::Paint => "Paint voxels",
            Tool::Transform => match self.opts.transform {
                TransformKind::Move => "Move voxels",
                TransformKind::Scale => "Scale voxels",
                TransformKind::Rotate => "Rotate voxels",
            },
            Tool::RegionRemove => "Remove region",
            Tool::RegionReplace => "Recolour region",
            _ => "Edit voxels",
        }
        .into()
    }

    /// Record a change of settings as an undo step (no step when nothing changed).
    pub fn push_settings(&mut self, before: SettingValues, after: SettingValues) {
        if before != after {
            self.push(Step::Settings(Box::new((before, after))), "Change settings");
        }
    }

    /// The history starts again for a scene just opened or made: its top row says so, and
    /// whether that is how the file is saved.
    pub fn set_origin(&mut self, label: impl Into<String>, saved: bool) {
        self.hist.origin = label.into();
        self.hist.saved = saved.then_some(0);
        self.hist.generation += 1;
    }

    /// The file was saved as the scene is now.
    pub fn mark_saved(&mut self) {
        self.hist.saved = Some(self.undo.last().map_or(0, |e| e.meta.id));
        self.hist.generation += 1;
    }

    /// The top row's name ("Open pond.vox"), how many steps fell off above it, the step the
    /// file was saved at (0: the top row) and a number that changes with any change to these or
    /// to the steps.
    pub fn history_head(&self) -> (&str, usize, Option<u64>, u64) {
        (&self.hist.origin, self.hist.dropped, self.hist.saved, self.hist.generation)
    }

    /// Every step, oldest first: the steps done (`undo_len() - dropped` of them), then the ones
    /// undone in the order they would be redone.
    pub fn history_steps(&self) -> impl Iterator<Item = &Meta> {
        self.undo.iter().chain(self.redo.iter().rev()).map(|e| &e.meta)
    }

    /// How many of `history_steps` are done.
    pub fn history_done(&self) -> usize {
        self.undo.len()
    }

    #[cfg(test)]
    pub(crate) fn set_history_limit(&mut self, n: usize) {
        self.hist.limit = n;
    }

    /// Go to the point of the history where `done` of `history_steps` are done, undoing or
    /// redoing everything between as one action. The steps change the scene's file one after
    /// another; the grid is put right once at the end: the objects placed again (if any moved)
    /// and the voxel regions changed refreshed where their models end up. The app gets those
    /// regions together, one object change (or, when the grid has to be made again, a
    /// rebuild: `model_replaced`) and the rest.
    pub fn jump(&mut self, baker: &mut SceneBaker, done: usize) -> Undone {
        let done = done.min(self.undo.len() + self.redo.len());
        if done == self.undo.len() || self.active.is_some() {
            return Undone::Nothing;
        }
        self.floating = None;
        let forward = done > self.undo.len();
        let n = done.abs_diff(self.undo.len());
        // In the order they are applied.
        let moving: Vec<Entry> = (0..n).map(|_| if forward { self.redo.pop() } else { self.undo.pop() }.unwrap()).collect();
        let r = self.run_steps(baker, moving.iter().map(|e| &e.step), forward);
        for e in moving {
            if forward {
                self.undo.push(e);
            } else {
                self.redo.push(e);
            }
        }
        self.hist.moved();
        r
    }

    fn run_steps<'a>(&mut self, baker: &mut SceneBaker, steps: impl Iterator<Item = &'a Step>, forward: bool) -> Undone {
        let (mut boxes, mut rest) = (vec![], vec![]);
        let mut moved = false;
        self.hist.deferred = Some(vec![]);
        for st in steps {
            let r = self.step(baker, st, forward);
            moved |= moved_objects(&r);
            sort_out(r, &mut boxes, &mut rest);
        }
        let regions = self.hist.deferred.take().unwrap_or_default();
        let mut out = vec![];
        if !self.model_replaced && moved {
            match baker.reposition() {
                Some(b) => boxes.extend(b),
                // Something now lies outside the grid: the app makes it again.
                None => self.model_replaced = true,
            }
        }
        if self.model_replaced {
            // A model changed size, or the grid must grow: the app rebuilds it from the file.
            out.push(Undone::Graph);
        } else {
            // Each model's changed regions as one box, where it is placed now.
            let mut by_model: Vec<(usize, [i32; 3], [i32; 3])> = vec![];
            for (m, lo, hi) in regions {
                match by_model.iter_mut().find(|r| r.0 == m) {
                    Some(r) => (0..3).for_each(|i| {
                        r.1[i] = r.1[i].min(lo[i]);
                        r.2[i] = r.2[i].max(hi[i]);
                    }),
                    None => by_model.push((m, lo, hi)),
                }
            }
            for (m, lo, hi) in by_model {
                if m < baker.file.models.len() {
                    boxes.extend(Self::refresh(baker, m, lo, hi));
                }
            }
            if !boxes.is_empty() {
                out.push(Undone::Voxels(boxes));
            }
            if moved {
                out.push(Undone::Graph);
            }
        }
        out.extend(rest);
        Undone::Multi(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::SelectionState;

    fn scene() -> (SceneBaker, Editor) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        (baker, Editor::new())
    }

    /// One voxel of model 0 set to `colour`: one undo step.
    fn paint(baker: &mut SceneBaker, ed: &mut Editor, colour: u8) {
        let before = ed.undo_len();
        ed.set_cells(baker, 0, &[([0, 0, 0], colour)]);
        assert_eq!(ed.undo_len(), before + 1, "colour {colour} should change the voxel");
    }

    fn colour(baker: &SceneBaker) -> u8 {
        baker.file.models[0].voxels.iter().find(|v| v[0] == 0 && v[1] == 0 && v[2] == 0).map(|v| v[3]).unwrap_or(0)
    }

    fn select(ed: &mut Editor) {
        ed.push(Step::Selection(Box::new((SelectionState::default(), SelectionState::default()))), "Deselect");
    }

    fn labels(ed: &Editor) -> Vec<String> {
        ed.history_steps().map(|m| m.label.clone()).collect()
    }

    /// Every kind of step has a name from where it was made, and `name` renames only a step
    /// the current action made.
    #[test]
    fn steps_are_named_where_they_are_made() {
        let (mut baker, mut ed) = scene();
        paint(&mut baker, &mut ed, 9);
        ed.name("Replace colour");
        ed.name("Not this");
        let snap = ed.snapshot(&baker.file);
        ed.commit_graph(snap, &baker.file);
        ed.seal_name();
        ed.name("Not this either: it was made by an earlier action");
        ed.push_camera_keys("[]".into(), "[{\"frame\":0}]".into());
        ed.push_camera_slots(vec![], vec![(1, Default::default())]);
        ed.push_lights("[]".into(), "[1]".into());
        ed.push_settings(vec![("a".into(), None)], vec![("a".into(), Some(serde_json::json!(1)))]);
        ed.set_palette(&mut baker.file, 7, [1, 2, 3, 255], None);
        ed.seal_palette();
        let mut mat = magic_prism::vox::Dict::default();
        mat.insert("_type".into(), "_metal".into());
        ed.set_palette(&mut baker.file, 7, [1, 2, 3, 255], Some(mat));
        let layers = crate::edit::layer_state(&baker.file);
        let mut renamed = layers.clone();
        renamed.0.push((3, [("_name".to_string(), "trees".to_string())].into_iter().collect()));
        ed.push_layers(layers.clone(), renamed);
        let mut hidden = layers.clone();
        hidden.1.push(2);
        ed.push_layers(layers.clone(), hidden.clone());
        ed.push_layers(hidden, layers);
        ed.push_layer_ids(vec![(1, 2)]);
        select(&mut ed);
        assert_eq!(
            labels(&ed),
            [
                "Replace colour",
                "Change objects",
                "Change camera keys",
                "Change camera slots",
                "Change lights",
                "Change settings",
                "Set colour 7",
                "Set material 7",
                "Rename layer 3",
                "Hide layer 2",
                "Show layer 2",
                "Reorder layers",
                "Deselect"
            ]
        );
        assert!(ed.history_steps().last().unwrap().selection);
        assert!(ed.history_steps().all(|m| m.actor == Actor::You));
        assert_eq!(command_label(Command::Flip(1)), "Flip Y");
        assert_eq!(command_label(Command::Shift([1, 0, 0])), "Nudge voxels");
    }

    /// Steps joined into one keep the first one's name, unless the action names the whole.
    #[test]
    fn joined_steps_take_one_name() {
        let (mut baker, mut ed) = scene();
        let len = ed.undo_len();
        paint(&mut baker, &mut ed, 9);
        ed.push_camera_keys("[]".into(), "[1]".into());
        ed.join_since(len);
        assert_eq!(labels(&ed), ["Set voxels"]);
        let len = ed.undo_len();
        paint(&mut baker, &mut ed, 10);
        paint(&mut baker, &mut ed, 11);
        ed.join_since(len);
        ed.name("Place asset");
        assert_eq!(labels(&ed), ["Set voxels", "Place asset"]);
    }

    /// Who made a step: the actor while it was made; a tool call names all its steps, and a
    /// call that changes nothing makes none.
    #[test]
    fn steps_know_who_made_them() {
        let (mut baker, mut ed) = scene();
        paint(&mut baker, &mut ed, 9);
        let claude = Actor::Claude { tool: "draw_shapes".into(), client: Some("claude-code".into()) };
        let len = ed.begin_call(claude.clone());
        paint(&mut baker, &mut ed, 10);
        paint(&mut baker, &mut ed, 11);
        assert!(ed.end_call(len, "Draw shapes"));
        // A look at the scene: no step.
        let len = ed.begin_call(Actor::Claude { tool: "get_scene".into(), client: None });
        assert!(!ed.end_call(len, "Looked at the scene"));
        assert_eq!(ed.actor, Actor::You);
        paint(&mut baker, &mut ed, 12);
        let m: Vec<(String, Actor)> = ed.history_steps().map(|m| (m.label.clone(), m.actor.clone())).collect();
        assert_eq!(m, [("Set voxels".into(), Actor::You), ("Draw shapes".into(), claude.clone()), ("Draw shapes".into(), claude), ("Set voxels".into(), Actor::You)]);
    }

    /// Lights dragged by you and changed by Claude a moment later stay two steps.
    #[test]
    fn light_changes_merge_only_for_the_same_maker() {
        let (_, mut ed) = scene();
        ed.push_lights("[]".into(), "[1]".into());
        ed.push_lights("[1]".into(), "[2]".into());
        assert_eq!(ed.undo_len(), 1);
        ed.actor = Actor::Claude { tool: "set_lights".into(), client: None };
        ed.push_lights("[2]".into(), "[3]".into());
        assert_eq!(ed.undo_len(), 2);
    }

    /// Jumping back and forth lands on the same state as undoing and redoing one by one, and a
    /// new step after a jump back drops the steps undone.
    #[test]
    fn jumping_goes_to_any_point() {
        let (mut baker, mut ed) = scene();
        let start = colour(&baker);
        for c in [201, 202, 203, 204, 205] {
            paint(&mut baker, &mut ed, c);
        }
        assert!(matches!(ed.jump(&mut baker, 2), Undone::Multi(_)));
        assert_eq!(colour(&baker), 202);
        assert_eq!((ed.history_done(), ed.history_steps().count()), (2, 5));
        ed.jump(&mut baker, 4);
        assert_eq!(colour(&baker), 204);
        ed.jump(&mut baker, 0);
        assert_eq!(colour(&baker), start);
        assert!(matches!(ed.jump(&mut baker, 0), Undone::Nothing));
        ed.jump(&mut baker, 99);
        assert_eq!(colour(&baker), 205);
        ed.jump(&mut baker, 3);
        paint(&mut baker, &mut ed, 210);
        assert_eq!(ed.history_steps().count(), 4, "the two steps undone are gone");
        assert!(!ed.can_redo());
    }

    /// Only `LIMIT` steps are kept; the saved mark follows the step it was on, or goes.
    #[test]
    fn old_steps_fall_off_the_top() {
        let (mut baker, mut ed) = scene();
        ed.set_history_limit(3);
        ed.set_origin("Open 03-rotations.vox", true);
        assert_eq!(ed.history_head().2, Some(0));
        paint(&mut baker, &mut ed, 201);
        ed.mark_saved();
        let saved = ed.history_head().2;
        paint(&mut baker, &mut ed, 202);
        paint(&mut baker, &mut ed, 203);
        assert_eq!(ed.history_head().1, 0);
        assert_eq!(ed.history_head().2, saved);
        paint(&mut baker, &mut ed, 204);
        // The saved step fell off: the top row is now the state it left.
        assert_eq!((ed.history_head().1, ed.history_head().2), (1, Some(0)));
        assert_eq!(ed.undo_len(), 4, "undo_len counts the dropped step");
        paint(&mut baker, &mut ed, 205);
        assert_eq!((ed.history_head().1, ed.history_head().2), (2, None));
        assert_eq!(ed.history_steps().count(), 3);
        ed.jump(&mut baker, 0);
        assert_eq!(colour(&baker), 202, "back to the oldest state kept");
        // Joining after steps fell off still joins the right ones.
        ed.jump(&mut baker, 3);
        let len = ed.undo_len();
        paint(&mut baker, &mut ed, 206);
        paint(&mut baker, &mut ed, 207);
        ed.join_since(len);
        assert_eq!(ed.history_steps().count(), 2, "205, then 206 and 207 as one");
        ed.undo(&mut baker);
        assert_eq!(colour(&baker), 205);
    }

    /// A reset (another scene) starts a new history.
    #[test]
    fn a_new_scene_starts_a_new_history() {
        let (mut baker, mut ed) = scene();
        paint(&mut baker, &mut ed, 201);
        let g = ed.history_head().3;
        ed.reset();
        ed.set_origin("New scene", false);
        assert_eq!(ed.history_steps().count(), 0);
        assert_eq!(ed.history_head().0, "New scene");
        assert_eq!(ed.history_head().2, None);
        assert!(ed.history_head().3 > g);
    }

    /// A jump over steps that add a model and draw in it keeps the baker working (the voxel
    /// edits need the objects placed as they were), and the app gets one object change.
    #[test]
    fn a_jump_mixing_objects_and_voxels_keeps_the_baker_working() {
        let (mut baker, mut ed) = scene();
        let models = baker.file.models.len();
        let voxels = baker.grid.voxel_count;
        let add = |baker: &mut SceneBaker, ed: &mut Editor| {
            let snap = ed.snapshot(&baker.file);
            crate::objects::add_model(&mut baker.file, &[], [4, 4, 4], [0, 0, 300], 0).unwrap();
            ed.commit_graph(snap, &baker.file);
            if baker.reposition().is_none() {
                *baker = SceneBaker::new(baker.file.clone(), 0).unwrap();
            }
        };
        add(&mut baker, &mut ed);
        ed.set_cells(&mut baker, models, &[([1, 1, 1], 9), ([2, 2, 2], 9)]);
        add(&mut baker, &mut ed);
        ed.set_cells(&mut baker, models + 1, &[([0, 0, 0], 9)]);
        let built = baker.grid.voxel_count;
        let Undone::Multi(parts) = ed.jump(&mut baker, 0) else { panic!() };
        assert!(parts.iter().any(|p| matches!(p, Undone::Graph)));
        assert_eq!(baker.file.models.len(), models);
        assert_eq!(SceneBaker::new(baker.file.clone(), 0).unwrap().grid.voxel_count, voxels);
        ed.model_replaced = false;
        ed.jump(&mut baker, 4);
        assert_eq!(baker.file.models.len(), models + 2);
        assert_eq!(baker.file.models[models].voxels.len(), 2);
        assert_eq!(SceneBaker::new(baker.file.clone(), 0).unwrap().grid.voxel_count, built);
    }

    /// Settings steps put each key back, including keys that weren't set before.
    #[test]
    fn settings_steps_undo_and_redo() {
        let (mut baker, mut ed) = scene();
        let before: SettingValues = vec![("cam.yaw".into(), Some(serde_json::json!(10))), ("anim.end".into(), None)];
        let after: SettingValues = vec![("cam.yaw".into(), Some(serde_json::json!(12))), ("anim.end".into(), Some(serde_json::json!(40)))];
        ed.push_settings(before.clone(), before.clone());
        assert_eq!(ed.undo_len(), 0, "no step when nothing changed");
        ed.push_settings(before.clone(), after.clone());
        assert!(matches!(ed.undo(&mut baker), Undone::Settings(v) if v == before));
        assert!(matches!(ed.redo(&mut baker), Undone::Settings(v) if v == after));
    }

    /// A selection step is named after what is selected afterwards.
    #[test]
    fn selection_labels() {
        let (baker, mut ed) = scene();
        let file = &baker.file;
        let objs = crate::objects::children_at(file, &[]);
        let st = |focus: Vec<i32>, sel: &[i32], editing: Option<i32>, voxels: &[[i32; 3]]| SelectionState { focus, selected: sel.first().copied(), also: sel.iter().skip(1).copied().collect(), editing, voxels: voxels.iter().copied().collect() };
        let none = st(vec![], &[], None, &[]);
        let one = st(vec![], &[objs[0]], None, &[]);
        let name = crate::edit::name_of(file, objs[0]);
        assert_eq!(selection_label(&none, &one, Some(file)), format!("Select {name}"));
        assert_eq!(selection_label(&none, &one, None), format!("Select object {}", objs[0]));
        assert_eq!(selection_label(&one, &st(vec![], &[objs[0], objs[1]], None, &[]), Some(file)), "Select 2 objects");
        assert_eq!(selection_label(&one, &none, Some(file)), "Deselect");
        // Voxels of the model being edited.
        let editing = st(vec![], &[objs[0]], Some(objs[0]), &[]);
        let three = st(vec![], &[objs[0]], Some(objs[0]), &[[0, 0, 0], [1, 0, 0], [2, 0, 0]]);
        assert_eq!(selection_label(&editing, &three, Some(file)), "Select 3 voxels");
        assert_eq!(selection_label(&editing, &st(vec![], &[objs[0]], Some(objs[0]), &[[0, 0, 0]]), Some(file)), "Select 1 voxel");
        assert_eq!(selection_label(&three, &editing, Some(file)), "Deselect voxels");
        // Into and out of a group (named "group" when it has no name).
        let g = objs[1];
        let gname = crate::edit::name_of(file, g);
        assert_eq!(selection_label(&st(vec![], &[g], None, &[]), &st(vec![g], &[], None, &[]), Some(file)), format!("Open group {gname}"));
        assert_eq!(selection_label(&st(vec![g], &[], None, &[]), &st(vec![], &[g], None, &[]), Some(file)), format!("Leave {gname}"));
        // Selecting inside a group from outside it names the selection.
        assert_eq!(selection_label(&none, &st(vec![g], &[objs[0]], None, &[]), Some(file)), format!("Select {name}"));
        // Recorded steps carry these names; starting to edit a model isn't a step.
        ed.record_selection_in(Some(file));
        ed.select_only(Some(objs[0]));
        assert!(ed.record_selection_in(Some(file)));
        ed.enter(&baker, objs[0]);
        assert!(!ed.record_selection_in(Some(file)), "editing a model is not a step");
        ed.selection.insert([0, 0, 0]);
        assert!(ed.record_selection_in(Some(file)));
        ed.exit();
        assert!(ed.record_selection_in(Some(file)), "Esc drops the voxel selection first");
        ed.exit();
        assert!(!ed.record_selection_in(Some(file)), "leaving the model is not a step");
        ed.select_only(None);
        ed.record_selection_in(Some(file));
        assert_eq!(labels(&ed), [format!("Select {name}"), "Select 1 voxel".into(), "Deselect voxels".into(), "Deselect".into()]);
        assert!(ed.history_steps().all(|m| m.selection));
    }

    #[test]
    fn layer_labels() {
        let named = |n: &str| -> LayerState { (vec![(0, [("_name".to_string(), n.to_string())].into_iter().collect())], vec![]) };
        assert_eq!(layers_label(&named("a"), &named("b")), "Rename layer 0");
        assert_eq!(layers_label(&(vec![], vec![]), &(vec![], vec![5])), "Hide layer 5");
        assert_eq!(layers_label(&(vec![], vec![]), &(vec![(4, Default::default())], vec![])), "Add layer");
    }
}
