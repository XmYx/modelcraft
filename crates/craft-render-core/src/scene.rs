//! The scene a render reads: triangles in world space, materials, lights and a camera.

use craft_render_bvh::instance::{Instance, InstancedBvh, MAX_INSTANCES};
use craft_render_bvh::{Aabb, Hit, Ray, TriangleBvh};
use craft_texture::Image;
use glam::{Mat3A, Mat4, Vec2, Vec3, Vec3A};

use crate::camera::Camera;
use crate::hair::{CurveSet, FibreHit, HairParams, SharedCurves, leave_fibre};
pub use crate::light::{EmissiveTri, EnvMap, Light, LightSample, LightSampling, LightTag, Lights, MAX_LIGHT_GROUPS, MAX_LINKED_LIGHTS, NO_GROUP, NO_LINK};
use crate::material::Material;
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
/// Most shared meshes (meshes drawn by instances) a scene may hold.
pub const MAX_SHARED_MESHES: usize = 1 << 20;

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
    #[error("the scene has more than {MAX_INSTANCES} instances or {MAX_SHARED_MESHES} shared meshes")]
    TooManyInstances,
    #[error("an instance refers to shared mesh {0}, which the scene does not have")]
    NoSuchMesh(u32),
}

/// A mesh added once and drawn by any number of instances ([`SceneBuilder::add_shared_mesh`]):
/// its triangles in its own space.
#[derive(Clone, Debug, Default)]
pub struct SharedMesh {
    pub positions: Vec<[Vec3; 3]>,
    /// Corner normals, or empty when the mesh is shaded flat.
    pub normals: Vec<[Vec3; 3]>,
    pub uvs: Vec<[Vec2; 3]>,
}

