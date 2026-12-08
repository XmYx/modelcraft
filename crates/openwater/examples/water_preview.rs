//! A dam break, simulated on the GPU, meshed and drawn at a few moments.
//!
//! ```text
//! cargo run --release -p openwater --example water_preview -- <out dir> [cells along the height] [crowding]
//! ```
//!
//! Writes `<out dir>/dam-<seconds>.png` and `<out dir>/dam-sheet.png`, and prints the particle
//! count and the time a step and a mesh take.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3};
use openfx_preview::{Camera, Frame, Light, draw_mesh, sheet};
use opengrid::gpu::Gpu;
use openwater::liquid::{LiquidSettings, LiquidSolver, Tank, fill_box};
use openwater::surface::{SurfaceSettings, surface};

/// The colour of a point of the water's surface seen from `eye`: the sky mirrored by Fresnel's
/// law (Schlick's form, 2 % head-on), the sun's highlight, and the body colour underneath.
fn water_colour(p: Vec3, n: Vec3, eye: Vec3, to_sun: Vec3) -> Vec3 {
    let view = (eye - p).try_normalize().unwrap_or(Vec3::Y);
    let n = if n.dot(view) < 0.0 { -n } else { n };
    let cos = n.dot(view).clamp(0.0, 1.0);
    let fresnel = 0.02 + 0.98 * (1.0 - cos).powi(5);
    let mirrored = 2.0 * n.dot(view) * n - view;
    let up = mirrored.y.max(0.0).sqrt();
    let sky = Vec3::new(0.72, 0.8, 0.9).lerp(Vec3::new(0.2, 0.42, 0.85), up) * 1.4;
    let highlight = mirrored.dot(to_sun).max(0.0).powf(260.0) * 24.0;
    let body = Vec3::new(0.015, 0.09, 0.13) + Vec3::new(0.03, 0.2, 0.24) * n.dot(to_sun).max(0.0) * 0.6;
    body.lerp(sky, fresnel) + Vec3::splat(highlight)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target-shots/water".into()));
    let resolution: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(64).clamp(24, 160);
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter on this machine: nothing to preview");
        return Ok(());
    };
    println!("adapter: {} ({})", gpu.adapter, gpu.backend);

    // A tank 2 m long, 1.8 m high and 0.8 m deep with a column of water held at one end. The
    // resolution counts the cells in the first 1.2 m of its height.
    let cell = 1.2 / resolution as f32;
    let tank = Tank::new(Vec3::ZERO, cell, [(2.0 / cell).round() as u32, (1.8 / cell).round() as u32, (0.8 / cell).round() as u32])?;
    let size = tank.size();
    let column = fill_box(&tank, Vec3::ZERO, Vec3::new(0.5, 0.9, size.z), 2, 0.7, 4);
    let mut settings = LiquidSettings::default();
    if let Some(crowding) = args.next().and_then(|a| a.parse().ok()) {
        settings.crowding = crowding;
    }
    let mut solver = LiquidSolver::new(Arc::new(gpu), tank, settings, column.len())?;
    solver.add(&column, Vec3::ZERO);
    let n = tank.interior();
    println!("tank: {} x {} x {} cells of {:.1} mm, {} particles", n[0], n[1], n[2], cell * 1000.0, column.len());

    let centre = size * 0.5;
    let cam = Camera { eye: Vec3::new(centre.x + 0.5, 1.7, 4.6), target: Vec3::new(centre.x, 0.62, centre.z), up: Vec3::Y, fov_y_deg: 34.0 };
    let to_sun = Vec3::new(-0.45, 0.75, 0.5).normalize();
    let room = Light { dir_to_light: to_sun, ..Light::default() };
    // The water's colour is worked out per vertex, so it is drawn unlit.
    let unlit = Light { dir_to_light: Vec3::Y, color: Vec3::ZERO, ambient_sky: Vec3::ONE, ambient_ground: Vec3::ONE };
    let floor = [Vec3::new(-6.0, 0.0, -6.0), Vec3::new(8.0, 0.0, -6.0), Vec3::new(8.0, 0.0, 6.0), Vec3::new(-6.0, 0.0, 6.0)];
    let back = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(size.x, 0.0, 0.0), Vec3::new(size.x, size.y, 0.0), Vec3::new(0.0, size.y, 0.0)];
    let ends = [Vec3::new(size.x, 0.0, 0.0), Vec3::new(size.x, 0.0, size.z), Vec3::new(size.x, size.y, size.z), Vec3::new(size.x, size.y, 0.0)];

    let (fps, substeps) = (30.0f32, 12u32);
    let shots = [0.2f32, 0.5, 0.9, 1.4, 2.4];
    let mut pictures = Vec::new();
    let (mut frame_number, mut steps) = (0u32, 0u32);
    let started = Instant::now();
    for shot in shots {
        while (frame_number as f32) / fps < shot {
            solver.advance(1.0 / fps, substeps)?;
            frame_number += 1;
            steps += substeps;
        }
        let points = solver.read_positions()?;
        let per_step = started.elapsed().as_secs_f64() * 1000.0 / f64::from(steps.max(1));
        let meshing = Instant::now();
        let mesh = surface(&points, SurfaceSettings::for_spacing(cell * 0.5));
        println!(
            "t = {shot:.1} s: {} particles, {per_step:.2} ms per step so far, {} triangles meshed in {:.0} ms",
            points.len(),
            mesh.triangles(),
            meshing.elapsed().as_secs_f64() * 1000.0
        );

        let mut frame = Frame::new(1100, 700);
        draw_mesh(&mut frame, &cam, &room, Mat4::IDENTITY, &floor, &[Vec3::Y; 4], None, &[0, 1, 2, 0, 2, 3], Vec3::new(0.32, 0.3, 0.28), true, 0.0);
        draw_mesh(&mut frame, &cam, &room, Mat4::IDENTITY, &back, &[Vec3::Z; 4], None, &[0, 1, 2, 0, 2, 3], Vec3::new(0.42, 0.43, 0.45), true, 0.0);
        draw_mesh(&mut frame, &cam, &room, Mat4::IDENTITY, &ends, &[Vec3::NEG_X; 4], None, &[0, 1, 2, 0, 2, 3], Vec3::new(0.38, 0.39, 0.41), true, 0.0);
        frame.sky(Vec3::new(0.7, 0.76, 0.84), Vec3::new(0.25, 0.42, 0.72));
        let colours: Vec<Vec3> = mesh.positions.iter().zip(&mesh.normals).map(|(p, n)| water_colour(*p, *n, cam.eye, to_sun)).collect();
        draw_mesh(&mut frame, &cam, &unlit, Mat4::IDENTITY, &mesh.positions, &mesh.normals, Some(&colours), &mesh.indices, Vec3::ONE, true, 0.0);
        frame.image.save_png(&out.join(format!("dam-{shot:.1}.png")))?;
        pictures.push(frame.image);
    }
    sheet(&pictures, 3).save_png(&out.join("dam-sheet.png"))?;
    println!("wrote {} pictures to {}", pictures.len() + 1, out.display());
    Ok(())
}
