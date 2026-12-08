//! Renders every species preset for judging shape and colour against photographs.
//!
//! `cargo run -p openflora --example flora_preview -- <out-dir>` writes `<out-dir>/<species>.png`
//! (900 × 1100, a three-quarter view at eye level) and `<out-dir>/sheet.png` with all species side
//! by side, and prints each plant's statistics. With `FLORA_VARIANTS` set it also renders a few
//! parameter variations into `<out-dir>/variants/` for tuning.
//!
//! Leaves and wood are darkened by the leaf area between them and the sun and the sky (a coarse
//! leaf-density grid marched toward the light), and the ground receives the crown's shadow, since
//! the preview rasteriser has no shadows of its own.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::{Mat4, Vec3};
use openflora::{FloraParams, Plant, Species, generate};
use openfx_preview::{Camera, Frame, Image, Light, draw_mesh, sheet};

const WIDTH: usize = 900;
const HEIGHT: usize = 1100;

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).map_or_else(|| PathBuf::from("target-shots/flora"), PathBuf::from);
    std::fs::create_dir_all(&dir)?;
    let mut tiles = Vec::new();
    for species in Species::ALL {
        let params = FloraParams::preset(species);
        let image = shoot(species.name(), &params, 7, &dir.join(format!("{}.png", species.name())))?;
        tiles.push(half(&image));
    }
    sheet(&tiles, tiles.len().max(1)).save_png(&dir.join("sheet.png"))?;
    if std::env::var_os("FLORA_VARIANTS").is_some() {
        let vdir = dir.join("variants");
        let mut vtiles = Vec::new();
        for (name, params) in variants() {
            let image = shoot(&name, &params, 7, &vdir.join(format!("{name}.png")))?;
            vtiles.push(half(&image));
        }
        sheet(&vtiles, 4).save_png(&vdir.join("sheet.png"))?;
    }
    Ok(())
}

fn tweak(species: Species, f: impl FnOnce(&mut FloraParams)) -> FloraParams {
    let mut p = FloraParams::preset(species);
    f(&mut p);
    p
}

/// Parameter variations for tuning the presets.
fn variants() -> Vec<(String, FloraParams)> {
    vec![
        ("broadleaf_vigour".to_string(), tweak(Species::Broadleaf, |p| p.vigour = 2.6)),
        (
            "broadleaf_decurrent".to_string(),
            tweak(Species::Broadleaf, |p| {
                p.apical_control = 0.45;
                p.light_weight = 0.5;
            }),
        ),
        (
            "broadleaf_coarse".to_string(),
            tweak(Species::Broadleaf, |p| {
                p.internode_length = 0.4;
                p.shed_threshold = 0.1;
            }),
        ),
        (
            "conifer_softer".to_string(),
            tweak(Species::Conifer, |p| {
                p.apical_control = 0.56;
                p.vigour = 2.8;
            }),
        ),
        (
            "willow_long".to_string(),
            tweak(Species::Willow, |p| {
                p.tropism_twig = -0.3;
                p.sag = 20.0;
            }),
        ),
        ("birch_pendulous".to_string(), tweak(Species::Birch, |p| p.tropism_twig = -0.35)),
        ("broadleaf_autumn".to_string(), tweak(Species::Broadleaf, |p| p.season = 0.8)),
        ("broadleaf_lod2".to_string(), tweak(Species::Broadleaf, |p| p.lod = 2)),
    ]
}

fn shoot(name: &str, params: &FloraParams, seed: u64, path: &Path) -> Result<Image, Box<dyn Error>> {
    let t0 = Instant::now();
    let plant = generate(params, seed)?;
    let generated = t0.elapsed().as_secs_f32();
    let t1 = Instant::now();
    let image = render(&plant, params.species).image;
    let rendered = t1.elapsed().as_secs_f32();
    image.save_png(path)?;
    let s = plant.stats;
    println!(
        "{name:<20} height {:6.2} m  crown r {:5.2} m  trunk r {:.3} m  lowest branch {:5.2} m  stems {:2}  internodes {:6}  leaves {:6}  triangles {:8}  years {:3}  generate {generated:.2} s  render {rendered:.2} s",
        s.height, s.crown_radius, s.trunk_radius, s.lowest_branch, s.stems, s.internodes, s.leaves, s.triangles, s.years,
    );
    for y in &plant.history {
        println!(
            "    year {:3}  internodes {:6}  added {:5}  shed {:4}  buds {:6}  mean Q {:.3}  height {:6.2} m  crown r {:5.2} m  orders {}",
            y.year,
            y.internodes,
            y.added,
            y.shed,
            y.buds,
            y.mean_light,
            y.height,
            y.crown_radius,
            y.max_order + 1,
        );
    }
    Ok(image)
}

/// Half-size copy (2 × 2 box filter).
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

/// Leaf area density on a coarse grid, for light falloff through the crown.
struct Density {
    origin: Vec3,
    cell: f32,
    n: [usize; 3],
    sigma: Vec<f32>,
}

