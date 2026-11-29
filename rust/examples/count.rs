// Print each model's voxel count: cargo run --release --example count -- scene.vox
fn main() {
    let path = std::env::args().nth(1).expect("scene.vox");
    let f = magic_prism::vox::parse(&std::fs::read(&path).unwrap()).unwrap();
    for (i, m) in f.models.iter().enumerate() {
        println!("model {i}: {:?} {} voxels", m.size, m.voxels.len());
    }
    println!("nodes {}, cameras {}, render objects {}", f.nodes.len(), f.cameras.len(), f.render_objects.len());
}
