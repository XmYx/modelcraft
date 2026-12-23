//! The dependency graph evaluator: caches step outputs and final meshes per object, keyed by
//! revisions, so an edit re-runs only the steps at and after the change.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use modelcraft_ops::{OpError, edit, subdivide};

use crate::{CloneSet, ObjectId, ObjectKind, PolyMesh, Scene, Source, Step, StepOp};

/// A step that could not run (its selection no longer fits the mesh, a size limit…). The
/// evaluator skips it and goes on, so a stale step never breaks the object.
#[derive(Clone, Debug, PartialEq)]
pub struct StepError {
    pub step: usize,
    pub message: String,
}

/// The result of evaluating an object.
#[derive(Clone, Debug, Default)]
pub struct Evaluated {
    pub mesh: Arc<PolyMesh>,
    pub errors: Vec<StepError>,
    /// Things that went less well than asked but did not stop a step: an unwrap that fell back to
    /// a plane or to another solver, a solve that did not converge, UVs left out of a relaxation.
    pub warnings: Vec<StepError>,
    /// For a clone generator: the clones. The mesh is then empty; draw `instances.source` once per
    /// clone instead.
    pub instances: Option<Arc<Instances>>,
}

/// The clones of one generator: one source mesh, drawn many times.
#[derive(Clone, Debug, Default)]
pub struct Instances {
    /// The evaluated mesh every clone shares (in the source object's own space).
    pub source: Arc<PolyMesh>,
    /// The source object (its material colours the clones).
    pub source_object: Option<ObjectId>,
    /// Each clone's matrix in the generator's space; it already includes the source object's own
    /// transform, so a clone's world matrix is `world(generator) * matrix`.
    pub clones: CloneSet,
}

impl Instances {
    /// Triangles drawn in all (source triangles times clones).
    pub fn triangle_count(&self) -> usize {
        self.source.triangle_count().saturating_mul(self.clones.len())
    }
}

#[derive(Clone, Default)]
struct StepCache {
    rev: u64,
    /// The source and steps the outputs were computed from.
    seen_source: Option<Source>,
    seen_steps: Vec<Step>,
    source: Option<Arc<PolyMesh>>,
    /// Output after each step (index i = after step i).
    outputs: Vec<Arc<PolyMesh>>,
    errors: Vec<StepError>,
    warnings: Vec<StepError>,
}

/// Evaluator with caches; one per document. See the module docs.
#[derive(Default)]
pub struct Evaluator {
    steps: HashMap<ObjectId, StepCache>,
    finals: HashMap<ObjectId, (u64, Evaluated)>,
    /// Evaluated spline objects ([`crate::splines`]).
    pub(crate) splines: crate::splines::SplineCache,
    /// Mesh objects being evaluated now, outermost first: a shrink-wrap target that is already
    /// among them is a loop, and is read undeformed instead of recursing.
    active: Vec<ObjectId>,
    /// Results that depended on cutting a loop. They hold only for the evaluation in progress
    /// (they depend on where it started), so they are kept apart from `finals` and dropped when
    /// the next top-level evaluation begins.
    scratch: HashMap<ObjectId, (u64, Evaluated)>,
    /// How many loops have been cut so far (tells a result whether it depended on one).
    cycle_hits: u64,
    /// Count of step evaluations performed (tests and stats).
    pub runs: u64,
    /// Count of objects evaluated from scratch (not answered from a cache), for tests of bounds.
    pub evaluations: u64,
    /// Evaluate for a final render: smooth cages use their render levels.
    render: bool,
    /// Results of every key seen, while cached playback is on ([`crate::playback`]).
    playback: Option<crate::playback::PlaybackCache>,
    /// While playback runs: the document's edit stamp, and results are also kept by frame.
    playing: Option<u64>,
}

impl Evaluator {
    pub fn new() -> Self {
        Self::default()
    }

    /// An evaluator for final renders: smooth cages use their render levels.
    pub fn for_render() -> Self {
        Evaluator { render: true, ..Self::default() }
    }

    pub fn is_render(&self) -> bool {
        self.render
    }

    /// Another evaluator of the same kind that starts with this one's results, for evaluating the
    /// document at another moment (a shutter's ends) without losing them here. The meshes are
    /// shared, so only what differs at that moment is computed.
    pub fn branch(&self) -> Self {
        Evaluator { steps: self.steps.clone(), finals: self.finals.clone(), render: self.render, ..Self::default() }
    }

    /// Switch cached playback on with a memory budget in bytes, or off (`None`, which frees it).
    pub fn set_playback_cache(&mut self, budget: Option<usize>) {
        self.playback = match budget {
            Some(b) if self.playback.as_ref().is_some_and(|c| c.budget() == b.min(crate::playback::MAX_BUDGET)) => self.playback.take(),
            Some(b) => Some(crate::playback::PlaybackCache::new(b)),
            None => None,
        };
    }

    /// Playback is running (`Some` with the document's edit stamp, which leaves frame changes
    /// out) or not (`None`): while it runs, results are also kept and found by frame.
    pub fn set_playback_running(&mut self, stamp: Option<u64>) {
        self.playing = stamp;
        if let (Some(s), Some(c)) = (stamp, self.playback.as_mut()) {
            c.set_stamp(s);
        }
    }

    /// The playback cache, while it is on.
    pub fn playback_cache(&self) -> Option<&crate::playback::PlaybackCache> {
        self.playback.as_ref()
    }

    /// Empty the playback cache (it stays on).
    pub fn clear_playback_cache(&mut self) {
        if let Some(c) = self.playback.as_mut() {
            c.clear();
        }
    }

    pub fn clear(&mut self) {
        self.steps.clear();
        self.finals.clear();
        self.splines.clear();
    }

    /// Drop caches of objects that no longer exist.
    pub fn retain(&mut self, scene: &Scene) {
        self.steps.retain(|id, _| scene.get(*id).is_some());
        self.finals.retain(|id, _| scene.get(*id).is_some());
        self.splines.retain(scene);
    }

    /// The mesh after the first `upto` steps of a mesh object (all of them for `usize::MAX`),
    /// before deformers. Empty for other kinds.
    pub fn steps_output(&mut self, scene: &Scene, id: ObjectId, upto: usize) -> Evaluated {
        let Some(obj) = scene.get(id) else { return Evaluated::default() };
        let ObjectKind::Mesh { source, steps } = &obj.kind else { return Evaluated::default() };
        let cache = self.steps.entry(id).or_default();
        let want = upto.min(steps.len());
        self.runs += advance(cache, obj.rev, source, steps, want);
        let src = cache.source.clone().unwrap_or_default();
        let mesh = if want == 0 { src } else { cache.outputs.get(want - 1).cloned().unwrap_or(src) };
        Evaluated {
            mesh,
            errors: cache.errors.iter().filter(|e| e.step < want || e.step == usize::MAX).cloned().collect(),
            warnings: cache.warnings.iter().filter(|e| e.step < want).cloned().collect(),
            instances: None,
        }
    }

