//! What a selection rectangle dragged on the Model view takes.
//!
//! Marquee Rect while editing (`voxels_in`) goes all the way through, as in MagicaVoxel: a voxel
//! is taken when any part of it falls inside the rectangle on screen (touching its edge counts),
//! however many voxels are in front of it, so a rectangle across a model takes the whole slice
//! under it and a model can be cut apart.
//!
//! A drag on empty space in the world (`object_in`) takes an object when a voxel of it that you
//! can see falls inside the rectangle; objects hidden behind others are left (an empty model, or
//! a group with nothing in it, by its box).
//!
//! Everything is measured with the view's own `Lens` (the same `project` that draws the
//! rectangle and the outlines, and the same `ray` that picks), in egui points: the rectangle,
//! the view's rect and the pointer are all in points, whatever the display scale.
//!
//! Work: one pass over the model's voxel list (or, in the world, the voxels of the objects whose
//! box meets the rectangle). Each voxel first goes through a cheap screen test (its centre's
//! distance from the rectangle against its largest size on screen); only voxels that pass have
//! their faces clipped to the rectangle. In the world, a voxel with all six neighbours filled is
//! skipped, and a few rays are sent from the clipped part of an open face towards the camera (at
//! most `MAX_SAMPLES` per face, stopping at the first one that gets through).

use crate::view::Lens;
use eframe::egui::{Pos2, Rect};
use magic_prism::scene::{apply, Placed};
use magic_prism::vox::{Rot3, VoxFile, IDENTITY};

/// The most rays tried for one face before it counts as hidden.
const MAX_SAMPLES: usize = 48;
/// Half a voxel's diagonal.
const HALF_DIAG: f64 = 0.866_025_4;

/// How cells sit in the world: world point = R q + shift (a placement's rotation about its
/// pivot, as `scene::transform_voxel` places cells; the identity for world cells).
#[derive(Clone, Copy, Debug)]
pub struct Space {
    rot: Rot3,
    shift: [f64; 3],
}

impl Space {
    pub const WORLD: Space = Space { rot: IDENTITY, shift: [0.0; 3] };

    /// A placed model's cells: world point = R (q - floor(size / 2)) + T.
    pub fn placed(file: &VoxFile, p: &Placed) -> Space {
        let s = file.models[p.model].size;
        let piv = apply(&p.rotation, [s[0] / 2, s[1] / 2, s[2] / 2]);
        Space { rot: p.rotation, shift: [0, 1, 2].map(|i| (p.translation[i] - piv[i]) as f64) }
    }

    fn to_world(&self, q: [f64; 3]) -> [f64; 3] {
        let r = &self.rot;
        [0, 1, 2].map(|i| r[i * 3] as f64 * q[0] + r[i * 3 + 1] as f64 * q[1] + r[i * 3 + 2] as f64 * q[2] + self.shift[i])
    }

    /// A world direction in cell space (Rᵀ d).
    fn dir_in(&self, d: [f64; 3]) -> [f64; 3] {
        let r = &self.rot;
        [0, 1, 2].map(|i| r[i] as f64 * d[0] + r[3 + i] as f64 * d[1] + r[6 + i] as f64 * d[2])
    }

    fn point_in(&self, w: [f64; 3]) -> [f64; 3] {
        self.dir_in([0, 1, 2].map(|i| w[i] - self.shift[i]))
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

const NORMALS: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/// The rectangle test for one view: a lens, a screen rectangle (points), and a block of cells
/// placed in the world (`space`) whose filled cells (`lo`..=`hi`) can hide each other.
pub struct RectTest<'a> {
    lens: &'a Lens,
    rect: Rect,
    space: Space,
    lo: [i32; 3],
    hi: [i32; 3],
    /// The camera in cell space: its position and looking direction.
    eye: [f64; 3],
    fwd: [f64; 3],
    ortho: bool,
    /// Screen points per world unit at distance 1 (perspective) or anywhere (orthographic).
    per_unit: f64,
}

impl<'a> RectTest<'a> {
    pub fn new(lens: &'a Lens, rect: Rect, space: Space, lo: [i32; 3], hi: [i32; 3]) -> Self {
        let c = &lens.cam;
        RectTest {
            lens,
            rect,
            space,
            lo,
            hi,
            eye: space.point_in(c.position),
            fwd: space.dir_in(c.forward),
            ortho: c.orthographic,
            per_unit: lens.rect.height() as f64 / (2.0 * c.scale),
        }
    }

