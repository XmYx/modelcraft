//! From the two fields to polygons.
//!
//! Every sample names one lattice point (its `p`). Along every edge of the sample graph the two
//! lattices are compared (`field::nearest_pair`) and the integer step between the two samples'
//! points is read off: no step means both samples belong to the same output vertex, one unit
//! step along a lattice direction means an output edge, anything else (a diagonal, or lattices
//! that do not agree) means nothing. Samples are merged with a union–find, nearest pairs first,
//! refusing a merge that would join points more than half a step apart.
//!
//! The output edges form a graph drawn on the surface. Its faces are traced by ordering every
//! vertex's neighbours by angle about the vertex normal and always leaving a vertex by the edge
//! just clockwise of the one that arrived (the standard face walk of an embedded graph), so each
//! edge side is used by exactly one face. Before that, loose ends (vertices with one edge) are
//! removed and vertices with two edges are dissolved into a straight edge; after it, faces that
//! run backwards (the outside of a border, or a fold) or are too long are dropped, and pairs of
//! triangles that make a good quad are joined.
//!
//! With a density every length here is `h` times the local scale: the mean of the two samples
//! compared, or the scale of the output vertex (the mean of its samples).

use std::collections::HashMap;

use glam::Vec3;

use super::field::{Graph, Sample, match_dir, nearest_pair};

/// Sample edges whose two lattices disagree by more than this share of a step (near a lattice
/// singularity) say nothing about the offset between their points.
const MAX_MISMATCH: f32 = 0.2;
/// Longest face kept; longer ones are left as holes (filled later on a closed input).
const MAX_FACE: usize = 12;
/// Most grid cells (each way) a vertex looks through when joining close vertices: the largest
/// scale over the smallest one with the largest density range.
const MAX_REACH_CELLS: i64 = 16;

/// Output vertices and edges before faces are traced.
#[derive(Clone, Debug, Default)]
pub(crate) struct Net {
    pub pos: Vec<Vec3>,
    pub normal: Vec<Vec3>,
    /// The strongest constraint among the vertex's samples (0 free, 1 line, 2 corner).
    pub rank: Vec<u8>,
    pub edges: Vec<(u32, u32)>,
    /// The lattice scale of every vertex (1 without a density).
    pub scale: Vec<f32>,
}

impl Net {
    fn s(&self, i: usize) -> f32 {
        self.scale.get(i).copied().unwrap_or(1.0)
    }
}

struct Sets {
    parent: Vec<u32>,
    /// Per root: sum of positions and count, per constraint rank.
    sum: Vec<[Vec3; 3]>,
    count: Vec<[u32; 3]>,
}

impl Sets {
    fn find(&mut self, mut i: u32) -> u32 {
        // Path halving; the depth is bounded by the vertex count.
        for _ in 0..self.parent.len() {
            let p = self.parent[i as usize];
            if p == i {
                return i;
            }
            let g = self.parent[p as usize];
            self.parent[i as usize] = g;
            i = g;
        }
        i
    }
    fn center(&self, r: u32) -> Vec3 {
        let (s, c) = (self.sum[r as usize], self.count[r as usize]);
        for k in (0..3).rev() {
            if c[k] > 0 {
                return s[k] / c[k] as f32;
            }
        }
        Vec3::ZERO
    }
    fn top_rank(&self, r: u32) -> u8 {
        let c = self.count[r as usize];
        (0..3u8).rev().find(|k| c[*k as usize] > 0).unwrap_or(0)
    }
}

fn steps(a: Vec3, o: Vec3, t: Vec3, h: f32) -> (i32, i32) {
    ((a.dot(o) / h).round() as i32, (a.dot(t) / h).round() as i32)
}

