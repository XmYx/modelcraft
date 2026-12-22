use super::*;
use craft_render_core::shapes::quad;
use craft_render_core::{Camera, Material, RenderSettings, SceneBuilder, mean_rgb, render_image};
use modelcraft_sim::smoke::{Grid as SimGrid, SmokeSettings};
use modelcraft_sim::{FrameCache, SimObject};

/// A fire of `size` cells whose cells are `cell(i, j, k)`, with `motion` everywhere when given.
fn fire(size: [usize; 3], side: f32, settings: SmokeSettings, motion: Option<Vec3>, cell: impl Fn(usize, usize, usize) -> Vec3) -> Scene {
    let grid = SimGrid { origin: Vec3::ZERO, cell: side, size };
    let mut cells = Vec::new();
    for k in 0..size[2] {
        for j in 0..size[1] {
            for i in 0..size[0] {
                cells.push(cell(i, j, k));
            }
        }
    }
    let cache = |values: &[Vec3]| {
        let mut c = FrameCache::new(24.0, 1.0, 1.0, grid.cells());
        c.push(values, usize::MAX).unwrap();
        Arc::new(c)
    };
    let mut sim = SimObject::new(SimKind::Smoke(settings));
    sim.cache = Some(cache(&cells));
    sim.attributes = motion.map(|v| cache(&vec![v; grid.cells()]));
    sim.grid = Some(grid);
    let mut s = Scene::new();
    s.add("Fire", ObjectKind::Sim { sim: Arc::new(sim) }, None).unwrap();
    s.set_frame(1.0);
    s
}

fn flame_of(gas: &Gas) -> Vec<f32> {
    let Field::Grid(g) = &gas.medium.flame else { panic!("a fire's flame is a grid") };
    let [nx, ny, nz] = g.dims().map(i64::from);
    (0..nz).flat_map(|k| (0..ny).flat_map(move |j| (0..nx).map(move |i| (i, j, k)))).map(|(i, j, k)| g.voxel(i, j, k)).collect()
}

#[test]
fn an_open_shutter_draws_moving_flame_into_a_streak() {
    // One burning cell moving along x.
    let one = |i: usize, j: usize, k: usize| if (i, j, k) == (8, 4, 4) { Vec3::new(1.0, 0.8, 1.0) } else { Vec3::ZERO };
    let scene = |motion| fire([16, 8, 8], 0.5, SmokeSettings::fire(), motion, one);
    let fast = Some(Vec3::new(72.0, 0.0, 0.0));
    let still = flame_of(&smoke_media(&scene(None), Some((0.5, 1.5)))[0]);
    let closed = flame_of(&smoke_media(&scene(fast), None)[0]);
    assert_eq!(still, closed, "no velocity or no shutter: the flame as it was baked");
    let blurred = &smoke_media(&scene(fast), Some((0.5, 1.5)))[0];
    let streak = flame_of(blurred);
    // 72 units a second over a frame is 3 units: 6 cells, along x only.
    let lit: Vec<usize> = (0..16).filter(|i| streak[i + 16 * (4 + 8 * 4)] > 0.01).collect();
    assert!((6..=8).contains(&lit.len()) && lit.contains(&8), "lit cells {lit:?}");
    let off_line: f32 = streak.iter().enumerate().filter(|(c, _)| c / 16 != 4 + 8 * 4).map(|(_, v)| *v).sum();
    assert_eq!(off_line, 0.0, "nothing spreads across the motion");
    // The light it gives off is the same, spread thinner, and at the same temperature.
    let (before, after): (f32, f32) = (still.iter().sum(), streak.iter().sum());
    assert!((after - before).abs() < 0.1 * before, "{before} of flame became {after}");
    let Some(Field::Grid(t)) = &blurred.medium.temperature else { panic!() };
    assert!((t.voxel(7, 4, 4) - (COLD_K + HOT_RISE_K * 0.8)).abs() < 5.0, "{} K", t.voxel(7, 4, 4));
}

