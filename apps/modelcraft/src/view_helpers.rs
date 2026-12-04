//! Viewport helpers drawn over the shading: point and polygon normals of the selected meshes, and
//! a small cross at each object's origin (its pivot).
//!
//! Normals are lines of the chosen length, at most [`MAX_NORMAL_LINES`] in all: a denser selection
//! draws every k-th normal, and the status bar says how many of how many it drew. Point normals
//! of a mesh denser than [`MAX_POINT_NORMAL_SOURCE`] points are not worked out at all (that alone
//! would cost a pass over the whole mesh every frame); the count says so too.
//!
//! A selection outline was not added: the GPU view draws objects in one shaded pass with a line
//! pass on top, and an outline needs a second pass over the selected objects' silhouettes (a
//! mask and an edge filter). Wireframe on Selection stays the way to see what is selected.

use std::sync::Arc;

use egui::{Rect, Stroke};
use glam::{Mat4, Vec3};
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_render::buffers::LineVertex;

use crate::app::ModelApp;
use crate::view_header::Overlay;

/// Most normal lines one view draws: a bound on the work (100,000 lines are 200,000 line
/// vertices, 5.6 MB a frame), so a 20-million point mesh costs the same as a small one. The test
/// below checks that a selection three times as dense is cut to it.
pub const MAX_NORMAL_LINES: usize = 100_000;

/// Most points a mesh may have for its point normals to be worked out.
pub const MAX_POINT_NORMAL_SOURCE: usize = 2_000_000;

/// The normals' length in metres when the view has not set one.
pub const DEFAULT_NORMAL_LENGTH: f32 = 0.1;

/// Most objects whose origins one view marks.
const MAX_ORIGINS_DRAWN: usize = 5_000;

const POINT_COLOUR: [f32; 4] = [0.35, 0.75, 1.0, 0.9];
const POLYGON_COLOUR: [f32; 4] = [1.0, 0.55, 0.85, 0.9];

/// The normal lines of a set of meshes, and how many of how many they are.
#[derive(Debug, Default)]
pub struct NormalLines {
    pub lines: Vec<LineVertex>,
    pub drawn: usize,
    pub total: usize,
}

/// Point and/or polygon normals of `meshes` (each with its world matrix) as lines `length` long,
/// at most [`MAX_NORMAL_LINES`] of them: every k-th one when there are more.
pub fn normal_lines(meshes: &[(Arc<PolyMesh>, Mat4)], points: bool, polygons: bool, length: f32) -> NormalLines {
    let mut out = NormalLines::default();
    if !(points || polygons) || !(length.is_finite() && length > 0.0) {
        return out;
    }
    let count = |m: &PolyMesh| (if points { m.vertex_count() } else { 0 }) + (if polygons { m.face_count() } else { 0 });
    out.total = meshes.iter().map(|(m, _)| count(m)).sum();
    let stride = out.total.div_ceil(MAX_NORMAL_LINES).max(1);
    out.lines.reserve(out.total.min(MAX_NORMAL_LINES) * 2);
    let push = |out: &mut NormalLines, w: &Mat4, at: Vec3, n: Vec3, colour: [f32; 4]| {
        let a = w.transform_point3(at);
        let d = w.transform_vector3(n).normalize_or_zero();
        if !(a.is_finite() && d != Vec3::ZERO) || out.drawn >= MAX_NORMAL_LINES {
            return;
        }
        out.lines.push(LineVertex { pos: a.into(), color: colour });
        out.lines.push(LineVertex { pos: (a + d * length).into(), color: colour });
        out.drawn += 1;
    };
    for (m, w) in meshes {
        if points && m.vertex_count() <= MAX_POINT_NORMAL_SOURCE {
            let normals = m.vertex_normals();
            for (v, n) in normals.iter().enumerate().step_by(stride) {
                push(&mut out, w, m.position(v as u32), *n, POINT_COLOUR);
            }
        }
        if polygons {
            for f in (0..m.face_count() as u32).step_by(stride) {
                push(&mut out, w, m.face_center(f), m.face_normal(f), POLYGON_COLOUR);
            }
        }
    }
    out
}

