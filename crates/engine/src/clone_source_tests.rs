//! Clone generators take any object that makes geometry as their source (a spline generator
//! among them) and lay clones along a spline object with the Spline layout.

use glam::Vec3;
use modelcraft_scene::{Cloner, ObjectKind, Scene, Transform};

use crate::spline::SplineCommand as S;
use crate::{Command, Document};

fn spline(d: &mut Document, kind: &str) -> modelcraft_scene::ObjectId {
    d.execute(Command::Spline(S::Add { kind: kind.into(), parent: None, name: None })).unwrap().created[0]
}

#[test]
fn a_spline_generator_is_cloned_without_baking_it_first() {
    let mut d = Document::new();
    let revolve = d.execute(Command::Spline(S::AddGenerator { kind: "revolve".into(), inputs: vec![] })).unwrap().created[0];
    let source_tris = d.eval.evaluate(&d.scene, revolve).mesh.triangulate().0.len();
    assert!(source_tris > 0, "the revolve makes a surface");
    let g = d.execute(Command::AddCloner { kind: "grid".into(), input: Some(revolve) }).unwrap().created[0];
    assert_eq!(d.scene.get(revolve).unwrap().parent, Some(g));
    let inst = d.eval.evaluate(&d.scene, g).instances.unwrap();
    assert_eq!(inst.clones.len(), 16);
    assert_eq!(inst.source.triangulate().0.len(), source_tris, "each clone is the generated surface");
    // One undo step puts the generator back where it was.
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.get(revolve).unwrap().parent, None);
    assert!(d.scene.get(g).is_none());
    // Something that makes no geometry is still refused, with the reason.
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    let err = d.execute(Command::AddCloner { kind: "grid".into(), input: Some(group) }).unwrap_err().to_string();
    assert!(err.contains("makes geometry"), "{err}");
}

#[test]
fn the_spline_layout_follows_a_spline_given_as_input_and_its_moves() {
    let mut d = Document::new();
    let circle = spline(&mut d, "circle");
    // A spline given to the Spline layout is the path; a small cube is made as the source.
    let g = d.execute(Command::AddCloner { kind: "spline".into(), input: Some(circle) }).unwrap().created[0];
    assert!(matches!(d.scene.get(g).unwrap().kind, ObjectKind::Cloner { target: Some(t), .. } if t == circle));
    assert_eq!(d.scene.get(circle).unwrap().parent, None, "the path stays where it was");
    assert_eq!(d.scene.children(g).len(), 1, "a default source is made");
    let inst = d.eval.evaluate(&d.scene, g).instances.unwrap();
    assert_eq!(inst.clones.len(), 10);
    assert!(inst.clones.instances.iter().all(|c| c.matrix.w_axis.truncate().length() > 0.1), "on the circle");
    // Moving the spline moves the clones with it.
    let before: Vec<Vec3> = inst.clones.instances.iter().map(|c| c.matrix.w_axis.truncate()).collect();
    let t = Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..d.scene.get(circle).unwrap().transform };
    d.execute(Command::SetTransform { id: circle, transform: t }).unwrap();
    let inst = d.eval.evaluate(&d.scene, g).instances.unwrap();
    for (c, b) in inst.clones.instances.iter().zip(&before) {
        assert!((c.matrix.w_axis.truncate() - *b - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-3, "the clones moved with the spline");
    }
    // The Spline layout refuses a mesh as its path.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let c = Cloner::default_of("spline").unwrap();
    let err = d.execute(Command::SetCloner { id: g, cloner: c, target: Some(cube) }).unwrap_err().to_string();
    assert!(err.contains("spline"), "{err}");
    // Without a path it says what it needs.
    let out = d.execute(Command::SetCloner { id: g, cloner: c, target: None }).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("spline object")), "{:?}", out.warnings);
    // Through JSON, the layout and its path come back.
    d.execute(Command::Undo).unwrap();
    let json = serde_json::to_string(&d.scene).unwrap();
    let back: Scene = serde_json::from_str::<Scene>(&json).unwrap().repaired().unwrap();
    assert_eq!(back.get(g).unwrap().kind, d.scene.get(g).unwrap().kind);
    let cmd: Command = serde_json::from_str(r#"{"cmd":"add_cloner","kind":"spline"}"#).unwrap();
    assert!(d.execute(cmd).is_ok());
}
