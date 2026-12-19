//! What Magic Mirror keeps that a .vox can't hold, in `<name>.vox.mm.json` next to the scene:
//! the lights (and whether the Lights layer is on), open any-angle turns, which layers are
//! locked in the timeline, and the HDR image the sky uses. MagicaVoxel never
//! reads it, so it can't break the .vox; without it the scene opens as before, just without
//! lights and with its turns already final.

use magic_prism::lights::Light;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    pub version: u32,
    pub lights: Vec<Light>,
    /// The Lights layer's switch (absent = on).
    pub lights_on: Option<bool>,
    pub turns: Vec<crate::turn::Turn>,
    /// Layers locked in the timeline, and whether the Lights layer is.
    pub locked_layers: Vec<i32>,
    pub lights_locked: bool,
    /// The sky's HDR image: where it is relative to the scene's folder (when it's inside it, so
    /// the pair can move together) and its full path.
    pub hdr: Option<HdrRef>,
    /// The making-of intro's switch and length (making_of.rs); absent: off, 3 seconds.
    pub making_of: Option<crate::making_of::Settings>,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HdrRef {
    pub relative: Option<String>,
    pub path: String,
}

impl HdrRef {
    /// A reference to `hdr` from a scene saved at `vox`.
    pub fn new(vox: &Path, hdr: &Path) -> HdrRef {
        let (vox, hdr) = (std::path::absolute(vox).unwrap_or(vox.into()), std::path::absolute(hdr).unwrap_or(hdr.into()));
        let (vox, hdr) = (vox.as_path(), hdr.as_path());
        let relative = vox.parent().and_then(|d| hdr.strip_prefix(d).ok()).map(|r| r.to_string_lossy().replace('\\', "/"));
        HdrRef { relative, path: hdr.to_string_lossy().into_owned() }
    }

    /// The image for a scene at `vox`, if it can be found: beside the scene where it was saved
    /// relative to it, then at its full path, then by its name in the scene's folder.
    pub fn find(&self, vox: &Path) -> Option<PathBuf> {
        let dir = vox.parent().unwrap_or(Path::new(""));
        let full = PathBuf::from(&self.path);
        let by_name = full.file_name().map(|n| dir.join(n));
        let mut tries: Vec<PathBuf> = vec![];
        if let Some(r) = &self.relative {
            tries.push(dir.join(r));
        }
        tries.push(full);
        tries.extend(by_name);
        tries.into_iter().find(|p| p.is_file())
    }
}

impl Sidecar {
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty() && self.turns.is_empty() && self.locked_layers.is_empty() && !self.lights_locked && self.hdr.is_none() && self.making_of.is_none_or(|m| m.is_default())
    }
}

pub fn path_for(vox: &Path) -> PathBuf {
    let mut s = vox.as_os_str().to_owned();
    s.push(".mm.json");
    PathBuf::from(s)
}

/// The scene's sidecar, if it has one (a broken one reads as none, with the reason).
pub fn load(vox: &Path) -> Result<Option<Sidecar>, String> {
    let p = path_for(vox);
    match std::fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map(Some).map_err(|e| format!("{}: {e}", p.display())),
        Err(_) => Ok(None),
    }
}

/// Write the sidecar next to `vox`, or remove an old one when there's nothing to keep.
pub fn save(vox: &Path, s: &Sidecar) -> Result<(), String> {
    let p = path_for(vox);
    if s.is_empty() {
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&Sidecar { version: 1, lights: s.lights.clone(), lights_on: s.lights_on, turns: s.turns.clone(), locked_layers: s.locked_layers.clone(), lights_locked: s.lights_locked, hdr: s.hdr.clone(), making_of: s.making_of.filter(|m| !m.is_default()) }).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::lights::Kind;

    #[test]
    fn round_trip_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("mm-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vox = dir.join("a.vox");
        let s = Sidecar { lights: vec![Light::new(Kind::Spot)], lights_on: Some(false), ..Default::default() };
        save(&vox, &s).unwrap();
        let back = load(&vox).unwrap().unwrap();
        assert_eq!(back.lights, s.lights);
        assert_eq!(back.lights_on, Some(false));
        save(&vox, &Sidecar::default()).unwrap();
        assert!(!path_for(&vox).exists());
        assert!(load(&vox).unwrap().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_making_of_intro_round_trips() {
        let dir = std::env::temp_dir().join(format!("mm-sidecar-intro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vox = dir.join("a v2.vox");
        let m = crate::making_of::Settings { on: true, seconds: 5.0 };
        save(&vox, &Sidecar { making_of: Some(m), ..Default::default() }).unwrap();
        assert_eq!(load(&vox).unwrap().unwrap().making_of, Some(m));
        // Off at 3 seconds is nothing to keep.
        save(&vox, &Sidecar { making_of: Some(Default::default()), ..Default::default() }).unwrap();
        assert!(!path_for(&vox).exists());
        // An older sidecar without it reads as none.
        std::fs::write(path_for(&vox), r#"{"version":1,"lights_locked":true}"#).unwrap();
        assert_eq!(load(&vox).unwrap().unwrap().making_of, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_hdr_is_found_again() {
        let dir = std::env::temp_dir().join(format!("mm-sidecar-hdr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("skies")).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        let vox = dir.join("a.vox");
        let hdr = dir.join("skies").join("dusk.hdr");
        std::fs::write(&hdr, b"x").unwrap();
        // Saved with the scene and found again on open.
        let r = HdrRef::new(&vox, &hdr);
        assert_eq!(r.relative.as_deref(), Some("skies/dusk.hdr"));
        save(&vox, &Sidecar { hdr: Some(r.clone()), ..Default::default() }).unwrap();
        let back = load(&vox).unwrap().unwrap().hdr.unwrap();
        assert_eq!(back.find(&vox), Some(hdr.clone()));
        // The scene and its sky folder moved together (another PC, another drive): found by
        // the relative path even though the full path is gone.
        let moved = dir.join("elsewhere");
        std::fs::create_dir_all(moved.join("skies")).unwrap();
        std::fs::write(moved.join("skies").join("dusk.hdr"), b"x").unwrap();
        let gone = HdrRef { relative: r.relative.clone(), path: "/nowhere/skies/dusk.hdr".into() };
        assert_eq!(gone.find(&moved.join("a.vox")), Some(moved.join("skies").join("dusk.hdr")));
        // An image outside the scene's folder: by its full path.
        let outside = HdrRef::new(&moved.join("b").join("c.vox"), &hdr);
        assert_eq!(outside.relative, None);
        assert_eq!(outside.find(&moved.join("b").join("c.vox")), Some(hdr.clone()));
        // Nowhere to be found.
        assert_eq!(HdrRef { relative: None, path: "/nowhere/x.hdr".into() }.find(&vox), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
