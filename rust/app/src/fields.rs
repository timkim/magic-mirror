//! Text and number fields and the Esc key.
//!
//! egui lets go of a field's keyboard focus when Esc is pressed, at the very start of the frame,
//! before any of the app's code runs. So on that frame nothing looks focused, and the app's own
//! Esc (deselect, leave the model, let go of a light, close the Output panel) would act as well
//! as the field's. `end_frame` notes, as each frame ends, whether a widget had focus; on the next
//! frame `field_took_esc` tells an Esc that left a field from an Esc meant for the app.
//!
//! Esc in a field cancels that field's edit and nothing else: number fields that set their value
//! when let go (`update_while_editing(false)`) go back to what they were (egui does that), and
//! the Selection panel's Name field keeps the old name (`text_edit`).

use eframe::egui;

const FOCUS_AT_END: &str = "fields-focus-at-end-of-frame";

fn id() -> egui::Id {
    egui::Id::unique(FOCUS_AT_END)
}

/// Call once at the end of every frame: remembers whether a widget had keyboard focus.
pub fn end_frame(ctx: &egui::Context) {
    let focused = ctx.memory(|m| m.focused().is_some());
    ctx.data_mut(|d| d.insert_temp(id(), focused));
}

/// Is this Esc a field's (cancel the edit) rather than the app's? It is when a widget has focus
/// now, or had it as the last frame ended (egui has just taken it away because of this Esc).
pub fn esc_is_for_field(esc: bool, focused_now: bool, focused_at_end_of_last_frame: bool) -> bool {
    esc && (focused_now || focused_at_end_of_last_frame)
}

fn esc(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Esc was pressed this frame to leave a text or number field.
pub fn field_took_esc(ctx: &egui::Context) -> bool {
    let now = ctx.memory(|m| m.focused().is_some());
    let before = ctx.data(|d| d.get_temp::<bool>(id())).unwrap_or(false);
    esc_is_for_field(esc(ctx), now, before)
}

/// Esc was pressed this frame and is the app's to act on (no field took it).
pub fn app_esc(ctx: &egui::Context) -> bool {
    esc(ctx) && !field_took_esc(ctx)
}

/// The keyboard belongs to a field this frame: one has focus, or Esc has just left one. The
/// app's single-key shortcuts stay quiet.
pub fn typing(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused().is_some()) || field_took_esc(ctx)
}

/// What a text field that sets its value when you leave it should do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Not being edited.
    Idle,
    /// Being typed in: keep the text, set nothing yet.
    Typing,
    /// Left with Enter or a click elsewhere: set the typed text.
    Commit,
    /// Left with Esc: drop the typed text, keep what was there.
    Cancel,
}

