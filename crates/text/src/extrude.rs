//! Extruding a layout: every glyph outline is flattened, its contours are sorted into outlines
//! and holes by nesting, the caps are triangulated, and the sides are quads. The mesh is closed
//! and carries UVs; each letter is its own patch.

use glam::{DVec2, Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};
use modelcraft_ops::triangulate2d::triangulate;
use modelcraft_spline::Tessellation;

use crate::layout::Layout;
use crate::{MAX_OUTLINE_POINTS, TextError};

/// Most faces a text mesh may have.
pub const MAX_FACES: usize = 4_000_000;
/// Most contours one glyph may have (the nesting test compares every pair).
pub const MAX_CONTOURS: usize = 512;

/// The numbers of an extrusion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtrudeStyle {
    /// Thickness along Z; the letters sit centred on Z = 0.
    pub depth: f32,
    /// How far a flattened curve may stray from the true outline, as a share of the text size.
    pub flatness: f32,
}

impl Default for ExtrudeStyle {
    fn default() -> Self {
        ExtrudeStyle { depth: 0.2, flatness: 0.004 }
    }
}

impl ExtrudeStyle {
    pub fn sanitized(self) -> ExtrudeStyle {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        ExtrudeStyle { depth: fin(self.depth, 0.2).abs().clamp(1e-5, 100_000.0), flatness: fin(self.flatness, 0.004).clamp(1e-4, 0.5) }
    }
}

fn area(ring: &[DVec2]) -> f64 {
    let n = ring.len();
    ring.iter().enumerate().map(|(i, a)| a.perp_dot(ring.get((i + 1) % n).copied().unwrap_or(*a))).sum::<f64>() * 0.5
}

