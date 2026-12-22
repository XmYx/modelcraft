//! Simulation commands. One command, `sim`, with the operation in `op`:
//! `{"cmd":"sim","op":"attach_cache","mesh":3,"path":"fall.mcpc"}`.
//!
//! A simulation is an object under the mesh it drives ([`modelcraft_scene::sim`]); its cache plays
//! back by the scene's frame, so the timeline scrubs it without running a solver.

use std::path::Path;
use std::sync::Arc;

use modelcraft_formats::FormatError;
use modelcraft_formats::pointcache::PointCache;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};
use modelcraft_sim::cloth::{ClothGrab, ClothSettings, MAX_GRABS};
use modelcraft_sim::forces::{ForceKind, ForceSettings};
use modelcraft_sim::particles::{EmitterKind, ParticleSettings};
use modelcraft_sim::rigid::RigidSettings;
use modelcraft_sim::{SimKind, SimObject, SimTiming};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, MAX_IMPORT_BYTES};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
// Settings are carried whole, as in `Command`; a command is made once per edit.
#[allow(clippy::large_enum_variant)]
pub enum SimCommand {
    /// Play the points of a `.mcpc` file on a mesh. The file must hold one position per vertex of
    /// the mesh. `start_frame` is the scene frame of the file's first sample (the file's own
    /// start without it).
    AttachCache {
        mesh: ObjectId,
        path: String,
        #[serde(default)]
        start_frame: Option<f64>,
    },
    /// Change a simulation's start frame, end frame, frame rate, substeps, seed or cache budget.
    /// A baked cache stays, and is marked stale when what it was baked with changed.
    Set {
        id: ObjectId,
        #[serde(default)]
        start_frame: Option<f64>,
        #[serde(default)]
        end_frame: Option<f64>,
        #[serde(default)]
        fps: Option<f64>,
        #[serde(default)]
        substeps: Option<u32>,
        #[serde(default)]
        seed: Option<u64>,
        #[serde(default)]
        max_cache_mib: Option<u32>,
    },
    /// Throw the cache away; the mesh shows its own shape again until the next bake.
    ClearCache { id: ObjectId },
    /// Give a mesh a simulation. `kind`: `rigid_active` (falls and collides) or `rigid_passive`
    /// (a collider that may be animated). Its timing starts as the scene's time range.
    Add { mesh: ObjectId, kind: String },
    /// Replace a simulation's settings (its `kind` with the fields of that kind, e.g.
    /// `{"type":"rigid","role":"active","mass":2,…}`). A baked cache stays and is stale until the
    /// next bake.
    SetKind { id: ObjectId, kind: SimKind },
    /// Pin (`pin: true`) or release vertices of a cloth: `vertices` are indices into the mesh.
    PinVertices {
        id: ObjectId,
        vertices: Vec<u32>,
        #[serde(default = "yes")]
        pin: bool,
    },
    /// Grab a cloth or soft body: pull `grab.vertices` (and, within `grab.radius`, their
    /// neighbours) along `grab.path`, one offset per frame from `grab.start`; every later bake
    /// replays it. A drag on the cloth in the viewport records one.
    Grab { id: ObjectId, grab: ClothGrab },
    /// Remove every grab of a cloth or soft body.
    ClearGrabs { id: ObjectId },
    /// Set the soft-pin weight (0 free to 1 as firm as a pin) of vertices of a cloth or soft body.
    PinWeights { id: ObjectId, vertices: Vec<u32>, weight: f32 },
    /// One dab of the pin brush: the vertices of the mesh's rest shape within `radius` of
    /// `center` (the mesh's own space) move their pin weight toward `value` by `strength`, less
    /// toward the edge of the dab. A stroke is a batch of dabs.
    PaintPins { id: ObjectId, center: [f32; 3], radius: f32, value: f32, strength: f32 },
    /// Pin (or with `pin: false` release) every vertex whose sculpt mask is above one half.
    PinMasked {
        id: ObjectId,
        #[serde(default = "yes")]
        pin: bool,
    },
    /// Add a force object: gravity, wind, turbulence, vortex, attract or drag. It acts from where
    /// it is (its transform, which may be keyed) on every particle system, cloth, hair and rigid
    /// body it `affects`. Without a `parent` it is a top-level object.
    AddForce {
        force: ForceKind,
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Run the simulation from its start frame and cache every frame to its end frame. Rigid
    /// bodies share one world, so this bakes every rigid body of the scene, with the timing, seed,
    /// gravity and ground of the one named here. The same seed gives the same cache.
    Bake { id: ObjectId },
    /// Bake every simulation of the scene in scene order: the rigid world once, every other
    /// system on its own; force objects (nothing to bake) and caches read from files are skipped.
    /// One undo step for the lot; a bake that fails stops it and names the simulation.
    BakeAll,
}

/// The `op` names of the `sim` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("attach_cache", "Play a .mcpc point cache on a mesh: mesh, path, start_frame? (the scene frame of the file's first sample)"),
    ("set", "Change a simulation: id, start_frame?, end_frame?, fps?, substeps? (1 to 64), seed?, max_cache_mib?"),
    ("clear_cache", "Throw a baked cache away: id"),
    ("add", "Give a mesh a simulation: mesh, kind (rigid_active, rigid_passive, cloth, soft, liquid, rope, smoke, fire, particles)"),
    (
        "set_kind",
        "Replace a simulation's settings: id, kind {type: rigid, role, shape, mass, friction, bounciness, velocity, spin, gravity, ground, groups, collides_with, joints [{kind (fixed, hinge, point, slider, spring), other?, anchor, axis?, limit?, motor? {speed, max_force}, spring? {stiffness, damping, target}, other_anchor?}], …}",
    ),
    (
        "add_force",
        "Add a force object: force (gravity, wind, turbulence, vortex, attract, drag), parent?, name?; set_kind edits it {type: force, kind, strength, radius, turbulence, scale, speed, affects {particles, cloth, hair, rigid}}",
    ),
    ("pin_vertices", "Pin or release cloth or soft-body vertices: id, vertices [index…], pin (default true)"),
    (
        "grab",
        "Pull cloth or soft-body vertices along a path that later bakes replay: id, grab {vertices [index…], radius, start (frame), path [[x, y, z] offset per frame…], hold}",
    ),
    ("clear_grabs", "Remove every grab of a cloth or soft body: id"),
    ("pin_weights", "Set the soft-pin weight (0 to 1) of cloth or soft-body vertices: id, vertices [index…], weight"),
    ("paint_pins", "One pin-brush dab: id, center [x, y, z] (mesh space), radius, value (the weight painted, 0 to 1), strength (0 to 1)"),
    ("pin_masked", "Pin (or release, pin: false) the cloth vertices whose sculpt mask is above one half: id, pin"),
    ("bake", "Simulate from the start frame to the end frame and cache every frame (all rigid bodies together): id"),
    ("bake_all", "Bake every simulation in the scene (the rigid world once; forces and file caches are skipped)"),
];

