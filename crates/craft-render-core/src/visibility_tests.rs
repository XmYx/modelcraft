//! Per-object visibility, holdouts and the object-ID image (on [`scenes::visibility_stage`]).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::integrator::IntegratorSettings;
use crate::render::{Film, RenderSettings, Renderer, render_image};
use crate::scene::{ObjectVisibility, Scene};
use crate::scenes::{visibility_stage, visibility_stage_instanced};

const SIZE: u32 = 40;
const SPP: u32 = 32;

fn settings() -> RenderSettings {
    RenderSettings { width: SIZE, height: SIZE, integrator: IntegratorSettings::default(), seed: 3, ..RenderSettings::default() }
}

fn render(scene: Scene) -> Film {
    render_image(Arc::new(scene), settings(), SPP).unwrap()
}

/// The pixels whose centres lie in the world rectangle x0..x1, y0..y1 of the stage.
pub(crate) fn pixels(x0: f32, x1: f32, y0: f32, y1: f32) -> Vec<usize> {
    let mut out = Vec::new();
    for py in 0..SIZE {
        for px in 0..SIZE {
            let x = -2.0 + (px as f32 + 0.5) * 4.0 / SIZE as f32;
            let y = 2.0 - (py as f32 + 0.5) * 4.0 / SIZE as f32;
            if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
                out.push((py * SIZE + px) as usize);
            }
        }
    }
    assert!(!out.is_empty());
    out
}

/// Mean colour of the film over some pixels.
fn mean(f: &Film, at: &[usize]) -> [f32; 3] {
    let img = f.mean();
    let mut acc = [0.0f32; 3];
    for i in at {
        for k in 0..3 {
            acc[k] += img[*i][k];
        }
    }
    acc.map(|v| v / at.len() as f32)
}

fn alpha(f: &Film, at: &[usize]) -> f32 {
    at.iter().map(|i| f.alpha[*i]).sum::<f32>() / (at.len() as f32 * f.samples as f32)
}

// Regions of the stage (with a margin from every edge).
fn the_box() -> Vec<usize> {
    pixels(-1.5, -1.1, 0.3, 1.1)
}
fn mirror_with_box() -> Vec<usize> {
    pixels(0.6, 1.4, 0.3, 1.1)
}
fn sky() -> Vec<usize> {
    pixels(-0.5, 0.3, 0.3, 1.8)
}
fn card() -> Vec<usize> {
    pixels(-0.4, 0.4, -1.4, -0.8)
}
fn shadow() -> Vec<usize> {
    pixels(-0.9, -0.6, -1.4, -0.8)
}
fn lit_wall() -> Vec<usize> {
    pixels(1.0, 1.5, -1.4, -0.8)
}

fn with(k: usize, v: ObjectVisibility) -> Option<[ObjectVisibility; 4]> {
    let mut all = [ObjectVisibility::default(); 4];
    all[k] = v;
    Some(all)
}

fn is_red(c: [f32; 3]) -> bool {
    c[0] > 0.3 && c[0] > 3.0 * c[1]
}

fn is_sky(c: [f32; 3]) -> bool {
    c.iter().all(|v| (v - 0.2).abs() < 0.03)
}

#[test]
fn the_stage_shows_what_the_tests_expect() {
    let f = render(visibility_stage(None, None).unwrap());
    assert!(is_red(mean(&f, &the_box())), "{:?}", mean(&f, &the_box()));
    assert!(is_red(mean(&f, &mirror_with_box())), "the mirror shows the box: {:?}", mean(&f, &mirror_with_box()));
    assert!(is_sky(mean(&f, &sky())), "{:?}", mean(&f, &sky()));
    let card_c = mean(&f, &card());
    assert!(card_c[1] > 3.0 * card_c[0], "{card_c:?}");
    let (dark, lit) = (mean(&f, &shadow())[1], mean(&f, &lit_wall())[1]);
    assert!(dark < 0.4 * lit, "the card shadows the wall: {dark} vs {lit}");
    // Without holdouts every sample covers its pixel.
    assert!(f.alpha.iter().all(|a| *a == SPP as f32));
}

