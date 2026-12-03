//! kittest tests of the render and smoothing tags, by keyboard: added from the command palette,
//! edited in Properties ▸ Organization, shown in the object manager's row.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::TagKind;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

/// A cube with the Organization section of Properties open.
fn organizing() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.get_by_label("Organization").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h
}

fn space_on(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
}

#[test]
fn a_smoothing_tag_comes_from_the_palette_and_its_angle_is_typed_as_one_undo_step() {
    let mut h = organizing();
    let id = h.state().selection[0];
    palette(&mut h, "Add Smoothing Tag");
    assert_eq!(h.state().doc.scene.smoothing_angle(id), Some(40.0));
    h.get_by_label("Smoothing tag");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Smoothing angle").set_value_accesskit(95.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.smoothing_angle(id), Some(95.0));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    // The evaluated cube now carries the tag's normals.
    let scene = h.state().doc.scene.clone();
    let mesh = h.state_mut().doc.eval.evaluate(&scene, id).mesh;
    assert!(mesh.has_custom_normals());
    h.get_by_label("Remove Smoothing Tag").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().doc.scene.tag(id, TagKind::Smoothing).is_none());
}

#[test]
fn render_tag_switches_change_one_ray_kind_each_and_keep_the_rest() {
    let mut h = organizing();
    let id = h.state().selection[0];
    palette(&mut h, "Add Render Tag");
    // A new render tag keeps the object out of renders, as before.
    assert!(!h.state().doc.scene.renders(id));
    space_on(&mut h, "Renders");
    assert!(h.state().doc.scene.renders(id), "Space on Renders puts it back");
    space_on(&mut h, "Seen by the Camera");
    assert_eq!(h.state().doc.scene.render_visibility(id), (false, true, true, false, 0));
    space_on(&mut h, "Casts Shadows");
    assert_eq!(h.state().doc.scene.render_visibility(id), (false, true, false, false, 0), "the camera switch stayed off");
    space_on(&mut h, "Matte");
    h.get_by_role_and_label(Role::SpinButton, "Object ID").set_value_accesskit(7.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render_visibility(id), (false, true, false, true, 7));
    assert!(h.get_by_label("Seen in Reflections").accesskit_node().toggled().is_some());
    h.get_by_label("Render tag");
}

#[test]
fn the_context_entries_offer_only_tags_that_apply_and_remove_works_from_the_palette() {
    use crate::actions::Action;
    use crate::organize_ui::{Op, context_entries};
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    let groups = context_entries(h.state());
    assert_eq!(groups.len(), 1, "nothing to remove yet: no Remove Tag group");
    assert_eq!(groups[0].0.as_deref(), Some("Add Tag"));
    assert!(groups[0].1.contains(&Action::Organize(Op::AddTag(TagKind::Smoothing))));
    assert!(!groups[0].1.contains(&Action::Organize(Op::AddTag(TagKind::LookAt))), "look at needs a second object");
    palette(&mut h, "Add Smoothing Tag");
    let groups = context_entries(h.state());
    assert!(!groups[0].1.contains(&Action::Organize(Op::AddTag(TagKind::Smoothing))), "it has one already");
    assert_eq!(groups[1], (Some("Remove Tag".to_string()), vec![Action::Organize(Op::RemoveTag(TagKind::Smoothing))]));
    palette(&mut h, "Remove Smoothing Tag");
    assert!(h.state().doc.scene.tag(id, TagKind::Smoothing).is_none());
    h.state_mut().selection.clear();
    assert!(context_entries(h.state()).is_empty(), "no selection, no entries");
}

#[test]
fn a_face_selection_is_stored_in_a_tag_and_selected_again() {
    let mut h = organizing();
    let id = h.state().selection[0];
    h.state_mut().mode = crate::app::SelectMode::Face;
    h.state_mut().components = [0u32, 2].into_iter().collect();
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Store Selection in Tag");
    match h.state().doc.scene.tag(id, TagKind::Selection) {
        Some(modelcraft_engine::scene::Tag::Selection { sets }) => {
            assert_eq!(sets.len(), 1);
            assert_eq!(sets[0].indices, vec![0, 2]);
            assert_eq!(sets[0].kind, modelcraft_engine::scene::organize::ComponentKind::Face);
        }
        other => panic!("no selection tag: {other:?}"),
    }
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.get_by_label("Selection tag");
    // Back to object mode with nothing picked; the stored set selects the faces again.
    h.state_mut().mode = crate::app::SelectMode::Object;
    h.state_mut().components.clear();
    h.run();
    h.get_by_label("Select Selection 1").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().mode, crate::app::SelectMode::Face);
    assert_eq!(h.state().components.iter().copied().collect::<Vec<_>>(), vec![0, 2]);
    // Removing the set leaves the tag empty.
    h.get_by_label("Remove Selection 1").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(matches!(h.state().doc.scene.tag(id, TagKind::Selection), Some(modelcraft_engine::scene::Tag::Selection { sets }) if sets.is_empty()));
}
