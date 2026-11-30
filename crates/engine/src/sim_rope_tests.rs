//! Ropes through commands: an arc spline becomes a rope, is baked, and its drawn points follow
//! the cache on the timeline.

use modelcraft_scene::ObjectKind;
use modelcraft_sim::SimKind;

use crate::sim::SimCommand as S;
use crate::spline::SplineCommand as P;
use crate::{Command, Document};

#[test]
fn an_arc_becomes_a_rope_that_hangs_from_its_start() {
    let mut d = Document::new();
    let arc = d.execute(Command::Spline(P::Add { kind: "arc".into(), parent: None, name: None })).unwrap().created[0];
    let sim = d.execute(Command::Sim(S::Add { mesh: arc, kind: "rope".into() })).unwrap().created[0];
    assert_eq!(d.scene.get(sim).unwrap().name, "Rope");
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(36.0),
        fps: Some(24.0),
        substeps: Some(8),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    d.set_frame(1.0);
    let rest = d.eval.spline(&d.scene, arc).unwrap();
    let first = rest.lines[0].points[0];
    let last_rest = *rest.lines[0].points.last().unwrap();
    d.bake_sim(sim).unwrap();
    assert!(!d.sim_stale(sim));
    d.set_frame(36.0);
    let hung = d.eval.spline(&d.scene, arc).unwrap();
    assert!((hung.lines[0].points[0] - first).length() < 1e-4, "the start is pinned");
    let last = *hung.lines[0].points.last().unwrap();
    assert!(last.y < last_rest.y - 0.5, "the free end fell from {} to {}", last_rest.y, last.y);
    // Back at the start frame the curve is where it was.
    d.set_frame(1.0);
    let again = d.eval.spline(&d.scene, arc).unwrap();
    assert!((*again.lines[0].points.last().unwrap() - last_rest).length() < 1e-4);
    // A rope needs a spline.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(d.execute(Command::Sim(S::Add { mesh: cube, kind: "rope".into() })).is_err());
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    assert!(matches!(s.kind, SimKind::Rope(_)));
}

#[test]
fn a_hair_bake_is_saved_with_the_project_and_comes_back() {
    use crate::hair::HairCommand as H;
    let mut d = Document::new();
    let head = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let hair = d.execute(Command::Hair(H::Add { mesh: head, grow: None, interp: None, name: None })).unwrap().created[0];
    let timing = modelcraft_sim::SimTiming { start_frame: 1.0, end_frame: 6.0, fps: 24.0, substeps: 2 };
    d.execute(Command::Hair(H::SetDynamics { id: hair, dynamics: None, timing: Some(timing), seed: None })).unwrap();
    d.execute(Command::Hair(H::Bake { id: hair })).unwrap();
    let baked = |s: &modelcraft_scene::Scene| match &s.get(hair).unwrap().kind {
        ObjectKind::Hair { hair } => hair.baked.clone(),
        _ => panic!("not hair"),
    };
    let before = baked(&d.scene).expect("baked");
    let bytes = modelcraft_formats::project::to_bytes(&d.scene).unwrap();
    let back = modelcraft_formats::project::from_bytes(&bytes).unwrap();
    let after = baked(&back).expect("the bake came back");
    assert_eq!(after.frames(), before.frames());
    assert_eq!(after.checksum(), before.checksum());
}

#[test]
fn hair_on_a_moving_head_trails_behind_it() {
    use crate::AnimCommand as A;
    use crate::hair::HairCommand as H;
    let mut d = Document::new();
    let head = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let hair = d.execute(Command::Hair(H::Add { mesh: head, grow: None, interp: None, name: None })).unwrap().created[0];
    // The head moves 3 m along +X over half a second; no gravity, so only the motion acts.
    for (f, x) in [(1.0, 0.0), (13.0, 3.0), (24.0, 3.0)] {
        d.execute(Command::Anim(A::SetKey { id: head, path: "translate.x".into(), frame: Some(f), value: Some(x) })).unwrap();
    }
    let still = modelcraft_hair::DynamicsSettings { gravity: glam::Vec3::ZERO, collide: false, ..Default::default() };
    let timing = modelcraft_sim::SimTiming { start_frame: 1.0, end_frame: 13.0, fps: 24.0, substeps: 2 };
    d.execute(Command::Hair(H::SetDynamics { id: hair, dynamics: Some(still), timing: Some(timing), seed: None })).unwrap();
    d.execute(Command::Hair(H::Bake { id: hair })).unwrap();
    let ObjectKind::Hair { hair: data } = &d.scene.get(hair).unwrap().kind else { panic!() };
    let cache = data.baked.clone().unwrap();
    let pps = data.guides.points_per_strand();
    let mean_tip_x = |f: usize| {
        let pts = cache.frame(f).unwrap();
        let rest = data.guides.all_points();
        (0..data.guides.len()).map(|g| pts[g * pps + pps - 1].x - rest[g * pps + pps - 1].x).sum::<f32>() / data.guides.len() as f32
    };
    // While the head speeds up the tips lag behind it (toward -X); they swing as it slows.
    let lag = (1..cache.frames()).map(mean_tip_x).fold(f32::MAX, f32::min);
    assert!(lag < -0.01, "the tips trail behind the moving head: {lag}");
    assert!(mean_tip_x(0).abs() < 1e-5, "at the start they are where they were groomed");
}
