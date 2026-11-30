//! Soft bodies: the volume and shape constraints on their own, and a ball dropped on a floor
//! that keeps its volume where a cloth ball would fold.

use std::sync::Arc;

use glam::{Mat3, Quat, Vec3};

use crate::cloth::{ClothDesc, ClothSettings, ClothSolver, ColliderMesh, ColliderProvider};
use crate::softbody::*;
use crate::{BakeConfig, FrameCache, Silent, SimTiming, bake};

/// A closed UV sphere (triangle fans at the poles, quads between), wound outward.
fn ball(centre: Vec3, r: f32, seg: u32, ring: u32) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    let mut pts = vec![centre + Vec3::Y * r];
    for j in 1..ring {
        let phi = std::f32::consts::PI * j as f32 / ring as f32;
        for i in 0..seg {
            let th = std::f32::consts::TAU * i as f32 / seg as f32;
            pts.push(centre + Vec3::new(phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin()) * r);
        }
    }
    pts.push(centre - Vec3::Y * r);
    let south = pts.len() as u32 - 1;
    let at = |j: u32, i: u32| 1 + (j - 1) * seg + i % seg;
    let mut polys = Vec::new();
    for i in 0..seg {
        polys.push(vec![0, at(1, i + 1), at(1, i)]);
        polys.push(vec![south, at(ring - 1, i), at(ring - 1, i + 1)]);
    }
    for j in 1..ring - 1 {
        for i in 0..seg {
            polys.push(vec![at(j, i), at(j, i + 1), at(j + 1, i + 1), at(j + 1, i)]);
        }
    }
    if signed_volume(&pts, &triangles(&polys)) < 0.0 {
        polys.iter_mut().for_each(|p| p.reverse());
    }
    (pts, polys)
}

fn triangles(polys: &[Vec<u32>]) -> Vec<[u32; 3]> {
    polys.iter().flat_map(|p| (1..p.len() - 1).map(move |k| [p[0], p[k], p[k + 1]])).collect()
}

fn floor(y: f32) -> ColliderProvider {
    let pos = vec![Vec3::new(-50.0, y, -50.0), Vec3::new(50.0, y, -50.0), Vec3::new(50.0, y, 50.0), Vec3::new(-50.0, y, 50.0)];
    let mesh = ColliderMesh { positions: Arc::new(pos), triangles: Arc::new(vec![[0, 2, 1], [0, 3, 2]]) };
    Box::new(move |_| vec![mesh.clone()])
}

fn drop_ball(settings: ClothSettings) -> (FrameCache, Vec<[u32; 3]>, f32) {
    let (pts, polys) = ball(Vec3::new(0.0, 1.0, 0.0), 0.5, 16, 8);
    let tris = triangles(&polys);
    let rest = signed_volume(&pts, &tris);
    let desc = ClothDesc { points: pts, polygons: polys, settings, pin_motion: Vec::new(), start_frame: 1.0 };
    let mut s = ClothSolver::new(desc, Some(floor(0.0))).unwrap();
    let cfg = BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: 48.0, fps: 24.0, substeps: 8 }, seed: 1, ..BakeConfig::default() };
    (bake(&mut s, &cfg, &mut Silent).unwrap(), tris, rest)
}

#[test]
fn the_volume_of_a_closed_ball_is_close_to_four_thirds_pi_r_cubed() {
    let (pts, polys) = ball(Vec3::new(3.0, -2.0, 1.0), 1.0, 32, 16);
    let v = signed_volume(&pts, &triangles(&polys));
    assert!((v - 4.0 / 3.0 * std::f32::consts::PI).abs() < 0.1, "{v}");
}

#[test]
fn projecting_the_volume_restores_a_squashed_ball() {
    let (pts, polys) = ball(Vec3::ZERO, 1.0, 16, 8);
    let tris = triangles(&polys);
    let rest = signed_volume(&pts, &tris);
    let mut p: Vec<Vec3> = pts.iter().map(|q| Vec3::new(q.x, q.y * 0.5, q.z)).collect();
    let w = vec![1.0; p.len()];
    let mut grad = Vec::new();
    for _ in 0..5 {
        project_volume(&mut p, &w, &tris, rest, 0.0, &mut grad);
    }
    let v = signed_volume(&p, &tris);
    assert!((v - rest).abs() < 0.01 * rest, "{v} vs {rest}");
    // Pinned points (zero inverse mass) do not move.
    let mut q: Vec<Vec3> = pts.iter().map(|q| *q * 0.8).collect();
    let mut w = vec![1.0; q.len()];
    w[0] = 0.0;
    let before = q[0];
    project_volume(&mut q, &w, &tris, rest, 0.0, &mut grad);
    assert_eq!(q[0], before);
    // Hostile input changes nothing that is not already broken, and does not panic.
    let mut bad = vec![Vec3::NAN; 4];
    project_volume(&mut bad, &[1.0; 4], &[[0, 1, 2], [0, 2, 9]], 1.0, 0.0, &mut grad);
}

