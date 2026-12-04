//! kittest tests of the node editor pass (`crate::node_panes`): the three editors as dock panes, the
//! Nodes workspace, the toolbar above each canvas and the inspector beside it, all driven by keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;

use crate::app::{ModelApp, PanelId, Workspace};
use crate::args::Cli;
use crate::node_editor::Part;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let cube = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Box".into()), parent: None }).unwrap().created[0];
    app.selection = vec![cube];
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn run(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    run(h);
}

fn press(h: &mut Harness<'static, ModelApp>, k: Key) {
    h.key_press(k);
    run(h);
}

/// Put the keyboard focus on the named control, then press `k` on it.
fn press_on(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, k: Key) {
    h.get_by_role_and_label(role, name).focus();
    run(h);
    press(h, k);
}

/// Put attribute nodes somewhere (the `place` command a drag sends).
fn place_attr(h: &mut Harness<'static, ModelApp>, places: &[(u64, [f32; 2])]) {
    use modelcraft_engine::attr_graph::GraphCommand;
    assert!(h.state_mut().run(Command::AttrGraph(GraphCommand::Place { places: places.to_vec() })));
    run(h);
}

/// Where an attribute node is saved.
fn attr_pos(h: &Harness<'static, ModelApp>, id: u64) -> [f32; 2] {
    h.state().doc.scene.attr_graph.node(id).and_then(|n| n.pos).expect("a saved place")
}

/// Add an attribute node from the browser (Shift+A on the canvas) by typing its name.
fn add_attr_node(h: &mut Harness<'static, ModelApp>, name: &str) -> u64 {
    h.state_mut().attr_nodes.editor.focus(Part::Canvas);
    run(h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    run(h);
    h.event(egui::Event::Text(name.into()));
    h.run();
    press(h, Key::Enter);
    h.state().attr_nodes.editor.selected.expect("the new node is selected")
}

#[test]
fn ctrl_7_opens_the_nodes_workspace_with_the_three_editors_under_the_view() {
    let mut h = harness();
    run(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num7);
    run(&mut h);
    assert_eq!(h.state().workspace, Workspace::Nodes);
    assert!(h.state().workspace.models(), "it edits the scene as Model does");
    for p in [PanelId::SceneNodes, PanelId::AttributeNodes, PanelId::MaterialNodes, PanelId::Tree, PanelId::Properties] {
        assert!(h.state().layouts.shown(Workspace::Nodes, p), "{p:?} is in the Nodes workspace");
    }
    // The three are open, and the front one (Scene Nodes) shows its canvas and its toolbar.
    assert!(h.state().scene_nodes.open && h.state().attr_nodes.open && h.state().materials.open);
    h.get_by_role_and_label(Role::Canvas, "Node graph, 1 nodes and 0 links");
    h.get_by_role_and_label(Role::Button, "Add Node…");
    h.get_by_role_and_label(Role::Button, "Frame All Nodes");
    h.get_by_label("1 nodes, 0 links, 100 %");
    // Scene Nodes has no inspector: Properties shows the object.
    assert!(h.query_by_role_and_label(Role::Button, "Node Inspector").is_none());
    // The workspace is on the View menu's list and in the saved layouts.
    assert!(crate::dock::WORKSPACES.contains(&Workspace::Nodes));
    assert!(h.state().layouts.to_saved().contains_key("nodes"));
    assert_eq!(crate::actions::Action::Workspace(Workspace::Nodes).id(), "workspace.nodes");
}

#[test]
fn the_workspace_option_starts_in_nodes() {
    let Ok(crate::args::Launch::Run(cli)) = crate::args::parse(["--workspace", "nodes"].map(String::from)) else { panic!("parsed") };
    assert_eq!(cli.workspace, Some(crate::args::StartWorkspace::Nodes));
    let app = ModelApp::with_context(&egui::Context::default(), cli);
    assert_eq!(app.workspace, Workspace::Nodes);
}

#[test]
fn the_window_menu_entries_show_the_panes_docked_and_tabbed_together() {
    let mut h = harness();
    run(&mut h);
    assert!(!h.state().layouts.shown(Workspace::Model, PanelId::AttributeNodes), "not shown in Model at first");
    palette(&mut h, "Attribute Nodes");
    assert!(h.state().layouts.shown(Workspace::Model, PanelId::AttributeNodes), "the action docked the pane");
    assert!(h.state().attr_nodes.open);
    assert!(h.get_by_role_and_label(Role::Canvas, "Node graph, 0 nodes and 0 links").accesskit_node().is_focused(), "its canvas has the focus");
    // A second editor goes into the same tabs, in front.
    palette(&mut h, "Material Nodes");
    assert!(h.state().layouts.shown(Workspace::Model, PanelId::MaterialNodes));
    assert!(h.state().layouts.shown(Workspace::Model, PanelId::AttributeNodes), "the first stays, behind it");
    // Asking again does not close a pane: it only brings it to the front.
    palette(&mut h, "Attribute Nodes");
    assert!(h.state().layouts.shown(Workspace::Model, PanelId::MaterialNodes));
    assert!(h.state().attr_nodes.open);
    // Hidden from its options, it is closed.
    crate::dock::move_panel(h.state_mut(), PanelId::AttributeNodes, crate::dock::Move::Hide);
    run(&mut h);
    assert!(!h.state().attr_nodes.open);
}

#[test]
fn the_toolbar_runs_its_commands_from_the_keyboard() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    // Add Node… opens the node browser; Esc closes it.
    press_on(&mut h, Role::Button, "Add Node…", Key::Enter);
    assert!(h.state().attr_nodes.editor.wants_escape(), "the browser is open");
    h.get_by_role_and_label(Role::TextInput, "Search nodes");
    press(&mut h, Key::Escape);
    assert!(!h.state().attr_nodes.editor.wants_escape());
    // Frame All brings a far-away node into view.
    let n = add_attr_node(&mut h, "Number");
    place_attr(&mut h, &[(n, [4000.0, 3000.0])]);
    run(&mut h);
    press_on(&mut h, Role::Button, "Frame All Nodes", Key::Enter);
    let e = &h.state().attr_nodes.editor;
    assert!(e.pan.x > 3000.0 && e.pan.y > 2000.0, "the view moved to the node: {:?}", e.pan);
    // The readout follows the graph and the zoom.
    let zoom = (h.state().attr_nodes.editor.zoom * 100.0).round();
    h.get_by_label(&format!("1 nodes, 0 links, {zoom} %"));
}

