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

/// An archive with a transform moving along X and a quad whose points rise, five samples at
/// 24 fps from frame 1.
fn animated_archive() -> Vec<u8> {
    let quad = |lift: f32| vec![[0.0, lift, 0.0], [1.0, lift, 0.0], [1.0, lift, 1.0], [0.0, lift, 1.0]];
    let translate = |x: f64| [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 0.0, 0.0, 1.0];
    let mesh = craft_abc::Object {
        name: "PlaneShape".into(),
        node: craft_abc::Node::Mesh(craft_abc::Mesh {
            face_counts: vec![4],
            face_indices: vec![0, 3, 2, 1],
            positions: (0..5).map(|k| quad(k as f32)).collect(),
            uvs: None,
            normals: None,
        }),
        children: vec![],
    };
    let xf = craft_abc::Object {
        name: "Plane".into(),
        node: craft_abc::Node::Xform(craft_abc::Xform { matrices: (0..5).map(|k| translate(f64::from(k) * 2.0)).collect(), inherits: true }),
        children: vec![mesh],
    };
    let a = craft_abc::Archive { application: "Test".into(), fps: 24.0, start: 1.0 / 24.0, objects: vec![xf] };
    craft_abc::write(&a, &craft_abc::Limits::default()).unwrap()
}

#[test]
fn an_animated_alembic_cache_plays_through_the_timeline() {
    let t = dir("cache-in");
    let path = t.join("anim.abc");
    std::fs::write(&path, animated_archive()).unwrap();
    let mut d = Document::new();
    d.scene.anim.time.fps = 24.0;
    let out = d.execute(Command::Import { path: path.display().to_string(), up: Default::default(), scale: None }).unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let find = |d: &Document, kind: &str| d.scene.objects().iter().find(|o| o.kind.type_name() == kind).map(|o| o.id);
    let mesh = find(&d, "Mesh").unwrap();
    let cache = find(&d, "Simulation").expect("the moving points became a cache");
    assert_eq!(d.scene.get(cache).unwrap().parent, Some(mesh));
    let plane = d.scene.get(mesh).unwrap().parent.unwrap();
    assert!(d.scene.anim.time.end >= 5.0, "the playback range covers the cache");
    for k in 0..5 {
        d.scene.set_frame(1.0 + f64::from(k));
        let points = d.eval.evaluate(&d.scene, mesh).mesh.positions().to_vec();
        assert!(points.iter().all(|p| (p.y - k as f32).abs() < 1e-4), "frame {}: {points:?}", 1 + k);
        let x = d.scene.get(plane).unwrap().transform.translation.x;
        assert!((x - 2.0 * k as f32).abs() < 1e-4, "frame {}: x = {x}", 1 + k);
    }
    // Imported with a conversion, the objects keep their first sample and say why.
    let mut e = Document::new();
    let out = e
        .execute(Command::Import { path: path.display().to_string(), up: modelcraft_formats::exchange::Up::Z, scale: None })
        .unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("converts axes or units")), "{:?}", out.warnings);
    assert!(e.scene.objects().iter().all(|o| o.kind.type_name() != "Simulation"));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn an_imported_alembic_cache_keeps_its_undo_history_across_save_and_open() {
    let t = dir("cache-history");
    let path = t.join("anim.abc");
    std::fs::write(&path, animated_archive()).unwrap();
    let mut d = Document::new();
    d.execute(Command::Import { path: path.display().to_string(), up: Default::default(), scale: None }).unwrap();
    let project = t.join("scene.modelcraft");
    d.save_as(&project).unwrap();
    let back = Document::open(&project).unwrap();
    assert_eq!(back.history_note.as_deref(), Some("Restored 1 undo steps from the last session."), "{:?}", back.history_note);
    std::fs::remove_dir_all(&t).ok();
}
