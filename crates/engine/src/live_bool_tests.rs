//! Boolean parts: sculpted objects combined live inside a boolean generator.

use glam::{Quat, Vec3};
use modelcraft_ops::boolean::BoolOp;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::generator::{BoolPart, boolean_parts};
use modelcraft_scene::{ObjectId, ObjectKind, PolyMesh, Transform};
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Stroke};

use crate::{Command, Document, LiveBoolCommand};

fn add(d: &mut Document, primitive: Primitive, at: Vec3) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: primitive.kind().into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id, primitive }).unwrap();
    d.execute(Command::SetTransform { id, transform: Transform { translation: at, rotation: Quat::IDENTITY, scale: Vec3::ONE } }).unwrap();
    id
}

fn inflate(at: Vec3, out: Vec3) -> Stroke {
    let brush = BrushSettings::new(BrushKind::Inflate, 0.5);
    Stroke { brush, dabs: vec![Dab { center: at, view_dir: -out, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }] }
}

fn closed(m: &PolyMesh) -> bool {
    m.face_count() > 0 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

fn volume(d: &mut Document, id: ObjectId) -> f64 {
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    modelcraft_ops::remesh::volume(&e.mesh)
}

/// A 2-unit box and a 0.8 sphere sitting on its +X face, both sculpted, the sphere cutting.
fn box_minus_sphere() -> (Document, ObjectId, ObjectId, ObjectId) {
    let mut d = Document::new();
    let cube = add(&mut d, Primitive::Cube { size: Vec3::splat(2.0), segments: 8 }, Vec3::ZERO);
    let ball = add(&mut d, Primitive::Sphere { radius: 0.8, segments: 48, rings: 24 }, Vec3::X);
    // Both are sculpted before they become parts (a stroke well away from where they meet).
    d.execute(Command::BeginSculpt { id: cube }).unwrap();
    d.execute(Command::SculptStroke { id: cube, stroke: inflate(Vec3::new(-1.0, 0.0, 0.0), Vec3::NEG_X) }).unwrap();
    d.execute(Command::BeginSculpt { id: ball }).unwrap();
    d.execute(Command::SculptStroke { id: ball, stroke: inflate(Vec3::new(0.8, 0.0, 0.0), Vec3::X) }).unwrap();
    d.execute(Command::EndSculpt).unwrap();
    let g = d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![cube, ball] })).unwrap().created[0];
    d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![ball], role: Some(BoolOp::Subtract) })).unwrap();
    (d, g, cube, ball)
}

#[test]
fn a_sculpted_sphere_cut_from_a_sculpted_box_leaves_the_right_volume() {
    let (mut d, g, cube, ball) = box_minus_sphere();
    assert_eq!(d.scene.boolean_of(cube), Some(g));
    assert!(d.scene.is_cage_input(ball), "the parts show through the boolean");
    let whole = volume(&mut d, cube);
    let ball_volume = volume(&mut d, ball);
    let cut = volume(&mut d, g);
    // The sphere's centre is on the box's face: about half of it is inside the box.
    let expected = whole - ball_volume * 0.5;
    assert!((cut - expected).abs() < ball_volume * 0.06, "{cut} vs {expected}");
    // As a union the half outside is added instead.
    d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![ball], role: Some(BoolOp::Union) })).unwrap();
    let joined = volume(&mut d, g);
    assert!((joined - (whole + ball_volume * 0.5)).abs() < ball_volume * 0.06, "{joined}");
    // Intersect keeps the half inside.
    d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![ball], role: Some(BoolOp::Intersect) })).unwrap();
    let inside = volume(&mut d, g);
    assert!((inside - ball_volume * 0.5).abs() < ball_volume * 0.06, "{inside}");
    // Each role change is one undo step.
    d.execute(Command::Undo).unwrap();
    assert!((volume(&mut d, g) - joined).abs() < 1e-6);
}

