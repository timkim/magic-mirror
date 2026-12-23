//! Colour palettes: the built-in ones (the app's palette switcher and pixel-art mode share this
//! table), nearness of colours, and the list of colours pixel-art mode snaps to.

use crate::settings::Snapshot;
use crate::vox::VoxFile;
use serde_json::json;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub name: String,
    /// Who made it ("Imported" for a palette file).
    pub credit: String,
    pub colours: Vec<[u8; 3]>,
}

const BUILT_IN: [(&str, &str, &str); 4] = [
    ("PICO-8", "Lexaloffle Games", "000000 1D2B53 7E2553 008751 AB5236 5F574F C2C3C7 FFF1E8 FF004D FFA300 FFEC27 00E436 29ADFF 83769C FF77A8 FFCCAA"),
    (
        "Resurrect 64",
        "Kerrie Lake",
        "2e222f 3e3546 625565 966c6c ab947a 694f62 7f708a 9babb2 c7dcd0 ffffff 6e2727 b33831 ea4f36 f57d4a ae2334 e83b3b \
         fb6b1d f79617 f9c22b 7a3045 9e4539 cd683d e6904e fbb954 4c3e24 676633 a2a947 d5e04b fbff86 165a4c 239063 1ebc73 \
         91db69 cddf6c 313638 374e4a 547e64 92a984 b2ba90 0b5e65 0b8a8f 0eaf9b 30e1b9 8ff8e2 323353 484a77 4d65b4 4d9be6 \
         8fd3ff 45293f 6b3e75 905ea9 a884f3 eaaded 753c54 a24b6f cf657f ed8099 831c5d c32454 f04f78 f68181 fca790 fdcbb0",
    ),
    ("Sweetie 16", "GrafxKid", "1a1c2c 5d275d b13e53 ef7d57 ffcd75 a7f070 38b764 257179 29366f 3b5dc9 41a6f6 73eff7 f4f4f4 94b0c2 566c86 333c57"),
    (
        "mulfok32",
        "mulfok",
        "5ba675 6bc96c abdd64 fcef8d ffb879 ea6262 cc425e a32858 751756 390947 611851 873555 a6555f c97373 f2ae99 ffc3f2 \
         ee8fcb d46eb3 873e84 1f102a 4a3052 7b5480 a6859f d9bdc8 ffffff aee2ff 8db7ff 6d80fa 8465ec 834dc4 7d2da0 4e187c",
    ),
];

/// The built-in palettes, in the lists' order.
pub static PRESETS: LazyLock<Vec<Palette>> =
    LazyLock::new(|| BUILT_IN.iter().map(|(name, credit, hex)| Palette { name: name.to_string(), credit: credit.to_string(), colours: from_text(hex) }).collect());

/// The built-in palette of that name, however it is spelt (pico-8, PICO 8, resurrect64).
pub fn built_in(name: &str) -> Option<&'static Palette> {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>();
    PRESETS.iter().find(|p| plain(&p.name) == plain(name))
}

/// Exactly six hex digits.
pub fn hex6(s: &str) -> Option<[u8; 3]> {
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([v(0)?, v(2)?, v(4)?])
}

