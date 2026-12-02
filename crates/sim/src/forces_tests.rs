//! Force objects: what each kind does, falloff, motion between frames, and their effect on
//! particles, cloth and rigid bodies, deterministically.

use glam::{Mat4, Quat, Vec3};

use crate::cloth::{ClothDesc, ClothSettings, ClothSolver};
use crate::forces::*;
use crate::particles::{EmitterGeometry, EmitterKind, ParticleDesc, ParticleSettings, ParticleSolver};
use crate::rigid::{BodyDesc, RigidSettings, RigidWorld, WorldDesc};
use crate::{BakeConfig, Silent, SimTiming, bake, is_live};

fn at(settings: ForceSettings, m: Mat4) -> Force {
    ForceTrack { settings, motion: vec![m], strengths: Vec::new() }.at(0, 0.0)
}

fn still(kind: ForceKind, strength: f32) -> ForceSet {
    ForceSet {
        tracks: vec![ForceTrack { settings: ForceSettings { strength, ..ForceSettings::new(kind) }, motion: vec![Mat4::IDENTITY], strengths: Vec::new() }],
    }
}

#[test]
fn each_kind_pushes_the_way_its_object_points() {
    let p = Vec3::new(2.0, 0.0, 0.0);
    let g = at(ForceSettings::new(ForceKind::Gravity), Mat4::IDENTITY);
    assert!((g.acceleration(p, Vec3::ZERO, 0.0, 1) - Vec3::new(0.0, -9.81, 0.0)).length() < 1e-4);
    // Turned upside down, gravity pulls up.
    let up = at(ForceSettings::new(ForceKind::Gravity), Mat4::from_rotation_z(std::f32::consts::PI));
    assert!(up.acceleration(p, Vec3::ZERO, 0.0, 1).y > 9.0);
    // Wind drags toward its speed along +X: still things speed up, things at the wind's speed do not.
    let w = at(ForceSettings { strength: 4.0, ..ForceSettings::new(ForceKind::Wind) }, Mat4::IDENTITY);
    assert!((w.acceleration(p, Vec3::ZERO, 0.0, 1) - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-4);
    assert!(w.acceleration(p, Vec3::new(4.0, 0.0, 0.0), 0.0, 1).length() < 1e-4);
    // A vortex about +Y moves a point on +X toward -Z (counter-clockwise seen from above).
    let v = at(ForceSettings::new(ForceKind::Vortex), Mat4::IDENTITY);
    let a = v.acceleration(p, Vec3::ZERO, 0.0, 1);
    assert!(a.z < -3.9 && a.x.abs() < 1e-4 && a.y.abs() < 1e-4, "{a}");
    // An attractor pulls toward its centre, a negative one pushes away.
    let c = Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0));
    let pull = at(ForceSettings::new(ForceKind::Attract), c).acceleration(Vec3::ZERO, Vec3::ZERO, 0.0, 1);
    assert!(pull.y > 4.9);
    let push = at(ForceSettings { strength: -5.0, ..ForceSettings::new(ForceKind::Attract) }, c).acceleration(Vec3::ZERO, Vec3::ZERO, 0.0, 1);
    assert!(push.y < -4.9);
    // Drag opposes motion.
    let d = at(ForceSettings::new(ForceKind::Drag), Mat4::IDENTITY).acceleration(p, Vec3::new(2.0, 0.0, 0.0), 0.0, 1);
    assert!(d.x < 0.0);
    // Turbulence is seeded and bounded by its strength (per component).
    let t = at(ForceSettings::new(ForceKind::Turbulence), Mat4::IDENTITY);
    let (a1, a2) = (t.acceleration(p, Vec3::ZERO, 0.3, 7), t.acceleration(p, Vec3::ZERO, 0.3, 7));
    assert_eq!(a1, a2);
    assert!(a1.abs().max_element() <= 3.0 + 1e-4);
    assert_ne!(a1, t.acceleration(p, Vec3::ZERO, 0.3, 8));
}

#[test]
fn a_radius_fades_a_force_smoothly_to_nothing() {
    let f = at(ForceSettings { radius: 2.0, ..ForceSettings::new(ForceKind::Gravity) }, Mat4::IDENTITY);
    assert!((f.falloff(Vec3::ZERO) - 1.0).abs() < 1e-6);
    assert!((f.falloff(Vec3::X) - 0.5).abs() < 1e-6);
    assert_eq!(f.falloff(Vec3::X * 2.0), 0.0);
    assert_eq!(f.acceleration(Vec3::X * 3.0, Vec3::ZERO, 0.0, 1), Vec3::ZERO);
    let mut last = 2.0;
    for k in 0..=20 {
        let v = f.falloff(Vec3::X * (k as f32 * 0.1));
        assert!(v <= last + 1e-6, "the falloff never grows outward");
        last = v;
    }
}

