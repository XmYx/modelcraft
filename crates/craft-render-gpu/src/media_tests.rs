//! Smoke, fog and fire on the GPU against the CPU reference and against Beer–Lambert's law: the
//! same media, the same tracking and the same samples give the same picture, light passes and
//! feature images.

use std::sync::Arc;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::medium_detail::Detail;
use craft_render_core::scene::LightLink;
use craft_render_core::shapes::quad;
use craft_render_core::{Camera, Field, Grid, Light, Material, Medium, SceneBuilder};
use craft_render_core::{Film, RenderSettings, Scene, mean_rgb, relative_mse, render_image, scenes};
use glam::{Mat4, Vec3};

use crate::GpuRenderer;
use crate::tests::gpu;

fn gpu_film(scene: &Scene, settings: RenderSettings, spp: u32) -> Option<Film> {
    let ctx = gpu()?;
    let mut r = GpuRenderer::new(&ctx, scene, settings).unwrap();
    r.render(&ctx, spp).unwrap();
    Some(r.film(&ctx).unwrap())
}

fn both(scene: &Scene, settings: RenderSettings, spp: u32) -> Option<(Film, Film, Film)> {
    let g = gpu_film(scene, settings, spp)?;
    let c = render_image(Arc::new(scene.clone()), settings, spp).unwrap();
    // The same render with other random numbers: how far apart two honest pictures are.
    let other = render_image(Arc::new(scene.clone()), RenderSettings { seed: settings.seed ^ 0x5eed, ..settings }, spp).unwrap();
    Some((g, c, other))
}

/// Same means, and much closer to the CPU picture than an independent render is. (The two
/// devices draw the same samples, but the GPU's logarithms and exponentials differ from the CPU's
/// in the last bits, so a share of the tentative collisions, and of the paths, go their own way
/// after a few of them.)
fn agree(name: &str, g: &Film, c: &Film, other: &Film) -> (f64, f64) {
    let err = relative_mse(&g.mean(), &c.mean());
    let noise = relative_mse(&other.mean(), &c.mean());
    let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
    eprintln!("{name}: relative MSE between GPU and CPU {err:.6} (two CPU seeds: {noise:.6}), means {gm:?} {cm:?}");
    assert!(cm[1] > 0.005, "{name}: the reference is black");
    for k in 0..3 {
        assert!((gm[k] - cm[k]).abs() < 0.02 * cm[k], "{name}: means gpu {gm:?} cpu {cm:?}");
    }
    assert!(err < 0.5 * noise, "{name}: relative MSE between GPU and CPU {err}, between two CPU seeds {noise}");
    (err, noise)
}

/// The three light passes add up to the image in every pixel, and each pass has the CPU's mean.
fn passes_agree(name: &str, g: &Film, c: &Film) {
    for i in 0..g.sum.len() {
        for k in 0..3 {
            let parts = g.diffuse[i][k] + g.specular[i][k] + g.emission[i][k];
            assert!((parts - g.sum[i][k]).abs() <= 1e-3 * (1.0 + g.sum[i][k].abs()), "{name}: pixel {i}: {parts} against {}", g.sum[i][k]);
        }
    }
    for (what, gp, cp) in [("diffuse", &g.diffuse, &c.diffuse), ("specular", &g.specular, &c.specular), ("emission", &g.emission, &c.emission)] {
        let (gm, cm) = (mean_rgb(&g.mean_of(gp)), mean_rgb(&c.mean_of(cp)));
        eprintln!("{name}, {what} pass: gpu {gm:?} cpu {cm:?}");
        for k in 0..3 {
            assert!((gm[k] - cm[k]).abs() <= 0.03 * cm[k] + 1e-4, "{name}, {what}: gpu {gm:?} cpu {cm:?}");
        }
    }
}

#[test]
fn gpu_renders_fire_and_smoke_like_the_cpu() {
    let scene = scenes::campfire(24).unwrap();
    let settings = RenderSettings { width: 48, height: 48, seed: 5, ..RenderSettings::default() };
    let Some((g, c, o)) = both(&scene, settings, 64) else { return };
    agree("campfire", &g, &c, &o);
    passes_agree("campfire", &g, &c);
    // The fire is seen directly: most of the picture's light is in the emission pass.
    let e = mean_rgb(&g.mean_of(&g.emission));
    assert!(e[0] > 0.5 * mean_rgb(&g.mean())[0], "the flames glow: emission {e:?}");
    // Before paths have bounced, the two devices follow the very same paths.
    let direct = RenderSettings { integrator: IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() }, ..settings };
    let Some((g, c, o)) = both(&scene, direct, 32) else { return };
    let (err, _) = agree("campfire, depth 1", &g, &c, &o);
    assert!(err < 2e-3, "depth 1: relative MSE between GPU and CPU {err}");
}

