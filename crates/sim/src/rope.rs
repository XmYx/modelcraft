//! Ropes: a spline's points simulated as a chain.
//!
//! Each polyline of the spline (as drawn) is a chain of points with a distance constraint
//! between neighbours (stretch) and between every second point (bend), projected like the
//! cloth's constraints ([`crate::cloth`]): predict from velocity and forces, move the points to
//! meet the constraints with a strength from their stiffness, push out of the colliders, take
//! the velocity from the change. Either end can be pinned where it starts; pinned ends follow a
//! moving object when one is named. The points are spheres of `thickness` against the
//! colliders' triangles, with friction.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::cloth::{ColliderMesh, ColliderProvider, closest_on_triangle};
use crate::forces::ForceSet;
use crate::hash::SpatialHash;
use crate::{MAX_POINTS, SimError, Solver, StepContext};

/// Most chains in one rope (a spline's segments).
pub const MAX_CHAINS: usize = 4096;

/// The settings of one rope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RopeSettings {
    /// How stiff the rope is against stretching, 0 to 1 (1: it keeps its length).
    pub stretch: f32,
    /// How stiff it is against bending, 0 (a chain) to 1 (a rod).
    pub bend: f32,
    /// Speed lost per second.
    pub damping: f32,
    pub gravity: [f32; 3],
    /// Hold the first point of each chain where it starts.
    pub pin_start: bool,
    /// Hold the last point of each chain where it starts.
    #[serde(default)]
    pub pin_end: bool,
    /// The scene object id of an object the pinned ends follow.
    #[serde(default)]
    pub pin_follow: Option<u64>,
    /// Collide with the scene's meshes (the listed ones, or every visible mesh).
    pub collide: bool,
    #[serde(default)]
    pub collide_with: Vec<u64>,
    /// The rope's radius in collisions, metres.
    pub thickness: f32,
    /// Friction against colliders, 0 to 2.
    pub friction: f32,
    /// Constraint passes per substep.
    pub iterations: u32,
}