    /// Could any part of cell `c` be on screen inside the rectangle? (Its centre against the
    /// rectangle grown by the most a cell can reach from its centre on screen.) Cells behind the
    /// camera are out; cells right at a perspective camera are let through to the face test.
    fn near(&self, c: [i32; 3]) -> bool {
        let w = self.space.to_world(c.map(|v| v as f64 + 0.5));
        let cam = &self.lens.cam;
        let d = sub(w, cam.position);
        let z = dot(d, cam.forward);
        let reach = if self.ortho {
            if z < -HALF_DIAG {
                return false;
            }
            HALF_DIAG * self.per_unit
        } else {
            if z < -HALF_DIAG {
                return false;
            }
            if z <= HALF_DIAG + 0.25 {
                return true;
            }
            // A point offset by e from P (depth z, off-axis slope u) moves on screen by at most
            // e (1 + u) / (z - e) world units at distance 1.
            let u = dot(d, cam.right).hypot(dot(d, cam.up)) / z;
            HALF_DIAG * (1.0 + u) / (z - HALF_DIAG) * self.per_unit
        };
        let Some(p) = self.lens.project(w) else { return !self.ortho };
        let r = self.rect.expand(reach as f32 + 1.0);
        r.contains(p)
    }

    /// Whether any part of cell `c` falls inside the rectangle on screen, hidden or not.
    pub fn covered(&self, c: [i32; 3]) -> bool {
        if !self.near(c) {
            return false;
        }
        // Most cells under a big rectangle have their centre in it: no faces to clip.
        let w = self.space.to_world(c.map(|v| v as f64 + 0.5));
        if self.lens.project(w).is_some_and(|p| self.rect.contains(p)) {
            return true;
        }
        NORMALS.iter().any(|&n| self.face_in_rect(c, n))
    }

    /// The face of cell `c` facing `n` meets the rectangle on screen (seen from either side).
    fn face_in_rect(&self, c: [i32; 3], n: [i32; 3]) -> bool {
        let a = (0..3).find(|&i| n[i] != 0).unwrap();
        let (u, v) = ((a + 1) % 3, (a + 2) % 3);
        let mut quad = Vec::with_capacity(4);
        for (du, dv) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let mut q = [0.0; 3];
            q[a] = (c[a] + i32::from(n[a] > 0)) as f64;
            q[u] = c[u] as f64 + du;
            q[v] = c[v] as f64 + dv;
            match self.lens.project(self.space.to_world(q)) {
                Some(p) => quad.push(p),
                None => return false,
            }
        }
        !clip(&quad, self.rect).is_empty()
    }

    /// Whether a visible part of cell `c` (filled) falls inside the rectangle. `solid` says
    /// which cells are filled.
    pub fn seen(&self, c: [i32; 3], solid: &impl Fn([i32; 3]) -> bool) -> bool {
        let mut open = [false; 6];
        for (k, n) in NORMALS.iter().enumerate() {
            open[k] = !solid([c[0] + n[0], c[1] + n[1], c[2] + n[2]]);
        }
        if !open.contains(&true) || !self.near(c) {
            return false;
        }
        (0..6).any(|k| open[k] && self.face_seen(c, NORMALS[k], solid))
    }

