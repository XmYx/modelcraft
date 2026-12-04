//! CPU-side vertex data for the GPU path.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use modelcraft_mesh::PolyMesh;

/// A shaded vertex: position, normal, mask (sculpt), patch index, the UV of its corner (zero
/// for meshes without UVs and for shared-vertex data) and its vertex colour (white when none;
/// it tints the object colour).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MeshVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub mask: f32,
    pub patch: f32,
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// The colour of a vertex nothing has painted.
pub const WHITE: [f32; 4] = [1.0; 4];

/// A coloured line or overlay vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct LineVertex {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

/// Vertices and triangle indices of a mesh.
#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
}

/// Corners whose faces bend less than this share a normal (auto smoothing).
pub const SMOOTH_ANGLE_DEG: f32 = 40.0;

/// Above this many corners, use shared vertex normals (meshes that dense look smooth anyway).
pub const CORNER_LIMIT: usize = 2_000_000;

/// Meshes with at least this many faces are turned into drawing data on several cores.
pub const PARALLEL_FACES: usize = 16_384;
/// Most runs of faces built at once.
const MAX_RUNS: usize = 8;

/// Drawing data with auto-smoothed normals: each face corner gets the average normal of the faces
/// around its vertex that bend less than [`SMOOTH_ANGLE_DEG`] from its own face, or its custom
/// normal where it has one.
pub fn mesh_data(m: &PolyMesh) -> MeshData {
    mesh_data_in(m, MAX_RUNS)
}

/// [`mesh_data`] built in at most `max_runs` runs of faces at once (1: on the calling thread).
pub fn mesh_data_in(m: &PolyMesh, max_runs: usize) -> MeshData {
    let corners: usize = (0..m.face_count() as u32).map(|f| m.face_len(f)).sum();
    if corners > CORNER_LIMIT {
        return shared_data(m.positions(), &m.vertex_normals(), None, &m.triangulate().0);
    }
    use rayon::prelude::*;
    let faces = m.face_count() as u32;
    // Large meshes (a skinned character re-uploaded every frame of playback) are built in a few
    // runs of faces at once; each run fills its own piece and the pieces are joined in order,
    // so the result is the same as building it in one go.
    let runs = if (faces as usize) < PARALLEL_FACES { 1 } else { max_runs.min(faces as usize / (PARALLEL_FACES / 4)).max(1) as u32 };
    let fnorm: Vec<Vec3> = if runs == 1 {
        (0..faces).map(|f| m.face_normal(f)).collect()
    } else {
        (0..faces).into_par_iter().with_min_len(4096).map(|f| m.face_normal(f)).collect()
    };
    let cos = SMOOTH_ANGLE_DEG.to_radians().cos();
    let hard = m.has_edge_tags() && (0..m.edge_count() as u32).any(|e| m.edge_hard(e));
    let build = |from: u32, to: u32| -> MeshData {
        let mut out = MeshData { vertices: Vec::new(), indices: Vec::new() };
        for f in from..to {
            let nf = fnorm.get(f as usize).copied().unwrap_or(Vec3::Y);
            let first = out.vertices.len() as u32;
            let mut n = 0u32;
            for h in m.face_half_edges(f) {
                let v = m.origin(h);
                let mut sum = Vec3::ZERO;
                let custom = m.custom_normal(h);
                if custom.is_some() {
                    // A custom normal (Harden, Average… in the Mesh menu) replaces the automatic one.
                } else if hard {
                    // Hard edges split the fan: only the faces reachable without crossing one.
                    for g in fan(m, h) {
                        let ng = fnorm.get(g as usize).copied().unwrap_or(Vec3::ZERO);
                        if ng.dot(nf) >= cos {
                            sum += ng;
                        }
                    }
                } else {
                    for g in m.vertex_faces(v) {
                        let ng = fnorm.get(g as usize).copied().unwrap_or(Vec3::ZERO);
                        if ng.dot(nf) >= cos {
                            sum += ng;
                        }
                    }
                }
                let normal = custom.unwrap_or_else(|| sum.normalize_or(nf));
                let uv = if m.has_uvs() { m.uv(h).to_array() } else { [0.0; 2] };
                let color = if m.has_colors() { m.color(h) } else { WHITE };
                out.vertices.push(MeshVertex { pos: m.position(v).to_array(), normal: normal.to_array(), mask: 0.0, patch: m.patch(f) as f32, uv, color });
                n += 1;
            }
            for i in 1..n.saturating_sub(1) {
                out.indices.extend_from_slice(&[first, first + i, first + i + 1]);
            }
        }
        out
    };
    if runs == 1 {
        return build(0, faces);
    }
    let per = faces.div_ceil(runs);
    let pieces: Vec<MeshData> = (0..runs).into_par_iter().map(|r| build(r * per, ((r + 1) * per).min(faces))).collect();
    let mut out = MeshData { vertices: Vec::with_capacity(corners), indices: Vec::with_capacity(corners * 2) };
    for piece in pieces {
        let base = out.vertices.len() as u32;
        out.vertices.extend_from_slice(&piece.vertices);
        out.indices.extend(piece.indices.iter().map(|i| i + base));
    }
    out
}