impl Default for RopeSettings {
    fn default() -> Self {
        RopeSettings {
            stretch: 1.0,
            bend: 0.1,
            damping: 0.3,
            gravity: [0.0, -9.81, 0.0],
            pin_start: true,
            pin_end: false,
            pin_follow: None,
            collide: true,
            collide_with: Vec::new(),
            thickness: 0.02,
            friction: 0.4,
            iterations: 8,
        }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl RopeSettings {
    pub fn sanitize(&mut self) {
        let d = RopeSettings::default();
        self.stretch = fin(self.stretch, 0.0, 1.0, d.stretch);
        self.bend = fin(self.bend, 0.0, 1.0, d.bend);
        self.damping = fin(self.damping, 0.0, 100.0, d.damping);
        self.gravity = self.gravity.map(|g| fin(g, -1000.0, 1000.0, 0.0));
        self.thickness = fin(self.thickness, 1e-4, 10.0, d.thickness);
        self.friction = fin(self.friction, 0.0, 2.0, d.friction);
        self.iterations = self.iterations.clamp(1, 64);
        self.collide_with.sort_unstable();
        self.collide_with.dedup();
        self.collide_with.truncate(1024);
    }
}

/// The rope to simulate.
pub struct RopeDesc {
    /// Each chain's points in world space at the start frame.
    pub chains: Vec<Vec<Vec3>>,
    pub settings: RopeSettings,
    /// The pinned ends' motion: per frame from the start, the followed object's world matrix
    /// relative to where it was at the start (empty: the pins stay put).
    pub pin_motion: Vec<Mat4>,
    pub start_frame: f64,
}

/// A rope ready to bake: it writes every chain's points, chain after chain.
pub struct RopeSolver {
    desc: RopeDesc,
    rest: Vec<Vec3>,
    x: Vec<Vec3>,
    v: Vec<Vec3>,
    p: Vec<Vec3>,
    pinned: Vec<bool>,
    /// (a, b, rest length, is a bend link)
    links: Vec<(u32, u32, f32, bool)>,
    frame: usize,
    time: f32,
    seed: u32,
    provider: Option<ColliderProvider>,
    colliders: Vec<ColliderMesh>,
    coll_hash: SpatialHash,
    coll_tris: Vec<(u32, u32)>,
    forces: ForceSet,
}

/// How much of a constraint's error one pass removes, for a stiffness from 0 to 1 at a
/// frequency `hz` (1: all of it).
fn strength(stiffness: f32, hz: f32, dt: f32) -> f32 {
    if stiffness >= 0.999 {
        return 1.0;
    }
    let omega = (std::f32::consts::TAU * hz * stiffness * stiffness).max(1.0);
    let o2 = omega * omega * dt * dt;
    o2 / (o2 + 1.0)
}

impl RopeSolver {
    pub fn new(mut desc: RopeDesc, provider: Option<ColliderProvider>) -> Result<RopeSolver, SimError> {
        desc.settings.sanitize();
        if desc.chains.len() > MAX_CHAINS {
            return Err(SimError::Invalid(format!("a rope has at most {MAX_CHAINS} pieces")));
        }
        let total: usize = desc.chains.iter().map(Vec::len).sum();
        if total == 0 || total > MAX_POINTS {
            return Err(SimError::Invalid(format!("a rope has 1 to {MAX_POINTS} points, not {total}")));
        }
        if desc.chains.iter().flatten().any(|p| !p.is_finite()) {
            return Err(SimError::Invalid("the rope has a point that is not a finite position".into()));
        }
        let mut rest = Vec::with_capacity(total);
        let mut pinned = Vec::with_capacity(total);
        let mut links = Vec::new();
        for chain in &desc.chains {
            let base = rest.len() as u32;
            let n = chain.len();
            for (k, q) in chain.iter().enumerate() {
                rest.push(*q);
                pinned.push((k == 0 && desc.settings.pin_start) || (k + 1 == n && desc.settings.pin_end && n > 1));
            }
            for k in 0..n.saturating_sub(1) {
                links.push((base + k as u32, base + k as u32 + 1, chain[k].distance(chain[k + 1]), false));
            }
            for k in 0..n.saturating_sub(2) {
                links.push((base + k as u32, base + k as u32 + 2, chain[k].distance(chain[k + 2]), true));
            }
        }
        links.retain(|l| l.2 > 1e-7);
        let n = rest.len();
        Ok(RopeSolver {
            x: rest.clone(),
            v: vec![Vec3::ZERO; n],
            p: rest.clone(),
            rest,
            pinned,
            links,
            frame: 0,
            time: 0.0,
            seed: 0,
            provider,
            colliders: Vec::new(),
            coll_hash: SpatialHash::new(1.0),
            coll_tris: Vec::new(),
            forces: ForceSet::default(),
            desc,
        })
    }

    /// Let the scene's force objects act on the rope.
    pub fn set_forces(&mut self, mut forces: ForceSet) {
        forces.tracks.truncate(crate::forces::MAX_FORCES);
        self.forces = forces;
    }

    fn pin_target(&self, i: usize, alpha: f32) -> Vec3 {
        let motion = &self.desc.pin_motion;
        if motion.is_empty() {
            return self.rest[i];
        }
        let at = |k: usize| motion.get(k.min(motion.len() - 1)).copied().unwrap_or(Mat4::IDENTITY).transform_point3(self.rest[i]);
        at(self.frame.saturating_sub(1)).lerp(at(self.frame), alpha)
    }

    fn update_colliders(&mut self, frame: f64) {
        let Some(provider) = self.provider.as_mut() else { return };
        self.colliders = provider(frame);
        self.coll_tris.clear();
        let r = self.desc.settings.thickness;
        self.coll_hash = SpatialHash::new((r * 8.0).max(1e-3));
        for (m, mesh) in self.colliders.iter().enumerate() {
            for (t, tri) in mesh.triangles.iter().enumerate() {
                if self.coll_tris.len() >= crate::cloth::MAX_COLLIDER_TRIANGLES {
                    break;
                }
                let (Some(a), Some(b), Some(c)) = (mesh.positions.get(tri[0] as usize), mesh.positions.get(tri[1] as usize), mesh.positions.get(tri[2] as usize))
                else {
                    continue;
                };
                self.coll_hash.insert_box(self.coll_tris.len() as u32, a.min(*b).min(*c) - Vec3::splat(r), a.max(*b).max(*c) + Vec3::splat(r));
                self.coll_tris.push((m as u32, t as u32));
            }
        }
        self.coll_hash.finish();
    }

    fn collide(&mut self) {
        if !self.desc.settings.collide || self.coll_tris.is_empty() {
            return;
        }
        let (r, mu) = (self.desc.settings.thickness, self.desc.settings.friction);
        let mut hits: Vec<u32> = Vec::new();
        for i in 0..self.p.len() {
            if self.pinned[i] {
                continue;
            }
            hits.clear();
            self.coll_hash.query(self.p[i], r, |k| hits.push(k));
            hits.sort_unstable();
            hits.dedup();
            for k in &hits {
                let Some((m, t)) = self.coll_tris.get(*k as usize).copied() else { continue };
                let Some(mesh) = self.colliders.get(m as usize) else { continue };
                let Some(tri) = mesh.triangles.get(t as usize) else { continue };
                let (Some(a), Some(b), Some(c)) = (mesh.positions.get(tri[0] as usize), mesh.positions.get(tri[1] as usize), mesh.positions.get(tri[2] as usize))
                else {
                    continue;
                };
                let n = (*b - *a).cross(*c - *a).normalize_or_zero();
                if n == Vec3::ZERO {
                    continue;
                }
                let side = if (self.x[i] - *a).dot(n) >= 0.0 { n } else { -n };
                let (q, _) = closest_on_triangle(self.p[i], *a, *b, *c);
                let d = (self.p[i] - q).dot(side);
                if d < r && (self.p[i] - q).length() < r * 2.0 {
                    self.p[i] += side * (r - d);
                    // Friction: lose part of the motion along the surface this step.
                    let moved = self.p[i] - self.x[i];
                    let tangent = moved - side * moved.dot(side);
                    self.p[i] -= tangent * mu.min(1.0) * 0.5;
                }
            }
        }
    }

    /// The largest relative change of a stretch link from its rest length (for tests).
    pub fn max_stretch(&self) -> f32 {
        self.links
            .iter()
            .filter(|l| !l.3)
            .map(|(a, b, rest, _)| ((self.x[*a as usize] - self.x[*b as usize]).length() - rest).abs() / rest)
            .fold(0.0, f32::max)
    }
}

impl Solver for RopeSolver {
    fn point_count(&self) -> usize {
        self.rest.len()
    }

    fn reset(&mut self, seed: u64) {
        self.x.clone_from(&self.rest);
        self.p.clone_from(&self.rest);
        self.v.iter_mut().for_each(|v| *v = Vec3::ZERO);
        self.frame = 0;
        self.time = 0.0;
        self.seed = (seed ^ (seed >> 32)) as u32;
        let start = self.desc.start_frame;
        self.update_colliders(start);
    }

    fn begin_frame(&mut self, frame: f64) {
        self.frame += 1;
        self.update_colliders(frame);
    }

    fn step(&mut self, ctx: &StepContext) {
        let dt = ctx.dt;
        self.time += dt;
        let s = self.desc.settings.clone();
        let g = Vec3::from_array(s.gravity);
        let damp = (-s.damping * dt).exp();
        let forces = self.forces.at(self.frame.saturating_sub(1), ctx.alpha());
        for i in 0..self.x.len() {
            if self.pinned[i] {
                self.v[i] = Vec3::ZERO;
                self.p[i] = self.pin_target(i, ctx.alpha());
                continue;
            }
            let a = g + ForceSet::sum(&forces, self.x[i], self.v[i], self.time, self.seed);
            self.v[i] = ((self.v[i] + a * dt) * damp).clamp_length_max(300.0);
            self.p[i] = self.x[i] + self.v[i] * dt;
        }
        let (k_stretch, k_bend) = (strength(s.stretch, 300.0, dt), strength(s.bend, 60.0, dt));
        for _ in 0..s.iterations {
            for (a, b, rest, is_bend) in &self.links {
                let (a, b) = (*a as usize, *b as usize);
                let (wa, wb) = (if self.pinned[a] { 0.0 } else { 1.0 }, if self.pinned[b] { 0.0 } else { 1.0 });
                let w = wa + wb;
                if w == 0.0 {
                    continue;
                }
                let d = self.p[a] - self.p[b];
                let len = d.length();
                if len < 1e-9 {
                    continue;
                }
                let c = len - rest;
                // A bend link only resists folding (being pulled shorter than its rest).
                if *is_bend && (c > 0.0 || s.bend <= 0.0) {
                    continue;
                }
                let k = if *is_bend { k_bend } else { k_stretch };
                let corr = d / len * (c / w * k);
                self.p[a] -= corr * wa;
                self.p[b] += corr * wb;
            }
        }
        self.collide();
        for i in 0..self.x.len() {
            if !self.p[i].is_finite() {
                self.p[i] = self.x[i];
                self.v[i] = Vec3::ZERO;
            }
            if !self.pinned[i] {
                self.v[i] = (self.p[i] - self.x[i]) / dt.max(1e-9);
            }
            self.x[i] = self.p[i];
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        out.clear();
        out.extend_from_slice(&self.x);
    }
}
