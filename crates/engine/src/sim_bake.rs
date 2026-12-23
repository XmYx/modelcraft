//! Baking simulations: reading a solver's input from the scene, running it, storing the caches.
//!
//! A bake has three parts so that the middle one can run on another thread with the scene
//! untouched: [`prepare`] reads the scene into a [`BakeJob`] (plain data), [`BakeJob::run`]
//! simulates and reports progress through an [`Observer`] that may cancel, and the `bake`
//! command stores the [`BakeResult`] as caches in one undo step. [`Document::bake_sim`] does all
//! three, and an app that wants a progress bar runs the middle part itself and hands the result
//! to [`Document::store_bake`].

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use modelcraft_scene::attr::FORCE_STRENGTH;
use modelcraft_scene::{Evaluator, ObjectId, ObjectKind, Scene, StepOp};
use modelcraft_sim::cloth::{ClothDesc, ClothSettings, ClothSolver, ColliderMesh, ColliderProvider};
use modelcraft_sim::coupled::{CoupledWorld, PushingCloth};
use modelcraft_sim::forces::{Affects, ForceSet, ForceSettings, ForceTrack, MAX_FORCES};
use modelcraft_sim::liquid::{LiquidDesc, LiquidSettings, LiquidSolver};
use modelcraft_sim::particles::{EmitterGeometry, EmitterKind, ParticleDesc, ParticleSettings, ParticleSolver};
use modelcraft_sim::rigid::{BodyDesc, BodyRole, RigidSettings, RigidWorld, WorldDesc};
use modelcraft_sim::rope::{RopeDesc, RopeSettings, RopeSolver};
use modelcraft_sim::{BakeConfig, FrameCache, Observer, SimError, SimKind, SimObject, SimTiming, bake};

use crate::command::{Command, Outcome};
use crate::document::{Document, EngineError};
use crate::sim::SimCommand;

/// A bake's work: the caches, one per simulated object, and the attributes of each, in the same
/// order (missing at the end: none).
type Work = Box<dyn FnOnce(&mut dyn Observer) -> Result<(Vec<FrameCache>, Vec<Option<FrameCache>>), SimError> + Send>;

/// Everything a bake needs, read from the scene. Holds no reference to it.
pub struct BakeJob {
    /// The simulation object the user baked.
    pub target: ObjectId,
    pub timing: SimTiming,
    pub seed: u64,
    /// The objects that get a cache, in the order `run` returns them.
    sims: Vec<ObjectId>,
    work: Work,
    /// Settings shared by every body of a rigid world: gravity and ground.
    world: Option<([f32; 3], Option<f32>)>,
    /// A smoke's grid.
    grid: Option<modelcraft_sim::smoke::Grid>,
}

/// A finished bake, waiting to be stored.
pub struct BakeResult {
    pub target: ObjectId,
    pub timing: SimTiming,
    pub seed: u64,
    sims: Vec<ObjectId>,
    caches: Vec<FrameCache>,
    /// Per-point attributes of each object (particles, torn cloth), in the order of `sims`.
    attributes: Vec<Option<FrameCache>>,
    world: Option<([f32; 3], Option<f32>)>,
    grid: Option<modelcraft_sim::smoke::Grid>,
}

impl BakeJob {
    /// How many objects this bake will cache.
    pub fn objects(&self) -> usize {
        self.sims.len()
    }

    /// Simulate. Safe to call on another thread.
    pub fn run(self, observer: &mut dyn Observer) -> Result<BakeResult, SimError> {
        let (caches, attributes) = (self.work)(observer)?;
        Ok(BakeResult { target: self.target, timing: self.timing, seed: self.seed, sims: self.sims, caches, attributes, world: self.world, grid: self.grid })
    }
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn sim_error(e: SimError) -> EngineError {
    EngineError::Invalid(e.to_string())
}

/// Read a bake of the simulation object `target` from the scene.
pub fn prepare(doc: &Document, target: ObjectId) -> Result<BakeJob, EngineError> {
    let sim = match doc.scene.get(target).map(|o| &o.kind) {
        Some(ObjectKind::Sim { sim }) => sim.clone(),
        Some(_) => return invalid(format!("object {} is not a simulation", target.0)),
        None => return Err(modelcraft_scene::SceneError::NoObject(target).into()),
    };
    sim.timing.validate().map_err(sim_error)?;
    match &sim.kind {
        SimKind::Cache => invalid("this cache came from a file: there is nothing to bake"),
        SimKind::Rigid(settings) => prepare_rigid(doc, target, &sim, settings),
        SimKind::Cloth(_) | SimKind::Soft(_) if couples(doc, target) => {
            // A cloth that pushes bodies bakes with their world, under the world's settings.
            let world = rigid_sims(doc).into_iter().find_map(|(_, _, s)| match &s.kind {
                SimKind::Rigid(r) => Some(r.clone()),
                _ => None,
            });
            prepare_rigid(doc, target, &sim, &world.unwrap_or_default())
        }
        SimKind::Cloth(settings) | SimKind::Soft(settings) => prepare_cloth(doc, target, &sim, settings),
        SimKind::Particles(settings) => prepare_particles(doc, target, &sim, settings),
        SimKind::Liquid(settings) => prepare_liquid(doc, target, &sim, settings),
        SimKind::Rope(settings) => prepare_rope(doc, target, &sim, settings),
        SimKind::Smoke(settings) => prepare_smoke(doc, target, &sim, settings),
        SimKind::Force(_) => invalid("a force has nothing to bake: bake the particles, cloth, hair or rigid bodies it acts on"),
    }
}

/// Which simulations a force acts on, for picking the forces of a bake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    Particles,
    Cloth,
    Hair,
    Rigid,
}