#[test]
fn the_inspector_shows_the_selection_and_hides_from_its_toggle() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    // Nothing selected: the graph's facts and a two-line hint.
    h.get_by_role_and_label(Role::Heading, "Inspector");
    h.get_by_label("0 nodes, 0 links, 0 groups");
    h.get_by_label("Shift+A adds a node; Tab walks the nodes and their ports.");
    // One node: its settings, edited from the keyboard.
    let a = add_attr_node(&mut h, "Number");
    h.get_by_label(&format!("Number {a}"));
    h.get_by_role_and_label(Role::SpinButton, "Value");
    // Two nodes: what they share.
    add_attr_node(&mut h, "Number");
    h.state_mut().attr_nodes.editor.focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    run(&mut h);
    // The inspector says it (and the announcer, a live region, says it too).
    assert!(h.query_all_by_label("2 nodes selected").count() >= 1);
    h.get_by_label("All of them: Number");
    // The toggle on the toolbar is a selected button; Space hides the inspector, again shows it.
    let toggle = h.get_by_role_and_label(Role::Button, "Node Inspector");
    assert_eq!(toggle.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    press_on(&mut h, Role::Button, "Node Inspector", Key::Space);
    assert!(!h.state().node_panes.inspector);
    assert!(h.query_by_role_and_label(Role::Heading, "Inspector").is_none(), "hidden");
    assert_eq!(h.get_by_role_and_label(Role::Button, "Node Inspector").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False));
    palette(&mut h, "Node Inspector");
    assert!(h.state().node_panes.inspector, "the palette shows it again");
    h.get_by_role_and_label(Role::Heading, "Inspector");
}

