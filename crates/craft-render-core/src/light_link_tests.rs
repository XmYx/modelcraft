//! Light linking and light groups: a light reaches only the objects it is linked to, by every
//! estimator, and the light group images add up to the light of the grouped lights.

use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::camera::Camera;
use crate::integrator::{IntegratorSettings, Strategy};
use crate::material::Material;
use crate::render::{Film, RenderSettings, render_image};
use crate::restir::{RestirMode, RestirSettings};
use crate::scene::{Light, LightLink, LinkCap, Scene, SceneBuilder};
use crate::shapes::quad;
use crate::{MAX_LIGHT_GROUPS, MAX_LINKED_LIGHTS};

const SIZE: u32 = 24;

/// Two matte walls side by side facing the camera (object 0 on the left half of the picture,
/// object 1 on the right), a point light in group `a` and an area light above the picture (object
/// 2) in group `c`, linked as asked. `env` adds a sky in no group.
fn walls(a: LightLink, c: LightLink, env: f32) -> Scene {
    let mut b = SceneBuilder::new();
    let wall = b.add_material(Material::diffuse(Vec3::splat(0.7))).unwrap();
    b.add_mesh(&quad(Vec3::new(-2.0, -2.0, 0.0), Vec3::X * 2.0, Vec3::Y * 4.0), Mat4::IDENTITY, wall).unwrap();
    b.add_mesh(&quad(Vec3::new(0.0, -2.0, 0.0), Vec3::X * 2.0, Vec3::Y * 4.0), Mat4::IDENTITY, wall).unwrap();
    let glow = b.add_material(Material::emitter(Vec3::splat(6.0))).unwrap();
    // Above the view, facing down (`e1 × e2` is its front).
    let panel = b.add_mesh(&quad(Vec3::new(-0.6, 2.4, 1.2), Vec3::X * 1.2, Vec3::Z * 0.6), Mat4::IDENTITY, glow).unwrap();
    let (tag_a, capped) = b.light_tag("a", &a);
    assert!(capped.is_empty());
    let (tag_c, capped) = b.light_tag("c", &c);
    assert!(capped.is_empty());
    b.add_tagged_light(Light::Point { position: Vec3::new(0.0, 0.0, 2.0), intensity: Vec3::splat(3.0) }, tag_a).unwrap();
    b.set_object_light(panel, tag_c);
    if env > 0.0 {
        b.set_environment(Vec3::splat(env));
    }
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: 30f32.to_radians(), ..Camera::default() });
    b.build()
}

fn render(scene: Scene, spp: u32, integrator: IntegratorSettings) -> Film {
    render_image(Arc::new(scene), RenderSettings { width: SIZE, height: SIZE, integrator, seed: 3, ..RenderSettings::default() }, spp).unwrap()
}

/// The sum of channel 0 of `image` over the left or right half of the picture.
fn half(image: &[[f32; 3]], right: bool) -> f64 {
    let w = SIZE as usize;
    image.iter().enumerate().filter(|(i, _)| (i % w >= w / 2) == right && i % w != w / 2 - 1 && i % w != w / 2).map(|(_, p)| f64::from(p[0])).sum()
}

fn group<'a>(f: &'a Film, name: &str) -> &'a [[f32; 3]] {
    f.light_groups.iter().find(|g| g.name == name).map(|g| g.sum.as_slice()).unwrap()
}

#[test]
fn the_light_groups_add_up_to_the_grouped_light_and_the_rest_is_the_ungrouped_light() {
    // Every light in a group: the groups add up to the picture, pixel by pixel.
    let f = render(walls(LightLink::All, LightLink::All, 0.0), 16, IntegratorSettings::default());
    assert_eq!(f.light_groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["a", "c"]);
    for i in 0..f.sum.len() {
        for k in 0..3 {
            let groups: f32 = f.light_groups.iter().map(|g| g.sum[i][k]).sum();
            assert!((groups - f.sum[i][k]).abs() <= 1e-3 * (1.0 + f.sum[i][k]), "pixel {i}: groups {groups} against {}", f.sum[i][k]);
        }
    }
    assert!(half(group(&f, "a"), false) > 0.0 && half(group(&f, "c"), true) > 0.0);
    // A sky in no group: the picture less the groups is its light, never negative.
    let sky = render(walls(LightLink::All, LightLink::All, 0.3), 16, IntegratorSettings::default());
    let mut rest = 0.0f64;
    for i in 0..sky.sum.len() {
        let groups: f32 = sky.light_groups.iter().map(|g| g.sum[i][0]).sum();
        let r = sky.sum[i][0] - groups;
        assert!(r >= -1e-3 * (1.0 + sky.sum[i][0]), "pixel {i}: {r}");
        rest += f64::from(r);
    }
    assert!(rest > 0.0, "the sky's light is in no group");
    // Without groups the film has none.
    let mut b = SceneBuilder::new();
    let m = b.add_material(Material::diffuse(Vec3::ONE)).unwrap();
    b.add_mesh(&quad(Vec3::new(-1.0, -1.0, 0.0), Vec3::X * 2.0, Vec3::Y * 2.0), Mat4::IDENTITY, m).unwrap();
    b.set_environment(Vec3::ONE);
    assert!(render(b.build(), 1, IntegratorSettings::default()).light_groups.is_empty());
}

