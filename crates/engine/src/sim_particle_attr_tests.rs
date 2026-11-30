//! Per-particle attributes: age, life and speed baked beside the positions, colour and size over
//! life on the instances, saved with the project.

use modelcraft_scene::{ObjectId, ObjectKind};
use modelcraft_sim::particles::{ColorBy, EmitterKind, ParticleSettings};
use modelcraft_sim::{SimKind, is_live};

use crate::sim::SimCommand as S;
use crate::{Command, Document};

fn fountain(d: &mut Document, f: impl FnOnce(&mut ParticleSettings)) -> ObjectId {
    let emitter = d.execute(Command::AddGroup { name: Some("Emitter".into()) }).unwrap().created[0];
    let sim = d.execute(Command::Sim(S::Add { mesh: emitter, kind: "particles".into() })).unwrap().created[0];
    let mut p = ParticleSettings {
        emitter: EmitterKind::Point,
        rate: 48.0,
        burst: 0,
        lifetime: 1.0,
        lifetime_variation: 0.0,
        speed: 2.0,
        speed_variation: 0.0,
        collide: false,
        capacity: 200,
        ..ParticleSettings::default()
    };
    f(&mut p);
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Particles(p) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(36.0),
        fps: Some(24.0),
        substeps: Some(2),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    sim
}

fn attributes(d: &Document, sim: ObjectId) -> std::sync::Arc<modelcraft_sim::FrameCache> {
    let ObjectKind::Sim { sim } = &d.scene.get(sim).unwrap().kind else { panic!() };
    sim.attributes.clone().expect("attributes were baked")
}

#[test]
fn age_life_and_speed_are_baked_beside_the_positions() {
    let mut d = Document::new();
    let sim = fountain(&mut d, |_| {});
    d.bake_sim(sim).unwrap();
    let a = attributes(&d, sim);
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let c = s.cache.clone().unwrap();
    assert_eq!((a.frames(), a.points()), (c.frames(), c.points()));
    // A slot is live in the attributes exactly when it is live in the positions.
    for f in [5, 20, 35] {
        let (pts, at) = (c.frame(f).unwrap(), a.frame(f).unwrap());
        for (p, v) in pts.iter().zip(at) {
            assert_eq!(is_live(*p), is_live(*v));
            if is_live(*v) {
                assert!(v.x >= 0.0 && v.x <= v.y + 1e-4, "age {} within life {}", v.x, v.y);
                assert!((v.y - 1.0).abs() < 1e-4, "every particle lives a second");
                assert!(v.z > 1.0, "they move at about their speed: {}", v.z);
            }
        }
    }
    // Ages grow frame to frame for a slot that stays alive.
    let i = a.frame(10).unwrap().iter().position(|v| is_live(*v)).unwrap();
    assert!(a.frame(11).unwrap()[i].x > a.frame(10).unwrap()[i].x);
}

#[test]
fn colour_and_size_follow_age_on_the_instances_and_survive_a_save() {
    let mut d = Document::new();
    let sim = fountain(&mut d, |p| {
        p.color_by = ColorBy::Age;
        p.color_start = [1.0, 0.0, 0.0, 1.0];
        p.color_end = [0.0, 0.0, 1.0, 1.0];
        p.size_end = 0.0;
    });
    d.bake_sim(sim).unwrap();
    d.set_frame(30.0);
    let inst = d.eval.evaluate(&d.scene, sim).instances.unwrap();
    let a = attributes(&d, sim);
    let mut at = Vec::new();
    a.sample(30.0, &mut at);
    for c in &inst.clones.instances {
        let v = at[c.index as usize];
        let t = v.x / v.y;
        assert!((c.color[0] - (1.0 - t)).abs() < 1e-3 && (c.color[2] - t).abs() < 1e-3, "colour {:?} at life {t}", c.color);
    }
    // Young particles are bigger than old ones (they shrink to nothing at death).
    let scale = |k: usize| inst.clones.instances[k].matrix.to_scale_rotation_translation().0.x;
    let age = |k: usize| at[inst.clones.instances[k].index as usize].x;
    let n = inst.clones.instances.len();
    let young = (0..n).min_by(|a, b| age(*a).total_cmp(&age(*b))).unwrap();
    let old = (0..n).max_by(|a, b| age(*a).total_cmp(&age(*b))).unwrap();
    assert!(scale(young) > scale(old));
    // Saved and opened again, the attributes come back with the cache.
    let bytes = modelcraft_formats::project::to_bytes(&d.scene).unwrap();
    let back = modelcraft_formats::project::from_bytes(&bytes).unwrap();
    let ObjectKind::Sim { sim: s } = &back.get(sim).unwrap().kind else { panic!() };
    assert_eq!(s.attributes.as_ref().unwrap().checksum(), a.checksum());
    // Clearing the cache drops them too.
    d.execute(Command::Sim(S::ClearCache { id: sim })).unwrap();
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    assert!(s.attributes.is_none());
}

#[test]
fn the_look_of_a_particle_is_clamped_and_settings_are_repaired() {
    let p = ParticleSettings { color_by: ColorBy::Speed, color_start: [0.0; 4], color_end: [1.0; 4], speed_full: 2.0, ..ParticleSettings::default() };
    assert_eq!(p.look(glam::Vec3::new(0.0, 1.0, 1.0)).0, [0.5; 4]);
    assert_eq!(p.look(glam::Vec3::new(0.0, 1.0, 100.0)).0, [1.0; 4]);
    assert_eq!(p.look(glam::Vec3::new(f32::NAN, 1.0, f32::NAN)).0, [1.0; 4]);
    let mut bad = ParticleSettings { size_end: f32::NAN, speed_full: -1.0, color_end: [f32::INFINITY; 4], ..ParticleSettings::default() };
    bad.sanitize();
    assert!(bad.size_end == 1.0 && bad.speed_full > 0.0 && bad.color_end.iter().all(|c| c.is_finite()));
    // Default settings stay out of the project JSON, so old caches stay fresh.
    let json = serde_json::to_string(&ParticleSettings::default()).unwrap();
    assert!(!json.contains("color_by") && !json.contains("size_end"));
}
