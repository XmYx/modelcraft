//! Tests of `Command::PlaceInTree`: sibling order in the scene tree, undo, the journal form and
//! the checks `reparent` already makes.

use super::*;
use modelcraft_scene::ObjectId;

fn add(d: &mut Document, kind: &str) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]
}

fn roots(d: &Document) -> Vec<ObjectId> {
    d.scene.roots()
}

#[test]
fn place_in_tree_orders_siblings_and_undoes_as_one_step() {
    let mut d = Document::new();
    let (a, b, c) = (add(&mut d, "cube"), add(&mut d, "sphere"), add(&mut d, "torus"));
    assert_eq!(roots(&d), vec![a, b, c]);
    d.execute(Command::PlaceInTree { id: c, parent: None, index: 0 }).unwrap();
    assert_eq!(roots(&d), vec![c, a, b], "the torus goes first");
    d.execute(Command::PlaceInTree { id: c, parent: None, index: 1 }).unwrap();
    assert_eq!(roots(&d), vec![a, c, b], "index counts the siblings without the object");
    d.execute(Command::PlaceInTree { id: a, parent: None, index: 99 }).unwrap();
    assert_eq!(roots(&d), vec![c, b, a], "past the end puts it last");
    d.execute(Command::Undo).unwrap();
    assert_eq!(roots(&d), vec![a, c, b]);
    // Under a parent, at a place among its children.
    d.execute(Command::PlaceInTree { id: b, parent: Some(a), index: 0 }).unwrap();
    d.execute(Command::PlaceInTree { id: c, parent: Some(a), index: 0 }).unwrap();
    assert_eq!(d.scene.children(a), vec![c, b]);
    assert_eq!(d.scene.get(c).and_then(|o| o.parent), Some(a));
    let order: Vec<ObjectId> = d.scene.tree_order().into_iter().map(|(id, _)| id).collect();
    assert_eq!(order, vec![a, c, b]);
}

#[test]
fn place_in_tree_refuses_a_cycle_and_reads_from_json() {
    let mut d = Document::new();
    let (a, b) = (add(&mut d, "cube"), add(&mut d, "sphere"));
    d.execute(Command::PlaceInTree { id: b, parent: Some(a), index: 0 }).unwrap();
    assert!(d.execute(Command::PlaceInTree { id: a, parent: Some(b), index: 0 }).is_err(), "an object cannot go inside itself");
    assert!(d.execute(Command::PlaceInTree { id: ObjectId(999), parent: None, index: 0 }).is_err());
    let c: Command = serde_json::from_str(r#"{"cmd":"place_in_tree","id":1,"parent":null,"index":0}"#).unwrap();
    assert_eq!(c, Command::PlaceInTree { id: ObjectId(1), parent: None, index: 0 });
    // A journal written before the command existed still reads: reparent is unchanged.
    let old: Command = serde_json::from_str(r#"{"cmd":"reparent","id":2,"parent":1}"#).unwrap();
    assert_eq!(old, Command::Reparent { id: ObjectId(2), parent: Some(ObjectId(1)) });
}