#[test]
fn gpu_renders_the_misty_box_like_the_cpu() {
    let scene = scenes::misty_box().unwrap();
    let settings = RenderSettings { width: 48, height: 48, seed: 5, ..RenderSettings::default() };
    let Some((g, c, o)) = both(&scene, settings, 64) else { return };
    agree("misty box", &g, &c, &o);
    passes_agree("misty box", &g, &c);
    // Light scattered by the mist is diffuse: the diffuse pass holds light where the camera ray
    // first met the mist, not a surface.
    let d = mean_rgb(&g.mean_of(&g.diffuse));
    assert!(d[0] > 0.0, "{d:?}");
    let direct = RenderSettings { integrator: IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() }, ..settings };
    let Some((g, c, o)) = both(&scene, direct, 32) else { return };
    let (err, _) = agree("misty box, depth 1", &g, &c, &o);
    assert!(err < 2e-3, "depth 1: relative MSE between GPU and CPU {err}");
    // The feature images: where a camera ray scatters in the mist, its albedo and depth are the
    // mist's, the normal zero.
    let n = g.depth.len() as f64;
    let depth = g.depth.iter().zip(&c.depth).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>() / n / 32.0;
    let albedo = g.mean_of(&g.albedo).iter().zip(c.mean_of(&c.albedo)).map(|(a, b)| (0..3).map(|k| f64::from((a[k] - b[k]).abs())).sum::<f64>()).sum::<f64>()
        / (n * 3.0);
    eprintln!("misty box features: albedo {albedo}, depth {depth}");
    assert!(albedo < 1e-2 && depth < 5e-2, "albedo {albedo}, depth {depth}");
}

/// A slab of absorbing medium 2 units thick between the camera and a white sky, of `density`
/// (one value or a grid of ones).
fn slab(density: Field, absorption: Vec3) -> Scene {
    let mut b = SceneBuilder::new();
    b.set_environment(Vec3::ONE);
    b.add_medium(&Medium { density, absorption, scattering: Vec3::ZERO, ..Medium::in_box(Vec3::new(-20.0, -20.0, -1.0), Vec3::new(20.0, 20.0, 1.0)) }).unwrap();
    // A narrow view straight through the slab: every ray crosses it nearly square on.
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, fov_y: 1f32.to_radians(), ..Camera::default() });
    b.build()
}

#[test]
fn gpu_follows_beer_lambert_through_a_slab() {
    let sigma = Vec3::new(0.25, 0.5, 1.0);
    let ones = Grid::from_fn([8, 8, 4], |_, _, _| 1.0).unwrap();
    for (what, density) in [("uniform", Field::Uniform(1.0)), ("grid", Field::Grid(Arc::new(ones)))] {
        let scene = slab(density, sigma);
        let settings = RenderSettings { width: 32, height: 32, seed: 3, ..RenderSettings::default() };
        let Some(g) = gpu_film(&scene, settings, 64) else { return };
        let m = mean_rgb(&g.mean());
        for k in 0..3 {
            let expected = f64::from((-2.0 * sigma[k]).exp());
            assert!((m[k] - expected).abs() < 0.02 * expected, "{what}: channel {k}: {} against {expected}", m[k]);
        }
    }
}

/// A white floor lit from straight above through an absorbing slab, seen from below the slab:
/// the light reaches the floor through shadow rays only, so the picture is the one without the
/// slab times the slab's transmittance.
fn lit_floor(density: Option<Field>) -> Scene {
    let mut b = SceneBuilder::new();
    let white = b.add_material(Material::diffuse(Vec3::splat(0.8))).unwrap();
    b.add_mesh(&quad(Vec3::new(-20.0, 0.0, -20.0), Vec3::Z * 40.0, Vec3::X * 40.0), Mat4::IDENTITY, white).unwrap();
    b.add_light(Light::Directional { direction: Vec3::Y, irradiance: Vec3::splat(3.0) }).unwrap();
    if let Some(density) = density {
        b.add_medium(&Medium {
            density,
            absorption: Vec3::new(0.2, 0.7, 1.5),
            scattering: Vec3::ZERO,
            ..Medium::in_box(Vec3::new(-30.0, 1.0, -30.0), Vec3::new(30.0, 2.0, 30.0))
        })
        .unwrap();
    }
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.6, 0.3), target: Vec3::ZERO, ..Camera::default() });
    b.build()
}

