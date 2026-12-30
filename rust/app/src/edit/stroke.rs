//! Strokes that follow the pointer's whole path. The window looks at the mouse once per screen
//! refresh, and in that time a quick drag crosses many voxels: a brush that only drew where the
//! pointer was at each refresh would leave gaps. So a drag is handed over as the path the
//! pointer took on screen since the last refresh, and the brushes that keep going (Voxel,
//! Pattern and the Marquee brush) draw everywhere along it. The others (Box, Geometry, Face,
//! Transform) are shaped by where the pointer is now, and are drawn again only when that
//! changes the shape.

use super::*;

/// A point on screen (in points).
pub type Point = [f32; 2];

/// How far apart the path is looked at, and how close two looks may get where what's under the
/// pointer jumps between them.
const COARSE: f32 = 4.0;
const FINE: f32 = 0.5;

/// The most cells one refresh stamps with a big pattern: past it, stamps are spaced out.
const PATTERN_CELLS: usize = 1 << 20;

/// Where the Voxel brush last drew in this stroke, and with what (changed settings start over).
pub(super) struct Last {
    with: With,
    at: [i32; 3],
    axis: usize,
}

/// Everything besides the pointer that a stroke's cells depend on.
#[derive(Clone, Copy, PartialEq)]
struct With {
    opts: Options,
    mirror: [bool; 3],
    repeat: [bool; 3],
    ink: u8,
}

/// What a reshaped stroke (Box, Geometry, Face, Transform) was last drawn from.
#[derive(PartialEq)]
pub(super) struct Drawn {
    with: With,
    mods: Mods,
    /// The cell, depth, offset or turns the pointer gives.
    amount: [i32; 3],
    /// Where it is seen from (Geometry is projected from there).
    eye: [f64; 3],
}

/// Look along `path`, closer together wherever two looks in a row aren't `near`.
fn trace<T>(path: &[Point], mut look: impl FnMut(Point) -> T, near: impl Fn(&T, &T) -> bool) -> Vec<(Point, T)> {
    let dist = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mix = |a: Point, b: Point, t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let Some(&first) = path.first() else { return vec![] };
    let mut out = vec![(first, look(first))];
    for w in path.windows(2) {
        let steps = (dist(w[0], w[1]) / COARSE).ceil().clamp(0.0, 1e4) as usize;
        for k in 1..=steps {
            // Still to reach, nearest last.
            let q = mix(w[0], w[1], k as f32 / steps as f32);
            let mut todo = vec![(q, look(q))];
            while let Some((q, v)) = todo.pop() {
                let (p, u) = out.last().unwrap();
                if dist(*p, q) > FINE && !near(u, &v) {
                    let m = mix(*p, q, 0.5);
                    todo.push((q, v));
                    todo.push((m, look(m)));
                } else {
                    out.push((q, v));
                }
            }
        }
    }
    out
}

/// Whether nothing can have been skipped between two looks: the same face, or one beside it.
fn near(a: &Option<Target>, b: &Option<Target>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.normal == b.normal && (0..3).map(|i| (a.hit[i] - b.hit[i]).abs()).sum::<i32>() <= 1,
        (None, None) => true,
        _ => false,
    }
}

impl Editor {
    /// Whether a drag with this tool draws all along the pointer's path (the others are shaped
    /// by where the pointer is now).
    pub(super) fn sweeps(&self) -> bool {
        match self.tool {
            Tool::Attach | Tool::Erase | Tool::Paint => matches!(self.brush, Brush::Voxel | Brush::Pattern),
            Tool::Marquee => self.opts.marquee == MarqueeKind::Brush,
            _ => false,
        }
    }

    fn with(&self) -> With {
        With { opts: self.opts, mirror: self.mirror, repeat: self.axis_repeat, ink: self.ink() }
    }

