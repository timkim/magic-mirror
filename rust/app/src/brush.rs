//! Cell sets for the voxel editor's extras, as plain functions on a model's cells (model
//! coordinates): Axis repeat, the Voxel brush's Surface shape, Region select by Volume and by
//! Face, and the Geometry brush's filled and from-the-centre shapes. `edit.rs` turns presses and
//! drags into these calls; they match the web app's `src/edit/brush.ts`.

pub type Cell = [i32; 3];

const DIRS6: [Cell; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

fn add(a: Cell, b: Cell) -> Cell {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn inside(size: Cell, p: Cell) -> bool {
    (0..3).all(|i| p[i] >= 0 && p[i] < size[i])
}

/// The two axes across a face whose normal is along `axis`.
pub fn across(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// Axis repeat: each cell becomes the whole row through it along every chosen axis, from one
/// side of the model to the other (X on: a cell at (x, y, z) covers every cell with that y and
/// z; X and Y on: the whole layer at z; all three: the whole model). Colours go along.
///
/// With `dedupe`, a row already covered is not repeated (right when every cell has the same
/// colour); without it the cells keep their order, so with a pattern's own colours the first
/// cell on a row wins for Attach and the last for Paint, as in the web app.
pub fn axis_cells(size: Cell, cells: Vec<(Cell, u8)>, axes: [bool; 3], dedupe: bool) -> Vec<(Cell, u8)> {
    let mut out = cells;
    for a in 0..3 {
        if !axes[a] || size[a] <= 0 {
            continue;
        }
        let mut seen = std::collections::HashSet::new();
        let mut next = Vec::with_capacity(out.len().saturating_mul(size[a] as usize).min(1 << 24));
        for (p, c) in out {
            let mut row = p;
            row[a] = 0;
            if dedupe && !seen.insert(row) {
                continue;
            }
            for t in 0..size[a] {
                row[a] = t;
                next.push((row, c));
            }
        }
        out = next;
    }
    out
}

/// Whether an empty cell lies against a voxel (through a face).
pub fn touches_solid(p: Cell, solid: &dyn Fn(Cell) -> bool) -> bool {
    DIRS6.iter().any(|d| solid(add(p, *d)))
}

/// Whether a voxel has an open face (the model's edge counts as open).
pub fn exposed(p: Cell, solid: &dyn Fn(Cell) -> bool) -> bool {
    DIRS6.iter().any(|d| !solid(add(p, *d)))
}

/// The Voxel brush's Surface shape: of the brush's cells, only the outside layer. Attach keeps
/// the empty cells lying against the model (one new layer on it); Erase and Paint keep the
/// voxels that have an open face (the model's skin).
pub fn surface_cells(cells: Vec<Cell>, attach: bool, solid: &dyn Fn(Cell) -> bool) -> Vec<Cell> {
    cells.into_iter().filter(|&p| if attach { !solid(p) && touches_solid(p, solid) } else { solid(p) && exposed(p, solid) }).collect()
}

/// Region by Volume: every voxel joined to `seed` through faces, whatever its colour (the whole
/// connected piece). One bounded flood fill over the model.
pub fn volume_region(size: Cell, seed: Cell, get: &dyn Fn(Cell) -> u8) -> Vec<Cell> {
    if !inside(size, seed) || get(seed) == 0 {
        return vec![];
    }
    let index = |p: Cell| p[0] as usize + size[0] as usize * (p[1] as usize + size[1] as usize * p[2] as usize);
    let mut seen = vec![false; (size[0] as usize) * (size[1] as usize) * (size[2] as usize)];
    seen[index(seed)] = true;
    let mut out = vec![seed];
    let mut stack = vec![seed];
    while let Some(p) = stack.pop() {
        for d in DIRS6 {
            let q = add(p, d);
            if !inside(size, q) || seen[index(q)] || get(q) == 0 {
                continue;
            }
            seen[index(q)] = true;
            out.push(q);
            stack.push(q);
        }
    }
    out
}

/// The flat face under `seed`: the voxels in its plane (across `normal`) that are open on the
/// normal side and joined to it, through edges or (`eight`) corners too, of the seed's colour
/// only (`same_colour`) or any colour. Region by Face uses any colour, joined through edges.
pub fn face_region(size: Cell, seed: Cell, normal: Cell, same_colour: bool, eight: bool, get: &dyn Fn(Cell) -> u8) -> Vec<Cell> {
    if !inside(size, seed) {
        return vec![];
    }
    let from = get(seed);
    let Some(ax) = (0..3).find(|&i| normal[i] != 0) else { return vec![] };
    if from == 0 {
        return vec![];
    }
    let (u, v) = across(ax);
    let mut steps: Vec<Cell> = vec![];
    for s in [-1, 1] {
        let mut d = [0; 3];
        d[u] = s;
        steps.push(d);
        let mut d = [0; 3];
        d[v] = s;
        steps.push(d);
        if eight {
            for t in [-1, 1] {
                let mut d = [0; 3];
                d[u] = s;
                d[v] = t;
                steps.push(d);
            }
        }
    }
    // A face is one layer of the model: mark cells by their place in that layer.
    let at = |p: Cell| p[u] as usize + size[u] as usize * p[v] as usize;
    let mut seen = vec![false; size[u] as usize * size[v] as usize];
    seen[at(seed)] = true;
    let mut out = vec![seed];
    let mut stack = vec![seed];
    while let Some(p) = stack.pop() {
        for d in &steps {
            let q = add(p, *d);
            if !inside(size, q) || seen[at(q)] {
                continue;
            }
            let c = get(q);
            let open = add(q, normal);
            if c == 0 || (same_colour && c != from) || (inside(size, open) && get(open) != 0) {
                continue;
            }
            seen[at(q)] = true;
            out.push(q);
            stack.push(q);
        }
    }
    out
}

/// A filled rectangle between two cells on the plane across `axis` through `a`.
pub fn filled_rect(a: Cell, b: Cell, axis: usize) -> Vec<Cell> {
    let (u, v) = across(axis);
    let mut out = vec![];
    for i in a[u].min(b[u])..=a[u].max(b[u]) {
        for j in a[v].min(b[v])..=a[v].max(b[v]) {
            let mut p = a;
            p[u] = i;
            p[v] = j;
            out.push(p);
        }
    }
    out
}

/// A square or circle centred on `a` and reaching `b`, on the plane across `axis`: filled (the
/// web app's `centreCells`), or just its outline (square only; the circle's outline is drawn by
/// `edit.rs` as before).
pub fn centre_cells(a: Cell, b: Cell, axis: usize, circle: bool, filled: bool) -> Vec<Cell> {
    let (u, v) = across(axis);
    let (du, dv) = (b[u] - a[u], b[v] - a[v]);
    let r = if circle { ((du * du + dv * dv) as f64).sqrt().round() as i32 } else { du.abs().max(dv.abs()) };
    let mut out = vec![];
    for i in -r..=r {
        for j in -r..=r {
            if circle && (i * i + j * j) as f64 > (r as f64 + 0.5).powi(2) {
                continue;
            }
            if !filled && !circle && i.abs() != r && j.abs() != r {
                continue;
            }
            let mut p = a;
            p[u] += i;
            p[v] += j;
            out.push(p);
        }
    }
    out
}

/// Align the view to the nearest face: yaw to the nearest quarter turn, pitch level, or
/// straight down / up when it is steeper than 45° (the web app's key 5).
pub fn align_view(yaw: f64, pitch: f64) -> (f64, f64) {
    // Halves round up, as the web app's Math.round does.
    let y = (yaw / 90.0 + 0.5).floor() * 90.0;
    let y = if y > 180.0 { y - 360.0 } else if y <= -180.0 { y + 360.0 } else { y };
    (y, if pitch.abs() > 45.0 { pitch.signum() * 89.0 } else { 0.0 })
}

impl crate::app::MirrorApp {
    /// Turn the camera to face the nearest side of the scene straight on (or look straight
    /// down or up when it is already steep). Target, distance and lens stay.
    pub fn align_view(&mut self) {
        let (yaw, pitch) = align_view(self.settings.num("cam.yaw", -135.0), self.settings.num("cam.pitch", 30.0));
        self.settings.set("cam.yaw", serde_json::json!(yaw));
        self.settings.set("cam.pitch", serde_json::json!(pitch));
        self.changed();
        self.say(format!("View aligned: yaw {yaw:.0}, pitch {pitch:.0}"));
    }
}

#[cfg(test)]
mod tests {
    //! The cell counts of the web app's test/brush.test.ts, on the same models and hits.
    use super::*;
    use std::collections::HashMap;

    fn model(voxels: &[[i32; 4]]) -> HashMap<Cell, u8> {
        voxels.iter().map(|v| ([v[0], v[1], v[2]], v[3] as u8)).collect()
    }

    #[test]
    fn axis_repeats_along_the_whole_model() {
        // brush.test.ts "mirror and axis modes": one cell in a 4³ model, Z on: 4 cells.
        let z = axis_cells([4, 4, 4], vec![([1, 2, 3], 7)], [false, false, true], true);
        assert_eq!(z.len(), 4);
        assert!(z.iter().enumerate().all(|(t, c)| *c == ([1, 2, t as i32], 7)));
        // X on: every cell with the same y and z.
        let x = axis_cells([5, 4, 3], vec![([1, 2, 1], 7)], [true, false, false], true);
        assert_eq!(x.iter().map(|c| c.0).collect::<Vec<_>>(), (0..5).map(|t| [t, 2, 1]).collect::<Vec<_>>());
        // X and Y: the whole layer; all three: the whole model.
        assert_eq!(axis_cells([5, 4, 3], vec![([1, 2, 1], 7)], [true, true, false], true).len(), 20);
        assert_eq!(axis_cells([5, 4, 3], vec![([1, 2, 1], 7)], [true, true, true], true).len(), 60);
        // Two cells on one row count once; a cell outside along the axis still fills the row.
        assert_eq!(axis_cells([4, 4, 4], vec![([1, 2, 0], 7), ([1, 2, 3], 7)], [false, false, true], true).len(), 4);
        assert_eq!(axis_cells([4, 4, 4], vec![([1, 2, 9], 7)], [false, false, true], true).len(), 4);
        // Patterns keep each cell's colour and order.
        let p = axis_cells([4, 4, 2], vec![([1, 2, 0], 3), ([1, 2, 1], 5)], [false, false, true], false);
        assert_eq!(p, vec![([1, 2, 0], 3), ([1, 2, 1], 3), ([1, 2, 0], 5), ([1, 2, 1], 5)]);
        // No axis: unchanged.
        assert_eq!(axis_cells([4, 4, 4], vec![([1, 2, 3], 7)], [false; 3], true), vec![([1, 2, 3], 7)]);
    }

    #[test]
    fn region_by_volume_and_face() {
        // brush.test.ts "selection: region by volume, face and colour, and box through the model".
        let m = model(&[[0, 0, 0, 1], [1, 0, 0, 1], [1, 0, 1, 2], [4, 4, 4, 1]]);
        let get = |p: Cell| m.get(&p).copied().unwrap_or(0);
        assert_eq!(volume_region([5, 5, 5], [0, 0, 0], &get).len(), 3);
        assert_eq!(volume_region([5, 5, 5], [4, 4, 4], &get).len(), 1);
        assert!(volume_region([5, 5, 5], [2, 2, 2], &get).is_empty());
        // The face seen from above at (0, 0, 0): (1, 0, 0) is covered by (1, 0, 1), so it is alone.
        assert_eq!(face_region([5, 5, 5], [0, 0, 0], [0, 0, 1], false, false, &get), vec![[0, 0, 0]]);
        // From below both are open, and joined.
        assert_eq!(face_region([5, 5, 5], [0, 0, 0], [0, 0, -1], false, false, &get).len(), 2);
    }

    #[test]
    fn face_region_is_the_flat_face_of_any_colour() {
        // A 4 × 4 slab of two colours with a 2 × 2 block standing on one corner.
        let mut v = vec![];
        for x in 0..4 {
            for y in 0..4 {
                v.push([x, y, 0, if x < 2 { 1 } else { 2 }]);
            }
        }
        for x in 0..2 {
            for y in 0..2 {
                v.push([x, y, 1, 3]);
            }
        }
        let m = model(&v);
        let get = |p: Cell| m.get(&p).copied().unwrap_or(0);
        let size = [6, 6, 6];
        // The slab's top around the block: 12 cells, both colours (Region by Face).
        assert_eq!(face_region(size, [3, 3, 0], [0, 0, 1], false, false, &get).len(), 12);
        // The Face brush's Colour rule: only the clicked colour.
        assert_eq!(face_region(size, [3, 3, 0], [0, 0, 1], true, false, &get).len(), 8);
        // The block's top is its own face, one layer up.
        assert_eq!(face_region(size, [0, 0, 1], [0, 0, 1], false, false, &get).len(), 4);
        // A side face: the slab's and the block's cells in the x = 0 plane, joined.
        assert_eq!(face_region(size, [0, 3, 0], [-1, 0, 0], false, false, &get).len(), 6);
        // The whole piece.
        assert_eq!(volume_region(size, [3, 3, 0], &get).len(), 20);
    }

    #[test]
    fn filled_and_centred_shapes() {
        // brush.test.ts "box, line, square and circle".
        assert_eq!(filled_rect([0, 0, 2], [3, 1, 2], 2).len(), 8);
        assert_eq!(centre_cells([5, 5, 0], [7, 5, 0], 2, false, true).len(), 25);
        assert_eq!(centre_cells([5, 5, 0], [7, 5, 0], 2, true, true).len(), 21);
        // The outline of the same square: 5 × 5 less the 3 × 3 inside.
        assert_eq!(centre_cells([5, 5, 0], [7, 5, 0], 2, false, false).len(), 16);
        assert!(centre_cells([5, 5, 3], [7, 6, 3], 2, false, true).iter().all(|c| c[2] == 3));
        assert_eq!(centre_cells([5, 5, 0], [5, 5, 0], 2, true, true), vec![[5, 5, 0]]);
    }

    #[test]
    fn align_view_snaps_to_faces() {
        assert_eq!(align_view(-135.0, 30.0), (-90.0, 0.0));
        assert_eq!(align_view(100.0, 50.0), (90.0, 89.0));
        assert_eq!(align_view(170.0, -60.0), (180.0, -89.0));
        assert_eq!(align_view(-170.0, 10.0), (180.0, 0.0));
        assert_eq!(align_view(20.0, -44.0), (0.0, 0.0));
    }
}
