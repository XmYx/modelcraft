//! The Wireframe generator through commands: atoms and bonds of its input, live as the input
//! changes, settings as one undo step each, and JSON.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::ObjectKind;
use modelcraft_scene::generator::Generator;

use crate::{Command, Document, ProceduralCommand};

fn faces(d: &mut Document, id: modelcraft_scene::ObjectId) -> usize {
    d.eval.evaluate(&d.scene, id).mesh.face_count()
}

#[test]
fn a_wireframe_makes_atoms_and_bonds_of_its_input_and_follows_it() {
    let mut d = Document::new();
    let id = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "wireframe".into(), inputs: vec![] })).unwrap().created[0];
    // The starter input is an icosahedron: 12 balls of 8 × 4 faces and 30 tubes of 8.
    assert_eq!(faces(&mut d, id), 12 * 32 + 30 * 8);
    let input = d.scene.children(id)[0];
    // Bonds off: only the balls; one undo step.
    let undo = d.undo.len();
    let g = Generator::Wireframe { atom_radius: 0.05, bond_radius: 0.02, sides: 8, atoms: true, bonds: false };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    assert_eq!(faces(&mut d, id), 12 * 32);
    // Atoms off: capped tubes only.
    let g = Generator::Wireframe { atom_radius: 0.05, bond_radius: 0.02, sides: 6, atoms: false, bonds: true };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g })).unwrap();
    assert_eq!(faces(&mut d, id), 30 * (6 + 2));
    // A different input: the result follows it.
    d.execute(Command::SetPrimitive { id: input, primitive: Primitive::Cube { size: Vec3::ONE, segments: 1 } }).unwrap();
    assert_eq!(faces(&mut d, id), 12 * (6 + 2));
    d.execute(Command::Undo).unwrap();
    assert_eq!(faces(&mut d, id), 30 * (6 + 2));
    // Turning both off is reported, not a crash.
    let g = Generator::Wireframe { atom_radius: 0.05, bond_radius: 0.02, sides: 6, atoms: false, bonds: false };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g })).unwrap();
    assert!(!d.eval.evaluate(&d.scene, id).errors.is_empty());
}

#[test]
fn wireframe_settings_go_through_json_and_are_clamped() {
    let mut d = Document::new();
    let id = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "wireframe".into(), inputs: vec![] })).unwrap().created[0];
    let j = format!(
        r#"{{"cmd":"procedural","op":"set_generator","id":{},"generator":{{"gen":"wireframe","atom_radius":0.1,"bond_radius":0.03,"sides":1000}}}}"#,
        id.0
    );
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    let ObjectKind::Generator { generator } = &d.scene.get(id).unwrap().kind else { panic!("not a generator") };
    assert!(matches!(generator, Generator::Wireframe { atoms: true, bonds: true, .. }), "atoms and bonds default to on");
    // Sides past the limit are clamped when it runs.
    let max = modelcraft_ops::wireframe::MAX_SIDES as usize;
    assert_eq!(faces(&mut d, id), 12 * max * (max / 2) + 30 * max);
}
