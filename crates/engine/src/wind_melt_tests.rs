//! The wind, melt and inflate deformers through commands: added under a mesh, animated by the
//! timeline (wind) or a key (melt), one undo step each.

use modelcraft_ops::deform::Deformer;
use modelcraft_scene::ObjectKind;

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

#[test]
fn wind_follows_the_timeline_and_melt_follows_its_key() {
    let mut d = Document::new();
    let cyl = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None }).unwrap().created[0];
    let rest = d.eval.evaluate(&d.scene, cyl).mesh.positions().to_vec();
    let wind = d.execute(Command::AddDeformer { kind: "wind".into(), target: cyl }).unwrap().created[0];
    assert!(matches!(d.scene.get(wind).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wind { .. }, .. }));
    let fps = d.scene.anim.time.fps;
    d.set_frame(0.0);
    let a = d.eval.evaluate(&d.scene, cyl).mesh.positions().to_vec();
    assert_ne!(a, rest, "the wind moves the mesh");
    // Only the frame changes: the waves move on.
    d.set_frame(fps * 0.25);
    let b = d.eval.evaluate(&d.scene, cyl).mesh.positions().to_vec();
    assert_ne!(a, b, "the wind runs with the time");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.eval.evaluate(&d.scene, cyl).mesh.positions(), &rest[..]);

    let melt = d.execute(Command::AddDeformer { kind: "melt".into(), target: cyl }).unwrap().created[0];
    for (frame, v) in [(0.0, 0.0), (fps, 1.0)] {
        d.execute(Command::Anim(A::SetKey { id: melt, path: "deformer.amount".into(), frame: Some(frame), value: Some(v) })).unwrap();
    }
    let top = |d: &mut Document| d.eval.evaluate(&d.scene, cyl).mesh.positions().iter().map(|p| p.y).fold(f32::MIN, f32::max);
    d.set_frame(0.0);
    let start = top(&mut d);
    d.set_frame(fps);
    assert!(top(&mut d) < start - 0.2, "melted down by the end of the key");

    let inflate = d.execute(Command::AddDeformer { kind: "inflate".into(), target: cyl }).unwrap().created[0];
    assert!(d.scene.attr(inflate, "deformer.amount").is_some_and(|v| (v - 0.1).abs() < 1e-6));
    let json = r#"{"cmd":"add_deformer","kind":"wind","target":1}"#.replace(":1}", &format!(":{}}}", cyl.0));
    assert!(d.execute(serde_json::from_str::<Command>(&json).unwrap()).is_ok());
}