    /// The face of cell `c` facing `n`: in the rectangle on screen, and seen from the camera
    /// somewhere in the part inside the rectangle.
    fn face_seen(&self, c: [i32; 3], n: [i32; 3], solid: &impl Fn([i32; 3]) -> bool) -> bool {
        let a = (0..3).find(|&i| n[i] != 0).unwrap();
        let (u, v) = ((a + 1) % 3, (a + 2) % 3);
        let plane = (c[a] + i32::from(n[a] > 0)) as f64;
        let nf = n.map(|x| x as f64);
        // Facing the camera?
        let mut mid = c.map(|x| x as f64 + 0.5);
        mid[a] = plane;
        let towards = if self.ortho { self.fwd.map(|x| -x) } else { sub(self.eye, mid) };
        let l = len(towards);
        if l < 1e-9 || dot(nf, towards) / l <= 1e-3 {
            return false;
        }
        // The face on screen, clipped to the rectangle (edges included).
        let mut quad = Vec::with_capacity(4);
        for (du, dv) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let mut q = [0.0; 3];
            q[a] = plane;
            q[u] = c[u] as f64 + du;
            q[v] = c[v] as f64 + dv;
            match self.lens.project(self.space.to_world(q)) {
                Some(p) => quad.push(p),
                None => return false,
            }
        }
        let part = clip(&quad, self.rect);
        if part.is_empty() {
            return false;
        }
        // Look back at the camera from points of that part, on the face.
        samples(&part).into_iter().any(|s| {
            let (o, d) = self.lens.ray(s);
            let (o, d) = (self.space.point_in(o), self.space.dir_in(d));
            if d[a].abs() < 1e-12 {
                return false;
            }
            let t = (plane - o[a]) / d[a];
            let mut p = [0, 1, 2].map(|i| o[i] + d[i] * t);
            // Kept on the face a thousandth of a voxel in from its edges (a touching edge or
            // corner: looking from the edge itself, views at exactly 45° graze the next voxel's
            // edge and see through it), and just off it on the open side.
            for i in [u, v] {
                p[i] = p[i].clamp(c[i] as f64 + 1e-3, c[i] as f64 + 1.0 - 1e-3);
            }
            p[a] = plane + nf[a] * 1e-4;
            self.clear_to_camera(p, solid)
        })
    }

    /// Whether nothing filled lies between cell-space point `p` and the camera.
    fn clear_to_camera(&self, p: [f64; 3], solid: &impl Fn([i32; 3]) -> bool) -> bool {
        let (dir, reach) = if self.ortho {
            (self.fwd.map(|x| -x), dot(sub(p, self.eye), self.fwd))
        } else {
            let d = sub(self.eye, p);
            let l = len(d);
            (d.map(|x| x / l.max(1e-12)), l)
        };
        if reach <= 0.0 {
            return false;
        }
        crate::edit::march(p, dir, self.lo, self.hi, |cell| solid(cell) && dot(sub(cell.map(|x| x as f64 + 0.5), p), dir) < reach).is_none()
    }
}

/// A convex polygon clipped to a rectangle, edges included (Sutherland-Hodgman). Empty when
/// they don't meet; a polygon only touching the rectangle comes back as points on its edge.
pub fn clip(poly: &[Pos2], r: Rect) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = poly.to_vec();
    // (axis, bound, keep the side >= bound?)
    for (axis, bound, above) in [(0, r.min.x, true), (0, r.max.x, false), (1, r.min.y, true), (1, r.max.y, false)] {
        if out.is_empty() {
            break;
        }
        let at = |p: Pos2| if axis == 0 { p.x } else { p.y };
        let inside = |p: Pos2| if above { at(p) >= bound } else { at(p) <= bound };
        let input = std::mem::take(&mut out);
        for i in 0..input.len() {
            let (p, q) = (input[i], input[(i + 1) % input.len()]);
            let (ip, iq) = (inside(p), inside(q));
            if ip {
                out.push(p);
            }
            if ip != iq {
                let t = (bound - at(p)) / (at(q) - at(p));
                let mut x = p + (q - p) * t;
                // Exactly on the bound, whatever the rounding.
                if axis == 0 {
                    x.x = bound;
                } else {
                    x.y = bound;
                }
                out.push(x);
            }
        }
    }
    out
}

/// Points of a convex polygon (screen points) to look from: its middle, its corners and the
/// middles of its sides, then a grid over it (about one point every 3 screen points, at most
/// 6 × 6), up to MAX_SAMPLES.
fn samples(poly: &[Pos2]) -> Vec<Pos2> {
    let n = poly.len() as f32;
    let mid = poly.iter().fold(Pos2::ZERO, |a, p| a + p.to_vec2()) / n;
    let mut out = vec![mid];
    out.extend_from_slice(poly);
    for i in 0..poly.len() {
        out.push(poly[i] + (poly[(i + 1) % poly.len()] - poly[i]) * 0.5);
    }
    let b = Rect::from_points(poly);
    let k = ((b.width().max(b.height()) / 3.0).ceil() as usize).clamp(0, 6);
    if k >= 2 && poly.len() >= 3 {
        for i in 0..k {
            for j in 0..k {
                let p = Pos2::new(b.min.x + b.width() * (i as f32 + 0.5) / k as f32, b.min.y + b.height() * (j as f32 + 0.5) / k as f32);
                if convex_contains(poly, p) {
                    out.push(p);
                }
            }
        }
    }
    out.truncate(MAX_SAMPLES);
    out
}

