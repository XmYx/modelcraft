use std::sync::{Arc, Mutex, MutexGuard};

use glam::Vec3;
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::{Emitter, Field, GasFrame, GasSettings, ROOM_K, Shape, rasterize};

use crate::blackbody::{Glow, blackbody_rgb, blackbody_xyz, colour_matching, planck};
use crate::{FireSettings, Preset, solver, stage};

/// One GPU test at a time, and a clear line when there is no adapter.
fn gpu() -> Option<(Arc<Gpu>, MutexGuard<'static, ()>)> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    match Gpu::new() {
        Some(gpu) => {
            eprintln!("GPU test on {} ({}, software: {})", gpu.adapter, gpu.backend, gpu.software);
            Some((Arc::new(gpu), turn))
        }
        None => {
            eprintln!("skipped: no GPU adapter on this machine");
            None
        }
    }
}

fn luminance(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[test]
fn plancks_law_peaks_where_wiens_law_says() {
    for kelvin in [3000.0, 5000.0, 6500.0] {
        let peak = (300..1500).map(f64::from).fold((0.0, 0.0), |best, nm| if planck(nm, kelvin) > best.1 { (nm, planck(nm, kelvin)) } else { best }).0;
        let wien = 2.897_771_955e6 / kelvin;
        assert!((peak - wien).abs() <= 2.0, "{kelvin} K peaks at {peak} nm, Wien's law says {wien} nm");
    }
    assert_eq!(planck(550.0, 0.0), 0.0);
    assert_eq!(planck(0.0, 3000.0), 0.0);
    assert_eq!(planck(550.0, 1.0), 0.0, "far too cold to glow, and no overflow");
}

#[test]
fn the_colour_matching_fit_has_the_standard_observers_shape() {
    let (mut peak, mut best, mut area) = (0.0, 0.0, [0.0f64; 3]);
    for nm in 380..=780 {
        let cmf = colour_matching(f64::from(nm));
        if cmf[1] > best {
            (peak, best) = (f64::from(nm), cmf[1]);
        }
        for (a, c) in area.iter_mut().zip(cmf) {
            *a += c;
        }
    }
    assert!((550.0..=562.0).contains(&peak), "the eye is most sensitive near 555 nm; the fit peaks at {peak}");
    // The three functions have equal areas (the equal-energy white), about 106.9.
    for a in area {
        assert!((a - 106.9).abs() < 4.0, "area {a}");
    }
}

#[test]
fn a_black_body_goes_from_red_through_orange_to_white_and_brightens_steeply() {
    let cool = blackbody_rgb(1200.0);
    assert!(cool[0] > 2.5 * cool[1] && cool[2] <= 0.05 * cool[1], "1200 K is deep orange-red: {cool:?}");
    let flame = blackbody_rgb(1900.0);
    assert!(flame[0] > 1.5 * flame[1] && flame[1] > 3.0 * flame[2], "1900 K is orange-yellow: {flame:?}");
    let day = blackbody_rgb(6500.0);
    let (lo, hi) = (day.iter().fold(f64::MAX, |m, c| m.min(*c)), day.iter().fold(0.0f64, |m, c| m.max(*c)));
    assert!(hi / lo < 1.2, "6500 K is nearly white: {day:?}");
    let mut last = 0.0;
    for kelvin in (800..=3000).step_by(100) {
        let now = blackbody_xyz(f64::from(kelvin))[1];
        assert!(now > last, "brightness rises with temperature at {kelvin} K");
        last = now;
    }
    let ratio = blackbody_xyz(2000.0)[1] / blackbody_xyz(1500.0)[1];
    assert!(ratio > 20.0 && ratio < 200.0, "2000 K is far brighter than 1500 K: {ratio}");
}

#[test]
fn the_glow_table_is_one_at_its_reference_and_dark_when_cold() {
    let glow = Glow::new(1900.0);
    let at = glow.colour(1900.0);
    let lum = luminance([f64::from(at.x), f64::from(at.y), f64::from(at.z)]);
    assert!((lum - 1.0).abs() < 0.05, "luminance {lum} at the reference");
    assert_eq!(glow.colour(300.0), Vec3::ZERO);
    assert_eq!(glow.colour(f32::NAN), Vec3::ZERO);
    assert!(glow.colour(9000.0).is_finite());
    assert!(glow.colour(1000.0).x < 0.01 * at.x, "1000 K is a faint glow next to 1900 K");
    assert_eq!(glow.radiance(1900.0, 0.0), Vec3::ZERO);
    assert_eq!(glow.radiance(1900.0, 5.0), at, "flame is capped at one");
    assert_eq!(Glow::new(f32::NAN).reference(), 2000.0);
    // Between table entries the colour is interpolated.
    let (a, b, mid) = (glow.colour(1500.0), glow.colour(1525.0), glow.colour(1512.5));
    assert!((mid - (a + b) * 0.5).length() < 1e-4 * b.length());
}

#[test]
fn settings_are_put_in_range_and_the_stage_carries_them() {
    let mut s = FireSettings { ignition: f32::NAN, burn_rate: -3.0, hottest: 10.0, expansion: f32::INFINITY, ..FireSettings::default() };
    s.sanitize();
    let d = FireSettings::default();
    assert_eq!(s.ignition, d.ignition);
    assert_eq!(s.burn_rate, 0.0);
    assert!(s.hottest >= s.ignition + 50.0);
    assert_eq!(s.expansion, d.expansion);
    let stage = stage(&d);
    assert_eq!(stage.entry, "fire_react");
    assert!(stage.source.contains("fn fire_react(") && stage.source.contains("struct Params") && stage.source.contains("fn cell_index("));
    assert_eq!(&stage.params[..8], &[d.ignition, d.burn_rate, d.heat, d.expansion, d.soot, d.hottest, 120.0, d.ember]);
    assert!(d.gas().hottest >= d.hottest);
}

#[test]
fn every_preset_has_its_fuel_inside_its_room() {
    for preset in Preset::ALL {
        let setup = preset.setup();
        let domain = setup.domain(64).unwrap();
        assert_eq!(domain.interior()[1], 64, "{}", preset.name());
        let sources = rasterize(&domain, &setup.emitters);
        let fuelled = sources.rates.iter().filter(|r| r[1] > 0.0).count();
        assert!(fuelled >= 4, "{}: {fuelled} cells give fuel at 64 cells of height", preset.name());
        assert!(sources.rates.iter().all(|r| r[2] == 0.0 || r[2] > setup.fire.ignition * 0.5), "{}: the pilot is hot", preset.name());
        let mut fire = setup.fire.clone();
        fire.sanitize();
        assert_eq!(fire, setup.fire, "{}: the preset is already in range", preset.name());
        let mut gas = setup.gas.clone();
        gas.sanitize();
        assert_eq!(gas, setup.gas, "{}: its gas settings too", preset.name());
    }
}

fn hottest(frame: &GasFrame) -> f32 {
    frame.temperature.iter().fold(0.0f32, |m, t| m.max(*t))
}

/// The highest interior row with a cell that glows visibly: it burns (or its soot is hot) and
/// it is above 1000 K.
fn flame_top(frame: &GasFrame) -> Option<usize> {
    let (nx, ny) = (frame.dims[0] as usize, frame.dims[1] as usize);
    frame.flame.iter().zip(&frame.temperature).enumerate().filter(|(_, (f, t))| **f > 0.05 && **t > 1000.0).map(|(c, _)| (c / nx) % ny).max()
}

#[test]
fn a_campfire_ignites_burns_upward_and_leaves_smoke() {
    let Some((gpu, _turn)) = gpu() else { return };
    let setup = Preset::Campfire.setup();
    let domain = setup.domain(48).unwrap();
    let mut solver = solver(gpu, domain, setup.gas.clone(), &setup.fire).unwrap();
    solver.set_sources(&rasterize(&domain, &setup.emitters)).unwrap();
    solver.reset(5);
    solver.advance(1.2, 36).unwrap();
    let frame = solver.read_frame().unwrap();
    assert!(frame.smoke.iter().chain(&frame.temperature).chain(&frame.flame).all(|v| v.is_finite()));
    let peak = hottest(&frame);
    let top = flame_top(&frame).expect("something burns brightly");
    let bed_top = ((0.06 + 0.16) / domain.cell) as usize;
    eprintln!("campfire at 48 cells: hottest {peak} K, flame up to row {top} (bed top {bed_top}), smoke {}", frame.total_smoke());
    assert!(peak > 1400.0, "the fire is hot: {peak} K");
    assert!(peak <= setup.fire.hottest * 1.25 + 1.0, "and not hotter than a flame: {peak} K");
    assert!(top > bed_top + 3, "the flame stands above its bed: row {top}, bed top {bed_top}");
    assert!(frame.total_smoke() > 0.5, "burning leaves smoke");
    assert!(frame.flame.iter().all(|f| (0.0..=1.0).contains(f)));
    let fuel = solver.read_field(Field::Fuel).unwrap();
    let burning = frame.flame.iter().filter(|f| **f > 0.05).count();
    let row = |c: usize| (c / domain.dims.nx as usize) % domain.dims.ny as usize;
    let (mut all, mut high) = (0.0f64, 0.0f64);
    for (c, f) in fuel.iter().enumerate() {
        all += f64::from(*f);
        if row(c) > 32 {
            high += f64::from(*f);
        }
    }
    eprintln!("{burning} cells burn; {high:.2} of {all:.2} units of fuel are in the top third of the room");
    assert!(burning > 30, "{burning} cells burn");
    assert!(high < 0.2 * all, "most of the fuel burns low: {high} of {all} is in the top third");
}

#[test]
fn fuel_without_a_pilot_does_not_burn() {
    let Some((gpu, _turn)) = gpu() else { return };
    let setup = Preset::Campfire.setup();
    let domain = setup.domain(32).unwrap();
    let mut solver = solver(gpu, domain, setup.gas.clone(), &setup.fire).unwrap();
    let cold: Vec<Emitter> = setup.emitters.iter().map(|e| Emitter { temperature: 0.0, smoke: 0.0, ..e.clone() }).collect();
    solver.set_sources(&rasterize(&domain, &cold)).unwrap();
    solver.advance(0.5, 12).unwrap();
    let frame = solver.read_frame().unwrap();
    assert!(frame.flame.iter().all(|f| *f == 0.0), "nothing burns below the ignition temperature");
    assert!(hottest(&frame) < ROOM_K + 1.0);
    assert_eq!(frame.total_smoke(), 0.0);
    assert!(solver.read_field(Field::Fuel).unwrap().iter().any(|f| *f > 0.5), "the fuel is there, unburnt");
}

#[test]
fn burning_gas_expands_and_pushes_the_air_outward() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = opensmoke::Domain::new(Vec3::splat(-0.4), 0.025, [32, 32, 32]).unwrap();
    // No gravity, no turbulence, open on every side: the only thing that can move the gas is
    // its own expansion.
    let still = GasSettings { gravity: 0.0, weight: 0.0, turbulence: 0.0, vorticity: 0.0, open: [true; 6], ..FireSettings::default().gas() };
    let ball = Emitter {
        shape: Shape::Sphere { centre: Vec3::ZERO, radius: 0.1 },
        smoke: 0.0,
        fuel: 8.0,
        temperature: 1300.0,
        velocity: Vec3::ZERO,
        push: 0.0,
        expansion: 0.0,
        flicker: 0.0,
    };
    let mut speeds = Vec::new();
    for expansion in [0.0, 3.0] {
        let fire = FireSettings { expansion, ..FireSettings::default() };
        let mut solver = solver(gpu.clone(), domain, still.clone(), &fire).unwrap();
        solver.set_sources(&rasterize(&domain, std::slice::from_ref(&ball))).unwrap();
        solver.advance(0.2, 8).unwrap();
        let d = domain.dims;
        let u = solver.read_field(Field::VelocityX).unwrap();
        // The flow through the +x side of a box around the fire, summed.
        let mut out = 0.0f32;
        for k in 6..28 {
            for j in 6..28 {
                out += u[d.index(27, j, k)] - u[d.index(7, j, k)];
            }
        }
        speeds.push(out);
    }
    eprintln!("outflow without and with expansion: {speeds:?}");
    assert!(speeds[0].abs() < 1e-3, "without expansion and without gravity the air stays still: {}", speeds[0]);
    assert!(speeds[1] > 1.0, "with expansion it flows outward: {}", speeds[1]);
}

#[test]
fn burning_gas_glows_only_as_much_as_it_is_told_to() {
    let Some((gpu, _turn)) = gpu() else { return };
    let setup = Preset::Campfire.setup();
    let domain = setup.domain(48).unwrap();
    let flame = |burn_glow: f32| {
        // No soot: what glows is the burning gas alone.
        let fire = FireSettings { soot: 0.0, burn_glow, ..setup.fire.clone() };
        let emitters: Vec<Emitter> = setup.emitters.iter().map(|e| Emitter { smoke: 0.0, ..e.clone() }).collect();
        let mut solver = solver(gpu.clone(), domain, setup.gas.clone(), &fire).unwrap();
        solver.set_sources(&rasterize(&domain, &emitters)).unwrap();
        solver.advance(0.25, 6).unwrap();
        solver.read_frame().unwrap().flame.iter().sum::<f32>()
    };
    let (full, half, none) = (flame(1.0), flame(0.5), flame(0.0));
    assert!(full > 1.0 && (half - 0.5 * full).abs() < 0.02 * full && none == 0.0, "{full}, {half}, {none}");
}
