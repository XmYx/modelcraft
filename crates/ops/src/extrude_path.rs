//! Extrude faces along a path: the selected region (or each face on its own) travels along a
//! polyline, one ring of wall per path segment, with twist and taper spread by arc length.
//!
//! The path is in the mesh's own space and is relative: its first point is put on the centre of
//! the region, so the same path replays on whatever the history before it made. Each ring is
//! oriented by a rotation-minimizing frame (parallel transport of the region's normal along the
//! path tangent, as in the "double reflection" literature: each step turns by the smallest
//! rotation from the previous tangent to the next), so frames do not flip on a helix or a
//! tight bend the way a Frenet frame does.

use std::collections::{HashMap, HashSet};

use glam::{Quat, Vec2, Vec3};
use modelcraft_mesh::NONE;

use crate::edit::{polys_of, push};
use crate::extrude::edge_strip_uvs;
use crate::uvfill::{StripEdge, density_or_default, strip_dirs};
use crate::{OpError, OpResult, PolyMesh, Polygon, clean_selection, rebuild};

/// Most points a stored path keeps (longer ones are thinned evenly).
pub const MAX_PATH_POINTS: usize = 4096;
/// Most rings of wall along the path.
pub const MAX_PATH_SEGMENTS: u32 = 256;
/// Largest twist, in degrees either way (a hundred turns).
pub const MAX_TWIST_DEGREES: f32 = 36_000.0;
/// Largest end scale.
pub const MAX_TAPER: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathOptions {
    /// Rings of wall along the path, 1 to [`MAX_PATH_SEGMENTS`]; the path is resampled evenly
    /// by length to this many segments.
    pub segments: u32,
    /// Turn of the last ring about the path, in degrees, spread evenly by length.
    pub twist: f32,
    /// Scale of the last ring (1 keeps the size, 0 ends in a point), spread evenly by length.
    pub taper: f32,
    /// Keep the faces at the end; without them the tube is left open.
    pub caps: bool,
    /// Send each face along its own copy of the path instead of the selection as one region.
    pub individual: bool,
}

impl Default for PathOptions {
    fn default() -> Self {
        PathOptions { segments: 8, twist: 0.0, taper: 1.0, caps: true, individual: false }
    }
}

impl PathOptions {
    fn clean(&self) -> PathOptions {
        PathOptions {
            segments: self.segments.clamp(1, MAX_PATH_SEGMENTS),
            twist: if self.twist.is_finite() { self.twist.clamp(-MAX_TWIST_DEGREES, MAX_TWIST_DEGREES) } else { 0.0 },
            taper: if self.taper.is_finite() { self.taper.clamp(0.0, MAX_TAPER) } else { 1.0 },
            ..*self
        }
    }
}

/// The usable part of a path: finite points (at most [`MAX_PATH_POINTS`], thinned evenly when
/// there are more), repeated points dropped, moved so that it starts at the origin. `None` when
/// fewer than two distinct points are left.
pub fn clean_path(path: &[Vec3]) -> Option<Vec<Vec3>> {
    let finite: Vec<Vec3> = path.iter().copied().filter(|p| p.is_finite()).collect();
    let thinned: Vec<Vec3> = if finite.len() > MAX_PATH_POINTS {
        let last = finite.len() - 1;
        (0..MAX_PATH_POINTS).filter_map(|i| finite.get(i * last / (MAX_PATH_POINTS - 1)).copied()).collect()
    } else {
        finite
    };
    let start = *thinned.first()?;
    let mut out: Vec<Vec3> = Vec::with_capacity(thinned.len());
    for p in thinned {
        let q = p - start;
        if !q.is_finite() {
            return None;
        }
        if out.last().is_none_or(|l: &Vec3| l.distance_squared(q) > 1e-14) {
            out.push(q);
        }
    }
    (out.len() >= 2).then_some(out)
}

/// `n + 1` points evenly spaced by length along `path`, with their fraction of the length.
fn resample(path: &[Vec3], n: usize) -> Option<Vec<(Vec3, f32)>> {
    let mut acc = Vec::with_capacity(path.len());
    let mut total = 0.0f32;
    acc.push(0.0f32);
    for w in path.windows(2) {
        if let [a, b] = w {
            total += a.distance(*b);
        }
        acc.push(total);
    }
    if !(total.is_finite() && total > 1e-9) || n == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(n + 1);
    let mut seg = 0usize;
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let s = total * t;
        while seg + 2 < acc.len() && acc.get(seg + 1).is_some_and(|x| *x < s) {
            seg += 1;
        }
        let (Some(&a), Some(&b), Some(&sa), Some(&sb)) = (path.get(seg), path.get(seg + 1), acc.get(seg), acc.get(seg + 1)) else { return None };
        let f = if sb - sa > 1e-12 { ((s - sa) / (sb - sa)).clamp(0.0, 1.0) } else { 0.0 };
        out.push((a.lerp(b, f), t));
    }
    Some(out)
}

