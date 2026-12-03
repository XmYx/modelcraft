//! Checks of the cel-shading style and the contour pass.

use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::camera::Camera;
use crate::contour::{ContourInputs, ContourSettings, composite, coverage};
use crate::integrator::IntegratorSettings;
use crate::material::Material;
use crate::render::{Film, RenderSettings, render_image};
use crate::scene::{Light, Scene, SceneBuilder};
use crate::scenes;
use crate::shapes::{quad, uv_sphere};
use crate::toon::ToonSettings;

fn render(scene: Scene, size: u32, spp: u32, integrator: IntegratorSettings) -> Film {
    render_image(Arc::new(scene), RenderSettings { width: size, height: size, integrator, seed: 3, ..RenderSettings::default() }, spp).unwrap()
}

fn toon(t: ToonSettings) -> IntegratorSettings {
    IntegratorSettings { toon: Some(t), ..IntegratorSettings::default() }
}

const HARD: ToonSettings = ToonSettings { bands: 2, softness: 0.0, shadow: 0.35, rim: 0.0 };

/// A grey plane facing +Y seen from straight above, lit by a sun from `dir`.
fn sunlit_plane(dir: Vec3) -> Scene {
    let mut b = SceneBuilder::new();
    let grey = b.add_material(Material::diffuse(Vec3::splat(0.5))).unwrap();
    b.add_mesh(&quad(Vec3::new(-50.0, 0.0, -50.0), Vec3::Z * 100.0, Vec3::X * 100.0), Mat4::IDENTITY, grey).unwrap();
    b.add_light(Light::Directional { direction: dir, irradiance: Vec3::splat(3.0) }).unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 5.0, 0.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 2f32.to_radians(), ..Camera::default() });
    b.build()
}

fn centre(f: &Film) -> f32 {
    let i = (f.height / 2 * f.width + f.width / 2) as usize;
    f.mean()[i][0]
}

#[test]
fn the_sun_on_a_plane_takes_the_tone_of_its_band() {
    let pi = std::f32::consts::PI;
    let at = |deg: f32| Vec3::new(deg.to_radians().sin(), deg.to_radians().cos(), 0.0);
    // Straight on: full light, as bright as a Lambertian surface (albedo/π · E).
    let full = centre(&render(sunlit_plane(at(0.0)), 8, 4, toon(HARD)));
    assert!((full - 0.5 * 3.0 / pi).abs() < 1e-5, "{full}");
    let physical = centre(&render(sunlit_plane(at(0.0)), 8, 4, IntegratorSettings::default()));
    assert!((full - physical).abs() < 1e-3, "straight on, both styles agree: {full} {physical}");
    // At 70° (N·L = 0.34) the first lit band: 0.35 + 0.65/2.
    let low = centre(&render(sunlit_plane(at(70.0)), 8, 4, toon(HARD)));
    assert!((low - 0.5 * 3.0 * 0.675 / pi).abs() < 1e-5, "{low}");
    // From below: the shadow tone.
    let below = centre(&render(sunlit_plane(at(120.0)), 8, 4, toon(HARD)));
    assert!((below - 0.5 * 3.0 * 0.35 / pi).abs() < 1e-5, "{below}");
    // A sky lights flatly by its radiance along the normal, and the sun still takes its band
    // every sample: no noise from choosing between them.
    let mut b = SceneBuilder::new();
    let grey = b.add_material(Material::diffuse(Vec3::splat(0.5))).unwrap();
    b.add_mesh(&quad(Vec3::new(-50.0, 0.0, -50.0), Vec3::Z * 100.0, Vec3::X * 100.0), Mat4::IDENTITY, grey).unwrap();
    b.set_environment(Vec3::splat(2.0));
    b.set_camera(Camera { eye: Vec3::new(0.0, 5.0, 0.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 2f32.to_radians(), ..Camera::default() });
    let sky = b.clone().build();
    assert!((centre(&render(sky, 8, 4, toon(HARD))) - 1.0).abs() < 1e-5);
    b.add_light(Light::Directional { direction: at(0.0), irradiance: Vec3::splat(3.0) }).unwrap();
    let f = render(b.build(), 8, 4, toon(HARD));
    let all = f.mean();
    assert!(all.iter().all(|p| (p[0] - (1.0 + 0.5 * 3.0 / pi)).abs() < 1e-5), "every pixel the same: {:?}", &all[..4]);
}

#[test]
fn a_lit_sphere_shows_only_its_bands() {
    let mut b = SceneBuilder::new();
    let red = b.add_material(Material::diffuse(Vec3::new(0.8, 0.2, 0.1))).unwrap();
    b.add_mesh(&uv_sphere(Vec3::ZERO, 1.0, 48, 24), Mat4::IDENTITY, red).unwrap();
    b.add_light(Light::Directional { direction: Vec3::new(0.3, 0.8, 0.5).normalize(), irradiance: Vec3::splat(2.0) }).unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: 40f32.to_radians(), ..Camera::default() });
    let scene = b.build();
    // One sample per pixel: every pixel that sees the sphere is one of the three tones.
    let f = render(scene.clone(), 48, 1, toon(HARD));
    let tones: std::collections::BTreeSet<u32> = f.mean().iter().zip(&f.depth).filter(|(_, d)| **d > 0.0).map(|(p, _)| (p[0] * 1e4).round() as u32).collect();
    assert_eq!(tones.len(), 3, "{tones:?}");
    // The light passes still add up, and the features are filled as in the physically based style.
    for i in 0..f.sum.len() {
        for k in 0..3 {
            assert!((f.diffuse[i][k] + f.specular[i][k] + f.emission[i][k] - f.sum[i][k]).abs() < 1e-5);
        }
    }
    let pbr = render(scene.clone(), 48, 1, IntegratorSettings::default());
    assert_eq!(f.albedo, pbr.albedo);
    assert_eq!(f.depth, pbr.depth);
    // A rim brightens the sphere's edge only.
    let rim = render(scene, 48, 1, toon(ToonSettings { rim: 0.5, ..HARD }));
    let (m, r) = (f.mean(), rim.mean());
    let centre = (24 * 48 + 24) as usize;
    assert_eq!(m[centre], r[centre]);
    assert!(r.iter().zip(&m).any(|(a, b)| a[0] > b[0] + 0.1), "the rim adds light somewhere");
}

