//! Self-organising growth of woody plants, after Palubicki, Horel, Longay, Runions, Lane, Měch and
//! Prusinkiewicz, "Self-organizing tree models for image synthesis" (SIGGRAPH 2009), with the
//! competition for space of Runions, Lane and Prusinkiewicz, "Modeling trees with a space
//! colonization algorithm" (2007), expressed through the shadow grid.
//!
//! Every year:
//! 1. each live bud reads its light `Q` and the direction of most light from the shadow grid
//!    ([`crate::shadow`]); buds outside the crown envelope get no light;
//! 2. a basipetal pass sums `Q` from the buds down to the base, separately for the main axis and
//!    the laterals at every node;
//! 3. branches whose light per internode is below the shedding threshold are removed;
//! 4. an acropetal pass hands the base vigour `v = αQ` up the tree with the extended
//!    Borchert–Honda rule `v_main = v λQm / (λQm + (1-λ)Ql)`;
//! 5. a bud with vigour `v ≥ 1` grows `floor(v)` internodes (at most `max_shoot_internodes`), each
//!    bending toward a weighted sum of its direction, the light direction, gravitropism and a
//!    little seeded noise, and carrying new lateral buds placed by phyllotaxis.
//!
//! Radii come from the pipe model after growth.

use glam::Vec3;
use rayon::prelude::*;

use crate::GrowthYear;
use crate::dmath::{self, clampf, norm_or};
use crate::limits;
use crate::params::{Envelope, FloraParams, Phyllotaxis};
use crate::rng::Rng;
use crate::shadow::ShadowGrid;
use crate::skeleton::{Skeleton, SkeletonNode};

const NONE: u32 = u32::MAX;
/// Buds stop forming beyond this branching order.
const MAX_ORDER: u8 = 7;
/// Branches younger than this are never shed.
const SHED_MIN_AGE: u16 = 3;
/// Years in a row a branch must starve before it is shed.
const SHED_LOW_YEARS: u8 = 3;
const STREAM_GROWTH: u64 = 0x6772_6f77_7468;

#[derive(Clone, Copy, Debug)]
struct Bud {
    dir: Vec3,
    light: Vec3,
    q: f32,
    v: f32,
    age: u16,
    spent: bool,
}

impl Bud {
    fn new(dir: Vec3) -> Bud {
        Bud { dir, light: dir, q: 0.0, v: 0.0, age: 0, spent: false }
    }
}

#[derive(Clone, Debug)]
struct GNode {
    pos: Vec3,
    dir: Vec3,
    /// A unit vector perpendicular to `dir`, carried along the axis: phyllotaxis angles are
    /// measured from it.
    side: Vec3,
    parent: u32,
    main_child: u32,
    laterals: Vec<u32>,
    terminal: Option<Bud>,
    buds: Vec<Bud>,
    order: u8,
    birth: u16,
    phyllo: u32,
    alive: bool,
    /// Consecutive years this branch collected too little light per internode.
    low: u8,
}

/// The result of growth: the skeleton with pipe-model radii and the number of years grown.
pub(crate) struct Grown {
    pub(crate) skeleton: Skeleton,
    pub(crate) years: u32,
    pub(crate) history: Vec<GrowthYear>,
}

struct Tree<'a> {
    p: &'a FloraParams,
    nodes: Vec<GNode>,
    rng: Rng,
    year: u16,
    cap: usize,
}

/// Grow a woody plant from sanitised parameters.
pub(crate) fn grow(p: &FloraParams, seed: u64) -> Grown {
    let mut tree = Tree::new(p, seed);
    let years = (p.age.round().max(1.0) as u32).min(limits::MAX_AGE_YEARS);
    let mut grown = 0u32;
    let mut stalled = 0u32;
    let mut history = Vec::with_capacity(years as usize);
    for y in 0..years {
        tree.year = u16::try_from(y).unwrap_or(u16::MAX);
        let (added, shed, buds, mean_light) = tree.step(y == 0);
        history.push(tree.census(y, added, shed, buds, mean_light));
        if added > 0 {
            grown = y + 1;
        }
        if added == 0 && shed == 0 {
            stalled += 1;
            if stalled >= 3 {
                break;
            }
        } else {
            stalled = 0;
        }
    }
    let grown = grown.max(1);
    Grown { skeleton: tree.into_skeleton(grown), years: grown, history }
}

