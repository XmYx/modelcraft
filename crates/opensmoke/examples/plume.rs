//! A smoke plume, simulated on the GPU and drawn at a few moments.
//!
//! ```text
//! cargo run --release -p opensmoke --example plume -- <out dir> [cells along the height] [name=number ...]
//! ```
//!
//! Writes `<out dir>/plume-<seconds>.png` and `<out dir>/plume-sheet.png`, and prints the grid
//! size and the time a step takes. A `gas.<field>=number` pair sets a field of the gas settings
//! for a trial run; `smoke`, `pilot` and `push` set the source's smoke rate, temperature (K) and
//! upward speed (m/s).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3};
use openfx_preview::{Camera, Frame, Light, Volume, draw_mesh, draw_volume, sheet};
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::{Domain, Emitter, GasSettings, GasSolver, Shape, rasterize};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// `value` with its field `field` set to `number`, if it has such a field and takes the number.
fn patched<T: Serialize + DeserializeOwned>(value: &T, field: &str, number: f64) -> Option<T> {
    let mut json = serde_json::to_value(value).ok()?;
    let slot = json.get_mut(field)?;
    *slot = if slot.is_boolean() {
        serde_json::Value::Bool(number != 0.0)
    } else if slot.is_u64() {
        serde_json::json!(number.max(0.0) as u64)
    } else {
        serde_json::json!(number)
    };
    serde_json::from_value(json).ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target-shots/smoke".into()));
    let resolution: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(128).clamp(32, 384);
    let changes: Vec<(String, f64)> = args.filter_map(|a| a.split_once('=').and_then(|(k, v)| Some((k.to_string(), v.parse().ok()?)))).collect();
    let change = |name: &str| changes.iter().find(|(k, _)| k == name).map(|(_, v)| *v as f32);
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter on this machine: nothing to preview");
        return Ok(());
    };
    println!("adapter: {} ({})", gpu.adapter, gpu.backend);

    // A room 2.6 m wide and 4.2 m high with a smouldering patch on the floor.
    let height = 4.2;
    let cell = height / resolution as f32;
    let across = (2.6 / cell).round() as u32;
    let domain = Domain::new(Vec3::new(-1.3, 0.0, -1.3), cell, [across, resolution, across])?;
    let mut settings = GasSettings { smoke_fade: 0.03, ..GasSettings::default() };
    for (name, number) in &changes {
        if let Some(field) = name.strip_prefix("gas.") {
            match patched(&settings, field, *number) {
                Some(changed) => settings = changed,
                None => eprintln!("no gas setting {field}"),
            }
        }
    }
    let mut solver = GasSolver::new(Arc::new(gpu), domain, settings, None)?;
    let patch = Emitter {
        shape: Shape::Box { lo: Vec3::new(-0.22, 0.02, -0.22), hi: Vec3::new(0.22, 0.14, 0.22) },
        smoke: change("smoke").unwrap_or(7.0),
        temperature: change("pilot").unwrap_or(520.0),
        velocity: Vec3::Y * change("push").unwrap_or(0.5),
        push: 4.0,
        expansion: 0.0,
        flicker: 0.5,
        ..Emitter::default()
    };
    solver.set_sources(&rasterize(&domain, &[patch]))?;
    solver.reset(11);
    let n = domain.interior();
    println!("grid: {} x {} x {} cells of {:.1} mm", n[0], n[1], n[2], cell * 1000.0);

    let size = domain.size();
    let centre = domain.origin + size * 0.5;
    let cam = Camera { eye: centre + Vec3::new(0.6, -0.2, 7.2), target: centre + Vec3::new(0.0, -0.1, 0.0), up: Vec3::Y, fov_y_deg: 36.0 };
    let light = Light { dir_to_light: Vec3::new(-0.7, 0.55, 0.45), ..Light::default() };
    let ground = [Vec3::new(-30.0, 0.0, -30.0), Vec3::new(30.0, 0.0, -30.0), Vec3::new(30.0, 0.0, 30.0), Vec3::new(-30.0, 0.0, 30.0)];
    let none = |_: f32, _: f32| Vec3::ZERO;

    let (fps, substeps) = (24.0f32, 2u32);
    let shots = [1.0f32, 2.5, 4.0, 6.0, 9.0];
    let mut pictures = Vec::new();
    let mut frame_number = 0u32;
    let started = Instant::now();
    let mut steps = 0u32;
    for shot in shots {
        while (frame_number as f32) / fps < shot {
            solver.advance(1.0 / fps, substeps)?;
            frame_number += 1;
            steps += substeps;
        }
        let gas = solver.read_frame()?;
        let elapsed = started.elapsed().as_secs_f64();
        println!("t = {shot:>4.1} s: smoke {:.1}, {:.2} ms per step so far", gas.total_smoke(), elapsed * 1000.0 / f64::from(steps.max(1)));

        let mut frame = Frame::new(720, 960);
        draw_mesh(&mut frame, &cam, &light, Mat4::IDENTITY, &ground, &[Vec3::Y; 4], None, &[0, 1, 2, 0, 2, 3], Vec3::new(0.2, 0.19, 0.18), true, 0.0);
        frame.sky(Vec3::new(0.62, 0.7, 0.8), Vec3::new(0.16, 0.3, 0.6));
        let volume = Volume {
            dims: [n[0] as usize, n[1] as usize, n[2] as usize],
            origin: domain.origin,
            cell,
            density: &gas.smoke,
            temperature: None,
            flame: None,
            extinction: 9.0,
            albedo: Vec3::splat(0.9),
            emit: &none,
        };
        draw_volume(&mut frame, &cam, &light, &volume);
        frame.image.save_png(&out.join(format!("plume-{shot:.1}.png")))?;
        pictures.push(frame.image);
    }
    sheet(&pictures, pictures.len()).save_png(&out.join("plume-sheet.png"))?;
    println!("wrote {} pictures to {}", pictures.len() + 1, out.display());
    Ok(())
}
