//! What Magic Mirror keeps that a .vox can't hold, in `<name>.vox.mm.json` next to the scene:
//! the lights (and whether the Lights layer is on), open any-angle turns, and which layers are
//! locked in the timeline. MagicaVoxel never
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
}

impl Sidecar {
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty() && self.turns.is_empty() && self.locked_layers.is_empty() && !self.lights_locked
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
    let text = serde_json::to_string_pretty(&Sidecar { version: 1, lights: s.lights.clone(), lights_on: s.lights_on, turns: s.turns.clone(), locked_layers: s.locked_layers.clone(), lights_locked: s.lights_locked }).map_err(|e| e.to_string())?;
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
}
