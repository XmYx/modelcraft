//! Leaf meshes from parametric outlines, and leaf instances on young twigs.

use glam::{Mat4, Vec2, Vec3};
use std::f32::consts::TAU;

use crate::dmath::{self, clampf, norm_or};
use crate::params::{FloraParams, LeafShape};
use crate::rng::{Rng, hash_unit};
use crate::skeleton::Skeleton;
use crate::{LeafInstance, MeshData, limits};

const STREAM_LEAVES: u64 = 0x6c65_6176_6573;
/// The golden angle, radians.
pub(crate) const GOLDEN_ANGLE: f32 = 2.399_963;

/// Half-width profile `t^a (1-t)^b`, scaled so its maximum is 1.
fn profile(t: f32, a: f32, b: f32) -> f32 {
    let peak = a / (a + b);
    let max = dmath::powf(peak, a) * dmath::powf(1.0 - peak, b);
    if max <= 0.0 {
        return 0.0;
    }
    dmath::powf(t, a) * dmath::powf(1.0 - t, b) / max
}

fn half_width(shape: LeafShape, t: f32) -> f32 {
    match shape {
        LeafShape::Ovate => profile(t, 0.6, 1.0),
        LeafShape::Lanceolate => profile(t, 0.65, 1.05),
        LeafShape::Linear | LeafShape::Needles => profile(t, 0.25, 0.45),
        LeafShape::Lobed => {
            let lobes = 4.0;
            let sinus = 0.5 + 0.5 * dmath::cos(TAU * lobes * t);
            profile(t, 0.8, 0.9) * (1.0 - 0.5 * sinus)
        }
    }
}

/// Smooth vertex normals from the triangles (area weighted), unit length.
fn smooth_normals(mesh: &mut MeshData) {
    let mut acc = vec![Vec3::ZERO; mesh.positions.len()];
    for t in mesh.indices.as_chunks::<3>().0 {
        let (ia, ib, ic) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (Some(a), Some(b), Some(c)) = (mesh.positions.get(ia), mesh.positions.get(ib), mesh.positions.get(ic)) else {
            continue;
        };
        let f = (*b - *a).cross(*c - *a);
        for i in [ia, ib, ic] {
            if let Some(n) = acc.get_mut(i) {
                *n += f;
            }
        }
    }
    mesh.normals = acc.into_iter().map(|n| norm_or(n, Vec3::Z)).collect();
}

/// The leaf mesh in a unit frame: base at the origin, tip at +Y (length 1), facing +Z.
pub(crate) fn shape_mesh(shape: LeafShape, width: f32, fold_deg: f32, curl: f32) -> MeshData {
    let mut mesh = match shape {
        LeafShape::Needles => needle_spray(width),
        _ => blade(shape, width, fold_deg, curl),
    };
    smooth_normals(&mut mesh);
    mesh.wind = mesh.positions.iter().map(|p| [0.0, clampf(p.y, 0.0, 1.0), 0.0]).collect();
    mesh
}

fn blade(shape: LeafShape, width: f32, fold_deg: f32, curl: f32) -> MeshData {
    let rows: Vec<f32> = match shape {
        LeafShape::Lobed => (1..16).map(|j| j as f32 / 16.0).collect(),
        _ => (1..10).map(|j| j as f32 / 10.0).collect(),
    };
    let half = 0.5 * width.max(0.01);
    let fold = dmath::radians(fold_deg);
    let fold_k = dmath::sin(fold) / dmath::cos(fold).max(0.2);
    let curl_z = |t: f32| curl * 0.35 * t * t;
    let mut mesh = MeshData::default();
    let push = |m: &mut MeshData, x: f32, t: f32| {
        m.positions.push(Vec3::new(x, t, x.abs() * fold_k + curl_z(t)));
        m.uvs.push(Vec2::new(clampf(0.5 + x / (2.0 * half), 0.0, 1.0), t));
    };
    push(&mut mesh, 0.0, 0.0);
    for &t in &rows {
        let w = (half * half_width(shape, t)).max(0.002);
        push(&mut mesh, -w, t);
        push(&mut mesh, 0.0, t);
        push(&mut mesh, w, t);
    }
    push(&mut mesh, 0.0, 1.0);
    let row = |k: usize| (1 + 3 * k) as u32; // index of the left vertex of row k
    let n = rows.len();
    // Base fan.
    mesh.indices.extend_from_slice(&[0, row(0) + 1, row(0), 0, row(0) + 2, row(0) + 1]);
    for k in 0..n.saturating_sub(1) {
        let (l0, m0, r0) = (row(k), row(k) + 1, row(k) + 2);
        let (l1, m1, r1) = (row(k + 1), row(k + 1) + 1, row(k + 1) + 2);
        mesh.indices.extend_from_slice(&[l0, m0, l1, m0, m1, l1, m0, r0, m1, r0, r1, m1]);
    }
    let tip = (1 + 3 * n) as u32;
    let k = n.saturating_sub(1);
    mesh.indices.extend_from_slice(&[row(k), row(k) + 1, tip, row(k) + 1, row(k) + 2, tip]);
    mesh
}

