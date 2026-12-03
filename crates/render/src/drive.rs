//! Running a render to the end: passes until the samples, a time limit, adaptive sampling's
//! convergence or a cancel; or bucket by bucket. The frame queue, the Render View and
//! `modelcraft-cli render` all render through [`drive`], on the CPU or a GPU.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use craft_render_core::sampling::{self, AdaptiveSampling, Tile};
use craft_render_core::{Film, RenderSettings, Renderer};
use craft_render_gpu::{GpuContext, GpuOptions, GpuRenderer};
use modelcraft_scene::stage::{BucketOrder, RenderConfig};

/// How a render spends its samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Samples per pixel (with adaptive sampling, the most a pixel takes).
    pub samples: u32,
    /// Stop at the end of the pass running when this much time has passed.
    pub time_limit: Option<Duration>,
    /// Render bucket by bucket: the bucket side in pixels and the order.
    pub buckets: Option<(u32, BucketOrder)>,
    /// Render all samples in one call when nothing has to happen between passes (no time limit,
    /// nobody watching); otherwise passes grow from one sample, as the views always did.
    pub single_pass: bool,
}

impl Plan {
    /// A plain render of `samples` samples in growing passes.
    pub fn samples(samples: u32) -> Plan {
        Plan { samples, time_limit: None, buckets: None, single_pass: false }
    }

    /// The plan a project's render settings ask for.
    pub fn of(config: &RenderConfig) -> Plan {
        let c = config.sanitized();
        Plan {
            samples: c.samples,
            time_limit: sampling::time_limit(f64::from(c.time_limit)),
            buckets: c.buckets.then_some((c.bucket_size, c.bucket_order)),
            single_pass: false,
        }
    }
}

/// The engine's adaptive sampling for a project's render settings.
pub fn adaptive_of(config: &RenderConfig) -> AdaptiveSampling {
    let c = config.sanitized();
    if c.adaptive { AdaptiveSampling::new(c.noise_threshold, c.min_samples) } else { AdaptiveSampling::OFF }
}

/// The engine's bucket order.
pub fn bucket_order(order: BucketOrder) -> sampling::BucketOrder {
    match order {
        BucketOrder::Spiral => sampling::BucketOrder::Spiral,
        BucketOrder::Rows => sampling::BucketOrder::Rows,
    }
}

/// Where a render stands after a pass or a bucket, for whoever watches it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The GPU's name, or `None` on the CPU.
    pub gpu: Option<String>,
    /// Buckets finished and buckets in all, in a bucket render.
    pub buckets: Option<(usize, usize)>,
    /// The bucket just finished.
    pub tile: Option<Tile>,
    /// No more passes follow.
    pub last: bool,
    /// The time limit ends the render here.
    pub time_limit_hit: bool,
}

/// What a finished (or stopped) render made.
#[derive(Clone, Debug)]
pub struct Rendered {
    pub film: Film,
    /// The GPU's name, or `None` when the CPU rendered.
    pub gpu: Option<String>,
    /// Seconds spent rendering (after the scene was uploaded and the kernels built).
    pub seconds: f64,
    /// The GPU traced through its ray-query hardware.
    pub hardware_rays: bool,
    /// Why the GPU did not render, when the render fell back to the CPU.
    pub fallback: Option<String>,
    /// The time limit ended the render before its samples.
    pub time_limit_hit: bool,
    /// Adaptive sampling stopped every pixel before the samples ran out.
    pub converged: bool,
    /// Buckets finished and buckets in all, in a bucket render.
    pub buckets: Option<(usize, usize)>,
}

impl Rendered {
    /// "GPU: name" or "CPU: N threads", in English (logs, picture labels, the command line).
    pub fn label(&self) -> String {
        match &self.gpu {
            Some(name) => format!("GPU: {name}"),
            None => format!("CPU: {} threads", std::thread::available_parallelism().map_or(1, usize::from)),
        }
    }
}