    fn look_along(&self, baker: &SceneBaker, path: &[Point], ray: &dyn Fn(Point) -> Ray) -> Vec<(Point, Option<Target>)> {
        // (Placed once for the whole path: that walks the scene.)
        let Some(place) = self.edit_placement(baker) else { return vec![] };
        let look = |p| {
            let r = ray(p);
            self.target_in(&baker.file, &place, r.o, r.d)
        };
        trace(path, look, near)
    }

    /// The button went down at the start of `path` (screen points; `ray` gives the world ray
    /// under one) and has moved along the rest of it: the stroke starts at the first point that
    /// is over something to draw on.
    pub fn press_path(&mut self, baker: &mut SceneBaker, path: &[Point], ray: &dyn Fn(Point) -> Ray, mods: Mods) -> Vec<GridBox> {
        let seen = self.look_along(baker, path, ray);
        let Some((k, t)) = seen.iter().enumerate().find_map(|(k, s)| s.1.map(|t| (k, t))) else { return vec![] };
        let mut boxes = self.press(baker, t, ray(seen[k].0), mods);
        if self.dragging() && k + 1 < seen.len() {
            if self.sweeps() {
                let rest: Vec<Target> = seen[k + 1..].iter().filter_map(|s| s.1).collect();
                boxes.extend(self.sweep(baker, &rest, mods));
            } else {
                boxes.extend(self.drag(baker, None, ray(seen[seen.len() - 1].0), mods));
            }
        }
        boxes
    }

    /// The pointer has moved along `path` since the last call (its first point is where that
    /// one ended).
    pub fn drag_path(&mut self, baker: &mut SceneBaker, path: &[Point], ray: &dyn Fn(Point) -> Ray, mods: Mods) -> Vec<GridBox> {
        let Some(&end) = path.last() else { return vec![] };
        if !self.sweeps() {
            return self.drag(baker, None, ray(end), mods);
        }
        let seen: Vec<Target> = self.look_along(baker, path, ray).into_iter().filter_map(|s| s.1).collect();
        self.sweep(baker, &seen, mods)
    }

    /// Draw with a brush that keeps going at each of `targets`, as one change.
    pub(super) fn sweep(&mut self, baker: &mut SceneBaker, targets: &[Target], mods: Mods) -> Vec<GridBox> {
        let Some(mut active) = self.active.take() else { return vec![] };
        let model = active.stroke.model;
        let file = &baker.file;
        let mut stops: Vec<Target> = targets.to_vec();
        stops.dedup();
        let axis = |t: &Target| (0..3).find(|&i| t.normal[i] != 0).unwrap_or(2);
        if self.tool == Tool::Marquee {
            let at: Vec<_> = stops.iter().map(|t| (t.hit, axis(t))).collect();
            let cells = self.swept(&at, &mut active.last);
            if !cells.is_empty() {
                // The brush keeps adding as it moves (or taking away).
                let mods = Mods { add: !mods.remove, ..mods };
                let base = std::mem::take(&mut active.base);
                self.select_into(&base, cells, mods, file);
                active.base = self.selection.clone();
            }
            self.active = Some(active);
            return vec![];
        }
        let cells = if self.brush == Brush::Pattern {
            let each = self.clip.as_ref().map_or(1, |c| c.cells.len().max(1));
            let every = (stops.len() * each).div_ceil(PATTERN_CELLS).max(1);
            let last = stops.len().saturating_sub(1);
            let mut out = vec![];
            for (_, t) in stops.iter().enumerate().filter(|(k, _)| (last - k) % every == 0) {
                out.extend(self.stroke_cells(file, &active, Some(*t), &active.ray0));
            }
            out
        } else {
            let attach = self.tool == Tool::Attach;
            let at: Vec<_> = stops.iter().map(|t| (self.pos(t), axis(t))).collect();
            let cells = self.swept(&at, &mut active.last);
            self.finish_cells(self.on_surface(file, cells, attach, Some(&active.stroke)))
        };
        let changed = self.apply(&mut baker.file, &cells, &mut active.stroke, false);
        self.active = Some(active);
        self.after_cells(baker, model, changed, &mut cells.iter().map(|c| c.0))
    }

