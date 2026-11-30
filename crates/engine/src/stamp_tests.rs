//! Imported sculpt stamp pictures: the commands, undo, the cap, and strokes that name them.

use glam::Vec3;
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Falloff, Stamp, StampPicture, Stroke};

use crate::{Command, Document};
use modelcraft_scene::ObjectId;

fn half_picture() -> StampPicture {
    let values: Vec<f32> = (0..32 * 32).map(|i| if i % 32 < 16 { 1.0 } else { 0.0 }).collect();
    StampPicture::from_gray("half", 32, 32, &values, 32).unwrap()
}

fn add(d: &mut Document, p: &StampPicture) -> Result<crate::Outcome, crate::EngineError> {
    d.execute(Command::AddStampPicture { name: p.name.clone(), side: p.side, pixels: p.pixels.clone() })
}

fn stroke(id: u32) -> Stroke {
    let mut brush = BrushSettings::new(BrushKind::Draw, 0.6);
    brush.falloff = Falloff::Constant;
    brush.stamp = Stamp::Picture { id, turn: 0.0 };
    Stroke { brush, dabs: vec![Dab { center: Vec3::Z, view_dir: -Vec3::Z, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }; 3] }
}

fn ball(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0]
}

#[test]
fn pictures_are_added_once_undone_and_capped() {
    let mut d = Document::new();
    let p = half_picture();
    add(&mut d, &p).unwrap();
    assert_eq!(d.scene.stamps.len(), 1);
    assert_eq!(d.scene.stamps[0].id, p.id);
    // The same picture again only renames it.
    d.execute(Command::AddStampPicture { name: "renamed".into(), side: p.side, pixels: p.pixels.clone() }).unwrap();
    assert_eq!(d.scene.stamps.len(), 1);
    assert_eq!(d.scene.stamps[0].name, "renamed");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.stamps[0].name, "half");
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.stamps.is_empty());
    d.execute(Command::Redo).unwrap();
    assert_eq!(d.scene.stamps.len(), 1);
    // Bad pictures are refused and leave nothing behind.
    let undo = d.undo.len();
    assert!(d.execute(Command::AddStampPicture { name: "x".into(), side: 2, pixels: vec![0; 4] }).is_err());
    assert!(d.execute(Command::AddStampPicture { name: "x".into(), side: 8, pixels: vec![0; 10] }).is_err());
    assert!(d.execute(Command::RemoveStampPicture { id: p.id.wrapping_add(1) }).is_err());
    assert_eq!(d.undo.len(), undo);
    // The cap.
    for k in 1..modelcraft_sculpt::alpha::MAX_PICTURES {
        let mut px = vec![0u8; 16];
        px[0] = k as u8;
        px[1] = (k >> 8) as u8;
        d.execute(Command::AddStampPicture { name: format!("p{k}"), side: 4, pixels: px }).unwrap();
    }
    assert_eq!(d.scene.stamps.len(), modelcraft_sculpt::alpha::MAX_PICTURES);
    assert!(d.execute(Command::AddStampPicture { name: "one more".into(), side: 4, pixels: vec![9; 16] }).is_err());
    d.execute(Command::RemoveStampPicture { id: p.id }).unwrap();
    assert!(!d.scene.stamps.iter().any(|s| s.id == p.id));
}

#[test]
fn a_stroke_naming_a_picture_replays_from_the_journal_and_survives_a_save() {
    let dir = std::env::temp_dir().join(format!("mc-engine-stamp-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = half_picture();
    let mut d = Document::new();
    let id = ball(&mut d);
    add(&mut d, &p).unwrap();
    d.execute(Command::BeginSculpt { id }).unwrap();
    let before = d.sculpt.as_ref().unwrap().mesh.positions.clone();
    d.execute(Command::SculptStroke { id, stroke: stroke(p.id) }).unwrap();
    let after = d.sculpt.as_ref().unwrap().mesh.positions.clone();
    let moved = |side: f32| after.iter().zip(&before).filter(|(a, b)| a.distance(**b) > 1e-5 && b.x * side > 0.1).count();
    assert!((moved(1.0) == 0) != (moved(-1.0) == 0), "the picture leaves one half of the dab alone");
    // Replaying the same commands in a fresh document gives the same vertices.
    let mut e = Document::new();
    let id2 = ball(&mut e);
    add(&mut e, &p).unwrap();
    e.execute(Command::BeginSculpt { id: id2 }).unwrap();
    e.execute(Command::SculptStroke { id: id2, stroke: stroke(p.id) }).unwrap();
    assert_eq!(e.sculpt.as_ref().unwrap().mesh.positions, after);
    // The pictures are saved with the project.
    let path = dir.join("stamps.modelcraft");
    d.execute(Command::EndSculpt).unwrap();
    d.save_as(&path).unwrap();
    let back = Document::open(&path).unwrap();
    assert_eq!(*back.scene.stamps, *d.scene.stamps);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stamp_commands_round_trip_as_json() {
    let c = Command::AddStampPicture { name: "n".into(), side: 4, pixels: vec![1; 16] };
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains("\"cmd\":\"add_stamp_picture\""), "{j}");
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
    let s: Stamp = serde_json::from_str(r#"{"kind":"picture","id":7,"turn":0.5}"#).unwrap();
    assert_eq!(s, Stamp::Picture { id: 7, turn: 0.5 });
}