/// One ring of the extrusion: where the profile's centre goes, how it is turned, its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub offset: Vec3,
    pub rotation: Quat,
    pub scale: f32,
    /// The path's direction there.
    pub tangent: Vec3,
}

impl Ring {
    /// Where point `p` of a profile around `centre` goes on this ring.
    pub fn place(&self, centre: Vec3, p: Vec3) -> Vec3 {
        centre + self.offset + self.rotation * ((p - centre) * self.scale)
    }
}

/// The rings (0 = the start, `segments` = the end) for a profile facing `normal`. The first ring
/// turns `normal` onto the path's first direction; each next one turns by the smallest rotation
/// from the previous direction to its own (parallel transport), then twists about the path.
pub fn rings(path: &[Vec3], normal: Vec3, opts: &PathOptions) -> Option<Vec<Ring>> {
    let o = opts.clean();
    let path = clean_path(path)?;
    let pts = resample(&path, o.segments as usize)?;
    let n = pts.len();
    let tangents: Vec<Vec3> = (0..n)
        .map(|k| {
            let a = pts.get(k.saturating_sub(1)).map(|p| p.0).unwrap_or_default();
            let b = pts.get((k + 1).min(n - 1)).map(|p| p.0).unwrap_or_default();
            (b - a).normalize_or_zero()
        })
        .collect();
    let first = tangents.first().copied().unwrap_or(Vec3::Y);
    let normal = normal.normalize_or(first);
    let mut frame = Quat::from_rotation_arc(normal, first.normalize_or(normal));
    let mut prev = first;
    let mut out = Vec::with_capacity(n);
    for (k, (p, t)) in pts.iter().enumerate() {
        let tan = tangents.get(k).copied().filter(|t| *t != Vec3::ZERO).unwrap_or(prev);
        frame = (Quat::from_rotation_arc(prev, tan) * frame).normalize();
        prev = tan;
        let twist = Quat::from_axis_angle(tan, o.twist.to_radians() * t);
        out.push(Ring { offset: *p, rotation: (twist * frame).normalize(), scale: 1.0 + (o.taper - 1.0) * t, tangent: tan });
    }
    Some(out)
}

