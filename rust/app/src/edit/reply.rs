//! "Undo this reply": what one reply of the assistant changed, found again in the undo history.
//!
//! A reply's tool calls stay separate undo steps (Ctrl+Z still takes them back one at a time).
//! When the reply ends, its last step is marked with the reply's id and the undo depth the reply
//! started at (`tag_reply`). The reply can be undone as a whole while that mark is the newest
//! step, not counting selection changes made since (`reply_marks`): `group_reply` then joins
//! everything from the reply's start into one step, which the app undoes; Redo brings it all back
//! and the reply can be undone again. Steps made after the reply bury the mark (they would be
//! undone too), and a mark that was undone and then replaced by other edits is gone for good.

use super::{Editor, Step, Undone};
use magic_prism::scene::SceneBaker;

/// Setting keys with their values (None = not set), for `Step::Settings`.
pub type SettingValues = Vec<(String, Option<serde_json::Value>)>;

/// Where the marked replies are in the history right now.
#[derive(Default, Debug, PartialEq)]
pub struct ReplyMarks {
    /// The reply whose changes are the newest in the history: it can be undone as a whole.
    pub ready: Option<u64>,
    /// Replies with other changes on top of them.
    pub buried: Vec<u64>,
    /// Replies that were undone (Redo brings them back).
    pub undone: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplyState {
    /// Can be undone as a whole now.
    Ready,
    /// Later changes are on top of it.
    Buried,
    /// It was undone; Redo brings it back.
    Undone,
    /// No longer in the history (another scene, or undone and then replaced by other edits).
    Gone,
}

impl ReplyMarks {
    pub fn state(&self, id: u64) -> ReplyState {
        if self.ready == Some(id) {
            ReplyState::Ready
        } else if self.buried.contains(&id) {
            ReplyState::Buried
        } else if self.undone.contains(&id) {
            ReplyState::Undone
        } else {
            ReplyState::Gone
        }
    }
}

/// Whether undoing or redoing a step changed the objects (so the baker has to place them again).
fn moved_objects(r: &Undone) -> bool {
    match r {
        Undone::Graph | Undone::Layers => true,
        Undone::Multi(all) => all.iter().any(moved_objects),
        _ => false,
    }
}

/// What is left for the app to show once the grid is rebuilt as a whole: everything but the
/// grid regions and object changes.
fn without_grid(r: Undone, out: &mut Vec<Undone>) {
    match r {
        Undone::Nothing | Undone::Voxels(_) | Undone::Graph => {}
        Undone::Multi(all) => all.into_iter().for_each(|r| without_grid(r, out)),
        other => out.push(other),
    }
}

impl Editor {
    /// Undo or redo a reply's steps. A reply mixes object changes with voxel edits (it adds a
    /// model, then draws in it), and a voxel edit needs the objects placed as they were when it
    /// was made, so the baker places them again after every object change on the way. The grid
    /// regions the steps report are then no use to the app (the grid may have been rebuilt):
    /// it gets one object change that rebuilds the lot (`model_replaced`), then the rest.
    pub(super) fn step_reply(&mut self, baker: &mut SceneBaker, steps: &[Step], forward: bool) -> Undone {
        // The mark on a reply's last step: just that step.
        if let [one] = steps {
            return self.step(baker, one, forward);
        }
        let order: Vec<&Step> = if forward { steps.iter().collect() } else { steps.iter().rev().collect() };
        let mut done = vec![];
        let mut moved = false;
        for st in order {
            let r = self.step(baker, st, forward);
            if moved_objects(&r) {
                moved = true;
                if self.model_replaced || baker.reposition().is_none() {
                    if let Ok(b) = SceneBaker::new(baker.file.clone(), baker.time) {
                        *baker = b;
                    }
                }
            }
            done.push(r);
        }
        if !moved {
            return Undone::Multi(done);
        }
        // The rebuild first: the palette and the rest are then shown on the new grid.
        let mut out = vec![Undone::Graph];
        done.into_iter().for_each(|r| without_grid(r, &mut out));
        self.model_replaced = true;
        Undone::Multi(out)
    }

