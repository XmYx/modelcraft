//! The morph target and the Restore brush: store, clear, switch, undo, saving, detail levels and
//! replay.

use glam::Vec3;
use modelcraft_scene::ObjectId;
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Stroke};

use crate::{Command, DetailOp, Document, MorphOp};

fn ball(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0]
}

fn stroke(kind: BrushKind, strength: f32) -> Stroke {
    let mut brush = BrushSettings::new(kind, 0.5);
    brush.strength = strength;
    Stroke { brush, dabs: vec![Dab { center: Vec3::Y, view_dir: -Vec3::Y, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }; 8] }
}

fn positions(d: &Document) -> Vec<Vec3> {
    d.sculpt.as_ref().unwrap().mesh.positions.clone()
}

fn far(a: &[Vec3], b: &[Vec3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

fn morph(id: ObjectId, op: MorphOp) -> Command {
    Command::SculptMorph { id, op }
}

#[test]
fn store_sculpt_restore_switch_and_undo() {
    let mut d = Document::new();
    let id = ball(&mut d);
    d.execute(Command::BeginSculpt { id }).unwrap();
    assert!(d.execute(morph(id, MorphOp::Clear)).is_err(), "nothing to clear");
    assert!(d.execute(morph(id, MorphOp::Switch)).is_err(), "nothing to switch with");
    let start = positions(&d);
    d.execute(morph(id, MorphOp::Store)).unwrap();
    assert!(d.sculpt.as_ref().unwrap().mesh.has_morph());
    d.execute(Command::SculptStroke { id, stroke: stroke(BrushKind::Draw, 0.6) }).unwrap();
    let bumped = positions(&d);
    assert!(far(&bumped, &start) > 1e-3);
    d.execute(Command::SculptStroke { id, stroke: stroke(BrushKind::Restore, 1.0) }).unwrap();
    assert!(far(&positions(&d), &start) < far(&bumped, &start) * 0.5, "restore went back towards the target");
    // Switch swaps the current shape and the target, and back.
    let now = positions(&d);
    d.execute(morph(id, MorphOp::Switch)).unwrap();
    assert!(far(&positions(&d), &start) < 1e-6);
    d.execute(morph(id, MorphOp::Switch)).unwrap();
    assert!(far(&positions(&d), &now) < 1e-6);
    // Undo takes back the switches, then the strokes, then the store.
    for _ in 0..2 {
        d.execute(Command::Undo).unwrap();
    }
    assert!(far(&positions(&d), &now) < 1e-6);
    d.execute(morph(id, MorphOp::Clear)).unwrap();
    assert!(!d.sculpt.as_ref().unwrap().mesh.has_morph());
    d.execute(Command::Undo).unwrap();
    assert!(d.sculpt.as_ref().unwrap().mesh.has_morph());
}

#[test]
fn the_target_is_saved_and_dropped_by_a_detail_level_change() {
    let dir = std::env::temp_dir().join(format!("mc-engine-morph-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mut d = Document::new();
    let id = ball(&mut d);
    d.execute(Command::BeginSculpt { id }).unwrap();
    d.execute(morph(id, MorphOp::Store)).unwrap();
    let target = positions(&d);
    d.execute(Command::SculptStroke { id, stroke: stroke(BrushKind::Draw, 0.6) }).unwrap();
    let path = dir.join("morph.modelcraft");
    d.save_as(&path).unwrap();
    let mut back = Document::open(&path).unwrap();
    assert_eq!(*back.sculpt_layer(id).unwrap().morph, target);
    back.execute(Command::BeginSculpt { id }).unwrap();
    back.execute(Command::SculptStroke { id, stroke: stroke(BrushKind::Restore, 1.0) }).unwrap();
    assert!(far(&positions(&back), &target) < far(&positions(&d), &target));
    // A detail level has other vertices: the target goes.
    back.execute(Command::SculptDetail { id, op: DetailOp::Up }).unwrap();
    assert!(back.sculpt_layer(id).unwrap().morph.is_empty());
    assert!(!back.sculpt.as_ref().unwrap().mesh.has_morph());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn morph_commands_round_trip_as_json() {
    let c = morph(ObjectId(3), MorphOp::Switch);
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains("\"cmd\":\"sculpt_morph\"") && j.contains("\"switch\""), "{j}");
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
}

#[test]
fn sculpted_offsets_give_the_smooth_level_and_what_was_sculpted_on_it() {
    let mut d = Document::new();
    let id = ball(&mut d);
    assert!(d.sculpted_offsets(id).is_err(), "no sculpt layer yet");
    d.execute(Command::BeginSculpt { id }).unwrap();
    d.execute(Command::SculptDetail { id, op: DetailOp::Up }).unwrap();
    let (smooth, sculpted) = d.sculpted_offsets(id).unwrap();
    assert_eq!(sculpted.len(), smooth.vertex_count());
    assert!(smooth.has_uvs(), "the subdivided surface keeps the UVs");
    assert!(far(smooth.positions(), &sculpted) < 1e-5, "nothing sculpted yet");
    d.execute(Command::SculptStroke { id, stroke: stroke(BrushKind::Draw, 0.6) }).unwrap();
    let (smooth, sculpted) = d.sculpted_offsets(id).unwrap();
    assert!(far(smooth.positions(), &sculpted) > 0.01, "the stroke shows as offsets");
    assert_eq!(*sculpted, positions(&d));
}
