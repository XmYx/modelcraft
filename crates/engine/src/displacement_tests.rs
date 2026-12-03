//! Tests of a material's render-time displacement settings through `set_material`.

use super::*;
use modelcraft_scene::displacement::{Displacement, MAX_LEVEL};

#[test]
fn displacement_is_set_sanitized_and_undone_through_set_material() {
    let mut d = Document::new();
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(!d.scene.get(cube).unwrap().material.displacement.on, "new objects do not displace");
    let mut m = d.scene.get(cube).unwrap().material.clone();
    m.displacement = Displacement { on: true, scale: 0.25, midlevel: 0.4, max_level: 3, edge_pixels: 2.0 };
    d.execute(Command::SetMaterial { id: cube, material: m.clone() }).unwrap();
    assert_eq!(d.scene.get(cube).unwrap().material.displacement, m.displacement);
    // From JSON, with hostile values: clamped, never stored as they came.
    let json = format!(
        r#"{{"cmd":"set_material","id":{},"material":{{"base_color":[1,1,1,1],"metallic":0,"roughness":0.5,"displacement":{{"on":true,"scale":1e30,"midlevel":-3,"max_level":4000,"edge_pixels":0}}}}}}"#,
        cube.0
    );
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    let got = d.scene.get(cube).unwrap().material.displacement;
    assert!(got.on && got.scale <= modelcraft_scene::displacement::MAX_SCALE && got.midlevel == 0.0 && got.max_level == MAX_LEVEL, "{got:?}");
    assert!(got.edge_pixels > 0.0);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.get(cube).unwrap().material.displacement, m.displacement, "undo restores the earlier settings");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.get(cube).unwrap().material.displacement, Displacement::default());
}