fn convex_contains(poly: &[Pos2], p: Pos2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let c = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        if c.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// The edited model's voxels (model coordinates) that the rectangle takes: every one with any
/// part inside it on screen, all the way through the model.
pub fn voxels_in(lens: &Lens, rect: Rect, file: &VoxFile, model: usize, place: &Placed) -> Vec<[i32; 3]> {
    let m = &file.models[model];
    let hi = [m.size[0] - 1, m.size[1] - 1, m.size[2] - 1];
    let test = RectTest::new(lens, rect, Space::placed(file, place), [0; 3], hi);
    m.voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).filter(|&c| test.covered(c)).collect()
}

/// A world box [lo, hi + 1) on screen meets the rectangle (its faces clipped to it).
pub fn box_meets(lens: &Lens, rect: Rect, lo: [i32; 3], hi: [i32; 3]) -> bool {
    let (a, b) = (lo.map(|v| v as f64), hi.map(|v| v as f64 + 1.0));
    let corner = |i: usize| [if i & 1 == 0 { a[0] } else { b[0] }, if i & 2 == 0 { a[1] } else { b[1] }, if i & 4 == 0 { a[2] } else { b[2] }];
    let faces = [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]];
    faces.iter().any(|f| {
        let pts: Option<Vec<Pos2>> = f.iter().map(|&i| lens.project(corner(i))).collect();
        pts.is_some_and(|p| !clip(&p, rect).is_empty())
    })
}

/// World mode: whether the rectangle takes an object whose models are `places` (an empty list
/// for an empty group) and whose box is `lo`..=`hi`. `solid` is what the Model view draws (the
/// scene grid), which also hides voxels; `grid` its bounds.
pub fn object_in(lens: &Lens, rect: Rect, file: &VoxFile, places: &[Placed], (lo, hi): ([i32; 3], [i32; 3]), grid: ([i32; 3], [i32; 3]), solid: &impl Fn([i32; 3]) -> bool) -> bool {
    if !box_meets(lens, rect, lo, hi) {
        return false;
    }
    if places.iter().all(|p| file.models[p.model].voxels.is_empty()) {
        return true;
    }
    let test = RectTest::new(lens, rect, Space::WORLD, grid.0, grid.1);
    places.iter().any(|p| file.models[p.model].voxels.iter().any(|v| test.seen(magic_prism::scene::transform_voxel(file, p, v[0] as i32, v[1] as i32, v[2] as i32), solid)))
}

#[cfg(test)]
mod tests {
    //! Tim's case: four voxels in a row seen from straight above, with rectangles that enclose
    //! them, only partly cover the end ones, are drawn in each direction, over voxels below,
    //! on a turned and moved model, in a wide view, and in a view that isn't at the window's
    //! corner (a 4K display at 250% is 1536 × 864 points, with panels to the left and above).
    use super::*;
    use eframe::egui::{vec2, Rect};
    use magic_prism::scene::transform_voxel;
    use magic_prism::settings::{self, Snapshot};
    use magic_prism::vox::Model;
    use serde_json::json;
    use std::collections::HashSet;

    type Cells = HashSet<[i32; 3]>;

    fn lens(rect: Rect, target: [f64; 3], yaw: f64, pitch: f64, ortho: bool) -> Lens {
        let mut s = Snapshot(Default::default());
        s.set("cam.target", json!(target));
        s.set("cam.yaw", json!(yaw));
        s.set("cam.pitch", json!(pitch));
        s.set("cam.distance", json!(60.0));
        s.set("cam.fov", json!(45.0));
        s.set("cam.orthoSize", json!(30.0));
        s.set("cam.projection", json!(if ortho { "orth" } else { "pers" }));
        // The Model view's camera.
        Lens { cam: crate::camera::frame(&s, 0.0).camera, rect }
    }

    /// A file whose model 0 is `size` with `cells` (colour 1).
    fn file(size: [i32; 3], cells: &[[i32; 3]]) -> VoxFile {
        let mut f = magic_prism::vox::parse(&magic_prism::vox_write::new_scene()).unwrap();
        f.models[0] = Model { size, voxels: cells.iter().map(|c| [c[0] as u8, c[1] as u8, c[2] as u8, 1]).collect() };
        f
    }

    /// The row: x 2..=5 at y 3, z 1, in a 8 × 8 × 4 model; optionally on a full slab at z 0.
    fn row_model(slab: bool) -> (VoxFile, Cells, Vec<[i32; 3]>) {
        let row: Vec<[i32; 3]> = (2..=5).map(|x| [x, 3, 1]).collect();
        let mut all: Vec<[i32; 3]> = row.clone();
        if slab {
            for x in 0..8 {
                for y in 0..8 {
                    all.push([x, y, 0]);
                }
            }
        }
        let f = file([8, 8, 4], &all);
        (f, all.into_iter().collect(), row)
    }

