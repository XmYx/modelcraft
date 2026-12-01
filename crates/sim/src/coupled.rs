//! Cloth that pushes rigid bodies: one solver that steps a rigid world and its cloths together.
//!
//! The two are coupled by splitting each step (a staggered, explicit scheme):
//! 1. the impulses the cloths gave the bodies during the last step are applied to the bodies;
//! 2. the rigid world steps;
//! 3. every cloth steps against the bodies as they moved over that step (where they were at its
//!    start and where they are at its end), and the scene's other colliders as the frame has them;
//! 4. each cloth's contact corrections, turned into impulses (vertex mass times the change of
//!    velocity), are summed per body with their moments, for step 1 of the next step.
//!
//! So a cloth lying on a body weighs on it, and a cloth that lands or drags on a body moves it.
//! Momentum passes between them one step late, which at simulation step sizes is far below what
//! a frame shows. Everything is deterministic: bodies and cloths are visited in a fixed order.

use std::sync::Arc;

use glam::Vec3;

use crate::cloth::{ClothSolver, ColliderMesh, ColliderProvider};
use crate::rigid::RigidWorld;
use crate::{SimError, Solver, StepContext};

/// Most cloths that push the bodies of one world.
pub const MAX_PUSHING_CLOTHS: usize = 16;

/// A cloth of a coupled world.
pub struct PushingCloth {
    pub solver: ClothSolver,
    /// The scene's colliders that are not bodies of the world, once a frame (as a lone cloth
    /// gets them). `None`: the bodies only.
    pub others: Option<ColliderProvider>,
}

struct Part {
    solver: ClothSolver,
    others: Option<ColliderProvider>,
    /// The bodies (indices into the world) this cloth collides with.
    bodies: Vec<usize>,
    /// The other colliders at the last frame and at this one.
    others_prev: Vec<ColliderMesh>,
    others_cur: Vec<ColliderMesh>,
}

/// A rigid world and the cloths that push its bodies. Writes the world's points, then each
/// cloth's, in the order given.
pub struct CoupledWorld {
    rigid: RigidWorld,
    parts: Vec<Part>,
    start_frame: f64,
    /// Per body: the impulse and moment owed from the last step.
    pending: Vec<(Vec3, Vec3)>,
    /// The bodies some cloth collides with.
    needed: Vec<bool>,
}

/// `t` of the way from `a` to `b`, point by point (`b` when they differ in size or are the same
/// mesh).
fn lerp_mesh(a: &ColliderMesh, b: &ColliderMesh, t: f32) -> ColliderMesh {
    if Arc::ptr_eq(&a.positions, &b.positions) || a.positions.len() != b.positions.len() || t >= 1.0 {
        return b.clone();
    }
    let positions = a.positions.iter().zip(b.positions.iter()).map(|(p, q)| p.lerp(*q, t)).collect();
    ColliderMesh { positions: Arc::new(positions), triangles: b.triangles.clone() }
}

impl CoupledWorld {
    /// Couple `rigid` with `cloths`, which run from `start_frame`. Each cloth collides with the
    /// bodies its settings name in `collide_with` (every body when the list is empty, none when
    /// it does not collide). Fails with more than [`MAX_PUSHING_CLOTHS`] cloths.
    pub fn new(rigid: RigidWorld, cloths: Vec<PushingCloth>, start_frame: f64) -> Result<CoupledWorld, SimError> {
        if cloths.len() > MAX_PUSHING_CLOTHS {
            return Err(SimError::Invalid(format!("at most {MAX_PUSHING_CLOTHS} cloths may push the bodies of one world")));
        }
        let ids = rigid.body_ids();
        let mut needed = vec![false; ids.len()];
        let parts = cloths
            .into_iter()
            .map(|mut c| {
                c.solver.drive_colliders();
                let s = c.solver.settings();
                let bodies: Vec<usize> = if s.collide {
                    ids.iter().enumerate().filter(|(_, id)| s.collide_with.is_empty() || s.collide_with.contains(id)).map(|(i, _)| i).collect()
                } else {
                    Vec::new()
                };
                for b in &bodies {
                    if let Some(n) = needed.get_mut(*b) {
                        *n = true;
                    }
                }
                Part { solver: c.solver, others: c.others, bodies, others_prev: Vec::new(), others_cur: Vec::new() }
            })
            .collect();
        Ok(CoupledWorld { pending: vec![(Vec3::ZERO, Vec3::ZERO); ids.len()], rigid, parts, start_frame, needed })
    }