/// `has_focus`: the field has keyboard focus now; `was_typing`: it was being typed in last frame;
/// `esc`: Esc was pressed this frame.
pub fn text_edit(has_focus: bool, was_typing: bool, esc: bool) -> Edit {
    match (has_focus, was_typing) {
        (true, _) => Edit::Typing,
        (false, false) => Edit::Idle,
        (false, true) if esc => Edit::Cancel,
        (false, true) => Edit::Commit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_belongs_to_a_field_only_when_one_had_focus() {
        // Esc with nothing focused, now or before: the app's (deselect, leave the model).
        assert!(!esc_is_for_field(true, false, false));
        // egui already took the focus away for this Esc: still the field's.
        assert!(esc_is_for_field(true, false, true));
        assert!(esc_is_for_field(true, true, false));
        // No Esc: nothing to decide.
        assert!(!esc_is_for_field(false, true, true));
    }

    #[test]
    fn enter_or_click_away_commits_and_esc_cancels() {
        assert_eq!(text_edit(true, false, false), Edit::Typing);
        assert_eq!(text_edit(true, true, false), Edit::Typing);
        // Enter and a click elsewhere both just take the focus away.
        assert_eq!(text_edit(false, true, false), Edit::Commit);
        assert_eq!(text_edit(false, true, true), Edit::Cancel);
        // Esc in some other place, with this field not in use: nothing.
        assert_eq!(text_edit(false, false, true), Edit::Idle);
        assert_eq!(text_edit(false, false, false), Edit::Idle);
    }

    fn key(k: egui::Key) -> egui::Event {
        egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    fn input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, ..Default::default() }
    }

    /// What the app saw in one frame: whether its own keys stood down, whether its Esc fired.
    #[derive(Debug, PartialEq)]
    struct Seen {
        typing: bool,
        app_esc: bool,
    }

    /// One frame as the app runs it: its keys first (as app.rs keys() does), then a panel
    /// with a name field and a number field, then `end_frame`.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, name: &mut String, value: &mut i32, focus: Option<egui::Id>) -> (Seen, egui::Response, egui::Id) {
        let mut seen = None;
        let mut resp = None;
        let mut size = None;
        let mut out = ctx.run_ui(input(events), |ui| {
            let ctx = ui.ctx().clone();
            seen = Some(Seen { typing: typing(&ctx), app_esc: app_esc(&ctx) });
            let r = ui.add(egui::TextEdit::singleline(name).id(egui::Id::unique("name")));
            size = Some(ui.add(egui::DragValue::new(value).range(1..=256).update_while_editing(false)).id);
            if let Some(f) = focus {
                ui.memory_mut(|m| m.request_focus(f));
            }
            resp = Some(r);
            end_frame(&ctx);
        });
        out.textures_delta.clear();
        (seen.unwrap(), resp.unwrap(), size.unwrap())
    }

    #[test]
    fn esc_in_a_focused_field_does_not_reach_the_app() {
        let ctx = egui::Context::default();
        let (mut name, mut v) = ("cube".to_string(), 32);
        let field = egui::Id::unique("name");
        frame(&ctx, vec![], &mut name, &mut v, Some(field));
        let (seen, r, _) = frame(&ctx, vec![egui::Event::Text("zzz".into())], &mut name, &mut v, None);
        assert!(r.has_focus());
        assert_eq!(seen, Seen { typing: true, app_esc: false });
        // Esc: egui lets go of the field before the app's keys run, yet the app stays out of it.
        let (seen, r, _) = frame(&ctx, vec![key(egui::Key::Escape)], &mut name, &mut v, None);
        assert!(!r.has_focus());
        assert_eq!(seen, Seen { typing: true, app_esc: false });
        // The next Esc, with no field in use, is the app's again.
        let (seen, _, _) = frame(&ctx, vec![key(egui::Key::Escape)], &mut name, &mut v, None);
        assert_eq!(seen, Seen { typing: false, app_esc: true });
    }

    #[test]
    fn esc_with_nothing_focused_is_the_apps() {
        let ctx = egui::Context::default();
        let (mut name, mut v) = ("cube".to_string(), 32);
        frame(&ctx, vec![], &mut name, &mut v, None);
        let (seen, _, _) = frame(&ctx, vec![key(egui::Key::Escape)], &mut name, &mut v, None);
        assert_eq!(seen, Seen { typing: false, app_esc: true });
    }

    /// The Selection panel's Name field, as selection.rs runs it: typed text is kept between
    /// frames and set (or dropped) when the field is left.
    #[test]
    fn the_name_field_keeps_its_old_name_on_esc_and_sets_it_on_enter() {
        for (leave, want) in [(egui::Key::Escape, "cube"), (egui::Key::Enter, "zzz")] {
            let ctx = egui::Context::default();
            let field = egui::Id::unique("name");
            let mut stored = "cube".to_string();
            let mut pending: Option<String> = None;
            let mut v = 32;
            let mut run = |events: Vec<egui::Event>, focus: Option<egui::Id>, stored: &mut String| {
                let was_typing = pending.is_some();
                let mut text = pending.take().unwrap_or_else(|| stored.clone());
                let (_, r, _) = frame(&ctx, events, &mut text, &mut v, focus);
                match text_edit(r.has_focus(), was_typing, ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
                    Edit::Typing => pending = Some(text),
                    Edit::Commit => *stored = text,
                    Edit::Cancel | Edit::Idle => {}
                }
            };
            run(vec![], Some(field), &mut stored);
            run(vec![], None, &mut stored);
            run(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }], None, &mut stored);
            run(vec![egui::Event::Text("zzz".into())], None, &mut stored);
            assert_eq!(stored, "cube", "nothing set while typing");
            run(vec![key(leave)], None, &mut stored);
            assert_eq!(stored, want, "{leave:?}");
        }
    }

    /// A number field that sets its value when let go (Position, Resize, New model size, brush
    /// size) goes back to its old value on Esc.
    #[test]
    fn esc_in_a_number_field_keeps_the_old_value() {
        let ctx = egui::Context::default();
        let (mut name, mut v) = ("cube".to_string(), 32);
        // Focus the number field the way a click does.
        let (_, _, size) = frame(&ctx, vec![], &mut name, &mut v, None);
        frame(&ctx, vec![], &mut name, &mut v, Some(size));
        frame(&ctx, vec![], &mut name, &mut v, None);
        frame(&ctx, vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }, egui::Event::Text("64".into())], &mut name, &mut v, None);
        assert_eq!(v, 32, "not set while typing");
        let (seen, _, _) = frame(&ctx, vec![key(egui::Key::Escape)], &mut name, &mut v, None);
        assert_eq!(v, 32);
        assert!(!seen.app_esc);
        // Typed again and Enter: set.
        frame(&ctx, vec![], &mut name, &mut v, Some(size));
        frame(&ctx, vec![], &mut name, &mut v, None);
        frame(&ctx, vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }, egui::Event::Text("64".into())], &mut name, &mut v, None);
        frame(&ctx, vec![key(egui::Key::Enter)], &mut name, &mut v, None);
        assert_eq!(v, 64);
    }
}