/// Pass sizes start at one sample (a first picture at once) and grow, so later passes spend
/// their time rendering rather than copying the film.
fn pass_size(done: u32, most: u32, target: u32) -> u32 {
    done.max(1).min(most).min(target.saturating_sub(done))
}

/// What one device's run reports.
struct Run {
    film: Film,
    seconds: f64,
    hardware_rays: bool,
    time_limit_hit: bool,
    converged: bool,
    buckets: Option<(usize, usize)>,
}

/// Render `scene` as `plan` says, on `gpu` when given (a GPU failure continues on the CPU when
/// `fallback` is set) and otherwise on the CPU. `watch`, when given, sees the film after every
/// pass or bucket (on a GPU each look copies the film back). Returns `Err("cancelled")` when
/// `cancel` stopped the render before any sample was done.
#[allow(clippy::too_many_arguments)]
pub fn drive(
    scene: craft_render_core::Scene,
    settings: RenderSettings,
    plan: &Plan,
    gpu: Option<&GpuContext>,
    gpu_options: GpuOptions,
    fallback: bool,
    cancel: &AtomicBool,
    mut watch: Option<&mut dyn FnMut(&Film, &Step)>,
) -> Result<Rendered, String> {
    let mut why = None;
    if let Some(ctx) = gpu {
        let name = ctx.caps.adapter.clone();
        match on_gpu(ctx, &scene, settings, plan, gpu_options, cancel, &mut watch) {
            Ok(run) => return finish(run, Some(name), None),
            Err(e) if !fallback || e == "cancelled" => return Err(e),
            Err(e) => {
                log::warn!("the GPU could not render this ({e}); using the CPU");
                why = Some(e);
            }
        }
    }
    let run = on_cpu(scene, settings, plan, cancel, &mut watch)?;
    finish(run, None, why)
}

fn finish(run: Run, gpu: Option<String>, fallback: Option<String>) -> Result<Rendered, String> {
    if run.film.total_samples() == 0 {
        return Err("cancelled".into());
    }
    Ok(Rendered {
        film: run.film,
        gpu,
        seconds: run.seconds,
        hardware_rays: run.hardware_rays,
        fallback,
        time_limit_hit: run.time_limit_hit,
        converged: run.converged,
        buckets: run.buckets,
    })
}

fn timed_out(plan: &Plan, start: Instant) -> bool {
    plan.time_limit.is_some_and(|t| start.elapsed() >= t)
}

fn on_cpu(
    scene: craft_render_core::Scene,
    settings: RenderSettings,
    plan: &Plan,
    cancel: &AtomicBool,
    watch: &mut Option<&mut dyn FnMut(&Film, &Step)>,
) -> Result<Run, String> {
    let mut r = Renderer::new(Arc::new(scene), settings).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let run = |film: &Film, hit: bool, converged: bool, buckets: Option<(usize, usize)>| Run {
        film: film.clone(),
        seconds: start.elapsed().as_secs_f64(),
        hardware_rays: false,
        time_limit_hit: hit,
        converged,
        buckets,
    };
    let target = plan.samples;
    if let Some((size, order)) = plan.buckets.filter(|_| r.renders_buckets()) {
        let tiles = sampling::buckets(settings.width, settings.height, size, bucket_order(order));
        let total = tiles.len();
        let (mut done, mut hit) = (0, false);
        r.render_buckets(target, &tiles, cancel, &mut |film, k| {
            done = k + 1;
            hit = timed_out(plan, start) && done < total;
            if let Some(w) = watch.as_mut() {
                w(film, &Step { gpu: None, buckets: Some((done, total)), tile: tiles.get(k).copied(), last: done == total || hit, time_limit_hit: hit });
            }
            !hit
        });
        return Ok(run(r.film(), hit, r.converged(), Some((done, total))));
    }
    if plan.single_pass && plan.time_limit.is_none() && watch.is_none() {
        r.render(target, cancel);
        return Ok(run(r.film(), false, r.converged(), None));
    }
    let mut hit = false;
    while r.film().samples < target && !r.converged() {
        if !r.render(pass_size(r.film().samples, 16, target), cancel) {
            break;
        }
        hit = timed_out(plan, start) && r.film().samples < target;
        let last = r.film().samples >= target || r.converged() || hit;
        if let Some(w) = watch.as_mut() {
            w(r.film(), &Step { gpu: None, buckets: None, tile: None, last, time_limit_hit: hit });
        }
        if hit {
            break;
        }
    }
    Ok(run(r.film(), hit, r.converged(), None))
}