impl Takes {
    fn wants(self, a: &Affects) -> bool {
        match self {
            Takes::Particles => a.particles,
            Takes::Cloth => a.cloth,
            Takes::Hair => a.hair,
            Takes::Rigid => a.rigid,
        }
    }
}

/// The visible force objects that act on `takes`, at most [`MAX_FORCES`], in scene order.
fn force_objects(scene: &Scene, takes: Takes) -> Vec<(ObjectId, ForceSettings)> {
    scene
        .objects()
        .iter()
        .filter(|o| scene.visible(o.id))
        .filter_map(|o| match &o.kind {
            ObjectKind::Sim { sim } => match &sim.kind {
                SimKind::Force(f) if takes.wants(&f.affects) => Some((o.id, *f)),
                _ => None,
            },
            _ => None,
        })
        .take(MAX_FORCES)
        .collect()
}

/// The force objects acting on `takes` over `timing`: each one's world matrix sampled at every
/// frame of the run (once for a force that does not move).
pub fn force_set(scene: &Scene, takes: Takes, timing: SimTiming) -> ForceSet {
    let tracks = force_objects(scene, takes)
        .into_iter()
        .map(|(id, settings)| {
            let motion = if scene.moves(id) {
                (0..timing.frame_count()).map(|i| scene.world_matrix_at(id, timing.frame_of(i))).collect()
            } else {
                vec![scene.world_matrix_at(id, timing.start_frame)]
            };
            // A keyed strength is sampled at every frame, like the motion.
            let strengths = if scene.anim.curve(id, FORCE_STRENGTH).is_some() {
                (0..timing.frame_count()).map(|i| strength_at(scene, id, settings, timing.frame_of(i))).collect()
            } else {
                Vec::new()
            };
            ForceTrack { settings, motion, strengths }
        })
        .collect();
    ForceSet { tracks }
}

/// A force's strength at `frame`: its key curve there, or its setting.
fn strength_at(scene: &Scene, id: ObjectId, settings: ForceSettings, frame: f64) -> f32 {
    scene.anim.value_at(id, FORCE_STRENGTH, frame).map_or(settings.strength, |v| v as f32)
}

/// A hash of the force objects acting on `takes`: their settings and where they are at the start
/// and the end of `timing`. A cache baked under another hash is stale.
pub fn forces_key(scene: &Scene, takes: Takes, timing: SimTiming) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x0100_0000_01b3);
    for (id, f) in force_objects(scene, takes) {
        mix(id.0);
        for b in serde_json::to_string(&f).unwrap_or_default().bytes() {
            mix(u64::from(b));
        }
        if scene.anim.curve(id, FORCE_STRENGTH).is_some() {
            for k in 0..timing.frame_count() {
                mix(u64::from(strength_at(scene, id, f, timing.frame_of(k)).to_bits()));
            }
        }
        for frame in [timing.start_frame, timing.end_frame] {
            for v in scene.world_matrix_at(id, frame).to_cols_array() {
                mix(u64::from(v.to_bits()));
            }
        }
    }
    h
}

/// What a cloth or particle cache is baked with: its own settings and the forces on it.
pub fn solo_key(scene: &Scene, sim: &SimObject) -> u64 {
    let forces = match sim.kind {
        SimKind::Cloth(_) | SimKind::Soft(_) | SimKind::Rope(_) => forces_key(scene, Takes::Cloth, sim.timing),
        SimKind::Particles(_) | SimKind::Liquid(_) | SimKind::Smoke(_) => forces_key(scene, Takes::Particles, sim.timing),
        _ => 0,
    };
    (sim.settings_key() ^ forces.rotate_left(7)) | 1
}

/// The rigid simulations of the scene whose mesh is visible: (simulation object, mesh, settings).
fn rigid_sims(doc: &Document) -> Vec<(ObjectId, ObjectId, Arc<SimObject>)> {
    doc.scene
        .objects()
        .iter()
        .filter_map(|o| match (&o.kind, o.parent) {
            (ObjectKind::Sim { sim }, Some(mesh)) if matches!(sim.kind, SimKind::Rigid(_)) && doc.scene.visible(o.id) => Some((o.id, mesh, sim.clone())),
            _ => None,
        })
        .filter(|(_, mesh, _)| matches!(doc.scene.get(*mesh).map(|m| &m.kind), Some(ObjectKind::Mesh { .. })))
        .collect()
}

/// Whether the scene has an active rigid body, which a cloth could push.
fn has_active_body(doc: &Document) -> bool {
    rigid_sims(doc).iter().any(|(_, _, s)| matches!(&s.kind, SimKind::Rigid(r) if r.role == BodyRole::Active))
}