    /// Bring the step chains of the mesh objects among `ids` and their descendants up to date,
    /// several objects at once. A chain depends only on its own object's source and steps, so the
    /// chains are independent: each one runs on one thread exactly as
    /// [`Evaluator::steps_output`] would run it, and the results are the same as evaluating the
    /// objects one after another. Call it before a loop that evaluates many objects (a render, the
    /// viewport, `modelcraft-cli info`); chains already cached cost a revision check.
    pub fn prepare(&mut self, scene: &Scene, ids: &[ObjectId]) {
        use rayon::prelude::*;
        // The objects asked for and everything under them (smooth cage inputs, meshes in groups).
        let mut wanted = std::collections::HashSet::new();
        let mut stack: Vec<(ObjectId, usize)> = ids.iter().map(|id| (*id, 0)).collect();
        while let Some((id, depth)) = stack.pop() {
            if depth <= crate::MAX_DEPTH && wanted.insert(id) {
                stack.extend(scene.children(id).into_iter().map(|c| (c, depth + 1)));
            }
        }
        let mut jobs: Vec<(ObjectId, StepCache, u64, &Source, &[Step])> = Vec::new();
        for obj in scene.objects() {
            if !wanted.contains(&obj.id) {
                continue;
            }
            let ObjectKind::Mesh { source, steps } = &obj.kind else { continue };
            let fresh = self.steps.get(&obj.id).is_some_and(|c| c.rev == obj.rev && c.source.is_some() && c.outputs.len() >= steps.len());
            if !fresh {
                let cache = self.steps.remove(&obj.id).unwrap_or_default();
                jobs.push((obj.id, cache, obj.rev, source, steps.as_slice()));
            }
        }
        if jobs.is_empty() {
            return;
        }
        let runs: u64 = jobs.par_iter_mut().map(|(_, cache, rev, source, steps)| advance(cache, *rev, source, steps, steps.len())).sum();
        self.runs += runs;
        for (id, cache, ..) in jobs {
            self.steps.insert(id, cache);
        }
    }

    /// The final mesh of an object in its own space: steps, then deformer children; for a smooth
    /// cage, its first mesh child subdivided. Groups and deformers give an empty mesh.
    pub fn evaluate(&mut self, scene: &Scene, id: ObjectId) -> Evaluated {
        self.evaluate_depth(scene, id, 0)
    }

