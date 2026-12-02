//! Importing a groom in the app (egui_kittest): Import Hair Curves is in the palette and the
//! Hair menu, asks for a mesh first, and the picked file becomes hair on the mesh in one undo
//! step.

use egui::{Key, Modifiers};
use modelcraft_engine::scene::ObjectKind;

use crate::hair_ui::HairAction;
use crate::ui_tests::{harness, palette};

const GROOM: &str = "#usda 1.0\ndef BasisCurves \"Guides\"\n{\n    uniform token type = \"linear\"\n    int[] curveVertexCounts = [2, 2]\n    point3f[] points = [(0, 0, 0), (0, 0.5, 0), (0.5, 0, 0.5), (0.5, 0.5, 0.5)]\n}\n";

#[test]
fn import_hair_curves_asks_for_a_mesh_then_makes_hair_in_one_undo_step() {
    assert!(HairAction::all().contains(&HairAction::ImportCurves));
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    // Without a mesh the palette command says what to select and opens nothing.
    palette(&mut h, "Import Hair Curves");
    assert!(h.state().status.contains("Select the mesh"), "{}", h.state().status);
    palette(&mut h, "Add Plane");
    let plane = *h.state().selection.first().expect("the plane is selected");
    let dir = std::env::temp_dir().join(format!("mc-groom-ui-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("groom.usda");
    std::fs::write(&path, GROOM).unwrap();
    let undo = h.state().doc.undo.len();
    // What the action does with the file it picks.
    assert!(crate::hair_ui::import_curves_from(h.state_mut(), &path.display().to_string()), "{}", h.state().status);
    h.run();
    let hair = *h.state().selection.first().unwrap();
    assert!(matches!(h.state().doc.scene.get(hair).unwrap().kind, ObjectKind::Hair { .. }));
    assert_eq!(h.state().doc.scene.get(hair).unwrap().parent, Some(plane));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.state().status.contains("2 curves read as guides"), "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(h.state().doc.scene.get(hair).is_none());
    let _ = std::fs::remove_dir_all(dir);
}
