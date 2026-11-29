//! The scene tree: groups and models by name. Click selects (the Model view dims everything
//! else), double-click frames it.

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
    Select(i32),
    Frame(i32),
}

pub fn show(ui: &mut egui::Ui, items: &[Item], selected: Option<i32>, out: &mut Option<Action>) {
    for it in items {
        let text = if it.hidden { egui::RichText::new(&it.name).color(theme::DIM).italics() } else { egui::RichText::new(&it.name) };
        let text = if selected == Some(it.id) { text.color(theme::LIVE) } else { text };
        let response = if it.children.is_empty() {
            ui.selectable_label(selected == Some(it.id), text)
        } else {
            let id = ui.make_persistent_id(("outline", it.id));
            let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
            let (_, header, _) = state
                .show_header(ui, |ui| ui.selectable_label(selected == Some(it.id), text))
                .body(|ui| show(ui, &it.children, selected, out));
            header.inner
        };
        if response.double_clicked() {
            *out = Some(Action::Frame(it.id));
        } else if response.clicked() {
            *out = Some(Action::Select(it.id));
        }
    }
}