/// Extrude `faces` along `path` (mesh space, relative to its first point). Faces that share
/// edges travel together and only the region's border gets walls, unless `individual`. A path
/// without two distinct finite points is an error; an empty selection changes nothing.
pub fn extrude_along_path(m: &PolyMesh, faces: &[u32], path: &[Vec3], opts: &PathOptions) -> OpResult {
    let o = opts.clean();
    let sel = clean_selection(faces, m.face_count());
    if sel.is_empty() {
        return Ok(m.clone());
    }
    let Some(path) = clean_path(path) else {
        return Err(OpError::Invalid("the path needs at least two different points".into()));
    };
    let rows = o.segments as usize;
    let corners: usize = sel.iter().map(|f| m.face_half_edges(*f).count()).sum();
    if corners.saturating_mul(rows) > crate::MAX_RESULT_FACES {
        return Err(OpError::TooLarge(corners.saturating_mul(rows)));
    }
    let (mut pos, mut polys) = polys_of(m);
    let uv_mode = m.has_uvs();
    let density = if uv_mode { density_or_default(m) } else { 1.0 };
    // A wall's UVs unfold from its cap edge at that edge's texel density (see `path_wall_uvs`);
    // the plain strip is the fallback when a wall has no strip data.
    let wall = |a0: u32, b0: u32, b1: u32, a1: u32, h: u32, r: usize, f: u32, uvs: Option<Vec<Vec2>>| {
        let mut w = Polygon::new(vec![a0, b0, b1, a1]);
        if uv_mode {
            w.uvs = Some(uvs.unwrap_or_else(|| edge_strip_uvs(m, h, r, rows)));
        }
        w.patch = m.patch(f);
        w
    };
    let mut walls: Vec<Polygon> = Vec::new();
    if o.individual {
        for &f in &sel {
            let Some(rs) = rings(&path, m.face_normal(f), &o) else { return Err(OpError::Invalid("the path has no length".into())) };
            let c = m.face_center(f);
            let hs: Vec<u32> = m.face_half_edges(f).collect();
            let table: Vec<Vec<u32>> = hs
                .iter()
                .map(|h| {
                    let v = m.origin(*h);
                    let p = m.position(v);
                    let mut col = vec![v];
                    col.extend(rs.iter().skip(1).map(|r| push(&mut pos, r.place(c, p))));
                    col
                })
                .collect();
            let nn = hs.len();
            let strips: Vec<StripEdge> = if uv_mode { hs.iter().map(|h| StripEdge::of_corner(m, *h)).collect() } else { Vec::new() };
            let dirs = if uv_mode { strip_dirs(&strips, density) } else { Vec::new() };
            let rem: Vec<Vec<f32>> = if uv_mode { table.iter().map(|c| remaining(&pos, c)).collect() } else { Vec::new() };
            for i in 0..nn {
                let (Some(ci), Some(cj)) = (table.get(i), table.get((i + 1) % nn)) else { continue };
                for r in 0..rows {
                    let (Some(&a0), Some(&b0), Some(&b1), Some(&a1)) = (ci.get(r), cj.get(r), cj.get(r + 1), ci.get(r + 1)) else { continue };
                    let uvs = match (strips.get(i), dirs.get(i), rem.get(i), rem.get((i + 1) % nn)) {
                        (Some(e), Some(d), Some(ra), Some(rb)) => Some(path_wall_uvs(e, *d, ra, rb, r)),
                        _ => None,
                    };
                    walls.push(wall(a0, b0, b1, a1, hs.get(i).copied().unwrap_or(0), r, f, uvs));
                }
            }
            if let Some(slot) = polys.get_mut(f as usize) {
                if o.caps {
                    slot.verts = table.iter().map(|c| c.last().copied().unwrap_or(0)).collect();
                } else {
                    slot.verts.clear();
                }
            }
        }
    } else {
        let in_sel: HashSet<u32> = sel.iter().copied().collect();
        let mut verts: Vec<u32> = sel.iter().flat_map(|f| m.face_vertices(*f)).collect();
        verts.sort_unstable();
        verts.dedup();
        let centre = verts.iter().map(|v| m.position(*v)).sum::<Vec3>() / verts.len().max(1) as f32;
        let normal: Vec3 = sel.iter().map(|f| m.face_normal(*f)).sum();
        let Some(rs) = rings(&path, normal, &o) else { return Err(OpError::Invalid("the path has no length".into())) };
        let mut table: HashMap<u32, Vec<u32>> = HashMap::with_capacity(verts.len());
        for v in verts {
            let p = m.position(v);
            let mut col = vec![v];
            col.extend(rs.iter().skip(1).map(|r| push(&mut pos, r.place(centre, p))));
            table.insert(v, col);
        }
        for &f in &sel {
            if let Some(poly) = polys.get_mut(f as usize) {
                if o.caps {
                    for v in &mut poly.verts {
                        *v = table.get(v).and_then(|c| c.last().copied()).unwrap_or(*v);
                    }
                } else {
                    poly.verts.clear();
                }
            }
        }
        // The border of the region, in the order the walls are made (selected faces in order,
        // their corners in order).
        let border: Vec<(u32, u32)> = sel
            .iter()
            .flat_map(|&f| m.face_half_edges(f).map(move |h| (h, f)))
            .filter(|(h, _)| {
                let other = m.face_of(m.twin(*h));
                other == NONE || !in_sel.contains(&other)
            })
            .collect();
        let strips: Vec<StripEdge> = if uv_mode { border.iter().map(|(h, _)| StripEdge::of_corner(m, *h)).collect() } else { Vec::new() };
        let dirs = if uv_mode { strip_dirs(&strips, density) } else { Vec::new() };
        let rem: HashMap<u32, Vec<f32>> = if uv_mode { table.iter().map(|(v, c)| (*v, remaining(&pos, c))).collect() } else { HashMap::new() };
        for (k, &(h, f)) in border.iter().enumerate() {
            let (a, b) = (m.origin(h), m.dest(h));
            let (Some(ca), Some(cb)) = (table.get(&a), table.get(&b)) else { continue };
            for r in 0..rows {
                let (Some(&a0), Some(&b0), Some(&b1), Some(&a1)) = (ca.get(r), cb.get(r), cb.get(r + 1), ca.get(r + 1)) else { continue };
                let uvs = match (strips.get(k), dirs.get(k), rem.get(&a), rem.get(&b)) {
                    (Some(e), Some(d), Some(ra), Some(rb)) => Some(path_wall_uvs(e, *d, ra, rb, r)),
                    _ => None,
                };
                walls.push(wall(a0, b0, b1, a1, h, r, f, uvs));
            }
        }
    }
    polys.retain(|p| p.verts.len() >= 3);
    polys.extend(walls);
    rebuild(pos, polys)
}