impl SimCommand {
    pub fn label(&self) -> String {
        match self {
            SimCommand::AttachCache { .. } => "Attach cache",
            SimCommand::Set { .. } => "Simulation settings",
            SimCommand::ClearCache { .. } => "Clear cache",
            SimCommand::Add { .. } => "Add simulation",
            SimCommand::SetKind { .. } => "Simulation settings",
            SimCommand::PinVertices { pin: true, .. } => "Pin vertices",
            SimCommand::PinVertices { .. } => "Release vertices",
            SimCommand::Grab { .. } => "Grab cloth",
            SimCommand::ClearGrabs { .. } => "Clear grabs",
            SimCommand::PinWeights { .. } => "Pin weights",
            SimCommand::PaintPins { .. } => "Paint pin weights",
            SimCommand::PinMasked { pin: true, .. } => "Pin masked vertices",
            SimCommand::PinMasked { .. } => "Release masked vertices",
            SimCommand::AddForce { .. } => "Add force",
            SimCommand::Bake { .. } => "Bake simulation",
            SimCommand::BakeAll => "Bake all simulations",
        }
        .into()
    }
}

fn yes() -> bool {
    true
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

/// The simulation objects under a mesh.
fn sim_of(doc: &Document, mesh: ObjectId) -> Option<(ObjectId, Arc<SimObject>)> {
    // A force placed under the object is not its simulation.
    doc.scene.sim_children(mesh).into_iter().find(|(_, s)| !matches!(s.kind, SimKind::Force(_)))
}

fn sim_object(doc: &Document, id: ObjectId) -> Result<Arc<SimObject>, EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Sim { sim }) => Ok(sim.clone()),
        Some(_) => invalid(format!("object {} is not a simulation", id.0)),
        None => Err(SceneError::NoObject(id).into()),
    }
}

