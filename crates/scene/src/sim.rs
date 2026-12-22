//! Simulations in the scene.
//!
//! A **simulation object** is a child of the mesh it drives ([`modelcraft_sim::SimObject`]). Its
//! cache holds the mesh's points at each frame, in the mesh's own space; the evaluator shows the
//! cached points for the scene's current frame, so playing the timeline never runs a solver.
//! Like a skin, a simulation runs after the mesh's history and deformers, in child order. The
//! mesh's cache key covers the current frame while a simulation with a cache is on
//! ([`sim_key`]), since nothing in the tree changes between frames.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use modelcraft_mesh::PolyMesh;
use modelcraft_sim::particles::ParticleSettings;
use modelcraft_sim::{SimKind, SimObject};

use crate::{CloneInstance, CloneSet, Instances};

use crate::{ObjectId, ObjectKind, Scene};

impl Scene {
    /// The simulations of a mesh object that have a cache: its visible `Sim` children, in order.
    pub fn sims_of(&self, mesh: ObjectId) -> Vec<(ObjectId, Arc<SimObject>)> {
        self.objects()
            .iter()
            .filter(|o| o.parent == Some(mesh) && o.visible)
            .filter_map(|o| match &o.kind {
                ObjectKind::Sim { sim } if sim.cache.is_some() && sim.kind.drives_mesh() => Some((o.id, sim.clone())),
                _ => None,
            })
            .collect()
    }

    /// Whether the object is a particle system drawn as camera-facing cards (no source object of
    /// its own, `sprites` on).
    pub fn draws_cards(&self, id: ObjectId) -> bool {
        self.generator_input(id).is_none()
            && matches!(self.get(id).map(|o| &o.kind), Some(ObjectKind::Sim { sim }) if matches!(&sim.kind, SimKind::Particles(p) if p.sprites))
    }

    /// Whether the object is a simulation shown by itself: a particle system (as instances) or a
    /// liquid (as drops or a surface).
    pub fn is_particles(&self, id: ObjectId) -> bool {
        matches!(self.get(id).map(|o| &o.kind), Some(ObjectKind::Sim { sim }) if matches!(sim.kind, SimKind::Particles(_) | SimKind::Liquid(_) | SimKind::Smoke(_)))
    }

    /// Every simulation object under (or at) `id`'s children, with or without a cache.
    pub fn sim_children(&self, mesh: ObjectId) -> Vec<(ObjectId, Arc<SimObject>)> {
        self.objects()
            .iter()
            .filter(|o| o.parent == Some(mesh))
            .filter_map(|o| match &o.kind {
                ObjectKind::Sim { sim } => Some((o.id, sim.clone())),
                _ => None,
            })
            .collect()
    }
}

/// A number that changes with the current frame while the mesh has a visible simulation with a
/// cache; zero otherwise.
pub fn sim_key(scene: &Scene, mesh: ObjectId) -> u64 {
    let particles = matches!(scene.get(mesh).map(|o| &o.kind), Some(ObjectKind::Sim { sim }) if matches!(sim.kind, SimKind::Particles(_) | SimKind::Liquid(_) | SimKind::Smoke(_)) && sim.cache.is_some());
    // A spline generator follows the ropes of the splines inside it.
    let generator = matches!(scene.get(mesh).map(|o| &o.kind), Some(ObjectKind::SplineGenerator { .. }));
    let rope = generator
        && scene
            .subtree(mesh)
            .into_iter()
            .any(|c| matches!(scene.get(c).map(|o| &o.kind), Some(ObjectKind::Sim { sim }) if matches!(sim.kind, SimKind::Rope(_)) && sim.cache.is_some()));
    if !particles && !rope && scene.sims_of(mesh).is_empty() {
        return 0;
    }
    (scene.anim.frame.to_bits().wrapping_mul(0x0100_0000_01b3) ^ 0x6a09_e667_f3bc_c908) | 1
}

/// A low-poly unit sphere, the shape of a particle that has no source object of its own.
/// The default particle card: a 2 × 2 square in the XY plane facing +Z, so scaled by a particle's
/// radius it is as wide as the sphere it replaces. [`facing`] turns it towards the camera.
pub fn particle_card() -> Arc<PolyMesh> {
    static CARD: std::sync::OnceLock<Arc<PolyMesh>> = std::sync::OnceLock::new();
    CARD.get_or_init(|| {
        let corners = vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)];
        let uvs = vec![glam::Vec2::new(0.0, 0.0), glam::Vec2::new(1.0, 0.0), glam::Vec2::new(1.0, 1.0), glam::Vec2::new(0.0, 1.0)];
        Arc::new(PolyMesh::build(corners, vec![modelcraft_mesh::Polygon::with_uvs(vec![0, 1, 2, 3], uvs)]).map(|(m, _)| m).unwrap_or_default())
    })
    .clone()
}