    /// The Voxel brush's cells at each of `at` (a cell, and the axis across its face), leaving
    /// out at each stop those it covered at the one before: a big brush dragged a voxel along
    /// adds only its front.
    fn swept(&self, at: &[([i32; 3], usize)], last: &mut Option<Last>) -> Vec<[i32; 3]> {
        let with = self.with();
        let n = self.opts.size.clamp(1, 64);
        let lo = -(n - 1) / 2;
        let slot = move |o: [i32; 3]| {
            let q = o.map(|v| v - lo);
            q.iter().all(|v| (0..n).contains(v)).then(|| (q[0] + n * (q[1] + n * q[2])) as usize)
        };
        // A solid brush is the same on every face.
        let flat = !self.opts.solid && !self.opts.surface;
        let mut shapes: [Option<(Vec<[i32; 3]>, Vec<bool>)>; 3] = [None, None, None];
        let mut fronts: HashMap<([i32; 3], usize), Vec<[i32; 3]>> = HashMap::new();
        let mut before = last.take().filter(|l| l.with == with).map(|l| (l.at, l.axis));
        let mut out = vec![];
        for &(c, axis) in at {
            let axis = if flat { axis } else { 0 };
            if before == Some((c, axis)) {
                continue;
            }
            let (cells, covers) = shapes[axis].get_or_insert_with(|| {
                let cells = self.voxel_shape([0; 3], axis);
                let mut covers = vec![false; (n * n * n) as usize];
                for &o in &cells {
                    covers[slot(o).unwrap()] = true;
                }
                (cells, covers)
            });
            let put = |o: &[i32; 3]| [c[0] + o[0], c[1] + o[1], c[2] + o[2]];
            match before.filter(|b| b.1 == axis) {
                None => out.extend(cells.iter().map(put)),
                Some((b, _)) => {
                    let step = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
                    let front = fronts.entry((step, axis)).or_insert_with(|| {
                        let old = |o: &[i32; 3]| slot([o[0] + step[0], o[1] + step[1], o[2] + step[2]]).is_some_and(|k| covers[k]);
                        cells.iter().filter(|o| !old(o)).copied().collect()
                    });
                    out.extend(front.iter().map(put));
                }
            }
            before = Some((c, axis));
        }
        *last = before.map(|(at, axis)| Last { with, at, axis });
        out
    }

