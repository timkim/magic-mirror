//! Editing like MagicaVoxel's world view: the scene opens at the top level, where a click selects
//! an object (a group or a model) and a double-click goes into it: groups open to show their
//! children, models start voxel editing. Esc (or the breadcrumb) goes back out.
//!
//! Voxel editing works in the model's own coordinates, so rotated and shared models edit
//! correctly: every placement of an edited model updates. Strokes are undoable.

use magic_prism::scene::{bounds, placements, to_local, transform_voxel, GridBox, Placed, SceneBaker};
use magic_prism::vox::{Model, Node, VoxFile};
use std::collections::{HashMap, HashSet};

/// What a press does, like MagicaVoxel's brush panel: the three drawing actions (with the
/// mode's brush) and six editing tools.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Attach,
    Erase,
    Paint,
    /// Move / loop, scale, wrap or rotate the selection (or the whole model).
    Transform,
    /// Select with a screen rectangle, the voxel brush, or a box through the model.
    Marquee,
    /// Select a colour's voxels, or the connected voxels of one colour.
    RegionSelect,
    /// Take the brush colour from a voxel (Alt + click does this with any tool).
    Pick,
    RegionRemove,
    /// Recolour a region with the brush colour.
    RegionReplace,
}

impl Tool {
    /// Attach, Erase and Paint draw with the mode's brush.
    pub fn draws(self) -> bool {
        matches!(self, Tool::Attach | Tool::Erase | Tool::Paint)
    }

    /// Tools that change voxels (so a model with voxel keys gets a key at the frame first).
    pub fn changes_voxels(self) -> bool {
        matches!(self, Tool::Attach | Tool::Erase | Tool::Paint | Tool::Transform | Tool::RegionRemove | Tool::RegionReplace)
    }
}

/// The drawing mode (MagicaVoxel's brush modes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Brush {
    /// Lines, rectangles and circles on the face's plane (or projected onto the model).
    Geometry,
    /// A square or round brush of any size, flat or solid; drag to keep going.
    Voxel,
    /// A flat face region, extruded (or dug in) by dragging.
    Face,
    /// A flat box on the face's plane, dragged out from corner to corner.
    Box,
    /// Stamp the copied voxels (Ctrl+C, then Ctrl+V).
    Pattern,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Line,
    Rect,
    Circle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MarqueeKind {
    Rect,
    Brush,
    Box,
}

/// What a region tool takes from the voxel clicked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionKind {
    /// Its colour: every voxel of it, or the connected ones (`Options::same_colour`).
    Colour,
    /// The whole connected piece, whatever the colours.
    Volume,
    /// The flat face clicked: connected voxels in its plane, open on the same side, any colour.
    Face,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransformKind {
    Move,
    Scale,
    Rotate,
}

/// The modes' and tools' options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub shape: Shape,
    /// Geometry: draw onto the model as seen from the camera instead of on a flat plane.
    pub project: bool,
    /// Voxel brush size (and Marquee Brush's).
    pub size: i32,
    pub round: bool,
    /// Voxel brush: a solid ball / cube instead of a flat disc / square on the face.
    pub solid: bool,
    /// Face: only the face's colour joins the region (off: any colour).
    pub face_colour: bool,
    /// Face: diagonal neighbours join too.
    pub face_eight: bool,
    /// Region tools: every voxel of the colour (off: only the connected ones).
    pub same_colour: bool,
    pub marquee: MarqueeKind,
    pub transform: TransformKind,
    /// Voxel brush: only the model's outside layer within the brush (see `brush::surface_cells`).
    pub surface: bool,
    /// Region tools: what joins the region.
    pub region: RegionKind,
    /// Geometry: rectangles and circles filled in instead of outlined.
    pub fill: bool,
    /// Geometry: a rectangle becomes a square drawn from its centre (circles always are).
    pub from_centre: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { shape: Shape::Line, project: true, size: 1, round: true, solid: true, face_colour: true, face_eight: false, same_colour: true, marquee: MarqueeKind::Rect, transform: TransformKind::Move, surface: false, region: RegionKind::Colour, fill: false, from_centre: false }
    }
}

/// Keys held during a press or drag.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mods {
    /// Selecting: add to the selection (Shift).
    pub add: bool,
    /// Selecting: take away from it (Shift + Alt, or Ctrl).
    pub remove: bool,
    /// Transform: along the face's normal (Shift).
    pub axis: bool,
    /// Transform Scale: from both sides (Shift).
    pub two_sided: bool,
    /// Transform Move: wrap around the model's edges (Ctrl).
    pub looped: bool,
    /// Drawing: Attach erases and Erase attaches for this stroke (Shift).
    pub swap: bool,
}

/// A world ray from the pointer.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub o: [f64; 3],
    pub d: [f64; 3],
    pub ortho: bool,
}

/// The same ray in the edited model's coordinates.
#[derive(Clone, Copy, Debug)]
struct LocalRay {
    o: [f64; 3],
    d: [f64; 3],
    ortho: bool,
}

/// Copied voxels, from a corner at 0.
#[derive(Clone, Default)]
pub struct Clip {
    pub cells: Vec<([i32; 3], u8)>,
    /// Where that corner was in the model they were copied from (Ctrl+V pastes them back there).
    pub origin: [i32; 3],
}

impl Clip {
    pub fn size(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| self.cells.iter().map(|c| c.0[i]).max().map(|m| m + 1).unwrap_or(0))
    }

    fn from(cells: impl Iterator<Item = ([i32; 3], u8)>) -> Clip {
        let cells: Vec<_> = cells.collect();
        let lo = [0, 1, 2].map(|i| cells.iter().map(|c| c.0[i]).min().unwrap_or(0));
        Clip { cells: cells.into_iter().map(|(p, c)| ([p[0] - lo[0], p[1] - lo[1], p[2] - lo[2]], c)).collect(), origin: lo }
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
        let mut c = Clip::from(out.into_iter());
        c.origin = self.origin;
        c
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
    /// Shift the selection (or, with none, the whole model) by this many cells, wrapping round
    /// the model's edges (the arrow keys).
    Shift([i32; 3]),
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
    /// A selection change (objects, or voxels of the model being edited): before, after.
    Selection(Box<(SelectionState, SelectionState)>),
    /// The camera keys (the `cam.keys` setting, as JSON text): before, after.
    CameraKeys(Box<(String, String)>),
    /// MagicaVoxel's camera slots in the file: before, after.
    CameraSlots(Box<(CameraSlots, CameraSlots)>),
    /// Several steps made by one action, undone and redone together.
    Multi(Vec<Step>),
    /// Layer names and hidden flags, before and after.
    Layers(Box<(LayerState, LayerState)>),
    /// The lights (the `lights` and `lights.on` settings as JSON text), before and after.
    Lights(Box<(String, String)>),
    /// Settings a tool changed (set_settings): each key's value before, and after.
    Settings(Box<(SettingValues, SettingValues)>),
    /// Layers renumbered by a reorder (reorder.rs): (old id, new id) for each; the locked
    /// layers follow (the nodes and the layers' names are in the Graph and Layers steps with it).
    LayerIds(Box<Vec<(i32, i32)>>),
    /// Every voxel's colour index changed by one table (switching palettes).
    Reindex(Box<Reindex>),
}

/// What `Step::Reindex` keeps. Several colours can become one, so undoing needs the voxels as
/// they were (4 bytes each); doing it again needs only the table.
struct Reindex {
    map: [u8; 256],
    /// The models it changes, with their voxels before.
    before: Vec<(usize, Vec<[u8; 4]>)>,
    /// The copied voxels before: they follow, both ways, unless others were copied since.
    clip: Option<Vec<([i32; 3], u8)>>,
    /// The open turns before: they stay open, both ways.
    turns: Vec<crate::turn::Turn>,
    /// `Editor::plain_order` before.
    plain_order: bool,
}

/// The file's layers (LAYR dicts) and hidden layers.
pub type LayerState = (Vec<(i32, magic_prism::vox::Dict)>, Vec<i32>);

pub fn layer_state(file: &VoxFile) -> LayerState {
    (file.layers.clone(), file.hidden_layers.clone())
}

mod history;
mod stroke;
mod touch;
pub use history::{Actor, Meta, SettingValues, LIMIT as HISTORY_LIMIT};
use history::Entry;

/// MagicaVoxel's camera slots as the file holds them.
type CameraSlots = Vec<(i32, magic_prism::vox::Dict)>;

/// What is selected: the open group, the objects, and (while editing `editing`) its voxels.
#[derive(Clone, PartialEq, Default)]
pub struct SelectionState {
    focus: Vec<i32>,
    selected: Option<i32>,
    also: Vec<i32>,
    editing: Option<i32>,
    voxels: HashSet<[i32; 3]>,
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
    Selection,
    /// Put the `cam.keys` setting back to this.
    CameraKeys(String),
    CameraSlots,
    /// What each step of a combined action did.
    Multi(Vec<Undone>),
    Layers,
    /// Put the lights back to this (see `Step::Lights`).
    Lights(String),
    /// Put these settings back (None = the key wasn't set).
    Settings(SettingValues),
    /// Layers renumbered: (from, to) as just applied, for the views that keep layer ids.
    LayerIds(Vec<(i32, i32)>),
}

struct Active {
    stroke: Stroke,
    start: Target,
    /// The start face's axis, and the cell flat shapes start from (on that plane).
    axis: usize,
    anchor: [i32; 3],
    /// The pointer's ray at the start (Transform measures the drag from it).
    ray0: LocalRay,
    /// The selection when the stroke started (selecting adds to or takes from it).
    base: HashSet<[i32; 3]>,
    /// Transform: the voxels being moved, as they were.
    content: Vec<([i32; 3], u8)>,
    /// Transform of a floating selection: the colours under it when the drag started (the
    /// selection follows the drag, so `Editor::under` can't be asked again mid-drag).
    under: HashMap<[i32; 3], u8>,
    /// The tool to go back to when the stroke ends (Shift swapped Attach and Erase for it).
    swapped_from: Option<Tool>,
    /// Where a brush that keeps going last drew (edit/stroke.rs).
    last: Option<stroke::Last>,
    /// What a reshaped stroke was last drawn from (edit/stroke.rs).
    drawn: Option<stroke::Drawn>,
}

