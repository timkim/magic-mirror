//! Lights that MagicaVoxel doesn't have: point, sphere, spot, directional and area lights. They
//! have no body (cameras and reflections don't see them); they only light the voxels. Magic
//! Mirror keeps them in the `lights` setting (a JSON list) and saves them next to the .vox in
//! its sidecar file.
//!
//! The path tracer reads them from the end of its lamp buffer: `lamps[0].w` is where the block
//! starts (0 = no lights), then (count, 0, 0, 0) and four vec4s per light (see `pack`).

use crate::settings::{orbit_direction, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Shines the same way in every direction from one point (hard shadows).
    #[default]
    Point,
    /// A glowing ball: like a point light with soft shadows.
    Sphere,
    /// A cone of light (a spotlight).
    Spot,
    /// Parallel light from far away, like a second sun.
    Directional,
    /// A glowing rectangle that shines out of its front.
    Area,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Point, Kind::Sphere, Kind::Spot, Kind::Directional, Kind::Area];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Point => "Point",
            Kind::Sphere => "Sphere",
            Kind::Spot => "Spot",
            Kind::Directional => "Directional",
            Kind::Area => "Area",
        }
    }

    /// Whether yaw, pitch and roll change anything.
    pub fn aimed(self) -> bool {
        matches!(self, Kind::Spot | Kind::Directional | Kind::Area)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub name: String,
    pub kind: Kind,
    /// Shown (the eye): a hidden light doesn't light anything, whatever its On keys say.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    pub on: bool,
    /// World position (voxels). Directional lights ignore it.
    pub position: [f64; 3],
    /// Where it points, in degrees: yaw turns about Z, pitch tilts down (90 = straight down),
    /// roll spins it about its own axis (only area lights show roll).
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    /// Linear RGB, 0-1.
    pub color: [f64; 3],
    /// Brightness. Point, sphere and spot: a surface 30 voxels away facing the light gets
    /// `intensity` (falling off with the square of the distance). Area: the same at 30 voxels
    /// for a 10 × 10 light. Directional: like the sun's intensity.
    pub intensity: f64,
    /// Sphere: its radius. Directional: the angular size of the source in degrees (softer
    /// shadows when larger).
    pub radius: f64,
    /// Spot: the full cone angle in degrees, and how much of it fades out (0 = hard edge, 1 =
    /// fades all the way from the centre).
    pub cone: f64,
    pub softness: f64,
    /// Area: width and height in voxels.
    pub size: [f64; 2],
    /// Keyframes per property (see `PROPS`), each sorted by frame. A property with keys takes
    /// its value from them; the field above is used only while it has none.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, Vec<PropKey>>,
}

/// One key of a light property: the frame, the value (see `Light::get`) and how it moves on to
/// the next key (`scene::ease` names; default linear).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropKey {
    pub frame: i32,
    pub value: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<String>,
}

/// The properties that can be keyed: id and label. `on` switches at its keys; the rest move
/// smoothly between them (angles the short way round).
pub const PROPS: [(&str, &str); 9] = [("on", "On"), ("position", "Position"), ("rotation", "Rotation"), ("intensity", "Intensity"), ("color", "Colour"), ("radius", "Radius"), ("cone", "Cone"), ("softness", "Edge"), ("size", "Size")];

impl Default for Light {
    fn default() -> Self {
        Light { name: "Light".into(), kind: Kind::Point, visible: true, on: true, position: [0.0, 0.0, 40.0], yaw: 0.0, pitch: 60.0, roll: 0.0, color: [1.0, 1.0, 1.0], intensity: 1.0, radius: 3.0, cone: 40.0, softness: 0.3, size: [10.0, 10.0], keys: BTreeMap::new() }
    }
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// The distance at which `intensity` is measured (see `Light::intensity`).
const REF: f64 = 30.0;

impl Light {
    /// The properties that mean something for this kind of light, in `PROPS` order.
    pub fn props(&self) -> Vec<&'static str> {
        PROPS
            .iter()
            .map(|p| p.0)
            .filter(|&p| match p {
                "position" => self.kind != Kind::Directional,
                "rotation" => self.kind.aimed(),
                "radius" => matches!(self.kind, Kind::Sphere | Kind::Directional),
                "cone" | "softness" => self.kind == Kind::Spot,
                "size" => self.kind == Kind::Area,
                _ => true,
            })
            .collect()
    }

