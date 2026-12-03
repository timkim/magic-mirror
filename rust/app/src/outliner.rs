//! The scene tree: groups and models by name. Click selects; double-click opens a group or
//! starts editing a model, like double-clicking it in the Model view.

use crate::theme;
use eframe::egui;
use magic_prism::vox::{Node, VoxFile};

pub struct Item {
    /// The transform node (what MagicaVoxel names and moves).
    pub id: i32,
    pub name: String,
    pub children: Vec<Item>,
    pub hidden: bool,
}

pub fn build(file: &VoxFile) -> Vec<Item> {
    fn under(file: &VoxFile, id: i32, depth: u32) -> Vec<Item> {
        match file.nodes.get(&id) {
            Some(Node::Group { children, .. }) if depth < 256 => children.iter().filter_map(|&c| item(file, c, depth + 1)).collect(),
            _ => vec![],
        }
    }
    fn item(file: &VoxFile, id: i32, depth: u32) -> Option<Item> {
        let Some(Node::Transform { attrs, child, layer, .. }) = file.nodes.get(&id) else { return None };
        let children = under(file, *child, depth + 1);
        let fallback = match file.nodes.get(child) {
            Some(Node::Group { .. }) => "group".to_string(),
            Some(Node::Shape { models, .. }) => format!("model {}", models.first().map(|m| m.0).unwrap_or(0)),
            _ => "node".into(),
        };
        Some(Item {
            id,
            name: attrs.get("_name").filter(|n| !n.is_empty()).cloned().unwrap_or(fallback),
            children,
            hidden: attrs.get("_hidden").map(|v| v == "1").unwrap_or(false) || file.hidden_layers.contains(layer),
        })
    }
    if file.nodes.is_empty() {
        return (0..file.models.len()).map(|i| Item { id: -1 - i as i32, name: format!("model {i}"), children: vec![], hidden: false }).collect();
    }
    match file.nodes.get(&0) {
        Some(Node::Transform { child, .. }) => under(file, *child, 0),
        _ => vec![],
    }
}

pub fn count(items: &[Item]) -> usize {
    items.iter().map(|i| 1 + count(&i.children)).sum()
}

pub enum Action {
    /// Select the node at the end of the path (the rest are its parent groups).
    Select(Vec<i32>),
    /// Open the group, or start editing the model.
    Enter(Vec<i32>),
    /// A command from the item's right-click menu (the item is selected first).
    Command(Vec<i32>, Command),
    /// The row's eye was clicked: hide the object, or show it again.
    ToggleHidden(Vec<i32>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
}

pub fn show(ui: &mut egui::Ui, items: &[Item], selected: &[i32], path: &mut Vec<i32>, out: &mut Option<Action>) {
    for it in items {
        path.push(it.id);
        let text = if it.hidden { egui::RichText::new(&it.name).color(theme::DIM).italics() } else { egui::RichText::new(&it.name) };
        let text = if selected.contains(&it.id) { text.color(theme::LIVE) } else { text };
        let response = if it.children.is_empty() {
            ui.selectable_label(selected.contains(&it.id), text)
        } else {
            let id = ui.make_persistent_id(("outline", it.id));
            let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
            let (_, header, _) = state
                .show_header(ui, |ui| ui.selectable_label(selected.contains(&it.id), text))
                .body(|ui| show(ui, &it.children, selected, path, out));
            header.inner
        };
        if response.double_clicked() {
            *out = Some(Action::Enter(path.clone()));
        } else if response.clicked() {
            *out = Some(Action::Select(path.clone()));
        }
        // The eye, at the row's right edge: always there on a hidden row (so hidden things can be
        // found and shown again), and under the pointer on the others. Rows it isn't on cost
        // nothing extra.
        let right = ui.max_rect().right();
        let eye = egui::Rect::from_min_max(egui::pos2(right - 28.0, response.rect.top()), egui::pos2(right - 6.0, response.rect.bottom()));
        let row = egui::Rect::from_min_max(response.rect.left_top(), eye.max);
        if ui.is_rect_visible(eye) && (it.hidden || ui.rect_contains_pointer(row)) {
            let r = ui.interact(eye, ui.make_persistent_id(("outline-eye", it.id)), egui::Sense::click()).on_hover_text(if it.hidden { "Hidden: click to show" } else { "Click to hide" });
            let colour = if r.hovered() { theme::INK } else { theme::DIM };
            ui.painter().text(eye.center(), egui::Align2::CENTER_CENTER, if it.hidden { crate::icons::EYE_SLASH } else { crate::icons::EYE }, egui::FontId::proportional(14.0), colour);
            if r.clicked() {
                *out = Some(Action::ToggleHidden(path.clone()));
            }
        }
        response.context_menu(|ui| {
            for (c, label, key) in [(Command::Cut, "Cut", "Ctrl+X"), (Command::Copy, "Copy", "Ctrl+C"), (Command::Paste, "Paste", "Ctrl+V"), (Command::Duplicate, "Duplicate", "Ctrl+D"), (Command::Delete, "Delete", "Del")] {
                if ui.add(egui::Button::new(label).shortcut_text(key)).clicked() {
                    *out = Some(Action::Command(path.clone(), c));
                    ui.close();
                }
            }
        });
        path.pop();
    }
}
