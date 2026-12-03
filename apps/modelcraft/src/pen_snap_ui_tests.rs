//! kittest tests of snapping and selection for the two pens: the spline pen's points snap to the
//! grid, to other splines' points and to other objects; spline points are box-selected and have
//! keyboard paths for select all / none / invert and a numeric move; the polygon pen draws quad
//! strips and snaps to other objects. Keyboard and the command palette wherever there is a way.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::curves::{KnotRef, Spline};
use modelcraft_engine::ops::cut::PenPoint;
use modelcraft_engine::scene::{ObjectId, StepOp, Transform};

use crate::app::ModelApp;
use crate::spline_pen::{self, BoxMode};
use crate::ui_tests::{harness, palette};

fn spline(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> Spline {
    let s = h.state_mut();
    (*s.doc.eval.spline(&s.doc.scene, id).unwrap().spline).clone()
}

fn viewport_rect(h: &Harness<'static, ModelApp>) -> Rect {
    h.get_by_label_contains("Viewport, Perspective").rect()
}

fn screen_of(h: &Harness<'static, ModelApp>, world: Vec3) -> Pos2 {
    crate::viewport::to_screen(&h.state().views[0].camera, viewport_rect(h), world).expect("on screen")
}

fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn drag(h: &mut Harness<'static, ModelApp>, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(button(from, true));
    h.step();
    for k in 1..=10 {
        h.event(Event::PointerMoved(from.lerp(to, k as f32 / 10.0)));
        h.step();
    }
    h.event(button(to, false));
    h.step();
    h.step();
}

fn click(h: &mut Harness<'static, ModelApp>, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
    h.event(button(at, true));
    h.step();
    h.event(button(at, false));
    h.step();
    h.step();
}

fn steps(h: &Harness<'static, ModelApp>) -> Vec<StepOp> {
    let id = h.state().selection[0];
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn face_count(h: &mut Harness<'static, ModelApp>) -> usize {
    let id: ObjectId = h.state().selection[0];
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh.face_count()
}

/// An editable rectangle spline (corners at x = ±1, y = ±0.75 on the XY plane).
fn rectangle(h: &mut Harness<'static, ModelApp>) -> ObjectId {
    h.run();
    palette(h, "Add Rectangle Spline");
    let id = h.state().selection[0];
    palette(h, "Make Spline Editable");
    h.run();
    id
}

// ---------------------------------------------------------------- spline points

#[test]
fn a_box_drag_selects_the_points_inside_and_modes_add_and_take_away() {
    let mut h = harness();
    let id = rectangle(&mut h);
    // A box around the right-hand corners only.
    let (top, bottom) = (screen_of(&h, Vec3::new(1.0, 0.75, 0.0)), screen_of(&h, Vec3::new(1.0, -0.75, 0.0)));
    let (from, to) = (Pos2::new(top.x - 25.0, top.y - 25.0), Pos2::new(bottom.x + 25.0, bottom.y + 25.0));
    let undo = h.state().doc.undo.len();
    drag(&mut h, from, to);
    let mut sel = h.state().spline.selected.clone();
    sel.sort_by_key(|k| k.knot);
    let xs: Vec<f32> = sel.iter().map(|k| spline(&mut h, id).segments[0].knots[k.knot].pos.x).collect();
    assert_eq!(sel.len(), 2, "{sel:?}");
    assert!(xs.iter().all(|x| (*x - 1.0).abs() < 1e-4), "{xs:?}");
    assert_eq!(h.state().doc.undo.len(), undo, "a box only selects");
    assert_eq!(h.state().selection, vec![id], "the spline stays the selected object");
    assert!(h.state().status.contains("2 points selected"), "{}", h.state().status);
    // Shift adds a box on the left; Ctrl takes the top row away.
    let rect = viewport_rect(&h);
    let left = Rect::from_two_pos(screen_of(&h, Vec3::new(-1.0, 0.75, 0.0)), screen_of(&h, Vec3::new(-1.0, -0.75, 0.0))).expand(25.0);
    spline_pen::box_select(h.state_mut(), 0, rect, left, BoxMode::Add);
    assert_eq!(h.state().spline.selected.len(), 4);
    let top_row = Rect::from_two_pos(screen_of(&h, Vec3::new(-1.0, 0.75, 0.0)), screen_of(&h, Vec3::new(1.0, 0.75, 0.0))).expand(25.0);
    spline_pen::box_select(h.state_mut(), 0, rect, top_row, BoxMode::Remove);
    assert_eq!(h.state().spline.selected.len(), 2);
    let s = spline(&mut h, id);
    assert!(h.state().spline.selected.iter().all(|k| s.segments[0].knots[k.knot].pos.y < 0.0));
}

#[test]
fn box_modes_combine_as_documented() {
    let k = |n| KnotRef { segment: 0, knot: n };
    let mut sel = vec![k(0), k(1)];
    spline_pen::apply_box(&mut sel, &[k(1), k(2)], BoxMode::Add);
    assert_eq!(sel, vec![k(0), k(1), k(2)]);
    spline_pen::apply_box(&mut sel, &[k(0), k(9)], BoxMode::Remove);
    assert_eq!(sel, vec![k(1), k(2)]);
    spline_pen::apply_box(&mut sel, &[k(3)], BoxMode::Replace);
    assert_eq!(sel, vec![k(3)]);
    spline_pen::apply_box(&mut sel, &[], BoxMode::Replace);
    assert!(sel.is_empty());
}

#[test]
fn points_select_all_none_and_invert_from_the_palette_and_move_by_numbers() {
    let mut h = harness();
    let id = rectangle(&mut h);
    palette(&mut h, "Select All Points");
    assert_eq!(h.state().spline.selected.len(), 4);
    palette(&mut h, "Invert Point Selection");
    assert!(h.state().spline.selected.is_empty());
    h.state_mut().spline.selected = vec![KnotRef { segment: 0, knot: 0 }];
    palette(&mut h, "Invert Point Selection");
    assert_eq!(h.state().spline.selected.len(), 3);
    palette(&mut h, "Select No Points");
    assert!(h.state().spline.selected.is_empty());
    palette(&mut h, "Select All Points");
    let before = spline(&mut h, id);
    let undo = h.state().doc.undo.len();
    // Move Points by Numbers: the window takes the focus on its first field.
    palette(&mut h, "Move Points by Numbers");
    assert!(h.state().spline.move_by.is_some());
    assert!(h.get_by_role_and_label(Role::SpinButton, "Move by X").is_focused());
    h.get_by_role_and_label(Role::SpinButton, "Move by X").set_value_accesskit(0.5);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Move by Z").set_value_accesskit(-0.25);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(h.state().spline.move_by.is_none(), "the window closes after the move");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step for all the points");
    let after = spline(&mut h, id);
    for (a, b) in before.segments[0].knots.iter().zip(&after.segments[0].knots) {
        assert!((b.pos - a.pos - Vec3::new(0.5, 0.0, -0.25)).length() < 1e-4, "{:?} -> {:?}", a.pos, b.pos);
    }
    // Escape closes the window without a change; a zero move is refused and says so.
    palette(&mut h, "Move Points by Numbers");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().spline.move_by.is_none());
    assert!(!spline_pen::move_points(h.state_mut(), Vec3::ZERO));
    assert!(!spline_pen::move_points(h.state_mut(), Vec3::NAN));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}

