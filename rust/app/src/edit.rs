//! Editing like MagicaVoxel's world view: the scene opens at the top level, where a click selects
//! an object (a group or a model) and a double-click goes into it: groups open to show their
//! children, models start voxel editing. Esc (or the breadcrumb) goes back out.
//!
//! Voxel editing works in the model's own coordinates, so rotated and shared models edit
//! correctly: every placement of an edited model updates. Strokes are undoable.

use magic_prism::scene::{bounds, placements, to_local, transform_voxel, GridBox, Placed, SceneBaker};
use magic_prism::vox::{Model, Node, VoxFile};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Attach,
    Erase,
    Paint,
    /// Pick voxels for commands, copy and cut (Shift adds, Ctrl removes).
    Select,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Brush {
    /// One voxel (drag to keep going).
    Voxel,
    /// The connected same-colour region of the face under the cursor.
    Face,
    /// A box between where the drag started and where it is. In Select mode the box goes all
    /// the way through the model, like MagicaVoxel's.
    Box,
    /// Stamp the copied voxels (Ctrl+C, then Ctrl+V or "Use as pattern").
    Pattern,
}

/// Copied voxels, from a corner at 0.
#[derive(Clone, Default)]
pub struct Clip {
    pub cells: Vec<([i32; 3], u8)>,
}

impl Clip {
    pub fn size(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| self.cells.iter().map(|c| c.0[i]).max().map(|m| m + 1).unwrap_or(0))
    }

    fn from(cells: impl Iterator<Item = ([i32; 3], u8)>) -> Clip {
        let cells: Vec<_> = cells.collect();
        let lo = [0, 1, 2].map(|i| cells.iter().map(|c| c.0[i]).min().unwrap_or(0));
        Clip { cells: cells.into_iter().map(|(p, c)| ([p[0] - lo[0], p[1] - lo[1], p[2] - lo[2]], c)).collect() }
    }

    /// Turned in quarter turns about x, y and z, back to a corner at 0.
    pub fn rotated(&self, rot: [i32; 3]) -> Clip {
        let mut out = self.cells.clone();
        let turn = |out: &mut Vec<([i32; 3], u8)>, a: usize, b: usize| {
            for (p, _) in out.iter_mut() {
                let (pa, pb) = (p[a], p[b]);
                p[a] = -pb;
                p[b] = pa;
            }
        };
        for _ in 0..rot[0].rem_euclid(4) {
            turn(&mut out, 1, 2);
        }
        for _ in 0..rot[1].rem_euclid(4) {
            turn(&mut out, 2, 0);
        }
        for _ in 0..rot[2].rem_euclid(4) {
            turn(&mut out, 0, 1);
        }
        Clip::from(out.into_iter())
    }
}

/// The model being voxel-edited: its node and a dense index of its voxels.
pub struct Editing {
    /// The transform node of the model (what the outliner shows).
    pub node: i32,
    pub model: usize,
    pub size: [i32; 3],
    /// 1 + index into the model's voxel list for each cell (0 = empty), x fastest.
    index: Vec<u32>,
}

impl Editing {
    fn cell(&self, p: [i32; 3]) -> Option<usize> {
        if (0..3).any(|i| p[i] < 0 || p[i] >= self.size[i]) {
            return None;
        }
        Some(p[0] as usize + self.size[0] as usize * (p[1] as usize + self.size[1] as usize * p[2] as usize))
    }

    pub fn color_at(&self, file: &VoxFile, p: [i32; 3]) -> u8 {
        match self.cell(p).map(|c| self.index[c]) {
            Some(i) if i > 0 => file.models[self.model].voxels[i as usize - 1][3],
            _ => 0,
        }
    }

    /// Set one voxel (0 = empty); returns the old colour, or None outside the model.
    fn set(&mut self, file: &mut VoxFile, p: [i32; 3], c: u8) -> Option<u8> {
        let cell = self.cell(p)?;
        let voxels = &mut file.models[self.model].voxels;
        let i = self.index[cell];
        let old = if i > 0 { voxels[i as usize - 1][3] } else { 0 };
        if old == c {
            return Some(old);
        }
        if c == 0 {
            // Swap-remove, fixing the index of the voxel that moved.
            let k = i as usize - 1;
            voxels.swap_remove(k);
            self.index[cell] = 0;
            if k < voxels.len() {
                let v = voxels[k];
                let moved = self.cell([v[0] as i32, v[1] as i32, v[2] as i32]).unwrap();
                self.index[moved] = k as u32 + 1;
            }
        } else if i > 0 {
            voxels[i as usize - 1][3] = c;
        } else {
            voxels.push([p[0] as u8, p[1] as u8, p[2] as u8, c]);
            self.index[cell] = voxels.len() as u32;
        }
        Some(old)
    }
}

/// One undoable change: the first old and last new colour of every voxel it touched.
struct Stroke {
    model: usize,
    cells: HashMap<[i32; 3], (u8, u8)>,
}

/// MagicaVoxel's whole-model commands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    /// Fill every empty cell with the brush colour.
    Fill,
    /// Remove every voxel.
    Clear,
    /// Recolour every voxel with the brush colour.
    PaintAll,
    Flip(usize),
    /// Turn 90° around Z (square models only, so the size stays the same).
    RotateZ,
    /// Shift everything one cell along an axis, wrapping around.
    Loop(usize),
    /// Keep only the outer shell.
    Hollow,
}

/// What a pointer is over while editing: the voxel hit and the face's outward normal, in model
/// coordinates. `hit` can be just below the model's floor when pointing at the empty floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub hit: [i32; 3],
    pub normal: [i32; 3],
}

impl Target {
    pub fn above(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| self.hit[i] + self.normal[i])
    }
}

/// A change to the scene graph (objects moved, added, removed, hidden): the nodes before and
/// after, and any models it added.
struct GraphStep {
    before: HashMap<i32, Node>,
    after: HashMap<i32, Node>,
    models_before: usize,
    added: Vec<Model>,
    /// A model changed in place (resized): its index, before and after.
    model: Option<(usize, Model, Model)>,
}

/// A palette entry's colour and material, before and after.
struct PaletteStep {
    index: usize,
    before: ([u8; 4], Option<magic_prism::vox::Dict>),
    after: ([u8; 4], Option<magic_prism::vox::Dict>),
}

enum Step {
    Voxels(Stroke),
    Graph(GraphStep),
    Palette(PaletteStep),
}

/// Taken before a scene graph change; see `Editor::commit_graph`.
pub struct Snapshot {
    nodes: HashMap<i32, Node>,
    models: usize,
}

/// What undo or redo changed.
pub enum Undone {
    Nothing,
    Voxels(Vec<GridBox>),
    Graph,
    Palette,
}