    /// What a reshaped stroke would be drawn from now.
    pub(super) fn drawn(&self, a: &Active, ray: &LocalRay, mods: Mods) -> Drawn {
        let amount = match (self.tool, self.brush) {
            (Tool::Transform, _) => self.transform_amount(a, ray, mods),
            (_, Brush::Face) => [Self::face_depth(a, ray), 0, 0],
            _ => self.on_start_plane(a, ray),
        };
        Drawn { with: self.with(), mods, amount, eye: if ray.ortho { ray.d } else { ray.o } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A solid cube `n` across, being edited, seen from straight above at `scale` points a voxel
    /// (its corner at the screen's 0, 0).
    fn cube(n: i32, scale: f64) -> (SceneBaker, Editor, impl Fn(Point) -> Ray) {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let node = crate::objects::add_model(&mut file, &[], [n, n, n + 8], [400, 400, 0], 0).unwrap();
        let m = file.models.len() - 1;
        file.models[m].voxels = (0..n * n * n).map(|i| [(i % n) as u8, (i / n % n) as u8, (i / n / n) as u8, 1]).collect();
        let baker = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&baker, node);
        ed.undo.clear();
        ed.brush = Brush::Voxel;
        let p = ed.edit_placement(&baker).unwrap();
        let w = transform_voxel(&baker.file, &p, 0, 0, 0).map(|v| v as f64);
        let ray = move |q: Point| Ray { o: [w[0] + q[0] as f64 / scale, w[1] + q[1] as f64 / scale, w[2] + 500.0], d: [0.0, 0.0, -1.0], ortho: true };
        (baker, ed, ray)
    }

    fn color(b: &SceneBaker, ed: &Editor, p: [i32; 3]) -> u8 {
        ed.editing.as_ref().unwrap().color_at(&b.file, p)
    }

    /// The top cells of a cube that are gone (z = n - 1), and how many voxels are gone in all.
    fn gone(b: &SceneBaker, ed: &Editor, n: i32) -> (Vec<[i32; 2]>, usize) {
        let mut v = vec![];
        for y in 0..n {
            for x in 0..n {
                if color(b, ed, [x, y, n - 1]) == 0 {
                    v.push([x, y]);
                }
            }
        }
        (v, (n * n * n) as usize - b.file.models[ed.editing.as_ref().unwrap().model].voxels.len())
    }

    /// Every step from one end to the other goes to a cell beside the last: no gaps.
    fn unbroken(cells: &[[i32; 2]], from: [i32; 2], to: [i32; 2]) -> bool {
        let mut seen = vec![from];
        let mut k = 0;
        while k < seen.len() {
            let c = seen[k];
            for q in cells {
                if (q[0] - c[0]).abs().max((q[1] - c[1]).abs()) == 1 && !seen.contains(q) {
                    seen.push(*q);
                }
            }
            k += 1;
        }
        cells.contains(&from) && seen.contains(&to)
    }

    #[test]
    fn a_quick_erase_leaves_no_gaps() {
        // Across a 40³ cube in one screen refresh: the mouse reported only the two ends.
        let (mut b, mut ed, ray) = cube(40, 10.0);
        ed.tool = Tool::Erase;
        let boxes = ed.press_path(&mut b, &[[15.0, 25.0], [385.0, 285.0]], &ray, Mods::default());
        ed.release();
        assert!(!boxes.is_empty());
        let (top, all) = gone(&b, &ed, 40);
        assert!(unbroken(&top, [1, 2], [38, 28]), "{top:?}");
        // One layer, and only cells the line goes through.
        assert_eq!(top.len(), all);
        assert!(top.iter().all(|c| {
            let line = 25.0 + (c[0] as f64 * 10.0 + 5.0 - 15.0) * 260.0 / 370.0;
            (line - (c[1] as f64 * 10.0 + 5.0)).abs() < 10.0
        }));
        // The grid shows it, and it is one undo step.
        assert_eq!(b.grid.to_dense(), SceneBaker::new(b.file.clone(), 0).unwrap().grid.to_dense());
        ed.undo(&mut b);
        assert_eq!(gone(&b, &ed, 40).1, 0);
        assert!(!ed.can_undo());
    }

    #[test]
    fn strokes_join_up_from_one_refresh_to_the_next() {
        for tool in [Tool::Attach, Tool::Erase, Tool::Paint] {
            let (mut b, mut ed, ray) = cube(40, 10.0);
            (ed.tool, ed.color) = (tool, 9);
            ed.press_path(&mut b, &[[5.0, 5.0], [80.0, 15.0]], &ray, Mods::default());
            ed.drag_path(&mut b, &[[80.0, 15.0], [200.0, 300.0]], &ray, Mods::default());
            ed.drag_path(&mut b, &[[200.0, 300.0], [390.0, 5.0]], &ray, Mods::default());
            ed.release();
            let z = if tool == Tool::Attach { 40 } else { 39 };
            let want = if tool == Tool::Erase { 0 } else { 9 };
            let cells: Vec<[i32; 2]> = (0..1600).map(|i| [i % 40, i / 40]).filter(|c| color(&b, &ed, [c[0], c[1], z]) == want).collect();
            assert!(unbroken(&cells, [0, 0], [39, 0]) && cells.contains(&[20, 30]), "{tool:?} {cells:?}");
            // Attach adds one layer, however the path crosses itself.
            assert!((0..1600).all(|i| color(&b, &ed, [i % 40, i / 40, 41]) == 0));
        }
    }

    #[test]
    fn a_slow_erase_takes_one_layer() {
        // Hundreds of mouse reports over the same few voxels, back and forth.
        let (mut b, mut ed, ray) = cube(16, 20.0);
        ed.tool = Tool::Erase;
        ed.press_path(&mut b, &[[10.0, 10.0]], &ray, Mods::default());
        let mut x = 10.0;
        for k in 0..400 {
            let to = 10.0 + (k % 100) as f32;
            ed.drag_path(&mut b, &[[x, 10.0], [to, 10.0]], &ray, Mods::default());
            x = to;
        }
        ed.release();
        let (top, all) = gone(&b, &ed, 16);
        assert_eq!((top.len(), all), (6, 6));
        // The next stroke takes the layer under it.
        ed.press_path(&mut b, &[[10.0, 10.0]], &ray, Mods::default());
        ed.release();
        assert_eq!((color(&b, &ed, [0, 0, 14]), color(&b, &ed, [0, 0, 13])), (0, 1));
    }

    #[test]
    fn a_stroke_starts_where_the_button_went_down_or_first_meets_the_model() {
        let (mut b, mut ed, ray) = cube(16, 20.0);
        ed.tool = Tool::Erase;
        // (Far enough off the side to miss the model's floor too.)
        ed.press_path(&mut b, &[[-200.0, 10.0], [50.0, 10.0]], &ray, Mods::default());
        ed.release();
        assert_eq!(gone(&b, &ed, 16).0, vec![[0, 0], [1, 0], [2, 0]]);
        // Never over it: nothing, and no undo step.
        ed.press_path(&mut b, &[[-200.0, 10.0], [-100.0, 10.0]], &ray, Mods::default());
        assert!(!ed.dragging());
        ed.release();
        assert_eq!(ed.undo.len(), 1);
    }

    /// A big brush that adds only its front as it moves covers what whole stamps would.
    #[test]
    fn sweeping_covers_what_stamping_does() {
        let (_b, mut ed, _) = cube(8, 1.0);
        let at: Vec<([i32; 3], usize)> = [[0, 0, 0], [1, 0, 0], [2, 1, 0], [2, 1, 0], [9, 5, 3], [9, 4, 3], [40, 4, 3], [39, 4, 3]].into_iter().zip([2, 2, 2, 2, 0, 0, 1, 2]).collect();
        for size in [1, 2, 5, 12] {
            for (round, solid, surface) in [(true, true, false), (false, true, false), (true, false, false), (false, false, false), (true, false, true)] {
                (ed.opts.size, ed.opts.round, ed.opts.solid, ed.opts.surface) = (size, round, solid, surface);
                let whole: HashSet<[i32; 3]> = at.iter().flat_map(|&(c, a)| ed.voxel_shape(c, a)).collect();
                // In one go, and split between refreshes.
                let mut last = None;
                let one = ed.swept(&at, &mut last);
                let mut last = None;
                let mut two = ed.swept(&at[..3], &mut last);
                two.extend(ed.swept(&at[3..], &mut last));
                assert!(one == two && one.iter().copied().collect::<HashSet<_>>() == whole, "{size} {round} {solid} {surface}");
            }
        }
    }

    #[test]
    fn the_select_brush_keeps_adding_along_the_way() {
        let (mut b, mut ed, ray) = cube(16, 20.0);
        (ed.tool, ed.opts.marquee) = (Tool::Marquee, MarqueeKind::Brush);
        ed.press_path(&mut b, &[[10.0, 10.0], [150.0, 10.0]], &ray, Mods::default());
        ed.drag_path(&mut b, &[[150.0, 10.0], [310.0, 10.0]], &ray, Mods::default());
        ed.release();
        assert_eq!(ed.selection.len(), 16);
        // Ctrl takes away along the way.
        let remove = Mods { remove: true, ..Mods::default() };
        ed.press_path(&mut b, &[[10.0, 10.0], [150.0, 10.0]], &ray, remove);
        ed.release();
        assert_eq!(ed.selection.len(), 8);
        // A new stroke without keys starts a new selection.
        ed.press_path(&mut b, &[[10.0, 50.0], [30.0, 50.0]], &ray, Mods::default());
        ed.release();
        assert_eq!(ed.selection.len(), 2);
    }

    #[test]
    fn a_pattern_is_stamped_along_the_way() {
        let (mut b, mut ed, ray) = cube(16, 20.0);
        (ed.tool, ed.brush) = (Tool::Attach, Brush::Pattern);
        ed.clip = Some(Clip { cells: vec![([0, 0, 0], 5), ([0, 0, 1], 6)], origin: [0; 3] });
        ed.press_path(&mut b, &[[10.0, 10.0], [310.0, 10.0]], &ray, Mods::default());
        ed.release();
        assert!((0..16).all(|x| color(&b, &ed, [x, 0, 16]) == 5 && color(&b, &ed, [x, 0, 17]) == 6 && color(&b, &ed, [x, 0, 18]) == 0));
    }

    /// Box, Transform and the rest are drawn again only when the pointer changes them, and end
    /// up where the pointer ends.
    #[test]
    fn reshaped_strokes_are_drawn_when_they_change() {
        let (mut b, mut ed, ray) = cube(16, 20.0);
        (ed.tool, ed.brush) = (Tool::Erase, Brush::Box);
        ed.press_path(&mut b, &[[10.0, 10.0], [50.0, 50.0]], &ray, Mods::default());
        assert_eq!(gone(&b, &ed, 16).1, 9);
        let v = ed.version;
        assert!(ed.drag_path(&mut b, &[[50.0, 50.0], [58.0, 45.0]], &ray, Mods::default()).is_empty());
        assert_eq!(ed.version, v);
        assert!(!ed.drag_path(&mut b, &[[58.0, 45.0], [30.0, 90.0]], &ray, Mods::default()).is_empty());
        ed.release();
        let (top, all) = gone(&b, &ed, 16);
        assert_eq!((top.len(), all), (10, 10));
        assert_eq!(b.grid.to_dense(), SceneBaker::new(b.file.clone(), 0).unwrap().grid.to_dense());
        ed.undo(&mut b);
        ed.tool = Tool::Transform;
        ed.selection = HashSet::from([[0, 0, 15]]);
        ed.press_path(&mut b, &[[10.0, 10.0], [50.0, 10.0]], &ray, Mods::default());
        ed.drag_path(&mut b, &[[50.0, 10.0], [52.0, 10.0]], &ray, Mods::default());
        ed.drag_path(&mut b, &[[52.0, 10.0], [90.0, 10.0]], &ray, Mods::default());
        ed.release();
        assert_eq!(ed.selection, HashSet::from([[4, 0, 15]]));
    }

    /// How long one refresh's work takes when a drag crosses the whole model in it:
    /// cargo test -p magic-mirror --release drag_timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn drag_timing() {
        for n in [40, 126, 240] {
            let k = 400.0 / n as f64;
            for size in [1, 16] {
                let (mut b, mut ed, ray) = cube(n, k);
                (ed.tool, ed.opts.size) = (Tool::Erase, size);
                ed.press_path(&mut b, &[[5.0, 5.0]], &ray, Mods::default());
                let t = std::time::Instant::now();
                ed.drag_path(&mut b, &[[5.0, 5.0], [395.0, 300.0]], &ray, Mods::default());
                let new = t.elapsed();
                let t = std::time::Instant::now();
                let m = ed.editing.as_ref().unwrap().model;
                Editor::refresh(&mut b, m, [n / 2; 3], [n / 2; 3]);
                println!("{n}³ model, brush {size}: {new:?} (placing the whole model again: {:?})", t.elapsed());
            }
        }
    }
}
