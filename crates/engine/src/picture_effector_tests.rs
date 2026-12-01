//! A picture field inside a clone modifier: each clone takes the modifier's change by the
//! brightness of the picture where it stands (a texture-driven effector).

use std::sync::Arc;

use super::*;
use glam::Vec3;
use modelcraft_scene::{Field, ObjectKind};

#[test]
fn a_picture_field_drives_a_clone_modifier_per_clone() {
    let mut d = Document::new();
    // Five clones along X at 0..4.
    let g = d.execute(Command::AddCloner { kind: "linear".into(), input: None }).unwrap().created[0];
    let m = d.execute(Command::AddCloneModifier { kind: "plain".into(), cloner: g }).unwrap().created[0];
    let mut lift = modelcraft_scene::Modifier::default_of("plain").unwrap();
    lift.position = Vec3::new(0.0, 1.0, 0.0);
    d.execute(Command::SetCloneModifier { id: m, modifier: lift, target: None }).unwrap();
    // A picture, black on the left half and white on the right, 5 wide, centred on x = 2.
    let f = d.execute(Command::AddField { kind: "image".into(), target: m }).unwrap().created[0];
    let pixels: Vec<u8> = (0..64).map(|i| if i % 8 >= 4 { 255 } else { 0 }).collect();
    let Some(ObjectKind::Field { field }) = d.scene.get(f).map(|o| o.kind.clone()) else { panic!("not a field") };
    let field = Field { shape: crate::field::Shape::Image { side: 8, pixels: Arc::new(pixels), size: 5.0, tile: false }, ..field };
    d.execute(Command::SetField { id: f, field }).unwrap();
    d.execute(Command::SetTransform { id: f, transform: modelcraft_scene::Transform { translation: Vec3::new(2.0, 0.0, 0.0), ..Default::default() } })
        .unwrap();
    let e = d.eval.evaluate(&d.scene, g);
    let heights: Vec<f32> = e.instances.unwrap().clones.instances.iter().map(|c| c.matrix.w_axis.y).collect();
    // The two clones on the black side stay down, the two on the white side are lifted.
    assert!(heights[0].abs() < 1e-3 && heights[1].abs() < 1e-3, "{heights:?}");
    assert!(heights[3] > 0.99 && heights[4] > 0.99, "{heights:?}");
}