pub fn apply(doc: &mut Document, cmd: &SimCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        SimCommand::AttachCache { mesh, path, start_frame } => {
            if !matches!(doc.scene.get(*mesh).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                return invalid("a cache plays on a mesh object");
            }
            if let Some(s) = start_frame
                && !s.is_finite()
            {
                return invalid("the start frame must be a number");
            }
            if sim_of(doc, *mesh).is_some() {
                return invalid("the mesh already has a simulation: clear or delete it first");
            }
            let p = Path::new(path);
            let meta = std::fs::metadata(p).map_err(|e| FormatError::io(p, e))?;
            if meta.len() > MAX_IMPORT_BYTES {
                return invalid(format!("{path} is too large"));
            }
            let bytes = std::fs::read(p).map_err(|e| FormatError::io(p, e))?;
            let file = PointCache::from_bytes(&bytes)?;
            let mut cache = file.to_frame_cache()?;
            if let Some(s) = start_frame {
                cache.start = *s;
            }
            let verts = doc.eval.evaluate(&doc.scene, *mesh).mesh.vertex_count();
            if cache.points() != verts {
                return invalid(format!("{path} holds {} points per frame but the mesh has {verts} vertices", cache.points()));
            }
            if cache.is_empty() {
                return invalid(format!("{path} holds no frames"));
            }
            let mut sim = SimObject::new(SimKind::Cache);
            sim.timing.start_frame = cache.start;
            sim.timing.end_frame = cache.end_frame();
            sim.timing.fps = cache.fps;
            sim.cache = Some(Arc::new(cache));
            let name = doc.scene.unique_name("Cache");
            out.created.push(doc.scene.add(name, ObjectKind::Sim { sim: Arc::new(sim) }, Some(*mesh))?);
        }
        SimCommand::Set { id, start_frame, end_frame, fps, substeps, seed, max_cache_mib } => {
            let sim = sim_object(doc, *id)?;
            let mut s = (*sim).clone();
            if let Some(v) = start_frame {
                s.timing.start_frame = *v;
            }
            if let Some(v) = end_frame {
                s.timing.end_frame = *v;
            }
            if let Some(v) = fps {
                s.timing.fps = *v;
            }
            if let Some(v) = substeps {
                s.timing.substeps = *v;
            }
            if let Some(v) = seed {
                s.seed = *v;
            }
            if let Some(v) = max_cache_mib {
                s.max_cache_mib = *v;
            }
            s.timing.validate().map_err(|e| EngineError::Invalid(e.to_string()))?;
            if !(1..=(modelcraft_sim::MAX_CACHE_BYTES >> 20) as u32).contains(&s.max_cache_mib) {
                return invalid("the cache budget is 1 MiB up to 2 GiB");
            }
            if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind {
                *sim = Arc::new(s);
            }
        }
        SimCommand::Add { mesh, kind } => {
            let is_mesh = matches!(doc.scene.get(*mesh).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }));
            if doc.scene.get(*mesh).is_none() {
                return Err(SceneError::NoObject(*mesh).into());
            }
            // Particles can be born from any object (a point emitter), a rope hangs from a
            // spline; the others drive a mesh.
            let is_spline = doc.scene.is_spline(*mesh);
            if kind == "rope" && !is_spline {
                return invalid("a rope is a spline: add it to a spline object");
            }
            if !is_mesh && kind != "particles" && kind != "rope" {
                return invalid("a simulation drives a mesh object");
            }
            if sim_of(doc, *mesh).is_some() {
                return invalid("the object already has a simulation: delete it first");
            }
            let (kind, label) = match kind.as_str() {
                "rigid_active" => (SimKind::Rigid(RigidSettings::default()), "Rigid body"),
                "rigid_passive" => (SimKind::Rigid(RigidSettings::passive()), "Collider"),
                "cloth" => (SimKind::Cloth(ClothSettings::default()), "Cloth"),
                "soft" => (SimKind::Soft(ClothSettings::soft()), "Soft body"),
                "liquid" => (SimKind::Liquid(modelcraft_sim::liquid::LiquidSettings::default()), "Liquid"),
                "rope" => (SimKind::Rope(modelcraft_sim::rope::RopeSettings::default()), "Rope"),
                "smoke" => (SimKind::Smoke(modelcraft_sim::smoke::SmokeSettings::default()), "Smoke"),
                "fire" => (SimKind::Smoke(modelcraft_sim::smoke::SmokeSettings::fire()), "Fire"),
                "particles" => {
                    let mut p = ParticleSettings::default();
                    if !is_mesh {
                        p.emitter = EmitterKind::Point;
                    }
                    (SimKind::Particles(p), "Particles")
                }
                other => {
                    return invalid(format!("unknown simulation {other:?} (rigid_active, rigid_passive, cloth, soft, liquid, rope, smoke, fire, particles)"));
                }
            };
            let mut sim = SimObject::new(kind);
            let t = doc.scene.anim.time;
            sim.timing = SimTiming { start_frame: t.start, end_frame: t.end, fps: t.fps, substeps: sim.timing.substeps }.sanitized();
            let name = doc.scene.unique_name(label);
            out.created.push(doc.scene.add(name, ObjectKind::Sim { sim: Arc::new(sim) }, Some(*mesh))?);
        }
        SimCommand::PinVertices { id, vertices, pin } => {
            let sim = sim_object(doc, *id)?;
            let (soft, mut c) = match &sim.kind {
                SimKind::Cloth(c) => (false, c.clone()),
                SimKind::Soft(c) => (true, c.clone()),
                _ => return invalid("only a cloth or a soft body has pinned vertices"),
            };
            if *pin {
                c.pinned.extend(vertices.iter().copied());
            } else {
                c.pinned.retain(|p| !vertices.contains(p));
            }
            c.sanitize();
            let mut s = (*sim).clone();
            s.kind = if soft { SimKind::Soft(c) } else { SimKind::Cloth(c) };
            if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind {
                *sim = Arc::new(s);
            }
        }
        SimCommand::Grab { id, grab } => {
            edit_cloth(doc, *id, |c| {
                if c.grabs.len() >= MAX_GRABS {
                    return invalid(format!("a cloth holds at most {MAX_GRABS} grabs: clear them first"));
                }
                let mut g = grab.clone();
                let mut check = ClothSettings { grabs: vec![g.clone()], ..ClothSettings::default() };
                check.sanitize();
                match check.grabs.pop() {
                    Some(ok) => g = ok,
                    None => return invalid("the grab holds no vertex, or its path or start frame is not usable"),
                }
                c.grabs.push(g);
                Ok(())
            })?;
        }
        SimCommand::PinWeights { id, vertices, weight } => {
            let n = cloth_points(doc, *id)?.len();
            if !weight.is_finite() {
                return invalid("a pin weight is a number from 0 to 1");
            }
            let w = weight.clamp(0.0, 1.0);
            if vertices.iter().any(|v| *v as usize >= n) {
                return invalid(format!("the cloth has {n} vertices"));
            }
            edit_cloth(doc, *id, |c| {
                for v in vertices {
                    let i = *v as usize;
                    if c.pin_weights.len() <= i {
                        c.pin_weights.resize(i + 1, 0.0);
                    }
                    c.pin_weights[i] = w;
                }
                Ok(())
            })?;
        }
        SimCommand::PaintPins { id, center, radius, value, strength } => {
            let points = cloth_points(doc, *id)?;
            let c = glam::Vec3::from_array(*center);
            if !c.is_finite() || !(radius.is_finite() && *radius > 0.0) || !value.is_finite() || !strength.is_finite() {
                return invalid("a pin-brush dab needs a finite center and value and a radius above zero");
            }
            let (r2, value, strength) = (radius * radius, value.clamp(0.0, 1.0), strength.clamp(0.0, 1.0));
            edit_cloth(doc, *id, |s| {
                for (i, p) in points.iter().enumerate() {
                    let d2 = p.distance_squared(c);
                    if d2 >= r2 {
                        continue;
                    }
                    let f = 1.0 - d2 / r2;
                    if s.pin_weights.len() <= i {
                        s.pin_weights.resize(i + 1, 0.0);
                    }
                    let w = &mut s.pin_weights[i];
                    *w += (value - *w) * strength * f * f;
                }
                Ok(())
            })?;
        }
        SimCommand::PinMasked { id, pin } => {
            let mesh = doc.scene.get(*id).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the cloth has no mesh".into()))?;
            let n = cloth_points(doc, *id)?.len();
            let masked = crate::sim_bake::masked_vertices(&doc.scene, mesh, n);
            if masked.is_empty() {
                return invalid("the mesh has no sculpt mask: paint one in Sculpt first");
            }
            edit_cloth(doc, *id, |c| {
                if *pin {
                    c.pinned.extend(masked.iter().copied());
                } else {
                    c.pinned.retain(|p| masked.binary_search(p).is_err());
                }
                Ok(())
            })?;
        }
        SimCommand::ClearGrabs { id } => {
            edit_cloth(doc, *id, |c| {
                if c.grabs.is_empty() {
                    return invalid("the cloth has no grabs");
                }
                c.grabs.clear();
                Ok(())
            })?;
        }
        SimCommand::SetKind { id, kind } => {
            let sim = sim_object(doc, *id)?;
            if sim.kind == SimKind::Cache || *kind == SimKind::Cache {
                return invalid("a cache from a file has no settings to change");
            }
            let mut s = (*sim).clone();
            s.kind = kind.clone();
            s.sanitize();
            if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind {
                *sim = Arc::new(s);
            }
        }
        SimCommand::AddForce { force, parent, name } => {
            if let Some(p) = parent
                && doc.scene.get(*p).is_none()
            {
                return Err(SceneError::NoObject(*p).into());
            }
            let mut sim = SimObject::new(SimKind::Force(ForceSettings::new(*force)));
            let t = doc.scene.anim.time;
            sim.timing = SimTiming { start_frame: t.start, end_frame: t.end, fps: t.fps, substeps: sim.timing.substeps }.sanitized();
            let label = match force {
                ForceKind::Gravity => "Gravity",
                ForceKind::Wind => "Wind",
                ForceKind::Turbulence => "Turbulence",
                ForceKind::Vortex => "Vortex",
                ForceKind::Attract => "Attractor",
                ForceKind::Drag => "Drag",
            };
            let name = doc.scene.unique_name(name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(label));
            out.created.push(doc.scene.add(name, ObjectKind::Sim { sim: Arc::new(sim) }, *parent)?);
        }
        SimCommand::Bake { id } => {
            let result = match doc.sim_ready.take() {
                Some(r) if r.target == *id => r,
                _ => crate::sim_bake::prepare(doc, *id)?.run(&mut modelcraft_sim::Silent).map_err(|e| EngineError::Invalid(e.to_string()))?,
            };
            crate::sim_bake::store(doc, result, out)?;
        }
        SimCommand::BakeAll => {
            let sims: Vec<(ObjectId, String, bool)> = doc
                .scene
                .objects()
                .iter()
                .filter_map(|o| match &o.kind {
                    ObjectKind::Sim { sim } => match sim.kind {
                        SimKind::Force(_) | SimKind::Cache => None,
                        SimKind::Rigid(_) => Some((o.id, o.name.clone(), true)),
                        _ => Some((o.id, o.name.clone(), false)),
                    },
                    _ => None,
                })
                .collect();
            if sims.is_empty() {
                return invalid("there is no simulation to bake");
            }
            let mut rigid_done = false;
            for (id, name, rigid) in sims {
                if rigid && std::mem::replace(&mut rigid_done, true) {
                    continue;
                }
                let named = |e: EngineError| EngineError::Invalid(format!("{name}: {e}"));
                let job = crate::sim_bake::prepare(doc, id).map_err(named)?;
                let result = job.run(&mut modelcraft_sim::Silent).map_err(|e| EngineError::Invalid(format!("{name}: {e}")))?;
                crate::sim_bake::store(doc, result, out).map_err(|e| EngineError::Invalid(format!("{name}: {e}")))?;
            }
        }
        SimCommand::ClearCache { id } => {
            let sim = sim_object(doc, *id)?;
            if sim.kind == SimKind::Cache {
                return invalid("this cache came from a file; delete the simulation to remove it");
            }
            if matches!(sim.kind, SimKind::Force(_)) {
                return invalid("a force has no cache");
            }
            if let ObjectKind::Sim { sim } = &mut doc.scene.edit(*id)?.kind {
                let s = Arc::make_mut(sim);
                s.cache = None;
                s.attributes = None;
                s.grid = None;
                s.baked_with = 0;
            }
        }
    }
    Ok(())
}

