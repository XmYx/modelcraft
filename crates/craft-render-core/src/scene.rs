//! The scene a render reads: triangles in world space, materials, lights and a camera.

use std::sync::Arc;

use craft_render_bvh::motion::{MAX_KEYED_TRIANGLES, MAX_KEYS, MotionBvh, key_at};
use craft_render_bvh::{Aabb, Hit, Ray, TriangleBvh};
use craft_texture::Image;
use craft_texture::mip::{MipChain, MipLimits};
use glam::{Mat3A, Mat4, Vec2, Vec3, Vec3A};

use crate::camera::Camera;
use crate::hair::{CurveSet, FibreHit, HairParams, SharedCurves, leave_fibre};
pub use crate::light::{EmissiveTri, EnvMap, Light, LightSample, LightSampling, LightTag, Lights, MAX_LIGHT_GROUPS, MAX_LINKED_LIGHTS, NO_GROUP, NO_LINK};
use crate::material::{MapFilter, MapPoint, MapProjection, Material};
use crate::math::Frame;
use crate::medium::{MAX_MEDIA, Medium, MediumError, Volume};
use crate::shapes::MeshData;

/// Most triangles a scene may hold.
pub const MAX_TRIANGLES: usize = 100_000_000;
/// Most materials and analytic lights a scene may hold.
pub const MAX_MATERIALS: usize = 1 << 20;
pub const MAX_LIGHTS: usize = 1 << 20;
/// Most textures a scene may hold.
pub const MAX_TEXTURES: usize = 4096;
/// Most curve sets (hair objects) a scene may hold.
pub const MAX_CURVE_SETS: usize = 256;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SceneError {
    #[error("the scene has more than {MAX_TRIANGLES} triangles")]
    TooManyTriangles,
    #[error("the scene has more than {MAX_MATERIALS} materials")]
    TooManyMaterials,
    #[error("the scene has more than {MAX_LIGHTS} lights")]
    TooManyLights,
    #[error("the scene has more than {MAX_TEXTURES} textures")]
    TooManyTextures,
    #[error("a mesh refers to vertex {0}, which it does not have")]
    BadIndex(u32),
    #[error("the scene has more than {MAX_CURVE_SETS} curve sets or {} curve segments", craft_render_bvh::curves::MAX_SEGMENTS)]
    TooManyCurves,
    #[error("the scene has more than {MAX_MEDIA} media")]
    TooManyMedia,
    #[error(transparent)]
    Medium(#[from] MediumError),
    #[error("the image size {0}×{1} is outside 1..={max}", max = crate::render::MAX_IMAGE_SIDE)]
    BadImageSize(u32, u32),
}

/// Which rays see an object (Scene::object_visibility).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectVisibility {
    /// Camera rays (the path before its first scattering, cut-out passes included) see it.
    pub camera: bool,
    /// Rays after the first bounce (reflection, refraction, diffuse bounces) see it.
    pub secondary: bool,
    /// It blocks shadow rays.
    pub shadows: bool,
    /// Holdout: a camera ray whose first hit is this object returns no radiance and leaves the
    /// pixel transparent for that sample; other rays treat it as usual.
    pub matte: bool,
}

impl Default for ObjectVisibility {
    fn default() -> Self {
        ObjectVisibility { camera: true, secondary: true, shadows: true, matte: false }
    }
}

/// What the integrator needs at a hit.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub p: Vec3A,
    /// Geometric normal on the viewer's side.
    pub ng: Vec3A,
    /// Shading frame (its normal is on the viewer's side).
    pub frame: Frame,
    pub uv: Vec2,
    /// Texture-coordinate units per world unit across the triangle (the square root of the
    /// ratio of its areas in texture and in world space); 0 without texture coordinates.
    pub uv_density: f32,
    pub material: u32,
    /// Whether the viewer sees the front (counter-clockwise) face.
    pub front: bool,
}

/// A scene ready to render. Build one with [`SceneBuilder`].
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub accel: TriangleBvh,
    /// World-space corners of every triangle.
    pub positions: Vec<[Vec3; 3]>,
    pub normals: Vec<[Vec3; 3]>,
    pub uvs: Vec<[Vec2; 3]>,
    pub tri_material: Vec<u32>,
    /// The object (in the order meshes were added) each triangle belongs to.
    pub tri_object: Vec<u32>,
    pub materials: Vec<Material>,
    /// Images the materials refer to (linear values).
    pub textures: Vec<Image>,
    /// The box-filtered mip chain of each texture a mipmapped map reads (by index into
    /// `textures`; level 0 shares the image's pixels, so a chain adds at most a third of them).
    /// Made by [`SceneBuilder::build`]; a texture without one is read at full size.
    pub texture_mips: Vec<Option<MipChain>>,
    /// Whether any material has cut-outs, so shadow rays must look at opacity.
    pub has_cutouts: bool,
    pub lights: Lights,
    pub camera: Camera,
    pub bounds: Aabb,
    /// Hair and fibres: round-cone curves with their own scattering model ([`crate::hair`]).
    pub curves: Vec<SharedCurves>,
    /// Smoke, fog and fire: boxes of participating media ([`crate::medium`]).
    pub media: Vec<Volume>,
    /// Object motion for the motion image: per object (by `tri_object`), the matrix that takes a
    /// point of the object now to where it was in the previous frame. Objects past its end, or
    /// with the identity, did not move.
    pub object_motion: Vec<glam::Mat4>,
    /// Triangles that move while the shutter is open (motion blur), or `None` when nothing does.
    /// Their entries in `positions` and `normals` hold them at the middle of the shutter, which
    /// light sampling and texture axes use; the main tree leaves them out.
    pub motion: Option<Arc<MotionGeometry>>,
    /// The camera when the shutter opens and when it closes, when it moves in between (rays are
    /// then sent from where it is at their moment). `camera` stays the middle one.
    pub shutter_cameras: Option<[Camera; 2]>,
    /// Which rays see each object (by `tri_object`); objects past its end use the default
    /// (seen by every ray, not a holdout).
    pub object_visibility: Vec<ObjectVisibility>,
    /// The ID each object writes to the object-ID image (by `tri_object`); objects past its end
    /// write their index plus one. 0 means nothing was hit.
    pub object_ids: Vec<u32>,
    /// Whether some object does not block shadow rays (set by [`SceneBuilder::build`]), so shadow
    /// rays must look at what they hit.
    pub has_shadow_skips: bool,
    /// The lights and object centres as the cel-shading style sees them, worked out on first use
    /// ([`crate::toon::cache`]).
    pub(crate) toon_cache: std::sync::OnceLock<crate::toon::ToonCache>,
    /// Light linking and light groups.
    pub links: LightLinks,
}

