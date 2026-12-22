//! Built-in scenes, made in code, for tests and benchmarks. None of them comes from another
//! renderer's sample files.

use std::sync::Arc;

use craft_texture::{Image, Kind};
use glam::{Mat4, Vec3};

use crate::camera::Camera;
use crate::hair::HairParams;
use crate::light::Light;
use crate::material::Material;
use crate::medium::{Field, Grid, Medium};
use crate::scene::{Scene, SceneBuilder, SceneError};
use crate::shapes::{MeshData, cuboid, quad, uv_sphere};
use crate::sky::Sky;

/// The Cornell box layout (Goral et al. 1984): a room with a red and a green wall, a small
/// ceiling light and two blocks. Sizes and colours here are our own round numbers.
pub fn cornell_box() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let white = b.add_material(Material::diffuse(Vec3::splat(0.73)))?;
    let red = b.add_material(Material::diffuse(Vec3::new(0.63, 0.065, 0.05)))?;
    let green = b.add_material(Material::diffuse(Vec3::new(0.14, 0.45, 0.09)))?;
    let light = b.add_material(Material::emitter(Vec3::new(17.0, 12.0, 4.0)))?;
    let id = Mat4::IDENTITY;
    let (x, y, z) = (Vec3::X * 2.0, Vec3::Y * 2.0, Vec3::Z * 2.0);
    let o = Vec3::new(-1.0, 0.0, -1.0);
    b.add_mesh(&quad(o, z, x), id, white)?; // floor
    b.add_mesh(&quad(o + y, x, z), id, white)?; // ceiling
    b.add_mesh(&quad(o, x, y), id, white)?; // back
    b.add_mesh(&quad(o, y, z), id, red)?; // left
    b.add_mesh(&quad(o + x, z, y), id, green)?; // right
    b.add_mesh(&quad(Vec3::new(-0.25, 1.998, -0.25), Vec3::X * 0.5, Vec3::Z * 0.5), id, light)?;
    let block = cuboid(Vec3::new(-0.3, 0.0, -0.3), Vec3::new(0.3, 1.0, 0.3));
    b.add_mesh(&block, Mat4::from_translation(Vec3::new(-0.35, 0.0, -0.3)) * Mat4::from_rotation_y(0.3) * Mat4::from_scale(Vec3::new(1.0, 1.2, 1.0)), white)?;
    b.add_mesh(&block, Mat4::from_translation(Vec3::new(0.35, 0.0, 0.3)) * Mat4::from_rotation_y(-0.3) * Mat4::from_scale(Vec3::new(1.0, 0.6, 1.0)), white)?;
    b.set_camera(Camera {
        eye: Vec3::new(0.0, 1.0, 4.6),
        target: Vec3::new(0.0, 1.0, 0.0),
        fov_y: 36f32.to_radians(),
        focus_distance: 4.6,
        ..Camera::default()
    });
    Ok(b.build())
}

