//! Choosing and editing single hair guides by keyboard and pointer (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::Vec3;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_hair::Guides;

use crate::app::ModelApp;
use crate::hair_guides_ui::{CHOSEN_COLOR, chosen};
use crate::hair_ui::{HairAction, target_hair};
use crate::ui_tests::{harness, palette};

fn guides(h: &Harness<'static, ModelApp>) -> Guides {
    let id = target_hair(h.state()).expect("hair is selected");
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Hair { hair } => hair.guides.clone(),
        _ => panic!("not hair"),
    }
}

fn picked(h: &Harness<'static, ModelApp>) -> Vec<u32> {
    chosen(h.state(), target_hair(h.state()).unwrap())
}

/// A sphere with hair, the hair selected.
fn with_hair() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    palette(&mut h, "Add Hair");
    h.run();
    h
}

/// Focus a named button and press Enter.
fn press(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn guides_are_chosen_by_number_and_bent_lengthened_and_straightened_by_keyboard() {
    let mut h = with_hair();
    let label = |a: HairAction| a.label();
    for a in [
        HairAction::PreviousGuide,
        HairAction::NextGuide,
        HairAction::ClearGuides,
        HairAction::BendGuides,
        HairAction::LengthenGuides,
        HairAction::ShortenGuides,
        HairAction::StraightenGuides,
    ] {
        h.get_by_role_and_label(Role::Button, &label(a));
    }
    assert!(picked(&h).is_empty());
    // Editing with nothing chosen explains instead of doing nothing silently.
    palette(&mut h, &label(HairAction::StraightenGuides));
    assert!(h.state().status.starts_with("Choose hair guides first"), "{}", h.state().status);
    palette(&mut h, &label(HairAction::NextGuide));
    assert_eq!(picked(&h), vec![0]);
    palette(&mut h, &label(HairAction::NextGuide));
    assert_eq!(picked(&h), vec![1]);
    palette(&mut h, &label(HairAction::PreviousGuide));
    assert_eq!(picked(&h), vec![0]);
    palette(&mut h, &label(HairAction::PreviousGuide));
    assert_eq!(picked(&h), vec![guides(&h).len() as u32 - 1], "Previous from the first wraps to the last");
    // A typed number chooses that guide alone.
    h.get_by_role_and_label(Role::SpinButton, "Guide number").set_value_accesskit(5.0);
    h.run();
    assert_eq!(picked(&h), vec![5]);
    assert!(h.state().status.starts_with("Hair guide 5 chosen"), "{}", h.state().status);
    // The viewport draws the chosen guide in its own colour: one strand's segments.
    let per = guides(&h).points_per_strand();
    let lines = crate::hair_ui::guide_lines(h.state());
    assert_eq!(lines.iter().filter(|l| l.2 == CHOSEN_COLOR).count(), per - 1);
    // Bend by a typed tip offset: the tip moves by it, the root and the other guides stay.
    let g0 = guides(&h);
    h.get_by_role_and_label(Role::SpinButton, "Bend tip Y").set_value_accesskit(0.3);
    h.run();
    let undo = h.state().doc.undo.len();
    press(&mut h, &label(HairAction::BendGuides));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one edit, one undo step: {}", h.state().status);
    let g1 = guides(&h);
    assert_eq!(g1.strand(5)[0], g0.strand(5)[0]);
    assert!((g1.strand(5)[per - 1] - g0.strand(5)[per - 1] - Vec3::new(0.0, 0.3, 0.0)).length() < 1e-4);
    assert_eq!(g1.strand(4), g0.strand(4));
    // Lengthen, then straighten: longer, and every point on the root-to-tip line.
    press(&mut h, &label(HairAction::LengthenGuides));
    let g2 = guides(&h);
    assert!(g2.strand_length(5) > g1.strand_length(5) * 1.2);
    palette(&mut h, &label(HairAction::StraightenGuides));
    let g3 = guides(&h);
    let s = g3.strand(5);
    let dir = (s[per - 1] - s[0]).normalize();
    assert!(s.iter().all(|p| (*p - s[0]).cross(dir).length() < 1e-4), "straight");
    // Undo walks back through the edits.
    for want in [&g2, &g1, &g0] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(guides(&h), *want);
    }
    palette(&mut h, &label(HairAction::ClearGuides));
    assert!(picked(&h).is_empty());
}

#[test]
fn a_click_near_a_guide_while_grooming_chooses_it() {
    let mut h = with_hair();
    palette(&mut h, "Groom with the Pointer");
    assert!(h.state().groom.active);
    h.run();
    // The guide tip that lands nearest the middle of the view.
    let rect = h.get_by_label_contains("Viewport, Perspective").rect();
    let hair = target_hair(h.state()).unwrap();
    let emitter = h.state().doc.scene.get(hair).unwrap().parent.unwrap();
    let world = h.state().doc.scene.world_matrix(emitter);
    let cam = h.state().views[0].camera;
    let g = guides(&h);
    let tip = g.points_per_strand() - 1;
    let at = (0..g.len())
        .filter_map(|i| crate::viewport::to_screen(&cam, rect, world.transform_point3(g.strand(i)[tip])))
        .min_by(|a, b| a.distance(rect.center()).total_cmp(&b.distance(rect.center())))
        .unwrap();
    let undo = h.state().doc.undo.len();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(at));
    h.step();
    h.event(button(true));
    h.step();
    h.event(button(false));
    h.step();
    h.run();
    assert_eq!(picked(&h).len(), 1, "a click chose one guide: {}", h.state().status);
    assert_eq!(h.state().selection, vec![hair], "the click did not select something else");
    assert_eq!(h.state().doc.undo.len(), undo, "choosing is not an edit");
    assert!(h.state().status.starts_with("Hair guide"), "{}", h.state().status);
}