/// `world` (an instance's world matrix) turned to `turn` (a camera's orientation, from camera to
/// world space), keeping its place and size: a card drawn with it faces that camera.
pub fn facing(world: Mat4, turn: Quat) -> Mat4 {
    let (scale, _, place) = world.to_scale_rotation_translation();
    let m = Mat4::from_scale_rotation_translation(scale, turn, place);
    if m.is_finite() { m } else { world }
}

/// The orientation of a camera whose view matrix (world to camera) is `view`, for [`facing`].
pub fn camera_turn(view: Mat4) -> Quat {
    let q = Quat::from_mat4(&view.inverse()).normalize();
    if q.is_finite() { q } else { Quat::IDENTITY }
}

pub fn particle_sphere() -> Arc<PolyMesh> {
    static SPHERE: std::sync::OnceLock<Arc<PolyMesh>> = std::sync::OnceLock::new();
    SPHERE.get_or_init(|| Arc::new(crate::Primitive::Sphere { radius: 1.0, segments: 8, rings: 6 }.build().unwrap_or_default())).clone()
}

/// The particles of a system at the scene's current frame as instances of `source`, in the
/// space of the system's own object (positions in the cache are world space). Dead slots are
/// left out. At most [`crate::MAX_CLONES`] are drawn; `truncated` says when there are more.
/// A source object brings its own size (`local`), the default sphere is scaled by each
/// particle's size.
pub fn particle_instances(
    scene: &Scene,
    id: ObjectId,
    settings: &ParticleSettings,
    cache: &modelcraft_sim::FrameCache,
    source: Arc<PolyMesh>,
    source_object: Option<ObjectId>,
) -> Instances {
    let mut points: Vec<Vec3> = Vec::new();
    let mut set = CloneSet::default();
    // Age, life and speed for colour and size over life, when the settings use them.
    let mut attrs: Vec<Vec3> = Vec::new();
    let sim_attrs = match scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Sim { sim }) if settings.uses_attributes() => sim.attributes.clone(),
        _ => None,
    };
    let have_attrs = sim_attrs.is_some_and(|a| a.points() == cache.points() && a.sample(scene.anim.frame, &mut attrs));
    if cache.sample(scene.anim.frame, &mut points) {
        let to_local = scene.world_matrix(id).inverse();
        let to_local = if to_local.is_finite() { to_local } else { glam::Mat4::IDENTITY };
        let local = source_object.and_then(|c| scene.get(c)).map(|o| o.transform.matrix());
        for (i, p) in points.iter().enumerate() {
            if !p.is_finite() {
                continue;
            }
            if set.instances.len() >= crate::MAX_CLONES {
                set.truncated = true;
                break;
            }
            let (color, grow) =
                if have_attrs { attrs.get(i).filter(|a| a.is_finite()).map_or(([1.0; 4], 1.0), |a| settings.look(*a)) } else { ([1.0; 4], 1.0) };
            let size = settings.size_of(i) * grow;
            let m = match local {
                Some(l) => to_local * glam::Mat4::from_translation(*p) * glam::Mat4::from_scale(Vec3::splat(size / settings.size.max(1e-6))) * l,
                None => to_local * glam::Mat4::from_scale_rotation_translation(Vec3::splat(size), glam::Quat::IDENTITY, *p),
            };
            set.instances.push(CloneInstance { matrix: if m.is_finite() { m } else { glam::Mat4::IDENTITY }, color, index: i as u32 });
        }
    }
    Instances { source, source_object, clones: set }
}

/// Most cached positions read to draw particle trails (frames back × pool slots); longer trails
/// on a larger pool are shortened to fit.
pub const MAX_TRAIL_SAMPLES: usize = 4_000_000;
/// Most points along all the trails of one particle system together.
pub const MAX_TRAIL_POINTS: usize = 400_000;