/// Which objects each linked light reaches, and the names of the light groups.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightLinks {
    /// The light groups in order of their index ([`LightTag::group`]); the film accumulates one
    /// image per group.
    pub group_names: Vec<String>,
    /// Per object (by `tri_object`): the bits of the linked lights that do not reach it. Objects
    /// past its end are reached by every light.
    pub object_mask: Vec<u32>,
}

/// Which objects a light reaches, by the objects' indices as [`SceneBuilder::add_mesh`] numbers
/// them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LightLink {
    /// Every object (no link).
    #[default]
    All,
    /// Only these objects.
    Include(Vec<u32>),
    /// Every object but these.
    Exclude(Vec<u32>),
}

/// A light's link or group that went over a cap and was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkCap {
    /// More than [`MAX_LIGHT_GROUPS`] groups: the light is in none.
    TooManyGroups,
    /// More than [`MAX_LINKED_LIGHTS`] linked lights: the light reaches every object.
    TooManyLinkedLights,
}

/// Geometry that moves while the shutter is open (see [`craft_render_bvh::motion`]). Times are
/// fractions of the shutter interval, 0 when it opens and 1 when it closes.
#[derive(Clone, Debug, Default)]
pub struct MotionGeometry {
    /// The moving triangles' paths; its build input is numbered by moving index.
    pub bvh: MotionBvh,
    /// Moving index → the scene's triangle.
    pub tris: Vec<u32>,
    /// The scene's triangle → moving index (`u32::MAX`: it does not move).
    pub moving: Vec<u32>,
    /// Moving index → leaf slot of the tree (where its keyed corners are).
    pub slots: Vec<u32>,
    /// Corner normals per moving index and key (`m * keys + k`).
    pub normals: Vec<[Vec3; 3]>,
}

impl MotionGeometry {
    /// The moving index of scene triangle `tri`, if it moves.
    #[inline]
    pub fn moving_index(&self, tri: u32) -> Option<usize> {
        self.moving.get(tri as usize).copied().filter(|m| *m != u32::MAX).map(|m| m as usize)
    }

    /// Corners and corner normals of moving triangle `m` at `time`.
    #[inline]
    pub fn at(&self, m: usize, time: f32) -> Option<([Vec3A; 3], [Vec3A; 3])> {
        let slot = *self.slots.get(m)? as usize;
        let corners = self.bvh.corners_at(slot, time)?;
        let keys = self.bvh.keys;
        let (k, f) = key_at(time, keys);
        let (a, b) = (self.normals.get(m * keys + k)?, self.normals.get(m * keys + k + 1)?);
        let n = [0, 1, 2].map(|c| Vec3A::from(a[c]).lerp(Vec3A::from(b[c]), f));
        Some((corners, n))
    }
}

/// One moment of a moving mesh ([`SceneBuilder::add_moving_mesh`]): where it is placed and, for
/// a mesh that deforms, its own vertex positions and corner normals there. `mesh` must have the
/// same triangles as the moving mesh (the same `indices` and as many positions); otherwise that
/// moment uses the moving mesh's own shape.
#[derive(Clone, Copy, Debug)]
pub struct MeshKey<'a> {
    pub transform: Mat4,
    pub mesh: Option<&'a MeshData>,
}

/// A moving object waiting for [`SceneBuilder::build`]: its first triangle, its key count and its
/// corners and normals per triangle and key.
#[derive(Clone, Debug)]
struct PendingMotion {
    first: usize,
    keys: usize,
    corners: Vec<[Vec3; 3]>,
    normals: Vec<[Vec3; 3]>,
}

impl Scene {
    /// Whether a light with `tag` reaches a surface of object `receiver` (`None`: a point that
    /// belongs to no object, such as a fibre, a point in a medium or the camera, which every
    /// light reaches).
    #[inline]
    pub fn reaches(&self, tag: LightTag, receiver: Option<u32>) -> bool {
        match receiver {
            Some(o) if tag.link != NO_LINK => tag.reaches_mask(self.links.object_mask.get(o as usize).copied().unwrap_or(0)),
            _ => true,
        }
    }

    /// The object a triangle belongs to.
    #[inline]
    pub fn object_of(&self, tri: u32) -> Option<u32> {
        self.tri_object.get(tri as usize).copied()
    }

    /// How many light groups the scene has.
    pub fn light_group_count(&self) -> usize {
        self.links.group_names.len().min(MAX_LIGHT_GROUPS)
    }

    pub fn triangle_count(&self) -> usize {
        self.positions.len()
    }

    /// Which rays see object `object`.
    #[inline]
    pub fn visibility_of(&self, object: u32) -> ObjectVisibility {
        self.object_visibility.get(object as usize).copied().unwrap_or_default()
    }

    /// The object-ID image's value for object `object`.
    #[inline]
    pub fn id_of(&self, object: u32) -> u32 {
        self.object_ids.get(object as usize).copied().unwrap_or(object.saturating_add(1))
    }