#[test]
fn a_large_area_light_still_gives_hard_bands_and_a_ball_of_light_shines() {
    // A sphere under a wide glowing quad (and a ball of light beside it): with hard steps, every
    // pixel of the sphere is one of the three tones at one sample per pixel. The light is one
    // point per object, so no sample draws differ from another.
    let mut b = SceneBuilder::new();
    let grey = b.add_material(Material::diffuse(Vec3::splat(0.6))).unwrap();
    b.add_mesh(&uv_sphere(Vec3::ZERO, 1.0, 48, 24), Mat4::IDENTITY, grey).unwrap();
    let lamp = b.add_material(Material::emitter(Vec3::splat(4.0))).unwrap();
    b.add_mesh(&quad(Vec3::new(-2.0, 3.0, -2.0), Vec3::X * 4.0, Vec3::Z * 4.0), Mat4::IDENTITY, lamp).unwrap();
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: 40f32.to_radians(), ..Camera::default() });
    let with_quad = b.clone().build();
    let one = render(with_quad.clone(), 48, 1, toon(HARD));
    let tones = |f: &Film| -> std::collections::BTreeSet<u32> {
        let m = f.mean();
        (0..m.len()).filter(|i| f.depth[*i] > 0.0 && f.depth[*i] < 3.5).map(|i| (m[i][0] * 1e4).round() as u32).collect()
    };
    assert_eq!(tones(&one).len(), 3, "{:?}", tones(&one));
    // More samples change nothing: no noise.
    let many = render(with_quad, 48, 4, toon(HARD));
    let (a, c) = (one.mean(), many.mean());
    let sphere: Vec<usize> = (0..a.len()).filter(|i| one.depth[*i] > 0.0 && one.depth[*i] < 3.5 && many.depth[*i] > 0.0).collect();
    let same = sphere.iter().filter(|i| (a[**i][0] - c[**i][0]).abs() < 1e-4).count();
    assert!(same * 10 > sphere.len() * 8, "{same} of {} pixels kept their tone (edges average)", sphere.len());
    // A ball of light lights the sphere from its surface, not from inside itself.
    b.add_mesh(&uv_sphere(Vec3::new(2.5, 0.0, 0.0), 0.4, 16, 8), Mat4::IDENTITY, lamp).unwrap();
    let ball = crate::toon::lights(&b.clone().build()).to_vec();
    assert_eq!(ball.len(), 2);
    let f = render(b.build(), 48, 1, toon(HARD));
    let right = f.mean()[(24 * 48 + 33) as usize][0];
    let left = f.mean()[(24 * 48 + 15) as usize][0];
    assert!(right > left, "the side facing the ball is brighter: {right} {left}");
}

