//! Wood mesh: generalised cylinders along the skeleton's axes.
//!
//! The skeleton is split into axes (a node and its chain of continuing children); a lateral axis
//! starts at its parent node, inside the parent's tube, so junctions show no gap. Rings follow
//! rotation-minimising frames computed with the double-reflection method of Wang, Jüttler, Zheng
//! and Liu, "Computation of rotation minimizing frames" (ACM TOG 2008). Each axis's ring has
//! 3 to 24 sides by its base radius, `quality` and the level of detail; tips are closed with a
//! cone; texture `v` runs along the axis in units of the local circumference, so the bark's
//! texels stay square. Axes that start at the root get the flared, lobed trunk base and reach
//! below the ground.

use glam::{Vec2, Vec3};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::f32::consts::TAU;

use crate::MeshData;
use crate::dmath::{self, clampf, norm_or};
use crate::limits;
use crate::noise;
use crate::params::FloraParams;
use crate::rng::hash_unit;
use crate::skeleton::Skeleton;

/// Settings of the wood mesh.
pub(crate) struct WoodOptions {
    pub(crate) quality: f32,
    pub(crate) lod: u32,
    pub(crate) bark: f32,
    pub(crate) flare: f32,
    pub(crate) flare_height: f32,
    pub(crate) tip_radius: f32,
    pub(crate) height: f32,
    pub(crate) seed: u64,
}

impl WoodOptions {
    pub(crate) fn from_params(p: &FloraParams, height: f32, seed: u64) -> WoodOptions {
        WoodOptions {
            quality: p.quality,
            lod: p.lod,
            bark: p.bark_displacement,
            flare: p.flare,
            flare_height: p.flare_height,
            tip_radius: p.tip_radius,
            height: height.max(0.05),
            seed,
        }
    }
}

struct Chain {
    nodes: Vec<usize>,
    /// The first node is the parent junction on another axis.
    junction: bool,
    order: u32,
    base_radius: f32,
    from_root: bool,
}

/// Split the skeleton into axes, breadth first from the root.
fn extract_chains(skel: &Skeleton) -> Vec<Chain> {
    let children = skel.children();
    let mut out = Vec::new();
    if skel.nodes.is_empty() {
        return out;
    }
    let mut starts: VecDeque<(Option<usize>, usize)> = VecDeque::new();
    starts.push_back((None, 0));
    while let Some((junction, first)) = starts.pop_front() {
        let mut nodes = Vec::new();
        if let Some(j) = junction {
            nodes.push(j);
        }
        let mut cur = first;
        for _ in 0..skel.nodes.len() {
            nodes.push(cur);
            let mut next = None;
            for &c in children.get(cur).map(Vec::as_slice).unwrap_or(&[]) {
                if skel.nodes.get(c).is_some_and(|g| g.continues_axis) {
                    next = Some(c);
                } else {
                    starts.push_back((Some(cur), c));
                }
            }
            match next {
                Some(c) => cur = c,
                None => break,
            }
        }
        let head = skel.nodes.get(first);
        out.push(Chain {
            junction: junction.is_some(),
            order: head.map_or(0, |g| g.order),
            base_radius: head.map_or(0.0, |g| g.radius),
            from_root: junction == Some(0) || (junction.is_none() && first == 0),
            nodes,
        });
    }
    out
}

/// Build the wood mesh of a skeleton.
pub(crate) fn build_wood(skel: &Skeleton, o: &WoodOptions) -> MeshData {
    let chains = extract_chains(skel);
    let drop_below = o.tip_radius
        * match o.lod {
            0 => 0.0,
            1 => 1.5,
            2 => 2.5,
            _ => 4.0,
        };
    let qm = (0.55 + 0.8 * o.quality)
        * match o.lod {
            0 => 1.0,
            1 => 0.75,
            2 => 0.55,
            _ => 0.4,
        };
    let mut order: Vec<usize> = (0..chains.len()).filter(|&c| chains[c].nodes.len() >= 2 && chains[c].base_radius >= drop_below).collect();
    order.sort_by(|&a, &b| chains[b].base_radius.total_cmp(&chains[a].base_radius).then(a.cmp(&b)));
    let mut budget = 0usize;
    let mut selected = Vec::with_capacity(order.len());
    for c in order {
        let est = (chains[c].nodes.len() + 9) * (segments(chains[c].base_radius, qm) + 1) + 1;
        if budget + est > limits::MAX_WOOD_VERTICES {
            continue;
        }
        budget += est;
        selected.push(c);
    }
    let root_radius = skel.nodes.first().map_or(0.1, |g| g.radius).max(1e-3);
    let parts: Vec<MeshData> = selected.par_iter().map(|&c| build_chain(skel, &chains[c], o, qm, root_radius)).collect();
    let mut mesh = MeshData::default();
    for part in &parts {
        mesh.append(part);
    }
    mesh
}

