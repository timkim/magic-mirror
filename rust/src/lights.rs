//! Lights that MagicaVoxel doesn't have: point, sphere, spot, directional and area lights. They
//! have no body (cameras and reflections don't see them); they only light the voxels. Magic
//! Mirror keeps them in the `lights` setting (a JSON list) and saves them next to the .vox in
//! its sidecar file.
//!
//! The path tracer reads them from the end of its lamp buffer: `lamps[0].w` is where the block
//! starts (0 = no lights), then (count, 0, 0, 0) and four vec4s per light (see `pack`).

use crate::settings::{orbit_direction, Snapshot};
use serde::{Deserialize, Serialize};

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
}

impl Default for Light {
    fn default() -> Self {
        Light { name: "Light".into(), kind: Kind::Point, on: true, position: [0.0, 0.0, 40.0], yaw: 0.0, pitch: 60.0, roll: 0.0, color: [1.0, 1.0, 1.0], intensity: 1.0, radius: 3.0, cone: 40.0, softness: 0.3, size: [10.0, 10.0] }
    }
}

/// The distance at which `intensity` is measured (see `Light::intensity`).
const REF: f64 = 30.0;

impl Light {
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
pub fn pack(s: &Snapshot) -> Vec<f32> {
    if !layer_on(s) {
        return vec![];
    }
    let lights: Vec<Light> = from_settings(s).into_iter().filter(|l| l.on && l.intensity > 0.0).collect();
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
        let p = pack(&s);
        assert_eq!(p.len(), 4 + 16);
        assert_eq!(p[0], 1.0);
        assert_eq!(p[4 + 3], 1.0, "spot kind");
        s.set("lights.on", serde_json::json!(false));
        assert!(pack(&s).is_empty());
    }
}
