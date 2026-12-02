//! Force objects through commands: added to the scene, acting on a particle bake from where they
//! are, marking caches stale when they change, and pushing hair.

use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::forces::{ForceKind, ForceSettings};
use modelcraft_sim::particles::{EmitterKind, ParticleSettings};
use modelcraft_sim::{SimKind, is_live};

use crate::sim::SimCommand as S;
use crate::{Command, Document};

/// A point emitter at the origin that releases 30 still particles at the start, with no gravity.
fn puff(d: &mut Document) -> ObjectId {
    let emitter = d.execute(Command::AddGroup { name: Some("Emitter".into()) }).unwrap().created[0];
    let sim = d.execute(Command::Sim(S::Add { mesh: emitter, kind: "particles".into() })).unwrap().created[0];
    let p = ParticleSettings {
        emitter: EmitterKind::Point,
        rate: 0.0,
        burst: 30,
        speed: 0.0,
        spread: 0.0,
        gravity: [0.0; 3],
        drag: 0.0,
        lifetime: 100.0,
        lifetime_variation: 0.0,
        speed_variation: 0.0,
        collide: false,
        capacity: 30,
        ..ParticleSettings::default()
    };
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Particles(p) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(24.0),
        fps: Some(24.0),
        substeps: Some(2),
        seed: Some(4),
        max_cache_mib: None,
    }))
    .unwrap();
    sim
}

fn last_frame(d: &Document, sim: ObjectId) -> Vec<Vec3> {
    let ObjectKind::Sim { sim } = &d.scene.get(sim).unwrap().kind else { panic!("not a simulation") };
    let c = sim.cache.as_ref().expect("baked");
    c.frame(c.frames() - 1).unwrap().iter().copied().filter(|p| is_live(*p)).collect()
}

fn set_force(d: &mut Document, id: ObjectId, f: impl FnOnce(&mut ForceSettings)) {
    let ObjectKind::Sim { sim } = &d.scene.get(id).unwrap().kind else { panic!() };
    let SimKind::Force(mut s) = sim.kind.clone() else { panic!("not a force") };
    f(&mut s);
    d.execute(Command::Sim(S::SetKind { id, kind: SimKind::Force(s) })).unwrap();
}

#[test]
fn a_force_object_moves_particles_from_where_it_is_and_one_undo_step_adds_it() {
    let mut d = Document::new();
    let sim = puff(&mut d);
    d.bake_sim(sim).unwrap();
    assert_eq!(last_frame(&d, sim).len(), 30);
    assert!(last_frame(&d, sim).iter().all(|p| p.length() < 1e-4), "no force, no motion");
    let undo = d.undo.len();
    let wind = d.execute(Command::Sim(S::AddForce { force: ForceKind::Wind, parent: None, name: None })).unwrap().created[0];
    assert_eq!(d.undo.len(), undo + 1);
    assert_eq!(d.scene.get(wind).unwrap().name, "Wind");
    assert!(d.sim_stale(sim), "a new force makes the cache out of date");
    d.bake_sim(sim).unwrap();
    assert!(!d.sim_stale(sim));
    assert!(last_frame(&d, sim).iter().all(|p| p.x > 1.0), "the wind blows along its +X");
    // Turn the wind to blow along -Z: the force follows the object's transform.
    let turned = Transform { rotation: glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), ..Transform::default() };
    d.execute(Command::SetTransform { id: wind, transform: turned }).unwrap();
    assert!(d.sim_stale(sim), "moving a force makes the cache out of date");
    d.bake_sim(sim).unwrap();
    assert!(last_frame(&d, sim).iter().all(|p| p.z < -1.0 && p.x.abs() < 0.05));
    // A force that does not act on particles leaves them alone.
    set_force(&mut d, wind, |f| f.affects.particles = false);
    d.bake_sim(sim).unwrap();
    assert!(last_frame(&d, sim).iter().all(|p| p.length() < 1e-4));
    // Hidden forces do nothing either.
    set_force(&mut d, wind, |f| f.affects.particles = true);
    d.execute(Command::SetVisible { id: wind, visible: false }).unwrap();
    d.bake_sim(sim).unwrap();
    assert!(last_frame(&d, sim).iter().all(|p| p.length() < 1e-4));
}