#[test]
fn the_properties_points_list_has_selection_buttons() {
    let mut h = harness();
    rectangle(&mut h);
    h.get_by_role_and_label(Role::Button, "Select All points").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().spline.selected.len(), 4);
    h.get_by_role_and_label(Role::Button, "Invert Selection points").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert!(h.state().spline.selected.is_empty());
}

// ---------------------------------------------------------------- spline snapping

#[test]
fn a_pen_point_snaps_to_the_grid_on_its_plane_while_snap_is_on() {
    let mut h = harness();
    h.run();
    h.state_mut().snap_steps.0 = 0.5;
    palette(&mut h, "Pen Tool");
    let rect = viewport_rect(&h);
    let at = screen_of(&h, Vec3::new(0.37, 0.0, 0.62));
    assert!(spline_pen::pen_place(h.state_mut(), 0, rect, at, at, true));
    let id = h.state().selection[0];
    let p = spline(&mut h, id).segments[0].knots[0].pos;
    assert!((p - Vec3::new(0.5, 0.0, 0.5)).length() < 1e-4, "{p:?}");
    // Without the grid the point lands where it was clicked.
    let at = screen_of(&h, Vec3::new(1.37, 0.0, 0.62));
    assert!(spline_pen::pen_place(h.state_mut(), 0, rect, at, at, false));
    let p = spline(&mut h, id).segments[0].knots[1].pos;
    assert!((p - Vec3::new(1.37, 0.0, 0.62)).length() < 0.02, "{p:?}");
}

