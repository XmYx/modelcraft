use std::sync::Arc;

use glam::{Quat, Vec3};
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{Material, Transform};

use super::*;
use crate::exchange::{self, Convert, Item, Kind, Up};

fn cube_items() -> Vec<Item> {
    let cube = Arc::new(Primitive::Cube { size: Vec3::new(1.0, 2.0, 3.0), segments: 1 }.build().unwrap());
    vec![
        Item {
            name: "Root node".into(),
            parent: None,
            transform: Transform { translation: Vec3::new(1.0, 0.0, 0.0), rotation: Quat::from_rotation_y(0.4), scale: Vec3::ONE },
            mesh: None,
            material: Material::default(),
            surface_materials: Vec::new(),
        },
        Item {
            name: "Box".into(),
            parent: Some(0),
            transform: Transform { translation: Vec3::new(0.0, 2.0, 0.0), scale: Vec3::new(1.0, 2.0, 1.0), ..Default::default() },
            mesh: Some(cube),
            material: Material { base_color: [0.25, 0.5, 0.75, 1.0], metallic: 0.5, roughness: 0.25, ..Default::default() },
            surface_materials: Vec::new(),
        },
    ]
}

fn world_points(items: &[Item], i: usize) -> Vec<Vec3> {
    let mut m = glam::Mat4::IDENTITY;
    let mut c = Some(i);
    while let Some(k) = c {
        m = items[k].transform.matrix() * m;
        c = items[k].parent;
    }
    items[i].mesh.as_ref().unwrap().positions().iter().map(|p| m.transform_point3(*p)).collect()
}

fn sorted(mut v: Vec<Vec3>) -> Vec<[i64; 3]> {
    let mut out: Vec<[i64; 3]> = v.drain(..).map(|p| [(p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, (p.z * 1e4).round() as i64]).collect();
    out.sort();
    out
}

fn import(text: &str) -> Result<(Vec<Item>, Vec<String>)> {
    exchange::import(text.as_bytes(), Kind::Usda, &mut |_| None)
}

#[test]
fn a_written_scene_reads_back_with_hierarchy_placement_and_material() {
    let items = cube_items();
    let bytes = exchange::export(&items, Kind::Usda).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.starts_with("#usda 1.0"), "{}", &text[..40]);
    let (back, warnings) = exchange::import(&bytes, Kind::Usda, &mut |_| None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let mesh_item = back.iter().position(|i| i.mesh.is_some()).expect("a mesh came back");
    let orig = world_points(&items, 1);
    let got = world_points(&back, mesh_item);
    assert_eq!(sorted(got), sorted(orig), "the same points in the same places");
    assert_eq!(back[mesh_item].mesh.as_ref().unwrap().face_count(), 6, "quads stay quads");
    let m = &back[mesh_item].material;
    assert!((m.base_color[0] - 0.25).abs() < 1e-4 && (m.base_color[2] - 0.75).abs() < 1e-4, "{m:?}");
    assert!((m.metallic - 0.5).abs() < 1e-4 && (m.roughness - 0.25).abs() < 1e-4);
    assert!(back.iter().any(|i| i.name == "Root_node"), "names are made valid prim names: {:?}", back.iter().map(|i| &i.name).collect::<Vec<_>>());
}

#[test]
fn texture_coordinates_survive_with_the_v_axis_flipped_both_ways() {
    let mut cube = Primitive::Cube { size: Vec3::ONE, segments: 1 }.build().unwrap();
    assert!(cube.has_uvs(), "the cube primitive carries UVs");
    let first = cube.uv(cube.face_half_edges(0).next().unwrap());
    let items = vec![Item {
        name: "C".into(),
        parent: None,
        transform: Transform::default(),
        mesh: Some(Arc::new(std::mem::take(&mut cube))),
        material: Material::default(),
        surface_materials: Vec::new(),
    }];
    let bytes = exchange::export(&items, Kind::Usda).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.contains("primvars:st") && text.contains("faceVarying"));
    let (back, _) = exchange::import(&bytes, Kind::Usda, &mut |_| None).unwrap();
    let m = back.iter().find_map(|i| i.mesh.clone()).unwrap();
    assert!(m.has_uvs());
    let got = m.uv(m.face_half_edges(0).next().unwrap());
    assert!((got - first).length() < 1e-4, "{got:?} vs {first:?}");
    // In the file v is measured from the bottom: the written value is 1 - v.
    let wanted = format!("({}, {})", first.x, 1.0 - first.y);
    assert!(text.contains(&wanted), "{wanted} in the file");
}