#[test]
fn default_visibility_set_explicitly_changes_nothing() {
    let plain = render(visibility_stage(None, None).unwrap());
    let explicit = render(visibility_stage(Some([ObjectVisibility::default(); 4]), Some([1, 2, 3, 4])).unwrap());
    assert_eq!(plain.sum, explicit.sum);
    assert_eq!(plain.odd, explicit.odd);
    assert_eq!(plain.albedo, explicit.albedo);
    assert_eq!(plain.alpha, explicit.alpha);
    assert_eq!(plain.object_id, explicit.object_id);
}

#[test]
fn an_object_hidden_from_the_camera_still_shadows_and_reflects() {
    let hidden = ObjectVisibility { camera: false, ..ObjectVisibility::default() };
    let f = render(visibility_stage(with(0, hidden), None).unwrap());
    assert!(is_sky(mean(&f, &the_box())), "the box is gone: {:?}", mean(&f, &the_box()));
    assert!(is_red(mean(&f, &mirror_with_box())), "but the mirror still shows it: {:?}", mean(&f, &mirror_with_box()));
    assert_eq!(alpha(&f, &the_box()), 1.0);
    assert!(the_box().iter().all(|i| f.object_id[*i] == 0), "the camera's first hit is the sky");

    // The hidden card still casts its shadow: behind its left half the wall is dark, behind its
    // right half lit.
    let f = render(visibility_stage(with(2, hidden), None).unwrap());
    let (behind_dark, behind_lit) = (mean(&f, &pixels(-0.4, -0.1, -1.4, -0.8)), mean(&f, &pixels(0.1, 0.4, -1.4, -0.8)));
    let lit = mean(&f, &lit_wall());
    assert!(behind_dark[1] < 0.4 * lit[1], "{behind_dark:?} vs {lit:?}");
    assert!((behind_lit[1] - lit[1]).abs() < 0.08 * lit[1], "{behind_lit:?} vs {lit:?}");
    assert!((behind_lit[0] - behind_lit[1]).abs() < 0.05, "white wall, not the green card: {behind_lit:?}");
}

#[test]
fn an_object_hidden_from_secondary_rays_is_seen_but_not_reflected() {
    let f = render(visibility_stage(with(0, ObjectVisibility { secondary: false, ..ObjectVisibility::default() }), None).unwrap());
    assert!(is_red(mean(&f, &the_box())), "{:?}", mean(&f, &the_box()));
    assert!(is_sky(mean(&f, &mirror_with_box())), "the mirror shows the sky: {:?}", mean(&f, &mirror_with_box()));
}

#[test]
fn an_object_that_casts_no_shadow_leaves_the_wall_lit() {
    let f = render(visibility_stage(with(2, ObjectVisibility { shadows: false, ..ObjectVisibility::default() }), None).unwrap());
    let (dark, lit) = (mean(&f, &shadow())[1], mean(&f, &lit_wall())[1]);
    assert!((dark - lit).abs() < 0.08 * lit, "no shadow: {dark} vs {lit}");
    let card_c = mean(&f, &card());
    assert!(card_c[1] > 3.0 * card_c[0], "the card itself is still seen: {card_c:?}");
}

#[test]
fn a_holdout_clears_alpha_and_radiance_but_still_reflects() {
    let f = render(visibility_stage(with(0, ObjectVisibility { matte: true, ..ObjectVisibility::default() }), Some([10, 20, 30, 40])).unwrap());
    let inside = the_box();
    assert!(inside.iter().all(|i| f.sum[*i] == [0.0; 3]), "no radiance where the holdout covers");
    assert!(inside.iter().all(|i| f.alpha[*i] == 0.0), "alpha 0 where the holdout covers");
    assert!(inside.iter().all(|i| f.object_id[*i] == 10), "the ID pass still names the holdout");
    for region in [sky(), card(), lit_wall(), mirror_with_box()] {
        assert_eq!(alpha(&f, &region), 1.0);
    }
    assert!(is_red(mean(&f, &mirror_with_box())), "the mirror still shows it: {:?}", mean(&f, &mirror_with_box()));
}

#[test]
fn the_object_id_pass_holds_the_ids_of_sample_zero() {
    let f = render(visibility_stage(None, Some([10, 20, 30, 40])).unwrap());
    for (region, id) in [(the_box(), 10), (mirror_with_box(), 20), (card(), 30), (lit_wall(), 40), (shadow(), 40), (sky(), 0)] {
        assert!(region.iter().all(|i| f.object_id[*i] == id), "expected {id}");
    }
    // Without IDs set, objects write their index plus one.
    let f = render(visibility_stage(None, None).unwrap());
    assert!(the_box().iter().all(|i| f.object_id[*i] == 1) && card().iter().all(|i| f.object_id[*i] == 3));
    assert!(sky().iter().all(|i| f.object_id[*i] == 0));
}