#[test]
fn sculpting_a_part_changes_the_result_when_the_stroke_ends_and_undo_restores_it() {
    let (mut d, g, _, ball) = box_minus_sphere();
    let before = volume(&mut d, g);
    d.execute(Command::BeginSculpt { id: ball }).unwrap();
    let runs = d.eval.runs;
    // An interactive stroke: while it runs the boolean keeps its last result.
    assert!(d.stroke_begin(BrushSettings::new(BrushKind::Inflate, 0.5)));
    d.stroke_dab(Dab { center: Vec3::new(-0.8, 0.0, 0.0), view_dir: Vec3::X, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
    assert!((volume(&mut d, g) - before).abs() < 1e-9, "the last result stays while the stroke runs");
    assert_eq!(d.eval.runs, runs, "nothing re-runs during the stroke");
    d.stroke_end();
    let after = volume(&mut d, g);
    assert!(after < before - 1e-5, "the sphere grew into the box: {after} vs {before}");
    // A stroke sent as a command (a script, the journal) does the same.
    d.execute(Command::SculptStroke { id: ball, stroke: inflate(Vec3::new(-0.8, 0.0, 0.0), Vec3::NEG_X) }).unwrap();
    let again = volume(&mut d, g);
    assert!(again < after - 1e-5, "{again} vs {after}");
    d.execute(Command::Undo).unwrap();
    assert!((volume(&mut d, g) - after).abs() < 1e-6, "undo brings the result back");
    d.execute(Command::Undo).unwrap();
    assert!((volume(&mut d, g) - before).abs() < 1e-6);
    d.execute(Command::Redo).unwrap();
    assert!((volume(&mut d, g) - after).abs() < 1e-6);
}

#[test]
fn make_real_gives_one_closed_mesh_and_keeps_the_parts_hidden() {
    let (mut d, g, cube, ball) = box_minus_sphere();
    d.execute(Command::BeginSculpt { id: ball }).unwrap();
    let shown = volume(&mut d, g);
    let undo = d.undo.len();
    let made = d.execute(Command::LiveBool(LiveBoolCommand::MakeReal { id: ball })).unwrap().created[0];
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    assert!(d.sculpt.is_none(), "the session on a part that is now hidden ends");
    let m = d.eval.evaluate(&d.scene, made).mesh;
    assert!(closed(&m));
    assert_eq!(modelcraft_ops::parts::shells(&m).unwrap().len(), 1, "one piece");
    assert!((modelcraft_ops::remesh::volume(&m) - shown).abs() < 1e-6);
    assert!(matches!(d.scene.get(made).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })));
    assert!(!d.scene.visible(g) && !d.scene.visible(ball));
    assert_eq!(d.scene.boolean_of(cube), Some(g), "the parts are kept");
    // The result can be sculpted at once.
    d.execute(Command::BeginSculpt { id: made }).unwrap();
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(made).is_none() && d.scene.visible(g));
}

#[test]
fn ungroup_puts_the_parts_back_where_they_are() {
    let (mut d, g, cube, ball) = box_minus_sphere();
    let t = Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..Transform::default() };
    d.execute(Command::SetTransform { id: g, transform: t }).unwrap();
    let world = d.scene.world_matrix(ball);
    d.execute(Command::LiveBool(LiveBoolCommand::Ungroup { id: cube })).unwrap();
    assert!(d.scene.get(g).is_none());
    assert_eq!(d.scene.get(ball).and_then(|o| o.parent), None);
    assert!(d.scene.world_matrix(ball).abs_diff_eq(world, 1e-5));
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.boolean_of(ball), Some(g));
}