/// Whether `pos` is inside the crown envelope.
pub(crate) fn inside_envelope(p: &FloraParams, pos: Vec3) -> bool {
    let r = Vec3::new(pos.x, 0.0, pos.z).length();
    let (h, b, rad) = (p.envelope_height, p.envelope_base, p.envelope_radius);
    let core = 0.25;
    match p.envelope {
        Envelope::Free => true,
        Envelope::Ellipsoid => {
            if pos.y > h {
                return false;
            }
            if pos.y < b {
                return r <= core;
            }
            let half = ((h - b) * 0.5).max(1e-3);
            let t = (pos.y - (b + half)) / half;
            let rmax = rad * (1.0 - t * t).max(0.0).sqrt();
            r <= rmax.max(core)
        }
        Envelope::Cone => {
            if pos.y > h {
                return false;
            }
            if pos.y < b {
                return r <= rad;
            }
            let rmax = rad * (h - pos.y) / (h - b).max(1e-3);
            r <= rmax.max(core)
        }
    }
}

fn shoot_internodes(v: f32, max: u32) -> Option<u32> {
    if v.is_finite() && v >= 1.0 { Some((v.floor() as u32).max(1).min(max.max(1))) } else { None }
}

impl<'a> Tree<'a> {
    fn new(p: &'a FloraParams, seed: u64) -> Tree<'a> {
        let mut rng = Rng::new(seed, STREAM_GROWTH);
        let cap = (p.max_internodes.min(limits::HARD_MAX_INTERNODES) as usize).saturating_add(1);
        let mut root = GNode {
            pos: Vec3::ZERO,
            dir: Vec3::Y,
            side: Vec3::X,
            parent: NONE,
            main_child: NONE,
            laterals: Vec::new(),
            terminal: None,
            buds: Vec::new(),
            order: 0,
            birth: 0,
            phyllo: 0,
            alive: true,
            low: 0,
        };
        let stems = p.stems.clamp(1, 16);
        if stems <= 1 {
            root.terminal = Some(Bud::new(Vec3::Y));
        } else {
            let tilt = dmath::radians(p.stem_spread);
            let offset = rng.f32() * std::f32::consts::TAU;
            for s in 0..stems {
                let az = offset + s as f32 * std::f32::consts::TAU / stems as f32 + rng.signed() * 0.3;
                let t = tilt * rng.range(0.6, 1.2);
                let dir = Vec3::new(dmath::sin(t) * dmath::cos(az), dmath::cos(t), dmath::sin(t) * dmath::sin(az));
                root.buds.push(Bud::new(norm_or(dir, Vec3::Y)));
            }
        }
        let mut nodes = Vec::with_capacity(cap.min(8192));
        nodes.push(root);
        Tree { p, nodes, rng, year: 0, cap }
    }

    fn year_length(&self) -> f32 {
        self.p.internode_length / (1.0 + self.p.internode_length_decay * f32::from(self.year))
    }

    /// Measurements of the tree after a year.
    fn census(&self, year: u32, added: usize, shed: usize, buds: usize, mean_light: f32) -> GrowthYear {
        let mut out = GrowthYear { year: year + 1, added, shed, buds, mean_light, ..GrowthYear::default() };
        for g in self.nodes.iter().filter(|g| g.alive) {
            out.internodes += 1;
            out.height = out.height.max(g.pos.y);
            out.crown_radius = out.crown_radius.max(Vec3::new(g.pos.x, 0.0, g.pos.z).length());
            out.max_order = out.max_order.max(u32::from(g.order));
        }
        out.internodes = out.internodes.saturating_sub(1);
        out
    }

    /// One year of growth: returns the internodes added, the branches shed, the live buds and
    /// their mean light.
    fn step(&mut self, first: bool) -> (usize, usize, usize, f32) {
        let (buds, mean_light) = self.sense_light();
        let n = self.nodes.len();
        let mut qm = vec![0.0f32; n];
        let mut ql = vec![0.0f32; n];
        let mut cnt = vec![0u32; n];
        self.basipetal(&mut qm, &mut ql, &mut cnt);
        let shed = self.shed(&qm, &ql, &cnt);
        if shed > 0 {
            self.basipetal(&mut qm, &mut ql, &mut cnt);
        }
        self.acropetal(&qm, &ql, first);
        let dead = self.nodes.iter().filter(|g| !g.alive).count();
        if dead > 0 && (dead * 4 > n || n + 256 > self.cap) {
            self.compact();
        }
        let added = self.grow_buds();
        self.age_buds();
        (added, shed, buds, mean_light)
    }

    fn bud_mut(&mut self, node: u32, slot: u32) -> Option<&mut Bud> {
        let n = self.nodes.get_mut(node as usize)?;
        if slot == NONE { n.terminal.as_mut() } else { n.buds.get_mut(slot as usize) }
    }

    /// Light and best direction for every live bud; returns the bud count and their mean light.
    fn sense_light(&mut self) -> (usize, f32) {
        let p = self.p;
        let voxel = (p.internode_length * p.voxel_size).max(0.01);
        let mut refs: Vec<(u32, u32)> = Vec::new();
        let mut pts: Vec<Vec3> = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if !node.alive {
                continue;
            }
            if let Some(b) = &node.terminal {
                refs.push((i as u32, NONE));
                pts.push(node.pos + b.dir * (0.5 * voxel));
            }
            for (s, b) in node.buds.iter().enumerate() {
                if !b.spent {
                    refs.push((i as u32, s as u32));
                    pts.push(node.pos + b.dir * voxel);
                }
            }
        }
        let grid = ShadowGrid::build(&pts, voxel, p.shadow_depth, p.shadow_strength, p.shadow_decay);
        let evals: Vec<(f32, Vec3)> = pts
            .par_iter()
            .map(|pt| {
                let q = if inside_envelope(p, *pt) { grid.exposure(*pt, p.full_light, p.shadow_strength) } else { 0.0 };
                (q, grid.optimal_direction(*pt).unwrap_or(Vec3::Y))
            })
            .collect();
        let mut sum = 0.0f64;
        for (&(n, s), (q, light)) in refs.iter().zip(evals) {
            sum += f64::from(q);
            if let Some(b) = self.bud_mut(n, s) {
                b.q = q;
                b.light = light;
                b.v = 0.0;
            }
        }
        let count = refs.len();
        (count, if count > 0 { (sum / count as f64) as f32 } else { 0.0 })
    }