/// The visible cloths and soft bodies set to push rigid bodies, on a mesh: (simulation, mesh,
/// settings). Empty when there is no active body to push.
fn pushing_cloths(doc: &Document) -> Vec<(ObjectId, ObjectId, Arc<SimObject>)> {
    if !has_active_body(doc) {
        return Vec::new();
    }
    doc.scene
        .objects()
        .iter()
        .filter_map(|o| match (&o.kind, o.parent) {
            (ObjectKind::Sim { sim }, Some(mesh)) if doc.scene.visible(o.id) => match &sim.kind {
                SimKind::Cloth(c) | SimKind::Soft(c) if c.push && c.collide => Some((o.id, mesh, sim.clone())),
                _ => None,
            },
            _ => None,
        })
        .filter(|(_, mesh, _)| matches!(doc.scene.get(*mesh).map(|m| &m.kind), Some(ObjectKind::Mesh { .. })))
        .collect()
}

/// Whether the cloth `id` bakes with the rigid world because it pushes its bodies.
fn couples(doc: &Document, id: ObjectId) -> bool {
    pushing_cloths(doc).iter().any(|(c, ..)| *c == id)
}

/// A hash of everything the bake of the rigid world depends on: every rigid body's settings, with
/// the timing and seed, and the cloths that push the bodies with the forces on them. A cache
/// baked under another hash is stale.
pub fn rigid_world_key(doc: &Document) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut timing = None;
    for (id, mesh, s) in rigid_sims(doc) {
        timing.get_or_insert(s.timing);
        for x in [id.0, mesh.0, s.settings_key()] {
            h = (h ^ x).wrapping_mul(0x0100_0000_01b3);
        }
    }
    if let Some(t) = timing {
        h ^= forces_key(&doc.scene, Takes::Rigid, t).rotate_left(11);
        let pushers = pushing_cloths(doc);
        for (id, mesh, s) in &pushers {
            for x in [id.0, mesh.0, s.settings_key()] {
                h = (h ^ x).wrapping_mul(0x0100_0000_01b3);
            }
        }
        if !pushers.is_empty() {
            h ^= forces_key(&doc.scene, Takes::Cloth, t).rotate_left(23);
        }
    }
    h | 1
}