struct Active {
    stroke: Stroke,
    start: Target,
    /// Cells added by this stroke, ignored when picking so an attach drag stays on its surface.
    added: HashSet<[i32; 3]>,
}

pub struct Editor {
    /// Voxels selected in the model being edited (model coordinates).
    pub selection: HashSet<[i32; 3]>,
    /// The Select tool's rectangle: drag a rectangle on screen to select everything inside it.
    pub select_rect: bool,
    /// The clipboard (Ctrl+C / Ctrl+X), also the pattern brush's stamp.
    pub clip: Option<Clip>,
    /// Pattern brush: quarter turns about x, y, z, and whether to use the brush colour.
    pub pattern_rot: [i32; 3],
    pub pattern_brush_colour: bool,
    /// Groups opened, outermost first (transform node ids).
    pub focus: Vec<i32>,
    pub selected: Option<i32>,
    /// More selected objects (Shift/Ctrl + click), besides `selected`, all inside the open group.
    pub also: Vec<i32>,
    pub editing: Option<Editing>,
    pub tool: Tool,
    pub brush: Brush,
    pub mirror: [bool; 3],
    pub color: u8,
    undo: Vec<Step>,
    redo: Vec<Step>,
    active: Option<Active>,
    /// Models changed since the last save.
    pub changed_models: HashSet<usize>,
    /// The scene graph changed since the last save.
    pub changed_graph: bool,
    /// Bumped on every edit, so views know to redraw.
    pub version: u64,
    pending_reenter: Option<i32>,
    palette_sealed: bool,
}

pub fn is_group(file: &VoxFile, node: i32) -> bool {
    matches!(file.nodes.get(&node), Some(Node::Transform { child, .. }) if matches!(file.nodes.get(child), Some(Node::Group { .. })))
}

pub fn name_of(file: &VoxFile, node: i32) -> String {
    match file.nodes.get(&node) {
        Some(Node::Transform { attrs, child, .. }) => attrs.get("_name").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| match file.nodes.get(child) {
            Some(Node::Group { .. }) => "group".into(),
            Some(Node::Shape { models, .. }) => format!("model {}", models.first().map(|m| m.0).unwrap_or(0)),
            _ => "node".into(),
        }),
        _ if node < 0 => format!("model {}", -1 - node),
        _ => "node".into(),
    }
}

