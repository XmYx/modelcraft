//! Media checked against closed forms: Beer–Lambert attenuation, a furnace, emission along a ray.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use craft_render_bvh::Ray;
use glam::{Mat4, Vec2, Vec3, Vec3A};

use crate::camera::Camera;
use crate::integrator::{IntegratorSettings, Strategy};
use crate::material::Material;
use crate::math::luminance;
use crate::medium::{self, Field, Grid, MAX_MEDIA, Medium, MediumError, Tracked};
use crate::render::{Film, RenderSettings, Renderer, mean_rgb, mse, render_image};
use crate::sampler::Sampler;
use crate::scene::{Scene, SceneBuilder, SceneError};
use crate::shapes::quad;
use crate::spectrum::blackbody_relative;

/// A camera with parallel rays along −z, looking at the origin from z = 5.
fn straight_camera() -> Camera {
    Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, ortho_height: Some(1.0), ..Camera::default() }
}

fn render(scene: Scene, spp: u32, integrator: IntegratorSettings) -> Film {
    render_image(Arc::new(scene), RenderSettings { width: 16, height: 16, integrator, seed: 11, ..RenderSettings::default() }, spp).unwrap()
}

fn mean(scene: Scene, spp: u32, integrator: IntegratorSettings) -> [f64; 3] {
    mean_rgb(&render(scene, spp, integrator).mean())
}

/// A slab one unit thick across the view.
fn slab() -> Medium {
    Medium::in_box(Vec3::new(-4.0, -4.0, -0.5), Vec3::new(4.0, 4.0, 0.5))
}

/// A soft ball of density in a grid: one in the middle, nothing at the faces of the box.
fn ball(n: u32) -> Arc<Grid> {
    Arc::new(
        Grid::from_fn([n, n, n], |i, j, k| {
            let p = (Vec3::new(i as f32, j as f32, k as f32) + 0.5) / n as f32 - 0.5;
            (1.0 - p.length() * 2.2).max(0.0)
        })
        .unwrap(),
    )
}

#[test]
fn grids_keep_only_what_is_not_empty_and_interpolate() {
    let dims = [40u32, 24, 17];
    let value = |i: u32, j: u32, k: u32| if i < 9 && j < 9 && k < 9 { 1.0 + i as f32 + 10.0 * j as f32 + 100.0 * k as f32 } else { 0.0 };
    let g = Grid::from_fn(dims, value).unwrap();
    // The values sit in the first two blocks along each axis: 8 of the 5 × 3 × 3 blocks.
    assert_eq!(g.stored_voxels(), 8 * 512);
    assert_eq!(g.dims(), dims);
    assert_eq!(g.max(), 1.0 + 8.0 + 80.0 + 800.0);
    for (i, j, k) in [(0, 0, 0), (8, 8, 8), (3, 7, 1), (9, 0, 0), (39, 23, 16)] {
        assert_eq!(g.voxel(i, j, k), value(i as u32, j as u32, k as u32));
    }
    for (i, j, k) in [(-1, 0, 0), (40, 0, 0), (0, 24, 0), (0, 0, 17), (i64::MAX, 0, 0), (i64::MIN, i64::MIN, i64::MIN)] {
        assert_eq!(g.voxel(i, j, k), 0.0);
    }
    // At a voxel centre the grid reads the voxel; halfway to the next one, the mean of the two.
    let at = |x: f32, y: f32, z: f32| g.sample(Vec3A::new(x / 40.0, y / 24.0, z / 17.0));
    assert!((at(2.5, 3.5, 4.5) - value(2, 3, 4)).abs() < 1e-3);
    assert!((at(3.0, 3.5, 4.5) - 0.5 * (value(2, 3, 4) + value(3, 3, 4))).abs() < 1e-3);
    assert!((at(2.5, 4.0, 5.0) - 0.25 * (value(2, 3, 4) + value(2, 4, 4) + value(2, 3, 5) + value(2, 4, 5))).abs() < 1e-3);
    assert_eq!(at(30.5, 20.5, 12.5), 0.0);
    assert_eq!(g.sample(Vec3A::splat(f32::NAN)), 0.0);
    assert_eq!(g.sample(Vec3A::splat(-7.0)), value(0, 0, 0));

    // The same grid from a flat list; bad values become zero.
    let mut flat = Vec::new();
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                flat.push(value(i, j, k));
            }
        }
    }
    assert_eq!(Grid::from_dense(dims, &flat).unwrap(), g);
    let odd = Grid::from_dense([2, 1, 2], &[f32::NAN, -3.0, f32::INFINITY, 2.0]).unwrap();
    assert_eq!((odd.voxel(0, 0, 0), odd.voxel(1, 0, 0), odd.voxel(0, 0, 1), odd.voxel(1, 0, 1)), (0.0, 0.0, 0.0, 2.0));
    assert_eq!(Grid::from_dense([4, 4, 4], &[0.0; 64]).unwrap().stored_voxels(), 0);
    // Outside the outermost voxel centres the outermost values continue; far outside too.
    assert_eq!(odd.sample(Vec3A::new(0.99, 0.5, 0.99)), 2.0);
    assert_eq!(odd.sample(Vec3A::new(7.0, 0.5, 7.0)), 2.0);

    assert_eq!(Grid::from_dense([2, 2, 2], &[1.0; 7]), Err(MediumError::WrongValueCount(2, 2, 2, 7)));
    assert_eq!(Grid::from_fn([0, 4, 4], |_, _, _| 1.0), Err(MediumError::BadGridSize(0, 4, 4)));
    assert_eq!(Grid::from_fn([4096, 4, 4], |_, _, _| 1.0), Err(MediumError::BadGridSize(4096, 4, 4)));
    // Too many voxels is refused before anything is allocated.
    assert_eq!(Grid::from_fn([2048, 2048, 2048], |_, _, _| 1.0), Err(MediumError::BadGridSize(2048, 2048, 2048)));
}