fn prepare_rigid(doc: &Document, target: ObjectId, sim: &SimObject, world_settings: &RigidSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let sims = rigid_sims(doc);
    let pushers = pushing_cloths(doc);
    if !sims.iter().any(|(id, ..)| *id == target) && !pushers.iter().any(|(id, ..)| *id == target) {
        return invalid("the body is hidden or its mesh is not a mesh object");
    }
    // The scene at the start frame with every simulation switched off, so the bodies start from
    // the shapes of their own meshes.
    let mut scene = doc.scene.clone();
    let all_sims: Vec<ObjectId> = scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Sim { .. })).map(|o| o.id).collect();
    for id in all_sims {
        scene.edit(id)?.visible = false;
    }
    scene.set_frame(timing.start_frame);
    let mut ev = Evaluator::new();
    let frames = timing.frame_count();
    let mut bodies = Vec::with_capacity(sims.len());
    // Per active body: its mesh id, the matrix back to the mesh's own space, the object that caches it.
    let mut outputs: Vec<(u64, Mat4, ObjectId)> = Vec::new();
    for (sim_id, mesh_id, so) in &sims {
        let SimKind::Rigid(settings) = &so.kind else { continue };
        let mesh = ev.evaluate(&scene, *mesh_id).mesh;
        let m0 = scene.world_matrix(*mesh_id);
        let inv = m0.inverse();
        if mesh.vertex_count() == 0 || !m0.is_finite() || !inv.is_finite() {
            return invalid(format!("object {} has no points, or a transform that cannot be undone", mesh_id.0));
        }
        let points: Vec<Vec3> = mesh.positions().iter().map(|p| m0.transform_point3(*p)).collect();
        let triangles = mesh.triangulate().0;
        let motion = if settings.role == BodyRole::Passive && scene.moves(*mesh_id) {
            (0..frames).map(|i| scene.world_matrix_at(*mesh_id, timing.frame_of(i)) * inv).collect()
        } else {
            Vec::new()
        };
        let mut s = settings.clone();
        // The world's settings are the baked body's.
        s.gravity = world_settings.gravity;
        s.ground = world_settings.ground;
        s.sanitize();
        if s.role == BodyRole::Active {
            outputs.push((mesh_id.0, inv, *sim_id));
        }
        bodies.push(BodyDesc { id: mesh_id.0, points, triangles, settings: s, motion });
    }
    if outputs.is_empty() {
        return invalid("the scene has no active rigid body to simulate");
    }
    let gravity = Vec3::from_array(world_settings.gravity);
    let ground = world_settings.ground;
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    let desc = WorldDesc { gravity, ground, bodies };
    let forces = force_set(&doc.scene, Takes::Rigid, timing);
    let mut sim_ids: Vec<ObjectId> = outputs.iter().map(|(_, _, s)| *s).collect();
    // Cloths that push the bodies step with them. Each collides with the live bodies, and with the
    // scene's other meshes as a lone cloth would (with the world's bodies and the pushing cloths
    // switched off there, as they are live here).
    let body_meshes: Vec<ObjectId> = sims.iter().map(|(_, m, _)| *m).collect();
    let pusher_meshes: Vec<ObjectId> = pushers.iter().map(|(_, m, _)| *m).collect();
    let live: Vec<ObjectId> = sims.iter().map(|(id, ..)| *id).chain(pushers.iter().map(|(id, ..)| *id)).collect();
    let mut cloths = Vec::with_capacity(pushers.len());
    for (pid, _, so) in &pushers {
        let (SimKind::Cloth(cs) | SimKind::Soft(cs)) = &so.kind else { continue };
        let mut input = cloth_input(doc, *pid, cs, timing)?;
        input.colliders.retain(|id| !body_meshes.contains(id) && !pusher_meshes.contains(id));
        let scene = if input.colliders.is_empty() { None } else { Some(rest_scene(doc, timing.start_frame, |id| live.contains(&id))?) };
        sim_ids.push(*pid);
        cloths.push((input, scene));
    }
    let cloth_forces = force_set(&doc.scene, Takes::Cloth, timing);
    let work: Work = Box::new(move |observer| {
        let mut world = RigidWorld::new(desc)?;
        world.set_forces(forces);
        let ranges = world.outputs();
        // The points of the whole bake, where each pushing cloth's points sit in them and how to
        // take them back to its mesh's space, and the attributes beside them.
        let (whole, attributes, cloth_parts) = if cloths.is_empty() {
            (bake(&mut world, &cfg, observer)?, None, Vec::new())
        } else {
            let mut parts = Vec::with_capacity(cloths.len());
            let mut backs = Vec::with_capacity(cloths.len());
            for (input, scene) in cloths {
                let mut solver = ClothSolver::new(input.desc, None)?;
                solver.set_forces(cloth_forces.clone());
                let others: Option<ColliderProvider> = scene.map(|scene| {
                    let mut c = Colliders { scene, ev: Evaluator::new(), ids: input.colliders, cache: HashMap::new() };
                    Box::new(move |frame| c.at(frame)) as ColliderProvider
                });
                backs.push((input.inv, input.settings.tear > 0.0));
                parts.push(PushingCloth { solver, others });
            }
            let mut coupled = CoupledWorld::new(world, parts, cfg.timing.start_frame)?;
            let spans = coupled.cloth_ranges();
            let (whole, attributes) = modelcraft_sim::bake_with_attributes(&mut coupled, &cfg, observer)?;
            (whole, attributes, backs.into_iter().zip(spans).collect::<Vec<_>>())
        };
        // Split the points into one cache per object, back in each mesh's own space.
        let split = |range: std::ops::Range<usize>, inv: Option<Mat4>, from: &FrameCache| -> Result<FrameCache, SimError> {
            let mut cache = FrameCache::new(from.fps, from.start, from.step, range.len());
            let mut local: Vec<Vec3> = Vec::with_capacity(range.len());
            for f in 0..from.frames() {
                let frame = from.frame(f).and_then(|fr| fr.get(range.clone())).unwrap_or_default();
                local.clear();
                local.extend(frame.iter().map(|p| inv.map_or(*p, |m| m.transform_point3(*p))));
                cache.push(&local, usize::MAX)?;
            }
            Ok(cache)
        };
        let mut caches = Vec::with_capacity(outputs.len() + cloth_parts.len());
        let mut attrs = vec![None; outputs.len()];
        for (mesh_id, inv, _) in &outputs {
            let range = ranges.iter().find(|(id, _)| id == mesh_id).map(|(_, r)| r.clone()).unwrap_or(0..0);
            caches.push(split(range, Some(*inv), &whole)?);
        }
        for ((inv, tears), range) in cloth_parts {
            caches.push(split(range.clone(), Some(inv), &whole)?);
            attrs.push(match (&attributes, tears) {
                (Some(a), true) => Some(split(range, None, a)?),
                _ => None,
            });
        }
        Ok((caches, attrs))
    });
    Ok(BakeJob { target, timing, seed: sim.seed, sims: sim_ids, work, world: Some((world_settings.gravity, ground)), grid: None })
}

/// The scene at `frame` with the given simulations switched off, for reading rest shapes.
pub(crate) fn rest_scene(doc: &Document, frame: f64, hide: impl Fn(ObjectId) -> bool) -> Result<Scene, EngineError> {
    let mut scene = doc.scene.clone();
    let sims: Vec<ObjectId> = scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Sim { .. }) && hide(o.id)).map(|o| o.id).collect();
    for id in sims {
        scene.edit(id)?.visible = false;
    }
    scene.set_frame(frame);
    Ok(scene)
}

/// The vertices whose sculpt mask is above one half, from the mesh object's last sculpt layer.
pub(crate) fn masked_vertices(scene: &Scene, mesh: ObjectId, vertices: usize) -> Vec<u32> {
    let Some(ObjectKind::Mesh { steps, .. }) = scene.get(mesh).map(|o| &o.kind) else { return Vec::new() };
    let layer = steps.iter().rev().find_map(|s| match &s.op {
        StepOp::Sculpt { layer } if layer.mask.len() == vertices => Some(layer.clone()),
        _ => None,
    });
    layer.map_or_else(Vec::new, |l| l.mask.iter().enumerate().filter(|(_, m)| **m > 0.5).map(|(i, _)| i as u32).collect())
}

/// A source of collider shapes: evaluates the scene's meshes at any frame and reuses what did
/// not change, so a still collider keeps one `Arc` and the solver keeps its hash.
struct Colliders {
    scene: Scene,
    ev: Evaluator,
    ids: Vec<ObjectId>,
    cache: HashMap<ObjectId, (usize, [u32; 16], ColliderMesh)>,
}