/// Colours as text, "rrggbb rrggbb ...", and back.
pub fn to_text(colours: &[[u8; 3]]) -> String {
    colours.iter().map(|c| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect::<Vec<_>>().join(" ")
}
pub fn from_text(text: &str) -> Vec<[u8; 3]> {
    text.split_whitespace().filter_map(hex6).take(255).collect()
}

/// An sRGB colour in Oklab.
pub fn oklab(c: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// Which of `to` looks nearest to `c` (the earlier of two as near). None if `to` is empty.
pub fn nearest(c: [u8; 3], to: &[[u8; 3]]) -> Option<usize> {
    let a = oklab(c);
    let mut best: Option<(usize, f64)> = None;
    for (i, &t) in to.iter().enumerate() {
        let b = oklab(t);
        let d: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
        if best.is_none_or(|(_, least)| d < least) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// The most colours pixel art takes from a scene.
pub const SCENE_MAX: usize = 64;

/// The colours the scene's voxels use, in slot order: at most `SCENE_MAX`, by joining the two that
/// look the most alike (into the one more voxels have) until they fit.
pub fn scene_colours(file: &VoxFile) -> Vec<[u8; 3]> {
    let mut count = [0u64; 256];
    file.models.iter().flat_map(|m| &m.voxels).for_each(|v| count[v[3] as usize] += 1);
    let mut list: Vec<([u8; 3], u64)> = vec![];
    for i in (1..256).filter(|&i| count[i] > 0) {
        let p = file.palette[i];
        let c = [p[0], p[1], p[2]];
        match list.iter_mut().find(|e| e.0 == c) {
            Some(e) => e.1 += count[i],
            None => list.push((c, count[i])),
        }
    }
    let mut labs: Vec<[f64; 3]> = list.iter().map(|e| oklab(e.0)).collect();
    while list.len() > SCENE_MAX {
        let mut best = (f64::MAX, 0, 0);
        for i in 0..labs.len() {
            for j in 0..i {
                let d: f64 = (0..3).map(|k| (labs[i][k] - labs[j][k]).powi(2)).sum();
                if d < best.0 {
                    best = (d, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let (keep, lose) = if list[i].1 > list[j].1 { (i, j) } else { (j, i) };
        list[keep].1 += list[lose].1;
        list.remove(lose);
        labs.remove(lose);
    }
    list.into_iter().map(|e| e.0).collect()
}

/// The `pixel.palette` that stands for the scene's own colours.
pub const SCENE: &str = "scene";

/// Work out `pixel.colors` when the palette is the scene's own colours: they come from the scene
/// being rendered, so they follow it when it is edited. True if that changed them.
pub fn resolve_scene(s: &mut Snapshot, file: &VoxFile) -> bool {
    if !s.boolean("pixel.enabled", false) || s.string("pixel.palette", "scene") != SCENE {
        return false;
    }
    let text = to_text(&scene_colours(file));
    let new = s.string("pixel.colors", "") != text;
    if new {
        s.set("pixel.colors", json!(text));
    }
    new
}

/// Set `pixel.palette` by name, and its colours beside it: "scene" or a built-in one. Any other
/// name is an error (its colours aren't known here).
pub fn choose(s: &mut Snapshot, name: &str) -> Result<(), String> {
    if name.trim().eq_ignore_ascii_case(SCENE) {
        s.set("pixel.palette", json!(SCENE));
        s.set("pixel.colors", json!(""));
        return Ok(());
    }
    let p = built_in(name).ok_or_else(|| format!("there is no palette {name}; there are {SCENE}, {}", PRESETS.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")))?;
    s.set("pixel.palette", json!(p.name));
    s.set("pixel.colors", json!(to_text(&p.colours)));
    Ok(())
}

/// The colours pixel art snaps to: the list the scene carries, else the built-in palette named.
pub fn chosen(s: &Snapshot) -> Vec<[u8; 3]> {
    let list = from_text(&s.string("pixel.colors", ""));
    if list.is_empty() { built_in(&s.string("pixel.palette", "scene")).map(|p| p.colours.clone()).unwrap_or_default() } else { list }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_find_their_palette() {
        for (n, want) in [("pico-8", "PICO-8"), ("PICO 8", "PICO-8"), ("resurrect64", "Resurrect 64"), ("sweetie-16", "Sweetie 16"), ("Mulfok32", "mulfok32")] {
            assert_eq!(built_in(n).unwrap().name, want);
        }
        assert!(built_in("scene").is_none() && built_in("").is_none());
        let mut s = Snapshot(Default::default());
        choose(&mut s, "sweetie-16").unwrap();
        assert_eq!((s.string("pixel.palette", ""), chosen(&s).len()), ("Sweetie 16".into(), 16));
        assert!(choose(&mut s, "nope").unwrap_err().contains("mulfok32"));
        choose(&mut s, "Scene").unwrap();
        assert!(chosen(&s).is_empty());
        assert_eq!(from_text(&to_text(&PRESETS[1].colours)), PRESETS[1].colours);
    }

    #[test]
    fn a_scenes_colours_are_its_used_slots_and_at_most_64() {
        let bytes = std::fs::read("../test-scenes/01-diffuse.vox").unwrap();
        let mut file = crate::vox::parse(&bytes).unwrap();
        let used: std::collections::BTreeSet<u8> = file.models.iter().flat_map(|m| &m.voxels).map(|v| v[3]).collect();
        let few = scene_colours(&file);
        assert!(!few.is_empty() && few.len() <= used.len());
        assert!(few.iter().all(|c| used.iter().any(|&i| file.palette[i as usize][..3] == c[..])));
        // Every slot in use, in a ramp of near greys and one lone red: the red is kept.
        file.models.truncate(1);
        file.models[0].voxels = (1..=255u8).map(|i| [0, 0, 0, i]).collect();
        for i in 1..=254usize {
            file.palette[i] = [i as u8, i as u8, i as u8, 255];
        }
        file.palette[255] = [250, 10, 10, 255];
        let many = scene_colours(&file);
        assert_eq!(many.len(), SCENE_MAX);
        assert!(many.contains(&[250, 10, 10]));
    }
}
