//! Renders the ocean presets as pictures: `cargo run --release -p openwater --example ocean_preview -- <outdir>`.
//!
//! For every preset it writes `<outdir>/<preset>.png` (the sea seen from a few metres above the
//! water, looking toward the horizon with the sun low and to the side) and a `sheet.png` with all
//! of them, prints the significant wave height of each and times `Ocean::update`.
//!
//! The picture is ray marched against the displaced height field (the horizontal displacement is
//! undone by a short fixed-point iteration). Shading: Schlick Fresnel (F0 = 0.02) between a
//! reflected analytic sky and a subsurface colour that is lighter and greener on thin crests;
//! sun glitter from a GGX lobe whose roughness comes from the slope variance the mip filtering
//! removed; foam from the simulated foam field broken up by value noise; fog toward the horizon.

use glam::{Vec2, Vec3};
use openfx_preview::{Camera, Image, sheet};
use openwater::rng::mix64;
use openwater::{Ocean, OceanParams};
use rayon::prelude::*;
use std::path::PathBuf;
use std::time::Instant;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const F0: f32 = 0.02;
const SUN_RADIUS: f32 = 0.0047;
/// Beyond this distance the sea is treated as the flat plane.
const FAR: f32 = 3500.0;
const MAX_STEPS: usize = 6000;
const FOV_Y_DEG: f32 = 36.0;

struct Look {
    name: &'static str,
    params: OceanParams,
    /// Sun elevation above the horizon, degrees.
    sun_elevation: f32,
    /// Sun azimuth to the right of the view direction, degrees.
    sun_azimuth: f32,
    /// 0 clear sky, 1 uniform cloud.
    overcast: f32,
    /// Visibility distance of the haze, metres.
    visibility: f32,
    exposure: f32,
}

fn looks() -> Vec<Look> {
    vec![
        Look { name: "calm", params: OceanParams::calm(), sun_elevation: 9.0, sun_azimuth: 24.0, overcast: 0.0, visibility: 22_000.0, exposure: 1.0 },
        Look { name: "breeze", params: OceanParams::breeze(), sun_elevation: 11.0, sun_azimuth: 28.0, overcast: 0.15, visibility: 18_000.0, exposure: 1.0 },
        Look { name: "gale", params: OceanParams::gale(), sun_elevation: 12.0, sun_azimuth: 30.0, overcast: 0.55, visibility: 9_000.0, exposure: 1.0 },
        Look { name: "storm", params: OceanParams::storm(), sun_elevation: 8.0, sun_azimuth: 20.0, overcast: 0.9, visibility: 5_000.0, exposure: 1.0 },
    ]
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

fn hash01(ix: i32, iz: i32) -> f32 {
    let h = mix64((u64::from(ix as u32) << 32) | u64::from(iz as u32));
    (h >> 40) as f32 / 16_777_216.0
}

fn value_noise(x: f32, z: f32) -> f32 {
    let (fx, fz) = (x.floor(), z.floor());
    let (tx, tz) = (x - fx, z - fz);
    let (sx, sz) = (tx * tx * (3.0 - 2.0 * tx), tz * tz * (3.0 - 2.0 * tz));
    let (ix, iz) = (fx as i32, fz as i32);
    let a = hash01(ix, iz);
    let b = hash01(ix + 1, iz);
    let c = hash01(ix, iz + 1);
    let d = hash01(ix + 1, iz + 1);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sz
}

/// Fractal value noise in 0..1; octaves finer than the pixel footprint fade out.
fn fbm(x: f32, z: f32, footprint: f32) -> f32 {
    let (mut amp, mut freq, mut sum, mut norm) = (0.5f32, 0.7f32, 0.0f32, 0.0f32);
    for octave in 0..6 {
        let fade = 1.0 - smoothstep(0.3, 0.9, footprint * freq);
        let off = octave as f32 * 17.3;
        sum += amp * fade * value_noise(x * freq + off, z * freq - off);
        norm += amp * fade;
        amp *= 0.5;
        freq *= 2.3;
    }
    if norm > 1e-4 { sum / norm } else { 0.5 }
}

struct Scene<'a> {
    ocean: &'a Ocean,
    sun_dir: Vec3,
    sun_irradiance: f32,
    overcast: f32,
    visibility: f32,
    hs: f32,
    /// Highest possible surface height.
    top: f32,
    pixel_angle: f32,
    sky_avg: Vec3,
}

