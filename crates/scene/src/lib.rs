//! The scene: a tree of objects, each with a transform and a kind, and the evaluator that turns
//! it into meshes.
//!
//! - A **mesh object** has a *source* (a parametric [`Primitive`] or a stored mesh) and a *build
//!   history*: an ordered list of [`Step`]s (extrude, bevel, subdivide, sculpt layer…). Each step
//!   can be edited, switched off or removed later; [`Scene::collapse`] bakes them into the source.
//! - A **smooth cage** object is a generator: it shows its first mesh child subdivided.
//! - A **clone generator** lays out instances of its first mesh child ([`Cloner`]).
//! - A **deformer** object bends, twists… its parent mesh, in its own frame.
//! - A **group** only carries a transform.
//! - **Blend shapes, lattices and clusters** are children of a mesh too: its deformer stack
//!   ([`point_deform`]).
//! - **Constraints** pose objects from other objects, in dependency order ([`constraint`]).
//!
//! The [`Evaluator`] is the dependency graph: it caches every step's output per object and
//! re-evaluates only what an edit invalidated (each object has a revision counter; a generator's
//! or deformed mesh's key also covers its children).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod anim;
pub mod attr;
pub mod attr_graph;
pub mod character;
pub mod clips;
pub mod constraint;
pub mod displacement;
mod eval;
pub mod generator;
pub mod hair;
pub mod links;
pub mod liquid_surface;
pub mod markers;
pub mod muscle;
pub mod nurbs_object;
pub mod nurbs_stitch;
pub mod nurbs_trim;
pub mod organize;
pub mod pick;
pub mod playback;
pub mod point_deform;
pub mod pose;
pub mod rig;
mod rle;
pub mod shots;
pub mod sim;
pub mod smoothing;
pub mod snap;
pub mod sound;
pub mod spline_gen;
pub mod splines;
pub mod stage;
pub mod texture_paint;
pub mod variants;
pub mod views;
pub mod volume;

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
pub use modelcraft_clone::{CloneInstance, CloneSet, Cloner, MAX_CLONES, Modifier};
pub use modelcraft_field::{Field, FieldStack};
pub use modelcraft_matgraph as matgraph;
pub use modelcraft_mesh::PolyMesh;
pub use modelcraft_ops::array::Array;
pub use modelcraft_ops::deform::{Deformer, Limits as DeformLimits};
pub use modelcraft_ops::primitives::Primitive;
pub use modelcraft_sim::{FrameCache, SimKind, SimObject};
pub use modelcraft_spline::{Polyline, Spline, SplinePrimitive, Tessellation};
pub use modelcraft_uv::UnwrapMethod;
pub use modelcraft_uvpack::{Density, Fit, Projection, Rotation};
use serde::{Deserialize, Serialize};

pub use anim::{Animation, BASE_LAYER, Layer, LayerMode, Track};
pub use eval::{Evaluated, Evaluator, Instances, StepError, even_remesh_keeping_uvs};
pub use organize::{AttributePreset, DisplayLayer, DisplayMode, PresetParts, Tag, TagKind, UserValue};
pub use spline_gen::SplineGen;
pub use splines::{SplineEval, SplineSource};

/// Most inputs a generator reads, however many children it has (the command refuses more; this
/// holds for a file or a reparenting that made more).
pub const MAX_GENERATOR_INPUTS: usize = 1_000;
/// Deepest object nesting the scene accepts (hostile files, cycles).
pub const MAX_DEPTH: usize = 64;
/// Most objects in one scene.
pub const MAX_OBJECTS: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub u64);

/// How far a rotation's squared length may be from 1 and still count as unit (a few f32 ulps).
const ROTATION_UNIT_TOLERANCE: f32 = 8.0 * f32::EPSILON;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE }
    }
}

impl Transform {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
    /// Replace non-finite parts and a zero scale with defaults.
    pub fn sanitized(mut self) -> Self {
        if !self.translation.is_finite() {
            self.translation = Vec3::ZERO;
        }
        if !self.rotation.is_finite() || self.rotation.length() < 1e-6 {
            self.rotation = Quat::IDENTITY;
        }
        // Normalize only a rotation that is off unit length by more than rounding: in f32 a
        // normalized quaternion can measure a few ulps from 1, and normalizing it again moves it,
        // so a load or a re-solve would change a pose that was saved as it is.
        if (self.rotation.length_squared() - 1.0).abs() > ROTATION_UNIT_TOLERANCE {
            self.rotation = self.rotation.normalize();
        }
        if !self.scale.is_finite() {
            self.scale = Vec3::ONE;
        }
        self.scale = self.scale.map(|s| if s.abs() < 1e-6 { 1e-6 } else { s });
        self
    }
    /// Rotation as XYZ Euler angles in degrees (for numeric entry).
    pub fn euler_degrees(&self) -> Vec3 {
        let (x, y, z) = self.rotation.to_euler(glam::EulerRot::XYZ);
        Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI)
    }
    pub fn set_euler_degrees(&mut self, d: Vec3) {
        let r = d * (std::f32::consts::PI / 180.0);
        self.rotation = Quat::from_euler(glam::EulerRot::XYZ, r.x, r.y, r.z);
    }
}

/// A PBR surface: the glTF metallic-roughness core (the suite's shared material), plus the
/// layers the path tracer renders. A `.mcmat` from MaterialCraft can be linked by path. Fields
/// added after the first file format have defaults, so older projects open unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<String>,
    /// Emitted colour; with `emission_strength` above zero the surface is a light in renders.
    #[serde(default = "white", skip_serializing_if = "is_white")]
    pub emission: [f32; 3],
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub emission_strength: f32,
    /// A clear layer over the surface (lacquer, varnish).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub coat: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub coat_roughness: f32,
    /// Soft fibres on the surface (cloth, dust).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub sheen: f32,
    /// How much light passes through (glass, liquids).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub transmission: f32,
    #[serde(default = "default_ior", skip_serializing_if = "is_default_ior")]
    pub ior: f32,
    /// The colour light inside a transmissive object takes after travelling
    /// `transmission_depth` (water, tinted glass); white keeps it clear.
    #[serde(default = "white", skip_serializing_if = "is_white")]
    pub transmission_color: [f32; 3],
    /// Distance in scene units at which light inside reaches `transmission_color`; 0 means no
    /// absorption by distance.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub transmission_depth: f32,
    /// How much of the light under the surface goes into the object and scatters inside it before
    /// it comes out (skin, marble, milk, wax); 0 is a plain diffuse surface. Renders only.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub subsurface: f32,
    /// The colour the object shows from the light scattered inside it.
    #[serde(default = "default_subsurface_color", skip_serializing_if = "is_default_subsurface_color")]
    pub subsurface_color: [f32; 3],
    /// How far light travels inside before it scatters, in scene units (the mean free path).
    #[serde(default = "default_subsurface_radius", skip_serializing_if = "is_default_subsurface_radius")]
    pub subsurface_radius: f32,
    /// Multiplies the distance per colour channel: in skin red travels furthest.
    #[serde(default = "default_subsurface_scale", skip_serializing_if = "is_default_subsurface_scale")]
    pub subsurface_radius_scale: [f32; 3],
    /// Which way light inside scatters: below 0 back, 0 evenly, above 0 onwards (up to ±0.95).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub subsurface_anisotropy: f32,
    /// A node graph that makes the surface's maps (noise, ramps, mixes, pictures); where it links
    /// an input, the map replaces the flat number ([`matgraph`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<Arc<matgraph::Graph>>,
    /// Render-time displacement by the material's height map ([`displacement`]).
    #[serde(default, skip_serializing_if = "displacement::Displacement::is_default")]
    pub displacement: displacement::Displacement,
    /// How the render places and filters the material's image maps (a linked `.mcmat`'s, the
    /// graph's and painted ones).
    #[serde(default, skip_serializing_if = "MapSettings::is_default")]
    pub maps: MapSettings,
}

/// How a material's image maps are placed on the surface in renders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapProjection {
    /// The mesh's texture coordinates.
    #[default]
    Uv,
    /// Three projections along the world axes, blended by the surface's direction; needs no
    /// texture coordinates.
    Triplanar,
}

/// How a material's image maps are filtered where the render shows them smaller than their pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapFilter {
    /// Smaller copies of the map are read where it is seen small, so fine patterns do not shimmer.
    #[default]
    Mipmapped,
    /// The full-size map only.
    Bilinear,
}

/// Smallest and largest triplanar scale and blend sharpness [`MapSettings::sanitized`] keeps.
pub const MAP_SCALE_RANGE: std::ops::RangeInclusive<f32> = 1e-4..=1e4;
pub const MAP_SHARPNESS_RANGE: std::ops::RangeInclusive<f32> = 1.0..=64.0;

/// The projection and filtering of a material's image maps. Fields missing from a file take
/// their defaults, so materials saved before these settings load unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapSettings {
    pub projection: MapProjection,
    /// World units one repeat of the map covers (triplanar).
    pub triplanar_scale: f32,
    /// How sharply the three projections meet: the exponent on the normal's parts.
    pub triplanar_sharpness: f32,
    pub filter: MapFilter,
}

impl Default for MapSettings {
    fn default() -> Self {
        MapSettings { projection: MapProjection::Uv, triplanar_scale: 1.0, triplanar_sharpness: 4.0, filter: MapFilter::Mipmapped }
    }
}

impl MapSettings {
    pub fn is_default(&self) -> bool {
        *self == MapSettings::default()
    }

    /// Scale and sharpness clamped to their ranges; values that are not finite become the defaults.
    pub fn sanitized(self) -> MapSettings {
        let d = MapSettings::default();
        let clamp = |v: f32, r: &std::ops::RangeInclusive<f32>, fallback: f32| if v.is_finite() { v.clamp(*r.start(), *r.end()) } else { fallback };
        MapSettings {
            triplanar_scale: clamp(self.triplanar_scale, &MAP_SCALE_RANGE, d.triplanar_scale),
            triplanar_sharpness: clamp(self.triplanar_sharpness, &MAP_SHARPNESS_RANGE, d.triplanar_sharpness),
            ..self
        }
    }
}

