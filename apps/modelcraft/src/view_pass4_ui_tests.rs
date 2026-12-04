//! kittest tests of the UI pass's view stream, slice 4: the Transform tool (move, rotate and scale
//! handles on one pivot), the Axes and Pivot menus and the Snap popover on the main toolbar, by
//! keyboard, and what each pivot mode turns several objects around.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::{Quat, Vec3};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;

use crate::app::{ModelApp, Tool};
use crate::snap_ui::{GizmoSpace, PivotMode};
use crate::ui_tests::{harness, palette};
use crate::viewport::Handle;

fn settle(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

/// Focus the control named `name`, whatever its role (Axes and Pivot read as combo boxes with
/// their choice as value), and press `key`.
fn press_named(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.query_all_by_label(name).next().unwrap_or_else(|| panic!("no {name}")).focus();
    h.run();
    h.key_press(key);
    settle(h);
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.query_all_by_role_and_label(role, name).next().unwrap_or_else(|| panic!("no {name}")).focus();
    h.run();
    h.key_press(key);
    settle(h);
}

fn cube_at(h: &mut Harness<'static, ModelApp>, x: f32) -> ObjectId {
    let id = h.state_mut().doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let mut tr = h.state().doc.scene.get(id).unwrap().transform;
    tr.translation = Vec3::new(x, 0.0, 0.0);
    h.state_mut().run(Command::SetTransform { id, transform: tr });
    id
}

#[test]
fn the_transform_tool_is_on_the_toolbar_the_rail_and_the_t_key() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.key_press(Key::T);
    settle(&mut h);
    assert_eq!(h.state().tool, Tool::Transform);
    let (toolbar, rail) = (crate::actions::Action::ToolTransform.label(), crate::tool_rail::rail_name(crate::actions::Action::ToolTransform));
    assert_eq!(h.get_by_role_and_label(Role::Button, &toolbar).accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(h.get_by_role_and_label(Role::Button, &rail).accesskit_node().toggled(), Some(Toggled::True));
    press(&mut h, Role::Button, &crate::actions::Action::ToolMove.label(), Key::Enter);
    assert_eq!(h.state().tool, Tool::Move);
}

#[test]
fn the_transform_gizmo_moves_rotates_and_scales_from_one_pivot() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.state_mut().tool = Tool::Transform;
    settle(&mut h);
    let rect = h.get_by_label_contains("Viewport, ").rect();
    let cam = h.state().views[0].camera;
    let p = crate::viewport::pivot(h.state_mut()).expect("a pivot");
    let l = crate::viewport::gizmo_len(&cam, rect, p);
    let at = |w: Vec3| crate::viewport::to_screen(&cam, rect, w).expect("on screen");
    let hit = |h: &mut Harness<'static, ModelApp>, w: Vec3| crate::viewport::hit_gizmo(h.state_mut(), 0, rect, at(w)).map(|(t, handle, _, _)| (t, handle));
    assert_eq!(hit(&mut h, p), Some((Tool::Move, Handle::Free)), "the centre moves freely");
    assert_eq!(hit(&mut h, p + Vec3::X * l * 0.6), Some((Tool::Scale, Handle::Axis(0))), "the square end scales");
    assert_eq!(hit(&mut h, p + Vec3::X * l * 0.95), Some((Tool::Move, Handle::Axis(0))), "the arrow moves");
    assert!(matches!(hit(&mut h, p + Vec3::Z * l * 1.3), Some((Tool::Rotate, Handle::Axis(_)))), "the ring rotates");
    // A drag on the X scale end scales along X, end to end.
    let id = h.state().selection[0];
    let start = at(p + Vec3::X * l * 0.6);
    let end = at(p + Vec3::X * l * 1.2);
    h.hover_at(start);
    h.run();
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    // A gizmo drag repaints every frame, so step frames rather than wait for the view to settle.
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(start + (end - start) * (k as f32 / 6.0)));
        h.step();
    }
    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(&mut h);
    let s = h.state().doc.scene.get(id).unwrap().transform.scale;
    assert!(s.x > 1.2 && (s.y - 1.0).abs() < 1e-4, "scaled along X only: {s:?}");
}