/// The trails of a particle system at the scene's frame, in its local space: for every live
/// particle, its cached path over the last `trail_frames` frames as a thin four-sided tube, its
/// thickness `trail_width` of the particle's size at the particle and a fifth of that at the tail.
/// A path stops where the slot was dead (so a reused slot never joins two particles) and skips
/// samples that did not move (before the first cached frame, every sample is the first). Also
/// returns a note when the trails were shortened or cut to fit the caps.
pub fn particle_trails(scene: &Scene, id: ObjectId, settings: &ParticleSettings, cache: &modelcraft_sim::FrameCache) -> (PolyMesh, Option<String>) {
    let n = cache.points();
    let mut back = settings.trail_frames.min(modelcraft_sim::particles::MAX_TRAIL_FRAMES) as usize;
    if back == 0 || n == 0 {
        return (PolyMesh::default(), None);
    }
    let mut note = None;
    if (back + 1).saturating_mul(n) > MAX_TRAIL_SAMPLES {
        back = (MAX_TRAIL_SAMPLES / n).saturating_sub(1);
        note = Some(format!("the trails are shortened to {back} frames to fit {n} particles"));
        if back == 0 {
            return (PolyMesh::default(), note);
        }
    }
    let frame = scene.anim.frame;
    let mut history: Vec<Vec<Vec3>> = Vec::with_capacity(back + 1);
    for k in 0..=back {
        let mut points = Vec::new();
        if !cache.sample(frame - k as f64, &mut points) || points.len() != n {
            return (PolyMesh::default(), None);
        }
        history.push(points);
    }
    let to_local = scene.world_matrix(id).inverse();
    let to_local = if to_local.is_finite() { to_local } else { glam::Mat4::IDENTITY };
    let mut positions: Vec<Vec3> = Vec::new();
    let mut polygons: Vec<modelcraft_mesh::Polygon> = Vec::new();
    let mut path: Vec<Vec3> = Vec::with_capacity(back + 1);
    for i in 0..n {
        let first = history[0][i];
        if !first.is_finite() {
            continue;
        }
        path.clear();
        path.push(first);
        for h in &history[1..] {
            let q = h[i];
            if !q.is_finite() {
                break;
            }
            if path.last().is_some_and(|l| l.distance(q) > 1e-6) {
                path.push(q);
            }
        }
        if path.len() < 2 {
            continue;
        }
        if positions.len() + 4 * path.len() > MAX_TRAIL_POINTS {
            note = Some(format!("more than {MAX_TRAIL_POINTS} trail points; the rest of the trails are not drawn"));
            break;
        }
        let base = settings.size_of(i) * settings.trail_width;
        let last = (path.len() - 1) as f32;
        let start = positions.len() as u32;
        for (j, p) in path.iter().enumerate() {
            // Along the path here, and two directions across it.
            let along = if j + 1 < path.len() { path[j] - path[j + 1] } else { path[j - 1] - path[j] }.normalize_or(Vec3::Y);
            let up = if along.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            let side = along.cross(up).normalize_or(Vec3::X);
            let other = along.cross(side).normalize_or(Vec3::Z);
            let r = base * (1.0 - 0.8 * j as f32 / last);
            for c in [side, other, -side, -other] {
                positions.push(to_local.transform_point3(*p + c * r));
            }
        }
        for j in 0..path.len() as u32 - 1 {
            let (a, b) = (start + 4 * j, start + 4 * (j + 1));
            for s in 0..4 {
                let t = (s + 1) % 4;
                polygons.push(modelcraft_mesh::Polygon::new(vec![a + s, b + s, b + t, a + t]));
            }
        }
    }
    match PolyMesh::build(positions, polygons) {
        Ok((m, _)) => (m, note),
        Err(e) => (PolyMesh::default(), Some(format!("the trails cannot be drawn: {e}"))),
    }
}

/// Show the cached points of a mesh object's simulations at the current frame. Returns the
/// changed mesh (`None` when nothing applies) and messages for caches that could not be shown.
pub fn apply_sims(scene: &Scene, mesh_id: ObjectId, mesh: &PolyMesh) -> (Option<PolyMesh>, Vec<String>) {
    let sims = scene.sims_of(mesh_id);
    if sims.is_empty() {
        return (None, Vec::new());
    }
    let mut errors = Vec::new();
    let mut points: Vec<Vec3> = Vec::new();
    let mut shown = false;
    // The faces a tearing cloth has lost by this frame.
    let mut torn: Option<Vec<bool>> = None;
    for (_, s) in sims {
        let Some(cache) = &s.cache else { continue };
        if cache.points() != mesh.vertex_count() {
            errors.push(format!("the simulation cache has {} points but the mesh has {}: bake it again", cache.points(), mesh.vertex_count()));
            continue;
        }
        if cache.sample(scene.anim.frame, &mut points) {
            shown = true;
            if let (SimKind::Cloth(c), Some(attrs)) = (&s.kind, &s.attributes) {
                let mut mask: Vec<Vec3> = Vec::new();
                if c.tear > 0.0 && attrs.points() == mesh.vertex_count() && attrs.sample(scene.anim.frame, &mut mask) {
                    torn = Some(modelcraft_sim::cloth::torn_faces(&mask, mesh.face_count()));
                }
            }
        }
    }
    if !shown {
        return (None, errors);
    }
    let mut out = mesh.clone();
    // A dead (NaN) point cannot be a mesh vertex: keep it where the mesh has it.
    for (i, p) in points.iter_mut().enumerate() {
        if !p.is_finite() {
            *p = mesh.positions().get(i).copied().unwrap_or(Vec3::ZERO);
        }
    }
    if let Err(e) = out.set_positions(&points) {
        errors.push(e.to_string());
        return (None, errors);
    }
    // Torn faces go; every vertex stays, so the cache still lines up with the mesh.
    if let Some(torn) = torn.filter(|t| t.iter().any(|d| *d)) {
        let kept = out.to_polygons().into_iter().zip(torn).filter(|(_, gone)| !gone).map(|(p, _)| p).collect();
        match PolyMesh::build(out.positions().to_vec(), kept) {
            Ok((m, _)) => out = m,
            Err(e) => errors.push(e.to_string()),
        }
    }
    (Some(out), errors)
}