const HAND: &str = r#"#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 0.01
    upAxis = "Z"
    doc = """A hand-written scene
    with a multi-line comment"""
)

# a comment
def Xform "World" (
    kind = "assembly"
)
{
    double3 xformOp:translate = (10, 0, 0)
    float3 xformOp:rotateXYZ = (0, 0, 90)
    float3 xformOp:scale = (2, 2, 2)
    uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ", "xformOp:scale"]

    def Mesh "Quad" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)] (
            interpolation = "vertex"
        )
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
            interpolation = "vertex"
        )
        rel material:binding = </World/Looks/Red>
        color3f[] primvars:displayColor = [(0.1, 0.2, 0.3)]
        double3 xformOp:translate.timeSamples = { 0: (0, 0, 0), 10: (5, 0, 0) }
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Scope "Looks"
    {
        def Material "Red"
        {
            token outputs:surface.connect = </World/Looks/Red/Shader.outputs:surface>
            def Shader "Shader"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (1, 0, 0)
                float inputs:roughness = 0.4
                float inputs:metallic = 1
                token outputs:surface
            }
        }
    }

    def Cube "Unsupported"
    {
        double size = 2
    }

    def "Ref" (
        references = @./other.usda@</Thing>
    )
    {
    }
}
"#;

#[test]
fn a_hand_written_scene_with_the_usual_syntax_is_read() {
    let (items, warnings) = import(HAND).unwrap();
    let quad = items.iter().position(|i| i.name == "Quad").expect("the mesh");
    let m = items[quad].mesh.as_ref().unwrap();
    assert_eq!(m.face_count(), 1);
    assert!(m.has_uvs());
    // Material through the binding; Z up and centimetres are turned into Y up and metres.
    assert!((items[quad].material.base_color[0] - 1.0).abs() < 1e-5 && (items[quad].material.metallic - 1.0).abs() < 1e-5);
    assert!((items[quad].material.roughness - 0.4).abs() < 1e-5);
    // Ops in order: scale 2, turn 90 degrees about Z, move 10 along X; the stage turns Z up
    // into Y up and centimetres into metres. The point (1, 0, 0) -> (2,0,0) -> (0,2,0) -> (10,2,0)
    // -> Y up: (10, 0, -2) -> metres: (0.1, 0, -0.02).
    let p = world_points(&items, quad).into_iter().find(|p| p.z.abs() > 0.01 && (p.x - 0.1).abs() < 1e-3).expect("the image of (1, 0, 0)");
    assert!(p.y.abs() < 1e-4 && (p.z + 0.02).abs() < 1e-4, "{p:?}");
    assert!(warnings.iter().any(|w| w.contains("Unsupported") || w.contains("Cube")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("other.usda") && w.contains("not found")), "the reference is followed and reported missing: {warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("first time sample")), "{warnings:?}");
    assert!(items.iter().all(|i| i.name != "Looks"), "the materials folder is not a scene object");
}

#[test]
fn the_axis_and_unit_settings_override_what_the_stage_says() {
    let bytes = HAND.as_bytes();
    let take = |c: Convert| {
        let (items, _) = exchange::import_with(bytes, Kind::Usda, &mut |_| None, c).unwrap();
        let q = items.iter().position(|i| i.name == "Quad").unwrap();
        world_points(&items, q).into_iter().find(|p| p.y > 1.0 || p.z.abs() > 0.01).unwrap()
    };
    let auto = take(Convert::default());
    let yup_m = take(Convert { up: Up::Y, scale: Some(1.0) });
    assert!((yup_m - Vec3::new(10.0, 2.0, 0.0)).length() < 1e-3, "no conversion: {yup_m:?}");
    assert!((auto - Vec3::new(0.1, 0.0, -0.02)).length() < 1e-3, "{auto:?}");
}

#[test]
fn broken_binaries_packages_and_other_files_are_named_not_misread() {
    // A binary layer is read now (usdc_tests.rs); a broken one is an error naming USD.
    let e = exchange::import(b"PXR-USDC\0\0\0\0", Kind::Usda, &mut |_| None).unwrap_err().to_string();
    assert!(e.contains("USD"), "{e}");
    let e = exchange::import(b"PK\x03\x04junk", Kind::Usda, &mut |_| None).unwrap_err().to_string();
    assert!(e.contains("usdz"), "{e}");
    assert!(import("hello").is_err());
    assert!(import("").is_err());
}

#[test]
fn malformed_meshes_are_errors_with_the_prim_named() {
    let mesh = |counts: &str, indices: &str, points: &str| {
        format!(
            "#usda 1.0\ndef Mesh \"M\"\n{{\n int[] faceVertexCounts = [{counts}]\n int[] faceVertexIndices = [{indices}]\n point3f[] points = [{points}]\n}}\n"
        )
    };
    let pts = "(0,0,0),(1,0,0),(0,1,0)";
    assert!(import(&mesh("3", "0,1,2", pts)).is_ok());
    let e = import(&mesh("3", "0,1", pts)).unwrap_err().to_string();
    assert!(e.contains("`M`") && e.contains("indices"), "{e}");
    let e = import(&mesh("3", "0,1,9", pts)).unwrap_err().to_string();
    assert!(e.contains("out of range"), "{e}");
    let e = import(&mesh("-3,6", "0,1,2", pts)).unwrap_err().to_string();
    assert!(e.contains("corners") || e.contains("indices"), "{e}");
    // A degenerate face (two corners) is dropped, not an error; NaN and inf points are read as numbers.
    assert!(import(&mesh("2,3", "0,1,0,1,2", pts)).is_ok());
    let r = import(&mesh("3", "0,1,2", "(nan,0,0),(inf,0,0),(-inf,0,0)"));
    assert!(r.is_ok(), "{:?}", r.err());
}

#[test]
fn hostile_text_is_an_error_and_never_a_panic() {
    for text in [
        "#usda 1.0\ndef Xform \"A\" {",
        "#usda 1.0\ndef Xform \"A\" ( {",
        "#usda 1.0\ndef \"A\" { string s = \"unclosed }",
        "#usda 1.0\ndef \"A\" { float[] v = [1, 2, (3, 4)] }",
        "#usda 1.0\ndef \"A\" { float[] v = [(1, 2), (3)] }",
        "#usda 1.0\ndef \"A\" { asset a = @unclosed }",
        "#usda 1.0\n@@@",
        "#usda 1.0\n)))))",
        "#usda 1.0\ndef \"A\" { x = = }",
        "#usda 1.0\ndef \"A\" { float x = 1e999999 }",
        "#usda 1.0\ndef \"A\" { float x = -- }",
        "#usda 1.0\ndef 5 \"A\" {}",
        "#usda 1.0\n(\n upAxis = \n)",
    ] {
        let _ = import(text);
    }
    // Nesting: prims, tuples and arrays are bounded.
    let deep_prims = format!("#usda 1.0\n{}{}", "def \"A\" {\n".repeat(200), "}\n".repeat(200));
    let e = import(&deep_prims).unwrap_err().to_string();
    assert!(e.contains("deeper"), "{e}");
    let deep_value = format!("#usda 1.0\ndef \"A\" {{ x = {}{} }}", "(".repeat(500), ")".repeat(500));
    assert!(import(&deep_value).is_err());
}

#[test]
fn the_prim_and_number_budgets_stop_the_work_early() {
    let many = format!("#usda 1.0\n{}", "def \"A\" {}\n".repeat(MAX_PRIMS + 1));
    let e = import(&many).unwrap_err().to_string();
    assert!(e.contains("more than") && e.contains("prims"), "{e}");
    // The number counter trips before the memory does.
    let mut lx = Lexer::new(b"1 2 3 4");
    lx.numbers = MAX_NUMBERS - 2;
    assert!(lx.next().is_ok());
    assert!(lx.next().is_ok());
    assert!(lx.next().is_err(), "the third number is over the budget");
    // A mesh over the vertex limit is refused before its arrays are used.
    let limits = cm::Limits { max_vertices: 2, ..Default::default() };
    let text =
        "#usda 1.0\ndef Mesh \"M\"\n{\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0,1,2]\n point3f[] points = [(0,0,0),(1,0,0),(0,1,0)]\n}\n";
    let e = read(text.as_bytes(), &limits).unwrap_err().to_string();
    assert!(e.contains("more than 2 points"), "{e}");
}

mod properties {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// Random bytes, and random cuts of a real file, are errors or scenes, never panics.
        #[test]
        fn garbage_and_truncations_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..400), cut in 0usize..HAND.len()) {
            let _ = read(&bytes, &cm::Limits::default());
            let mut with_header = b"#usda 1.0\n".to_vec();
            with_header.extend_from_slice(&bytes);
            let _ = read(&with_header, &cm::Limits::default());
            let _ = read(HAND.as_bytes().get(..cut).unwrap_or_default(), &cm::Limits::default());
        }

        /// What the writer says about any transform, the reader gives back.
        #[test]
        fn transforms_round_trip(t in (-100.0f32..100.0, -100.0f32..100.0, -100.0f32..100.0), a in -3.0f32..3.0, s in (0.1f32..5.0, 0.1f32..5.0, 0.1f32..5.0)) {
            let mut items = cube_items();
            items[1].transform = Transform { translation: Vec3::new(t.0, t.1, t.2), rotation: Quat::from_rotation_x(a), scale: Vec3::new(s.0, s.1, s.2) };
            items[0].transform = Transform::default();
            let bytes = exchange::export(&items, Kind::Usda).unwrap();
            let (back, _) = exchange::import(&bytes, Kind::Usda, &mut |_| None).unwrap();
            let i = back.iter().position(|i| i.mesh.is_some()).unwrap();
            let (want, got) = (sorted(world_points(&items, 1)), sorted(world_points(&back, i)));
            prop_assert_eq!(want.len(), got.len());
            for (w, g) in want.iter().zip(&got) {
                for k in 0..3 {
                    prop_assert!((w[k] - g[k]).abs() < 30 + (w[k].abs() / 5000), "{:?} vs {:?}", w, g);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------- composition

/// A unit triangle mesh prim body.
const TRI: &str = "int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0, 1, 2]\n point3f[] points = [(0,0,0), (1,0,0), (0,1,0)]";

/// Imports `root` with the other layers served from `files`, and the names each layer was asked by.
fn compose(root: &str, files: &[(&str, &str)]) -> (Result<(Vec<Item>, Vec<String>)>, Vec<String>) {
    let mut asked = Vec::new();
    let r = exchange::import(root.as_bytes(), Kind::Usda, &mut |name: &str| {
        asked.push(name.to_string());
        files.iter().find(|(n, _)| *n == name).map(|(_, t)| t.as_bytes().to_vec())
    });
    (r, asked)
}

fn names(items: &[Item]) -> Vec<String> {
    let mut n: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
    n.sort();
    n
}

#[test]
fn references_and_payloads_bring_in_other_layers_with_local_opinions_winning() {
    let part = format!(
        "#usda 1.0\n(\n defaultPrim = \"Wheel\"\n)\ndef Xform \"Wheel\"\n{{\n double3 xformOp:translate = (5, 0, 0)\n uniform token[] xformOpOrder = [\"xformOp:translate\"]\n def Mesh \"Tyre\"\n {{\n {TRI}\n rel material:binding = </Wheel/Looks/Black>\n }}\n def Scope \"Looks\"\n {{\n def Material \"Black\"\n {{\n def Shader \"S\"\n {{\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = (0.1, 0.1, 0.1)\n }}\n }}\n }}\n}}\n"
    );
    let root = "#usda 1.0\ndef Xform \"Car\"\n{\n def \"Front\" (\n references = @parts/wheel.usda@\n )\n {\n double3 xformOp:translate = (1, 0, 0)\n uniform token[] xformOpOrder = [\"xformOp:translate\"]\n }\n def \"Back\" (\n payload = @./parts/wheel.usda@</Wheel>\n )\n {\n }\n}\n";
    let (r, asked) = compose(root, &[("parts/wheel.usda", &part)]);
    let (items, warnings) = r.unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    // The layer is read once, by its path relative to the first layer.
    assert_eq!(asked, vec!["parts/wheel.usda"]);
    assert_eq!(names(&items), vec!["Back", "Car", "Front", "Tyre", "Tyre"]);
    let front = items.iter().position(|i| i.name == "Front").unwrap();
    let back = items.iter().position(|i| i.name == "Back").unwrap();
    // The local translate is stronger than the referenced one.
    assert!((items[front].transform.translation - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
    assert!((items[back].transform.translation - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-5);
    // The material binding inside the reference was moved to where it was referenced.
    for i in items.iter().filter(|i| i.name == "Tyre") {
        assert!((i.material.base_color[0] - 0.1).abs() < 1e-5, "{:?}", i.material.base_color);
    }
}

#[test]
fn sublayers_stack_and_overs_only_add_to_defined_prims() {
    let base = format!("#usda 1.0\ndef Mesh \"A\"\n{{\n {TRI}\n}}\ndef Mesh \"B\"\n{{\n {TRI}\n}}\n");
    let root = "#usda 1.0\n(\n subLayers = [@shots/top.usda@]\n)\nover \"A\"\n{\n double3 xformOp:translate = (0, 3, 0)\n uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}\nover \"Ghost\"\n{\n}\n";
    let top = "#usda 1.0\n(\n subLayers = [@../base.usda@]\n)\nover \"B\"\n{\n double3 xformOp:translate = (0, 0, 7)\n uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}\n";
    let (r, asked) = compose(root, &[("shots/top.usda", top), ("base.usda", &base)]);
    let (items, warnings) = r.unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(asked, vec!["shots/top.usda", "base.usda"]);
    // `Ghost` is only an over: nothing defines it.
    assert_eq!(names(&items), vec!["A", "B"]);
    let t = |n: &str| items.iter().find(|i| i.name == n).unwrap().transform.translation;
    assert!((t("A") - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-5);
    assert!((t("B") - Vec3::new(0.0, 0.0, 7.0)).length() < 1e-5);
}

#[test]
fn the_selected_variant_is_composed_and_a_referencing_selection_wins() {
    let shapes = format!(
        "#usda 1.0\n(\n defaultPrim = \"Thing\"\n)\ndef Xform \"Thing\" (\n variants = {{\n string look = \"small\"\n }}\n prepend variantSets = \"look\"\n)\n{{\n variantSet \"look\" = {{\n \"small\" {{\n def Mesh \"Small\"\n {{\n {TRI}\n }}\n }}\n \"large\" (\n doc = \"bigger\"\n ) {{\n def Mesh \"Large\"\n {{\n {TRI}\n }}\n }}\n }}\n}}\n"
    );
    let (r, _) = compose(&shapes, &[]);
    assert_eq!(names(&r.unwrap().0), vec!["Small", "Thing"]);
    let root = "#usda 1.0\ndef \"Mine\" (\n references = @shapes.usda@\n variants = {\n string look = \"large\"\n }\n)\n{\n}\n";
    let (r, _) = compose(root, &[("shapes.usda", &shapes)]);
    assert_eq!(names(&r.unwrap().0), vec!["Large", "Mine"]);
    let wrong = root.replace("\"large\"", "\"huge\"");
    let (r, _) = compose(&wrong, &[("shapes.usda", &shapes)]);
    let (items, warnings) = r.unwrap();
    assert_eq!(names(&items), vec!["Mine"]);
    assert!(warnings.iter().any(|w| w.contains("huge")), "{warnings:?}");
}

#[test]
fn internal_references_copy_a_prim_of_the_same_layer() {
    let root = format!(
        "#usda 1.0\ndef Mesh \"Proto\"\n{{\n {TRI}\n}}\ndef \"Copy\" (\n references = </Proto>\n)\n{{\n double3 xformOp:translate = (2, 0, 0)\n uniform token[] xformOpOrder = [\"xformOp:translate\"]\n}}\n"
    );
    let (items, _) = import(&root).unwrap();
    assert_eq!(items.iter().filter(|i| i.mesh.is_some()).count(), 2);
}

#[test]
fn loops_missing_layers_and_escaping_paths_are_reported_and_never_followed() {
    let a = "#usda 1.0\n(\n subLayers = [@b.usda@]\n)\ndef \"A\" (\n references = @a.usda@</A>\n)\n{\n}\n";
    let b = "#usda 1.0\n(\n subLayers = [@root.usda@]\n)\n";
    let (r, asked) = compose(a, &[("b.usda", b), ("a.usda", a)]);
    let (_, warnings) = r.unwrap();
    assert!(asked.len() <= 3, "{asked:?}");
    assert!(warnings.iter().any(|w| w.contains("loop")), "{warnings:?}");
    // A reference that points at itself.
    let me = "#usda 1.0\ndef \"Me\" (\n references = </Me>\n)\n{\n}\n";
    let (_, warnings) = import(me).unwrap();
    assert!(warnings.iter().any(|w| w.contains("loop")), "{warnings:?}");
    // Absolute paths, URLs and paths above the folder are never asked for.
    for bad in ["/etc/passwd", "../outside.usda", "C:/x.usda", "http://example.com/x.usda", "a/../../x.usda"] {
        let text = format!("#usda 1.0\ndef \"P\" (\n references = @{bad}@\n)\n{{\n}}\n");
        let (r, asked) = compose(&text, &[]);
        assert!(asked.is_empty(), "{bad}: {asked:?}");
        assert!(r.unwrap().1.iter().any(|w| w.contains("outside")), "{bad}");
    }
    let (r, asked) = compose("#usda 1.0\ndef \"P\" (\n references = @gone.usda@\n)\n{\n}\n", &[]);
    assert_eq!(asked, vec!["gone.usda"]);
    assert!(r.unwrap().1.iter().any(|w| w.contains("not found")));
}

#[test]
fn reference_fan_out_is_stopped_by_the_composed_prim_budget() {
    // Each level references the one below twice: 2^40 prims if nothing stopped it.
    let mut files: Vec<(String, String)> = Vec::new();
    for level in 0..40 {
        let next = format!("l{}.usda", level + 1);
        files.push((
            format!("l{level}.usda"),
            format!("#usda 1.0\ndef \"N\"\n{{\n def \"A\" (\n references = @{next}@\n )\n {{\n }}\n def \"B\" (\n references = @{next}@\n )\n {{\n }}\n}}\n"),
        ));
    }
    files.push(("l40.usda".into(), "#usda 1.0\ndef \"N\"\n{\n}\n".into()));
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = "#usda 1.0\ndef \"Top\" (\n references = @l0.usda@\n)\n{\n}\n";
    let (r, asked) = compose(root, &refs);
    let e = r.unwrap_err().to_string();
    assert!(e.contains("prims") || e.contains("deeper"), "{e}");
    // Each layer was read once, whatever the fan-out.
    assert!(asked.len() <= 41, "{}", asked.len());
}

#[test]
fn a_usdz_package_reads_its_first_layer_and_the_layers_inside() {
    let part = format!("#usda 1.0\ndef Mesh \"Part\"\n{{\n {TRI}\n}}\n");
    let root = "#usda 1.0\ndef \"Here\" (\n references = @inner/part.usda@\n)\n{\n}\n";
    let mut w = craft_zip::Writer::new();
    w.add_stored_aligned("scene.usda", root.as_bytes(), 64).unwrap();
    w.add_stored_aligned("inner/part.usda", part.as_bytes(), 64).unwrap();
    let bytes = w.finish().unwrap();
    let (items, warnings) = exchange::import(&bytes, Kind::Usda, &mut |_| panic!("a package never asks outside itself")).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(names(&items), vec!["Here"]);
    assert!(items[0].mesh.is_some());
    // Every truncation of the package is an error or a smaller scene, never a panic.
    for cut in (0..bytes.len()).step_by(13) {
        let _ = exchange::import(&bytes[..cut], Kind::Usda, &mut |_| None);
    }
    // A package whose first file is not a layer.
    let mut w = craft_zip::Writer::new();
    w.add("readme.txt", b"hi", craft_zip::Compression::Stored).unwrap();
    let e = exchange::import(&w.finish().unwrap(), Kind::Usda, &mut |_| None).unwrap_err().to_string();
    assert!(e.contains("readme.txt"), "{e}");
}

#[test]
fn join_resolves_relative_layer_paths_inside_the_first_folder() {
    use super::compose::join;
    assert_eq!(join("root.usda", "a.usda").as_deref(), Some("a.usda"));
    assert_eq!(join("shots/s.usda", "../a.usda").as_deref(), Some("a.usda"));
    assert_eq!(join("shots/s.usda", "./x/../b.usda").as_deref(), Some("shots/b.usda"));
    assert_eq!(join("root.usda", "../a.usda"), None);
    assert_eq!(join("root.usda", "/a.usda"), None);
    assert_eq!(join("root.usda", "C:\\a.usda"), None);
    assert_eq!(join("root.usda", ""), None);
}

#[test]
fn a_written_package_reads_back() {
    let bytes = exchange::export(&cube_items(), Kind::Usda).unwrap();
    let package = super::package(&bytes).unwrap();
    assert!(package.starts_with(b"PK\x03\x04"));
    let (back, warnings) = exchange::import(&package, Kind::Usda, &mut |_| None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(back.iter().filter(|i| i.mesh.is_some()).count(), 1);
}

#[test]
fn scene_variants_are_written_as_a_variant_set_and_read_back_selected() {
    let main = cube_items();
    // Variant "Moved": the box elsewhere, red. Variant "Hidden": the box left out.
    let mut moved = main.clone();
    moved[1].transform.translation = Vec3::new(5.0, 0.0, 0.0);
    moved[1].material.base_color = [1.0, 0.0, 0.0, 1.0];
    let hidden = vec![main[0].clone()];
    let bytes = exchange::export_usd_variants(&main, &[("Moved".into(), moved), ("Hidden".into(), hidden)], Convert::default()).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.contains("variantSet \"modelcraft_variant\""), "{text}");
    // As written, Main is selected: the scene reads back unchanged.
    let (back, warnings) = exchange::import(&bytes, Kind::Usda, &mut |_| None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let mesh = |items: &[Item]| items.iter().position(|i| i.mesh.is_some());
    // The transform is on the box's Xform; its mesh is a child prim.
    let boxed = |items: &[Item]| items.iter().position(|i| i.name == "Box");
    let i = boxed(&back).unwrap();
    assert!((back[i].transform.translation - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4);
    // Selecting a variant from a stronger layer, through a reference.
    let select = |v: &str| {
        let root = format!("#usda 1.0\ndef \"Pick\" (\n references = @scene.usda@\n variants = {{\n string modelcraft_variant = \"{v}\"\n }}\n)\n{{\n}}\n");
        let mut r = |name: &str| (name == "scene.usda").then(|| bytes.clone());
        exchange::import(root.as_bytes(), Kind::Usda, &mut r).unwrap().0
    };
    let m = select("Moved");
    let i = boxed(&m).unwrap();
    assert!((m[i].transform.translation - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4, "{:?}", m[i].transform.translation);
    let k = mesh(&m).unwrap();
    assert!((m[k].material.base_color[0] - 1.0).abs() < 1e-5 && m[k].material.base_color[1].abs() < 1e-5, "{:?}", m[k].material.base_color);
    assert!(mesh(&select("Hidden")).is_none(), "the hidden box is not read");
    // Too many variants is an error, not a giant file.
    let many: Vec<(String, Vec<Item>)> = (0..=super::MAX_VARIANTS).map(|n| (format!("v{n}"), main.clone())).collect();
    assert!(exchange::export_usd_variants(&main, &many, Convert::default()).is_err());
}
