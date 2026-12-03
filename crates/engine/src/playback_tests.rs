//! Cached playback: a second pass over the same frames evaluates nothing, gives the same
//! meshes, and an edit is never answered from the cache.

use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::ObjectId;
use modelcraft_scene::playback::DEFAULT_BUDGET;

use crate::anim::AnimCommand as A;
use crate::rig::{BindMethod, RigCommand as R};
use crate::{Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3]) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: None })).unwrap().created[0]
}

/// A skinned cylinder whose elbow turns from frame 0 to 10.
fn arm(d: &mut Document) -> (ObjectId, ObjectId) {
    let mesh = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Cylinder { radius: 0.4, height: 4.0, sides: 12, rings: 16, caps: true } }).unwrap();
    let a = joint(d, None, [0.0, -2.0, 0.0]);
    let b = joint(d, Some(a), [0.0, 0.0, 0.0]);
    let c = joint(d, Some(b), [0.0, 2.0, 0.0]);
    d.execute(Command::Rig(R::BindSkin { mesh, joints: vec![a, b, c], method: BindMethod::Distance, influences: 2, dual_quaternion: false })).unwrap();
    for (f, v) in [(0.0, 0.0), (10.0, 90.0)] {
        d.execute(Command::Anim(A::SetKey { id: b, path: "rotate.z".into(), frame: Some(f), value: Some(v) })).unwrap();
    }
    (mesh, b)
}

fn pass(d: &mut Document, mesh: ObjectId) -> Vec<Vec<glam::Vec3>> {
    (0..=10)
        .map(|f| {
            d.scene.set_frame(f as f64);
            d.eval.evaluate(&d.scene, mesh).mesh.positions().to_vec()
        })
        .collect()
}

#[test]
fn a_second_pass_comes_from_the_cache_and_edits_are_never_stale() {
    let mut d = Document::new();
    let (mesh, elbow) = arm(&mut d);
    d.eval.set_playback_cache(Some(DEFAULT_BUDGET));
    let first = pass(&mut d, mesh);
    let evaluations = d.eval.evaluations;
    let second = pass(&mut d, mesh);
    assert_eq!(d.eval.evaluations, evaluations, "nothing evaluated again");
    assert_eq!(first, second, "the same meshes");
    let c = d.eval.playback_cache().unwrap();
    assert!(c.hits >= 10 && c.len() >= 11, "hits {} entries {}", c.hits, c.len());
    // Without the cache the same pass evaluates every frame again.
    d.eval.set_playback_cache(None);
    pass(&mut d, mesh);
    assert!(d.eval.evaluations >= evaluations + 10);
    // An edit (a new key) gives new results, not the cached ones.
    d.eval.set_playback_cache(Some(DEFAULT_BUDGET));
    let before = pass(&mut d, mesh);
    d.execute(Command::Anim(A::SetKey { id: elbow, path: "rotate.z".into(), frame: Some(10.0), value: Some(45.0) })).unwrap();
    let after = pass(&mut d, mesh);
    assert_eq!(before[0], after[0], "frame 0 did not change");
    assert_ne!(before[10], after[10], "frame 10 shows the edit");
    // Clearing keeps it on and empty.
    d.eval.clear_playback_cache();
    assert!(d.eval.playback_cache().is_some_and(|c| c.is_empty()));
}

#[test]
fn keyed_parameters_are_read_back_by_frame_while_playing_until_an_edit() {
    let mut d = Document::new();
    let id = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    for (f, v) in [(0.0, 0.5), (10.0, 2.0)] {
        d.execute(Command::Anim(A::SetKey { id, path: "primitive.radius".into(), frame: Some(f), value: Some(v) })).unwrap();
    }
    d.eval.set_playback_cache(Some(DEFAULT_BUDGET));
    // Not playing: a keyed parameter gives a new key every frame, so a second pass evaluates again.
    pass(&mut d, id);
    let before = d.eval.evaluations;
    pass(&mut d, id);
    assert!(d.eval.evaluations > before);
    // Playing: the second pass comes from the results kept by frame, and is the same.
    d.eval.set_playback_running(Some(d.edits));
    let first = pass(&mut d, id);
    let evaluations = d.eval.evaluations;
    let second = pass(&mut d, id);
    assert_eq!(d.eval.evaluations, evaluations, "nothing evaluated again");
    assert_eq!(first, second);
    // An edit changes the stamp: the kept frames go and the edit shows.
    d.execute(Command::Anim(A::SetKey { id, path: "primitive.radius".into(), frame: Some(10.0), value: Some(4.0) })).unwrap();
    d.eval.set_playback_running(Some(d.edits));
    let after = pass(&mut d, id);
    assert_ne!(after[10], second[10], "frame 10 shows the edit");
    // Going to a frame is not an edit.
    let edits = d.edits;
    d.execute(Command::Anim(A::SetTime { frame: 3.0 })).unwrap();
    assert_eq!(d.edits, edits);
}