#[test]
fn majorants_bound_every_value_they_cover() {
    let g = Grid::from_fn([37, 21, 50], |i, j, k| {
        let h = crate::sampler::hash_combine(i * 73 + j * 1009, k);
        if h.is_multiple_of(7) { (h >> 8) as f32 / 1e6 } else { 0.0 }
    })
    .unwrap();
    let mut s = Sampler::new(5, 0);
    for n in 0..4000 {
        let (a, b, c) = (s.next2(), s.next2(), s.next2());
        let lo = Vec3A::new(a.x, a.y, b.x) * 0.9;
        let size = Vec3A::new(b.y, c.x, c.y) * if n % 2 == 0 { 0.1 } else { 0.02 };
        let bound = g.max_in(lo, lo + size);
        for _ in 0..8 {
            let (u, v) = (s.next2(), s.next2());
            let p = lo + size * Vec3A::new(u.x, u.y, v.x);
            assert!(g.sample(p) <= bound * (1.0 + 1e-5), "{p}: {} above {bound}", g.sample(p));
        }
    }
    assert_eq!(g.max_in(Vec3A::ZERO, Vec3A::ONE), g.max());
    assert_eq!(g.max_in(Vec3A::splat(f32::NAN), Vec3A::ONE), g.max());
}

#[test]
fn the_phase_function_is_a_density_and_sampling_follows_it() {
    for g in [0.0f32, 0.3, 0.85, -0.6, 0.9] {
        // It integrates to one over the sphere, and its mean cosine is g.
        let n = 20_000;
        let (mut total, mut mean_cos) = (0.0f64, 0.0f64);
        for i in 0..n {
            let cos = -1.0 + 2.0 * (i as f32 + 0.5) / n as f32;
            let w = f64::from(medium::phase(cos, g)) * 2.0 * std::f64::consts::PI * 2.0 / f64::from(n);
            total += w;
            mean_cos += w * f64::from(cos);
        }
        assert!((total - 1.0).abs() < 2e-3, "g = {g}: integral {total}");
        assert!((mean_cos - f64::from(g)).abs() < 2e-3, "g = {g}: mean cosine {mean_cos}");
        // Sampled directions are unit vectors with the same mean cosine.
        let dir = Vec3A::new(0.3, -0.5, 0.81).normalize();
        let mut acc = 0.0f64;
        let m = 1u32 << 14;
        for i in 0..m {
            let wi = medium::sample_phase(dir, g, Sampler::new(9, i).next2());
            assert!((wi.length() - 1.0).abs() < 1e-4);
            acc += f64::from(wi.dot(dir));
        }
        assert!((acc / f64::from(m) - f64::from(g)).abs() < 5e-3, "g = {g}: sampled mean cosine {}", acc / f64::from(m));
    }
    assert!(medium::sample_phase(Vec3A::Z, 0.5, Vec2::new(f32::NAN, 0.5)).is_finite());
}