/// A conifer shoot: a thin stalk along +Y with two ranks of needles angled forward.
fn needle_spray(width: f32) -> MeshData {
    let pairs = 10;
    let needle_len = clampf(width, 0.1, 1.0) * 0.6;
    let w = 0.03;
    let mut mesh = MeshData::default();
    let quad = |m: &mut MeshData, a: Vec3, b: Vec3, c: Vec3, d: Vec3, v0: f32, v1: f32| {
        let base = m.positions.len() as u32;
        m.positions.extend_from_slice(&[a, b, c, d]);
        m.uvs.extend_from_slice(&[Vec2::new(0.0, v0), Vec2::new(1.0, v0), Vec2::new(1.0, v1), Vec2::new(0.0, v1)]);
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    let sw = 0.012;
    quad(&mut mesh, Vec3::new(-sw, 0.0, 0.0), Vec3::new(sw, 0.0, 0.0), Vec3::new(sw, 1.0, 0.0), Vec3::new(-sw, 1.0, 0.0), 0.0, 1.0);
    let ang = dmath::radians(50.0);
    for i in 0..pairs {
        let t = (i as f32 + 0.5) / pairs as f32 * 0.95;
        let len = needle_len * (1.0 - 0.35 * t);
        for (k, side) in [-1.0f32, 1.0].into_iter().enumerate() {
            let lift = if (i + k).is_multiple_of(2) { 0.3 } else { -0.3 };
            let d = norm_or(Vec3::new(side * dmath::sin(ang), dmath::cos(ang), lift), Vec3::Y);
            let perp = norm_or(Vec3::new(-d.y, d.x, 0.0), Vec3::X);
            let b = Vec3::new(0.0, t, 0.0);
            let tip = b + d * len;
            // Wound so the needle faces +Z.
            quad(&mut mesh, b - perp * (w * 0.5), tip - perp * (w * 0.2), tip + perp * (w * 0.2), b + perp * (w * 0.5), t, t + len);
        }
    }
    mesh
}

/// Picks which candidate leaves to keep so the count stays under a cap and the level of detail,
/// and how much to enlarge the kept ones so the silhouette holds.
pub(crate) struct LeafSink {
    keep: f32,
    acc: f32,
    max: usize,
    pub(crate) scale: f32,
    pub(crate) out: Vec<LeafInstance>,
}

impl LeafSink {
    pub(crate) fn new(expected: usize, lod: u32, max_leaves: u32) -> LeafSink {
        let max = max_leaves.min(limits::HARD_MAX_LEAVES) as usize;
        let lod_keep = match lod {
            0 => 1.0,
            1 => 0.5,
            2 => 0.25,
            _ => 0.125,
        };
        let cap_keep = if expected > max && expected > 0 { max as f32 / expected as f32 } else { 1.0 };
        let keep = (lod_keep * cap_keep).max(1e-6);
        LeafSink { keep, acc: 1.0 - keep, max, scale: (1.0 / keep).sqrt().min(4.0), out: Vec::with_capacity(((expected as f32 * keep) as usize + 1).min(max)) }
    }

    pub(crate) fn full(&self) -> bool {
        self.out.len() >= self.max
    }

    /// Whether the next candidate is kept.
    pub(crate) fn offer(&mut self) -> bool {
        if self.full() {
            return false;
        }
        self.acc += self.keep;
        if self.acc >= 1.0 {
            self.acc -= 1.0;
            true
        } else {
            false
        }
    }

    pub(crate) fn push(&mut self, leaf: LeafInstance) {
        if !self.full() && leaf.matrix.is_finite() {
            self.out.push(leaf);
        }
    }
}

/// A leaf colour: the summer colour with variation, turned toward the autumn colour by the season.
pub(crate) fn leaf_tint(p: &FloraParams, rng: &mut Rng) -> [f32; 3] {
    let var = p.leaf_color_variation;
    let bright = 1.0 + var * rng.signed() * 0.6;
    let hue = var * rng.signed() * 0.3;
    let c = p.leaf_color;
    let summer = [c[0] * bright * (1.0 + hue), c[1] * bright, c[2] * bright * (1.0 - hue)];
    let a = clampf(p.season * rng.range(0.5, 1.5), 0.0, 1.0);
    let ab = rng.range(0.75, 1.25);
    let ac = p.autumn_color;
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = clampf(summer[i] + (ac[i] * ab - summer[i]) * a, 0.0, 1.0);
    }
    out
}

