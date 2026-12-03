//! A material's map settings (projection, triplanar scale and sharpness, filtering): set through
//! `SetMaterial`, kept in range, undone, saved, and absent from older files.

use modelcraft_scene::{MapFilter, MapProjection, MapSettings, Material};

use crate::{Command, Document};

fn cube(d: &mut Document) -> modelcraft_scene::ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0]
}

#[test]
fn map_settings_are_set_clamped_and_undone() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let maps = MapSettings { projection: MapProjection::Triplanar, triplanar_scale: 0.25, triplanar_sharpness: 8.0, filter: MapFilter::Bilinear };
    d.execute(Command::SetMaterial { id, material: Material { maps, ..Material::default() } }).unwrap();
    assert_eq!(d.scene.get(id).unwrap().material.maps, maps);
    let wild = MapSettings { triplanar_scale: f32::NAN, triplanar_sharpness: 1.0e6, ..maps };
    d.execute(Command::SetMaterial { id, material: Material { maps: wild, ..Material::default() } }).unwrap();
    let kept = d.scene.get(id).unwrap().material.maps;
    assert_eq!((kept.triplanar_scale, kept.triplanar_sharpness), (1.0, 64.0), "a scale that is not a number takes the default, the sharpness its limit");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.get(id).unwrap().material.maps, maps, "undo restores the settings before");
}

#[test]
fn map_settings_travel_as_json_and_older_materials_load_with_defaults() {
    let maps = MapSettings { projection: MapProjection::Triplanar, triplanar_scale: 2.0, triplanar_sharpness: 3.0, filter: MapFilter::Mipmapped };
    let c = Command::SetMaterial { id: modelcraft_scene::ObjectId(1), material: Material { maps, ..Material::default() } };
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains("\"triplanar\""), "{j}");
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
    // A material written before the settings existed, and one with only some of them.
    let old: Material = serde_json::from_str(r#"{"base_color":[1,1,1,1],"metallic":0,"roughness":0.5,"linked":"tiles.mcmat"}"#).unwrap();
    assert_eq!(old.maps, MapSettings::default());
    let partial: Material = serde_json::from_str(r#"{"base_color":[1,1,1,1],"metallic":0,"roughness":0.5,"maps":{"projection":"triplanar"}}"#).unwrap();
    assert_eq!(partial.maps, MapSettings { projection: MapProjection::Triplanar, ..MapSettings::default() });
    // Default settings are not written, so files without maps stay as they were.
    assert!(!serde_json::to_string(&Material::default()).unwrap().contains("maps"));
}