fn white() -> [f32; 3] {
    [1.0; 3]
}
fn is_white(c: &[f32; 3]) -> bool {
    *c == [1.0; 3]
}
fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn default_ior() -> f32 {
    1.5
}
fn default_subsurface_color() -> [f32; 3] {
    [0.8; 3]
}
fn is_default_subsurface_color(c: &[f32; 3]) -> bool {
    *c == default_subsurface_color()
}
fn default_subsurface_radius() -> f32 {
    0.01
}
fn is_default_subsurface_radius(v: &f32) -> bool {
    *v == default_subsurface_radius()
}
fn default_subsurface_scale() -> [f32; 3] {
    [1.0, 0.5, 0.25]
}
fn is_default_subsurface_scale(c: &[f32; 3]) -> bool {
    *c == default_subsurface_scale()
}
fn is_default_ior(v: &f32) -> bool {
    *v == 1.5
}

/// A material painted on regions of a mesh: the faces whose surface-material slot points at it
/// render with it instead of the object's own material.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceMaterial {
    pub name: String,
    #[serde(default)]
    pub material: Material,
}

impl Object {
    /// The material of surface-material slot `slot`: the object's own for 0 and for a slot with
    /// no entry (a slot out of range never fails).
    pub fn slot_material(&self, slot: u32) -> &Material {
        match slot.checked_sub(1) {
            Some(i) => self.surface_materials.get(i as usize).map_or(&self.material, |s| &s.material),
            None => &self.material,
        }
    }
}

impl Default for Material {
    fn default() -> Self {
        Material {
            base_color: [0.62, 0.62, 0.64, 1.0],
            metallic: 0.0,
            roughness: 0.55,
            linked: None,
            emission: white(),
            emission_strength: 0.0,
            coat: 0.0,
            coat_roughness: 0.0,
            sheen: 0.0,
            transmission: 0.0,
            ior: default_ior(),
            transmission_color: white(),
            transmission_depth: 0.0,
            subsurface: 0.0,
            subsurface_color: default_subsurface_color(),
            subsurface_radius: default_subsurface_radius(),
            subsurface_radius_scale: default_subsurface_scale(),
            subsurface_anisotropy: 0.0,
            graph: None,
            displacement: displacement::Displacement::default(),
            maps: MapSettings::default(),
        }
    }
}

/// Ready-made materials. Values are physical where a measurement exists: water's index of
/// refraction is 1.333 and pure water absorbs red light most (it loses about a third of the red
/// over a metre and very little blue); sea water also absorbs and scatters towards green.
///
/// Skin, marble and milk scatter light inside them by the coefficients Jensen, Marschner, Levoy
/// and Hanrahan measured ("A Practical Model for Subsurface Light Transport", SIGGRAPH 2001; skin
/// is their "skin 2", milk "whole milk"), for a scene measured in metres: the subsurface colour and
/// distances below give back exactly those coefficients, and the base colour (what the viewport
/// and exported files show) is the light the paper measured coming back.
/// `craft-render-substances` holds the table; a test in `modelcraft-render` checks these numbers
/// against it. Jade wax is not a measurement: a green, waxy translucent chosen by eye.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialPreset {
    Water,
    SeaWater,
    ClearGlass,
    Skin,
    Marble,
    Milk,
    JadeWax,
}

impl MaterialPreset {
    pub const ALL: [MaterialPreset; 7] = [
        MaterialPreset::Water,
        MaterialPreset::SeaWater,
        MaterialPreset::ClearGlass,
        MaterialPreset::Skin,
        MaterialPreset::Marble,
        MaterialPreset::Milk,
        MaterialPreset::JadeWax,
    ];

    pub fn id(self) -> &'static str {
        match self {
            MaterialPreset::Water => "water",
            MaterialPreset::SeaWater => "sea_water",
            MaterialPreset::ClearGlass => "clear_glass",
            MaterialPreset::Skin => "skin",
            MaterialPreset::Marble => "marble",
            MaterialPreset::Milk => "milk",
            MaterialPreset::JadeWax => "jade_wax",
        }
    }

    pub fn from_id(id: &str) -> Option<MaterialPreset> {
        MaterialPreset::ALL.into_iter().find(|p| p.id() == id)
    }

    /// English name (the interface translates it).
    pub fn name(self) -> &'static str {
        match self {
            MaterialPreset::Water => "Water",
            MaterialPreset::SeaWater => "Sea water",
            MaterialPreset::ClearGlass => "Clear glass",
            MaterialPreset::Skin => "Skin",
            MaterialPreset::Marble => "Marble",
            MaterialPreset::Milk => "Milk",
            MaterialPreset::JadeWax => "Jade wax",
        }
    }

    /// The preset as a whole material: every optical setting is replaced, and a linked file or
    /// a material graph is dropped (it would override the preset's numbers).
    pub fn material(self) -> Material {
        let clear = Material { base_color: [1.0, 1.0, 1.0, 1.0], metallic: 0.0, roughness: 0.0, transmission: 1.0, ..Material::default() };
        let translucent = Material { metallic: 0.0, subsurface: 1.0, ..Material::default() };
        match self {
            MaterialPreset::Water => Material { ior: 1.333, transmission_color: [0.65, 0.94, 0.97], transmission_depth: 1.0, ..clear },
            MaterialPreset::SeaWater => Material { ior: 1.34, roughness: 0.02, transmission_color: [0.32, 0.78, 0.74], transmission_depth: 1.0, ..clear },
            MaterialPreset::ClearGlass => Material { ior: 1.5, ..clear },
            MaterialPreset::Skin => Material {
                base_color: [0.63, 0.44, 0.34, 1.0],
                roughness: 0.35,
                ior: 1.3,
                subsurface_color: [0.779, 0.6224, 0.5291],
                subsurface_radius: 0.000_906_6,
                subsurface_radius_scale: [1.0, 0.6645, 0.57],
                ..translucent
            },
            MaterialPreset::Marble => Material {
                base_color: [0.83, 0.79, 0.75, 1.0],
                roughness: 0.15,
                ior: 1.5,
                subsurface_color: [0.9311, 0.913, 0.8941],
                subsurface_radius: 0.000_456_2,
                subsurface_radius_scale: [1.0, 0.8354, 0.729],
                ..translucent
            },
            MaterialPreset::Milk => Material {
                base_color: [0.91, 0.88, 0.76, 1.0],
                roughness: 0.1,
                ior: 1.3,
                subsurface_color: [0.9532, 0.9389, 0.8694],
                subsurface_radius: 0.000_392,
                subsurface_radius_scale: [1.0, 0.7941, 0.6742],
                ..translucent
            },
            MaterialPreset::JadeWax => Material {
                base_color: [0.35, 0.62, 0.42, 1.0],
                roughness: 0.3,
                ior: 1.45,
                subsurface_color: [0.45, 0.8, 0.55],
                subsurface_radius: 0.004,
                subsurface_radius_scale: [0.8, 1.0, 0.7],
                subsurface_anisotropy: 0.3,
                ..translucent
            },
        }
    }
}

/// Where a mesh object's geometry starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    Primitive { primitive: Primitive },
    Mesh { mesh: Arc<PolyMesh> },
}

/// Sculpted positions (and mask) for every vertex of the step's input, subdivided `level` times
/// (detail levels). Stays valid while the steps before it keep the topology.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SculptLayer {
    pub positions: Arc<Vec<Vec3>>,
    #[serde(default)]
    pub mask: Arc<Vec<f32>>,
    /// The detail level being shown: how many times the input is subdivided.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub level: u8,
    /// Displacements of the levels above `level` (first: `level + 1`), kept while working lower.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finer: Vec<Arc<Vec<Vec3>>>,
    /// Shape layers blended into `positions`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<ShapeLayer>,
    /// The shape layer new strokes are recorded into (none: the base sculpt).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_shape: Option<u32>,
    /// `positions` when the active shape layer last had its offsets brought up to date; the
    /// difference to `positions` is what has been sculpted into it since.
    #[serde(default, skip_serializing_if = "arc_is_empty")]
    pub anchor: Arc<Vec<Vec3>>,
    /// Set once live detail has changed the triangles (patches kept, UVs not), or lower levels
    /// were reconstructed under a dense mesh (the coarsest level, with UVs): the mesh this layer
    /// sculpts instead of the step's input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<Arc<PolyMesh>>,
    /// A patch id for every face of the mesh this layer shows (patches made while sculpting).
    /// Empty: the faces keep the patches they come with.
    #[serde(default, skip_serializing_if = "arc_vec_is_empty", with = "rle::patches")]
    pub patches: Arc<Vec<u32>>,
    /// Hidden faces of the mesh this layer shows (a view state: nothing is removed). Empty:
    /// everything shows.
    #[serde(default, skip_serializing_if = "arc_vec_is_empty", with = "rle::hidden")]
    pub hidden: Arc<Vec<bool>>,
    /// The morph target: positions the Restore brush brings vertices back to (empty: none).
    /// One per vertex of the level it was stored at; dropped when the level changes.
    #[serde(default, skip_serializing_if = "arc_is_empty")]
    pub morph: Arc<Vec<Vec3>>,
}

fn arc_vec_is_empty<T>(v: &Arc<Vec<T>>) -> bool {
    v.is_empty()
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}
fn arc_is_empty(v: &Arc<Vec<Vec3>>) -> bool {
    v.is_empty()
}

/// A named offset per vertex, blended over the sculpt with its own strength.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapeLayer {
    pub name: String,
    pub strength: f32,
    #[serde(default)]
    pub delta: Arc<Vec<Vec3>>,
}

impl SculptLayer {
    /// A fresh layer over `positions` at the base level.
    pub fn new(positions: Vec<Vec3>) -> SculptLayer {
        let mask = Arc::new(vec![0.0; positions.len()]);
        SculptLayer { positions: Arc::new(positions), mask, ..SculptLayer::default() }
    }
    pub fn heap_bytes(&self) -> usize {
        let v3 = self.positions.len()
            + self.anchor.len()
            + self.finer.iter().map(|f| f.len()).sum::<usize>()
            + self.shapes.iter().map(|s| s.delta.len()).sum::<usize>();
        v3 * 12 + self.mask.len() * 4 + self.patches.len() * 4 + self.hidden.len() + self.topology.as_ref().map(|t| t.heap_bytes()).unwrap_or(0)
    }
}

