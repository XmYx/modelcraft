//! kittest tests of the Attribute Nodes window: nodes added from the browser by keyboard, their
//! settings set with combo boxes, a chain linked by keyboard that drives an attribute, and undo.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::attr_graph::{Func, NodeKind};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::node_editor::Part;

fn harness() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let lever = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Lever".into()), parent: None }).unwrap().created[0];
    let door = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Door".into()), parent: None }).unwrap().created[0];
    let h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    (h, lever, door)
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

fn focus(h: &mut Harness<'static, ModelApp>, part: Part) {
    h.state_mut().attr_nodes.editor.focus(part);
    h.run();
    h.run();
}

fn press(h: &mut Harness<'static, ModelApp>, k: Key) {
    h.key_press(k);
    h.run();
    h.run();
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Add a node from the browser (Shift+A on the canvas), by typing its name.
fn add_node(h: &mut Harness<'static, ModelApp>, name: &str) -> u64 {
    focus(h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    h.event(egui::Event::Text(name.into()));
    h.run();
    press(h, Key::Enter);
    h.state().attr_nodes.editor.selected.expect("the new node is selected")
}

/// Open the combo box `combo` and choose `entry` with the keyboard.
fn choose(h: &mut Harness<'static, ModelApp>, combo: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).focus();
    h.run();
    press(h, Key::Space);
    press(h, Key::ArrowDown);
    for _ in 0..40 {
        if focused_label(h).as_deref() == Some(entry) {
            break;
        }
        press(h, Key::ArrowDown);
    }
    assert_eq!(focused_label(h).as_deref(), Some(entry));
    press(h, Key::Enter);
}

fn link(h: &mut Harness<'static, ModelApp>, from: u64, to: u64, input: usize) {
    focus(h, Part::Output(from, 0));
    press(h, Key::Enter);
    focus(h, Part::Input(to, input));
    press(h, Key::Enter);
}

#[test]
fn a_chain_built_by_keyboard_drives_an_attribute() {
    let (mut h, lever, door) = harness();
    h.run();
    palette(&mut h, "Attribute Nodes");
    assert!(h.state().attr_nodes.open);
    // With no node selected the inspector shows the graph's facts and how to start.
    h.get_by_label("Select a node to change its settings.");
    h.get_by_label("0 nodes, 0 links, 0 groups");
    // Read Lever.translate.x.
    let read = add_node(&mut h, "Read Attribute");
    choose(&mut h, "Object", "Lever");
    h.get_by_role_and_label(Role::ComboBox, "Attribute");
    // Negate it.
    let neg = add_node(&mut h, "Function");
    assert_eq!(h.state().doc.scene.attr_graph.node(neg).unwrap().kind, NodeKind::Function { func: Func::Negate });
    // Drive Door.translate.x.
    let drive = add_node(&mut h, "Drive Attribute");
    choose(&mut h, "Object", "Door");
    let undo = h.state().doc.undo.len();
    link(&mut h, read, neg, 0);
    link(&mut h, neg, drive, 0);
    assert_eq!(h.state().doc.undo.len(), undo + 2, "one undo step per link");
    assert_eq!(h.state().doc.scene.attr_graph.links.len(), 2);
    // Moving the lever moves the door the other way.
    h.state_mut().run(Command::SetTransform {
        id: lever,
        transform: modelcraft_engine::scene::Transform { translation: glam::Vec3::new(2.0, 0.0, 0.0), ..Default::default() },
    });
    h.run();
    assert_eq!(h.state().doc.scene.attr(door, "translate.x"), Some(-2.0));
    // Change the function to Absolute in its settings: the door follows.
    h.state_mut().attr_nodes.editor.selected = Some(neg);
    h.run();
    h.run();
    choose(&mut h, "Function", "Absolute");
    assert_eq!(h.state().doc.scene.attr(door, "translate.x"), Some(2.0));
    // Delete on the driven input unlinks it; undo links it again.
    focus(&mut h, Part::Input(drive, 0));
    press(&mut h, Key::Delete);
    assert_eq!(h.state().doc.scene.attr_graph.links.len(), 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.attr_graph.links.len(), 2);
    // A link that would make a loop is refused.
    link(&mut h, neg, neg, 0);
    assert_eq!(h.state().doc.scene.attr_graph.links.len(), 2);
    // Esc on the canvas takes the focus off it; the pane stays.
    focus(&mut h, Part::Canvas);
    press(&mut h, Key::Escape);
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "the focus left the canvas");
    assert!(h.state().attr_nodes.open, "the pane stays");
}

#[test]
fn a_node_that_drives_nothing_says_why_and_a_condition_has_four_inputs() {
    let (mut h, _lever, _door) = harness();
    h.run();
    palette(&mut h, "Attribute Nodes");
    let drive = add_node(&mut h, "Drive Attribute");
    // No object yet: the node's second line says so.
    let title = format!("Drive Attribute {drive}");
    let says = h
        .root()
        .query_all(egui_kittest::kittest::by())
        .filter_map(|n| n.accesskit_node().label())
        .any(|l| l.starts_with(&title) && l.contains("choose the object"));
    assert!(says, "the node says what it needs");
    // A condition node has four named inputs and a test to choose.
    let cond = add_node(&mut h, "Condition");
    for port in ["A", "B", "Then", "Else"] {
        h.get_by_role_and_label(Role::Button, &format!("{port} input of Condition {cond}, not linked"));
    }
    h.get_by_role_and_label(Role::ComboBox, "Test");
}
