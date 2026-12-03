//! Motion clips through the `anim` command: lifting keys into a clip, strips that move, speed up,
//! cycle, blend and mute, saving, undo and bad input.

use modelcraft_scene::{ObjectId, Scene};

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

fn cube(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0]
}

fn key(d: &mut Document, id: ObjectId, path: &str, frame: f64, v: f64) {
    d.execute(Command::Anim(A::SetKey { id, path: path.into(), frame: Some(frame), value: Some(v) })).unwrap();
}

fn x_at(d: &Document, id: ObjectId, frame: f64) -> f64 {
    d.scene.anim.value_at(id, "translate.x", frame).unwrap_or(f64::NAN)
}

#[test]
fn keys_become_a_clip_whose_strips_move_cycle_blend_and_mute() {
    let mut d = Document::new();
    let id = cube(&mut d);
    key(&mut d, id, "translate.x", 0.0, 0.0);
    key(&mut d, id, "translate.x", 24.0, 10.0);
    let json = format!(r#"{{"cmd":"anim","op":"make_clip","name":"Walk","ids":[{}]}}"#, id.0);
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    // The keys left the timeline; a strip plays them where they were.
    assert!(d.scene.anim.curve(id, "translate.x").is_none());
    let clip = d.scene.anim.clips.clips[0].id;
    assert_eq!((d.scene.anim.clips.clips[0].start, d.scene.anim.clips.clips[0].end), (0.0, 24.0));
    assert_eq!(x_at(&d, id, 0.0), 0.0);
    assert_eq!(x_at(&d, id, 24.0), 10.0);
    assert!(d.scene.moves(id), "a strip moves the object");
    // A second strip at 100, twice as fast, twice: 100..124.
    d.execute(Command::Anim(A::AddStrip { clip, start: Some(100.0), speed: Some(2.0), cycles: Some(2.0) })).unwrap();
    assert_eq!(x_at(&d, id, 112.0), 0.0, "the second cycle starts again");
    assert_eq!(x_at(&d, id, 124.0), 10.0, "the end of the last cycle is the clip's end");
    let mid = x_at(&d, id, 106.0);
    assert!(mid > 1.0 && mid < 9.0, "{mid}");
    assert!(d.scene.anim.value_at(id, "translate.x", 130.0).is_none(), "after every strip nothing drives it");
    // A base key below the first strip: weight 0.5 is half way between the two.
    key(&mut d, id, "translate.x", 24.0, 4.0);
    d.execute(Command::Anim(A::SetStrip { index: 0, start: None, speed: None, cycles: None, weight: Some(0.5), blend_in: None, blend_out: None, mute: None }))
        .unwrap();
    assert!((x_at(&d, id, 24.0) - 7.0).abs() < 1e-9);
    // Blending in over 10 frames, at full weight: frame 5 is half way from the base to the clip.
    d.execute(Command::Anim(A::SetStrip {
        index: 0,
        start: None,
        speed: None,
        cycles: None,
        weight: Some(1.0),
        blend_in: Some(10.0),
        blend_out: None,
        mute: None,
    }))
    .unwrap();
    let clip5 = d.scene.anim.clips.clips[0].tracks[0].curve.eval(5.0).unwrap();
    assert!((x_at(&d, id, 5.0) - (4.0 + (clip5 - 4.0) * 0.5)).abs() < 1e-9);
    // Muted, only the base is left; the object shows the value at the current frame.
    d.execute(Command::Anim(A::SetStrip { index: 0, start: None, speed: None, cycles: None, weight: None, blend_in: None, blend_out: None, mute: Some(true) }))
        .unwrap();
    assert_eq!(x_at(&d, id, 24.0), 4.0);
    d.execute(Command::Anim(A::SetTime { frame: 112.0 })).unwrap();
    assert_eq!(d.scene.get(id).unwrap().transform.translation.x, 0.0, "the scene shows the strip's value");
    // Saved and read back.
    let back: Scene = serde_json::from_str(&serde_json::to_string(&d.scene).unwrap()).unwrap();
    assert_eq!(back.anim.clips, d.scene.anim.clips);
    // Removing the clip removes its strips; undo puts them back.
    d.execute(Command::Anim(A::RemoveClip { clip })).unwrap();
    assert!(d.scene.anim.clips.is_empty());
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.anim.clips.strips.len(), 2);
}

#[test]
fn bad_clip_input_is_refused_and_changes_nothing() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let still = cube(&mut d);
    key(&mut d, id, "translate.x", 0.0, 0.0);
    key(&mut d, id, "translate.x", 10.0, 1.0);
    let before = d.scene.anim.clone();
    for bad in [
        A::MakeClip { name: " ".into(), ids: vec![id], start: None, end: None, keep_keys: false },
        A::MakeClip { name: "None".into(), ids: vec![still], start: None, end: None, keep_keys: false },
        A::MakeClip { name: "Gone".into(), ids: vec![ObjectId(999)], start: None, end: None, keep_keys: false },
        A::MakeClip { name: "Back".into(), ids: vec![id], start: Some(10.0), end: Some(2.0), keep_keys: false },
        A::MakeClip { name: "Nan".into(), ids: vec![id], start: Some(f64::NAN), end: None, keep_keys: false },
        A::AddStrip { clip: 7, start: None, speed: None, cycles: None },
        A::SetStrip { index: 0, start: None, speed: None, cycles: None, weight: None, blend_in: None, blend_out: None, mute: None },
        A::RemoveStrip { index: 0 },
        A::RemoveClip { clip: 1 },
    ] {
        assert!(d.execute(Command::Anim(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.anim, before);
    // Keeping the keys copies them: the curve stays and no strip is added.
    d.execute(Command::Anim(A::MakeClip { name: "Copy".into(), ids: vec![id], start: None, end: None, keep_keys: true })).unwrap();
    assert!(d.scene.anim.curve(id, "translate.x").is_some());
    assert!(d.scene.anim.clips.strips.is_empty());
    let clip = d.scene.anim.clips.clips[0].id;
    for bad in [
        A::AddStrip { clip, start: Some(f64::INFINITY), speed: None, cycles: None },
        A::SetStrip { index: 9, start: None, speed: None, cycles: None, weight: None, blend_in: None, blend_out: None, mute: None },
    ] {
        assert!(d.execute(Command::Anim(bad.clone())).is_err(), "{bad:?}");
    }
    d.execute(Command::Anim(A::AddStrip { clip, start: Some(0.0), speed: None, cycles: None })).unwrap();
    for bad in [
        A::SetStrip { index: 0, start: None, speed: Some(0.0), cycles: None, weight: None, blend_in: None, blend_out: None, mute: None },
        A::SetStrip { index: 0, start: None, speed: None, cycles: Some(-1.0), weight: None, blend_in: None, blend_out: None, mute: None },
        A::SetStrip { index: 0, start: None, speed: None, cycles: None, weight: Some(f64::NAN), blend_in: None, blend_out: None, mute: None },
    ] {
        assert!(d.execute(Command::Anim(bad.clone())).is_err(), "{bad:?}");
    }
}
