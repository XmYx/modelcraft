//! Instanced geometry: a two-level hierarchy.
//!
//! Each shared mesh keeps one bottom-level tree ([`TriangleBvh`]) in its own space; a top-level
//! [`Bvh`] holds the world-space boxes of the instances, each an affine placement of one mesh.
//! A ray that reaches an instance's leaf is moved into the mesh's space by the inverse transform
//! and traced through the mesh's tree. The direction is not renormalised, so the ray parameter
//! `t` means the same in both spaces and hits compare directly. This is the textbook scheme for
//! transformed and instanced primitives (Pharr, Jakob and Humphreys, *Physically Based
//! Rendering*, "Object Instancing"; Wald, Benthin and Slusallek, "A Simple and Practical Method
//! for Interactive Ray Tracing of Dynamic Scenes", 2003).
//!
//! Bounded: at most [`MAX_INSTANCES`] instances; instances do not nest, so a query runs at most
//! two traversals at once, each with its own fixed stack (the top tree's depth is capped like any
//! other tree's). Transforms that are not finite or not invertible are refused
//! ([`Instance::new`] returns `None`).

use glam::{Mat3A, Mat4, Vec3, Vec3A, Vec4};
use rayon::prelude::*;

use crate::{Aabb, Bvh, Hit, PrimInfo, Ray, TriangleBvh};

/// Most instances one two-level hierarchy holds.
pub const MAX_INSTANCES: usize = 1 << 22;

/// An affine transform as three rows of four (the bottom row of the 4×4 matrix is left out and
/// taken as `0 0 0 1`). The same bytes go to the GPU.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Affine34 {
    pub rows: [[f32; 4]; 3],
}

impl Affine34 {
    pub const IDENTITY: Affine34 = Affine34 { rows: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] };

    /// The top three rows of `m`, or `None` when they are not finite.
    pub fn from_mat4(m: &Mat4) -> Option<Affine34> {
        let rows = [m.row(0).to_array(), m.row(1).to_array(), m.row(2).to_array()];
        rows.iter().flatten().all(|v| v.is_finite()).then_some(Affine34 { rows })
    }

    pub fn to_mat4(&self) -> Mat4 {
        let [a, b, c] = self.rows;
        Mat4::from_cols_array(&[a[0], b[0], c[0], 0.0, a[1], b[1], c[1], 0.0, a[2], b[2], c[2], 0.0, a[3], b[3], c[3], 1.0])
    }

    fn linear(&self) -> Mat3A {
        let [a, b, c] = self.rows;
        Mat3A::from_cols(Vec3A::new(a[0], b[0], c[0]), Vec3A::new(a[1], b[1], c[1]), Vec3A::new(a[2], b[2], c[2]))
    }

    fn translation(&self) -> Vec3A {
        let [a, b, c] = self.rows;
        Vec3A::new(a[3], b[3], c[3])
    }

    /// The inverse, or `None` when the linear part is singular or the result is not finite.
    pub fn inverse(&self) -> Option<Affine34> {
        let m = self.linear();
        let det = m.determinant();
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let inv = m.inverse();
        let t = -(inv * self.translation());
        let (x, y, z) = (inv.x_axis, inv.y_axis, inv.z_axis);
        let rows = [[x.x, y.x, z.x, t.x], [x.y, y.y, z.y, t.y], [x.z, y.z, z.z, t.z]];
        rows.iter().flatten().all(|v| v.is_finite()).then_some(Affine34 { rows })
    }

    #[inline]
    pub fn point(&self, p: Vec3A) -> Vec3A {
        let q = p.extend(1.0);
        Vec3A::new(Vec4::from_array(self.rows[0]).dot(q), Vec4::from_array(self.rows[1]).dot(q), Vec4::from_array(self.rows[2]).dot(q))
    }

    #[inline]
    pub fn vector(&self, v: Vec3A) -> Vec3A {
        let q = v.extend(0.0);
        Vec3A::new(Vec4::from_array(self.rows[0]).dot(q), Vec4::from_array(self.rows[1]).dot(q), Vec4::from_array(self.rows[2]).dot(q))
    }

    /// The transpose of the linear part times `v`. Applied with the inverse transform, it takes
    /// a normal of the mesh's space to the world (unnormalised).
    #[inline]
    pub fn transpose_vector(&self, v: Vec3A) -> Vec3A {
        let [a, b, c] = self.rows;
        Vec3A::new(a[0], a[1], a[2]) * v.x + Vec3A::new(b[0], b[1], b[2]) * v.y + Vec3A::new(c[0], c[1], c[2]) * v.z
    }

    /// The box around `b` once transformed (empty when `b` is empty or a corner is not finite).
    pub fn transform_box(&self, b: &Aabb) -> Aabb {
        if b.is_empty() || !b.is_finite() {
            return Aabb::EMPTY;
        }
        let mut out = Aabb::EMPTY;
        for k in 0..8 {
            let c =
                Vec3A::new(if k & 1 == 0 { b.min.x } else { b.max.x }, if k & 2 == 0 { b.min.y } else { b.max.y }, if k & 4 == 0 { b.min.z } else { b.max.z });
            let p = self.point(c);
            if !p.is_finite() {
                return Aabb::EMPTY;
            }
            out.grow(p);
        }
        out
    }
}

/// One placement of a shared mesh: 100 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Instance {
    pub to_world: Affine34,
    pub to_local: Affine34,
    /// The mesh's index in [`InstancedBvh::meshes`].
    pub mesh: u32,
}