/// The faces around the origin of half-edge `h` that can be reached from its face without
/// crossing a hard edge or a border, its own face first. Bounded by the number of corners.
fn fan(m: &PolyMesh, h: u32) -> Vec<u32> {
    let f0 = m.face_of(h);
    let mut out = vec![f0];
    let limit = modelcraft_mesh::MAX_POLYGON_CORNERS;
    // One way round: across the edge `h` itself, then on.
    let mut cur = h;
    for _ in 0..limit {
        if m.edge_hard(m.edge_of(cur)) {
            break;
        }
        let t = m.twin(cur);
        let g = m.face_of(t);
        if g == modelcraft_mesh::NONE || g == f0 {
            break;
        }
        out.push(g);
        cur = m.next(t);
    }
    // The other way: across the edge that arrives at the corner.
    let mut cur = m.prev(h);
    for _ in 0..limit {
        if m.edge_hard(m.edge_of(cur)) {
            break;
        }
        let t = m.twin(cur);
        let g = m.face_of(t);
        if g == modelcraft_mesh::NONE || out.contains(&g) {
            break;
        }
        out.push(g);
        cur = m.prev(t);
    }
    out
}

/// Drawing data with one normal per face (flat shading).
pub fn flat_data(m: &PolyMesh) -> MeshData {
    let corners: usize = (0..m.face_count() as u32).map(|f| m.face_len(f)).sum();
    let mut out = MeshData { vertices: Vec::with_capacity(corners), indices: Vec::with_capacity(corners * 2) };
    for f in 0..m.face_count() as u32 {
        let n = m.face_normal(f).to_array();
        let first = out.vertices.len() as u32;
        let mut count = 0u32;
        for h in m.face_half_edges(f) {
            let uv = if m.has_uvs() { m.uv(h).to_array() } else { [0.0; 2] };
            let color = if m.has_colors() { m.color(h) } else { WHITE };
            out.vertices.push(MeshVertex { pos: m.position(m.origin(h)).to_array(), normal: n, mask: 0.0, patch: m.patch(f) as f32, uv, color });
            count += 1;
        }
        for i in 1..count.saturating_sub(1) {
            out.indices.extend_from_slice(&[first, first + i, first + i + 1]);
        }
    }
    out
}

/// Shared-vertex data (sculpt meshes): one vertex per mesh vertex.
pub fn shared_data(positions: &[Vec3], normals: &[Vec3], mask: Option<&[f32]>, tris: &[[u32; 3]]) -> MeshData {
    let vertices = (0..positions.len()).map(|i| vertex_at(positions, normals, mask, i)).collect();
    MeshData { vertices, indices: tris.iter().flatten().copied().collect() }
}