    /// Sum light from the buds to the base: `qm` along the main axis at each node, `ql` over its
    /// laterals, `cnt` the internodes of the subtree.
    fn basipetal(&self, qm: &mut [f32], ql: &mut [f32], cnt: &mut [u32]) {
        let n = self.nodes.len().min(qm.len()).min(ql.len()).min(cnt.len());
        for i in (0..n).rev() {
            let node = &self.nodes[i];
            if !node.alive {
                qm[i] = 0.0;
                ql[i] = 0.0;
                cnt[i] = 0;
                continue;
            }
            let mut m = 0.0;
            let mut c = 1u32;
            let mc = node.main_child as usize;
            if node.main_child != NONE && mc < n && self.nodes[mc].alive {
                m = qm[mc] + ql[mc];
                c = c.saturating_add(cnt[mc]);
            } else if let Some(b) = &node.terminal {
                m = b.q;
            }
            let mut l = 0.0;
            for &ch in &node.laterals {
                let ch = ch as usize;
                if ch < n && self.nodes[ch].alive {
                    l += qm[ch] + ql[ch];
                    c = c.saturating_add(cnt[ch]);
                }
            }
            for b in node.buds.iter().filter(|b| !b.spent) {
                l += b.q;
            }
            qm[i] = m;
            ql[i] = l;
            cnt[i] = c;
        }
    }