    /// The screen box of the row's top faces (model coordinates) as placed.
    fn top_box(lens: &Lens, f: &VoxFile, p: &Placed, row: &[[i32; 3]]) -> Rect {
        let sp = Space::placed(f, p);
        let mut pts = vec![];
        for c in row {
            for (du, dv) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                pts.push(lens.project(sp.to_world([c[0] as f64 + du, c[1] as f64 + dv, c[2] as f64 + 1.0])).unwrap());
            }
        }
        Rect::from_points(&pts)
    }

    /// The visible-voxel rule (`RectTest::seen`, what the world rectangle uses for objects).
    fn take(lens: &Lens, r: Rect, f: &VoxFile, p: &Placed, cells: &Cells) -> Cells {
        let m = &f.models[0];
        let hi = [m.size[0] - 1, m.size[1] - 1, m.size[2] - 1];
        let test = RectTest::new(lens, r, Space::placed(f, p), [0; 3], hi);
        let solid = |c: [i32; 3]| cells.contains(&c);
        m.voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).filter(|&c| test.seen(c, &solid)).collect()
    }

    /// What Marquee Rect takes while editing: everything under the rectangle, all the way through.
    fn through(lens: &Lens, r: Rect, f: &VoxFile, p: &Placed) -> Cells {
        voxels_in(lens, r, f, 0, p).into_iter().collect()
    }

    /// What the view did before: voxels whose centres are inside the rectangle, front and back.
    fn centres_inside(lens: &Lens, r: Rect, f: &VoxFile, p: &Placed) -> Cells {
        f.models[0].voxels.iter().map(|v| [v[0] as i32, v[1] as i32, v[2] as i32]).filter(|c| lens.project(transform_voxel(f, p, c[0], c[1], c[2]).map(|v| v as f64 + 0.5)).is_some_and(|q| r.contains(q))).collect()
    }

    fn world_centre(f: &VoxFile, p: &Placed, c: [f64; 3]) -> [f64; 3] {
        Space::placed(f, p).to_world(c)
    }

    const VIEWS: [(bool, f64); 6] = [(true, 90.0), (false, 90.0), (true, 89.99), (false, 89.99), (true, 89.0), (false, 89.0)];

    /// Rectangles of every kind over the row, in every view: always the four row voxels.
    fn row_cases(f: &VoxFile, cells: &Cells, row: &[[i32; 3]], p: &Placed, view: Rect, yaw: f64) {
        let want: Cells = row.iter().copied().collect();
        let target = world_centre(f, p, [4.0, 3.5, 2.0]);
        for (ortho, pitch) in VIEWS {
            let l = lens(view, target, yaw, pitch, ortho);
            let b = top_box(&l, f, p, row);
            let along_x = b.width() > b.height();
            // One voxel's size on screen along the row, and across it.
            let (cell, across) = if along_x { (b.width() / 4.0, b.height()) } else { (b.height() / 4.0, b.width()) };
            let what = format!("ortho {ortho} pitch {pitch} yaw {yaw} view {view:?}");
            // Enclosing the row, from each corner to the opposite one.
            let r = b.shrink(1.0);
            for (a, z) in [(r.left_top(), r.right_bottom()), (r.right_bottom(), r.left_top()), (r.right_top(), r.left_bottom()), (r.left_bottom(), r.right_top())] {
                assert_eq!(take(&l, Rect::from_two_pos(a, z), f, p, cells), want, "inside the row's outline, {what}");
            }
            // Only a quarter of each end voxel and a thin band off the row's middle line: no
            // voxel centre is inside.
            let k = cell * 0.75;
            let band = |lo: f32, hi: f32| lo + (hi - lo) * 0.1..=lo + (hi - lo) * 0.3;
            let r = if along_x {
                let y = band(b.top(), b.bottom());
                Rect::from_min_max(Pos2::new(b.left() + k, *y.start()), Pos2::new(b.right() - k, *y.end()))
            } else {
                let x = band(b.left(), b.right());
                Rect::from_min_max(Pos2::new(*x.start(), b.top() + k), Pos2::new(*x.end(), b.bottom() - k))
            };
            assert!(across > 4.0, "{what}");
            assert_eq!(take(&l, r, f, p, cells), want, "partly over the end voxels, {what}");
            assert!(centres_inside(&l, r, f, p).len() < 4, "the old centre rule misses some here, {what}");
        }
    }

    #[test]
    fn a_row_of_four_seen_from_above() {
        let (f, cells, row) = row_model(false);
        let p = Placed { model: 0, rotation: IDENTITY, translation: [0, 0, 0], flags: 0 };
        let view = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        for yaw in [0.0, 90.0, -90.0, 180.0] {
            row_cases(&f, &cells, &row, &p, view, yaw);
        }
        // Enclosing it with room to spare (nothing else around): the four.
        let l = lens(view, [0.0, -0.5, 0.0], 0.0, 89.99, true);
        let b = top_box(&l, &f, &p, &row).expand(6.0);
        assert_eq!(take(&l, b, &f, &p, &cells), cells);
        // A rectangle that only touches the row's outline takes the voxels it touches.
        let b = top_box(&l, &f, &p, &row);
        let touch = Rect::from_min_max(Pos2::new(b.left() - 30.0, b.top() - 30.0), Pos2::new(b.left(), b.top()));
        assert_eq!(take(&l, touch, &f, &p, &cells).len(), 1);
        // One just short of it takes none.
        let short = Rect::from_min_max(Pos2::new(b.left() - 30.0, b.top() - 30.0), Pos2::new(b.left() - 0.5, b.top() - 0.5));
        assert!(take(&l, short, &f, &p, &cells).is_empty());
    }

    #[test]
    fn a_row_on_a_slab_leaves_the_voxels_under_it() {
        let (f, cells, row) = row_model(true);
        let p = Placed { model: 0, rotation: IDENTITY, translation: [0, 0, 0], flags: 0 };
        let view = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        for yaw in [0.0, 90.0] {
            row_cases(&f, &cells, &row, &p, view, yaw);
        }
        // The old rule took the slab voxels under the row as well (front and back).
        let l = lens(view, [0.0, -0.5, 0.0], 0.0, 89.99, true);
        let r = top_box(&l, &f, &p, &row).shrink(1.0);
        let old = centres_inside(&l, r, &f, &p);
        assert!(old.contains(&[3, 3, 0]) && old.contains(&[4, 3, 0]), "{old:?}");
        let new = take(&l, r, &f, &p, &cells);
        assert!(!new.contains(&[3, 3, 0]) && new.len() == 4);
        // A rectangle over the whole model from above: the row and the slab cells you can see
        // (64 - 4 under the row), and none of those under it.
        let all = take(&l, view, &f, &p, &cells);
        assert_eq!(all.len(), 4 + 60);
        assert!(row.iter().all(|c| !all.contains(&[c[0], c[1], 0])));
        // From the side (yaw 0, level), looking along -X: the row's +X end hides the rest of the
        // row, and the slab's +X column hides the slab.
        let side = lens(view, [0.0, -0.5, 0.0], 0.0, 0.0, true);
        let seen = take(&side, view, &f, &p, &cells);
        assert!(seen.contains(&[5, 3, 1]) && !seen.contains(&[4, 3, 1]), "{seen:?}");
        assert!(seen.iter().filter(|c| c[2] == 0).all(|c| c[0] == 7), "{seen:?}");
    }

    #[test]
    fn marquee_rect_goes_all_the_way_through() {
        // The row on the slab, from above: a rectangle over the row takes the row and the slab
        // voxels under it; over the whole model, every voxel.
        let (f, cells, row) = row_model(true);
        let p = Placed { model: 0, rotation: IDENTITY, translation: [0, 0, 0], flags: 0 };
        let view = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        for (ortho, pitch) in VIEWS {
            let l = lens(view, world_centre(&f, &p, [4.0, 3.5, 2.0]), 0.0, pitch, ortho);
            let r = top_box(&l, &f, &p, &row).shrink(1.0);
            let got = through(&l, r, &f, &p);
            for c in &row {
                assert!(got.contains(c) && got.contains(&[c[0], c[1], 0]), "{c:?} {ortho} {pitch}: {got:?}");
            }
            assert_eq!(through(&l, view, &f, &p), cells);
        }
        // From the side, looking along -X: a thin rectangle across the slab's height takes the
        // whole slice of it, front to back, not only the +X column you can see.
        let side = lens(view, world_centre(&f, &p, [4.0, 4.0, 1.0]), 0.0, 0.0, true);
        let sp = Space::placed(&f, &p);
        let a = side.project(sp.to_world([8.0, 3.2, 0.2])).unwrap();
        let b = side.project(sp.to_world([8.0, 3.8, 0.8])).unwrap();
        let got = through(&side, Rect::from_two_pos(a, b), &f, &p);
        let want: Cells = (0..8).map(|x| [x, 3, 0]).collect();
        assert_eq!(got, want);
        // Nothing outside the rectangle: a rectangle off the model takes nothing.
        let off = Rect::from_min_size(Pos2::new(-500.0, -500.0), vec2(20.0, 20.0));
        assert!(through(&side, off, &f, &p).is_empty());
    }

    #[test]
    fn a_turned_and_moved_model_in_odd_views() {
        let (f, cells, row) = row_model(true);
        let turns: [Rot3; 3] = [[0, -1, 0, 1, 0, 0, 0, 0, 1], [-1, 0, 0, 0, -1, 0, 0, 0, 1], [0, 1, 0, 1, 0, 0, 0, 0, 1]];
        let views = [
            Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 500.0)),
            Rect::from_min_size(Pos2::new(312.0, 87.0), vec2(700.0, 1100.0)),
            // A 4K display at 250%: 1536 × 864 points, the view inset by panels.
            Rect::from_min_max(Pos2::new(260.0, 64.0), Pos2::new(1536.0 - 300.0, 864.0 - 180.0)),
        ];
        for rot in turns {
            let p = Placed { model: 0, rotation: rot, translation: [17, -9, 5], flags: 0 };
            for view in views {
                for yaw in [0.0, 90.0] {
                    row_cases(&f, &cells, &row, &p, view, yaw);
                }
            }
        }
    }

    /// The first voxel under each of many points in the rectangle (what the Model view draws),
    /// against what the rectangle takes: everything seen is taken, and in a slanted view of an
    /// uneven model nothing hidden is.
    #[test]
    fn matches_what_rays_through_the_rectangle_hit() {
        let mut v = vec![];
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        for x in 0..10 {
            for y in 0..10 {
                for z in 0..(1 + rnd() % 5) as i32 {
                    v.push([x, y, z]);
                }
            }
        }
        let f = file([10, 10, 6], &v);
        let cells: Cells = v.iter().copied().collect();
        let p = Placed { model: 0, rotation: [0, -1, 0, 1, 0, 0, 0, 0, 1], translation: [3, 4, -2], flags: 0 };
        let sp = Space::placed(&f, &p);
        let view = Rect::from_min_size(Pos2::new(40.0, 30.0), vec2(900.0, 600.0));
        for (ortho, yaw, pitch) in [(true, -135.0, 30.0), (false, -120.0, 40.0), (false, 20.0, 60.0)] {
            let l = lens(view, sp.to_world([5.0, 5.0, 2.0]), yaw, pitch, ortho);
            let r = Rect::from_min_max(Pos2::new(400.0, 250.0), Pos2::new(530.0, 340.0));
            let got = take(&l, r, &f, &p, &cells);
            let mut hit = Cells::new();
            let n = 260;
            for i in 0..=n {
                for j in 0..=n {
                    let s = Pos2::new(r.left() + r.width() * i as f32 / n as f32, r.top() + r.height() * j as f32 / n as f32);
                    let (o, d) = l.ray(s);
                    if let Some((c, _)) = crate::edit::march(sp.point_in(o), sp.dir_in(d), [0; 3], [9, 9, 5], |c| cells.contains(&c)) {
                        hit.insert(c);
                    }
                }
            }
            assert!(!hit.is_empty());
            let missed: Vec<_> = hit.difference(&got).collect();
            assert!(missed.is_empty(), "seen but not taken: {missed:?}");
            // Anything taken that no ray hit is only a sliver at the rectangle's edge or between
            // the rays.
            let extra: Vec<_> = got.difference(&hit).collect();
            assert!(extra.len() <= 3, "taken but not seen: {extra:?} ({ortho} {yaw} {pitch})");
            // Hidden voxels (with all their faces covered, or behind others) are never taken.
            assert!(got.len() < centres_inside(&l, r, &f, &p).len() + hit.len());
        }
    }

    #[test]
    fn objects_by_their_visible_voxels_or_their_box() {
        // Two 2 × 2 × 2 models side by side and a third right under the first (hidden from
        // above), plus an empty model's box.
        let mut f = file([2, 2, 2], &[[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 0, 1], [1, 0, 1], [0, 1, 1], [1, 1, 1]]);
        f.models.push(Model { size: [4, 4, 4], voxels: vec![] });
        let a = Placed { model: 0, rotation: IDENTITY, translation: [1, 1, 3], flags: 0 };
        let b = Placed { model: 0, rotation: IDENTITY, translation: [11, 1, 3], flags: 0 };
        let under = Placed { model: 0, rotation: IDENTITY, translation: [1, 1, 1], flags: 0 };
        let empty = Placed { model: 1, rotation: IDENTITY, translation: [22, 2, 2], flags: 0 };
        let mut solid = Cells::new();
        for p in [&a, &b, &under] {
            for v in &f.models[0].voxels {
                solid.insert(transform_voxel(&f, p, v[0] as i32, v[1] as i32, v[2] as i32));
            }
        }
        let grid = ([-5, -5, -5], [40, 20, 20]);
        let bx = |p: &Placed| magic_prism::scene::bounds(&f, p);
        let view = Rect::from_min_size(Pos2::new(100.0, 50.0), vec2(1200.0, 700.0));
        let l = lens(view, [12.0, 1.0, 3.0], 0.0, 89.99, true);
        let screen = |w: [f64; 3]| l.project(w).unwrap();
        let has = |r: Rect, p: &Placed| object_in(&l, r, &f, std::slice::from_ref(p), bx(p), grid, &|c| solid.contains(&c));
        // A rectangle over a corner of model a's top (not its middle) takes it; the model under
        // it is hidden and is not taken.
        let c = screen([1.2, 1.2, 4.0]);
        let r = Rect::from_center_size(c, vec2(4.0, 4.0));
        assert!(has(r, &a));
        assert!(!has(r, &under));
        assert!(!has(r, &b));
        // From below, the other way round.
        let lb = lens(view, [12.0, 1.0, 3.0], 0.0, -89.99, true);
        let r = Rect::from_center_size(lb.project([1.2, 1.2, 1.0]).unwrap(), vec2(4.0, 4.0));
        assert!(object_in(&lb, r, &f, std::slice::from_ref(&under), bx(&under), grid, &|c| solid.contains(&c)));
        assert!(!object_in(&lb, r, &f, std::slice::from_ref(&a), bx(&a), grid, &|c| solid.contains(&c)));
        // An empty model: by its box, even only touching an edge.
        let (lo, hi) = bx(&empty);
        let e = screen([hi[0] as f64 + 1.0, hi[1] as f64 + 1.0, hi[2] as f64 + 1.0]);
        let touching = Rect::from_min_max(Pos2::new(e.x.min(screen([lo[0] as f64, 0.0, 0.0]).x.max(e.x - 1e3)), e.y), e + vec2(20.0, 20.0));
        assert!(has(touching, &empty));
        assert!(!has(touching.translate(vec2(2.0, 2.0)), &empty));
        // A rectangle between the models takes nothing.
        let gap = Rect::from_center_size(screen([7.0, 2.0, 5.0]), vec2(10.0, 10.0));
        assert!(!has(gap, &a) && !has(gap, &b) && !has(gap, &empty));
    }

    /// A rectangle over a whole solid 128³ model takes all of it (Marquee Rect goes through), and
    /// how long it takes (a 256³ model has 8 times the voxels).
    #[test]
    fn a_big_solid_model_stays_quick() {
        let n = 128;
        let mut v = Vec::with_capacity(n * n * n);
        for z in 0..n as i32 {
            for y in 0..n as i32 {
                for x in 0..n as i32 {
                    v.push([x, y, z]);
                }
            }
        }
        let f = file([n as i32; 3], &v);
        let p = Placed { model: 0, rotation: IDENTITY, translation: [0, 0, 0], flags: 0 };
        let view = Rect::from_min_size(Pos2::ZERO, vec2(1536.0, 864.0));
        let mut s = Snapshot(Default::default());
        s.set("cam.target", json!([0.0, 0.0, 0.0]));
        s.set("cam.yaw", json!(-135.0));
        s.set("cam.pitch", json!(30.0));
        s.set("cam.distance", json!(600.0));
        let l = Lens { cam: settings::frame(&s, 0.0).camera, rect: view };
        let t = std::time::Instant::now();
        let got = voxels_in(&l, view, &f, 0, &p);
        let ms = t.elapsed().as_millis();
        assert_eq!(got.len(), n * n * n);
        eprintln!("128³ solid, whole model in the rectangle: {} voxels taken in {ms} ms (debug build)", got.len());
    }
}
