//! Liquids: position-based fluids.
//!
//! The method is "Position Based Fluids" (Macklin and Müller, 2013): each particle carries a
//! density constraint `ρᵢ/ρ₀ − 1 = 0` with the SPH density estimate of "Particle-Based Fluid
//! Simulation for Interactive Applications" (Müller, Charypar, Gross, 2003; the poly6 kernel for
//! density and the spiky kernel's gradient for its derivative). Each substep predicts positions,
//! finds neighbours once, and then for a few iterations computes every particle's multiplier
//! `λᵢ = −Cᵢ / (Σₖ |∇ₖCᵢ|² + ε)` and moves it by `1/ρ₀ Σⱼ (λᵢ + λⱼ + s_corr) ∇W`, where the
//! artificial pressure `s_corr` keeps particles from clumping at a free surface. Collisions push
//! particles out of the colliders, off the ground and out of the domain box. Velocities come
//! from the corrected positions, then XSPH viscosity smooths them and vorticity confinement
//! puts back the swirl the method damps.
//!
//! Liquid comes from the parent mesh: either its inside is filled with a lattice at the start, or
//! its surface pours particles out along the normals at a rate. The per-particle maths runs in
//! parallel, but every pass reads only the last pass's results and writes its own slot, so a
//! bake repeats bit for bit. The particle count, the neighbours of a particle and the fill
//! lattice are capped before anything is allocated.

use std::sync::Arc;

use glam::Vec3;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::cloth::{ColliderMesh, ColliderProvider, closest_on_triangle};
use crate::forces::ForceSet;
use crate::hash::SpatialHash;
use crate::{DEAD, Rng, SimError, Solver, StepContext};

/// Most particles one liquid holds.
pub const MAX_LIQUID_PARTICLES: usize = 400_000;
/// Most neighbours one particle looks at.
pub const MAX_NEIGHBOURS: usize = 48;
/// Most lattice points the inside test of a fill looks at.
pub const MAX_FILL_CANDIDATES: usize = 4_000_000;
/// Fastest a particle moves, metres per second.
const MAX_SPEED: f32 = 200.0;

/// Where the liquid comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiquidSource {
    /// The inside of the parent mesh is full of liquid at the start frame.
    #[default]
    Fill,
    /// The parent mesh's surface pours liquid out along its normals at `rate`.
    Pour,
}

/// Which solver a liquid is baked with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiquidEngine {
    /// The solver in this module, on the CPU. Projects from before the GPU solver load as this.
    #[default]
    Classic,
    /// The GPU liquid solver (particles on a pressure grid: many more particles in the same
    /// time; needs a graphics adapter). It fills a mesh; the liquid lives in a box around it
    /// as far as the domain size reaches, colliders are read once at the start frame, and
    /// liquid that reaches the side of the box is gone.
    Gpu,
}

/// The settings of one liquid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiquidSettings {
    /// The solver that bakes it.
    #[serde(default)]
    pub engine: LiquidEngine,
    pub source: LiquidSource,
    /// Distance between particles at rest, metres. Smaller is finer and slower.
    pub spacing: f32,
    /// Particles poured per second (pour).
    #[serde(default)]
    pub rate: f32,
    /// Speed they leave the surface with, metres per second (pour).
    #[serde(default)]
    pub speed: f32,
    /// Smoothing of the velocities, 0 (none) to 1 (thick).
    pub viscosity: f32,
    /// Swirl put back each step, 0 (none) and up.
    pub vorticity: f32,
    /// Constraint passes per substep.
    pub iterations: u32,
    pub gravity: [f32; 3],
    /// A floor at this height.
    #[serde(default)]
    pub ground: Option<f32>,
    /// Particles further than this from where the liquid started are gone, metres.
    pub domain: f32,
    /// Collide with the other objects of the scene (the listed ones, or every visible mesh).
    pub collide: bool,
    #[serde(default)]
    pub collide_with: Vec<u64>,
    /// Most particles.
    pub capacity: u32,
    /// Show the liquid as a surface around the particles rather than as drops.
    #[serde(default)]
    pub surface: bool,
}