    /// Remove lateral branches whose light per internode has stayed below the threshold for
    /// `SHED_LOW_YEARS` years in a row (self-pruning).
    fn shed(&mut self, qm: &[f32], ql: &[f32], cnt: &[u32]) -> usize {
        let threshold = self.p.shed_threshold;
        if threshold <= 0.0 && self.p.crown_base <= 0.0 {
            return 0;
        }
        let n = self.nodes.len().min(qm.len()).min(ql.len()).min(cnt.len());
        let height = self.nodes.iter().filter(|g| g.alive).fold(0.0f32, |h, g| h.max(g.pos.y));
        let bole = self.p.crown_base * height;
        let mut count = 0;
        for i in 1..n {
            let (alive, parent, birth) = (self.nodes[i].alive, self.nodes[i].parent as usize, self.nodes[i].birth);
            if !alive || parent >= n || parent == 0 {
                continue;
            }
            if self.nodes[parent].main_child == i as u32 {
                continue;
            }
            if self.year.saturating_sub(birth) < SHED_MIN_AGE {
                continue;
            }
            // Crown raising: a branch on the trunk below the crown base goes.
            if self.nodes[parent].order == 0 && self.nodes[i].order > 0 && self.nodes[parent].pos.y < bole {
                self.nodes[i].alive = false;
                count += 1;
                continue;
            }
            let per = (qm[i] + ql[i]) / cnt[i].max(1) as f32;
            if per < threshold {
                self.nodes[i].low = self.nodes[i].low.saturating_add(1);
                if self.nodes[i].low >= SHED_LOW_YEARS {
                    self.nodes[i].alive = false;
                    count += 1;
                }
            } else {
                self.nodes[i].low = 0;
            }
        }
        if count > 0 {
            for i in 1..self.nodes.len() {
                let parent = self.nodes[i].parent as usize;
                if parent < i && !self.nodes[parent].alive {
                    self.nodes[i].alive = false;
                }
            }
        }
        count
    }

    /// Hand vigour from the base to the buds (extended Borchert–Honda model).
    fn acropetal(&mut self, qm: &[f32], ql: &[f32], first: bool) {
        let n = self.nodes.len().min(qm.len()).min(ql.len());
        if n == 0 {
            return;
        }
        let lambda = self.p.apical_control;
        let mut v = vec![0.0f32; n];
        let mut base = self.p.vigour * (qm[0] + ql[0]);
        if first {
            let buds = self.nodes[0].buds.len() + usize::from(self.nodes[0].terminal.is_some());
            base = base.max(2.0 * buds.max(1) as f32);
        }
        v[0] = base;
        for i in 0..n {
            if !self.nodes[i].alive {
                continue;
            }
            let vi = v[i];
            let (m, l) = (qm[i], ql[i]);
            let denom = lambda * m + (1.0 - lambda) * l;
            let (vm, vl) = if denom > 1e-9 {
                let vm = vi * lambda * m / denom;
                (vm, (vi - vm).max(0.0))
            } else {
                (0.0, 0.0)
            };
            let mc = self.nodes[i].main_child as usize;
            if self.nodes[i].main_child != NONE && mc < n && self.nodes[mc].alive {
                v[mc] = vm;
            } else if let Some(b) = self.nodes[i].terminal.as_mut() {
                b.v = vm;
            }
            if l > 1e-9 {
                for li in 0..self.nodes[i].laterals.len() {
                    let ch = self.nodes[i].laterals[li] as usize;
                    if ch < n && self.nodes[ch].alive {
                        v[ch] = vl * (qm[ch] + ql[ch]) / l;
                    }
                }
                for b in self.nodes[i].buds.iter_mut().filter(|b| !b.spent) {
                    b.v = vl * b.q / l;
                }
            }
        }
    }

    /// Grow every bud with enough vigour; returns the internodes added.
    fn grow_buds(&mut self) -> usize {
        let max_shoot = self.p.max_shoot_internodes.clamp(1, 32);
        let mut reqs: Vec<(u32, u32, u32, f32)> = Vec::new();
        let mut total = 0usize;
        for (i, node) in self.nodes.iter().enumerate() {
            if !node.alive {
                continue;
            }
            if let Some(b) = &node.terminal
                && let Some(k) = shoot_internodes(b.v, max_shoot)
            {
                reqs.push((i as u32, NONE, k, b.v));
                total += k as usize;
            }
            if node.order < MAX_ORDER {
                for (s, b) in node.buds.iter().enumerate() {
                    if b.spent {
                        continue;
                    }
                    if let Some(k) = shoot_internodes(b.v, max_shoot) {
                        reqs.push((i as u32, s as u32, k, b.v));
                        total += k as usize;
                    }
                }
            }
        }
        let room = self.cap.saturating_sub(self.nodes.len());
        let scale = if total > room && total > 0 { room as f32 / total as f32 } else { 1.0 };
        let mut added = 0;
        for (node, slot, k, v) in reqs {
            let k = if scale < 1.0 { (k as f32 * scale + self.rng.f32()).floor() as u32 } else { k };
            if k == 0 {
                continue;
            }
            added += self.grow_shoot(node as usize, slot, k, v);
        }
        added
    }

