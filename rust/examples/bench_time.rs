// Time loading a scene and stepping through its frames: cargo run --release --example bench_time -- scene.vox
use magic_prism::scene::{animation_length, SceneBaker};
use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).expect("scene.vox");
    let t = Instant::now();
    let file = magic_prism::vox::parse(&std::fs::read(&path).unwrap()).unwrap();
    let len = animation_length(&file);
    let mut b = SceneBaker::new(file, 0).unwrap();
    println!("load {:.2}s, {} voxels, {} frames", t.elapsed().as_secs_f64(), b.grid.voxel_count, len);
    for f in [1, 2, 15, len, 0, len / 2] {
        let t = Instant::now();
        let boxes = b.set_time(f);
        println!("frame {f}: {:.3}s, {} upload boxes", t.elapsed().as_secs_f64(), boxes.len());
        if std::env::args().any(|a| a == "--check") {
            let fresh = SceneBaker::new(magic_prism::vox::parse(&std::fs::read(&path).unwrap()).unwrap(), f).unwrap();
            assert!(fresh.grid.to_dense() == b.grid.to_dense() && fresh.grid.voxel_count == b.grid.voxel_count, "frame {f} differs from a fresh build");
        }
    }
}
