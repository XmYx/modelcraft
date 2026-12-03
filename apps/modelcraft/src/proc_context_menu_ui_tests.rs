//! kittest tests of the procedural entries in the object context menu (`proc_ui::context_entries`
//! through `view_menu::object_groups`): what each kind of object is offered, and one entry run
//! by keyboard from the viewport's menu.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use modelcraft_engine::Command;

use crate::actions::Action;
use crate::app::ModelApp;
use crate::proc_ui::ProcAction;
use crate::ui_tests::{harness, palette};

fn names(h: &Harness<'static, ModelApp>) -> Vec<String> {
    crate::view_menu::groups(h.state()).into_iter().flat_map(|(name, items)| name.into_iter().chain(items.into_iter().map(|a| a.label()))).collect()
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn viewport_focused(h: &Harness<'static, ModelApp>) -> bool {
    h.root().query_all(by()).find(|n| n.is_focused()).is_some_and(|n| n.accesskit_node().role() == Role::Canvas)
}

#[test]
fn each_kind_of_object_is_offered_only_the_procedural_entries_that_apply() {
    let mut h = harness();
    h.run();
    let proc = |a: ProcAction| Action::Proc(a).label();
    // Nothing selected: the object groups offer none of these (the empty-space menu is the Create
    // menu, which lists every procedural entry on purpose, so it is not checked here).
    let empty: Vec<String> =
        crate::view_menu::object_groups(h.state()).into_iter().flat_map(|(name, items)| name.into_iter().chain(items.into_iter().map(|a| a.label()))).collect();
    assert!(!empty.contains(&tl!("Add Deformer")) && !empty.contains(&proc(ProcAction::TracePaths)), "{empty:?}");

    // A mesh: deform it or clone it, nothing a generator or modifier needs.
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    let mesh = names(&h);
    for n in [tl!("Add Deformer"), Action::AddDeformer("bend").label(), tl!("Clone"), Action::AddCloner("grid").label()] {
        assert!(mesh.contains(&n), "{n} in {mesh:?}");
    }
    for n in [tl!("Add Clone Modifier"), Action::AddCloner("spline").label(), proc(ProcAction::BindWrap), tl!("Add Falloff Field")] {
        assert!(!mesh.contains(&n), "no {n} on a mesh: {mesh:?}");
    }

    // A deformer: its own binding, its weights and its fields.
    let wrap = h.state_mut().doc.execute(Command::AddDeformer { kind: "wrap".into(), target: cube }).unwrap().created[0];
    h.state_mut().selection = vec![wrap];
    h.run();
    let deformer = names(&h);
    for n in [proc(ProcAction::BindWrap), proc(ProcAction::PaintDeformerWeights), tl!("Add Falloff Field")] {
        assert!(deformer.contains(&n), "{n} in {deformer:?}");
    }
    assert!(!deformer.contains(&proc(ProcAction::BindWire)), "a wrap is not a wire: {deformer:?}");

    // A clone generator: its modifiers and its paths; Simulate only once it holds a Dynamics modifier.
    h.state_mut().selection = vec![cube];
    palette(&mut h, &Action::AddCloner("grid").label());
    let cloner = h.state().selection[0];
    let clones = names(&h);
    for n in [tl!("Add Clone Modifier"), Action::AddCloneModifier("random").label(), proc(ProcAction::TracePaths), proc(ProcAction::ConnectClones)] {
        assert!(clones.contains(&n), "{n} in {clones:?}");
    }
    assert!(!clones.contains(&proc(ProcAction::SimulateClones)), "no Dynamics modifier yet: {clones:?}");
    palette(&mut h, &Action::AddCloneModifier("dynamics").label());
    let modifier = names(&h);
    for n in [proc(ProcAction::PickClones), proc(ProcAction::SimulateClones), tl!("Add Falloff Field")] {
        assert!(modifier.contains(&n), "{n} on the Dynamics modifier: {modifier:?}");
    }
    h.state_mut().selection = vec![cloner];
    h.run();
    assert!(names(&h).contains(&proc(ProcAction::SimulateClones)), "the generator now offers Simulate");
}

#[test]
fn a_clone_generator_s_entry_runs_from_the_view_menu_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, &Action::AddCloner("grid").label());
    let before = h.state().doc.scene.len();
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    assert!(viewport_focused(&h), "the view has the focus");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "Shift+F10 opens the menu");
    let label = Action::Proc(ProcAction::ConnectClones).label();
    // Other areas add their entries before these; the limit only stops a runaway loop.
    for _ in 0..200 {
        if focused_label(&h).is_some_and(|l| l.starts_with(&label)) {
            break;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    assert!(focused_label(&h).is_some_and(|l| l.starts_with(&label)), "the entry is reached by arrows: {:?}", focused_label(&h));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.len(), before + 1, "Connect Clones made one spline through the clones");
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu closed");
    h.run();
    assert!(viewport_focused(&h), "the focus is back on the view");
}
