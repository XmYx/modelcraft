//! Tests of reference images: a picture becomes a reference-only image plane at its aspect, out
//! of renders, with the picture as its material's base colour, in one undo step.

use modelcraft_engine::scene::Tag;
use modelcraft_engine::scene::matgraph::NodeKind;

use crate::ui_tests::harness;

fn write_png(path: &std::path::Path, w: u32, h: u32) {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let px: Vec<u8> = (0..w * h).flat_map(|i| [(i * 40 % 255) as u8, 120, 200, 255]).collect();
    let image = Image::from_raw(w, h, ChannelLayout::Rgba, SampleType::U8, px).unwrap();
    std::fs::write(path, craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).unwrap()).unwrap();
}

#[test]
fn a_picture_becomes_a_reference_only_image_plane_in_one_undo_step() {
    let dir = std::env::temp_dir().join(format!("mc-reference-image-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("front.png");
    write_png(&file, 8, 4);
    let mut h = harness();
    h.run();
    let steps = h.state().doc.undo.len();
    let id = crate::reference_image::add(h.state_mut(), &file).expect("added");
    h.run();
    let o = h.state().doc.scene.get(id).unwrap().clone();
    assert_eq!(o.name, "front");
    assert!(o.template, "reference only: drawn, never picked");
    assert!(o.tags.iter().any(|t| matches!(t, Tag::Render { visible: false })), "kept out of renders");
    assert!((o.transform.scale.x - 2.0).abs() < 1e-5, "as wide as the picture: {:?}", o.transform.scale);
    let graph = o.material.graph.as_ref().expect("a material graph");
    assert!(graph.nodes.iter().any(|n| matches!(&n.kind, NodeKind::Image { path } if path.ends_with("front.png"))));
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    // A missing file says so and adds nothing.
    let before = h.state().doc.scene.len();
    assert!(crate::reference_image::add(h.state_mut(), &dir.join("missing.png")).is_none());
    assert_eq!(h.state().doc.scene.len(), before);
    assert!(h.state().status.contains("missing.png"), "{}", h.state().status);
    assert!(crate::actions::all().contains(&crate::actions::Action::ReferenceImage), "in the palette");
    let _ = std::fs::remove_dir_all(&dir);
}