/// A sphere of `material` inside uniform lighting of radiance 1: the furnace test. A surface that
/// reflects everything must look exactly as bright as its surroundings.
pub fn furnace(material: Material) -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let m = b.add_material(material)?;
    b.add_mesh(&uv_sphere(Vec3::ZERO, 1.0, 96, 48), Mat4::IDENTITY, m)?;
    b.set_environment(Vec3::ONE);
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: 30f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A row of spheres from rough to mirror-like metal and matte to glossy plastic on a ground
/// plane, lit by a small bright light and a large dim one: a multiple-importance-sampling
/// stress test (after the scene idea in Veach and Guibas 1995).
pub fn material_row() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let ground = b.add_material(Material { base_color: Vec3::splat(0.5), specular_roughness: 0.6, ..Material::default() })?;
    b.add_mesh(&quad(Vec3::new(-8.0, 0.0, -8.0), Vec3::Z * 16.0, Vec3::X * 16.0), Mat4::IDENTITY, ground)?;
    let sphere = uv_sphere(Vec3::ZERO, 0.5, 64, 32);
    for i in 0..5 {
        let t = i as f32 / 4.0;
        let metal = b.add_material(Material::metal(Vec3::new(0.95, 0.75, 0.4), 0.05 + 0.6 * t))?;
        let plastic =
            b.add_material(Material { base_color: Vec3::new(0.1 + 0.6 * t, 0.25, 0.7 - 0.5 * t), specular_roughness: 0.6 - 0.55 * t, ..Material::default() })?;
        let x = (i as f32 - 2.0) * 1.2;
        b.add_mesh(&sphere, Mat4::from_translation(Vec3::new(x, 0.5, -0.7)), metal)?;
        b.add_mesh(&sphere, Mat4::from_translation(Vec3::new(x, 0.5, 0.7)), plastic)?;
    }
    let small = b.add_material(Material::emitter(Vec3::splat(400.0)))?;
    let large = b.add_material(Material::emitter(Vec3::new(1.2, 1.5, 2.0)))?;
    b.add_mesh(&quad(Vec3::new(-0.1, 4.0, -0.1), Vec3::X * 0.2, Vec3::Z * 0.2), Mat4::IDENTITY, small)?;
    b.add_mesh(&quad(Vec3::new(-5.0, 2.0, -6.0), Vec3::X * 10.0, Vec3::Y * 4.0), Mat4::IDENTITY, large)?;
    b.set_environment(Vec3::splat(0.05));
    b.set_camera(Camera { eye: Vec3::new(0.0, 2.6, 6.5), target: Vec3::new(0.0, 0.4, 0.0), fov_y: 38f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// One sphere per layer of the surface model (clear and frosted glass, coloured glass with
/// absorption, a coated paint, brushed metal, cloth with fuzz, a thin-film soap skin, a bumpy
/// matte ball) on a checkered floor: the materials test scene.
pub fn showcase() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let checker =
        b.add_texture(Image::generate(64, 64, Kind::Color, |x, y| if (x / 8 + y / 8) % 2 == 0 { [0.75, 0.75, 0.75, 1.0] } else { [0.2, 0.22, 0.25, 1.0] }))?;
    let dimples = b.add_texture(Image::generate_uv(256, 128, Kind::Gray, |u, v| {
        let (x, y) = ((u * 24.0).fract() - 0.5, (v * 12.0).fract() - 0.5);
        [(1.0 - (x * x + y * y) * 6.0).max(0.0), 0.0, 0.0, 1.0]
    }))?;
    let floor = b.add_material(Material { base_color: Vec3::ONE, base_color_texture: Some(checker), specular_roughness: 0.5, ..Material::default() })?;
    let mut ground = quad(Vec3::new(-8.0, 0.0, -8.0), Vec3::Z * 16.0, Vec3::X * 16.0);
    if let Some(uvs) = &mut ground.uvs {
        for t in uvs.iter_mut() {
            *t = t.map(|uv| uv * 4.0);
        }
    }
    b.add_mesh(&ground, Mat4::IDENTITY, floor)?;
    let materials = [
        Material::glass(1.5, 0.0),
        Material::glass(1.5, 0.35),
        Material { transmission_color: Vec3::new(0.2, 0.7, 0.45), transmission_depth: 0.5, ..Material::glass(1.45, 0.0) },
        Material { base_color: Vec3::new(0.6, 0.02, 0.02), specular_roughness: 0.6, coat_weight: 1.0, coat_roughness: 0.03, ..Material::default() },
        Material { specular_roughness_anisotropy: 0.85, ..Material::metal(Vec3::new(0.95, 0.78, 0.45), 0.35) },
        Material {
            base_color: Vec3::new(0.15, 0.2, 0.55),
            specular_weight: 0.0,
            base_diffuse_roughness: 1.0,
            fuzz_weight: 1.0,
            fuzz_color: Vec3::new(0.7, 0.75, 1.0),
            fuzz_roughness: 0.4,
            ..Material::default()
        },
        Material {
            base_color: Vec3::splat(0.02),
            specular_roughness: 0.1,
            thin_film_weight: 1.0,
            thin_film_thickness: 0.45,
            thin_film_ior: 1.9,
            ..Material::default()
        },
        Material { base_color: Vec3::new(0.85, 0.6, 0.25), specular_roughness: 0.45, bump_texture: Some(dimples), bump_scale: -0.02, ..Material::default() },
    ];
    let sphere = uv_sphere(Vec3::ZERO, 0.5, 96, 48);
    for (i, m) in materials.into_iter().enumerate() {
        let id = b.add_material(m)?;
        let (col, row) = ((i % 4) as f32, (i / 4) as f32);
        b.add_mesh(&sphere, Mat4::from_translation(Vec3::new((col - 1.5) * 1.25, 0.5, row * 1.5 - 0.9)), id)?;
    }
    let key = b.add_material(Material::emitter(Vec3::new(30.0, 28.0, 25.0)))?;
    b.add_mesh(&quad(Vec3::new(-1.5, 5.0, 0.0), Vec3::X * 1.5, Vec3::Z * 1.5), Mat4::IDENTITY, key)?;
    b.set_environment(Vec3::new(0.35, 0.42, 0.55));
    b.set_camera(Camera { eye: Vec3::new(0.0, 3.2, 5.2), target: Vec3::new(0.0, 0.3, -0.2), fov_y: 38f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A room lit only through a small window by a low sun and the sky: nearly all light in the
/// picture has bounced at least once (the indirect-light benchmark).
pub fn interior() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let wall = b.add_material(Material::diffuse(Vec3::splat(0.7)))?;
    let floor = b.add_material(Material { base_color: Vec3::new(0.45, 0.3, 0.2), specular_roughness: 0.4, ..Material::default() })?;
    let id = Mat4::IDENTITY;
    // Room 6 × 3 × 5, open to nothing: six inward faces; the window is a gap in the +x wall.
    let (lo, hi) = (Vec3::new(-3.0, 0.0, -2.5), Vec3::new(3.0, 3.0, 2.5));
    let (x, y, z) = (Vec3::X * 6.0, Vec3::Y * 3.0, Vec3::Z * 5.0);
    b.add_mesh(&quad(lo, z, x), id, floor)?;
    b.add_mesh(&quad(lo + y, x, z), id, wall)?;
    b.add_mesh(&quad(lo, x, y), id, wall)?;
    b.add_mesh(&quad(lo + z, y, x), id, wall)?;
    b.add_mesh(&quad(lo, y, z), id, wall)?;
    // The +x wall in four pieces around a window 1.2 wide and 1 high.
    let px = Vec3::new(hi.x, 0.0, lo.z);
    b.add_mesh(&quad(px, Vec3::Z * 1.9, y), id, wall)?;
    b.add_mesh(&quad(px + Vec3::Z * 3.1, Vec3::Z * 1.9, y), id, wall)?;
    b.add_mesh(&quad(px + Vec3::Z * 1.9, Vec3::Z * 1.2, Vec3::Y * 1.2), id, wall)?;
    b.add_mesh(&quad(px + Vec3::Z * 1.9 + Vec3::Y * 2.2, Vec3::Z * 1.2, Vec3::Y * 0.8), id, wall)?;
    let table = b.add_material(Material { base_color: Vec3::new(0.2, 0.35, 0.6), specular_roughness: 0.25, coat_weight: 0.5, ..Material::default() })?;
    b.add_mesh(&cuboid(Vec3::new(-1.0, 0.0, -0.6), Vec3::new(0.6, 0.8, 0.6)), id, table)?;
    let ball = b.add_material(Material::metal(Vec3::new(0.9, 0.85, 0.7), 0.15))?;
    b.add_mesh(&uv_sphere(Vec3::new(-0.2, 1.1, 0.0), 0.3, 48, 24), id, ball)?;
    let sky = Sky { sun_direction: Vec3::new(1.0, 0.45, 0.15), ..Sky::default() };
    b.set_environment_map(sky.bake(256), 0.0);
    if let Some(sun) = sky.sun_light() {
        b.add_light(sun)?;
    }
    b.set_camera(Camera { eye: Vec3::new(-2.6, 1.6, 2.1), target: Vec3::new(0.6, 1.0, -0.3), fov_y: 55f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A street at night: 10,000 emissive triangles (windows and signs on rows of blocks) and 500
/// point and spot lights (the many-lights benchmark).
pub fn night_street() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let asphalt = b.add_material(Material { base_color: Vec3::splat(0.12), specular_roughness: 0.5, ..Material::default() })?;
    let concrete = b.add_material(Material::diffuse(Vec3::splat(0.4)))?;
    let id = Mat4::IDENTITY;
    b.add_mesh(&quad(Vec3::new(-60.0, 0.0, -8.0), Vec3::Z * 16.0, Vec3::X * 120.0), id, asphalt)?;
    let colours = [Vec3::new(1.0, 0.8, 0.5), Vec3::new(0.6, 0.8, 1.0), Vec3::new(1.0, 0.3, 0.2), Vec3::new(0.3, 1.0, 0.5)];
    let mut lamps = Vec::new();
    for c in colours {
        lamps.push(b.add_material(Material::emitter(c * 6.0))?);
    }
    // 50 blocks, each with 100 windows of two triangles on its street side.
    let mut k = 0u32;
    for side in [-1.0f32, 1.0] {
        for i in 0..25 {
            let x0 = i as f32 * 4.6 - 57.0;
            let height = 4.0 + ((i * 7 + if side > 0.0 { 3 } else { 0 }) % 5) as f32 * 1.5;
            let (z0, z1) = if side > 0.0 { (5.0, 8.0) } else { (-8.0, -5.0) };
            b.add_mesh(&cuboid(Vec3::new(x0, 0.0, z0), Vec3::new(x0 + 4.0, height, z1)), id, concrete)?;
            let face = if side > 0.0 { z0 - 0.01 } else { z1 + 0.01 };
            for w in 0..100 {
                let (col, row) = ((w % 10) as f32, (w / 10) as f32);
                let p = Vec3::new(x0 + 0.25 + col * 0.36, 0.6 + row * (height - 1.0) / 10.0, face);
                // Facing the street.
                let (e1, e2) = if side > 0.0 { (Vec3::Y * 0.2, Vec3::X * 0.22) } else { (Vec3::X * 0.22, Vec3::Y * 0.2) };
                k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b.add_mesh(&quad(p, e1, e2), id, lamps[(k >> 28) as usize % lamps.len()])?;
            }
        }
    }
    // 250 street lamps (spots pointing down) and 250 small coloured point lights.
    for i in 0..250 {
        let x = i as f32 * 0.46 - 57.0;
        let z = if i % 2 == 0 { -4.2 } else { 4.2 };
        b.add_light(Light::Spot { position: Vec3::new(x, 3.5, z), direction: -Vec3::Y, intensity: Vec3::new(4.0, 3.4, 2.4), cone_angle: 0.9, blend: 0.4 })?;
        b.add_light(Light::Point { position: Vec3::new(x + 0.2, 0.3, -z * 0.8), intensity: colours[i % colours.len()] * 0.15 })?;
    }
    b.set_environment(Vec3::new(0.002, 0.003, 0.006));
    b.set_camera(Camera { eye: Vec3::new(-20.0, 2.2, 0.5), target: Vec3::new(10.0, 2.5, 0.0), fov_y: 55f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A studio: a dome panorama (a soft gradient with two bright strips, made in code) and three
/// area lights on glossy, metal and coated objects.
pub fn studio() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let dome = Image::generate_uv(256, 128, Kind::Color, |u, v| {
        let strip = if (v > 0.18 && v < 0.3) && ((u > 0.1 && u < 0.3) || (u > 0.6 && u < 0.75)) { 12.0 } else { 0.0 };
        let base = 0.25 + 0.5 * (1.0 - v);
        [base * 0.9 + strip, base + strip, base * 1.15 + strip, 1.0]
    });
    b.set_environment_map(dome, 0.4);
    let id = Mat4::IDENTITY;
    let backdrop = b.add_material(Material { base_color: Vec3::splat(0.55), specular_roughness: 0.6, ..Material::default() })?;
    b.add_mesh(&quad(Vec3::new(-10.0, 0.0, -10.0), Vec3::Z * 20.0, Vec3::X * 20.0), id, backdrop)?;
    let materials = [
        Material { base_color: Vec3::new(0.75, 0.05, 0.05), specular_roughness: 0.5, coat_weight: 1.0, coat_roughness: 0.02, ..Material::default() },
        Material::metal(Vec3::new(0.95, 0.93, 0.88), 0.08),
        Material { base_color: Vec3::new(0.05, 0.2, 0.5), specular_roughness: 0.15, ..Material::default() },
        Material { specular_roughness_anisotropy: 0.7, ..Material::metal(Vec3::new(0.9, 0.6, 0.35), 0.3) },
    ];
    let sphere = uv_sphere(Vec3::ZERO, 0.6, 96, 48);
    for (i, m) in materials.into_iter().enumerate() {
        let mat = b.add_material(m)?;
        b.add_mesh(&sphere, Mat4::from_translation(Vec3::new((i as f32 - 1.5) * 1.5, 0.6, 0.0)), mat)?;
    }
    for (pos, size, radiance) in [
        (Vec3::new(-3.0, 3.0, 2.5), 1.6, Vec3::new(14.0, 13.0, 12.0)),
        (Vec3::new(3.5, 2.0, 1.5), 1.0, Vec3::new(5.0, 6.0, 8.0)),
        (Vec3::new(0.0, 4.0, -3.0), 2.0, Vec3::new(4.0, 4.0, 4.0)),
    ] {
        let light = b.add_material(Material::emitter(radiance))?;
        let dir = (Vec3::new(0.0, 0.6, 0.0) - pos).normalize();
        let u = dir.cross(Vec3::Y).normalize();
        let v = dir.cross(u);
        // `v × u` is `dir`: the front face looks at the objects.
        b.add_mesh(&quad(pos - (u + v) * (size * 0.5), v * size, u * size), id, light)?;
    }
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.8, 5.5), target: Vec3::new(0.0, 0.6, 0.0), fov_y: 36f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A repeatable value in `0..1` for a lattice point.
fn lattice(x: i32, y: i32, z: i32) -> f32 {
    let h = crate::sampler::hash_combine(crate::sampler::hash_combine(x as u32, y as u32), z as u32);
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Smooth noise in `0..1`: lattice values blended with a smooth step, four octaves (the
/// fractal sum of Perlin, "An Image Synthesizer", 1985, over value noise).
fn turbulence(p: Vec3) -> f32 {
    let (mut sum, mut scale, mut q) = (0.0, 0.5, p);
    for _ in 0..4 {
        let base = q.floor();
        let f = q - base;
        let f = f * f * (Vec3::splat(3.0) - 2.0 * f);
        let (x, y, z) = (base.x as i32, base.y as i32, base.z as i32);
        let corner = |dx: i32, dy: i32, dz: i32| lattice(x.wrapping_add(dx), y.wrapping_add(dy), z.wrapping_add(dz));
        let along_x = |dy: i32, dz: i32| corner(0, dy, dz) + (corner(1, dy, dz) - corner(0, dy, dz)) * f.x;
        let along_y = |dz: i32| along_x(0, dz) + (along_x(1, dz) - along_x(0, dz)) * f.y;
        sum += scale * (along_y(0) + (along_y(1) - along_y(0)) * f.z);
        scale *= 0.5;
        q = q * 2.03 + Vec3::splat(17.0);
    }
    sum / 0.9375
}

/// The fields of a small fire in a box one unit wide and two high, with its base in the middle
/// of the floor of the box: where it burns, how hot, and the smoke above it. Shapes and numbers
/// are our own; nothing is simulated.
fn fire_fields(resolution: u32) -> Result<(Field, Field, Field), SceneError> {
    let n = resolution.clamp(8, 256);
    let dims = [n, 2 * n, n];
    // Height above the base and distance from the axis, the axis swaying with height.
    let place = |i: u32, j: u32, k: u32| {
        let p = (Vec3::new(i as f32, j as f32, k as f32) + 0.5) / n as f32 - Vec3::new(0.5, 0.0, 0.5);
        let sway = Vec3::new(turbulence(Vec3::new(p.y * 3.0, 1.5, 0.0)) - 0.5, 0.0, turbulence(Vec3::new(4.5, p.y * 3.0, 2.5)) - 0.5) * (0.25 * p.y);
        let r = Vec3::new(p.x - sway.x, 0.0, p.z - sway.z).length();
        (p, r)
    };
    // Tongues of flame: a cone that narrows upwards, its edge broken up by noise that rises.
    let burning = |i: u32, j: u32, k: u32| {
        let (p, r) = place(i, j, k);
        let height = 0.75 + 0.2 * turbulence(Vec3::new(p.x * 9.0, 3.5, p.z * 9.0));
        if p.y >= height {
            return 0.0;
        }
        let radius = 0.2 * (1.0 - p.y / height).powf(0.7) + 0.02;
        let edge = 0.55 + 0.9 * turbulence(Vec3::new(p.x * 11.0, p.y * 6.0 - 2.0, p.z * 11.0));
        (1.0 - r / (radius * edge)).clamp(0.0, 1.0)
    };
    let flame = Grid::from_fn(dims, |i, j, k| burning(i, j, k).powf(0.6))?;
    // Hottest in the core near the base, cooling towards the tips and the edge.
    let temperature = Grid::from_fn(dims, |i, j, k| {
        let core = burning(i, j, k);
        if core <= 0.0 { 0.0 } else { 1150.0 + 800.0 * core * (1.0 - 0.5 * place(i, j, k).0.y) }
    })?;
    // Smoke starts above the flame and spreads as it rises.
    let smoke = Grid::from_fn(dims, |i, j, k| {
        let (p, r) = place(i, j, k);
        if p.y < 0.45 {
            return 0.0;
        }
        let radius = 0.07 + 0.2 * (p.y - 0.45);
        let wisps = turbulence(Vec3::new(p.x * 7.0, p.y * 4.0, p.z * 7.0));
        let column = (1.0 - r / radius).clamp(0.0, 1.0) * ((p.y - 0.45) / 0.3).min(1.0) * ((2.0 - p.y) / 0.4).clamp(0.0, 1.0);
        (column * (wisps * 2.2 - 0.5)).max(0.0)
    })?;
    Ok((Field::Grid(Arc::new(flame)), Field::Grid(Arc::new(temperature)), Field::Grid(Arc::new(smoke))))
}

/// A camp fire at dusk: logs on the ground, flames coloured by their temperature and a column of
/// smoke, lit by the fire and a dim sky. `resolution` is the number of voxels across the fire.
pub fn campfire(resolution: u32) -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    b.set_environment(Vec3::new(0.012, 0.016, 0.03));
    let ground = b.add_material(Material { base_color: Vec3::new(0.32, 0.27, 0.2), specular_roughness: 0.9, ..Material::default() })?;
    let wood = b.add_material(Material { base_color: Vec3::new(0.18, 0.1, 0.05), specular_roughness: 0.8, ..Material::default() })?;
    let stone = b.add_material(Material { base_color: Vec3::splat(0.35), specular_roughness: 0.7, ..Material::default() })?;
    b.add_mesh(&quad(Vec3::new(-20.0, 0.0, -20.0), Vec3::Z * 40.0, Vec3::X * 40.0), Mat4::IDENTITY, ground)?;
    let log = cuboid(Vec3::new(-0.45, 0.0, -0.06), Vec3::new(0.45, 0.12, 0.06));
    for i in 0..5 {
        let turn = Mat4::from_rotation_y(i as f32 * 1.256) * Mat4::from_rotation_z(0.22);
        b.add_mesh(&log, Mat4::from_translation(Vec3::new(0.0, 0.01, 0.0)) * turn, wood)?;
    }
    let rock = uv_sphere(Vec3::ZERO, 0.16, 24, 12);
    for i in 0..9 {
        let a = i as f32 * 0.698;
        let squash = Mat4::from_scale(Vec3::new(1.0, 0.6 + 0.3 * lattice(i, 1, 0), 0.8 + 0.4 * lattice(i, 2, 0)));
        b.add_mesh(&rock, Mat4::from_translation(Vec3::new(a.cos() * 0.75, 0.07, a.sin() * 0.75)) * squash, stone)?;
    }
    let (flame, temperature, smoke) = fire_fields(resolution)?;
    let fire_box = Mat4::from_translation(Vec3::new(-0.6, 0.05, -0.6)) * Mat4::from_scale(Vec3::new(1.2, 2.4, 1.2));
    // The flames: glowing gas with a little soot in it.
    b.add_medium(&Medium {
        placement: fire_box,
        density: flame.clone(),
        absorption: Vec3::splat(0.6),
        scattering: Vec3::splat(0.2),
        anisotropy: 0.0,
        emission: Vec3::splat(40.0),
        flame,
        temperature: Some(temperature),
        blackbody_reference: 1700.0,
        sampled: false,
        detail: None,
    })?;
    // The smoke: dark, and scattering a little more blue than red as fine soot does.
    b.add_medium(&Medium {
        placement: fire_box,
        density: smoke,
        absorption: Vec3::splat(5.0),
        scattering: Vec3::new(5.0, 5.5, 6.5),
        anisotropy: 0.3,
        ..Medium::in_box(Vec3::ZERO, Vec3::ONE)
    })?;
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.1, 4.2), target: Vec3::new(0.0, 0.9, 0.0), fov_y: 36f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// The Cornell box filled with a thin mist, so the light's cone and the blocks' shadows show in
/// the air.
pub fn misty_box() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let white = b.add_material(Material::diffuse(Vec3::splat(0.73)))?;
    let red = b.add_material(Material::diffuse(Vec3::new(0.63, 0.065, 0.05)))?;
    let green = b.add_material(Material::diffuse(Vec3::new(0.14, 0.45, 0.09)))?;
    let light = b.add_material(Material::emitter(Vec3::new(34.0, 24.0, 8.0)))?;
    let shade = b.add_material(Material::diffuse(Vec3::splat(0.05)))?;
    let id = Mat4::IDENTITY;
    let (x, y, z) = (Vec3::X * 2.0, Vec3::Y * 2.0, Vec3::Z * 2.0);
    let o = Vec3::new(-1.0, 0.0, -1.0);
    b.add_mesh(&quad(o, z, x), id, white)?;
    b.add_mesh(&quad(o + y, x, z), id, white)?;
    b.add_mesh(&quad(o, x, y), id, white)?;
    b.add_mesh(&quad(o, y, z), id, red)?;
    b.add_mesh(&quad(o + x, z, y), id, green)?;
    b.add_mesh(&quad(Vec3::new(-0.25, 1.998, -0.25), Vec3::X * 0.5, Vec3::Z * 0.5), id, light)?;
    // A shade around the light narrows it to a cone.
    for (corner, along) in [
        (Vec3::new(-0.3, 1.6, -0.3), Vec3::X),
        (Vec3::new(0.3, 1.6, 0.3), -Vec3::X),
        (Vec3::new(0.3, 1.6, -0.3), Vec3::Z),
        (Vec3::new(-0.3, 1.6, 0.3), -Vec3::Z),
    ] {
        b.add_mesh(&quad(corner, along * 0.6, Vec3::Y * 0.4), id, shade)?;
    }
    let ball = b.add_material(Material { transmission_weight: 1.0, specular_roughness: 0.0, ..Material::default() })?;
    b.add_mesh(&uv_sphere(Vec3::new(0.35, 0.35, 0.3), 0.35, 64, 32), id, ball)?;
    let block = cuboid(Vec3::new(-0.3, 0.0, -0.3), Vec3::new(0.3, 1.0, 0.3));
    b.add_mesh(&block, Mat4::from_translation(Vec3::new(-0.35, 0.0, -0.3)) * Mat4::from_rotation_y(0.3) * Mat4::from_scale(Vec3::new(1.0, 1.2, 1.0)), white)?;
    b.add_medium(&Medium { scattering: Vec3::splat(0.35), anisotropy: 0.2, ..Medium::in_box(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0)) })?;
    b.set_camera(Camera {
        eye: Vec3::new(0.0, 1.0, 4.6),
        target: Vec3::new(0.0, 1.0, 0.0),
        fov_y: 36f32.to_radians(),
        focus_distance: 4.6,
        ..Camera::default()
    });
    Ok(b.build())
}

/// A ball of brown fur on a grey floor, lit by a sun, a warm point light and a pale sky: fibres
/// that shadow the floor and each other, seen with the floor's light bouncing back into them.
/// The hair test scene (`strands` strands of six points).
pub fn fur(strands: usize) -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let floor = b.add_material(Material::diffuse(Vec3::splat(0.6)))?;
    b.add_mesh(&quad(Vec3::new(-4.0, 0.0, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0), Mat4::IDENTITY, floor)?;
    let skin = b.add_material(Material::diffuse(Vec3::new(0.35, 0.22, 0.15)))?;
    let centre = Vec3::new(0.0, 1.0, 0.0);
    b.add_mesh(&uv_sphere(centre, 0.7, 32, 16), Mat4::IDENTITY, skin)?;
    // Strands spread evenly over the sphere (a Fibonacci lattice), each with its own curl.
    let pps = 6;
    let mut points = Vec::with_capacity(strands.saturating_mul(pps));
    let hash = |i: usize, k: u32| {
        ((i as u32).wrapping_mul(2_654_435_761).wrapping_add(k.wrapping_mul(0x9e37_79b9)).wrapping_mul(0x85eb_ca6b) >> 8) as f32 / 16_777_216.0
    };
    for i in 0..strands {
        let z = 1.0 - 2.0 * (i as f32 + 0.5) / strands as f32;
        let phi = i as f32 * 2.399_963;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let dir = Vec3::new(r * phi.cos(), z, r * phi.sin());
        let curl = Vec3::new(hash(i, 2) - 0.5, hash(i, 3) - 0.5, hash(i, 4) - 0.5) * 0.6 - Vec3::Y * 0.25;
        let length = 0.35 * (0.8 + 0.4 * hash(i, 1));
        for k in 0..pps {
            let t = k as f32 / (pps - 1) as f32;
            points.push(centre + dir * (0.69 + length * t) + curl * (t * t * length));
        }
    }
    let radii: Vec<f32> = (0..points.len()).map(|i| 0.006 * (1.0 - 0.6 * (i % pps) as f32 / (pps - 1) as f32)).collect();
    b.add_curves(&points, &radii, pps, HairParams::from_color(glam::Vec3A::new(0.45, 0.28, 0.15), 0.35))?;
    b.add_light(Light::Sun { direction: Vec3::new(0.5, 0.8, 0.35), irradiance: Vec3::new(2.4, 2.2, 1.9), angular_radius: 0.02 })?;
    b.add_light(Light::Point { position: Vec3::new(-2.0, 2.5, 2.0), intensity: Vec3::new(6.0, 4.5, 3.0) })?;
    b.set_environment(Vec3::new(0.25, 0.3, 0.4));
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.5, 4.5), target: Vec3::new(0.0, 0.9, 0.0), fov_y: 34f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A pool of water on a tiled floor in sunlight: a closed slab of water whose top carries small
/// waves (so the floor shows caustics), seen at an angle so both the refracted floor and the
/// depth tint read, beside a glass of water. The water test scene.
pub fn water() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let tiles =
        b.add_texture(Image::generate(64, 64, Kind::Color, |x, y| if x % 16 == 0 || y % 16 == 0 { [0.25, 0.27, 0.3, 1.0] } else { [0.85, 0.88, 0.9, 1.0] }))?;
    let floor = b.add_material(Material { base_color: Vec3::ONE, base_color_texture: Some(tiles), specular_roughness: 0.6, ..Material::default() })?;
    let mut ground = quad(Vec3::new(-6.0, 0.0, -6.0), Vec3::Z * 12.0, Vec3::X * 12.0);
    if let Some(uvs) = &mut ground.uvs {
        for t in uvs.iter_mut() {
            *t = t.map(|uv| uv * 6.0);
        }
    }
    b.add_mesh(&ground, Mat4::IDENTITY, floor)?;
    let water = b.add_material(Material {
        base_color: Vec3::ONE,
        specular_roughness: 0.0,
        transmission_color: Vec3::new(0.65, 0.94, 0.97),
        transmission_depth: 1.0,
        ..Material::glass(1.333, 0.0)
    })?;
    b.add_mesh(&wavy_slab(Vec3::new(-2.5, 0.001, -2.5), Vec3::new(2.5, 0.8, 1.0), 64), Mat4::IDENTITY, water)?;
    // A glass with water in it: the glass wall, and the water filling most of it.
    let glass = b.add_material(Material::glass(1.5, 0.0))?;
    b.add_mesh(&cuboid(Vec3::new(1.35, 0.0, 1.55), Vec3::new(2.05, 1.2, 2.25)), Mat4::IDENTITY, glass)?;
    b.add_mesh(&cuboid(Vec3::new(1.4, 0.05, 1.6), Vec3::new(2.0, 0.85, 2.2)), Mat4::IDENTITY, water)?;
    b.add_light(Light::Sun { direction: Vec3::new(0.4, 1.0, 0.3).normalize(), irradiance: Vec3::new(3.2, 3.0, 2.7), angular_radius: 0.01 })?;
    b.set_environment(Vec3::new(0.35, 0.45, 0.6));
    b.set_camera(Camera { eye: Vec3::new(0.5, 3.4, 5.6), target: Vec3::new(0.0, 0.2, 0.0), fov_y: 42f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// Three translucent spheres on a grey floor under a rectangle lamp, with a dim sky: a white one
/// that scatters far (light glows through it), a reddish one whose red travels furthest (as in
/// skin) and a green one with forward scattering. The subsurface test scene.
pub fn subsurface() -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let floor = b.add_material(Material { base_color: Vec3::splat(0.45), specular_roughness: 0.7, ..Material::default() })?;
    b.add_mesh(&quad(Vec3::new(-5.0, 0.0, -5.0), Vec3::Z * 10.0, Vec3::X * 10.0), Mat4::IDENTITY, floor)?;
    let translucent = |color: Vec3, radius: f32, scale: Vec3, anisotropy: f32| Material {
        base_color: color,
        specular_roughness: 0.35,
        specular_ior: 1.4,
        subsurface_weight: 1.0,
        subsurface_color: color,
        subsurface_radius: radius,
        subsurface_radius_scale: scale,
        subsurface_anisotropy: anisotropy,
        ..Material::default()
    };
    let sphere = uv_sphere(Vec3::ZERO, 0.5, 64, 32);
    for (x, m) in [
        (-1.15, translucent(Vec3::new(0.93, 0.92, 0.9), 0.25, Vec3::new(1.0, 0.9, 0.8), 0.0)),
        (0.0, translucent(Vec3::new(0.85, 0.55, 0.45), 0.12, Vec3::new(1.0, 0.45, 0.25), 0.0)),
        (1.15, translucent(Vec3::new(0.45, 0.8, 0.55), 0.08, Vec3::ONE, 0.6)),
    ] {
        let id = b.add_material(m)?;
        b.add_mesh(&sphere, Mat4::from_translation(Vec3::new(x, 0.5, 0.0)), id)?;
    }
    let lamp = b.add_material(Material::emitter(Vec3::splat(8.0)))?;
    b.add_mesh(&quad(Vec3::new(-0.75, 2.6, -1.4), Vec3::X * 1.5, Vec3::Z * 0.8), Mat4::IDENTITY, lamp)?;
    b.set_environment(Vec3::new(0.05, 0.06, 0.08));
    b.set_camera(Camera { eye: Vec3::new(0.0, 1.3, 3.6), target: Vec3::new(0.0, 0.45, 0.0), fov_y: 40f32.to_radians(), ..Camera::default() });
    Ok(b.build())
}

/// A closed box from `min` to `max` whose top is a grid of `n` × `n` cells displaced by small
/// waves; every face points outwards.
pub(crate) fn wavy_slab(min: Vec3, max: Vec3, n: u32) -> MeshData {
    let n = n.clamp(1, 512);
    let wave = |x: f32, z: f32| 0.025 * ((x * 3.1).sin() + (z * 2.3 + x * 0.7).sin() + 0.5 * (x * 7.3 - z * 5.9).sin());
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    let at = |i: u32, j: u32| (min.x + (max.x - min.x) * i as f32 / n as f32, min.z + (max.z - min.z) * j as f32 / n as f32);
    // Top grid, then bottom grid, (n + 1)² points each.
    for y_top in [true, false] {
        for j in 0..=n {
            for i in 0..=n {
                let (x, z) = at(i, j);
                positions.push(Vec3::new(x, if y_top { max.y + wave(x, z) } else { min.y }, z));
            }
        }
    }
    let row = n + 1;
    let bottom = row * row;
    for j in 0..n {
        for i in 0..n {
            let a = j * row + i;
            let (b2, c, d) = (a + 1, a + row, a + row + 1);
            // Top faces up (+y), bottom faces down.
            indices.push([a, c, b2]);
            indices.push([b2, c, d]);
            indices.push([bottom + a, bottom + b2, bottom + c]);
            indices.push([bottom + b2, bottom + d, bottom + c]);
        }
    }
    // Sides: join the top and bottom rims.
    let mut side = |p: u32, q: u32| {
        indices.push([p, bottom + p, q]);
        indices.push([q, bottom + p, bottom + q]);
    };
    for i in 0..n {
        side(i + 1, i); // z = min, facing -z
        side(n * row + i, n * row + i + 1); // z = max, facing +z
        side(i * row, (i + 1) * row); // x = min, facing -x
        side((i + 1) * row + n, i * row + n); // x = max, facing +x
    }
    MeshData { positions, indices, normals: None, uvs: None }
}

/// A field of `count` clones on a floor: spheres and cubes turned, scaled (some mirrored) and
/// coloured four ways (glossy, normal-mapped, cut-out, and every 97th one glowing), each clone
/// moving since the previous frame. With `instanced` each mesh is added once and placed by
/// instances ([`SceneBuilder::add_instance`]); without, every clone is a copy. The two render the
/// same image.
pub fn clone_field(count: usize, instanced: bool) -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let floor = b.add_material(Material::diffuse(Vec3::splat(0.5)))?;
    let waves = b.add_texture(Image::generate_uv(32, 32, Kind::Color, |u, v| {
        let (x, y) = ((u * 31.0).sin() * 0.5, (v * 23.0).cos() * 0.5);
        [x * 0.5 + 0.5, y * 0.5 + 0.5, 0.8, 1.0]
    }))?;
    let holes = b.add_texture(Image::generate(16, 16, Kind::Color, |x, y| [0.9, 0.8, 0.2, if (x / 4 + y / 4) % 2 == 0 { 1.0 } else { 0.0 }]))?;
    let materials = [
        b.add_material(Material { specular_roughness: 0.25, ..Material::diffuse(Vec3::new(0.8, 0.15, 0.1)) })?,
        b.add_material(Material { normal_texture: Some(waves), normal_scale: 1.0, ..Material::diffuse(Vec3::new(0.2, 0.3, 0.8)) })?,
        b.add_material(Material { base_color_texture: Some(holes), opacity_texture: Some(holes), ..Material::diffuse(Vec3::ONE) })?,
    ];
    let glow = b.add_material(Material::emitter(Vec3::new(4.0, 3.0, 2.0)))?;
    let side = (count as f64).sqrt().ceil().max(1.0) as usize;
    let extent = side as f32 * 1.2;
    b.add_mesh(&quad(Vec3::new(-1.0, 0.0, -1.0), Vec3::Z * (extent + 2.0), Vec3::X * (extent + 2.0)), Mat4::IDENTITY, floor)?;
    let shapes = [uv_sphere(Vec3::ZERO, 0.5, 16, 8), cuboid(Vec3::splat(-0.4), Vec3::splat(0.4))];
    let handles = if instanced { Some([b.add_shared_mesh(&shapes[0])?, b.add_shared_mesh(&shapes[1])?]) } else { None };
    for k in 0..count {
        let (x, z) = ((k % side) as f32 * 1.2, (k / side) as f32 * 1.2);
        let s = 0.6 + (k % 5) as f32 * 0.1;
        let scale = if k % 7 == 3 { Vec3::new(-s, s * 0.8, s) } else { Vec3::new(s, s * 0.8, s) };
        let m = Mat4::from_translation(Vec3::new(x, 0.5, z)) * Mat4::from_rotation_y(k as f32 * 0.7) * Mat4::from_rotation_x(0.3) * Mat4::from_scale(scale);
        let material = if k % 97 == 50 { glow } else { materials[k % 3] };
        let shape = (k / 3) % 2;
        let object = match handles {
            Some(h) => b.add_instance(h[shape], m, material)?,
            None => b.add_mesh(&shapes[shape], m, material)?,
        };
        b.set_object_motion(object, Mat4::from_translation(Vec3::new(0.05 * (k % 3) as f32, 0.0, -0.04)));
    }
    b.set_environment(Vec3::new(0.3, 0.35, 0.45));
    b.add_light(Light::Sun { direction: Vec3::new(-0.4, -1.0, -0.3), irradiance: Vec3::splat(2.0), angular_radius: 0.02 })?;
    let centre = Vec3::new(extent * 0.5, 0.0, extent * 0.5);
    b.set_camera(Camera {
        eye: centre + Vec3::new(0.0, extent * 0.6 + 2.0, extent * 0.7 + 3.0),
        target: centre,
        fov_y: 50f32.to_radians(),
        ..Camera::default()
    });
    Ok(b.build())
}

/// The benchmark scenes by name, each isolating one difficulty of light transport.
pub const BENCHMARKS: &[&str] = &["cornell", "materials", "interior", "night-street", "studio", "showcase"];

/// A built-in scene by name.
pub fn by_name(name: &str) -> Option<Result<Scene, SceneError>> {
    Some(match name {
        "cornell" => cornell_box(),
        "materials" => material_row(),
        "showcase" => showcase(),
        "interior" => interior(),
        "night-street" => night_street(),
        "studio" => studio(),
        "water" => water(),
        "furnace" => furnace(Material::metal(Vec3::ONE, 0.5)),
        "campfire" => campfire(64),
        "mist" => misty_box(),
        "fur" => fur(20_000),
        "subsurface" => subsurface(),
        _ => return None,
    })
}

/// A stage for per-object visibility, holdouts and the object-ID image, seen by an orthographic
/// camera looking down −z over x and y in −2..2. The objects, in the order
/// [`SceneBuilder::add_mesh`] numbers them:
/// 0. a red box (x −1.6..−1.0, y 0.2..1.2);
/// 1. a mirror tilted 45° (x 0.5..1.5, y 0..1.4) that shows the box's side;
/// 2. a green card (x −0.5..0.5, y −1.5..−0.7) in front of
/// 3. a white wall (y −2..−0.2), on which the card's shadow falls at x −1..0.
///
/// A dim sky and a sun from the upper right (+x, +z) light it. `visibility` and `ids`, when
/// given, are set for the four objects.
pub fn visibility_stage(visibility: Option<[crate::scene::ObjectVisibility; 4]>, ids: Option<[u32; 4]>) -> Result<Scene, SceneError> {
    visibility_stage_with(visibility, ids, false)
}

/// [`visibility_stage`] with the box and the card drawn as instances of shared meshes (moved
/// into place by their transforms), so visibility and IDs must follow the instance's object.
pub fn visibility_stage_instanced(visibility: Option<[crate::scene::ObjectVisibility; 4]>, ids: Option<[u32; 4]>) -> Result<Scene, SceneError> {
    visibility_stage_with(visibility, ids, true)
}

fn visibility_stage_with(visibility: Option<[crate::scene::ObjectVisibility; 4]>, ids: Option<[u32; 4]>, instanced: bool) -> Result<Scene, SceneError> {
    let mut b = SceneBuilder::new();
    let red = b.add_material(Material::diffuse(Vec3::new(0.9, 0.02, 0.02)))?;
    let mirror = b.add_material(Material::metal(Vec3::ONE, 0.0))?;
    let green = b.add_material(Material::diffuse(Vec3::new(0.05, 0.7, 0.05)))?;
    let white = b.add_material(Material::diffuse(Vec3::splat(0.8)))?;
    let id = Mat4::IDENTITY;
    let objects = if instanced {
        // The same box and card, stored about the origin and moved into place.
        let (box_at, card_at) = (Vec3::new(-1.3, 0.7, 0.0), Vec3::new(-0.5, -1.5, 0.0));
        let box_mesh = b.add_shared_mesh(&cuboid(Vec3::new(-1.6, 0.2, -0.5) - box_at, Vec3::new(-1.0, 1.2, 0.5) - box_at))?;
        let card_mesh = b.add_shared_mesh(&quad(Vec3::ZERO, Vec3::X, Vec3::Y * 0.8))?;
        [
            b.add_instance(box_mesh, Mat4::from_translation(box_at), red)?,
            b.add_mesh(&quad(Vec3::new(0.5, 0.0, -0.5), Vec3::new(1.0, 0.0, 1.0), Vec3::new(0.0, 1.4, 0.0)), id, mirror)?,
            b.add_instance(card_mesh, Mat4::from_translation(card_at), green)?,
            b.add_mesh(&quad(Vec3::new(-2.0, -2.0, -1.0), Vec3::X * 4.0, Vec3::Y * 1.8), id, white)?,
        ]
    } else {
        [
            b.add_mesh(&cuboid(Vec3::new(-1.6, 0.2, -0.5), Vec3::new(-1.0, 1.2, 0.5)), id, red)?,
            b.add_mesh(&quad(Vec3::new(0.5, 0.0, -0.5), Vec3::new(1.0, 0.0, 1.0), Vec3::new(0.0, 1.4, 0.0)), id, mirror)?,
            b.add_mesh(&quad(Vec3::new(-0.5, -1.5, 0.0), Vec3::X, Vec3::Y * 0.8), id, green)?,
            b.add_mesh(&quad(Vec3::new(-2.0, -2.0, -1.0), Vec3::X * 4.0, Vec3::Y * 1.8), id, white)?,
        ]
    };
    b.add_light(Light::Directional { direction: Vec3::new(0.5, 0.0, 1.0), irradiance: Vec3::splat(3.0) })?;
    b.set_environment(Vec3::splat(0.2));
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, up: Vec3::Y, ortho_height: Some(4.0), ..Camera::default() });
    for (k, o) in objects.iter().enumerate() {
        if let Some(v) = visibility.as_ref().and_then(|v| v.get(k)) {
            b.set_object_visibility(*o, *v);
        }
        if let Some(i) = ids.as_ref().and_then(|i| i.get(k)) {
            b.set_object_id(*o, *i);
        }
    }
    Ok(b.build())
}
