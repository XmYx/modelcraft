use modelcraft_scene::ObjectId;
use modelcraft_scene::attr_graph::{CONSTRAINT_PREFIX, NodeKind};

use crate::{AnimCommand, Command, Document, Outcome};

fn run(d: &mut Document, json: &str) -> Outcome {
    d.execute(serde_json::from_str(json).unwrap_or_else(|e| panic!("{json}: {e}"))).unwrap_or_else(|e| panic!("{json}: {e}"))
}

fn group(d: &mut Document, name: &str) -> ObjectId {
    d.execute(Command::AddGroup { name: Some(name.into()) }).unwrap().created[0]
}

fn add(d: &mut Document, kind: &str, node: &str) -> u64 {
    let out = run(d, &format!(r#"{{"cmd":"attr_graph","op":"add","kind":"{kind}"{node}}}"#));
    out.warnings.iter().find_map(|w| w.strip_prefix("node ").and_then(|n| n.parse().ok())).unwrap()
}

fn set_x(d: &mut Document, id: ObjectId, v: f64) {
    d.execute(Command::Anim(AnimCommand::SetAttr { id, path: "rotate.z".into(), value: v })).unwrap();
}

/// A lever's turn (0 to 90 degrees) opens a door: driver → remap → driven.
fn door_rig(d: &mut Document) -> (ObjectId, ObjectId, u64, u64, u64) {
    let lever = group(d, "Lever");
    let door = group(d, "Door");
    let drv = add(d, "driver", &format!(r#","node":{{"kind":"driver","object":{},"path":"rotate.z"}}"#, lever.0));
    let remap = add(d, "remap", r#","node":{"kind":"remap","in_min":0,"in_max":90,"out_min":0,"out_max":2,"clamp":true}"#);
    let out = add(d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"translate.y"}}"#, door.0));
    run(d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{drv},"to":{remap}}}"#));
    run(d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{remap},"to":{out}}}"#));
    (lever, door, drv, remap, out)
}

#[test]
fn a_graph_drives_an_attribute_and_undo_takes_each_edit_back() {
    let mut d = Document::new();
    let (lever, door, _, remap, out) = door_rig(&mut d);
    set_x(&mut d, lever, 45.0);
    assert!((d.scene.attr(door, "translate.y").unwrap() - 1.0).abs() < 1e-4);
    set_x(&mut d, lever, 120.0);
    assert!((d.scene.attr(door, "translate.y").unwrap() - 2.0).abs() < 1e-4, "clamped");
    let graph_constraints = d.scene.constraints.list().iter().filter(|c| c.name.starts_with(CONSTRAINT_PREFIX)).count();
    assert_eq!(graph_constraints, 1, "one constraint per driven node");
    // Changing the remap rewrites the formula.
    run(
        &mut d,
        &format!(r#"{{"cmd":"attr_graph","op":"set","id":{remap},"node":{{"kind":"remap","in_min":0,"in_max":90,"out_min":0,"out_max":4,"clamp":true}}}}"#),
    );
    assert!((d.scene.attr(door, "translate.y").unwrap() - 4.0).abs() < 1e-4);
    // Undo the settings change, then the lever moves, then the link: nothing drives the door.
    d.execute(Command::Undo).unwrap();
    assert!((d.scene.attr(door, "translate.y").unwrap() - 2.0).abs() < 1e-4);
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.constraints.formula(door, "translate.y").is_none(), "the last link undone, the formula goes too");
    let p = crate::attr_graph::problems(&d);
    assert!(p.get(&out).is_some_and(|m| m.contains("nothing")), "{p:?}");
    d.execute(Command::Redo).unwrap();
    assert!(d.scene.constraints.formula(door, "translate.y").is_some());
}

#[test]
fn a_graph_survives_save_and_load_and_its_formula_cannot_be_edited_elsewhere() {
    let dir = std::env::temp_dir().join(format!("modelcraft-attr-graph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("g.modelcraft");
    let mut d = Document::new();
    let (lever, door, ..) = door_rig(&mut d);
    let refused = Command::Rig(crate::rig::RigCommand::SetExpression { target: door, path: "translate.y".into(), expr: "1".into() });
    assert!(d.execute(refused).is_err_and(|e| e.to_string().contains("attribute graph")));
    // A field formula on the same attribute stops the graph from taking it over.
    let free = group(&mut d, "Free");
    d.execute(Command::Rig(crate::rig::RigCommand::SetExpression { target: free, path: "translate.x".into(), expr: "5".into() })).unwrap();
    let busy = add(&mut d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"translate.x"}}"#, free.0));
    let n = add(&mut d, "number", "");
    let out = run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{n},"to":{busy}}}"#));
    assert!(out.warnings.iter().any(|w| w.contains("already has a formula")), "{:?}", out.warnings);
    assert_eq!(d.scene.attr(free, "translate.x"), Some(5.0));
    set_x(&mut d, lever, 90.0);
    d.save_as(&path).unwrap();
    let mut back = Document::open(&path).unwrap();
    assert_eq!(back.scene.attr_graph, d.scene.attr_graph);
    set_x(&mut back, lever, 45.0);
    assert!((back.scene.attr(door, "translate.y").unwrap() - 1.0).abs() < 1e-4, "the reopened graph still drives");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cycle_through_attributes_is_reported_and_deleted_objects_leave_the_graph() {
    let mut d = Document::new();
    let (lever, door, ..) = door_rig(&mut d);
    // Back from the door to the lever: a loop through two attributes.
    let back_drv = add(&mut d, "driver", &format!(r#","node":{{"kind":"driver","object":{},"path":"translate.y"}}"#, door.0));
    let back_out = add(&mut d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"rotate.z"}}"#, lever.0));
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{back_drv},"to":{back_out}}}"#));
    let p = crate::attr_graph::problems(&d);
    assert!(p.values().filter(|m| m.contains("cycle")).count() >= 2, "{p:?}");
    // Loops inside the graph are refused outright.
    let bad = format!(r#"{{"cmd":"attr_graph","op":"link","from":{back_out},"to":{back_drv}}}"#);
    assert!(d.execute(serde_json::from_str(&bad).unwrap()).is_err());
    for bad in [
        r#"{"cmd":"attr_graph","op":"add","kind":"teleport"}"#,
        r#"{"cmd":"attr_graph","op":"add","kind":"math","node":{"kind":"number","value":1}}"#,
        r#"{"cmd":"attr_graph","op":"remove","id":999}"#,
        r#"{"cmd":"attr_graph","op":"unlink","to":999}"#,
    ] {
        assert!(d.execute(serde_json::from_str(bad).unwrap()).is_err(), "{bad}");
    }
    // Deleting the lever: its nodes lose their object and the door's formula goes.
    d.execute(Command::Delete { ids: vec![lever] }).unwrap();
    assert!(
        d.scene
            .attr_graph
            .nodes
            .iter()
            .all(|n| !matches!(&n.kind, NodeKind::Driver { object: Some(o), .. } | NodeKind::Driven { object: Some(o), .. } if *o == lever))
    );
    assert!(d.scene.constraints.formula(door, "translate.y").is_none());
    assert!(crate::attr_graph::problems(&d).values().any(|m| m.contains("driver has no object")));
}

#[test]
fn paste_adds_nodes_and_their_links_as_one_undo_step_or_nothing() {
    let mut d = Document::new();
    let (_, _, _, remap, _) = door_rig(&mut d);
    let before = d.scene.attr_graph.clone();
    let undo = d.undo.len();
    let out = run(
        &mut d,
        r#"{"cmd":"attr_graph","op":"paste","nodes":[{"kind":"number","value":3},{"kind":"math","op":"multiply","a":0,"b":2}],"links":[[0,0,1,0]]}"#,
    );
    let ids: Vec<u64> = out.warnings.iter().filter_map(|w| w.strip_prefix("node ").and_then(|n| n.parse().ok())).collect();
    assert_eq!(ids.len(), 2);
    let g = &d.scene.attr_graph;
    assert_eq!(g.nodes.len(), before.nodes.len() + 2);
    assert!(g.links.iter().any(|l| l.from == ids[0] && l.to == ids[1] && l.input == 0), "the link between the pasted nodes came along");
    assert!(ids.iter().all(|i| *i != remap), "pasted nodes get new ids");
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.attr_graph, before, "undo takes the whole paste back");
    // A bad link refuses the whole paste: nothing is added.
    let bad = d.execute(serde_json::from_str(r#"{"cmd":"attr_graph","op":"paste","nodes":[{"kind":"number","value":1}],"links":[[0,0,5,0]]}"#).unwrap());
    assert!(bad.is_err());
    let looped = d.execute(
        serde_json::from_str(
            r#"{"cmd":"attr_graph","op":"paste","nodes":[{"kind":"clamp","min":0,"max":1},{"kind":"clamp","min":0,"max":1}],"links":[[0,0,1,0],[1,0,0,0]]}"#,
        )
        .unwrap(),
    );
    assert!(looped.is_err(), "a pasted loop is refused");
    assert_eq!(d.scene.attr_graph, before);
    // Too many nodes are refused before anything is added.
    let many: Vec<String> = (0..300).map(|_| r#"{"kind":"number","value":1}"#.to_string()).collect();
    let json = format!(r#"{{"cmd":"attr_graph","op":"paste","nodes":[{}]}}"#, many.join(","));
    assert!(d.execute(serde_json::from_str(&json).unwrap()).is_err());
    assert_eq!(d.scene.attr_graph, before);
}

#[test]
fn nodes_group_collapse_rename_and_ungroup_as_undo_steps_and_survive_deletion() {
    let mut d = Document::new();
    let (_, _, drv, remap, out) = door_rig(&mut d);
    let made = run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"group","nodes":[{drv},{remap},999]}}"#));
    let gid: u64 = made.warnings.iter().find_map(|w| w.strip_prefix("group ").and_then(|n| n.parse().ok())).unwrap();
    let g = &d.scene.attr_graph.groups[0];
    assert_eq!((g.id, g.title.as_str(), g.nodes.clone()), (gid, "Group 1", vec![drv, remap]), "unknown nodes are left out");
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"set_group","id":{gid},"collapsed":true,"title":"Lever"}}"#));
    assert!(d.scene.attr_graph.groups[0].collapsed && d.scene.attr_graph.groups[0].title == "Lever");
    // A node joins one group at most: grouping it again moves it.
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"group","nodes":[{remap},{out}],"title":"Out"}}"#));
    assert_eq!(d.scene.attr_graph.groups[0].nodes, vec![drv]);
    // Removing a node takes it out of its group; the last one out takes the group too.
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"remove","id":{drv}}}"#));
    assert_eq!(d.scene.attr_graph.groups.len(), 1);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.attr_graph.groups.len(), 2, "undo brings the group back");
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"ungroup","id":{gid}}}"#));
    assert!(d.scene.attr_graph.groups.iter().all(|g| g.id != gid));
    assert!(d.execute(serde_json::from_str(&format!(r#"{{"cmd":"attr_graph","op":"ungroup","id":{gid}}}"#)).unwrap()).is_err());
    // The graph still drives what it drove: groups are layout only.
    assert!(crate::attr_graph::problems(&d).is_empty());
}

#[test]
fn vector_nodes_read_three_parts_measure_and_cross_and_each_output_links_on_its_own() {
    let mut d = Document::new();
    let lever = group(&mut d, "Lever");
    let door = group(&mut d, "Door");
    d.execute(Command::Anim(AnimCommand::SetAttr { id: lever, path: "translate.x".into(), value: 3.0 })).unwrap();
    d.execute(Command::Anim(AnimCommand::SetAttr { id: lever, path: "translate.y".into(), value: 4.0 })).unwrap();
    // The lever's distance from its origin drives the door's height: |(3, 4, 0)| = 5.
    let read = add(&mut d, "read_vector", &format!(r#","node":{{"kind":"read_vector","object":{},"path":"translate"}}"#, lever.0));
    let length = add(&mut d, "vector_measure", r#","node":{"kind":"vector_measure","op":"length"}"#);
    let out = add(&mut d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"translate.y"}}"#, door.0));
    for k in 0..3 {
        run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{read},"output":{k},"to":{length},"input":{k}}}"#));
    }
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{length},"to":{out}}}"#));
    assert!((d.scene.attr(door, "translate.y").unwrap() - 5.0).abs() < 1e-4);
    // X × Y = Z: the cross product's third output drives the door's depth.
    let cross = add(&mut d, "vector_math", r#","node":{"kind":"vector_math","op":"cross","a":[1,0,0],"b":[0,1,0]}"#);
    let depth = add(&mut d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"translate.z"}}"#, door.0));
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{cross},"output":2,"to":{depth}}}"#));
    assert!((d.scene.attr(door, "translate.z").unwrap() - 1.0).abs() < 1e-4);
    // A vector node has three outputs, not four; a vector with no x part is refused.
    assert!(d.execute(serde_json::from_str(&format!(r#"{{"cmd":"attr_graph","op":"link","from":{cross},"output":3,"to":{depth}}}"#)).unwrap()).is_err());
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"set","id":{read},"node":{{"kind":"read_vector","object":{},"path":"nothing"}}}}"#, lever.0));
    assert!(crate::attr_graph::problems(&d).values().any(|p| p.contains("nothing.x")), "{:?}", crate::attr_graph::problems(&d));
}

/// The first numeric attribute of `id` whose path contains `part`.
fn path_with(d: &Document, id: ObjectId, part: &str) -> String {
    let all = modelcraft_scene::attr::list(d.scene.get(id).unwrap());
    all.iter().map(|(p, _)| p.clone()).find(|p| p.contains(part)).unwrap_or_else(|| panic!("no {part} among {all:?}"))
}

/// Lever rotate.z → `path` of `target`, straight through.
fn drive(d: &mut Document, lever: ObjectId, target: ObjectId, path: &str) {
    let drv = add(d, "driver", &format!(r#","node":{{"kind":"driver","object":{},"path":"rotate.z"}}"#, lever.0));
    let out = add(d, "driven", &format!(r#","node":{{"kind":"driven","object":{},"path":"{path}"}}"#, target.0));
    run(d, &format!(r#"{{"cmd":"attr_graph","op":"link","from":{drv},"to":{out}}}"#));
}

#[test]
fn a_graph_drives_a_clone_generator_and_a_deformer_and_their_results_follow() {
    let mut d = Document::new();
    let lever = group(&mut d, "Lever");
    // A clone generator's count: the evaluated clones follow every change.
    let g = d.execute(Command::AddCloner { kind: "linear".into(), input: None }).unwrap().created[0];
    let count = path_with(&d, g, "count");
    drive(&mut d, lever, g, &count);
    for n in [7.0, 3.0, 9.0] {
        set_x(&mut d, lever, n);
        assert_eq!(d.scene.attr(g, &count), Some(n), "{count}");
        let clones = d.eval.evaluate(&d.scene, g).instances.map(|i| i.clones.instances.len());
        assert_eq!(clones, Some(n as usize), "{count} at {n}");
    }
    // A bend deformer's angle: the bent mesh changes with the lever.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let bend = d.execute(Command::AddDeformer { kind: "bend".into(), target: cube }).unwrap().created[0];
    let angle = path_with(&d, bend, "angle");
    drive(&mut d, lever, bend, &angle);
    let shape = |d: &mut Document| {
        let m = d.eval.evaluate(&d.scene, cube).mesh;
        (0..m.vertex_count()).map(|v| m.position(v as u32)).fold(0.0f32, |s, p| s + p.x.abs() + p.y.abs() + p.z.abs())
    };
    set_x(&mut d, lever, 0.0);
    let flat = shape(&mut d);
    set_x(&mut d, lever, 90.0);
    assert!(d.scene.attr(bend, &angle).is_some_and(|a| (a - 90.0).abs() < 1e-4), "{angle} is stored as f32");
    assert!((shape(&mut d) - flat).abs() > 1e-3, "the cube bends when the lever turns");
}

#[test]
fn layout_commands_change_the_editor_only_and_undo() {
    let mut d = Document::new();
    let (lever, door, drv, remap, _) = door_rig(&mut d);
    set_x(&mut d, lever, 45.0);
    let before = d.scene.attr(door, "translate.y");
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"look","id":{remap},"colour":3,"collapsed":true}}"#));
    let out = run(&mut d, r#"{"cmd":"attr_graph","op":"note","note":{"id":0,"title":"Door","text":"Opens with the lever","pos":[10,20]}}"#);
    assert!(out.warnings.iter().any(|w| w == "note 1"), "{:?}", out.warnings);
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"reroute","to":{remap},"input":0,"points":[[100,40],[120,60]]}}"#));
    let g = &d.scene.attr_graph;
    let node = g.node(remap).unwrap();
    assert_eq!((node.colour, node.collapsed), (3, true));
    assert_eq!(g.notes.len(), 1);
    assert_eq!(g.reroute(remap, 0).len(), 2);
    assert_eq!(d.scene.attr(door, "translate.y"), before, "layout changes nothing computed");
    // A reroute on an input with no link is refused.
    assert!(d.execute(serde_json::from_str(&format!(r#"{{"cmd":"attr_graph","op":"reroute","to":{drv},"input":0,"points":[[1,1]]}}"#)).unwrap()).is_err());
    // Each is one step: three undos take them all back.
    for _ in 0..3 {
        d.execute(Command::Undo).unwrap();
    }
    let g = &d.scene.attr_graph;
    assert!(g.notes.is_empty() && g.reroutes.is_empty());
    assert_eq!(g.node(remap).unwrap().colour, 0);
    run(&mut d, r#"{"cmd":"attr_graph","op":"note","note":{"id":0,"text":"x","pos":[0,0]}}"#);
    run(&mut d, r#"{"cmd":"attr_graph","op":"remove_note","id":1}"#);
    assert!(d.scene.attr_graph.notes.is_empty());
}

#[test]
fn a_graph_saved_without_layout_fields_loads() {
    let mut d = Document::new();
    let _ = door_rig(&mut d);
    let text = serde_json::to_string(&d.scene.attr_graph).unwrap();
    assert!(!text.contains("colour") && !text.contains("collapsed") && !text.contains("notes") && !text.contains("reroutes"), "{text}");
    let back: modelcraft_scene::attr_graph::AttrGraph = serde_json::from_str(&text).unwrap();
    assert_eq!(back.nodes.len(), 3);
    assert!(back.nodes.iter().all(|n| n.colour == 0 && !n.collapsed));
}

#[test]
fn a_muted_node_passes_its_input_through_and_undo_turns_it_on() {
    let mut d = Document::new();
    let (lever, door, _, remap, out) = door_rig(&mut d);
    set_x(&mut d, lever, 45.0);
    assert!((d.scene.attr(door, "translate.y").unwrap() - 1.0).abs() < 1e-4, "remapped");
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"mute","id":{remap},"muted":true}}"#));
    assert!((d.scene.attr(door, "translate.y").unwrap() - 45.0).abs() < 1e-4, "the lever's turn passes straight through");
    d.execute(Command::Undo).unwrap();
    assert!((d.scene.attr(door, "translate.y").unwrap() - 1.0).abs() < 1e-4, "undo turns the remap back on");
    // A muted driven node drives nothing: its constraint goes.
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"mute","id":{out},"muted":true}}"#));
    assert_eq!(d.scene.constraints.list().iter().filter(|c| c.name.starts_with(CONSTRAINT_PREFIX)).count(), 0);
}

#[test]
fn places_are_saved_on_attribute_nodes_and_scene_objects() {
    let mut d = Document::new();
    let (lever, _, drv, remap, _) = door_rig(&mut d);
    run(&mut d, &format!(r#"{{"cmd":"attr_graph","op":"place","places":[[{drv},[10,20]],[{remap},[300,20]]]}}"#));
    assert_eq!(d.scene.attr_graph.node(drv).unwrap().pos, Some([10.0, 20.0]));
    assert!(d.execute(serde_json::from_str(r#"{"cmd":"attr_graph","op":"place","places":[[999,[0,0]]]}"#).unwrap()).is_err(), "no such node");
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.attr_graph.node(drv).unwrap().pos, None, "one step");
    // An object's node in Scene Nodes.
    run(&mut d, &format!(r#"{{"cmd":"organize","op":"place_nodes","places":[[{},[64,32]]]}}"#, lever.0));
    assert_eq!(d.scene.get(lever).unwrap().node_pos, Some([64.0, 32.0]));
    let text = serde_json::to_string(d.scene.get(lever).unwrap()).unwrap();
    assert!(text.contains("node_pos"));
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.get(lever).unwrap().node_pos, None);
    let text = serde_json::to_string(d.scene.get(lever).unwrap()).unwrap();
    assert!(!text.contains("node_pos"), "an object with no place is saved as before");
    let back: modelcraft_scene::Object = serde_json::from_str(&text).unwrap();
    assert_eq!(back.node_pos, None, "and loads");
}