    /// Which rays see the object triangle `prim` belongs to.
    #[inline]
    pub fn visibility_of_triangle(&self, prim: u32) -> ObjectVisibility {
        if self.object_visibility.is_empty() {
            return ObjectVisibility::default();
        }
        self.tri_object.get(prim as usize).map_or_else(ObjectVisibility::default, |o| self.visibility_of(*o))
    }

    /// Answer ray queries (and, on the GPU, trace) with the compressed 8-wide form of the
    /// hierarchy. `false`, and nothing changes, when the tree does not fit that form.
    pub fn enable_wide_bvh(&mut self) -> bool {
        self.accel.enable_wide()
    }

    /// Curve segments over all curve sets.
    pub fn curve_segment_count(&self) -> usize {
        self.curves.iter().map(|c| c.bvh.segment_count()).sum()
    }

    /// The nearest fibre the ray hits closer than `tmax`: the curve set it belongs to and the hit.
    #[inline]
    pub fn intersect_curves(&self, ray: &Ray, tmax: f32) -> Option<(usize, FibreHit)> {
        let mut best: Option<(usize, FibreHit)> = None;
        let mut limit = tmax;
        for (i, set) in self.curves.iter().enumerate() {
            if let Some(h) = set.intersect(ray, limit) {
                limit = h.t;
                best = Some((i, h));
            }
        }
        best
    }

    /// Whether anything blocks the segment from a fibre hit along `dir` up to `distance`.
    pub fn occluded_from_fibre(&self, hit: &FibreHit, dir: Vec3A, distance: f32) -> bool {
        self.occluded_from_fibre_at(hit, dir, distance, 0.5)
    }

    /// [`Scene::occluded_from_fibre`] at moment `time` of the shutter.
    pub fn occluded_from_fibre_at(&self, hit: &FibreHit, dir: Vec3A, distance: f32, time: f32) -> bool {
        let mut ray = leave_fibre(hit, dir, f32::INFINITY);
        if distance.is_finite() {
            let to = hit.p + dir * distance - ray.origin;
            let len = to.length();
            ray.tmax = len * (1.0 - 2e-4) - 1e-5;
            if ray.tmax <= 0.0 {
                return false;
            }
            ray.dir = to / len;
        }
        self.blocked(&ray, time)
    }

    /// Whether anything moves while the shutter is open (triangles or the camera).
    #[inline]
    pub fn has_motion(&self) -> bool {
        self.motion.is_some() || self.shutter_cameras.is_some()
    }

    /// The closest triangle hit along `ray` at moment `time` of the shutter (0..=1; it only
    /// matters for moving triangles). `Hit::prim` is the scene's triangle.
    #[inline]
    pub fn intersect(&self, ray: &Ray, time: f32) -> Option<Hit> {
        let hit = self.accel.intersect(ray);
        let Some(m) = &self.motion else { return hit };
        let nearer = Ray { tmax: hit.map_or(ray.tmax, |h| h.t), ..*ray };
        m.bvh.intersect_with(&nearer, time, |_| true).and_then(|h| Some(Hit { prim: *m.tris.get(h.prim as usize)?, ..h })).or(hit)
    }

    /// Geometry and shading data at a hit of `ray` (moving triangles at the middle of the shutter).
    #[inline]
    pub fn surface(&self, hit: &Hit, ray: &Ray) -> Option<Surface> {
        self.surface_at(hit, ray, 0.5)
    }