#[test]
fn fog_dims_what_is_behind_it_by_the_beer_lambert_law() {
    let absorption = Vec3::new(0.5, 1.0, 2.0);
    let expect = absorption.to_array().map(|s| f64::from((-s).exp()));
    let build = |density: Field, scale: f32| {
        let mut b = SceneBuilder::new();
        b.set_environment(Vec3::ONE);
        b.set_camera(straight_camera());
        b.add_medium(&Medium { density, absorption: absorption * scale, scattering: Vec3::ZERO, ..slab() }).unwrap();
        b.build()
    };
    // The same slab as one value, as a grid of that value, and as a grid at twice the density
    // with half the coefficient.
    let constant = |v: f32| Field::Grid(Arc::new(Grid::from_fn([12, 12, 12], |_, _, _| v).unwrap()));
    for (label, scene) in [("uniform", build(Field::Uniform(1.0), 1.0)), ("grid", build(constant(1.0), 1.0)), ("dense grid", build(constant(2.0), 0.5))] {
        let m = mean(scene, 2048, IntegratorSettings::default());
        for k in 0..3 {
            assert!((m[k] - expect[k]).abs() < 0.012, "{label}: {m:?}, expected {expect:?}");
        }
    }
    // Shadow rays: the closed form for a uniform medium, ratio tracking for a grid.
    for (scene, exact) in [(build(Field::Uniform(1.0), 1.0), true), (build(constant(1.0), 1.0), false)] {
        let mut acc = Vec3A::ZERO;
        let n = if exact { 1 } else { 1 << 14 };
        for i in 0..n {
            acc += medium::transmittance(&scene, Vec3A::new(0.1, 0.2, 3.0), -Vec3A::Z, f32::INFINITY, &mut Sampler::new(3, i));
        }
        for k in 0..3 {
            assert!((f64::from(acc[k]) / f64::from(n) - expect[k]).abs() < 0.01, "{acc} over {n}");
        }
        // A light in front of the slab is not dimmed; one inside it is dimmed by the part crossed.
        assert_eq!(medium::transmittance(&scene, Vec3A::new(0.0, 0.0, 3.0), -Vec3A::Z, 2.0, &mut Sampler::new(3, 0)), Vec3A::ONE);
        let half = medium::transmittance(&build(Field::Uniform(1.0), 1.0), Vec3A::new(0.0, 0.0, 3.0), -Vec3A::Z, 3.0, &mut Sampler::new(3, 0));
        assert!((half.y - (-0.5f32).exp()).abs() < 1e-4);
    }
}

