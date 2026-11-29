//! Print the settings Magic Mirror reads from a .vox file.
fn main() {
    let path = std::env::args().nth(1).expect("usage: dump_settings file.vox");
    let file = magic_prism::vox::parse(&std::fs::read(&path).unwrap()).unwrap();
    let mut m: Vec<_> = magic_prism::vox_settings::settings_from_vox(&file).into_iter().collect();
    m.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, v) in m {
        println!("{k} = {v}");
    }
}