pub struct Editor {
    /// Voxels selected in the model being edited (model coordinates).
    pub selection: HashSet<[i32; 3]>,
    /// The modes' and tools' options.
    pub opts: Options,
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
    /// The history (edit/history.rs): steps done, oldest first, and steps undone, the next to
    /// redo last.
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    active: Option<Active>,
    /// Models changed since the last save.
    pub changed_models: HashSet<usize>,
    /// The scene graph changed since the last save.
    pub changed_graph: bool,
    /// Bumped on every edit, so views know to redraw.
    pub version: u64,
    pending_reenter: Option<i32>,
    palette_sealed: bool,
    /// Open any-angle turns by model (see `turn`).
    pub turns: HashMap<usize, crate::turn::Turn>,
    /// While a turn is being dragged: the scene and model as they were when it started (one
    /// undo step for the whole drag).
    turn_live: Option<(Snapshot, Model)>,
    lights_pushed: Option<std::time::Instant>,
    /// Layers locked in the timeline: their objects can't be picked in the view.
    pub locked_layers: HashSet<i32>,
    /// An undo or redo changed a model in place (a turn, a resize): the scene needs rebuilding.
    pub model_replaced: bool,
    /// The selection as last recorded for undo, and the undo/redo depths then (see
    /// `record_selection`).
    sel_base: SelectionState,
    sel_depths: (usize, usize),
    /// Axis repeat: strokes repeat along the whole model on these axes (see `brush::axis_cells`).
    pub axis_repeat: [bool; 3],
    /// A floating selection: pasted voxels, or selected voxels that have been moved or flipped,
    /// sit on top of the model. For each of their cells, the colour under them (0: empty), put
    /// back when they move off it. Only good while every cell is still selected (`under`).
    floating: Option<HashMap<[i32; 3], u8>>,
    /// What `floating` becomes when the Transform drag now going on ends.
    float_next: Option<HashMap<[i32; 3], u8>>,
    /// Who is making the steps pushed now (a tool call from Claude sets it while it runs).
    pub actor: Actor,
    /// The history's own bookkeeping (edit/history.rs).
    hist: history::Book,
    /// The palette was switched: a save leaves out MagicaVoxel's display order of the old one
    /// and its row names (palette_presets.rs `forget_old_rows`).
    pub plain_order: bool,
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
    // Cells rotate as cubes about the pivot (scene::transform_voxel): world point = R (q - floor(s/2)) + t,
    // so q = Rᵀ (p - t) + floor(s/2).
    let d = [0, 1, 2].map(|i| origin[i] - p.translation[i] as f64);
    let q = rt(d);
    (
        [0, 1, 2].map(|i| q[i] + (s[i] / 2) as f64),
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
            opts: Options::default(),
            clip: None,
            pattern_rot: [0; 3],
            pattern_brush_colour: false,
            focus: vec![],
            selected: None,
            also: vec![],
            editing: None,
            tool: Tool::Attach,
            brush: Brush::Box,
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
            turns: HashMap::new(),
            turn_live: None,
            lights_pushed: None,
            model_replaced: false,
            locked_layers: HashSet::new(),
            sel_base: SelectionState::default(),
            sel_depths: (0, 0),
            axis_repeat: [false; 3],
            floating: None,
            float_next: None,
            actor: Actor::You,
            hist: history::Book::default(),
            plain_order: false,
        }
    }

    pub fn reset(&mut self) {
        self.end_swap();
        let (tool, brush, mirror, color, clip, opts) = (self.tool, self.brush, self.mirror, self.color, self.clip.take(), self.opts);
        let axis_repeat = self.axis_repeat;
        let hist = self.hist.restart();
        *self = Editor::new();
        (self.tool, self.brush, self.mirror, self.color, self.clip, self.opts) = (tool, brush, mirror, color, clip, opts);
        self.axis_repeat = axis_repeat;
        self.hist = hist;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Whether `node` (at the current level) is on a locked layer: its outermost object's layer.
    pub fn locked(&self, file: &VoxFile, node: i32) -> bool {
        let top = self.focus.first().copied().unwrap_or(node);
        matches!(file.nodes.get(&top), Some(Node::Transform { layer, .. }) if self.locked_layers.contains(layer))
    }

    /// The node a click lands on at the current level, from a world ray: the object of the
    /// first voxel the ray hits (what is drawn under the pointer), or, when it hits none,
    /// the nearest box grown by a voxel (see world::pick). Objects on locked layers are clicked
    /// through. Voxels below the ground are drawn in the Model view, so they are picked too.
    pub fn pick_object(&self, baker: &SceneBaker, origin: [f64; 3], dir: [f64; 3]) -> Option<i32> {
        let g = &baker.grid;
        let lo = g.origin;
        let hi = [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1);
        let file = &baker.file;
        let places = placements(file, baker.time);
        // Where models overlap, the grid holds the voxel of the last one placed (the one drawn).
        let owner = |cell: [i32; 3]| -> Option<Vec<i32>> {
            for (path, p) in places.iter().rev() {
                let (a, b) = bounds(file, p);
                if (0..3).any(|i| cell[i] < a[i] || cell[i] > b[i]) {
                    continue;
                }
                let l = to_local(file, p, cell);
                if file.models[p.model].voxels.iter().any(|v| [v[0] as i32, v[1] as i32, v[2] as i32] == l) {
                    return Some(path.clone());
                }
            }
            None
        };
        let layer_locked = |path: &[i32]| matches!(path.first().and_then(|t| file.nodes.get(t)), Some(Node::Transform { layer, .. }) if self.locked_layers.contains(layer));
        let mut found = None;
        let hit = march(origin, dir, lo, hi, |c| {
            if g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize) == 0 {
                return false;
            }
            match owner(c) {
                Some(path) if !layer_locked(&path) => {
                    found = Some(path);
                    true
                }
                _ => false,
            }
        });
        // Inside the opened groups, pick the next level down.
        let level = |path: &[i32]| (path.len() > self.focus.len() && path[..self.focus.len()] == self.focus[..]).then(|| path[self.focus.len()]);
        let solid = hit.zip(found).map(|((cell, _), path)| {
            let t = crate::world::ray_box(origin, dir, cell.map(|v| v as f64), cell.map(|v| v as f64 + 1.0)).map_or(0.0, |s| s.0);
            (level(&path), t)
        });
        // Every object at this level as its box grown by a voxel (see world::pick).
        let mut boxes: HashMap<i32, ([i32; 3], [i32; 3])> = HashMap::new();
        for (path, p) in &places {
            let Some(n) = level(path).filter(|_| !layer_locked(path)) else { continue };
            let (a, b) = bounds(file, p);
            let e = boxes.entry(n).or_insert((a, b));
            *e = ([0, 1, 2].map(|i| e.0[i].min(a[i])), [0, 1, 2].map(|i| e.1[i].max(b[i])));
        }
        let crossed: Vec<(i32, f64, f64)> = boxes
            .into_iter()
            .filter_map(|(n, (a, b))| {
                let (lo, hi) = crate::world::grown_box(a, b);
                crate::world::ray_box(origin, dir, lo, hi).map(|(t0, t1)| (n, t0, t1))
            })
            .collect();
        crate::world::pick(solid, &crossed)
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
        self.floating = None;
        self.editing = Some(Editing { node, model: p.model, size: s, index });
    }

    /// After the frame or the scene graph changed: keep editing the model the object shows now
    /// (a model with voxel keys shows a different one at each key).
    pub fn sync_editing(&mut self, baker: &SceneBaker) {
        let Some(e) = &self.editing else { return };
        let node = e.node;
        let now = crate::objects::voxel_model_at(&baker.file, node, baker.time);
        if now.is_some() && now != Some(e.model) {
            self.editing = None;
            self.start_editing(baker, node);
            self.version += 1;
        }
    }

    /// Go back out one level: stop editing, or close the innermost group.
    pub fn exit(&mut self) {
        // Esc first drops a voxel selection, like MagicaVoxel.
        if self.editing.is_some() && !self.selection.is_empty() {
            self.selection.clear();
            self.floating = None;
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
        self.end_swap();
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
        self.target_in(&baker.file, &self.edit_placement(baker)?, origin, dir)
    }

    /// `target`, with the edited model's placement (`edit_placement`) already known. During a
    /// stroke it goes by the model as the stroke began, so a drag stays on the surface it
    /// started on: Attach doesn't climb onto what it adds, and Erase takes one layer instead of
    /// boring through the hole it just made.
    fn target_in(&self, file: &VoxFile, p: &Placed, origin: [f64; 3], dir: [f64; 3]) -> Option<Target> {
        let e = self.editing.as_ref()?;
        let (o, d) = ray_to_local(file, p, origin, dir);
        let stroke = self.active.as_ref().map(|a| &a.stroke.cells).filter(|c| !c.is_empty());
        let hi = [e.size[0] - 1, e.size[1] - 1, e.size[2] - 1];
        let solid = |c: [i32; 3]| match stroke.and_then(|s| s.get(&c)) {
            Some(&(old, _)) => old != 0,
            None => e.color_at(file, c) != 0,
        };
        if let Some((hit, normal)) = march(o, d, [0; 3], hi, solid) {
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

    // ---------- Brushes and tools ----------
    //
    // Everything a press and drag does goes through `press` / `drag` / `release`. Strokes that
    // are reshaped as the pointer moves (Geometry, Face, Box, Transform) put the model back as it
    // was and draw again on every move; Voxel strokes keep adding. One stroke is one undo step.

    /// Where a brush tool puts its voxels: on the face for Attach, in the voxel for Erase / Paint.
    fn pos(&self, t: &Target) -> [i32; 3] {
        if self.tool == Tool::Attach {
            t.above()
        } else {
            t.hit
        }
    }

    /// The brush colour for the current action (0 erases).
    fn ink(&self) -> u8 {
        if self.tool == Tool::Erase {
            0
        } else {
            self.color
        }
    }

    /// The Voxel brush's cells around `c`: a square or round brush `size` across, flat on the
    /// face (2D, across `axis`) or solid (3D).
    pub fn voxel_shape(&self, c: [i32; 3], axis: usize) -> Vec<[i32; 3]> {
        let n = self.opts.size.clamp(1, 64);
        let (lo, hi) = (-(n - 1) / 2, n / 2);
        let r = n as f64 / 2.0;
        let mut out = vec![];
        for dz in lo..=hi {
            for dy in lo..=hi {
                for dx in lo..=hi {
                    let d = [dx, dy, dz];
                    // (Surface reaches like a solid brush, whatever 2D / 3D was before it.)
                    let solid = self.opts.solid || self.opts.surface;
                    if !solid && d[axis] != 0 {
                        continue;
                    }
                    if self.opts.round {
                        // Distance from the brush's middle (between cells for even sizes).
                        let mid = if n % 2 == 0 { 0.5 } else { 0.0 };
                        let q: f64 = (0..3).filter(|&i| solid || i != axis).map(|i| (d[i] as f64 - mid).powi(2)).sum();
                        if q > r * r + 0.01 {
                            continue;
                        }
                    }
                    out.push([c[0] + dx, c[1] + dy, c[2] + dz]);
                }
            }
        }
        out
    }

    /// The cells the Voxel brush changes around `c`: its shape, and with Surface only the
    /// model's outside layer in it (Attach: the empty cells against the model; Erase and Paint:
    /// the voxels with an open face).
    pub fn voxel_cells(&self, file: &VoxFile, c: [i32; 3], axis: usize, attach: bool) -> Vec<[i32; 3]> {
        self.voxel_cells_in(file, c, axis, attach, None)
    }

    /// `voxel_cells` during a stroke: the surface is the model's as the stroke began, so one
    /// stroke adds or peels a single layer however long it is dragged over the same place.
    fn voxel_cells_in(&self, file: &VoxFile, c: [i32; 3], axis: usize, attach: bool, stroke: Option<&Stroke>) -> Vec<[i32; 3]> {
        self.on_surface(file, self.voxel_shape(c, axis), attach, stroke)
    }

    /// With Surface, only the model's outside layer among the brush's `cells`; else all of them.
    fn on_surface(&self, file: &VoxFile, cells: Vec<[i32; 3]>, attach: bool, stroke: Option<&Stroke>) -> Vec<[i32; 3]> {
        let Some(e) = self.editing.as_ref().filter(|_| self.opts.surface) else { return cells };
        let solid = |p: [i32; 3]| match stroke.and_then(|s| s.cells.get(&p)) {
            Some(&(old, _)) => old != 0,
            None => e.color_at(file, p) != 0,
        };
        crate::brush::surface_cells(cells, attach, &solid)
    }

    /// The tool a press uses: holding Shift swaps Attach and Erase for that stroke.
    pub fn tool_with(&self, swap: bool) -> Tool {
        match (swap, self.tool) {
            (true, Tool::Attach) => Tool::Erase,
            (true, Tool::Erase) => Tool::Attach,
            (_, t) => t,
        }
    }

    /// Put back the tool a Shift stroke swapped.
    fn end_swap(&mut self) {
        if let Some(t) = self.active.as_mut().and_then(|a| a.swapped_from.take()) {
            self.tool = t;
        }
    }

    /// What a region tool takes from the voxel under `t`: its colour (all of it, or the
    /// connected part), the whole connected piece, or the flat face clicked.
    pub fn region_at(&self, file: &VoxFile, t: Target) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let get = |p: [i32; 3]| e.color_at(file, p);
        match self.opts.region {
            RegionKind::Colour => self.region(file, t.hit),
            RegionKind::Volume => crate::brush::volume_region(e.size, t.hit, &get),
            RegionKind::Face => crate::brush::face_region(e.size, t.hit, t.normal, false, false, &get),
        }
    }

    /// The flat face region under `t`: neighbours in the face's plane that are open on the
    /// normal side, joined 4 or 8 ways, of the same colour (Colour) or any colour (Geo).
    fn face_region(&self, file: &VoxFile, t: Target) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let n = t.normal;
        let axes: Vec<usize> = (0..3).filter(|&i| n[i] == 0).collect();
        let from = e.color_at(file, t.hit);
        if from == 0 {
            return vec![];
        }
        let mut steps = vec![];
        for (k, &a) in axes.iter().enumerate() {
            for s in [-1, 1] {
                let mut d = [0; 3];
                d[a] = s;
                steps.push(d);
                if self.opts.face_eight {
                    if let Some(&b) = axes.get(k + 1) {
                        for u in [-1, 1] {
                            let mut d = [0; 3];
                            d[a] = s;
                            d[b] = u;
                            steps.push(d);
                        }
                    }
                }
            }
        }
        let mut seen = HashSet::from([t.hit]);
        let mut stack = vec![t.hit];
        while let Some(c) = stack.pop() {
            for d in &steps {
                let q = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
                let open = [q[0] + n[0], q[1] + n[1], q[2] + n[2]];
                let col = e.color_at(file, q);
                if col != 0 && (!self.opts.face_colour || col == from) && e.color_at(file, open) == 0 && seen.insert(q) {
                    stack.push(q);
                }
            }
            if seen.len() > 1 << 20 {
                break;
            }
        }
        seen.into_iter().collect()
    }

    /// The voxels a region tool picks from `p`: every voxel of its palette colour, or the
    /// connected voxels of that colour (touching faces).
    pub fn region(&self, file: &VoxFile, p: [i32; 3]) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let from = e.color_at(file, p);
        if from == 0 {
            return vec![];
        }
        if self.opts.same_colour {
            return file.models[e.model].voxels.iter().filter(|v| v[3] == from).map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
        }
        let mut seen = HashSet::from([p]);
        let mut stack = vec![p];
        while let Some(c) = stack.pop() {
            for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
                let q = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
                if e.color_at(file, q) == from && seen.insert(q) {
                    stack.push(q);
                }
            }
        }
        seen.into_iter().collect()
    }

    /// Where a local ray crosses the plane across `axis` at `at` (a cell centre or face).
    fn plane_point(o: [f64; 3], d: [f64; 3], axis: usize, at: f64) -> Option<[f64; 3]> {
        if d[axis].abs() < 1e-9 {
            return None;
        }
        let s = (at - o[axis]) / d[axis];
        (s > 0.0).then(|| [0, 1, 2].map(|i| o[i] + d[i] * s))
    }

    /// How far along the line from `p` in direction `n` the ray comes closest to it.
    fn along_line(o: [f64; 3], d: [f64; 3], p: [f64; 3], n: [f64; 3]) -> f64 {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let w = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
        let (a, b, c) = (dot(n, n), dot(n, d), dot(d, d));
        let (dd, e) = (dot(n, w), dot(d, w));
        let den = a * c - b * b;
        if den.abs() < 1e-9 {
            return 0.0;
        }
        (b * e - c * dd) / den
    }

    /// The cell under the pointer on the plane the stroke started on (across the start face's
    /// normal, through the start cell), so Box and Geometry shapes stay flat.
    fn on_start_plane(&self, a: &Active, ray: &LocalRay) -> [i32; 3] {
        let base = a.anchor;
        let ax = a.axis;
        match Self::plane_point(ray.o, ray.d, ax, base[ax] as f64 + 0.5) {
            Some(p) => {
                let mut c = p.map(|v| v.floor() as i32);
                c[ax] = base[ax];
                c
            }
            None => base,
        }
    }

    /// A shape from `a` to `b` in the plane across `axis` (both on it).
    fn geometry(&self, a: [i32; 3], b: [i32; 3], axis: usize) -> Vec<[i32; 3]> {
        let (u, v) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let at = |x: i32, y: i32| {
            let mut c = a;
            c[u] = x;
            c[v] = y;
            c
        };
        let mut out = vec![];
        match self.opts.shape {
            Shape::Line => {
                // Bresenham between the two cells.
                let (mut x, mut y) = (a[u], a[v]);
                let (dx, dy) = ((b[u] - x).abs(), -(b[v] - y).abs());
                let (sx, sy) = (if b[u] > x { 1 } else { -1 }, if b[v] > y { 1 } else { -1 });
                let mut err = dx + dy;
                loop {
                    out.push(at(x, y));
                    if x == b[u] && y == b[v] {
                        break;
                    }
                    let e2 = 2 * err;
                    if e2 >= dy {
                        err += dy;
                        x += sx;
                    }
                    if e2 <= dx {
                        err += dx;
                        y += sy;
                    }
                }
            }
            // From the centre: a square (the web app's shape); filled, or its outline.
            Shape::Rect if self.opts.from_centre => out = crate::brush::centre_cells(a, b, axis, false, self.opts.fill),
            Shape::Rect if self.opts.fill => out = crate::brush::filled_rect(a, b, axis),
            Shape::Circle if self.opts.fill => out = crate::brush::centre_cells(a, b, axis, true, true),
            Shape::Rect => {
                let (x0, x1) = (a[u].min(b[u]), a[u].max(b[u]));
                let (y0, y1) = (a[v].min(b[v]), a[v].max(b[v]));
                for x in x0..=x1 {
                    out.push(at(x, y0));
                    out.push(at(x, y1));
                }
                for y in y0..=y1 {
                    out.push(at(x0, y));
                    out.push(at(x1, y));
                }
            }
            Shape::Circle => {
                // Centred on where the drag started, through where it is now.
                let r = (((b[u] - a[u]).pow(2) + (b[v] - a[v]).pow(2)) as f64).sqrt();
                let steps = ((r * 8.0).ceil() as i32).max(8);
                for k in 0..steps {
                    let t = k as f64 / steps as f64 * std::f64::consts::TAU;
                    out.push(at(a[u] + (r * t.cos()).round() as i32, a[v] + (r * t.sin()).round() as i32));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Lay plane cells onto the model as seen from the camera (Geometry's Project line): each
    /// cell becomes the voxel (Paint, Erase) or the space on it (Attach) that the camera sees there.
    fn project(&self, file: &VoxFile, cells: &[[i32; 3]], ray: &LocalRay) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let hi = [e.size[0] - 1, e.size[1] - 1, e.size[2] - 1];
        let mut out = vec![];
        for c in cells {
            let centre = c.map(|v| v as f64 + 0.5);
            let (o, d) = if ray.ortho {
                ([0, 1, 2].map(|i| centre[i] - ray.d[i] * 4096.0), ray.d)
            } else {
                let d = [0, 1, 2].map(|i| centre[i] - ray.o[i]);
                let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
                (ray.o, d.map(|v| v / l))
            };
            if let Some((hit, normal)) = march(o, d, [0; 3], hi, |q| e.color_at(file, q) != 0) {
                out.push(self.pos(&Target { hit, normal }));
            }
        }
        out.sort();
        out.dedup();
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

    /// The copied pattern, sitting on (Attach) or sunk into (Paint, Erase) the face at `t`.
    fn pattern_cells(&self, t: Target) -> Vec<([i32; 3], u8)> {
        let Some(clip) = &self.clip else { return vec![] };
        let pat = clip.rotated(self.pattern_rot);
        let size = pat.size();
        let ax = (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
        let base = self.pos(&t);
        let mut off = [0; 3];
        for a in (0..3).filter(|&a| a != ax) {
            off[a] = base[a] - size[a] / 2;
        }
        let outwards = (t.normal[ax] > 0) == (self.tool == Tool::Attach);
        off[ax] = if outwards { base[ax] } else { base[ax] - size[ax] + 1 };
        pat.cells
            .iter()
            .map(|(p, c)| ([p[0] + off[0], p[1] + off[1], p[2] + off[2]], if self.tool == Tool::Erase { 0 } else if self.pattern_brush_colour { self.color } else { *c }))
            .collect()
    }

    /// What a drawing stroke covers from its start to now (before mirroring).
    fn stroke_cells(&self, file: &VoxFile, a: &Active, t: Option<Target>, ray: &LocalRay) -> Vec<([i32; 3], u8)> {
        let Some(e) = &self.editing else { return vec![] };
        let start = a.start;
        let ax = a.axis;
        let cells: Vec<[i32; 3]> = match self.brush {
            Brush::Voxel => match t {
                Some(t) => self.voxel_cells_in(file, self.pos(&t), (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2), self.tool == Tool::Attach, Some(&a.stroke)),
                None => vec![],
            },
            Brush::Box => {
                let (p, q) = (a.anchor, self.on_start_plane(a, ray));
                let lo = [0, 1, 2].map(|i| p[i].min(q[i]));
                let hi = [0, 1, 2].map(|i| p[i].max(q[i]));
                let mut v = vec![];
                for z in lo[2]..=hi[2] {
                    for y in lo[1]..=hi[1] {
                        for x in lo[0]..=hi[0] {
                            v.push([x, y, z]);
                        }
                    }
                }
                v
            }
            Brush::Geometry => {
                let shape = self.geometry(a.anchor, self.on_start_plane(a, ray), ax);
                if self.opts.project {
                    self.project(file, &shape, ray)
                } else {
                    shape
                }
            }
            Brush::Face => {
                if start.hit[2] < 0 {
                    // The empty floor: the whole bottom layer, Attach only.
                    if self.tool != Tool::Attach {
                        return vec![];
                    }
                    (0..e.size[1]).flat_map(|y| (0..e.size[0]).map(move |x| [x, y, 0])).collect()
                } else {
                    let region = self.face_region(file, start);
                    let n = start.normal;
                    let depth = Self::face_depth(a, ray);
                    let mut v = vec![];
                    match self.tool {
                        // Extrude outwards by the drag.
                        Tool::Attach => {
                            for k in 1..=depth {
                                v.extend(region.iter().map(|c| [c[0] + n[0] * k, c[1] + n[1] * k, c[2] + n[2] * k]));
                            }
                        }
                        // Dig in by the drag.
                        Tool::Erase => {
                            for k in 0..depth {
                                v.extend(region.iter().map(|c| [c[0] - n[0] * k, c[1] - n[1] * k, c[2] - n[2] * k]));
                            }
                        }
                        _ => v = region,
                    }
                    v
                }
            }
            Brush::Pattern => {
                let mut out = match t {
                    Some(t) => self.pattern_cells(t),
                    None => vec![],
                };
                self.mirror_cells(e, &mut out);
                // Each stamped cell keeps its own colour along the row.
                return crate::brush::axis_cells(e.size, out, self.axis_repeat, false);
            }
        };
        self.finish_cells(cells)
    }

    /// How far the Face brush reaches: how far the drag has gone along the face's normal.
    fn face_depth(a: &Active, ray: &LocalRay) -> i32 {
        let n = a.start.normal.map(|v| v as f64);
        let mid = [0, 1, 2].map(|i| a.start.hit[i] as f64 + 0.5 + n[i] * 0.5);
        (Self::along_line(ray.o, ray.d, mid, n).abs().ceil() as i32).clamp(1, 256)
    }

    /// A brush's cells in the brush colour, mirrored and repeated along the axes chosen.
    fn finish_cells(&self, mut cells: Vec<[i32; 3]>) -> Vec<([i32; 3], u8)> {
        let Some(e) = &self.editing else { return vec![] };
        let ink = self.ink();
        // Keep what's inside the model; along a repeated axis a cell past the edge still fills
        // its row (Attach on the model's top with Z on fills the columns under it).
        cells.retain(|c| (0..3).all(|i| self.axis_repeat[i] || (c[i] >= 0 && c[i] < e.size[i])));
        let mut out: Vec<([i32; 3], u8)> = cells.into_iter().map(|c| (c, ink)).collect();
        self.mirror_cells(e, &mut out);
        crate::brush::axis_cells(e.size, out, self.axis_repeat, true)
    }

    /// Apply cells to the edited model, recording them in `stroke`. With `force` every cell is
    /// set; otherwise Attach only fills empty cells and Erase / Paint only touch voxels.
    fn apply(&mut self, file: &mut VoxFile, cells: &[([i32; 3], u8)], stroke: &mut Stroke, force: bool) -> Option<([i32; 3], [i32; 3])> {
        let tool = self.tool;
        let e = self.editing.as_mut()?;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for &(c, v) in cells {
            let cur = e.color_at(file, c);
            let ok = force
                || match tool {
                    Tool::Attach => cur == 0,
                    Tool::Erase | Tool::Paint | Tool::RegionRemove | Tool::RegionReplace => cur != 0,
                    _ => false,
                };
            if !ok {
                continue;
            }
            if let Some(old) = e.set(file, c, v) {
                if old != v {
                    stroke.cells.entry(c).and_modify(|x| x.1 = v).or_insert((old, v));
                    for i in 0..3 {
                        lo[i] = lo[i].min(c[i]);
                        hi[i] = hi[i].max(c[i]);
                    }
                }
            }
        }
        (lo[0] != i32::MAX).then_some((lo, hi))
    }

    /// Put cells back to the colours they had when the stroke started (for live previews).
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

    /// `refresh` for several models at once: each placement is looked at once and the grid put
    /// right in one go, however many models there are.
    fn refresh_all(baker: &mut SceneBaker, regions: Vec<(usize, [i32; 3], [i32; 3])>) -> Vec<GridBox> {
        let by_model: HashMap<usize, ([i32; 3], [i32; 3])> = regions.into_iter().map(|(m, lo, hi)| (m, (lo, hi))).collect();
        let boxes: Vec<GridBox> = baker
            .placed()
            .iter()
            .filter_map(|p| {
                let (lo, hi) = *by_model.get(&p.model)?;
                let (a, b) = local_box_world(&baker.file, p, lo, hi);
                baker.grid_box(a, b)
            })
            .collect();
        if boxes.is_empty() { vec![] } else { baker.refresh(&boxes) }
    }

    fn union(a: Option<([i32; 3], [i32; 3])>, b: Option<([i32; 3], [i32; 3])>) -> Option<([i32; 3], [i32; 3])> {
        match (a, b) {
            (Some(a), Some(b)) => Some(([0, 1, 2].map(|i| a.0[i].min(b.0[i])), [0, 1, 2].map(|i| a.1[i].max(b.1[i])))),
            (a, None) => a,
            (None, b) => b,
        }
    }

    /// The colours under a floating selection (see `floating`): empty when nothing floats, or the
    /// selection has changed since (some floating cell is no longer selected).
    fn under(&self) -> HashMap<[i32; 3], u8> {
        match &self.floating {
            Some(f) if !self.selection.is_empty() && f.keys().all(|p| self.selection.contains(p)) => f.clone(),
            _ => HashMap::new(),
        }
    }

    /// Whether the selection floats over the model (pasted, or moved or flipped since selected).
    #[cfg(test)]
    pub fn is_floating(&self) -> bool {
        !self.under().is_empty()
    }

    /// Change the selection by `cells` from what it was when the stroke started.
    fn select_into(&mut self, base: &HashSet<[i32; 3]>, cells: impl IntoIterator<Item = [i32; 3]>, mods: Mods, file: &VoxFile) {
        let Some(e) = &self.editing else { return };
        if !(mods.add || mods.remove) {
            // A new selection: whatever floated stays where it is.
            self.floating = None;
        }
        let mut sel = if mods.add || mods.remove { base.clone() } else { HashSet::new() };
        for c in cells {
            if e.color_at(file, c) == 0 {
                continue;
            }
            if mods.remove {
                sel.remove(&c);
            } else {
                sel.insert(c);
            }
        }
        self.selection = sel;
        self.version += 1;
    }

    /// Marquee Box: everything inside the rectangle on the start face, all the way through.
    fn through_box(&self, a: [i32; 3], b: [i32; 3], axis: usize) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let lo = [0, 1, 2].map(|i| if i == axis { 0 } else { a[i].min(b[i]).max(0) });
        let hi = [0, 1, 2].map(|i| if i == axis { e.size[i] - 1 } else { a[i].max(b[i]).min(e.size[i] - 1) });
        let mut out = vec![];
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    out.push([x, y, z]);
                }
            }
        }
        out
    }

    /// The voxels a Transform works on (the selection, or the whole model), with their colours.
    fn transform_content(&self, file: &VoxFile) -> Vec<([i32; 3], u8)> {
        let Some(e) = &self.editing else { return vec![] };
        file.models[e.model]
            .voxels
            .iter()
            .map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3]))
            .filter(|(p, _)| self.selection.is_empty() || self.selection.contains(p))
            .collect()
    }

    /// How far a Transform has been dragged: voxels along each axis (Move, Scale), or quarter
    /// turns first (Rotate).
    fn transform_amount(&self, a: &Active, ray: &LocalRay, mods: Mods) -> [i32; 3] {
        let ax = a.axis;
        let n = a.start.normal.map(|v| v as f64);
        let mid = [0, 1, 2].map(|i| a.start.hit[i] as f64 + 0.5 + n[i] * 0.5);
        let (from, to) = (Self::plane_point(a.ray0.o, a.ray0.d, ax, mid[ax]), Self::plane_point(ray.o, ray.d, ax, mid[ax]));
        if self.opts.transform == TransformKind::Rotate {
            // By how far the pointer has gone round the content's middle.
            if a.content.is_empty() {
                return [0; 3];
            }
            let (u, w) = crate::brush::across(ax);
            // (Twice the middle.)
            let c2 = |i: usize| (a.content.iter().map(|c| c.0[i]).min().unwrap() + a.content.iter().map(|c| c.0[i]).max().unwrap()) as f64;
            let (cu, cw) = (c2(u), c2(w));
            let ang = |p: [f64; 3]| (p[w] - cw / 2.0 - 0.5).atan2(p[u] - cu / 2.0 - 0.5);
            let (Some(from), Some(to)) = (from, to) else { return [0; 3] };
            let mut d = ang(to) - ang(from);
            while d > std::f64::consts::PI {
                d -= std::f64::consts::TAU;
            }
            while d < -std::f64::consts::PI {
                d += std::f64::consts::TAU;
            }
            return [((d / std::f64::consts::FRAC_PI_2).round() as i32).rem_euclid(4), 0, 0];
        }
        // Drag in the start face's plane, or with Shift along its normal.
        let mut off = [0i32; 3];
        if mods.axis {
            off[ax] = Self::along_line(ray.o, ray.d, mid, [0, 1, 2].map(|i| if i == ax { 1.0 } else { 0.0 })).round() as i32;
        } else if let (Some(p0), Some(p1)) = (from, to) {
            for i in (0..3).filter(|&i| i != ax) {
                off[i] = (p1[i] - p0[i]).round() as i32;
            }
        }
        off
    }

    /// Where the Transform puts its content for the drag so far: (cell, colour) pairs, already
    /// inside the model (Move wraps round the edges, the others clip).
    fn transformed(&self, a: &Active, ray: &LocalRay, mods: Mods) -> Vec<([i32; 3], u8)> {
        let Some(e) = &self.editing else { return vec![] };
        let content = &a.content;
        if content.is_empty() {
            return vec![];
        }
        let ax = a.axis;
        let off = self.transform_amount(a, ray, mods);
        let lo = [0, 1, 2].map(|i| content.iter().map(|c| c.0[i]).min().unwrap());
        let hi = [0, 1, 2].map(|i| content.iter().map(|c| c.0[i]).max().unwrap());
        let size = e.size;
        let wrap = |c: [i32; 3]| [0, 1, 2].map(|i| c[i].rem_euclid(size[i]));
        let inside = |c: &[i32; 3]| (0..3).all(|i| c[i] >= 0 && c[i] < size[i]);
        let mut out: Vec<([i32; 3], u8)> = match self.opts.transform {
            TransformKind::Move => {
                // Moving always loops round the model's edges on the axes it moves along, as
                // MagicaVoxel's move does.
                let _ = mods.looped;
                let looped = true;
                content
                    .iter()
                    .map(|&(c, v)| {
                        let q = [c[0] + off[0], c[1] + off[1], c[2] + off[2]];
                        (if looped { wrap(q) } else { q }, v)
                    })
                    .collect()
            }
            TransformKind::Scale => {
                // Stretch the content's box by the drag (Shift: from both sides), nearest cell.
                let two = mods.two_sided;
                let ext = [0, 1, 2].map(|i| hi[i] - lo[i] + 1);
                let new_ext = [0, 1, 2].map(|i| (ext[i] + if two { 2 * off[i] } else { off[i] }).max(1));
                let new_lo = [0, 1, 2].map(|i| if two { lo[i] - off[i] } else { lo[i] });
                let src: HashMap<[i32; 3], u8> = content.iter().copied().collect();
                let mut v = vec![];
                for z in 0..new_ext[2] {
                    for y in 0..new_ext[1] {
                        for x in 0..new_ext[0] {
                            let q = [x, y, z];
                            let from = [0, 1, 2].map(|i| lo[i] + q[i] * ext[i] / new_ext[i]);
                            if let Some(&c) = src.get(&from) {
                                v.push(([new_lo[0] + x, new_lo[1] + y, new_lo[2] + z], c));
                            }
                        }
                    }
                }
                v
            }
            TransformKind::Rotate => {
                // Quarter turns about the face's axis, through the content's middle, by how far the
                // pointer has gone round it.
                let (u, w) = match ax {
                    0 => (1, 2),
                    1 => (0, 2),
                    _ => (0, 1),
                };
                let c2 = [0, 1, 2].map(|i| lo[i] + hi[i]); // twice the middle
                let turns = off[0];
                content
                    .iter()
                    .map(|&(c, v)| {
                        // In doubled coordinates about the middle, so odd sizes turn in place.
                        let (mut x, mut y) = (2 * c[u] - c2[u], 2 * c[w] - c2[w]);
                        for _ in 0..turns {
                            (x, y) = (-y, x);
                        }
                        let mut q = c;
                        q[u] = (x + c2[u]).div_euclid(2);
                        q[w] = (y + c2[w]).div_euclid(2);
                        (q, v)
                    })
                    .collect()
            }
        };
        out.retain(|(c, _)| inside(c));
        out
    }

    /// Pointer pressed on `t` (None: off the model, which only Marquee Rect uses, in the view).
    pub fn press(&mut self, baker: &mut SceneBaker, t: Target, ray: Ray, mods: Mods) -> Vec<GridBox> {
        let Some(model) = self.editing.as_ref().map(|e| e.model) else { return vec![] };
        let Some(ray) = self.local_ray(baker, ray) else { return vec![] };
        let file = &baker.file;
        let axis = (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
        // Shift: Attach erases and Erase attaches until the stroke ends (`end_swap`).
        let swapped_from = (mods.swap && self.tool_with(true) != self.tool).then_some(self.tool);
        self.tool = self.tool_with(mods.swap);
        let anchor = if self.tool.draws() { self.pos(&t) } else { t.hit };
        let mut active = Active {
            stroke: Stroke { model, cells: HashMap::new() },
            start: t,
            axis,
            anchor,
            ray0: ray,
            base: self.selection.clone(),
            content: vec![],
            under: HashMap::new(),
            swapped_from,
            last: None,
            drawn: None,
        };
        match self.tool {
            Tool::Pick => {
                if let Some(e) = &self.editing {
                    let c = e.color_at(file, t.hit);
                    if c != 0 {
                        self.color = c;
                    }
                }
                return vec![];
            }
            Tool::RegionSelect => {
                let r = self.region_at(file, t);
                let base = active.base.clone();
                self.select_into(&base, r, mods, &baker.file);
                return vec![];
            }
            Tool::Marquee => {
                match self.opts.marquee {
                    MarqueeKind::Brush => {
                        let cells = self.voxel_shape(t.hit, axis);
                        let base = active.base.clone();
                        self.select_into(&base, cells, mods, &baker.file);
                        // Keep adding as the brush moves.
                        active.base = self.selection.clone();
                    }
                    MarqueeKind::Box => {
                        let cells = self.through_box(t.hit, t.hit, axis);
                        let base = active.base.clone();
                        self.select_into(&base, cells, mods, &baker.file);
                    }
                    MarqueeKind::Rect => {}
                }
                self.active = Some(active);
                return vec![];
            }
            Tool::RegionRemove | Tool::RegionReplace => {
                let ink = if self.tool == Tool::RegionRemove { 0 } else { self.color };
                let cells: Vec<([i32; 3], u8)> = self.region_at(file, t).into_iter().map(|c| (c, ink)).collect();
                let changed = self.apply(&mut baker.file, &cells, &mut active.stroke, false);
                self.active = Some(active);
                self.release();
                return self.after(baker, model, changed);
            }
            Tool::Transform => {
                active.content = self.transform_content(file);
                if !active.base.is_empty() {
                    active.under = self.under();
                }
                self.active = Some(active);
                return vec![];
            }
            Tool::Attach | Tool::Erase | Tool::Paint => {}
        }
        let cells = self.stroke_cells(file, &active, Some(t), &ray);
        let changed = self.apply(&mut baker.file, &cells, &mut active.stroke, false);
        self.active = Some(active);
        self.after_cells(baker, model, changed, &mut cells.iter().map(|c| c.0))
    }

    /// Pointer dragged: `t` is what it's over now (if anything; only the brushes that keep going
    /// look at it, and a drag on screen gives them its whole path: `drag_path`).
    pub fn drag(&mut self, baker: &mut SceneBaker, t: Option<Target>, ray: Ray, mods: Mods) -> Vec<GridBox> {
        if self.sweeps() {
            return self.sweep(baker, t.as_slice(), mods);
        }
        let Some(mut active) = self.active.take() else { return vec![] };
        let Some(ray) = self.local_ray(baker, ray) else {
            self.active = Some(active);
            return vec![];
        };
        // Only a move that changes the shape draws it again.
        let drawn = self.drawn(&active, &ray, mods);
        if active.drawn.as_ref() == Some(&drawn) {
            self.active = Some(active);
            return vec![];
        }
        active.drawn = Some(drawn);
        let model = active.stroke.model;
        let mut changed = None;
        // What it changed so far, which is put back first.
        let before: Vec<[i32; 3]> = active.stroke.cells.keys().copied().collect();
        match self.tool {
            Tool::Marquee => {
                match self.opts.marquee {
                    MarqueeKind::Box => {
                        let q = self.on_start_plane(&active, &ray);
                        let cells = self.through_box(active.anchor, q, active.axis);
                        let base = active.base.clone();
                        self.select_into(&base, cells, mods, &baker.file);
                    }
                    // (Brush keeps going: `sweep`.)
                    MarqueeKind::Rect | MarqueeKind::Brush => {}
                }
                self.active = Some(active);
                return vec![];
            }
            Tool::Transform => {
                changed = self.revert(&mut baker.file, &mut active.stroke);
                let moved = self.transformed(&active, &ray, mods);
                // Take the content out (a floating selection puts back what was under it), then
                // put it where it goes. A moved selection floats: what it lands on comes back
                // when it moves off again, until something else is selected.
                let out: Vec<([i32; 3], u8)> = active.content.iter().map(|&(c, _)| (c, active.under.get(&c).copied().unwrap_or(0))).collect();
                changed = Self::union(changed, self.apply(&mut baker.file, &out, &mut active.stroke, true));
                if !active.base.is_empty() {
                    let e = self.editing.as_ref().unwrap();
                    self.float_next = Some(moved.iter().map(|&(c, _)| (c, e.color_at(&baker.file, c))).collect());
                }
                changed = Self::union(changed, self.apply(&mut baker.file, &moved, &mut active.stroke, true));
                if !active.base.is_empty() {
                    self.selection = moved.iter().map(|c| c.0).collect();
                    self.version += 1;
                }
            }
            Tool::Attach | Tool::Erase | Tool::Paint => {
                // Reshaped from the start each time.
                changed = self.revert(&mut baker.file, &mut active.stroke);
                let cells = self.stroke_cells(&baker.file, &active, None, &ray);
                changed = Self::union(changed, self.apply(&mut baker.file, &cells, &mut active.stroke, false));
            }
            _ => {}
        }
        let now: Vec<[i32; 3]> = active.stroke.cells.keys().copied().collect();
        self.active = Some(active);
        self.after_cells(baker, model, changed, &mut before.into_iter().chain(now))
    }

    /// The cells the brush would touch at `t` (for drawing a preview of patterns).
    pub fn brush_cells(&self, _file: &VoxFile, t: Target) -> Vec<[i32; 3]> {
        let Some(e) = &self.editing else { return vec![] };
        let mut out = self.pattern_cells(t);
        self.mirror_cells(e, &mut out);
        out.into_iter().map(|c| c.0).collect()
    }

    /// A world ray in the edited model's coordinates.
    fn local_ray(&self, baker: &SceneBaker, ray: Ray) -> Option<LocalRay> {
        let p = self.edit_placement(baker)?;
        let (o, d) = ray_to_local(&baker.file, &p, ray.o, ray.d);
        Some(LocalRay { o, d, ortho: ray.ortho })
    }

    /// Select every voxel in a set (Marquee Rect, from the view), from the selection before.
    pub fn select_cells(&mut self, file: &VoxFile, base: &HashSet<[i32; 3]>, cells: Vec<[i32; 3]>, mods: Mods) {
        self.select_into(base, cells, mods, file);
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

    /// Ctrl+V while editing: the copied voxels go into the edited model where they were copied
    /// from (moved in to fit if they'd stick out), as one undo step, and become the selection,
    /// floating: they cover what's there until moved, and it comes back as they move off it.
    /// Returns how many were pasted.
    pub fn paste_in_place(&mut self, baker: &mut SceneBaker) -> (usize, Vec<GridBox>) {
        let (Some(clip), Some(e)) = (&self.clip, &self.editing) else { return (0, vec![]) };
        let (model, size) = (e.model, e.size);
        let cs = clip.size();
        let at = [0, 1, 2].map(|i| clip.origin[i].min(size[i] - cs[i]).max(0));
        let cells: Vec<([i32; 3], u8)> = clip.cells.iter().map(|&(p, c)| ([p[0] + at[0], p[1] + at[1], p[2] + at[2]], c)).filter(|(p, _)| (0..3).all(|i| p[i] >= 0 && p[i] < size[i])).collect();
        if cells.is_empty() {
            return (0, vec![]);
        }
        let under: HashMap<[i32; 3], u8> = cells.iter().map(|&(p, _)| (p, e.color_at(&baker.file, p))).collect();
        let mut stroke = Stroke { model, cells: HashMap::new() };
        let changed = self.apply(&mut baker.file, &cells, &mut stroke, true);
        if !stroke.cells.is_empty() {
            self.push(Step::Voxels(stroke), "Paste voxels");
        }
        self.selection = cells.iter().map(|c| c.0).collect();
        self.floating = Some(under);
        self.version += 1;
        let n = cells.len();
        let boxes = match changed {
            Some(_) => self.after(baker, model, changed),
            None => vec![],
        };
        (n, boxes)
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
        // Moving or flipping a selection: what was under it (if it floated) comes back, and it
        // floats where it lands (see `floating`).
        let under = self.under();
        let revealed = |q: [i32; 3]| if sel.contains(&q) { under.get(&q).copied().unwrap_or(0) } else { get(q) };
        let mut float_after: Option<HashMap<[i32; 3], u8>> = None;
        let mut sel_after: Option<HashSet<[i32; 3]>> = None;
        match cmd {
            Command::Fill => cells.extend(all().filter(|p| in_box(p) && get(*p) == 0).map(|p| (p, self.color))),
            Command::Clear => cells.extend(all().filter(|p| picked(p) && get(*p) != 0).map(|p| (p, 0))),
            Command::PaintAll => cells.extend(all().filter(|p| picked(p) && get(*p) != 0).map(|p| (p, self.color))),
            Command::Flip(a) if !sel.is_empty() => {
                // Just the selection, mirrored inside its own box.
                let mut out: HashMap<[i32; 3], u8> = sel.iter().map(|&p| (p, under.get(&p).copied().unwrap_or(0))).collect();
                let mut next = HashMap::new();
                let mut new_sel = HashSet::new();
                for &p in sel {
                    let mut q = p;
                    q[a] = slo[a] + shi[a] - p[a];
                    new_sel.insert(q);
                    let c = get(p);
                    if c != 0 {
                        next.insert(q, revealed(q));
                        out.insert(q, c);
                    }
                }
                cells.extend(out);
                float_after = Some(next);
                sel_after = Some(new_sel);
            }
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
            Command::Shift(d) => {
                let wrap = |p: [i32; 3]| [0, 1, 2].map(|i| p[i].rem_euclid(size[i]));
                if sel.is_empty() {
                    cells.extend(all().map(|p| (p, get(wrap([p[0] - d[0], p[1] - d[1], p[2] - d[2]])))));
                } else {
                    let mut out: HashMap<[i32; 3], u8> = sel.iter().map(|&p| (p, under.get(&p).copied().unwrap_or(0))).collect();
                    let mut next = HashMap::new();
                    for &p in sel {
                        let c = get(p);
                        if c != 0 {
                            let q = wrap([p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
                            next.insert(q, revealed(q));
                            out.insert(q, c);
                        }
                    }
                    cells.extend(out);
                    float_after = Some(next);
                }
            }
            Command::Hollow => {
                let solid = |p: [i32; 3]| (0..3).all(|i| p[i] >= 0 && p[i] < size[i]) && get(p) != 0;
                cells.extend(all().filter(|&p| {
                    picked(&p) && get(p) != 0 && [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]].iter().all(|d| solid([p[0] + d[0], p[1] + d[1], p[2] + d[2]]))
                }).map(|p| (p, 0)));
            }
        }
        cells.retain(|&(p, c)| get(p) != c);
        if let Some(s) = sel_after {
            if s != self.selection {
                self.selection = s;
                self.version += 1;
            }
        }
        if float_after.is_some() {
            self.floating = float_after;
        }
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
        self.push(Step::Voxels(stroke), history::command_label(cmd));
        if cmd == Command::Clear {
            self.selection.clear();
        }
        if let Command::Shift(d) = cmd {
            // The selection moves with what it holds.
            self.selection = self.selection.iter().map(|p| [0, 1, 2].map(|i| (p[i] + d[i]).rem_euclid(size[i]))).collect();
            self.version += 1;
        }
        self.after(baker, model, Some(([0; 3], [size[0] - 1, size[1] - 1, size[2] - 1])))
    }

    pub fn release(&mut self) {
        let label = self.stroke_label();
        self.end_swap();
        let next = self.float_next.take();
        if let Some(a) = self.active.take() {
            if let Some(next) = next.filter(|_| !a.stroke.cells.is_empty()) {
                self.floating = Some(next);
            }
            if !a.stroke.cells.is_empty() {
                self.push(Step::Voxels(a.stroke), label);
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
        // A History jump puts the grid right once, at the end (edit/history.rs `run_steps`).
        if let Some(d) = &mut self.hist.deferred {
            d.push((model, lo, hi));
            return vec![];
        }
        Self::refresh(baker, model, lo, hi)
    }

    fn replay(&mut self, baker: &mut SceneBaker, stroke: &Stroke, forward: bool) -> Vec<GridBox> {
        // Edits can be undone after leaving the model, so index it temporarily if needed.
        let m = stroke.model;
        let file = &mut baker.file;
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        // Where the stroke's cells are in the model's list (only those: a stroke is usually
        // small and the model big, and History jumps replay many strokes).
        let mut index: HashMap<[i32; 3], usize> = HashMap::with_capacity(stroke.cells.len());
        for (k, v) in file.models[m].voxels.iter().enumerate() {
            let p = [v[0] as i32, v[1] as i32, v[2] as i32];
            if stroke.cells.contains_key(&p) {
                index.insert(p, k);
            }
        }
        for (&c, &(old, new)) in &stroke.cells {
            let v = if forward { new } else { old };
            let voxels = &mut file.models[m].voxels;
            match (index.get(&c).copied(), v) {
                (Some(k), 0) => {
                    voxels.swap_remove(k);
                    index.remove(&c);
                    if k < voxels.len() {
                        let w = voxels[k];
                        let p = [w[0] as i32, w[1] as i32, w[2] as i32];
                        if index.contains_key(&p) {
                            index.insert(p, k);
                        }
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
        self.push(Step::Voxels(stroke), "Set voxels");
        (boxes, n)
    }

    /// Record a whole-model change (e.g. a resize) with the scene graph around it, for undo.
    pub fn commit_model(&mut self, before: Snapshot, model: usize, model_before: Model, file: &VoxFile) {
        let after = file.models[model].clone();
        self.push(Step::Graph(GraphStep { before: before.nodes, after: file.nodes.clone(), models_before: before.models, added: vec![], model: Some((model, model_before, after)) }), "Change model");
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
    /// world. `anchor` says where the room goes: evenly on both sides (Centre, the default), or
    /// on the far sides (Corner). Every object using the model stays put. Undoable.
    pub fn resize(&mut self, baker: &mut SceneBaker, size: [i32; 3], anchor: crate::selection::Anchor) -> bool {
        let Some(e) = &self.editing else { return false };
        let size = size.map(|v| v.clamp(1, 256));
        let (node, m, old) = (e.node, e.model, e.size);
        if size == old {
            return false;
        }
        let snap = self.snapshot(&baker.file);
        let before = baker.file.models[m].clone();
        let file = &mut baker.file;
        crate::objects::resize_model(file, m, size, crate::selection::anchor_offset(anchor, old, size));
        let after = file.models[m].clone();
        self.push(Step::Graph(GraphStep { before: snap.nodes, after: file.nodes.clone(), models_before: snap.models, added: vec![], model: Some((m, before, after)) }), "Resize model");
        self.changed_graph = true;
        self.changed_models.insert(m);
        self.version += 1;
        // Index the voxels at the new size.
        self.editing = None;
        self.start_editing(baker, node);
        true
    }

    /// The open turn's angles and smoothing for the model being edited, if its turn is still open.
    pub fn open_turn(&self, file: &VoxFile) -> Option<([f64; 3], bool)> {
        let e = self.editing.as_ref()?;
        let t = self.turns.get(&e.model)?;
        let m = &file.models[e.model];
        (t.result == crate::turn::fingerprint(m.size, &m.voxels)).then_some((t.angles, t.smooth))
    }

    /// Turn the selection (or, with none, the whole model) by any angle, worked out from the
    /// voxels as they were before the first turn while the turn stays open. Undoable.
    /// A turn is being dragged (its undo step not recorded yet).
    pub fn turning(&self) -> bool {
        self.turn_live.is_some()
    }

    /// `live`: part of a drag (the angle fields or the rotate rings): the model changes but the
    /// undo step waits for the drag to end, a final call with `live` false.
    /// Returns None when there was nothing to turn, Some(boxes) for the grid regions to upload,
    /// or Some(None) when the model changed size (the scene needs rebuilding).
    pub fn turn(&mut self, baker: &mut SceneBaker, angles: [f64; 3], smooth: bool, live: bool) -> Option<Option<Vec<GridBox>>> {
        use crate::turn::{fingerprint, Turn};
        let Some(e) = &self.editing else { return None };
        let (node, m) = (e.node, e.model);
        let model = &baker.file.models[m];
        let open = self.turns.get(&m).filter(|t| t.result == fingerprint(model.size, &model.voxels)).cloned();
        let mut t = match open {
            Some(t) => t,
            None => {
                let before: Vec<[i32; 4]> = model.voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32]).collect();
                let whole = self.selection.is_empty();
                let base: Vec<[i32; 3]> = if whole { before.iter().map(|v| [v[0], v[1], v[2]]).collect() } else { before.iter().map(|v| [v[0], v[1], v[2]]).filter(|p| self.selection.contains(p)).collect() };
                if base.is_empty() {
                    return None;
                }
                Turn { model: m, angles: [0.0; 3], smooth, whole, size: model.size, before, base, result: 0 }
            }
        };
        let out = crate::turn::turn(&t, angles, smooth);
        if self.turn_live.is_none() {
            self.turn_live = Some((self.snapshot(&baker.file), baker.file.models[m].clone()));
        }
        let same_size = baker.file.models[m].size == out.size;
        baker.file.models[m].size = out.size;
        baker.file.models[m].voxels = out.voxels;
        let after = baker.file.models[m].clone();
        if !live {
            let (snap, before) = self.turn_live.take().unwrap();
            self.push(Step::Graph(GraphStep { before: snap.nodes, after: baker.file.nodes.clone(), models_before: snap.models, added: vec![], model: Some((m, before, after.clone())) }), "Turn voxels");
        }
        self.changed_graph = true;
        self.changed_models.insert(m);
        self.version += 1;
        t.angles = angles;
        t.smooth = smooth;
        t.result = fingerprint(after.size, &after.voxels);
        let whole = t.whole;
        self.turns.insert(m, t);
        self.editing = None;
        self.start_editing(baker, node);
        if !whole {
            self.selection = out.landed.into_iter().collect();
        }
        let s = after.size;
        Some(same_size.then(|| Self::refresh(baker, m, [0; 3], [s[0] - 1, s[1] - 1, s[2] - 1])))
    }

    /// After changing the scene graph: record it for undo.
    pub fn commit_graph(&mut self, before: Snapshot, file: &VoxFile) {
        self.push(
            Step::Graph(GraphStep {
                before: before.nodes,
                after: file.nodes.clone(),
                models_before: before.models,
                added: file.models[before.models.min(file.models.len())..].to_vec(),
                model: None,
            }),
            "Change objects",
        );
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
        if let (false, Some(Step::Palette(p))) = (self.palette_sealed, self.undo.last_mut().map(|e| &mut e.step)) {
            if p.index == index && self.redo.is_empty() {
                p.after = after;
                self.version += 1;
                return;
            }
        }
        let label = if before.1 != after.1 { format!("Set material {index}") } else { format!("Set colour {index}") };
        self.push(Step::Palette(PaletteStep { index, before, after }), label);
        self.palette_sealed = false;
        self.version += 1;
    }

    /// Change several palette entries as one undo step (none when nothing changes). Pushed as one
    /// step, not joined afterwards, so a whole palette can't push older steps off the history.
    pub fn set_palettes(&mut self, file: &mut VoxFile, entries: Vec<(u8, [u8; 4], Option<magic_prism::vox::Dict>)>) {
        let mut steps = self.change_entries(file, entries);
        let label = match steps.as_slice() {
            [] => return,
            [Step::Palette(p)] if p.before.1 != p.after.1 => format!("Set material {}", p.index),
            [Step::Palette(p)] => format!("Set colour {}", p.index),
            many => format!("Set {} colours", many.len()),
        };
        let step = if steps.len() == 1 { steps.remove(0) } else { Step::Multi(steps) };
        self.push(step, label);
        self.version += 1;
    }

    /// Change palette entries; returns a step for each that changed, not pushed.
    fn change_entries(&mut self, file: &mut VoxFile, entries: Vec<(u8, [u8; 4], Option<magic_prism::vox::Dict>)>) -> Vec<Step> {
        let mut steps = vec![];
        for (i, color, material) in entries.into_iter().filter(|e| e.0 > 0) {
            let index = i as usize;
            let before = (file.palette[index], file.materials.get(&(i as i32)).cloned());
            let after = (color, material);
            if before == after {
                continue;
            }
            file.palette[index] = color;
            match &after.1 {
                Some(m) => file.materials.insert(i as i32, m.clone()),
                None => file.materials.remove(&(i as i32)),
            };
            steps.push(Step::Palette(PaletteStep { index, before, after }));
        }
        self.palette_sealed = true;
        steps
    }

    /// Switch to another palette: set `entries`, and give every voxel of every model (hidden
    /// ones and flipbook frames too) the colour index `map` has for its own. One undo step.
    /// Returns the regions to upload.
    pub fn switch_palette(&mut self, baker: &mut SceneBaker, entries: Vec<(u8, [u8; 4], Option<magic_prism::vox::Dict>)>, map: [u8; 256]) -> Vec<GridBox> {
        let mut steps = self.change_entries(&mut baker.file, entries);
        // A floating selection settles where it is, as with undo.
        self.floating = None;
        let models = &baker.file.models;
        let mut turns: Vec<_> = self.turns.values().filter(|t| models.get(t.model).is_some_and(|m| crate::turn::fingerprint(m.size, &m.voxels) == t.result)).cloned().collect();
        turns.sort_by_key(|t| t.model);
        let r = Reindex {
            map,
            before: models.iter().enumerate().filter(|(_, m)| m.voxels.iter().any(|v| map[v[3] as usize] != v[3])).map(|(i, m)| (i, m.voxels.clone())).collect(),
            clip: self.clip.as_ref().map(|c| c.cells.clone()),
            turns,
            plain_order: self.plain_order,
        };
        let boxes = self.reindex(baker, &r, true);
        steps.push(Step::Reindex(Box::new(r)));
        self.push(Step::Multi(steps), "Switch palette");
        boxes
    }

    fn reindex(&mut self, baker: &mut SceneBaker, r: &Reindex, forward: bool) -> Vec<GridBox> {
        let to = |c: u8| r.map[c as usize];
        let mut regions = vec![];
        for (m, before) in &r.before {
            let model = &mut baker.file.models[*m];
            if forward {
                model.voxels.iter_mut().for_each(|v| v[3] = to(v[3]));
            } else {
                // (Listed in the order they had then: `Editing::index` is made again below.)
                model.voxels.clone_from(before);
            }
            self.changed_models.insert(*m);
            regions.push((*m, [0; 3], model.size.map(|s| s - 1)));
        }
        if let Some(e) = self.editing.as_mut().filter(|e| r.before.iter().any(|b| b.0 == e.model)) {
            e.index.fill(0);
            for (k, v) in baker.file.models[e.model].voxels.iter().enumerate() {
                if let Some(cell) = e.cell([v[0] as i32, v[1] as i32, v[2] as i32]) {
                    e.index[cell] = k as u32 + 1;
                }
            }
        }
        if let (Some(clip), Some(before)) = (&mut self.clip, &r.clip) {
            let after: Vec<_> = before.iter().map(|&(p, c)| (p, to(c))).collect();
            let (from, into) = if forward { (before, &after) } else { (&after, before) };
            if clip.cells == *from {
                clip.cells = into.clone();
            }
        }
        for t in &r.turns {
            let mut t = t.clone();
            if forward {
                t.before.iter_mut().for_each(|v| v[3] = to(v[3] as u8) as i32);
                let m = &baker.file.models[t.model];
                t.result = crate::turn::fingerprint(m.size, &m.voxels);
            }
            self.turns.insert(t.model, t);
        }
        self.plain_order = forward || r.plain_order;
        self.version += 1;
        // A History jump puts the grid right once, at the end (as `after`).
        if let Some(d) = &mut self.hist.deferred {
            d.extend(regions);
            return vec![];
        }
        Self::refresh_all(baker, regions)
    }

    /// The next palette change starts a new undo step (call when a drag or edit ends).
    pub fn seal_palette(&mut self) {
        self.palette_sealed = true;
    }

    /// The current selection.
    pub fn selection_state(&self) -> SelectionState {
        SelectionState { focus: self.focus.clone(), selected: self.selected, also: self.also.clone(), editing: self.editing.as_ref().map(|e| e.node), voxels: self.selection.clone() }
    }

    /// `record_selection_in` without object names ("Select object 7").
    #[cfg(test)]
    pub fn record_selection(&mut self) -> bool {
        self.record_selection_in(None)
    }

    /// Call once things have settled (no drag going on): a selection change since the last call
    /// becomes an undo step, named after what is now selected ("Select tower", "Select 3
    /// objects", "Deselect", "Open group trees"; edit/history.rs `selection_label`), with object
    /// names from `file`. Changes made by undo, redo or another step (a delete dropping deleted
    /// objects from the selection) are taken as they are, without a step of their own; so are
    /// starting and finishing editing a model.
    pub fn record_selection_in(&mut self, file: Option<&VoxFile>) -> bool {
        let depths = (self.undo_len(), self.redo.len());
        if depths != self.sel_depths || self.active.is_some() {
            self.sel_base = self.selection_state();
            self.sel_depths = depths;
            return false;
        }
        // Cheap checks first: this runs every frame.
        let b = &self.sel_base;
        let same = b.focus == self.focus && b.selected == self.selected && b.also == self.also && b.voxels.len() == self.selection.len() && b.voxels == self.selection;
        if same {
            self.sel_base.editing = self.editing.as_ref().map(|e| e.node);
            return false;
        }
        let now = self.selection_state();
        // Starting or finishing editing a model drops its voxel selection: not a step of its own
        // (undoing it couldn't bring the voxels back without opening the model again).
        if now.editing != b.editing && b.focus == now.focus && b.selected == now.selected && b.also == now.also {
            self.sel_base = now;
            return false;
        }
        let before = std::mem::replace(&mut self.sel_base, now.clone());
        let label = history::selection_label(&before, &now, file);
        self.push(Step::Selection(Box::new((before, now))), label);
        self.sel_depths = (self.undo_len(), 0);
        true
    }

    fn restore_selection(&mut self, st: &SelectionState, file: &VoxFile) {
        self.focus = st.focus.iter().copied().filter(|n| file.nodes.contains_key(n)).collect();
        self.selected = st.selected.filter(|n| file.nodes.contains_key(n));
        self.also = st.also.iter().copied().filter(|n| file.nodes.contains_key(n)).collect();
        if self.selected.is_none() {
            self.selected = self.also.pop();
        }
        // Voxels only for the model they were selected in, while it's still being edited.
        if self.editing.as_ref().map(|e| e.node) == st.editing {
            self.selection = st.voxels.clone();
        }
        self.version += 1;
    }

    /// Record a change of the camera keys as an undo step (no step when nothing changed).
    /// Record a change to the layers as an undo step.
    pub fn push_layers(&mut self, before: LayerState, after: LayerState) {
        if before != after {
            let label = history::layers_label(&before, &after);
            self.push(Step::Layers(Box::new((before, after))), label);
            self.version += 1;
        }
    }

    /// Record a renumbering of the layers (reorder.rs), to be joined with its Graph and Layers
    /// steps.
    pub fn push_layer_ids(&mut self, map: Vec<(i32, i32)>) {
        if !map.is_empty() {
            self.push(Step::LayerIds(Box::new(map)), "Reorder layers");
            self.version += 1;
        }
    }

    /// How many steps have been done (to join the ones an action makes, with `join_since`).
    /// Counts the steps that fell off the top of the history too, so it only ever grows with a
    /// new step.
    pub fn undo_len(&self) -> usize {
        self.hist.dropped + self.undo.len()
    }

    /// Make the steps pushed since `undo_len` was `len` one step (which `name` can then name).
    pub fn join_since(&mut self, len: usize) {
        let at = len.saturating_sub(self.hist.dropped);
        self.hist.fresh |= self.undo.len() > at;
        if self.undo.len() > at + 1 {
            let parts: Vec<Entry> = self.undo.drain(at..).collect();
            let meta = history::joined(&parts);
            let steps: Vec<Step> = parts.into_iter().map(|e| e.step).collect();
            self.undo.push(Entry { step: Step::Multi(steps), meta });
            self.hist.fresh = true;
            self.hist.generation += 1;
        }
    }

    /// Record a change to the lights. Changes less than a second apart (dragging a field, a
    /// marker) become one step.
    pub fn push_lights(&mut self, before: String, after: String) {
        if before == after {
            return;
        }
        let now = std::time::Instant::now();
        let recent = self.lights_pushed.is_some_and(|t| now.duration_since(t).as_secs_f32() < 1.0);
        self.lights_pushed = Some(now);
        if recent && self.undo.last().is_some_and(|e| e.meta.actor == self.actor) {
            if let Some(Step::Lights(b)) = self.undo.last_mut().map(|e| &mut e.step) {
                b.1 = after;
                return;
            }
        }
        self.push(Step::Lights(Box::new((before, after))), "Change lights");
    }

    pub fn push_camera_keys(&mut self, before: String, after: String) {
        if before != after {
            self.push(Step::CameraKeys(Box::new((before, after))), "Change camera keys");
        }
    }

    /// Record a change of the file's camera slots as an undo step.
    pub fn push_camera_slots(&mut self, before: Vec<(i32, magic_prism::vox::Dict)>, after: Vec<(i32, magic_prism::vox::Dict)>) {
        if before != after {
            self.push(Step::CameraSlots(Box::new((before, after))), "Change camera slots");
        }
    }

    fn step(&mut self, baker: &mut SceneBaker, s: &Step, forward: bool) -> Undone {
        match s {
            Step::CameraKeys(b) => Undone::CameraKeys(if forward { b.1.clone() } else { b.0.clone() }),
            Step::Lights(b) => Undone::Lights(if forward { b.1.clone() } else { b.0.clone() }),
            Step::Layers(b) => {
                let (layers, hidden) = if forward { b.1.clone() } else { b.0.clone() };
                baker.file.layers = layers;
                baker.file.hidden_layers = hidden;
                self.version += 1;
                Undone::Layers
            }
            Step::Multi(steps) => {
                let order: Vec<&Step> = if forward { steps.iter().collect() } else { steps.iter().rev().collect() };
                Undone::Multi(order.into_iter().map(|st| self.step(baker, st, forward)).collect())
            }
            Step::CameraSlots(b) => {
                baker.file.cameras = if forward { b.1.clone() } else { b.0.clone() };
                Undone::CameraSlots
            }
            Step::Selection(b) => {
                let st = if forward { b.1.clone() } else { b.0.clone() };
                self.restore_selection(&st, &baker.file);
                Undone::Selection
            }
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
            Step::Reindex(r) => Undone::Voxels(self.reindex(baker, r, forward)),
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
                    self.model_replaced = true;
                }
                // The edited model or selection may not exist any more; if it still does, go
                // back into it (the caller re-indexes it with `reenter`).
                if let Some(n) = self.editing.as_ref().map(|e| e.node).filter(|n| f.nodes.contains_key(n)) {
                    self.pending_reenter = Some(n);
                }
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
            Step::Settings(b) => Undone::Settings(if forward { b.1.clone() } else { b.0.clone() }),
            Step::LayerIds(m) => {
                let m: Vec<(i32, i32)> = if forward { m.to_vec() } else { m.iter().map(|&(a, b)| (b, a)).collect() };
                self.locked_layers = self.locked_layers.iter().map(|&l| crate::reorder::remap(&m, l)).collect();
                self.version += 1;
                Undone::LayerIds(m)
            }
        }
    }

    pub fn undo(&mut self, baker: &mut SceneBaker) -> Undone {
        let Some(s) = self.undo.pop() else { return Undone::Nothing };
        self.floating = None;
        let r = self.step(baker, &s.step, false);
        self.redo.push(s);
        self.hist.moved();
        r
    }

    pub fn redo(&mut self, baker: &mut SceneBaker) -> Undone {
        let Some(s) = self.redo.pop() else { return Undone::Nothing };
        self.floating = None;
        let r = self.step(baker, &s.step, true);
        self.undo.push(s);
        self.hist.moved();
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    /// Undoing a voxel key (which added a model) and redoing it keep the baker working: it used
    /// to read the removed model's size and crash.
    #[test]
    fn undo_voxel_key_keeps_the_baker_working() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let node = crate::objects::children_at(&baker.file, &[]).into_iter().find(|&n| crate::objects::shape_of(&baker.file, n).is_some()).unwrap();
        let mut ed = Editor::new();
        baker.set_time(10);
        let snap = ed.snapshot(&baker.file);
        assert!(crate::objects::add_voxel_key(&mut baker.file, node, 10));
        ed.commit_graph(snap, &baker.file);
        assert!(baker.reposition().is_some());
        ed.start_editing(&baker, node);
        assert!(matches!(ed.undo(&mut baker), Undone::Graph));
        baker.reposition();
        baker.set_time(3);
        assert!(matches!(ed.redo(&mut baker), Undone::Graph));
        baker.reposition();
        baker.set_time(12);
        assert_eq!(crate::objects::voxel_keys(&baker.file, node), vec![0, 10]);
    }

    /// Camera keys and camera slots are undo steps.
    #[test]
    fn camera_keys_and_slots_undo() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let mut ed = Editor::new();
        ed.push_camera_keys("[]".into(), "[{\"frame\":0}]".into());
        let slots = baker.file.cameras.clone();
        let mut more = slots.clone();
        more.push((7, Default::default()));
        baker.file.cameras = more.clone();
        ed.push_camera_slots(slots.clone(), more.clone());
        assert!(matches!(ed.undo(&mut baker), Undone::CameraSlots));
        assert_eq!(baker.file.cameras, slots);
        assert!(matches!(ed.undo(&mut baker), Undone::CameraKeys(ref t) if t == "[]"));
        assert!(matches!(ed.redo(&mut baker), Undone::CameraKeys(ref t) if t.contains("frame")));
        assert!(matches!(ed.redo(&mut baker), Undone::CameraSlots));
        assert_eq!(baker.file.cameras, more);
    }

    /// Selecting objects is undone and redone like an edit; a delete's pruning isn't a step.
    #[test]
    fn selection_is_undoable() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let objs = crate::objects::children_at(&baker.file, &[]);
        assert!(objs.len() >= 2);
        let mut ed = Editor::new();
        ed.record_selection();
        ed.select_only(Some(objs[0]));
        ed.record_selection();
        ed.select_add(objs[1]);
        ed.record_selection();
        ed.record_selection(); // nothing changed: no step
        assert_eq!(ed.objects().len(), 2);
        ed.undo(&mut baker);
        ed.record_selection();
        assert_eq!(ed.objects(), vec![objs[0]]);
        ed.undo(&mut baker);
        ed.record_selection();
        assert!(ed.objects().is_empty());
        ed.redo(&mut baker);
        ed.record_selection();
        assert_eq!(ed.objects(), vec![objs[0]]);
        assert!(ed.can_redo());
    }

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
        // Selecting the whole colour region picks everything (the model is one colour per voxel
        // group), and Select all certainly does.
        ed.tool = Tool::RegionSelect;
        ed.select_all(&baker.file);
        assert_eq!(ed.selection.len(), all);
        assert_eq!(ed.copy(&baker.file), all);
        let clip = ed.clip.clone().unwrap();
        // Stamp it on the floor of the empty model.
        ed.start_editing(&baker, target);
        ed.brush = Brush::Pattern;
        ed.tool = Tool::Attach;
        ed.press(&mut baker, Target { hit: [16, 16, -1], normal: [0, 0, 1] }, Ray { o: [0.0, 0.0, 100.0], d: [0.0, 0.0, -1.0], ortho: true }, Mods::default());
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
            for anchor in crate::selection::Anchor::ALL {
                let mut ed = Editor::new();
                ed.start_editing(&baker, *path.last().unwrap());
                assert!(ed.resize(&mut baker, [17, 12, 9], anchor));
                assert_eq!(world(&baker), before, "{name} {anchor:?}");
                ed.undo(&mut baker);
                assert_eq!(world(&baker), before, "{name} {anchor:?} undo");
            }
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

    /// Shift + click: everything in `sibs` from the last one clicked to `node` (which ends up
    /// the last one clicked), added to the selection.
    pub fn select_range(&mut self, sibs: &[i32], node: i32) {
        let from = self.selected.and_then(|a| sibs.iter().position(|&c| c == a));
        if let (Some(a), Some(b)) = (from, sibs.iter().position(|&c| c == node)) {
            for &c in &sibs[a.min(b)..=a.max(b)] {
                if c != node {
                    self.select_add(c);
                }
            }
        }
        self.select_add(node);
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
mod brush_tests {
    use super::*;

    /// An empty 16³ model to draw in, and a way to aim world rays at its local cells.
    fn setup() -> (SceneBaker, Editor, [f64; 3]) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = crate::objects::add_model(&mut file, &[], [16, 16, 16], [100, 100, 0], 0).unwrap();
        let baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, node);
        let p = ed.edit_placement(&baker).unwrap();
        let w = transform_voxel(&baker.file, &p, 0, 0, 0);
        (baker, ed, w.map(|v| v as f64))
    }

    fn voxels(b: &SceneBaker, ed: &Editor) -> Vec<[i32; 3]> {
        let mut v: Vec<[i32; 3]> = b.file.models[ed.editing.as_ref().unwrap().model].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
        v.sort();
        v
    }

    /// Straight down onto local (x, y).
    fn down(off: [f64; 3], x: f64, y: f64) -> Ray {
        Ray { o: [off[0] + x, off[1] + y, off[2] + 100.0], d: [0.0, 0.0, -1.0], ortho: true }
    }

    fn floor(x: i32, y: i32) -> Target {
        Target { hit: [x, y, -1], normal: [0, 0, 1] }
    }

    #[test]
    fn box_attach_is_the_starting_tool_and_a_pick_is_kept() {
        // A fresh start edits with the Box brush in Attach mode.
        let ed = Editor::new();
        assert_eq!((ed.brush, ed.tool), (Brush::Box, Tool::Attach));
        // What was picked during the run stays through a new or opened scene (reset).
        let mut ed = Editor::new();
        (ed.brush, ed.tool) = (Brush::Voxel, Tool::Paint);
        ed.reset();
        assert_eq!((ed.brush, ed.tool), (Brush::Voxel, Tool::Paint));
        // ... and from one model to the next.
        let (b, mut ed, _) = setup();
        (ed.brush, ed.tool) = (Brush::Face, Tool::Erase);
        let node = ed.editing.as_ref().unwrap().node;
        ed.exit();
        ed.enter(&b, node);
        assert_eq!((ed.brush, ed.tool), (Brush::Face, Tool::Erase));
    }

    #[test]
    fn voxel_brush_sizes() {
        let (mut b, mut ed, off) = setup();
        ed.brush = Brush::Voxel;
        ed.opts.size = 3;
        ed.opts.round = false;
        ed.opts.solid = true;
        ed.press(&mut b, floor(8, 8), down(off, 8.5, 8.5), Mods::default());
        ed.release();
        // A 3-cube centred on the floor cell: its bottom layer is under the floor.
        assert_eq!(voxels(&b, &ed).len(), 18);
        ed.opts.round = true;
        ed.opts.solid = false;
        ed.press(&mut b, floor(2, 2), down(off, 2.5, 2.5), Mods::default());
        ed.release();
        // A flat round 3: a plus shape of 5... plus the corners within the circle.
        assert_eq!(voxels(&b, &ed).len(), 18 + 9);
    }

    #[test]
    fn box_face_region_and_transform() {
        let (mut b, mut ed, off) = setup();
        // A flat 5 × 3 box on the floor.
        ed.brush = Brush::Box;
        ed.press(&mut b, floor(2, 2), down(off, 2.5, 2.5), Mods::default());
        ed.drag(&mut b, None, down(off, 6.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 15);
        assert!(voxels(&b, &ed).iter().all(|v| v[2] == 0));
        // Pull its top face up three layers: a ray level with z = 3.6 above the face.
        ed.brush = Brush::Face;
        let top = Target { hit: [3, 3, 0], normal: [0, 0, 1] };
        ed.press(&mut b, top, down(off, 3.5, 3.5), Mods::default());
        let side = Ray { o: [off[0] - 50.0, off[1] + 3.5, off[2] + 3.6], d: [1.0, 0.0, 0.0], ortho: false };
        ed.drag(&mut b, None, side, Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 15 * 4);
        // Move the whole model 2 across and 1 along.
        ed.tool = Tool::Transform;
        let before = voxels(&b, &ed);
        let top = Target { hit: [4, 3, 3], normal: [0, 0, 1] };
        ed.press(&mut b, top, down(off, 4.5, 3.5), Mods::default());
        ed.drag(&mut b, None, down(off, 6.5, 4.5), Mods::default());
        ed.release();
        let moved: Vec<[i32; 3]> = before.iter().map(|v| [v[0] + 2, v[1] + 1, v[2]]).collect();
        assert_eq!(voxels(&b, &ed), moved);
        // Undo puts it back.
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed), before);
        // Region remove takes the colour away.
        ed.tool = Tool::RegionRemove;
        ed.press(&mut b, Target { hit: [3, 3, 3], normal: [0, 0, 1] }, down(off, 3.5, 3.5), Mods::default());
        assert!(voxels(&b, &ed).is_empty());
    }

    #[test]
    fn dragging_a_floating_selection_over_voxels_and_off_keeps_them() {
        let (mut b, mut ed, off) = setup();
        // A 3 × 1 bar at x 0..2 and a block of 3 at x 6..8, all on the floor.
        let row: Vec<([i32; 3], u8)> = (0..3).map(|x| ([x, 0, 0], 1)).chain((6..9).map(|x| ([x, 0, 0], 2))).collect();
        let model = ed.editing.as_ref().unwrap().model;
        ed.set_cells(&mut b, model, &row);
        let node = ed.editing.as_ref().unwrap().node;
        ed.editing = None;
        ed.start_editing(&b, node);
        ed.selection = [[6, 0, 0], [7, 0, 0], [8, 0, 0]].into_iter().collect();
        ed.tool = Tool::Transform;
        ed.opts.transform = TransformKind::Move;
        // Drag the block over the bar in several steps (as the mouse moves), then let go.
        ed.press(&mut b, Target { hit: [7, 0, 0], normal: [0, 0, 1] }, down(off, 7.5, 0.5), Mods::default());
        for x in [6.5, 4.5, 2.5, 1.5] {
            ed.drag(&mut b, None, down(off, x, 0.5), Mods::default());
        }
        ed.release();
        let colour = |b: &SceneBaker, ed: &Editor, x: i32| ed.editing.as_ref().unwrap().color_at(&b.file, [x, 0, 0]);
        assert_eq!((0..3).map(|x| colour(&b, &ed, x)).collect::<Vec<_>>(), [2, 2, 2], "the block covers the bar");
        // Drag it off again, in steps, past where it started.
        ed.press(&mut b, Target { hit: [1, 0, 0], normal: [0, 0, 1] }, down(off, 1.5, 0.5), Mods::default());
        for x in [3.5, 6.5, 9.5, 11.5] {
            ed.drag(&mut b, None, down(off, x, 0.5), Mods::default());
        }
        ed.release();
        let got: Vec<u8> = (0..14).map(|x| colour(&b, &ed, x)).collect();
        assert_eq!(got, [1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 0], "the bar is back and the block sits at 10..12");
    }

    #[test]
    fn geometry_line_and_rotate() {
        let (mut b, mut ed, off) = setup();
        ed.brush = Brush::Geometry;
        ed.opts.shape = Shape::Line;
        ed.opts.project = false;
        ed.press(&mut b, floor(1, 6), down(off, 1.5, 6.5), Mods::default());
        ed.drag(&mut b, None, down(off, 9.5, 6.5), Mods::default());
        ed.release();
        let line = voxels(&b, &ed);
        assert_eq!(line.len(), 9);
        assert!(line.iter().all(|v| v[1] == 6 && v[2] == 0));
        // Turn it a quarter about z: drag round its middle from +x to +y.
        ed.tool = Tool::Transform;
        ed.opts.transform = TransformKind::Rotate;
        ed.press(&mut b, Target { hit: [9, 6, 0], normal: [0, 0, 1] }, down(off, 9.5, 6.5), Mods::default());
        ed.drag(&mut b, None, down(off, 5.5, 11.5), Mods::default());
        ed.release();
        let turned = voxels(&b, &ed);
        assert_eq!(turned.len(), 9);
        assert!(turned.iter().all(|v| v[0] == 5), "{turned:?}");
    }

    #[test]
    fn region_select_connected_or_colour() {
        let (mut b, mut ed, off) = setup();
        ed.brush = Brush::Voxel;
        // Two separate dots of the same colour.
        ed.press(&mut b, floor(1, 1), down(off, 1.5, 1.5), Mods::default());
        ed.release();
        ed.press(&mut b, floor(5, 5), down(off, 5.5, 5.5), Mods::default());
        ed.release();
        ed.tool = Tool::RegionSelect;
        ed.opts.same_colour = false;
        ed.press(&mut b, Target { hit: [1, 1, 0], normal: [0, 0, 1] }, down(off, 1.5, 1.5), Mods::default());
        assert_eq!(ed.selection.len(), 1);
        ed.opts.same_colour = true;
        ed.press(&mut b, Target { hit: [1, 1, 0], normal: [0, 0, 1] }, down(off, 1.5, 1.5), Mods::default());
        assert_eq!(ed.selection.len(), 2);
        // Shift + Alt takes away.
        ed.opts.same_colour = false;
        ed.press(&mut b, Target { hit: [5, 5, 0], normal: [0, 0, 1] }, down(off, 5.5, 5.5), Mods { remove: true, ..Default::default() });
        assert_eq!(ed.selection.len(), 1);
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

#[cfg(test)]
mod multi_tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    /// Steps joined with join_since undo and redo together, in the right order.
    #[test]
    fn joined_steps_undo_together() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let node = crate::objects::children_at(&baker.file, &[]).into_iter().find(|&n| crate::objects::shape_of(&baker.file, n).is_some()).unwrap();
        let mut ed = Editor::new();
        crate::objects::set_animation(&mut baker.file, node, &[(0, [0, 0, 0], None), (10, [9, 0, 0], None)]);
        ed.push_camera_keys("[]".into(), "[{\"frame\":0}]".into());
        let len = ed.undo_len();
        ed.push_camera_keys("[{\"frame\":0}]".into(), "[{\"frame\":0,\"ease\":\"out\"}]".into());
        let snap = ed.snapshot(&baker.file);
        crate::objects::set_key_ease(&mut baker.file, node, 0, "out");
        ed.commit_graph(snap, &baker.file);
        ed.join_since(len);
        assert_eq!(ed.undo_len(), len + 1);
        match ed.undo(&mut baker) {
            Undone::Multi(v) => assert!(matches!(v.as_slice(), [Undone::Graph, Undone::CameraKeys(t)] if t == "[{\"frame\":0}]")),
            _ => panic!("expected one combined step"),
        }
        assert_eq!(crate::objects::key_ease(&baker.file, node, 0).as_deref(), Some("linear"));
        assert!(matches!(ed.redo(&mut baker), Undone::Multi(_)));
        assert_eq!(crate::objects::key_ease(&baker.file, node, 0).as_deref(), Some("out"));
    }
}

#[cfg(test)]
mod shift_tests {
    use super::*;
    use magic_prism::scene::SceneBaker;

    /// Arrow-key shifts wrap round the model's edges; a selection moves with what it holds.
    #[test]
    fn shift_wraps_and_moves_the_selection() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
        let node = crate::objects::children_at(&baker.file, &[]).into_iter().find(|&n| crate::objects::shape_of(&baker.file, n).is_some()).unwrap();
        let mut ed = Editor::new();
        ed.enter(&baker, node);
        let e = ed.editing.as_ref().unwrap();
        let (model, size) = (e.model, e.size);
        let cells = |b: &SceneBaker| -> std::collections::BTreeMap<[i32; 3], u8> { b.file.models[model].voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])).collect() };
        let before = cells(&baker);
        ed.command(&mut baker, Command::Shift([1, 0, 0]));
        let after = cells(&baker);
        let expect: std::collections::BTreeMap<[i32; 3], u8> = before.iter().map(|(p, c)| ([(p[0] + 1).rem_euclid(size[0]), p[1], p[2]], *c)).collect();
        assert_eq!(after, expect);
        // A one-voxel selection moves one step along y, and stays selected.
        let p = *after.keys().next().unwrap();
        ed.selection = [p].into_iter().collect();
        ed.command(&mut baker, Command::Shift([0, -1, 0]));
        let q = [p[0], (p[1] - 1).rem_euclid(size[1]), p[2]];
        assert!(ed.selection.contains(&q) && ed.selection.len() == 1);
        assert_eq!(cells(&baker).get(&q), after.get(&p));
    }
}