    /// Record a change of settings as an undo step (no step when nothing changed).
    pub fn push_settings(&mut self, before: SettingValues, after: SettingValues) {
        if before != after {
            self.undo.push(Step::Settings(Box::new((before, after))));
            self.redo.clear();
        }
    }

    /// A reply that started when the undo list was `from` long has ended: mark what it changed.
    /// False (and no mark) when it changed nothing; selection changes alone don't count.
    pub fn tag_reply(&mut self, from: usize, id: u64) -> bool {
        if from >= self.undo.len() || self.undo[from..].iter().all(|s| matches!(s, Step::Selection(_))) {
            return false;
        }
        let last = self.undo.pop().unwrap();
        self.undo.push(Step::Reply { id, from, steps: vec![last] });
        true
    }

    /// The newest step that isn't a selection change.
    fn newest_change(&self) -> Option<usize> {
        self.undo.iter().rposition(|s| !matches!(s, Step::Selection(_)))
    }

    /// Where the marked replies are now. One pass over the history's steps (not their contents).
    pub fn reply_marks(&self) -> ReplyMarks {
        let mut m = ReplyMarks::default();
        let newest = self.newest_change();
        for (i, s) in self.undo.iter().enumerate() {
            if let Step::Reply { id, .. } = s {
                if Some(i) == newest {
                    m.ready = Some(*id);
                } else {
                    m.buried.push(*id);
                }
            }
        }
        for s in &self.redo {
            if let Step::Reply { id, .. } = s {
                m.undone.push(*id);
            }
        }
        m
    }

    /// Make everything reply `id` changed (and any selection changes since) the one newest undo
    /// step, ready for a single undo. False when the reply can't be undone as a whole now.
    pub fn group_reply(&mut self, id: u64) -> bool {
        if self.active.is_some() {
            return false;
        }
        let Some(at) = self.newest_change() else { return false };
        let from = match &self.undo[at] {
            Step::Reply { id: i, from, .. } if *i == id => (*from).min(at),
            _ => return false,
        };
        // Already one step with nothing after it (the reply made one change, or was undone as a
        // whole before and redone).
        if from == at && at + 1 == self.undo.len() {
            return true;
        }
        let steps: Vec<Step> = self.undo.drain(from..).collect();
        self.undo.push(Step::Reply { id, from, steps });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::SelectionState;

    fn scene() -> (SceneBaker, Editor, usize) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        (baker, Editor::new(), 0)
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
        ed.undo.push(Step::Selection(Box::new((SelectionState::default(), SelectionState::default()))));
        ed.redo.clear();
    }

    /// A reply's steps stay separate until it is undone as a whole; then one undo takes them all
    /// back, one redo brings them all back, and it can be undone again.
    #[test]
    fn a_reply_undoes_and_redoes_as_one_step() {
        let (mut baker, mut ed, _) = scene();
        let start = colour(&baker);
        paint(&mut baker, &mut ed, 201); // the user's own edit, before the reply
        let from = ed.undo_len();
        for c in [202, 203, 204] {
            paint(&mut baker, &mut ed, c);
        }
        ed.push_camera_keys("[]".into(), "[{\"frame\":0}]".into());
        assert!(ed.tag_reply(from, 7));
        assert_eq!(ed.undo_len(), from + 4, "marking a reply doesn't join its steps");
        assert_eq!(ed.reply_marks(), ReplyMarks { ready: Some(7), ..Default::default() });

        assert!(ed.group_reply(7));
        assert_eq!(ed.undo_len(), from + 1);
        let Undone::Multi(parts) = ed.undo(&mut baker) else { panic!("a reply undoes as a Multi") };
        // Newest first: the camera keys, then the three voxel edits.
        assert_eq!(parts.len(), 4);
        assert!(matches!(&parts[0], Undone::CameraKeys(t) if t == "[]"));
        assert!(parts[1..].iter().all(|p| matches!(p, Undone::Voxels(_))), "no object changed, so the grid regions are passed on");
        assert_eq!(colour(&baker), 201, "back to the user's own edit, which stays");
        assert_eq!(ed.undo_len(), from);
        assert_eq!(ed.reply_marks().state(7), ReplyState::Undone);

        assert!(matches!(ed.redo(&mut baker), Undone::Multi(_)));
        assert_eq!(colour(&baker), 204);
        assert_eq!(ed.reply_marks().state(7), ReplyState::Ready);
        assert!(ed.group_reply(7), "nothing to join the second time");
        assert_eq!(ed.undo_len(), from + 1);
        ed.undo(&mut baker);
        ed.undo(&mut baker);
        assert_eq!(colour(&baker), start);
    }