#[test]
fn gpu_shadow_rays_follow_beer_lambert() {
    let settings = RenderSettings {
        width: 24,
        height: 24,
        seed: 4,
        integrator: IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() },
        ..RenderSettings::default()
    };
    let Some(open) = gpu_film(&lit_floor(None), settings, 16) else { return };
    let open = mean_rgb(&open.mean());
    assert!(open[0] > 0.1, "{open:?}");
    let ones = Grid::from_fn([4, 4, 4], |_, _, _| 1.0).unwrap();
    // The uniform slab has a closed form; the grid is ratio-tracked.
    for (what, density, tolerance) in [("uniform", Field::Uniform(1.0), 1e-3), ("grid", Field::Grid(Arc::new(ones)), 0.03)] {
        let Some(g) = gpu_film(&lit_floor(Some(density)), settings, 64) else { return };
        let m = mean_rgb(&g.mean());
        for (k, sigma) in [0.2f64, 0.7, 1.5].into_iter().enumerate() {
            let expected = open[k] * (-sigma).exp();
            assert!((m[k] - expected).abs() < tolerance * expected, "{what}: channel {k}: {} against {expected}", m[k]);
        }
    }
}

/// A soft ball of fog with detail carved into it, and patchy even fog in front of it, look the same
/// on both devices, and unlike the fog without detail.
#[test]
fn gpu_carves_detail_into_media_like_the_cpu() {
    let fog = |detail: bool| {
        let n = 24;
        let ball = Grid::from_fn([n, n, n], |i, j, k| {
            let p = (Vec3::new(i as f32, j as f32, k as f32) + 0.5) / n as f32 - 0.5;
            ((0.5 - p.length()) * 5.0).clamp(0.0, 1.0)
        })
        .unwrap();
        let carve = |cells: f32| {
            detail.then_some(Detail {
                amount: 0.9,
                cells: Vec3::new(cells, cells * 0.5, cells),
                offset: Vec3::new(3.2, -7.9, 0.4),
                swirl: 0.7,
                seed: 77,
                ..Detail::default()
            })
        };
        let mut b = SceneBuilder::new();
        b.set_environment(Vec3::splat(0.4));
        b.add_light(Light::Directional { direction: Vec3::new(1.0, 1.0, 0.3).normalize(), irradiance: Vec3::splat(3.0) }).unwrap();
        b.add_medium(&Medium {
            density: Field::Grid(Arc::new(ball)),
            absorption: Vec3::splat(1.0),
            scattering: Vec3::splat(9.0),
            detail: carve(6.0),
            ..Medium::in_box(Vec3::splat(-1.0), Vec3::splat(1.0))
        })
        .unwrap();
        b.add_medium(&Medium { scattering: Vec3::splat(0.3), detail: carve(3.0), ..Medium::in_box(Vec3::new(-1.0, -1.0, 1.1), Vec3::new(1.0, 0.0, 1.5)) })
            .unwrap();
        b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, fov_y: 28f32.to_radians(), ..Camera::default() });
        b.build()
    };
    let settings = RenderSettings { width: 48, height: 48, seed: 5, ..RenderSettings::default() };
    let Some((g, c, other)) = both(&fog(true), settings, 64) else { return };
    let (_, noise) = agree("carved fog", &g, &c, &other);
    passes_agree("carved fog", &g, &c);
    let plain = render_image(Arc::new(fog(false)), settings, 64).unwrap();
    let change = relative_mse(&plain.mean(), &c.mean());
    // Two renders of one scene with other random numbers differ by `noise` itself.
    assert!(change > 2.0 * noise, "the detail shows: {change} against noise {noise}");
}