impl Default for LiquidSettings {
    fn default() -> Self {
        LiquidSettings {
            engine: LiquidEngine::Classic,
            source: LiquidSource::Fill,
            spacing: 0.05,
            rate: 500.0,
            speed: 1.0,
            viscosity: 0.02,
            vorticity: 0.0,
            iterations: 3,
            gravity: [0.0, -9.81, 0.0],
            ground: Some(0.0),
            domain: 20.0,
            collide: true,
            collide_with: Vec::new(),
            capacity: 50_000,
            surface: true,
        }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl LiquidSettings {
    /// Clamp every number into a range the solver is stable in.
    pub fn sanitize(&mut self) {
        let d = LiquidSettings::default();
        self.spacing = fin(self.spacing, 0.002, 10.0, d.spacing);
        self.rate = fin(self.rate, 0.0, 1e6, d.rate);
        self.speed = fin(self.speed, 0.0, 1e3, d.speed);
        self.viscosity = fin(self.viscosity, 0.0, 1.0, d.viscosity);
        self.vorticity = fin(self.vorticity, 0.0, 10.0, 0.0);
        self.iterations = self.iterations.clamp(1, 12);
        self.gravity = self.gravity.map(|g| fin(g, -1000.0, 1000.0, 0.0));
        self.ground = self.ground.map(|g| fin(g, -1e5, 1e5, 0.0));
        self.domain = fin(self.domain, 0.01, 1e5, d.domain);
        self.capacity = self.capacity.clamp(1, MAX_LIQUID_PARTICLES as u32);
        self.collide_with.sort_unstable();
        self.collide_with.dedup();
        self.collide_with.truncate(1024);
    }

    /// The smoothing radius: twice the spacing.
    pub fn radius(&self) -> f32 {
        self.spacing * 2.0
    }
}

/// The liquid to simulate.
pub struct LiquidDesc {
    pub settings: LiquidSettings,
    /// The source mesh in world space at the start frame.
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub start_frame: f64,
}

// ---------------------------------------------------------------- kernels

struct Kernels {
    h: f32,
    h2: f32,
    poly6: f32,
    spiky: f32,
}

impl Kernels {
    fn new(h: f32) -> Kernels {
        let pi = std::f32::consts::PI;
        Kernels { h, h2: h * h, poly6: 315.0 / (64.0 * pi * h.powi(9)), spiky: -45.0 / (pi * h.powi(6)) }
    }

    fn w(&self, r2: f32) -> f32 {
        if r2 >= self.h2 {
            return 0.0;
        }
        let d = self.h2 - r2;
        self.poly6 * d * d * d
    }

    /// The gradient of the spiky kernel at offset `r` (from j to i).
    fn grad(&self, r: Vec3) -> Vec3 {
        let len = r.length();
        if len >= self.h || len < 1e-9 {
            return Vec3::ZERO;
        }
        let d = self.h - len;
        r * (self.spiky * d * d / len)
    }
}

// ---------------------------------------------------------------- filling a mesh

/// Lattice points `spacing` apart inside the closed mesh, at most `cap` of them, found by counting
/// crossings of a line along X with the triangles (binned by their Y-Z extent).
pub fn fill_points(positions: &[Vec3], triangles: &[[u32; 3]], spacing: f32, cap: usize) -> Result<Vec<Vec3>, SimError> {
    if triangles.is_empty() || spacing.is_nan() || spacing <= 0.0 || positions.is_empty() {
        return Ok(Vec::new());
    }
    let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    if !lo.is_finite() || !hi.is_finite() {
        return Err(SimError::Invalid("the liquid's mesh has a point that is not a finite position".into()));
    }
    let n = ((hi - lo) / spacing).ceil().max(Vec3::ONE);
    let count = f64::from(n.x) * f64::from(n.y) * f64::from(n.z);
    if count > MAX_FILL_CANDIDATES as f64 {
        return Err(SimError::Invalid(format!(
            "filling the mesh at this spacing would test {count:.0} points; the most is {MAX_FILL_CANDIDATES}: make the spacing larger"
        )));
    }
    let (ny, nz) = (n.y as usize, n.z as usize);
    let cy = |v: f32| (((v - lo.y) / spacing).floor().max(0.0) as usize).min(ny - 1);
    let cz = |v: f32| (((v - lo.z) / spacing).floor().max(0.0) as usize).min(nz - 1);
    // Bin the triangles by the Y-Z cells they cover (bounded: the lattice is capped above).
    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); ny * nz];
    for (t, tri) in triangles.iter().enumerate() {
        let (Some(a), Some(b), Some(c)) = (positions.get(tri[0] as usize), positions.get(tri[1] as usize), positions.get(tri[2] as usize)) else { continue };
        let (tl, th) = (a.min(*b).min(*c), a.max(*b).max(*c));
        for y in cy(tl.y)..=cy(th.y) {
            for z in cz(tl.z)..=cz(th.z) {
                bins[y * nz + z].push(t as u32);
            }
        }
    }
    let mut out = Vec::new();
    let mut xs: Vec<f32> = Vec::new();
    for y in 0..ny {
        for z in 0..nz {
            // A small offset off the lattice keeps the line off shared edges and vertices.
            let (py, pz) = (lo.y + (y as f32 + 0.5) * spacing + spacing * 1.37e-3, lo.z + (z as f32 + 0.5) * spacing + spacing * 2.11e-3);
            xs.clear();
            for t in &bins[y * nz + z] {
                let tri = triangles[*t as usize];
                let (a, b, c) = (positions[tri[0] as usize], positions[tri[1] as usize], positions[tri[2] as usize]);
                let d = (b.y - a.y) * (c.z - a.z) - (c.y - a.y) * (b.z - a.z);
                if d.abs() < 1e-12 {
                    continue;
                }
                let u = ((py - a.y) * (c.z - a.z) - (c.y - a.y) * (pz - a.z)) / d;
                let v = ((b.y - a.y) * (pz - a.z) - (py - a.y) * (b.z - a.z)) / d;
                if u < 0.0 || v < 0.0 || u + v > 1.0 {
                    continue;
                }
                xs.push(a.x + (b.x - a.x) * u + (c.x - a.x) * v);
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.as_chunks::<2>().0 {
                let first = ((pair[0] - lo.x) / spacing - 0.5).ceil().max(0.0) as i64;
                for k in first.. {
                    let px = lo.x + (k as f32 + 0.5) * spacing;
                    if px > pair[1] {
                        break;
                    }
                    if out.len() >= cap {
                        return Ok(out);
                    }
                    out.push(Vec3::new(px, py, pz));
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- the solver

/// A liquid ready to bake. It writes `capacity` points every frame (slots past the live
/// particles are [`DEAD`]).
pub struct LiquidSolver {
    desc: LiquidDesc,
    kernels: Kernels,
    rest_density: f32,
    origin: Vec3,
    /// Pour: cumulative triangle areas and normals of the source.
    cumulative: Vec<f32>,
    normals: Vec<Vec3>,
    /// The fill lattice, computed once.
    fill: Arc<Vec<Vec3>>,
    x: Vec<Vec3>,
    v: Vec<Vec3>,
    p: Vec<Vec3>,
    owed: f32,
    rng: Rng,
    frame: usize,
    time: f32,
    seed: u32,
    hash: SpatialHash,
    nbr: Vec<u32>,
    nbr_count: Vec<u8>,
    /// Behind a lock so the solver can be shared with the parallel passes (which never call it).
    provider: Option<std::sync::Mutex<ColliderProvider>>,
    colliders: Vec<ColliderMesh>,
    coll_hash: SpatialHash,
    coll_tris: Vec<(u32, u32)>,
    forces: ForceSet,
}

impl LiquidSolver {
    pub fn new(mut desc: LiquidDesc, provider: Option<ColliderProvider>) -> Result<LiquidSolver, SimError> {
        desc.settings.sanitize();
        if desc.positions.iter().any(|p| !p.is_finite()) {
            return Err(SimError::Invalid("the liquid's mesh has a point that is not a finite position".into()));
        }
        if desc.triangles.iter().any(|t| t.iter().any(|i| *i as usize >= desc.positions.len())) {
            return Err(SimError::Invalid("a triangle of the liquid's mesh refers to a missing point".into()));
        }
        if desc.triangles.is_empty() {
            return Err(SimError::Invalid("a liquid needs a mesh with faces to fill or pour from".into()));
        }
        let s = &desc.settings;
        let cap = s.capacity as usize;
        let fill = if s.source == LiquidSource::Fill { fill_points(&desc.positions, &desc.triangles, s.spacing, cap)? } else { Vec::new() };
        let kernels = Kernels::new(s.radius());
        // The rest density: what a particle inside a full lattice of this spacing sees.
        let reach = (kernels.h / s.spacing).ceil() as i32;
        let mut rest = 0.0;
        for i in -reach..=reach {
            for j in -reach..=reach {
                for k in -reach..=reach {
                    rest += kernels.w(Vec3::new(i as f32, j as f32, k as f32).length_squared() * s.spacing * s.spacing);
                }
            }
        }
        let mut cumulative = Vec::with_capacity(desc.triangles.len());
        let mut normals = Vec::with_capacity(desc.triangles.len());
        let mut total = 0.0f32;
        for t in &desc.triangles {
            let (a, b, c) = (desc.positions[t[0] as usize], desc.positions[t[1] as usize], desc.positions[t[2] as usize]);
            let n = (b - a).cross(c - a);
            total += n.length() * 0.5;
            cumulative.push(total);
            normals.push(n.normalize_or_zero());
        }
        let (lo, hi) = desc.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let hash = SpatialHash::new(s.radius());
        Ok(LiquidSolver {
            kernels,
            rest_density: rest.max(1e-9),
            origin: (lo + hi) * 0.5,
            cumulative,
            normals,
            fill: Arc::new(fill),
            x: Vec::new(),
            v: Vec::new(),
            p: Vec::new(),
            owed: 0.0,
            rng: Rng::new(1),
            frame: 0,
            time: 0.0,
            seed: 0,
            hash,
            nbr: Vec::new(),
            nbr_count: Vec::new(),
            provider: provider.map(std::sync::Mutex::new),
            colliders: Vec::new(),
            coll_hash: SpatialHash::new(1.0),
            coll_tris: Vec::new(),
            forces: ForceSet::default(),
            desc,
        })
    }

    /// Let the scene's force objects act on the liquid.
    pub fn set_forces(&mut self, mut forces: ForceSet) {
        forces.tracks.truncate(crate::forces::MAX_FORCES);
        self.forces = forces;
    }

    /// How many particles are alive now.
    pub fn live(&self) -> usize {
        self.x.len()
    }

    /// How many particles a fill starts with.
    pub fn fill_count(&self) -> usize {
        self.fill.len()
    }

    /// The density at particle `i` over the rest density (for tests): about 1 inside the liquid.
    pub fn density_ratio(&self, i: usize) -> f32 {
        let Some(pi) = self.x.get(i).copied() else { return 0.0 };
        self.x.iter().map(|q| self.kernels.w((pi - *q).length_squared())).sum::<f32>() / self.rest_density
    }

    fn capacity(&self) -> usize {
        self.desc.settings.capacity as usize
    }

    fn pour(&mut self, count: usize) {
        let total = self.cumulative.last().copied().unwrap_or(0.0);
        if total <= 0.0 {
            return;
        }
        let (speed, gap) = (self.desc.settings.speed, self.desc.settings.spacing * 0.5);
        for _ in 0..count {
            if self.x.len() >= self.capacity() {
                return;
            }
            let r = self.rng.f32() * total;
            let t = self.cumulative.partition_point(|c| *c < r).min(self.cumulative.len() - 1);
            let tri = self.desc.triangles[t];
            let (mut u, mut v) = (self.rng.f32(), self.rng.f32());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let (a, b, c) = (self.desc.positions[tri[0] as usize], self.desc.positions[tri[1] as usize], self.desc.positions[tri[2] as usize]);
            let n = self.normals[t];
            let at = a + (b - a) * u + (c - a) * v + n * gap;
            self.x.push(at);
            self.p.push(at);
            self.v.push(n * speed);
        }
    }

    fn update_colliders(&mut self, frame: f64) {
        let Some(provider) = self.provider.as_mut().and_then(|p| p.get_mut().ok()) else { return };
        self.colliders = provider(frame);
        self.coll_tris.clear();
        let r = self.desc.settings.spacing;
        self.coll_hash = SpatialHash::new((r * 4.0).max(1e-3));
        for (m, mesh) in self.colliders.iter().enumerate() {
            for (t, tri) in mesh.triangles.iter().enumerate() {
                if self.coll_tris.len() >= crate::cloth::MAX_COLLIDER_TRIANGLES {
                    break;
                }
                let (Some(a), Some(b), Some(c)) =
                    (mesh.positions.get(tri[0] as usize), mesh.positions.get(tri[1] as usize), mesh.positions.get(tri[2] as usize))
                else {
                    continue;
                };
                self.coll_hash.insert_box(self.coll_tris.len() as u32, a.min(*b).min(*c) - Vec3::splat(r), a.max(*b).max(*c) + Vec3::splat(r));
                self.coll_tris.push((m as u32, t as u32));
            }
        }
        self.coll_hash.finish();
    }

    /// Push predicted position `p` (which was at `x` before the step) out of the colliders and
    /// off the ground.
    fn collide(&self, x: Vec3, mut p: Vec3) -> Vec3 {
        let s = &self.desc.settings;
        let r = s.spacing * 0.5;
        if s.collide && !self.coll_tris.is_empty() {
            let mut hits: Vec<u32> = Vec::new();
            self.coll_hash.query(p, r, |k| hits.push(k));
            hits.sort_unstable();
            hits.dedup();
            for k in hits {
                let Some((m, t)) = self.coll_tris.get(k as usize).copied() else { continue };
                let Some(mesh) = self.colliders.get(m as usize) else { continue };
                let Some(tri) = mesh.triangles.get(t as usize) else { continue };
                let (Some(a), Some(b), Some(c)) =
                    (mesh.positions.get(tri[0] as usize), mesh.positions.get(tri[1] as usize), mesh.positions.get(tri[2] as usize))
                else {
                    continue;
                };
                let n = (*b - *a).cross(*c - *a).normalize_or_zero();
                if n == Vec3::ZERO {
                    continue;
                }
                // The side the particle came from is the outside.
                let side = if (x - *a).dot(n) >= 0.0 { n } else { -n };
                let (q, _) = closest_on_triangle(p, *a, *b, *c);
                let d = (p - q).dot(side);
                if d < r && (p - q).length() < r * 2.0 {
                    p += side * (r - d);
                }
            }
        }
        if let Some(g) = s.ground
            && p.y < g + r
        {
            p.y = g + r;
        }
        p
    }

    fn find_neighbours(&mut self) {
        let n = self.x.len();
        self.hash.clear();
        for (i, q) in self.p.iter().enumerate() {
            self.hash.insert_point(i as u32, *q);
        }
        self.hash.finish();
        self.nbr.clear();
        self.nbr.resize(n * MAX_NEIGHBOURS, 0);
        self.nbr_count.clear();
        self.nbr_count.resize(n, 0);
        let (h, h2, hash, p) = (self.kernels.h, self.kernels.h2, &self.hash, &self.p);
        self.nbr.par_chunks_mut(MAX_NEIGHBOURS).zip(self.nbr_count.par_iter_mut()).enumerate().for_each(|(i, (list, count))| {
            let pi = p[i];
            let mut k = 0usize;
            hash.query(pi, h, |j| {
                if j as usize != i && k < MAX_NEIGHBOURS && (p[j as usize] - pi).length_squared() < h2 {
                    list[k] = j;
                    k += 1;
                }
            });
            *count = k as u8;
        });
    }

    fn neighbours(&self, i: usize) -> &[u32] {
        let k = self.nbr_count.get(i).copied().unwrap_or(0) as usize;
        self.nbr.get(i * MAX_NEIGHBOURS..i * MAX_NEIGHBOURS + k).unwrap_or_default()
    }

    fn solve_density(&mut self) {
        let n = self.x.len();
        let kern = &self.kernels;
        let rho0 = self.rest_density;
        // Relaxation ε (in the units of |∇C|²) keeps λ finite when a particle has few neighbours.
        let eps = 1e-6 * kern.spiky * kern.spiky / (rho0 * rho0) * kern.h.powi(4);
        // s_corr: the artificial pressure (n = 4 at a fifth of the radius). It is added to the
        // multipliers, so its strength must be small beside them: with these kernels a
        // multiplier is around 1e-3, and the paper's k = 0.1 would swamp it and blow the
        // liquid apart.
        let w_dq = kern.w((0.2 * kern.h) * (0.2 * kern.h));
        let max_step = self.desc.settings.spacing * 0.25;
        let this = &*self;
        let p = &self.p;
        let lambda: Vec<f32> = (0..n)
            .into_par_iter()
            .map(|i| {
                let pi = p[i];
                let mut rho = kern.w(0.0);
                let mut grad_i = Vec3::ZERO;
                let mut sum2 = 0.0;
                for j in this.neighbours(i) {
                    let r = pi - p[*j as usize];
                    rho += kern.w(r.length_squared());
                    let g = kern.grad(r) / rho0;
                    grad_i += g;
                    sum2 += g.length_squared();
                }
                sum2 += grad_i.length_squared();
                let c = rho / rho0 - 1.0;
                // Only compression is corrected: a free surface may spread out.
                if c <= 0.0 { 0.0 } else { -c / (sum2 + eps) }
            })
            .collect();
        let x = &self.x;
        let moved: Vec<Vec3> = (0..n)
            .into_par_iter()
            .map(|i| {
                let pi = p[i];
                let mut d = Vec3::ZERO;
                for j in this.neighbours(i) {
                    let r = pi - p[*j as usize];
                    let ratio = if w_dq > 0.0 { kern.w(r.length_squared()) / w_dq } else { 0.0 };
                    let s_corr = -1e-4 * ratio.powi(4);
                    d += kern.grad(r) * (lambda[i] + lambda[*j as usize] + s_corr);
                }
                // One pass moves a particle at most a quarter of the spacing.
                let q = pi + (d / rho0).clamp_length_max(max_step);
                this.collide(x[i], if q.is_finite() { q } else { pi })
            })
            .collect();
        self.p = moved;
    }

    fn viscosity_and_vorticity(&mut self, dt: f32) {
        let n = self.x.len();
        let (c, eps) = (self.desc.settings.viscosity, self.desc.settings.vorticity);
        if c <= 0.0 && eps <= 0.0 {
            return;
        }
        let kern = &self.kernels;
        let (x, v) = (&self.x, &self.v);
        let this = &*self;
        let omega: Vec<Vec3> = if eps > 0.0 {
            (0..n)
                .into_par_iter()
                .map(|i| this.neighbours(i).iter().fold(Vec3::ZERO, |w, j| w + (v[*j as usize] - v[i]).cross(kern.grad(x[i] - x[*j as usize]))))
                .collect()
        } else {
            Vec::new()
        };
        let out: Vec<Vec3> = (0..n)
            .into_par_iter()
            .map(|i| {
                let mut smooth = Vec3::ZERO;
                let mut eta = Vec3::ZERO;
                for j in this.neighbours(i) {
                    let j = *j as usize;
                    let r = x[i] - x[j];
                    smooth += (v[j] - v[i]) * kern.w(r.length_squared());
                    if eps > 0.0 {
                        eta += kern.grad(r) * omega[j].length();
                    }
                }
                let mut vi = v[i] + smooth * (c / this.rest_density);
                if eps > 0.0 && eta.length_squared() > 1e-12 {
                    vi += eta.normalize().cross(omega[i]) * (eps * dt);
                }
                if vi.is_finite() { vi.clamp_length_max(MAX_SPEED) } else { Vec3::ZERO }
            })
            .collect();
        self.v = out;
    }
}

impl Solver for LiquidSolver {
    fn point_count(&self) -> usize {
        self.capacity()
    }

    fn reset(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
        self.seed = (seed ^ (seed >> 32)) as u32;
        self.frame = 0;
        self.time = 0.0;
        self.owed = 0.0;
        let cap = self.capacity();
        self.x = self.fill.iter().copied().take(cap).collect();
        self.p = self.x.clone();
        self.v = vec![Vec3::ZERO; self.x.len()];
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
        if self.desc.settings.source == LiquidSource::Pour {
            self.owed += self.desc.settings.rate * dt;
            let whole = self.owed.floor();
            self.owed -= whole;
            self.pour(whole as usize);
        }
        if self.x.is_empty() {
            return;
        }
        let g = Vec3::from_array(self.desc.settings.gravity);
        let forces = self.forces.at(self.frame.saturating_sub(1), ctx.alpha());
        for i in 0..self.x.len() {
            let a = g + ForceSet::sum(&forces, self.x[i], self.v[i], self.time, self.seed);
            self.v[i] = (self.v[i] + a * dt).clamp_length_max(MAX_SPEED);
            self.p[i] = self.x[i] + self.v[i] * dt;
        }
        self.find_neighbours();
        for _ in 0..self.desc.settings.iterations {
            self.solve_density();
        }
        for i in 0..self.x.len() {
            if !self.p[i].is_finite() {
                self.p[i] = self.x[i];
            }
            self.v[i] = (self.p[i] - self.x[i]) / dt.max(1e-9);
            self.x[i] = self.p[i];
        }
        self.viscosity_and_vorticity(dt);
        // Particles that left the domain are gone; the rest keep their order.
        let (origin, domain) = (self.origin, self.desc.settings.domain);
        let keep: Vec<bool> = self.x.iter().map(|q| (*q - origin).abs().max_element() <= domain).collect();
        if keep.iter().any(|k| !k) {
            let mut k = keep.iter();
            self.x.retain(|_| k.next().copied().unwrap_or(false));
            let mut k = keep.iter();
            self.v.retain(|_| k.next().copied().unwrap_or(false));
            self.p.clone_from(&self.x);
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        out.clear();
        out.extend_from_slice(&self.x);
        out.resize(self.capacity(), DEAD);
    }

    fn allows_dead(&self) -> bool {
        true
    }
}