/// The output vertices and edges of the fields `o`, `p` on graph `g`.
pub(crate) fn net(g: &Graph, o: &[Vec3], p: &[Vec3], h: f32) -> Net {
    let n = g.len();
    let mut same: Vec<(f32, u32, u32)> = Vec::new();
    let mut unit: Vec<(u32, u32)> = Vec::new();
    for i in 0..n {
        for j in g.neighbors(i) {
            let j = *j as usize;
            if j <= i {
                continue;
            }
            let oj = match_dir(o[i], o[j], g.n[j]);
            let a = Sample { x: g.x[i], n: g.n[i], o: o[i], p: p[i] };
            let b = Sample { x: g.x[j], n: g.n[j], o: oj, p: p[j] };
            let hij = h * (0.5 * (g.s(i) + g.s(j)));
            let (li, lj) = nearest_pair(a, b, hij);
            if (li - lj).length() > MAX_MISMATCH * hij {
                continue;
            }
            let di = steps(li - a.p, a.o, a.n.cross(a.o), hij);
            let dj = steps(lj - b.p, b.o, b.n.cross(b.o), hij);
            match ((di.0 - dj.0).abs(), (di.1 - dj.1).abs()) {
                (0, 0) => same.push(((p[i] - p[j]).length(), i as u32, j as u32)),
                (1, 0) | (0, 1) => unit.push((i as u32, j as u32)),
                _ => {}
            }
        }
    }
    same.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut sets = Sets { parent: (0..n as u32).collect(), sum: vec![[Vec3::ZERO; 3]; n], count: vec![[0; 3]; n] };
    for i in 0..n {
        let r = g.con[i].rank().min(2) as usize;
        sets.sum[i][r] = p[i];
        sets.count[i][r] = 1;
    }
    for (_, i, j) in same {
        let (a, b) = (sets.find(i), sets.find(j));
        if a == b || (sets.center(a) - sets.center(b)).length() > 0.5 * h * g.s(i as usize).min(g.s(j as usize)) {
            continue;
        }
        let (keep, gone) = if a < b { (a, b) } else { (b, a) };
        sets.parent[gone as usize] = keep;
        for k in 0..3 {
            let (s, c) = (sets.sum[gone as usize][k], sets.count[gone as usize][k]);
            sets.sum[keep as usize][k] += s;
            sets.count[keep as usize][k] += c;
        }
    }
    // Number the sets in vertex order.
    let mut id = vec![u32::MAX; n];
    let mut out = Net::default();
    let mut normal_sum: Vec<Vec3> = Vec::new();
    let mut scale_sum: Vec<(f32, f32)> = Vec::new();
    let mut root_of = vec![0u32; n];
    for i in 0..n {
        root_of[i] = sets.find(i as u32);
    }
    for i in 0..n {
        let r = root_of[i] as usize;
        if id[r] == u32::MAX {
            id[r] = out.pos.len() as u32;
            out.pos.push(sets.center(r as u32));
            out.rank.push(sets.top_rank(r as u32));
            normal_sum.push(Vec3::ZERO);
            scale_sum.push((0.0, 0.0));
        }
        normal_sum[id[r] as usize] += g.n[i] * g.area[i].max(1e-30);
        let e = &mut scale_sum[id[r] as usize];
        e.0 += g.s(i);
        e.1 += 1.0;
    }
    out.normal = normal_sum.into_iter().map(|v| v.normalize_or(Vec3::Z)).collect();
    out.scale = scale_sum.into_iter().map(|(s, c)| if c > 0.0 { s / c } else { 1.0 }).collect();
    for (i, j) in unit {
        let (a, b) = (id[root_of[i as usize] as usize], id[root_of[j as usize] as usize]);
        if a != b {
            out.edges.push((a.min(b), a.max(b)));
        }
    }
    out.edges.sort_unstable();
    out.edges.dedup();
    out
}