/// Step through grid cells along a ray (Amanatides & Woo). `solid` says whether a cell stops it;
/// returns the cell and the face normal it was entered through.
pub fn march(origin: [f64; 3], dir: [f64; 3], lo: [i32; 3], hi: [i32; 3], mut solid: impl FnMut([i32; 3]) -> bool) -> Option<([i32; 3], [i32; 3])> {
    // Clip the ray to the box [lo, hi + 1).
    let (mut t0, mut t1) = (0.0f64, 1e9f64);
    for i in 0..3 {
        if dir[i].abs() < 1e-12 {
            if origin[i] < lo[i] as f64 || origin[i] >= (hi[i] + 1) as f64 {
                return None;
            }
        } else {
            let a = (lo[i] as f64 - origin[i]) / dir[i];
            let b = ((hi[i] + 1) as f64 - origin[i]) / dir[i];
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    if t0 > t1 {
        return None;
    }
    let t = t0 + 1e-6;
    let p = [0, 1, 2].map(|i| origin[i] + dir[i] * t);
    let mut cell = [0, 1, 2].map(|i| (p[i].floor() as i32).clamp(lo[i], hi[i]));
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let delta = dir.map(|d| if d.abs() < 1e-12 { 1e30 } else { 1.0 / d.abs() });
    let mut next = [0, 1, 2].map(|i| {
        if dir[i].abs() < 1e-12 {
            1e30
        } else {
            let edge = if dir[i] > 0.0 { cell[i] + 1 } else { cell[i] } as f64;
            (edge - origin[i]) / dir[i]
        }
    });
    // The normal of the face the ray entered the box through.
    let mut normal = [0; 3];
    let entry = (0..3).max_by(|&a, &b| {
        let ta = if dir[a].abs() < 1e-12 { -1e30 } else { ((if dir[a] > 0.0 { lo[a] } else { hi[a] + 1 }) as f64 - origin[a]) / dir[a] };
        let tb = if dir[b].abs() < 1e-12 { -1e30 } else { ((if dir[b] > 0.0 { lo[b] } else { hi[b] + 1 }) as f64 - origin[b]) / dir[b] };
        ta.partial_cmp(&tb).unwrap()
    });
    if let Some(e) = entry {
        normal[e] = -step[e];
    }
    for _ in 0..4096 {
        if solid(cell) {
            return Some((cell, normal));
        }
        let i = if next[0] < next[1] { if next[0] < next[2] { 0 } else { 2 } } else if next[1] < next[2] { 1 } else { 2 };
        if next[i] > t1 {
            return None;
        }
        cell[i] += step[i];
        next[i] += delta[i];
        normal = [0; 3];
        normal[i] = -step[i];
        if cell[i] < lo[i] || cell[i] > hi[i] {
            return None;
        }
    }
    None
}

/// World ray (origin, direction) into a placement's model coordinates.
fn ray_to_local(file: &VoxFile, p: &Placed, origin: [f64; 3], dir: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let s = file.models[p.model].size;
    let r = &p.rotation;
    let rt = |v: [f64; 3]| [0, 1, 2].map(|i| r[i] as f64 * v[0] + r[3 + i] as f64 * v[1] + r[6 + i] as f64 * v[2]);
    // World point = R (q - 0.5 - s/2) + t + 0.5, so q = Rᵀ (p - t - 0.5) + s/2 + 0.5.
    let d = [0, 1, 2].map(|i| origin[i] - p.translation[i] as f64 - 0.5);
    let q = rt(d);
    (
        [0, 1, 2].map(|i| q[i] + (s[i] / 2) as f64 + 0.5),
        rt(dir),
    )
}

/// A local box's world bounds for a placement.
fn local_box_world(file: &VoxFile, p: &Placed, lo: [i32; 3], hi: [i32; 3]) -> ([i32; 3], [i32; 3]) {
    let (mut a, mut b) = ([i32::MAX; 3], [i32::MIN; 3]);
    for x in [lo[0], hi[0]] {
        for y in [lo[1], hi[1]] {
            for z in [lo[2], hi[2]] {
                let w = transform_voxel(file, p, x, y, z);
                for i in 0..3 {
                    a[i] = a[i].min(w[i]);
                    b[i] = b[i].max(w[i]);
                }
            }
        }
    }
    (a, b)
}

impl Editor {
    pub fn new() -> Self {
        Editor {
            selection: HashSet::new(),
            select_rect: false,
            clip: None,
            pattern_rot: [0; 3],
            pattern_brush_colour: false,
            focus: vec![],
            selected: None,
            also: vec![],
            editing: None,
            tool: Tool::Attach,
            brush: Brush::Voxel,
            mirror: [false; 3],
            color: 1,
            undo: vec![],
            redo: vec![],
            active: None,
            changed_models: HashSet::new(),
            changed_graph: false,
            version: 0,
            pending_reenter: None,
            palette_sealed: true,
        }
    }

    pub fn reset(&mut self) {
        let (tool, brush, mirror, color, clip) = (self.tool, self.brush, self.mirror, self.color, self.clip.take());
        *self = Editor::new();
        (self.tool, self.brush, self.mirror, self.color, self.clip) = (tool, brush, mirror, color, clip);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The node a click lands on at the current level, from a world ray.
    pub fn pick_object(&self, baker: &SceneBaker, origin: [f64; 3], dir: [f64; 3]) -> Option<i32> {
        let g = &baker.grid;
        let lo = g.origin;
        let hi = [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1);
        let (cell, _) = march(origin, dir, lo, hi, |c| g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize) != 0)?;
        let file = &baker.file;
        for (path, p) in placements(file, baker.time) {
            let (a, b) = bounds(file, &p);
            if (0..3).any(|i| cell[i] < a[i] || cell[i] > b[i]) {
                continue;
            }
            let l = to_local(file, &p, cell);
            if !file.models[p.model].voxels.iter().any(|v| [v[0] as i32, v[1] as i32, v[2] as i32] == l) {
                continue;
            }
            // Inside the opened groups, pick the next level down.
            if path.len() > self.focus.len() && path[..self.focus.len()] == self.focus[..] {
                return Some(path[self.focus.len()]);
            }
        }
        None
    }

    /// Go into a node: open a group, or start editing a model's voxels.
    pub fn enter(&mut self, baker: &SceneBaker, node: i32) {
        if is_group(&baker.file, node) {
            self.focus.push(node);
            self.selected = None;
            self.also.clear();
        } else {
            self.start_editing(baker, node);
        }
        self.version += 1;
    }

    fn start_editing(&mut self, baker: &SceneBaker, node: i32) {
        let file = &baker.file;
        let Some((_, p)) = placements(file, baker.time).into_iter().find(|(path, _)| path.last() == Some(&node)) else { return };
        let m = &file.models[p.model];
        let s = m.size;
        let mut index = vec![0u32; (s[0] * s[1] * s[2]).max(1) as usize];
        for (k, v) in m.voxels.iter().enumerate() {
            let c = v[0] as usize + s[0] as usize * (v[1] as usize + s[1] as usize * v[2] as usize);
            if c < index.len() {
                index[c] = k as u32 + 1;
            }
        }
        self.selected = Some(node);
        self.also.clear();
        self.selection.clear();
        self.editing = Some(Editing { node, model: p.model, size: s, index });
    }

    /// Go back out one level: stop editing, or close the innermost group.
    pub fn exit(&mut self) {
        // Esc first drops a voxel selection, like MagicaVoxel.
        if self.editing.is_some() && !self.selection.is_empty() {
            self.selection.clear();
            self.version += 1;
            return;
        }
        self.also.clear();
        if let Some(e) = self.editing.take() {
            self.selected = Some(e.node);
        } else if let Some(g) = self.focus.pop() {
            self.selected = Some(g);
        } else {
            self.selected = None;
        }
        self.active = None;
        self.version += 1;
    }

    /// The placement of the model being edited (the edited node's).
    pub fn edit_placement(&self, baker: &SceneBaker) -> Option<Placed> {
        let e = self.editing.as_ref()?;
        placements(&baker.file, baker.time).into_iter().find(|(path, _)| path.last() == Some(&e.node)).map(|x| x.1)
    }

    /// What the pointer is over in the edited model.
    pub fn target(&self, baker: &SceneBaker, origin: [f64; 3], dir: [f64; 3]) -> Option<Target> {
        let e = self.editing.as_ref()?;
        let p = self.edit_placement(baker)?;
        let (o, d) = ray_to_local(&baker.file, &p, origin, dir);
        let added = self.active.as_ref().map(|a| &a.added);
        let hi = [e.size[0] - 1, e.size[1] - 1, e.size[2] - 1];
        if let Some((hit, normal)) = march(o, d, [0; 3], hi, |c| e.color_at(&baker.file, c) != 0 && !added.is_some_and(|a| a.contains(&c))) {
            return Some(Target { hit, normal });
        }
        // Nothing hit: the model's floor, so empty models can be built on.
        if d[2] < 0.0 && o[2] > 0.0 {
            let t = -o[2] / d[2];
            let (x, y) = ((o[0] + d[0] * t).floor() as i32, (o[1] + d[1] * t).floor() as i32);
            if x >= 0 && y >= 0 && x < e.size[0] && y < e.size[1] {
                return Some(Target { hit: [x, y, -1], normal: [0, 0, 1] });
            }
        }
        None
    }

    /// The cells a brush at `t` affects (before mirroring), with the colour each gets.
    fn cells(&self, file: &VoxFile, start: Target, t: Target) -> Vec<([i32; 3], u8)> {
        let Some(e) = &self.editing else { return vec![] };
        let set = match self.tool {
            Tool::Erase => 0,
            _ => self.color,
        };
        if self.brush == Brush::Pattern {
            let Some(clip) = &self.clip else { return vec![] };
            let pat = clip.rotated(self.pattern_rot);
            let size = pat.size();
            // Centred across the face, sitting on it (hanging off faces that point down).
            let ax = (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
            let base = if self.tool == Tool::Attach { t.above() } else { t.hit };
            let mut off = [0; 3];
            for a in (0..3).filter(|&a| a != ax) {
                off[a] = base[a] - size[a] / 2;
            }
            // Attach stacks outwards from the face; paint and erase reach into the surface.
            let outwards = (t.normal[ax] > 0) == (self.tool == Tool::Attach);
            off[ax] = if outwards { base[ax] } else { base[ax] - size[ax] + 1 };
            let mut out: Vec<([i32; 3], u8)> = pat
                .cells
                .iter()
                .map(|(p, c)| ([p[0] + off[0], p[1] + off[1], p[2] + off[2]], if self.tool == Tool::Erase { 0 } else if self.pattern_brush_colour { self.color } else { *c }))
                .collect();
            self.mirror_cells(e, &mut out);
            return out;
        }
        let pos = |t: &Target| if self.tool == Tool::Attach { t.above() } else { t.hit };
        let mut out = vec![];
        match self.brush {
            Brush::Pattern => {}
            Brush::Voxel => out.push((pos(&t), set)),
            Brush::Box => {
                let (a, b) = (pos(&start), pos(&t));
                let lo = [0, 1, 2].map(|i| a[i].min(b[i]));
                let hi = [0, 1, 2].map(|i| a[i].max(b[i]));
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            out.push(([x, y, z], set));
                        }
                    }
                }
            }
            Brush::Face => {
                // Flood the face: same colour, same plane, open on the normal side.
                let n = t.normal;
                let from = e.color_at(file, t.hit);
                if t.hit[2] < 0 {
                    // The empty floor: the whole bottom layer.
                    if self.tool == Tool::Attach {
                        for y in 0..e.size[1] {
                            for x in 0..e.size[0] {
                                out.push(([x, y, 0], set));
                            }
                        }
                    }
                    return out;
                }
                let axes: Vec<usize> = (0..3).filter(|&i| n[i] == 0).collect();
                let mut seen = HashSet::new();
                let mut stack = vec![t.hit];
                seen.insert(t.hit);
                while let Some(c) = stack.pop() {
                    let target = if self.tool == Tool::Attach { [c[0] + n[0], c[1] + n[1], c[2] + n[2]] } else { c };
                    out.push((target, set));
                    for &a in &axes {
                        for s in [-1, 1] {
                            let mut q = c;
                            q[a] += s;
                            let open = [q[0] + n[0], q[1] + n[1], q[2] + n[2]];
                            if !seen.contains(&q) && e.color_at(file, q) == from && e.color_at(file, open) == 0 {
                                seen.insert(q);
                                stack.push(q);
                            }
                        }
                    }
                    if out.len() > 1 << 20 {
                        break;
                    }
                }
            }
        }
        self.mirror_cells(e, &mut out);
        out
    }

    /// Mirror across the model's centre on the chosen axes.
    fn mirror_cells(&self, e: &Editing, out: &mut Vec<([i32; 3], u8)>) {
        for axis in 0..3 {
            if self.mirror[axis] {
                let n = out.len();
                for k in 0..n {
                    let (mut c, v) = out[k];
                    c[axis] = e.size[axis] - 1 - c[axis];
                    out.push((c, v));
                }
            }
        }
    }

    /// Select-mode cells for a click or drag from `start` to `t`.
    fn select_cells(&self, file: &VoxFile, start: Target, t: Target) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        if t.hit[2] < 0 && start.hit[2] < 0 && self.brush != Brush::Box {
            return vec![];
        }
        match self.brush {
            Brush::Voxel | Brush::Pattern => vec![t.hit].into_iter().filter(|&p| e.color_at(file, p) != 0).collect(),
            Brush::Face => {
                // The face: same plane, any colour, open on the normal side.
                let n = t.normal;
                let axes: Vec<usize> = (0..3).filter(|&i| n[i] == 0).collect();
                let mut seen = HashSet::from([t.hit]);
                let mut stack = vec![t.hit];
                while let Some(c) = stack.pop() {
                    for &a in &axes {
                        for d in [-1, 1] {
                            let mut q = c;
                            q[a] += d;
                            let open = [q[0] + n[0], q[1] + n[1], q[2] + n[2]];
                            if !seen.contains(&q) && e.color_at(file, q) != 0 && e.color_at(file, open) == 0 {
                                seen.insert(q);
                                stack.push(q);
                            }
                        }
                    }
                }
                seen.into_iter().filter(|&p| e.color_at(file, p) != 0).collect()
            }
            Brush::Box => {
                // Everything inside the rectangle, all the way through along the face's axis.
                let ax = (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
                let (a, b) = (start.hit, t.hit);
                let lo = [0, 1, 2].map(|i| if i == ax { 0 } else { a[i].min(b[i]).max(0) });
                let hi = [0, 1, 2].map(|i| if i == ax { e.size[i] - 1 } else { a[i].max(b[i]).min(e.size[i] - 1) });
                let mut out = vec![];
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            if e.color_at(file, [x, y, z]) != 0 {
                                out.push([x, y, z]);
                            }
                        }
                    }
                }
                out
            }
        }
    }

    /// Select-mode pointer: replace, or with `add`/`remove` change the selection.
    pub fn select(&mut self, file: &VoxFile, start: Target, t: Target, base: &HashSet<[i32; 3]>, add: bool, remove: bool) {
        let cells = self.select_cells(file, start, t);
        let mut sel = if add || remove { base.clone() } else { HashSet::new() };
        for c in cells {
            if remove {
                sel.remove(&c);
            } else {
                sel.insert(c);
            }
        }
        self.selection = sel;
        self.version += 1;
    }

    pub fn select_all(&mut self, file: &VoxFile) {
        if let Some(e) = &self.editing {
            self.selection = file.models[e.model].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
            self.version += 1;
        }
    }

    pub fn invert_selection(&mut self, file: &VoxFile) {
        if let Some(e) = &self.editing {
            let all: HashSet<[i32; 3]> = file.models[e.model].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
            self.selection = all.difference(&self.selection).copied().collect();
            self.version += 1;
        }
    }

    /// Copy the selection (or the whole model) to the clipboard.
    pub fn copy(&mut self, file: &VoxFile) -> usize {
        let Some(e) = &self.editing else { return 0 };
        let m = &file.models[e.model];
        let cells = m.voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])).filter(|(p, _)| self.selection.is_empty() || self.selection.contains(p));
        let clip = Clip::from(cells);
        let n = clip.cells.len();
        if n > 0 {
            self.clip = Some(clip);
        }
        n
    }

    /// Copy a whole model (world view).
    pub fn copy_model(&mut self, file: &VoxFile, model: usize) -> usize {
        let clip = Clip::from(file.models[model].voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])));
        let n = clip.cells.len();
        if n > 0 {
            self.clip = Some(clip);
        }
        n
    }

    /// Apply cells to the edited model, recording them in `stroke`. Returns the changed local box.
    fn apply(&mut self, file: &mut VoxFile, cells: &[([i32; 3], u8)], stroke: &mut Stroke, added: &mut HashSet<[i32; 3]>) -> Option<([i32; 3], [i32; 3])> {
        let tool = self.tool;
        let e = self.editing.as_mut()?;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for &(c, v) in cells {
            let cur = e.color_at(file, c);
            // Attach only fills empty cells; erase and paint only touch existing voxels.
            let ok = match tool {
                Tool::Attach => cur == 0,
                Tool::Erase | Tool::Paint => cur != 0,
                Tool::Select => false,
            };
            if !ok {
                continue;
            }
            if let Some(old) = e.set(file, c, v) {
                if old != v {
                    stroke.cells.entry(c).and_modify(|x| x.1 = v).or_insert((old, v));
                    if tool == Tool::Attach {
                        added.insert(c);
                    }
                    for i in 0..3 {
                        lo[i] = lo[i].min(c[i]);
                        hi[i] = hi[i].max(c[i]);
                    }
                }
            }
        }
        (lo[0] != i32::MAX).then_some((lo, hi))
    }

    /// Put cells back to the colours they had when the stroke started (for live box previews).
    fn revert(&mut self, file: &mut VoxFile, stroke: &mut Stroke) -> Option<([i32; 3], [i32; 3])> {
        let e = self.editing.as_mut()?;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for (c, (old, _)) in stroke.cells.drain() {
            e.set(file, c, old);
            for i in 0..3 {
                lo[i] = lo[i].min(c[i]);
                hi[i] = hi[i].max(c[i]);
            }
        }
        (lo[0] != i32::MAX).then_some((lo, hi))
    }

    /// Grid regions to rebuild for a changed local box: every placement of the model.
    fn refresh(baker: &mut SceneBaker, model: usize, lo: [i32; 3], hi: [i32; 3]) -> Vec<GridBox> {
        let worlds: Vec<_> = baker.placed().iter().filter(|p| p.model == model).map(|p| local_box_world(&baker.file, p, lo, hi)).collect();
        let boxes: Vec<GridBox> = worlds.into_iter().filter_map(|(a, b)| baker.grid_box(a, b)).collect();
        if boxes.is_empty() {
            return vec![];
        }
        baker.refresh(&boxes)
    }

    fn union(a: Option<([i32; 3], [i32; 3])>, b: Option<([i32; 3], [i32; 3])>) -> Option<([i32; 3], [i32; 3])> {
        match (a, b) {
            (Some(a), Some(b)) => Some(([0, 1, 2].map(|i| a.0[i].min(b.0[i])), [0, 1, 2].map(|i| a.1[i].max(b.1[i])))),
            (a, None) => a,
            (None, b) => b,
        }
    }

    /// Pointer pressed on `t`. Returns grid regions that changed.
    pub fn press(&mut self, baker: &mut SceneBaker, t: Target) -> Vec<GridBox> {
        let Some(model) = self.editing.as_ref().map(|e| e.model) else { return vec![] };
        let mut active = Active { stroke: Stroke { model, cells: HashMap::new() }, start: t, added: HashSet::new() };
        let cells = self.cells(&baker.file, t, t);
        let changed = self.apply(&mut baker.file, &cells, &mut active.stroke, &mut active.added);
        self.active = Some(active);
        self.after(baker, model, changed)
    }

    /// Pointer dragged onto `t`.
    pub fn drag(&mut self, baker: &mut SceneBaker, t: Target) -> Vec<GridBox> {
        let Some(mut active) = self.active.take() else { return vec![] };
        let model = active.stroke.model;
        let mut changed = None;
        if self.brush == Brush::Box {
            // Redraw the box from the start each time.
            changed = self.revert(&mut baker.file, &mut active.stroke);
            active.added.clear();
        }
        let cells = self.cells(&baker.file, active.start, t);
        changed = Self::union(changed, self.apply(&mut baker.file, &cells, &mut active.stroke, &mut active.added));
        self.active = Some(active);
        self.after(baker, model, changed)
    }

    /// The cells the brush would touch at `t` (for drawing a preview of patterns).
    pub fn brush_cells(&self, file: &VoxFile, t: Target) -> Vec<[i32; 3]> {
        self.cells(file, t, t).into_iter().map(|c| c.0).collect()
    }

    /// Run a whole-model command as one undoable step.
    pub fn command(&mut self, baker: &mut SceneBaker, cmd: Command) -> Vec<GridBox> {
        let Some(e) = &self.editing else { return vec![] };
        let (model, size, file) = (e.model, e.size, &baker.file);
        let get = |p: [i32; 3]| e.color_at(file, p);
        let mut cells: Vec<([i32; 3], u8)> = vec![];
        let all = || (0..size[2]).flat_map(move |z| (0..size[1]).flat_map(move |y| (0..size[0]).map(move |x| [x, y, z])));
        // With a selection, Fill fills its box, and Clear, Paint all and Hollow work on it alone.
        let sel = &self.selection;
        let picked = |p: &[i32; 3]| sel.is_empty() || sel.contains(p);
        let (slo, shi) = if sel.is_empty() {
            ([0; 3], [size[0] - 1, size[1] - 1, size[2] - 1])
        } else {
            ([0, 1, 2].map(|i| sel.iter().map(|p| p[i]).min().unwrap()), [0, 1, 2].map(|i| sel.iter().map(|p| p[i]).max().unwrap()))
        };
        let in_box = |p: &[i32; 3]| (0..3).all(|i| p[i] >= slo[i] && p[i] <= shi[i]);
        match cmd {
            Command::Fill => cells.extend(all().filter(|p| in_box(p) && get(*p) == 0).map(|p| (p, self.color))),
            Command::Clear => cells.extend(all().filter(|p| picked(p) && get(*p) != 0).map(|p| (p, 0))),
            Command::PaintAll => cells.extend(all().filter(|p| picked(p) && get(*p) != 0).map(|p| (p, self.color))),
            Command::Flip(a) => cells.extend(all().map(|p| {
                let mut q = p;
                q[a] = size[a] - 1 - p[a];
                (p, get(q))
            })),
            Command::RotateZ => {
                if size[0] != size[1] {
                    return vec![];
                }
                // New (x, y) takes old (y, n-1-x): a quarter turn.
                cells.extend(all().map(|p| (p, get([p[1], size[0] - 1 - p[0], p[2]]))));
            }
            Command::Loop(a) => cells.extend(all().map(|p| {
                let mut q = p;
                q[a] = (p[a] - 1).rem_euclid(size[a]);
                (p, get(q))
            })),
            Command::Hollow => {
                let solid = |p: [i32; 3]| (0..3).all(|i| p[i] >= 0 && p[i] < size[i]) && get(p) != 0;
                cells.extend(all().filter(|&p| {
                    picked(&p) && get(p) != 0 && [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]].iter().all(|d| solid([p[0] + d[0], p[1] + d[1], p[2] + d[2]]))
                }).map(|p| (p, 0)));
            }
        }
        cells.retain(|&(p, c)| get(p) != c);
        if cells.is_empty() {
            return vec![];
        }
        // Apply directly (commands ignore the brush's attach/erase rules).
        let mut stroke = Stroke { model, cells: HashMap::new() };
        let e = self.editing.as_mut().unwrap();
        for &(p, c) in &cells {
            if let Some(old) = e.set(&mut baker.file, p, c) {
                stroke.cells.entry(p).and_modify(|x| x.1 = c).or_insert((old, c));
            }
        }
        self.undo.push(Step::Voxels(stroke));
        self.redo.clear();
        if cmd == Command::Clear {
            self.selection.clear();
        }
        self.after(baker, model, Some(([0; 3], [size[0] - 1, size[1] - 1, size[2] - 1])))
    }

    pub fn release(&mut self) {
        if let Some(a) = self.active.take() {
            if !a.stroke.cells.is_empty() {
                self.undo.push(Step::Voxels(a.stroke));
                self.redo.clear();
            }
        }
    }

    pub fn dragging(&self) -> bool {
        self.active.is_some()
    }

    fn after(&mut self, baker: &mut SceneBaker, model: usize, changed: Option<([i32; 3], [i32; 3])>) -> Vec<GridBox> {
        let Some((lo, hi)) = changed else { return vec![] };
        self.changed_models.insert(model);
        self.version += 1;
        Self::refresh(baker, model, lo, hi)
    }

    fn replay(&mut self, baker: &mut SceneBaker, stroke: &Stroke, forward: bool) -> Vec<GridBox> {
        // Edits can be undone after leaving the model, so index it temporarily if needed.
        let m = stroke.model;
        let file = &mut baker.file;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        let mut index: HashMap<[i32; 3], usize> = file.models[m].voxels.iter().enumerate().map(|(k, v)| ([v[0] as i32, v[1] as i32, v[2] as i32], k)).collect();
        for (&c, &(old, new)) in &stroke.cells {
            let v = if forward { new } else { old };
            let voxels = &mut file.models[m].voxels;
            match (index.get(&c).copied(), v) {
                (Some(k), 0) => {
                    voxels.swap_remove(k);
                    index.remove(&c);
                    if k < voxels.len() {
                        let w = voxels[k];
                        index.insert([w[0] as i32, w[1] as i32, w[2] as i32], k);
                    }
                }
                (Some(k), v) => voxels[k][3] = v,
                (None, 0) => {}
                (None, v) => {
                    voxels.push([c[0] as u8, c[1] as u8, c[2] as u8, v]);
                    index.insert(c, voxels.len() - 1);
                }
            }
            for i in 0..3 {
                lo[i] = lo[i].min(c[i]);
                hi[i] = hi[i].max(c[i]);
            }
        }
        // Rebuild the dense index of the model being edited, if it's this one.
        if let Some(e) = self.editing.as_mut().filter(|e| e.model == m) {
            e.index.fill(0);
            for (k, v) in baker.file.models[m].voxels.iter().enumerate() {
                if let Some(cell) = e.cell([v[0] as i32, v[1] as i32, v[2] as i32]) {
                    e.index[cell] = k as u32 + 1;
                }
            }
        }
        self.after(baker, m, (lo[0] != i32::MAX).then_some((lo, hi)))
    }

    /// Before changing the scene graph.
    pub fn snapshot(&self, file: &VoxFile) -> Snapshot {
        Snapshot { nodes: file.nodes.clone(), models: file.models.len() }
    }

    /// Set voxels of any model (model coordinates, colour 0 erases) as one undoable step. Cells
    /// outside the model are skipped. Returns the regions to upload and how many changed.
    pub fn set_cells(&mut self, baker: &mut SceneBaker, model: usize, cells: &[([i32; 3], u8)]) -> (Vec<GridBox>, usize) {
        let Some(m) = baker.file.models.get(model) else { return (vec![], 0) };
        let size = m.size;
        let current: HashMap<[i32; 3], u8> = m.voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])).collect();
        let mut stroke = Stroke { model, cells: HashMap::new() };
        for &(p, c) in cells {
            if (0..3).any(|i| p[i] < 0 || p[i] >= size[i]) {
                continue;
            }
            let old = current.get(&p).copied().unwrap_or(0);
            match stroke.cells.get_mut(&p) {
                Some(x) => x.1 = c,
                None if old != c => {
                    stroke.cells.insert(p, (old, c));
                }
                None => {}
            }
        }
        stroke.cells.retain(|_, (o, n)| o != n);
        let n = stroke.cells.len();
        if n == 0 {
            return (vec![], 0);
        }
        let boxes = self.replay(baker, &stroke, true);
        self.undo.push(Step::Voxels(stroke));
        self.redo.clear();
        (boxes, n)
    }

    /// Record a whole-model change (e.g. a resize) with the scene graph around it, for undo.
    pub fn commit_model(&mut self, before: Snapshot, model: usize, model_before: Model, file: &VoxFile) {
        let after = file.models[model].clone();
        self.undo.push(Step::Graph(GraphStep { before: before.nodes, after: file.nodes.clone(), models_before: before.models, added: vec![], model: Some((model, model_before, after)) }));
        self.redo.clear();
        self.changed_graph = true;
        self.changed_models.insert(model);
        self.version += 1;
        if let Some(e) = &self.editing {
            if e.model == model {
                let node = e.node;
                self.editing = None;
                self.selection.clear();
                // Re-index at the new size (the caller passes the baker again via `reenter`).
                self.pending_reenter = Some(node);
            }
        }
    }

    /// After commit_model: start editing the same node again if it was being edited.
    pub fn reenter(&mut self, baker: &SceneBaker) {
        if let Some(n) = self.pending_reenter.take() {
            self.start_editing(baker, n);
        }
    }

    /// Resize the model being edited (1-256 per side), keeping its voxels where they are in the
    /// world: the model grows or shrinks on its far side. Undoable.
    pub fn resize(&mut self, baker: &mut SceneBaker, size: [i32; 3]) -> bool {
        let Some(e) = &self.editing else { return false };
        let size = size.map(|v| v.clamp(1, 256));
        let (node, m, old) = (e.node, e.model, e.size);
        if size == old {
            return false;
        }
        let snap = self.snapshot(&baker.file);
        let before = baker.file.models[m].clone();
        let file = &mut baker.file;
        file.models[m].size = size;
        file.models[m].voxels.retain(|v| (v[0] as i32) < size[0] && (v[1] as i32) < size[1] && (v[2] as i32) < size[2]);
        // The model is centred on its translation: move it so the voxels stay put.
        let shift = [0, 1, 2].map(|i| size[i] / 2 - old[i] / 2);
        if let Some(Node::Transform { frames, .. }) = file.nodes.get_mut(&node) {
            for f in frames.iter_mut() {
                let d = magic_prism::scene::apply(&f.rotation, shift);
                for (t, x) in f.translation.iter_mut().zip(d) {
                    *t += x;
                }
            }
        }
        let after = file.models[m].clone();
        self.undo.push(Step::Graph(GraphStep { before: snap.nodes, after: file.nodes.clone(), models_before: snap.models, added: vec![], model: Some((m, before, after)) }));
        self.redo.clear();
        self.changed_graph = true;
        self.changed_models.insert(m);
        self.version += 1;
        // Index the voxels at the new size.
        self.editing = None;
        self.start_editing(baker, node);
        true
    }

    /// After changing the scene graph: record it for undo.
    pub fn commit_graph(&mut self, before: Snapshot, file: &VoxFile) {
        self.undo.push(Step::Graph(GraphStep {
            before: before.nodes,
            after: file.nodes.clone(),
            models_before: before.models,
            added: file.models[before.models.min(file.models.len())..].to_vec(),
            model: None,
        }));
        self.redo.clear();
        self.changed_graph = true;
        self.version += 1;
    }

    /// Change a palette entry's colour and material as one undoable step. Consecutive changes to
    /// the same entry (dragging a colour or a slider) merge into one.
    pub fn set_palette(&mut self, file: &mut VoxFile, index: usize, color: [u8; 4], material: Option<magic_prism::vox::Dict>) {
        if index == 0 || index > 255 {
            return;
        }
        let before = (file.palette[index], file.materials.get(&(index as i32)).cloned());
        let after = (color, material.clone());
        if before == after {
            return;
        }
        file.palette[index] = color;
        match material {
            Some(m) => {
                file.materials.insert(index as i32, m);
            }
            None => {
                file.materials.remove(&(index as i32));
            }
        }
        if let (false, Some(Step::Palette(p))) = (self.palette_sealed, self.undo.last_mut()) {
            if p.index == index && self.redo.is_empty() {
                p.after = after;
                self.version += 1;
                return;
            }
        }
        self.undo.push(Step::Palette(PaletteStep { index, before, after }));
        self.redo.clear();
        self.palette_sealed = false;
        self.version += 1;
    }

    /// The next palette change starts a new undo step (call when a drag or edit ends).
    pub fn seal_palette(&mut self) {
        self.palette_sealed = true;
    }

    fn step(&mut self, baker: &mut SceneBaker, s: &Step, forward: bool) -> Undone {
        match s {
            Step::Palette(p) => {
                let (c, m) = if forward { &p.after } else { &p.before };
                baker.file.palette[p.index] = *c;
                match m {
                    Some(m) => {
                        baker.file.materials.insert(p.index as i32, m.clone());
                    }
                    None => {
                        baker.file.materials.remove(&(p.index as i32));
                    }
                }
                self.version += 1;
                Undone::Palette
            }
            Step::Voxels(stroke) => Undone::Voxels(self.replay(baker, stroke, forward)),
            Step::Graph(g) => {
                let f = &mut baker.file;
                if forward {
                    f.nodes = g.after.clone();
                    f.models.truncate(g.models_before);
                    f.models.extend(g.added.iter().cloned());
                } else {
                    f.nodes = g.before.clone();
                    f.models.truncate(g.models_before);
                }
                if let Some((m, before, after)) = &g.model {
                    if *m < f.models.len() {
                        f.models[*m] = if forward { after.clone() } else { before.clone() };
                    }
                    self.changed_models.insert(*m);
                }
                // The edited model or selection may not exist any more.
                self.editing = None;
                self.focus.retain(|n| f.nodes.contains_key(n));
                self.selected = self.selected.filter(|n| f.nodes.contains_key(n));
                self.also.retain(|n| f.nodes.contains_key(n));
                if self.selected.is_none() {
                    self.selected = self.also.pop();
                }
                self.changed_graph = true;
                self.version += 1;
                Undone::Graph
            }
        }
    }

    pub fn undo(&mut self, baker: &mut SceneBaker) -> Undone {
        let Some(s) = self.undo.pop() else { return Undone::Nothing };
        let r = self.step(baker, &s, false);
        self.redo.push(s);
        r
    }

    pub fn redo(&mut self, baker: &mut SceneBaker) -> Undone {
        let Some(s) = self.redo.pop() else { return Undone::Nothing };
        let r = self.step(baker, &s, true);
        self.undo.push(s);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    /// Rays straight down onto every voxel of every rotated model land on that voxel.
    #[test]
    fn targets_match_voxels_in_rotated_models() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        for (path, p) in placements(&baker.file, 0) {
            let node = *path.last().unwrap();
            let mut ed = Editor::new();
            ed.start_editing(&baker, node);
            let m = &baker.file.models[p.model];
            for v in &m.voxels {
                let l = [v[0] as i32, v[1] as i32, v[2] as i32];
                // Only the top voxel of each column can be hit from above.
                if m.voxels.iter().any(|u| u[0] == v[0] && u[1] == v[1] && u[2] > v[2]) {
                    continue;
                }
                let w = transform_voxel(&baker.file, &p, l[0], l[1], l[2]);
                let t = ed.target(&baker, [w[0] as f64 + 0.5, w[1] as f64 + 0.5, 500.0], [0.0, 0.0, -1.0]);
                let hit = t.map(|t| transform_voxel(&baker.file, &p, t.hit[0], t.hit[1], t.hit[2]));
                assert_eq!(hit, Some(w), "node {node} voxel {l:?}");
            }
        }
    }

    /// Slanted rays find the same first voxel as small fixed steps along the ray.
    #[test]
    fn march_matches_brute_force() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let (path, p) = placements(&baker.file, 0).into_iter().find(|(path, _)| name_of(&baker.file, *path.last().unwrap()) == "L-r52").unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, *path.last().unwrap());
        let e = ed.editing.as_ref().unwrap();
        let mut seed = 1u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let mut hits = 0;
        for _ in 0..2000 {
            let o = [rnd() * 60.0 - 30.0, rnd() * 60.0 - 30.0, 20.0 + rnd() * 30.0];
            let target = [rnd() * 20.0 - 18.0, rnd() * 20.0 - 18.0, rnd() * 5.0];
            let d0 = [0, 1, 2].map(|i| target[i] - o[i]);
            let l = (d0[0] * d0[0] + d0[1] * d0[1] + d0[2] * d0[2]).sqrt();
            let d = d0.map(|v| v / l);
            let (lo, ld) = ray_to_local(&baker.file, &p, o, d);
            // Brute force in local space.
            let mut brute = None;
            let mut t = 0.0;
            while t < 200.0 {
                let q = [0, 1, 2].map(|i| (lo[i] + ld[i] * t).floor() as i32);
                if e.color_at(&baker.file, q) != 0 {
                    brute = Some(q);
                    break;
                }
                t += 0.002;
            }
            let hi = [e.size[0] - 1, e.size[1] - 1, e.size[2] - 1];
            let marched = march(lo, ld, [0; 3], hi, |c| e.color_at(&baker.file, c) != 0).map(|x| x.0);
            if brute.is_some() {
                hits += 1;
            }
            assert_eq!(marched, brute, "ray {o:?} -> {target:?}");
        }
        assert!(hits > 50, "only {hits} rays hit");
    }

    /// Commands change the model as expected, and undo puts it back.
    #[test]
    fn commands_and_undo() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let (path, p) = placements(&baker.file, 0).into_iter().find(|(path, _)| name_of(&baker.file, *path.last().unwrap()) == "L-r52").unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, *path.last().unwrap());
        let sorted = |b: &SceneBaker| {
            let mut v = b.file.models[p.model].voxels.clone();
            v.sort();
            v
        };
        let original = sorted(&baker);
        let count = original.len();
        ed.command(&mut baker, Command::Flip(0));
        ed.command(&mut baker, Command::Flip(0));
        assert_eq!(sorted(&baker), original);
        ed.command(&mut baker, Command::Fill);
        assert_eq!(baker.file.models[p.model].voxels.len(), 10 * 9 * 4);
        ed.command(&mut baker, Command::Hollow);
        assert_eq!(baker.file.models[p.model].voxels.len(), 10 * 9 * 4 - 8 * 7 * 2);
        ed.command(&mut baker, Command::Clear);
        assert_eq!(baker.file.models[p.model].voxels.len(), 0);
        for _ in 0..5 {
            ed.undo(&mut baker);
        }
        assert_eq!(sorted(&baker), original);
        assert_eq!(baker.file.models[p.model].voxels.len(), count);
        // The grid matches a fresh build after all that.
        let fresh = SceneBaker::new(baker.file.clone(), 0).unwrap();
        assert!(fresh.grid.to_dense() == baker.grid.to_dense());
    }

    #[test]
    fn clip_rotation() {
        let c = Clip::from(vec![([0, 0, 0], 1), ([2, 0, 0], 2), ([0, 1, 3], 3)].into_iter());
        assert_eq!(c.size(), [3, 2, 4]);
        assert_eq!(c.rotated([0, 0, 1]).size(), [2, 3, 4]);
        let mut back = c.rotated([0, 0, 4]).cells;
        let mut orig = c.cells.clone();
        back.sort();
        orig.sort();
        assert_eq!(back, orig);
    }

    /// Box select goes through the model; copying it and stamping it as a pattern into an empty
    /// model gives the same voxels.
    #[test]
    fn select_copy_and_stamp() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let target = crate::objects::add_model(&mut file, &[], [32, 32, 32], [100, 100, 0], 0).unwrap();
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let (path, p) = placements(&baker.file, 0).into_iter().find(|(path, _)| name_of(&baker.file, *path.last().unwrap()) == "L-r52").unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, *path.last().unwrap());
        let all = baker.file.models[p.model].voxels.len();
        // A box from corner to corner on the top face selects everything.
        ed.tool = Tool::Select;
        ed.brush = Brush::Box;
        let top = |x, y| Target { hit: [x, y, 3], normal: [0, 0, 1] };
        ed.select(&baker.file, top(0, 0), top(9, 8), &HashSet::new(), false, false);
        assert_eq!(ed.selection.len(), all);
        assert_eq!(ed.copy(&baker.file), all);
        let clip = ed.clip.clone().unwrap();
        // Stamp it on the floor of the empty model.
        ed.start_editing(&baker, target);
        ed.brush = Brush::Pattern;
        ed.tool = Tool::Attach;
        ed.press(&mut baker, Target { hit: [16, 16, -1], normal: [0, 0, 1] });
        ed.release();
        let m = ed.editing.as_ref().unwrap().model;
        assert_eq!(baker.file.models[m].voxels.len(), clip.cells.len());
        let fresh = SceneBaker::new(baker.file.clone(), 0).unwrap();
        assert!(fresh.grid.to_dense() == baker.grid.to_dense());
    }

    /// Resizing keeps the voxels where they are in the world (growing), and undo restores it.
    #[test]
    fn resize_keeps_voxels_in_place() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let world = |b: &SceneBaker| {
            let mut v: Vec<([i32; 3], u8)> = placements(&b.file, 0)
                .iter()
                .flat_map(|(_, p)| b.file.models[p.model].voxels.iter().map(move |v| (transform_voxel(&b.file, p, v[0] as i32, v[1] as i32, v[2] as i32), v[3])))
                .collect();
            v.sort();
            v
        };
        let before = world(&baker);
        for name in ["L-r52", "L-r17", "L-r4"] {
            let (path, _) = placements(&baker.file, 0).into_iter().find(|(path, _)| name_of(&baker.file, *path.last().unwrap()) == name).unwrap();
            let mut ed = Editor::new();
            ed.start_editing(&baker, *path.last().unwrap());
            assert!(ed.resize(&mut baker, [17, 12, 9]));
            assert_eq!(world(&baker), before, "{name}");
            ed.undo(&mut baker);
            assert_eq!(world(&baker), before, "{name} undo");
        }
    }
}