pub fn vertex_at(positions: &[Vec3], normals: &[Vec3], mask: Option<&[f32]>, i: usize) -> MeshVertex {
    MeshVertex {
        pos: positions.get(i).copied().unwrap_or_default().to_array(),
        normal: normals.get(i).copied().unwrap_or(Vec3::Y).to_array(),
        mask: mask.and_then(|m| m.get(i)).copied().unwrap_or(0.0),
        patch: 0.0,
        uv: [0.0; 2],
        color: WHITE,
    }
}

/// All edges as line vertices; `None` when the mesh has more than `max_edges`.
pub fn wireframe(m: &PolyMesh, color: [f32; 4], max_edges: usize) -> Option<Vec<LineVertex>> {
    if m.edge_count() > max_edges {
        return None;
    }
    let mut out = Vec::with_capacity(m.edge_count() * 2);
    for e in 0..m.edge_count() as u32 {
        let (a, b) = m.edge_vertices(e);
        out.push(LineVertex { pos: m.position(a).to_array(), color });
        out.push(LineVertex { pos: m.position(b).to_array(), color });
    }
    Some(out)
}

/// A ground grid in XZ: `lines` per side, spacing `step`, with the X (red) and Z (blue) axes.
pub fn grid(lines: i32, step: f32, minor: [f32; 4], major: [f32; 4]) -> Vec<LineVertex> {
    let n = lines.clamp(1, 1000);
    let ext = n as f32 * step;
    let mut out = Vec::with_capacity((4 * n as usize + 2) * 2 + 4);
    for i in -n..=n {
        if i == 0 {
            continue;
        }
        let t = i as f32 * step;
        let c = if i % 10 == 0 { major } else { minor };
        out.push(LineVertex { pos: [t, 0.0, -ext], color: c });
        out.push(LineVertex { pos: [t, 0.0, ext], color: c });
        out.push(LineVertex { pos: [-ext, 0.0, t], color: c });
        out.push(LineVertex { pos: [ext, 0.0, t], color: c });
    }
    let red = [0.86, 0.30, 0.30, 1.0];
    let blue = [0.30, 0.50, 0.92, 1.0];
    out.extend([
        LineVertex { pos: [-ext, 0.0, 0.0], color: red },
        LineVertex { pos: [ext, 0.0, 0.0], color: red },
        LineVertex { pos: [0.0, 0.0, -ext], color: blue },
        LineVertex { pos: [0.0, 0.0, ext], color: blue },
    ]);
    out
}

/// The closest and the widest an adaptive grid's lines are drawn apart, in pixels: a calm grid
/// (one line every 24 to 240 points) that does not compete with the model.
pub const GRID_MIN_PX: f32 = 24.0;
pub const GRID_MAX_PX: f32 = 240.0;

/// Most lines an adaptive grid draws each way from its centre: a bound on the work (a 4K view at
/// the closest spacing has fewer than 3840 / 24 / 2 = 80 lines each way; perspective views draw
/// further towards the horizon), so the work per frame is capped whatever the camera does.
pub const GRID_MAX_HALF_LINES: i32 = 250;

/// Pieces each grid line is cut into, so it can fade towards the horizon.
const GRID_PIECES: i32 = 8;

/// The spacing of an adaptive grid in metres: the power of ten in the user's unit (`per_metre`
/// units in a metre) that puts lines at least [`GRID_MIN_PX`] apart, and so below
/// [`GRID_MAX_PX`], where one pixel spans `world_per_px` metres.
pub fn grid_step(world_per_px: f32, per_metre: f32) -> f32 {
    let (wpp, per) = (world_per_px.abs(), per_metre.abs());
    if !(wpp.is_finite() && wpp > 0.0 && per.is_finite() && per > 0.0) {
        return 1.0;
    }
    // In units, the smallest spacing that is GRID_MIN_PX on screen; rounded up to a power of ten.
    let k = (GRID_MIN_PX * wpp * per).log10().ceil().clamp(-6.0, 6.0);
    10f32.powf(k) / per
}