/// One entry of the build history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StepOp {
    Extrude {
        faces: Vec<u32>,
        distance: f32,
        /// Slide the new border towards the middle of the faces (negative: outwards).
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        offset: f32,
        /// Rows of quads on each wall.
        #[serde(default = "one", skip_serializing_if = "u32_is_one")]
        subdivisions: u32,
        /// Seeded random change of the distance, 0 to 1.
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        variation: f32,
        #[serde(default, skip_serializing_if = "u32_is_zero")]
        seed: u32,
        /// Keep the faces at the end of the extrusion.
        #[serde(default = "yes", skip_serializing_if = "bool_is_true")]
        caps: bool,
        /// Extrude every face on its own.
        #[serde(default, skip_serializing_if = "bool_is_false")]
        individual: bool,
    },
    /// Extrude edges on the border of an open mesh: outwards by `distance`, up by `lift`.
    ExtrudeEdges {
        edges: Vec<u32>,
        distance: f32,
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        lift: f32,
    },
    /// Pull each vertex out into a spike: the edges around it are cut `width` from it and the
    /// vertex moves `distance` along its normal, with a fan of triangles up to it.
    ExtrudeVertices {
        verts: Vec<u32>,
        width: f32,
        distance: f32,
    },
    /// Extrude faces along a path (mesh space, relative to its first point, which goes to the
    /// centre of the faces), resampled to `segments` rings; `twist` (degrees) and `taper` (end
    /// scale) are spread along it by length. The path is stored, so the step replays without the
    /// spline it was taken from.
    ExtrudeAlongPath {
        faces: Vec<u32>,
        path: Arc<Vec<[f32; 3]>>,
        #[serde(default = "eight")]
        segments: u32,
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        twist: f32,
        #[serde(default = "one_f32")]
        taper: f32,
        #[serde(default = "yes", skip_serializing_if = "bool_is_true")]
        caps: bool,
        #[serde(default, skip_serializing_if = "bool_is_false")]
        individual: bool,
    },
    Inset {
        faces: Vec<u32>,
        amount: f32,
    },
    Bevel {
        edges: Vec<u32>,
        width: f32,
        /// Rows of quads across the bevel, 1 to 16.
        #[serde(default = "one", skip_serializing_if = "u32_is_one")]
        segments: u32,
        #[serde(default, skip_serializing_if = "profile_is_default")]
        profile: modelcraft_ops::bevel::BevelProfile,
        /// Shape of the custom profile, 0 (straight) to 1 (towards the corner).
        #[serde(default = "half", skip_serializing_if = "f32_is_half")]
        tension: f32,
    },
    /// Cut off the corner at each listed vertex.
    BevelVertices {
        verts: Vec<u32>,
        width: f32,
    },
    /// Cut every face a plane crosses and keep both sides (`faces` limits it when not empty).
    SlicePlane {
        point: Vec3,
        normal: Vec3,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<u32>,
    },
    /// A knife line: cut along the plane through `a` and `b` that holds the direction `view`,
    /// between the two points; with `front_only`, faces turned away from `view` are not cut.
    CutLine {
        a: Vec3,
        b: Vec3,
        view: Vec3,
        #[serde(default, skip_serializing_if = "bool_is_false")]
        front_only: bool,
    },
    /// Vertex colour stroke: stamps of a brush at the points (in the mesh's space), in order.
    PaintStroke {
        points: Vec<Vec3>,
        radius: f32,
        strength: f32,
        /// Linear RGBA.
        color: [f32; 4],
        #[serde(default, skip_serializing_if = "bool_is_false")]
        erase: bool,
        #[serde(default)]
        falloff: modelcraft_sculpt::brush::Falloff,
        /// Pen pressure at each point, 0 to 1 (empty: full pressure everywhere).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pressure: Vec<f32>,
    },
    /// Give every corner its own colour: RGBA8 (sRGB colour) as eight hex digits a corner, in
    /// corner order (made by reading a picture through the UVs). A list that no longer fits the
    /// mesh is a step error.
    CornerColors {
        rgba: String,
    },
    /// Set the colour of the corners at the listed vertices (all when empty).
    FillColor {
        color: [f32; 4],
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        verts: Vec<u32>,
    },
    /// Material brush stroke: paint surface-material `slot` (0 is the object's own material) on
    /// the faces under stamps of `radius` at the points (in the mesh's space), in order
    /// ([`modelcraft_ops::surface::stroke`]).
    MaterialStroke {
        points: Vec<Vec3>,
        radius: f32,
        slot: u32,
    },
    /// Give the listed faces (every face when empty) surface-material `slot`.
    FillMaterial {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<u32>,
        slot: u32,
    },
    /// A surface material was deleted: its faces go back to slot 0 and the slots above it move
    /// down one.
    RemoveMaterialSlot {
        slot: u32,
    },
    /// Join the listed vertices across the faces that have them as corners.
    Connect {
        verts: Vec<u32>,
    },
    /// Join two runs of border edges with `segments` rows of quads (a lone edge stands for its
    /// whole border loop).
    BridgeLoops {
        edges: Vec<u32>,
        #[serde(default = "one", skip_serializing_if = "u32_is_one")]
        segments: u32,
    },
    /// Close the hole bordered by the edges with a grid of quads; `offset` turns the corners.
    GridFill {
        edges: Vec<u32>,
        #[serde(default, skip_serializing_if = "u32_is_zero")]
        offset: u32,
    },
    /// Give the listed edges a subdivision crease (0 smooth; 1 sharp for one level; 10 or more
    /// sharp at every level).
    SetCrease {
        edges: Vec<u32>,
        crease: f32,
    },
    /// Mark the listed edges hard (shading breaks across them) or soft again.
    SetHard {
        edges: Vec<u32>,
        hard: bool,
    },
    /// Slide edges across their faces, or vertices along edge number `rail` (see
    /// `modelcraft_ops::slide::slide`).
    Slide {
        of: modelcraft_ops::slide::SlideOf,
        ids: Vec<u32>,
        amount: f32,
        #[serde(default, skip_serializing_if = "u32_is_zero")]
        rail: u32,
    },
    /// Smooth or relax the listed vertices (all when empty).
    SmoothVertices {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        verts: Vec<u32>,
        #[serde(flatten)]
        options: modelcraft_ops::slide::SmoothOptions,
    },
    /// Set the custom shading normals of the corners at a selection (vertices, edges or faces;
    /// the whole mesh when `ids` is empty): harden, average, average by face area or reset (see
    /// `modelcraft_ops::normals::set_normals`).
    SetNormals {
        mode: modelcraft_ops::normals::NormalMode,
        elements: modelcraft_ops::polyedit::Elements,
        #[serde(default)]
        ids: Vec<u32>,
    },
    /// Collapse each connected part of a selection (vertices, edges or faces) to its centre.
    CollapseToPoint {
        elements: modelcraft_ops::polyedit::Elements,
        ids: Vec<u32>,
    },
    /// A centre vertex and a fan of triangles in each listed face (all faces when empty),
    /// the centre moved along the face normal by `offset`.
    Poke {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<u32>,
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        offset: f32,
    },
    /// Turn each listed inner edge one step around the faces beside it.
    SpinEdges {
        edges: Vec<u32>,
    },
    /// Join flat pairs of triangles into quads (within `faces`, all when empty) when their
    /// normals differ by at most `angle` degrees.
    Quadrangulate {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<u32>,
        angle: f32,
    },
    /// The polygon pen: one new polygon through the points (facing `toward` when it joins no edge).
    AddPolygon {
        points: Vec<modelcraft_ops::cut::PenPoint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toward: Option<Vec3>,
    },
    /// The polygon pen's strip mode: a strip of quads through pairs of points, each quad sharing
    /// the edge of the pair before it (facing `toward` when it joins no edge).
    AddQuadStrip {
        points: Vec<modelcraft_ops::cut::PenPoint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toward: Option<Vec3>,
    },
    /// Retopology: new faces of three or four corners. Corners that are points at the same
    /// position become one new vertex, so the faces of one step join up.
    AddFaces {
        faces: Vec<Vec<modelcraft_ops::retopo::Corner>>,
    },
    /// Retopology: points moved onto a reference surface, one position per listed vertex.
    PlacePoints {
        verts: Vec<u32>,
        positions: Vec<Vec3>,
    },
    LoopCut {
        edge: u32,
        cuts: u32,
        /// Slide, -1 to 1 (see `modelcraft_ops::loopcut::LoopCutOptions`).
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        offset: f32,
        #[serde(default, skip_serializing_if = "bool_is_false")]
        symmetric: bool,
        /// Spacing curve, -1 to 1.
        #[serde(default, skip_serializing_if = "f32_is_zero")]
        profile: f32,
    },
    Merge {
        verts: Vec<u32>,
    },
    Weld {
        distance: f32,
    },
    DeleteFaces {
        faces: Vec<u32>,
    },
    DeleteEdges {
        edges: Vec<u32>,
    },
    DeleteVertices {
        verts: Vec<u32>,
    },
    MoveVertices {
        verts: Vec<u32>,
        translate: Vec3,
        rotate: Quat,
        scale: Vec3,
        /// Vertices near the selection follow it by a falloff.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        soft: Option<modelcraft_ops::soft::Soft>,
        /// Mirror the edit across a plane through the origin.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symmetry: Option<modelcraft_ops::soft::Symmetry>,
    },
    Flip {
        faces: Vec<u32>,
    },
    Triangulate,
    Subdivide {
        levels: u32,
    },
    SetPatch {
        faces: Vec<u32>,
        patch: u32,
    },
    /// Join two faces with a tube.
    Bridge {
        a: u32,
        b: u32,
    },
    /// Close the hole bordered by an edge.
    FillHole {
        edge: u32,
    },
    /// Mirror across a plane through the object's origin (0 = X, 1 = Y, 2 = Z), welding the seam.
    Mirror {
        axis: u32,
        weld: f32,
    },
    /// Rebuild the patches from the shape (by angle or by connected shells).
    GroupPatches {
        grouping: modelcraft_ops::patches::Grouping,
    },
    /// Weld vertices closer than `distance` and remove faces with no area.
    CleanUp {
        distance: f32,
    },
    Sculpt {
        layer: SculptLayer,
    },
    /// Rebuild a closed mesh as even quads of about `cell` size (keeps the volume; loses UVs
    /// and patches).
    EvenRemesh {
        cell: f32,
    },
    /// Fill every hole with at most `max_edges` border edges (0: every hole), making the mesh
    /// closed; the fills continue the neighbouring UVs and colours and share a new patch.
    CloseHoles {
        #[serde(default)]
        max_edges: u32,
    },
    /// Cut away everything on the side of a plane its normal points to; `cap` closes the cut.
    TrimPlane {
        point: Vec3,
        normal: Vec3,
        cap: bool,
    },
    /// Cut with a plane and keep both sides: joined along the cut with the side the normal points
    /// to in patches of its own, or (`apart`) as two shells, each closed when `cap` is set.
    SplitPlane {
        point: Vec3,
        normal: Vec3,
        #[serde(default, skip_serializing_if = "bool_is_false")]
        apart: bool,
        #[serde(default, skip_serializing_if = "bool_is_false")]
        cap: bool,
    },
    /// Reduce the mesh to about `ratio` of its triangles (0..1), keeping the shape, the UVs and
    /// the patches. The result is triangles.
    Decimate {
        ratio: f32,
        /// How much detail to keep at each vertex of the step's input, two hex digits (0..255)
        /// a vertex (made from the sculpt mask): collapses near high values cost more. Empty, or
        /// a list for another vertex count: even everywhere.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        keep: String,
    },
    /// Flatten the surface into UVs: cut along `seams` (and along every edge sharper than
    /// `angle` degrees), solve a least-squares conformal map per island and lay the islands out
    /// in the unit square. Seams are vertex pairs and pins name a face corner, both in the
    /// numbering of the step's input mesh.
    Unwrap {
        #[serde(default)]
        seams: Vec<[u32; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f32>,
        #[serde(default)]
        pins: Vec<UvPin>,
        /// Add the cuts an island needs to be flattenable (a sphere gets a path, a tube a line).
        #[serde(default = "yes")]
        auto_cut: bool,
        /// Margin around and between islands, as a fraction of the unit square.
        #[serde(default = "default_margin")]
        margin: f32,
        /// The solver for each island: least-squares conformal or angle-based flattening.
        #[serde(default)]
        method: UnwrapMethod,
        /// Also cut along every border between two patches (polygon groups), so each patch
        /// becomes an island.
        #[serde(default)]
        from_patches: bool,
    },
    /// Pack the islands the UVs already form into the unit square: `margin` between them as a
    /// fraction of the square, optional rotation, and an even texel density.
    PackUvs {
        #[serde(default = "default_margin")]
        margin: f32,
        #[serde(default = "default_rotation")]
        rotation: Rotation,
        #[serde(default = "default_density")]
        density: Density,
        /// Spread the islands over this many UDIM tiles (1 is the unit square).
        #[serde(default = "default_tiles")]
        tiles: u32,
        /// Pack into as many tiles as this texel density needs (UV units per metre of surface),
        /// at most 100; overrides `tiles`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        texel_density: Option<f32>,
    },
    /// Give the corners of `faces` (all faces when empty) UVs from a planar, box, cylindrical,
    /// spherical or camera projection of their positions.
    ProjectUvs {
        projection: Projection,
        #[serde(default)]
        fit: Fit,
        #[serde(default)]
        faces: Vec<u32>,
    },
    /// Records seams (pairs of vertices of the step's input mesh) and changes nothing; the UV
    /// editor reads the latest one, and an unwrap step takes them.
    Seams {
        #[serde(default)]
        edges: Vec<[u32; 2]>,
    },
    /// Move, rotate and scale the UVs of the listed face corners (scale, then rotate, then
    /// translate, about `pivot`).
    TransformUvs {
        corners: Vec<u32>,
        #[serde(default)]
        translate: [f32; 2],
        #[serde(default)]
        rotate_deg: f32,
        #[serde(default = "unit_scale")]
        scale: [f32; 2],
        #[serde(default)]
        pivot: [f32; 2],
    },
    /// Weld the UVs on the two sides of the listed edges; with `align`, first move the islands
    /// on one side onto the other so the edges meet (and with `scale`, resize them to fit).
    StitchUvs {
        edges: Vec<u32>,
        #[serde(default)]
        align: bool,
        #[serde(default)]
        scale: bool,
    },
    /// Relax the UVs of the listed corners (everything when the list is empty) with a few
    /// iterations of local/global flattening; the other UVs stay where they are.
    RelaxUvs {
        #[serde(default)]
        corners: Vec<u32>,
        #[serde(default = "default_relax_iterations")]
        iterations: u32,
        #[serde(default)]
        mode: modelcraft_uv::RelaxMode,
    },
    /// Set the UV of every corner (in corner order), as computed by a UV transfer from another
    /// mesh. A mesh with another number of corners (the history before this step changed) keeps
    /// its own UVs and the step reports an error.
    SetUvs {
        uvs: Arc<Vec<[f32; 2]>>,
    },
    /// Set the position of every point (in point order), as computed by a transfer from another
    /// mesh. A mesh with another number of points keeps its own and the step reports an error.
    SetPositions {
        positions: Arc<Vec<[f32; 3]>>,
    },
    /// Set the custom normal of every corner (in corner order, zero for automatic shading), as
    /// computed by a transfer from another mesh. A mesh with another number of corners keeps its
    /// own and the step reports an error.
    SetCornerNormals {
        normals: Arc<Vec<[f32; 3]>>,
    },
    /// A boolean of the selected faces. Without a `cutter` the selected faces act on the rest of
    /// the mesh; with one (another object's surface, kept in this mesh's space) the cutter acts
    /// on the selected faces and the other faces stay as they are. An open cutter stands for the
    /// side its normals point to; `slice` keeps both sides as separate shells and `caps` closes
    /// the cut with the cutting faces.
    BooleanFaces {
        faces: Vec<u32>,
        mode: modelcraft_ops::boolean::CutOp,
        #[serde(default = "yes", skip_serializing_if = "bool_is_true")]
        caps: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutter: Option<Arc<PolyMesh>>,
    },
    /// Lay the selected chains of UV edges on the line between their ends.
    StraightenUvs {
        #[serde(default)]
        corners: Vec<u32>,
        #[serde(default = "default_strength")]
        strength: f32,
    },
}