/// Axis repeat, the Surface shape, Region by Volume and Face, Shift to swap, and the Geometry
/// brush's filled and centred shapes, through `press` / `drag` / `release` as the view calls
/// them. The numbers are the web app's test/brush.test.ts (same models, same hits).
///
/// Sizes: the web brush's `size` is a radius plus one (size 2 reaches one cell each way, 3
/// across); here it is cells across. Web size s is size 2s - 1 here.
#[cfg(test)]
mod brush_extras_tests {
    use super::*;

    /// An empty model of `size` to draw in, `voxels` set in it, and where its corner is.
    fn setup(size: [i32; 3], voxels: &[([i32; 3], u8)]) -> (SceneBaker, Editor, [f64; 3]) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = crate::objects::add_model(&mut file, &[], size, [100, 100, 0], 0).unwrap();
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, node);
        let model = ed.editing.as_ref().unwrap().model;
        ed.set_cells(&mut baker, model, voxels);
        // (set_cells works on the file; index the model again.)
        ed.editing = None;
        ed.start_editing(&baker, node);
        ed.undo.clear();
        let p = ed.edit_placement(&baker).unwrap();
        let w = transform_voxel(&baker.file, &p, 0, 0, 0);
        (baker, ed, w.map(|v| v as f64))
    }

    fn voxels(b: &SceneBaker, ed: &Editor) -> Vec<[i32; 3]> {
        let mut v: Vec<[i32; 3]> = b.file.models[ed.editing.as_ref().unwrap().model].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).collect();
        v.sort();
        v
    }

    fn down(off: [f64; 3], x: f64, y: f64) -> Ray {
        Ray { o: [off[0] + x, off[1] + y, off[2] + 100.0], d: [0.0, 0.0, -1.0], ortho: true }
    }

    fn floor(x: i32, y: i32) -> Target {
        Target { hit: [x, y, -1], normal: [0, 0, 1] }
    }

    fn top(x: i32, y: i32, z: i32) -> Target {
        Target { hit: [x, y, z], normal: [0, 0, 1] }
    }

    fn cube5() -> Vec<([i32; 3], u8)> {
        (0..125).map(|i| ([i % 5, i / 5 % 5, i / 25], 1)).collect()
    }

    #[test]
    fn web_brush_sizes_in_cells_across() {
        // "voxel brush shapes": cube size 2 = 27, square size 2 = 9, disc size 3 = 21, sphere size 2 = 19.
        let (_b, mut ed, _) = setup([9, 9, 9], &[]);
        let mut count = |size, round, solid| {
            (ed.opts.size, ed.opts.round, ed.opts.solid) = (size, round, solid);
            ed.voxel_shape([4, 4, 4], 2).len()
        };
        assert_eq!(count(3, false, true), 27);
        assert_eq!(count(3, false, false), 9);
        assert_eq!(count(5, true, false), 21);
        assert_eq!(count(3, true, true), 19);
    }

    #[test]
    fn surface_touches_only_the_outside_layer() {
        // "surface mode only touches the outside layer": a 5³ cube in a 7³ model, hit on its
        // top at (2, 2, 4), web size 3 = 5 across here.
        let (mut b, mut ed, off) = setup([7, 7, 7], &cube5());
        ed.brush = Brush::Voxel;
        (ed.opts.size, ed.opts.round, ed.opts.surface) = (5, true, true);
        // (Surface reaches like a ball whatever 2D / 3D says.)
        ed.opts.solid = false;
        ed.tool = Tool::Paint;
        let paint = ed.voxel_cells(&b.file, [2, 2, 4], 2, false);
        let e = ed.editing.as_ref().unwrap();
        assert!(paint.iter().all(|p| e.color_at(&b.file, *p) != 0 && (p[2] == 4 || p[0] == 0 || p[1] == 0 || p[0] == 4 || p[1] == 4)));
        assert!(!paint.contains(&[2, 2, 3]));
        // The top's disc of 21, and 12 on the sides one layer down.
        assert_eq!(paint.len(), 33);
        // Attach: the empty cells lying on the top, one layer.
        ed.tool = Tool::Attach;
        let attach = ed.voxel_cells(&b.file, [2, 2, 5], 2, true);
        assert_eq!(attach.len(), 21);
        assert!(attach.iter().all(|p| p[2] == 5));
        // Without Surface the same brush is the whole ball.
        ed.opts.surface = false;
        ed.opts.solid = true;
        assert_eq!(ed.voxel_cells(&b.file, [2, 2, 4], 2, false).len(), ed.voxel_shape([2, 2, 4], 2).len());
        ed.opts.surface = true;

        // A stroke dragged across the top adds one layer, however far it goes: one undo step.
        ed.color = 9;
        ed.press(&mut b, top(2, 2, 4), down(off, 2.5, 2.5), Mods::default());
        ed.drag(&mut b, Some(top(3, 2, 4)), down(off, 3.5, 2.5), Mods::default());
        ed.drag(&mut b, Some(top(3, 3, 4)), down(off, 3.5, 3.5), Mods::default());
        ed.release();
        let added: Vec<[i32; 3]> = voxels(&b, &ed).into_iter().filter(|p| e_color(&b, &ed, *p) == 9).collect();
        // (Near the edge the layer wraps over the side; every new cell lies against the cube.)
        let in_cube = |p: [i32; 3]| p.iter().all(|v| (0..5).contains(v));
        let on_cube = |p: &[i32; 3]| [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]].iter().any(|d| in_cube([p[0] + d[0], p[1] + d[1], p[2] + d[2]]));
        assert!(added.len() >= 21 && added.iter().all(on_cube), "{added:?}");
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 125);
        assert!(!ed.can_undo());

        // Erase peels the skin: the layer under it stays, even dragged over the same place.
        ed.tool = Tool::Erase;
        ed.press(&mut b, top(2, 2, 4), down(off, 2.5, 2.5), Mods::default());
        ed.drag(&mut b, Some(top(2, 2, 3)), down(off, 2.5, 2.5), Mods::default());
        ed.drag(&mut b, Some(top(2, 3, 3)), down(off, 2.5, 3.5), Mods::default());
        ed.release();
        let left = voxels(&b, &ed);
        assert!(left.contains(&[2, 2, 3]) && left.contains(&[2, 3, 3]) && !left.contains(&[2, 2, 4]));
        assert!((1..4).all(|x| (1..4).all(|y| (0..4).all(|z| left.contains(&[x, y, z])))), "the inside is untouched");
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 125);

        // Paint recolours the skin only.
        ed.tool = Tool::Paint;
        ed.press(&mut b, top(2, 2, 4), down(off, 2.5, 2.5), Mods::default());
        ed.release();
        let painted = voxels(&b, &ed).into_iter().filter(|p| e_color(&b, &ed, *p) == 9).count();
        assert_eq!(painted, 33);
    }

    fn e_color(b: &SceneBaker, ed: &Editor, p: [i32; 3]) -> u8 {
        ed.editing.as_ref().unwrap().color_at(&b.file, p)
    }

    #[test]
    fn axis_repeat_runs_through_the_model() {
        let (mut b, mut ed, off) = setup([16, 16, 16], &[]);
        // Z on: one voxel on the floor becomes its whole column. One undo step.
        ed.axis_repeat = [false, false, true];
        ed.press(&mut b, floor(3, 4), down(off, 3.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed), (0..16).map(|z| [3, 4, z]).collect::<Vec<_>>());
        // With Mirror X as well: the mirrored column too.
        ed.mirror = [true, false, false];
        ed.press(&mut b, floor(1, 1), down(off, 1.5, 1.5), Mods::default());
        ed.release();
        let v = voxels(&b, &ed);
        assert_eq!(v.len(), 48);
        assert!((0..16).all(|z| v.contains(&[1, 1, z]) && v.contains(&[14, 1, z])));
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 16);
        ed.mirror = [false; 3];
        // X on, erasing: every voxel with the same y and z goes; the rest of the column stays.
        ed.axis_repeat = [true, false, false];
        ed.tool = Tool::Erase;
        ed.press(&mut b, Target { hit: [3, 4, 5], normal: [1, 0, 0] }, down(off, 3.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 15);
        // Painting along Z recolours the column and adds nothing.
        ed.axis_repeat = [false, false, true];
        ed.tool = Tool::Paint;
        ed.color = 7;
        ed.press(&mut b, top(3, 4, 15), down(off, 3.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 15);
        assert!(voxels(&b, &ed).iter().all(|p| e_color(&b, &ed, *p) == 7));
        // Attaching on the model's top (a cell past the edge) with Z on fills the column's gap.
        ed.tool = Tool::Attach;
        ed.press(&mut b, top(3, 4, 15), down(off, 3.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 16);
        // The Box brush: a 2 × 3 box repeated along Y covers 2 × 16 × 1 (less what is there).
        let (mut b, mut ed, off) = setup([16, 16, 16], &[]);
        ed.brush = Brush::Box;
        ed.axis_repeat = [false, true, false];
        ed.press(&mut b, floor(2, 2), down(off, 2.5, 2.5), Mods::default());
        ed.drag(&mut b, None, down(off, 3.5, 4.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 32);
        // Selections don't repeat.
        ed.tool = Tool::RegionSelect;
        ed.opts.region = RegionKind::Colour;
        ed.opts.same_colour = false;
        ed.axis_repeat = [true, true, true];
        ed.press(&mut b, top(2, 2, 0), down(off, 2.5, 2.5), Mods::default());
        assert_eq!(ed.selection.len(), 32);
        // All three axes: the whole model, still one undo step.
        ed.tool = Tool::Attach;
        ed.brush = Brush::Voxel;
        ed.press(&mut b, top(2, 2, 0), down(off, 2.5, 2.5), Mods::default());
        ed.release();
        assert_eq!(voxels(&b, &ed).len(), 16 * 16 * 16);
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 32);
    }

    #[test]
    fn pattern_keeps_its_colours_along_the_axis() {
        let (mut b, mut ed, off) = setup([8, 8, 4], &[]);
        ed.clip = Some(Clip { cells: vec![([0, 0, 0], 3), ([1, 0, 0], 5)], origin: [0; 3] });
        ed.brush = Brush::Pattern;
        ed.axis_repeat = [false, false, true];
        ed.press(&mut b, floor(4, 4), down(off, 4.5, 4.5), Mods::default());
        ed.release();
        let v = voxels(&b, &ed);
        assert_eq!(v.len(), 8);
        let (x0, x1) = (v[0][0], v[7][0]);
        assert!((0..4).all(|z| e_color(&b, &ed, [x0, 4, z]) == 3 && e_color(&b, &ed, [x1, 4, z]) == 5));
    }

    #[test]
    fn region_by_volume_face_and_colour_and_box_through() {
        // "selection: region by volume, face and colour, and box through the model".
        let (mut b, mut ed, off) = setup([5, 5, 5], &[([0, 0, 0], 1), ([1, 0, 0], 1), ([1, 0, 1], 2), ([4, 4, 4], 1)]);
        ed.tool = Tool::RegionSelect;
        let hit = top(0, 0, 0);
        ed.opts.region = RegionKind::Volume;
        ed.press(&mut b, hit, down(off, 0.5, 0.5), Mods::default());
        assert_eq!(ed.selection.len(), 3);
        ed.opts.region = RegionKind::Colour;
        ed.opts.same_colour = true;
        ed.press(&mut b, hit, down(off, 0.5, 0.5), Mods::default());
        assert_eq!(ed.selection.len(), 3);
        assert!(ed.selection.contains(&[4, 4, 4]) && !ed.selection.contains(&[1, 0, 1]));
        // The face clicked from above: (1, 0, 0) is under another voxel, so not on it.
        ed.opts.region = RegionKind::Face;
        ed.press(&mut b, hit, down(off, 0.5, 0.5), Mods::default());
        assert_eq!(ed.selection, HashSet::from([[0, 0, 0]]));
        // The face of two colours seen from the side (y = 0, looking along +y): all three.
        ed.press(&mut b, Target { hit: [0, 0, 0], normal: [0, -1, 0] }, down(off, 0.5, 0.5), Mods::default());
        assert_eq!(ed.selection.len(), 3);
        // Shift adds the far voxel's piece.
        ed.opts.region = RegionKind::Volume;
        ed.press(&mut b, top(4, 4, 4), down(off, 4.5, 4.5), Mods { add: true, ..Default::default() });
        assert_eq!(ed.selection.len(), 4);
        // Marquee Box: the rectangle (0, 0)-(1, 0) on the top face, all the way through: 3.
        ed.selection.clear();
        ed.tool = Tool::Marquee;
        ed.opts.marquee = MarqueeKind::Box;
        ed.press(&mut b, hit, down(off, 0.5, 0.5), Mods::default());
        ed.drag(&mut b, None, down(off, 1.5, 0.5), Mods::default());
        ed.release();
        assert_eq!(ed.selection.len(), 3);
        // Region remove by Volume deletes the piece in one undo step.
        ed.selection.clear();
        ed.tool = Tool::RegionRemove;
        ed.opts.region = RegionKind::Volume;
        ed.press(&mut b, hit, down(off, 0.5, 0.5), Mods::default());
        assert_eq!(voxels(&b, &ed), vec![[4, 4, 4]]);
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 4);
    }

    #[test]
    fn volume_region_fills_a_solid_model_once() {
        // A solid model: one bounded fill reaches every cell exactly once (no time limit here:
        // the build machine's load varies).
        let size = [128, 128, 128];
        let cells = crate::brush::volume_region(size, [5, 5, 5], &|_| 1);
        assert_eq!(cells.len(), 128 * 128 * 128);
        assert_eq!(cells.iter().collect::<HashSet<_>>().len(), cells.len());
    }

    #[test]
    fn shift_swaps_attach_and_erase_for_one_stroke() {
        let (mut b, mut ed, off) = setup([8, 8, 8], &[([2, 2, 0], 1), ([3, 2, 0], 1)]);
        let swap = Mods { swap: true, ..Default::default() };
        ed.brush = Brush::Voxel;
        assert_eq!(ed.tool, Tool::Attach);
        ed.press(&mut b, top(2, 2, 0), down(off, 2.5, 2.5), swap);
        assert_eq!(ed.tool, Tool::Erase);
        ed.drag(&mut b, Some(top(3, 2, 0)), down(off, 3.5, 2.5), swap);
        ed.release();
        assert_eq!(ed.tool, Tool::Attach);
        assert!(voxels(&b, &ed).is_empty());
        ed.undo(&mut b);
        assert_eq!(voxels(&b, &ed).len(), 2);
        // Erase attaches.
        ed.tool = Tool::Erase;
        ed.press(&mut b, top(2, 2, 0), down(off, 2.5, 2.5), swap);
        ed.release();
        assert_eq!(ed.tool, Tool::Erase);
        assert_eq!(voxels(&b, &ed), vec![[2, 2, 0], [2, 2, 1], [3, 2, 0]]);
        // Paint and the other tools are left alone.
        ed.tool = Tool::Paint;
        ed.press(&mut b, top(2, 2, 1), down(off, 2.5, 2.5), swap);
        ed.release();
        assert_eq!(ed.tool, Tool::Paint);
        assert_eq!(ed.tool_with(true), Tool::Paint);
        // Leaving the model mid-stroke puts the tool back too.
        ed.tool = Tool::Attach;
        ed.press(&mut b, top(2, 2, 1), down(off, 2.5, 2.5), swap);
        ed.exit();
        assert_eq!(ed.tool, Tool::Attach);
    }

    #[test]
    fn geometry_filled_and_from_the_centre() {
        // "box, line, square and circle": centre (5, 5), dragged to (7, 5): 25 and 21.
        let (mut b, mut ed, off) = setup([16, 16, 4], &[]);
        ed.brush = Brush::Geometry;
        ed.opts.project = false;
        let mut draw = |ed: &mut Editor, shape, fill, centre, to: (f64, f64)| {
            (ed.opts.shape, ed.opts.fill, ed.opts.from_centre) = (shape, fill, centre);
            ed.press(&mut b, floor(5, 5), down(off, 5.5, 5.5), Mods::default());
            ed.drag(&mut b, None, down(off, to.0, to.1), Mods::default());
            ed.release();
            let n = voxels(&b, ed).len();
            ed.undo(&mut b);
            assert!(voxels(&b, ed).is_empty());
            n
        };
        assert_eq!(draw(&mut ed, Shape::Rect, true, true, (7.5, 5.5)), 25);
        assert_eq!(draw(&mut ed, Shape::Circle, true, false, (7.5, 5.5)), 21);
        // The square's outline from the centre; a filled and an outlined rectangle from the corner.
        assert_eq!(draw(&mut ed, Shape::Rect, false, true, (7.5, 5.5)), 16);
        assert_eq!(draw(&mut ed, Shape::Rect, true, false, (8.5, 6.5)), 8);
        assert_eq!(draw(&mut ed, Shape::Rect, false, false, (8.5, 7.5)), 10);
        // The defaults are as before: outlines, corner to corner.
        let o = Options::default();
        assert!(!o.fill && !o.from_centre && !o.surface && o.region == RegionKind::Colour);
    }
}

