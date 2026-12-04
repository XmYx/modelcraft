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

#[test]
fn move_tag_reorders_an_objects_tags_as_one_undo_step() {
    use crate::organize::OrganizeCommand;
    use modelcraft_scene::organize::{DisplayMode, Tag, TagKind};
    let mut d = Document::new();
    let a = add(&mut d, "cube");
    let set = |tag: Tag| Command::Organize(OrganizeCommand::SetTag { ids: vec![a], tag });
    d.execute(set(Tag::Display { mode: DisplayMode::Wireframe })).unwrap();
    d.execute(set(Tag::Smoothing { angle: 30.0 })).unwrap();
    d.execute(set(Tag::Protection { position: true, rotation: false, scale: false })).unwrap();
    let kinds = |d: &Document| d.scene.get(a).map(|o| o.tags.iter().map(|t| t.kind()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(kinds(&d), [TagKind::Display, TagKind::Smoothing, TagKind::Protection]);
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"organize","op":"move_tag","id":{},"kind":"protection","index":0}}"#, a.0)).unwrap();
    d.execute(c).unwrap();
    assert_eq!(kinds(&d), [TagKind::Protection, TagKind::Display, TagKind::Smoothing]);
    d.execute(Command::Organize(OrganizeCommand::MoveTag { id: a, kind: "protection".into(), index: 99 })).unwrap();
    assert_eq!(kinds(&d), [TagKind::Display, TagKind::Smoothing, TagKind::Protection], "past the end goes last");
    d.execute(Command::Undo).unwrap();
    assert_eq!(kinds(&d), [TagKind::Protection, TagKind::Display, TagKind::Smoothing]);
    assert!(d.execute(Command::Organize(OrganizeCommand::MoveTag { id: a, kind: "render".into(), index: 0 })).is_err(), "no render tag to move");
    assert!(d.execute(Command::Organize(OrganizeCommand::MoveTag { id: a, kind: "nonsense".into(), index: 0 })).is_err());
}
