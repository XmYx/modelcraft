//! Image maps seen small (mip levels chosen from ray cones) and maps projected along the world
//! axes (triplanar), on the CPU.

use std::sync::Arc;

use craft_render_bvh::Ray;
use craft_texture::{Image, Kind};
use glam::{Mat4, Vec2, Vec3, Vec3A};

use crate::camera::{Camera, RayCone};
use crate::integrator::IntegratorSettings;
use crate::material::{MapFilter, MapPoint, MapProjection, MapSampling, Material, map_lod, triplanar_uvs, triplanar_weights};
use crate::render::{Film, RenderSettings, render_image};
use crate::scene::{Scene, SceneBuilder};
use crate::shapes::{cuboid, quad};

/// A checker of single texels: black and white, so its mean is 0.5.
fn checker(side: u32) -> Image {
    Image::generate(side, side, Kind::Color, |x, y| if (x + y) % 2 == 0 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] })
}

/// A 2 × 2 square of the checker, facing a camera at `distance` that sees it 16 pixels wide.
fn checker_wall(texture: Image, filter: MapFilter, distance: f32) -> Scene {
    let mut b = SceneBuilder::new();
    let tex = b.add_texture(texture).unwrap();
    let m = b
        .add_material(Material {
            base_color: Vec3::ONE,
            base_color_texture: Some(tex),
            specular_weight: 0.0,
            map_sampling: MapSampling { filter, ..MapSampling::default() },
            ..Material::default()
        })
        .unwrap();
    b.add_mesh(&quad(Vec3::new(-1.0, -1.0, 0.0), Vec3::X * 2.0, Vec3::Y * 2.0), Mat4::IDENTITY, m).unwrap();
    b.set_environment(Vec3::ONE);
    // A field of view whose half height at `distance` is 1.003: the square fills the picture.
    let fov_y = 2.0 * (1.003 / distance).atan();
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, distance), target: Vec3::ZERO, fov_y, ..Camera::default() });
    b.build()
}

fn render(scene: Scene, spp: u32) -> Film {
    render_image(
        Arc::new(scene),
        RenderSettings { width: 16, height: 16, seed: 3, integrator: IntegratorSettings::default(), ..RenderSettings::default() },
        spp,
    )
    .unwrap()
}

/// Mean and variance of the first channel of the base-colour feature over the 12 × 12 pixels in
/// the middle of a 16 × 16 film.
fn albedo_stats(f: &Film) -> (f64, f64) {
    let albedo = f.mean_of(&f.albedo);
    let picked: Vec<f64> = (2..14).flat_map(|y| (2..14).map(move |x| y * 16 + x)).filter_map(|i| albedo.get(i)).map(|p| f64::from(p[0])).collect();
    let n = picked.len() as f64;
    let mean = picked.iter().sum::<f64>() / n;
    (mean, picked.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n)
}

#[test]
fn a_minified_checker_reads_grey_from_its_mip_levels_without_aliasing() {
    // 256 texels across 16 pixels: each pixel covers 16 × 16 texels (level 4).
    let (mip_mean, mip_var) = albedo_stats(&render(checker_wall(checker(256), MapFilter::Mipmapped, 10.0), 1));
    let (bil_mean, bil_var) = albedo_stats(&render(checker_wall(checker(256), MapFilter::Bilinear, 10.0), 1));
    eprintln!("mipmapped: mean {mip_mean:.4} variance {mip_var:.6}; bilinear: mean {bil_mean:.4} variance {bil_var:.6}");
    assert!((mip_mean - 0.5).abs() < 0.02, "the mip levels average the checker to grey: {mip_mean}");
    assert!(mip_var < 1e-4, "one sample per pixel gives the same grey everywhere: {mip_var}");
    assert!(bil_var > 0.01, "the full-size checker aliases: {bil_var}");
    assert!(mip_var * 50.0 < bil_var, "mip filtering removes the aliasing: {mip_var} against {bil_var}");
}

