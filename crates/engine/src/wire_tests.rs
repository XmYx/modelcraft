//! The wire deformer through commands: a spline target, binding (one undo step), following the
//! spline when it moves, and the wrinkle and push-sphere deformers added by kind.

use glam::Vec3;
use modelcraft_ops::deform::Deformer;
use modelcraft_scene::{ObjectKind, Transform};

use crate::spline::SplineCommand as S;
use crate::{Command, Document};

#[test]
fn a_bound_wire_pulls_the_mesh_after_its_spline() {
    let mut d = Document::new();
    let plane = d.execute(Command::AddPrimitive { kind: "plane".into(), name: None, parent: None }).unwrap().created[0];
    let circle = d.execute(Command::Spline(S::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    let wire = d.execute(Command::AddDeformer { kind: "wire".into(), target: plane }).unwrap().created[0];
    let rest = d.eval.evaluate(&d.scene, plane).mesh.positions().to_vec();
    // Unbound and without a spline it says what it needs, and binding refuses.
    assert!(d.execute(Command::BindWrap { id: wire }).is_err());
    let w = Deformer::Wire { radius: 2.0, strength: 1.0, rest: None };
    d.execute(Command::SetDeformer { id: wire, deformer: w, limits: None, target: Some(circle), clear_target: false }).unwrap();
    let before = d.undo.len();
    d.execute(Command::BindWrap { id: wire }).unwrap();
    assert_eq!(d.undo.len(), before + 1);
    assert!(matches!(&d.scene.get(wire).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wire { rest: Some(r), .. }, .. } if r.len() > 2));
    // Bound to where it is: nothing moves yet.
    let same = d.eval.evaluate(&d.scene, plane).mesh.positions().to_vec();
    for (a, b) in rest.iter().zip(&same) {
        assert!((*a - *b).length() < 1e-4);
    }
    // Moving the spline up drags the plane's points near it up with it.
    let t = Transform { translation: Vec3::new(0.0, 0.5, 0.0), ..d.scene.get(circle).unwrap().transform };
    d.execute(Command::SetTransform { id: circle, transform: t }).unwrap();
    let moved = d.eval.evaluate(&d.scene, plane).mesh.positions().to_vec();
    assert!(moved.iter().zip(&rest).any(|(m, r)| m.y - r.y > 0.2), "points near the wire follow it");
    assert!(moved.iter().zip(&rest).all(|(m, r)| m.y - r.y <= 0.5 + 1e-4));

    for kind in ["wrinkle", "push_sphere"] {
        let id = d.execute(Command::AddDeformer { kind: kind.into(), target: plane }).unwrap().created[0];
        assert!(matches!(&d.scene.get(id).unwrap().kind, ObjectKind::Deformer { deformer, .. } if deformer.kind() == kind));
    }
}
