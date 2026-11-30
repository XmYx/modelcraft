//! The pose library: save, apply (whole, partial, blended, keyed), names across scenes, undo,
//! saving, pose files and hostile input.

use glam::Quat;
use modelcraft_scene::pose::{MAX_POSE_NAME, MAX_POSE_OBJECTS, MAX_POSES, PoseLibrary, blend};
use modelcraft_scene::{ObjectId, Scene, Transform};

use crate::pose::PoseCommand as P;
use crate::{AnimCommand, Command, Document, RigCommand};

fn joint(d: &mut Document, parent: Option<ObjectId>, name: &str) -> ObjectId {
    d.execute(Command::Rig(RigCommand::AddJoint { parent, position: None, name: Some(name.into()) })).unwrap().created[0]
}

/// A three-joint arm.
fn arm(d: &mut Document) -> [ObjectId; 3] {
    let a = joint(d, None, "Shoulder");
    let b = joint(d, Some(a), "Elbow");
    let c = joint(d, Some(b), "Wrist");
    [a, b, c]
}

fn turn(d: &mut Document, id: ObjectId, degrees: f64) {
    d.execute(Command::Anim(AnimCommand::SetAttr { id, path: "rotate.z".into(), value: degrees })).unwrap();
}

fn rz(d: &Document, id: ObjectId) -> f64 {
    d.scene.attr(id, "rotate.z").unwrap()
}

fn run(d: &mut Document, c: P) {
    d.execute(Command::Pose(c)).unwrap();
}

fn save(d: &mut Document, name: &str, ids: &[ObjectId]) {
    run(d, P::Save { name: name.into(), ids: ids.to_vec() });
}

fn apply(d: &mut Document, name: &str, blend: f32) {
    run(d, P::Apply { pose: name.into(), ids: None, blend, key: false });
}

#[test]
fn a_saved_pose_brings_every_object_back_in_one_undo_step() {
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[1], 45.0);
    turn(&mut d, j[2], -30.0);
    save(&mut d, "Bent", &j);
    assert_eq!(d.scene.poses.len(), 1);
    assert_eq!(d.scene.poses[0].entries.len(), 3);
    turn(&mut d, j[1], 0.0);
    turn(&mut d, j[2], 0.0);
    let n = d.undo.len();
    apply(&mut d, "Bent", 1.0);
    assert_eq!(d.undo.len(), n + 1, "one undo step for the whole pose");
    assert!((rz(&d, j[1]) - 45.0).abs() < 1e-3 && (rz(&d, j[2]) + 30.0).abs() < 1e-3);
    d.execute(Command::Undo).unwrap();
    assert!(rz(&d, j[1]).abs() < 1e-3 && rz(&d, j[2]).abs() < 1e-3);
}

#[test]
fn saving_under_a_used_name_replaces_and_ids_are_kept_once() {
    let mut d = Document::new();
    let j = arm(&mut d);
    save(&mut d, "A", &[j[0], j[0], j[1]]);
    assert_eq!(d.scene.poses[0].entries.len(), 2, "a repeated id is saved once");
    save(&mut d, "  A ", &[j[2]]);
    assert_eq!(d.scene.poses.len(), 1, "the trimmed name replaces the pose");
    assert_eq!(d.scene.poses[0].entries[0].id, j[2]);
}

#[test]
fn a_blend_goes_part_of_the_way_and_rotations_take_the_short_arc() {
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[1], 80.0);
    save(&mut d, "Up", &j);
    turn(&mut d, j[1], 0.0);
    apply(&mut d, "Up", 0.25);
    assert!((rz(&d, j[1]) - 20.0).abs() < 1e-2, "{}", rz(&d, j[1]));
    // Quaternions on opposite hemispheres: the halfway turn is 180°, not 0°.
    let a = Transform { rotation: Quat::from_rotation_z(170f32.to_radians()), ..Transform::default() };
    let b = Transform { rotation: -Quat::from_rotation_z(-170f32.to_radians()), ..Transform::default() };
    let half = blend(a, b, 0.5);
    let angle = half.rotation.angle_between(Quat::from_rotation_z(180f32.to_radians()));
    assert!(angle < 1e-3, "{angle}");
    assert_eq!(blend(a, b, 1.0), b);
    assert_eq!(blend(a, b, f32::NAN), b, "a broken blend goes all the way");
}

#[test]
fn applying_to_selected_objects_poses_only_those() {
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[1], 10.0);
    turn(&mut d, j[2], 20.0);
    save(&mut d, "P", &j);
    turn(&mut d, j[1], 0.0);
    turn(&mut d, j[2], 0.0);
    run(&mut d, P::Apply { pose: "P".into(), ids: Some(vec![j[2]]), blend: 1.0, key: false });
    assert!(rz(&d, j[1]).abs() < 1e-3);
    assert!((rz(&d, j[2]) - 20.0).abs() < 1e-3);
    assert!(d.execute(Command::Pose(P::Apply { pose: "P".into(), ids: Some(vec![ObjectId(999)]), blend: 1.0, key: false })).is_err());
}