    /// Grow `k` internodes from the bud `slot` (terminal for `NONE`) of node `at`.
    fn grow_shoot(&mut self, at: usize, slot: u32, k: u32, v: f32) -> usize {
        let p = self.p;
        let Some(origin) = self.nodes.get(at) else { return 0 };
        let (bud, lateral) = if slot == NONE {
            match origin.terminal {
                Some(b) => (b, false),
                None => return 0,
            }
        } else {
            match origin.buds.get(slot as usize) {
                Some(b) if !b.spent => (*b, true),
                _ => return 0,
            }
        };
        let (origin_order, origin_side, origin_phyllo) = (origin.order, origin.side, origin.phyllo);
        if let Some(node) = self.nodes.get_mut(at) {
            if lateral {
                if let Some(b) = node.buds.get_mut(slot as usize) {
                    b.spent = true;
                }
            } else {
                node.terminal = None;
            }
        }
        let order = if !lateral {
            origin_order
        } else if at == 0 {
            0
        } else {
            origin_order.saturating_add(1)
        };
        let trop = match order {
            0 => p.tropism_trunk,
            1 => p.tropism_branch,
            _ => p.tropism_twig,
        };
        let ratio = clampf(v / k.max(1) as f32, 1.0, 1.5);
        let len = self.year_length() * ratio;
        let mut dir = bud.dir;
        let mut side = if lateral {
            let h = dir.cross(Vec3::Y);
            if h.length_squared() > 1e-6 { h.normalize() } else { dmath::transport(origin_side, dir) }
        } else {
            origin_side
        };
        let mut phyllo = if lateral { 0 } else { origin_phyllo };
        let mut cur = at;
        let mut created = 0usize;
        for s in 0..k {
            if self.nodes.len() >= self.cap {
                break;
            }
            let jitter = self.rng.unit_vector() * p.jitter;
            let nd = norm_or(dir * p.direction_weight + bud.light * p.light_weight + Vec3::Y * trop + jitter, dir);
            let Some(cur_pos) = self.nodes.get(cur).map(|g| g.pos) else { break };
            let pos = cur_pos + nd * len;
            if !pos.is_finite() || pos.y < 0.02 || !inside_envelope(p, pos) {
                break;
            }
            side = dmath::transport(side, nd);
            phyllo = phyllo.wrapping_add(1);
            let idx = self.nodes.len();
            let Ok(idx32) = u32::try_from(idx) else { break };
            self.nodes.push(GNode {
                pos,
                dir: nd,
                side,
                parent: cur as u32,
                main_child: NONE,
                laterals: Vec::new(),
                terminal: None,
                buds: Vec::new(),
                order,
                birth: self.year,
                phyllo,
                alive: true,
                low: 0,
            });
            if let Some(parent) = self.nodes.get_mut(cur) {
                if s == 0 && lateral {
                    parent.laterals.push(idx32);
                } else {
                    parent.main_child = idx32;
                }
            }
            self.place_lateral_buds(idx, s + 1 == k);
            cur = idx;
            dir = nd;
            created += 1;
        }
        if created > 0 {
            if let Some(tip) = self.nodes.get_mut(cur) {
                tip.terminal = Some(Bud::new(dir));
            }
        } else if !lateral && let Some(node) = self.nodes.get_mut(at) {
            node.terminal = Some(bud);
        }
        created
    }

