//! Importing a USD groom as hair: guides rooted on the mesh at the file's curves, the stage's up
//! axis and units, widths, curves too far away left out, undo, save and reload, and bad input.

use std::path::PathBuf;

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::hair::HairCommand as H;
use crate::{Command, Document};

/// A 2 m floor of 4 × 4 quads at the origin (the plane primitive faces up).
fn floor(d: &mut Document) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Scalp".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id, primitive: Primitive::Plane { width: 2.0, depth: 2.0, segments: 4 } }).unwrap();
    id
}

fn data(d: &Document, hair: ObjectId) -> std::sync::Arc<modelcraft_scene::hair::HairData> {
    match &d.scene.get(hair).unwrap().kind {
        ObjectKind::Hair { hair } => hair.clone(),
        other => panic!("not hair: {other:?}"),
    }
}

/// A folder of its own for one test's files.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-groom-{name}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Three straight curves standing 0.5 m up from the floor, one cubic one, one far above it, in a
/// stage that is `up` up and in centimetres when `cm`.
fn groom(up: &str, cm: bool) -> String {
    let s = if cm { 100.0 } else { 1.0 };
    let v = |x: f32, h: f32, z: f32| if up == "Z" { format!("({}, {}, {})", x * s, -z * s, h * s) } else { format!("({}, {}, {})", x * s, h * s, z * s) };
    let unit = if cm { "\n    metersPerUnit = 0.01" } else { "" };
    format!(
        r#"#usda 1.0
(
    upAxis = "{up}"{unit}
)

def Xform "Groom"
{{
    def BasisCurves "Straight"
    {{
        uniform token type = "linear"
        int[] curveVertexCounts = [3, 3, 3, 2]
        point3f[] points = [{a0}, {a1}, {a2}, {b0}, {b1}, {b2}, {c0}, {c1}, {c2}, {f0}, {f1}]
        float[] widths = [{w}] (
            interpolation = "constant"
        )
    }}

    def BasisCurves "Curl"
    {{
        uniform token basis = "bezier"
        int[] curveVertexCounts = [4]
        point3f[] points = [{d0}, {d1}, {d2}, {d3}]
    }}
}}
"#,
        a0 = v(0.0, 0.0, 0.0),
        a1 = v(0.0, 0.25, 0.0),
        a2 = v(0.0, 0.5, 0.0),
        b0 = v(0.5, 0.0, 0.5),
        b1 = v(0.5, 0.25, 0.5),
        b2 = v(0.5, 0.5, 0.5),
        c0 = v(-0.5, 0.0, -0.5),
        c1 = v(-0.5, 0.25, -0.5),
        c2 = v(-0.5, 0.5, -0.5),
        f0 = v(0.0, 5.0, 0.0),
        f1 = v(0.0, 5.5, 0.0),
        d0 = v(0.5, 0.0, -0.5),
        d1 = v(0.5, 0.2, -0.5),
        d2 = v(0.6, 0.4, -0.5),
        d3 = v(0.7, 0.5, -0.5),
        w = 0.004 * s,
    )
}

fn import(d: &mut Document, mesh: ObjectId, path: &std::path::Path) -> crate::Outcome {
    d.execute(Command::Hair(H::ImportCurves { mesh, path: path.to_string_lossy().into_owned(), points: Some(8), max_distance: None, name: None })).unwrap()
}