    fn evaluate_depth(&mut self, scene: &Scene, id: ObjectId, depth: usize) -> Evaluated {
        let Some(obj) = scene.get(id) else { return Evaluated::default() };
        if depth > crate::MAX_DEPTH {
            return Evaluated::default();
        }
        if depth == 0 {
            self.scratch.clear();
            self.active.clear();
        }
        // A skinned mesh also depends on where its joints are.
        let key = generator_key(scene, id) ^ crate::rig::pose_key(scene, id) ^ crate::sim::sim_key(scene, id);
        if let Some((k, e)) = self.finals.get(&id)
            && *k == key
        {
            return e.clone();
        }
        if let Some((k, e)) = self.scratch.get(&id)
            && *k == key
        {
            // What depends on a cut loop taints whatever reads it.
            self.cycle_hits += 1;
            return e.clone();
        }
        if let Some(e) = self.playback.as_mut().and_then(|c| c.get(id, key)) {
            self.finals.insert(id, (key, e.clone()));
            return e;
        }
        let frame = scene.anim.frame;
        if self.playing.is_some()
            && let Some(e) = self.playback.as_mut().and_then(|c| c.frame_get(id, frame))
        {
            self.finals.insert(id, (key, e.clone()));
            return e;
        }
        let hits_before = self.cycle_hits;
        self.evaluations += 1;
        let result = match &obj.kind {
            ObjectKind::Mesh { .. } => {
                let mut e = self.steps_output(scene, id, usize::MAX);
                // The shrink-wrap targets of the deformer stack, evaluated first. A target that
                // is being evaluated already (a loop of wraps) is read undeformed.
                let mut targets = crate::rig::Targets::new();
                let mut curves = crate::rig::Curves::new();
                self.active.push(id);
                for t in crate::rig::stack_targets(scene, id) {
                    if scene.is_spline(t) {
                        // A closed curve ends where it starts, which is how the deformer knows to go round.
                        let first = self
                            .spline(scene, t)
                            .and_then(|s| {
                                s.lines.first().map(|l| {
                                    let mut pts = l.points.clone();
                                    if let Some(start) = pts.first().copied().filter(|_| l.closed) {
                                        pts.push(start);
                                    }
                                    pts
                                })
                            })
                            .unwrap_or_default();
                        curves.insert(t, Arc::new(first));
                        continue;
                    }
                    if self.active.contains(&t) {
                        self.cycle_hits += 1;
                        targets.insert(t, self.steps_output(scene, t, usize::MAX).mesh);
                    } else {
                        targets.insert(t, self.evaluate_depth(scene, t, depth + 1).mesh);
                    }
                }
                self.active.pop();
                if self.cycle_hits != hits_before {
                    e.warnings.push(StepError {
                        step: usize::MAX,
                        message: "shrink-wrap targets form a loop; where it closes, the target is used as it is before its own deformers".into(),
                    });
                }
                let (skinned, problems) = crate::rig::apply_stack(scene, id, &e.mesh, &targets, &curves);
                if let Some(m) = skinned {
                    e.mesh = Arc::new(m);
                }
                e.errors.extend(problems.into_iter().map(|message| StepError { step: usize::MAX, message }));
                let (simulated, problems) = crate::sim::apply_sims(scene, id, &e.mesh);
                if let Some(m) = simulated {
                    e.mesh = Arc::new(m);
                }
                e.errors.extend(problems.into_iter().map(|message| StepError { step: usize::MAX, message }));
                e
            }
            ObjectKind::SmoothCage { levels, render_levels } => {
                let levels = if self.render { render_levels.unwrap_or(*levels) } else { *levels }.min(6);
                let child = scene.children(id).into_iter().find(|c| scene.get(*c).is_some_and(|o| matches!(o.kind, ObjectKind::Mesh { .. })));
                match child {
                    None => Evaluated::default(),
                    Some(c) => {
                        let inner = self.evaluate_depth(scene, c, depth + 1);
                        let local = scene.get(c).map(|o| o.local_matrix()).unwrap_or(Mat4::IDENTITY);
                        let mut m = (*inner.mesh).clone();
                        m.map_positions(|_, p| local.transform_point3(p));
                        self.runs += 1;
                        match subdivide::catmull_clark(&m, levels) {
                            Ok(s) => Evaluated { mesh: Arc::new(s), errors: inner.errors, warnings: inner.warnings, instances: None },
                            Err(e) => {
                                let mut errors = inner.errors;
                                errors.push(StepError { step: usize::MAX, message: e.to_string() });
                                Evaluated { mesh: Arc::new(m), errors, warnings: inner.warnings, instances: None }
                            }
                        }
                    }
                }
            }
            ObjectKind::Array { array } => self.generate(scene, id, depth, |m| array.build(m)),
            ObjectKind::SplineGenerator { generator } => self.spline_generate(scene, id, generator),
            ObjectKind::Symmetry { axis, weld } => self.generate(scene, id, depth, |m| edit::mirror(m, *axis as usize, *weld)),
            ObjectKind::Generator { generator } => self.generate_many(scene, id, depth, generator),
            ObjectKind::Cloner { cloner, target } => {
                let mut errors = Vec::new();
                let mut out = Evaluated::default();
                match scene.generator_input(id) {
                    None => errors.push(StepError { step: usize::MAX, message: "the clone generator needs a source object inside it".into() }),
                    Some(c) if matches!(cloner.layout, modelcraft_clone::Layout::Pieces { .. }) => {
                        let inner = self.evaluate_depth(scene, c, depth + 1);
                        errors.extend(inner.errors);
                        let local = scene.get(c).map(|o| o.local_matrix()).unwrap_or(Mat4::IDENTITY);
                        self.runs += 1;
                        let (mesh, problems) = move_pieces(scene, id, cloner, &inner.mesh, local);
                        errors.extend(problems.into_iter().map(|message| StepError { step: usize::MAX, message }));
                        out.mesh = Arc::new(mesh);
                    }
                    Some(c) => {
                        let inner = self.evaluate_depth(scene, c, depth + 1);
                        errors.extend(inner.errors);
                        let local = scene.get(c).map(|o| o.local_matrix()).unwrap_or(Mat4::IDENTITY);
                        let target = target.filter(|t| *t != id && cloner.layout.needs_target() && scene.get(*t).is_some());
                        // The Spline layout follows the target spline's curves; the surface and
                        // vertices layouts sit on the target's mesh, seen from this generator.
                        let generated = if cloner.layout.needs_spline() {
                            let curves = target.filter(|t| scene.is_spline(*t)).and_then(|t| self.spline(scene, t).map(|s| (s, target_frame(scene, id, t))));
                            self.runs += 1;
                            match curves {
                                Some((s, frame)) => {
                                    let paths: Vec<modelcraft_clone::Path<'_>> =
                                        s.lines.iter().map(|l| modelcraft_clone::Path { points: &l.points, closed: l.closed }).collect();
                                    cloner.generate_along(&paths, frame)
                                }
                                None => Err(modelcraft_clone::CloneError::NeedsSpline),
                            }
                        } else {
                            let target_mesh = target.map(|t| (self.evaluate_depth(scene, t, depth + 1).mesh, target_frame(scene, id, t)));
                            self.runs += 1;
                            cloner.generate_in(target_mesh.as_ref().map(|(m, _)| m.as_ref()), target_mesh.as_ref().map_or(Mat4::IDENTITY, |(_, f)| *f))
                        };
                        match generated {
                            Ok(mut set) => {
                                errors.extend(
                                    apply_modifiers(scene, id, cloner.seed, &mut set).into_iter().map(|message| StepError { step: usize::MAX, message }),
                                );
                                for i in &mut set.instances {
                                    i.matrix *= local;
                                }
                                if set.truncated {
                                    errors.push(StepError {
                                        step: usize::MAX,
                                        message: format!("more than {} clones asked for; the rest are left out", crate::MAX_CLONES),
                                    });
                                }
                                out.instances = Some(Arc::new(Instances { source: inner.mesh, source_object: Some(c), clones: set }));
                            }
                            Err(e) => errors.push(StepError { step: usize::MAX, message: e.to_string() }),
                        }
                    }
                }
                out.errors = errors;
                out
            }
            // The master's result, shared: the same mesh allocation, so the GPU upload is shared too.
            ObjectKind::Instance { of } if *of != id => self.evaluate_depth(scene, *of, depth + 1),
            ObjectKind::Sim { sim } => {
                // A particle system is a generator: its pool, as instances of its source object
                // (a mesh inside it) or of a small sphere. Other simulations drive their mesh.
                let mut out = Evaluated::default();
                if let (modelcraft_sim::SimKind::Particles(p), Some(cache)) = (&sim.kind, &sim.cache) {
                    let (source, source_object) = match scene.generator_input(id) {
                        Some(c) => (self.evaluate_depth(scene, c, depth + 1).mesh, Some(c)),
                        None if p.sprites => (crate::sim::particle_card(), None),
                        None => (crate::sim::particle_sphere(), None),
                    };
                    let inst = crate::sim::particle_instances(scene, id, p, cache, source, source_object);
                    if inst.clones.truncated {
                        out.errors.push(StepError {
                            step: usize::MAX,
                            message: format!("more than {} particles are alive; the rest are not drawn", crate::MAX_CLONES),
                        });
                    }
                    out.instances = Some(Arc::new(inst));
                    // Trails: the system's own mesh, drawn and rendered with its material.
                    if p.trail_frames > 0 {
                        let (trails, note) = crate::sim::particle_trails(scene, id, p, cache);
                        out.mesh = Arc::new(trails);
                        if let Some(message) = note {
                            out.errors.push(StepError { step: usize::MAX, message });
                        }
                    }
                }
                if let (modelcraft_sim::SimKind::Smoke(_), Some(cache), Some(grid)) = (&sim.kind, &sim.cache, &sim.grid) {
                    let inst = crate::sim::smoke_instances(scene, id, grid, cache);
                    if inst.clones.truncated {
                        out.errors.push(StepError {
                            step: usize::MAX,
                            message: format!("more than {} smoke cells; the rest are not drawn", crate::sim::MAX_SMOKE_CELLS),
                        });
                    }
                    out.instances = Some(Arc::new(inst));
                }
                if let (modelcraft_sim::SimKind::Liquid(l), Some(cache)) = (&sim.kind, &sim.cache) {
                    let (mesh, inst, note) = crate::sim::liquid_display(scene, id, l, cache);
                    if let Some(m) = mesh {
                        out.mesh = Arc::new(m);
                    }
                    out.instances = inst.map(Arc::new);
                    if let Some(message) = note {
                        out.errors.push(StepError { step: usize::MAX, message });
                    }
                }
                out
            }
            // A volume shows its iso-surface (cached like any evaluation, by the object's revision).
            ObjectKind::Volume { volume } => {
                self.runs += 1;
                volume.surface()
            }
            ObjectKind::Instance { .. }
            | ObjectKind::Group
            | ObjectKind::Deformer { .. }
            | ObjectKind::Field { .. }
            | ObjectKind::CloneModifier { .. }
            | ObjectKind::Joint { .. }
            | ObjectKind::Skin { .. }
            | ObjectKind::PointDeformer { .. }
            | ObjectKind::Light { .. }
            | ObjectKind::Camera { .. }
            | ObjectKind::Spline { .. } => Evaluated::default(),
            // Hair draws its strands itself; with instanced fur it is a generator of copies.
            ObjectKind::Hair { hair } => {
                let mut out = Evaluated::default();
                if hair.fur.is_some()
                    && let Some(emitter) = obj.parent
                {
                    let mesh = self.evaluate_depth(scene, emitter, depth + 1).mesh;
                    let (source, source_object) = match scene.generator_input(id) {
                        Some(c) => (self.evaluate_depth(scene, c, depth + 1).mesh, Some(c)),
                        None => (crate::hair::feather_card(), None),
                    };
                    match crate::hair::fur_instances(scene, id, hair, &mesh, source, source_object) {
                        Ok(inst) => {
                            if inst.clones.truncated {
                                out.errors.push(StepError {
                                    step: usize::MAX,
                                    message: format!("more than {} fur copies; the rest are not drawn", crate::MAX_CLONES),
                                });
                            }
                            out.instances = Some(Arc::new(inst));
                        }
                        Err(e) => out.errors.push(StepError { step: usize::MAX, message: e.to_string() }),
                    }
                }
                out
            }
        };
        // A smoothing tag sets the shading normals of what the object makes.
        let mut result = result;
        if let Some(angle) = scene.smoothing_angle(id)
            && let Some(m) = crate::smoothing::smoothed(&result.mesh, angle)
        {
            result.mesh = Arc::new(m);
        }
        if self.cycle_hits == hits_before {
            if let Some(c) = self.playback.as_mut() {
                c.insert(id, key, &result);
                if self.playing.is_some() {
                    c.frame_insert(id, scene.anim.frame, &result);
                }
            }
            self.finals.insert(id, (key, result.clone()));
        } else {
            self.scratch.insert(id, (key, result.clone()));
        }
        result
    }
}

