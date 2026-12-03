//! Whole-renderer checks of subsurface walks: energy, estimators, light through thin parts and
//! hostile settings.

use std::sync::Arc;

use glam::{Mat4, Vec3, Vec3A};

use crate::camera::Camera;
use crate::integrator::{IntegratorSettings, Strategy};
use crate::material::Material;
use crate::render::{Film, RenderSettings, mean_rgb, render_image};
use crate::sampler::Sampler;
use crate::scene::{Light, Scene, SceneBuilder};
use crate::scenes;
use crate::shapes::{cuboid, quad, uv_sphere};
use crate::subsurface::{Coefficients, walk};

fn render(scene: Scene, size: u32, spp: u32, integrator: IntegratorSettings) -> Film {
    render_image(Arc::new(scene), RenderSettings { width: size, height: size, integrator, seed: 3, ..RenderSettings::default() }, spp).unwrap()
}

/// A subsurface material that scatters everything it meets.
fn white(radius: f32, anisotropy: f32) -> Material {
    Material {
        base_color: Vec3::ONE,
        specular_roughness: 0.4,
        subsurface_weight: 1.0,
        subsurface_color: Vec3::ONE,
        subsurface_radius: radius,
        subsurface_radius_scale: Vec3::ONE,
        subsurface_anisotropy: anisotropy,
        ..Material::default()
    }
}

#[test]
fn a_white_subsurface_sphere_vanishes_in_the_furnace() {
    // Light that enters is all scattered and leaves again; the interface reflects the rest. (The
    // sphere is about ten mean free paths across; on objects hundreds of paths across, walks that
    // reach the step bound are lost: 5 % of the light at 50 paths with forward scattering.)
    for (radius, g) in [(0.1f32, 0.0f32), (0.2, 0.6), (0.3, -0.3)] {
        let f = render(scenes::furnace(white(radius, g)).unwrap(), 32, 128, IntegratorSettings { max_depth: 24, ..IntegratorSettings::default() });
        let img = f.mean();
        let m = mean_rgb(&img);
        eprintln!("furnace radius {radius} anisotropy {g}: {m:?}");
        for c in m {
            assert!((c - 1.0).abs() < 0.02, "radius {radius} anisotropy {g}: mean {m:?}");
        }
        let brightest = img.iter().map(|p| p[1]).fold(0.0f32, f32::max);
        assert!(brightest < 1.3, "brightest {brightest}");
    }
    // A coloured one keeps less than all of the light, red most.
    let tinted = Material { subsurface_color: Vec3::new(0.8, 0.5, 0.2), ..white(0.1, 0.0) };
    let m = mean_rgb(&render(scenes::furnace(tinted).unwrap(), 24, 64, IntegratorSettings::default()).mean());
    assert!(m[0] < 0.97 && m[0] > m[1] && m[1] > m[2], "{m:?}");
}

/// A sphere of `material` on a grey floor under a rectangle light.
fn lit_sphere(material: Material) -> Scene {
    let mut b = SceneBuilder::new();
    let floor = b.add_material(Material::diffuse(Vec3::splat(0.5))).unwrap();
    b.add_mesh(&quad(Vec3::new(-4.0, 0.0, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0), Mat4::IDENTITY, floor).unwrap();
    let m = b.add_material(material).unwrap();
    b.add_mesh(&uv_sphere(Vec3::new(0.0, 0.6, 0.0), 0.6, 48, 24), Mat4::IDENTITY, m).unwrap();
    let lamp = b.add_material(Material::emitter(Vec3::splat(6.0))).unwrap();
    b.add_mesh(&quad(Vec3::new(-0.6, 2.5, -0.6), Vec3::X * 1.2, Vec3::Z * 1.2), Mat4::IDENTITY, lamp).unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.4, 3.2), target: Vec3::new(0.0, 0.6, 0.0), ..Camera::default() });
    b.build()
}