#[test]
fn smoke_of_any_shape_dims_light_by_its_optical_depth() {
    let grid = ball(32);
    let mut b = SceneBuilder::new();
    let coefficient = Vec3::new(3.0, 5.0, 9.0);
    b.add_medium(&Medium {
        density: Field::Grid(grid.clone()),
        absorption: coefficient * 0.25,
        scattering: coefficient * 0.75,
        ..Medium::in_box(Vec3::splat(-1.0), Vec3::splat(1.0))
    })
    .unwrap();
    let scene = b.build();
    for (origin, dir) in [(Vec3A::new(0.1, -0.2, 3.0), -Vec3A::Z), (Vec3A::new(-3.0, 0.4, 0.3), Vec3A::new(1.0, -0.1, -0.05).normalize())] {
        // Optical depth by marching in small steps through the same interpolated density.
        let mut depth = 0.0f64;
        let step = 1e-3f32;
        for i in 0..8000 {
            let p = origin + dir * ((i as f32 + 0.5) * step);
            depth += f64::from(grid.sample((p + Vec3A::ONE) * 0.5)) * f64::from(step);
        }
        let n = 1u32 << 15;
        let mut ratio = Vec3A::ZERO;
        let mut delta = Vec3A::ZERO;
        for i in 0..n {
            ratio += medium::transmittance(&scene, origin, dir, f32::INFINITY, &mut Sampler::new(21, i));
            // The same quantity from free-path sampling: the light that neither scatters nor is absorbed.
            let (mut beta, mut glow) = (Vec3A::ONE, Vec3A::ZERO);
            let ray = Ray { origin, dir, tmin: 0.0, tmax: f32::INFINITY };
            if medium::track(&scene, &ray, f32::INFINITY, &mut Sampler::new(22, i), &mut beta, &mut glow, true) == Tracked::Through {
                delta += beta;
            }
            assert_eq!(glow, Vec3A::ZERO);
        }
        for k in 0..3 {
            let want = (-depth * f64::from(coefficient[k])).exp();
            let (r, d) = (f64::from(ratio[k]) / f64::from(n), f64::from(delta[k]) / f64::from(n));
            assert!((r - want).abs() < 0.01, "ratio tracking {r}, expected {want}");
            assert!((d - want).abs() < 0.015, "delta tracking {d}, expected {want}");
        }
    }
    // A limit in front of the medium, or a ray that misses it, sees nothing of it.
    let (mut beta, mut glow) = (Vec3A::ONE, Vec3A::ZERO);
    let miss = Ray { origin: Vec3A::new(0.0, 5.0, 3.0), dir: -Vec3A::Z, tmin: 0.0, tmax: f32::INFINITY };
    assert_eq!(medium::track(&scene, &miss, f32::INFINITY, &mut Sampler::new(1, 0), &mut beta, &mut glow, true), Tracked::Through);
    let short = Ray { origin: Vec3A::new(0.0, 0.0, 3.0), dir: -Vec3A::Z, tmin: 0.0, tmax: f32::INFINITY };
    assert_eq!(medium::track(&scene, &short, 1.5, &mut Sampler::new(1, 0), &mut beta, &mut glow, true), Tracked::Through);
    assert_eq!(beta, Vec3A::ONE);
}

/// A scene lit equally from everywhere, holding only `medium`.
fn furnace(medium: &Medium) -> Scene {
    let mut b = SceneBuilder::new();
    b.set_environment(Vec3::ONE);
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, fov_y: 30f32.to_radians(), ..Camera::default() });
    b.add_medium(medium).unwrap();
    b.build()
}

#[test]
fn a_medium_that_only_scatters_is_invisible_in_a_furnace() {
    // Smoke that absorbs nothing, lit equally from everywhere, sends on exactly what it receives:
    // the picture is the light's colour whatever the shape, colour or direction of the scattering.
    let cloud =
        |scattering: Vec3, anisotropy: f32, density: Field| Medium { density, scattering, anisotropy, ..Medium::in_box(Vec3::splat(-1.0), Vec3::splat(1.0)) };
    let cases = [
        ("grey ball", cloud(Vec3::splat(4.0), 0.0, Field::Grid(ball(24)))),
        ("coloured forward ball", cloud(Vec3::new(1.5, 3.0, 6.0), 0.7, Field::Grid(ball(24)))),
        ("coloured backward box", cloud(Vec3::new(2.0, 0.7, 0.2), -0.4, Field::Uniform(1.0))),
    ];
    for (label, medium) in cases {
        for strategy in [Strategy::Mis, Strategy::BsdfOnly, Strategy::LightOnly] {
            let cfg = IntegratorSettings { strategy, max_depth: 96, roulette_start: 8, ..IntegratorSettings::default() };
            let film = render(furnace(&medium), 512, cfg);
            let m = mean_rgb(&film.mean());
            for k in 0..3 {
                assert!((m[k] - 1.0).abs() < 0.02, "{label}, {strategy:?}: mean {m:?}");
            }
        }
    }
    // With absorption it is darker than its surroundings, and never brighter.
    let murky = Medium { absorption: Vec3::splat(1.0), ..cloud(Vec3::splat(2.0), 0.0, Field::Grid(ball(24))) };
    let film = render(furnace(&murky), 256, IntegratorSettings::default());
    let img = film.mean();
    let centre = img[(8 * 16 + 8) as usize];
    assert!(centre[0] < 0.9 && centre[0] > 0.05, "{centre:?}");
    assert!(img.iter().all(|p| p[0] < 1.2));
}

