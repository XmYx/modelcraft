//! kittest tests of volume modeling: Mesh to Volume from the palette, the volume's Properties
//! section driven by keyboard (kind, iso value) with one undo step each, the viewport's node for
//! the volume, and the Create menu's Volumes entries.

use std::sync::Arc;

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::sparse_volume::GridClass;
use modelcraft_engine::scene::volume::VolumeObject;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn selected_volume(h: &Harness<'static, ModelApp>) -> Arc<VolumeObject> {
    let id = h.state().selection[0];
    h.state().doc.scene.volume(id).cloned().expect("a volume is selected")
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, label: &str, key: Key) {
    h.get_by_role_and_label(role, label).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn a_mesh_becomes_a_volume_whose_properties_work_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Sphere");
    let sphere = h.state().selection[0];
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Mesh to Volume");
    let v = h.state().selection[0];
    assert_ne!(v, sphere, "the new volume is selected");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert!(!h.state().doc.scene.get(sphere).unwrap().visible, "the mesh is hidden");
    assert_eq!(selected_volume(&h).class(), GridClass::Sdf);
    h.run();
    // The viewport publishes a node for the volume, selected.
    let name = h.state().doc.scene.get(v).unwrap().name.clone();
    assert!(
        h.get_all_by_role(Role::ListItem)
            .any(|n| n.accesskit_node().label().as_deref() == Some(name.as_str()) && n.accesskit_node().is_selected() == Some(true)),
        "a selected node named {name}"
    );
    // The kind is a pair of radio buttons named after their labels.
    let sdf = h.get_by_role_and_label(Role::RadioButton, "Signed distance, volume kind");
    assert_eq!(sdf.accesskit_node().toggled(), Some(Toggled::True));
    for control in ["Voxel size", "Iso value", "Adaptivity"] {
        h.get_by_role_and_label(Role::SpinButton, control);
    }
    // The iso value rises with the arrow key: one undo step.
    let undo = h.state().doc.undo.len();
    let field = h.get_by_role_and_label(Role::SpinButton, "Iso value");
    field.focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, "Iso value").is_focused());
    h.key_press(Key::ArrowUp);
    h.run();
    h.run();
    assert!(selected_volume(&h).iso > 0.0, "{}", selected_volume(&h).iso);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Fog by keyboard: the radio button takes Space; fog has a density and a colour.
    press(&mut h, Role::RadioButton, "Fog, volume kind", Key::Space);
    assert_eq!(selected_volume(&h).class(), GridClass::Fog);
    assert_eq!(selected_volume(&h).iso, 0.5, "fog shows where it is half dense");
    h.get_by_role_and_label(Role::SpinButton, "Density");
    assert!(h.get_all_by_label("Colour").next().is_some());
    // Fog scatters forward with the arrow key on Scatter direction: one undo step.
    let undo = h.state().doc.undo.len();
    press(&mut h, Role::SpinButton, "Scatter direction", Key::ArrowUp);
    assert!(selected_volume(&h).anisotropy > 0.0, "{}", selected_volume(&h).anisotropy);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Render detail: its depth first, the other settings once it has some.
    assert!(h.query_by_role_and_label(Role::SpinButton, "Detail size").is_none());
    press(&mut h, Role::SpinButton, "Render detail", Key::ArrowUp);
    assert!(selected_volume(&h).detail.amount > 0.0);
    for control in ["Detail size", "Detail roughness", "Detail sharpness", "Detail swirl", "Detail stretch"] {
        h.get_by_role_and_label(Role::SpinButton, control);
    }
    h.get_by_role_and_label(Role::RadioButton, "Fog, volume kind").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(selected_volume(&h).detail.amount, 0.0, "undo turns it off again");
    // Leave the field (as a person tabbing away would) before undoing, so it is not editing.
    h.get_by_role_and_label(Role::RadioButton, "Fog, volume kind").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(selected_volume(&h).anisotropy, 0.0, "undo puts it back");
    assert_eq!(h.state().doc.undo.len(), undo, "the undo took the one step back");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(selected_volume(&h).class(), GridClass::Sdf, "undo brings the signed distance back");
    // Volume to Mesh from the palette: a closed mesh, the volume hidden.
    palette(&mut h, "Volume to Mesh");
    let m = h.state().selection[0];
    assert_ne!(m, v);
    assert!(!h.state().doc.scene.get(v).unwrap().visible);
    let mesh = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, m).mesh
    };
    assert!(mesh.face_count() > 0 && (0..mesh.edge_count() as u32).all(|e| !mesh.is_boundary_edge(e)), "a closed mesh");
}

#[test]
fn volume_commands_are_in_the_palette_and_the_create_menu_and_explain_what_they_need() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Smooth Volume");
    assert_eq!(h.state().status, "Select a volume first");
    palette(&mut h, "Volume Boolean: Union");
    assert_eq!(h.state().status, "Select two volumes: the first is kept, the second joins, cuts or overlaps it");
    let all = crate::actions::all();
    let volumes = crate::create_menu::groups().into_iter().find(|g| g.name == "Volumes").expect("a Volumes group");
    for o in crate::volume_ui::ALL {
        let a = crate::actions::Action::Volume(o);
        assert!(all.contains(&a), "{}", a.label());
        assert!(volumes.items.contains(&a), "{}", a.label());
        assert_eq!(a.menu(), "Create");
        assert_eq!(all.iter().filter(|b| b.label() == a.label()).count(), 1, "{}", a.label());
    }
}

#[test]
fn volume_billows_make_a_cloud_from_the_palette_in_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Sphere");
    palette(&mut h, "Mesh to Volume");
    assert_eq!(selected_volume(&h).class(), GridClass::Sdf);
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Volume Billows");
    assert_eq!(selected_volume(&h).class(), GridClass::Fog, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // On fog the Properties section offers no billows; the palette says why when it fails.
    assert!(h.query_by_label("Volume Billows").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(selected_volume(&h).class(), GridClass::Sdf, "undo brings the signed distance back");
    h.run();
    h.get_by_label("Volume Billows");
}