    /// Geometry and shading data at a hit of `ray` made at moment `time` of the shutter.
    #[inline]
    pub fn surface_at(&self, hit: &Hit, ray: &Ray, time: f32) -> Option<Surface> {
        let i = hit.prim as usize;
        if let Some(m) = &self.motion
            && let Some(k) = m.moving_index(hit.prim)
        {
            let (c, n) = m.at(k, time)?;
            return self.surface_from(hit, ray, c, Some(n));
        }
        let t = self.positions.get(i)?;
        let n = self.normals.get(i).map(|n| n.map(Vec3A::from));
        self.surface_from(hit, ray, [Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2])], n)
    }

    #[inline]
    fn surface_from(&self, hit: &Hit, ray: &Ray, corners: [Vec3A; 3], normals: Option<[Vec3A; 3]>) -> Option<Surface> {
        let i = hit.prim as usize;
        let [p0, p1, p2] = corners;
        let w = 1.0 - hit.u - hit.v;
        let p = p0 * w + p1 * hit.u + p2 * hit.v;
        let cross = (p1 - p0).cross(p2 - p0);
        let mut ng = cross.normalize_or_zero();
        if ng == Vec3A::ZERO {
            return None;
        }
        let front = ng.dot(ray.dir) < 0.0;
        if !front {
            ng = -ng;
        }
        let mut ns = match normals {
            Some(n) => (n[0] * w + n[1] * hit.u + n[2] * hit.v).normalize_or(ng),
            None => ng,
        };
        if ns.dot(ng) < 0.0 {
            ns = -ns;
        }
        let uv = self.uvs.get(i).map_or(Vec2::ZERO, |t| t[0] * w + t[1] * hit.u + t[2] * hit.v);
        let uv_density = self.uvs.get(i).map_or(0.0, |t| uv_density(t, cross.length()));
        Some(Surface { p, ng, frame: Frame::new(ns), uv, uv_density, material: self.tri_material.get(i).copied().unwrap_or(0), front })
    }

    /// Where the maps of `sf` are read for a ray whose footprint there is `footprint` wide.
    /// Call it before the shading frame takes normal or bump maps.
    #[inline]
    pub fn map_point(sf: &Surface, footprint: f32) -> MapPoint {
        MapPoint { uv: sf.uv, p: sf.p, n: sf.frame.n, footprint, uv_density: sf.uv_density }
    }

    /// A ray leaving `p` towards `dir`, started just off the surface (normal `ng`) so it cannot
    /// hit the triangle it leaves.
    #[inline]
    pub fn spawn(p: Vec3A, ng: Vec3A, dir: Vec3A, tmax: f32) -> Ray {
        let eps = 4e-5 * (1.0 + p.abs().max_element());
        let side = if dir.dot(ng) >= 0.0 { 1.0 } else { -1.0 };
        Ray { origin: p + ng * (eps * side), dir, tmin: 0.0, tmax }
    }

    /// Whether anything blocks the segment from `p` along `dir` up to `distance`. Cut-outs block
    /// in proportion to their opacity (a fixed pattern per point decides, so the answer is
    /// repeatable).
    #[inline]
    pub fn occluded(&self, p: Vec3A, ng: Vec3A, dir: Vec3A, distance: f32) -> bool {
        self.occluded_at(p, ng, dir, distance, 0.5)
    }

    /// [`Scene::occluded`] at moment `time` of the shutter.
    #[inline]
    pub fn occluded_at(&self, p: Vec3A, ng: Vec3A, dir: Vec3A, distance: f32, time: f32) -> bool {
        let mut ray = Scene::spawn(p, ng, dir, f32::INFINITY);
        if distance.is_finite() {
            // Aim from the offset origin at the very point on the light, and stop just short of
            // it: keeping the old direction would cross the light's own plane early at grazing
            // angles and count the light as its own shadow.
            let to = p + dir * distance - ray.origin;
            let len = to.length();
            ray.tmax = len * (1.0 - 2e-4) - 1e-5;
            if ray.tmax <= 0.0 {
                return false;
            }
            ray.dir = to / len;
        }
        self.blocked(&ray, time)
    }

    /// Whether a surface blocks the segment from `p`, a point in open space (inside a medium, say),
    /// along `dir` up to `distance`.
    pub fn occluded_from_point(&self, p: Vec3A, dir: Vec3A, distance: f32) -> bool {
        self.occluded_from_point_at(p, dir, distance, 0.5)
    }

    /// [`Scene::occluded_from_point`] at moment `time` of the shutter.
    pub fn occluded_from_point_at(&self, p: Vec3A, dir: Vec3A, distance: f32, time: f32) -> bool {
        let tmax = if distance.is_finite() { distance * (1.0 - 2e-4) - 1e-5 } else { f32::INFINITY };
        tmax > 0.0 && self.blocked(&Ray { origin: p, dir, tmin: 0.0, tmax }, time)
    }

    /// Whether triangles (cut-outs by opacity, objects that cast no shadows not at all) or fibres
    /// lie inside the ray's interval at moment `time` of the shutter.
    fn blocked(&self, ray: &Ray, time: f32) -> bool {
        // `hit.prim` is the scene's triangle (moving hits are mapped before they get here).
        let blocks = |hit: &Hit| {
            if self.has_shadow_skips && !self.visibility_of_triangle(hit.prim).shadows {
                return false;
            }
            let opacity = self.opacity_at(hit);
            opacity >= 1.0
                || (opacity > 0.0
                    && (crate::sampler::hash_combine(hit.prim, hit.u.to_bits() ^ hit.v.to_bits().rotate_left(16)) >> 8) as f32 / 16_777_216.0 < opacity)
        };
        let filtered = self.has_cutouts || self.has_shadow_skips;
        // Any hit that blocks: the traversal visits each triangle at most once, so skipping the
        // ones that cast no shadow is bounded by the scene's size.
        let triangles = if !filtered { self.accel.occluded(ray) } else { self.accel.occluded_with(ray, blocks) };
        let moving = || {
            self.motion.as_ref().is_some_and(|m| {
                m.bvh.occluded_with(ray, time, |h| !filtered || m.tris.get(h.prim as usize).is_some_and(|tri| blocks(&Hit { prim: *tri, ..*h })))
            })
        };
        triangles || moving() || self.curves.iter().any(|c| c.occluded(ray))
    }

    /// Opacity of the surface at a hit.
    #[inline]
    pub fn opacity_at(&self, hit: &Hit) -> f32 {
        let i = hit.prim as usize;
        let Some(m) = self.tri_material.get(i).and_then(|m| self.materials.get(*m as usize)) else { return 1.0 };
        if !m.has_cutouts() {
            return 1.0;
        }
        let w = 1.0 - hit.u - hit.v;
        let uv = self.uvs.get(i).map_or(Vec2::ZERO, |t| t[0] * w + t[1] * hit.u + t[2] * hit.v);
        let mut at = MapPoint::uv(uv);
        if m.map_sampling.projection == MapProjection::Triplanar
            && let Some(t) = self.positions.get(i)
        {
            // Shadow rays carry no cone: the full-size image, at the point and its normal.
            let (p0, p1, p2) = (Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2]));
            let ng = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            at.p = p0 * w + p1 * hit.u + p2 * hit.v;
            at.n = match self.normals.get(i) {
                Some(n) => (Vec3A::from(n[0]) * w + Vec3A::from(n[1]) * hit.u + Vec3A::from(n[2]) * hit.v).normalize_or(ng),
                None => ng,
            };
        }
        m.opacity_at(&at, &self.textures, &self.texture_mips)
    }

    /// The directions in which the texture coordinates `u` and `v` grow across a triangle, or
    /// `None` when its texture coordinates are degenerate.
    #[inline]
    pub fn uv_axes(&self, tri: u32) -> Option<(Vec3A, Vec3A)> {
        let (p, t) = (self.positions.get(tri as usize)?, self.uvs.get(tri as usize)?);
        let (e1, e2) = (Vec3A::from(p[1] - p[0]), Vec3A::from(p[2] - p[0]));
        let (d1, d2) = (t[1] - t[0], t[2] - t[0]);
        let det = d1.x * d2.y - d1.y * d2.x;
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let dpdu = (e1 * d2.y - e2 * d1.y) / det;
        let dpdv = (e2 * d1.x - e1 * d2.x) / det;
        (dpdu.is_finite() && dpdv.is_finite() && dpdu.length_squared() > 0.0 && dpdv.length_squared() > 0.0).then_some((dpdu, dpdv))
    }

    pub fn material(&self, index: u32) -> Option<&Material> {
        self.materials.get(index as usize)
    }
}