#[test]
fn glowing_gas_adds_its_emission_along_the_ray() {
    let emission = Vec3::new(0.3, 0.2, 0.1);
    let build = |absorption: f32, flame: Field| {
        let mut b = SceneBuilder::new();
        b.set_camera(straight_camera());
        b.add_medium(&Medium { emission, flame, absorption: Vec3::splat(absorption), scattering: Vec3::ZERO, ..slab() }).unwrap();
        b.build()
    };
    let constant = Field::Grid(Arc::new(Grid::from_fn([8, 8, 24], |_, _, _| 1.0).unwrap()));
    // No absorption: emission × thickness. With absorption σ over thickness 1: emission × (1 − e^−σ) / σ.
    for (label, absorption, flame, factor) in [
        ("thin, uniform", 0.0f32, Field::Uniform(1.0), 1.0f64),
        ("thin, grid", 0.0, constant.clone(), 1.0),
        ("absorbing, uniform", 2.0, Field::Uniform(1.0), (1.0 - (-2.0f64).exp()) / 2.0),
        ("absorbing, grid", 2.0, constant, (1.0 - (-2.0f64).exp()) / 2.0),
    ] {
        let m = mean(build(absorption, flame), 2048, IntegratorSettings::default());
        for k in 0..3 {
            let want = f64::from(emission[k]) * factor;
            assert!((m[k] - want).abs() < 0.03 * want + 1e-3, "{label}: {m:?}, expected {want}");
        }
    }
    // Nothing glows where the flame is zero.
    let dark = mean(build(0.0, Field::Uniform(0.0)), 16, IntegratorSettings::default());
    assert_eq!(dark, [0.0; 3]);
}

#[test]
fn fire_takes_the_colour_and_brightness_of_its_temperature() {
    let build = |kelvin: f32, reference: f32| {
        let mut b = SceneBuilder::new();
        b.set_camera(straight_camera());
        b.add_medium(&Medium {
            emission: Vec3::ONE,
            flame: Field::Uniform(1.0),
            temperature: Some(Field::Uniform(kelvin)),
            blackbody_reference: reference,
            sampled: false,
            scattering: Vec3::ZERO,
            ..slab()
        })
        .unwrap();
        b.build()
    };
    // Colour alone: every temperature has a luminance of one; a cool flame is red, a hot one near white.
    let cool = mean(build(1200.0, 0.0), 512, IntegratorSettings::default());
    let hot = mean(build(6500.0, 0.0), 512, IntegratorSettings::default());
    for m in [cool, hot] {
        let l = 0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2];
        assert!((l - 1.0).abs() < 0.03, "{m:?}");
    }
    assert!(cool[0] > 2.0 * cool[1] && cool[1] > 4.0 * cool[2], "{cool:?}");
    assert!((hot[0] / hot[2] - 1.0).abs() < 0.25, "{hot:?}");
    // With a reference temperature the brightness follows Planck's law.
    let lit = mean(build(1800.0, 1400.0), 512, IntegratorSettings::default());
    let want = blackbody_relative(1800.0, 1400.0);
    assert!(luminance(want) > 5.0);
    for k in 0..3 {
        assert!((lit[k] - f64::from(want[k])).abs() < 0.03 * f64::from(want[k]) + 1e-3, "{lit:?}, expected {want}");
    }
    // Too cold to glow.
    assert_eq!(mean(build(200.0, 0.0), 16, IntegratorSettings::default()), [0.0; 3]);
}

