//! Where smoke, heat, fuel and a push enter the gas: emitters, turned into per-cell rates.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{Domain, MAX_EMITTERS};

/// The region an emitter fills.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Shape {
    Sphere {
        centre: Vec3,
        radius: f32,
    },
    Box {
        lo: Vec3,
        hi: Vec3,
    },
    /// The cells within `radius` of any of these points (the vertices of a mesh, say).
    Points {
        points: Vec<Vec3>,
        radius: f32,
    },
    /// How much of each interior cell the emitter covers, 0 to 1, x fastest. A mask of the
    /// wrong length emits nothing.
    Mask {
        coverage: Vec<f32>,
    },
}

/// One source of gas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Emitter {
    pub shape: Shape,
    /// Smoke added per second.
    pub smoke: f32,
    /// Fuel added per second (for a reaction stage; fuel is capped at one per cell).
    pub fuel: f32,
    /// The temperature the emitter holds its gas at, kelvin (0: it adds no heat).
    pub temperature: f32,
    /// The velocity it gives the gas, m/s, and how fast the gas takes it (1/s; 0 for no push).
    pub velocity: Vec3,
    pub push: f32,
    /// Gas made per second per volume: the source swells and pushes the air away (0 for none).
    /// A reaction stage makes gas of its own and replaces this.
    pub expansion: f32,
    /// How much the rates flicker in space and time, 0 (steady) to 1.
    pub flicker: f32,
}

impl Default for Emitter {
    fn default() -> Self {
        Emitter {
            shape: Shape::Sphere { centre: Vec3::ZERO, radius: 0.25 },
            smoke: 4.0,
            fuel: 0.0,
            temperature: 420.0,
            velocity: Vec3::ZERO,
            push: 0.0,
            expansion: 0.0,
            flicker: 0.35,
        }
    }
}

/// Most points of a [`Shape::Points`] that are looked at.
pub const MAX_SOURCE_POINTS: usize = 200_000;

/// The per-cell rates of a set of emitters, over the whole grid (ghost border included, where
/// they are zero), ready for the GPU.
#[derive(Clone, Debug, PartialEq)]
pub struct Sources {
    /// Per cell: smoke per second, fuel per second, held temperature (K), flicker.
    pub rates: Vec<[f32; 4]>,
    /// Per cell: velocity (m/s) and how fast the gas takes it (1/s).
    pub velocity: Vec<[f32; 4]>,
    /// Per cell: gas made per second per volume.
    pub made: Vec<f32>,
    /// Whether any emitter pushes the gas.
    pub pushes: bool,
}

fn finite(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { 0.0 }
}

/// How much of the cell centred at `p` (side `h`) a shape covers, 0 to 1: one inside, falling
/// to zero across one cell at the surface.
fn coverage(shape: &Shape, p: Vec3, h: f32) -> f32 {
    let distance = match shape {
        Shape::Sphere { centre, radius } => (p - *centre).length() - radius.max(0.0),
        Shape::Box { lo, hi } => {
            let (lo, hi) = (lo.min(*hi), lo.max(*hi));
            let q = (p - (lo + hi) * 0.5).abs() - (hi - lo) * 0.5;
            q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
        }
        Shape::Points { .. } | Shape::Mask { .. } => return 0.0,
    };
    if distance.is_finite() { (0.5 - distance / h).clamp(0.0, 1.0) } else { 0.0 }
}