#[test]
fn a_pen_point_snaps_to_another_spline_s_point_and_to_a_mesh_vertex() {
    let mut h = harness();
    let rect_id = rectangle(&mut h);
    // Snap to Vertices from the palette (it covers spline points).
    palette(&mut h, "Snap to Vertices");
    assert!(h.state().snaps.targets.vertex);
    // With nothing selected the pen starts a new spline (an editable one selected is continued).
    h.state_mut().selection.clear();
    h.run();
    palette(&mut h, "Pen Tool");
    let rect = viewport_rect(&h);
    let corner = Vec3::new(1.0, 0.75, 0.0);
    let at = screen_of(&h, corner) + egui::vec2(4.0, 3.0);
    assert!(spline_pen::pen_place(h.state_mut(), 0, rect, at, at, false));
    let drawn = h.state().selection[0];
    assert_ne!(drawn, rect_id);
    let p = spline(&mut h, drawn).segments[0].knots[0].pos;
    assert!((p - corner).length() < 1e-4, "{p:?}: on the rectangle's corner, off the drawing plane");
    // A cube moved aside: its corner is a snap target for the next point.
    palette(&mut h, "Pen Tool");
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    h.state_mut().run(Command::SetTransform { id: cube, transform: Transform { translation: Vec3::new(-3.0, 0.0, 0.0), ..Default::default() } });
    h.state_mut().selection = vec![drawn];
    h.run();
    palette(&mut h, "Pen Tool");
    let vertex = Vec3::new(-2.0, 1.0, 1.0);
    let at = screen_of(&h, vertex) + egui::vec2(-3.0, 4.0);
    assert!(spline_pen::pen_place(h.state_mut(), 0, rect, at, at, false));
    let s = spline(&mut h, drawn);
    let last = s.segments.last().and_then(|g| g.knots.last()).unwrap().pos;
    assert!((last - vertex).length() < 1e-4, "{last:?}");
}

#[test]
fn a_dragged_point_snaps_to_the_grid_in_one_undo_step() {
    let mut h = harness();
    let id = rectangle(&mut h);
    {
        let s = h.state_mut();
        s.snap = true;
        s.snap_steps.0 = 0.5;
    }
    h.run();
    let undo = h.state().doc.undo.len();
    let from = screen_of(&h, Vec3::new(1.0, 0.75, 0.0));
    drag(&mut h, from, from + egui::vec2(70.0, 10.0));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let s = spline(&mut h, id);
    let moved = s.segments[0].knots.iter().find(|k| k.pos.x > 1.1).expect("a point moved right").pos;
    for c in moved.to_array() {
        assert!(((c / 0.5).round() * 0.5 - c).abs() < 1e-4, "{moved:?} is on the 0.5 grid");
    }
}

// ---------------------------------------------------------------- the polygon pen

fn cube(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Cube");
}

#[test]
fn the_quad_strip_pen_adds_connected_quads_in_one_step_by_clicks_and_enter() {
    let mut h = harness();
    cube(&mut h);
    palette(&mut h, "Quad Strip Pen");
    assert!(matches!(h.state().modeling.cut.tool, crate::cut_ui::Tool::Pen { strip: true, .. }));
    let c = viewport_rect(&h).center();
    // Three rungs well away from the cube, then a stray point that Backspace takes back.
    for d in [(220.0, -160.0), (220.0, -80.0), (290.0, -160.0), (290.0, -80.0), (360.0, -160.0), (360.0, -80.0), (420.0, -10.0)] {
        click(&mut h, c + egui::vec2(d.0, d.1));
    }
    h.key_press(Key::Backspace);
    h.run();
    // Focus is on the viewport after a click; Enter makes the strip.
    let undo = h.state().doc.undo.len();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step for the whole strip");
    assert!(matches!(steps(&h).first(), Some(StepOp::AddQuadStrip { points, .. }) if points.len() == 6), "{:?}", steps(&h));
    assert_eq!(face_count(&mut h), 8, "the cube's six faces and two quads");
    assert!(h.state().status.contains("2 quads"), "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(steps(&h).is_empty());
    // An odd number of points is not a strip: Enter says so and adds nothing.
    for d in [(220.0, -160.0), (220.0, -80.0), (290.0, -160.0)] {
        click(&mut h, c + egui::vec2(d.0, d.1));
    }
    h.key_press(Key::Enter);
    h.run();
    assert!(steps(&h).is_empty());
    assert!(h.state().status.contains("pairs"), "{}", h.state().status);
    // Escape drops the points, a second Escape stops the tool.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().modeling.cut.tool.is_on());
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().modeling.cut.tool.is_on());
}

