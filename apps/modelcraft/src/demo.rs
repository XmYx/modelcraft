//! Built-in demo scenes (written by hand for this project; no reference-app content).

use glam::{Quat, Vec3};
use modelcraft_engine::scene::{DisplayMode, ObjectId, StepOp, Tag, Transform};
use modelcraft_engine::sculpt::{BrushKind, BrushSettings, Dab, Stroke};
use modelcraft_engine::{Command, Document};

fn add(doc: &mut Document, cmd: Command) -> Option<ObjectId> {
    doc.execute(cmd).ok().and_then(|o| o.created.first().copied())
}

/// Puts tags on a demo object as part of building the scene (no undo step), so the Scene panel's
/// tag column shows what tags look like on first sight.
fn tag(doc: &mut Document, id: ObjectId, tags: &[Tag]) {
    if let Ok(o) = doc.scene.edit(id) {
        o.tags.extend(tags.iter().cloned());
    }
}

fn place(doc: &mut Document, id: ObjectId, t: Vec3, r: Quat) {
    let transform = Transform { translation: t, rotation: r, scale: Vec3::ONE };
    let _ = doc.execute(Command::SetTransform { id, transform });
}

/// A small modeling scene: a box built up through history steps inside a smooth cage, a twisted
/// torus and a cylinder. Returns the object to select.
pub fn model(doc: &mut Document) -> Option<ObjectId> {
    let cube = add(doc, Command::AddPrimitive { kind: "cube".into(), name: Some("Body".into()), parent: None })?;
    // Top face (index 2) up, inset, then pushed back in; a bevel along the bottom ring.
    for op in [
        StepOp::extrude(vec![2], 0.8),
        StepOp::Inset { faces: vec![2], amount: 0.35 },
        StepOp::extrude(vec![2], -0.5),
        StepOp::loop_cut(0, 1),
        StepOp::bevel(vec![1, 5], 0.12),
    ] {
        let _ = doc.execute(Command::AddStep { id: cube, op });
    }
    tag(doc, cube, &[Tag::Smoothing { angle: 35.0 }, Tag::Protection { position: false, rotation: true, scale: true }]);
    let cage = add(doc, Command::AddSmoothCage { input: Some(cube), levels: 2 });
    if let Some(c) = cage {
        let _ = doc.execute(Command::Rename { id: c, name: "Smooth cage".into() });
        place(doc, c, Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY);
    }
    if let Some(t) = add(doc, Command::AddPrimitive { kind: "torus".into(), name: None, parent: None }) {
        place(doc, t, Vec3::new(3.2, 0.5, -0.5), Quat::from_rotation_x(0.5));
        let _ = doc.execute(Command::AddDeformer { kind: "twist".into(), target: t });
        tag(doc, t, &[Tag::Display { mode: DisplayMode::Wireframe }]);
    }
    if let Some(c) = add(doc, Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None }) {
        place(doc, c, Vec3::new(-3.0, 1.0, 0.5), Quat::IDENTITY);
        let _ = doc.execute(Command::AddStep { id: c, op: StepOp::Inset { faces: vec![25], amount: 0.3 } });
        let _ = doc.execute(Command::AddStep { id: c, op: StepOp::extrude(vec![25], 0.6) });
        let matte = Tag::Render { visible: true, camera: true, reflections: true, shadows: true, matte: true, object_id: 0 };
        tag(doc, c, &[matte]);
    }
    Some(cube)
}

