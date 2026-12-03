//! Dynamics on clones through commands: a grid of clones above the floor simulated, played back
//! by the timeline, one undo step, and refused where it cannot work.

use glam::Vec3;
use modelcraft_clone::modifier::Mode;
use modelcraft_scene::{ObjectKind, Transform};

use crate::{Command, Document};

#[test]
fn clones_fall_onto_the_floor_and_play_back_with_the_timeline() {
    let mut d = Document::new();
    let g = d.execute(Command::AddCloner { kind: "grid".into(), input: None }).unwrap().created[0];
    // Lift the generator so its clones start 2 units up.
    let t = Transform { translation: Vec3::new(0.0, 2.0, 0.0), ..d.scene.get(g).unwrap().transform };
    d.execute(Command::SetTransform { id: g, transform: t }).unwrap();
    let m = d.execute(Command::AddCloneModifier { kind: "dynamics".into(), cloner: g }).unwrap().created[0];
    // Short playback range: one second.
    d.scene.anim.time.start = 0.0;
    d.scene.anim.time.end = d.scene.anim.time.fps;
    let heights = |d: &mut Document| {
        let w = d.scene.world_matrix(g);
        let inst = d.eval.evaluate(&d.scene, g).instances.unwrap();
        inst.clones.instances.iter().map(|c| (w * c.matrix).w_axis.y).collect::<Vec<f32>>()
    };
    d.set_frame(0.0);
    let before = heights(&mut d);
    assert!(before.iter().all(|y| (y - 2.0).abs() < 1e-4));
    let steps = d.undo.len();
    d.execute(Command::SimulateClones { id: m }).unwrap();
    assert_eq!(d.undo.len(), steps + 1, "one undo step");
    assert!(
        matches!(&d.scene.get(m).unwrap().kind, ObjectKind::CloneModifier { modifier, .. } if matches!(&modifier.mode, Mode::Dynamics { baked: Some(b), .. } if b.clones == 16))
    );
    // At the start they are where the layout put them; a second later they have fallen and lie
    // on the floor (half a cube high), not through it.
    d.set_frame(0.0);
    assert!(heights(&mut d).iter().all(|y| (y - 2.0).abs() < 1e-3));
    d.set_frame(d.scene.anim.time.fps);
    let after = heights(&mut d);
    assert!(after.iter().all(|y| *y < 1.0 && *y > 0.1), "{after:?}");
    d.execute(Command::Undo).unwrap();
    assert!(heights(&mut d).iter().all(|y| (y - 2.0).abs() < 1e-4), "undone");
    // Only a Dynamics modifier simulates.
    let plain = d.execute(Command::AddCloneModifier { kind: "plain".into(), cloner: g }).unwrap().created[0];
    assert!(d.execute(Command::SimulateClones { id: plain }).is_err());
    assert!(d.execute(Command::SimulateClones { id: g }).is_err());
    let json = format!(r#"{{"cmd":"simulate_clones","id":{}}}"#, m.0);
    assert!(d.execute(serde_json::from_str::<Command>(&json).unwrap()).is_ok());
}
