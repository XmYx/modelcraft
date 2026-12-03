//! File references to USD files stay references in exported USD text, and read back the same.

use std::path::{Path, PathBuf};

use glam::Vec3;
use modelcraft_scene::ObjectKind;

use crate::links::LinkCommand as L;
use crate::usd_refs::relative_asset;
use crate::variants::VariantCommand;
use crate::{Command, Document};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("modelcraft-usd-refs-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cube(d: &mut Document, name: &str) -> modelcraft_scene::ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some(name.into()), parent: None }).unwrap().created[0]
}

fn link(d: &mut Document, path: &Path) -> modelcraft_scene::ObjectId {
    d.execute(Command::Link(L::Add { path: path.display().to_string(), parent: None, up: Default::default(), scale: None, follow: false })).unwrap().created[0]
}

/// The world-space corners of every mesh in the document, lowest and highest.
fn world_bounds(d: &mut Document) -> (Vec3, Vec3, usize) {
    let ids: Vec<_> = d.scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Mesh { .. })).map(|o| o.id).collect();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for id in &ids {
        let m = d.eval.evaluate(&d.scene, *id).mesh;
        let w = d.scene.world_matrix(*id);
        for p in m.positions() {
            let q = w.transform_point3(*p);
            lo = lo.min(q);
            hi = hi.max(q);
        }
    }
    (lo, hi, ids.len())
}

fn import(path: &Path) -> Document {
    let mut d = Document::new();
    d.execute(Command::Import { path: path.display().to_string(), up: Default::default(), scale: None }).unwrap();
    d
}

fn close(a: (Vec3, Vec3, usize), b: (Vec3, Vec3, usize)) -> bool {
    a.2 == b.2 && a.0.abs_diff_eq(b.0, 1e-4) && a.1.abs_diff_eq(b.1, 1e-4)
}

#[test]
fn a_reference_to_a_usd_file_is_written_as_a_reference_and_reads_back_the_same() {
    let t = dir("keep");
    let part = t.join("part.usda");
    let mut p = Document::new();
    let c = cube(&mut p, "Part cube");
    p.scene.edit(c).unwrap().transform.translation = Vec3::new(0.0, 2.0, 0.0);
    p.export(&part).unwrap();

    let mut d = Document::new();
    cube(&mut d, "Extra");
    let g = link(&mut d, &part);
    d.scene.edit(g).unwrap().transform.translation = Vec3::new(5.0, 0.0, 0.0);
    let out = t.join("scene.usda");
    let notes = d.export_report(&out, Default::default()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("prepend references = @./part.usda@"), "{text}");
    assert!(!text.contains("Part_cube"), "the referenced file supplies its contents");
    assert_eq!(text.matches("def Mesh").count(), 1, "only the scene's own cube is written");

    // Read back, the stage composes the referenced file in place: the same meshes where they were.
    let mut back = import(&out);
    let expected = world_bounds(&mut d);
    assert_eq!(expected.2, 2);
    assert!(close(world_bounds(&mut back), expected), "{:?} {:?}", world_bounds(&mut back), expected);

    // A package must hold everything: the same scene as .usdz copies the part.
    let packed = t.join("scene.usdz");
    d.export(&packed).unwrap();
    assert!(close(world_bounds(&mut import(&packed)), expected));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn references_that_would_change_the_result_are_copied_and_say_why() {
    let t = dir("copy");
    // A Z-up file: a reference would come in lying on its side.
    let part = t.join("z.usda");
    let mut p = Document::new();
    cube(&mut p, "Upright");
    p.export_with(&part, modelcraft_formats::exchange::Convert { up: modelcraft_formats::exchange::Up::Z, ..Default::default() }).unwrap();
    // An OBJ cannot be referenced from USD at all; it is copied without a note.
    let obj = t.join("tri.obj");
    std::fs::write(&obj, "o Tri\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();

    let mut d = Document::new();
    link(&mut d, &part);
    link(&mut d, &obj);
    let out = t.join("scene.usda");
    let notes = d.export_report(&out, Default::default()).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("up axis"), "{notes:?}");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(!text.contains("references"), "{text}");
    assert_eq!(text.matches("def Mesh").count(), 2);
    // A converting export copies too.
    let scaled = t.join("scaled.usda");
    let mut e = Document::new();
    let ok = t.join("ok.usda");
    let mut q = Document::new();
    cube(&mut q, "Plain");
    q.export(&ok).unwrap();
    link(&mut e, &ok);
    let notes = e.export_report(&scaled, modelcraft_formats::exchange::Convert { scale: Some(0.01), ..Default::default() }).unwrap();
    assert!(notes.iter().any(|n| n.contains("converts")), "{notes:?}");
    assert!(!std::fs::read_to_string(&scaled).unwrap().contains("references"));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn variants_leave_what_a_reference_holds_to_the_referenced_file() {
    let t = dir("variants");
    let part = t.join("sub").join("part.usda");
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    let mut p = Document::new();
    cube(&mut p, "Part cube");
    p.export(&part).unwrap();
    let mut d = Document::new();
    cube(&mut d, "Extra");
    link(&mut d, &part);
    d.execute(Command::Variant(VariantCommand::Add { name: Some("Other".into()) })).unwrap();
    let out = t.join("scene.usda");
    assert!(d.export_report(&out, Default::default()).unwrap().is_empty());
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("prepend references = @./sub/part.usda@"), "{text}");
    assert!(text.contains("variantSet"), "{text}");
    assert!(!text.contains("Part_cube"), "{text}");
    let expected = world_bounds(&mut d);
    assert!(close(world_bounds(&mut import(&out)), expected));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn asset_paths_are_relative_to_the_exported_file() {
    let root = if cfg!(windows) { PathBuf::from("C:\\work") } else { PathBuf::from("/work") };
    let out = root.join("shots").join("a.usda");
    assert_eq!(relative_asset(&root.join("shots").join("set.usda"), &out), "./set.usda");
    assert_eq!(relative_asset(&root.join("shots").join("props").join("cup.usda"), &out), "./props/cup.usda");
    assert_eq!(relative_asset(&root.join("assets").join("tree.usdc"), &out), "../assets/tree.usdc");
    assert_eq!(relative_asset(&root.join("shots").join(".").join("x").join("..").join("set.usda"), &out), "./set.usda");
    // Relative paths are taken from the working folder, like the command line's.
    let here = std::env::current_dir().unwrap();
    assert_eq!(relative_asset(Path::new("parts/cup.usda"), Path::new("out.usda")), "./parts/cup.usda");
    assert_eq!(relative_asset(&here.join("cup.usda"), Path::new("shots/out.usda")), "../cup.usda");
}