impl Scene<'_> {
    fn sun_visibility(&self) -> f32 {
        1.0 - 0.9 * self.overcast
    }

    fn sky(&self, d: Vec3, disc: bool) -> Vec3 {
        let e = d.y.clamp(0.0, 1.0);
        let t = (1.0 - e).powf(7.0);
        let clear = Vec3::new(0.05, 0.15, 0.42).lerp(Vec3::new(0.46, 0.60, 0.84), t);
        let grey = Vec3::new(0.26, 0.29, 0.34).lerp(Vec3::new(0.50, 0.53, 0.57), t);
        let mut c = clear.lerp(grey, self.overcast);
        // clouds: noise on a plane overhead, thinning toward the horizon
        let plane = Vec2::new(d.x, d.z) / (e + 0.1);
        let foot = 0.0015 / ((e + 0.1) * (e + 0.1));
        let n = fbm(plane.x * 0.9 + 31.0, plane.y * 0.9 - 7.0, foot);
        let density = smoothstep(0.62 - 0.4 * self.overcast, 0.85 - 0.25 * self.overcast, n) * (0.35 + 0.65 * self.overcast.max(0.3));
        let cloud = Vec3::new(0.80, 0.82, 0.85).lerp(Vec3::new(0.30, 0.32, 0.36), self.overcast * (1.0 - n) * 1.2);
        c = c.lerp(cloud * (0.6 + 0.4 * (1.0 - t)), density * (1.0 - 0.6 * t));
        let cs = d.dot(self.sun_dir).clamp(0.0, 1.0);
        let vis = self.sun_visibility();
        let glow = cs.powf(8.0) * 0.10 + cs.powf(60.0) * 0.5 + cs.powf(500.0) * 2.0;
        c += Vec3::new(1.0, 0.78, 0.5) * glow * vis;
        if disc && cs > SUN_RADIUS.cos() && self.overcast < 0.75 {
            c += Vec3::new(1.0, 0.92, 0.8) * 60.0 * vis * vis;
        }
        c
    }

    /// Height of the displaced surface above `(x, z)` and the rest position it belongs to.
    fn surface(&self, x: f32, z: f32, near: bool) -> (f32, Vec2) {
        let (mut x0, mut z0) = (x, z);
        if near {
            for _ in 0..2 {
                let d = self.ocean.displacement_at(x0, z0);
                x0 = x - d.x;
                z0 = z - d.z;
            }
        }
        (self.ocean.displacement_at(x0, z0).y, Vec2::new(x0, z0))
    }

    /// Distance to the water and the rest position hit, or `None` for the sky.
    fn trace(&self, o: Vec3, d: Vec3) -> Option<(f32, Vec2)> {
        let top = self.top;
        if d.y >= 0.0 && o.y >= top {
            return None;
        }
        let f_at = |t: f32| {
            let p = o + d * t;
            let (h, rest) = self.surface(p.x, p.z, t < 500.0);
            (p.y - h, rest)
        };
        let mut t0 = 0.0f32;
        if o.y > top && d.y < 0.0 {
            t0 = (o.y - top) / -d.y;
        }
        let (mut prev_f, rest0) = f_at(t0);
        if prev_f <= 0.0 {
            return Some((t0, rest0));
        }
        let mut prev_t = t0;
        let horizontal = (1.0 - d.y * d.y).max(0.0).sqrt();
        let rate = ((-d.y).max(0.0) + 1.3 * horizontal).max(0.05);
        for _ in 0..MAX_STEPS {
            let step = (prev_f * 0.7 / rate).max(0.012 * prev_t + 0.05);
            let t_new = prev_t + step;
            if t_new > FAR {
                break;
            }
            let (f, rest) = f_at(t_new);
            if f <= 0.0 {
                let (mut lo, mut hi, mut rest_hi) = (prev_t, t_new, rest);
                for _ in 0..10 {
                    let mid = 0.5 * (lo + hi);
                    let (fm, rm) = f_at(mid);
                    if fm > 0.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                        rest_hi = rm;
                    }
                }
                return Some((hi, rest_hi));
            }
            prev_t = t_new;
            prev_f = f;
            let y = o.y + d.y * t_new;
            if y > top {
                if d.y >= 0.0 {
                    return None;
                }
                // skip down to the highest possible crest
                let t_top = (o.y - top) / -d.y;
                if t_top > prev_t {
                    prev_t = t_top;
                    prev_f = f_at(t_top).0;
                }
            }
        }
        if d.y < -1e-4 {
            let t = -o.y / d.y;
            Some((t, Vec2::new(o.x + d.x * t, o.z + d.z * t)))
        } else {
            None
        }
    }

    fn radiance(&self, o: Vec3, d: Vec3) -> Vec3 {
        match self.trace(o, d) {
            None => self.sky(d, true),
            Some((t, rest)) => self.shade(d, t, rest),
        }
    }

    fn shade(&self, d: Vec3, t: f32, rest: Vec2) -> Vec3 {
        let v = -d;
        let footprint = t * self.pixel_angle / (-d.y).max(0.12);
        let fs = self.ocean.sample_filtered(rest.x, rest.y, footprint);
        let sp = fs.point;
        let mut n = sp.normal;
        let mut ndv = n.dot(v);
        if ndv < 0.03 {
            n = (n + v * (0.03 - ndv)).normalize_or_zero();
            ndv = n.dot(v).max(0.03);
        }
        let fres = F0 + (1.0 - F0) * (1.0 - ndv).powi(5);
        let vis = self.sun_visibility();
        let l = self.sun_dir;
        let ndl = n.dot(l).max(0.0);

        // sky seen in the surface; reflections that point into another wave are darkened
        let mut r = d - n * (2.0 * n.dot(d));
        let occlusion = smoothstep(0.0, 0.35, -r.y);
        r.y = r.y.abs().max(0.01);
        let sky_r = self.sky(r.normalize_or_zero(), false) * (1.0 - 0.7 * occlusion);

        // body colour and subsurface scattering on crests lit from behind
        let sigma = (self.hs * 0.25).max(1e-3);
        let crest = smoothstep(0.4 * sigma, 2.4 * sigma, sp.displacement.y);
        let deep = Vec3::new(0.01, 0.07, 0.10);
        let ambient = luminance(self.sky_avg);
        let lit = ambient * 1.8 + self.sun_irradiance / std::f32::consts::PI * ndl * vis * 0.6;
        let body = deep * lit;
        let hdir = (l + n * 0.6).normalize_or_zero();
        let back = d.dot(hdir).clamp(0.0, 1.0).powi(4);
        let scatter = Vec3::new(0.04, 0.40, 0.32) * crest * (0.25 * ambient + 0.22 * self.sun_irradiance * vis * (0.15 + back)) * (0.4 + 0.6 * (1.0 - ndv));
        let water = (body + scatter) * (1.0 - fres) + sky_r * fres;

        // sun glitter: GGX with the roughness of the detail the filtering removed
        let alpha2 = (fs.roughness_variance + 4.0e-5).clamp(4.0e-5, 0.6);
        let h = (l + v).normalize_or_zero();
        let ndh = n.dot(h).max(0.0);
        let d_term = {
            let den = ndh * ndh * (alpha2 - 1.0) + 1.0;
            alpha2 / (std::f32::consts::PI * den * den)
        };
        let lambda = |x: f32| 0.5 * ((1.0 + alpha2 * (1.0 / (x * x) - 1.0)).sqrt() - 1.0);
        let g_term = if ndl > 1e-4 { 1.0 / (1.0 + lambda(ndv) + lambda(ndl)) } else { 0.0 };
        let fh = F0 + (1.0 - F0) * (1.0 - v.dot(h).clamp(0.0, 1.0)).powi(5);
        let glitter = fh * d_term * g_term / (4.0 * ndv) * self.sun_irradiance * vis;

        // foam, broken up by noise that fades with the footprint; a slow patchiness hides the
        // repetition of the tiles the foam fields live on
        let noise = fbm(rest.x, rest.y, footprint);
        let patch = fbm(rest.x * 0.04 + 100.0, rest.y * 0.04 - 40.0, footprint * 0.04);
        let x = sp.foam * (0.6 + 0.8 * noise) * 1.6 * (0.35 + 1.3 * smoothstep(0.25, 0.7, patch));
        let cover = smoothstep(0.25, 0.6, x);
        let sky_light = ambient * 1.4 * (0.55 + 0.45 * n.y);
        let foam_light = sky_light + self.sun_irradiance / std::f32::consts::PI * ndl * vis * 0.8;
        let bubbles = 0.75 + 0.5 * fbm(rest.x * 3.0, rest.y * 3.0, footprint * 3.0);
        let foam = Vec3::new(1.0, 0.98, 0.96) * 0.8 * foam_light * bubbles;

        let mut c = water * (1.0 - cover) + foam * cover;
        c += Vec3::new(1.0, 0.95, 0.85) * glitter * (1.0 - cover);

        // haze toward the horizon
        let fog = 1.0 - (-t / self.visibility).exp();
        let haze = self.sky(Vec3::new(d.x, 0.0, d.z).normalize_or_zero(), false);
        c * (1.0 - fog) + haze * fog
    }
}

