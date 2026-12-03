//! Tests of render-time displacement: heights, crack-free adaptive splitting, detail by distance,
//! the triangle caps and the export into the path tracer's scene.

use super::*;
use crate::trace::{ExportOptions, Lighting, export_builder_report, trace_mesh};
use craft_render_core::texture::Kind;
use modelcraft_scene::{Evaluator, ObjectKind, Primitive, Scene, Source};
use std::collections::HashMap;

fn flat_plane() -> MeshData {
    // A unit square in XZ facing +Y.
    MeshData {
        positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0)],
        indices: vec![[0, 2, 1], [0, 3, 2]],
        normals: Some(vec![[Vec3::Y; 3]; 2]),
        uvs: Some(vec![[Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0)], [Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0)]]),
    }
}

fn evaluated(kind: &str) -> MeshData {
    let mut s = Scene::new();
    let primitive = Primitive::default_of(kind).unwrap();
    let id = s.add("Shape", ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, None).unwrap();
    trace_mesh(&Evaluator::new().evaluate(&s, id).mesh)
}

/// A height map that is not flat anywhere, so every point moves by its own amount.
fn bumpy() -> Image {
    Image::gray(64, 64, |x, y| 0.5 + 0.4 * ((x as f32 * 0.7).sin() * (y as f32 * 0.45).cos()))
}

fn view_from(eye: Vec3) -> View {
    let camera = TraceCamera { eye, target: Vec3::ZERO, fov_y: 0.8, ..TraceCamera::default() };
    View::new(&camera, 540)
}

fn settings(scale: f32, max_level: u32, edge_pixels: f32) -> Displacement {
    Displacement { on: true, scale, midlevel: 0.5, max_level, edge_pixels }
}