/// A leaf instance with its blade along `y` and its face toward `face` (both unit, not parallel).
pub(crate) fn instance(origin: Vec3, y: Vec3, face: Vec3, roll: f32, scale: f32, tint: [f32; 3], wind: [f32; 3]) -> LeafInstance {
    let mut z = face - y * face.dot(y);
    z = if z.length_squared() > 1e-8 { z.normalize() } else { dmath::any_perpendicular(y) };
    let x = y.cross(z);
    let (cr, sr) = (dmath::cos(roll), dmath::sin(roll));
    let x2 = x * cr + z * sr;
    let z2 = z * cr - x * sr;
    let matrix = Mat4::from_cols((x2 * scale).extend(0.0), (y * scale).extend(0.0), (z2 * scale).extend(0.0), origin.extend(1.0));
    LeafInstance { matrix, tint, wind }
}

/// Leaves on the internodes younger than `leaf_years`, placed by phyllotaxis along each
/// internode, turned to the light (up and out of the crown), drooping on their petioles, with
/// random roll, size and colour.
pub(crate) fn place_leaves(skel: &Skeleton, p: &FloraParams, seed: u64) -> Vec<LeafInstance> {
    if p.leaves_per_node == 0 || p.max_leaves == 0 {
        return Vec::new();
    }
    let years = p.leaf_years.max(1) as f32;
    let thick = p.tip_radius * 8.0;
    let candidates: Vec<usize> =
        skel.nodes.iter().enumerate().filter(|(_, g)| g.parent.is_some() && g.age < years && g.radius <= thick).map(|(i, _)| i).collect();
    let per = p.leaves_per_node as usize;
    let mut sink = LeafSink::new(candidates.len().saturating_mul(per), p.lod, p.max_leaves);
    let height = skel.height().max(0.1);
    let mut rng = Rng::new(seed, STREAM_LEAVES);
    let leaf_angle = dmath::radians(p.leaf_angle);
    'nodes: for &i in &candidates {
        let Some(node) = skel.nodes.get(i) else { continue };
        let Some(parent) = node.parent.and_then(|q| skel.nodes.get(q)) else { continue };
        let (a, b) = (parent.position, node.position);
        let axis = norm_or(b - a, Vec3::Y);
        let base_perp = dmath::any_perpendicular(axis);
        let bin = axis.cross(base_perp);
        let phase = hash_unit(seed ^ 0x7068_6173, i as u64);
        for k in 0..per {
            if sink.full() {
                break 'nodes;
            }
            if !sink.offer() {
                continue;
            }
            let t = clampf((k as f32 + 0.5 + 0.4 * rng.signed()) / per as f32, 0.05, 1.0);
            let pos = a + (b - a) * t;
            let th = i as f32 * GOLDEN_ANGLE + k as f32 * TAU / per as f32 + rng.signed() * 0.5;
            let perp = base_perp * dmath::cos(th) + bin * dmath::sin(th);
            let ang = leaf_angle * rng.range(0.8, 1.2);
            let mut y = norm_or(axis * dmath::cos(ang) + perp * dmath::sin(ang), axis);
            y = norm_or(y + Vec3::NEG_Y * (p.leaf_droop * rng.range(0.6, 1.4)), y);
            let out = norm_or(Vec3::new(pos.x, 0.0, pos.z), perp);
            let face = norm_or(Vec3::Y + out * 0.6 + rng.unit_vector() * 0.25, Vec3::Y);
            let s = p.leaf_length * sink.scale * rng.range(0.78, 1.18);
            let origin = pos + y * (s * 0.12);
            let tint = leaf_tint(p, &mut rng);
            let tw = clampf(origin.y / height, 0.0, 1.0);
            let wind = [tw * tw, 1.0, (phase + 0.1 * rng.f32()).fract()];
            let roll = rng.signed() * 0.45;
            sink.push(instance(origin, y, face, roll, s, tint, wind));
        }
    }
    sink.out
}