/// The mirror workflow: finish half a model, select it, copy, paste in place, flip just the
/// selection, move it across. The half underneath must survive.
#[cfg(test)]
mod floating_tests {
    use super::*;

    fn setup(size: [i32; 3], voxels: &[([i32; 3], u8)]) -> (SceneBaker, Editor) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = crate::objects::add_model(&mut file, &[], size, [100, 100, 0], 0).unwrap();
        let mut baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, node);
        let model = ed.editing.as_ref().unwrap().model;
        ed.set_cells(&mut baker, model, voxels);
        ed.editing = None;
        ed.start_editing(&baker, node);
        ed.undo.clear();
        (baker, ed)
    }

    fn cells(b: &SceneBaker, ed: &Editor) -> HashMap<[i32; 3], u8> {
        b.file.models[ed.editing.as_ref().unwrap().model].voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])).collect()
    }

    /// The left half: colours change along x, and one voxel sticks up at x 0.
    fn half() -> Vec<([i32; 3], u8)> {
        let mut v: Vec<([i32; 3], u8)> = (0..6).flat_map(|x| (0..2).map(move |y| ([x, y, 0], x as u8 + 1))).collect();
        v.push(([0, 0, 1], 9));
        v
    }

    #[test]
    fn paste_in_place_flip_and_move_keeps_the_half_underneath() {
        let (mut b, mut ed) = setup([12, 2, 2], &half());
        let original = cells(&b, &ed);
        ed.selection = original.keys().copied().collect();
        assert_eq!(ed.copy(&b.file), 13);
        ed.selection.clear();
        // Ctrl+V: back where it came from, selected, over identical voxels.
        let (n, _) = ed.paste_in_place(&mut b);
        assert_eq!(n, 13);
        assert_eq!(cells(&b, &ed), original);
        assert_eq!(ed.selection.len(), 13);
        assert!(ed.is_floating());
        // Flip X: only the selection, inside its own box.
        ed.command(&mut b, Command::Flip(0));
        let flipped = cells(&b, &ed);
        assert_eq!(flipped[&[5, 0, 1]], 9);
        assert_eq!(flipped[&[0, 0, 0]], 6);
        assert_eq!(flipped[&[0, 0, 1]], 9, "the half shows where the flipped copy doesn't cover it");
        assert!(ed.selection.contains(&[5, 0, 1]) && !ed.selection.contains(&[0, 0, 1]));
        // Move it across (the arrow keys, 6 cells): the half comes back from underneath.
        ed.command(&mut b, Command::Shift([6, 0, 0]));
        let done = cells(&b, &ed);
        for (p, c) in &original {
            assert_eq!(done.get(p), Some(c), "original voxel {p:?}");
            assert_eq!(done.get(&[11 - p[0], p[1], p[2]]), Some(c), "mirrored voxel of {p:?}");
        }
        assert_eq!(done.len(), 26);
        // Moving it again keeps what it uncovers: nothing was under it on the right.
        ed.command(&mut b, Command::Shift([0, 0, 0]));
        assert_eq!(cells(&b, &ed).len(), 26);
    }

    #[test]
    fn a_moved_selection_floats_until_something_else_is_selected() {
        // A 3-long bar and a single voxel; the bar moved over the voxel and off again leaves it.
        let (mut b, mut ed) = setup([8, 1, 1], &[([0, 0, 0], 1), ([1, 0, 0], 1), ([2, 0, 0], 1), ([4, 0, 0], 7)]);
        ed.selection = [[0, 0, 0], [1, 0, 0], [2, 0, 0]].into_iter().collect();
        ed.command(&mut b, Command::Shift([2, 0, 0]));
        assert_eq!(cells(&b, &ed)[&[4, 0, 0]], 1, "the bar covers the voxel");
        ed.command(&mut b, Command::Shift([3, 0, 0]));
        let c = cells(&b, &ed);
        assert_eq!(c[&[4, 0, 0]], 7, "the voxel comes back");
        assert_eq!((5..8).filter(|x| c.get(&[*x, 0, 0]) == Some(&1)).count(), 3);
        // Esc, then move a new selection over it: now it's overwritten for good.
        ed.exit();
        assert!(!ed.is_floating());
    }

    #[test]
    fn paste_in_place_fits_the_copy_inside_a_smaller_model() {
        let (mut b, mut ed) = setup([4, 1, 1], &[]);
        ed.clip = Some(Clip { cells: vec![([0, 0, 0], 2), ([1, 0, 0], 3)], origin: [10, 0, 0] });
        let (n, _) = ed.paste_in_place(&mut b);
        assert_eq!(n, 2);
        let c = cells(&b, &ed);
        assert_eq!((c[&[2, 0, 0]], c[&[3, 0, 0]]), (2, 3));
    }
}