/// Render one look to an image, with `ssaa` by `ssaa` samples per pixel.
fn render(look: &Look, ocean: &Ocean, ssaa: usize) -> Image {
    let hs = ocean.significant_wave_height();
    let top: f32 = (0..ocean.cascade_count()).map(|c| ocean.cascade_heights(c).into_iter().fold(0.0f32, f32::max)).sum::<f32>() * 1.05 + 0.1;
    let heading = 208.0f32.to_radians();
    let forward = Vec3::new(heading.cos(), 0.0, heading.sin());
    let right = Vec3::new(-forward.z, 0.0, forward.x);
    let sun_az = look.sun_azimuth.to_radians();
    let sun_el = look.sun_elevation.to_radians();
    let sun_h = forward * sun_az.cos() + right * sun_az.sin();
    let sun_dir = Vec3::new(sun_h.x * sun_el.cos(), sun_el.sin(), sun_h.z * sun_el.cos());

    let mut scene = Scene {
        ocean,
        sun_dir,
        sun_irradiance: 4.0,
        overcast: look.overcast,
        visibility: look.visibility,
        hs,
        top,
        pixel_angle: 2.0 * (FOV_Y_DEG.to_radians() * 0.5).tan() / HEIGHT as f32,
        sky_avg: Vec3::ZERO,
    };
    let up30 = Vec3::new(0.866, 0.5, 0.0);
    scene.sky_avg = scene.sky(Vec3::Y, false) * 0.4 + scene.sky(up30, false) * 0.6;

    // the eye sits a few metres above the water, higher in bigger seas, and above the local crest
    let ground = scene.surface(0.0, 0.0, true).0;
    let eye_y = (2.5 + 0.6 * hs).max(ground + 1.8);
    let eye = Vec3::new(0.0, eye_y, 0.0);
    let pitch = 6.0f32.to_radians();
    let target = eye + (forward * pitch.cos() + Vec3::new(0.0, -pitch.sin(), 0.0)) * 1000.0;
    let camera = Camera { eye, target, up: Vec3::Y, fov_y_deg: FOV_Y_DEG };
    let aspect = WIDTH as f32 / HEIGHT as f32;

    let mut image = Image::new(WIDTH, HEIGHT, Vec3::ZERO);
    let samples = (ssaa * ssaa) as f32;
    image.pixels.par_chunks_mut(WIDTH).enumerate().for_each(|(py, row)| {
        for (px, out) in row.iter_mut().enumerate() {
            let mut sum = Vec3::ZERO;
            for sy in 0..ssaa {
                for sx in 0..ssaa {
                    let u = (px as f32 + (sx as f32 + 0.5) / ssaa as f32) / WIDTH as f32;
                    let v = (py as f32 + (sy as f32 + 0.5) / ssaa as f32) / HEIGHT as f32;
                    let (o, d) = camera.ray(u, v, aspect);
                    let c = scene.radiance(o, d);
                    // clamp each sample so the sun's disc and glints do not ring after averaging
                    sum += c.min(Vec3::splat(24.0));
                }
            }
            *out = sum / samples * look.exposure;
        }
    });
    image
}

