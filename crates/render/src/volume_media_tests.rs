//! Volume objects in renders: fog scatters as a medium on the CPU and the GPU alike, a signed
//! distance renders as its surface.

use std::sync::Arc;

use craft_render_core::{Film, RenderSettings, render_image};
use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_ops::sparse_volume::{self, GridClass};
use modelcraft_scene::volume::VolumeObject;
use modelcraft_scene::{Evaluator, ObjectKind, Scene};

use crate::camera::Camera;
use crate::trace::{ExportOptions, Lighting, export_scene};

fn fog_scene(color: [f32; 3], density: f32) -> Scene {
    let ball = Primitive::Sphere { radius: 1.0, segments: 24, rings: 12 }.build().unwrap();
    let grid = sparse_volume::from_mesh(&ball, GridClass::Fog, 0.1, 3.0, true).unwrap();
    let mut fog = VolumeObject::new(grid);
    fog.density = density;
    fog.color = color;
    let mut s = Scene::new();
    s.add("Fog", ObjectKind::Volume { volume: Arc::new(fog) }, None).unwrap();
    s
}

fn options() -> ExportOptions {
    ExportOptions { lighting: Lighting::Sky(Vec3::ONE), ground: false, aspect: 1.0, ..ExportOptions::default() }
}

fn settings() -> RenderSettings {
    RenderSettings { width: 16, height: 16, ..RenderSettings::default() }
}

/// The mean colour of the 4 × 4 pixels in the middle.
fn centre(film: &Film) -> [f64; 3] {
    let img = film.mean();
    let (w, h) = (film.width as usize, film.height as usize);
    let mut sum = [0.0f64; 3];
    for y in h / 2 - 2..h / 2 + 2 {
        for x in w / 2 - 2..w / 2 + 2 {
            for (k, s) in sum.iter_mut().enumerate() {
                *s += f64::from(img[y * w + x][k]) / 16.0;
            }
        }
    }
    sum
}

#[test]
fn a_fog_volume_scatters_its_colour_on_the_cpu_and_the_gpu() {
    let s = fog_scene([1.0, 0.0, 0.0], 5.0);
    let id = s.objects()[0].id;
    let mut eval = Evaluator::new();
    let t = export_scene(&s, &mut eval, &Camera::default(), &options()).unwrap();
    assert_eq!(t.media.len(), 1, "one medium for the fog");
    assert_eq!(t.triangle_count(), 0, "fog is not drawn as its surface");
    let b = t.media[0].bounds;
    assert!(Vec3::from(b.min).cmple(Vec3::splat(-0.95)).all() && Vec3::from(b.max).cmpge(Vec3::splat(0.95)).all(), "{b:?}");
    // Under an even white sky: red fog scatters red light all the way through (a furnace: what
    // goes in comes out), green and blue are absorbed.
    let cpu = centre(&render_image(Arc::new(t), settings(), 64).unwrap());
    assert!(cpu[0] > 0.8, "red light scattered, not lost: {cpu:?}");
    assert!(cpu[1] < 0.3 && cpu[2] < 0.3, "green and blue absorbed: {cpu:?}");
    // Without fog the sky shows through unchanged.
    let clear = export_scene(&fog_scene([1.0, 0.0, 0.0], 0.0), &mut eval, &Camera::default(), &options()).unwrap();
    assert!(clear.media.is_empty(), "no density, no medium");
    // The GPU path tracer reads the same medium.
    let _turn = crate::gpu::test_turn();
    match craft_render_gpu::GpuContext::new() {
        Some(ctx) => {
            let t = export_scene(&s, &mut eval, &Camera::default(), &options()).unwrap();
            let mut r = craft_render_gpu::GpuRenderer::new(&ctx, &t, settings()).unwrap();
            r.render(&ctx, 64).unwrap();
            let gpu = centre(&r.film(&ctx).unwrap());
            for (g, c) in gpu.iter().zip(cpu.iter()) {
                assert!((g - c).abs() < 0.05 + 0.1 * c, "gpu {gpu:?} cpu {cpu:?}");
            }
        }
        None => eprintln!("skipped the GPU half: no adapter on this machine; the CPU render covers the fog"),
    }
    // Hidden, it is gone.
    let mut hidden = s.clone();
    hidden.edit(id).unwrap().visible = false;
    assert!(export_scene(&hidden, &mut eval, &Camera::default(), &options()).unwrap().media.is_empty());
}

#[test]
fn a_signed_distance_volume_renders_as_its_surface() {
    let ball = Primitive::Sphere { radius: 1.0, segments: 24, rings: 12 }.build().unwrap();
    let grid = sparse_volume::from_mesh(&ball, GridClass::Sdf, 0.1, 3.0, true).unwrap();
    let mut s = Scene::new();
    s.add("Solid", ObjectKind::Volume { volume: Arc::new(VolumeObject::new(grid)) }, None).unwrap();
    let mut eval = Evaluator::new();
    let t = export_scene(&s, &mut eval, &Camera::default(), &options()).unwrap();
    assert!(t.media.is_empty());
    assert!(t.triangle_count() > 100, "{}", t.triangle_count());
}

/// Detail thins the fog's edge and changes the picture on the CPU and the GPU's shared media; the
/// voxels, and the viewport's surface with them, stay as they are.
#[test]
fn render_detail_carves_a_fog_volumes_edge() {
    use modelcraft_scene::volume::VolumeDetail;
    let medium = |detail: VolumeDetail| {
        let s = fog_scene([1.0; 3], 5.0);
        let v = VolumeObject { detail, ..(**s.volume(s.objects()[0].id).unwrap()).clone() };
        crate::volume_media::fog_medium(&v, glam::Mat4::IDENTITY).unwrap()
    };
    let plain = medium(VolumeDetail::default());
    assert!(plain.detail.is_none(), "no detail by default");
    let carved = medium(VolumeDetail { amount: 0.8, size: 0.5, stretch: 2.0, ..VolumeDetail::default() });
    let d = carved.detail.unwrap();
    // The box is a little over 2 units: over 4 cells across, half as many up.
    assert!(d.cells.x > 4.0 && (d.cells.x / d.cells.y - 2.0).abs() < 1e-3, "{:?}", d.cells);
    assert_eq!(plain.density, carved.density, "the voxels are the same");
}