#[test]
fn the_physically_based_style_is_untouched() {
    // Rendering in the cel style leaves nothing behind: a physically based render afterwards is
    // the same, bit for bit, as one that never saw the style, and the default has no style.
    assert_eq!(IntegratorSettings::default().toon, None);
    let pbr = render(scenes::cornell_box().unwrap(), 24, 8, IntegratorSettings::default());
    let styled = render(scenes::cornell_box().unwrap(), 24, 8, toon(ToonSettings::default()));
    let again = render(scenes::cornell_box().unwrap(), 24, 8, IntegratorSettings::default());
    assert_eq!(pbr, again);
    assert_ne!(pbr.sum, styled.sum);
    // The style turns resampling, guiding and splitting off rather than mixing estimators.
    let all = IntegratorSettings {
        guiding: true,
        restir: crate::RestirSettings { mode: crate::RestirMode::Unbiased, ..crate::RestirSettings::default() },
        ..toon(ToonSettings::default())
    };
    let styled_all = render(scenes::cornell_box().unwrap(), 24, 8, all);
    assert_eq!(styled_all.sum, styled.sum);
}

#[test]
fn toon_renders_cut_outs_hair_and_emitters() {
    // The showcase has textures and normal maps; the fur scene hair; the cornell box a lamp.
    for (name, scene) in [("showcase", scenes::showcase().unwrap()), ("fur", scenes::fur(2_000).unwrap()), ("cornell", scenes::cornell_box().unwrap())] {
        let f = render(scene, 24, 4, toon(ToonSettings { bands: 4, softness: 0.3, shadow: 0.2, rim: 0.3 }));
        let mean = crate::mean_rgb(&f.mean());
        assert!(mean.iter().all(|c| c.is_finite() && *c > 0.0), "{name}: {mean:?}");
    }
}

/// A `w × h` depth image with a near square in the middle (depth 2) over a farther plane
/// (depth 5) or the background (0), all facing the camera.
fn square(w: u32, h: u32, behind: f32) -> (Vec<f32>, Vec<[f32; 3]>) {
    let mut depth = vec![behind; (w * h) as usize];
    let mut normal = vec![if behind > 0.0 { [0.0, 0.0, 1.0] } else { [0.0; 3] }; (w * h) as usize];
    for y in h / 4..3 * h / 4 {
        for x in w / 4..3 * w / 4 {
            depth[(y * w + x) as usize] = 2.0;
            normal[(y * w + x) as usize] = [0.0, 0.0, 1.0];
        }
    }
    (depth, normal)
}

#[test]
fn contours_outline_silhouettes_on_the_near_side() {
    let (w, h) = (32u32, 32u32);
    for behind in [0.0, 5.0] {
        let (depth, normal) = square(w, h, behind);
        let input = ContourInputs { width: w, height: h, depth: &depth, normal: &normal, object: None };
        let c = coverage(&input, &ContourSettings { width: 1.0, ..ContourSettings::default() });
        let at = |x: u32, y: u32| c[(y * w + x) as usize];
        // The square's border pixels carry the line; outside and deep inside stay clear.
        assert_eq!(at(8, 16), 1.0, "left edge, behind {behind}");
        assert_eq!(at(23, 16), 1.0);
        assert_eq!(at(16, 8), 1.0);
        assert_eq!((at(7, 16), at(16, 16), at(2, 2)), (0.0, 0.0, 0.0));
        // A wider line spreads both ways, with a soft rim.
        let wide = coverage(&input, &ContourSettings { width: 4.0, ..ContourSettings::default() });
        let at = |x: u32, y: u32| wide[(y * w + x) as usize];
        assert_eq!((at(8, 16), at(7, 16), at(9, 16)), (1.0, 1.0, 1.0));
        assert!(at(6, 16) > 0.0 && at(6, 16) <= 1.0 && at(4, 16) == 0.0);
    }
}