/// Join net vertices closer than `0.35 h` (times the smaller scale of the two) that face the
/// same way (one lattice point split in two by rounding). The grid is cut for the smallest
/// scale; a vertex of a larger scale looks through as many more cells.
fn merge_close(net: &Net, h: f32) -> Net {
    let n = net.pos.len();
    let smin = (0..n).map(|i| net.s(i)).fold(f32::INFINITY, f32::min);
    let smin = if smin.is_finite() && smin > 0.0 { smin } else { 1.0 };
    let cell = 0.35 * h * smin;
    let key = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    for (i, p) in net.pos.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i as u32);
    }
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let find = |parent: &mut Vec<u32>, mut i: u32| {
        for _ in 0..n {
            let p = parent[i as usize];
            if p == i {
                break;
            }
            parent[i as usize] = parent[p as usize];
            i = parent[i as usize];
        }
        i
    };
    for i in 0..n {
        let (cx, cy, cz) = key(net.pos[i]);
        let si = net.s(i);
        let k = ((si / smin).ceil() as i64).clamp(1, MAX_REACH_CELLS);
        for dx in -k..=k {
            for dy in -k..=k {
                for dz in -k..=k {
                    let Some(list) = grid.get(&(cx + dx, cy + dy, cz + dz)) else { continue };
                    for j in list {
                        let j = *j as usize;
                        let reach = 0.35 * h * si.min(net.s(j));
                        if j == i || (net.pos[i] - net.pos[j]).length() >= reach || net.normal[i].dot(net.normal[j]) < 0.5 {
                            continue;
                        }
                        let (a, b) = (find(&mut parent, i as u32), find(&mut parent, j as u32));
                        if a != b {
                            parent[a.max(b) as usize] = a.min(b);
                        }
                    }
                }
            }
        }
    }
    let mut id = vec![u32::MAX; n];
    let mut out = Net::default();
    let mut sums: Vec<(Vec3, f32, Vec3)> = Vec::new();
    let mut scale_sum: Vec<(f32, f32)> = Vec::new();
    let roots: Vec<u32> = (0..n as u32).map(|i| find(&mut parent, i)).collect();
    for i in 0..n {
        let r = roots[i] as usize;
        if id[r] == u32::MAX {
            id[r] = out.pos.len() as u32;
            out.pos.push(Vec3::ZERO);
            out.rank.push(0);
            sums.push((Vec3::ZERO, 0.0, Vec3::ZERO));
            scale_sum.push((0.0, 0.0));
        }
        let k = id[r] as usize;
        scale_sum[k].0 += net.s(i);
        scale_sum[k].1 += 1.0;
        let rank = net.rank[i];
        // Positions of the most constrained members only.
        if rank > out.rank[k] || sums[k].1 == 0.0 {
            sums[k].0 = Vec3::ZERO;
            sums[k].1 = 0.0;
            out.rank[k] = rank;
        }
        if rank == out.rank[k] {
            sums[k].0 += net.pos[i];
            sums[k].1 += 1.0;
        }
        sums[k].2 += net.normal[i];
    }
    for (k, (p, c, nrm)) in sums.into_iter().enumerate() {
        out.pos[k] = p / c.max(1.0);
        out.normal.push(nrm.normalize_or(Vec3::Z));
    }
    out.scale = scale_sum.into_iter().map(|(s, c)| if c > 0.0 { s / c } else { 1.0 }).collect();
    for (a, b) in &net.edges {
        let (a, b) = (id[roots[*a as usize] as usize], id[roots[*b as usize] as usize]);
        if a != b {
            out.edges.push((a.min(b), a.max(b)));
        }
    }
    out.edges.sort_unstable();
    out.edges.dedup();
    out
}

/// Angle of `d` about the vertex normal `nrm`.
fn turn(nrm: Vec3, d: Vec3) -> f32 {
    let e1 = super::field::any_tangent(nrm);
    let e2 = nrm.cross(e1);
    d.dot(e2).atan2(d.dot(e1))
}

/// Neighbour lists of `net`, cleaned: edges longer than `2h` dropped, of two edges leaving a
/// vertex less than 40° apart the longer one dropped (a lattice has 90° between them), loose
/// ends removed and vertices with two edges (not corners) dissolved.
fn cleaned(net: &Net, h: f32) -> Vec<Vec<u32>> {
    let n = net.pos.len();
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (a, b) in &net.edges {
        let (a, b) = (*a as usize, *b as usize);
        if a < n && b < n && (net.pos[a] - net.pos[b]).length() <= 2.0 * h * net.s(a).max(net.s(b)) {
            adj[a].push(b as u32);
            adj[b].push(a as u32);
        }
    }
    let min_gap = 40f32.to_radians();
    for v in 0..n {
        // Each round removes one edge, so at most the degree rounds.
        for _ in 0..adj[v].len() {
            if adj[v].len() < 2 {
                break;
            }
            let mut keyed: Vec<(f32, u32)> = adj[v].iter().map(|u| (turn(net.normal[v], net.pos[*u as usize] - net.pos[v]), *u)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let k = keyed.len();
            let mut worst: Option<(f32, u32, u32)> = None;
            for i in 0..k {
                let (a, b) = (keyed[i], keyed[(i + 1) % k]);
                let mut gap = b.0 - a.0;
                if gap < 0.0 {
                    gap += std::f32::consts::TAU;
                }
                if gap < min_gap && worst.is_none_or(|w| gap < w.0) {
                    worst = Some((gap, a.1, b.1));
                }
            }
            let Some((_, a, b)) = worst else { break };
            let la = (net.pos[a as usize] - net.pos[v]).length();
            let lb = (net.pos[b as usize] - net.pos[v]).length();
            let drop = if la > lb { a } else { b };
            adj[v].retain(|w| *w != drop);
            adj[drop as usize].retain(|w| *w as usize != v);
        }
    }
    let mut queue: Vec<u32> = (0..n as u32).collect();
    // Each pass removes a vertex or dissolves one, so the work is bounded by the edge count.
    let mut budget = n.saturating_mul(4).saturating_add(net.edges.len());
    while let Some(v) = queue.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let v = v as usize;
        let deg = adj[v].len();
        if deg == 1 || (deg == 2 && net.rank[v] < 2) {
            let nb = std::mem::take(&mut adj[v]);
            for u in &nb {
                adj[*u as usize].retain(|w| *w as usize != v);
            }
            if let [a, b] = nb[..]
                && !adj[a as usize].contains(&b)
            {
                adj[a as usize].push(b);
                adj[b as usize].push(a);
            }
            queue.extend(nb);
        }
    }
    adj
}

