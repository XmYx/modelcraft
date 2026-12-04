//! kittest tests of the Material Nodes canvas: a material graph on the shared node canvas, driven
//! by keyboard only. Nodes come from the searchable browser, links are made port to port, nodes
//! move with the arrow keys, and every change is one undo step saved in the graph.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::matgraph::{Graph, NodeKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let cube = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.selection = vec![cube];
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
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

fn graph_of(h: &Harness<'static, ModelApp>, id: ObjectId) -> Graph {
    h.state().doc.scene.get(id).and_then(|o| o.material.graph.as_ref().map(|g| (**g).clone())).expect("the material has a graph")
}

fn focus(h: &mut Harness<'static, ModelApp>, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
}

fn key(h: &mut Harness<'static, ModelApp>, k: Key) {
    h.key_press(k);
    h.run();
    h.run();
}

/// A cube with a material graph and the Material Nodes window open on the canvas.
fn open_canvas() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    let cube = h.state().selection[0];
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    h.run();
    assert!(h.state().materials.open);
    assert_eq!(h.state().materials.view, crate::matgraph_ui::MatView::Canvas, "the canvas is the default view");
    (h, cube)
}

/// Add a node from the canvas's browser by searching for `text`.
fn add_from_browser(h: &mut Harness<'static, ModelApp>, text: &str) {
    // The viewport is a canvas too; the node canvas is the one named for its graph.
    h.get_by_label_contains("Node graph, ").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    assert!(h.get_by_role_and_label(Role::TextInput, "Search nodes").accesskit_node().is_focused(), "the browser's search has the focus");
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    key(h, Key::Enter);
}

#[test]
fn a_node_added_from_the_canvas_browser_is_one_undo_step_and_keeps_its_place() {
    let (mut h, cube) = open_canvas();
    h.get_by_role_and_label(Role::Canvas, "Node graph, 1 nodes and 0 links");
    let undo = h.state().doc.undo.len();
    add_from_browser(&mut h, "Noise");
    let g = graph_of(&h, cube);
    let noise = g.nodes.iter().find(|n| matches!(n.kind, NodeKind::Noise { .. })).expect("a noise node was added");
    assert!(noise.pos.is_some(), "where it was added is saved in the graph");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert_eq!(h.state().materials.selected, Some(noise.id), "the new node is selected");
    // Its card is above the canvas.
    h.get_by_role_and_label(Role::Button, "Remove Noise");
    h.get_by_role_and_label(Role::Canvas, "Node graph, 2 nodes and 0 links");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(graph_of(&h, cube).nodes.len(), 1, "undo takes the node away");
}

#[test]
fn ports_link_by_keyboard_and_a_wire_is_drawn_between_them() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Noise");
    let noise = graph_of(&h, cube).nodes[1].id;
    let undo = h.state().doc.undo.len();
    focus(&mut h, Role::Button, "Out output of Noise, 0 links");
    key(&mut h, Key::Enter);
    focus(&mut h, Role::Button, "Roughness input of Surface, not linked");
    key(&mut h, Key::Enter);
    let g = graph_of(&h, cube);
    assert_eq!(g.surface().unwrap().inputs[2], Some(noise), "Noise feeds the roughness");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.get_by_role_and_label(Role::Button, "Roughness input of Surface, linked from Noise");
    h.get_by_role_and_label(Role::Canvas, "Node graph, 2 nodes and 1 links");
    // Delete on the input takes the link away again.
    focus(&mut h, Role::Button, "Roughness input of Surface, linked from Noise");
    key(&mut h, Key::Delete);
    assert_eq!(graph_of(&h, cube).surface().unwrap().inputs[2], None);
}

#[test]
fn a_loop_is_refused_and_said_and_nothing_changes() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Math");
    add_from_browser(&mut h, "Mix");
    let before = graph_of(&h, cube);
    // Mix feeds Math, then Math into Mix would make a loop.
    focus(&mut h, Role::Button, "Out output of Mix, 0 links");
    key(&mut h, Key::Enter);
    focus(&mut h, Role::Button, "First input of Math, not linked");
    key(&mut h, Key::Enter);
    let linked = graph_of(&h, cube);
    assert_ne!(linked, before);
    focus(&mut h, Role::Button, "Out output of Math, 0 links");
    key(&mut h, Key::Enter);
    focus(&mut h, Role::Button, "First input of Mix, not linked");
    key(&mut h, Key::Enter);
    assert_eq!(graph_of(&h, cube), linked, "the loop was not made");
    assert!(h.state().materials.canvas.announcement.starts_with("Not linked"), "{}", h.state().materials.canvas.announcement);
}

#[test]
fn arrow_keys_move_a_node_without_changing_what_the_graph_makes() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Colour");
    let before = graph_of(&h, cube);
    let node = before.nodes[1].clone();
    focus(&mut h, Role::Group, "Colour, Colour node");
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowDown);
    let after = graph_of(&h, cube);
    let moved = after.get(node.id).unwrap().pos.unwrap();
    let from = node.pos.unwrap();
    assert_eq!(moved, [from[0] + crate::node_editor::NUDGE, from[1] + crate::node_editor::NUDGE]);
    assert!(after.same_output(&before), "a move is layout only");
}