    /// A property's value (its field, not its keys) as numbers.
    pub fn get(&self, prop: &str) -> Vec<f64> {
        match prop {
            "on" => vec![if self.on { 1.0 } else { 0.0 }],
            "position" => self.position.to_vec(),
            "rotation" => vec![self.yaw, self.pitch, self.roll],
            "intensity" => vec![self.intensity],
            "color" => self.color.to_vec(),
            "radius" => vec![self.radius],
            "cone" => vec![self.cone],
            "softness" => vec![self.softness],
            "size" => self.size.to_vec(),
            _ => vec![],
        }
    }

    pub fn set(&mut self, prop: &str, v: &[f64]) {
        let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
        match prop {
            "on" => self.on = at(0) >= 0.5,
            "position" => self.position = [at(0), at(1), at(2)],
            "rotation" => (self.yaw, self.pitch, self.roll) = (at(0), at(1), at(2)),
            "intensity" => self.intensity = at(0),
            "color" => self.color = [at(0), at(1), at(2)],
            "radius" => self.radius = at(0),
            "cone" => self.cone = at(0),
            "softness" => self.softness = at(0),
            "size" => self.size = [at(0), at(1)],
            _ => {}
        }
    }

    /// The light as it is at `frame`: every keyed property from its keys (held before the first
    /// and after the last key, eased between them).
    pub fn at(&self, frame: f64) -> Light {
        let mut l = self.clone();
        for (prop, keys) in &self.keys {
            if keys.is_empty() {
                continue;
            }
            let v = if frame <= keys[0].frame as f64 {
                keys[0].value.clone()
            } else if frame >= keys[keys.len() - 1].frame as f64 {
                keys[keys.len() - 1].value.clone()
            } else {
                let i = keys.iter().rposition(|k| k.frame as f64 <= frame).unwrap_or(0);
                let (a, b) = (&keys[i], &keys[i + 1]);
                if prop == "on" {
                    a.value.clone()
                } else {
                    let t = crate::scene::ease(a.ease.as_deref().unwrap_or("linear"), (frame - a.frame as f64) / (b.frame - a.frame).max(1) as f64);
                    a.value
                        .iter()
                        .enumerate()
                        .map(|(j, &x)| {
                            let y = b.value.get(j).copied().unwrap_or(x);
                            // Yaw and roll go the short way round.
                            let d = if prop == "rotation" && j != 1 { (y - x + 540.0).rem_euclid(360.0) - 180.0 } else { y - x };
                            x + d * t
                        })
                        .collect()
                }
            };
            l.set(prop, &v);
        }
        l
    }

    /// Whether `prop` has a key at `frame`.
    pub fn has_key(&self, prop: &str, frame: i32) -> bool {
        self.keys.get(prop).is_some_and(|k| k.iter().any(|k| k.frame == frame))
    }