fn contains(ring: &[DVec2], p: DVec2) -> bool {
    let n = ring.len();
    let mut inside = false;
    for (i, &a) in ring.iter().enumerate() {
        let b = ring.get((i + 1) % n).copied().unwrap_or(a);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Flattened contours of one glyph, cleaned: repeated points and the closing repeat removed.
fn contours(outline: &modelcraft_spline::Spline, tolerance: f32) -> Result<Vec<Vec<DVec2>>, TextError> {
    let lines = outline.tessellate(Tessellation::Adaptive { tolerance, angle_deg: 15.0 }).map_err(|e| TextError::Mesh(e.to_string()))?;
    let mut out = Vec::new();
    for pl in lines {
        let mut ring: Vec<DVec2> = Vec::with_capacity(pl.points.len());
        for p in &pl.points {
            let q = DVec2::new(f64::from(p.x), f64::from(p.y));
            if ring.last().is_none_or(|l| l.distance_squared(q) > 1e-18) {
                ring.push(q);
            }
        }
        while ring.len() > 1 && ring.first().zip(ring.last()).is_some_and(|(a, b)| a.distance_squared(*b) <= 1e-18) {
            ring.pop();
        }
        if ring.len() >= 3 && area(&ring).abs() > 1e-14 {
            out.push(ring);
        }
    }
    Ok(out)
}

/// The solid letters of `layout`, `style.depth` thick. `size` is the text size the layout was
/// made with (it scales how finely curves are flattened).
pub fn extrude(layout: &Layout, size: f32, style: &ExtrudeStyle) -> Result<PolyMesh, TextError> {
    let style = style.sanitized();
    let size = if size.is_finite() { size.abs().max(1e-4) } else { 1.0 };
    let tolerance = (size * style.flatness).max(1e-6);
    let (lo, hi) = (layout.min, layout.max);
    let extent = (hi - lo).max(Vec2::splat(1e-6));
    let (zf, zb) = (style.depth * 0.5, -style.depth * 0.5);
    let mut positions: Vec<Vec3> = Vec::new();
    let mut polys: Vec<Polygon> = Vec::new();
    let uv = |p: DVec2| Vec2::new(((p.x as f32 - lo.x) / extent.x).clamp(0.0, 1.0), ((p.y as f32 - lo.y) / extent.y).clamp(0.0, 1.0));
    let mut points = 0usize;
    for g in &layout.glyphs {
        let rings = contours(&g.outline, tolerance)?;
        points += rings.iter().map(Vec::len).sum::<usize>();
        if points > MAX_OUTLINE_POINTS {
            return Err(TextError::TooComplex);
        }
        if rings.len() > MAX_CONTOURS {
            return Err(TextError::TooComplex);
        }
        // Nesting depth decides outline (even) or hole (odd); a hole belongs to the smallest
        // ring that holds it.
        let first = |i: usize| rings.get(i).and_then(|r| r.first().copied()).unwrap_or_default();
        let inside = |outer: usize, i: usize| outer != i && rings.get(outer).is_some_and(|r| contains(r, first(i)));
        let depth: Vec<usize> = (0..rings.len()).map(|i| (0..rings.len()).filter(|j| inside(*j, i)).count()).collect();
        let depth_of = |i: usize| depth.get(i).copied().unwrap_or(0);
        let ring_area = |i: usize| rings.get(i).map_or(0.0, |r| area(r).abs());
        let parent: Vec<Option<usize>> = (0..rings.len())
            .map(|i| (0..rings.len()).filter(|j| depth_of(*j) + 1 == depth_of(i) && inside(*j, i)).min_by(|a, b| ring_area(*a).total_cmp(&ring_area(*b))))
            .collect();
        for (oi, outer) in rings.iter().enumerate() {
            if depth_of(oi) % 2 != 0 {
                continue;
            }
            // The outline counter-clockwise, its holes clockwise.
            let mut outline = outer.clone();
            if area(&outline) < 0.0 {
                outline.reverse();
            }
            let mut group: Vec<Vec<DVec2>> = vec![outline];
            for (hole_index, hole) in rings.iter().enumerate() {
                if depth_of(hole_index) % 2 == 1 && parent.get(hole_index).copied().flatten() == Some(oi) {
                    let mut h = hole.clone();
                    if area(&h) > 0.0 {
                        h.reverse();
                    }
                    group.push(h);
                }
            }
            // Vertices: every ring point twice, front and back.
            let base = positions.len() as u32;
            let mut flat: Vec<DVec2> = Vec::new();
            let mut spans: Vec<(usize, usize)> = Vec::new();
            for r in &group {
                spans.push((flat.len(), r.len()));
                flat.extend(r.iter().copied());
            }
            let n = flat.len() as u32;
            for p in &flat {
                positions.push(Vec3::new(p.x as f32, p.y as f32, zf));
            }
            for p in &flat {
                positions.push(Vec3::new(p.x as f32, p.y as f32, zb));
            }
            let front = |i: usize| base + i as u32;
            let back = |i: usize| base + n + i as u32;
            let at = |i: usize| uv(flat.get(i).copied().unwrap_or_default());
            let Some(&(o_start, o_len)) = spans.first() else { continue };
            let outline_ids: Vec<usize> = (o_start..o_start + o_len).collect();
            let hole_ids: Vec<Vec<usize>> = spans.iter().skip(1).map(|(s, l)| (*s..*s + *l).collect()).collect();
            // A contour the triangulator cannot fill (it crosses itself) is reported, not drawn.
            let Some(tris) = triangulate(&flat, &outline_ids, &hole_ids) else {
                return Err(TextError::Mesh(format!("the outline of {:?} cannot be filled", g.ch)));
            };
            for [a, b, c] in tris {
                let mut p = Polygon::with_uvs(vec![front(a), front(b), front(c)], vec![at(a), at(b), at(c)]);
                p.patch = g.letter;
                polys.push(p);
                let mut p = Polygon::with_uvs(vec![back(a), back(c), back(b)], vec![at(a), at(c), at(b)]);
                p.patch = g.letter;
                polys.push(p);
            }
            // Sides: a quad per edge, facing away from the solid.
            let pt = |i: usize| flat.get(i).copied().unwrap_or_default();
            for (s, l) in &spans {
                let total: f64 = (0..*l).map(|i| pt(s + i).distance(pt(s + (i + 1) % l))).sum::<f64>().max(1e-12);
                let mut run = 0.0f64;
                for i in 0..*l {
                    let (a, b) = (s + i, s + (i + 1) % l);
                    let step = pt(a).distance(pt(b));
                    let (u0, u1) = ((run / total) as f32, ((run + step) / total) as f32);
                    run += step;
                    let mut p = Polygon::with_uvs(
                        vec![front(a), back(a), back(b), front(b)],
                        vec![Vec2::new(u0, 1.0), Vec2::new(u0, 0.0), Vec2::new(u1, 0.0), Vec2::new(u1, 1.0)],
                    );
                    p.patch = g.letter;
                    polys.push(p);
                }
            }
            if polys.len() > MAX_FACES {
                return Err(TextError::Mesh(format!("the text would have more than {MAX_FACES} faces")));
            }
        }
    }
    let (mesh, _) = PolyMesh::build(positions, polys).map_err(|e| TextError::Mesh(e.to_string()))?;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Align, TextStyle, layout};
    use crate::testing::register_tiny;

    fn closed(m: &PolyMesh) -> bool {
        (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
    }

    fn volume(m: &PolyMesh) -> f64 {
        let (tris, _) = m.triangulate();
        tris.iter()
            .map(|t| {
                let (a, b, c) = (m.position(t[0]).as_dvec3(), m.position(t[1]).as_dvec3(), m.position(t[2]).as_dvec3());
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    #[test]
    fn letters_are_closed_solids_with_the_right_volume_and_a_patch_each() {
        register_tiny().unwrap();
        let lay = layout("Tiny", "AO", &TextStyle { size: 1.0, ..TextStyle::default() }).unwrap();
        assert_eq!(lay.glyphs.len(), 2);
        let m = extrude(&lay, 1.0, &ExtrudeStyle { depth: 0.5, flatness: 0.004 }).unwrap();
        m.validate().unwrap();
        assert!(closed(&m));
        // A: triangle of base 0.5 and height 0.7 = 0.175; O: square 0.5 × 0.7 with a 0.2 × 0.4
        // hole = 0.35 - 0.08 = 0.27; times the depth.
        let v = volume(&m);
        assert!((v - (0.175 + 0.27) * 0.5).abs() < 1e-4, "{v}");
        let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
        assert_eq!(patches.into_iter().collect::<Vec<_>>(), vec![0, 1], "one patch per letter");
        assert!(m.has_uvs());
        for uv in m.corner_uvs() {
            assert!((0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y), "{uv:?}");
        }
        let (lo, hi) = m.bounds();
        assert!((hi.z - 0.25).abs() < 1e-5 && (lo.z + 0.25).abs() < 1e-5, "centred on Z");
    }

    #[test]
    fn spacing_is_numeric_and_missing_glyphs_are_reported() {
        register_tiny().unwrap();
        let at = |s: f32| layout("Tiny", "AA", &TextStyle { letter_spacing: s, ..TextStyle::default() }).unwrap().glyphs[1].origin.x;
        assert!((at(0.0) - 0.6).abs() < 1e-5, "advance 600 of 1000");
        assert!((at(0.25) - 0.85).abs() < 1e-5);
        assert!((at(-0.1) - 0.5).abs() < 1e-5);
        let lay = layout("Tiny", "AXYX\u{1F600}O", &TextStyle::default()).unwrap();
        assert_eq!(lay.missing, vec!['X', 'Y', '\u{1F600}'], "each once, in order");
        assert_eq!(lay.glyphs.len(), 2, "the others are skipped");
        // A space moves the next letter along without drawing anything.
        let sp = layout("Tiny", "A A", &TextStyle::default()).unwrap();
        assert_eq!(sp.glyphs.len(), 2);
        assert!((sp.glyphs[1].origin.x - 1.0).abs() < 1e-5, "{}", sp.glyphs[1].origin.x);
    }

    #[test]
    fn lines_and_alignment() {
        register_tiny().unwrap();
        let two = layout("Tiny", "AA\nA", &TextStyle { align: Align::Right, ..TextStyle::default() }).unwrap();
        assert_eq!(two.lines, 2);
        assert_eq!(two.glyphs.iter().filter(|g| g.line == 1).count(), 1);
        let (first, last) = (&two.glyphs[0], &two.glyphs[2]);
        assert!(last.origin.y < first.origin.y, "lines run downwards");
        // Right aligned: the short line ends where the long one does.
        assert!((last.origin.x + 0.6 - (two.glyphs[1].origin.x + 0.6)).abs() < 1e-5);
        let centre = layout("Tiny", "AA", &TextStyle { align: Align::Center, ..TextStyle::default() }).unwrap();
        assert!((centre.glyphs[0].origin.x + 0.6).abs() < 1e-5);
    }

    #[test]
    fn bad_input_is_an_error_not_a_crash() {
        register_tiny().unwrap();
        assert!(matches!(layout("Nowhere", "A", &TextStyle::default()), Err(TextError::NoFont { .. })));
        assert!(matches!(layout("Tiny", "", &TextStyle::default()), Err(TextError::Empty)));
        assert!(matches!(layout("Tiny", &"A".repeat(5000), &TextStyle::default()), Err(TextError::TooLong(5000))));
        assert!(crate::fonts::register("Junk", vec![1u8, 2, 3, 4], 0).is_err());
        let hostile = TextStyle { size: f32::NAN, letter_spacing: f32::INFINITY, line_spacing: -5.0, align: Align::Center };
        let lay = layout("Tiny", "AO", &hostile).unwrap();
        assert!(lay.glyphs.iter().all(|g| g.origin.is_finite()));
        let m = extrude(&lay, f32::NAN, &ExtrudeStyle { depth: f32::NAN, flatness: -1.0 }).unwrap();
        m.validate().unwrap();
        assert!(layout("Tiny", "   ", &TextStyle::default()).unwrap().glyphs.is_empty());
        // Nothing to extrude is an empty mesh, not a crash.
        let empty = layout("Tiny", " ", &TextStyle::default()).unwrap();
        assert_eq!(extrude(&empty, 1.0, &ExtrudeStyle::default()).unwrap().face_count(), 0);
    }

    use proptest::prelude::*;

    proptest! {
        /// Any text, any spacing: a layout and an extrusion that are valid (closed, finite) or an
        /// error, never a panic; each drawn letter has its own patch.
        #[test]
        fn any_text_and_numbers_give_a_valid_closed_mesh(
            text in "[AO \\nXY\u{6F22}]{0,40}", spacing in -2.0f32..2.0, line in -1.0f32..3.0, size in 0.01f32..20.0, depth in 0.001f32..5.0, align in 0usize..3,
        ) {
            register_tiny().unwrap();
            let style = TextStyle { size, letter_spacing: spacing, line_spacing: line, align: [Align::Left, Align::Center, Align::Right][align] };
            if let Ok(lay) = layout("Tiny", &text, &style) {
                prop_assert_eq!(lay.glyphs.len(), text.chars().filter(|c| *c == 'A' || *c == 'O').count());
                let m = extrude(&lay, size, &ExtrudeStyle { depth, flatness: 0.01 }).unwrap();
                prop_assert!(m.validate().is_ok());
                prop_assert!(closed(&m));
                prop_assert!(m.positions().iter().all(|p| p.is_finite()));
                let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
                prop_assert_eq!(patches.len(), lay.glyphs.len());
            }
        }
    }
}