/// A shared mesh of a [`SceneBuilder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshHandle(pub u32);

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
    /// Instanced geometry: one tree per shared mesh and one over the instances. A hit on it has
    /// [`Hit::inst`] set and `prim` counts in the instance's mesh.
    pub instanced: InstancedBvh,
    /// The shared meshes (same order as `instanced.meshes`).
    pub shared: Vec<SharedMesh>,
    /// Per instance (same order as `instanced.instances`): its material and its object.
    pub inst_material: Vec<u32>,
    pub inst_object: Vec<u32>,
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

    /// How many light groups the scene has.
    pub fn light_group_count(&self) -> usize {
        self.links.group_names.len().min(MAX_LIGHT_GROUPS)
    }

    /// Triangles the scene shows: its own plus every instance's mesh once per instance.
    pub fn triangle_count(&self) -> usize {
        self.positions.len().saturating_add(self.instanced.instanced_triangle_count())
    }

    /// Triangles the scene stores: its own plus each shared mesh once.
    pub fn stored_triangle_count(&self) -> usize {
        self.positions.len().saturating_add(self.instanced.stored_triangle_count())
    }

    /// Instances of shared meshes.
    pub fn instance_count(&self) -> usize {
        self.instanced.instances.len()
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

    /// Which rays see the object a hit belongs to (an instanced hit by its instance's object).
    #[inline]
    pub fn visibility_of_hit(&self, hit: &Hit) -> ObjectVisibility {
        if self.object_visibility.is_empty() {
            return ObjectVisibility::default();
        }
        self.object_of(hit).map_or_else(ObjectVisibility::default, |o| self.visibility_of(o))
    }

    /// The object-ID image's value at a hit (an instanced hit by its instance's object); 0 when
    /// the hit belongs to no object.
    #[inline]
    pub fn id_of_hit(&self, hit: &Hit) -> u32 {
        self.object_of(hit).map_or(0, |o| self.id_of(o))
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
    /// hierarchy. `false`, and nothing changes, when the tree does not fit that form. The shared
    /// meshes' trees are collapsed too (on the CPU; the GPU traces them in binary form).
    pub fn enable_wide_bvh(&mut self) -> bool {
        self.instanced.enable_wide();
        self.accel.enable_wide()
    }

    /// The closest surface along the ray: the scene's own triangles and the instances.
    #[inline]
    pub fn intersect(&self, ray: &Ray) -> Option<Hit> {
        let own = self.accel.intersect(ray);
        if self.instanced.is_empty() {
            return own;
        }
        let limited = Ray { tmax: own.map_or(ray.tmax, |h| h.t), ..*ray };
        self.instanced.intersect(&limited).or(own)
    }

    /// The object a hit belongs to (in the order meshes and instances were added).
    #[inline]
    pub fn object_of(&self, hit: &Hit) -> Option<u32> {
        if hit.is_instanced() { self.inst_object.get(hit.inst as usize).copied() } else { self.tri_object.get(hit.prim as usize).copied() }
    }

    /// The light the surface at a hit gives off towards the viewer. Instanced meshes never glow
    /// (emissive meshes are stored flat, see [`SceneBuilder::add_instance`]).
    #[inline]
    pub fn emitted(&self, hit: &Hit, front: bool) -> Option<crate::math::Rgb> {
        if hit.is_instanced() { None } else { self.lights.emitted(hit.prim, front) }
    }

    /// World corners, corner normals (world, not yet unit length), uvs and material of the
    /// triangle an instanced hit is on.
    #[inline]
    fn instanced_triangle(&self, hit: &Hit) -> Option<([Vec3A; 3], Option<[Vec3A; 3]>, [Vec2; 3], u32)> {
        let inst = self.instanced.instances.get(hit.inst as usize)?;
        let mesh = self.shared.get(inst.mesh as usize)?;
        let i = hit.prim as usize;
        let corners = mesh.positions.get(i)?.map(|p| inst.to_world.point(Vec3A::from(p)));
        let normals = mesh.normals.get(i).map(|n| n.map(|v| inst.to_local.transpose_vector(Vec3A::from(v))));
        let uvs = mesh.uvs.get(i).copied().unwrap_or([Vec2::ZERO; 3]);
        Some((corners, normals, uvs, self.inst_material.get(hit.inst as usize).copied().unwrap_or(0)))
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
        self.blocked(&ray)
    }

    /// Geometry and shading data at a hit of `ray`.
    #[inline]
    pub fn surface(&self, hit: &Hit, ray: &Ray) -> Option<Surface> {
        if hit.is_instanced() {
            return self.instanced_surface(hit, ray);
        }
        let i = hit.prim as usize;
        let t = self.positions.get(i)?;
        let (p0, p1, p2) = (Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2]));
        let w = 1.0 - hit.u - hit.v;
        let p = p0 * w + p1 * hit.u + p2 * hit.v;
        let mut ng = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        if ng == Vec3A::ZERO {
            return None;
        }
        let front = ng.dot(ray.dir) < 0.0;
        if !front {
            ng = -ng;
        }
        let mut ns = match self.normals.get(i) {
            Some(n) => (Vec3A::from(n[0]) * w + Vec3A::from(n[1]) * hit.u + Vec3A::from(n[2]) * hit.v).normalize_or(ng),
            None => ng,
        };
        if ns.dot(ng) < 0.0 {
            ns = -ns;
        }
        let uv = self.uvs.get(i).map_or(Vec2::ZERO, |t| t[0] * w + t[1] * hit.u + t[2] * hit.v);
        Some(Surface { p, ng, frame: Frame::new(ns), uv, material: self.tri_material.get(i).copied().unwrap_or(0), front })
    }

    /// [`Scene::surface`] of a hit on an instance: the mesh's triangle moved into the world.
    fn instanced_surface(&self, hit: &Hit, ray: &Ray) -> Option<Surface> {
        let ([p0, p1, p2], normals, uvs, material) = self.instanced_triangle(hit)?;
        let w = 1.0 - hit.u - hit.v;
        let p = p0 * w + p1 * hit.u + p2 * hit.v;
        let face = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        if face == Vec3A::ZERO {
            return None;
        }
        let mut ng = face;
        let front = ng.dot(ray.dir) < 0.0;
        if !front {
            ng = -ng;
        }
        // Each corner normal is made unit length first, as a flattened copy stores them.
        let mut ns = match normals {
            Some(n) => {
                let unit = n.map(|v| {
                    let u = v.normalize_or_zero();
                    if u.is_finite() && u != Vec3A::ZERO { u } else { face }
                });
                (unit[0] * w + unit[1] * hit.u + unit[2] * hit.v).normalize_or(ng)
            }
            None => ng,
        };
        if ns.dot(ng) < 0.0 {
            ns = -ns;
        }
        let uv = uvs[0] * w + uvs[1] * hit.u + uvs[2] * hit.v;
        Some(Surface { p, ng, frame: Frame::new(ns), uv, material, front })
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
        self.blocked(&ray)
    }

    /// Whether a surface blocks the segment from `p`, a point in open space (inside a medium, say),
    /// along `dir` up to `distance`.
    pub fn occluded_from_point(&self, p: Vec3A, dir: Vec3A, distance: f32) -> bool {
        let tmax = if distance.is_finite() { distance * (1.0 - 2e-4) - 1e-5 } else { f32::INFINITY };
        tmax > 0.0 && self.blocked(&Ray { origin: p, dir, tmin: 0.0, tmax })
    }

    /// Whether triangles (cut-outs by opacity, objects that cast no shadows not at all) or fibres
    /// lie inside the ray's interval.
    fn blocked(&self, ray: &Ray) -> bool {
        let blocks = |hit: &Hit| {
            if self.has_shadow_skips && !self.visibility_of_hit(hit).shadows {
                return false;
            }
            let opacity = self.opacity_at(hit);
            // An instanced triangle gets a pattern of its own per instance.
            let key = if hit.is_instanced() { crate::sampler::hash_combine(hit.inst, hit.prim) } else { hit.prim };
            opacity >= 1.0
                || (opacity > 0.0
                    && (crate::sampler::hash_combine(key, hit.u.to_bits() ^ hit.v.to_bits().rotate_left(16)) >> 8) as f32 / 16_777_216.0 < opacity)
        };
        let triangles = if !self.has_cutouts && !self.has_shadow_skips {
            self.accel.occluded(ray) || self.instanced.occluded(ray)
        } else {
            // Any hit that blocks: the traversal visits each triangle at most once, so skipping
            // the ones that cast no shadow is bounded by the scene's size.
            self.accel.occluded_with(ray, blocks) || self.instanced.occluded_with(ray, blocks)
        };
        triangles || self.curves.iter().any(|c| c.occluded(ray))
    }

    /// Opacity of the surface at a hit.
    #[inline]
    pub fn opacity_at(&self, hit: &Hit) -> f32 {
        if hit.is_instanced() {
            let Some((_, _, t, m)) = self.instanced_triangle(hit) else { return 1.0 };
            let Some(m) = self.materials.get(m as usize) else { return 1.0 };
            if !m.has_cutouts() {
                return 1.0;
            }
            return m.opacity(t[0] * (1.0 - hit.u - hit.v) + t[1] * hit.u + t[2] * hit.v, &self.textures);
        }
        let i = hit.prim as usize;
        let Some(m) = self.tri_material.get(i).and_then(|m| self.materials.get(*m as usize)) else { return 1.0 };
        if !m.has_cutouts() {
            return 1.0;
        }
        let uv = self.uvs.get(i).map_or(Vec2::ZERO, |t| t[0] * (1.0 - hit.u - hit.v) + t[1] * hit.u + t[2] * hit.v);
        m.opacity(uv, &self.textures)
    }

    /// The directions in which the texture coordinates `u` and `v` grow across a triangle, or
    /// `None` when its texture coordinates are degenerate.
    #[inline]
    pub fn uv_axes(&self, tri: u32) -> Option<(Vec3A, Vec3A)> {
        let (p, t) = (self.positions.get(tri as usize)?, self.uvs.get(tri as usize)?);
        uv_axes_of(Vec3A::from(p[1] - p[0]), Vec3A::from(p[2] - p[0]), t)
    }

    /// [`Scene::uv_axes`] of the triangle a hit is on (in the world for an instanced hit).
    #[inline]
    pub fn uv_axes_at(&self, hit: &Hit) -> Option<(Vec3A, Vec3A)> {
        if !hit.is_instanced() {
            return self.uv_axes(hit.prim);
        }
        let ([p0, p1, p2], _, t, _) = self.instanced_triangle(hit)?;
        uv_axes_of(p1 - p0, p2 - p0, &t)
    }

    pub fn material(&self, index: u32) -> Option<&Material> {
        self.materials.get(index as usize)
    }
}

