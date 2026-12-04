//! kittest tests of the Properties part of the panel pass (UI pass, stream `mcui-panels`): no row
//! wider than the panel, Basic under All, Reset to Default, units, by keyboard.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::app::ModelApp;
use crate::args::Cli;

const WINDOW_W: f32 = 1500.0;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(WINDOW_W, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

/// Every control in the Properties panel (right of `left`) ends inside the window, which is the
/// panel's right edge: none is wider than the panel. `what` names the case in the message.
fn nothing_past_the_panel(h: &Harness<'static, ModelApp>, left: f32, what: &str) {
    let roles = [Role::Button, Role::CheckBox, Role::SpinButton, Role::TextInput, Role::ComboBox, Role::RadioButton, Role::Slider, Role::Label];
    let mut seen = 0;
    for n in h.root().query_all(by()) {
        let node = n.accesskit_node();
        // Containers and nodes with no place of their own are skipped.
        let Some(r) = node.bounding_box().filter(|_| roles.contains(&node.role())) else { continue };
        if r.x0 < f64::from(left) || r.x1 <= r.x0 {
            continue;
        }
        seen += 1;
        let name = node.label().unwrap_or_default();
        assert!(r.x1 <= f64::from(WINDOW_W) + 0.5, "{what}: {:?} {name:?} ends at {} past the panel's edge {WINDOW_W}", node.role(), r.x1);
    }
    assert!(seen > 10, "{what}: the panel's controls were found ({seen})");
}

/// The Properties panel's left edge: its page tabs start there.
fn panel_left(h: &Harness<'static, ModelApp>) -> f32 {
    h.get_by_label("All pages").rect().left() - 12.0
}

#[test]
fn no_properties_row_is_wider_than_the_panel() {
    let mut h = harness();
    // An object with a constraint, a formula, a tag and a history step.
    palette(&mut h, "Add Cube");
    let leader = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let follower = h.state().selection[0];
    h.state_mut().selection = vec![leader, follower];
    palette(&mut h, "Constrain as Child");
    h.state_mut().selection = vec![follower];
    assert!(crate::formula_field::set(h.state_mut(), follower, "translate.y", "frame / 2"));
    palette(&mut h, "Add Smoothing Tag");
    palette(&mut h, "Subdivide");
    h.run();
    nothing_past_the_panel(&h, panel_left(&h), "a sphere with a constraint, a formula, a tag and a step");
    // A deformer with a field layer.
    palette(&mut h, "Add Twist Deformer");
    palette(&mut h, "Add Formula Falloff Field");
    h.run();
    nothing_past_the_panel(&h, panel_left(&h), "a deformer with a field layer");
}

#[test]
fn basic_is_the_first_section_under_all_closed_at_first() {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    assert!(h.state().props_pages.all());
    let basic = h.get_by_label("Basic");
    let position = h.get_by_role_and_label(Role::SpinButton, "Position X");
    assert!(basic.rect().top() < position.rect().top(), "Basic comes first");
    // Closed: its fields are not there until it is opened, by keyboard.
    assert!(h.query_by_label("See-through").is_none());
    h.get_by_label("Basic").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.query_all_by_label("See-through").count() >= 1, "Basic opened");
}

#[test]
fn reset_to_default_and_units_on_the_transform_fields() {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    // Lengths show the unit after the number, angles a degree sign.
    let x = h.get_by_role_and_label(Role::SpinButton, "Position X");
    assert!(x.accesskit_node().value().is_some_and(|v| v.ends_with(" m")), "{:?}", x.accesskit_node().value());
    let rx = h.get_by_role_and_label(Role::SpinButton, "Rotation X");
    assert!(rx.accesskit_node().value().is_some_and(|v| v.ends_with('°')), "{:?}", rx.accesskit_node().value());
    // A negative zero rotation reads as 0°.
    let mut t = h.state().doc.scene.get(id).unwrap().transform;
    t.set_euler_degrees(glam::Vec3::new(-0.0, 0.0, 0.0));
    let _ = h.state_mut().run(modelcraft_engine::Command::SetTransform { id, transform: t });
    h.run();
    let rx = h.get_by_role_and_label(Role::SpinButton, "Rotation X");
    assert!(!rx.accesskit_node().value().unwrap_or_default().starts_with('-'), "{:?}", rx.accesskit_node().value());
    h.get_by_role_and_label(Role::SpinButton, "Position X").set_value_accesskit(2.5);
    h.run();
    h.run();
    assert!((h.state().doc.scene.get(id).unwrap().transform.translation.x - 2.5).abs() < 1e-4);
    // Reset to Default from the field's menu, by keyboard (Shift+F10), one undo step.
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Position X").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    h.get_by_label_contains("Reset to Default").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.get(id).unwrap().transform.translation.x, 0.0);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    // The kinds' own fields have no default here: the entry says so.
    let o = h.state().doc.scene.get(id).unwrap().clone();
    assert_eq!(crate::key_marker::default_of(&o, "scale.y"), Some(1.0));
    assert_eq!(crate::key_marker::default_of(&o, "primitive.size.x"), None);
}

#[test]
fn no_paint_panel_row_is_wider_than_the_panel() {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Paint Workspace");
    h.run();
    h.run();
    // The colour fields (Alpha last) and the swatch rows stay inside the panel.
    let left = h.get_by_role_and_label(Role::SpinButton, "Red").rect().left() - 40.0;
    nothing_past_the_panel(&h, left, "the Paint panel at its default width (300 points)");
    let alpha = h.get_by_role_and_label(Role::SpinButton, "Alpha").rect();
    assert!(alpha.right() <= WINDOW_W + 0.5, "Alpha's field ends inside the panel: {alpha:?}");
}