#[test]
fn light_through_the_exit_is_found_by_every_estimator() {
    // Next-event estimation at the exit and paths that leave and find the lamp themselves
    // estimate the same light.
    let material = Material { subsurface_color: Vec3::new(0.9, 0.6, 0.4), ..white(0.08, 0.3) };
    let run = |strategy| {
        mean_rgb(&render(lit_sphere(material.clone()), 32, 256, IntegratorSettings { strategy, max_depth: 6, ..IntegratorSettings::default() }).mean())
    };
    let (mis, light, bsdf) = (run(Strategy::Mis), run(Strategy::LightOnly), run(Strategy::BsdfOnly));
    eprintln!("MIS {mis:?}, light sampling {light:?}, BSDF sampling {bsdf:?}");
    for k in 0..3 {
        assert!((mis[k] - light[k]).abs() < 0.03 * mis[k], "light only: {light:?} against {mis:?}");
        assert!((mis[k] - bsdf[k]).abs() < 0.05 * mis[k], "BSDF only: {bsdf:?} against {mis:?}");
    }
    // Light passes: what leaves through a walk is diffuse.
    let f = render(lit_sphere(material), 16, 16, IntegratorSettings::default());
    for i in 0..f.sum.len() {
        for k in 0..3 {
            let parts = f.diffuse[i][k] + f.specular[i][k] + f.emission[i][k];
            assert!((parts - f.sum[i][k]).abs() <= 1e-3 * (1.0 + f.sum[i][k].abs()));
        }
    }
    assert!(mean_rgb(&f.mean_of(&f.diffuse))[0] > mean_rgb(&f.mean_of(&f.specular))[0]);
}

#[test]
fn light_comes_through_a_thin_translucent_wall() {
    // A lamp behind a thin wall: a matte wall is dark in front, a subsurface one glows.
    let front = |material: Material| {
        let mut b = SceneBuilder::new();
        let m = b.add_material(material).unwrap();
        b.add_mesh(&cuboid(Vec3::new(-1.0, -1.0, -0.02), Vec3::new(1.0, 1.0, 0.02)), Mat4::IDENTITY, m).unwrap();
        b.add_light(Light::Point { position: Vec3::new(0.0, 0.0, -1.0), intensity: Vec3::splat(10.0) }).unwrap();
        b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 3.0), target: Vec3::ZERO, fov_y: 20f32.to_radians(), ..Camera::default() });
        mean_rgb(&render(b.build(), 16, 32, IntegratorSettings::default()).mean())
    };
    let matte = front(Material::diffuse(Vec3::ONE));
    let glowing = front(Material { subsurface_color: Vec3::new(0.95, 0.7, 0.5), ..white(0.05, 0.0) });
    eprintln!("matte {matte:?}, translucent {glowing:?}");
    assert!(matte[0] < 1e-4, "{matte:?}");
    assert!(glowing[0] > 0.05 && glowing[0] > glowing[2], "{glowing:?}");
}

#[test]
fn walks_stay_bounded_on_open_meshes_and_hostile_settings() {
    // A single quad is no closed object: walks wander off and end at the step bound.
    let mut b = SceneBuilder::new();
    let m = b.add_material(white(0.01, 0.0)).unwrap();
    b.add_mesh(&quad(Vec3::new(-1.0, 0.0, -1.0), Vec3::Z * 2.0, Vec3::X * 2.0), Mat4::IDENTITY, m).unwrap();
    b.set_environment(Vec3::ONE);
    b.set_camera(Camera { eye: Vec3::new(0.0, 2.0, 2.0), target: Vec3::ZERO, ..Camera::default() });
    let f = render(b.build(), 8, 4, IntegratorSettings::default());
    assert!(f.mean().iter().flatten().all(|v| v.is_finite() && *v >= 0.0));
    // Settings that are not numbers, or out of range, render something finite.
    for bad in [f32::NAN, f32::INFINITY, -3.0, 1e30] {
        let hostile = Material {
            subsurface_weight: bad,
            subsurface_color: Vec3::splat(bad),
            subsurface_radius: bad,
            subsurface_radius_scale: Vec3::new(bad, 0.0, 1.0),
            subsurface_anisotropy: bad,
            ..Material::default()
        };
        let f = render(scenes::furnace(hostile).unwrap(), 8, 4, IntegratorSettings::default());
        assert!(f.mean().iter().flatten().all(|v| v.is_finite() && *v >= 0.0), "{bad}");
    }
    // A walk in empty space ends after its steps, as absorbed.
    let empty = SceneBuilder::new().build();
    let mut beta = Vec3A::ONE;
    let c = Coefficients::from_color(Vec3::ONE, 0.01, Vec3::ONE, 0.0);
    let mut sampler = Sampler::new(1, 0);
    assert!(walk(&empty, Vec3A::ZERO, Vec3A::Y, -Vec3A::Y, &c, 1.4, &mut sampler, &mut beta).is_none());
}