impl Density {
    fn new(plant: &Plant, lo: Vec3, hi: Vec3) -> Density {
        let ext = (hi - lo).max(Vec3::splat(0.05));
        let cell = (ext.max_element() / 40.0).max(0.02);
        let n = [(ext.x / cell) as usize + 2, (ext.y / cell) as usize + 2, (ext.z / cell) as usize + 2];
        let origin = lo - Vec3::splat(cell * 0.5);
        let mut sigma = vec![0.0f32; n[0] * n[1] * n[2]];
        let leaf_area = leaf_area(&plant.leaf_shape);
        let volume = cell * cell * cell;
        let mut d = Density { origin, cell, n, sigma: Vec::new() };
        for l in &plant.leaves {
            let s = l.matrix.y_axis.truncate().length();
            let c = l.matrix.transform_point3(Vec3::new(0.0, 0.5, 0.0));
            if let Some(i) = d.index(c)
                && let Some(v) = sigma.get_mut(i)
            {
                // Extinction = projection factor 0.5 × leaf area per volume.
                *v += 0.5 * leaf_area * s * s / volume;
            }
        }
        for t in plant.wood.indices.as_chunks::<3>().0.iter().step_by(3) {
            let a = plant.wood.positions[t[0] as usize];
            let b = plant.wood.positions[t[1] as usize];
            let c = plant.wood.positions[t[2] as usize];
            let area = 0.5 * (b - a).cross(c - a).length() * 3.0;
            if let Some(i) = d.index((a + b + c) / 3.0)
                && let Some(v) = sigma.get_mut(i)
            {
                *v += 0.25 * area / volume;
            }
        }
        d.sigma = sigma;
        d
    }

    fn index(&self, p: Vec3) -> Option<usize> {
        let f = (p - self.origin) / self.cell;
        if f.x < 0.0 || f.y < 0.0 || f.z < 0.0 {
            return None;
        }
        let (x, y, z) = (f.x as usize, f.y as usize, f.z as usize);
        if x >= self.n[0] || y >= self.n[1] || z >= self.n[2] {
            return None;
        }
        Some((z * self.n[1] + y) * self.n[0] + x)
    }

    /// Fraction of light reaching `from` along `dir`.
    fn transmit(&self, from: Vec3, dir: Vec3) -> f32 {
        let step = self.cell * 0.75;
        let mut p = from + dir * step;
        let mut tau = 0.0;
        let limit = self.n[0] + self.n[1] + self.n[2];
        for _ in 0..limit * 2 {
            match self.index(p) {
                Some(i) => tau += self.sigma.get(i).copied().unwrap_or(0.0) * step,
                None if p.y > self.origin.y + self.cell * self.n[1] as f32 => break,
                None => {}
            }
            p += dir * step;
        }
        (-tau).exp()
    }

    fn shade(&self, p: Vec3, sun: Vec3) -> f32 {
        let s = self.transmit(p, sun);
        let sky = self.transmit(p, Vec3::Y);
        0.18 + 0.52 * s + 0.3 * sky
    }
}

fn leaf_area(m: &openflora::MeshData) -> f32 {
    m.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let (a, b, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
            0.5 * (b - a).cross(c - a).length()
        })
        .sum()
}