/// The world directions in which `u` and `v` grow across a triangle with edges `e1` and `e2`.
#[inline]
fn uv_axes_of(e1: Vec3A, e2: Vec3A, t: &[Vec2; 3]) -> Option<(Vec3A, Vec3A)> {
    let (d1, d2) = (t[1] - t[0], t[2] - t[0]);
    let det = d1.x * d2.y - d1.y * d2.x;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let dpdu = (e1 * d2.y - e2 * d1.y) / det;
    let dpdv = (e2 * d1.x - e1 * d2.x) / det;
    (dpdu.is_finite() && dpdv.is_finite() && dpdu.length_squared() > 0.0 && dpdv.length_squared() > 0.0).then_some((dpdu, dpdv))
}

/// The world bounds of every instance's triangles, as tight as a flattened copy's (the top tree
/// holds the meshes' boxes moved, which are looser). Each mesh's distinct corners are moved by
/// each instance.
fn instanced_bounds(shared: &[SharedMesh], two: &InstancedBvh) -> Aabb {
    use rayon::prelude::*;
    if two.is_empty() {
        return Aabb::EMPTY;
    }
    let corners: Vec<Vec<Vec3A>> = shared
        .iter()
        .map(|m| {
            let mut bits: Vec<[u32; 3]> = m.positions.iter().flatten().filter(|p| p.is_finite()).map(|p| p.to_array().map(f32::to_bits)).collect();
            bits.sort_unstable();
            bits.dedup();
            bits.into_iter().map(|b| Vec3A::from_array(b.map(f32::from_bits))).collect()
        })
        .collect();
    two.tlas
        .prim_order
        .par_iter()
        .filter_map(|i| two.instances.get(*i as usize))
        .map(|inst| {
            let mut b = Aabb::EMPTY;
            for p in corners.get(inst.mesh as usize).map_or(&[][..], Vec::as_slice) {
                let q = inst.to_world.point(*p);
                if q.is_finite() {
                    b.grow(q);
                }
            }
            b
        })
        .reduce(|| Aabb::EMPTY, Aabb::union)
}