    /// Key `prop` at `frame` with `value` (replacing a key there, keeping its ease).
    pub fn put_key(&mut self, prop: &str, frame: i32, value: Vec<f64>) {
        let keys = self.keys.entry(prop.to_string()).or_default();
        match keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.value = value,
            None => {
                keys.push(PropKey { frame, value, ease: None });
                keys.sort_by_key(|k| k.frame);
            }
        }
    }

    /// Remove `prop`'s key at `frame`. When it was the last one, the property keeps the value
    /// it had there.
    pub fn remove_key(&mut self, prop: &str, frame: i32) {
        let held = self.at(frame as f64).get(prop);
        if let Some(keys) = self.keys.get_mut(prop) {
            keys.retain(|k| k.frame != frame);
            if keys.is_empty() {
                self.keys.remove(prop);
                self.set(prop, &held);
            }
        }
    }

    /// Change `prop` to `value` at `frame`: a keyed property gets a key there (as After Effects
    /// does once a property is animated); otherwise its plain value changes.
    pub fn write(&mut self, prop: &str, frame: i32, value: Vec<f64>) {
        if self.keys.get(prop).is_some_and(|k| !k.is_empty()) {
            self.put_key(prop, frame, value);
        } else {
            self.set(prop, &value);
        }
    }

    /// Take the changes from `before` to `after` (both as seen at `frame`) into this light:
    /// name and kind directly, every changed property through `write`.
    pub fn take_edit(&mut self, before: &Light, after: &Light, frame: i32) {
        self.name = after.name.clone();
        self.kind = after.kind;
        self.visible = after.visible;
        for (p, _) in PROPS {
            let v = after.get(p);
            if v != before.get(p) {
                self.write(p, frame, v);
            }
        }
    }

    /// Every key frame of the light, sorted, once each.
    pub fn key_frames(&self) -> Vec<i32> {
        let mut f: Vec<i32> = self.keys.values().flatten().map(|k| k.frame).collect();
        f.sort_unstable();
        f.dedup();
        f
    }

    pub fn new(kind: Kind) -> Light {
        let mut l = Light { kind, name: kind.label().into(), ..Default::default() };
        if kind == Kind::Directional {
            l.radius = 2.0;
            l.intensity = 0.5;
        }
        l
    }

    /// The way the light shines (unit vector).
    pub fn direction(&self) -> [f64; 3] {
        orbit_direction(self.yaw, self.pitch).map(|v| -v)
    }

    /// Right and up across the light's face (for area lights), turned by `roll`.
    pub fn axes(&self) -> ([f64; 3], [f64; 3]) {
        let f = self.direction();
        let mut r = cross(f, [0.0, 0.0, 1.0]);
        if r.iter().map(|v| v * v).sum::<f64>() < 1e-8 {
            r = [1.0, 0.0, 0.0];
        }
        let r = norm(r);
        let u = norm(cross(r, f));
        crate::settings::roll_basis(r, u, self.roll)
    }

    /// Aim it from where it is at a point.
    pub fn aim_at(&mut self, p: [f64; 3]) {
        let d = [0, 1, 2].map(|i| p[i] - self.position[i]);
        let l = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        if l < 1e-6 {
            return;
        }
        self.yaw = (-d[1]).atan2(-d[0]).to_degrees();
        self.pitch = (-d[2] / l).asin().to_degrees();
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.map(|x| x / l)
}

/// The lights in a settings snapshot (`lights`, a JSON list as text).
pub fn from_settings(s: &Snapshot) -> Vec<Light> {
    serde_json::from_str(&s.string("lights", "[]")).unwrap_or_default()
}

pub fn to_settings(s: &mut Snapshot, lights: &[Light]) {
    s.set("lights", serde_json::json!(serde_json::to_string(lights).unwrap_or_else(|_| "[]".into())));
}

/// Whether the Lights layer is shown (lights light the scene).
pub fn layer_on(s: &Snapshot) -> bool {
    s.boolean("lights.on", true)
}

