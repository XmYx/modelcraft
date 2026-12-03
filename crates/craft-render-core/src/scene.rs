//! The scene a render reads: triangles in world space, materials, lights and a camera.

use craft_render_bvh::{Aabb, Hit, Ray, TriangleBvh};
use craft_texture::Image;
use craft_texture::mip::{MipChain, MipLimits};
use glam::{Mat3A, Mat4, Vec2, Vec3, Vec3A};

use crate::camera::Camera;
use crate::hair::{CurveSet, FibreHit, HairParams, SharedCurves, leave_fibre};
pub use crate::light::{EmissiveTri, EnvMap, Light, LightSample, LightSampling, Lights};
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
}

impl Scene {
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
        let i = hit.prim as usize;
        let t = self.positions.get(i)?;
        let (p0, p1, p2) = (Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2]));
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
        let mut ns = match self.normals.get(i) {
            Some(n) => (Vec3A::from(n[0]) * w + Vec3A::from(n[1]) * hit.u + Vec3A::from(n[2]) * hit.v).normalize_or(ng),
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
        let triangles = if !self.has_cutouts && !self.has_shadow_skips {
            self.accel.occluded(ray)
        } else {
            // Any hit that blocks: the traversal visits each triangle at most once, so skipping
            // the ones that cast no shadow is bounded by the scene's size.
            self.accel.occluded_with(ray, |hit| {
                if self.has_shadow_skips && !self.visibility_of_triangle(hit.prim).shadows {
                    return false;
                }
                let opacity = self.opacity_at(hit);
                opacity >= 1.0
                    || (opacity > 0.0
                        && (crate::sampler::hash_combine(hit.prim, hit.u.to_bits() ^ hit.v.to_bits().rotate_left(16)) >> 8) as f32 / 16_777_216.0 < opacity)
            })
        };
        triangles || self.curves.iter().any(|c| c.occluded(ray))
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

/// Collects meshes, materials and lights, then builds the acceleration structure.
#[derive(Clone, Debug, Default)]
pub struct SceneBuilder {
    scene: Scene,
    objects: u32,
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
        s.accel = TriangleBvh::build(&s.positions);
        s.bounds = s.accel.bvh.bounds();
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
                s.lights.emissive.push(EmissiveTri { tri: i as u32, area, radiance: m.emission(), two_sided: m.emission_two_sided });
            }
        }
        let radius = if s.bounds.is_empty() { 1.0 } else { ((s.bounds.max - s.bounds.min).length() * 0.5).max(1e-3) };
        s.lights.build(&s.positions, radius);
        self.scene
    }
}