#[test]
fn the_rotation_of_a_deformation_is_found() {
    let r = Quat::from_euler(glam::EulerRot::XYZ, 0.7, -0.4, 1.1);
    // A rotation followed by a stretch: the polar decomposition's rotation is still `r`.
    let a = Mat3::from_quat(r) * Mat3::from_diagonal(Vec3::new(1.5, 0.8, 1.1));
    let mut q = Quat::IDENTITY;
    extract_rotation(a, &mut q, 40);
    assert!(q.dot(r).abs() > 0.999, "{q} vs {r}");
    let mut broken = Quat::IDENTITY;
    extract_rotation(Mat3::from_cols_array(&[f32::NAN; 9]), &mut broken, 5);
    assert!(broken.is_finite());
}

#[test]
fn shape_matching_pulls_a_dented_shape_back_to_a_turned_copy_of_itself() {
    let (pts, _) = ball(Vec3::ZERO, 1.0, 8, 4);
    let mass = vec![1.0; pts.len()];
    let mut sm = ShapeMatch::new(&pts, &mass);
    let turn = Quat::from_rotation_y(0.6);
    let mut p: Vec<Vec3> = pts.iter().map(|q| turn * *q + Vec3::X * 2.0).collect();
    let dented = Vec3::X * 2.0 + (p[3] - Vec3::X * 2.0) * 0.5;
    p[3] = dented;
    let w = vec![1.0; p.len()];
    sm.project(&mut p, &w, 1.0);
    for (k, q) in pts.iter().enumerate() {
        let goal = turn * *q + Vec3::X * 2.0;
        assert!(p[k].distance(goal) < 0.15, "point {k} is {} from its goal", p[k].distance(goal));
    }
}

#[test]
fn a_soft_ball_keeps_its_volume_on_the_floor_where_a_cloth_ball_folds() {
    let (soft, tris, rest) = drop_ball(ClothSettings::soft());
    let last = soft.frame(soft.frames() - 1).unwrap();
    let v = signed_volume(last, &tris);
    assert!(v > 0.8 * rest, "the soft ball kept {}% of its volume", v / rest * 100.0);
    assert!(last.iter().all(|p| p.y > -0.05), "it rests on the floor");
    assert!(last.iter().map(|p| p.y).fold(f32::MIN, f32::max) < 1.2, "it fell");
    let (cloth, _, _) = drop_ball(ClothSettings { bend: 0.0, ..ClothSettings::default() });
    let folded = signed_volume(cloth.frame(cloth.frames() - 1).unwrap(), &tris);
    assert!(folded < v, "an empty cloth ball holds less ({folded} vs {v})");
    // The same bake twice is the same cache.
    let (again, _, _) = drop_ball(ClothSettings::soft());
    assert_eq!(again.checksum(), soft.checksum());
}

#[test]
fn inflating_a_soft_ball_makes_it_bigger_and_settings_are_repaired() {
    let (big, tris, rest) = drop_ball(ClothSettings { inflate: 1.5, gravity: [0.0; 3], ..ClothSettings::soft() });
    let v = signed_volume(big.frame(big.frames() - 1).unwrap(), &tris);
    assert!(v > 1.2 * rest, "inflated to {}%", v / rest * 100.0);
    let mut s = ClothSettings { volume: f32::NAN, shape: 4.0, inflate: -1.0, ..ClothSettings::soft() };
    s.sanitize();
    assert_eq!((s.volume, s.shape, s.inflate), (0.0, 1.0, 0.1));
    // Plain cloth settings still read and write without the soft fields.
    let json = serde_json::to_string(&ClothSettings::default()).unwrap();
    assert!(!json.contains("volume") && !json.contains("inflate"));
}