impl Colliders {
    fn at(&mut self, frame: f64) -> Vec<ColliderMesh> {
        self.scene.set_frame(frame);
        let mut out = Vec::with_capacity(self.ids.len());
        for id in &self.ids {
            let mesh = self.ev.evaluate(&self.scene, *id).mesh;
            let m = self.scene.world_matrix(*id);
            if mesh.vertex_count() == 0 || !m.is_finite() {
                continue;
            }
            let bits = m.to_cols_array().map(f32::to_bits);
            let ptr = Arc::as_ptr(&mesh) as usize;
            if let Some((p, b, c)) = self.cache.get(id)
                && *p == ptr
                && *b == bits
            {
                out.push(c.clone());
                continue;
            }
            let positions: Vec<Vec3> = mesh.positions().iter().map(|p| m.transform_point3(*p)).collect();
            let c = ColliderMesh { positions: Arc::new(positions), triangles: Arc::new(mesh.triangulate().0) };
            self.cache.insert(*id, (ptr, bits, c.clone()));
            out.push(c);
        }
        out
    }
}

/// A cloth read from the scene for a bake over `timing`.
struct ClothInput {
    desc: ClothDesc,
    /// The sanitized settings, pins included.
    settings: ClothSettings,
    /// From world space back to the mesh's own.
    inv: Mat4,
    /// The meshes it collides with.
    colliders: Vec<ObjectId>,
}

fn cloth_input(doc: &Document, target: ObjectId, settings: &ClothSettings, timing: SimTiming) -> Result<ClothInput, EngineError> {
    let mesh_id = doc.scene.get(target).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the cloth has no mesh".into()))?;
    if !matches!(doc.scene.get(mesh_id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
        return invalid("a cloth drives a mesh object");
    }
    let scene = rest_scene(doc, timing.start_frame, |_| true)?;
    let mut ev = Evaluator::new();
    let mesh = ev.evaluate(&scene, mesh_id).mesh;
    let m0 = scene.world_matrix(mesh_id);
    let inv = m0.inverse();
    if mesh.vertex_count() == 0 || !m0.is_finite() || !inv.is_finite() {
        return invalid("the mesh has no points, or a transform that cannot be undone");
    }
    let points: Vec<Vec3> = mesh.positions().iter().map(|p| m0.transform_point3(*p)).collect();
    let polygons: Vec<Vec<u32>> = mesh.to_polygons().into_iter().map(|p| p.verts).collect();
    let mut s = settings.clone();
    s.sanitize();
    if s.pin_mask {
        s.pinned.extend(masked_vertices(&scene, mesh_id, points.len()));
        s.sanitize();
    }
    s.pinned.retain(|p| (*p as usize) < points.len());
    // Pins that follow an object: its motion relative to where it started.
    let mut pin_motion = Vec::new();
    if let Some(follow) = s.pin_follow.map(ObjectId).filter(|f| doc.scene.get(*f).is_some()) {
        let start = scene.world_matrix_at(follow, timing.start_frame);
        let back = start.inverse();
        if back.is_finite() {
            pin_motion = (0..timing.frame_count()).map(|i| scene.world_matrix_at(follow, timing.frame_of(i)) * back).collect();
        }
    }
    // The colliders: the listed meshes, or every other visible mesh.
    let wanted: Vec<ObjectId> = s.collide_with.iter().map(|i| ObjectId(*i)).collect();
    let colliders: Vec<ObjectId> = doc
        .scene
        .objects()
        .iter()
        .filter(|o| o.id != mesh_id && matches!(o.kind, ObjectKind::Mesh { .. }) && doc.scene.visible(o.id) && !doc.scene.is_cage_input(o.id))
        .filter(|o| wanted.is_empty() || wanted.contains(&o.id))
        .map(|o| o.id)
        .collect();
    let desc = ClothDesc { points, polygons, settings: s.clone(), pin_motion, start_frame: timing.start_frame };
    Ok(ClothInput { desc, settings: s, inv, colliders })
}

fn prepare_cloth(doc: &Document, target: ObjectId, sim: &SimObject, settings: &ClothSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let input = cloth_input(doc, target, settings, timing)?;
    // Colliders see the scene with this cloth's own cache off (it is what is being made), and
    // every other simulation as baked, so cloth lands on baked rigid bodies.
    let provider_scene = rest_scene(doc, timing.start_frame, |id| id == target)?;
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    let forces = force_set(&doc.scene, Takes::Cloth, timing);
    let collide = input.settings.collide;
    let (desc, inv, ids) = (input.desc, input.inv, input.colliders);
    let work: Work = Box::new(move |observer| {
        let provider: Option<ColliderProvider> = if collide && !ids.is_empty() {
            let mut c = Colliders { scene: provider_scene, ev: Evaluator::new(), ids, cache: HashMap::new() };
            Some(Box::new(move |frame| c.at(frame)))
        } else {
            None
        };
        let mut solver = ClothSolver::new(desc, provider)?;
        solver.set_forces(forces);
        // A tearing cloth bakes which faces are gone beside its points.
        let (whole, torn) = modelcraft_sim::bake_with_attributes(&mut solver, &cfg, observer)?;
        let mut cache = FrameCache::new(whole.fps, whole.start, whole.step, whole.points());
        let mut local: Vec<Vec3> = Vec::with_capacity(whole.points());
        for f in 0..whole.frames() {
            local.clear();
            local.extend(whole.frame(f).unwrap_or_default().iter().map(|p| inv.transform_point3(*p)));
            cache.push(&local, usize::MAX)?;
        }
        Ok((vec![cache], vec![torn]))
    });
    Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: None })
}

