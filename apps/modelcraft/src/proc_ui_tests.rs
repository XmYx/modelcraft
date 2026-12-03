//! kittest tests of the collision and wrap deformers, driven by the keyboard: added from the
//! palette, their target and side picked in combo boxes, a wrap bound with its button and with
//! the palette action.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::deform::{CollideSide, Deformer};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn deformer_of(h: &Harness<'static, ModelApp>, id: ObjectId) -> (Deformer, Option<ObjectId>) {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Deformer { deformer, target, .. } => (deformer.clone(), *target),
        k => panic!("not a deformer: {k:?}"),
    }
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Open the combo box `combo` and choose the entry `entry` with the keyboard.
fn choose(h: &mut Harness<'static, ModelApp>, combo: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    for _ in 0..10 {
        if focused_label(h).as_deref() == Some(entry) {
            break;
        }
        h.key_press(Key::Tab);
        h.run();
    }
    assert_eq!(focused_label(h).as_deref(), Some(entry));
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn mesh_points(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> Vec<glam::Vec3> {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh.positions().to_vec()
}

#[test]
fn a_collision_deformer_is_set_up_from_the_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let ball = h.state().selection[0];
    palette(&mut h, "Add Collision Deformer");
    let c = h.state().selection[0];
    assert!(matches!(deformer_of(&h, c).0, Deformer::Collide { .. }));
    h.get_by_label("Choose the target object.");
    h.get_by_role_and_label(Role::SpinButton, "Relax passes");
    choose(&mut h, "Target object", "Cube");
    assert_eq!(deformer_of(&h, c).1, Some(cube));
    // The unit sphere sits inside the 2-wide cube: kept outside, every point lands on the cube.
    assert!(mesh_points(&mut h, ball).iter().all(|p| p.abs().max_element() > 1.0 - 1e-3), "pushed out onto the cube");
    choose(&mut h, "Points", "Keep inside");
    assert!(matches!(deformer_of(&h, c).0, Deformer::Collide { side: CollideSide::Inside, .. }));
    assert!(h.get_by_role_and_label(Role::ComboBox, "Points").is_focused(), "focus stays on the picker");
    // One undo step puts the side back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(deformer_of(&h, c).0, Deformer::Collide { side: CollideSide::Outside, .. }));
}

#[test]
fn a_wrap_is_bound_with_its_button_and_from_the_palette() {
    let mut h = harness();
    h.run();
    // Bind Wrap with nothing to bind says what to select.
    palette(&mut h, "Bind Wrap");
    assert!(h.state().status.contains("wrap deformer"), "{}", h.state().status);
    palette(&mut h, "Add Cube");
    let cage = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let ball = h.state().selection[0];
    palette(&mut h, "Add Wrap Deformer");
    let w = h.state().selection[0];
    let rest = mesh_points(&mut h, ball);
    // The button waits for a target.
    assert!(h.get_by_role_and_label(Role::Button, "Bind Wrap").accesskit_node().is_disabled());
    choose(&mut h, "Target object", "Cube");
    assert_eq!(deformer_of(&h, w).1, Some(cage));
    h.get_by_label("Not bound yet: the mesh does not follow its target.");
    // Focus the button and press it.
    h.get_by_role_and_label(Role::Button, "Bind Wrap").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(matches!(deformer_of(&h, w).0, Deformer::Wrap { bind: Some(_), .. }));
    h.get_by_label("Bound: the mesh follows its target.");
    h.get_by_role_and_label(Role::Button, "Bind Again");
    // Moving the cage moves the sphere.
    h.state_mut().run(modelcraft_engine::Command::SetTransform {
        id: cage,
        transform: modelcraft_engine::scene::Transform { translation: glam::Vec3::new(0.0, 3.0, 0.0), ..Default::default() },
    });
    h.run();
    for (a, b) in rest.iter().zip(mesh_points(&mut h, ball)) {
        assert!((*a + glam::Vec3::new(0.0, 3.0, 0.0) - b).length() < 1e-3);
    }
    // Binding again from the palette (with the mesh selected) binds where things are now: one
    // undo step.
    h.state_mut().selection = vec![ball];
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Bind Wrap");
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    assert!(h.state().status.contains("bound"), "{}", h.state().status);
}

#[test]
fn clones_are_traced_into_splines_from_the_palette() {
    let mut h = harness();
    h.run();
    // Nothing to trace yet: the status says what to select.
    palette(&mut h, "Connect Clones");
    assert!(h.state().status.contains("clone generator"), "{}", h.state().status);
    palette(&mut h, "Add Linear Clones");
    let g = h.state().selection[0];
    let before = h.state().doc.scene.objects().len();
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Connect Clones");
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    let spline = h.state().doc.scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Spline { .. })).count();
    assert_eq!(spline, 1, "one spline through the clones");
    // Paths over the playback range: a group with one spline per clone.
    h.state_mut().selection = vec![g];
    palette(&mut h, "Trace Clone Paths");
    let scene = &h.state().doc.scene;
    let group = scene.objects().iter().find(|o| o.name.ends_with("paths")).map(|o| o.id).expect("a paths group");
    assert_eq!(scene.children(group).len(), 5);
    assert_eq!(scene.objects().len(), before + 1 + 1 + 5);
    // Undo takes the paths away in one step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(h.state().doc.scene.get(group).is_none());
}

#[test]
fn a_relax_deformer_is_added_from_the_palette_with_its_passes_and_strength() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Sphere");
    palette(&mut h, "Add Relax Deformer");
    let d = h.state().selection[0];
    assert!(matches!(deformer_of(&h, d).0, Deformer::Relax { iterations: 10, .. }));
    h.get_by_role_and_label(Role::SpinButton, "Passes").set_value_accesskit(3.0);
    h.run();
    h.run();
    assert!(matches!(deformer_of(&h, d).0, Deformer::Relax { iterations: 3, .. }));
    h.get_by_role_and_label(Role::SpinButton, "Strength");
}