/// A dense quad sphere with a few symmetric strokes. `segments` sets the density
/// (6 × segments² quads: 410 gives about one million).
pub fn sculpt(doc: &mut Document, segments: u32) -> Option<ObjectId> {
    let id = add(doc, Command::AddPrimitive { kind: "round_cube".into(), name: Some("Head".into()), parent: None })?;
    let primitive = modelcraft_engine::ops::primitives::Primitive::RoundCube { radius: 1.2, segments: segments.clamp(4, 1024) };
    let _ = doc.execute(Command::SetPrimitive { id, primitive });
    let _ = doc.execute(Command::BeginSculpt { id });
    let stroke = |kind: BrushKind, radius: f32, strength: f32, sym: bool, pts: &[Vec3]| {
        let mut b = BrushSettings::new(kind, radius);
        b.strength = strength;
        b.symmetry.x = sym;
        let mut dabs = Vec::new();
        for w in pts.windows(2) {
            if let [a, c] = w {
                for i in 0..8 {
                    let p = a.lerp(*c, i as f32 / 8.0).normalize() * 1.2;
                    dabs.push(Dab { center: p, view_dir: -p.normalize(), pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
                }
            }
        }
        Stroke { brush: b, dabs }
    };
    let v = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let strokes = [
        // Brow ridge, eye sockets, nose, cheeks, a crease for the mouth.
        stroke(BrushKind::Clay, 0.28, 0.8, true, &[v(0.05, 0.35, 1.0), v(0.35, 0.38, 0.9), v(0.6, 0.3, 0.7)]),
        stroke(BrushKind::Draw, 0.22, 0.7, true, &[v(0.35, 0.12, 1.0), v(0.36, 0.1, 1.0)]),
        stroke(BrushKind::Inflate, 0.2, 0.6, false, &[v(0.0, 0.05, 1.0), v(0.0, -0.25, 1.0)]),
        stroke(BrushKind::Clay, 0.35, 0.5, true, &[v(0.45, -0.25, 0.9), v(0.6, -0.35, 0.7)]),
        stroke(BrushKind::Crease, 0.12, 0.8, true, &[v(0.0, -0.55, 1.0), v(0.3, -0.5, 0.95)]),
        stroke(BrushKind::Pinch, 0.15, 0.5, true, &[v(0.0, -0.55, 1.0), v(0.28, -0.5, 0.95)]),
        stroke(BrushKind::Smooth, 0.3, 0.4, true, &[v(0.3, 0.0, 1.0), v(0.5, -0.2, 0.9)]),
        stroke(BrushKind::Draw, 0.5, 0.4, true, &[v(0.9, 0.2, 0.0), v(0.95, 0.0, -0.2)]),
    ];
    // Stand the head on the ground grid.
    place(doc, id, Vec3::new(0.0, 1.25, 0.0), Quat::IDENTITY);
    for mut s in strokes {
        // Invert the eye-socket pass.
        if s.brush.kind == BrushKind::Draw && s.brush.radius < 0.25 {
            s.brush.invert = true;
        }
        let _ = doc.execute(Command::SculptStroke { id, stroke: s });
    }
    Some(id)
}

/// Boolean parts: a sculpted rounded box with a sphere added on top and a sphere cutting into its
/// front, live inside a boolean. Returns the cutting sphere, to sculpt.
pub fn boolean_parts(doc: &mut Document) -> Option<ObjectId> {
    use modelcraft_engine::LiveBoolCommand;
    use modelcraft_engine::ops::boolean::BoolOp;
    use modelcraft_engine::ops::primitives::Primitive;
    let part = |doc: &mut Document, name: &str, primitive: Primitive, at: Vec3| {
        let id = add(doc, Command::AddPrimitive { kind: primitive.kind().into(), name: Some(name.into()), parent: None })?;
        let _ = doc.execute(Command::SetPrimitive { id, primitive });
        place(doc, id, at, Quat::IDENTITY);
        let _ = doc.execute(Command::BeginSculpt { id });
        Some(id)
    };
    let body = part(doc, "Body", Primitive::RoundCube { radius: 1.0, segments: 48 }, Vec3::ZERO)?;
    let dab = |c: Vec3| Dab { center: c, view_dir: -c.normalize_or(Vec3::Y), pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 };
    let mut b = BrushSettings::new(BrushKind::Clay, 0.4);
    b.strength = 0.8;
    let _ = doc
        .execute(Command::SculptStroke { id: body, stroke: Stroke { brush: b, dabs: vec![dab(Vec3::new(-0.6, 0.4, 0.6)), dab(Vec3::new(-0.7, 0.0, 0.5))] } });
    let dome = part(doc, "Dome", Primitive::Sphere { radius: 0.55, segments: 48, rings: 24 }, Vec3::new(0.0, 0.95, 0.0))?;
    let cutter = part(doc, "Cutter", Primitive::Sphere { radius: 0.6, segments: 64, rings: 32 }, Vec3::new(0.45, 0.1, 0.85))?;
    let mut b = BrushSettings::new(BrushKind::Inflate, 0.35);
    b.strength = 0.7;
    let _ = doc.execute(Command::SculptStroke { id: cutter, stroke: Stroke { brush: b, dabs: vec![dab(Vec3::new(-0.3, 0.0, -0.5))] } });
    let _ = doc.execute(Command::EndSculpt);
    doc.execute(Command::LiveBool(LiveBoolCommand::Group { ids: vec![body, dome, cutter] })).ok()?;
    let _ = doc.execute(Command::LiveBool(LiveBoolCommand::SetRole { ids: vec![cutter], role: Some(BoolOp::Subtract) }));
    Some(cutter)
}