#[test]
fn a_flames_lights_give_off_what_it_does() {
    let settings = SmokeSettings { glow: 3.0, ..SmokeSettings::fire() };
    let half = |_: usize, j: usize, _: usize| Vec3::new(0.0, 1.0, if j < 10 { 0.5 } else { 0.0 });
    let s = fire([20, 20, 20], 0.1, settings.clone(), None, half);
    let gas = &smoke_media(&s, None)[0];
    assert!(gas.medium.sampled && (2..=MAX_FIRE_LIGHTS).contains(&gas.lights.len()));
    let mut total = Vec3::ZERO;
    for l in &gas.lights {
        let Light::Point { position, intensity } = l else { panic!("a flame's lights are points") };
        assert!(position.y < 1.0 && position.min_element() > 0.0, "inside the burning half: {position}");
        total += *intensity;
    }
    // Full heat at half a unit of flame over four cubic units, times the glow.
    let expected = Vec3::from(blackbody_relative(REFERENCE_K, REFERENCE_K)) * (0.5 * 4.0 * 3.0);
    assert!((total - expected).length() < 1e-2 * expected.length(), "{total} against {expected}");
    let off = fire([20, 20, 20], 0.1, SmokeSettings { lights: false, ..settings }, None, half);
    let gas = &smoke_media(&off, None)[0];
    assert!(gas.lights.is_empty() && !gas.medium.sampled);
    // A big, noisy flame stays within the cap.
    let big = fire([160, 96, 96], 0.05, SmokeSettings::fire(), None, |i, j, k| Vec3::new(0.0, 0.9, ((i * 7 + j * 5 + k * 3) % 4) as f32 * 0.3));
    let n = smoke_media(&big, None)[0].lights.len();
    assert!(n > 200 && n <= MAX_FIRE_LIGHTS, "{n} lights");
}

/// The light a floor gets from a flame above it, seen without the flame in the picture.
fn floor_light(lights: bool) -> [f64; 3] {
    let settings = SmokeSettings { glow: 4.0, lights, ..SmokeSettings::fire() };
    let s = fire([12, 12, 12], 0.1, settings, None, |_, _, _| Vec3::new(0.05, 0.9, 1.0));
    let gas = smoke_media(&s, None).remove(0);
    let mut b = SceneBuilder::new();
    let white = b.add_material(Material::diffuse(Vec3::splat(0.7))).unwrap();
    // The flame spans 0..1.2; the floor is a unit below it.
    b.add_mesh(&quad(Vec3::new(-4.0, -1.0, 4.0), Vec3::X * 8.0, Vec3::NEG_Z * 8.0), Mat4::IDENTITY, white).unwrap();
    b.add_medium(&gas.medium).unwrap();
    for l in gas.lights {
        b.add_light(l).unwrap();
    }
    b.set_camera(Camera { eye: Vec3::new(0.6, -0.4, 3.0), target: Vec3::new(0.6, -1.0, 1.4), fov_y: 20f32.to_radians(), ..Camera::default() });
    mean_rgb(&render_image(Arc::new(b.build()), RenderSettings { width: 24, height: 24, seed: 9, ..RenderSettings::default() }, 1024).unwrap().mean())
}

#[test]
fn a_sampled_flame_lights_a_floor_as_much_as_one_met_by_chance() {
    let (sampled, chance) = (floor_light(true), floor_light(false));
    eprintln!("floor lit by a flame: sampled {sampled:?}, met by chance {chance:?}");
    for k in 0..2 {
        assert!(chance[k] > 1e-3 && (sampled[k] - chance[k]).abs() < 0.05 * chance[k], "channel {k}: {sampled:?} against {chance:?}");
    }
}

#[test]
fn white_smoke_keeps_its_old_look_and_coloured_smoke_swallows_the_rest() {
    let white = SmokeSettings { render_density: 20.0, ..SmokeSettings::default() };
    assert_eq!(scattering(&white), Vec3::splat(20.0));
    assert!((absorption(&white) - Vec3::splat(3.0)).abs().max_element() < 1e-5, "{:?}", absorption(&white));
    // Sooty, brownish smoke: less scattered, more absorbed, the same extinction per channel.
    let soot = SmokeSettings { render_density: 20.0, smoke_color: [0.3, 0.25, 0.2], ..SmokeSettings::default() };
    let (s, a) = (scattering(&soot), absorption(&soot));
    assert!(s.x < 20.0 * 0.31 && s.z < s.x, "{s:?}");
    assert!(a.cmpgt(absorption(&white)).all(), "{a:?}");
    assert!(((s + a) - Vec3::splat(23.0)).abs().max_element() < 1e-4);
    // Smoke that absorbs nothing beyond its colour, as thick cloud seen in daylight.
    let cloud = SmokeSettings { render_density: 10.0, smoke_color: [0.9, 0.8, 0.5], smoke_absorption: 0.0, ..SmokeSettings::default() };
    assert!((absorption(&cloud) - Vec3::new(1.0, 2.0, 5.0)).length() < 1e-4, "{:?}", absorption(&cloud));
    // Out-of-range colours are kept to what light can do.
    let wild = SmokeSettings { smoke_color: [f32::NAN, 7.0, -1.0], ..SmokeSettings::default() };
    assert_eq!(scattering(&wild) / wild.render_density, Vec3::new(1.0, 1.0, 0.0));
    assert!(absorption(&wild).cmpge(Vec3::ZERO).all());
}
