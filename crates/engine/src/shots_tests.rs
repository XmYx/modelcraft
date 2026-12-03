//! The camera sequencer: shots cut the render camera by frame, follow-on placement, ordering,
//! removal with the camera, saving, undo and bad input.

use modelcraft_scene::{ObjectId, Scene};

use crate::anim::AnimCommand as A;
use crate::stage::StageCommand;
use crate::{Command, Document};

fn camera(d: &mut Document, name: &str) -> ObjectId {
    d.execute(Command::Stage(StageCommand::AddCamera { name: Some(name.into()), parent: None, transform: None })).unwrap().created[0]
}

#[test]
fn shots_choose_the_render_camera_frame_by_frame() {
    let mut d = Document::new();
    let wide = camera(&mut d, "Wide");
    let close = camera(&mut d, "Close");
    d.execute(Command::Stage(StageCommand::SetRenderCamera { id: Some(wide) })).unwrap();
    // The first shot starts at the playback start and lasts 48 frames; the next follows it.
    let json = format!(r#"{{"cmd":"anim","op":"add_shot","camera":{}}}"#, wide.0);
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    d.execute(Command::Anim(A::AddShot { name: Some("Close up".into()), camera: close, start: None, end: Some(80.0) })).unwrap();
    let start = d.scene.anim.time.start;
    assert_eq!((d.scene.shots[0].start, d.scene.shots[0].end), (start, start + 47.0));
    assert_eq!((d.scene.shots[1].name.as_str(), d.scene.shots[1].start, d.scene.shots[1].end), ("Close up", start + 48.0, 80.0));
    for (frame, want) in [(start, wide), (start + 47.0, wide), (start + 48.0, close), (80.0, close)] {
        d.scene.set_frame(frame);
        assert_eq!(d.scene.render_camera(), Some(want), "frame {frame}");
    }
    // Outside every shot the render settings' camera is used.
    d.execute(Command::Stage(StageCommand::SetRenderCamera { id: Some(close) })).unwrap();
    d.scene.set_frame(500.0);
    assert_eq!(d.scene.render_camera(), Some(close));
    // Moving the second shot before the first reorders them; one undo step each.
    let steps = d.undo.len();
    d.execute(Command::Anim(A::SetShot { index: 1, name: None, camera: None, start: Some(-20.0), end: Some(-1.0) })).unwrap();
    assert_eq!(d.scene.shots[0].name, "Close up");
    assert_eq!(d.undo.len(), steps + 1);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.shots[1].name, "Close up");
    // Saved and read back; deleting a camera removes its shots.
    let back: Scene = serde_json::from_str(&serde_json::to_string(&d.scene).unwrap()).unwrap();
    assert_eq!(back.shots, d.scene.shots);
    d.execute(Command::Delete { ids: vec![close] }).unwrap();
    assert_eq!(d.scene.shots.len(), 1);
    d.execute(Command::Anim(A::RemoveShot { index: 0 })).unwrap();
    assert!(d.scene.shots.is_empty());
}

#[test]
fn bad_shot_input_is_refused_and_changes_nothing() {
    let mut d = Document::new();
    let cam = camera(&mut d, "Cam");
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::Anim(A::AddShot { name: None, camera: cam, start: Some(0.0), end: Some(10.0) })).unwrap();
    let before = d.scene.shots.clone();
    for bad in [
        A::AddShot { name: None, camera: cube, start: None, end: None },
        A::AddShot { name: None, camera: ObjectId(999), start: None, end: None },
        A::AddShot { name: None, camera: cam, start: Some(10.0), end: Some(5.0) },
        A::AddShot { name: None, camera: cam, start: Some(f64::NAN), end: None },
        A::SetShot { index: 3, name: None, camera: None, start: None, end: None },
        A::SetShot { index: 0, name: None, camera: Some(cube), start: None, end: None },
        A::SetShot { index: 0, name: None, camera: None, start: Some(20.0), end: None },
        A::RemoveShot { index: 4 },
    ] {
        assert!(d.execute(Command::Anim(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.shots, before);
}