impl Evaluator {
    /// A generator that turns its input mesh (in the generator's space) into another mesh. When
    /// the operation fails the input is shown unchanged with the reason.
    fn generate(&mut self, scene: &Scene, id: ObjectId, depth: usize, op: impl FnOnce(&PolyMesh) -> Result<PolyMesh, OpError>) -> Evaluated {
        let Some(c) = scene.generator_input(id) else {
            return Evaluated { errors: vec![StepError { step: usize::MAX, message: "needs a mesh inside it".into() }], ..Evaluated::default() };
        };
        let inner = self.evaluate_depth(scene, c, depth + 1);
        let local = scene.get(c).map(|o| o.transform.matrix()).unwrap_or(Mat4::IDENTITY);
        let mut m = (*inner.mesh).clone();
        m.map_positions(|_, p| local.transform_point3(p));
        // A mirroring transform (a negative scale) turns the faces inside out; put them back.
        if local.determinant() < 0.0 {
            let all: Vec<u32> = (0..m.face_count() as u32).collect();
            if let Ok(flipped) = edit::flip_faces(&m, &all) {
                m = flipped;
            }
        }
        self.runs += 1;
        let mut errors = inner.errors;
        match op(&m) {
            Ok(r) => Evaluated { mesh: Arc::new(modelcraft_ops::surface::carry(&m, r)), errors, ..Evaluated::default() },
            Err(e) => {
                errors.push(StepError { step: usize::MAX, message: e.to_string() });
                Evaluated { mesh: Arc::new(m), errors, ..Evaluated::default() }
            }
        }
    }
}

impl Evaluator {
    /// A generator over the meshes inside it: each input is evaluated and put in the generator's
    /// space, and the generator turns them into one mesh. When it fails the first input is shown
    /// unchanged with the reason.
    fn generate_many(&mut self, scene: &Scene, id: ObjectId, depth: usize, generator: &crate::generator::Generator) -> Evaluated {
        let inputs = if generator.needs_mesh() { scene.generator_inputs(id, generator) } else { Vec::new() };
        if inputs.is_empty() && generator.needs_mesh() {
            return Evaluated { errors: vec![StepError { step: usize::MAX, message: "needs a mesh inside it".into() }], ..Evaluated::default() };
        }
        let mut errors = Vec::new();
        let mut meshes: Vec<PolyMesh> = Vec::with_capacity(inputs.len());
        // A boolean whose parts carry their own roles runs part by part.
        let roles = boolean_roles(scene, &inputs, generator);
        for c in inputs.iter().copied() {
            let inner = self.evaluate_depth(scene, c, depth + 1);
            errors.extend(inner.errors);
            let local = scene.get(c).map(|o| o.transform.matrix()).unwrap_or(Mat4::IDENTITY);
            let mut m = (*inner.mesh).clone();
            m.map_positions(|_, p| local.transform_point3(p));
            // A mirroring transform (a negative scale) turns the faces inside out; put them back.
            if local.determinant() < 0.0 {
                let all: Vec<u32> = (0..m.face_count() as u32).collect();
                if let Ok(flipped) = edit::flip_faces(&m, &all) {
                    m = flipped;
                }
            }
            meshes.push(m);
        }
        self.runs += 1;
        let made = match &roles {
            Some(roles) => {
                let parts: Vec<crate::generator::BoolPart<'_>> =
                    meshes.iter().zip(roles).map(|(mesh, (role, name))| crate::generator::BoolPart { mesh, role: *role, name: name.as_str() }).collect();
                crate::generator::boolean_parts(&parts)
            }
            None => generator.run_noted(&meshes),
        };
        match made {
            Ok((r, notes)) => Evaluated {
                mesh: Arc::new(r),
                errors,
                warnings: notes.into_iter().map(|message| StepError { step: usize::MAX, message }).collect(),
                ..Evaluated::default()
            },
            Err(e) => {
                errors.push(StepError { step: usize::MAX, message: e.to_string() });
                let shown = if meshes.is_empty() { PolyMesh::default() } else { meshes.swap_remove(0) };
                Evaluated { mesh: Arc::new(shown), errors, ..Evaluated::default() }
            }
        }
    }
}

/// The role and name of each input of a boolean generator when any of them has a role of its own
/// ([`crate::Object::bool_role`]); the others take the generator's operation, the first one adding.
/// `None` for other generators and for a boolean with no roles set (it folds as before).
fn boolean_roles(scene: &Scene, inputs: &[ObjectId], generator: &crate::generator::Generator) -> Option<Vec<(modelcraft_ops::boolean::BoolOp, String)>> {
    use modelcraft_ops::boolean::BoolOp;
    let crate::generator::Generator::Boolean { op } = generator else { return None };
    if !inputs.iter().any(|c| scene.get(*c).is_some_and(|o| o.bool_role.is_some())) {
        return None;
    }
    Some(
        inputs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let o = scene.get(*c);
                let role = o.and_then(|o| o.bool_role).unwrap_or(if i == 0 { BoolOp::Union } else { *op });
                (role, o.map(|o| o.name.clone()).unwrap_or_default())
            })
            .collect(),
    )
}

/// The matrix that takes a target object's space into the generator's space.
fn target_frame(scene: &Scene, generator: ObjectId, target: ObjectId) -> Mat4 {
    let to_gen = scene.world_matrix(generator).inverse() * scene.world_matrix(target);
    if to_gen.is_finite() { to_gen } else { Mat4::IDENTITY }
}

