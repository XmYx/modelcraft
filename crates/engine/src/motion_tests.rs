//! Importing BVH motion capture: joints, keys at scene frames, scale, the script path check and
//! the bounds.

use glam::{Quat, Vec3};
use modelcraft_anim::bvh::{Channel, Joint, Motion};
use modelcraft_scene::ObjectId;

use crate::rig::RigCommand as R;
use crate::{AnimCommand, Command, Document, Outcome};

const WALK: &str = "HIERARCHY
ROOT Hips
{
  OFFSET 0 0 0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT Chest
  {
    OFFSET 0 10 0
    CHANNELS 3 Zrotation Xrotation Yrotation
    End Site
    {
      OFFSET 0 5 0
    }
  }
}
MOTION
Frames: 3
Frame Time: 0.04166667
0 90 0   0 0 0    0 0 0
50 90 0  0 0 90   30 0 0
100 90 0 0 0 180  0 45 10
";

fn file(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-motion-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("walk.bvh");
    std::fs::write(&p, text).unwrap();
    p
}

fn find(d: &Document, name: &str) -> ObjectId {
    d.scene.objects().iter().find(|o| o.name == name).map(|o| o.id).unwrap_or_else(|| panic!("no {name}"))
}

fn import(d: &mut Document, path: &std::path::Path) -> Outcome {
    d.execute(Command::Rig(R::ImportMotion { path: path.to_string_lossy().into_owned(), scale: 0.01, start: Some(1.0), parent: None })).unwrap()
}

#[test]
fn a_bvh_file_becomes_keyed_joints_in_one_undo_step() {
    let path = file("walk", WALK);
    let mut d = Document::new();
    d.execute(Command::Anim(AnimCommand::SetTimeRange { start: None, end: None, fps: Some(24.0) })).unwrap();
    let n = d.undo.len();
    let out = import(&mut d, &path);
    assert_eq!(d.undo.len(), n + 1);
    assert_eq!(out.created.len(), 3, "Hips, Chest and the chain's tip");
    assert!(out.warnings.iter().any(|w| w.contains("2 joints, 3 frames")), "{:?}", out.warnings);
    let (hips, chest, tip) = (find(&d, "Hips"), find(&d, "Chest"), find(&d, "Chest end"));
    assert_eq!(d.scene.get(chest).unwrap().parent, Some(hips));
    assert_eq!(d.scene.get(tip).unwrap().parent, Some(chest));
    // At 1/24 s a frame and 24 frames a second, BVH frame i is scene frame 1 + i.
    assert_eq!(d.scene.anim.curve(hips, "translate.x").unwrap().keys.len(), 3);
    assert!(d.scene.anim.curve(chest, "translate.x").is_none(), "no position channels, no position keys");
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 2.0 })).unwrap();
    assert!((d.scene.attr(hips, "translate.x").unwrap() - 0.5).abs() < 1e-4, "centimetres to metres");
    // Frame 2: the hips turn 90° about Y and the chest 30° about Z; the tip follows both.
    let rel = |d: &Document| d.scene.world_matrix(tip).transform_point3(Vec3::ZERO) - d.scene.world_matrix(chest).transform_point3(Vec3::ZERO);
    let up = Vec3::new(0.0, 0.05, 0.0);
    let want = Quat::from_rotation_y(90f32.to_radians()) * Quat::from_rotation_z(30f32.to_radians()) * up;
    assert!(rel(&d).distance(want) < 1e-4, "{:?} vs {want:?}", rel(&d));
    // Frame 3: a half turn of the hips and two rotations of the chest, composed Z, X, Y.
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 3.0 })).unwrap();
    let want = Quat::from_rotation_y(180f32.to_radians()) * Quat::from_rotation_x(45f32.to_radians()) * Quat::from_rotation_y(10f32.to_radians()) * up;
    assert!(rel(&d).distance(want) < 1e-4, "{:?} vs {want:?}", rel(&d));
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.objects().iter().all(|o| o.name != "Hips"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn bad_files_scales_and_parents_are_refused() {
    let mut d = Document::new();
    let missing = R::ImportMotion { path: "/nowhere/none.bvh".into(), scale: 1.0, start: None, parent: None };
    assert!(d.execute(Command::Rig(missing)).is_err());
    let bad = file("bad", "HIERARCHY ROOT a {");
    assert!(d.execute(Command::Rig(R::ImportMotion { path: bad.to_string_lossy().into_owned(), scale: 1.0, start: None, parent: None })).is_err());
    let good = file("scale", WALK);
    for scale in [0.0, -1.0, f32::NAN] {
        assert!(d.execute(Command::Rig(R::ImportMotion { path: good.to_string_lossy().into_owned(), scale, start: None, parent: None })).is_err());
    }
    let parent = Some(ObjectId(999));
    assert!(d.execute(Command::Rig(R::ImportMotion { path: good.to_string_lossy().into_owned(), scale: 1.0, start: None, parent })).is_err());
    assert!(d.scene.objects().is_empty(), "nothing is left behind by a refused import");
    let c: Command = serde_json::from_str(r#"{"cmd":"rig","op":"import_motion","path":"a.bvh"}"#).unwrap();
    assert_eq!(c, Command::Rig(R::ImportMotion { path: "a.bvh".into(), scale: 1.0, start: None, parent: None }));
    let _ = std::fs::remove_dir_all(bad.parent().unwrap());
    let _ = std::fs::remove_dir_all(good.parent().unwrap());
}

#[test]
fn a_motion_with_too_many_keys_is_refused_before_anything_is_made() {
    let joints: Vec<Joint> = (0..1024)
        .map(|i: usize| Joint {
            name: format!("j{i}"),
            parent: i.checked_sub(1),
            offset: Vec3::Y,
            channels: vec![Channel::Xposition, Channel::Yposition, Channel::Zposition, Channel::Xrotation, Channel::Yrotation, Channel::Zrotation],
            end: None,
        })
        .collect();
    let frames = vec![vec![0.0f32; 1024 * 6]; crate::motion::MAX_IMPORT_KEYS / (1024 * 6) + 1];
    let m = Motion { joints, frame_time: 0.04, frames };
    let mut d = Document::new();
    let mut out = Outcome::default();
    assert!(crate::motion::apply_motion(&mut d, &m, "big", 1.0, None, None, &mut out).is_err());
    assert!(d.scene.objects().is_empty());
}