fn prepare_particles(doc: &Document, target: ObjectId, sim: &SimObject, settings: &ParticleSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let emitter_id = doc.scene.get(target).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the particle system has no emitter".into()))?;
    let scene = rest_scene(doc, timing.start_frame, |_| true)?;
    let mut ev = Evaluator::new();
    let m0 = scene.world_matrix(emitter_id);
    let inv = m0.inverse();
    if !m0.is_finite() || !inv.is_finite() {
        return invalid("the emitter has a transform that cannot be undone");
    }
    let mut s = settings.clone();
    s.sanitize();
    let is_mesh = matches!(doc.scene.get(emitter_id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }));
    let (positions, triangles) = if is_mesh {
        let mesh = ev.evaluate(&scene, emitter_id).mesh;
        (mesh.positions().iter().map(|p| m0.transform_point3(*p)).collect(), mesh.triangulate().0)
    } else {
        (Vec::new(), Vec::new())
    };
    if s.emitter != EmitterKind::Point && triangles.is_empty() {
        return invalid("a surface or volume emitter needs a mesh with faces: put the particles under one, or use a point emitter");
    }
    let motion = if scene.moves(emitter_id) {
        (0..timing.frame_count()).map(|i| scene.world_matrix_at(emitter_id, timing.frame_of(i)) * inv).collect()
    } else {
        Vec::new()
    };
    let geometry = EmitterGeometry { origin: m0.transform_point3(Vec3::ZERO), positions, triangles, motion };
    let ids: Vec<ObjectId> = doc
        .scene
        .objects()
        .iter()
        .filter(|o| o.id != emitter_id && matches!(o.kind, ObjectKind::Mesh { .. }) && doc.scene.visible(o.id) && !doc.scene.is_cage_input(o.id))
        .filter(|o| s.collide_with.is_empty() || s.collide_with.contains(&o.id.0))
        .map(|o| o.id)
        .collect();
    // Colliders see every simulation as baked except this one.
    let provider_scene = rest_scene(doc, timing.start_frame, |id| id == target)?;
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    let desc = ParticleDesc { settings: s.clone(), emitter: geometry, start_frame: timing.start_frame, fps: timing.fps };
    let forces = force_set(&doc.scene, Takes::Particles, timing);
    let collide = s.collide;
    let work: Work = Box::new(move |observer| {
        let provider: Option<ColliderProvider> = if collide && !ids.is_empty() {
            let mut c = Colliders { scene: provider_scene, ev: Evaluator::new(), ids, cache: HashMap::new() };
            Some(Box::new(move |frame| c.at(frame)))
        } else {
            None
        };
        let mut solver = ParticleSolver::new(desc, provider)?;
        solver.set_forces(forces);
        let (points, attributes) = modelcraft_sim::bake_with_attributes(&mut solver, &cfg, observer)?;
        Ok((vec![points], vec![attributes]))
    });
    Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: None })
}

fn prepare_liquid(doc: &Document, target: ObjectId, sim: &SimObject, settings: &LiquidSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let source_id = doc.scene.get(target).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the liquid has no mesh to come from".into()))?;
    if !matches!(doc.scene.get(source_id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
        return invalid("a liquid fills or pours from a mesh object");
    }
    let scene = rest_scene(doc, timing.start_frame, |_| true)?;
    let mut ev = Evaluator::new();
    let mesh = ev.evaluate(&scene, source_id).mesh;
    let m0 = scene.world_matrix(source_id);
    if mesh.face_count() == 0 || !m0.is_finite() {
        return invalid("the liquid's mesh has no faces, or a transform that is not finite");
    }
    let mut s = settings.clone();
    s.sanitize();
    let positions: Vec<Vec3> = mesh.positions().iter().map(|p| m0.transform_point3(*p)).collect();
    let triangles = mesh.triangulate().0;
    // Colliders: the listed meshes, or every other visible mesh (the source is where the liquid is).
    let ids: Vec<ObjectId> = doc
        .scene
        .objects()
        .iter()
        .filter(|o| o.id != source_id && matches!(o.kind, ObjectKind::Mesh { .. }) && doc.scene.visible(o.id) && !doc.scene.is_cage_input(o.id))
        .filter(|o| s.collide_with.is_empty() || s.collide_with.contains(&o.id.0))
        .map(|o| o.id)
        .collect();
    let provider_scene = rest_scene(doc, timing.start_frame, |id| id == target)?;
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    if s.engine == modelcraft_sim::liquid::LiquidEngine::Gpu {
        // The same bake on the GPU solver: colliders are read once, where they are at the start
        // frame, and force objects do not reach it yet.
        let colliders = if s.collide && !ids.is_empty() {
            Colliders { scene: provider_scene, ev: Evaluator::new(), ids, cache: HashMap::new() }.at(timing.start_frame)
        } else {
            Vec::new()
        };
        let setup = crate::sim_water::setup(&s, &positions, &triangles, &colliders).map_err(sim_error)?;
        // Built here so a missing adapter or a grid that is too large is an error before the bake starts.
        let mut solver = crate::sim_water::WaterBake::new(setup).map_err(sim_error)?;
        let work: Work = Box::new(move |observer| Ok((vec![bake(&mut solver, &cfg, observer)?], Vec::new())));
        return Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: None });
    }
    let desc = LiquidDesc { settings: s.clone(), positions, triangles, start_frame: timing.start_frame };
    let forces = force_set(&doc.scene, Takes::Particles, timing);
    let collide = s.collide;
    let work: Work = Box::new(move |observer| {
        let provider: Option<ColliderProvider> = if collide && !ids.is_empty() {
            let mut c = Colliders { scene: provider_scene, ev: Evaluator::new(), ids, cache: HashMap::new() };
            Some(Box::new(move |frame| c.at(frame)))
        } else {
            None
        };
        let mut solver = LiquidSolver::new(desc, provider)?;
        solver.set_forces(forces);
        Ok((vec![bake(&mut solver, &cfg, observer)?], Vec::new()))
    });
    Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: None })
}