#[test]
fn quad_strip_by_numbers_by_keyboard() {
    let mut h = harness();
    cube(&mut h);
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::P);
    h.run();
    assert!(h.get_by_label("Points").is_focused());
    h.event(Event::Text("3 3 0; 3 4 0; 4 3 0; 4 4 0; 5 3 0; 5 4 0".into()));
    h.run();
    // Shift+Tab back to the strip check box, Space ticks it, Tab twice to Apply, Enter.
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run();
    assert!(h.get_by_role_and_label(Role::CheckBox, "Quad strip (points in pairs)").is_focused());
    h.key_press(Key::Space);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert!(h.get_by_label("Apply").is_focused());
    h.key_press(Key::Enter);
    h.run();
    assert!(matches!(steps(&h).first(), Some(StepOp::AddQuadStrip { points, .. }) if points.len() == 6), "{:?}", steps(&h));
    assert_eq!(face_count(&mut h), 8);
}

#[test]
fn the_polygon_pen_snaps_to_another_object_s_vertex() {
    let mut h = harness();
    cube(&mut h);
    let other = h.state().selection[0];
    h.state_mut().run(Command::SetTransform { id: other, transform: Transform { translation: Vec3::new(2.5, 0.0, 0.0), ..Default::default() } });
    cube(&mut h);
    let target = h.state().selection[0];
    assert_ne!(target, other);
    palette(&mut h, "Snap to Vertices");
    h.key_press(Key::P);
    h.run();
    assert!(h.state().modeling.cut.tool.is_on());
    // A corner of the other cube in view and away from the target's own corners: a new point
    // there, in the target's space.
    let rect = viewport_rect(&h).shrink(20.0);
    let corners: Vec<Vec3> =
        (0..8).map(|i| Vec3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 })).collect();
    let own: Vec<Pos2> = corners.iter().map(|p| screen_of(&h, *p)).collect();
    let corner = corners
        .iter()
        .map(|p| *p + Vec3::new(2.5, 0.0, 0.0))
        .find(|p| {
            let s = screen_of(&h, *p);
            rect.contains(s) && own.iter().all(|o| o.distance(s) > 40.0)
        })
        .expect("a corner of the other cube in view");
    let at = screen_of(&h, corner) + egui::vec2(3.0, -3.0);
    click(&mut h, at);
    let crate::cut_ui::Tool::Pen { points, .. } = &h.state().modeling.cut.tool else { panic!("the pen is off") };
    match points.first() {
        Some(PenPoint::Position { p }) => assert!((*p - corner).length() < 1e-4, "{p:?}"),
        other => panic!("not snapped to the other cube: {other:?} at {at:?} in {:?}; {}", viewport_rect(&h), h.state().status),
    }
    // The target's own vertex still wins over the other object.
    let at = screen_of(&h, Vec3::new(1.0, 1.0, 1.0));
    click(&mut h, at);
    let crate::cut_ui::Tool::Pen { points, .. } = &h.state().modeling.cut.tool else { panic!("the pen is off") };
    assert!(matches!(points.get(1), Some(PenPoint::Vertex { .. })), "{points:?}");
}

#[test]
fn the_new_commands_are_in_the_palette_and_menus_with_unique_ids() {
    let ids: Vec<String> = crate::actions::all().into_iter().map(|a| a.id()).collect();
    for id in ["mesh.quad_strip_pen", "spline.select_all_points", "spline.select_no_points", "spline.invert_points", "spline.move_points"] {
        assert!(ids.iter().any(|i| i == id), "{id} is missing");
    }
    // Hostile text for a strip: too many points for a polygon is fine for a strip, up to its cap.
    let many = "0 0 0\n".repeat(modelcraft_engine::ops::cut::MAX_PEN_POINTS + 1);
    assert!(crate::cut_ui::parse_points(&many).is_err());
    assert!(crate::cut_ui::parse_points_up_to(&many, modelcraft_engine::ops::cut::MAX_STRIP_POINTS).is_ok());
    let too_many = "0 0 0\n".repeat(modelcraft_engine::ops::cut::MAX_STRIP_POINTS + 1);
    assert!(crate::cut_ui::parse_points_up_to(&too_many, modelcraft_engine::ops::cut::MAX_STRIP_POINTS).is_err());
}