    /// Where each cloth's points sit in the output, after the world's.
    pub fn cloth_ranges(&self) -> Vec<std::ops::Range<usize>> {
        let mut at = self.rigid.point_count();
        self.parts
            .iter()
            .map(|p| {
                let n = p.solver.point_count();
                at += n;
                at - n..at
            })
            .collect()
    }

    /// The active bodies' scene ids with the range of the output their points occupy.
    pub fn outputs(&self) -> Vec<(u64, std::ops::Range<usize>)> {
        self.rigid.outputs()
    }

    fn body_meshes(&self) -> Vec<Option<ColliderMesh>> {
        self.needed.iter().enumerate().map(|(i, n)| if *n { self.rigid.body_mesh(i) } else { None }).collect()
    }

    fn fetch_others(part: &mut Part, frame: f64, first: bool) {
        let Some(provider) = part.others.as_mut() else { return };
        let next = provider(frame);
        part.others_prev = if first { next.clone() } else { std::mem::take(&mut part.others_cur) };
        part.others_cur = next;
    }
}

impl Solver for CoupledWorld {
    fn point_count(&self) -> usize {
        self.rigid.point_count() + self.parts.iter().map(|p| p.solver.point_count()).sum::<usize>()
    }

    fn reset(&mut self, seed: u64) {
        self.rigid.reset(seed);
        let start = self.start_frame;
        for p in &mut self.parts {
            p.solver.reset(seed);
            Self::fetch_others(p, start, true);
        }
        self.pending.iter_mut().for_each(|x| *x = (Vec3::ZERO, Vec3::ZERO));
    }

    fn begin_frame(&mut self, frame: f64) {
        self.rigid.begin_frame(frame);
        for p in &mut self.parts {
            p.solver.begin_frame(frame);
            Self::fetch_others(p, frame, false);
        }
    }

    fn step(&mut self, ctx: &StepContext) {
        let before = self.body_meshes();
        for (i, (j, m)) in self.pending.iter_mut().enumerate() {
            self.rigid.apply_impulse(i, *j, *m);
            *j = Vec3::ZERO;
            *m = Vec3::ZERO;
        }
        self.rigid.step(ctx);
        let after = self.body_meshes();
        let a0 = ctx.substep as f32 / ctx.substeps.max(1) as f32;
        let a1 = ctx.alpha();
        for p in &mut self.parts {
            let mut prev = Vec::with_capacity(p.bodies.len() + p.others_cur.len());
            let mut cur = Vec::with_capacity(prev.capacity());
            let mut owner = Vec::with_capacity(p.bodies.len());
            for b in &p.bodies {
                if let (Some(Some(x)), Some(Some(y))) = (before.get(*b), after.get(*b)) {
                    prev.push(x.clone());
                    cur.push(y.clone());
                    owner.push(*b);
                }
            }
            for (k, c) in p.others_cur.iter().enumerate() {
                let o = p.others_prev.get(k).unwrap_or(c);
                prev.push(lerp_mesh(o, c, a0));
                cur.push(lerp_mesh(o, c, a1));
            }
            p.solver.set_step_colliders(prev, cur);
            p.solver.step(ctx);
            let impulses = p.solver.take_impulses();
            for (k, b) in owner.iter().enumerate() {
                if let (Some((j, m)), Some(slot)) = (impulses.get(k), self.pending.get_mut(*b)) {
                    slot.0 += *j;
                    slot.1 += *m;
                }
            }
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        self.rigid.write_points(out);
        let mut buf = Vec::new();
        for p in &self.parts {
            p.solver.write_points(&mut buf);
            out.extend_from_slice(&buf);
        }
    }

    /// The torn faces of every tearing cloth in its own range; zero everywhere else. Nothing
    /// when no cloth tears.
    fn write_attributes(&self, out: &mut Vec<Vec3>) -> bool {
        if self.parts.iter().all(|p| p.solver.settings().tear <= 0.0) {
            return false;
        }
        out.clear();
        out.resize(self.rigid.point_count(), Vec3::ZERO);
        let mut buf = Vec::new();
        for p in &self.parts {
            let n = p.solver.point_count();
            if p.solver.write_attributes(&mut buf) {
                buf.resize(n, Vec3::ZERO);
                out.extend_from_slice(&buf);
            } else {
                out.resize(out.len() + n, Vec3::ZERO);
            }
        }
        true
    }
}
