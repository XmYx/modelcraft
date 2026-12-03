//! A material preview: a ball wearing the material on a ground plane, under studio light, path
//! traced on the CPU at a small size. The material editor shows it beside the channel list.

use std::sync::atomic::AtomicBool;

use craft_render_core::RenderSettings;
use modelcraft_scene::{Evaluator, Material, ObjectKind, Primitive, Scene, Source};

use crate::batch::{Device, render_film};
use crate::camera::Camera;
use crate::trace::{ExportOptions, Lighting, export_builder};

/// Largest side of a preview, in pixels.
pub const MAX_PREVIEW_SIZE: u32 = 256;
/// Most samples per pixel a preview takes.
pub const MAX_PREVIEW_SAMPLES: u32 = 256;

/// The material on a ball, `size`×`size` pixels of 8-bit sRGB with alpha, after `samples` samples
/// per pixel (both clamped to the maxima above). `cancel` stops it early; `Err("cancelled")`
/// when no sample was done.
pub fn material_ball(material: &Material, size: u32, samples: u32, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let size = size.clamp(8, MAX_PREVIEW_SIZE);
    let samples = samples.clamp(1, MAX_PREVIEW_SAMPLES);
    let mut scene = Scene::default();
    let primitive = Primitive::default_of("sphere").ok_or("no sphere primitive")?;
    let ball = scene.add("Preview", ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: Vec::new() }, None).map_err(|e| e.to_string())?;
    scene.edit(ball).map_err(|e| e.to_string())?.material = material.clone();
    let camera = Camera { yaw: 0.5, pitch: 0.3, distance: 3.4, ..Camera::default() };
    let options = ExportOptions {
        lighting: Lighting::Studio,
        ground: true,
        linked_materials: true,
        aspect: 1.0,
        scene_camera: false,
        picture_height: size,
        ..ExportOptions::default()
    };
    let built = export_builder(&scene, &mut Evaluator::new(), &camera, &options).map_err(|e| e.to_string())?.build();
    let settings = RenderSettings { width: size, height: size, ..RenderSettings::default() };
    let (film, _) = render_film(built, settings, samples, Device::Cpu, cancel)?;
    Ok(film.to_srgb8(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean(px: &[u8]) -> [f32; 3] {
        let n = (px.len() / 4) as f32;
        let mut m = [0.0f32; 3];
        for p in px.as_chunks::<4>().0 {
            for k in 0..3 {
                m[k] += f32::from(p[k]) / n;
            }
        }
        m
    }

    #[test]
    fn the_ball_takes_the_materials_colour_and_sizes_are_capped() {
        let cancel = AtomicBool::new(false);
        let red = Material { base_color: [0.9, 0.05, 0.05, 1.0], ..Material::default() };
        let blue = Material { base_color: [0.05, 0.05, 0.9, 1.0], ..Material::default() };
        let r = material_ball(&red, 24, 4, &cancel).unwrap();
        let b = material_ball(&blue, 24, 4, &cancel).unwrap();
        assert_eq!(r.len(), 24 * 24 * 4);
        let (mr, mb) = (mean(&r), mean(&b));
        assert!(mr[0] > mr[2] && mb[2] > mb[0], "red reads red, blue reads blue: {mr:?} {mb:?}");
        // Hostile sizes are held to the limits.
        assert_eq!(material_ball(&red, 100_000, 1, &cancel).unwrap().len(), (MAX_PREVIEW_SIZE * MAX_PREVIEW_SIZE * 4) as usize);
        assert_eq!(material_ball(&red, 0, 0, &cancel).unwrap().len(), 8 * 8 * 4);
        // A cancelled preview says so.
        assert_eq!(material_ball(&red, 16, 4, &AtomicBool::new(true)), Err("cancelled".to_string()));
    }
}