/// A square grid of `cells` × `cells` quads, `2 × half` wide, centred on `center`, with a colour
/// per vertex.
fn grid(center: Vec3, half: f32, cells: u32, color: impl Fn(Vec3) -> Vec3) -> (Vec<Vec3>, Vec<Vec3>, Vec<u32>) {
    let mut pos = Vec::new();
    let mut col = Vec::new();
    for j in 0..=cells {
        for i in 0..=cells {
            let p = center + Vec3::new(-half + 2.0 * half * i as f32 / cells as f32, 0.0, -half + 2.0 * half * j as f32 / cells as f32);
            pos.push(p);
            col.push(color(p));
        }
    }
    let mut idx = Vec::new();
    for j in 0..cells {
        for i in 0..cells {
            let a = j * (cells + 1) + i;
            let b = a + 1;
            let c = a + cells + 1;
            let d = c + 1;
            idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    (pos, col, idx)
}

fn bark_color(s: Species) -> Vec3 {
    match s {
        Species::Birch => Vec3::new(0.55, 0.53, 0.49),
        Species::Conifer => Vec3::new(0.11, 0.075, 0.055),
        Species::Palm => Vec3::new(0.24, 0.21, 0.17),
        Species::Fern => Vec3::new(0.07, 0.1, 0.035),
        Species::Shrub => Vec3::new(0.12, 0.1, 0.08),
        _ => Vec3::new(0.13, 0.11, 0.09),
    }
}

fn render(plant: &Plant, species: Species) -> Frame {
    // Bounds of everything drawn.
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut see = |p: Vec3| {
        if p.is_finite() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
    };
    plant.wood.positions.iter().for_each(|&p| see(p));
    plant.blades.positions.iter().for_each(|&p| see(p));
    for l in &plant.leaves {
        see(l.matrix.transform_point3(Vec3::ZERO));
        see(l.matrix.transform_point3(Vec3::Y));
    }
    if lo.x > hi.x {
        lo = Vec3::ZERO;
        hi = Vec3::ONE;
    }
    lo.y = lo.y.max(0.0);
    let h = hi.y.max(0.1);
    let center = Vec3::new((lo.x + hi.x) * 0.5, h * 0.48, (lo.z + hi.z) * 0.5);
    let half_w = ((hi.x - lo.x).max(hi.z - lo.z) * 0.5).max(0.05);
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let fov: f32 = 30.0;
    let need = (h * 0.56).max(half_w * 1.1 / aspect);
    let dist = need / (fov.to_radians() * 0.5).tan();
    let az = 35f32.to_radians();
    let toward_eye = Vec3::new(az.sin(), 0.0, az.cos());
    let eye_y = if h > 3.0 { 1.7 } else { h * 0.85 };
    let eye = Vec3::new(center.x, eye_y, center.z) + toward_eye * dist;
    let cam = Camera { eye, target: center, up: Vec3::Y, fov_y_deg: fov };
    let right = Vec3::new(az.cos(), 0.0, -az.sin());
    let sun = (-right * 0.55 + Vec3::Y * 0.75 + toward_eye * 0.35).normalize();
    let light = Light { dir_to_light: sun, ..Light::default() };
    let density = Density::new(plant, lo - Vec3::splat(0.2), hi + Vec3::splat(0.2));

    let mut frame = Frame::new(WIDTH, HEIGHT);
    // Ground: a large plane and a finer patch around the plant that receives the crown's shadow.
    let ground = Vec3::new(0.085, 0.085, 0.05);
    let haze = Vec3::new(0.62, 0.68, 0.74) / ground;
    let (far_p, far_c, far_i) = grid(Vec3::new(center.x, 0.0, center.z), 400.0, 80, |p| {
        let t = ((p - eye).length() / 400.0).clamp(0.0, 1.0);
        Vec3::ONE.lerp(haze, t * t * 0.8)
    });
    let far_n = vec![Vec3::Y; far_p.len()];
    draw_mesh(&mut frame, &cam, &light, Mat4::IDENTITY, &far_p, &far_n, Some(&far_c), &far_i, ground, true, 0.0);
    let patch = (half_w * 3.0).max(h * 1.5).max(1.0);
    let (gp, gc, gi) = grid(Vec3::new(center.x, 0.003, center.z), patch, 90, |p| Vec3::splat(0.3 + 0.7 * density.transmit(p, sun)));
    let gn = vec![Vec3::Y; gp.len()];
    draw_mesh(&mut frame, &cam, &light, Mat4::IDENTITY, &gp, &gn, Some(&gc), &gi, ground, true, 0.0);

    // Wood.
    let wc: Vec<Vec3> = plant.wood.positions.iter().map(|&p| Vec3::splat(density.shade(p, sun))).collect();
    draw_mesh(
        &mut frame,
        &cam,
        &light,
        Mat4::IDENTITY,
        &plant.wood.positions,
        &plant.wood.normals,
        Some(&wc),
        &plant.wood.indices,
        bark_color(species),
        false,
        0.0,
    );

    // Grass blades.
    if !plant.blades.is_empty() {
        let bc: Vec<Vec3> = plant
            .blades
            .positions
            .iter()
            .zip(&plant.blades.uvs)
            .map(|(&p, uv)| Vec3::new(0.09, 0.19, 0.04) * (0.55 + 0.6 * uv.y) * density.shade(p, sun))
            .collect();
        draw_mesh(
            &mut frame,
            &cam,
            &light,
            Mat4::IDENTITY,
            &plant.blades.positions,
            &plant.blades.normals,
            Some(&bc),
            &plant.blades.indices,
            Vec3::ONE,
            true,
            0.35,
        );
    }

    // Leaves, baked into one mesh.
    let shape = &plant.leaf_shape;
    let nv = shape.positions.len();
    let mut lp = Vec::with_capacity(plant.leaves.len() * nv);
    let mut ln = Vec::with_capacity(plant.leaves.len() * nv);
    let mut lc = Vec::with_capacity(plant.leaves.len() * nv);
    let mut li = Vec::with_capacity(plant.leaves.len() * shape.indices.len());
    for l in &plant.leaves {
        let base = lp.len() as u32;
        let tint = Vec3::from_array(l.tint) * density.shade(l.matrix.transform_point3(Vec3::new(0.0, 0.5, 0.0)), sun);
        for (p, n) in shape.positions.iter().zip(&shape.normals) {
            lp.push(l.matrix.transform_point3(*p));
            ln.push(l.matrix.transform_vector3(*n).normalize_or_zero());
            lc.push(tint);
        }
        li.extend(shape.indices.iter().map(|i| i + base));
    }
    draw_mesh(&mut frame, &cam, &light, Mat4::IDENTITY, &lp, &ln, Some(&lc), &li, Vec3::ONE, true, 0.4);

    frame.sky(Vec3::new(0.72, 0.8, 0.9), Vec3::new(0.25, 0.42, 0.75));
    frame
}
