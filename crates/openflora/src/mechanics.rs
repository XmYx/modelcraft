//! Branch sag: branches bend under their own weight and the weight of their leaves.
//!
//! Each internode is an elastic beam (Euler–Bernoulli): the gravity moment `M` of everything it
//! carries bends it with curvature `κ = M / (E I)`, `I = π r⁴ / 4`, so it turns by `κ L` over its
//! length `L`. Moments are taken from the unbent tree once, after growth; the turns accumulate
//! from the base of each branch outward. The trunk (order 0) never bends, each internode turns at
//! most `MAX_TURN`, and the total turn along any branch path is capped at `MAX_TOTAL_TURN`, so the
//! tip of a long horizontal limb drops by at most about 15% of its length; thick limbs, stiff as
//! r⁴, bend far less. The `sag` parameter scales the elastic result to stand in for the slow
//! creep of wood that carries a load for years.

use glam::{DMat3, DVec3};
use std::f64::consts::PI;

use crate::dmath;
use crate::params::FloraParams;
use crate::skeleton::Skeleton;

/// Green wood density, kg/m³.
const WOOD_DENSITY: f64 = 800.0;
/// Leaves and fruit carried by a metre of leafy twig, kg.
const LEAF_LOAD: f64 = 0.06;
const GRAVITY: f64 = 9.81;
/// Elastic modulus of green wood, Pa.
const YOUNG_MODULUS: f64 = 7.0e9;
/// Most an internode turns, radians.
const MAX_TURN: f64 = 0.1;
/// Most a branch turns in total from its base to its tip, radians.
const MAX_TOTAL_TURN: f64 = 0.3;

fn rotation(axis: DVec3, angle: f64) -> DMat3 {
    let (s, c) = (dmath::sin64(angle), dmath::cos64(angle));
    let t = 1.0 - c;
    let (x, y, z) = (axis.x, axis.y, axis.z);
    DMat3::from_cols(
        DVec3::new(c + t * x * x, t * x * y + s * z, t * x * z - s * y),
        DVec3::new(t * x * y - s * z, c + t * y * y, t * y * z + s * x),
        DVec3::new(t * x * z + s * y, t * y * z - s * x, c + t * z * z),
    )
}

/// Bend the skeleton's branches under their weight.
pub(crate) fn sag(skel: &mut Skeleton, p: &FloraParams) {
    let n = skel.nodes.len();
    if n < 2 || p.sag <= 0.0 {
        return;
    }
    let leaf_years = p.leaf_years as f32;
    let pos: Vec<DVec3> = skel.nodes.iter().map(|g| g.position.as_dvec3()).collect();
    let parent_of = |i: usize| skel.nodes.get(i).and_then(|g| g.parent).filter(|&q| q < i);
    // Mass of each internode and its first moment (mass × centre).
    let mut mass = vec![0.0f64; n];
    let mut first = vec![DVec3::ZERO; n];
    for i in 1..n {
        let Some(pi) = parent_of(i) else { continue };
        let (a, b) = (pos[pi], pos[i]);
        let len = (b - a).length();
        let r = f64::from(skel.nodes[i].radius);
        let mut m = WOOD_DENSITY * PI * r * r * len;
        if skel.nodes[i].age < leaf_years {
            m += LEAF_LOAD * len;
        }
        mass[i] = m;
        first[i] = (a + b) * (0.5 * m);
    }
    // Totals over each subtree.
    for i in (1..n).rev() {
        if let Some(pi) = parent_of(i) {
            let (mi, fi) = (mass[i], first[i]);
            mass[pi] += mi;
            first[pi] += fi;
        }
    }
    let k = f64::from(p.sag) * GRAVITY / YOUNG_MODULUS;
    let mut rot = vec![DMat3::IDENTITY; n];
    let mut turned = vec![0.0f64; n];
    let mut out = pos.clone();
    for i in 1..n {
        let Some(pi) = parent_of(i) else { continue };
        let a = pos[pi];
        let seg = pos[i] - a;
        let len = seg.length();
        let rp = rot[pi];
        let mut ri = rp;
        let mut total = turned[pi];
        if len > 1e-9 && skel.nodes[i].order > 0 {
            // The lever of the carried mass about this joint, in the bent frame.
            let lever = rp * (first[i] - a * mass[i]);
            let lever_h = DVec3::new(lever.x, 0.0, lever.z);
            let arm = lever_h.length();
            let d = rp * (seg / len);
            let to_down = dmath::acos64(-d.y);
            let r = f64::from(skel.nodes[i].radius).max(1e-4);
            let inertia = PI * r * r * r * r / 4.0;
            let turn = (k * arm / inertia * len).min(MAX_TURN).min(0.8 * to_down).min(MAX_TOTAL_TURN - total);
            if arm > 1e-12 && turn.is_finite() && turn > 1e-9 {
                let axis = (lever_h / arm).cross(DVec3::NEG_Y);
                ri = rotation(axis, turn) * rp;
                total += turn;
            }
        }
        rot[i] = ri;
        turned[i] = total;
        out[i] = out[pi] + ri * seg;
    }
    for (node, q) in skel.nodes.iter_mut().zip(out) {
        let v = q.as_vec3();
        if v.is_finite() {
            node.position = v;
        }
    }
}