#[test]
fn a_light_reaches_only_the_objects_it_is_linked_to_by_every_estimator() {
    // Direct light only, so a light that does not reach a wall adds nothing to it at all.
    let direct = IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() };
    let linked = || walls(LightLink::Exclude(vec![1]), LightLink::Include(vec![1]), 0.0);
    for (what, cfg) in [
        ("both estimators", direct),
        ("light sampling", IntegratorSettings { strategy: Strategy::LightOnly, ..direct }),
        ("BSDF sampling", IntegratorSettings { strategy: Strategy::BsdfOnly, ..direct }),
        ("guided", IntegratorSettings { guiding: true, adaptive_splitting: true, ..direct }),
        ("resampled", IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..direct }),
        ("resampled viewport", IntegratorSettings { restir: RestirSettings { mode: RestirMode::Viewport, ..RestirSettings::default() }, ..direct }),
    ] {
        let f = render(linked(), 32, cfg);
        let (a, c) = (group(&f, "a"), group(&f, "c"));
        assert_eq!(half(a, true), 0.0, "{what}: the point light is kept off the right wall");
        assert_eq!(half(c, false), 0.0, "{what}: the panel lights the right wall only");
        assert!(half(c, true) > 0.0, "{what}: the panel lights the right wall");
        if cfg.strategy != Strategy::BsdfOnly {
            assert!(half(a, false) > 0.0, "{what}: the point light lights the left wall");
        }
    }
    // Where a light does reach, linking changes nothing: the same samples give the same light.
    let plain = render(walls(LightLink::All, LightLink::All, 0.0), 32, direct);
    let f = render(linked(), 32, direct);
    let (got, want) = (half(group(&f, "c"), true), half(group(&plain, "c"), true));
    assert!((got - want).abs() <= 1e-4 * want, "{got} against {want}");
    let (got, want) = (half(group(&f, "a"), false), half(group(&plain, "a"), false));
    assert!((got - want).abs() <= 1e-4 * want, "{got} against {want}");
    // The estimators agree on the linked light where it reaches (unbiased): both against BSDF
    // sampling alone, and resampled against plain.
    let long = |cfg: IntegratorSettings| half(group(&render(linked(), 512, cfg), "c"), true);
    let mis = long(direct);
    let bsdf = long(IntegratorSettings { strategy: Strategy::BsdfOnly, ..direct });
    let resampled = long(IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..direct });
    assert!((bsdf - mis).abs() < 0.05 * mis, "BSDF sampling {bsdf} against both {mis}");
    assert!((resampled - mis).abs() < 0.05 * mis, "resampled {resampled} against plain {mis}");
}

#[test]
fn links_and_groups_past_their_caps_fall_back_and_say_so() {
    let mut b = SceneBuilder::new();
    let m = b.add_material(Material::diffuse(Vec3::ONE)).unwrap();
    let obj = b.add_mesh(&quad(Vec3::ZERO, Vec3::X, Vec3::Y), Mat4::IDENTITY, m).unwrap();
    for i in 0..MAX_LINKED_LIGHTS {
        let (tag, capped) = b.light_tag(&format!("g{}", i % MAX_LIGHT_GROUPS), &LightLink::Exclude(vec![obj]));
        assert!(capped.is_empty() && usize::from(tag.link) == i);
    }
    let (tag, capped) = b.light_tag("g0", &LightLink::Include(vec![obj, 99, u32::MAX]));
    assert_eq!(capped, vec![LinkCap::TooManyLinkedLights]);
    assert_eq!((tag.link, tag.group), (crate::light::NO_LINK, 0), "past the cap the light reaches everything, and keeps its group");
    let (tag, capped) = b.light_tag("one too many", &LightLink::All);
    assert_eq!(capped, vec![LinkCap::TooManyGroups]);
    assert_eq!(tag.group, crate::light::NO_GROUP);
    let (tag, capped) = b.light_tag("", &LightLink::All);
    assert!(capped.is_empty() && tag == crate::LightTag::NONE);
    let s = b.build();
    assert_eq!(s.links.group_names.len(), MAX_LIGHT_GROUPS);
    assert_eq!(s.links.object_mask, vec![u32::MAX], "every linked light excludes the one object");
    // Objects the scene does not have are reached by every light.
    assert!(s.reaches(crate::LightTag { group: 0, link: 3 }, Some(7)));
    assert!(!s.reaches(crate::LightTag { group: 0, link: 3 }, Some(0)));
    assert!(s.reaches(crate::LightTag { group: 0, link: 3 }, None), "a point in no object is reached");
}

#[test]
fn films_with_light_groups_merge_only_with_the_same_groups() {
    let a = render(walls(LightLink::All, LightLink::All, 0.0), 2, IntegratorSettings::default());
    let mut sum = Film::new(SIZE, SIZE).unwrap();
    sum.merge(&a).unwrap();
    sum.merge(&a).unwrap();
    assert_eq!(sum.samples, 4);
    assert_eq!(sum.light_groups.len(), 2);
    assert!((sum.light_groups[0].sum[40][0] - 2.0 * a.light_groups[0].sum[40][0]).abs() < 1e-4);
    let mut other = a.clone();
    other.light_groups[1].name = "d".into();
    assert!(sum.merge(&other).is_err(), "different groups do not add up");
    let mut broken = a.clone();
    broken.light_groups[0].sum.pop();
    assert!(Film::new(SIZE, SIZE).unwrap().merge(&broken).is_err());
}