/// How far each point of the column `col` (the original point first, the cap's point last) is
/// from the cap, measured along the column. Lengths that are not finite count as zero.
fn remaining(pos: &[Vec3], col: &[u32]) -> Vec<f32> {
    let at = |v: u32| pos.get(v as usize).copied().unwrap_or_default();
    let mut out = vec![0.0f32];
    let mut acc = 0.0f32;
    for w in col.windows(2).rev() {
        if let [p, q] = w {
            let d = at(*p).distance(at(*q));
            if d.is_finite() && (acc + d).is_finite() {
                acc += d;
            }
        }
        out.push(acc);
    }
    out.reverse();
    out
}

/// UVs of wall row `r` along cap edge `e`: the row next to the cap takes the cap edge's own UVs,
/// and the wall unfolds away from the cap by its length along the path (`dirs` carry the UV step
/// per model unit at each end; `ra` and `rb` how far each row is from the cap), so a checker keeps
/// square cells along a curved path as it does on a straight extrusion (a taper narrows the
/// wall in the model but not in UV).
fn path_wall_uvs(e: &StripEdge, dirs: (Vec2, Vec2), ra: &[f32], rb: &[f32], r: usize) -> Vec<Vec2> {
    let at = |base: Vec2, dir: Vec2, rem: &[f32], row: usize| {
        let p = base + dir * rem.get(row).copied().unwrap_or(0.0);
        if p.is_finite() { p } else { base }
    };
    vec![at(e.ua, dirs.0, ra, r), at(e.ub, dirs.1, rb, r), at(e.ub, dirs.1, rb, r + 1), at(e.ua, dirs.0, ra, r + 1)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::*;

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
    }

    /// The top face of the cube (normal +Y).
    fn top(m: &PolyMesh) -> u32 {
        (0..m.face_count() as u32).find(|f| m.face_normal(*f).y > 0.9).unwrap()
    }

    fn helix(points: usize, turns: f32) -> Vec<Vec3> {
        (0..points)
            .map(|i| {
                let t = i as f32 / (points - 1) as f32;
                let a = t * turns * std::f32::consts::TAU;
                Vec3::new(3.0 * a.cos() - 3.0, 4.0 * t, 3.0 * a.sin())
            })
            .collect()
    }

    #[test]
    fn every_segment_adds_a_ring_of_walls() {
        let c = cube();
        let f = top(&c);
        let path = [Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 2.0, 0.0)];
        for segments in [1u32, 2, 5, 12] {
            let m = extrude_along_path(&c, &[f], &path, &PathOptions { segments, ..Default::default() }).unwrap();
            assert!(closed(&m));
            assert_eq!(euler(&m), 2);
            assert_eq!(m.face_count(), 6 + 4 * segments as usize);
            assert_eq!(m.vertex_count(), 8 + 4 * segments as usize);
        }
    }

    #[test]
    fn the_last_ring_is_centred_on_the_end_of_the_path() {
        let c = cube();
        let f = top(&c);
        let start = c.face_center(f);
        let path = helix(200, 0.3);
        let m = extrude_along_path(&c, &[f], &path, &PathOptions { segments: 16, ..Default::default() }).unwrap();
        let end = *path.last().unwrap() - path[0];
        // The cap keeps its slot.
        assert!(m.face_center(f).distance(start + end) < 1e-3, "{:?} vs {:?}", m.face_center(f), start + end);
        // The cap faces along the path at its end.
        let tan = (path[199] - path[198]).normalize();
        assert!(m.face_normal(f).dot(tan) > 0.98, "{:?} {:?}", m.face_normal(f), tan);
    }

    #[test]
    fn frames_do_not_flip_along_a_helix() {
        let path = helix(400, 2.0);
        let rs = rings(&path, Vec3::Y, &PathOptions { segments: 128, ..Default::default() }).unwrap();
        assert_eq!(rs.len(), 129);
        for w in rs.windows(2) {
            let (a, b) = (w[0], w[1]);
            // Each ring stays square to the path ...
            assert!((b.rotation * Vec3::Y).dot(b.tangent) > 0.999);
            // ... and turns only a little from the one before (no sudden half turn).
            let (xa, xb) = (a.rotation * Vec3::X, b.rotation * Vec3::X);
            assert!(xa.dot(xb) > 0.9, "a ring flipped: {xa:?} -> {xb:?}");
        }
        // A straight path does not turn the profile at all.
        let straight = rings(&[Vec3::ZERO, Vec3::Y * 5.0], Vec3::Y, &PathOptions::default()).unwrap();
        assert!(straight.iter().all(|r| r.rotation.angle_between(Quat::IDENTITY) < 1e-4));
    }

    #[test]
    fn twist_turns_the_last_ring_by_the_angle() {
        let c = cube();
        let f = top(&c);
        let path = [Vec3::ZERO, Vec3::Y * 4.0];
        let plain = extrude_along_path(&c, &[f], &path, &PathOptions { segments: 4, ..Default::default() }).unwrap();
        let turned = extrude_along_path(&c, &[f], &path, &PathOptions { segments: 4, twist: 90.0, ..Default::default() }).unwrap();
        let corner = |m: &PolyMesh| {
            let v = m.face_vertices(f).next().unwrap();
            let d = m.position(v) - m.face_center(f);
            Vec3::new(d.x, 0.0, d.z).normalize()
        };
        let (a, b) = (corner(&plain), corner(&turned));
        assert!(a.dot(b).abs() < 1e-3, "a quarter turn: {a:?} {b:?}");
        // Counter-clockwise about the path, looking down it from its end.
        assert!(a.cross(b).y > 0.99);
        // Half way up the turn is half the angle.
        let rs = rings(&path, Vec3::Y, &PathOptions { segments: 4, twist: 90.0, ..Default::default() }).unwrap();
        assert!((rs[2].rotation.angle_between(Quat::IDENTITY) - std::f32::consts::FRAC_PI_4).abs() < 1e-4);
    }

    #[test]
    fn taper_scales_the_last_ring() {
        let c = cube();
        let f = top(&c);
        let path = [Vec3::ZERO, Vec3::Y * 2.0];
        let m = extrude_along_path(&c, &[f], &path, &PathOptions { segments: 3, taper: 0.25, ..Default::default() }).unwrap();
        let cap: Vec<Vec3> = m.face_vertices(f).map(|v| m.position(v)).collect();
        let width = cap.iter().map(|p| p.x).fold(f32::MIN, f32::max) - cap.iter().map(|p| p.x).fold(f32::MAX, f32::min);
        assert!((width - 0.5).abs() < 1e-4, "2 wide at the start, a quarter at the end: {width}");
        // Zero ends in a point and the mesh is still valid.
        let point = extrude_along_path(&c, &[f], &path, &PathOptions { taper: 0.0, ..Default::default() }).unwrap();
        point.validate().unwrap();
    }

    #[test]
    fn regions_and_single_faces() {
        let g = Primitive::Plane { width: 2.0, depth: 2.0, segments: 2 }.build().unwrap();
        let path = [Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 2.0, 1.0)];
        let region = extrude_along_path(&g, &[0, 1, 2, 3], &path, &PathOptions { segments: 3, ..Default::default() }).unwrap();
        region.validate().unwrap();
        assert_eq!(region.face_count(), 4 + 8 * 3);
        let each = extrude_along_path(&g, &[0, 1, 2, 3], &path, &PathOptions { segments: 3, individual: true, ..Default::default() }).unwrap();
        each.validate().unwrap();
        assert_eq!(each.face_count(), 4 + 16 * 3);
        let open = extrude_along_path(&cube(), &[0], &path, &PathOptions { segments: 2, caps: false, ..Default::default() }).unwrap();
        assert_eq!((0..open.edge_count() as u32).filter(|e| open.is_boundary_edge(*e)).count(), 4);
    }

    #[test]
    fn uvs_come_along() {
        let c = cube();
        assert!(c.has_uvs());
        let m = extrude_along_path(&c, &[top(&c)], &[Vec3::ZERO, Vec3::Y], &PathOptions { segments: 2, ..Default::default() }).unwrap();
        assert!(m.has_uvs());
    }

    /// The UV length of each side of `f` over its length in the model: a wall that unfolds at one
    /// texel density gives the same ratio on all four sides.
    fn side_ratios(m: &PolyMesh, f: u32) -> Vec<f32> {
        m.face_half_edges(f)
            .map(|h| {
                let n = m.next(h);
                m.uv(h).distance(m.uv(n)) / m.position(m.origin(h)).distance(m.position(m.origin(n)))
            })
            .collect()
    }

    #[test]
    fn walls_unfold_with_square_cells_along_the_path() {
        let c = cube();
        let original = c.face_count() as u32;
        let path = [Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 3.0, 0.0)];
        for individual in [false, true] {
            let m = extrude_along_path(&c, &[top(&c)], &path, &PathOptions { segments: 3, individual, ..Default::default() }).unwrap();
            let walls: Vec<u32> = (original..m.face_count() as u32).collect();
            assert_eq!(walls.len(), 4 * 3);
            for f in walls {
                let r = side_ratios(&m, f);
                let (lo, hi) = r.iter().fold((f32::MAX, 0.0f32), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
                assert!(lo > 0.0 && hi / lo < 1.01, "wall {f} (individual {individual}) has sides at {r:?} UV per unit");
            }
        }
    }

    #[test]
    fn wall_rows_next_to_the_cap_take_the_cap_edge_uvs() {
        let c = cube();
        let f = top(&c);
        let cap_uvs: Vec<Vec2> = c.face_half_edges(f).map(|h| c.uv(h)).collect();
        let m = extrude_along_path(&c, &[f], &helix(12, 0.5), &PathOptions { segments: 4, ..Default::default() }).unwrap();
        // Every cap corner UV turns up on a wall corner (the wall's last row meets the cap).
        let wall_uvs: Vec<Vec2> =
            (c.face_count() as u32..m.face_count() as u32).flat_map(|w| m.face_half_edges(w).map(|h| m.uv(h)).collect::<Vec<_>>()).collect();
        for uv in cap_uvs {
            assert!(wall_uvs.iter().any(|w| w.distance(uv) < 1e-5), "cap UV {uv} is not on a wall");
        }
        assert!(wall_uvs.iter().all(|w| w.is_finite()));
    }

    #[test]
    fn hostile_paths_and_numbers() {
        let c = cube();
        let f = top(&c);
        let o = PathOptions::default();
        assert!(extrude_along_path(&c, &[f], &[], &o).is_err());
        assert!(extrude_along_path(&c, &[f], &[Vec3::ONE], &o).is_err());
        assert!(extrude_along_path(&c, &[f], &[Vec3::ONE, Vec3::ONE], &o).is_err());
        assert!(extrude_along_path(&c, &[f], &[Vec3::NAN, Vec3::splat(f32::INFINITY)], &o).is_err());
        // Infinite differences between finite points.
        assert!(extrude_along_path(&c, &[f], &[Vec3::splat(-f32::MAX), Vec3::splat(f32::MAX)], &o).is_err());
        // Bad points among good ones are dropped.
        let m = extrude_along_path(&c, &[f], &[Vec3::ZERO, Vec3::NAN, Vec3::Y], &o).unwrap();
        assert_eq!(m.face_count(), 6 + 4 * 8);
        // A million points are thinned; a million segments are capped.
        let big: Vec<Vec3> = (0..1_000_000).map(|i| Vec3::new((i as f32 * 1e-4).sin(), i as f32 * 1e-5, 0.0)).collect();
        assert!(clean_path(&big).unwrap().len() <= MAX_PATH_POINTS);
        let m = extrude_along_path(&c, &[f], &big, &PathOptions { segments: 1_000_000, twist: f32::NAN, taper: f32::INFINITY, ..o }).unwrap();
        assert_eq!(m.face_count(), 6 + 4 * MAX_PATH_SEGMENTS as usize);
        assert!(m.positions().iter().all(|p| p.is_finite()));
        // Out-of-range or empty selections change nothing.
        assert_eq!(extrude_along_path(&c, &[99], &[Vec3::ZERO, Vec3::Y], &o).unwrap(), c);
        assert_eq!(extrude_along_path(&c, &[], &[], &o).unwrap(), c);
        // A path that doubles back on itself is still a valid mesh.
        let back = extrude_along_path(&c, &[f], &[Vec3::ZERO, Vec3::Y, Vec3::ZERO], &o).unwrap();
        back.validate().unwrap();
    }
}
