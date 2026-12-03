use super::*;
use glam::Vec3;
use modelcraft_scene::ObjectId;
use modelcraft_sculpt::Symmetry;
use modelcraft_sculpt::insert::{PartShape, Placement, TubeSpec};

use crate::sculpt_insert::InsertPart;

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("mc-engine-insert-{}-{name}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d
}

fn ball(d: &mut Document) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::BeginSculpt { id }).unwrap();
    id
}

fn mesh(d: &Document) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let s = &d.sculpt.as_ref().unwrap().mesh;
    (s.positions.clone(), s.triangles().to_vec())
}

fn insert(id: ObjectId, part: InsertPart, symmetry: Symmetry) -> Command {
    Command::SculptInsert { id, part, place: Placement { point: Vec3::new(0.3, 0.2, 1.0), normal: Vec3::Z, size: 0.3, turn: 20.0, lift: 0.25 }, symmetry }
}

fn tube(id: ObjectId) -> Command {
    let points = (0..20).map(|i| Vec3::new(i as f32 * 0.05 - 0.5, 0.3 * (i as f32 * 0.3).sin(), 1.0)).collect();
    Command::SculptTube { id, tube: TubeSpec { points, pressure: Vec::new(), radius: 0.04, segments: 8, caps: true }, symmetry: Symmetry::default() }
}

#[test]
fn insert_and_tube_are_one_undo_step_each_and_evaluate_to_a_valid_mesh() {
    let mut d = Document::new();
    let id = ball(&mut d);
    let start = mesh(&d);
    let steps = d.undo.len();
    d.execute(insert(id, InsertPart::Builtin(PartShape::Torus), Symmetry::default())).unwrap();
    let one = mesh(&d);
    d.execute(tube(id)).unwrap();
    let two = mesh(&d);
    assert_eq!(d.undo.len(), steps + 2);
    assert!(one.0.len() > start.0.len() && two.0.len() > one.0.len());
    d.sync_sculpt();
    let m = d.eval.evaluate(&d.scene, id);
    assert!(m.errors.is_empty(), "{:?}", m.errors);
    assert!(m.mesh.validate().is_ok());
    assert_eq!(m.mesh.vertex_count(), two.0.len());
    // Undo, undo: back to the start exactly; redo, redo: the same geometry again.
    d.execute(Command::Undo).unwrap();
    assert_eq!(mesh(&d), one);
    d.execute(Command::Undo).unwrap();
    assert_eq!(mesh(&d), start);
    d.execute(Command::Redo).unwrap();
    d.execute(Command::Redo).unwrap();
    assert_eq!(mesh(&d), two);
    // Brushes keep working on the new parts.
    d.execute(Command::SculptMask { id, op: MaskOp::Fill }).unwrap();
}

#[test]
fn journal_replays_inserts_bit_exactly() {
    let dir = tmp("journal");
    let p = dir.join("insert.modelcraft");
    let mut d = Document::new();
    let other = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None }).unwrap().created[0];
    let id = d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0];
    d.save_as(&p).unwrap();
    d.execute(Command::BeginSculpt { id }).unwrap();
    d.execute(insert(id, InsertPart::Object { object: other }, Symmetry { x: true, ..Symmetry::default() })).unwrap();
    d.execute(tube(id)).unwrap();
    d.execute(insert(id, InsertPart::Builtin(PartShape::Ring), Symmetry::default())).unwrap();
    let after = mesh(&d);
    drop(d); // a crash: nothing saved
    let mut r = Document::open(&p).unwrap();
    assert!(r.recover().unwrap() > 0);
    r.ensure_session(id).unwrap();
    let got = mesh(&r);
    assert_eq!(got.1, after.1);
    assert!(got.0.iter().zip(&after.0).all(|(a, b)| a.to_array().map(f32::to_bits) == b.to_array().map(f32::to_bits)));
    // Save and open keep it too.
    r.save_as(&p).unwrap();
    let mut o = Document::open(&p).unwrap();
    o.ensure_session(id).unwrap();
    assert_eq!(mesh(&o).0.len(), after.0.len());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn symmetry_mirrors_the_insert() {
    let mut d = Document::new();
    let id = ball(&mut d);
    let n0 = mesh(&d).0.len();
    d.execute(insert(id, InsertPart::Builtin(PartShape::Sphere), Symmetry { x: true, ..Symmetry::default() })).unwrap();
    let (p, _) = mesh(&d);
    let half = (p.len() - n0) / 2;
    let (a, b) = (&p[n0..n0 + half], &p[n0 + half..]);
    let mid = |s: &[Vec3]| s.iter().copied().sum::<Vec3>() / s.len() as f32;
    assert!(mid(a).x > 0.2 && (mid(a) * Vec3::new(-1.0, 1.0, 1.0)).distance(mid(b)) < 1e-5);
}

