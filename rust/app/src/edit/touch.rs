//! Showing a stroke's voxels quickly. `SceneBaker::refresh` places every voxel of the model
//! again, which is right for any change but takes tens of milliseconds a time on a model of
//! millions of voxels: too slow to do on every screen refresh of a drag. When nothing else
//! stands where the stroke is, the cells it changed can be written to the grid themselves, with
//! the same result.

use super::*;
use magic_prism::scene::Grid;

/// More copies of the model than this, or more cells than this share of its voxels, and placing
/// it again is the simpler way.
const COPIES: usize = 16;

fn meet(a: &([i32; 3], [i32; 3]), b: &([i32; 3], [i32; 3])) -> bool {
    (0..3).all(|i| a.0[i] <= b.1[i] && b.0[i] <= a.1[i])
}

/// How many placed models stand (with their boxes) somewhere in a world box.
fn standing_in(baker: &SceneBaker, b: &([i32; 3], [i32; 3])) -> usize {
    baker.placed().iter().filter(|p| meet(&bounds(&baker.file, p), b)).count()
}

/// Regions to upload for the bricks touched: one per run along x.
fn runs(grid: &Grid, mut bricks: Vec<[usize; 3]>) -> Vec<GridBox> {
    bricks.sort_unstable();
    bricks.dedup();
    let mut out: Vec<GridBox> = vec![];
    // (Bricks are z, y, x here, so runs along x are next to each other.)
    for [z, y, x] in bricks {
        let max = [x, y, z].map(|v| v * 8 + 7);
        let max = [0, 1, 2].map(|i| max[i].min(grid.dims[i] - 1));
        match out.last_mut() {
            Some(b) if b.min[1] == y * 8 && b.min[2] == z * 8 && (b.max[0] >> 3) + 1 == x => b.max = max,
            _ => out.push(GridBox { min: [x * 8, y * 8, z * 8], max }),
        }
    }
    out
}

impl Editor {
    /// Whether no other object's box reaches into the box of the model being edited.
    pub fn alone(&self, baker: &SceneBaker) -> bool {
        self.edit_placement(baker).is_some_and(|p| standing_in(baker, &bounds(&baker.file, &p)) <= 1)
    }

    /// `after` a stroke that touched only `cells` (some may be the same as before).
    pub(super) fn after_cells(&mut self, baker: &mut SceneBaker, model: usize, changed: Option<([i32; 3], [i32; 3])>, cells: &mut dyn Iterator<Item = [i32; 3]>) -> Vec<GridBox> {
        if changed.is_some() && self.hist.deferred.is_none() {
            let most = baker.file.models[model].voxels.len() / 4 + 4096;
            let cells: Vec<[i32; 3]> = cells.take(most + 1).collect();
            if cells.len() <= most {
                if let Some(boxes) = self.write_cells(baker, model, &cells) {
                    self.changed_models.insert(model);
                    self.version += 1;
                    return boxes;
                }
            }
        }
        self.after(baker, model, changed)
    }

