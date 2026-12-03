//! Alembic export: still scenes as one sample, keyed scenes sampled over the playback range.

use crate::{Command, Document};

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("modelcraft-abc-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_keyed_scene_exports_one_sample_per_frame_and_imports_back() {
    let t = dir("keys");
    let mut d = Document::new();
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Box".into()), parent: None }).unwrap().created[0];
    d.scene.set_key(cube, "translate.x", 1.0, Some(0.0)).unwrap();
    d.scene.set_key(cube, "translate.x", 5.0, Some(4.0)).unwrap();
    d.scene.anim.time.start = 1.0;
    d.scene.anim.time.end = 5.0;
    d.scene.anim.time.fps = 25.0;
    d.scene.set_frame(3.0);
    let out = t.join("keys.abc");
    d.export(&out).unwrap();
    assert_eq!(d.scene.anim.frame, 3.0, "exporting does not move the open scene");

    let archive = craft_abc::read(&std::fs::read(&out).unwrap(), &craft_abc::Limits::default()).unwrap();
    assert_eq!(archive.application, "ModelCraft");
    assert!((archive.fps - 25.0).abs() < 1e-9 && (archive.start - 1.0 / 25.0).abs() < 1e-12, "{} {}", archive.fps, archive.start);
    let craft_abc::Node::Xform(x) = &archive.objects[0].node else { panic!("{:?}", archive.objects[0].node) };
    let xs: Vec<f64> = x.matrices.iter().map(|m| m[12]).collect();
    assert_eq!(xs.len(), 5);
    assert!((xs[0] - 0.0).abs() < 1e-6 && (xs[4] - 4.0).abs() < 1e-6, "{xs:?}");
    // The box itself does not change shape: its points are one sample.
    let craft_abc::Node::Mesh(m) = &archive.objects[0].children[0].node else { panic!() };
    assert_eq!((m.positions.len(), m.face_counts.len()), (1, 6));

    // File > Import reads it back as the same box.
    let mut back = Document::new();
    back.execute(Command::Import { path: out.display().to_string(), up: Default::default(), scale: None }).unwrap();
    let meshes = back.scene.objects().iter().filter(|o| matches!(o.kind, modelcraft_scene::ObjectKind::Mesh { .. })).count();
    assert_eq!(meshes, 1);
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_still_scene_is_one_sample() {
    let t = dir("still");
    let mut d = Document::new();
    d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap();
    let out = t.join("still.abc");
    assert!(d.export_report(&out, Default::default()).unwrap().is_empty());
    let archive = craft_abc::read(&std::fs::read(&out).unwrap(), &craft_abc::Limits::default()).unwrap();
    let craft_abc::Node::Xform(x) = &archive.objects[0].node else { panic!() };
    assert_eq!(x.matrices.len(), 1);
    std::fs::remove_dir_all(&t).ok();
}