/// The normals view `i` shows, for the selected meshes; notes in the view when they were cut.
pub fn normals_of(app: &mut ModelApp, i: usize) -> Vec<LineVertex> {
    let (points, polygons) = (Overlay::PointNormals.is_on(app, i), Overlay::PolygonNormals.is_on(app, i));
    let Some(v) = app.views.get(i) else { return Vec::new() };
    let length = v.options.normal_length.unwrap_or(DEFAULT_NORMAL_LENGTH);
    if !(points || polygons) {
        app.views[i].normals_cut = None;
        return Vec::new();
    }
    let ids = app.selection.clone();
    let meshes: Vec<(Arc<PolyMesh>, Mat4)> = ids
        .into_iter()
        .filter(|id| app.doc.scene.get(*id).is_some_and(|o| matches!(o.kind, modelcraft_engine::scene::ObjectKind::Mesh { .. })))
        .map(|id| (app.doc.eval.evaluate(&app.doc.scene, id).mesh, app.doc.scene.world_matrix(id)))
        .collect();
    let out = normal_lines(&meshes, points, polygons, length);
    app.views[i].normals_cut = (out.drawn < out.total).then_some((out.drawn, out.total));
    out.lines
}

/// Draw a small cross at the origin (pivot) of each selected object, and of every object when
/// the view shows Object Origins.
pub fn origins(app: &ModelApp, ui: &egui::Ui, i: usize, rect: Rect) {
    let Some(v) = app.views.get(i) else { return };
    let all = Overlay::Origins.is_on(app, i);
    let cam = v.camera;
    let painter = ui.painter_at(rect);
    let selected_colour = crate::theme::accent();
    let other_colour = crate::theme::text_dim();
    for o in app.doc.scene.objects().iter().take(MAX_ORIGINS_DRAWN) {
        let selected = app.selection.contains(&o.id);
        if !(selected || all) || !crate::view_extras::shown(app, o.id) {
            continue;
        }
        let at = app.doc.scene.world_matrix(o.id).transform_point3(o.pivot);
        let Some(p) = crate::viewport::to_screen(&cam, rect, at) else { continue };
        let (r, c) = if selected { (5.0, selected_colour) } else { (4.0, other_colour) };
        let s = Stroke::new(1.5, c);
        painter.line_segment([p - egui::vec2(r, 0.0), p + egui::vec2(r, 0.0)], s);
        painter.line_segment([p - egui::vec2(0.0, r), p + egui::vec2(0.0, r)], s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat grid of `n` by `n` quads.
    fn grid(n: u32) -> Arc<PolyMesh> {
        let mut positions = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                positions.push(Vec3::new(x as f32, 0.0, y as f32));
            }
        }
        let row = n + 1;
        let faces: Vec<Vec<u32>> =
            (0..n).flat_map(|y| (0..n).map(move |x| vec![y * row + x, (y + 1) * row + x, (y + 1) * row + x + 1, y * row + x + 1])).collect();
        Arc::new(PolyMesh::from_faces(positions, &faces).expect("a grid"))
    }

    #[test]
    fn normals_are_lines_of_the_length_along_the_surface_normal() {
        let m = grid(2);
        let out = normal_lines(&[(m.clone(), Mat4::from_translation(Vec3::Y))], false, true, 0.5);
        assert_eq!((out.drawn, out.total), (4, 4));
        for l in out.lines.chunks(2) {
            let (a, b) = (Vec3::from(l[0].pos), Vec3::from(l[1].pos));
            assert!((a.y - 1.0).abs() < 1e-5, "moved by the world matrix");
            assert!(((b - a).length() - 0.5).abs() < 1e-5);
            assert!((b - a).normalize().y.abs() > 0.99, "along the grid's normal");
        }
        let both = normal_lines(&[(m, Mat4::IDENTITY)], true, true, 0.5);
        assert_eq!(both.drawn, 9 + 4);
    }

    #[test]
    fn a_dense_selection_is_cut_to_the_bound_and_says_so() {
        // 400 × 400 quads: 160,801 points and 160,000 polygons, over three times the bound.
        let m = grid(400);
        let out = normal_lines(&[(m, Mat4::IDENTITY)], true, true, 0.1);
        assert_eq!(out.total, 160_801 + 160_000);
        assert!(out.drawn <= MAX_NORMAL_LINES && out.drawn > MAX_NORMAL_LINES / 2, "{}", out.drawn);
        assert_eq!(out.lines.len(), out.drawn * 2);
        assert!(out.drawn < out.total);
        // Nothing asked for, or a bad length: nothing drawn.
        assert_eq!(normal_lines(&[(grid(1), Mat4::IDENTITY)], false, false, 1.0).drawn, 0);
        assert_eq!(normal_lines(&[(grid(1), Mat4::IDENTITY)], true, true, f32::NAN).drawn, 0);
    }
}