fn segments(radius: f32, qm: f32) -> usize {
    let s = ((3.0 + 70.0 * radius) * qm).round();
    if s.is_finite() { (s as usize).clamp(3, 24) } else { 3 }
}

/// One step of the double-reflection rotation-minimising frame.
fn rmf_step(n_prev: Vec3, p_prev: Vec3, t_prev: Vec3, p: Vec3, t: Vec3) -> Vec3 {
    let v1 = p - p_prev;
    let c1 = v1.dot(v1);
    if c1 < 1e-12 {
        return dmath::transport(n_prev, t);
    }
    let n_l = n_prev - v1 * (2.0 / c1 * v1.dot(n_prev));
    let t_l = t_prev - v1 * (2.0 / c1 * v1.dot(t_prev));
    let v2 = t - t_l;
    let c2 = v2.dot(v2);
    let n = if c2 < 1e-12 { n_l } else { n_l - v2 * (2.0 / c2 * v2.dot(n_l)) };
    dmath::transport(n, t)
}

fn build_chain(skel: &Skeleton, ch: &Chain, o: &WoodOptions, qm: f32, root_radius: f32) -> MeshData {
    let mut pts: Vec<(Vec3, f32)> = Vec::with_capacity(ch.nodes.len() + 8);
    for (k, &ni) in ch.nodes.iter().enumerate() {
        let Some(node) = skel.nodes.get(ni) else { continue };
        let r = if k == 0 && ch.junction { ch.nodes.get(1).and_then(|&c| skel.nodes.get(c)).map_or(node.radius, |c| c.radius) } else { node.radius };
        pts.push((node.position, r));
    }
    if o.lod >= 2 && pts.len() > 3 {
        let last = pts.len() - 1;
        pts = pts.into_iter().enumerate().filter(|(k, _)| *k == 0 || *k == last || k.is_multiple_of(2)).map(|(_, q)| q).collect();
    }
    if ch.from_root && pts.len() >= 2 {
        let (p0, r0) = pts[0];
        let (p1, r1) = pts[1];
        let seg = p1 - p0;
        let seg_len = seg.length();
        let mut ext = Vec::with_capacity(pts.len() + 7);
        ext.push((p0 - Vec3::Y * (r0 * 0.8).max(0.03), r0));
        ext.push((p0, r0));
        if o.flare > 0.0 && seg_len > 1e-4 {
            for f in [0.15f32, 0.4, 0.8, 1.4, 2.2] {
                let t = f * o.flare_height * r0 / seg_len;
                if t < 0.8 {
                    ext.push((p0 + seg * t, r0 + (r1 - r0) * t));
                }
            }
        }
        ext.extend(pts.iter().skip(1).copied());
        pts = ext;
    }
    // Drop points that nearly coincide with the previous one.
    let mut clean: Vec<(Vec3, f32)> = Vec::with_capacity(pts.len());
    for q in pts {
        if !q.0.is_finite() || !q.1.is_finite() {
            continue;
        }
        if clean.last().is_none_or(|l: &(Vec3, f32)| (q.0 - l.0).length() > 1e-4) {
            clean.push(q);
        }
    }
    let pts = clean;
    let m = pts.len();
    if m < 2 {
        return MeshData::default();
    }
    let s = segments(ch.base_radius, qm);
    let ring = s + 1;

    let mut tan = Vec::with_capacity(m);
    for k in 0..m {
        let prev = if k > 0 { pts[k - 1].0 } else { pts[k].0 };
        let next = if k + 1 < m { pts[k + 1].0 } else { pts[k].0 };
        let a = norm_or(pts[k].0 - prev, Vec3::ZERO);
        let b = norm_or(next - pts[k].0, Vec3::ZERO);
        tan.push(norm_or(a + b, norm_or(next - prev, Vec3::Y)));
    }
    let mut nrm = Vec::with_capacity(m);
    nrm.push(dmath::any_perpendicular(tan[0]));
    for k in 1..m {
        let n = rmf_step(nrm[k - 1], pts[k - 1].0, tan[k - 1], pts[k].0, tan[k]);
        nrm.push(n);
    }
    let (cos_t, sin_t): (Vec<f32>, Vec<f32>) = (0..=s)
        .map(|j| {
            let th = TAU * j as f32 / s as f32;
            (dmath::cos(th), dmath::sin(th))
        })
        .unzip();

    let total_len: f32 = pts.windows(2).map(|w| (w[1].0 - w[0].0).length()).sum::<f32>().max(1e-6);
    let first_node = ch.nodes.get(usize::from(ch.junction)).copied().unwrap_or(0);
    let phase = hash_unit(o.seed ^ 0x7068_6173, first_node as u64);
    let sway_scale = if ch.order == 0 { 0.0 } else { (0.3 + 0.25 * ch.order as f32).min(1.0) };
    let lobe_phase = phase * TAU;
    let bark_seed = o.seed ^ 0x6261_726b;

    let mut mesh = MeshData::default();
    mesh.positions.reserve(m * ring + 1);
    let (mut arc, mut v) = (0.0f32, 0.0f32);
    let mut last_wind = [0.0f32; 3];
    for k in 0..m {
        let (p, r) = pts[k];
        if k > 0 {
            let d = (p - pts[k - 1].0).length();
            arc += d;
            let ravg = 0.5 * (r + pts[k - 1].1);
            v += d / (TAU * ravg.max(1e-4));
        }
        let t = tan[k];
        let n = nrm[k];
        let b = t.cross(n);
        let r = r.max(1e-4);
        let flare = if ch.from_root && o.flare > 0.0 {
            let h = p.y.max(0.0);
            Some(dmath::exp(-h / (o.flare_height * root_radius).max(1e-3)))
        } else {
            None
        };
        let tw = clampf(p.y / o.height, 0.0, 1.0);
        let sway = sway_scale * dmath::powf(clampf(arc / total_len, 0.0, 1.0), 1.3);
        last_wind = [tw * tw, clampf(sway, 0.0, 1.0), phase];
        for j in 0..=s {
            let (c, sn) = (cos_t[j], sin_t[j]);
            let dir = n * c + b * sn;
            let u = j as f32 / s as f32;
            let mut rr = r;
            if let Some(e) = flare {
                rr *= 1.0 + o.flare * e * (1.0 + 0.35 * dmath::cos(5.0 * TAU * u + lobe_phase));
            }
            if o.bark > 0.0 && r > 0.02 {
                let ridge = noise::ridged_wrap(u * 7.0, v * 1.75, 7, bark_seed);
                rr *= 1.0 + o.bark * (ridge - 0.5);
            }
            mesh.positions.push(p + dir * rr);
            mesh.normals.push(norm_or(dir, t));
            mesh.uvs.push(Vec2::new(u, v));
            mesh.wind.push(last_wind);
        }
    }
    for k in 0..m - 1 {
        for j in 0..s {
            let a = (k * ring + j) as u32;
            let b = a + 1;
            let c = a + ring as u32;
            let d = c + 1;
            mesh.indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    let (pl, rl) = pts[m - 1];
    let tl = tan[m - 1];
    let tip = mesh.positions.len() as u32;
    mesh.positions.push(pl + tl * (rl.max(1e-4) * 0.6));
    mesh.normals.push(tl);
    mesh.uvs.push(Vec2::new(0.5, v + 0.1));
    mesh.wind.push(last_wind);
    let last = ((m - 1) * ring) as u32;
    for j in 0..s as u32 {
        mesh.indices.extend_from_slice(&[last + j, last + j + 1, tip]);
    }
    mesh
}