#[test]
fn a_keyed_pose_keys_every_transform_channel_at_the_current_frame() {
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[1], 30.0);
    save(&mut d, "K", &j[1..2]);
    turn(&mut d, j[1], 0.0);
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 12.0 })).unwrap();
    run(&mut d, P::Apply { pose: "K".into(), ids: None, blend: 1.0, key: true });
    for p in modelcraft_scene::anim::TRANSFORM_PATHS {
        let c = d.scene.anim.curve(j[1], p).unwrap_or_else(|| panic!("{p} keyed"));
        assert!(c.key_at(12.0).is_some(), "{p} keyed at frame 12");
    }
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 0.0 })).unwrap();
    assert!((rz(&d, j[1]) - 30.0).abs() < 1e-3, "the key holds the pose on other frames");
}

#[test]
fn a_pose_finds_its_objects_by_name_in_another_scene() {
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[2], 55.0);
    save(&mut d, "Wave", &j);
    let file = crate::pose::export(&d.scene, &[]).unwrap();
    // Another scene: the same rig made after a cube, so the ids differ.
    let mut e = Document::new();
    e.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
    let k = arm(&mut e);
    assert_ne!(k[2], j[2]);
    let lib = PoseLibrary::from_json(&file).unwrap();
    run(&mut e, P::Import { poses: lib.poses, replace: false });
    apply(&mut e, "Wave", 1.0);
    assert!((rz(&e, k[2]) - 55.0).abs() < 1e-3, "matched by name");
    // A second import keeps both, with a numbered name; replace keeps the count.
    let lib = PoseLibrary::from_json(&file).unwrap();
    run(&mut e, P::Import { poses: lib.poses.clone(), replace: false });
    assert_eq!(e.scene.poses.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Wave", "Wave 2"]);
    run(&mut e, P::Import { poses: lib.poses, replace: true });
    assert_eq!(e.scene.poses.len(), 2);
}

#[test]
fn an_ambiguous_or_missing_name_poses_nothing_and_says_so() {
    let mut d = Document::new();
    let j = arm(&mut d);
    save(&mut d, "P", &j);
    let pose = d.scene.poses[0].clone();
    // Another scene: no Elbow, the Shoulder under another id, and two objects called Wrist
    // (names are made unique when objects are added; a file can still repeat one).
    let mut e = Document::new();
    joint(&mut e, None, "Wrist");
    joint(&mut e, None, "Hand");
    let s = joint(&mut e, None, "Shoulder");
    let mut json = serde_json::to_value(&e.scene).unwrap();
    json["objects"][1]["name"] = serde_json::json!("Wrist");
    let scene: Scene = serde_json::from_value(json).unwrap();
    let scene = scene.repaired().unwrap();
    assert_eq!(pose.resolve(&scene, None).iter().map(|(i, _)| *i).collect::<Vec<_>>(), [s], "neither Wrist is guessed");
    // Through the command: the missing joints are reported.
    run(&mut e, P::Import { poses: vec![pose], replace: false });
    let out = e.execute(Command::Pose(P::Apply { pose: "P".into(), ids: None, blend: 1.0, key: false })).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("1 objects")), "the Elbow is missing: {:?}", out.warnings);
}

#[test]
fn rename_remove_and_errors() {
    let mut d = Document::new();
    let j = arm(&mut d);
    save(&mut d, "A", &j);
    save(&mut d, "B", &j);
    assert!(d.execute(Command::Pose(P::Rename { pose: "A".into(), name: "B".into() })).is_err(), "names stay unique");
    assert!(d.execute(Command::Pose(P::Rename { pose: "A".into(), name: "  ".into() })).is_err());
    run(&mut d, P::Rename { pose: "A".into(), name: "C".into() });
    run(&mut d, P::Remove { pose: "B".into() });
    assert_eq!(d.scene.poses.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["C"]);
    assert!(d.execute(Command::Pose(P::Remove { pose: "B".into() })).is_err());
    assert!(d.execute(Command::Pose(P::Save { name: "".into(), ids: j.to_vec() })).is_err());
    assert!(d.execute(Command::Pose(P::Save { name: "X".into(), ids: vec![] })).is_err());
    assert!(d.execute(Command::Pose(P::Save { name: "X".into(), ids: vec![ObjectId(999)] })).is_err());
    assert!(d.execute(Command::Pose(P::Apply { pose: "C".into(), ids: None, blend: 1.5, key: false })).is_err());
    assert!(d.execute(Command::Pose(P::Apply { pose: "C".into(), ids: None, blend: f32::NAN, key: false })).is_err());
    assert!(d.execute(Command::Pose(P::Import { poses: vec![], replace: false })).is_err());
    assert!(crate::pose::export(&Scene::default(), &[]).is_err());
}