/// Every edge of the result, by its two point indices, with the number of triangles using it.
fn edge_uses(mesh: &MeshData) -> HashMap<(u32, u32), u32> {
    let mut uses = HashMap::new();
    for t in &mesh.indices {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    uses
}

#[test]
fn a_displaced_plane_rises_by_scale_times_height_above_the_neutral_level() {
    let height = Image::gray(4, 4, |_, _| 0.8);
    for (level, pixels) in [(0, 4.0), (3, 0.5)] {
        let d = displace(&flat_plane(), &height, &settings(0.5, level, pixels), &view_from(Vec3::new(0.5, 2.0, 0.5)), Mat4::IDENTITY, 1 << 20).unwrap();
        assert!(!d.capped);
        if level == 0 {
            assert_eq!(d.mesh.indices.len(), 2);
        } else {
            assert!(d.mesh.indices.len() > 2, "split near the camera");
        }
        // (0.8 − 0.5) × 0.5 along +Y, at every point; the shading normals stay up.
        for p in &d.mesh.positions {
            assert!((p.y - 0.15).abs() < 1e-4, "{p:?}");
        }
        for n in d.mesh.normals.as_ref().unwrap().iter().flatten() {
            assert!(n.dot(Vec3::Y) > 0.999, "{n:?}");
        }
    }
    // Below the neutral level it sinks; a negative scale turns that around.
    let low = Image::gray(4, 4, |_, _| 0.25);
    let d = displace(&flat_plane(), &low, &settings(2.0, 0, 4.0), &view_from(Vec3::Y * 3.0), Mat4::IDENTITY, 1 << 20).unwrap();
    assert!(d.mesh.positions.iter().all(|p| (p.y + 0.5).abs() < 1e-4));
    let d = displace(&flat_plane(), &low, &settings(-2.0, 0, 4.0), &view_from(Vec3::Y * 3.0), Mat4::IDENTITY, 1 << 20).unwrap();
    assert!(d.mesh.positions.iter().all(|p| (p.y - 0.5).abs() < 1e-4));
    // The neutral level itself leaves the surface where it is.
    let mid = Image::from_data(1, 1, Kind::Color, vec![0.5, 0.5, 0.5, 1.0], &craft_render_core::texture::Limits::default()).unwrap();
    let d = displace(&flat_plane(), &mid, &settings(3.0, 2, 1.0), &view_from(Vec3::Y * 2.0), Mat4::IDENTITY, 1 << 20).unwrap();
    assert!(d.mesh.positions.iter().all(|p| p.y.abs() < 1e-4));
}

#[test]
fn adaptive_splitting_leaves_closed_surfaces_closed() {
    for kind in ["cube", "sphere"] {
        let input = evaluated(kind);
        // The camera close to one side: near edges are split several times, far ones less or not.
        let view = view_from(Vec3::new(1.6, 0.4, 0.3));
        let d = displace(&input, &bumpy(), &settings(0.1, 6, 60.0), &view, Mat4::IDENTITY, 1 << 22).unwrap();
        // Near edges split several times (the sphere gives about 4× its triangles, the cube more).
        assert!(d.mesh.indices.len() > 2 * input.indices.len(), "{kind}: split ({} from {})", d.mesh.indices.len(), input.indices.len());
        // Watertight: every edge has exactly two triangles, so no crack and no T-junction.
        let uses = edge_uses(&d.mesh);
        let open: Vec<_> = uses.iter().filter(|(_, n)| **n != 2).collect();
        assert!(open.is_empty(), "{kind}: {} edges not shared by two triangles, e.g. {:?}", open.len(), open.first());
        // No two points of the result sit at the same place before they moved either: shared
        // edges reuse the one middle point.
        let mut seen = std::collections::HashSet::new();
        for p in &d.mesh.positions {
            assert!(p.is_finite());
            seen.insert(p.to_array().map(f32::to_bits));
        }
        assert!(seen.len() + 8 >= d.mesh.positions.len(), "{kind}: points are shared, not repeated");
        // Splitting is not uniform: the far side keeps bigger triangles.
        let areas: Vec<f32> = d
            .mesh
            .indices
            .iter()
            .map(|t| {
                let p = t.map(|i| d.mesh.positions[i as usize]);
                (p[1] - p[0]).cross(p[2] - p[0]).length()
            })
            .collect();
        let (lo, hi) = areas.iter().fold((f32::INFINITY, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(hi > 8.0 * lo, "{kind}: detail follows distance ({lo} to {hi})");
    }
}

#[test]
fn a_farther_object_gets_fewer_triangles() {
    let input = evaluated("sphere");
    let s = settings(0.05, 4, 4.0);
    let near = displace(&input, &bumpy(), &s, &view_from(Vec3::new(0.0, 0.0, 3.0)), Mat4::IDENTITY, 1 << 22).unwrap();
    let far = displace(&input, &bumpy(), &s, &view_from(Vec3::new(0.0, 0.0, 30.0)), Mat4::IDENTITY, 1 << 22).unwrap();
    assert!(near.mesh.indices.len() > 2 * far.mesh.indices.len(), "near {} far {}", near.mesh.indices.len(), far.mesh.indices.len());
    // The placement counts too: the same mesh moved away from the camera gets less.
    let moved = displace(&input, &bumpy(), &s, &view_from(Vec3::new(0.0, 0.0, 3.0)), Mat4::from_translation(Vec3::new(0.0, 0.0, -27.0)), 1 << 22).unwrap();
    let (m, f) = (moved.mesh.indices.len() as f32, far.mesh.indices.len() as f32);
    assert!((m - f).abs() <= 0.1 * f, "moved {m} far {f}");
}

#[test]
fn the_triangle_budget_holds_and_is_reported() {
    let input = evaluated("sphere");
    let budget = 3 * input.indices.len();
    let d = displace(&input, &bumpy(), &settings(0.05, 8, 0.5), &view_from(Vec3::new(0.0, 0.0, 2.0)), Mat4::IDENTITY, budget).unwrap();
    assert!(d.capped, "the asked detail does not fit");
    assert!(d.mesh.indices.len() <= budget, "{} over {budget}", d.mesh.indices.len());
    assert!(d.edge_pixels > 0.5, "coarser than asked: {}", d.edge_pixels);
    // Still closed.
    assert!(edge_uses(&d.mesh).values().all(|n| *n == 2));
    // A budget below the surface itself: no splitting, the points still move.
    let d = displace(&input, &bumpy(), &settings(0.05, 8, 0.5), &view_from(Vec3::new(0.0, 0.0, 2.0)), Mat4::IDENTITY, 1).unwrap();
    assert!(d.capped);
    assert_eq!(d.mesh.indices.len(), input.indices.len());
}

#[test]
fn surfaces_without_texture_coordinates_or_with_bad_indices_are_left_alone() {
    let mut no_uv = flat_plane();
    no_uv.uvs = None;
    assert!(displace(&no_uv, &bumpy(), &settings(1.0, 2, 1.0), &view_from(Vec3::Y), Mat4::IDENTITY, 100).is_none());
    let mut bad = flat_plane();
    bad.indices[1] = [0, 9, 2];
    assert!(displace(&bad, &bumpy(), &settings(1.0, 2, 1.0), &view_from(Vec3::Y), Mat4::IDENTITY, 100).is_none());
    let mut nan = flat_plane();
    nan.positions[2] = Vec3::NAN;
    assert!(displace(&nan, &bumpy(), &settings(1.0, 2, 1.0), &view_from(Vec3::Y), Mat4::IDENTITY, 100).is_none());
    // A camera with no sensible numbers splits nothing and does not fail.
    let camera = TraceCamera { eye: Vec3::NAN, fov_y: f32::NAN, ..TraceCamera::default() };
    let d = displace(&flat_plane(), &bumpy(), &settings(1.0, 8, 0.5), &View::new(&camera, 0), Mat4::IDENTITY, 100).unwrap();
    assert_eq!(d.mesh.indices.len(), 2);
}

/// A sphere with a painted height and displacement on, as the export sees it.
fn painted_sphere(displace_on: bool) -> (Scene, modelcraft_scene::ObjectId) {
    use modelcraft_ops::texpaint::{Channel, TexturePaint};
    let mut s = Scene::new();
    let primitive = Primitive::default_of("sphere").unwrap();
    let id = s.add("Ball", ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, None).unwrap();
    let mut p = TexturePaint::new(64).unwrap();
    let layer = p.add_layer(Channel::Height, None).unwrap();
    p.layer_mut(Channel::Height, layer).unwrap().texels.fill([220, 220, 220, 255]);
    s.set_paint(id, Some(std::sync::Arc::new(p)));
    s.edit(id).unwrap().material.displacement = Displacement { on: displace_on, scale: 0.5, midlevel: 0.5, max_level: 3, edge_pixels: 8.0 };
    (s, id)
}

fn options() -> ExportOptions {
    ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, picture_height: 256, ..ExportOptions::default() }
}

fn farthest(scene: &craft_render_core::Scene) -> f32 {
    scene.positions.iter().flatten().map(|p| p.length()).fold(0.0, f32::max)
}

#[test]
fn export_displaces_painted_height_drops_its_bump_and_reports() {
    let camera = crate::camera::Camera { distance: 4.0, ..crate::camera::Camera::default() };
    let (plain_scene, _) = painted_sphere(false);
    let (plain, plain_report) = export_builder_report(&plain_scene, &mut Evaluator::new(), &camera, &options()).unwrap();
    let plain = plain.build();
    assert_eq!(plain_report, DisplacementReport::default(), "nothing asked for displacement");
    assert!(plain.materials.iter().any(|m| m.normal_texture.is_some()), "without displacement the painted height is a bump");

    let (scene, id) = painted_sphere(true);
    let (built, report) = export_builder_report(&scene, &mut Evaluator::new(), &camera, &options()).unwrap();
    let built = built.build();
    assert_eq!(report.objects, 1);
    assert!(!report.cap_hit() && report.skipped.is_empty(), "{report:?}");
    assert_eq!(report.triangles, built.triangle_count());
    assert!(built.triangle_count() > plain.triangle_count(), "split: {} from {}", built.triangle_count(), plain.triangle_count());
    assert!(built.materials.iter().all(|m| m.normal_texture.is_none() && m.bump_texture.is_none()), "the relief is not counted twice");
    // The surface moved out by (h − 0.5) × 0.5, h the painted height.
    let h = crate::paint_maps::height(scene.paint(id).unwrap(), &scene.get(id).unwrap().material).unwrap().sample_gray(0.5, 0.5, true);
    let rise = farthest(&built) - farthest(&plain);
    assert!((rise - (h - 0.5) * 0.5).abs() < 0.02, "rose {rise}, painted height {h}");

    // A small render budget is reported, not an error.
    let tight = ExportOptions { max_displaced_triangles: plain.triangle_count() + 10, ..options() };
    let (capped, report) = export_builder_report(&scene, &mut Evaluator::new(), &camera, &tight).unwrap();
    assert!(report.cap_hit() && report.capped == vec!["Ball".to_string()], "{report:?}");
    assert!(capped.triangle_count() <= plain.triangle_count() + 10);

    // Displacement on but no height map anywhere: rendered as before and listed as skipped.
    let mut bare = Scene::new();
    let ball =
        bare.add("Bare", ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::default_of("sphere").unwrap() }, steps: vec![] }, None).unwrap();
    bare.edit(ball).unwrap().material.displacement.on = true;
    let (b, report) = export_builder_report(&bare, &mut Evaluator::new(), &camera, &options()).unwrap();
    assert_eq!(report.skipped, vec!["Bare".to_string()]);
    assert_eq!(b.triangle_count(), plain.triangle_count());
}