/// A lamp over a floor with a ball of smoke between them.
fn smoky_room(density: f32) -> Scene {
    let mut b = SceneBuilder::new();
    let floor = b.add_material(Material::diffuse(Vec3::splat(0.6))).unwrap();
    let lamp = b.add_material(Material::emitter(Vec3::new(9.0, 8.0, 6.0))).unwrap();
    b.add_mesh(&quad(Vec3::new(-3.0, 0.0, -3.0), Vec3::Z * 6.0, Vec3::X * 6.0), Mat4::IDENTITY, floor).unwrap();
    b.add_mesh(&quad(Vec3::new(-0.6, 2.6, -0.6), Vec3::X * 1.2, Vec3::Z * 1.2), Mat4::IDENTITY, lamp).unwrap();
    b.add_medium(&Medium {
        density: Field::Grid(ball(24)),
        scattering: Vec3::new(5.0, 6.0, 8.0) * density,
        absorption: Vec3::splat(0.5) * density,
        anisotropy: 0.5,
        ..Medium::in_box(Vec3::new(-0.8, 0.5, -0.8), Vec3::new(0.8, 2.1, 0.8))
    })
    .unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.4, 5.0), target: Vec3::new(0.0, 1.1, 0.0), fov_y: 40f32.to_radians(), ..Camera::default() });
    b.build()
}

#[test]
fn the_three_estimators_agree_in_smoke() {
    let scene = Arc::new(smoky_room(1.0));
    let run = |strategy, spp| {
        let s = RenderSettings {
            width: 24,
            height: 24,
            integrator: IntegratorSettings { strategy, max_depth: 6, ..IntegratorSettings::default() },
            seed: 3,
            ..RenderSettings::default()
        };
        mean_rgb(&render_image(scene.clone(), s, spp).unwrap().mean())
    };
    let mis = run(Strategy::Mis, 512);
    let light = run(Strategy::LightOnly, 512);
    let bsdf = run(Strategy::BsdfOnly, 4096);
    for k in 0..3 {
        assert!((mis[k] - light[k]).abs() < 0.02 * mis[k], "{mis:?} {light:?}");
        assert!((mis[k] - bsdf[k]).abs() < 0.04 * mis[k], "{mis:?} {bsdf:?}");
    }
    // The smoke is lit: the picture differs from the same room without it, and the floor under
    // the ball is in its shadow.
    let clear = Arc::new(smoky_room(0.0));
    let settings = RenderSettings { width: 32, height: 32, seed: 3, ..RenderSettings::default() };
    let (with, without) = (render_image(scene, settings, 128).unwrap().mean(), render_image(clear, settings, 128).unwrap().mean());
    assert!(mse(&with, &without) > 1e-3);
    let ball_pixel = (12 * 32 + 16) as usize;
    assert!(with[ball_pixel][2] > without[ball_pixel][2] + 0.05, "{:?} {:?}", with[ball_pixel], without[ball_pixel]);
}

#[test]
fn smoke_renders_the_same_twice_and_in_parts_and_turns_learned_sampling_off() {
    let scene = Arc::new(smoky_room(1.0));
    let settings = RenderSettings { width: 20, height: 20, ..RenderSettings::default() };
    let once = render_image(scene.clone(), settings, 8).unwrap();
    assert_eq!(render_image(scene.clone(), settings, 8).unwrap(), once);
    let mut r = Renderer::new(scene.clone(), settings).unwrap();
    let go = AtomicBool::new(false);
    assert!(r.render(3, &go) && r.render(5, &go));
    assert!(mse(&r.film().mean(), &once.mean()) < 1e-10);
    // The first surface a denoiser hears about is the smoke where the path scattered in it.
    assert!(once.depth.iter().all(|d| d.is_finite() && *d >= 0.0));
    // Guiding and resampled lighting do not know media yet: the plain estimator renders instead.
    let guided = IntegratorSettings { guiding: true, adaptive_splitting: true, ..IntegratorSettings::default() };
    let r = Renderer::new(scene.clone(), RenderSettings { integrator: guided, ..settings }).unwrap();
    assert!(r.guide().is_none());
    assert_eq!(render_image(scene, RenderSettings { integrator: guided, ..settings }, 8).unwrap(), once);
}