impl Instance {
    /// Mesh `mesh` placed by `to_world`, or `None` when the transform is not finite or cannot be
    /// inverted (such an instance would draw nothing sensible).
    pub fn new(mesh: u32, to_world: &Mat4) -> Option<Instance> {
        let to_world = Affine34::from_mat4(to_world)?;
        let to_local = to_world.inverse()?;
        Some(Instance { to_world, to_local, mesh })
    }
}

/// Shared meshes, their instances and the top-level tree over the instances.
#[derive(Clone, Debug, Default)]
pub struct InstancedBvh {
    /// One tree per shared mesh, in the mesh's own space.
    pub meshes: Vec<TriangleBvh>,
    /// The instances in the order they were given; [`Hit::inst`] indexes this list.
    pub instances: Vec<Instance>,
    /// The tree over the instances' world boxes; `tlas.prim_order` maps a leaf slot to an
    /// instance. Instances with an empty mesh are left out of it.
    pub tlas: Bvh,
}

impl InstancedBvh {
    /// Build the top-level tree. Instances past [`MAX_INSTANCES`] are dropped; instances of a
    /// mesh that does not exist are left out of the tree.
    pub fn build(meshes: Vec<TriangleBvh>, mut instances: Vec<Instance>) -> InstancedBvh {
        instances.truncate(MAX_INSTANCES);
        let prims: Vec<PrimInfo> = instances
            .par_iter()
            .map(|i| {
                let local = meshes.get(i.mesh as usize).map_or(Aabb::EMPTY, |m| m.bvh.bounds());
                let bounds = i.to_world.transform_box(&local);
                PrimInfo { bounds, centroid: bounds.centroid() }
            })
            .collect();
        let tlas = Bvh::build(&prims);
        InstancedBvh { meshes, instances, tlas }
    }

    /// Whether no instance can be hit.
    pub fn is_empty(&self) -> bool {
        self.tlas.is_empty()
    }

    pub fn bounds(&self) -> Aabb {
        self.tlas.bounds()
    }

    /// Triangles stored once per mesh.
    pub fn stored_triangle_count(&self) -> usize {
        self.meshes.iter().map(TriangleBvh::triangle_count).sum()
    }

    /// Triangles the instances show, counting each instance's mesh again.
    pub fn instanced_triangle_count(&self) -> usize {
        self.tlas
            .prim_order
            .iter()
            .filter_map(|i| self.instances.get(*i as usize))
            .map(|i| self.meshes.get(i.mesh as usize).map_or(0, TriangleBvh::triangle_count))
            .fold(0usize, usize::saturating_add)
    }

    /// Collapse every mesh's tree to the 8-wide form (see [`TriangleBvh::enable_wide`]).
    pub fn enable_wide(&mut self) {
        for m in &mut self.meshes {
            m.enable_wide();
        }
    }

    #[inline]
    fn local(inst: &Instance, ray: &Ray, tmax: f32) -> Ray {
        Ray { origin: inst.to_local.point(ray.origin), dir: inst.to_local.vector(ray.dir), tmin: ray.tmin, tmax }
    }

    /// The closest instanced hit accepted by `accept` inside the ray's interval.
    #[inline]
    pub fn intersect_with(&self, ray: &Ray, mut accept: impl FnMut(&Hit) -> bool) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        self.tlas.traverse(ray, |first, count, tmax| {
            for slot in first as usize..first as usize + count as usize {
                let Some(&idx) = self.tlas.prim_order.get(slot) else { break };
                let Some(inst) = self.instances.get(idx as usize) else { continue };
                let Some(mesh) = self.meshes.get(inst.mesh as usize) else { continue };
                let local = InstancedBvh::local(inst, ray, *tmax);
                if let Some(h) = mesh.intersect_with(&local, |h| accept(&Hit { inst: idx, ..*h })) {
                    *tmax = h.t;
                    best = Some(Hit { inst: idx, ..h });
                }
            }
            false
        });
        best
    }

    #[inline]
    pub fn intersect(&self, ray: &Ray) -> Option<Hit> {
        self.intersect_with(ray, |_| true)
    }

    /// Whether an instanced hit accepted by `blocks` lies inside the ray's interval.
    #[inline]
    pub fn occluded_with(&self, ray: &Ray, mut blocks: impl FnMut(&Hit) -> bool) -> bool {
        let mut found = false;
        self.tlas.traverse(ray, |first, count, tmax| {
            for slot in first as usize..first as usize + count as usize {
                let Some(&idx) = self.tlas.prim_order.get(slot) else { break };
                let Some(inst) = self.instances.get(idx as usize) else { continue };
                let Some(mesh) = self.meshes.get(inst.mesh as usize) else { continue };
                if mesh.occluded_with(&InstancedBvh::local(inst, ray, *tmax), |h| blocks(&Hit { inst: idx, ..*h })) {
                    found = true;
                    return true;
                }
            }
            false
        });
        found
    }

    #[inline]
    pub fn occluded(&self, ray: &Ray) -> bool {
        self.occluded_with(ray, |_| true)
    }

    /// The world-space corners of triangle `prim` of instance `inst`.
    pub fn world_triangle(&self, inst: u32, prim: u32, local: &[[Vec3; 3]]) -> Option<[Vec3; 3]> {
        let i = self.instances.get(inst as usize)?;
        let t = local.get(prim as usize)?;
        Some(t.map(|p| Vec3::from(i.to_world.point(Vec3A::from(p)))))
    }
}
