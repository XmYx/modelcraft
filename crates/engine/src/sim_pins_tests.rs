//! Pin editing through commands: soft-pin weights set by vertex list and painted by brush dabs
//! (a stroke is one undo step), pins from the sculpt mask, and what is refused.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::cloth::ClothSettings;

use crate::sim::SimCommand as S;
use crate::{Command, Document, MaskOp};

/// A 1 m sheet of 8 × 8 quads at height 1 (81 vertices) with a cloth that does not collide:
/// (mesh, cloth).
fn sheet(d: &mut Document) -> (ObjectId, ObjectId) {
    let mesh = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Sheet".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Plane { width: 1.0, depth: 1.0, segments: 8 } }).unwrap();
    d.execute(Command::SetTransform { id: mesh, transform: Transform { translation: Vec3::new(0.0, 1.0, 0.0), ..Default::default() } }).unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh, kind: "cloth".into() })).unwrap().created[0];
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Cloth(ClothSettings { collide: false, ..ClothSettings::default() }) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(24.0),
        fps: Some(24.0),
        substeps: Some(4),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    (mesh, sim)
}

fn cloth(d: &Document, sim: ObjectId) -> ClothSettings {
    match &d.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Cloth(c) => c.clone(),
            other => panic!("not cloth: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

fn rest(d: &mut Document, mesh: ObjectId) -> Vec<Vec3> {
    d.eval.evaluate(&d.scene, mesh).mesh.positions().to_vec()
}

#[test]
fn pin_weights_set_by_list_hold_the_sheet_where_they_are_firm() {
    let mut d = Document::new();
    let (mesh, sim) = sheet(&mut d);
    let p = rest(&mut d, mesh);
    let low = p.iter().map(|q| q.z).fold(f32::MAX, f32::min);
    let edge: Vec<u32> = p.iter().enumerate().filter(|(_, q)| q.z < low + 1e-3).map(|(i, _)| i as u32).collect();
    assert_eq!(edge.len(), 9);
    let undo = d.undo.len();
    d.execute(Command::Sim(S::PinWeights { id: sim, vertices: edge.clone(), weight: 1.0 })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let c = cloth(&d, sim);
    assert!(edge.iter().all(|v| c.pin_weights[*v as usize] == 1.0));
    d.bake_sim(sim).unwrap();
    d.set_frame(24.0);
    let end = d.eval.evaluate(&d.scene, mesh).mesh.positions().to_vec();
    for v in &edge {
        assert!(end[*v as usize].distance(p[*v as usize]) < 0.02, "vertex {v} is held: {}", end[*v as usize]);
    }
    let far = p.iter().enumerate().max_by(|a, b| a.1.z.total_cmp(&b.1.z)).map(|(i, _)| i).unwrap();
    assert!(end[far].y < p[far].y - 0.2, "the free edge falls");
    // Through JSON; refused: a vertex past the end, a weight that is not a number, not a cloth.
    let j = format!(r#"{{"cmd":"sim","op":"pin_weights","id":{},"vertices":[40],"weight":0.25}}"#, sim.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(cloth(&d, sim).pin_weights[40], 0.25);
    assert!(d.execute(Command::Sim(S::PinWeights { id: sim, vertices: vec![81], weight: 1.0 })).is_err());
    assert!(d.execute(Command::Sim(S::PinWeights { id: sim, vertices: vec![0], weight: f32::NAN })).is_err());
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let body = d.execute(Command::Sim(S::Add { mesh: cube, kind: "rigid_active".into() })).unwrap().created[0];
    assert!(d.execute(Command::Sim(S::PinWeights { id: body, vertices: vec![0], weight: 1.0 })).is_err());
}

#[test]
fn a_brush_stroke_paints_pin_weights_in_one_undo_step_and_erases() {
    let mut d = Document::new();
    let (mesh, sim) = sheet(&mut d);
    let p = rest(&mut d, mesh);
    let dab = |x: f32, value: f32| Command::Sim(S::PaintPins { id: sim, center: [x, 0.0, 0.0], radius: 0.3, value, strength: 1.0 });
    let undo = d.undo.len();
    d.execute(Command::Batch { label: Some("Paint pin weights".into()), commands: vec![dab(-0.2, 1.0), dab(0.0, 1.0), dab(0.2, 1.0)] }).unwrap();
    assert_eq!(d.undo.len(), undo + 1, "a stroke is one undo step");
    let w = cloth(&d, sim).pin_weights;
    let at = |i: usize| w.get(i).copied().unwrap_or(0.0);
    let centre = p.iter().enumerate().min_by(|a, b| a.1.length().total_cmp(&b.1.length())).map(|(i, _)| i).unwrap();
    let corner = p.iter().enumerate().max_by(|a, b| a.1.length().total_cmp(&b.1.length())).map(|(i, _)| i).unwrap();
    assert!((at(centre) - 1.0).abs() < 1e-6, "under the stroke: {}", at(centre));
    assert_eq!(at(corner), 0.0, "out of reach");
    let edge = p.iter().enumerate().find(|(_, q)| q.x.abs() < 1e-3 && (q.z.abs() - 0.25).abs() < 1e-3).map(|(i, _)| i).unwrap();
    assert!(at(edge) > 0.0 && at(edge) < 1.0, "softer toward the edge: {}", at(edge));
    // Painting 0 at half strength takes the centre half way back.
    d.execute(Command::Sim(S::PaintPins { id: sim, center: [0.0, 0.0, 0.0], radius: 0.01, value: 0.0, strength: 0.5 })).unwrap();
    assert!((cloth(&d, sim).pin_weights[centre] - 0.5).abs() < 1e-3);
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    assert!(cloth(&d, sim).pin_weights.is_empty());
    // Refused: a radius of zero and a center that is not a point.
    assert!(d.execute(Command::Sim(S::PaintPins { id: sim, center: [0.0; 3], radius: 0.0, value: 1.0, strength: 1.0 })).is_err());
    assert!(d.execute(Command::Sim(S::PaintPins { id: sim, center: [f32::NAN, 0.0, 0.0], radius: 0.1, value: 1.0, strength: 1.0 })).is_err());
}

#[test]
fn the_sculpt_mask_pins_and_releases_vertices() {
    let mut d = Document::new();
    let (mesh, sim) = sheet(&mut d);
    assert!(d.execute(Command::Sim(S::PinMasked { id: sim, pin: true })).is_err(), "no mask yet");
    d.execute(Command::BeginSculpt { id: mesh }).unwrap();
    d.execute(Command::SculptMask { id: mesh, op: MaskOp::Fill }).unwrap();
    d.execute(Command::EndSculpt).unwrap();
    d.execute(Command::Sim(S::PinMasked { id: sim, pin: true })).unwrap();
    assert_eq!(cloth(&d, sim).pinned.len(), 81);
    d.execute(Command::Sim(S::PinMasked { id: sim, pin: false })).unwrap();
    assert!(cloth(&d, sim).pinned.is_empty());
    let j = format!(r#"{{"cmd":"sim","op":"pin_masked","id":{}}}"#, sim.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(cloth(&d, sim).pinned.len(), 81, "pin defaults to true");
}