fn prepare_rope(doc: &Document, target: ObjectId, sim: &SimObject, settings: &RopeSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let spline_id = doc.scene.get(target).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the rope has no spline".into()))?;
    if !doc.scene.is_spline(spline_id) {
        return invalid("a rope hangs from a spline object");
    }
    let scene = rest_scene(doc, timing.start_frame, |_| true)?;
    let mut ev = Evaluator::new();
    let eval = ev.spline(&scene, spline_id).ok_or_else(|| EngineError::Invalid("not a spline".into()))?;
    if let Some(e) = &eval.error {
        return invalid(format!("the spline cannot be drawn: {e}"));
    }
    let m0 = scene.world_matrix(spline_id);
    if !m0.is_finite() {
        return invalid("the spline's transform is not finite");
    }
    let chains: Vec<Vec<Vec3>> = eval.lines.iter().map(|l| l.points.iter().map(|p| m0.transform_point3(*p)).collect()).collect();
    let mut s = settings.clone();
    s.sanitize();
    let mut pin_motion = Vec::new();
    if let Some(follow) = s.pin_follow.map(ObjectId).filter(|f| doc.scene.get(*f).is_some()) {
        let back = scene.world_matrix_at(follow, timing.start_frame).inverse();
        if back.is_finite() {
            pin_motion = (0..timing.frame_count()).map(|i| scene.world_matrix_at(follow, timing.frame_of(i)) * back).collect();
        }
    }
    let ids: Vec<ObjectId> = doc
        .scene
        .objects()
        .iter()
        .filter(|o| matches!(o.kind, ObjectKind::Mesh { .. }) && doc.scene.visible(o.id) && !doc.scene.is_cage_input(o.id))
        .filter(|o| s.collide_with.is_empty() || s.collide_with.contains(&o.id.0))
        .map(|o| o.id)
        .collect();
    let provider_scene = rest_scene(doc, timing.start_frame, |id| id == target)?;
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    let desc = RopeDesc { chains, settings: s.clone(), pin_motion, start_frame: timing.start_frame };
    let forces = force_set(&doc.scene, Takes::Cloth, timing);
    let collide = s.collide;
    let work: Work = Box::new(move |observer| {
        let provider: Option<ColliderProvider> = if collide && !ids.is_empty() {
            let mut c = Colliders { scene: provider_scene, ev: Evaluator::new(), ids, cache: HashMap::new() };
            Some(Box::new(move |frame| c.at(frame)))
        } else {
            None
        };
        let mut solver = RopeSolver::new(desc, provider)?;
        solver.set_forces(forces);
        Ok((vec![bake(&mut solver, &cfg, observer)?], Vec::new()))
    });
    Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: None })
}

fn prepare_smoke(doc: &Document, target: ObjectId, sim: &SimObject, settings: &modelcraft_sim::smoke::SmokeSettings) -> Result<BakeJob, EngineError> {
    let timing = sim.timing;
    let source_id = doc.scene.get(target).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the smoke has no source".into()))?;
    if !matches!(doc.scene.get(source_id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
        return invalid("smoke rises from a mesh object");
    }
    let scene = rest_scene(doc, timing.start_frame, |_| true)?;
    let mut ev = Evaluator::new();
    let mesh = ev.evaluate(&scene, source_id).mesh;
    let m0 = scene.world_matrix(source_id);
    if mesh.vertex_count() == 0 || !m0.is_finite() {
        return invalid("the smoke's source has no points, or a transform that is not finite");
    }
    let positions: Vec<Vec3> = mesh.positions().iter().map(|p| m0.transform_point3(*p)).collect();
    let mut s = settings.clone();
    s.sanitize();
    if s.plume.is_some() && s.engine != modelcraft_sim::smoke::GasEngine::Gpu {
        return invalid("a plume's physical settings need the GPU solver: set the smoke's engine to gpu");
    }
    if s.engine == modelcraft_sim::smoke::GasEngine::Gpu {
        let mut placed = (*mesh).clone();
        placed.set_positions(&positions).map_err(|e| EngineError::Invalid(e.to_string()))?;
        // The same bake on the GPU solver; force objects do not reach it yet.
        let mut solver = crate::sim_gas::GasBake::new(&s, &positions, &placed).map_err(sim_error)?;
        // Long runs baked a stretch at a time (`keep_from`) can go on from the stretch before.
        if let Some(dir) = std::env::var_os("MODELCRAFT_SIM_STATE_DIR") {
            solver.resume_in(std::path::Path::new(&dir), &s, &timing, sim.seed);
        }
        let grid = solver.grid();
        let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
        let work: Work = Box::new(move |observer| {
            let (gas, motion) = modelcraft_sim::bake_with_attributes(&mut solver, &cfg, observer)?;
            Ok((vec![gas], vec![motion]))
        });
        return Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: Some(grid) });
    }
    // Built here so a grid that is too large is an error before the bake starts.
    let mut solver = modelcraft_sim::smoke::SmokeSolver::new(modelcraft_sim::smoke::SmokeDesc { settings: s, positions }).map_err(sim_error)?;
    let grid = solver.grid();
    let cfg = BakeConfig { timing, seed: sim.seed, max_cache_bytes: sim.cache_limit() };
    solver.set_forces(force_set(&doc.scene, Takes::Particles, timing));
    let work: Work = Box::new(move |observer| Ok((vec![bake(&mut solver, &cfg, observer)?], Vec::new())));
    Ok(BakeJob { target, timing, seed: sim.seed, sims: vec![target], work, world: None, grid: Some(grid) })
}

