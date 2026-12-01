//! The soundtrack setting: link, change, unlink, undo, saving, scripts' JSON and hostile files.

use modelcraft_scene::Scene;
use modelcraft_scene::sound::SoundTrack;

use crate::{AnimCommand as A, Command, Document};

fn set(d: &mut Document, path: Option<&str>, start: Option<f64>, gain: Option<f32>, mute: Option<bool>) -> Result<(), crate::EngineError> {
    d.execute(Command::Anim(A::SetSound { path: path.map(str::to_string), start, gain, mute })).map(|_| ())
}

#[test]
fn a_sound_is_linked_changed_and_removed_in_undo_steps() {
    let mut d = Document::new();
    assert!(set(&mut d, None, Some(3.0), None, None).is_err(), "nothing to change yet");
    set(&mut d, Some("/sounds/line.wav"), Some(12.0), None, None).unwrap();
    assert_eq!(d.scene.anim.sound, Some(SoundTrack { path: "/sounds/line.wav".into(), start: 12.0, gain: 1.0, mute: false }));
    set(&mut d, None, None, Some(5.0), Some(true)).unwrap();
    let s = d.scene.anim.sound.clone().unwrap();
    assert_eq!((s.gain, s.mute, s.start), (2.0, true, 12.0), "the gain is kept within 0..2");
    set(&mut d, Some("/sounds/other.wav"), None, None, None).unwrap();
    assert_eq!(d.scene.anim.sound.as_ref().map(|s| (s.path.as_str(), s.start)), Some(("/sounds/other.wav", 12.0)), "a new file keeps the timing");
    assert!(set(&mut d, None, Some(f64::NAN), None, None).is_err());
    assert!(set(&mut d, Some("  "), None, None, None).is_err());
    d.execute(Command::Anim(A::RemoveSound)).unwrap();
    assert!(d.scene.anim.sound.is_none());
    assert!(d.execute(Command::Anim(A::RemoveSound)).is_err());
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.anim.sound.is_some(), "undo links it again");
}

#[test]
fn the_sound_is_saved_with_the_project_and_commands_are_json() {
    let dir = std::env::temp_dir().join(format!("mc-sound-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.modelcraft");
    let mut d = Document::new();
    set(&mut d, Some("voice.wav"), Some(4.0), Some(0.5), None).unwrap();
    d.save_as(&path).unwrap();
    assert_eq!(Document::open(&path).unwrap().scene.anim.sound, d.scene.anim.sound);
    let _ = std::fs::remove_dir_all(&dir);
    let c: Command = serde_json::from_str(r#"{"cmd":"anim","op":"set_sound","path":"a.wav"}"#).unwrap();
    assert_eq!(c, Command::Anim(A::SetSound { path: Some("a.wav".into()), start: None, gain: None, mute: None }));
    assert!(!serde_json::to_string(&Scene::default()).unwrap().contains("sound"));
}

#[test]
fn a_hostile_sound_setting_is_repaired_or_dropped() {
    let mut scene = serde_json::to_value(Scene::default()).unwrap();
    scene["anim"] = serde_json::json!({"sound": {"path": "x.wav", "start": 1e300, "gain": -4.0}});
    let s: Scene = serde_json::from_value(scene.clone()).unwrap();
    let s = s.repaired().unwrap();
    let t = s.anim.sound.unwrap();
    assert!(t.start.is_finite() && t.start.abs() < 1e12 && t.gain == 0.0, "{t:?}");
    scene["anim"] = serde_json::json!({"sound": {"path": ""}});
    let s: Scene = serde_json::from_value(scene).unwrap();
    assert!(s.repaired().unwrap().anim.sound.is_none());
}