#[test]
fn open_empty_and_odd_parts_are_refused_or_reported_never_a_crash() {
    let mut d = Document::new();
    let cube = add(&mut d, Primitive::Cube { size: Vec3::splat(2.0), segments: 2 }, Vec3::ZERO);
    let sheet = add(&mut d, Primitive::Plane { width: 1.0, depth: 1.0, segments: 4 }, Vec3::ZERO);
    let err = d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![cube, sheet] })).unwrap_err().to_string();
    assert!(err.contains("Plane") && err.contains("not a closed surface"), "{err}");
    // A part that opens up later (it was put in with the plain boolean) is named in the error.
    let g = d.execute(Command::Procedural(crate::ProceduralCommand::AddGenerator { kind: "boolean".into(), inputs: vec![cube, sheet] })).unwrap().created[0];
    d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![sheet], role: Some(BoolOp::Subtract) })).unwrap();
    let e = d.eval.evaluate(&d.scene, g);
    assert!(e.errors.iter().any(|e| e.message.contains("Plane") && e.message.contains("not a closed surface")), "{:?}", e.errors);
    // Lists that do not make sense.
    let mut d = Document::new();
    let a = add(&mut d, Primitive::Cube { size: Vec3::ONE, segments: 1 }, Vec3::ZERO);
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a] })).is_err());
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a, a] })).is_err());
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a, ObjectId(9999)] })).is_err());
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![], role: None })).is_err());
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::MakeReal { id: a })).is_err());
    assert!(d.execute(Command::LiveBool(LiveBoolCommand::Ungroup { id: a })).is_err());
    // An object with every face deleted.
    let empty = add(&mut d, Primitive::Cube { size: Vec3::ONE, segments: 1 }, Vec3::ZERO);
    d.execute(Command::Rename { id: empty, name: "Nothing".into() }).unwrap();
    d.execute(Command::AddStep { id: empty, op: modelcraft_scene::StepOp::DeleteFaces { faces: (0..6).collect() } }).unwrap();
    let err = d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a, empty] })).unwrap_err().to_string();
    assert!(err.contains("Nothing") && err.contains("no faces"), "{err}");
    // A self-intersecting part (two boxes through each other in one mesh) gives a result or an
    // error, never a crash.
    let mut positions = Vec::new();
    let mut faces = Vec::new();
    for (k, off) in [Vec3::ZERO, Vec3::new(0.4, 0.3, 0.2)].iter().enumerate() {
        let b = modelcraft_ops::primitives::Primitive::Cube { size: Vec3::ONE, segments: 1 }.build().unwrap();
        let base = (k * b.vertex_count()) as u32;
        positions.extend(b.positions().iter().map(|p| (*p + *off).to_array()));
        faces.extend((0..b.face_count() as u32).map(|f| b.face_vertices(f).map(|v| v + base).collect::<Vec<u32>>()));
    }
    let knot = d.execute(Command::AddMesh { name: Some("Knot".into()), parent: None, positions, faces }).unwrap().created[0];
    let g = d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a, knot] })).unwrap().created[0];
    for role in [BoolOp::Subtract, BoolOp::Intersect, BoolOp::Union] {
        d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![knot], role: Some(role) })).unwrap();
        let e = d.eval.evaluate(&d.scene, g);
        assert!(e.errors.iter().all(|e| !e.message.is_empty()));
        if e.errors.is_empty() {
            assert!(closed(&e.mesh) || e.mesh.face_count() == 0);
        }
    }
}

#[test]
fn the_part_function_leaves_out_empty_parts_and_needs_one_that_adds() {
    let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let empty = PolyMesh::default();
    let (m, notes) =
        boolean_parts(&[BoolPart { mesh: &empty, role: BoolOp::Union, name: "Empty" }, BoolPart { mesh: &cube, role: BoolOp::Union, name: "Cube" }]).unwrap();
    assert_eq!(m.face_count(), cube.face_count());
    assert!(notes.iter().any(|n| n.contains("Empty")));
    let err = boolean_parts(&[BoolPart { mesh: &cube, role: BoolOp::Subtract, name: "Cube" }]).unwrap_err().to_string();
    assert!(err.contains("adds"), "{err}");
    // Too many parts.
    let many: Vec<BoolPart<'_>> = (0..17).map(|_| BoolPart { mesh: &cube, role: BoolOp::Union, name: "Cube" }).collect();
    assert!(boolean_parts(&many).is_err());
    // An intersection that misses leaves nothing; a later part that adds brings itself back.
    let mut far = cube.clone();
    far.map_positions(|_, p| p + Vec3::splat(10.0));
    let (m, _) = boolean_parts(&[
        BoolPart { mesh: &cube, role: BoolOp::Union, name: "A" },
        BoolPart { mesh: &far, role: BoolOp::Intersect, name: "B" },
        BoolPart { mesh: &far, role: BoolOp::Union, name: "C" },
    ])
    .unwrap();
    assert!((modelcraft_ops::remesh::volume(&m) - 8.0).abs() < 1e-4, "{}", modelcraft_ops::remesh::volume(&m));
}