impl Document {
    /// The cache of a simulation object, ready to be written as a `.mcpc` file.
    pub fn sim_point_cache(&self, id: ObjectId) -> Result<PointCache, EngineError> {
        let sim = sim_object(self, id)?;
        let cache = sim.cache.as_ref().ok_or_else(|| EngineError::Invalid("the simulation has no cache: bake it first".into()))?;
        Ok(PointCache::from_frame_cache(cache))
    }
}

/// Change the settings of the cloth or soft body `id` with `f`, then sanitize them.
fn edit_cloth(doc: &mut Document, id: ObjectId, f: impl FnOnce(&mut ClothSettings) -> Result<(), EngineError>) -> Result<(), EngineError> {
    let sim = sim_object(doc, id)?;
    let (soft, mut c) = match &sim.kind {
        SimKind::Cloth(c) => (false, c.clone()),
        SimKind::Soft(c) => (true, c.clone()),
        _ => return invalid("only a cloth or a soft body can be grabbed"),
    };
    f(&mut c)?;
    c.sanitize();
    let mut s = (*sim).clone();
    s.kind = if soft { SimKind::Soft(c) } else { SimKind::Cloth(c) };
    if let ObjectKind::Sim { sim } = &mut doc.scene.edit(id)?.kind {
        *sim = Arc::new(s);
    }
    Ok(())
}

/// The rest shape of the mesh under the cloth `id`: its points in the mesh's own space with every
/// simulation off, as a bake starts from.
pub fn cloth_points(doc: &mut Document, id: ObjectId) -> Result<Vec<glam::Vec3>, EngineError> {
    let sim = sim_object(doc, id)?;
    if !matches!(sim.kind, SimKind::Cloth(_) | SimKind::Soft(_)) {
        return invalid("only a cloth or a soft body has pins");
    }
    let mesh = doc.scene.get(id).and_then(|o| o.parent).ok_or_else(|| EngineError::Invalid("the cloth has no mesh".into()))?;
    let scene = crate::sim_bake::rest_scene(doc, sim.timing.start_frame, |_| true)?;
    // A scene of its own: the document's evaluator keeps the live scene's results.
    let m = modelcraft_scene::Evaluator::new().evaluate(&scene, mesh).mesh;
    Ok(m.positions().to_vec())
}