#[test]
fn a_moving_force_is_linear_between_frames() {
    let track = ForceTrack {
        settings: ForceSettings::new(ForceKind::Attract),
        motion: vec![Mat4::from_translation(Vec3::ZERO), Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0))],
        strengths: Vec::new(),
    };
    assert!((track.at(0, 0.25).centre - Vec3::new(2.5, 0.0, 0.0)).length() < 1e-5);
    assert!((track.at(5, 0.5).centre - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-5, "past the end it holds the last frame");
    let turned = ForceTrack { settings: ForceSettings::new(ForceKind::Wind), motion: vec![Mat4::from_quat(Quat::from_rotation_y(1.0))], strengths: Vec::new() };
    assert!((turned.at(0, 0.0).x.length() - 1.0).abs() < 1e-5);
}

#[test]
fn hostile_settings_and_matrices_stay_finite() {
    let mut s = ForceSettings { strength: f32::NAN, radius: -3.0, turbulence: 9.0, scale: 0.0, speed: f32::INFINITY, ..ForceSettings::new(ForceKind::Wind) };
    s.sanitize();
    assert!(s.strength.is_finite() && s.radius == 0.0 && s.turbulence == 1.0 && s.scale >= 0.01 && s.speed.is_finite());
    let broken =
        ForceTrack { settings: ForceSettings::new(ForceKind::Vortex), motion: vec![Mat4::from_cols_array(&[f32::NAN; 16])], strengths: Vec::new() }.at(0, 0.0);
    assert!(broken.acceleration(Vec3::ONE, Vec3::ONE, 1.0, 1).is_finite());
    let none = ForceTrack { settings: ForceSettings::new(ForceKind::Gravity), motion: Vec::new(), strengths: Vec::new() }.at(3, 0.5);
    assert!(none.acceleration(Vec3::ZERO, Vec3::ZERO, 0.0, 1).is_finite());
    let huge = at(ForceSettings { strength: MAX_STRENGTH, ..ForceSettings::new(ForceKind::Drag) }, Mat4::IDENTITY);
    assert!(huge.acceleration(Vec3::ZERO, Vec3::splat(1e30), 0.0, 1).is_finite());
}

fn burst() -> ParticleDesc {
    let settings = ParticleSettings {
        emitter: EmitterKind::Point,
        rate: 0.0,
        burst: 20,
        gravity: [0.0; 3],
        drag: 0.0,
        speed: 0.0,
        spread: 0.0,
        collide: false,
        lifetime: 100.0,
        lifetime_variation: 0.0,
        speed_variation: 0.0,
        ..Default::default()
    };
    ParticleDesc {
        settings,
        emitter: EmitterGeometry { origin: Vec3::ZERO, positions: vec![], triangles: vec![], motion: Vec::new() },
        start_frame: 1.0,
        fps: 24.0,
    }
}

fn cfg(frames: u32) -> BakeConfig {
    BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: f64::from(frames), fps: 24.0, substeps: 4 }, seed: 3, ..BakeConfig::default() }
}

#[test]
fn a_wind_force_carries_particles_and_the_bake_repeats() {
    let mut calm = ParticleSolver::new(burst(), None).unwrap();
    let still_air = bake(&mut calm, &cfg(24), &mut Silent).unwrap();
    assert!(still_air.frame(23).unwrap().iter().filter(|p| is_live(**p)).all(|p| p.length() < 1e-4), "nothing moves without a force");
    let run = || {
        let mut s = ParticleSolver::new(burst(), None).unwrap();
        s.set_forces(still(ForceKind::Wind, 3.0));
        bake(&mut s, &cfg(24), &mut Silent).unwrap()
    };
    let (a, b) = (run(), run());
    assert_eq!(a.checksum(), b.checksum(), "the same seed gives the same cache");
    let last = a.frame(23).unwrap();
    assert_eq!(last.iter().filter(|p| is_live(**p)).count(), 20);
    assert!(last.iter().filter(|p| is_live(**p)).all(|p| p.x > 1.0 && p.y.abs() < 1e-3), "the wind blew them along +X");
}