/// Texture-coordinate units per world unit across a triangle whose cross product of edges has
/// length `world_cross` and whose texture coordinates are `t`: the square root of the ratio of
/// the two areas; 0 when either is degenerate.
#[inline]
pub fn uv_density(t: &[Vec2; 3], world_cross: f32) -> f32 {
    let (d1, d2) = (t[1] - t[0], t[2] - t[0]);
    let uv_cross = (d1.x * d2.y - d1.y * d2.x).abs();
    let d = (uv_cross / world_cross).sqrt();
    if d.is_finite() { d } else { 0.0 }
}

/// Whether `a` has the same triangles as `b` (a deformed copy of it).
fn same_triangles(a: &MeshData, b: &MeshData) -> bool {
    a.indices == b.indices && a.positions.len() == b.positions.len()
}

/// The moving objects as one tree, every object resampled to the largest key count among them
/// (fewer when the budget of keyed triangles asks for it).
fn motion_geometry(pending: &[PendingMotion], triangles: usize) -> MotionGeometry {
    let moving: usize = pending.iter().map(|p| p.corners.len() / p.keys.max(1)).sum();
    let most = pending.iter().map(|p| p.keys).max().unwrap_or(2);
    let keys = most.min(MAX_KEYED_TRIANGLES / moving.max(1)).clamp(2, MAX_KEYS);
    let mut corners = Vec::with_capacity(moving * keys);
    let mut normals = Vec::with_capacity(moving * keys);
    let mut tris = Vec::with_capacity(moving);
    for p in pending {
        let count = p.keys.max(1);
        for t in 0..p.corners.len() / count {
            tris.push((p.first + t) as u32);
            for j in 0..keys {
                let (k, f) = key_at(j as f32 / (keys - 1) as f32, count);
                let pick = |v: &Vec<[Vec3; 3]>| {
                    let (a, b) = (v.get(t * count + k).copied().unwrap_or_default(), v.get(t * count + (k + 1).min(count - 1)).copied().unwrap_or_default());
                    [a[0].lerp(b[0], f), a[1].lerp(b[1], f), a[2].lerp(b[2], f)]
                };
                corners.push(pick(&p.corners));
                normals.push(pick(&p.normals));
            }
        }
    }
    let bvh = MotionBvh::build(&corners, keys).unwrap_or_default();
    let mut slots = vec![u32::MAX; tris.len()];
    for (slot, m) in bvh.bvh.prim_order.iter().enumerate() {
        if let Some(s) = slots.get_mut(*m as usize) {
            *s = slot as u32;
        }
    }
    let mut map = vec![u32::MAX; triangles];
    for (m, t) in tris.iter().enumerate() {
        // Left out of the tree (not finite): it stays where it is in neither tree.
        if slots.get(m).is_some_and(|s| *s != u32::MAX)
            && let Some(e) = map.get_mut(*t as usize)
        {
            *e = m as u32;
        }
    }
    MotionGeometry { bvh, tris, moving: map, slots, normals }
}

/// Collects meshes, materials and lights, then builds the acceleration structure.
#[derive(Clone, Debug, Default)]
pub struct SceneBuilder {
    scene: Scene,
    objects: u32,
    motion: Vec<PendingMotion>,
    /// Moving triangles so far, and moving meshes left still because the budget ran out.
    moving_triangles: usize,
    motion_refused: usize,
    /// Per object: the tag its emissive triangles carry (objects past the end: none).
    object_tags: Vec<LightTag>,
    /// Per link bit: whether the list is the objects reached (else the objects not reached), and
    /// the list.
    links: Vec<(bool, Vec<u32>)>,
}

impl SceneBuilder {
    pub fn new() -> SceneBuilder {
        SceneBuilder::default()
    }

    pub fn add_material(&mut self, m: Material) -> Result<u32, SceneError> {
        if self.scene.materials.len() >= MAX_MATERIALS {
            return Err(SceneError::TooManyMaterials);
        }
        self.scene.materials.push(m.sanitized());
        Ok(self.scene.materials.len() as u32 - 1)
    }

    /// Add an image for materials to refer to (linear values; decode sRGB first).
    pub fn add_texture(&mut self, image: Image) -> Result<u32, SceneError> {
        if self.scene.textures.len() >= MAX_TEXTURES {
            return Err(SceneError::TooManyTextures);
        }
        self.scene.textures.push(image);
        Ok(self.scene.textures.len() as u32 - 1)
    }

    /// The image [`SceneBuilder::add_texture`] gave `id` (`None` for an unknown id).
    pub fn texture(&self, id: u32) -> Option<&Image> {
        self.scene.textures.get(id as usize)
    }

