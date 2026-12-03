//! Falloff fields read at other moments: delayed, trailing and frozen, driving a clone modifier
//! from a keyed field, and refreshed when only the frame changes.

use modelcraft_field::{Shape, TimeMode};
use modelcraft_scene::{Field, ObjectId, ObjectKind};

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

/// Five clones along X (0..4), a plain modifier lifting them 0.5, and a small sphere field in it
/// keyed from x = 0 at frame 0 to x = 4 at four seconds.
fn scene() -> (Document, ObjectId, ObjectId) {
    let mut d = Document::new();
    let g = d.execute(Command::AddCloner { kind: "linear".into(), input: None }).unwrap().created[0];
    let m = d.execute(Command::AddCloneModifier { kind: "plain".into(), cloner: g }).unwrap().created[0];
    let f = d.execute(Command::AddField { kind: "sphere".into(), target: m }).unwrap().created[0];
    let small = Field { shape: Shape::Sphere { radius: 0.4, inner: 0.99 }, ..Field::default_of("sphere").unwrap() };
    d.execute(Command::SetField { id: f, field: small }).unwrap();
    let fps = d.scene.anim.time.fps;
    for (frame, x) in [(0.0, 0.0), (4.0 * fps, 4.0)] {
        d.execute(Command::Anim(A::SetKey { id: f, path: "translate.x".into(), frame: Some(frame), value: Some(x) })).unwrap();
    }
    (d, g, f)
}

fn lifted(d: &mut Document, g: ObjectId, seconds: f64) -> Vec<usize> {
    let fps = d.scene.anim.time.fps;
    d.set_frame(seconds * fps);
    let inst = d.eval.evaluate(&d.scene, g).instances.unwrap();
    inst.clones.instances.iter().enumerate().filter(|(_, c)| c.matrix.w_axis.y > 0.25).map(|(i, _)| i).collect()
}

fn set_time(d: &mut Document, f: ObjectId, time: TimeMode) {
    let ObjectKind::Field { field } = &d.scene.get(f).unwrap().kind else { panic!("a field") };
    let field = Field { time, ..field.clone() };
    d.execute(Command::SetField { id: f, field }).unwrap();
}

#[test]
fn a_field_read_now_trailing_delayed_or_frozen() {
    let (mut d, g, f) = scene();
    // Read now (and the interpolation is linear enough at the keys' middle not to matter here:
    // the clone under the field is the one at its x).
    assert_eq!(lifted(&mut d, g, 0.0), vec![0]);
    assert_eq!(lifted(&mut d, g, 4.0), vec![4]);
    // A trail since 0 keeps every clone the field has passed over.
    set_time(&mut d, f, TimeMode::Trail { since: 0.0 });
    assert_eq!(lifted(&mut d, g, 4.0), vec![0, 1, 2, 3, 4]);
    assert_eq!(lifted(&mut d, g, 0.0), vec![0]);
    // Frozen at the start, the field stays on the first clone.
    set_time(&mut d, f, TimeMode::Freeze { at: 0.0 });
    assert_eq!(lifted(&mut d, g, 4.0), vec![0]);
    // Delayed by a whole animation, the field is still at the start at four seconds and
    // reaches the end four seconds after it stopped moving: only the frame changed between
    // these, so the result must not come from the cache.
    set_time(&mut d, f, TimeMode::Delay { seconds: 4.0, smooth: 0.0 });
    assert_eq!(lifted(&mut d, g, 4.0), vec![0]);
    assert_eq!(lifted(&mut d, g, 6.0), vec![2]);
    assert_eq!(lifted(&mut d, g, 8.0), vec![4]);
    // One undo step back to the frozen field, and through JSON the mode comes back.
    d.execute(Command::Undo).unwrap();
    assert_eq!(lifted(&mut d, g, 8.0), vec![0]);
    let cmd: Command = serde_json::from_str(&format!(
        r#"{{"cmd":"set_field","id":{},"field":{{"shape":"sphere","radius":0.4,"inner":0.99,"time":{{"mode":"trail"}}}}}}"#,
        f.0
    ))
    .unwrap();
    d.execute(cmd).unwrap();
    assert_eq!(lifted(&mut d, g, 2.0), vec![0, 1, 2]);
}