#[test]
fn an_attractor_with_a_radius_pulls_only_what_is_near() {
    let mut d = Document::new();
    let sim = puff(&mut d);
    let far = d.execute(Command::Sim(S::AddForce { force: ForceKind::Attract, parent: None, name: Some("Far".into()) })).unwrap().created[0];
    d.execute(Command::SetTransform { id: far, transform: Transform { translation: Vec3::new(0.0, 10.0, 0.0), ..Transform::default() } }).unwrap();
    set_force(&mut d, far, |f| f.radius = 5.0);
    d.bake_sim(sim).unwrap();
    assert!(last_frame(&d, sim).iter().all(|p| p.length() < 1e-4), "out of reach");
    set_force(&mut d, far, |f| f.radius = 0.0);
    d.bake_sim(sim).unwrap();
    assert!(last_frame(&d, sim).iter().all(|p| p.y > 0.5), "reaches everywhere without a radius");
}

#[test]
fn forces_have_no_cache_or_bake_and_commands_are_json() {
    let mut d = Document::new();
    let g = d.execute(Command::Sim(S::AddForce { force: ForceKind::Gravity, parent: None, name: None })).unwrap().created[0];
    assert!(d.bake_sim(g).is_err());
    assert!(d.execute(Command::Sim(S::ClearCache { id: g })).is_err());
    let cmd: Command = serde_json::from_str(r#"{"cmd":"sim","op":"add_force","force":"vortex"}"#).unwrap();
    let v = d.execute(cmd).unwrap().created[0];
    assert_eq!(d.scene.get(v).unwrap().name, "Vortex");
    let hostile = ForceSettings { strength: f32::NAN, radius: -1.0, ..ForceSettings::new(ForceKind::Vortex) };
    d.execute(Command::Sim(S::SetKind { id: v, kind: SimKind::Force(hostile) })).unwrap();
    let ObjectKind::Sim { sim } = &d.scene.get(v).unwrap().kind else { panic!() };
    let SimKind::Force(f) = &sim.kind else { panic!() };
    assert!(f.strength.is_finite() && f.radius == 0.0, "hostile numbers are repaired");
    // A force under a mesh does not count as that mesh's simulation.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::Sim(S::AddForce { force: ForceKind::Drag, parent: Some(cube), name: None })).unwrap();
    d.execute(Command::Sim(S::Add { mesh: cube, kind: "rigid_active".into() })).unwrap();
    assert!(d.execute(Command::Sim(S::AddForce { force: ForceKind::Drag, parent: Some(ObjectId(9999)), name: None })).is_err());
    assert!(crate::sim::COMMANDS.iter().any(|(n, _)| *n == "add_force"));
}

#[test]
fn a_wind_force_blows_baked_hair() {
    use crate::hair::HairCommand as H;
    let mut d = Document::new();
    let head = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let hair = d.execute(Command::Hair(H::Add { mesh: head, grow: None, interp: None, name: None })).unwrap().created[0];
    let timing = modelcraft_sim::SimTiming { start_frame: 1.0, end_frame: 12.0, fps: 24.0, substeps: 2 };
    let calm = modelcraft_hair::DynamicsSettings { gravity: Vec3::ZERO, collide: false, ..Default::default() };
    d.execute(Command::Hair(H::SetDynamics { id: hair, dynamics: Some(calm), timing: Some(timing), seed: None })).unwrap();
    let mean_x = |d: &Document| {
        let ObjectKind::Hair { hair } = &d.scene.get(hair).unwrap().kind else { panic!() };
        let c = hair.baked.as_ref().unwrap();
        let last = c.frame(c.frames() - 1).unwrap();
        last.iter().map(|p| p.x).sum::<f32>() / last.len() as f32
    };
    d.execute(Command::Hair(H::Bake { id: hair })).unwrap();
    let still = mean_x(&d);
    let wind = d.execute(Command::Sim(S::AddForce { force: ForceKind::Wind, parent: None, name: None })).unwrap().created[0];
    set_force(&mut d, wind, |f| f.strength = 20.0);
    d.execute(Command::Hair(H::Bake { id: hair })).unwrap();
    assert!(mean_x(&d) > still + 0.01, "the hair leans with the wind: {} vs {still}", mean_x(&d));
}

#[test]
fn bake_all_bakes_every_simulation_and_passes_over_forces() {
    let mut d = Document::new();
    assert!(d.execute(serde_json::from_str::<Command>(r#"{"cmd":"sim","op":"bake_all"}"#).unwrap()).is_err(), "nothing to bake");
    let sim = puff(&mut d);
    let wind = d.execute(Command::Sim(S::AddForce { force: ForceKind::Wind, parent: None, name: None })).unwrap().created[0];
    let cache = |d: &Document, id: ObjectId| match &d.scene.get(id).unwrap().kind {
        ObjectKind::Sim { sim } => sim.cache.is_some(),
        _ => false,
    };
    assert!(!cache(&d, sim));
    let undo = d.undo.len();
    // The force object, earlier in a script's loop, used to stop it; bake_all passes over it.
    d.execute(serde_json::from_str::<Command>(r#"{"cmd":"sim","op":"bake_all"}"#).unwrap()).unwrap();
    assert!(cache(&d, sim), "the particles are baked");
    assert!(!cache(&d, wind), "a force has nothing to bake");
    assert_eq!(d.undo.len(), undo + 1, "one undo step for the lot");
}

#[test]
fn a_force_strength_is_keyed_one_undo_step_per_key_and_the_bake_follows_it() {
    use crate::anim::AnimCommand as A;
    use crate::sim_bake::{Takes, force_set, forces_key};
    use modelcraft_scene::attr::FORCE_STRENGTH;
    let mut d = Document::new();
    let wind = d.execute(Command::Sim(S::AddForce { force: ForceKind::Wind, parent: None, name: None })).unwrap().created[0];
    assert!(modelcraft_scene::attr::list(d.scene.get(wind).unwrap()).iter().any(|(p, _)| p == FORCE_STRENGTH), "listed as keyable");
    let timing = modelcraft_sim::SimTiming { start_frame: 1.0, end_frame: 11.0, ..modelcraft_sim::SimTiming::default() };
    let unkeyed = forces_key(&d.scene, Takes::Particles, timing);
    assert!(force_set(&d.scene, Takes::Particles, timing).tracks[0].strengths.is_empty());
    // A gust: 0 at frame 1, 10 at frame 11, each key one undo step (as from the CLI's JSON).
    let undo = d.undo.len();
    for (frame, value) in [(1.0, 0.0), (11.0, 10.0)] {
        let j = format!(r#"{{"cmd":"anim","op":"set_key","id":{},"path":"force.strength","frame":{frame},"value":{value}}}"#, wind.0);
        d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    }
    assert_eq!(d.undo.len(), undo + 2);
    let set = force_set(&d.scene, Takes::Particles, timing);
    let s = &set.tracks[0].strengths;
    assert_eq!(s.len(), timing.frame_count());
    assert!(s[0].abs() < 1e-6 && (s[s.len() - 1] - 10.0).abs() < 1e-4 && s.windows(2).all(|w| w[1] >= w[0] - 1e-6), "{s:?}");
    // A changed key makes a bake stale.
    let keyed = forces_key(&d.scene, Takes::Particles, timing);
    assert_ne!(keyed, unkeyed);
    d.execute(Command::Anim(A::SetKey { id: wind, path: FORCE_STRENGTH.into(), frame: Some(11.0), value: Some(4.0) })).unwrap();
    assert_ne!(forces_key(&d.scene, Takes::Particles, timing), keyed);
    // Only the strength is keyable, and a keyed value stays in range.
    assert!(d.execute(Command::Anim(A::SetKey { id: wind, path: "force.radius".into(), frame: Some(1.0), value: Some(2.0) })).is_err());
    assert!(d.scene.set_attr(wind, FORCE_STRENGTH, 1e30).is_ok());
    assert_eq!(modelcraft_scene::attr::get(d.scene.get(wind).unwrap(), FORCE_STRENGTH), Some(f64::from(modelcraft_sim::forces::MAX_STRENGTH)));
}