    /// Add a mesh placed by `transform`. Returns the object's index.
    pub fn add_mesh(&mut self, mesh: &MeshData, transform: Mat4, material: u32) -> Result<u32, SceneError> {
        let s = &mut self.scene;
        if s.positions.len().saturating_add(mesh.indices.len()) > MAX_TRIANGLES {
            return Err(SceneError::TooManyTriangles);
        }
        let transform = if transform.is_finite() { transform } else { Mat4::IDENTITY };
        let linear = Mat3A::from_mat4(transform);
        let det = linear.determinant();
        let normal_matrix = (det.is_finite() && det.abs() > 1e-20).then(|| linear.inverse().transpose());
        let normals = mesh.normals.as_ref().filter(|n| n.len() == mesh.indices.len());
        let uvs = mesh.uvs.as_ref().filter(|u| u.len() == mesh.indices.len());
        for (k, tri) in mesh.indices.iter().enumerate() {
            let mut corners = [Vec3::ZERO; 3];
            for (c, i) in corners.iter_mut().zip(tri) {
                *c = transform.transform_point3(*mesh.positions.get(*i as usize).ok_or(SceneError::BadIndex(*i))?);
            }
            let ng = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or_zero();
            let ns = match (normals.and_then(|n| n.get(k)), normal_matrix) {
                (Some(n), Some(nm)) => n.map(|v| {
                    let w = Vec3::from(nm * Vec3A::from(v)).normalize_or_zero();
                    if w.is_finite() && w != Vec3::ZERO { w } else { ng }
                }),
                _ => [ng; 3],
            };
            s.positions.push(corners);
            s.normals.push(ns);
            s.uvs.push(uvs.and_then(|u| u.get(k)).copied().map_or([Vec2::ZERO; 3], |t| t.map(|v| if v.is_finite() { v } else { Vec2::ZERO })));
            s.tri_material.push(material);
            s.tri_object.push(self.objects);
        }
        self.objects += 1;
        Ok(self.objects - 1)
    }

    /// Add a mesh that moves while the shutter is open: `keys` are its moments spread evenly over
    /// the shutter (open first, close last; 2 to [`MAX_KEYS`], more are thinned out evenly), each
    /// with its placement and, if it deforms, its shape there. Between keys every corner moves in
    /// a straight line. A mesh that does not move, or that would take the scene over its budget of
    /// keyed triangles ([`MAX_KEYED_TRIANGLES`]), is added still, at the middle of the shutter
    /// (see [`SceneBuilder::motion_refused`]). Returns the object's index.
    pub fn add_moving_mesh(&mut self, mesh: &MeshData, keys: &[MeshKey<'_>], material: u32) -> Result<u32, SceneError> {
        let n = mesh.indices.len();
        if self.scene.positions.len().saturating_add(n) > MAX_TRIANGLES {
            return Err(SceneError::TooManyTriangles);
        }
        let picked: Vec<MeshKey<'_>> = if keys.len() > MAX_KEYS {
            (0..MAX_KEYS).filter_map(|j| keys.get((j * (keys.len() - 1) + (MAX_KEYS - 1) / 2) / (MAX_KEYS - 1))).copied().collect()
        } else {
            keys.to_vec()
        };
        if picked.len() < 2 {
            let transform = picked.first().map_or(Mat4::IDENTITY, |k| k.transform);
            return self.add_mesh(picked.first().and_then(|k| k.mesh).filter(|m| same_triangles(m, mesh)).unwrap_or(mesh), transform, material);
        }
        let count = picked.len();
        // Corners and normals per triangle and key.
        let mut corners = vec![[Vec3::ZERO; 3]; n * count];
        let mut normals = vec![[Vec3::ZERO; 3]; n * count];
        for (k, key) in picked.iter().enumerate() {
            let shape = key.mesh.filter(|m| same_triangles(m, mesh)).unwrap_or(mesh);
            let transform = if key.transform.is_finite() { key.transform } else { Mat4::IDENTITY };
            let linear = Mat3A::from_mat4(transform);
            let det = linear.determinant();
            let normal_matrix = (det.is_finite() && det.abs() > 1e-20).then(|| linear.inverse().transpose());
            let shape_normals = shape.normals.as_ref().filter(|nn| nn.len() == n);
            for (t, tri) in shape.indices.iter().enumerate() {
                let mut c = [Vec3::ZERO; 3];
                for (out, i) in c.iter_mut().zip(tri) {
                    let p = transform.transform_point3(*shape.positions.get(*i as usize).ok_or(SceneError::BadIndex(*i))?);
                    *out = if p.is_finite() { p } else { Vec3::ZERO };
                }
                let ng = (c[1] - c[0]).cross(c[2] - c[0]).normalize_or_zero();
                let ns = match (shape_normals.and_then(|nn| nn.get(t)), normal_matrix) {
                    (Some(nn), Some(nm)) => nn.map(|v| {
                        let w = Vec3::from(nm * Vec3A::from(v)).normalize_or_zero();
                        if w.is_finite() && w != Vec3::ZERO { w } else { ng }
                    }),
                    _ => [ng; 3],
                };
                if let (Some(cc), Some(nn)) = (corners.get_mut(t * count + k), normals.get_mut(t * count + k)) {
                    *cc = c;
                    *nn = ns;
                }
            }
        }
        let moves = (0..n).any(|t| (1..count).any(|k| corners.get(t * count + k) != corners.get(t * count)));
        let fits = self.moving_triangles.saturating_add(n).saturating_mul(2) <= MAX_KEYED_TRIANGLES;
        if moves && !fits {
            self.motion_refused += 1;
        }
        // The triangles as the scene keeps them: at the middle of the shutter.
        let (mk, mf) = key_at(0.5, count);
        let lerp3 = |a: [Vec3; 3], b: [Vec3; 3], f: f32| [a[0].lerp(b[0], f), a[1].lerp(b[1], f), a[2].lerp(b[2], f)];
        let uvs = mesh.uvs.as_ref().filter(|u| u.len() == n);
        let first = self.scene.positions.len();
        for t in 0..n {
            let at = |v: &Vec<[Vec3; 3]>| lerp3(v.get(t * count + mk).copied().unwrap_or_default(), v.get(t * count + mk + 1).copied().unwrap_or_default(), mf);
            let s = &mut self.scene;
            s.positions.push(at(&corners));
            s.normals.push(at(&normals));
            s.uvs.push(uvs.and_then(|u| u.get(t)).copied().map_or([Vec2::ZERO; 3], |tt| tt.map(|v| if v.is_finite() { v } else { Vec2::ZERO })));
            s.tri_material.push(material);
            s.tri_object.push(self.objects);
        }
        if moves && fits && n > 0 {
            self.moving_triangles += n;
            self.motion.push(PendingMotion { first, keys: count, corners, normals });
        }
        self.objects += 1;
        Ok(self.objects - 1)
    }

