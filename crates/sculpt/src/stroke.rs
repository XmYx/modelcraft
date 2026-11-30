//! From pointer samples to dabs. A [`DabMaker`] takes the points the pointer hits on the
//! surface and places dabs according to the brush's [`StrokeMode`]: evenly spaced, one per
//! sample, scattered, trailing behind the pointer, or one dab dragged out from where the stroke
//! began. It holds no mesh, so it is tested on its own and the app only feeds it.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::brush::{BrushSettings, Dab};

/// How a stroke turns pointer movement into dabs.
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum StrokeMode {
    /// Dabs at even steps along the path.
    #[default]
    Spaced,
    /// Separate dabs, a brush width apart.
    Dots,
    /// Dabs scattered around the path, each with a random size.
    Spray {
        /// How far from the path, in brush radii.
        scatter: f32,
    },
    /// The brush trails the pointer on a leash, smoothing out a shaky hand.
    Trail {
        /// Leash length in brush radii.
        leash: f32,
    },
    /// One dab at the starting point; dragging away sets its size.
    Drag,
    /// Draw a line first: nothing happens until the pointer is let go, then dabs go at even
    /// steps along the smoothed line ([`DabMaker::finish`]).
    Curve,
}

/// Most points a curve stroke keeps (the rest of a very long drag is ignored).
pub const MAX_CURVE_POINTS: usize = 4096;
/// Most dabs a curve stroke lays down.
pub const MAX_CURVE_DABS: usize = 20_000;
/// Line pieces a curve is cut into between two of its points while measuring it.
const CURVE_SUBSTEPS: usize = 8;

/// Most dabs one pointer sample may produce.
const MAX_STEPS: usize = 64;

/// What one pointer sample produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DabOut {
    /// Take back everything this stroke has done so far before applying `dabs`.
    pub rewind: bool,
    pub dabs: Vec<Dab>,
}

/// Places dabs for one stroke. See the module documentation.
#[derive(Clone, Debug)]
pub struct DabMaker {
    mode: StrokeMode,
    radius: f32,
    spacing: f32,
    /// Where the last dab went (or the stroke began).
    last: Option<Vec3>,
    /// Trail mode: where the brush is.
    brush_at: Option<Vec3>,
    rng: u32,
    /// Curve mode: the points drawn so far, with the view direction and pressure at each.
    curve: Vec<(Vec3, Vec3, f32)>,
}

impl DabMaker {
    pub fn new(brush: &BrushSettings) -> DabMaker {
        let radius = if brush.radius.is_finite() { brush.radius.clamp(1e-6, 1e6) } else { 1.0 };
        let spacing = if brush.spacing.is_finite() { brush.spacing.clamp(0.02, 4.0) } else { 0.2 };
        DabMaker { mode: brush.stroke, radius, spacing: spacing * radius, last: None, brush_at: None, rng: 0x9E37_79B9, curve: Vec::new() }
    }