#[test]
fn the_material_inspector_holds_the_selected_nodes_card() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    // Nothing selected: the graph's facts.
    h.get_by_label("1 nodes, 0 links, 0 groups");
    // The surface selected by keyboard: its card (settings and inputs) in the inspector.
    h.get_by_role_and_label(Role::Group, "Surface, Surface node").focus();
    run(&mut h);
    press(&mut h, Key::Enter);
    assert!(h.query_all_by_label("Base colour").count() >= 1, "the base colour field");
    h.get_by_role_and_label(Role::SpinButton, "Roughness");
    assert!(h.query_by_label("1 nodes, 0 links, 0 groups").is_none(), "the facts give way to the card");
}

#[test]
fn the_inspector_width_is_a_saved_preference_that_old_files_lack() {
    // A preferences file from before the pass has no width: the default is used.
    let old: crate::prefs::Prefs = serde_json::from_str("{}").expect("an empty preferences file loads");
    assert_eq!(old.node_inspector_width, crate::node_panes::INSPECTOR_WIDTH);
    // A damaged width falls back or is held to the range.
    assert_eq!(crate::node_panes::clean_width(f32::NAN), crate::node_panes::INSPECTOR_WIDTH);
    assert_eq!(crate::node_panes::clean_width(5.0), crate::node_panes::INSPECTOR_RANGE.0);
    assert_eq!(crate::node_panes::clean_width(1e9), crate::node_panes::INSPECTOR_RANGE.1);
    // A saved one round-trips.
    let p = crate::prefs::Prefs { node_inspector_width: 333.0, ..Default::default() };
    let back: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.node_inspector_width, 333.0);
}

// ---------------------------------------------------------------- wires as things, in each editor

/// Shift+A on a focused wire, then the first browser match for `query`, Enter.
fn insert_on_wire(h: &mut Harness<'static, ModelApp>, host: crate::node_panes::Host, wire: crate::node_editor::Link, query: &str) {
    crate::node_panes::editor(h.state_mut(), host).focus(Part::Wire(wire));
    run(h);
    assert_eq!(crate::node_panes::editor(h.state_mut(), host).wire, Some(wire), "focusing the wire selects it");
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    run(h);
    h.get_by_label("Add a node on the link");
    h.event(egui::Event::Text(query.into()));
    h.run();
    press(h, Key::Enter);
}