#[test]
fn poses_are_saved_with_the_project_and_commands_are_json() {
    let dir = std::env::temp_dir().join(format!("mc-poses-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.modelcraft");
    let mut d = Document::new();
    let j = arm(&mut d);
    turn(&mut d, j[0], 15.0);
    save(&mut d, "Rest", &j);
    d.save_as(&path).unwrap();
    let e = Document::open(&path).unwrap();
    assert_eq!(e.scene.poses, d.scene.poses);
    let _ = std::fs::remove_dir_all(&dir);
    let c: Command = serde_json::from_str(r#"{"cmd":"pose","op":"apply","pose":"Rest"}"#).unwrap();
    assert_eq!(c, Command::Pose(P::Apply { pose: "Rest".into(), ids: None, blend: 1.0, key: false }));
    let s: Scene = serde_json::from_str("{\"objects\":[]}").unwrap();
    assert!(!serde_json::to_string(&s).unwrap().contains("poses"), "a scene without poses saves nothing extra");
}

#[test]
fn hostile_pose_files_are_bounded_and_repaired() {
    assert!(PoseLibrary::from_json(b"not json").is_err());
    assert!(PoseLibrary::from_json(br#"{"format":"other","poses":[]}"#).is_err());
    let entry = serde_json::json!({"id": 1, "name": "x".repeat(5000), "transform": {"translation": [1.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 0.0], "scale": [0.0, 1.0, 1.0]}});
    // One pose over the object bound, and more poses than the library holds (small ones).
    let big = serde_json::json!({"name": "Big", "entries": vec![entry.clone(); MAX_POSE_OBJECTS + 5]});
    let pose = serde_json::json!({"name": "P", "entries": [entry.clone()]});
    let blank = serde_json::json!({"name": "   ", "entries": [entry]});
    let mut poses = vec![pose; MAX_POSES + 5];
    poses.insert(0, big);
    poses.insert(0, blank);
    let file = serde_json::json!({"format": PoseLibrary::FORMAT, "poses": poses});
    let lib = PoseLibrary::from_json(serde_json::to_string(&file).unwrap().as_bytes()).unwrap();
    assert!(!lib.poses.is_empty() && lib.poses.len() <= MAX_POSES);
    assert!(lib.poses.iter().all(|p| !p.name.trim().is_empty() && p.entries.len() <= MAX_POSE_OBJECTS));
    let e = &lib.poses[0].entries[0];
    assert!(e.name.chars().count() <= MAX_POSE_NAME);
    assert_eq!(e.transform.rotation, Quat::IDENTITY, "a zero rotation is repaired");
    assert!(e.transform.scale.x > 0.0);
    // The same repair runs on a project file.
    let mut scene = serde_json::to_value(Scene::default()).unwrap();
    scene["poses"] = file["poses"].clone();
    let s: Scene = serde_json::from_value(scene).unwrap();
    let s = s.repaired().unwrap();
    assert!(!s.poses.is_empty() && s.poses.len() <= MAX_POSES);
}

#[test]
fn naming_many_imported_poses_after_one_taken_name_takes_linear_work() {
    use crate::pose::FreeNames;
    // A full library of "Wave", "Wave 2", … and as many more poses called "Wave" again.
    let existing: Vec<String> = std::iter::once("Wave".to_string()).chain((2..=MAX_POSES).map(|i| format!("Wave {i}"))).collect();
    let mut names = FreeNames::new(existing.iter().map(String::as_str));
    let mut given = std::collections::HashSet::new();
    for _ in 0..MAX_POSES {
        assert!(given.insert(names.take("Wave")), "every name is new");
    }
    // The first call walks past the taken names once; every later one tries one candidate.
    assert!(names.lookups <= 4 * MAX_POSES, "{} lookups for {MAX_POSES} names", names.lookups);
    // Through the command: an import into a library holding the name numbers the copies.
    let mut d = Document::new();
    let j = arm(&mut d);
    save(&mut d, "Wave", &j);
    let pose = d.scene.poses[0].clone();
    run(&mut d, P::Import { poses: vec![pose.clone(); 50], replace: false });
    assert_eq!(d.scene.poses.len(), 51);
    assert_eq!(d.scene.poses.last().map(|p| p.name.as_str()), Some("Wave 51"));
    let unique: std::collections::HashSet<&str> = d.scene.poses.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(unique.len(), 51);
}

#[test]
fn a_large_pose_library_counts_in_the_undo_history() {
    let mut d = Document::new();
    let j = arm(&mut d);
    save(&mut d, "Small", &j);
    let small = d.undo.bytes();
    // One pose of 10,000 objects (the same three, so the resolve is cheap) makes the next
    // undo entries count for its entries.
    let mut big = d.scene.poses[0].clone();
    big.name = "Big".into();
    big.entries = (0..MAX_POSE_OBJECTS).map(|i| big.entries[i % 3].clone()).collect();
    run(&mut d, P::Import { poses: vec![big], replace: false });
    // A cheap command after it: its snapshots hold the whole library, and its size says so.
    let before = d.undo.bytes();
    run(&mut d, P::Rename { pose: "Small".into(), name: "Tiny".into() });
    let rename = d.undo.bytes() - before;
    assert!(rename >= MAX_POSE_OBJECTS * std::mem::size_of::<modelcraft_scene::pose::PoseEntry>(), "a rename counts {rename} bytes");
    assert!(before > small);
    assert!(d.scene.poses_heap_bytes() >= MAX_POSE_OBJECTS * std::mem::size_of::<modelcraft_scene::pose::PoseEntry>());
}