    /// Curve mode: the line drawn so far (to show it while drawing).
    pub fn curve_points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.curve.iter().map(|c| c.0)
    }

    /// End the stroke. In curve mode this is when the dabs are made: the drawn points are
    /// joined by a Catmull–Rom spline (through every point, so the line goes where it was
    /// drawn, smoothed between), and dabs go at even arc-length steps of the spacing along it,
    /// with the view direction and pressure blended from the nearest drawn points. Other modes
    /// have nothing left to add.
    pub fn finish(&mut self) -> DabOut {
        let mut out = DabOut::default();
        if self.mode != StrokeMode::Curve || self.curve.is_empty() {
            return out;
        }
        let pts = std::mem::take(&mut self.curve);
        let dab = |c: Vec3, view_dir: Vec3, pressure: f32, from: Vec3| Dab { center: c, view_dir, pressure, grab_delta: c - from, scale: 1.0 };
        if pts.len() == 1 {
            if let Some((p, v, w)) = pts.first() {
                out.dabs.push(dab(*p, *v, *w, *p));
            }
            return out;
        }
        let at = |i: isize| -> (Vec3, Vec3, f32) {
            let k = i.clamp(0, pts.len() as isize - 1) as usize;
            pts.get(k).copied().unwrap_or((Vec3::ZERO, Vec3::Z, 1.0))
        };
        // Catmull–Rom between points i and i + 1 (uniform; the ends repeat their point).
        let spline = |i: isize, t: f32| -> Vec3 {
            let (p0, p1, p2, p3) = (at(i - 1).0, at(i).0, at(i + 1).0, at(i + 2).0);
            let (t2, t3) = (t * t, t * t * t);
            0.5 * (2.0 * p1 + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3)
        };
        let mut prev = at(0).0;
        out.dabs.push(dab(prev, at(0).1, at(0).2, prev));
        let mut travelled = 0.0f32;
        'walk: for i in 0..pts.len() as isize - 1 {
            for s in 1..=CURVE_SUBSTEPS {
                let t = s as f32 / CURVE_SUBSTEPS as f32;
                let q = spline(i, t);
                let mut seg = q.distance(prev);
                let mut from = prev;
                // Place every dab that falls inside this little piece.
                while travelled + seg >= self.spacing && seg > 0.0 {
                    let need = self.spacing - travelled;
                    let c = from.lerp(q, (need / seg).clamp(0.0, 1.0));
                    let (a, b) = (at(i), at(i + 1));
                    let view = a.1.lerp(b.1, t).normalize_or(a.1);
                    let pressure = a.2 + (b.2 - a.2) * t;
                    out.dabs.push(dab(c, view, pressure, from));
                    if out.dabs.len() >= MAX_CURVE_DABS {
                        break 'walk;
                    }
                    seg -= need;
                    from = c;
                    travelled = 0.0;
                }
                travelled += seg;
                prev = q;
            }
        }
        out
    }

    fn random(&mut self) -> f32 {
        // xorshift32: the same sequence every stroke, so a spray looks the same on any machine.
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / 16_777_216.0
    }

    /// Feed one pointer sample: the surface point, the view direction and the pen pressure.
    pub fn push(&mut self, point: Vec3, view_dir: Vec3, pressure: f32) -> DabOut {
        let mut out = DabOut::default();
        if !(point.is_finite() && view_dir.is_finite()) {
            return out;
        }
        let pressure = if pressure.is_finite() { pressure.clamp(0.0, 1.0) } else { 1.0 };
        let dab = |center: Vec3, from: Vec3, pressure: f32, scale: f32| Dab { center, view_dir, pressure, grab_delta: center - from, scale };
        if self.mode == StrokeMode::Curve {
            // Only draw the line; points closer than a tenth of the spacing add nothing.
            let far = self.curve.last().is_none_or(|(p, _, _)| p.distance(point) >= self.spacing * 0.1);
            if far && self.curve.len() < MAX_CURVE_POINTS {
                self.curve.push((point, view_dir, pressure));
            }
            self.last = Some(point);
            return out;
        }
        let Some(last) = self.last else {
            // The first sample always dabs.
            self.last = Some(point);
            self.brush_at = Some(point);
            let scale = if self.mode == StrokeMode::Drag { 0.05 } else { 1.0 };
            out.dabs.push(dab(point, point, pressure, scale));
            return out;
        };
        match self.mode {
            StrokeMode::Drag => {
                out.rewind = true;
                let scale = (point.distance(last) / self.radius).clamp(0.05, 20.0);
                out.dabs.push(dab(last, last, pressure, scale));
            }
            StrokeMode::Curve => {}
            StrokeMode::Dots => {
                if point.distance(last) >= self.radius.max(self.spacing) {
                    out.dabs.push(dab(point, last, pressure, 1.0));
                    self.last = Some(point);
                }
            }
            StrokeMode::Spaced | StrokeMode::Spray { .. } | StrokeMode::Trail { .. } => {
                let target = match self.mode {
                    StrokeMode::Trail { leash } => {
                        let leash = if leash.is_finite() { leash.clamp(0.0, 10.0) } else { 1.0 } * self.radius;
                        let at = self.brush_at.unwrap_or(last);
                        let d = point.distance(at);
                        let now = if d > leash && d > 0.0 { at.lerp(point, 1.0 - leash / d) } else { at };
                        self.brush_at = Some(now);
                        now
                    }
                    _ => point,
                };
                let dist = target.distance(last);
                if dist < self.spacing {
                    return out;
                }
                let steps = ((dist / self.spacing) as usize).clamp(1, MAX_STEPS);
                let mut from = last;
                for k in 1..=steps {
                    let on_path = last.lerp(target, k as f32 / steps as f32);
                    if let StrokeMode::Spray { scatter } = self.mode {
                        let scatter = if scatter.is_finite() { scatter.clamp(0.0, 5.0) } else { 1.0 } * self.radius;
                        let n = view_dir.normalize_or(Vec3::Z);
                        let u = n.any_orthonormal_vector();
                        let v = n.cross(u);
                        let (a, r) = (self.random() * std::f32::consts::TAU, self.random().sqrt() * scatter);
                        let c = on_path + (u * a.cos() + v * a.sin()) * r;
                        let size = 0.4 + 0.6 * self.random();
                        out.dabs.push(dab(c, c, pressure, size));
                    } else {
                        out.dabs.push(dab(on_path, from, pressure, 1.0));
                    }
                    from = on_path;
                }
                self.last = Some(target);
            }
        }
        out
    }
}
