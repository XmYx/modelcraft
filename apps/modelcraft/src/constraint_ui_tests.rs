//! Keyboard and accessibility-tree tests of constraints, IK and formulas (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::constraint::{ConstraintKind, IkSolver};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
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

fn pos(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec3 {
    h.state().doc.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn set(h: &mut Harness<'static, ModelApp>, field: &str, v: f64) {
    h.get_by_role_and_label(Role::SpinButton, field).set_value_accesskit(v);
    h.run();
}

/// Three joints up the Y axis by pressing J three times; returns them root first.
fn chain(h: &mut Harness<'static, ModelApp>) -> Vec<ObjectId> {
    h.state_mut().selection.clear();
    let mut ids = Vec::new();
    for _ in 0..3 {
        h.key_press(Key::J);
        h.run();
        ids.push(h.state().selection[0]);
    }
    ids
}

#[test]
fn ik_from_the_palette_follows_its_goal_and_switches_to_fk_and_back() {
    let mut h = harness();
    h.run();
    let j = chain(&mut h);
    // With the end joint selected, IK makes a goal there and selects it.
    palette(&mut h, "Add IK to Joint Chain");
    let goal = h.state().selection[0];
    assert_ne!(goal, j[2]);
    assert!(h.state().status.contains("IK added"), "{}", h.state().status);
    h.get_by_role_and_label(Role::TreeItem, "Joint.2 goal");
    assert_eq!(pos(&h, goal), Vec3::Y * 2.0);
    // Type the goal's position: the chain reaches it in the same step.
    set(&mut h, "Position X", 1.0);
    set(&mut h, "Position Y", 1.0);
    assert!((pos(&h, j[2]) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-3, "{:?}", pos(&h, j[2]));
    assert_eq!(crate::rig_ui::bone_lines(h.state()).len(), 3 * 3 + 2 * 12 + 1, "a guide from the end joint to the goal");
    // The end joint's Properties list the constraint: a switch, a blend field, a solver, remove.
    h.state_mut().select_only(j[2]);
    h.run();
    let switch = h.get_by_role_and_label(Role::CheckBox, "IK (IK)");
    assert_eq!(switch.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_role_and_label(Role::Button, "Remove IK");
    h.get_by_label("2 bones reach Joint.2 goal");
    set(&mut h, "IK IK blend", 0.0);
    assert!((pos(&h, j[2]) - Vec3::Y * 2.0).length() < 1e-3, "blended out: the joints' own pose");
    set(&mut h, "IK IK blend", 1.0);
    // Match FK to IK keeps the pose and blends the IK out; Match IK to FK goes back.
    let before = pos(&h, j[1]);
    palette(&mut h, "Match FK to IK");
    let id = h.state().doc.scene.constraints.list()[0].id;
    assert_eq!(h.state().doc.scene.constraints.get(id).map(|c| c.weight), Some(0.0));
    assert!((pos(&h, j[1]) - before).length() < 1e-3);
    palette(&mut h, "Match IK to FK");
    assert_eq!(h.state().doc.scene.constraints.get(id).map(|c| c.weight), Some(1.0));
    assert!((pos(&h, j[1]) - before).length() < 1e-3);
    // The solver is a combo box named by its label; pick another by keyboard.
    let combo = h.get_by_role_and_label(Role::ComboBox, "Solver");
    combo.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Joint by joint").click();
    h.run();
    assert!(matches!(h.state().doc.scene.constraints.get(id).map(|c| &c.kind), Some(ConstraintKind::Ik { solver: IkSolver::Ccd, .. })));
    // Switch it off with Space on the checkbox, then undo.
    h.get_by_role_and_label(Role::CheckBox, "IK (IK)").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().doc.scene.constraints.get(id).map(|c| c.enabled), Some(false));
    assert!((pos(&h, j[2]) - before).length() > 0.1 || (pos(&h, j[1]) - before).length() < 1e-3);
    palette(&mut h, "Undo");
    assert_eq!(h.state().doc.scene.constraints.get(id).map(|c| c.enabled), Some(true));
    // Remove from the palette; without a constraint the action says so.
    palette(&mut h, "Remove Constraints");
    assert!(h.state().doc.scene.constraints.list().is_empty());
    palette(&mut h, "Remove Constraints");
    assert_eq!(h.state().status, "The selected objects have no constraints");
    palette(&mut h, "Match FK to IK");
    assert_eq!(h.state().status, "Select a joint of an IK chain first");
    assert_eq!(h.get_by_label("Select a joint of an IK chain first").accesskit_node().live(), egui::accesskit::Live::Polite);
}

#[test]
fn constraints_formulas_and_driven_keys_from_properties() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let leader = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let follower = h.state().selection[0];
    set(&mut h, "Position X", 3.0);
    // Nothing to follow: the action explains the selection order.
    palette(&mut h, "Constrain Position");
    assert_eq!(h.state().status, "Select what to follow, then the object to constrain");
    // Leader first, follower last.
    h.state_mut().selection = vec![leader, follower];
    palette(&mut h, "Constrain as Child");
    assert!(h.state().status.contains("Constrained to 1 objects"), "{}", h.state().status);
    assert_eq!(pos(&h, follower), Vec3::new(3.0, 0.0, 0.0), "the offset is kept");
    h.state_mut().select_only(leader);
    h.run();
    set(&mut h, "Rotation Y", 90.0);
    assert!((pos(&h, follower) - Vec3::new(0.0, 0.0, -3.0)).length() < 1e-3, "{:?}", pos(&h, follower));
    // Half weight from the follower's Properties.
    h.state_mut().select_only(follower);
    h.run();
    h.get_by_label("Constraints (1)");
    h.get_by_label("Follows Cube");
    set(&mut h, "Parent constraint weight", 0.5);
    assert!((pos(&h, follower) - Vec3::new(1.5, 0.0, -1.5)).length() < 0.4, "{:?}", pos(&h, follower));
    // A formula typed into the new-formula field and confirmed with the button.
    let field = h.get_by_role_and_label(Role::TextInput, "New formula");
    field.focus();
    h.run();
    h.event(egui::Event::Text("frame * 0.5 + 1".into()));
    h.run();
    h.get_by_role_and_label(Role::Button, "Set Formula").click();
    h.run();
    assert_eq!(h.state().doc.scene.constraints.list().len(), 2);
    h.get_by_role_and_label(Role::TextInput, "Formula for translate.x");
    // The formula drives translate.x; the parent constraint runs too, in list order.
    h.state_mut().doc.set_frame(4.0);
    h.run();
    // A bad formula is refused with a message and nothing changes.
    h.get_by_role_and_label(Role::TextInput, "New formula").focus();
    h.run();
    h.event(egui::Event::Text("1 +".into()));
    h.run();
    h.get_by_role_and_label(Role::Button, "Set Formula").click();
    h.run();
    assert!(h.state().status.contains("failed"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.constraints.list().len(), 2);
    // A driven key needs a driver: the button is disabled with one object selected.
    assert!(h.get_by_role_and_label(Role::Button, "Set Driven Key").accesskit_node().is_disabled());
    h.state_mut().selection = vec![leader, follower];
    h.run();
    h.get_by_role_and_label(Role::Button, "Set Driven Key").click();
    h.run();
    assert!(h.state().doc.scene.constraints.list().iter().any(|c| matches!(c.kind, ConstraintKind::Driven { .. })), "{}", h.state().status);
    // Bake: the constraints are switched off and the follower has keys.
    h.state_mut().select_only(follower);
    palette(&mut h, "Bake Constraints to Keys");
    assert!(h.state().doc.scene.anim.is_animated(follower));
    assert!(h.state().doc.scene.constraints.list().iter().all(|c| !c.enabled));
    let off = h.get_by_role_and_label(Role::CheckBox, "Parent constraint (As child)");
    assert_eq!(off.accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
}

#[test]
fn a_driven_key_curve_is_edited_key_by_key_from_properties() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let lever = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let door = h.state().selection[0];
    let key = |d: f64, v: f64| modelcraft_engine::RigCommand::SetDrivenKey {
        driver: lever,
        driver_path: "translate.y".into(),
        target: door,
        path: "rotate.y".into(),
        driver_value: Some(d),
        value: Some(v),
    };
    h.state_mut().doc.execute(modelcraft_engine::Command::Rig(key(0.0, 0.0))).unwrap();
    h.state_mut().doc.execute(modelcraft_engine::Command::Rig(key(1.0, 90.0))).unwrap();
    h.state_mut().select_only(door);
    h.run();
    let name = h.state().doc.scene.constraints.list()[0].name.clone();
    h.get_by_role_and_label(Role::Image, &format!("{name} curve: 2 keys, driver 0 to 1, value 0 to 90"));
    // The second key's value typed in: one undo step, and the door follows.
    let undo = h.state().doc.undo.len();
    set(&mut h, &format!("{name} key 2 value"), 45.0);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let curve = |h: &Harness<'static, ModelApp>| match &h.state().doc.scene.constraints.list()[0].kind {
        ConstraintKind::Driven { curve, .. } => curve.keys.iter().map(|k| (k.t, k.v)).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!(curve(&h), vec![(0.0, 0.0), (1.0, 45.0)]);
    // A key at the current pose: the lever moved to 2.
    h.state_mut().doc.scene.edit(lever).unwrap().transform.translation.y = 2.0;
    h.run();
    let add = format!("Key {name} at the current pose");
    h.get_by_role_and_label(Role::Button, &add).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(curve(&h).len(), 3, "{}", h.state().status);
    // Removing the first key by keyboard.
    h.get_by_role_and_label(Role::Button, &format!("Remove key 1 of {name}")).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(curve(&h).first().map(|k| k.0), Some(1.0));
}

#[test]
fn a_constraint_shows_as_a_tag_in_the_scene_row_and_switches_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let leader = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let follower = h.state().selection[0];
    h.state_mut().selection = vec![leader, follower];
    palette(&mut h, "Constrain as Child");
    let mark = "As child constraint Parent constraint: Sphere";
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, mark).accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, mark).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.constraints.list().iter().all(|c| !c.enabled), "switched off from the row");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, mark).accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    // The cube has no constraint, so no mark.
    assert!(h.query_by_label("As child constraint Parent constraint: Cube").is_none());
    let _ = follower;
}