#[test]
fn overlapping_media_add_up() {
    let build = |second: bool| {
        let mut b = SceneBuilder::new();
        b.set_environment(Vec3::ONE);
        b.set_camera(straight_camera());
        b.add_medium(&Medium { absorption: Vec3::splat(0.7), scattering: Vec3::ZERO, ..slab() }).unwrap();
        if second {
            // A grid medium that shares half of the first one's depth.
            let grid = Field::Grid(Arc::new(Grid::from_fn([8, 8, 8], |_, _, _| 1.0).unwrap()));
            let m = Medium {
                density: grid,
                absorption: Vec3::splat(1.1),
                scattering: Vec3::ZERO,
                ..Medium::in_box(Vec3::new(-4.0, -4.0, 0.0), Vec3::new(4.0, 4.0, 1.5))
            };
            b.add_medium(&m).unwrap();
        }
        b.build()
    };
    let one = mean(build(false), 1024, IntegratorSettings::default());
    let both = mean(build(true), 4096, IntegratorSettings::default());
    assert!((one[0] - f64::from((-0.7f32).exp())).abs() < 0.01, "{one:?}");
    assert!((both[0] - f64::from((-0.7f32 - 1.1 * 1.5).exp())).abs() < 0.01, "{both:?}");
}

#[test]
fn hostile_media_render_without_panicking() {
    let base = Medium::in_box(Vec3::splat(-1.0), Vec3::splat(1.0));
    let mut b = SceneBuilder::new();
    for placement in
        [Mat4::ZERO, Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0)), Mat4::from_scale(Vec3::splat(f32::NAN)), Mat4::from_translation(Vec3::splat(f32::INFINITY))]
    {
        assert_eq!(b.add_medium(&Medium { placement, ..base.clone() }), Err(SceneError::Medium(MediumError::BadPlacement)));
    }
    // Coefficients and values that are not numbers, negative or enormous.
    let spike = Arc::new(Grid::from_fn([64, 64, 64], |i, j, k| if (i, j, k) == (31, 31, 31) { f32::MAX } else { 0.0 }).unwrap());
    b.add_medium(&Medium {
        density: Field::Uniform(f32::NAN),
        absorption: Vec3::splat(f32::NAN),
        scattering: Vec3::new(-1.0, f32::INFINITY, 1e30),
        anisotropy: f32::NAN,
        emission: Vec3::splat(f32::INFINITY),
        flame: Field::Uniform(f32::INFINITY),
        temperature: Some(Field::Uniform(f32::NAN)),
        blackbody_reference: f32::NAN,
        sampled: false,
        ..base.clone()
    })
    .unwrap();
    b.add_medium(&Medium { density: Field::Grid(spike.clone()), scattering: Vec3::splat(1e30), anisotropy: 7.0, ..base.clone() }).unwrap();
    b.add_medium(&Medium {
        density: Field::Uniform(1e30),
        emission: Vec3::ONE,
        flame: Field::Grid(spike),
        temperature: Some(Field::Uniform(1e30)),
        blackbody_reference: 1.0,
        sampled: false,
        placement: Mat4::from_scale(Vec3::new(1e-12, 1e12, 1.0)),
        ..base.clone()
    })
    .unwrap();
    while b.add_medium(&base).is_ok() {}
    assert_eq!(b.add_medium(&base), Err(SceneError::TooManyMedia));
    b.set_environment(Vec3::ONE);
    // The camera sits inside the media.
    b.set_camera(Camera { eye: Vec3::new(0.2, 0.1, 0.3), target: Vec3::new(0.0, 0.0, -1.0), ..Camera::default() });
    let scene = b.build();
    assert_eq!(scene.media.len(), MAX_MEDIA);
    let film = render(scene, 4, IntegratorSettings::default());
    assert!(film.sum.iter().all(|p| p.iter().all(|c| c.is_finite() && *c >= 0.0)));
}