    /// A reply that adds a model and draws in it: undone as a whole, the voxel edits are taken
    /// back with the objects placed as they were for each (this used to read a removed model),
    /// and the app is told to rebuild the grid rather than given regions of a grid that's gone.
    #[test]
    fn a_reply_mixing_objects_and_voxels_keeps_the_baker_working() {
        let (mut baker, mut ed, _) = scene();
        let models = baker.file.models.len();
        let voxels = baker.grid.voxel_count;
        let add = |baker: &mut SceneBaker, ed: &mut Editor| {
            let snap = ed.snapshot(&baker.file);
            let n = crate::objects::add_model(&mut baker.file, &[], [4, 4, 4], [0, 0, 300], 0).unwrap();
            ed.commit_graph(snap, &baker.file);
            // Far above the scene: the grid has to grow, as the app's regrid does.
            if baker.reposition().is_none() {
                *baker = SceneBaker::new(baker.file.clone(), 0).unwrap();
            }
            n
        };
        add(&mut baker, &mut ed);
        ed.set_cells(&mut baker, models, &[([1, 1, 1], 9), ([2, 2, 2], 9)]);
        add(&mut baker, &mut ed);
        ed.set_cells(&mut baker, models + 1, &[([0, 0, 0], 9)]);
        ed.set_cells(&mut baker, 0, &[([0, 0, 0], 210)]);
        assert_eq!(baker.grid.voxel_count, voxels + 3 + if colour(&baker) == 210 { 0 } else { 1 });
        let built = baker.grid.voxel_count;
        assert!(ed.tag_reply(0, 1) && ed.group_reply(1));

        let Undone::Multi(parts) = ed.undo(&mut baker) else { panic!() };
        assert!(matches!(parts.as_slice(), [Undone::Graph]), "one object change for the app, no grid regions");
        assert!(ed.model_replaced, "which rebuilds the grid");
        assert_eq!(baker.file.models.len(), models);
        let rebuilt = SceneBaker::new(baker.file.clone(), 0).unwrap();
        assert_eq!(rebuilt.grid.voxel_count, voxels);

        ed.model_replaced = false;
        assert!(matches!(ed.redo(&mut baker), Undone::Multi(_)));
        assert!(ed.model_replaced);
        assert_eq!(baker.file.models.len(), models + 2);
        assert_eq!(baker.file.models[models].voxels.len(), 2);
        assert_eq!(SceneBaker::new(baker.file.clone(), 0).unwrap().grid.voxel_count, built);
    }

    /// Without "Undo this reply", Ctrl+Z still takes a reply's tool calls back one at a time.
    #[test]
    fn a_marked_reply_still_undoes_step_by_step() {
        let (mut baker, mut ed, _) = scene();
        paint(&mut baker, &mut ed, 202);
        paint(&mut baker, &mut ed, 203);
        assert!(ed.tag_reply(0, 1));
        assert!(matches!(ed.undo(&mut baker), Undone::Voxels(_)), "the marked step undoes as what it is");
        assert_eq!(colour(&baker), 202);
        assert_eq!(ed.reply_marks().state(1), ReplyState::Undone);
        // Redo puts the mark back where it was.
        ed.redo(&mut baker);
        assert_eq!(ed.reply_marks().state(1), ReplyState::Ready);
    }