#[test]
fn the_pivot_modes_turn_several_objects_around_the_right_points() {
    let mut h = harness();
    h.run();
    let a = cube_at(&mut h, -2.0);
    let b = cube_at(&mut h, 2.0);
    h.state_mut().selection = vec![a, b];
    let half_turn = Quat::from_rotation_y(std::f32::consts::PI);
    let x_after = |h: &mut Harness<'static, ModelApp>, mode: PivotMode| -> (f32, f32) {
        h.state_mut().snaps.pivot = mode;
        let pivot = crate::viewport::pivot(h.state_mut()).unwrap();
        let mut scene = h.state().doc.scene.clone();
        crate::viewport::apply_drag(h.state(), &mut scene, Vec3::ZERO, half_turn, Vec3::ONE, pivot, false);
        (scene.get(a).unwrap().transform.translation.x, scene.get(b).unwrap().transform.translation.x)
    };
    let close = |got: (f32, f32), want: (f32, f32)| (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4;
    // The active object is the last selected (at +2): the other swings round it to +6.
    let got = x_after(&mut h, PivotMode::ActiveObject);
    assert!(close(got, (6.0, 2.0)), "{got:?}");
    let got = x_after(&mut h, PivotMode::SelectionCentre);
    assert!(close(got, (2.0, -2.0)), "about the centre they swap: {got:?}");
    let got = x_after(&mut h, PivotMode::EachOwn);
    assert!(close(got, (-2.0, 2.0)), "each turns in place: {got:?}");
    // Kept in the preferences by key.
    for p in PivotMode::ALL {
        assert_eq!(PivotMode::from_key(p.key()), p);
    }
    assert_eq!(PivotMode::from_key(&crate::prefs::Prefs::default().pivot), PivotMode::ActiveObject);
}

#[test]
fn the_axes_and_pivot_menus_work_by_keyboard() {
    let mut h = harness();
    h.run();
    press_named(&mut h, "Axes", Key::Enter);
    press(&mut h, Role::RadioButton, &GizmoSpace::Local.label(), Key::Enter);
    assert_eq!(h.state().snaps.space, GizmoSpace::Local);
    press_named(&mut h, "Pivot", Key::Enter);
    press(&mut h, Role::RadioButton, &PivotMode::SelectionCentre.label(), Key::Enter);
    assert_eq!(h.state().snaps.pivot, PivotMode::SelectionCentre);
    // Also in the palette.
    palette(&mut h, &crate::actions::Action::Snap(crate::snap_ui::Op::Pivot(PivotMode::EachOwn)).label());
    settle(&mut h);
    assert_eq!(h.state().snaps.pivot, PivotMode::EachOwn);
}

#[test]
fn the_snap_popover_holds_the_steps_geometry_snapping_and_measure() {
    let mut h = harness();
    h.run();
    assert!(!h.state().snap);
    press(&mut h, Role::Button, "Snap Options", Key::Enter);
    press(&mut h, Role::CheckBox, "Snap to Steps", Key::Space);
    assert!(h.state().snap);
    assert!(egui::Popup::is_any_open(&h.ctx), "the popover stays open");
    h.get_by_role_and_label(Role::SpinButton, "Rotate step");
    press(&mut h, Role::CheckBox, &crate::snap_ui::Op::SnapVertices.label(), Key::Space);
    assert!(h.state().snaps.targets.vertex);
    press(&mut h, Role::Button, &crate::snap_ui::Op::Measure.label(), Key::Enter);
    assert!(h.state().snaps.measuring);
}

#[test]
fn the_pivot_menu_is_disabled_with_its_reason_in_component_modes() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    assert!(!h.query_all_by_label("Pivot").next().expect("Pivot").accesskit_node().is_disabled());
    h.key_press(Key::Num4);
    settle(&mut h);
    let node = h.query_all_by_label("Pivot").next().expect("Pivot");
    let n = node.accesskit_node();
    assert!(n.is_disabled(), "components turn around their centre");
    assert!(n.description().is_some_and(|d| d.contains("centre of the selection")), "{:?}", n.description());
    // Pressing it opens nothing.
    press_named(&mut h, "Pivot", Key::Enter);
    assert!(h.query_all_by_role_and_label(Role::RadioButton, &PivotMode::SelectionCentre.label()).next().is_none());
}

/// The keymap's conflict report over every context (the app scope and Model, Sculpt and Paint):
/// none of the keys this pass added clashes with another command's. Two workspace contexts are
/// never active together (a "Model: T" and a "Sculpt: T" never meet), so the report's clashes
/// between two different workspace contexts are not counted.
#[test]
fn the_view_pass_keys_clash_with_nothing_in_any_context() {
    use crate::actions::Action;
    let km = crate::keys::keymap(Default::default());
    let mut added: Vec<Action> =
        vec![Action::ModeObject, Action::ModeVertex, Action::ModeEdge, Action::ModeFace, Action::ToggleComponentMode, Action::ToolTransform];
    added.extend(crate::view_header::ViewCmd::all().into_iter().map(Action::ViewSetting));
    for a in added {
        let clashes: Vec<_> = km
            .conflicts_with(&craft_keymap::CommandRef::from(a.id().as_str()))
            .into_iter()
            .filter(|c| c.kind == craft_keymap::keymap::ConflictKind::Clash)
            .filter(|c| !(c.a.1.scope.is_some() && c.b.1.scope.is_some() && c.a.1.scope != c.b.1.scope))
            .collect();
        assert!(clashes.is_empty(), "{a:?} clashes: {clashes:?}");
    }
}