/// Turn emitters into per-cell rates on the grid of `domain`. Emitters past [`MAX_EMITTERS`]
/// are left out; where emitters overlap their rates add and the hottest temperature wins.
pub fn rasterize(domain: &Domain, emitters: &[Emitter]) -> Sources {
    let dims = domain.dims;
    let n = dims.cells();
    let mut out = Sources { rates: vec![[0.0; 4]; n], velocity: vec![[0.0; 4]; n], made: vec![0.0; n], pushes: false };
    let [ix, iy, iz] = domain.interior();
    let h = domain.cell;
    for emitter in emitters.iter().take(MAX_EMITTERS) {
        let smoke = finite(emitter.smoke, 0.0, 1e4);
        let fuel = finite(emitter.fuel, 0.0, 1e4);
        let temperature = finite(emitter.temperature, 0.0, 1e4);
        let flicker = finite(emitter.flicker, 0.0, 1.0);
        let push = finite(emitter.push, 0.0, 1e3);
        let expansion = finite(emitter.expansion, 0.0, 1e3);
        let velocity = if emitter.velocity.is_finite() { emitter.velocity.clamp(Vec3::splat(-500.0), Vec3::splat(500.0)) } else { Vec3::ZERO };
        let mut add = |i: u32, j: u32, k: u32, cover: f32| {
            if cover <= 0.0 {
                return;
            }
            let at = dims.index(i + 1, j + 1, k + 1);
            if let Some(r) = out.rates.get_mut(at) {
                r[0] += smoke * cover;
                r[1] += fuel * cover;
                // A cell holds the emitter's temperature when the emitter covers most of it.
                if cover >= 0.5 {
                    r[2] = r[2].max(temperature);
                }
                r[3] = r[3].max(flicker);
            }
            if let Some(m) = out.made.get_mut(at) {
                *m += expansion * cover;
            }
            if push > 0.0
                && let Some(v) = out.velocity.get_mut(at)
            {
                // Blend pushes by their strength.
                let (old, new) = (v[3], push * cover);
                let total = old + new;
                if total > 0.0 {
                    for (slot, value) in v.iter_mut().take(3).zip(velocity.to_array()) {
                        *slot = (*slot * old + value * new) / total;
                    }
                    v[3] = total;
                    out.pushes = true;
                }
            }
        };
        match &emitter.shape {
            Shape::Mask { coverage } => {
                if coverage.len() != ix as usize * iy as usize * iz as usize {
                    continue;
                }
                let mut values = coverage.iter();
                for k in 0..iz {
                    for j in 0..iy {
                        for i in 0..ix {
                            let c = values.next().copied().unwrap_or(0.0);
                            add(i, j, k, finite(c, 0.0, 1.0));
                        }
                    }
                }
            }
            Shape::Points { points, radius } => {
                // Mark the cells near each point, then emit from the marked cells.
                let reach = (finite(*radius, 0.0, 1e3) / h).ceil().clamp(0.0, 8.0) as i64;
                let mut marked = vec![false; ix as usize * iy as usize * iz as usize];
                for p in points.iter().take(MAX_SOURCE_POINTS) {
                    let g = (*p - domain.origin) / h;
                    if !g.is_finite() {
                        continue;
                    }
                    let (ci, cj, ck) = (g.x.floor() as i64, g.y.floor() as i64, g.z.floor() as i64);
                    for k in (ck - reach).max(0)..=(ck + reach).min(i64::from(iz) - 1) {
                        for j in (cj - reach).max(0)..=(cj + reach).min(i64::from(iy) - 1) {
                            for i in (ci - reach).max(0)..=(ci + reach).min(i64::from(ix) - 1) {
                                let centre = Vec3::new(i as f32 + 0.5, j as f32 + 0.5, k as f32 + 0.5);
                                if (centre - g).length() * h <= radius.max(0.0) + h * 0.5
                                    && let Some(m) = marked.get_mut((k as usize * iy as usize + j as usize) * ix as usize + i as usize)
                                {
                                    *m = true;
                                }
                            }
                        }
                    }
                }
                let mut marks = marked.iter();
                for k in 0..iz {
                    for j in 0..iy {
                        for i in 0..ix {
                            if marks.next().copied().unwrap_or(false) {
                                add(i, j, k, 1.0);
                            }
                        }
                    }
                }
            }
            shape => {
                for k in 0..iz {
                    for j in 0..iy {
                        for i in 0..ix {
                            add(i, j, k, coverage(shape, domain.centre(i, j, k), h));
                        }
                    }
                }
            }
        }
    }
    out
}