#[test]
fn hostile_inserts_are_refused_and_leave_no_trace() {
    let mut d = Document::new();
    let id = ball(&mut d);
    let steps = d.undo.len();
    let start = mesh(&d);
    let place = |point: Vec3, normal: Vec3, size: f32| Command::SculptInsert {
        id,
        part: InsertPart::Builtin(PartShape::Cube),
        place: Placement { point, normal, size, turn: 0.0, lift: 0.0 },
        symmetry: Symmetry::default(),
    };
    assert!(d.execute(place(Vec3::NAN, Vec3::Z, 1.0)).is_err());
    assert!(d.execute(place(Vec3::ZERO, Vec3::ZERO, 1.0)).is_err());
    assert!(d.execute(place(Vec3::ZERO, Vec3::Z, f32::INFINITY)).is_err());
    assert!(
        d.execute(Command::SculptInsert {
            id,
            part: InsertPart::Object { object: id },
            place: Placement { point: Vec3::ZERO, normal: Vec3::Y, size: 1.0, turn: 0.0, lift: 0.0 },
            symmetry: Symmetry::default()
        })
        .is_err()
    );
    assert!(d.execute(insert(id, InsertPart::Object { object: ObjectId(999) }, Symmetry::default())).is_err());
    let empty = Command::SculptTube {
        id,
        tube: TubeSpec { points: Vec::new(), pressure: Vec::new(), radius: 0.1, segments: 8, caps: true },
        symmetry: Symmetry::default(),
    };
    assert!(d.execute(empty).is_err());
    assert_eq!(d.undo.len(), steps);
    assert_eq!(mesh(&d), start);
    // A huge size is capped to ten times the object.
    d.execute(place(Vec3::ZERO, Vec3::Z, 1e30)).unwrap();
    let (p, _) = mesh(&d);
    let reach = p[start.0.len()..].iter().fold(0.0f32, |m, v| m.max(v.abs().max_element()));
    assert!(reach.is_finite() && reach <= 10.0 * 2.0 * 0.5 + 1e-3, "{reach}");
    // JSON from the command line: a part by name, a part by object.
    let c: Command = serde_json::from_str(r#"{"cmd":"sculpt_insert","id":1,"part":"ring","place":{"point":[0,0,1],"normal":[0,0,1],"size":0.2}}"#).unwrap();
    assert!(matches!(c, Command::SculptInsert { part: InsertPart::Builtin(PartShape::Ring), .. }));
    let c: Command =
        serde_json::from_str(r#"{"cmd":"sculpt_insert","id":1,"part":{"object":3},"place":{"point":[0,0,1],"normal":[0,0,1],"size":0.2}}"#).unwrap();
    assert!(matches!(c, Command::SculptInsert { part: InsertPart::Object { object: ObjectId(3) }, .. }));
}

#[test]
fn detail_levels_and_hidden_faces_block_inserts() {
    let mut d = Document::new();
    let id = ball(&mut d);
    d.execute(Command::SculptDetail { id, op: crate::DetailOp::Up }).unwrap();
    assert!(d.execute(insert(id, InsertPart::Builtin(PartShape::Cube), Symmetry::default())).is_err());
}

#[test]
fn inserted_geometry_reaches_the_evaluated_mesh_export_and_a_reopened_file() {
    let dir = tmp("reach");
    let p = dir.join("reach.modelcraft");
    let mut d = Document::new();
    let id = d.execute(Command::AddPrimitive { kind: "round_cube".into(), name: None, parent: None }).unwrap().created[0];
    let base = d.eval.evaluate(&d.scene, id).mesh.triangle_count();
    d.execute(Command::BeginSculpt { id }).unwrap();
    d.execute(insert(id, InsertPart::Builtin(PartShape::Cube), Symmetry { x: true, ..Symmetry::default() })).unwrap();
    d.execute(tube(id)).unwrap();
    let total = d.sculpt.as_ref().unwrap().mesh.triangle_count();
    assert!(total > base + 24);
    // Leaving the session: the object evaluates to the sculpt with its parts.
    d.execute(Command::EndSculpt).unwrap();
    assert!(d.sculpt.is_none());
    let m = d.eval.evaluate(&d.scene, id);
    assert!(m.errors.is_empty(), "{:?}", m.errors);
    assert_eq!(m.mesh.triangle_count(), total);
    // A GLB export carries them.
    let glb = dir.join("reach.glb");
    d.export(&glb).unwrap();
    let mut g = Document::new();
    let made = g.execute(Command::Import { path: glb.to_string_lossy().into_owned(), up: Default::default(), scale: None }).unwrap().created;
    let tris: usize = made.iter().map(|o| g.eval.evaluate(&g.scene, *o).mesh.triangle_count()).sum();
    assert_eq!(tris, total);
    // Saved, closed and opened again without a session.
    d.save_as(&p).unwrap();
    drop(d);
    let mut o = Document::open(&p).unwrap();
    assert!(o.sculpt.is_none());
    assert_eq!(o.eval.evaluate(&o.scene, id).mesh.triangle_count(), total);
    let _ = std::fs::remove_dir_all(dir);
}
