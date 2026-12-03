//! Render-time displacement of a material: the surface is subdivided where it looks large in the
//! picture and moved along its smooth normal by the material's height map. Renders only; the
//! viewport and exported files keep the plain mesh.

use serde::{Deserialize, Serialize};

/// Most subdivision levels a displaced triangle may be split into (each level halves its edges).
pub const MAX_LEVEL: u32 = 8;
/// The finest and coarsest target edge length, in pixels of the picture.
pub const EDGE_PIXELS_RANGE: (f32, f32) = (0.5, 256.0);
/// Largest displacement height, in scene units either way.
pub const MAX_SCALE: f32 = 1.0e4;

/// How a material's height map displaces its surface at render time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Displacement {
    /// Displace at all: off keeps the height map as a bump.
    pub on: bool,
    /// Scene units a height of 1 above the neutral height moves the surface outwards.
    pub scale: f32,
    /// The height that leaves the surface where it is (0.5 for a map whose grey is flat).
    pub midlevel: f32,
    /// Most times an edge is halved.
    pub max_level: u32,
    /// Edges longer than this in the picture are halved, so near surfaces get more detail.
    pub edge_pixels: f32,
}

impl Default for Displacement {
    fn default() -> Self {
        Displacement { on: false, scale: 0.05, midlevel: 0.5, max_level: 4, edge_pixels: 4.0 }
    }
}

impl Displacement {
    /// True for the defaults, which a project file leaves out.
    pub fn is_default(&self) -> bool {
        *self == Displacement::default()
    }

    /// Every value finite and within its range (hostile files, scripts).
    pub fn sanitized(self) -> Displacement {
        let d = Displacement::default();
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Displacement {
            on: self.on,
            scale: finite(self.scale, d.scale).clamp(-MAX_SCALE, MAX_SCALE),
            midlevel: finite(self.midlevel, d.midlevel).clamp(0.0, 1.0),
            max_level: self.max_level.min(MAX_LEVEL),
            edge_pixels: finite(self.edge_pixels, d.edge_pixels).clamp(EDGE_PIXELS_RANGE.0, EDGE_PIXELS_RANGE.1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Material;

    #[test]
    fn older_materials_load_with_displacement_off_and_defaults_are_not_saved() {
        let old = r#"{"base_color":[0.5,0.5,0.5,1.0],"metallic":0.0,"roughness":0.5}"#;
        let m: Material = serde_json::from_str(old).unwrap();
        assert_eq!(m.displacement, Displacement::default());
        assert!(!m.displacement.on);
        let json = serde_json::to_string(&Material::default()).unwrap();
        assert!(!json.contains("displacement"), "{json}");
        let on = Material { displacement: Displacement { on: true, scale: 0.2, ..Displacement::default() }, ..Material::default() };
        let json = serde_json::to_string(&on).unwrap();
        assert!(json.contains("displacement"), "{json}");
        assert_eq!(serde_json::from_str::<Material>(&json).unwrap(), on);
        // A partial block fills the rest from the defaults.
        let partial: Material = serde_json::from_str(r#"{"base_color":[1,1,1,1],"metallic":0,"roughness":0.5,"displacement":{"on":true}}"#).unwrap();
        assert!(partial.displacement.on && partial.displacement.max_level == 4);
    }

    #[test]
    fn hostile_values_are_clamped() {
        let d = Displacement { on: true, scale: f32::NAN, midlevel: 7.0, max_level: 99, edge_pixels: 0.0 }.sanitized();
        assert_eq!(d.scale, Displacement::default().scale);
        assert_eq!(d.midlevel, 1.0);
        assert_eq!(d.max_level, MAX_LEVEL);
        assert_eq!(d.edge_pixels, EDGE_PIXELS_RANGE.0);
        let d = Displacement { scale: f32::INFINITY, edge_pixels: f32::NEG_INFINITY, ..Displacement::default() }.sanitized();
        assert_eq!(d.scale, Displacement::default().scale);
        assert_eq!(d.edge_pixels, Displacement::default().edge_pixels);
    }
}