/// The baked cache of the visible rope inside a spline object, if it has one.
pub fn rope_of(scene: &Scene, spline: ObjectId) -> Option<Arc<modelcraft_sim::FrameCache>> {
    scene.objects().iter().filter(|o| o.parent == Some(spline) && o.visible).find_map(|o| match &o.kind {
        ObjectKind::Sim { sim } if matches!(sim.kind, SimKind::Rope(_)) => sim.cache.clone(),
        _ => None,
    })
}

/// Move a spline's drawn points to where its rope's cache has them at the scene frame (the cache
/// is in world space, chain after chain). A cache that no longer fits the points is left alone.
pub fn apply_rope(scene: &Scene, spline: ObjectId, cache: &modelcraft_sim::FrameCache, lines: &mut [modelcraft_spline::Polyline]) {
    let total: usize = lines.iter().map(|l| l.points.len()).sum();
    if cache.points() != total {
        return;
    }
    let mut points: Vec<Vec3> = Vec::new();
    if !cache.sample(scene.anim.frame, &mut points) {
        return;
    }
    let to_local = scene.world_matrix(spline).inverse();
    if !to_local.is_finite() {
        return;
    }
    let mut k = 0;
    for line in lines.iter_mut() {
        for p in &mut line.points {
            if let Some(q) = points.get(k).filter(|q| q.is_finite()) {
                *p = to_local.transform_point3(*q);
            }
            k += 1;
        }
    }
}

/// Most cells a smoke draws.
pub const MAX_SMOKE_CELLS: usize = 200_000;
/// Cells with less smoke and flame than this are not drawn.
const SMOKE_SHOWN: f32 = 0.05;

/// A unit cube (side 1, centred), the shape a smoke cell is drawn as.
pub fn smoke_cube() -> Arc<PolyMesh> {
    static CUBE: std::sync::OnceLock<Arc<PolyMesh>> = std::sync::OnceLock::new();
    CUBE.get_or_init(|| Arc::new(crate::Primitive::Cube { size: Vec3::ONE, segments: 1 }.build().unwrap_or_default())).clone()
}

/// The blocks of `side`³ cells with something to show, with their mean smoke and flame, or `None`
/// when there are more than [`MAX_SMOKE_CELLS`].
fn smoke_blocks(grid: &modelcraft_sim::smoke::Grid, cells: &[Vec3], side: usize) -> Option<Vec<([usize; 3], f32, f32)>> {
    let [nx, ny, nz] = grid.size;
    let mut out = Vec::new();
    for bk in 0..nz.div_ceil(side) {
        for bj in 0..ny.div_ceil(side) {
            for bi in 0..nx.div_ceil(side) {
                let (mut smoke, mut flame) = (0.0f32, 0.0f32);
                for k in bk * side..((bk + 1) * side).min(nz) {
                    for j in bj * side..((bj + 1) * side).min(ny) {
                        for i in bi * side..((bi + 1) * side).min(nx) {
                            let v = cells.get(grid.index(i, j, k)).copied().unwrap_or(Vec3::ZERO);
                            smoke += v.x;
                            flame += v.z;
                        }
                    }
                }
                let share = 1.0 / (side * side * side) as f32;
                let (smoke, flame) = (smoke * share, flame * share);
                let shown = smoke.max(flame);
                if shown.is_nan() || shown <= SMOKE_SHOWN {
                    continue;
                }
                if out.len() >= MAX_SMOKE_CELLS {
                    return None;
                }
                out.push(([bi, bj, bk], smoke, flame));
            }
        }
    }
    Some(out)
}