#[test]
fn a_groom_becomes_guides_rooted_on_the_mesh_in_the_stages_axes_and_units() {
    let dir = folder("axes");
    for (up, cm) in [("Y", false), ("Z", false), ("Y", true), ("Z", true)] {
        let path = dir.join(format!("groom-{up}-{cm}.usda"));
        std::fs::write(&path, groom(up, cm)).unwrap();
        let mut d = Document::new();
        let scalp = floor(&mut d);
        let out = import(&mut d, scalp, &path);
        let hair = out.created[0];
        assert_eq!(d.scene.get(hair).unwrap().parent, Some(scalp));
        let h = data(&d, hair);
        // Four curves land on the floor; the one five metres up is left out and said so.
        assert_eq!((h.guides.len(), h.guides.points_per_strand()), (4, 8), "{up} {cm}: {:?}", out.warnings);
        assert!(out.warnings.iter().any(|w| w.contains("1 curve left out")), "{:?}", out.warnings);
        for i in 0..4 {
            let s = h.guides.strand(i);
            assert!(s[0].y.abs() < 1e-4, "{up} {cm}: rooted on the floor: {}", s[0]);
            assert!((s[7].y - 0.5).abs() < 1e-3, "{up} {cm}: half a metre up: {}", s[7]);
        }
        // The second guide stands at (0.5, 0.5) on the floor.
        assert!(h.guides.strand(1)[0].distance(Vec3::new(0.5, 0.0, 0.5)) < 1e-4, "{}", h.guides.strand(1)[0]);
        // The constant width, in metres.
        assert!((h.interp.width.root - 0.004).abs() < 1e-6 && (h.interp.width.tip - 0.004).abs() < 1e-6);
        assert!((h.grow.length - 0.5).abs() < 0.05, "{}", h.grow.length);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_imported_groom_undoes_saves_and_goes_through_json() {
    let dir = folder("undo");
    let path = dir.join("groom.usda");
    std::fs::write(&path, groom("Y", false)).unwrap();
    let mut d = Document::new();
    let scalp = floor(&mut d);
    let j = format!(r#"{{"cmd":"hair","op":"import_curves","mesh":{},"path":{:?},"name":"Imported"}}"#, scalp.0, path.to_string_lossy());
    let cmd: Command = serde_json::from_str(&j).unwrap();
    let hair = d.execute(cmd).unwrap().created[0];
    assert_eq!(d.scene.get(hair).unwrap().name, "Imported");
    assert_eq!(data(&d, hair).guides.points_per_strand(), crate::hair_import::DEFAULT_POINTS);
    let guides = data(&d, hair).guides.clone();
    let project = dir.join("groom.modelcraft");
    d.save_as(&project).unwrap();
    let again = Document::open(&project).unwrap();
    assert_eq!(data(&again, hair).guides, guides);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(hair).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn bad_grooms_and_targets_are_refused() {
    let dir = folder("bad");
    let mut d = Document::new();
    let scalp = floor(&mut d);
    let run = |d: &mut Document, mesh, path: &std::path::Path, reach: Option<f32>| {
        d.execute(Command::Hair(H::ImportCurves { mesh, path: path.to_string_lossy().into_owned(), points: None, max_distance: reach, name: None }))
    };
    // Not a USD file, a missing file, a file with no curves, a malformed one, and no such mesh.
    let obj = dir.join("groom.obj");
    std::fs::write(&obj, "v 0 0 0\n").unwrap();
    assert!(run(&mut d, scalp, &obj, None).is_err());
    assert!(run(&mut d, scalp, &dir.join("missing.usda"), None).is_err());
    let empty = dir.join("empty.usda");
    std::fs::write(&empty, "#usda 1.0\ndef Xform \"Nothing\"\n{\n}\n").unwrap();
    assert!(run(&mut d, scalp, &empty, None).is_err());
    let broken = dir.join("broken.usda");
    std::fs::write(
        &broken,
        "#usda 1.0\ndef BasisCurves \"C\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [5]\n    point3f[] points = [(0, 0, 0)]\n}\n",
    )
    .unwrap();
    assert!(run(&mut d, scalp, &broken, None).is_err());
    let path = dir.join("groom.usda");
    std::fs::write(&path, groom("Y", false)).unwrap();
    assert!(run(&mut d, ObjectId(9999), &path, None).is_err());
    // With a tiny reach only the curves whose roots lie on the floor stay.
    let out = run(&mut d, scalp, &path, Some(1e-3)).unwrap();
    assert_eq!(data(&d, out.created[0]).guides.len(), 4);
    let _ = std::fs::remove_dir_all(dir);
}