/// A flame whose glow also stands among the lights: the floor under it takes its light from the
/// lights alone (never twice), the camera still sees the flame, and the two devices agree.
#[test]
fn gpu_counts_a_flame_among_the_lights_once_like_the_cpu() {
    let scene = |lights: bool| {
        let mut b = SceneBuilder::new();
        let grey = b.add_material(Material::diffuse(Vec3::splat(0.6))).unwrap();
        b.add_mesh(&quad(Vec3::new(-2.0, -1.0, -2.0), Vec3::Z * 4.0, Vec3::X * 4.0), Mat4::IDENTITY, grey).unwrap();
        b.add_medium(&Medium {
            absorption: Vec3::splat(0.5),
            scattering: Vec3::splat(0.2),
            emission: Vec3::new(4.0, 2.0, 0.8),
            flame: Field::Uniform(1.0),
            sampled: true,
            ..Medium::in_box(Vec3::new(-0.4, 0.0, -0.4), Vec3::new(0.4, 0.8, 0.4))
        })
        .unwrap();
        if lights {
            b.add_light(Light::Point { position: Vec3::new(0.0, 0.4, 0.0), intensity: Vec3::new(2.0, 1.0, 0.4) }).unwrap();
        }
        b.set_camera(Camera { eye: Vec3::new(0.0, 1.5, 6.0), target: Vec3::new(0.0, -0.2, 0.0), fov_y: 30f32.to_radians(), ..Camera::default() });
        b.build()
    };
    let settings = RenderSettings { width: 48, height: 48, seed: 5, ..RenderSettings::default() };
    let Some((g, c, other)) = both(&scene(true), settings, 64) else { return };
    agree("flame among the lights", &g, &c, &other);
    passes_agree("flame among the lights", &g, &c);
    let Some(g) = gpu_film(&scene(false), settings, 32) else { return };
    let c = render_image(Arc::new(scene(false)), settings, 32).unwrap();
    for (what, film) in [("gpu", &g), ("cpu", &c)] {
        let rows = |from: usize, to: usize| film.sum[from * 48..to * 48].iter().map(|p| p[0]).sum::<f32>();
        assert!(rows(0, 24) > 0.0, "{what}: the flame itself is seen");
        assert_eq!(rows(40, 48), 0.0, "{what}: without its lights the flame does not light the floor");
    }
}

/// Two balls of fog side by side and a sun linked to the left one: the right one stays dark on both
/// devices, and the pictures agree.
#[test]
fn gpu_light_links_reach_media_like_the_cpu() {
    let mut b = SceneBuilder::new();
    let ball = |x: f32| Medium { scattering: Vec3::splat(3.0), ..Medium::in_box(Vec3::new(x - 0.8, -0.8, -0.8), Vec3::new(x + 0.8, 0.8, 0.8)) };
    let left = b.add_medium_object(&ball(-1.0)).unwrap();
    b.add_medium_object(&ball(1.0)).unwrap();
    let (tag, _) = b.light_tag("", &LightLink::Include(vec![left]));
    b.add_tagged_light(Light::Sun { direction: Vec3::new(0.2, 1.0, 1.0).normalize(), irradiance: Vec3::splat(4.0), angular_radius: 0.3 }, tag).unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 7.0), target: Vec3::ZERO, fov_y: 30f32.to_radians(), ..Camera::default() });
    // One bounce: light the left ball scatters on may light the right one after more.
    let integrator = IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() };
    let settings = RenderSettings { width: 32, height: 32, seed: 3, integrator, ..RenderSettings::default() };
    let Some((g, c, other)) = both(&b.build(), settings, 64) else { return };
    agree("linked fog", &g, &c, &other);
    for (what, film) in [("gpu", &g), ("cpu", &c)] {
        let right: f32 = film.sum.iter().enumerate().filter(|(i, _)| i % 32 >= 16).map(|(_, p)| p[1]).sum();
        assert_eq!(right, 0.0, "{what}: the light does not reach the right ball");
    }
}

/// Times the campfire on both devices (run with `--ignored --nocapture`).
#[test]
#[ignore = "a measurement, not a check"]
fn measure_campfire_on_both_devices() {
    let scene = scenes::campfire(64).unwrap();
    let settings = RenderSettings { width: 320, height: 240, seed: 1, ..RenderSettings::default() };
    let spp = 64;
    let Some(ctx) = gpu() else { return };
    let t = std::time::Instant::now();
    let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
    r.render(&ctx, 1).unwrap();
    let setup = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    r.render(&ctx, spp).unwrap();
    let g = r.film(&ctx).unwrap();
    let gpu_s = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let c = render_image(Arc::new(scene), settings, spp + 1).unwrap();
    let cpu_s = t.elapsed().as_secs_f64();
    eprintln!(
        "campfire (64³-class grids), {}x{}, {spp} spp: GPU {gpu_s:.3} s (+{setup:.3} s set-up and first sample) on {}, CPU {cpu_s:.3} s for {} spp on {} threads; relative MSE {:.6}",
        settings.width,
        settings.height,
        ctx.caps.adapter,
        spp + 1,
        std::thread::available_parallelism().map_or(1, usize::from),
        relative_mse(&g.mean(), &c.mean()),
    );
}