/// The block the path tracer reads (empty when no light is on): (count, 0, 0, 0), then four
/// vec4s per light: [position, kind] [direction, r] [colour × brightness, a] [axis, b].
/// Kind 0 is a point or sphere (r = radius), 1 a spot (a, b = cos of the outer and inner half
/// angles), 2 directional (r = cos of the source's angular radius), 3 area (axis = right × half
/// width, a = half height).
pub fn pack(s: &Snapshot, frame: f64) -> Vec<f32> {
    if !layer_on(s) {
        return vec![];
    }
    let lights: Vec<Light> = from_settings(s).into_iter().map(|l| l.at(frame)).filter(|l| l.visible && l.on && l.intensity > 0.0).collect();
    if lights.is_empty() {
        return vec![];
    }
    let mut out = vec![lights.len() as f32, 0.0, 0.0, 0.0];
    for l in &lights {
        let d = l.direction();
        let c = l.color.map(|v| v.max(0.0));
        let (kind, radius, a, axis, b, power) = match l.kind {
            Kind::Point => (0.0, 0.0, 0.0, [0.0; 3], 0.0, l.intensity * REF * REF),
            Kind::Sphere => (0.0, l.radius.max(0.0), 0.0, [0.0; 3], 0.0, l.intensity * REF * REF),
            Kind::Spot => {
                let outer = (l.cone.clamp(1.0, 179.0) / 2.0).to_radians();
                let inner = outer * (1.0 - l.softness.clamp(0.0, 1.0));
                (1.0, 0.0, outer.cos(), [0.0; 3], inner.cos().max(outer.cos() + 1e-4), l.intensity * REF * REF)
            }
            Kind::Directional => (2.0, (l.radius.clamp(0.0, 30.0) / 2.0).to_radians().cos(), 0.0, [0.0; 3], 0.0, l.intensity * std::f64::consts::PI),
            Kind::Area => {
                let (r, _) = l.axes();
                let (w, h) = (l.size[0].max(0.1), l.size[1].max(0.1));
                // Radiance so that 10 × 10 at 30 voxels head-on gives `intensity`.
                (3.0, 0.0, h / 2.0, r.map(|v| v * w / 2.0), 0.0, l.intensity * REF * REF / 100.0)
            }
        };
        out.extend([l.position[0], l.position[1], l.position[2], kind].map(|v| v as f32));
        out.extend([d[0], d[1], d[2], radius].map(|v| v as f32));
        out.extend([c[0] * power, c[1] * power, c[2] * power, a].map(|v| v as f32));
        out.extend([axis[0], axis[1], axis[2], b].map(|v| v as f32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_90_points_down() {
        let l = Light { pitch: 90.0, ..Default::default() };
        let d = l.direction();
        assert!((d[2] + 1.0).abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn aim_at_points_there() {
        let mut l = Light { position: [10.0, -4.0, 30.0], ..Default::default() };
        l.aim_at([0.0, 6.0, 0.0]);
        let d = l.direction();
        let want = norm([-10.0, 10.0, -30.0]);
        assert!((0..3).all(|i| (d[i] - want[i]).abs() < 1e-9), "{d:?} vs {want:?}");
    }

    #[test]
    fn pack_skips_off_lights_and_hidden_layer() {
        let mut s = Snapshot(Default::default());
        to_settings(&mut s, &[Light::new(Kind::Spot), Light { on: false, ..Light::new(Kind::Area) }]);
        let p = pack(&s, 0.0);
        assert_eq!(p.len(), 4 + 16);
        assert_eq!(p[0], 1.0);
        assert_eq!(p[4 + 3], 1.0, "spot kind");
        s.set("lights.on", serde_json::json!(false));
        assert!(pack(&s, 0.0).is_empty());
    }

    #[test]
    fn keys_ease_hold_and_switch() {
        let mut l = Light::new(Kind::Point);
        l.put_key("intensity", 10, vec![0.0]);
        l.put_key("intensity", 20, vec![4.0]);
        l.put_key("on", 0, vec![0.0]);
        l.put_key("on", 15, vec![1.0]);
        assert_eq!(l.at(0.0).intensity, 0.0);
        assert_eq!(l.at(15.0).intensity, 2.0);
        assert_eq!(l.at(30.0).intensity, 4.0);
        assert!(!l.at(14.0).on && l.at(15.0).on);
        // Editing a keyed property adds a key; an unkeyed one just changes.
        let (before, mut after) = (l.at(25.0), l.at(25.0));
        after.intensity = 9.0;
        after.cone = 50.0;
        l.take_edit(&before, &after, 25);
        assert!(l.has_key("intensity", 25) && l.cone == 50.0 && !l.keys.contains_key("cone"));
        // Removing the last key keeps the value it had.
        l.remove_key("on", 0);
        l.remove_key("on", 15);
        assert!(l.on && !l.keys.contains_key("on"));
    }

    #[test]
    fn yaw_goes_the_short_way() {
        let mut l = Light::new(Kind::Spot);
        l.put_key("rotation", 0, vec![170.0, 30.0, 0.0]);
        l.put_key("rotation", 10, vec![-170.0, 50.0, 0.0]);
        let m = l.at(5.0);
        assert!((m.yaw.rem_euclid(360.0) - 180.0).abs() < 1e-9, "{}", m.yaw);
        assert_eq!(m.pitch, 40.0);
    }
}