/// The faces of the cleaned net, counter-clockwise about the normals.
pub(crate) fn faces(net: &Net, h: f32) -> (Net, Vec<Vec<u32>>) {
    let merged = merge_close(net, h);
    let net = &merged;
    let adj = cleaned(net, h);
    // Neighbours in counter-clockwise order about each vertex normal.
    let rot: Vec<Vec<u32>> = adj
        .iter()
        .enumerate()
        .map(|(v, nb)| {
            let nrm = net.normal[v];
            let e1 = super::field::any_tangent(nrm);
            let e2 = nrm.cross(e1);
            let mut keyed: Vec<(f32, u32)> = nb
                .iter()
                .map(|u| {
                    let d = net.pos[*u as usize] - net.pos[v];
                    (d.dot(e2).atan2(d.dot(e1)), *u)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            keyed.into_iter().map(|(_, u)| u).collect()
        })
        .collect();
    let mut used: Vec<Vec<bool>> = rot.iter().map(|r| vec![false; r.len()]).collect();
    let slot = |v: usize, u: u32| rot[v].iter().position(|w| *w == u);
    let mut out = Vec::new();
    for v0 in 0..rot.len() {
        for k0 in 0..rot[v0].len() {
            if used[v0][k0] {
                continue;
            }
            let mut face = Vec::new();
            let (mut a, mut k) = (v0, k0);
            let mut ok = false;
            for _ in 0..=MAX_FACE * 4 {
                if used[a][k] {
                    ok = a == v0 && k == k0;
                    break;
                }
                used[a][k] = true;
                face.push(a as u32);
                let b = rot[a][k] as usize;
                let Some(back) = slot(b, a as u32) else { break };
                let deg = rot[b].len();
                k = (back + deg - 1) % deg;
                a = b;
            }
            if !ok || face.len() < 3 || face.len() > MAX_FACE {
                continue;
            }
            let mut sorted = face.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|w| w[0] == w[1]) {
                continue;
            }
            // Keep faces that turn the way the surface faces.
            let mut area = Vec3::ZERO;
            let mut nrm = Vec3::ZERO;
            for (i, v) in face.iter().enumerate() {
                let w = face[(i + 1) % face.len()];
                area += net.pos[*v as usize].cross(net.pos[w as usize]);
                nrm += net.normal[*v as usize];
            }
            if area.dot(nrm) > 0.0 {
                out.push(face);
            }
        }
    }
    let faces = join_triangles(&net.pos, out);
    (merged, faces)
}

/// Corner angle at `b` of `a`–`b`–`c`, in degrees.
fn angle(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let (u, v) = ((a - b).normalize_or_zero(), (c - b).normalize_or_zero());
    u.dot(v).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Join pairs of neighbouring triangles whose union is a quad with no corner further than 55°
/// from square, best quads first.
fn join_triangles(pos: &[Vec3], faces: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let mut side: HashMap<(u32, u32), usize> = HashMap::new();
    for (f, face) in faces.iter().enumerate() {
        if face.len() == 3 {
            for i in 0..3 {
                side.insert((face[i], face[(i + 1) % 3]), f);
            }
        }
    }
    let mut pairs: Vec<(f32, usize, usize, [u32; 4])> = Vec::new();
    for (f, face) in faces.iter().enumerate() {
        if face.len() != 3 {
            continue;
        }
        for i in 0..3 {
            let (a, b, c) = (face[i], face[(i + 1) % 3], face[(i + 2) % 3]);
            let Some(g) = side.get(&(b, a)).copied() else { continue };
            if g <= f {
                continue;
            }
            let Some(d) = faces[g].iter().copied().find(|v| *v != a && *v != b) else { continue };
            if d == c {
                continue;
            }
            let quad = [a, d, b, c];
            let p = quad.map(|v| pos[v as usize]);
            let worst = (0..4).map(|k| (angle(p[(k + 3) % 4], p[k], p[(k + 1) % 4]) - 90.0).abs()).fold(0.0f32, f32::max);
            if worst < 55.0 {
                pairs.push((worst, f, g, quad));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut gone = vec![false; faces.len()];
    let mut out: Vec<Vec<u32>> = Vec::new();
    for (_, f, g, quad) in pairs {
        if !gone[f] && !gone[g] {
            gone[f] = true;
            gone[g] = true;
            out.push(quad.to_vec());
        }
    }
    out.extend(faces.into_iter().enumerate().filter(|(f, _)| !gone[*f]).map(|(_, face)| face));
    out
}