    /// Moving meshes that were added still because the scene's budget of keyed triangles ran out.
    pub fn motion_refused(&self) -> usize {
        self.motion_refused
    }

    /// Say where the camera is when the shutter opens and when it closes, so rays leave from where
    /// it is at their moment. Ignored when both are the same.
    pub fn set_shutter_cameras(&mut self, open: Camera, close: Camera) {
        self.scene.shutter_cameras = (open != close).then_some([open, close]);
    }

    /// Add hair or fibres: `points` holds `points_per_strand` points per strand back to back (world
    /// space) and `radii` the radius at each point. Returns the curve set's index.
    pub fn add_curves(&mut self, points: &[Vec3], radii: &[f32], points_per_strand: usize, params: HairParams) -> Result<usize, SceneError> {
        let s = &mut self.scene;
        let segments = points.len().saturating_sub(points.len() / points_per_strand.max(1));
        if s.curves.len() >= MAX_CURVE_SETS || s.curve_segment_count().saturating_add(segments) > craft_render_bvh::curves::MAX_SEGMENTS {
            return Err(SceneError::TooManyCurves);
        }
        s.curves.push(std::sync::Arc::new(CurveSet::new(points, radii, points_per_strand, params)));
        Ok(s.curves.len() - 1)
    }

    /// Say where object `object` (as [`SceneBuilder::add_mesh`] numbered it) was in the previous
    /// frame: `to_previous` takes its points now to its points then (the previous world matrix
    /// times the inverse of the current one). Feeds the motion image; ignored when not finite.
    pub fn set_object_motion(&mut self, object: u32, to_previous: Mat4) {
        if !to_previous.is_finite() || object >= self.objects {
            return;
        }
        let m = &mut self.scene.object_motion;
        if m.len() <= object as usize {
            m.resize(object as usize + 1, Mat4::IDENTITY);
        }
        m[object as usize] = to_previous;
    }

    /// Say which rays see object `object` (as [`SceneBuilder::add_mesh`] numbered it). Ignored for
    /// an object the builder does not have.
    pub fn set_object_visibility(&mut self, object: u32, v: ObjectVisibility) {
        if object >= self.objects {
            return;
        }
        let list = &mut self.scene.object_visibility;
        if list.len() <= object as usize {
            list.resize(object as usize + 1, ObjectVisibility::default());
        }
        list[object as usize] = v;
    }

    /// Set the value object `object` writes to the object-ID image (by default its index plus one).
    /// Ignored for an object the builder does not have.
    pub fn set_object_id(&mut self, object: u32, id: u32) {
        if object >= self.objects {
            return;
        }
        let ids = &mut self.scene.object_ids;
        while ids.len() <= object as usize {
            let next = ids.len() as u32 + 1;
            ids.push(next);
        }
        ids[object as usize] = id;
    }

    /// Add a box of smoke, fog or fire. Returns the medium's index.
    pub fn add_medium(&mut self, medium: &Medium) -> Result<u32, SceneError> {
        if self.scene.media.len() >= MAX_MEDIA {
            return Err(SceneError::TooManyMedia);
        }
        self.scene.media.push(Volume::new(medium)?);
        Ok(self.scene.media.len() as u32 - 1)
    }

    /// The tag for a light in group `group` (empty: none) that reaches the objects of `link`. Over
    /// a cap the group or the link is dropped (the light is in no group, or reaches every
    /// object), and the caps that were hit are returned for the caller to report.
    pub fn light_tag(&mut self, group: &str, link: &LightLink) -> (LightTag, Vec<LinkCap>) {
        let mut tag = LightTag::NONE;
        let mut capped = Vec::new();
        let names = &mut self.scene.links.group_names;
        if !group.is_empty() {
            match names.iter().position(|n| n == group) {
                Some(i) => tag.group = i as u8,
                None if names.len() < MAX_LIGHT_GROUPS => {
                    names.push(group.chars().take(64).collect());
                    tag.group = (names.len() - 1) as u8;
                }
                None => capped.push(LinkCap::TooManyGroups),
            }
        }
        let list = match link {
            LightLink::All => None,
            LightLink::Include(objects) => Some((true, objects)),
            LightLink::Exclude(objects) => Some((false, objects)),
        };
        if let Some((include, objects)) = list {
            if self.links.len() < MAX_LINKED_LIGHTS {
                let mut objects: Vec<u32> = objects.iter().copied().take(MAX_TRIANGLES).collect();
                objects.sort_unstable();
                objects.dedup();
                self.links.push((include, objects));
                tag.link = (self.links.len() - 1) as u8;
            } else {
                capped.push(LinkCap::TooManyLinkedLights);
            }
        }
        (tag, capped)
    }

    /// Give the emissive triangles of object `object` (as [`SceneBuilder::add_mesh`] numbered it)
    /// a light's group and link: an area light, say.
    pub fn set_object_light(&mut self, object: u32, tag: LightTag) {
        if object >= self.objects {
            return;
        }
        if self.object_tags.len() <= object as usize {
            self.object_tags.resize(object as usize + 1, LightTag::NONE);
        }
        if let Some(t) = self.object_tags.get_mut(object as usize) {
            *t = tag;
        }
    }

    /// [`SceneBuilder::add_light`] with a group and link from [`SceneBuilder::light_tag`].
    pub fn add_tagged_light(&mut self, light: Light, tag: LightTag) -> Result<(), SceneError> {
        let before = self.scene.lights.analytic.len();
        self.add_light(light)?;
        if self.scene.lights.analytic.len() > before {
            let tags = &mut self.scene.lights.analytic_tags;
            tags.resize(before, LightTag::NONE);
            tags.push(tag);
        }
        Ok(())
    }

    /// Give the environment (constant or image) a light's group and link.
    pub fn set_environment_tag(&mut self, tag: LightTag) {
        self.scene.lights.env_tag = tag;
    }