/// Store a finished bake: every simulated object gets its cache, and the rigid world's shared
/// settings (timing, seed, gravity, ground) are copied to all of its bodies.
pub fn store(doc: &mut Document, r: BakeResult, out: &mut Outcome) -> Result<(), EngineError> {
    // Bodies of the same world share what the bake used.
    let rigid: Vec<ObjectId> = if r.world.is_some() { rigid_sims(doc).into_iter().map(|(id, ..)| id).collect() } else { Vec::new() };
    for id in &rigid {
        if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind {
            let s = Arc::make_mut(sim);
            s.timing = r.timing;
            s.seed = r.seed;
            if let (SimKind::Rigid(k), Some((g, ground))) = (&mut s.kind, r.world) {
                k.gravity = g;
                k.ground = ground;
            }
        }
    }
    // Cloths that pushed the bodies baked with them, under the same timing and seed.
    if r.world.is_some() {
        for id in r.sims.iter().filter(|id| !rigid.contains(id)) {
            if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind
                && matches!(sim.kind, SimKind::Cloth(_) | SimKind::Soft(_))
            {
                let s = Arc::make_mut(sim);
                s.timing = r.timing;
                s.seed = r.seed;
            }
        }
    }
    let key = rigid_world_key(doc);
    let rigid_bake = r.world.is_some();
    let n = r.sims.len();
    let mut attributes = r.attributes.into_iter();
    for (id, cache) in r.sims.into_iter().zip(r.caches) {
        // A cloth or particle cache records its settings and the forces on it.
        let baked_with = match doc.scene.get(id).map(|o| &o.kind) {
            Some(ObjectKind::Sim { sim }) => {
                if rigid_bake {
                    key
                } else {
                    solo_key(&doc.scene, sim)
                }
            }
            _ => return invalid("a simulation was deleted while it was baking"),
        };
        if let ObjectKind::Sim { sim } = &mut doc.scene.edit(id)?.kind {
            let s = Arc::make_mut(sim);
            s.cache = Some(Arc::new(cache));
            s.attributes = attributes.next().flatten().map(Arc::new);
            if r.grid.is_some() {
                s.grid = r.grid;
            }
            s.baked_with = baked_with;
        }
    }
    out.warnings.push(format!("{n} object{} baked", if n == 1 { "" } else { "s" }));
    Ok(())
}

impl Document {
    /// Bake the simulation object `id` (all of its world) now, without progress or cancelling,
    /// as one undo step.
    pub fn bake_sim(&mut self, id: ObjectId) -> Result<Outcome, EngineError> {
        self.execute(Command::Sim(SimCommand::Bake { id }))
    }

    /// Read a bake from the scene so it can run elsewhere ([`BakeJob::run`]).
    pub fn prepare_bake(&mut self, id: ObjectId) -> Result<BakeJob, EngineError> {
        // A sculpt mask that pins cloth vertices lives in the sculpt session until synced.
        self.sync_sculpt();
        prepare(self, id)
    }

    /// Store a bake that ran elsewhere, as the same undo step and journal entry `bake_sim` makes.
    pub fn store_bake(&mut self, result: BakeResult) -> Result<Outcome, EngineError> {
        let id = result.target;
        self.sim_ready = Some(result);
        let r = self.execute(Command::Sim(SimCommand::Bake { id }));
        self.sim_ready = None;
        r
    }

    /// The cache of a simulation no longer matches what it was baked from.
    pub fn sim_stale(&self, id: ObjectId) -> bool {
        let Some(ObjectKind::Sim { sim }) = self.scene.get(id).map(|o| &o.kind) else { return false };
        if sim.cache.is_none() {
            return false;
        }
        match sim.kind {
            SimKind::Cache | SimKind::Force(_) => false,
            SimKind::Rigid(_) => sim.baked_with != rigid_world_key(self),
            SimKind::Cloth(_) | SimKind::Soft(_) if couples(self, id) => sim.baked_with != rigid_world_key(self),
            SimKind::Cloth(_) | SimKind::Soft(_) | SimKind::Particles(_) | SimKind::Liquid(_) | SimKind::Rope(_) | SimKind::Smoke(_) => {
                sim.baked_with != solo_key(&self.scene, sim)
            }
        }
    }
}