/// A smoke at the scene's current frame as tinted cubes in its object's space: smoke grey and
/// growing with its density, fire from orange to yellow with its flame.
pub fn smoke_instances(scene: &Scene, id: ObjectId, grid: &modelcraft_sim::smoke::Grid, cache: &modelcraft_sim::FrameCache) -> Instances {
    let mut set = CloneSet::default();
    let mut cells: Vec<Vec3> = Vec::new();
    let [nx, ny, nz] = grid.size;
    if cache.points() == nx * ny * nz && cache.sample(scene.anim.frame, &mut cells) {
        let to_local = scene.world_matrix(id).inverse();
        let to_local = if to_local.is_finite() { to_local } else { glam::Mat4::IDENTITY };
        // A grid with more smoke than can be drawn cell by cell is drawn in blocks of cells.
        let mut side = 1;
        let mut blocks = smoke_blocks(grid, &cells, side);
        while blocks.is_none() && side < nx.max(ny).max(nz) {
            side *= 2;
            blocks = smoke_blocks(grid, &cells, side);
        }
        for (at, smoke, flame) in blocks.unwrap_or_default() {
            let fill = smoke.max(flame).clamp(0.0, 1.0).cbrt();
            let color = if flame > SMOKE_SHOWN {
                let f = flame.clamp(0.0, 1.0);
                [1.0, 0.35 + 0.6 * f, 0.08 + 0.3 * f, 1.0]
            } else {
                let g = (0.85 - 0.35 * smoke.clamp(0.0, 1.0)).clamp(0.2, 1.0);
                [g, g, g, 1.0]
            };
            let width = grid.cell * side as f32;
            let corner = Vec3::from_array(at.map(|n| n as f32));
            let centre = grid.origin + (corner + 0.5) * width;
            let m = to_local * glam::Mat4::from_scale_rotation_translation(Vec3::splat(width * fill), glam::Quat::IDENTITY, centre);
            set.instances.push(CloneInstance {
                matrix: if m.is_finite() { m } else { glam::Mat4::IDENTITY },
                color,
                index: grid.index(at[0] * side, at[1] * side, at[2] * side) as u32,
            });
        }
    }
    Instances { source: smoke_cube(), source_object: None, clones: set }
}

/// Most drops a liquid draws as instances.
pub const MAX_DROPS: usize = 200_000;

/// A liquid at the scene's current frame, in the space of its own object: drops (small spheres
/// `spacing` across) or, with `surface`, one mesh around them ([`crate::liquid_surface`]).
pub fn liquid_display(
    scene: &Scene,
    id: ObjectId,
    settings: &modelcraft_sim::liquid::LiquidSettings,
    cache: &modelcraft_sim::FrameCache,
) -> (Option<PolyMesh>, Option<Instances>, Option<String>) {
    let mut points: Vec<Vec3> = Vec::new();
    if !cache.sample(scene.anim.frame, &mut points) {
        return (None, None, None);
    }
    points.retain(|p| p.is_finite());
    let to_local = scene.world_matrix(id).inverse();
    let to_local = if to_local.is_finite() { to_local } else { glam::Mat4::IDENTITY };
    if settings.surface {
        return match crate::liquid_surface::surface(&points, settings.spacing) {
            Ok((mut m, note)) => {
                let moved: Vec<Vec3> = m.positions().iter().map(|p| to_local.transform_point3(*p)).collect();
                if m.set_positions(&moved).is_err() {
                    return (None, None, Some("the liquid surface could not be placed".into()));
                }
                (Some(m), None, note)
            }
            Err(e) => (None, None, Some(e)),
        };
    }
    let mut set = CloneSet::default();
    let r = settings.spacing * 0.5;
    for (i, p) in points.iter().enumerate() {
        if set.instances.len() >= MAX_DROPS {
            set.truncated = true;
            break;
        }
        let m = to_local * glam::Mat4::from_scale_rotation_translation(Vec3::splat(r), glam::Quat::IDENTITY, *p);
        set.instances.push(CloneInstance { matrix: if m.is_finite() { m } else { glam::Mat4::IDENTITY }, color: [1.0; 4], index: i as u32 });
    }
    let note = set.truncated.then(|| format!("more than {MAX_DROPS} drops; the rest are not drawn"));
    (None, Some(Instances { source: particle_sphere(), source_object: None, clones: set }), note)
}