#[test]
fn a_magnified_map_renders_as_it_did_before_mip_levels() {
    // 8 texels across the square seen 16 pixels wide: magnified, so level 0 only.
    let ramp = || Image::generate(8, 8, Kind::Color, |x, y| [x as f32 / 7.0, y as f32 / 7.0, 0.5, 1.0]);
    let mip = render(checker_wall(ramp(), MapFilter::Mipmapped, 10.0), 4);
    let plain = render(checker_wall(ramp(), MapFilter::Bilinear, 10.0), 4);
    assert_eq!(mip.sum, plain.sum, "the picture is the same");
    assert_eq!(mip.albedo, plain.albedo);
}

#[test]
fn mip_chains_share_level_0_and_add_at_most_a_third() {
    let mut b = SceneBuilder::new();
    let tex = b.add_texture(Image::generate(300, 200, Kind::Color, |x, _| [x as f32, 0.0, 0.0, 1.0])).unwrap();
    let bilinear = b.add_texture(checker(64)).unwrap();
    b.add_material(Material { base_color_texture: Some(tex), ..Material::default() }).unwrap();
    b.add_material(Material {
        base_color_texture: Some(bilinear),
        map_sampling: MapSampling { filter: MapFilter::Bilinear, ..MapSampling::default() },
        ..Material::default()
    })
    .unwrap();
    let scene = b.build();
    let Some(Some(chain)) = scene.texture_mips.first() else { panic!("the mipmapped map has a chain") };
    assert!(Arc::ptr_eq(chain.levels()[0].shared_data(), scene.textures[0].shared_data()), "level 0 is the image itself");
    let extra: usize = chain.levels().iter().skip(1).map(|l| l.data().len()).sum();
    assert!(extra * 3 <= scene.textures[0].data().len(), "{extra} floats over {}", scene.textures[0].data().len());
    assert_eq!(chain.levels().last().map(|l| (l.width(), l.height())), Some((1, 1)));
    assert!(matches!(scene.texture_mips.get(1), Some(None)), "a map read at full size has no chain");
}

#[test]
fn ray_cones_widen_with_distance_and_bounces() {
    let cam = Camera { eye: Vec3::new(0.0, 0.0, 10.0), target: Vec3::ZERO, fov_y: 0.2, ..Camera::default() }.prepare(1.0);
    let cone = cam.pixel_cone(16);
    assert_eq!(cone.width, 0.0);
    assert!((cone.spread - 2.0 * 0.1f32.tan() / 16.0).abs() < 1e-6);
    assert!((cone.footprint(10.0, 1.0) - 10.0 * cone.spread).abs() < 1e-6);
    assert!(cone.footprint(10.0, 0.0) <= 10.0 * cone.spread / crate::camera::MIN_CONE_COSINE + 1e-4, "grazing angles are bounded");
    let ortho = Camera { ortho_height: Some(2.0), ..Camera::default() }.prepare(1.0).pixel_cone(20);
    assert_eq!((ortho.width, ortho.spread), (0.1, 0.0));
    let mirror = cone.scattered(10.0, 0.0);
    assert_eq!(mirror.spread, cone.spread, "a mirror keeps the spread");
    let diffuse = cone.scattered(10.0, 1.0);
    assert!(diffuse.spread > 2.0 && diffuse.width > 0.0);
    assert_eq!(RayCone::ZERO.footprint(5.0, 1.0), 0.0);
    // Level of detail: 16 texels across a footprint reads level 4; magnified reads below 0.
    assert!((map_lod(0.125, 0.5, 256, 256) - 4.0).abs() < 1e-5);
    assert!(map_lod(0.0, 0.5, 256, 256) < 0.0);
}