fn eight() -> u32 {
    8
}

fn one_f32() -> f32 {
    1.0
}

fn one() -> u32 {
    1
}

fn half() -> f32 {
    0.5
}

fn f32_is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn u32_is_zero(v: &u32) -> bool {
    *v == 0
}

fn u32_is_one(v: &u32) -> bool {
    *v == 1
}

fn f32_is_half(v: &f32) -> bool {
    *v == 0.5
}

fn bool_is_true(v: &bool) -> bool {
    *v
}

fn bool_is_false(v: &bool) -> bool {
    !*v
}

fn profile_is_default(p: &modelcraft_ops::bevel::BevelProfile) -> bool {
    *p == modelcraft_ops::bevel::BevelProfile::default()
}

fn default_rotation() -> Rotation {
    Rotation::Fit
}

fn default_density() -> Density {
    Density::Uniform
}

fn unit_scale() -> [f32; 2] {
    [1.0, 1.0]
}

/// A face corner held at a UV position while unwrapping.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UvPin {
    pub corner: u32,
    pub uv: [f32; 2],
}

fn default_margin() -> f32 {
    0.01
}

fn default_tiles() -> u32 {
    1
}

fn default_relax_iterations() -> u32 {
    10
}

fn default_strength() -> f32 {
    1.0
}

impl StepOp {
    /// Move, rotate and scale components, without soft selection or symmetry.
    pub fn move_vertices(verts: Vec<u32>, translate: Vec3, rotate: Quat, scale: Vec3) -> StepOp {
        StepOp::MoveVertices { verts, translate, rotate, scale, soft: None, symmetry: None }
    }
    /// A plain extrude of faces along their normals.
    pub fn extrude(faces: Vec<u32>, distance: f32) -> StepOp {
        StepOp::Extrude { faces, distance, offset: 0.0, subdivisions: 1, variation: 0.0, seed: 0, caps: true, individual: false }
    }
    /// A one-segment flat bevel.
    pub fn bevel(edges: Vec<u32>, width: f32) -> StepOp {
        StepOp::Bevel { edges, width, segments: 1, profile: modelcraft_ops::bevel::BevelProfile::Flat, tension: 0.5 }
    }
    /// Evenly spaced loop cuts.
    pub fn loop_cut(edge: u32, cuts: u32) -> StepOp {
        StepOp::LoopCut { edge, cuts, offset: 0.0, symmetric: false, profile: 0.0 }
    }
    /// A step that only records information and leaves the mesh as it is.
    pub fn is_marker(&self) -> bool {
        matches!(self, StepOp::Seams { .. })
    }

    /// Whether the step sets the faces' surface-material slots itself (others that drop them get
    /// them back from the faces before; see [`modelcraft_ops::surface::carry`]).
    pub fn sets_materials(&self) -> bool {
        matches!(self, StepOp::MaterialStroke { .. } | StepOp::FillMaterial { .. } | StepOp::RemoveMaterialSlot { .. })
    }

