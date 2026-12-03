//! Live detail with collapses and flips through the document: one undo step per stroke, exact
//! undo and redo, bit-exact journal replay, and Collapse to This Level for detail levels.

use glam::Vec3;
use modelcraft_scene::ObjectId;
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Stroke};

use crate::{Command, DetailOp, Document};

fn ball(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0]
}

fn live(edge: f32, collapse: bool) -> BrushSettings {
    let mut b = BrushSettings::new(BrushKind::Draw, 0.4);
    b.strength = 0.2;
    b.live_detail = Some(edge);
    b.live_collapse = collapse;
    b
}

fn dabs(from: Vec3, n: usize) -> Vec<Dab> {
    (0..n)
        .map(|i| {
            let c = (from + Vec3::new(0.0, 0.0, i as f32 * 0.02)).normalize();
            Dab { center: c, view_dir: -c, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }
        })
        .collect()
}

type Snapshot = (Vec<Vec3>, Vec<f32>, Vec<[u32; 3]>);

fn snapshot(d: &Document) -> Snapshot {
    let s = &d.sculpt.as_ref().unwrap().mesh;
    (s.positions.clone(), s.mask.clone(), s.triangles().to_vec())
}

fn live_triangles(d: &Document) -> usize {
    d.sculpt.as_ref().unwrap().mesh.live_triangle_count()
}

#[test]
fn a_stroke_that_splits_collapses_and_flips_undoes_redoes_and_replays_exactly() {
    let dir = std::env::temp_dir().join(format!("mc-engine-{}-live-tidy", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("tidy.modelcraft");
    let mut d = Document::new();
    let id = ball(&mut d);
    d.save_as(&p).unwrap();
    d.execute(Command::BeginSculpt { id }).unwrap();
    // A fine stroke splits; a coarser one across it collapses, flips, and splits at its rim.
    d.execute(Command::SculptStroke { id, stroke: Stroke { brush: live(0.02, false), dabs: dabs(Vec3::Y, 6) } }).unwrap();
    let (after_fine, fine_count) = (snapshot(&d), live_triangles(&d));
    d.execute(Command::SculptStroke { id, stroke: Stroke { brush: live(0.12, true), dabs: dabs(Vec3::new(0.1, 1.0, 0.0), 6) } }).unwrap();
    let (after, count) = (snapshot(&d), live_triangles(&d));
    assert!(count < fine_count, "the coarser stroke collapsed: {fine_count} -> {count}");
    assert!(after.2.len() > count, "collapsed slots are kept, so indices never move");
    // The object evaluates to the triangles that show, every vertex kept.
    d.sync_sculpt();
    let m = d.eval.evaluate(&d.scene, id);
    assert!(m.errors.is_empty(), "{:?}", m.errors);
    assert_eq!((m.mesh.vertex_count(), m.mesh.triangle_count()), (after.0.len(), count));
    assert!(m.mesh.validate().is_ok());
    // A crash now: the journal replays both strokes to the same mesh, bit for bit.
    let mut r = Document::open(&p).unwrap();
    assert!(r.recover().unwrap() > 0);
    r.ensure_session(id).unwrap();
    assert_eq!(snapshot(&r), after);
    // The stroke is one undo step: exactly back, exactly forward.
    d.execute(Command::Undo).unwrap();
    assert_eq!(snapshot(&d), after_fine);
    assert_eq!(live_triangles(&d), fine_count);
    d.execute(Command::Redo).unwrap();
    assert_eq!(snapshot(&d), after);
    // Saved and opened again, the collapsed triangles stay out and the vertices line up.
    d.save_as(&p).unwrap();
    let mut r = Document::open(&p).unwrap();
    assert_eq!(r.eval.evaluate(&r.scene, id).mesh.triangle_count(), count);
    r.ensure_session(id).unwrap();
    assert_eq!(r.sculpt.as_ref().unwrap().mesh.positions, after.0);
    assert_eq!(live_triangles(&r), count);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn collapse_to_this_level_lets_live_detail_work_and_undoes() {
    let mut d = Document::new();
    let id = ball(&mut d);
    d.execute(Command::BeginSculpt { id }).unwrap();
    d.execute(Command::SculptDetail { id, op: DetailOp::Up }).unwrap();
    let shown = d.sculpt.as_ref().unwrap().mesh.positions.clone();
    let stroke = Stroke { brush: live(0.03, true), dabs: dabs(Vec3::Y, 3) };
    // Refused while there are levels, with the way out in the message.
    let why = d.live_detail_blocked(id).unwrap();
    assert!(why.contains("Collapse to This Level"), "{why}");
    assert!(d.execute(Command::SculptStroke { id, stroke: stroke.clone() }).is_err());
    d.execute(Command::SculptDetail { id, op: DetailOp::Flatten }).unwrap();
    assert!(d.live_detail_blocked(id).is_none());
    let layer = d.sculpt_layer(id).unwrap();
    assert_eq!((layer.level, layer.finer.len()), (0, 0));
    assert!(layer.topology.is_some(), "the level shown is now the mesh being sculpted");
    assert_eq!(d.sculpt.as_ref().unwrap().mesh.positions, shown, "nothing moved");
    d.execute(Command::SculptStroke { id, stroke }).unwrap();
    assert!(d.sculpt.as_ref().unwrap().mesh.topology_changed());
    // Undoing the stroke keeps the collapsed level as the mesh.
    d.execute(Command::Undo).unwrap();
    d.sync_sculpt();
    assert!(d.sculpt_layer(id).unwrap().topology.is_some());
    assert_eq!(d.sculpt.as_ref().unwrap().mesh.positions, shown);
    // Undoing the collapse brings the levels back; with one level there is nothing to collapse.
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.sculpt_layer(id).unwrap().level, 1);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.sculpt_layer(id).unwrap().level, 0);
    assert!(d.execute(Command::SculptDetail { id, op: DetailOp::Flatten }).is_err());
    // The command keeps its JSON form.
    let j = serde_json::to_string(&Command::SculptDetail { id, op: DetailOp::Flatten }).unwrap();
    assert!(j.contains("\"flatten\""), "{j}");
}