/// Which plane a grid lies in, by the axis it faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridPlane {
    /// The ground (X and Z), facing Y.
    Ground,
    /// X and Y, facing Z (front and back views).
    FacingZ,
    /// Y and Z, facing X (right and left views).
    FacingX,
}

/// An adaptive grid: lines `step` apart around `centre` (snapped to the major lines), every tenth
/// line in `major`, `half_lines` lines each way (capped at [`GRID_MAX_HALF_LINES`]). With `fade`,
/// the lines fade out towards the edge (a perspective view's horizon). The two axis lines through
/// the origin that lie in the plane keep their axis colours.
pub fn adaptive_grid(plane: GridPlane, centre: [f32; 3], step: f32, half_lines: i32, fade: bool, minor: [f32; 4], major: [f32; 4]) -> Vec<LineVertex> {
    if !(step.is_finite() && step > 0.0) || centre.iter().any(|c| !c.is_finite()) {
        return Vec::new();
    }
    let n = half_lines.clamp(1, GRID_MAX_HALF_LINES);
    // The plane's two axes (u, v) as indices into a position, and the axis colours of their lines.
    let red = [0.86, 0.30, 0.30, 1.0];
    let green = [0.42, 0.78, 0.36, 1.0];
    let blue = [0.30, 0.50, 0.92, 1.0];
    let (u, v, u_colour, v_colour) = match plane {
        GridPlane::Ground => (0usize, 2usize, red, blue),
        GridPlane::FacingZ => (0, 1, red, green),
        GridPlane::FacingX => (2, 1, blue, green),
    };
    let major_step = step * 10.0;
    let snap = |c: f32| (c / major_step).round() * major_step;
    let (cu, cv) = (snap(centre[u]), snap(centre[v]));
    let ext = n as f32 * step;
    let at = |a: f32, b: f32| {
        let mut p = [0.0f32; 3];
        p[u] = a;
        p[v] = b;
        p
    };
    let alpha = |a: f32, b: f32| -> f32 {
        if !fade {
            return 1.0;
        }
        let r = ((a - cu).powi(2) + (b - cv).powi(2)).sqrt() / ext;
        (1.0 - r * r).clamp(0.0, 1.0)
    };
    let pieces = if fade { GRID_PIECES } else { 1 };
    let mut out = Vec::with_capacity(((2 * n as usize + 1) * 2 * pieces as usize + 2) * 2);
    let push_line = |out: &mut Vec<LineVertex>, from: (f32, f32), to: (f32, f32), colour: [f32; 4]| {
        for k in 0..pieces {
            let (t0, t1) = (k as f32 / pieces as f32, (k + 1) as f32 / pieces as f32);
            let a = (from.0 + (to.0 - from.0) * t0, from.1 + (to.1 - from.1) * t0);
            let b = (from.0 + (to.0 - from.0) * t1, from.1 + (to.1 - from.1) * t1);
            let (ca, cb) = (alpha(a.0, a.1), alpha(b.0, b.1));
            if ca <= 0.0 && cb <= 0.0 {
                continue;
            }
            out.push(LineVertex { pos: at(a.0, a.1), color: [colour[0], colour[1], colour[2], colour[3] * ca] });
            out.push(LineVertex { pos: at(b.0, b.1), color: [colour[0], colour[1], colour[2], colour[3] * cb] });
        }
    };
    for i in -n..=n {
        let (lu, lv) = (cu + i as f32 * step, cv + i as f32 * step);
        // Lines are counted from the world's origin, so the strong ones stay put while panning.
        let strong = |c: f32| ((c / step).round() as i64).rem_euclid(10) == 0;
        let on_axis = |c: f32| (c / step).round() as i64 == 0;
        let colour_u = if on_axis(lu) {
            v_colour
        } else if strong(lu) {
            major
        } else {
            minor
        };
        let colour_v = if on_axis(lv) {
            u_colour
        } else if strong(lv) {
            major
        } else {
            minor
        };
        // A line of constant u runs along v (the v axis when u is 0), and the other way round.
        push_line(&mut out, (lu, cv - ext), (lu, cv + ext), colour_u);
        push_line(&mut out, (cu - ext, lv), (cu + ext, lv), colour_v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_step_keeps_lines_between_8_and_80_pixels_apart() {
        for wpp in [1e-5f32, 3e-4, 0.001, 0.0123, 0.05, 0.9, 7.0] {
            for per in [1.0f32, 100.0, 1000.0, 39.37] {
                let step = grid_step(wpp, per);
                let px = step / wpp;
                assert!((GRID_MIN_PX * 0.999..GRID_MAX_PX * 1.001).contains(&px), "{wpp} {per}: {px} px");
                let units = step * per;
                let k = units.log10();
                assert!((k - k.round()).abs() < 1e-3, "a power of ten in the unit: {units}");
            }
        }
        assert_eq!(grid_step(f32::NAN, 1.0), 1.0);
        assert_eq!(grid_step(0.01, 0.0), 1.0);
    }

    #[test]
    fn the_adaptive_grid_is_bounded_and_keeps_its_axis_colours() {
        let red = [0.86, 0.30, 0.30, 1.0];
        let g = adaptive_grid(GridPlane::Ground, [0.0; 3], 0.1, 1_000_000, false, [0.2; 4], [0.4; 4]);
        assert_eq!(g.len(), ((2 * GRID_MAX_HALF_LINES + 1) * 2 * 2) as usize, "capped at the measured bound");
        // The X axis (z = 0) is red and lies in the ground.
        assert!(g.chunks(2).any(|l| l[0].color == red && l[0].pos[2] == 0.0 && l[1].pos[2] == 0.0 && l[0].pos[1] == 0.0));
        // A front grid stands in X and Y.
        let f = adaptive_grid(GridPlane::FacingZ, [0.0; 3], 1.0, 5, false, [0.2; 4], [0.4; 4]);
        assert!(f.iter().all(|v| v.pos[2] == 0.0));
        // Fading leaves the far ends transparent, the middle opaque.
        let p = adaptive_grid(GridPlane::Ground, [0.0; 3], 1.0, 10, true, [0.2; 4], [0.4; 4]);
        assert!(p.iter().any(|v| v.color[3] > 0.9) && p.iter().all(|v| v.color[3] <= 1.0));
        assert!(adaptive_grid(GridPlane::Ground, [f32::NAN; 3], 1.0, 10, false, [0.2; 4], [0.4; 4]).is_empty());
    }

    #[test]
    fn large_meshes_built_on_several_cores_equal_the_one_core_result() {
        use modelcraft_scene::Primitive;
        let m = Primitive::Cylinder { radius: 1.0, height: 8.0, sides: 128, rings: 200, caps: true }.build().unwrap();
        assert!(m.face_count() >= PARALLEL_FACES);
        let (one, many) = (mesh_data_in(&m, 1), mesh_data_in(&m, MAX_RUNS));
        assert_eq!(one.indices, many.indices);
        assert!(one.vertices == many.vertices, "the same vertices, bit for bit");
        assert_eq!(mesh_data(&m).vertices.len(), one.vertices.len());
        assert!(one.indices.iter().all(|i| (*i as usize) < one.vertices.len()));
    }
    use modelcraft_mesh::Polygon;

    fn cube() -> PolyMesh {
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let pos = vec![p(-1., -1., -1.), p(1., -1., -1.), p(1., 1., -1.), p(-1., 1., -1.), p(-1., -1., 1.), p(1., -1., 1.), p(1., 1., 1.), p(-1., 1., 1.)];
        let faces = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        PolyMesh::build(pos, faces.iter().map(|f| Polygon::new(f.to_vec())).collect()).unwrap().0
    }

    #[test]
    fn hard_edges_split_the_shading_where_auto_smoothing_would_blend() {
        // Two quads bent by 20 degrees along x = 0: smooth across the fold until it is marked hard.
        let (c, sn) = (20f32.to_radians().cos(), 20f32.to_radians().sin());
        let pos = vec![
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            Vec3::new(c, sn, 0.0),
            Vec3::new(c, sn, 1.0),
        ];
        let m = PolyMesh::build(pos, vec![Polygon::new(vec![0, 3, 2, 1]), Polygon::new(vec![1, 2, 5, 4])]).unwrap().0;
        let at_fold = |d: &MeshData| -> Vec<Vec3> { d.vertices.iter().filter(|v| v.pos[0].abs() < 1e-6).map(|v| Vec3::from(v.normal)).collect() };
        let smooth = at_fold(&mesh_data(&m));
        assert_eq!(smooth.len(), 4);
        assert!(smooth.iter().all(|n| n.distance(smooth[0]) < 1e-5), "auto smoothing blends the fold: {smooth:?}");
        let mut hard = m.clone();
        let fold = hard.find_edge(1, 2).unwrap();
        hard.update_edge_tags(&[fold], |t| t.hard = true);
        let split = at_fold(&mesh_data(&hard));
        assert!(split.iter().any(|n| n.distance(split[0]) > 0.1), "a hard edge keeps each side's own normal: {split:?}");
    }

    #[test]
    fn custom_normals_replace_the_automatic_ones_at_their_corners_only() {
        use modelcraft_ops::normals::{NormalMode, set_normals};
        use modelcraft_ops::polyedit::Elements;
        let c = cube();
        let avg = set_normals(&c, NormalMode::Average, Elements::Vertices, &[0]).unwrap();
        let d = mesh_data(&avg);
        let diag = c.position(0).normalize();
        let at0: Vec<Vec3> = d.vertices.iter().filter(|v| Vec3::from(v.pos) == c.position(0)).map(|v| Vec3::from(v.normal)).collect();
        assert_eq!(at0.len(), 3);
        assert!(at0.iter().all(|n| n.distance(diag) < 1e-5), "the corner is smoothed: {at0:?}");
        let rest = d.vertices.iter().filter(|v| Vec3::from(v.pos) != c.position(0));
        assert!(rest.map(|v| Vec3::from(v.normal)).all(|n| (n.abs().max_element() - 1.0).abs() < 1e-5), "the other corners stay flat");
    }

    #[test]
    fn cube_corners_stay_flat() {
        let d = mesh_data(&cube());
        assert_eq!(d.vertices.len(), 24);
        assert_eq!(d.indices.len(), 36);
        for v in &d.vertices {
            let n = Vec3::from(v.normal);
            assert!((n.abs().max_element() - 1.0).abs() < 1e-5, "cube normal {n} was smoothed");
        }
        assert_eq!(wireframe(&cube(), [1.0; 4], 100).map(|w| w.len()), Some(24));
        assert!(wireframe(&cube(), [1.0; 4], 5).is_none());
    }

    #[test]
    fn grid_has_axes() {
        let g = grid(10, 1.0, [0.5; 4], [0.7; 4]);
        assert_eq!(g.len(), 20 * 4 + 4);
        // Position, normal, mask, patch, UV and the vertex colour: 56 bytes (it was 40 before colours).
        assert_eq!(std::mem::size_of::<MeshVertex>(), 56);
    }

    #[test]
    fn corners_carry_their_uvs() {
        // A cube with UVs: every drawn corner has the UV of its face corner; without UVs they are zero.
        let mut m = cube();
        let corner_uvs: Vec<glam::Vec2> = (0..m.corner_count()).map(|c| glam::Vec2::new(c as f32 * 0.01, 0.5)).collect();
        m.set_uvs(&corner_uvs).unwrap();
        let d = mesh_data(&m);
        let uvs: Vec<[f32; 2]> = m.face_half_edges(0).map(|h| m.uv(h).to_array()).collect();
        assert!(m.has_uvs());
        assert_eq!(d.vertices.iter().take(uvs.len()).map(|v| v.uv).collect::<Vec<_>>(), uvs);
        let mut bare = m.clone();
        bare.clear_uvs();
        assert!(mesh_data(&bare).vertices.iter().all(|v| v.uv == [0.0; 2]));
    }
}
