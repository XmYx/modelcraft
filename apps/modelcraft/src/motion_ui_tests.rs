//! Import Motion Capture from the app: the action is in the palette and a file becomes keyed
//! joints in one undo step (the file dialog itself cannot run in a test).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::ModelApp;
use crate::args::Cli;

const BVH: &str = "HIERARCHY ROOT Pelvis { OFFSET 0 0 0 CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation \
                   End Site { OFFSET 0 20 0 } } MOTION Frames: 2 Frame Time: 0.0416667 0 100 0 0 0 0 10 100 0 0 0 45";

#[test]
fn a_bvh_file_imports_as_keyed_joints_and_undoes_by_keyboard() {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    // The action is listed in the command palette under its label.
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Import Motion Capture".into()));
    h.run();
    assert!(h.query_by_label_contains("Import Motion Capture").is_some());
    h.key_press(Key::Escape);
    h.run();
    let dir = std::env::temp_dir().join(format!("mc-motion-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hop.bvh");
    std::fs::write(&path, BVH).unwrap();
    crate::rig_ui::import_motion(h.state_mut(), &path);
    h.run();
    assert!(h.state().status.contains("1 joints, 2 frames"), "{}", h.state().status);
    let pelvis = h.state().doc.scene.objects().iter().find(|o| o.name == "Pelvis").map(|o| o.id).unwrap();
    assert!((h.state().doc.scene.attr(pelvis, "translate.y").unwrap() - 1.0).abs() < 1e-5, "centimetres to metres");
    h.get_by_role_and_label(Role::TreeItem, "Pelvis");
    h.get_by_role_and_label(Role::TreeItem, "Pelvis end");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(h.state().doc.scene.get(pelvis).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