    pub fn add_light(&mut self, light: Light) -> Result<(), SceneError> {
        if self.scene.lights.analytic.len() >= MAX_LIGHTS {
            return Err(SceneError::TooManyLights);
        }
        let good = |v: Vec3| v.is_finite() && v.max_element() > 0.0;
        let ok = match light {
            Light::Point { position, intensity } => position.is_finite() && good(intensity),
            Light::Spot { position, direction, intensity, cone_angle, blend } => {
                position.is_finite()
                    && direction.is_finite()
                    && direction.length_squared() > 0.0
                    && good(intensity)
                    && cone_angle.is_finite()
                    && cone_angle > 0.0
                    && blend.is_finite()
            }
            Light::Directional { direction, irradiance } => direction.is_finite() && direction.length_squared() > 0.0 && good(irradiance),
            Light::Sun { direction, irradiance, angular_radius } => {
                direction.is_finite() && direction.length_squared() > 0.0 && good(irradiance) && angular_radius.is_finite()
            }
        };
        if ok {
            self.scene.lights.analytic.push(light);
        }
        Ok(())
    }

    /// Constant radiance arriving from outside the scene.
    pub fn set_environment(&mut self, radiance: Vec3) {
        self.scene.lights.environment = if radiance.is_finite() { radiance.max(Vec3::ZERO) } else { Vec3::ZERO };
    }

    /// Light the scene with an image of the surroundings (latitude–longitude layout, linear
    /// radiance), turned by `rotation` radians about the vertical axis. Replaces the constant
    /// environment.
    pub fn set_environment_map(&mut self, image: Image, rotation: f32) {
        self.scene.lights.env_map = EnvMap::new(image, rotation, true);
    }

    /// [`SceneBuilder::set_environment_map`] with the plain sampling table (brightness, not
    /// brightness above the mean), which is also correct for light sampling on its own.
    pub fn set_environment_map_uncompensated(&mut self, image: Image, rotation: f32) {
        self.scene.lights.env_map = EnvMap::new(image, rotation, false);
    }

    pub fn set_camera(&mut self, camera: Camera) {
        self.scene.camera = camera;
    }

    pub fn triangle_count(&self) -> usize {
        self.scene.positions.len()
    }

    /// Build the acceleration structure and the light table.
    pub fn build(mut self) -> Scene {
        let s = &mut self.scene;
        if s.materials.is_empty() {
            s.materials.push(Material::default().sanitized());
        }
        let last = s.materials.len() as u32 - 1;
        for m in &mut s.tri_material {
            *m = (*m).min(last);
        }
        s.has_cutouts = s.materials.iter().any(Material::has_cutouts);
        // Mip chains for the maps that are read mipmapped; one that does not fit its limits is
        // left out and that map is read at full size.
        let mut wanted = vec![false; s.textures.len()];
        for m in s.materials.iter().filter(|m| m.map_sampling.filter == MapFilter::Mipmapped) {
            for id in [m.base_color_texture, m.roughness_texture, m.metalness_texture, m.opacity_texture].into_iter().flatten() {
                if let Some(w) = wanted.get_mut(id as usize) {
                    *w = true;
                }
            }
        }
        s.texture_mips = s
            .textures
            .iter()
            .zip(wanted)
            .map(|(image, wanted)| wanted.then(|| MipChain::try_build(image.clone(), &MipLimits::default()).ok()).flatten())
            .collect();
        s.has_shadow_skips = s.object_visibility.iter().any(|v| !v.shadows);
        if self.motion.is_empty() {
            s.accel = TriangleBvh::build(&s.positions);
        } else {
            let geometry = motion_geometry(&self.motion, s.positions.len());
            // The main tree leaves the moving triangles out (not-finite triangles are skipped).
            let mut still = s.positions.clone();
            for t in &geometry.tris {
                if let Some(c) = still.get_mut(*t as usize) {
                    *c = [Vec3::NAN; 3];
                }
            }
            s.accel = TriangleBvh::build(&still);
            s.motion = Some(Arc::new(geometry));
        }
        s.bounds = s.accel.bvh.bounds();
        if let Some(m) = &s.motion {
            s.bounds = s.bounds.union(m.bvh.bvh.bounds());
        }
        for c in &s.curves {
            s.bounds = s.bounds.union(c.bounds());
        }
        for m in &s.media {
            s.bounds = s.bounds.union(m.bounds);
        }
        s.lights.emissive.clear();
        for (i, t) in s.positions.iter().enumerate() {
            let Some(m) = s.materials.get(s.tri_material[i] as usize) else { continue };
            if !m.is_emissive() {
                continue;
            }
            let area = 0.5 * (t[1] - t[0]).cross(t[2] - t[0]).length();
            if area.is_finite() && area > 0.0 {
                let tag = s.tri_object.get(i).and_then(|o| self.object_tags.get(*o as usize)).copied().unwrap_or_default();
                s.lights.emissive.push(EmissiveTri { tri: i as u32, area, radiance: m.emission(), two_sided: m.emission_two_sided, tag });
            }
        }
        // Light linking: per object, the bits of the linked lights that do not reach it.
        s.links.object_mask.clear();
        if !self.links.is_empty() {
            let objects = self.objects as usize;
            s.links.object_mask = vec![0; objects];
            for (bit, (include, list)) in self.links.iter().enumerate() {
                let listed = |o: usize| list.binary_search(&(o as u32)).is_ok();
                for (o, mask) in s.links.object_mask.iter_mut().enumerate() {
                    if listed(o) != *include {
                        *mask |= 1 << bit;
                    }
                }
            }
        }
        let radius = if s.bounds.is_empty() { 1.0 } else { ((s.bounds.max - s.bounds.min).length() * 0.5).max(1e-3) };
        s.lights.build(&s.positions, radius);
        self.scene
    }
}