/// The cache key of a final mesh. A clone generator also depends on its target and on where the
/// target sits relative to it, which the subtree revision does not cover.
fn generator_key(scene: &Scene, id: ObjectId) -> u64 {
    let mut key = scene.deep_rev(id);
    // A field read at other moments (delayed, trailing or frozen) changes with the frame even
    // when nothing in the scene moves now.
    if scene.subtree(id).iter().any(|c| matches!(scene.get(*c).map(|o| &o.kind), Some(ObjectKind::Field { field }) if !field.time.is_now())) {
        key = (key ^ scene.anim.frame.to_bits().rotate_left(7)).wrapping_mul(0x0100_0000_01b3);
    }
    // A shrink-wrap also depends on its target object and on where it sits relative to the mesh.
    let is_mesh = matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }));
    for t in if is_mesh { crate::rig::target_closure(scene, id) } else { Vec::new() } {
        let mut h = key ^ scene.deep_rev(t).rotate_left(29);
        for f in target_frame(scene, id, t).to_cols_array() {
            h = (h ^ u64::from(f.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
        key = h;
    }
    // A group's deformer: its settings (and fields), and where it sits relative to the mesh.
    let group_deformers = if is_mesh { crate::rig::group_deformers(scene, id) } else { Vec::new() };
    for d in &group_deformers {
        let mut h = key ^ scene.deep_rev(*d).rotate_left(13);
        for f in target_frame(scene, id, *d).to_cols_array() {
            h = (h ^ u64::from(f.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
        key = h;
    }
    // A formula deformer that reads the time or the frame changes with the frame.
    if is_mesh
        && scene
            .children(id)
            .iter()
            .chain(group_deformers.iter())
            .any(|c| matches!(scene.get(*c).map(|o| &o.kind), Some(ObjectKind::Deformer { deformer, .. }) if deformer.is_time_dependent()))
    {
        key = (key ^ scene.anim.frame.to_bits()).wrapping_mul(0x0100_0000_01b3);
        key = (key ^ scene.anim.time.fps.to_bits()).wrapping_mul(0x0100_0000_01b3);
    }
    // Instanced fur follows its emitter, and its bake plays by frame.
    if let Some(ObjectKind::Hair { hair }) = scene.get(id).map(|o| &o.kind)
        && hair.fur.is_some()
    {
        if let Some(emitter) = scene.get(id).and_then(|o| o.parent) {
            key = (key ^ generator_key(scene, emitter).rotate_left(17)).wrapping_mul(0x0100_0000_01b3);
            key ^= crate::rig::pose_key(scene, emitter) ^ crate::sim::sim_key(scene, emitter);
        }
        if hair.baked.is_some() {
            key = (key ^ scene.anim.frame.to_bits()).wrapping_mul(0x0100_0000_01b3);
        }
    }
    if matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Cloner { .. })) {
        // A clone modifier also depends on its target object, and on the time when it is animated.
        let mut h = key;
        let mut mix = |bits: u64| h = (h ^ bits).wrapping_mul(0x0100_0000_01b3);
        for m in scene.clone_modifiers(id) {
            let Some(ObjectKind::CloneModifier { modifier, target }) = scene.get(m).map(|o| &o.kind) else { continue };
            if modifier.is_time_dependent() {
                mix(scene.anim.frame.to_bits());
                mix(scene.anim.time.fps.to_bits());
            }
            if let Some(t) = target.filter(|t| scene.get(*t).is_some()) {
                mix(scene.deep_rev(t).rotate_left(21));
                for f in target_frame(scene, id, t).to_cols_array() {
                    mix(u64::from(f.to_bits()));
                }
            }
        }
        key = h;
    }
    if let Some(ObjectKind::Cloner { target: Some(t), .. }) = scene.get(id).map(|o| &o.kind)
        && scene.get(*t).is_some()
    {
        let mut h = key ^ scene.deep_rev(*t).rotate_left(21);
        for f in target_frame(scene, id, *t).to_cols_array() {
            h = (h ^ u64::from(f.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
        key = h;
    }
    // An instance depends on its master (and on the master's master, when it is an instance too).
    let mut c = id;
    for _ in 0..crate::MAX_DEPTH {
        let Some(ObjectKind::Instance { of }) = scene.get(c).map(|o| &o.kind) else { break };
        if *of == id || scene.get(*of).is_none() {
            break;
        }
        key = key.wrapping_mul(0x0100_0000_01b3) ^ scene.deep_rev(*of).rotate_left(13);
        c = *of;
    }
    key
}

/// The Pieces layout: the source (placed by `local`) with each group of its patches moved by the
/// clone modifiers of generator `id` about the group's centre. A point shared by two groups
/// follows the first. Returns the moved mesh and what went wrong.
fn move_pieces(scene: &Scene, id: ObjectId, cloner: &crate::Cloner, source: &PolyMesh, local: Mat4) -> (PolyMesh, Vec<String>) {
    let mut m = source.clone();
    m.map_positions(|_, p| local.transform_point3(p));
    let modelcraft_clone::Layout::Pieces { by } = cloner.layout else { return (m, Vec::new()) };
    let groups = modelcraft_clone::piece_groups(&m, by);
    if groups.is_empty() {
        return (m, vec!["the source has no faces to move as pieces".into()]);
    }
    let instances = groups
        .iter()
        .enumerate()
        .map(|(i, g)| modelcraft_clone::CloneInstance { matrix: Mat4::from_translation(g.centre), color: [1.0; 4], index: i as u32 })
        .collect();
    let mut set = modelcraft_clone::CloneSet { instances, ..Default::default() };
    let problems = apply_modifiers(scene, id, cloner.seed, &mut set);
    let rest = m.positions().to_vec();
    let mut pts = rest.clone();
    let mut done = vec![false; pts.len()];
    for (g, inst) in groups.iter().zip(&set.instances) {
        let t = inst.matrix * Mat4::from_translation(-g.centre);
        if !t.is_finite() {
            continue;
        }
        for f in &g.faces {
            for v in m.face_vertices(*f) {
                let v = v as usize;
                if let (Some(d), Some(r), Some(p)) = (done.get_mut(v), rest.get(v), pts.get_mut(v))
                    && !*d
                {
                    *d = true;
                    *p = t.transform_point3(*r);
                }
            }
        }
    }
    let _ = m.set_positions(&pts);
    (m, problems)
}

/// Run the clone modifiers inside generator `id`, in order, on the freshly laid out clones (in the
/// generator's space). Returns what went wrong, for the status line.
fn apply_modifiers(scene: &Scene, id: ObjectId, seed: u32, set: &mut modelcraft_clone::CloneSet) -> Vec<String> {
    let mut problems = Vec::new();
    let seconds = (scene.anim.frame / scene.anim.time.fps.max(1e-6)) as f32;
    let to_generator = scene.world_matrix(id).inverse();
    for m in scene.clone_modifiers(id) {
        let Some(o) = scene.get(m) else { continue };
        let ObjectKind::CloneModifier { modifier, target } = &o.kind else { continue };
        let point = target.filter(|t| *t != id && scene.get(*t).is_some()).map(|t| to_generator.transform_point3(scene.world_matrix(t).w_axis.truncate()));
        if modifier.needs_target() && point.is_none() {
            problems.push(format!("{} needs a target object: choose one in the Properties panel", o.name));
            continue;
        }
        // The fields inside the modifier weigh each clone, seen in the generator's space.
        let stack = scene.field_stack_from(m, o.transform.matrix().inverse());
        if let Some(problem) = modifier.problem(set.instances.len()) {
            problems.push(format!("{} was skipped: {problem}", o.name));
            continue;
        }
        let weight = |p: Vec3| stack.weight(p);
        modifier.apply(set, &modelcraft_clone::Context { seed, time: seconds, target: point, weight: &weight });
    }
    problems
}

/// Bring `cache` up to `want` steps of an object with revision `rev`, `source` and `steps`:
/// keep the outputs of leading steps that did not change and run the rest. Returns how many
/// steps ran.
fn advance(cache: &mut StepCache, rev: u64, source: &Source, steps: &[Step], want: usize) -> u64 {
    if cache.rev != rev || cache.seen_source.is_none() {
        // Keep the outputs of the leading steps that did not change.
        cache.rev = rev;
        let same_source = cache.seen_source.as_ref().is_some_and(|s| same_source(s, source));
        let keep = if same_source { cache.seen_steps.iter().zip(steps).take_while(|(a, b)| same_step(a, b)).count() } else { 0 };
        cache.outputs.truncate(keep);
        cache.errors.retain(|e| e.step < keep);
        cache.warnings.retain(|e| e.step < keep);
        if !same_source {
            cache.source = None;
            cache.seen_source = Some(source.clone());
        }
        cache.seen_steps = steps.to_vec();
    }
    let src = match &cache.source {
        Some(s) => s.clone(),
        None => {
            let s = match source {
                Source::Mesh { mesh } => mesh.clone(),
                Source::Primitive { primitive } => match primitive.build() {
                    Ok(m) => Arc::new(m),
                    Err(e) => {
                        cache.errors.push(StepError { step: usize::MAX, message: e.to_string() });
                        Arc::new(PolyMesh::default())
                    }
                },
            };
            cache.source = Some(s.clone());
            s
        }
    };
    let mut runs = 0;
    let want = want.min(steps.len());
    while cache.outputs.len() < want {
        let i = cache.outputs.len();
        let prev = cache.outputs.last().cloned().unwrap_or_else(|| src.clone());
        let Some(step) = steps.get(i) else { break };
        let out = if step.enabled && step.op.is_marker() {
            // Nothing to compute: share the previous output instead of copying it.
            prev
        } else if step.enabled {
            runs += 1;
            let mut warned = Vec::new();
            // An operation that built its faces anew without their surface-material slots gets
            // them from the nearest faces before it.
            let result =
                run_step_warn(&prev, &step.op, &mut warned).map(|m| if step.op.sets_materials() { m } else { modelcraft_ops::surface::carry(&prev, m) });
            cache.warnings.extend(warned.into_iter().map(|message| StepError { step: i, message }));
            match result {
                Ok(m) => Arc::new(m),
                Err(e) => {
                    cache.errors.push(StepError { step: i, message: e.to_string() });
                    prev
                }
            }
        } else {
            prev
        };
        cache.outputs.push(out);
    }
    runs
}

fn same_source(a: &Source, b: &Source) -> bool {
    match (a, b) {
        (Source::Mesh { mesh: x }, Source::Mesh { mesh: y }) => Arc::ptr_eq(x, y),
        (Source::Primitive { primitive: x }, Source::Primitive { primitive: y }) => x == y,
        _ => false,
    }
}

/// Cheap step comparison (sculpt layers by identity, not by content).
fn same_step(a: &Step, b: &Step) -> bool {
    match (&a.op, &b.op) {
        (StepOp::Sculpt { layer: x }, StepOp::Sculpt { layer: y }) => {
            a.id == b.id
                && a.enabled == b.enabled
                && x.level == y.level
                && x.topology.as_ref().map(Arc::as_ptr) == y.topology.as_ref().map(Arc::as_ptr)
                && Arc::ptr_eq(&x.positions, &y.positions)
                && Arc::ptr_eq(&x.mask, &y.mask)
                && Arc::ptr_eq(&x.patches, &y.patches)
        }
        _ => a == b,
    }
}

/// Run one history step, collecting in `warnings` what went less well than asked (see
/// [`Evaluated::warnings`]).
/// Even remesh that keeps a textured mesh textured: the new quads take their UVs from the closest
/// points of the old surface, one source UV island per quad (so a quad never straddles a seam).
/// A source too large for the transfer gives the quads without UVs, as the remesh itself does.
pub fn even_remesh_keeping_uvs(m: &PolyMesh, cell: f32) -> Result<PolyMesh, OpError> {
    let mut out = modelcraft_ops::remesh::even_remesh(m, cell)?;
    if m.has_uvs()
        && let Ok((uvs, _)) = modelcraft_uv::transfer_uvs(m, &out, &modelcraft_uv::TransferOptions::default())
    {
        out.set_uvs(&uvs)?;
    }
    Ok(out)
}

fn run_step_warn(m: &PolyMesh, op: &StepOp, warnings: &mut Vec<String>) -> Result<PolyMesh, OpError> {
    let (nv, ne, nf) = (m.vertex_count(), m.edge_count(), m.face_count());
    match op {
        StepOp::Extrude { faces, distance, offset, subdivisions, variation, seed, caps, individual } => {
            edit::check_selection(faces, nf, "face")?;
            let o = modelcraft_ops::extrude::ExtrudeOptions {
                distance: *distance,
                offset: *offset,
                subdivisions: *subdivisions,
                variation: *variation,
                seed: *seed,
                caps: *caps,
                individual: *individual,
            };
            modelcraft_ops::extrude::extrude_faces_with(m, faces, &o)
        }
        StepOp::ExtrudeEdges { edges, distance, lift } => {
            edit::check_selection(edges, ne, "edge")?;
            modelcraft_ops::extrude::extrude_edges(m, edges, *distance, *lift)
        }
        StepOp::ExtrudeVertices { verts, width, distance } => {
            edit::check_selection(verts, nv, "vertex")?;
            modelcraft_ops::extrude::extrude_vertices(m, verts, *width, *distance)
        }
        StepOp::ExtrudeAlongPath { faces, path, segments, twist, taper, caps, individual } => {
            edit::check_selection(faces, nf, "face")?;
            let path: Vec<glam::Vec3> = path.iter().map(|p| glam::Vec3::from(*p)).collect();
            let o = modelcraft_ops::extrude_path::PathOptions { segments: *segments, twist: *twist, taper: *taper, caps: *caps, individual: *individual };
            modelcraft_ops::extrude_path::extrude_along_path(m, faces, &path, &o)
        }
        StepOp::Inset { faces, amount } => {
            edit::check_selection(faces, nf, "face")?;
            edit::inset_faces(m, faces, *amount)
        }
        StepOp::Bevel { edges, width, segments, profile, tension } => {
            edit::check_selection(edges, ne, "edge")?;
            let o = modelcraft_ops::bevel::BevelOptions { width: *width, segments: *segments, profile: *profile, tension: *tension };
            modelcraft_ops::bevel::bevel_edges_with(m, edges, &o)
        }
        StepOp::BevelVertices { verts, width } => {
            edit::check_selection(verts, nv, "vertex")?;
            modelcraft_ops::bevel::bevel_vertices(m, verts, *width)
        }
        StepOp::SlicePlane { point, normal, faces } => {
            edit::check_selection(faces, nf, "face")?;
            modelcraft_ops::cut::slice(m, &modelcraft_ops::cut::Slice { point: *point, normal: *normal, limits: Vec::new(), faces: faces.clone() })
        }
        StepOp::CutLine { a, b, view, front_only } => modelcraft_ops::cut::cut_line(m, *a, *b, *view, *front_only),
        StepOp::PaintStroke { points, radius, strength, color, erase, falloff, pressure } => {
            let brush = modelcraft_ops::paint::Brush {
                radius: *radius,
                strength: *strength,
                color: *color,
                mode: if *erase { modelcraft_ops::paint::Mode::Erase } else { modelcraft_ops::paint::Mode::Paint },
            };
            modelcraft_ops::paint::stroke_with_pressure(m, points, pressure, &brush, &|x| falloff.weight(x))
        }
        StepOp::CornerColors { rgba } => match modelcraft_ops::paint::decode_rgba(rgba) {
            Some(list) => modelcraft_ops::paint::set_corner_colors(m, &list),
            None => Err(modelcraft_ops::OpError::Invalid("the colour list is not eight hex digits a corner".into())),
        },
        StepOp::FillColor { color, verts } => {
            edit::check_selection(verts, nv, "vertex")?;
            modelcraft_ops::paint::fill(m, verts, *color)
        }
        StepOp::MaterialStroke { points, radius, slot } => modelcraft_ops::surface::stroke(m, points, *radius, *slot),
        StepOp::FillMaterial { faces, slot } => modelcraft_ops::surface::fill(m, faces, *slot),
        StepOp::RemoveMaterialSlot { slot } => modelcraft_ops::surface::remove_slot(m, *slot),
        StepOp::Connect { verts } => {
            edit::check_selection(verts, nv, "vertex")?;
            modelcraft_ops::cut::connect(m, verts)
        }
        StepOp::AddPolygon { points, toward } => modelcraft_ops::cut::add_polygon(m, points, *toward),
        StepOp::AddQuadStrip { points, toward } => modelcraft_ops::cut::add_quad_strip(m, points, *toward),
        StepOp::AddFaces { faces } => modelcraft_ops::retopo::add_faces(m, faces),
        StepOp::PlacePoints { verts, positions } => {
            if verts.len() != positions.len() {
                return Err(OpError::Invalid(format!("{} points but {} positions", verts.len(), positions.len())));
            }
            edit::check_selection(verts, nv, "vertex")?;
            if positions.iter().any(|p| !p.is_finite()) {
                return Err(OpError::Invalid("a position is not a number".into()));
            }
            let mut out = m.clone();
            let mut pos = m.positions().to_vec();
            for (v, p) in verts.iter().zip(positions) {
                if let Some(slot) = pos.get_mut(*v as usize) {
                    *slot = *p;
                }
            }
            out.set_positions(&pos)?;
            Ok(out)
        }
        StepOp::BridgeLoops { edges, segments } => {
            edit::check_selection(edges, ne, "edge")?;
            modelcraft_ops::bridge::bridge_loops(m, edges, *segments)
        }
        StepOp::GridFill { edges, offset } => {
            edit::check_selection(edges, ne, "edge")?;
            modelcraft_ops::bridge::grid_fill(m, edges, *offset)
        }
        StepOp::SetCrease { edges, crease } => {
            edit::check_selection(edges, ne, "edge")?;
            let mut out = m.clone();
            out.update_edge_tags(edges, |t| t.crease = *crease);
            Ok(out)
        }
        StepOp::SetHard { edges, hard } => {
            edit::check_selection(edges, ne, "edge")?;
            let mut out = m.clone();
            out.update_edge_tags(edges, |t| t.hard = *hard);
            Ok(out)
        }
        StepOp::Slide { of, ids, amount, rail } => {
            match of {
                modelcraft_ops::slide::SlideOf::Edges => edit::check_selection(ids, ne, "edge")?,
                modelcraft_ops::slide::SlideOf::Vertices => edit::check_selection(ids, nv, "vertex")?,
            }
            modelcraft_ops::slide::slide(m, *of, ids, *amount, *rail)
        }
        StepOp::SmoothVertices { verts, options } => {
            edit::check_selection(verts, nv, "vertex")?;
            modelcraft_ops::slide::smooth(m, verts, options).map(|(out, _)| out)
        }
        StepOp::CollapseToPoint { elements, ids } => {
            use modelcraft_ops::polyedit::Elements;
            let (len, what) = match elements {
                Elements::Vertices => (nv, "vertex"),
                Elements::Edges => (ne, "edge"),
                Elements::Faces => (nf, "face"),
            };
            edit::check_selection(ids, len, what)?;
            modelcraft_ops::polyedit::collapse(m, *elements, ids)
        }
        StepOp::SetNormals { mode, elements, ids } => {
            use modelcraft_ops::polyedit::Elements;
            let (len, what) = match elements {
                Elements::Vertices => (nv, "vertex"),
                Elements::Edges => (ne, "edge"),
                Elements::Faces => (nf, "face"),
            };
            edit::check_selection(ids, len, what)?;
            modelcraft_ops::normals::set_normals(m, *mode, *elements, ids)
        }
        StepOp::Poke { faces, offset } => {
            edit::check_selection(faces, nf, "face")?;
            modelcraft_ops::polyedit::poke(m, faces, *offset)
        }
        StepOp::SpinEdges { edges } => {
            edit::check_selection(edges, ne, "edge")?;
            let (out, turned) = modelcraft_ops::polyedit::spin_edges(m, edges)?;
            if turned < edges.len() {
                warnings.push(format!(
                    "{} of {} edges could not turn (border, seam or a face shared with another selected edge)",
                    edges.len() - turned,
                    edges.len()
                ));
            }
            Ok(out)
        }
        StepOp::Quadrangulate { faces, angle } => {
            edit::check_selection(faces, nf, "face")?;
            modelcraft_ops::polyedit::quadrangulate(m, faces, *angle).map(|(out, _)| out)
        }
        StepOp::LoopCut { edge, cuts, offset, symmetric, profile } => {
            edit::check_selection(&[*edge], ne, "edge")?;
            let o = modelcraft_ops::loopcut::LoopCutOptions { cuts: *cuts, offset: *offset, symmetric: *symmetric, profile: *profile };
            modelcraft_ops::loopcut::loop_cut_with(m, *edge, &o)
        }
        StepOp::Merge { verts } => {
            edit::check_selection(verts, nv, "vertex")?;
            edit::merge_vertices(m, verts)
        }
        StepOp::Weld { distance } => edit::weld(m, *distance),
        StepOp::DeleteFaces { faces } => {
            edit::check_selection(faces, nf, "face")?;
            edit::delete_faces(m, faces)
        }
        StepOp::DeleteEdges { edges } => {
            edit::check_selection(edges, ne, "edge")?;
            edit::delete_edges(m, edges)
        }
        StepOp::DeleteVertices { verts } => {
            edit::check_selection(verts, nv, "vertex")?;
            edit::delete_vertices(m, verts)
        }
        StepOp::MoveVertices { verts, translate, rotate, scale, soft, symmetry } => {
            edit::check_selection(verts, nv, "vertex")?;
            if soft.is_none() && symmetry.is_none() {
                edit::transform_vertices(m, verts, *translate, *rotate, *scale)
            } else {
                let t = modelcraft_ops::soft::Xform { translate: *translate, rotate: *rotate, scale: *scale };
                modelcraft_ops::soft::transform(m, verts, t, soft.as_ref(), symmetry.as_ref())
            }
        }
        StepOp::Flip { faces } => edit::flip_faces(m, faces),
        StepOp::Triangulate => edit::triangulate(m),
        StepOp::Subdivide { levels } => subdivide::catmull_clark(m, *levels),
        StepOp::SetPatch { faces, patch } => edit::set_patch(m, faces, *patch),
        StepOp::Bridge { a, b } => {
            edit::check_selection(&[*a, *b], nf, "face")?;
            edit::bridge_faces(m, *a, *b)
        }
        StepOp::FillHole { edge } => {
            edit::check_selection(&[*edge], ne, "edge")?;
            edit::fill_hole(m, *edge)
        }
        StepOp::Mirror { axis, weld } => edit::mirror(m, *axis as usize, *weld),
        StepOp::Unwrap { seams, angle, pins, auto_cut, margin, method, from_patches } => {
            use modelcraft_uv::{Pin, SeamSet, UnwrapOptions};
            let mut set = SeamSet::from_vertex_pairs(seams);
            set.retain_existing(m);
            if let Some(a) = angle {
                set.mark_by_angle(m, *a);
            }
            if *from_patches {
                set.mark_patch_borders(m);
            }
            let pins = pins.iter().map(|p| Pin { corner: p.corner, uv: glam::Vec2::from(p.uv) }).collect();
            let opts = UnwrapOptions { pins, auto_cut: *auto_cut, layout: true, margin: margin.clamp(0.0, 0.1), method: *method };
            let (mesh, result) = modelcraft_uv::unwrap_mesh(m, &set, &opts).map_err(|e| OpError::Invalid(e.to_string()))?;
            warnings.extend(result.warnings());
            Ok(mesh)
        }
        StepOp::Seams { .. } => Ok(m.clone()),
        StepOp::TransformUvs { corners, translate, rotate_deg, scale, pivot } => {
            let t = modelcraft_uv::UvTransform {
                translate: glam::Vec2::from(*translate),
                rotate_deg: *rotate_deg,
                scale: glam::Vec2::from(*scale),
                pivot: glam::Vec2::from(*pivot),
            };
            modelcraft_uv::transform_corners(m, corners, &t).map_err(|e| OpError::Invalid(e.to_string()))
        }
        StepOp::StitchUvs { edges, align, scale } => {
            edit::check_selection(edges, ne, "edge")?;
            modelcraft_uv::stitch_islands(m, edges, &modelcraft_uv::StitchOptions { align: *align, scale: *scale }).map_err(|e| OpError::Invalid(e.to_string()))
        }
        StepOp::SetUvs { uvs } => {
            if uvs.len() != m.corner_count() {
                return Err(OpError::Invalid(format!("these UVs are for a mesh of {} corners, this one has {}", uvs.len(), m.corner_count())));
            }
            let mut out = m.clone();
            out.set_uvs(&uvs.iter().map(|u| glam::Vec2::from(*u)).collect::<Vec<_>>())?;
            Ok(out)
        }
        StepOp::SetPositions { positions } => {
            if positions.len() != m.vertex_count() {
                return Err(OpError::Invalid(format!("these positions are for a mesh of {} points, this one has {}", positions.len(), m.vertex_count())));
            }
            let mut out = m.clone();
            out.set_positions(&positions.iter().map(|p| glam::Vec3::from(*p)).collect::<Vec<_>>())?;
            Ok(out)
        }
        StepOp::SetCornerNormals { normals } => {
            if normals.len() != m.corner_count() {
                return Err(OpError::Invalid(format!("these normals are for a mesh of {} corners, this one has {}", normals.len(), m.corner_count())));
            }
            let mut out = m.clone();
            out.set_custom_normals(&normals.iter().map(|n| glam::Vec3::from(*n)).collect::<Vec<_>>())?;
            Ok(out)
        }
        StepOp::RelaxUvs { corners, iterations, mode } => {
            let opts = modelcraft_uv::RelaxOptions { iterations: *iterations, mode: *mode };
            let (mesh, report) = modelcraft_uv::relax_corners(m, corners, &opts).map_err(|e| OpError::Invalid(e.to_string()))?;
            if report.skipped > 0 {
                warnings.push(format!("{} UV island(s) could not be relaxed and were left as they were", report.skipped));
            }
            Ok(mesh)
        }
        StepOp::StraightenUvs { corners, strength } => {
            modelcraft_uv::straighten_corners(m, corners, *strength).map(|(mesh, _)| mesh).map_err(|e| OpError::Invalid(e.to_string()))
        }
        StepOp::GroupPatches { grouping } => modelcraft_ops::patches::group(m, *grouping),
        StepOp::CleanUp { distance } => modelcraft_ops::patches::clean_up(m, *distance),
        StepOp::PackUvs { margin, rotation, density, tiles, texel_density } => {
            let uvs = if *tiles > 1 || texel_density.is_some() {
                let tiles = match texel_density {
                    Some(d) => modelcraft_uvpack::UdimTiles::Density { texel_density: *d, max_tiles: modelcraft_uvpack::MAX_TILES },
                    None => modelcraft_uvpack::UdimTiles::Count(*tiles),
                };
                let opts = modelcraft_uvpack::UdimOptions { margin: *margin, rotation: *rotation, density: *density, tiles };
                modelcraft_uvpack::pack_udim_mesh(m, &opts).map_err(|e| OpError::Invalid(e.to_string()))?.0
            } else {
                let opts = modelcraft_uvpack::PackOptions { margin: *margin, rotation: *rotation, density: *density };
                modelcraft_uvpack::pack_mesh(m, &opts).map_err(|e| OpError::Invalid(e.to_string()))?.0
            };
            let mut out = m.clone();
            out.set_uvs(&uvs)?;
            Ok(out)
        }
        StepOp::ProjectUvs { projection, fit, faces } => {
            edit::check_selection(faces, nf, "face")?;
            let opts = modelcraft_uvpack::ProjectOptions { projection: *projection, fit: *fit, faces: faces.clone() };
            modelcraft_uvpack::project_mesh(m, &opts).map_err(|e| OpError::Invalid(e.to_string()))
        }
        StepOp::Sculpt { layer } => {
            let base = layer.topology.as_deref().unwrap_or(m);
            let mut out = if layer.level == 0 { base.clone() } else { subdivide::catmull_clark(base, u32::from(layer.level))? };
            let nv = out.vertex_count();
            if layer.positions.len() != nv {
                return Err(OpError::Invalid(format!("the sculpt layer has {} points but the mesh now has {nv}", layer.positions.len())));
            }
            out.set_positions(&layer.positions)?;
            if layer.patches.len() == out.face_count() {
                out.set_patches(&layer.patches)?;
            }
            Ok(out)
        }
        StepOp::EvenRemesh { cell } => even_remesh_keeping_uvs(m, *cell),
        StepOp::CloseHoles { max_edges } => modelcraft_ops::holes::close_holes_op(m, *max_edges as usize),
        StepOp::TrimPlane { point, normal, cap } => modelcraft_ops::trim::trim_plane(m, *point, *normal, *cap),
        StepOp::BooleanFaces { faces, mode, caps, cutter } => {
            edit::check_selection(faces, nf, "face")?;
            let limits = modelcraft_ops::boolean::Limits::interactive();
            let r = match cutter {
                None => modelcraft_ops::boolean::boolean_faces(m, faces, *mode, *caps, &limits)?,
                Some(c) => modelcraft_ops::boolean::boolean_faces_with(m, faces, c, *mode, *caps, &limits)?,
            };
            if r.attempt > 0 {
                warnings.push("some faces lie in one plane; the cutting faces were moved by a hair to resolve them, so the result is not exact".into());
            }
            Ok(r.mesh)
        }
        StepOp::SplitPlane { point, normal, apart, cap } => modelcraft_ops::split::split_plane(m, *point, *normal, *apart, *cap),
        StepOp::Decimate { ratio, keep } => {
            let weights = modelcraft_ops::decimate::decode_keep(keep).unwrap_or_default();
            modelcraft_ops::decimate::decimate_keeping(m, *ratio, &weights)
        }
    }
}