#[test]
fn the_commands_read_as_json() {
    let c: Command = serde_json::from_str(r#"{"cmd":"live_bool","op":"set_role","ids":[3],"role":"subtract"}"#).unwrap();
    assert_eq!(c, Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![ObjectId(3)], role: Some(BoolOp::Subtract) }));
    for c in [
        Command::LiveBool(LiveBoolCommand::Group { ids: vec![ObjectId(1), ObjectId(2)] }),
        Command::LiveBool(LiveBoolCommand::Ungroup { id: ObjectId(1) }),
        Command::LiveBool(LiveBoolCommand::MakeReal { id: ObjectId(1) }),
        Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![ObjectId(1)], role: None }),
    ] {
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
    }
}

/// Timings for docs/performance.md: `MODELCRAFT_LIVE_BOOL_BENCH=1 cargo test -p modelcraft-engine
/// live_bool_timings -- --nocapture`.
#[test]
fn live_bool_timings() {
    if std::env::var_os("MODELCRAFT_LIVE_BOOL_BENCH").is_none() {
        return;
    }
    let mut d = Document::new();
    // Two spheres of about 50,000 triangles each (256 × 100), overlapping by a third.
    let a = add(&mut d, Primitive::Sphere { radius: 1.0, segments: 256, rings: 100 }, Vec3::ZERO);
    let b = add(&mut d, Primitive::Sphere { radius: 0.8, segments: 256, rings: 100 }, Vec3::new(1.1, 0.2, 0.1));
    for id in [a, b] {
        d.execute(Command::BeginSculpt { id }).unwrap();
    }
    d.execute(Command::EndSculpt).unwrap();
    let tris = |d: &mut Document, id| d.eval.evaluate(&d.scene, id).mesh.triangle_count();
    let (ta, tb) = (tris(&mut d, a), tris(&mut d, b));
    let t = std::time::Instant::now();
    let g = d.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![a, b] })).unwrap().created[0];
    d.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![b], role: Some(BoolOp::Subtract) })).unwrap();
    let group = t.elapsed();
    let t = std::time::Instant::now();
    let _ = d.eval.evaluate(&d.scene, g);
    let first = t.elapsed();
    let t = std::time::Instant::now();
    let _ = d.eval.evaluate(&d.scene, g);
    let cached = t.elapsed();
    d.execute(Command::BeginSculpt { id: b }).unwrap();
    let mut dab_ms = Vec::new();
    let mut end_ms = Vec::new();
    let mut eval_ms = Vec::new();
    for k in 0..5 {
        d.stroke_begin(BrushSettings::new(BrushKind::Inflate, 0.3));
        for i in 0..30 {
            let y = -0.4 + 0.8 * i as f32 / 29.0;
            let t = std::time::Instant::now();
            d.stroke_dab(Dab { center: Vec3::new(-0.75, y, 0.1 * k as f32), view_dir: Vec3::X, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
            // The viewport draws the boolean every frame during the stroke: the cached result.
            let _ = d.eval.evaluate(&d.scene, g);
            dab_ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        let t = std::time::Instant::now();
        d.stroke_end();
        end_ms.push(t.elapsed().as_secs_f64() * 1e3);
        let t = std::time::Instant::now();
        let e = d.eval.evaluate(&d.scene, g);
        assert!(e.errors.is_empty(), "{:?}", e.errors);
        eval_ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let result = tris(&mut d, g);
    println!(
        "live_bool_timings: parts {ta} + {tb} triangles, result {result}; group + role (union run) {:.1} ms; first subtract {:.1} ms; cached result {:.3} ms; \
         dab + cached draw mean {:.2} ms max {:.2} ms; stroke end (write back) mean {:.2} ms; boolean re-run after a stroke mean {:.1} ms max {:.1} ms",
        group.as_secs_f64() * 1e3,
        first.as_secs_f64() * 1e3,
        cached.as_secs_f64() * 1e3,
        mean(&dab_ms),
        max(&dab_ms),
        mean(&end_ms),
        mean(&eval_ms),
        max(&eval_ms),
    );
}
