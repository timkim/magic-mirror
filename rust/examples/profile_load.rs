// Where loading time goes: cargo run --release --example profile_load -- scene.vox
use magic_prism::scene::{animation_length, node_bounds, SceneBaker};
use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).expect("scene.vox");
    let t = Instant::now();
    let bytes = std::fs::read(&path).unwrap();
    println!("read      {:>7.3}s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let file = magic_prism::vox::parse(&bytes).unwrap();
    println!("parse     {:>7.3}s  ({} models, {} nodes)", t.elapsed().as_secs_f64(), file.models.len(), file.nodes.len());
    let t = Instant::now();
    let len = animation_length(&file);
    let _b = node_bounds(&file, 0);
    println!("bounds0   {:>7.3}s  ({len} frames)", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let b = SceneBaker::new(file, 0).unwrap();
    println!("bake      {:>7.3}s  ({} voxels, grid {:?})", t.elapsed().as_secs_f64(), b.grid.voxel_count, b.grid.dims);
    let t = Instant::now();
    let _m = magic_prism::materials::build_material_table(&b.file);
    println!("materials {:>7.3}s", t.elapsed().as_secs_f64());
}
