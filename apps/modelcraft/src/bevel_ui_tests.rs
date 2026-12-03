//! kittest tests of bevelled caps: the bevel fields of the Extrude and Text generators, found by
//! role and name in the tree, set by accessibility (one undo step), the pickers driven by keyboard,
//! and the result a closed solid with the bevel in it.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::PolyMesh;
use modelcraft_engine::ops::cap_bevel::{BevelEnds, BevelShape};
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::scene::spline_gen::SplineGen;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, ProceduralCommand};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn mesh(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> std::sync::Arc<PolyMesh> {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh
}

fn closed(m: &PolyMesh) -> bool {
    m.face_count() > 0 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Open a combo box from the keyboard and pick the entry `steps` down from the first.
fn pick_by_keyboard(h: &mut Harness<'static, ModelApp>, combo: &str, steps: usize, want: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    for _ in 0..steps {
        h.key_press(Key::Tab);
        h.run();
    }
    assert_eq!(focused_label(h).as_deref(), Some(want));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.get_by_role_and_label(Role::ComboBox, combo).is_focused(), "focus returns to the picker");
}

fn extrude(h: &Harness<'static, ModelApp>, id: ObjectId) -> modelcraft_engine::ops::spline_gen::ExtrudeOptions {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::SplineGenerator { generator: SplineGen::Extrude(o) } => *o,
        other => panic!("not an extrude: {other:?}"),
    }
}

fn text(h: &Harness<'static, ModelApp>, id: ObjectId) -> Generator {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator } => generator.clone(),
        other => panic!("not a generator: {other:?}"),
    }
}

#[test]
fn an_extruded_star_bevels_from_its_properties_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Extrude");
    let id = h.state().selection[0];
    h.run();
    let plain = mesh(&mut h, id);
    assert!(closed(&plain));
    for (role, name) in [(Role::SpinButton, "Bevel width"), (Role::SpinButton, "Bevel segments"), (Role::ComboBox, "Bevel shape"), (Role::ComboBox, "Bevel on")]
    {
        h.get_by_role_and_label(role, name);
    }
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Bevel width").set_value_accesskit(0.1);
    h.run();
    h.run();
    assert!((extrude(&h, id).bevel.width - 0.1).abs() < 1e-5);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    let bevelled = mesh(&mut h, id);
    assert!(closed(&bevelled), "a closed solid");
    assert!(bevelled.face_count() > plain.face_count());
    assert!((0..bevelled.edge_count() as u32).any(|e| bevelled.edge_hard(e)), "a chamfer's rims are hard edges");
    // Round, by keyboard: custom normals instead of hard edges.
    pick_by_keyboard(&mut h, "Bevel shape", 1, "Round");
    assert_eq!(extrude(&h, id).bevel.shape, BevelShape::Round);
    let round = mesh(&mut h, id);
    assert!(closed(&round) && round.has_custom_normals());
    // The end cap only.
    pick_by_keyboard(&mut h, "Bevel on", 2, "End cap");
    assert_eq!(extrude(&h, id).bevel.ends, BevelEnds::End);
    assert!(closed(&mesh(&mut h, id)));
    // Undo takes the steps back one at a time, to the plain extrusion.
    for _ in 0..3 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    h.run();
    assert_eq!(extrude(&h, id).bevel.width, 0.0);
    assert_eq!(*mesh(&mut h, id), *plain, "no bevel is the extrusion from before");
}

#[test]
fn text_bevels_its_letters_concave_and_holed_ones_included() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Text");
    let id = h.state().selection[0];
    h.run();
    // A concave letter with a hole, in the app's default face: set by the command the field sends.
    let Generator::Text { font, size, depth, letter_spacing, line_spacing, align, .. } = text(&h, id) else { panic!() };
    let set = Generator::Text { text: "ag".into(), font, size, depth, letter_spacing, line_spacing, align, bevel: Default::default() };
    h.state_mut().run(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: set }));
    h.run();
    let plain = mesh(&mut h, id);
    assert!(closed(&plain));
    h.get_by_role_and_label(Role::SpinButton, "Bevel width").set_value_accesskit(0.02);
    h.run();
    h.run();
    assert!(matches!(text(&h, id), Generator::Text { bevel, .. } if (bevel.width - 0.02).abs() < 1e-6));
    let m = mesh(&mut h, id);
    assert!(closed(&m), "bevelled letters stay closed");
    assert!(m.face_count() > plain.face_count());
    let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
    assert_eq!(patches.len(), 2, "still one patch per letter");
    // Text names the ends as faces: the front only.
    pick_by_keyboard(&mut h, "Bevel on", 2, "Front");
    assert!(matches!(text(&h, id), Generator::Text { bevel, .. } if bevel.ends == BevelEnds::End));
    assert!(closed(&mesh(&mut h, id)));
    // A bevel far wider than the strokes is narrowed and said so, never broken.
    h.get_by_role_and_label(Role::SpinButton, "Bevel width").set_value_accesskit(5.0);
    h.run();
    h.run();
    assert!(closed(&mesh(&mut h, id)));
    assert!(h.query_all_by_label_contains("the bevel was").count() >= 1, "the note is shown in Properties");
}