#[allow(clippy::too_many_arguments)]
fn on_gpu(
    ctx: &GpuContext,
    scene: &craft_render_core::Scene,
    settings: RenderSettings,
    plan: &Plan,
    options: GpuOptions,
    cancel: &AtomicBool,
    watch: &mut Option<&mut dyn FnMut(&Film, &Step)>,
) -> Result<Run, String> {
    let name = Some(ctx.caps.adapter.clone());
    let mut r = GpuRenderer::with_options(ctx, scene, settings, options).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let hardware_rays = r.uses_hardware();
    let run = |film: Film, hit: bool, converged: bool, buckets: Option<(usize, usize)>| Run {
        film,
        seconds: start.elapsed().as_secs_f64(),
        hardware_rays,
        time_limit_hit: hit,
        converged,
        buckets,
    };
    let target = plan.samples;
    let adaptive = r.adaptive().active();
    if let Some((size, order)) = plan.buckets.filter(|_| r.renders_buckets()) {
        let tiles = sampling::buckets(settings.width, settings.height, size, bucket_order(order));
        let total = tiles.len();
        let (mut done, mut hit, mut failed) = (0, false, None);
        r.render_buckets(ctx, target, &tiles, &mut |r, ctx, k| {
            done = k + 1;
            hit = timed_out(plan, start) && done < total;
            if let Some(w) = watch.as_mut() {
                match r.film(ctx) {
                    Ok(film) => w(
                        &film,
                        &Step { gpu: name.clone(), buckets: Some((done, total)), tile: tiles.get(k).copied(), last: done == total || hit, time_limit_hit: hit },
                    ),
                    Err(e) => {
                        failed = Some(e.to_string());
                        return false;
                    }
                }
            }
            !hit && !cancel.load(Ordering::Relaxed)
        })
        .map_err(|e| e.to_string())?;
        if let Some(e) = failed {
            return Err(e);
        }
        let film = r.film(ctx).map_err(|e| e.to_string())?;
        let converged = adaptive && film.unconverged(&r.adaptive()) == 0;
        return Ok(run(film, hit, converged, Some((done, total))));
    }
    if plan.single_pass && plan.time_limit.is_none() && watch.is_none() {
        r.render(ctx, target).map_err(|e| e.to_string())?;
        let film = r.film(ctx).map_err(|e| e.to_string())?;
        let converged = adaptive && film.unconverged(&r.adaptive()) == 0;
        return Ok(run(film, false, converged, None));
    }
    let (mut hit, mut converged) = (false, false);
    while r.samples() < target && !cancel.load(Ordering::Relaxed) {
        r.render(ctx, pass_size(r.samples(), 64, target)).map_err(|e| e.to_string())?;
        hit = timed_out(plan, start) && r.samples() < target;
        // Convergence needs the film; read it back only when something looks at it.
        let film = if adaptive || watch.is_some() { Some(r.film(ctx).map_err(|e| e.to_string())?) } else { None };
        converged = adaptive && film.as_ref().is_some_and(|f| f.unconverged(&r.adaptive()) == 0);
        let last = r.samples() >= target || converged || hit;
        if let (Some(w), Some(film)) = (watch.as_mut(), film.as_ref()) {
            w(film, &Step { gpu: name.clone(), buckets: None, tile: None, last, time_limit_hit: hit });
        }
        if hit || converged {
            break;
        }
    }
    let film = r.film(ctx).map_err(|e| e.to_string())?;
    Ok(run(film, hit, converged, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_render_core::scenes;

    fn cornell() -> craft_render_core::Scene {
        scenes::cornell_box().unwrap()
    }

    fn settings() -> RenderSettings {
        RenderSettings { width: 40, height: 30, ..RenderSettings::default() }
    }

    #[test]
    fn a_time_limit_stops_at_a_pass_boundary_and_says_so() {
        // A limit of zero length is no limit; a tiny one stops after the first pass.
        let plan = Plan { time_limit: Some(Duration::from_nanos(1)), ..Plan::samples(1 << 16) };
        let mut passes = 0;
        let done = drive(
            cornell(),
            settings(),
            &plan,
            None,
            GpuOptions::default(),
            false,
            &AtomicBool::new(false),
            Some(&mut |_, step: &Step| {
                passes += 1;
                assert!(step.last);
            }),
        )
        .unwrap();
        assert!(done.time_limit_hit && !done.converged);
        assert_eq!((passes, done.film.samples), (1, 1), "one pass of one sample, then the limit");
        // Without a limit the render reaches its samples.
        let full = drive(cornell(), settings(), &Plan::samples(8), None, GpuOptions::default(), false, &AtomicBool::new(false), None).unwrap();
        assert!(!full.time_limit_hit && full.film.samples == 8 && full.label().starts_with("CPU"));
        assert_eq!(Plan::of(&RenderConfig { time_limit: 0.0, ..Default::default() }).time_limit, None);
        assert_eq!(Plan::of(&RenderConfig { time_limit: 2.5, ..Default::default() }).time_limit, Some(Duration::from_millis(2500)));
    }

    #[test]
    fn a_bucket_render_reports_each_bucket_and_matches_the_plain_render() {
        let plan = Plan { buckets: Some((16, BucketOrder::Spiral)), ..Plan::samples(4) };
        let mut seen = Vec::new();
        let tiled = drive(
            cornell(),
            settings(),
            &plan,
            None,
            GpuOptions::default(),
            false,
            &AtomicBool::new(false),
            Some(&mut |_, step: &Step| {
                seen.push(step.buckets.unwrap());
            }),
        )
        .unwrap();
        assert_eq!(seen, (1..=6).map(|k| (k, 6)).collect::<Vec<_>>(), "3 × 2 buckets of 16 pixels");
        assert_eq!(tiled.buckets, Some((6, 6)));
        let single = Plan { single_pass: true, ..Plan::samples(4) };
        let plain = drive(cornell(), settings(), &single, None, GpuOptions::default(), false, &AtomicBool::new(false), None).unwrap();
        assert_eq!(tiled.film, plain.film);
        // A time limit stops between buckets: the finished ones keep their samples.
        let short = Plan { time_limit: Some(Duration::from_nanos(1)), ..plan };
        let part = drive(cornell(), settings(), &short, None, GpuOptions::default(), false, &AtomicBool::new(false), None).unwrap();
        assert!(part.time_limit_hit);
        assert_eq!(part.buckets, Some((1, 6)));
        assert_eq!(part.film.total_samples(), 16 * 16 * 4);
    }

    #[test]
    fn adaptive_sampling_ends_the_render_when_every_pixel_has_converged() {
        let config = RenderConfig { adaptive: true, noise_threshold: 0.5, min_samples: 4, ..Default::default() };
        let s = RenderSettings { adaptive: adaptive_of(&config), ..settings() };
        assert!(s.adaptive.active() && !adaptive_of(&RenderConfig::default()).active());
        let mut passes = 0;
        let done =
            drive(cornell(), s, &Plan::samples(1 << 16), None, GpuOptions::default(), false, &AtomicBool::new(false), Some(&mut |_, _: &Step| passes += 1))
                .unwrap();
        assert!(done.converged && done.film.samples < 1 << 16, "stopped at {} samples after {passes} passes", done.film.samples);
        // Cancelled before anything was done.
        let none = drive(cornell(), s, &Plan::samples(4), None, GpuOptions::default(), false, &AtomicBool::new(true), None);
        assert_eq!(none.unwrap_err(), "cancelled");
    }
}
