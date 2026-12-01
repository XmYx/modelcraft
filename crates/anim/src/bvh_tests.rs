//! BVH reading: hierarchy, channels, frames, rotation order, Euler continuity and hostile files.

use glam::{Quat, Vec3};

use super::*;

/// A two-joint chain written for these tests: the root moves and turns, the child bends.
pub const WALK: &str = "HIERARCHY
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
Frame Time: 0.0333333
0 90 0   0 0 0    0 0 0
5 90 0   0 0 90   30 0 0
10 90 0  0 0 180  0 45 10
";

#[test]
fn the_hierarchy_channels_and_frames_are_read() {
    let m = Motion::parse(WALK).unwrap();
    assert_eq!(m.joints.len(), 2);
    assert_eq!(m.joints[0].name, "Hips");
    assert_eq!(m.joints[1].parent, Some(0));
    assert_eq!(m.joints[1].offset, Vec3::new(0.0, 10.0, 0.0));
    assert_eq!(m.joints[1].end, Some(Vec3::new(0.0, 5.0, 0.0)));
    assert_eq!(m.joints[0].channels.len(), 6);
    assert_eq!(m.frames.len(), 3);
    assert!((m.frame_time - 1.0 / 30.0).abs() < 1e-6);
    assert_eq!(m.columns(), vec![0, 6]);
}

#[test]
fn positions_replace_the_offset_and_rotations_compose_in_listed_order() {
    let m = Motion::parse(WALK).unwrap();
    let c = m.columns();
    let (p, r) = m.local(0, 1, &c);
    assert_eq!(p, Vec3::new(5.0, 90.0, 0.0));
    assert!(r.angle_between(Quat::from_rotation_y(90f32.to_radians())) < 1e-5);
    // Z then X then Y, the first listed outermost: R = Rz · Rx · Ry.
    let (p, r) = m.local(1, 2, &c);
    assert_eq!(p, Vec3::new(0.0, 10.0, 0.0), "no position channels: the offset");
    let want = Quat::from_rotation_z(0.0) * Quat::from_rotation_x(45f32.to_radians()) * Quat::from_rotation_y(10f32.to_radians());
    assert!(r.angle_between(want) < 1e-5);
}

#[test]
fn euler_angles_stay_continuous_across_a_half_turn() {
    let a = euler_xyz_near(Quat::from_rotation_z(179f32.to_radians()), None);
    let b = euler_xyz_near(Quat::from_rotation_z(-179f32.to_radians()), Some(a));
    assert!((b[2] - 181.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn hostile_files_are_refused_without_a_panic() {
    for text in [
        "",
        "HIERARCHY",
        "HIERARCHY MOTION Frames: 0 Frame Time: 1",
        "HIERARCHY ROOT a { OFFSET 0 0 } MOTION",
        "HIERARCHY ROOT a { CHANNELS 7 Xrotation Xrotation Xrotation Xrotation Xrotation Xrotation Xrotation } MOTION",
        "HIERARCHY ROOT a { CHANNELS 1 Wrotation } MOTION Frames: 1 Frame Time: 1 0",
        "HIERARCHY JOINT a { } MOTION Frames: 0 Frame Time: 1",
        "HIERARCHY ROOT a { } } MOTION Frames: 0 Frame Time: 1",
        "HIERARCHY ROOT a { CHANNELS 1 Xrotation } MOTION Frames: 2 Frame Time: 0.1 1",
        "HIERARCHY ROOT a { CHANNELS 1 Xrotation } MOTION Frames: 1 Frame Time: 0 1",
        "HIERARCHY ROOT a { CHANNELS 1 Xrotation } MOTION Frames: 1 Frame Time: 0.1 NaN",
        "HIERARCHY ROOT a { CHANNELS 1 Xrotation } MOTION Frames: 99999999999 Frame Time: 0.1 1",
    ] {
        assert!(Motion::parse(text).is_err(), "{text:?}");
    }
    // Too deep and too many joints are refused by count, not by running out of stack.
    let deep = format!("HIERARCHY ROOT r {{ {} MOTION Frames: 0 Frame Time: 1", "JOINT j { ".repeat(MAX_DEPTH + 5));
    assert!(matches!(Motion::parse(&deep), Err(BvhError::TooLarge(_))));
    let wide = format!("HIERARCHY ROOT r {{ {} }} MOTION Frames: 0 Frame Time: 1", "JOINT j { } ".repeat(MAX_JOINTS + 5));
    assert!(matches!(Motion::parse(&wide), Err(BvhError::TooLarge(_))));
}