    /// Edits of the user's own after a reply bury it: undoing the reply would undo them too.
    /// Undoing them makes the reply ready again; selection changes never bury it.
    #[test]
    fn later_edits_bury_a_reply_and_selection_changes_dont() {
        let (mut baker, mut ed, _) = scene();
        paint(&mut baker, &mut ed, 202);
        paint(&mut baker, &mut ed, 203);
        assert!(ed.tag_reply(0, 1));
        select(&mut ed);
        select(&mut ed);
        assert_eq!(ed.reply_marks().state(1), ReplyState::Ready);
        paint(&mut baker, &mut ed, 204);
        assert_eq!(ed.reply_marks(), ReplyMarks { buried: vec![1], ..Default::default() });
        assert!(!ed.group_reply(1));
        assert_eq!(ed.undo_len(), 5, "a refused undo changes nothing");
        ed.undo(&mut baker);
        assert_eq!(ed.reply_marks().state(1), ReplyState::Ready);
        // The selection changes made since go with the reply.
        assert!(ed.group_reply(1));
        assert_eq!(ed.undo_len(), 1);
        ed.undo(&mut baker);
        assert_eq!(ed.undo_len(), 0);
        assert!(ed.can_redo());
    }

    /// The case a plain depth check gets wrong: the user undoes the reply's last step and makes
    /// an edit of their own. The history is as long as when the reply ended, but its newest step
    /// isn't the reply's, so the reply is no longer offered.
    #[test]
    fn a_reply_partly_replaced_by_the_users_edits_is_gone() {
        let (mut baker, mut ed, _) = scene();
        paint(&mut baker, &mut ed, 202);
        paint(&mut baker, &mut ed, 203);
        assert!(ed.tag_reply(0, 1));
        ed.undo(&mut baker);
        paint(&mut baker, &mut ed, 210);
        assert_eq!(ed.undo_len(), 2);
        assert_eq!(ed.reply_marks(), ReplyMarks::default());
        assert_eq!(ed.reply_marks().state(1), ReplyState::Gone);
        assert!(!ed.group_reply(1));
        assert_eq!(colour(&baker), 210);
    }

    /// Replies stack: the newest is ready, the ones under it are buried until it is undone.
    #[test]
    fn replies_undo_newest_first() {
        let (mut baker, mut ed, _) = scene();
        paint(&mut baker, &mut ed, 202);
        assert!(ed.tag_reply(0, 1));
        let from = ed.undo_len();
        paint(&mut baker, &mut ed, 203);
        paint(&mut baker, &mut ed, 204);
        assert!(ed.tag_reply(from, 2));
        assert_eq!(ed.reply_marks(), ReplyMarks { ready: Some(2), buried: vec![1], undone: vec![] });
        assert!(!ed.group_reply(1));
        assert!(ed.group_reply(2));
        ed.undo(&mut baker);
        assert_eq!(colour(&baker), 202);
        assert_eq!(ed.reply_marks(), ReplyMarks { ready: Some(1), buried: vec![], undone: vec![2] });
        assert!(ed.group_reply(1));
        ed.undo(&mut baker);
        assert_eq!(ed.reply_marks(), ReplyMarks { ready: None, buried: vec![], undone: vec![2, 1] });
    }

    /// A reply that changed nothing (or only had the user select things meanwhile) isn't marked.
    #[test]
    fn a_reply_that_changed_nothing_has_no_mark() {
        let (mut baker, mut ed, _) = scene();
        paint(&mut baker, &mut ed, 202);
        assert!(!ed.tag_reply(1, 1));
        select(&mut ed);
        assert!(!ed.tag_reply(1, 1));
        // The assistant undid below where it started and made nothing new.
        assert!(!ed.tag_reply(5, 1));
        assert_eq!(ed.reply_marks(), ReplyMarks::default());
        assert_eq!(ed.undo_len(), 2);
    }

    /// Settings steps put each key back, including keys that weren't set before.
    #[test]
    fn settings_steps_undo_and_redo() {
        let (mut baker, mut ed, _) = scene();
        let before: SettingValues = vec![("cam.yaw".into(), Some(serde_json::json!(10))), ("anim.end".into(), None)];
        let after: SettingValues = vec![("cam.yaw".into(), Some(serde_json::json!(12))), ("anim.end".into(), Some(serde_json::json!(40)))];
        ed.push_settings(before.clone(), before.clone());
        assert_eq!(ed.undo_len(), 0, "no step when nothing changed");
        ed.push_settings(before.clone(), after.clone());
        assert!(matches!(ed.undo(&mut baker), Undone::Settings(v) if v == before));
        assert!(matches!(ed.redo(&mut baker), Undone::Settings(v) if v == after));
    }
}