/// Mean of the pixels `x0..x1` × `y0..y1` of an image `width` pixels wide.
fn patch(img: &[[f32; 3]], width: usize, (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> [f64; 3] {
    let mut picked = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            picked.push(img[y * width + x]);
        }
    }
    mean_rgb(&picked)
}

#[test]
fn the_fire_and_mist_scenes_build_and_light_up() {
    let fire = crate::scenes::campfire(24).unwrap();
    assert_eq!(fire.media.len(), 2);
    let film = render_image(Arc::new(fire), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 16).unwrap();
    let img = film.mean();
    assert!(img.iter().all(|p| p.iter().all(|c| c.is_finite())));
    // The flames are the brightest thing in the picture, and they are orange: more red than blue.
    let (flames, sky) = (patch(&img, 32, (13, 19), (18, 26)), patch(&img, 32, (0, 6), (0, 4)));
    assert!(flames[0] > 20.0 * sky[0] && flames[0] > 2.0 * flames[2], "{flames:?} {sky:?}");
    // In the mist the air under the lamp is lit: brighter than the same room's air would be dark.
    let mist = crate::scenes::by_name("mist").unwrap().unwrap();
    assert_eq!(mist.media.len(), 1);
    let film = render_image(Arc::new(mist), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 64).unwrap();
    let img = film.mean();
    assert!(img.iter().all(|p| p.iter().all(|c| c.is_finite())));
    let (under, beside) = (patch(&img, 32, (14, 18), (8, 12)), patch(&img, 32, (3, 7), (8, 12)));
    assert!(under[0] > 1.5 * beside[0], "{under:?} {beside:?}");
    assert!(crate::scenes::by_name("campfire").unwrap().is_ok());
}

/// Light links name a medium like any object: a light that leaves it out gives it nothing, whether
/// the path aims at the light or finds it, and one that names it lights it as an unlinked one does.
#[test]
fn light_links_reach_a_medium_that_is_an_object() {
    use crate::scene::{Light, LightLink};
    let ball = Medium { scattering: Vec3::splat(4.0), ..Medium::in_box(Vec3::splat(-1.0), Vec3::splat(1.0)) };
    let picture = |link: fn(u32) -> LightLink, strategy: Strategy| {
        let mut b = SceneBuilder::new();
        let object = b.add_medium_object(&ball).unwrap();
        let (tag, capped) = b.light_tag("", &link(object));
        assert!(capped.is_empty());
        b.add_tagged_light(Light::Sun { direction: Vec3::new(1.0, 1.0, 1.0).normalize(), irradiance: Vec3::splat(3.0), angular_radius: 0.5 }, tag).unwrap();
        b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 6.0), target: Vec3::ZERO, fov_y: 20f32.to_radians(), ..Camera::default() });
        let integrator = IntegratorSettings { strategy, ..IntegratorSettings::default() };
        let settings = RenderSettings { width: 16, height: 16, integrator, ..RenderSettings::default() };
        mean_rgb(&render_image(Arc::new(b.build()), settings, 32).unwrap().mean())[1]
    };
    for strategy in [Strategy::Mis, Strategy::BsdfOnly] {
        let all = picture(|_| LightLink::All, strategy);
        assert!(all > 0.01, "{all}");
        assert_eq!(picture(|o| LightLink::Include(vec![o]), strategy), all, "named: the same light");
        assert_eq!(picture(|o| LightLink::Exclude(vec![o]), strategy), 0.0, "left out: none");
        assert_eq!(picture(|_| LightLink::Include(vec![]), strategy), 0.0, "not named: none");
    }
}