fn half(img: &Image) -> Image {
    let (w, h) = (img.width / 2, img.height / 2);
    let mut out = Image::new(w, h, Vec3::ZERO);
    for y in 0..h {
        for x in 0..w {
            let c = img.get(2 * x, 2 * y) + img.get(2 * x + 1, 2 * y) + img.get(2 * x, 2 * y + 1) + img.get(2 * x + 1, 2 * y + 1);
            out.put(x, y, c * 0.25);
        }
    }
    out
}

fn time_updates() {
    for (res, cascades) in [(256u32, 3u32), (256, 4), (512, 3), (512, 4)] {
        let params = OceanParams { resolution: res, cascades, ..OceanParams::gale() };
        let Ok(mut ocean) = Ocean::new(params, 1) else { continue };
        ocean.update(0.5);
        let runs = 8;
        let start = Instant::now();
        for i in 0..runs {
            ocean.update(1.0 + 0.1 * f64::from(i));
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
        println!("update, {res}x{res} x {cascades} cascades: {ms:.1} ms");
    }
}

fn main() -> std::io::Result<()> {
    let out = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("target-shots/ocean"));
    let ssaa = std::env::var("OCEAN_PREVIEW_SSAA").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(3).clamp(1, 4);
    time_updates();
    let mut images = Vec::new();
    for look in looks() {
        let started = Instant::now();
        let mut ocean = match Ocean::new(look.params.clone(), 20_261_208) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("{}: {e}", look.name);
                continue;
            }
        };
        // let the foam build up and fade the way it does in an animation
        for step in 1..=60 {
            ocean.update(0.1 * f64::from(step));
        }
        println!(
            "{}: Hs {:.2} m realised, {:.2} m analytic, mean-square slope {:.4}",
            look.name,
            ocean.significant_wave_height(),
            openwater::analytic_significant_wave_height(&look.params),
            ocean.mean_square_slope()
        );
        for c in 0..ocean.cascade_count() {
            let j = ocean.cascade_foam_jacobians(c);
            let foam = ocean.cascade_foam(c);
            let frac = |pred: &dyn Fn(f32) -> bool| j.iter().filter(|v| pred(**v)).count() as f32 / j.len().max(1) as f32;
            println!(
                "  cascade {c} ({:.1} m): J<0 {:.4}, J<0.3 {:.4}, J<0.6 {:.4}, J<0.8 {:.4}; foam>0.3 {:.4}, mean foam {:.4}",
                ocean.cascade_length(c).unwrap_or(0.0),
                frac(&|v| v < 0.0),
                frac(&|v| v < 0.3),
                frac(&|v| v < 0.6),
                frac(&|v| v < 0.8),
                foam.iter().filter(|f| **f > 0.3).count() as f32 / foam.len().max(1) as f32,
                foam.iter().sum::<f32>() / foam.len().max(1) as f32
            );
        }
        let image = render(&look, &ocean, ssaa);
        let path = out.join(format!("{}.png", look.name));
        image.save_png(&path)?;
        println!("  wrote {} in {:.1} s", path.display(), started.elapsed().as_secs_f64());
        images.push(image);
    }
    let halves: Vec<Image> = images.iter().map(half).collect();
    let path = out.join("sheet.png");
    sheet(&halves, 2).save_png(&path)?;
    println!("wrote {}", path.display());
    Ok(())
}