    /// Write the edited model's `cells`, as they are now, straight into the grid; None (and
    /// nothing written) when something else might share their place.
    fn write_cells(&self, baker: &mut SceneBaker, model: usize, cells: &[[i32; 3]]) -> Option<Vec<GridBox>> {
        let e = self.editing.as_ref().filter(|e| e.model == model)?;
        let SceneBaker { file, grid, .. } = &*baker;
        let places: Vec<Placed> = baker.placed().iter().filter(|p| p.model == model).cloned().collect();
        let lo = [0, 1, 2].map(|i| cells.iter().map(|c| c[i].clamp(0, e.size[i] - 1)).min().unwrap_or(0));
        let hi = [0, 1, 2].map(|i| cells.iter().map(|c| c[i].clamp(0, e.size[i] - 1)).max().unwrap_or(0));
        let own = |p: &Placed| p.flags == 0 && standing_in(baker, &local_box_world(file, p, lo, hi)) == 1;
        if grid.flags.is_some() || places.len() > COPIES || !places.iter().all(own) {
            return None;
        }
        let o = grid.origin;
        let mut puts = Vec::with_capacity(cells.len() * places.len());
        for p in &places {
            for &c in cells.iter().filter(|c| e.cell(**c).is_some()) {
                let w = transform_voxel(file, p, c[0], c[1], c[2]);
                let g = [0, 1, 2].map(|i| w[i] - o[i]);
                if (0..3).all(|i| g[i] >= 0 && (g[i] as usize) < grid.dims[i]) {
                    puts.push((g.map(|v| v as usize), e.color_at(file, c)));
                }
            }
        }
        let mut bricks = vec![];
        for ([x, y, z], c) in puts {
            if baker.grid.get(x, y, z) != c {
                baker.grid.set(x, y, z, c);
                let b = [z >> 3, y >> 3, x >> 3];
                if bricks.last() != Some(&b) {
                    bricks.push(b);
                }
            }
        }
        Some(runs(&baker.grid, bricks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written cell by cell or placed again, the grid ends up the same: alone, turned, beside
    /// and inside other objects, with bricks emptied and filled.
    #[test]
    fn the_grid_is_the_same_either_way() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let file = magic_prism::vox::parse(&bytes).unwrap();
        let nodes: Vec<i32> = placements(&file, 0).into_iter().filter_map(|(path, _)| path.last().copied()).collect();
        let mut seed = 7u32;
        let mut rnd = move |n: i32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) % n as u32) as i32
        };
        let (mut quick, mut slow) = (0, 0);
        for node in nodes {
            let mut b = SceneBaker::new(file.clone(), 0).unwrap();
            let mut ed = Editor::new();
            ed.start_editing(&b, node);
            let (model, size) = ed.editing.as_ref().map(|e| (e.model, e.size)).unwrap();
            for round in 0..12 {
                let cells: Vec<([i32; 3], u8)> = (0..200).map(|_| (size.map(&mut rnd), if round % 3 == 2 { 0 } else { rnd(4) as u8 })).collect();
                let mut stroke = Stroke { model, cells: HashMap::new() };
                ed.apply(&mut b.file, &cells, &mut stroke, true);
                let only: Vec<[i32; 3]> = cells.iter().map(|c| c.0).collect();
                match ed.write_cells(&mut b, model, &only) {
                    Some(boxes) => {
                        quick += 1;
                        // Every change is in a region to upload.
                        assert!(boxes.iter().all(|x| (0..3).all(|i| x.min[i] <= x.max[i] && x.max[i] < b.grid.dims[i])));
                    }
                    None => {
                        slow += 1;
                        Editor::refresh(&mut b, model, [0; 3], size.map(|v| v - 1));
                    }
                }
                let again = SceneBaker::new(b.file.clone(), 0).unwrap();
                assert_eq!(b.grid.to_dense(), again.grid.to_dense());
                assert_eq!(b.grid.voxel_count, again.grid.voxel_count);
            }
        }
        assert!(quick > 0, "{quick} quick, {slow} slow");
    }

    /// Where another object's voxels share the place, the stroke goes the careful way.
    #[test]
    fn another_object_in_the_way_is_kept() {
        let bytes = std::fs::read("../../test-scenes/03-rotations.vox").unwrap();
        let mut file = magic_prism::vox::parse(&bytes).unwrap();
        let a = crate::objects::add_model(&mut file, &[], [16; 3], [200, 200, 0], 0).unwrap();
        crate::objects::add_model(&mut file, &[], [16; 3], [208, 200, 0], 0).unwrap();
        let (ma, mb) = (file.models.len() - 2, file.models.len() - 1);
        for (m, c) in [(ma, 1), (mb, 2)] {
            file.models[m].voxels = (0..4096).map(|i| [(i % 16) as u8, (i / 16 % 16) as u8, (i / 256) as u8, c]).collect();
        }
        let mut b = SceneBaker::new(file, 0).unwrap();
        let mut ed = Editor::new();
        ed.start_editing(&b, a);
        assert!(!ed.alone(&b));
        for (x, quick) in [(2, true), (12, false)] {
            let cells = [([x, 3, 3], 0)];
            let mut stroke = Stroke { model: ma, cells: HashMap::new() };
            let changed = ed.apply(&mut b.file, &cells, &mut stroke, true);
            assert_eq!(ed.write_cells(&mut b, ma, &[cells[0].0]).is_some(), quick);
            ed.after_cells(&mut b, ma, changed, &mut [cells[0].0].into_iter());
            let again = SceneBaker::new(b.file.clone(), 0).unwrap();
            assert_eq!(b.grid.to_dense(), again.grid.to_dense());
        }
    }
}