    /// New lateral buds on node `idx` by phyllotaxis and the branching angle.
    fn place_lateral_buds(&mut self, idx: usize, last_of_shoot: bool) {
        let p = self.p;
        let Some(node) = self.nodes.get(idx) else { return };
        if node.order >= MAX_ORDER {
            return;
        }
        let (dir, side, order, ph) = (node.dir, node.side, node.order, node.phyllo as f32);
        let (count, theta0, step) = if order == 0 && p.phyllotaxis == Phyllotaxis::Whorled {
            if p.annual_whorls && !last_of_shoot {
                return;
            }
            let m = p.whorl_count.clamp(2, 12);
            let step = std::f32::consts::TAU / m as f32;
            (m, ph * 0.5 * step + self.rng.signed() * 0.4, step)
        } else if p.phyllotaxis == Phyllotaxis::Opposite {
            (2, ph * std::f32::consts::FRAC_PI_2, std::f32::consts::PI)
        } else {
            let div = if order == 0 { p.divergence_angle } else { p.branch_divergence_angle };
            (1, ph * dmath::radians(div), 0.0)
        };
        let bin = dir.cross(side);
        for m in 0..count {
            let th = theta0 + step * m as f32;
            let perp = side * dmath::cos(th) + bin * dmath::sin(th);
            let beta = dmath::radians(p.branch_angle) + self.rng.signed() * 0.08;
            let bd = norm_or(dir * dmath::cos(beta) + perp * dmath::sin(beta), dir);
            if let Some(node) = self.nodes.get_mut(idx) {
                node.buds.push(Bud::new(bd));
            }
        }
    }

    /// Age dormant buds and drop those past their lifespan.
    fn age_buds(&mut self) {
        let life = u16::try_from(self.p.bud_lifespan).unwrap_or(u16::MAX);
        for node in self.nodes.iter_mut() {
            if !node.alive {
                node.buds.clear();
                node.terminal = None;
                continue;
            }
            for b in node.buds.iter_mut() {
                b.age = b.age.saturating_add(1);
            }
            node.buds.retain(|b| !b.spent && b.age <= life);
        }
    }

    /// Drop dead nodes, keeping parents before children.
    fn compact(&mut self) {
        let n = self.nodes.len();
        let mut remap = vec![NONE; n];
        let mut next = 0u32;
        for (i, node) in self.nodes.iter().enumerate() {
            if node.alive {
                remap[i] = next;
                next += 1;
            }
        }
        let map = |c: u32| -> u32 { if c == NONE { NONE } else { remap.get(c as usize).copied().unwrap_or(NONE) } };
        let old = std::mem::take(&mut self.nodes);
        let mut nodes = Vec::with_capacity(next as usize);
        for mut node in old {
            if !node.alive {
                continue;
            }
            node.parent = map(node.parent);
            node.main_child = map(node.main_child);
            node.laterals.retain_mut(|c| {
                *c = map(*c);
                *c != NONE
            });
            nodes.push(node);
        }
        self.nodes = nodes;
    }

    /// The skeleton with pipe-model radii. `grown` is the number of years that produced growth;
    /// ages count from the last of them.
    fn into_skeleton(mut self, grown: u32) -> Skeleton {
        self.compact();
        let n = self.nodes.len();
        let e = f64::from(self.p.pipe_exponent);
        let tip = f64::from(self.p.tip_radius);
        let mut acc = vec![0.0f64; n];
        let mut has_child = vec![false; n];
        let mut radius = vec![0.0f32; n];
        for i in (0..n).rev() {
            let r = if has_child[i] { dmath::powf64(acc[i], 1.0 / e) } else { tip };
            radius[i] = r as f32;
            let parent = self.nodes[i].parent as usize;
            if self.nodes[i].parent != NONE && parent < i {
                acc[parent] += dmath::powf64(r, e);
                has_child[parent] = true;
            }
        }
        let last = grown.saturating_sub(1);
        let nodes = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let parent = if g.parent == NONE { None } else { Some(g.parent as usize) };
                let continues_axis = parent.and_then(|q| self.nodes.get(q)).is_some_and(|pn| pn.main_child == i as u32);
                SkeletonNode {
                    position: g.pos,
                    parent,
                    radius: radius[i],
                    order: u32::from(g.order),
                    age: last.saturating_sub(u32::from(g.birth)) as f32,
                    continues_axis,
                }
            })
            .collect();
        Skeleton { nodes }
    }
}