#[test]
fn contours_skip_slopes_and_find_creases_and_objects() {
    let (w, h) = (24u32, 16u32);
    let n = (w * h) as usize;
    // A plane seen at an angle: depth grows steadily across the picture (by 20 % a pixel at the
    // near side, well past the threshold): no lines.
    let depth: Vec<f32> = (0..n).map(|i| 1.0 + 0.2 * (i as u32 % w) as f32).collect();
    let flat = vec![[0.0, 0.0, 1.0]; n];
    let input = ContourInputs { width: w, height: h, depth: &depth, normal: &flat, object: None };
    assert!(coverage(&input, &ContourSettings::default()).iter().all(|c| *c == 0.0));
    // A crease: the left half faces +Z, the right half +X.
    let depth = vec![3.0; n];
    let bent: Vec<[f32; 3]> = (0..n).map(|i| if i as u32 % w < w / 2 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }).collect();
    let input = ContourInputs { width: w, height: h, depth: &depth, normal: &bent, object: None };
    let c = coverage(&input, &ContourSettings { width: 1.0, ..ContourSettings::default() });
    assert!((0..h).all(|y| c[(y * w + w / 2 - 1) as usize] == 1.0) && c[0] == 0.0);
    // Turned off at 180°.
    assert!(coverage(&input, &ContourSettings { normal_degrees: 180.0, ..ContourSettings::default() }).iter().all(|c| *c == 0.0));
    // Two objects side by side at the same depth and angle: only the object image tells them apart.
    let ids: Vec<u32> = (0..n).map(|i| u32::from(i as u32 % w >= w / 2)).collect();
    let input = ContourInputs { width: w, height: h, depth: &depth, normal: &flat, object: None };
    assert!(coverage(&input, &ContourSettings::default()).iter().all(|c| *c == 0.0));
    let c = coverage(&ContourInputs { object: Some(&ids), ..input }, &ContourSettings { width: 1.0, ..ContourSettings::default() });
    assert_eq!(c.iter().filter(|c| **c == 1.0).count(), h as usize, "one line down the seam");
}

#[test]
fn contours_reject_hostile_input_and_composite_by_coverage() {
    let input = ContourInputs { width: 4, height: 4, depth: &[1.0; 3], normal: &[[0.0; 3]; 16], object: None };
    assert!(coverage(&input, &ContourSettings::default()).is_empty(), "sizes that do not match give no lines");
    let nan = ContourSettings { width: f32::NAN, color: [f32::NAN, -1.0, 2.0], depth: f32::INFINITY, normal_degrees: -5.0 }.sanitized();
    assert_eq!(nan, ContourSettings { width: 1.5, color: [0.0, 0.0, 2.0], depth: 0.1, normal_degrees: 1.0 });
    assert_eq!(ContourSettings { width: 1e9, ..nan }.sanitized().width, crate::contour::MAX_WIDTH);
    let depth = [f32::NAN, 1.0, f32::INFINITY, -2.0];
    let input = ContourInputs { width: 2, height: 2, depth: &depth, normal: &[[f32::NAN; 3]; 4], object: None };
    assert!(coverage(&input, &ContourSettings::default()).iter().all(|c| c.is_finite()));
    let mut image = vec![[1.0f32; 3]; 3];
    composite(&mut image, &[0.0, 0.5, f32::NAN], [0.0, 0.0, 1.0]);
    assert_eq!(image, vec![[1.0; 3], [0.5, 0.5, 1.0], [1.0; 3]]);
}

#[test]
fn a_rendered_film_has_contours_round_its_objects() {
    let f = render(scenes::material_row().unwrap(), 64, 4, toon(ToonSettings::default()));
    let c = f.contours(&ContourSettings::default());
    assert_eq!(c.len(), 64 * 64);
    let lined = c.iter().filter(|v| **v > 0.5).count();
    assert!(lined > 50 && lined < 64 * 64 / 3, "{lined} pixels carry a line");
    let mut image = f.mean();
    composite(&mut image, &c, [0.0; 3]);
    assert!(crate::mean_rgb(&image)[1] < crate::mean_rgb(&f.mean())[1], "black lines darken the picture");
}