#[test]
fn triplanar_maps_put_the_image_on_every_face_of_a_box_without_texture_coordinates() {
    // A ramp along u: two points apart along each face read different values.
    let ramp = Image::generate(64, 4, Kind::Color, |x, y| [(x as f32 + 0.5) / 64.0, (y as f32 + 0.5) / 4.0, 0.25, 1.0]);
    let sampling = MapSampling { projection: MapProjection::Triplanar, triplanar_scale: 1.0, triplanar_sharpness: 4.0, filter: MapFilter::Mipmapped };
    let mut b = SceneBuilder::new();
    let tex = b.add_texture(ramp.clone()).unwrap();
    let m = b.add_material(Material { base_color: Vec3::ONE, base_color_texture: Some(tex), map_sampling: sampling, ..Material::default() }).unwrap();
    let mut cube = cuboid(Vec3::splat(-0.5), Vec3::splat(0.5));
    cube.uvs = None;
    b.add_mesh(&cube, Mat4::IDENTITY, m).unwrap();
    let scene = b.build();
    let material = scene.material(0).unwrap();
    // Each face: its outward normal and the direction across it along which u grows.
    let faces = [(Vec3A::X, Vec3A::Z), (-Vec3A::X, Vec3A::Z), (Vec3A::Y, Vec3A::X), (-Vec3A::Y, Vec3A::X), (Vec3A::Z, Vec3A::X), (-Vec3A::Z, Vec3A::X)];
    for (n, along) in faces {
        let mut seen = Vec::new();
        for offset in [-0.25f32, 0.25] {
            let target = n * 0.5 + along * offset + n.cross(along) * 0.1;
            let ray = Ray { origin: target + n * 3.0, dir: -n, tmin: 0.0, tmax: f32::INFINITY };
            let hit = scene.accel.intersect(&ray).expect("the ray meets the face");
            let sf = scene.surface(&hit, &ray).unwrap();
            assert_eq!(sf.uv_density, 0.0, "the box has no texture coordinates");
            let at = Scene::map_point(&sf, 0.0);
            let base = material.params_at(&at, &scene.textures, &scene.texture_mips).base;
            let axis = if n.x != 0.0 {
                0
            } else if n.y != 0.0 {
                1
            } else {
                2
            };
            let uv = triplanar_uvs(sf.p)[axis];
            let want = ramp.sample(uv.x, uv.y, true);
            assert!((base.x - want[0]).abs() < 1e-4 && (base.y - want[1]).abs() < 1e-4, "face {n:?} at {offset}: {base:?} against {want:?}");
            seen.push(base.x);
        }
        assert!((seen[0] - seen[1]).abs() > 0.3, "the image runs across face {n:?}: {seen:?}");
    }
    // The same map read by texture coordinates is one colour on the whole box (they are all 0).
    let uv_material = Material { map_sampling: MapSampling::default(), ..material.clone() };
    let a = uv_material.params_at(&MapPoint { p: Vec3A::new(0.5, 0.1, -0.25), n: Vec3A::X, ..MapPoint::uv(Vec2::ZERO) }, &scene.textures, &scene.texture_mips);
    let c = uv_material.params_at(&MapPoint { p: Vec3A::new(0.5, 0.1, 0.25), n: Vec3A::X, ..MapPoint::uv(Vec2::ZERO) }, &scene.textures, &scene.texture_mips);
    assert_eq!(a.base, c.base);
}

#[test]
fn triplanar_weights_blend_by_the_normal_and_refuse_a_zero_normal() {
    let w = triplanar_weights(Vec3A::new(0.6, 0.0, 0.8), 1.0).unwrap();
    assert!((w[0] - 0.6 / 1.4).abs() < 1e-6 && w[1] == 0.0 && (w[2] - 0.8 / 1.4).abs() < 1e-6);
    let sharp = triplanar_weights(Vec3A::new(0.6, 0.0, 0.8), 16.0).unwrap();
    assert!(sharp[2] > 0.98, "a high sharpness picks the nearest axis: {sharp:?}");
    assert!(triplanar_weights(Vec3A::ZERO, 4.0).is_none());
    assert!(triplanar_weights(Vec3A::splat(f32::NAN), 4.0).is_none());
    // Out-of-range settings are clamped by the material's sanitizing.
    let m =
        Material { map_sampling: MapSampling { triplanar_scale: 0.0, triplanar_sharpness: f32::INFINITY, ..MapSampling::default() }, ..Material::default() };
    let s = m.sanitized().map_sampling;
    assert_eq!((s.triplanar_scale, s.triplanar_sharpness), (crate::material::MIN_TRIPLANAR_SCALE, 4.0));
}