    /// Stable id of the operation (also the English label key).
    pub fn name(&self) -> &'static str {
        match self {
            StepOp::Extrude { .. } => "Extrude",
            StepOp::Inset { .. } => "Inset",
            StepOp::Bevel { .. } => "Bevel",
            StepOp::BevelVertices { .. } => "Bevel vertices",
            StepOp::SlicePlane { .. } => "Slice by plane",
            StepOp::CutLine { .. } => "Knife cut",
            StepOp::Connect { .. } => "Connect vertices",
            StepOp::BridgeLoops { .. } => "Bridge edge loops",
            StepOp::GridFill { .. } => "Grid fill",
            StepOp::SetCrease { .. } => "Edge crease",
            StepOp::SetHard { hard: true, .. } => "Hard edges",
            StepOp::SetHard { .. } => "Soft edges",
            StepOp::Slide { .. } => "Slide",
            StepOp::SmoothVertices { options, .. } if options.relax => "Relax vertices",
            StepOp::SmoothVertices { .. } => "Smooth vertices",
            StepOp::CollapseToPoint { .. } => "Collapse to point",
            StepOp::SetNormals { mode, .. } => match mode {
                modelcraft_ops::normals::NormalMode::Harden => "Harden normals",
                modelcraft_ops::normals::NormalMode::Average => "Average normals",
                modelcraft_ops::normals::NormalMode::AreaWeighted => "Average normals by face area",
                modelcraft_ops::normals::NormalMode::Reset => "Reset normals",
            },
            StepOp::Poke { .. } => "Poke faces",
            StepOp::SpinEdges { .. } => "Spin edges",
            StepOp::Quadrangulate { .. } => "Quadrangulate",
            StepOp::PaintStroke { .. } => "Paint stroke",
            StepOp::FillColor { .. } => "Fill colour",
            StepOp::MaterialStroke { .. } => "Material stroke",
            StepOp::FillMaterial { .. } => "Fill material",
            StepOp::RemoveMaterialSlot { .. } => "Remove surface material",
            StepOp::CornerColors { .. } => "Colours from a picture",
            StepOp::AddPolygon { .. } => "Add polygon",
            StepOp::AddQuadStrip { .. } => "Add quad strip",
            StepOp::AddFaces { .. } => "Add faces",
            StepOp::PlacePoints { .. } => "Place points on surface",
            StepOp::ExtrudeEdges { .. } => "Extrude edges",
            StepOp::ExtrudeVertices { .. } => "Extrude vertices",
            StepOp::ExtrudeAlongPath { .. } => "Extrude along spline",
            StepOp::LoopCut { .. } => "Loop cut",
            StepOp::Merge { .. } => "Merge",
            StepOp::Weld { .. } => "Weld",
            StepOp::DeleteFaces { .. } => "Delete faces",
            StepOp::DeleteEdges { .. } => "Delete edges",
            StepOp::DeleteVertices { .. } => "Delete vertices",
            StepOp::MoveVertices { .. } => "Move components",
            StepOp::Flip { .. } => "Flip normals",
            StepOp::Triangulate => "Triangulate",
            StepOp::Subdivide { .. } => "Subdivide",
            StepOp::SetPatch { .. } => "Set patch",
            StepOp::Bridge { .. } => "Bridge",
            StepOp::FillHole { .. } => "Fill hole",
            StepOp::Mirror { .. } => "Mirror",
            StepOp::GroupPatches { .. } => "Group patches",
            StepOp::CleanUp { .. } => "Clean up",
            StepOp::Sculpt { .. } => "Sculpt layer",
            StepOp::EvenRemesh { .. } => "Even remesh",
            StepOp::CloseHoles { .. } => "Close holes",
            StepOp::TrimPlane { .. } => "Trim by plane",
            StepOp::SplitPlane { .. } => "Split by plane",
            StepOp::Decimate { .. } => "Decimate",
            StepOp::Unwrap { .. } => "Unwrap UVs",
            StepOp::PackUvs { .. } => "Pack UV islands",
            StepOp::ProjectUvs { .. } => "Project UVs",
            StepOp::Seams { .. } => "Seams",
            StepOp::TransformUvs { .. } => "Transform UVs",
            StepOp::StitchUvs { align: true, .. } => "Stitch UV islands",
            StepOp::StitchUvs { .. } => "Weld UVs",
            StepOp::RelaxUvs { .. } => "Relax UVs",
            StepOp::SetUvs { .. } => "Transfer UVs",
            StepOp::SetPositions { .. } => "Transfer positions",
            StepOp::SetCornerNormals { .. } => "Transfer normals",
            StepOp::StraightenUvs { .. } => "Straighten UVs",
            StepOp::BooleanFaces { cutter: None, .. } => "Boolean with selection",
            StepOp::BooleanFaces { .. } => "Boolean with object",
        }
    }
    pub fn heap_bytes(&self) -> usize {
        match self {
            StepOp::Sculpt { layer } => layer.heap_bytes(),
            StepOp::Extrude { faces, .. }
            | StepOp::Inset { faces, .. }
            | StepOp::DeleteFaces { faces }
            | StepOp::Flip { faces }
            | StepOp::SetPatch { faces, .. } => faces.len() * 4,
            StepOp::Bevel { edges, .. } | StepOp::ExtrudeEdges { edges, .. } | StepOp::DeleteEdges { edges } => edges.len() * 4,
            StepOp::BridgeLoops { edges, .. } | StepOp::GridFill { edges, .. } => edges.len() * 4,
            StepOp::SetCrease { edges, .. } | StepOp::SetHard { edges, .. } => edges.len() * 4,
            StepOp::Slide { ids, .. } => ids.len() * 4,
            StepOp::SmoothVertices { verts, .. } => verts.len() * 4,
            StepOp::CollapseToPoint { ids, .. } | StepOp::SetNormals { ids, .. } => ids.len() * 4,
            StepOp::Poke { faces, .. } | StepOp::Quadrangulate { faces, .. } => faces.len() * 4,
            StepOp::SpinEdges { edges } => edges.len() * 4,
            StepOp::Unwrap { seams, pins, .. } => seams.len() * 8 + pins.len() * 12,
            StepOp::ProjectUvs { faces, .. } => faces.len() * 4,
            StepOp::Seams { edges } => edges.len() * 8,
            StepOp::TransformUvs { corners, .. } => corners.len() * 4,
            StepOp::StitchUvs { edges, .. } => edges.len() * 4,
            StepOp::RelaxUvs { corners, .. } | StepOp::StraightenUvs { corners, .. } => corners.len() * 4,
            StepOp::SetUvs { uvs } => uvs.len() * 8,
            StepOp::ExtrudeAlongPath { faces, path, .. } => faces.len() * 4 + path.len() * 12,
            StepOp::ExtrudeVertices { verts, .. } => verts.len() * 4,
            StepOp::SetPositions { positions } => positions.len() * 12,
            StepOp::SetCornerNormals { normals } => normals.len() * 12,
            StepOp::SlicePlane { faces, .. } => faces.len() * 4,
            StepOp::BooleanFaces { faces, cutter, .. } => faces.len() * 4 + cutter.as_ref().map_or(0, |c| c.heap_bytes()),
            StepOp::PaintStroke { points, pressure, .. } => points.len() * 12 + pressure.len() * 4,
            StepOp::CornerColors { rgba } => rgba.len(),
            StepOp::FillColor { verts, .. } => verts.len() * 4,
            StepOp::MaterialStroke { points, .. } => points.len() * 12,
            StepOp::FillMaterial { faces, .. } => faces.len() * 4,
            StepOp::AddPolygon { points, .. } | StepOp::AddQuadStrip { points, .. } => points.len() * 16,
            StepOp::AddFaces { faces } => faces.iter().map(|f| f.len() * 16 + 24).sum(),
            StepOp::PlacePoints { verts, positions } => verts.len() * 4 + positions.len() * 12,
            StepOp::Merge { verts }
            | StepOp::Connect { verts }
            | StepOp::DeleteVertices { verts }
            | StepOp::BevelVertices { verts, .. }
            | StepOp::MoveVertices { verts, .. } => verts.len() * 4,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(flatten)]
    pub op: StepOp,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ObjectKind {
    Group,
    Mesh {
        source: Source,
        steps: Vec<Step>,
    },
    /// Shows its first mesh child subdivided `levels` times.
    SmoothCage {
        levels: u32,
        /// Levels for final renders when they differ from the viewport's (none: the same).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        render_levels: Option<u32>,
    },
    Deformer {
        deformer: Deformer,
        /// The box the deformer works over and how it treats what lies outside it.
        #[serde(default)]
        limits: modelcraft_ops::deform::Limits,
        /// The object a shrink-wrap pulls onto.
        #[serde(default)]
        target: Option<ObjectId>,
        /// How much of the deformer's move each point of the mesh takes (0..1, by point index):
        /// painted or set per point. `None` is full strength everywhere ([`rig::apply_stack`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weights: Option<Arc<Vec<f32>>>,
    },
    /// Shows real copies of its first mesh child joined into one mesh, in a row or a ring.
    Array {
        array: Array,
    },
    /// Shows its first mesh child mirrored across a plane through its origin (0 = X, 1 = Y,
    /// 2 = Z), joined at the seam.
    Symmetry {
        axis: u32,
        weld: f32,
    },
    /// A falloff field. Inside a deformer it sets how strongly the deformer acts at each point
    /// (the field's own transform places it in the deformer's frame); several fields combine.
    Field {
        field: Field,
    },
    /// A joint of a skeleton: a transform drawn as a bone to each child joint ([`rig`]).
    Joint {
        radius: f32,
    },
    /// Binds its parent mesh to joints ([`rig::Skin`]).
    Skin {
        skin: Arc<rig::Skin>,
    },
    /// Blend shapes, a lattice or a cluster in its parent mesh's deformer stack ([`point_deform`]).
    PointDeformer {
        deformer: point_deform::PointDeformer,
    },
    /// A clone modifier inside a clone generator: it moves, turns, scales and tints the clones.
    /// Falloff fields inside it weigh where it acts; `target` is the object the `target` mode
    /// pulls toward.
    CloneModifier {
        modifier: Modifier,
        #[serde(default)]
        target: Option<ObjectId>,
    },
    /// Lays out clones of its first mesh child (or smooth cage child). The clones are instances of
    /// that child's evaluated mesh; `target` is the object the surface and vertices layouts sit on.
    Cloner {
        cloner: Cloner,
        #[serde(default)]
        target: Option<ObjectId>,
    },
    /// Shows another object's evaluated mesh (and clones) under its own transform and material.
    /// The mesh is shared, not copied: change the master and every instance follows.
    Instance {
        of: ObjectId,
    },
    /// Hair growing from its parent mesh: guide curves, how render hairs are made from them, and
    /// the maps that steer growth and grooming ([`hair`]).
    Hair {
        hair: Arc<hair::HairData>,
    },
    /// A simulation driving its parent mesh: settings, and the cache the last bake produced
    /// ([`sim`]).
    Sim {
        sim: Arc<SimObject>,
    },
    /// A generator that makes one mesh from the meshes inside it: connect, thicken, reduce,
    /// boolean ([`generator`]).
    Generator {
        generator: generator::Generator,
    },
    /// A light: it shines along its own -Z ([`stage`]).
    Light {
        light: stage::LightData,
    },
    /// A camera: it looks along its own -Z ([`stage`]).
    Camera {
        camera: stage::CameraData,
    },
    /// A curve: drawn as a line, never as a surface. Spline generators take spline children as
    /// their input ([`splines`]).
    Spline {
        source: SplineSource,
        #[serde(default)]
        tess: Tessellation,
    },
    /// Shows a surface made from the splines inside it: extrude, revolve, loft or sweep
    /// ([`spline_gen`]).
    SplineGenerator {
        generator: SplineGen,
    },
    /// A sparse voxel volume: a signed distance or a fog density ([`volume`]). Shown as its
    /// iso-surface; fog renders as a medium.
    Volume {
        volume: Arc<volume::VolumeObject>,
    },
}

impl ObjectKind {
    /// Point the objects this kind refers to (a skin's joints, a deformer's, clone generator's or
    /// clone modifier's target, an instance's source, a light's link list) at their copies:
    /// `copy_of` gives an object's copy, `None` for one that was not copied (kept as it is).
    /// Duplicating a whole rigged character with it gives the copy its own rig.
    pub fn remap_ids(&mut self, copy_of: &impl Fn(ObjectId) -> Option<ObjectId>) {
        let swap = |id: &mut ObjectId| {
            if let Some(n) = copy_of(*id) {
                *id = n;
            }
        };
        match self {
            ObjectKind::Skin { skin } => {
                if skin.joints.iter().any(|j| copy_of(*j).is_some()) {
                    Arc::make_mut(skin).joints.iter_mut().for_each(swap);
                }
            }
            ObjectKind::Deformer { target, .. } | ObjectKind::CloneModifier { target, .. } | ObjectKind::Cloner { target, .. } => {
                target.iter_mut().for_each(swap);
            }
            ObjectKind::Instance { of, .. } => swap(of),
            ObjectKind::Light { light } => light.link_objects.iter_mut().for_each(swap),
            _ => {}
        }
    }

    /// Whether the object makes a mesh a generator can take as an input: a mesh, a smooth cage,
    /// an array, a symmetry or another procedural generator.
    pub fn makes_geometry(&self) -> bool {
        matches!(
            self,
            ObjectKind::Mesh { .. }
                | ObjectKind::SmoothCage { .. }
                | ObjectKind::Array { .. }
                | ObjectKind::Symmetry { .. }
                | ObjectKind::Generator { .. }
                | ObjectKind::SplineGenerator { .. }
        )
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            ObjectKind::Group => "Group",
            ObjectKind::Mesh { .. } => "Mesh",
            ObjectKind::SmoothCage { .. } => "Smooth cage",
            ObjectKind::Deformer { .. } => "Deformer",
            ObjectKind::Array { .. } => "Array",
            ObjectKind::Symmetry { .. } => "Symmetry",
            ObjectKind::Generator { generator } => generator.type_name(),
            ObjectKind::Field { .. } => "Falloff field",
            ObjectKind::Joint { .. } => "Joint",
            ObjectKind::Skin { .. } => "Skin",
            ObjectKind::PointDeformer { deformer } => deformer.type_name(),
            ObjectKind::Cloner { .. } => "Clone generator",
            ObjectKind::CloneModifier { .. } => "Clone modifier",
            ObjectKind::Instance { .. } => "Instance",
            ObjectKind::Hair { .. } => "Hair",
            ObjectKind::Sim { .. } => "Simulation",
            ObjectKind::Light { light } => light.kind.title(),
            ObjectKind::Camera { .. } => "Camera",
            ObjectKind::Spline { .. } => "Spline",
            ObjectKind::SplineGenerator { .. } => "Spline generator",
            ObjectKind::Volume { .. } => "Volume",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub parent: Option<ObjectId>,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    pub material: Material,
    pub kind: ObjectKind,
    /// Protected: edits to it are refused until it is unlocked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Shown for reference: drawn, never picked in the viewport.
    #[serde(default, skip_serializing_if = "is_false")]
    pub template: bool,
    /// Behaviours: display, render, protection, look-at ([`organize::Tag`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Tag>,
    /// The display layer the object is on ([`organize::DisplayLayer`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<u32>,
    /// Named values the object carries ([`organize::UserValue`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub user: std::collections::BTreeMap<String, UserValue>,
    /// The point, in the object's own space, that it turns and scales around, and that
    /// `transform.translation` places in the parent's space.
    #[serde(default, skip_serializing_if = "pivot_is_origin")]
    pub pivot: Vec3,
    /// The colour the viewport draws the object in instead of its material's (renders keep the
    /// material); `None` draws the material colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_color: Option<[f32; 3]>,
    /// The file this object's contents come from: set on the group of a file reference
    /// ([`links`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Box<links::FileLink>>,
    /// Materials painted on the surface: slot `k` (1 and up) of a face is entry `k - 1`; slot 0
    /// is `material` ([`SurfaceMaterial`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surface_materials: Vec<SurfaceMaterial>,
    /// What the object does as a part of a boolean generator it is inside: adds, cuts away or
    /// keeps the overlap. `None`: the generator's own operation (see
    /// [`generator::boolean_parts`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bool_role: Option<modelcraft_ops::boolean::BoolOp>,
    /// Where the object's node sits in Scene Nodes, in canvas units (layout only; `None` lets the
    /// editor place it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_pos: Option<[f32; 2]>,
    /// Bumped on every change; the evaluator's cache key. Not saved.
    #[serde(skip)]
    pub rev: u64,
}

impl Object {
    /// The object's matrix in its parent's space: its transform about its pivot.
    pub fn local_matrix(&self) -> Mat4 {
        let m = self.transform.matrix();
        if self.pivot == Vec3::ZERO { m } else { m * Mat4::from_translation(-self.pivot) }
    }
    /// Move the pivot to `pivot` (own space). With `keep_in_place` the translation changes to
    /// match, so the object and its children stay where they are: `T R S (x - old)` must equal
    /// `T' R S (x - new)`, so `T' = T + R S (new - old)`. Returns false (and changes nothing)
    /// when that would leave the finite range.
    pub fn set_pivot(&mut self, pivot: Vec3, keep_in_place: bool) -> bool {
        if !pivot.is_finite() {
            return false;
        }
        if keep_in_place {
            let t = self.transform.translation + self.transform.rotation * (self.transform.scale * (pivot - self.pivot));
            if !t.is_finite() {
                return false;
            }
            self.transform.translation = t;
        }
        self.pivot = pivot;
        true
    }
    /// The transform with the pivot folded in: placing the object by this alone, with no pivot,
    /// gives the same matrix as [`Object::local_matrix`] (for file formats that have no pivot).
    pub fn effective_transform(&self) -> Transform {
        let mut t = self.transform;
        t.translation -= t.rotation * (t.scale * self.pivot);
        t
    }
    pub fn steps(&self) -> &[Step] {
        match &self.kind {
            ObjectKind::Mesh { steps, .. } => steps,
            _ => &[],
        }
    }
    pub fn heap_bytes(&self) -> usize {
        let src = match &self.kind {
            ObjectKind::Mesh { source: Source::Mesh { mesh }, .. } => mesh.heap_bytes(),
            ObjectKind::Skin { skin } => skin.heap_bytes(),
            ObjectKind::Hair { hair } => hair.heap_bytes(),
            ObjectKind::Sim { sim } => sim.heap_bytes(),
            ObjectKind::Spline { source, .. } => source.heap_bytes(),
            ObjectKind::PointDeformer { deformer } => deformer.heap_bytes(),
            ObjectKind::Volume { volume } => volume.heap_bytes(),
            ObjectKind::Deformer { deformer, weights, .. } => {
                weights.as_ref().map_or(0, |w| w.len() * 4) + if let Deformer::Wrap { bind: Some(b), .. } = deformer { b.heap_bytes() } else { 0 }
            }
            _ => 0,
        };
        256 + self.name.len()
            + self.tags.len() * 48
            + self.user.iter().map(|(k, v)| 48 + k.len() + if let UserValue::Text(t) = v { t.len() } else { 0 }).sum::<usize>()
            + src
            + self.steps().iter().map(|s| s.op.heap_bytes() + 32).sum::<usize>()
    }
}

enum Slot {
    At(usize),
    Absent,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SceneError {
    #[error("no object {0:?}")]
    NoObject(ObjectId),
    #[error("{0}")]
    Invalid(String),
}

/// The scene: objects in tree order (siblings keep their relative order).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    objects: Vec<Object>,
    #[serde(default)]
    next_id: u64,
    /// Curves, the current frame and the time settings ([`anim`]).
    #[serde(default, skip_serializing_if = "Animation::is_default")]
    pub anim: Animation,
    /// Constraints, IK, driven keys and expressions ([`constraint`]).
    /// Where each object sits in `objects` ([`Scene::get`]).
    #[serde(skip)]
    index: Box<Index>,
    /// Boxed: a scene is moved around by value (history entries, snapshots).
    #[serde(default, skip_serializing_if = "no_constraints")]
    pub constraints: Box<constraint::Constraints>,
    /// Named selections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<SelectionSet>,
    /// Attributes of several objects keyed together ([`character`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub character_sets: Vec<character::CharacterSet>,
    /// The camera sequencer's shots ([`shots`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<shots::Shot>,
    /// Display and render layers ([`organize::DisplayLayer`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<DisplayLayer>,
    /// Saved attribute sets ([`organize::AttributePreset`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<AttributePreset>,
    /// The pose library ([`pose`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub poses: Vec<pose::Pose>,
    /// Scene variants: overrides over the main scene ([`variants`]).
    #[serde(default, skip_serializing_if = "variants::Variants::is_empty")]
    pub variants: variants::Variants,
    /// The attribute graph: drivers, math, remap and driven attributes ([`attr_graph`]).
    #[serde(default, skip_serializing_if = "attr_graph::AttrGraph::is_empty")]
    pub attr_graph: attr_graph::AttrGraph,
    /// What renders of the project use: the camera object, and (with the render settings) the rest
    /// ([`stage::RenderConfig`]).
    #[serde(default, skip_serializing_if = "stage::RenderConfig::is_default")]
    pub render: stage::RenderConfig,
    /// Saved viewport cameras ([`views`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<views::SavedView>,
    /// Imported sculpt stamp pictures; strokes name them by id. Shared, so copying the scene for
    /// history does not copy the pictures.
    #[serde(default, skip_serializing_if = "stamps_empty")]
    pub stamps: std::sync::Arc<Vec<modelcraft_sculpt::StampPicture>>,
    /// Layers painted on objects' material channels ([`texture_paint`]); their texels are
    /// project blobs, not JSON.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_paint: Vec<texture_paint::PaintedObject>,
    /// Pictures to project onto texture paint ([`modelcraft_ops::texpaint::project`]); projections
    /// name them by id. Shared, so copying the scene for history does not copy the pixels; a
    /// project file keeps the pixels as PNG blobs.
    #[serde(default, skip_serializing_if = "paint_images_empty")]
    pub paint_images: std::sync::Arc<Vec<modelcraft_ops::texpaint::project::PaintImage>>,
}

fn paint_images_empty(s: &std::sync::Arc<Vec<modelcraft_ops::texpaint::project::PaintImage>>) -> bool {
    s.is_empty()
}

fn stamps_empty(s: &std::sync::Arc<Vec<modelcraft_sculpt::StampPicture>>) -> bool {
    s.is_empty()
}

#[allow(clippy::borrowed_box)]
fn no_constraints(c: &Box<constraint::Constraints>) -> bool {
    c.is_empty()
}

/// A named list of objects, to select them together again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelectionSet {
    pub name: String,
    pub ids: Vec<ObjectId>,
}

/// Most selection sets in a scene.
pub const MAX_SETS: usize = 1000;

fn is_false(v: &bool) -> bool {
    !*v
}

fn pivot_is_origin(v: &Vec3) -> bool {
    *v == Vec3::ZERO
}

/// Object id → position in the object list, so finding an object does not walk the list. It is
/// kept in step by everything that adds, removes or reorders objects; a scene straight from a
/// file has none until it is repaired, and lookups then walk the list as before. It is not part
/// of what a scene *is*: two scenes with the same objects are equal whatever their indexes hold.
#[derive(Clone, Debug, Default)]
struct Index(std::collections::HashMap<ObjectId, u32>);

impl PartialEq for Index {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Revisions come from one process-wide counter, so a scene restored from a snapshot (undo, a
/// drag preview) can never reuse a revision that a cache has already seen.
fn next_rev() -> u64 {
    static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Scene {
    pub fn new() -> Self {
        Scene::default()
    }

    /// Check and repair a scene read from a file: unique ids, existing parents, no cycles,
    /// finite transforms, bounded depth and size.
    pub fn repaired(mut self) -> Result<Scene, SceneError> {
        if self.objects.len() > MAX_OBJECTS {
            return Err(SceneError::Invalid(format!("{} objects", self.objects.len())));
        }
        let mut seen = std::collections::HashSet::new();
        self.objects.retain(|o| seen.insert(o.id));
        self.reindex();
        let ids: std::collections::HashSet<ObjectId> = self.objects.iter().map(|o| o.id).collect();
        for o in &mut self.objects {
            if o.parent.is_some_and(|p| !ids.contains(&p) || p == o.id) {
                o.parent = None;
            }
            o.transform = o.transform.sanitized();
        }
        // Break cycles and over-deep chains.
        for i in 0..self.objects.len() {
            let Some(id) = self.objects.get(i).map(|o| o.id) else { continue };
            if self.depth(id).is_none()
                && let Some(o) = self.objects.get_mut(i)
            {
                o.parent = None;
            }
        }
        let max = self.objects.iter().map(|o| o.id.0).max().unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        for o in &mut self.objects {
            for s in o.steps() {
                self.next_id = self.next_id.max(s.id + 1);
            }
        }
        for o in &mut self.objects {
            o.rev = next_rev();
        }
        self.reindex();
        self.anim.repair(|id| ids.contains(&id));
        self.constraints.repair(|id| ids.contains(&id));
        self.attr_graph.repair(|id| ids.contains(&id));
        rig::repair(&mut self);
        hair::repair(&mut self);
        sim::repair(&mut self);
        point_deform::repair(&mut self);
        volume::repair(&mut self);
        for o in &mut self.objects {
            if let Some(c) = &mut o.display_color {
                *c = c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 });
            }
        }
        self.stamps = std::sync::Arc::new(modelcraft_sculpt::alpha::repaired(&self.stamps));
        self.sets.truncate(MAX_SETS);
        for s in &mut self.sets {
            s.ids.retain(|i| ids.contains(i));
            s.name = s.name.chars().take(256).collect();
        }
        character::repair_all(&mut self.character_sets, |id| ids.contains(&id));
        let cameras: std::collections::HashSet<ObjectId> = self.objects.iter().filter(|o| matches!(o.kind, ObjectKind::Camera { .. })).map(|o| o.id).collect();
        shots::repair(&mut self.shots, |id| cameras.contains(&id));
        self.repair_organization();
        pose::repair_poses(&mut self.poses);
        variants::repair(&mut self);
        views::repair(&mut self.views);
        texture_paint::repair(&mut self);
        Ok(self)
    }

    pub fn objects(&self) -> &[Object] {
        &self.objects
    }
    /// Mutable objects without a revision bump, for repairs that change nothing a cache holds.
    pub(crate) fn objects_mut_unbumped(&mut self) -> impl Iterator<Item = &mut Object> {
        self.objects.iter_mut()
    }
    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        match self.slot(id) {
            Slot::At(i) => self.objects.get(i),
            Slot::Absent => None,
            Slot::Unknown => self.objects.iter().find(|o| o.id == id),
        }
    }

    /// Where the index says `id` is. `Unknown` when the index is not in step with the list
    /// (a scene not repaired yet) or points at another object: the caller then walks the list.
    fn slot(&self, id: ObjectId) -> Slot {
        if self.index.0.len() != self.objects.len() {
            return Slot::Unknown;
        }
        match self.index.0.get(&id) {
            None => Slot::Absent,
            Some(i) if self.objects.get(*i as usize).is_some_and(|o| o.id == id) => Slot::At(*i as usize),
            Some(_) => Slot::Unknown,
        }
    }

    /// Rebuild the index after the list was reordered or objects were removed.
    fn reindex(&mut self) {
        self.index.0.clear();
        self.index.0.extend(self.objects.iter().enumerate().map(|(i, o)| (o.id, i as u32)));
    }
    pub fn len(&self) -> usize {
        self.objects.len()
    }
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
    /// The id [`Scene::fresh_id`] would hand out next.
    pub fn fresh_id_peek(&self) -> u64 {
        self.next_id.max(1)
    }
    pub fn fresh_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Put the object's node in Scene Nodes. Layout only: the object's revision stays, so no
    /// cached mesh is made again.
    pub fn set_node_pos(&mut self, id: ObjectId, pos: Option<[f32; 2]>) -> Result<(), SceneError> {
        let o = self.object_mut(id).ok_or(SceneError::NoObject(id))?;
        o.node_pos = pos;
        Ok(())
    }

    /// Mutable access; bumps the object's revision (and so invalidates its cached meshes).
    pub fn edit(&mut self, id: ObjectId) -> Result<&mut Object, SceneError> {
        let rev = next_rev();
        let o = self.object_mut(id).ok_or(SceneError::NoObject(id))?;
        o.rev = rev;
        Ok(o)
    }

    /// Add an object (as the last child of `parent`); returns its id.
    pub fn add(&mut self, name: impl Into<String>, kind: ObjectKind, parent: Option<ObjectId>) -> Result<ObjectId, SceneError> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(SceneError::Invalid("too many objects".into()));
        }
        if let Some(p) = parent {
            self.depth(p).filter(|d| *d + 1 < MAX_DEPTH).ok_or(SceneError::NoObject(p))?;
        }
        let id = ObjectId(self.fresh_id());
        self.objects.push(Object {
            id,
            name: name.into(),
            parent,
            transform: Transform::default(),
            visible: true,
            material: Material::default(),
            kind,
            locked: false,
            template: false,
            tags: Vec::new(),
            layer: None,
            user: Default::default(),
            pivot: Vec3::ZERO,
            display_color: None,
            link: None,
            surface_materials: Vec::new(),
            bool_role: None,
            node_pos: None,
            rev: next_rev(),
        });
        // Adding at the end keeps a complete index complete.
        if self.index.0.len() + 1 == self.objects.len() {
            self.index.0.insert(id, (self.objects.len() - 1) as u32);
        } else {
            self.reindex();
        }
        Ok(id)
    }

    /// Put back an object removed earlier (undo), at its old index.
    pub fn insert_at(&mut self, index: usize, mut object: Object) {
        object.rev = next_rev();
        self.next_id = self.next_id.max(object.id.0 + 1);
        let i = index.min(self.objects.len());
        self.objects.insert(i, object);
        self.reindex();
    }

    pub fn index_of(&self, id: ObjectId) -> Option<usize> {
        match self.slot(id) {
            Slot::At(i) => Some(i),
            Slot::Absent => None,
            Slot::Unknown => self.objects.iter().position(|o| o.id == id),
        }
    }

    /// An object for changing in place, without bumping its revision (the caller does).
    pub(crate) fn object_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        match self.slot(id) {
            Slot::At(i) => self.objects.get_mut(i),
            Slot::Absent => None,
            Slot::Unknown => self.objects.iter_mut().find(|o| o.id == id),
        }
    }

    /// Remove an object and its whole subtree; returns them with their indices (for undo).
    pub fn remove(&mut self, id: ObjectId) -> Vec<(usize, Object)> {
        let doomed: std::collections::HashSet<ObjectId> = self.subtree(id).into_iter().collect();
        let mut out = Vec::new();
        let mut i = 0;
        let mut orig = 0;
        while i < self.objects.len() {
            if self.objects.get(i).is_some_and(|o| doomed.contains(&o.id)) {
                out.push((orig, self.objects.remove(i)));
            } else {
                i += 1;
            }
            orig += 1;
        }
        self.reindex();
        self.bump_ancestors_of_removed(&out);
        for (_, o) in &out {
            self.anim.remove_object(o.id);
            self.constraints.remove_object(o.id);
            self.attr_graph.remove_object(o.id);
        }
        for s in &mut self.sets {
            s.ids.retain(|i| !doomed.contains(i));
        }
        for s in &mut self.character_sets {
            s.members.retain(|m| !doomed.contains(&m.object));
        }
        self.shots.retain(|s| !doomed.contains(&s.camera));
        self.prune_organization();
        out
    }

    fn bump_ancestors_of_removed(&mut self, removed: &[(usize, Object)]) {
        for (_, o) in removed {
            if let Some(p) = o.parent {
                let _ = self.edit(p);
            }
        }
    }

    /// `id` and all its descendants, parents first.
    pub fn subtree(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        if self.get(id).is_none() {
            return out;
        }
        let mut stack = vec![(id, 0usize)];
        while let Some((c, d)) = stack.pop() {
            out.push(c);
            if d < MAX_DEPTH {
                for k in self.children(c).iter().rev() {
                    stack.push((*k, d + 1));
                }
            }
        }
        out
    }

    pub fn children(&self, id: ObjectId) -> Vec<ObjectId> {
        self.objects.iter().filter(|o| o.parent == Some(id)).map(|o| o.id).collect()
    }
    pub fn roots(&self) -> Vec<ObjectId> {
        self.objects.iter().filter(|o| o.parent.is_none()).map(|o| o.id).collect()
    }

    /// Depth of an object (0 for a root); `None` when missing, cyclic or deeper than [`MAX_DEPTH`].
    pub fn depth(&self, id: ObjectId) -> Option<usize> {
        let mut c = self.get(id)?;
        for d in 0..MAX_DEPTH {
            match c.parent {
                None => return Some(d),
                Some(p) => c = self.get(p)?,
            }
        }
        None
    }

    /// Objects in display order (depth-first), with their depth.
    pub fn tree_order(&self) -> Vec<(ObjectId, usize)> {
        let mut out = Vec::with_capacity(self.objects.len());
        let mut stack: Vec<(ObjectId, usize)> = self.roots().into_iter().rev().map(|r| (r, 0)).collect();
        while let Some((id, d)) = stack.pop() {
            out.push((id, d));
            if d < MAX_DEPTH {
                for c in self.children(id).into_iter().rev() {
                    stack.push((c, d + 1));
                }
            }
        }
        out
    }

    /// Move an object under a new parent (`None`: to the top level). Refuses cycles.
    pub fn reparent(&mut self, id: ObjectId, parent: Option<ObjectId>) -> Result<(), SceneError> {
        if let Some(p) = parent {
            if self.subtree(id).contains(&p) {
                return Err(SceneError::Invalid("an object cannot go inside itself".into()));
            }
            let pd = self.depth(p).ok_or(SceneError::NoObject(p))?;
            let height = self.subtree(id).iter().filter_map(|c| self.depth(*c)).max().unwrap_or(0).saturating_sub(self.depth(id).unwrap_or(0));
            if pd + 1 + height >= MAX_DEPTH {
                return Err(SceneError::Invalid("too deep".into()));
            }
        }
        let old = self.get(id).ok_or(SceneError::NoObject(id))?.parent;
        if let Some(o) = old {
            let _ = self.edit(o);
        }
        if let Some(p) = parent {
            let _ = self.edit(p);
        }
        self.edit(id)?.parent = parent;
        // Keep the moved object after its new siblings.
        if let Some(i) = self.index_of(id) {
            let o = self.objects.remove(i);
            self.objects.push(o);
            self.reindex();
        }
        Ok(())
    }

    /// Move an object under a new parent (`None`: the top level) at `index` among its new
    /// siblings, counted without the object itself; an index past the last sibling puts it last.
    /// Refuses cycles as [`Scene::reparent`] does.
    pub fn place_in_tree(&mut self, id: ObjectId, parent: Option<ObjectId>, index: usize) -> Result<(), SceneError> {
        self.reparent(id, parent)?;
        // `reparent` left the object last; put it before the sibling now at `index`.
        let siblings: Vec<ObjectId> = self.objects.iter().filter(|o| o.parent == parent && o.id != id).map(|o| o.id).collect();
        let Some(before) = siblings.get(index).copied() else { return Ok(()) };
        let (Some(from), Some(to)) = (self.index_of(id), self.index_of(before)) else { return Ok(()) };
        let o = self.objects.remove(from);
        let to = if from < to { to - 1 } else { to };
        self.objects.insert(to.min(self.objects.len()), o);
        self.reindex();
        Ok(())
    }

    /// Object → world matrix.
    pub fn world_matrix(&self, id: ObjectId) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        let mut c = self.get(id);
        for _ in 0..MAX_DEPTH {
            let Some(o) = c else { break };
            m = o.local_matrix() * m;
            c = o.parent.and_then(|p| self.get(p));
        }
        m
    }

    /// True if the object is the input of its parent generator (a smooth cage, array, symmetry
    /// or clone generator) and so is shown through it, not directly. The input of a generator is
    /// its first child that makes geometry; other children are ordinary objects and draw as they are.
    pub fn is_cage_input(&self, id: ObjectId) -> bool {
        let Some(parent) = self.get(id).and_then(|o| o.parent) else { return false };
        match self.get(parent).map(|p| &p.kind) {
            Some(ObjectKind::SmoothCage { .. }) => true,
            Some(ObjectKind::Array { .. } | ObjectKind::Symmetry { .. } | ObjectKind::Cloner { .. }) => self.generator_input(parent) == Some(id),
            Some(ObjectKind::Generator { generator }) => self.generator_inputs(parent, generator).contains(&id),
            Some(ObjectKind::Sim { .. } | ObjectKind::Hair { .. }) => self.is_instancer(parent) && self.generator_input(parent) == Some(id),
            _ => false,
        }
    }

    /// The boolean generator `id` is a part of (an input of), if any.
    pub fn boolean_of(&self, id: ObjectId) -> Option<ObjectId> {
        let parent = self.get(id)?.parent?;
        match &self.get(parent)?.kind {
            ObjectKind::Generator { generator: g @ generator::Generator::Boolean { .. } } => self.generator_inputs(parent, g).contains(&id).then_some(parent),
            _ => None,
        }
    }

    /// The input a generator shows: its first child that makes geometry (a mesh or another
    /// generator).
    pub fn generator_input(&self, id: ObjectId) -> Option<ObjectId> {
        self.children(id).into_iter().find(|c| self.get(*c).is_some_and(|o| o.kind.makes_geometry()))
    }

    /// The inputs of a [`generator::Generator`]: every child that makes geometry for a generator
    /// that joins them, the first one for the others.
    /// Whether a final render evaluates differently from the viewport (a smooth cage with its
    /// own render levels).
    pub fn has_render_levels(&self) -> bool {
        self.objects.iter().any(|o| matches!(o.kind, ObjectKind::SmoothCage { levels, render_levels: Some(r) } if r != levels))
    }

    pub fn generator_inputs(&self, id: ObjectId, generator: &generator::Generator) -> Vec<ObjectId> {
        let all = self.children(id).into_iter().filter(|c| self.get(*c).is_some_and(|o| o.kind.makes_geometry()));
        // A fracture seeded by points reads its second object's points as well.
        let n = if generator.takes_many() {
            MAX_GENERATOR_INPUTS
        } else if matches!(generator, generator::Generator::Fracture { from_points: true, .. }) {
            2
        } else {
            1
        };
        all.take(n).collect()
    }

    pub fn visible(&self, id: ObjectId) -> bool {
        let mut c = self.get(id);
        for _ in 0..MAX_DEPTH {
            let Some(o) = c else { return true };
            if !o.visible || o.layer.and_then(|l| self.layer(l)).is_some_and(|l| !l.visible) {
                return false;
            }
            c = o.parent.and_then(|p| self.get(p));
        }
        true
    }

    /// The visible clone modifiers inside the clone generator `id`, in order.
    pub fn clone_modifiers(&self, id: ObjectId) -> Vec<ObjectId> {
        self.children(id).into_iter().filter(|c| self.get(*c).is_some_and(|o| o.visible && matches!(o.kind, ObjectKind::CloneModifier { .. }))).collect()
    }

    /// The falloff fields inside `id` (a deformer), each with the matrix taking the deformer's
    /// frame into its own. Hidden fields are off.
    pub fn field_stack(&self, id: ObjectId) -> FieldStack {
        self.field_stack_from(id, Mat4::IDENTITY)
    }

    /// The falloff fields inside `id`, each frame taking points through `into` (a matrix into
    /// `id`'s own space, such as a clone modifier's inverse transform) first. A timed field is read
    /// where its animation had it at each moment it asks for.
    pub fn field_stack_from(&self, id: ObjectId, into: Mat4) -> FieldStack {
        let mut stack = FieldStack::new();
        for c in self.children(id) {
            let Some(o) = self.get(c) else { continue };
            if let (true, ObjectKind::Field { field }) = (o.visible, &o.kind) {
                if field.time.is_now() {
                    stack.push(o.transform.matrix().inverse() * into, field.clone());
                } else {
                    // A timed field is read where its animation put it at each moment.
                    let fps = if self.anim.time.fps.is_finite() && self.anim.time.fps > 0.0 { self.anim.time.fps } else { 24.0 };
                    let (moments, reduce) = field.time.moments(self.anim.frame / fps);
                    let frames: Vec<Mat4> = moments.iter().map(|t| self.transform_at(c, t * fps).unwrap_or(o.transform).matrix().inverse() * into).collect();
                    stack.push_timed(&frames, reduce, field.clone());
                }
            }
        }
        stack
    }

    /// Combined revision of an object and everything its output depends on (children for
    /// generators, deformer children for meshes).
    pub fn deep_rev(&self, id: ObjectId) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for c in self.subtree(id) {
            let r = self.get(c).map_or(0, |o| o.rev ^ o.id.0.rotate_left(32));
            h = (h ^ r).wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    /// Bake the build history (and source) of a mesh object into a stored mesh.
    pub fn collapse(&mut self, id: ObjectId, eval: &mut Evaluator) -> Result<(), SceneError> {
        let mesh = eval.steps_output(self, id, usize::MAX).mesh;
        match &mut self.edit(id)?.kind {
            ObjectKind::Mesh { source, steps } => {
                *source = Source::Mesh { mesh };
                steps.clear();
                Ok(())
            }
            _ => Err(SceneError::Invalid("only mesh objects have a history".into())),
        }
    }

    /// Unique display name based on `base` ("Cube", "Cube.1", …).
    pub fn unique_name(&self, base: &str) -> String {
        if !self.objects.iter().any(|o| o.name == base) {
            return base.to_string();
        }
        (1..).map(|i| format!("{base}.{i}")).find(|n| !self.objects.iter().any(|o| &o.name == n)).unwrap_or_else(|| base.to_string())
    }

    pub fn heap_bytes(&self) -> usize {
        self.objects.iter().map(Object::heap_bytes).sum()
    }
}

#[cfg(test)]
mod modeling_tests;
#[cfg(test)]
mod spline_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod uv_tests;