#[test]
fn force_objects_are_capped() {
    let mut s = ParticleSolver::new(burst(), None).unwrap();
    let many = ForceSet { tracks: (0..MAX_FORCES * 3).map(|_| still(ForceKind::Drag, 0.1).tracks[0].clone()).collect() };
    s.set_forces(many);
    let c = bake(&mut s, &cfg(4), &mut Silent).unwrap();
    assert_eq!(c.frames(), 4);
}

fn sheet() -> ClothDesc {
    let n = 5;
    let points: Vec<Vec3> = (0..n * n).map(|i| Vec3::new((i % n) as f32 * 0.1, 2.0, (i / n) as f32 * 0.1)).collect();
    let polygons: Vec<Vec<u32>> = (0..n - 1)
        .flat_map(|y| (0..n - 1).map(move |x| vec![(y * n + x) as u32, (y * n + x + 1) as u32, ((y + 1) * n + x + 1) as u32, ((y + 1) * n + x) as u32]))
        .collect();
    let settings = ClothSettings { gravity: [0.0; 3], collide: false, ..ClothSettings::default() };
    ClothDesc { points, polygons, settings, pin_motion: Vec::new(), start_frame: 1.0 }
}

#[test]
fn a_gravity_force_pulls_cloth_and_an_attractor_lifts_a_rigid_body() {
    // A small sheet with no gravity of its own falls under a gravity force object.
    let mut cloth = ClothSolver::new(sheet(), None).unwrap();
    let c = bake(&mut cloth, &cfg(12), &mut Silent).unwrap();
    assert!((c.frame(11).unwrap()[0].y - 2.0).abs() < 1e-3, "without a force the sheet floats");
    let mut cloth = ClothSolver::new(sheet(), None).unwrap();
    cloth.set_forces(still(ForceKind::Gravity, 9.81));
    let c = bake(&mut cloth, &cfg(12), &mut Silent).unwrap();
    assert!(c.frame(11).unwrap()[0].y < 1.5, "a gravity force pulled it down");
    // A box in a world without gravity: an attractor overhead lifts it.
    let cube: Vec<Vec3> = (0..8).map(|k| Vec3::new((k & 1) as f32, ((k >> 1) & 1) as f32, ((k >> 2) & 1) as f32) * 0.5).collect();
    let body =
        BodyDesc { id: 1, points: cube, triangles: Vec::new(), settings: RigidSettings { gravity: [0.0; 3], ..RigidSettings::default() }, motion: Vec::new() };
    let world = || RigidWorld::new(WorldDesc { gravity: Vec3::ZERO, ground: None, bodies: vec![body.clone()] }).unwrap();
    let mut w = world();
    let calm = bake(&mut w, &cfg(12), &mut Silent).unwrap();
    assert!((calm.frame(11).unwrap()[0].y - calm.frame(0).unwrap()[0].y).abs() < 1e-3);
    let mut w = world();
    let up = ForceTrack {
        settings: ForceSettings::new(ForceKind::Attract),
        motion: vec![Mat4::from_translation(Vec3::new(0.25, 50.0, 0.25))],
        strengths: Vec::new(),
    };
    w.set_forces(ForceSet { tracks: vec![up] });
    let lifted = bake(&mut w, &cfg(12), &mut Silent).unwrap();
    assert!(lifted.frame(11).unwrap()[0].y > lifted.frame(0).unwrap()[0].y + 0.5, "the attractor lifted the box");
}

#[test]
fn a_keyed_strength_is_blended_between_frames_and_kept_in_range() {
    let mut track = ForceTrack { settings: ForceSettings::new(ForceKind::Wind), motion: vec![Mat4::IDENTITY], strengths: vec![0.0, 10.0, 10.0] };
    assert_eq!(track.at(0, 0.0).settings.strength, 0.0);
    assert!((track.at(0, 0.5).settings.strength - 5.0).abs() < 1e-6);
    assert_eq!(track.at(7, 0.3).settings.strength, 10.0, "the last value holds after the end");
    track.strengths = vec![f32::NAN, 1e30];
    assert_eq!(track.at(0, 0.0).settings.strength, 0.0, "not a number: no force");
    assert_eq!(track.at(1, 0.0).settings.strength, MAX_STRENGTH);
    track.strengths.clear();
    assert_eq!(track.at(0, 0.0).settings.strength, ForceSettings::new(ForceKind::Wind).strength, "unkeyed: the setting");
}