/// Collects meshes, materials and lights, then builds the acceleration structure.
#[derive(Clone, Debug, Default)]
pub struct SceneBuilder {
    scene: Scene,
    objects: u32,
    /// Triangles of the shared meshes, and of the instances' meshes counted per instance.
    shared_triangles: usize,
    instanced_triangles: usize,
    /// Per object: the tag its emissive triangles carry (objects past the end: none).
    object_tags: Vec<LightTag>,
    /// Per link bit: whether the list is the objects reached (else the objects not reached), and
    /// the list.
    links: Vec<(bool, Vec<u32>)>,
}

/// How [`SceneBuilder`] places a mesh's triangles in the world.
struct Placed<'a> {
    transform: &'a Mat4,
    normal_matrix: Option<Mat3A>,
    material: u32,
    object: u32,
}

/// The inverse transpose of the linear part of `transform`, when it has one.
fn normal_matrix(transform: &Mat4) -> Option<Mat3A> {
    let linear = Mat3A::from_mat4(*transform);
    let det = linear.determinant();
    (det.is_finite() && det.abs() > 1e-20).then(|| linear.inverse().transpose())
}

impl Placed<'_> {
    /// Store one triangle (corners in the mesh's space) in the world.
    fn push(&self, s: &mut Scene, local: [Vec3; 3], normals: Option<&[Vec3; 3]>, uvs: Option<[Vec2; 3]>) {
        let corners = local.map(|p| self.transform.transform_point3(p));
        let ng = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or_zero();
        let ns = match (normals, self.normal_matrix) {
            (Some(n), Some(nm)) => n.map(|v| {
                let w = Vec3::from(nm * Vec3A::from(v)).normalize_or_zero();
                if w.is_finite() && w != Vec3::ZERO { w } else { ng }
            }),
            _ => [ng; 3],
        };
        s.positions.push(corners);
        s.normals.push(ns);
        s.uvs.push(uvs.map_or([Vec2::ZERO; 3], |t| t.map(|v| if v.is_finite() { v } else { Vec2::ZERO })));
        s.tri_material.push(self.material);
        s.tri_object.push(self.object);
    }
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
        if self.stored_triangle_count().saturating_add(mesh.indices.len()) > MAX_TRIANGLES {
            return Err(SceneError::TooManyTriangles);
        }
        let transform = if transform.is_finite() { transform } else { Mat4::IDENTITY };
        let normal_matrix = normal_matrix(&transform);
        let normals = mesh.normals.as_ref().filter(|n| n.len() == mesh.indices.len());
        let uvs = mesh.uvs.as_ref().filter(|u| u.len() == mesh.indices.len());
        for (k, tri) in mesh.indices.iter().enumerate() {
            let mut corners = [Vec3::ZERO; 3];
            for (c, i) in corners.iter_mut().zip(tri) {
                *c = *mesh.positions.get(*i as usize).ok_or(SceneError::BadIndex(*i))?;
            }
            let t = Placed { transform: &transform, normal_matrix, material, object: self.objects };
            t.push(&mut self.scene, corners, normals.and_then(|n| n.get(k)), uvs.and_then(|u| u.get(k)).copied());
        }
        self.objects += 1;
        Ok(self.objects - 1)
    }

    /// Triangles stored so far: the scene's own and each shared mesh's once.
    fn stored_triangle_count(&self) -> usize {
        self.scene.positions.len().saturating_add(self.shared_triangles)
    }

    /// Add a mesh to be drawn by instances ([`SceneBuilder::add_instance`]): it is stored and
    /// gets its own tree once, however many instances show it.
    pub fn add_shared_mesh(&mut self, mesh: &MeshData) -> Result<MeshHandle, SceneError> {
        if self.scene.shared.len() >= MAX_SHARED_MESHES {
            return Err(SceneError::TooManyInstances);
        }
        if self.stored_triangle_count().saturating_add(mesh.indices.len()) > MAX_TRIANGLES {
            return Err(SceneError::TooManyTriangles);
        }
        let mut positions = Vec::with_capacity(mesh.indices.len());
        for tri in &mesh.indices {
            let mut corners = [Vec3::ZERO; 3];
            for (c, i) in corners.iter_mut().zip(tri) {
                *c = *mesh.positions.get(*i as usize).ok_or(SceneError::BadIndex(*i))?;
            }
            positions.push(corners);
        }
        let normals = mesh.normals.as_ref().filter(|n| n.len() == mesh.indices.len()).cloned().unwrap_or_default();
        let uvs = match mesh.uvs.as_ref().filter(|u| u.len() == mesh.indices.len()) {
            Some(u) => u.iter().map(|t| t.map(|v| if v.is_finite() { v } else { Vec2::ZERO })).collect(),
            None => vec![[Vec2::ZERO; 3]; mesh.indices.len()],
        };
        self.shared_triangles += positions.len();
        self.scene.shared.push(SharedMesh { positions, normals, uvs });
        Ok(MeshHandle(self.scene.shared.len() as u32 - 1))
    }

    /// Show shared mesh `mesh` placed by `transform` with `material`. Returns the object's
    /// index, numbered with the meshes: per-object motion, IDs and the like work per instance.
    ///
    /// An emissive material makes a flat copy instead (lights are sampled per world-space
    /// triangle). A transform that is not finite or cannot be inverted shows nothing (the object
    /// index is still used up).
    pub fn add_instance(&mut self, mesh: MeshHandle, transform: Mat4, material: u32) -> Result<u32, SceneError> {
        if self.scene.instanced.instances.len() >= MAX_INSTANCES {
            return Err(SceneError::TooManyInstances);
        }
        let Some(tris) = self.scene.shared.get(mesh.0 as usize).map(|m| m.positions.len()) else { return Err(SceneError::NoSuchMesh(mesh.0)) };
        let last = self.scene.materials.len().saturating_sub(1);
        let emissive = self.scene.materials.get((material as usize).min(last)).is_some_and(Material::is_emissive);
        let object = self.objects;
        if emissive {
            if self.stored_triangle_count().saturating_add(tris) > MAX_TRIANGLES {
                return Err(SceneError::TooManyTriangles);
            }
            let transform = if transform.is_finite() { transform } else { Mat4::IDENTITY };
            let shared = self.scene.shared.get_mut(mesh.0 as usize).map(std::mem::take).unwrap_or_default();
            let t = Placed { transform: &transform, normal_matrix: normal_matrix(&transform), material, object };
            for (k, corners) in shared.positions.iter().enumerate() {
                t.push(&mut self.scene, *corners, shared.normals.get(k), shared.uvs.get(k).copied());
            }
            if let Some(slot) = self.scene.shared.get_mut(mesh.0 as usize) {
                *slot = shared;
            }
        } else if let Some(inst) = Instance::new(mesh.0, &transform) {
            self.scene.instanced.instances.push(inst);
            self.scene.inst_material.push(material);
            self.scene.inst_object.push(object);
            self.instanced_triangles = self.instanced_triangles.saturating_add(tris);
        }
        self.objects += 1;
        Ok(object)
    }

    /// Instances added so far (emissive ones, stored flat, not counted).
    pub fn instance_count(&self) -> usize {
        self.scene.instanced.instances.len()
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

    /// Triangles the scene will show (instances count their mesh each).
    pub fn triangle_count(&self) -> usize {
        self.scene.positions.len().saturating_add(self.instanced_triangles)
    }

    /// Build the acceleration structure and the light table.
    pub fn build(mut self) -> Scene {
        let s = &mut self.scene;
        if s.materials.is_empty() {
            s.materials.push(Material::default().sanitized());
        }
        let last = s.materials.len() as u32 - 1;
        for m in s.tri_material.iter_mut().chain(s.inst_material.iter_mut()) {
            *m = (*m).min(last);
        }
        s.has_cutouts = s.materials.iter().any(Material::has_cutouts);
        s.has_shadow_skips = s.object_visibility.iter().any(|v| !v.shadows);
        s.accel = TriangleBvh::build(&s.positions);
        // Instanced geometry: a tree per shared mesh, one over the instances.
        if !s.shared.is_empty() {
            let meshes = s.shared.iter().map(|m| TriangleBvh::build(&m.positions)).collect();
            s.instanced = InstancedBvh::build(meshes, std::mem::take(&mut s.instanced.instances));
        }
        s.bounds = s.accel.bvh.bounds().union(instanced_bounds(&s.shared, &s.instanced));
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