/// Repair the simulation objects of a scene read from a file.
pub(crate) fn repair(scene: &mut Scene) {
    let ids: Vec<ObjectId> = scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Sim { .. })).map(|o| o.id).collect();
    for id in ids {
        let Ok(o) = scene.edit(id) else { continue };
        if let ObjectKind::Sim { sim } = &mut o.kind {
            Arc::make_mut(sim).sanitize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Evaluator, Source};
    use modelcraft_ops::primitives::Primitive;
    use modelcraft_sim::{FrameCache, SimKind};

    fn plane() -> (Scene, ObjectId) {
        let mut s = Scene::new();
        let kind = ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::default_of("plane").unwrap() }, steps: vec![] };
        let id = s.add("Plane", kind, None).unwrap();
        (s, id)
    }

    /// A cache that lifts every point by `frame` units along Y.
    fn rising(rest: &[Vec3], frames: usize) -> FrameCache {
        let mut c = FrameCache::new(24.0, 1.0, 1.0, rest.len());
        for f in 0..frames {
            let pts: Vec<Vec3> = rest.iter().map(|p| *p + Vec3::Y * f as f32).collect();
            c.push(&pts, usize::MAX).unwrap();
        }
        c
    }

    fn add_sim(s: &mut Scene, mesh: ObjectId, cache: FrameCache) -> ObjectId {
        let mut sim = SimObject::new(SimKind::Cache);
        sim.cache = Some(Arc::new(cache));
        s.add("Cache", ObjectKind::Sim { sim: Arc::new(sim) }, Some(mesh)).unwrap()
    }

    #[test]
    fn the_timeline_plays_the_cache_and_only_then() {
        let (mut s, mesh) = plane();
        let mut ev = Evaluator::new();
        let rest = ev.evaluate(&s, mesh).mesh;
        assert_eq!(sim_key(&s, mesh), 0);
        let sim = add_sim(&mut s, mesh, rising(rest.positions(), 5));
        s.set_frame(1.0);
        let at1 = ev.evaluate(&s, mesh).mesh;
        assert!(at1.positions().iter().zip(rest.positions()).all(|(a, b)| (*a - *b).length() < 1e-6), "frame 1 is the rest state");
        s.set_frame(4.0);
        let at4 = ev.evaluate(&s, mesh).mesh;
        assert!(at4.positions().iter().zip(rest.positions()).all(|(a, b)| ((*a - *b) - Vec3::Y * 3.0).length() < 1e-5));
        s.set_frame(2.5);
        let mid = ev.evaluate(&s, mesh).mesh;
        assert!((mid.position(0) - rest.position(0) - Vec3::Y * 1.5).length() < 1e-5, "between frames it interpolates");
        s.set_frame(99.0);
        assert!((ev.evaluate(&s, mesh).mesh.position(0) - rest.position(0) - Vec3::Y * 4.0).length() < 1e-5, "after the cache the last frame holds");
        // The same frame is cached; a hidden simulation is off.
        let a = ev.evaluate(&s, mesh).mesh;
        assert!(Arc::ptr_eq(&a, &ev.evaluate(&s, mesh).mesh));
        s.edit(sim).unwrap().visible = false;
        assert!(ev.evaluate(&s, mesh).mesh.positions().iter().zip(rest.positions()).all(|(a, b)| (*a - *b).length() < 1e-6));
        assert_eq!(sim_key(&s, mesh), 0);
    }

    #[test]
    fn a_cache_of_another_size_is_skipped_and_says_so() {
        let (mut s, mesh) = plane();
        let mut ev = Evaluator::new();
        let rest = ev.evaluate(&s, mesh).mesh;
        add_sim(&mut s, mesh, rising(&rest.positions()[..2], 3));
        let e = ev.evaluate(&s, mesh);
        assert_eq!(e.errors.len(), 1);
        assert!(e.errors[0].message.contains("bake it again"));
        assert!(e.mesh.positions().iter().zip(rest.positions()).all(|(a, b)| (*a - *b).length() < 1e-6));
    }

    #[test]
    fn dead_points_keep_the_meshs_own_position() {
        let (mut s, mesh) = plane();
        let mut ev = Evaluator::new();
        let rest = ev.evaluate(&s, mesh).mesh;
        let mut c = FrameCache::new(24.0, 1.0, 1.0, rest.vertex_count());
        let mut f = rest.positions().to_vec();
        f[0] = modelcraft_sim::DEAD;
        c.push(&f, usize::MAX).unwrap();
        add_sim(&mut s, mesh, c);
        s.set_frame(1.0);
        let e = ev.evaluate(&s, mesh);
        assert!(e.errors.is_empty());
        assert_eq!(e.mesh.position(0), rest.position(0));
    }

    #[test]
    fn simulation_objects_repair_and_survive_the_json_round_trip_without_the_cache() {
        let (mut s, mesh) = plane();
        let rest = Evaluator::new().evaluate(&s, mesh).mesh;
        let id = add_sim(&mut s, mesh, rising(rest.positions(), 2));
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("data"), "no points in the project JSON");
        let back: Scene = serde_json::from_str(&json).unwrap();
        let back = back.repaired().unwrap();
        let ObjectKind::Sim { sim } = &back.get(id).unwrap().kind else { panic!() };
        assert!(sim.cache.is_none());
        let hostile = json.replace("\"substeps\":4", "\"substeps\":4000").replace("\"fps\":24.0", "\"fps\":-1.0");
        let back: Scene = serde_json::from_str(&hostile).unwrap();
        let back = back.repaired().unwrap();
        let ObjectKind::Sim { sim } = &back.get(id).unwrap().kind else { panic!() };
        assert!(sim.timing.validate().is_ok());
    }

    #[test]
    fn particle_trails_follow_each_path_back_and_stop_where_a_slot_was_dead() {
        let (mut s, emitter) = plane();
        // Three particles moving 1 m along x a frame for five frames; slot 2 is dead at frame 2,
        // so its trail reaches back only to frame 3.
        let mut cache = FrameCache::new(24.0, 1.0, 1.0, 3);
        for f in 0..5 {
            let x = f as f32;
            let third = if f == 1 { modelcraft_sim::DEAD } else { Vec3::new(x, 0.0, 4.0) };
            cache.push(&[Vec3::new(x, 0.0, 0.0), Vec3::new(x, 2.0, 0.0), third], usize::MAX).unwrap();
        }
        let settings = ParticleSettings { size: 0.1, size_variation: 0.0, trail_frames: 3, trail_width: 1.0, ..Default::default() };
        let mut sim = SimObject::new(SimKind::Particles(settings.clone()));
        sim.cache = Some(Arc::new(cache.clone()));
        let id = s.add("Particles", ObjectKind::Sim { sim: Arc::new(sim) }, Some(emitter)).unwrap();
        s.edit(id).unwrap().transform.translation = Vec3::new(10.0, 0.0, 0.0);
        s.set_frame(5.0);
        let mut ev = Evaluator::new();
        let e = ev.evaluate(&s, id);
        assert!(e.errors.is_empty(), "{:?}", e.errors);
        // Slots 0 and 1: frames 5 back to 2, three segments of four sides; slot 2: two segments.
        assert_eq!(e.mesh.face_count(), 3 * 4 + 3 * 4 + 2 * 4);
        let world = s.world_matrix(id);
        let pts: Vec<Vec3> = e.mesh.positions().iter().map(|p| world.transform_point3(*p)).collect();
        // The first slot's tube lies around its path, x from 1 to 4, y and z within the size.
        let first: Vec<&Vec3> = pts.iter().take(16).collect();
        assert!(first.iter().all(|p| p.x > 1.0 - 1e-4 && p.x < 4.0 + 1e-4 && p.y.abs() <= 0.1 + 1e-5 && p.z.abs() <= 0.1 + 1e-5), "{first:?}");
        // Thick at the particle, a fifth of that at the tail.
        let r = |ring: usize| first[ring * 4].distance(Vec3::new(first[ring * 4].x, 0.0, 0.0));
        assert!((r(0) - 0.1).abs() < 1e-5 && (r(3) - 0.02).abs() < 1e-5, "{} {}", r(0), r(3));
        // No trails when they are off, and a pool too large for its trails is shortened, not refused.
        assert_eq!(particle_trails(&s, id, &ParticleSettings { trail_frames: 0, ..settings.clone() }, &cache).0.face_count(), 0);
        let wide = FrameCache::new(24.0, 1.0, 1.0, MAX_TRAIL_SAMPLES);
        let (m, note) = particle_trails(&s, id, &ParticleSettings { trail_frames: 10, ..settings }, &wide);
        assert_eq!(m.face_count(), 0);
        assert!(note.is_some_and(|n| n.contains("shortened")));
    }

    #[test]
    fn particle_cards_face_the_camera_and_keep_their_place_and_size() {
        // A camera up and to the side, looking at the origin.
        let eye = Vec3::new(3.0, 4.0, 5.0);
        let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
        let turn = camera_turn(view);
        let at = Vec3::new(0.5, -0.25, 1.0);
        let placed = facing(Mat4::from_scale_rotation_translation(Vec3::splat(0.2), Quat::from_rotation_y(1.0), at), turn);
        let (scale, _, place) = placed.to_scale_rotation_translation();
        assert!((place - at).length() < 1e-5 && (scale - Vec3::splat(0.2)).length() < 1e-5, "{place} {scale}");
        // The card's face (+Z) points back along the view direction, towards the eye.
        let normal = placed.transform_vector3(Vec3::Z).normalize();
        let back = (eye - Vec3::ZERO).normalize();
        assert!(normal.dot(back) > 0.9999, "{normal} {back}");
        // Only a sprite system without a source object of its own draws cards, and it evaluates
        // to instances of the four-corner card.
        let (mut s, emitter) = plane();
        let mut cache = FrameCache::new(24.0, 1.0, 1.0, 1);
        cache.push(&[Vec3::ZERO], usize::MAX).unwrap();
        let settings = ParticleSettings { sprites: true, ..Default::default() };
        let mut sim = SimObject::new(SimKind::Particles(settings));
        sim.cache = Some(Arc::new(cache.clone()));
        let cards = s.add("Cards", ObjectKind::Sim { sim: Arc::new(sim) }, Some(emitter)).unwrap();
        let mut plain = SimObject::new(SimKind::Particles(ParticleSettings::default()));
        plain.cache = Some(Arc::new(cache));
        let spheres = s.add("Spheres", ObjectKind::Sim { sim: Arc::new(plain) }, Some(emitter)).unwrap();
        assert!(s.draws_cards(cards) && !s.draws_cards(spheres) && !s.draws_cards(emitter));
        s.set_frame(1.0);
        let mut ev = Evaluator::new();
        assert_eq!(ev.evaluate(&s, cards).instances.expect("instances").source.vertex_count(), 4);
        assert!(ev.evaluate(&s, spheres).instances.expect("instances").source.vertex_count() > 4);
    }

    #[test]
    fn a_particle_system_evaluates_to_instances_at_the_current_frame() {
        let (mut s, emitter) = plane();
        let mut cache = FrameCache::new(24.0, 1.0, 1.0, 3);
        cache.push(&[Vec3::new(1.0, 0.0, 0.0), modelcraft_sim::DEAD, Vec3::new(0.0, 2.0, 0.0)], usize::MAX).unwrap();
        cache.push(&[Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 5.0), modelcraft_sim::DEAD], usize::MAX).unwrap();
        let mut sim = SimObject::new(SimKind::Particles(ParticleSettings { size: 0.1, size_variation: 0.0, ..Default::default() }));
        sim.cache = Some(Arc::new(cache));
        let id = s.add("Particles", ObjectKind::Sim { sim: Arc::new(sim) }, Some(emitter)).unwrap();
        assert!(s.is_particles(id) && !s.is_particles(emitter));
        s.edit(id).unwrap().transform.translation = Vec3::new(10.0, 0.0, 0.0);
        let mut ev = Evaluator::new();
        s.set_frame(1.0);
        let e = ev.evaluate(&s, id);
        let inst = e.instances.expect("instances");
        assert_eq!(inst.clones.instances.len(), 2, "the dead slot is not drawn");
        assert_eq!(inst.clones.instances.iter().map(|c| c.index).collect::<Vec<_>>(), vec![0, 2]);
        // World position = world(system) × matrix: the cache is in world space whatever the object does.
        let world = s.world_matrix(id);
        let p = (world * inst.clones.instances[0].matrix).transform_point3(Vec3::ZERO);
        assert!((p - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5, "{p:?}");
        assert!(((world * inst.clones.instances[0].matrix).transform_vector3(Vec3::X).length() - 0.1).abs() < 1e-5, "the size is the particle's");
        // The next frame has other particles, and the emitter mesh is not deformed by the pool.
        s.set_frame(2.0);
        let e = ev.evaluate(&s, id);
        assert_eq!(e.instances.unwrap().clones.instances.iter().map(|c| c.index).collect::<Vec<_>>(), vec![0, 1]);
        assert!(ev.evaluate(&s, emitter).errors.is_empty(), "a particle cache is not a vertex cache");
        assert_eq!(sim_key(&s, emitter), 0);
        assert_ne!(sim_key(&s, id), 0);
        // A mesh inside the system is the shape of each particle and is not drawn on its own.
        let shape = s
            .add("Pebble", ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::default_of("cube").unwrap() }, steps: vec![] }, Some(id))
            .unwrap();
        assert!(s.is_cage_input(shape));
        s.set_frame(1.0);
        let inst = ev.evaluate(&s, id).instances.unwrap();
        assert_eq!(inst.source_object, Some(shape));
        assert_eq!(inst.source.vertex_count(), 8);
        // Hidden, it draws nothing.
        s.edit(id).unwrap().visible = false;
        assert!(s.sims_of(emitter).is_empty());
    }
}