#[test]
fn split_renders_merge_to_the_same_alpha_and_ids() {
    let scene = Arc::new(visibility_stage(with(0, ObjectVisibility { matte: true, ..ObjectVisibility::default() }), Some([10, 20, 30, 40])).unwrap());
    let whole = render_image(scene.clone(), settings(), 8).unwrap();
    let part = |first: u32, n: u32| {
        let mut r = Renderer::new(scene.clone(), settings()).unwrap();
        r.set_first_sample(first);
        assert!(r.render(n, &AtomicBool::new(false)));
        r.film().clone()
    };
    // The film without sample 0 merged first: the IDs still come from the one that has it.
    let mut merged = part(3, 5);
    assert!(merged.object_id.iter().all(|id| *id == 0));
    merged.merge(&part(0, 3)).unwrap();
    assert_eq!(merged.object_id, whole.object_id);
    assert_eq!(merged.alpha, whole.alpha);
    // Two passes of one renderer keep the first pass's IDs.
    let mut r = Renderer::new(scene, settings()).unwrap();
    assert!(r.render(2, &AtomicBool::new(false)) && r.render(6, &AtomicBool::new(false)));
    assert_eq!(r.film().object_id, whole.object_id);
    assert_eq!(r.film().alpha, whole.alpha);
}

#[test]
fn visibility_for_objects_the_builder_does_not_have_is_ignored() {
    let mut b = crate::scene::SceneBuilder::new();
    b.set_object_visibility(0, ObjectVisibility { camera: false, ..ObjectVisibility::default() });
    b.set_object_id(5, 9);
    let s = b.build();
    assert!(s.object_visibility.is_empty() && s.object_ids.is_empty() && !s.has_shadow_skips);
    assert_eq!((s.id_of(4), s.visibility_of(7)), (5, ObjectVisibility::default()));
}

#[test]
fn instanced_objects_follow_their_own_visibility_and_ids() {
    // The instanced stage looks like the flat one: the box and card are instances.
    let f = render(visibility_stage_instanced(None, Some([10, 20, 30, 40])).unwrap());
    assert_eq!(visibility_stage_instanced(None, None).unwrap().instance_count(), 2);
    assert!(is_red(mean(&f, &the_box())), "{:?}", mean(&f, &the_box()));
    let (dark, lit) = (mean(&f, &shadow())[1], mean(&f, &lit_wall())[1]);
    assert!(dark < 0.4 * lit, "the instanced card shadows the wall: {dark} vs {lit}");
    // The ID pass names each instance's object, not the triangle's place in the shared mesh.
    for (region, id) in [(the_box(), 10), (card(), 30), (lit_wall(), 40), (sky(), 0)] {
        assert!(region.iter().all(|i| f.object_id[*i] == id), "expected {id}");
    }

    // An instance that casts no shadow leaves the wall lit, and is still seen.
    let s = visibility_stage_instanced(with(2, ObjectVisibility { shadows: false, ..ObjectVisibility::default() }), None).unwrap();
    assert!(s.has_shadow_skips);
    let f = render(s);
    let (dark, lit) = (mean(&f, &shadow())[1], mean(&f, &lit_wall())[1]);
    assert!((dark - lit).abs() < 0.08 * lit, "no shadow: {dark} vs {lit}");
    let card_c = mean(&f, &card());
    assert!(card_c[1] > 3.0 * card_c[0], "the instanced card itself is still seen: {card_c:?}");

    // An instance hidden from the camera is not seen but still reflects in the mirror.
    let hidden = ObjectVisibility { camera: false, ..ObjectVisibility::default() };
    let f = render(visibility_stage_instanced(with(0, hidden), None).unwrap());
    assert!(is_sky(mean(&f, &the_box())), "the instanced box is gone: {:?}", mean(&f, &the_box()));
    assert!(is_red(mean(&f, &mirror_with_box())), "but the mirror still shows it: {:?}", mean(&f, &mirror_with_box()));
    assert!(the_box().iter().all(|i| f.object_id[*i] == 0), "the camera's first hit is the sky");
}
