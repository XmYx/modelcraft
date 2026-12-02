//! Binary USD layers (`.usdc`) read through craft-usd: the same scene as the text layer, inside
//! composition and packages, and hostile files as errors.

use craft_mesh as cm;
use craft_usd::scene::{UsdAttr, UsdLayer, UsdPrim, UsdValue, write_usda, write_usdc};

use super::*;
use crate::exchange::{self, Kind};

/// A red triangle under a translated `World`, bound to a material, Z up in centimetres.
fn layer() -> UsdLayer {
    let mut root = UsdPrim::new("World", "Xform");
    root.attrs = vec![
        UsdAttr::new("xformOp:translate", "float3", Some(UsdValue::Vec3fs(vec![[1.0, 2.0, 3.0]]))),
        UsdAttr::new("xformOpOrder", "token[]", Some(UsdValue::Token("xformOp:translate".into()))).uniform(),
    ];
    let mut tri = UsdPrim::new("Tri", "Mesh");
    tri.binding_api = true;
    tri.attrs = vec![
        UsdAttr::new("points", "point3f[]", Some(UsdValue::Vec3fs(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]))),
        UsdAttr::new("faceVertexCounts", "int[]", Some(UsdValue::Ints(vec![3]))),
        UsdAttr::new("faceVertexIndices", "int[]", Some(UsdValue::Ints(vec![0, 1, 2]))),
        UsdAttr::new("primvars:st", "texCoord2f[]", Some(UsdValue::Vec2fs(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]))).with_interpolation("vertex"),
        UsdAttr::rel("material:binding", "/World/Mat".into()),
    ];
    let mut mat = UsdPrim::new("Mat", "Material");
    let mut pbr = UsdPrim::new("PBR", "Shader");
    pbr.attrs = vec![
        UsdAttr::new("inputs:diffuseColor", "color3f", Some(UsdValue::Vec3fs(vec![[1.0, 0.0, 0.0]]))),
        UsdAttr::new("inputs:roughness", "float", Some(UsdValue::Double(0.25))),
    ];
    mat.children.push(pbr);
    root.children = vec![tri, mat];
    let mut l = UsdLayer::new(root);
    l.meters_per_unit = 0.01;
    l.up_axis = "Z".into();
    l
}

fn usdc() -> Vec<u8> {
    write_usdc(&layer()).unwrap()
}

#[test]
fn a_binary_layer_reads_as_the_same_scene_as_its_text_form() {
    let limits = cm::Limits::default();
    let (text, text_stage) = read(write_usda(&layer()).as_bytes(), &limits).unwrap();
    let (bin, bin_stage) = read(&usdc(), &limits).unwrap();
    assert_eq!(bin_stage, Stage { z_up: true, metres_per_unit: Some(0.01) });
    assert_eq!(bin_stage, text_stage);
    assert_eq!(bin.meshes.len(), 1);
    // Geometry and hierarchy match the text form. (craft-usd's text writer prints a single
    // `float3`/`color3f` value as an array, which USD text does not allow, so the transform and
    // colour are checked on their own below.)
    assert_eq!(bin.meshes, text.meshes);
    let shape = |s: &cm::Scene| s.nodes.iter().map(|n| (n.name.clone(), n.mesh, n.children.clone())).collect::<Vec<_>>();
    assert_eq!(shape(&bin), shape(&text));
    let world = bin.nodes.iter().find(|n| n.name == "World").unwrap();
    assert_eq!(&world.transform[12..15], &[1.0, 2.0, 3.0]);
    let m = &bin.materials[0];
    assert_eq!(m.base_color, [1.0, 0.0, 0.0, 1.0]);
    assert!((m.roughness - 0.25).abs() < 1e-6);
    assert_eq!(bin.meshes[0].parts[0].material, Some(0));
}

#[test]
fn usdc_files_import_and_are_never_written() {
    assert_eq!(Kind::from_path(std::path::Path::new("shot.USDC")), Some(Kind::Usdc));
    assert!(!Kind::Usdc.can_write());
    let e = exchange::export(&[], Kind::Usdc).unwrap_err().to_string();
    assert!(e.contains(".usda"), "{e}");
    let (items, _) = exchange::import(&usdc(), Kind::Usdc, &mut |_| None).unwrap();
    assert!(items.iter().any(|i| i.name == "Tri" && i.mesh.as_ref().is_some_and(|m| m.face_count() == 1)));
    // A binary `.usd` is read too: the bytes decide, not the extension.
    assert!(exchange::import(&usdc(), Kind::Usda, &mut |_| None).is_ok());
}

#[test]
fn binary_layers_compose_as_references_and_as_a_package_root() {
    let bin = usdc();
    let root = b"#usda 1.0\n\ndef Xform \"Shot\" (\n    references = @props/tri.usdc@\n)\n{\n}\n";
    let mut asked = Vec::new();
    let (scene, _) = read_with(root, &cm::Limits::default(), &mut |p| {
        asked.push(p.to_string());
        (p == "props/tri.usdc").then(|| bin.clone())
    })
    .unwrap();
    assert_eq!(asked, ["props/tri.usdc"]);
    assert_eq!(scene.meshes.len(), 1, "{:?}", scene.warnings);
    assert!(scene.nodes.iter().any(|n| n.name == "Shot"));

    let mut w = craft_zip::Writer::new();
    w.add_stored_aligned("scene.usdc", &bin, 64).unwrap();
    let usdz = w.finish().unwrap();
    let (scene, stage) = read_with(&usdz, &cm::Limits::default(), &mut |_| None).unwrap();
    assert_eq!(scene.meshes.len(), 1);
    assert!(stage.z_up);
}

#[test]
fn truncated_damaged_and_oversized_binary_layers_are_errors_not_panics() {
    let bin = usdc();
    let limits = cm::Limits::default();
    // Only the magic, and every cut of a real file.
    assert!(read(crate_file::MAGIC, &limits).is_err());
    let e = read(b"PXR-USDC\0\0\0\0", &limits).unwrap_err().to_string();
    assert!(e.contains("USD"), "{e}");
    for cut in 0..bin.len() {
        let _ = read(&bin[..cut], &limits);
    }
    assert!(read(&bin[..bin.len() / 2], &limits).is_err());
    // Every byte flipped in turn: an error or a scene, never a panic.
    for i in 8..bin.len() {
        let mut b = bin.clone();
        b[i] ^= 0xa5;
        let _ = read(&b, &limits);
        b[i] = 0xff;
        let _ = read(&b, &limits);
    }
    // The decode budget is the import's data limit.
    let tight = cm::Limits { max_data_bytes: bin.len() + 1, ..cm::Limits::default() };
    let e = read(&bin, &tight).unwrap_err();
    assert!(matches!(&e, FormatError::Unsupported(m) if m.contains("decodes")), "{e}");
}
