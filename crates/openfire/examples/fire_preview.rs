//! The fire presets, simulated on the GPU and drawn at two moments each.
//!
//! ```text
//! cargo run --release -p openfire --example fire_preview -- <out dir> [cells along the height] [preset|all] [name=number ...]
//! ```
//!
//! Writes `<out dir>/<preset>-<n>.png` and `<out dir>/fire-sheet.png`, and prints the grid, the
//! time a step takes, and how hot and how tall each flame is.
//!
//! The `name=number` pairs change a setting for a trial run: `fire.<field>` and `gas.<field>`
//! set a field of the fire or gas settings, `fuel` and `pilot` scale the emitters' fuel rate
//! and set their temperature, `seconds` sets the time simulated, and `bright`, `thick` and
//! `ref` set the picture's flame brightness, smoke thickness and the temperature whose glow is
//! one.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3};
use openfire::blackbody::Glow;
use openfire::{Preset, solver};
use openfx_preview::{Camera, Frame, Light, Volume, draw_mesh, draw_volume, sheet};
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::rasterize;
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
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target-shots/fire".into()));
    let resolution: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(128).clamp(32, 384);
    let only = args.next().filter(|name| name != "all");
    let changes: Vec<(String, f64)> = args.filter_map(|a| a.split_once('=').and_then(|(k, v)| Some((k.to_string(), v.parse().ok()?)))).collect();
    let change = |name: &str| changes.iter().find(|(k, _)| k == name).map(|(_, v)| *v as f32);
    let Some(gpu) = Gpu::new() else {
        eprintln!("no GPU adapter on this machine: nothing to preview");
        return Ok(());
    };
    println!("adapter: {} ({})", gpu.adapter, gpu.backend);
    let gpu = Arc::new(gpu);
    // A camera's exposure for a wood or gas flame: soot at this temperature glows at one.
    let glow = Glow::new(change("ref").unwrap_or(1500.0));
    // Dusk: enough light to see the smoke, little enough for the flame to carry the picture.
    let light = Light {
        dir_to_light: Vec3::new(-0.6, 0.5, 0.5),
        color: Vec3::splat(0.35),
        ambient_sky: Vec3::new(0.035, 0.045, 0.07),
        ambient_ground: Vec3::new(0.012, 0.01, 0.008),
    };
    let ground = [Vec3::new(-60.0, 0.0, -60.0), Vec3::new(60.0, 0.0, -60.0), Vec3::new(60.0, 0.0, 60.0), Vec3::new(-60.0, 0.0, 60.0)];

    let mut pictures = Vec::new();
    for preset in Preset::ALL {
        if only.as_deref().is_some_and(|name| name != preset.name()) {
            continue;
        }
        let mut setup = preset.setup();
        for (name, number) in &changes {
            if let Some(field) = name.strip_prefix("fire.") {
                match patched(&setup.fire, field, *number) {
                    Some(fire) => setup.fire = fire,
                    None => eprintln!("no fire setting {field}"),
                }
            } else if let Some(field) = name.strip_prefix("gas.") {
                match patched(&setup.gas, field, *number) {
                    Some(gas) => setup.gas = gas,
                    None => eprintln!("no gas setting {field}"),
                }
            }
        }
        for emitter in &mut setup.emitters {
            emitter.fuel *= change("fuel").unwrap_or(1.0);
            emitter.temperature = change("pilot").unwrap_or(emitter.temperature);
        }
        let domain = setup.domain(resolution)?;
        let mut gas = solver(gpu.clone(), domain, setup.gas.clone(), &setup.fire)?;
        gas.set_sources(&rasterize(&domain, &setup.emitters))?;
        gas.reset(21);
        let n = domain.interior();
        let size = domain.size();
        println!("{}: {} x {} x {} cells of {:.1} mm", preset.name(), n[0], n[1], n[2], domain.cell * 1000.0);

        // Small fires are fast: the time shown and the step both scale with the size.
        let seconds = change("seconds").unwrap_or(match preset {
            Preset::Candle => 1.2,
            Preset::Campfire => 4.0,
            Preset::Torch => 1.6,
            Preset::Blaze => 7.0,
        });
        let (fps, substeps) = (30.0f32, if preset == Preset::Torch { 6u32 } else { 3 });
        let frames = ((seconds * fps).round() as u32).max(2);
        let centre = domain.origin + size * 0.5;
        let cam = Camera {
            eye: centre + Vec3::new(size.x * 0.25, -size.y * 0.08, size.y * 1.75),
            target: centre - Vec3::Y * size.y * 0.06,
            up: Vec3::Y,
            fov_y_deg: 36.0,
        };
        // Brightness and smoke thickness per metre scale with the fire, so a candle and a
        // blaze both fill their picture.
        let brightness = change("bright").unwrap_or(110.0) / size.x;
        let extinction = change("thick").unwrap_or(16.0) / size.x;
        let emit = |kelvin: f32, flame: f32| glow.radiance(kelvin, flame) * brightness;

        let started = Instant::now();
        for frame_number in 1..=frames {
            gas.advance(1.0 / fps, substeps)?;
            if frame_number != frames / 2 && frame_number != frames {
                continue;
            }
            let state = gas.read_frame()?;
            let per_step = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frame_number * substeps);
            let hottest = state.temperature.iter().fold(0.0f32, |m, t| m.max(*t));
            let row = |c: usize| (c / n[0] as usize) % n[1] as usize;
            // The flame as a camera sees it: burning (or hot soot) and above 1000 K.
            let bright: Vec<usize> =
                state.flame.iter().zip(&state.temperature).enumerate().filter(|(_, (f, t))| **f > 0.05 && **t > 1000.0).map(|(c, _)| c).collect();
            let top = bright.iter().map(|c| row(*c)).max().unwrap_or(0);
            let mean_k = bright.iter().map(|c| f64::from(state.temperature[*c])).sum::<f64>() / bright.len().max(1) as f64;
            println!(
                "  t = {:.2} s: hottest {hottest:.0} K, {} glowing cells at a mean of {mean_k:.0} K up to {:.2} m, smoke {:.1}, {per_step:.2} ms per step",
                frame_number as f32 / fps,
                bright.len(),
                (top as f32 + 1.0) * domain.cell,
                state.total_smoke()
            );
            let mut frame = Frame::new(600, 800);
            draw_mesh(&mut frame, &cam, &light, Mat4::IDENTITY, &ground, &[Vec3::Y; 4], None, &[0, 1, 2, 0, 2, 3], Vec3::new(0.3, 0.27, 0.24), true, 0.0);
            frame.sky(Vec3::new(0.05, 0.05, 0.075), Vec3::new(0.004, 0.006, 0.016));
            let volume = Volume {
                dims: [n[0] as usize, n[1] as usize, n[2] as usize],
                origin: domain.origin,
                cell: domain.cell,
                density: &state.smoke,
                temperature: Some(&state.temperature),
                flame: Some(&state.flame),
                extinction,
                albedo: Vec3::splat(0.55),
                emit: &emit,
            };
            draw_volume(&mut frame, &cam, &light, &volume);
            let which = if frame_number == frames { 2 } else { 1 };
            frame.image.save_png(&out.join(format!("{}-{which}.png", preset.name())))?;
            pictures.push(frame.image);
        }
    }
    if !pictures.is_empty() {
        sheet(&pictures, 4).save_png(&out.join("fire-sheet.png"))?;
    }
    println!("wrote {} pictures to {}", pictures.len(), out.display());
    Ok(())
}