#[test]
fn shake_from_the_palette_moves_the_object_and_its_fields_change_it() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Shake");
    assert!(h.state().status.contains("1 objects shake"), "{}", h.state().status);
    assert!(matches!(h.state().doc.scene.constraints.list()[0].kind, ConstraintKind::Shake { .. }));
    // Again: it already shakes, so nothing is added.
    palette(&mut h, "Shake");
    assert_eq!(h.state().status, "Select objects that do not shake yet");
    assert_eq!(h.state().doc.scene.constraints.list().len(), 1);
    // A whole unit along X from the Properties field, one undo step.
    let undo = h.state().doc.undo.len();
    set(&mut h, "Shake move along X", 1.0);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let moved: Vec<f32> = (0..24)
        .map(|f| {
            h.state_mut().doc.set_frame(f64::from(f));
            h.run();
            pos(&h, cube).x
        })
        .collect();
    assert!(moved.iter().all(|x| x.abs() <= 1.0 + 1e-4));
    assert!(moved.iter().any(|x| x.abs() > 0.1), "{moved:?}");
    for name in ["Shake turn about Y", "Shake size change", "Shake changes a second"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    let before = match h.state().doc.scene.constraints.list()[0].kind {
        ConstraintKind::Shake { seed, .. } => seed,
        _ => unreachable!(),
    };
    h.get_by_role_and_label(Role::Button, "Another pattern for Shake").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(matches!(h.state().doc.scene.constraints.list()[0].kind, ConstraintKind::Shake { seed, .. } if seed == before.wrapping_add(1)));
}