impl Editor {
    /// Every selected object: the main one first, then the others.
    pub fn objects(&self) -> Vec<i32> {
        self.selected.into_iter().chain(self.also.iter().copied()).collect()
    }

    /// Select one object (or none), dropping the rest.
    pub fn select_only(&mut self, node: Option<i32>) {
        self.selected = node;
        self.also.clear();
    }

    /// Shift + click: add to the selection (it becomes the main one).
    pub fn select_add(&mut self, node: i32) {
        if self.selected == Some(node) {
            return;
        }
        self.also.retain(|&n| n != node);
        if let Some(old) = self.selected.replace(node) {
            self.also.push(old);
        }
    }

    /// Ctrl + click: add it, or take it out if it's already selected.
    pub fn select_toggle(&mut self, node: i32) {
        if self.selected == Some(node) {
            self.selected = self.also.pop();
        } else if self.also.contains(&node) {
            self.also.retain(|&n| n != node);
        } else {
            self.select_add(node);
        }
    }
}

#[cfg(test)]
mod multi_select_tests {
    use super::*;

    #[test]
    fn shift_adds_ctrl_toggles() {
        let mut e = Editor::new();
        e.select_only(Some(1));
        e.select_add(2);
        e.select_add(3);
        assert_eq!(e.objects(), vec![3, 1, 2]);
        e.select_toggle(1);
        assert_eq!(e.objects(), vec![3, 2]);
        e.select_toggle(3);
        assert_eq!(e.objects(), vec![2]);
        e.select_toggle(5);
        assert_eq!(e.objects(), vec![5, 2]);
        e.select_only(Some(7));
        assert_eq!(e.objects(), vec![7]);
    }
}