#[test]
fn the_surface_node_cannot_be_removed_but_others_can() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Ramp");
    focus(&mut h, Role::Group, "Surface, Surface node");
    key(&mut h, Key::Delete);
    assert!(graph_of(&h, cube).surface().is_some(), "the surface stays");
    h.get_by_label_contains("Not changed: ");
    focus(&mut h, Role::Group, "Ramp, Ramp node");
    key(&mut h, Key::Delete);
    assert_eq!(graph_of(&h, cube).nodes.len(), 1, "the ramp is gone");
}

#[test]
fn esc_cancels_a_link_first_and_then_leaves_the_pane() {
    let (mut h, _cube) = open_canvas();
    add_from_browser(&mut h, "Number");
    focus(&mut h, Role::Button, "Out output of Number, 0 links");
    key(&mut h, Key::Enter);
    assert!(h.state().materials.canvas.pending.is_some());
    key(&mut h, Key::Escape);
    assert!(h.state().materials.canvas.pending.is_none(), "Esc cancelled the link");
    assert!(h.state().materials.open, "and left the pane open");
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "the focus stayed on the port");
    key(&mut h, Key::Escape);
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "a second Esc takes the focus off the pane");
    assert!(h.state().materials.open, "and the pane stays in the workspace");
}

#[test]
fn the_view_switch_shows_the_cards_and_back() {
    let (mut h, _cube) = open_canvas();
    focus(&mut h, Role::Button, "Show the material as Cards");
    key(&mut h, Key::Enter);
    assert_eq!(h.state().materials.view, crate::matgraph_ui::MatView::Cards);
    assert!(h.query_by_label_contains("Node graph, ").is_none(), "no node canvas in the card view");
    h.get_by_role_and_label(Role::Button, "Add Node…");
    focus(&mut h, Role::Button, "Show the material as Canvas");
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Canvas, "Node graph, 1 nodes and 0 links");
}

#[test]
fn copy_and_paste_on_the_canvas_add_linked_copies_as_one_step_and_leave_the_scene_alone() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Noise");
    add_from_browser(&mut h, "Ramp");
    focus(&mut h, Role::Button, "Out output of Noise, 0 links");
    key(&mut h, Key::Enter);
    focus(&mut h, Role::Button, "Factor input of Ramp, not linked");
    key(&mut h, Key::Enter);
    let objects = h.state().doc.scene.objects().len();
    // Ramp is selected (added last); Shift+Enter on Noise adds it to the selection.
    focus(&mut h, Role::Group, "Noise, Noise node");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::C);
    h.run();
    h.run();
    assert_eq!(h.state().materials.clip.len(), 2);
    let undo = h.state().doc.undo.len();
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run();
    h.run();
    let g = graph_of(&h, cube);
    assert_eq!(g.nodes.len(), 5, "two copies pasted");
    let (noise2, ramp2) = (g.nodes[3].id, g.nodes[4].id);
    assert_eq!(g.get(ramp2).unwrap().inputs, vec![Some(noise2)], "the copies are linked to each other");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert_eq!(g.get(noise2).unwrap().name, "Noise 2", "copies have names of their own");
    // Ctrl+D on the canvas duplicates nodes, not the selected object.
    focus(&mut h, Role::Group, "Noise, Noise node");
    h.key_press(Key::Enter);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    h.run();
    h.run();
    assert_eq!(graph_of(&h, cube).nodes.len(), 6);
    assert_eq!(h.state().doc.scene.objects().len(), objects, "no object was duplicated");
    // The surface is never copied: its menu has no Copy.
    focus(&mut h, Role::Group, "Surface, Surface node");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    assert!(h.query_by_role_and_label(Role::MenuItem, "Copy").is_none());
    h.get_by_role_and_label(Role::MenuItem, "Delete");
}

#[test]
fn a_group_made_on_the_canvas_is_saved_in_the_graph_as_one_step() {
    let (mut h, cube) = open_canvas();
    add_from_browser(&mut h, "Noise");
    let undo = h.state().doc.undo.len();
    focus(&mut h, Role::Group, "Noise, Noise node");
    h.key_press_modifiers(Modifiers::COMMAND, Key::G);
    h.run();
    h.run();
    let g = graph_of(&h, cube);
    assert_eq!(g.groups.len(), 1);
    assert_eq!(g.groups[0].title, "Group 1");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert!(h.state().doc.scene.objects().len() == 1, "Ctrl+G grouped nodes, not objects");
    focus(&mut h, Role::Group, "Group 1, group of 1 nodes, open");
    key(&mut h, Key::Enter);
    assert!(graph_of(&h, cube).groups[0].collapsed);
}