#[test]
fn a_node_goes_on_an_attribute_wire_in_one_step() {
    use crate::node_editor::Link;
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    let n = add_attr_node(&mut h, "Number");
    let m = add_attr_node(&mut h, "Math");
    h.state_mut().attr_nodes.editor.focus(Part::Output(n, 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    h.state_mut().attr_nodes.editor.focus(Part::Input(m, 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    let wire = Link { from: n, output: 0, to: m, input: 0 };
    h.get_by_role_and_label(Role::Button, &format!("Link from Number {n}, Value to Math {m}, A"));
    let undo = h.state().doc.undo.len();
    insert_on_wire(&mut h, crate::node_panes::Host::Attribute, wire, "Function");
    let g = &h.state().doc.scene.attr_graph;
    let f = g.nodes.iter().find(|x| x.kind.id() == "function").map(|x| x.id).expect("a function node");
    let has = |from: u64, to: u64| g.links.iter().any(|l| l.from == from && l.to == to && l.input == 0);
    assert!(has(n, f) && has(f, m), "{:?}", g.links);
    assert!(!has(n, m), "the wire runs through the new node");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
}

#[test]
fn a_node_goes_on_a_material_wire_in_one_step() {
    use crate::node_editor::Link;
    let mut h = harness();
    run(&mut h);
    let cube = h.state().selection[0];
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    let graph = |h: &Harness<'static, ModelApp>| h.state().doc.scene.get(cube).and_then(|o| o.material.graph.as_ref().map(|g| (**g).clone())).unwrap();
    let surface = graph(&h).nodes[0].id;
    // A noise into the surface's first input, by keyboard.
    h.state_mut().materials.canvas.focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    run(&mut h);
    h.event(egui::Event::Text("Noise".into()));
    h.run();
    press(&mut h, Key::Enter);
    let noise = graph(&h).nodes[1].id;
    h.state_mut().materials.canvas.focus(Part::Output(u64::from(noise), 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    h.state_mut().materials.canvas.focus(Part::Input(u64::from(surface), 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    assert_eq!(graph(&h).get(surface).unwrap().inputs[0], Some(noise));
    let undo = h.state().doc.undo.len();
    let wire = Link { from: u64::from(noise), output: 0, to: u64::from(surface), input: 0 };
    insert_on_wire(&mut h, crate::node_panes::Host::Material, wire, "Ramp");
    let g = graph(&h);
    let ramp = g.nodes.iter().find(|x| x.name.starts_with("Ramp")).map(|x| x.id).expect("a ramp");
    assert_eq!(g.get(ramp).unwrap().inputs[0], Some(noise));
    assert_eq!(g.get(surface).unwrap().inputs[0], Some(ramp));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
}

#[test]
fn an_object_goes_between_a_parent_and_its_child_in_one_step() {
    use crate::node_editor::Link;
    let mut h = harness();
    run(&mut h);
    let parent = h.state().selection[0];
    let child = h.state_mut().doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Ball".into()), parent: Some(parent) }).unwrap().created[0];
    palette(&mut h, "Scene Nodes");
    let undo = h.state().doc.undo.len();
    insert_on_wire(&mut h, crate::node_panes::Host::Scene, Link { from: parent.0, output: 0, to: child.0, input: 0 }, "Empty Group");
    let scene = &h.state().doc.scene;
    let group = scene.get(child).and_then(|o| o.parent).expect("the ball has a new parent");
    assert_ne!(group, parent);
    assert_eq!(scene.get(group).and_then(|o| o.parent), Some(parent), "the group sits under the box");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
}

// ---------------------------------------------------------------- how nodes look, in each editor

fn description(h: &Harness<'static, ModelApp>, role: Role, name: &str) -> String {
    h.get_by_role_and_label(role, name).accesskit_node().description().map(|d| d.to_string()).unwrap_or_default()
}

#[test]
fn attribute_nodes_show_their_category_values_and_problems() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    let m = add_attr_node(&mut h, "Math");
    let math = format!("Math {m}, Math node");
    assert!(description(&h, Role::Group, &math).contains("Utilities"), "the category is in the description");
    // An unlinked input shows the value it takes, and says it carries a number.
    let a_name = format!("A input of Math {m}, not linked");
    let a = h.get_by_role_and_label(Role::Button, &a_name);
    assert_eq!(a.accesskit_node().value().as_deref(), Some("0"));
    assert_eq!(a.accesskit_node().description().as_deref(), Some("Number"));
    // A number node shows its number in its body.
    let n = add_attr_node(&mut h, "Number");
    let value = match h.state().doc.scene.attr_graph.node(n).map(|x| x.kind.clone()) {
        Some(modelcraft_engine::scene::attr_graph::NodeKind::Number { value }) => value,
        other => panic!("a number node: {other:?}"),
    };
    let d = description(&h, Role::Group, &format!("Number {n}, Number node"));
    assert!(d.contains(&format!("Values; {}", crate::node_editor::number_text(value))), "{d}");
    // A node with a problem carries a warning badge, its text in the description.
    let d = add_attr_node(&mut h, "Drive Attribute");
    let drive = h
        .root()
        .query_all(egui_kittest::kittest::by())
        .find(|x| x.accesskit_node().label().is_some_and(|l| l.starts_with(&format!("Drive Attribute {d},"))))
        .and_then(|x| x.accesskit_node().description().map(|s| s.to_string()))
        .unwrap_or_default();
    assert!(drive.contains("Warning: "), "{drive}");
}

#[test]
fn material_and_scene_nodes_show_their_kinds_and_sockets() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    assert!(description(&h, Role::Group, "Surface, Surface node").starts_with("Surface"));
    let rough = h.get_by_role_and_label(Role::Button, "Roughness input of Surface, not linked");
    assert!(rough.accesskit_node().value().is_some(), "the roughness shows on the node");
    assert_eq!(rough.accesskit_node().description().as_deref(), Some("Number"));
    assert_eq!(description(&h, Role::Button, "Base colour input of Surface, not linked"), "Colour");
    // Previews: a toggle on the Material toolbar.
    press_on(&mut h, Role::Button, "Node Previews", Key::Space);
    assert!(h.state().node_panes.previews);
    assert_eq!(h.get_by_role_and_label(Role::Button, "Node Previews").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    // Scene Nodes: the kind group, and object sockets.
    palette(&mut h, "Scene Nodes");
    assert_eq!(description(&h, Role::Group, "Box, Mesh node"), "Meshes");
    assert_eq!(description(&h, Role::Button, "Parent input of Box, not linked"), "Object");
}

// ---------------------------------------------------------------- keeping a graph tidy

/// Shift+F10 on `part`, then the menu entry `entry`, by keyboard.
fn menu_pick(h: &mut Harness<'static, ModelApp>, host: crate::node_panes::Host, part: Part, entry: &str) {
    crate::node_panes::editor(h.state_mut(), host).focus(part);
    run(h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    run(h);
    for _ in 0..30 {
        let on = h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label());
        if on.as_deref() == Some(entry) {
            break;
        }
        press(h, Key::ArrowDown);
    }
    press(h, Key::Enter);
}

#[test]
fn arrange_tidy_snap_and_find_work_by_keyboard() {
    use crate::node_panes::Host;
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    let a = add_attr_node(&mut h, "Number");
    let b = add_attr_node(&mut h, "Math");
    place_attr(&mut h, &[(a, [13.0, 40.0]), (b, [300.0, 210.0])]);
    run(&mut h);
    // Both selected: Align Left from the palette puts them on one edge, in one step.
    h.state_mut().attr_nodes.editor.focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    run(&mut h);
    palette(&mut h, "Align Left");
    let (pa, pb) = (attr_pos(&h, a), attr_pos(&h, b));
    assert_eq!(pa[0], pb[0], "{pa:?} {pb:?}");
    assert_eq!(pa[0], 13.0);
    // Snap to Grid (its toolbar toggle, by keyboard): arrows move by the grid and land on it.
    press_on(&mut h, Role::Button, "Snap Nodes to Grid", Key::Space);
    assert!(h.state().node_panes.snap);
    h.state_mut().attr_nodes.editor.focus(Part::Node(a));
    run(&mut h);
    press(&mut h, Key::ArrowRight);
    let x = attr_pos(&h, a)[0];
    assert_eq!(x % crate::node_editor::GRID, 0.0, "{x} is on the grid");
    // Tidy lays them out in columns by link depth.
    palette(&mut h, "Tidy Nodes");
    h.get_by_label_contains("nodes tidied");
    // Find: Ctrl+F, type, Enter goes to the match and selects it; Esc gives the focus back.
    h.state_mut().attr_nodes.editor.focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    run(&mut h);
    assert!(h.get_by_role_and_label(Role::TextInput, "Find nodes").accesskit_node().is_focused());
    h.event(egui::Event::Text("math".into()));
    h.run();
    press(&mut h, Key::Enter);
    assert_eq!(h.state().attr_nodes.editor.selected, Some(b));
    assert_eq!(h.state().attr_nodes.editor.announcement, format!("Math {b}, match 1 of 1"));
    press(&mut h, Key::Escape);
    assert!(h.query_by_role_and_label(Role::TextInput, "Find nodes").is_none());
    assert!(h.get_by_label_contains("Node graph, 2 nodes").accesskit_node().is_focused(), "the focus is back on the canvas");
    // The overview is in the tree.
    h.get_by_label_contains("Overview of the graph: 2 nodes");
    let _ = Host::Attribute;
}

#[test]
fn colour_collapse_notes_and_reroutes_are_saved_in_the_attribute_graph() {
    use crate::node_editor::Link;
    use crate::node_panes::Host;
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    let n = add_attr_node(&mut h, "Number");
    let m = add_attr_node(&mut h, "Math");
    // Node Colour… then a colour, from the node's menu.
    menu_pick(&mut h, Host::Attribute, Part::Node(m), "Node Colour…");
    for _ in 0..3 {
        press(&mut h, Key::ArrowDown);
    }
    press(&mut h, Key::Enter);
    let colour = h.state().doc.scene.attr_graph.node(m).unwrap().colour;
    assert!(colour > 0, "coloured");
    // Collapse Node from the menu; the tree says it is collapsed.
    menu_pick(&mut h, Host::Attribute, Part::Node(m), "Collapse Node");
    assert!(h.state().doc.scene.attr_graph.node(m).unwrap().collapsed);
    let d = h.get_by_role_and_label(Role::Group, &format!("Math {m}, Math node")).accesskit_node().description().map(|s| s.to_string()).unwrap_or_default();
    assert!(d.contains("collapsed"), "{d}");
    // A note from the canvas menu: its title field takes the focus; typing adds to the title and
    // Enter saves it.
    menu_pick(&mut h, Host::Attribute, Part::Canvas, "Add Note");
    assert!(h.get_by_role_and_label(Role::TextInput, "Note title").accesskit_node().is_focused());
    h.event(egui::Event::Text(" why".into()));
    h.run();
    press(&mut h, Key::Enter);
    let notes = &h.state().doc.scene.attr_graph.notes;
    assert_eq!(notes.len(), 1);
    assert!(notes[0].title.ends_with(" why"), "{:?}", notes[0].title);
    h.get_by_label_contains(" why, note");
    // A reroute point from the wire's menu; Delete on it takes it away again.
    h.state_mut().attr_nodes.editor.focus(Part::Output(n, 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    h.state_mut().attr_nodes.editor.focus(Part::Input(m, 0));
    run(&mut h);
    press(&mut h, Key::Enter);
    let wire = Link { from: n, output: 0, to: m, input: 0 };
    menu_pick(&mut h, Host::Attribute, Part::Wire(wire), "Add Reroute Point");
    assert_eq!(h.state().doc.scene.attr_graph.reroute(m, 0).len(), 1);
    h.get_by_role_and_label(Role::Button, &format!("Reroute point 1 of Link from Number {n}, Value to Math {m}, A"));
    assert!(
        h.root().query_all(egui_kittest::kittest::by()).any(|x| x.is_focused() && x.accesskit_node().label().is_some_and(|l| l.starts_with("Reroute point 1")))
    );
    press(&mut h, Key::Delete);
    assert!(h.state().doc.scene.attr_graph.reroute(m, 0).is_empty());
}

#[test]
fn material_nodes_keep_colours_and_notes_in_the_graph() {
    use crate::node_panes::Host;
    let mut h = harness();
    run(&mut h);
    let cube = h.state().selection[0];
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    let graph = |h: &Harness<'static, ModelApp>| h.state().doc.scene.get(cube).and_then(|o| o.material.graph.as_ref().map(|g| (**g).clone())).unwrap();
    let surface = u64::from(graph(&h).nodes[0].id);
    menu_pick(&mut h, Host::Material, Part::Node(surface), "Node Colour…");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert_eq!(graph(&h).nodes[0].colour, 1, "the first swatch");
    menu_pick(&mut h, Host::Material, Part::Canvas, "Add Note");
    press(&mut h, Key::Enter);
    assert_eq!(graph(&h).notes.len(), 1);
    // Scene Nodes keeps no layout: its menus have no colour or note entries.
    palette(&mut h, "Scene Nodes");
    crate::node_panes::editor(h.state_mut(), Host::Scene).focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    run(&mut h);
    assert!(h.query_by_role_and_label(Role::MenuItem, "Add Note").is_none());
}

#[test]
fn arrange_lines_up_and_spreads_boxes() {
    use crate::node_editor::{Arrange, arrange};
    let r = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
    let boxes = [(1, r(0.0, 0.0, 10.0, 10.0)), (2, r(50.0, 30.0, 20.0, 10.0)), (3, r(20.0, 100.0, 10.0, 30.0))];
    let at = |a| arrange(a, &boxes).into_iter().collect::<std::collections::HashMap<u64, [f32; 2]>>();
    assert_eq!(at(Arrange::Left)[&2], [0.0, 30.0]);
    assert_eq!(at(Arrange::Right)[&1], [60.0, 0.0]);
    assert_eq!(at(Arrange::Bottom)[&1], [0.0, 120.0]);
    // Distribute: the outermost stay, the middle one's centre goes half way.
    let d = at(Arrange::DistributeAcross);
    assert_eq!(d[&1], [0.0, 0.0]);
    assert_eq!(d[&2], [50.0, 30.0]);
    assert_eq!(d[&3][0] + 5.0, (5.0 + 60.0) / 2.0);
    assert!(arrange(Arrange::Top, &[]).is_empty());
}

// ---------------------------------------------------------------- mute and saved places

#[test]
fn m_mutes_attribute_and_material_nodes_in_one_step() {
    let mut h = harness();
    run(&mut h);
    palette(&mut h, "Attribute Nodes");
    let n = add_attr_node(&mut h, "Number");
    let undo = h.state().doc.undo.len();
    h.state_mut().attr_nodes.editor.focus(Part::Node(n));
    run(&mut h);
    press(&mut h, Key::M);
    assert!(h.state().doc.scene.attr_graph.node(n).unwrap().muted);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one step");
    let d = description(&h, Role::Group, &format!("Number {n}, Number node"));
    assert!(d.contains("muted"), "{d}");
    // M again turns it back on; the node's menu says Unmute while it is muted.
    press(&mut h, Key::M);
    assert!(!h.state().doc.scene.attr_graph.node(n).unwrap().muted);
    // Material: a noise node mutes; the surface cannot.
    let cube = h.state().selection[0];
    palette(&mut h, "Add Material Graph");
    palette(&mut h, "Material Nodes");
    h.state_mut().materials.canvas.focus(Part::Canvas);
    run(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    run(&mut h);
    h.event(egui::Event::Text("Noise".into()));
    h.run();
    press(&mut h, Key::Enter);
    let graph = |h: &Harness<'static, ModelApp>| h.state().doc.scene.get(cube).and_then(|o| o.material.graph.as_ref().map(|g| (**g).clone())).unwrap();
    let (surface, noise) = (graph(&h).nodes[0].id, graph(&h).nodes[1].id);
    h.state_mut().materials.canvas.focus(Part::Node(u64::from(noise)));
    run(&mut h);
    press(&mut h, Key::M);
    assert!(graph(&h).get(noise).unwrap().muted);
    h.state_mut().materials.canvas.focus(Part::Node(u64::from(surface)));
    run(&mut h);
    press(&mut h, Key::M);
    assert!(!graph(&h).get(surface).unwrap().muted);
    assert_eq!(h.state().materials.canvas.announcement, "Nothing here can be muted");
}

#[test]
fn moved_nodes_keep_their_places_in_the_project() {
    let mut h = harness();
    run(&mut h);
    let cube = h.state().selection[0];
    // Scene Nodes: the arrows move the object's node and the place is saved on the object.
    palette(&mut h, "Scene Nodes");
    h.state_mut().scene_nodes.editor.focus(Part::Node(cube.0));
    run(&mut h);
    let undo = h.state().doc.undo.len();
    press(&mut h, Key::ArrowRight);
    let saved = h.state().doc.scene.get(cube).and_then(|o| o.node_pos).expect("saved on the object");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one step");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    run(&mut h);
    assert_ne!(h.state().doc.scene.get(cube).and_then(|o| o.node_pos), Some(saved), "undo puts it back");
    // Attribute Nodes: a node added from the browser is saved where it went; a move is saved too.
    palette(&mut h, "Attribute Nodes");
    let n = add_attr_node(&mut h, "Number");
    let at = attr_pos(&h, n);
    h.state_mut().attr_nodes.editor.focus(Part::Node(n));
    run(&mut h);
    press(&mut h, Key::ArrowDown);
    assert_eq!(attr_pos(&h, n), [at[0], at[1] + crate::node_editor::NUDGE]);
    // The graph as saved and read back keeps the place.
    let text = serde_json::to_string(&h.state().doc.scene.attr_graph).unwrap();
    let back: modelcraft_engine::scene::attr_graph::AttrGraph = serde_json::from_str(&text).unwrap();
    assert_eq!(back.node(n).and_then(|x| x.pos), Some([at[0], at[1] + crate::node_editor::NUDGE]));
}
