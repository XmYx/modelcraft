//! A queue of frames: render each frame of the project's range and write numbered files.
//!
//! The queue works on its own copy of the scene (`Scene` is plain data), so the window stays
//! live while it runs on a worker thread, and it can be cancelled between passes. The same code
//! serves the app and `modelcraft-cli render --frames`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::{DenoiseMode, Film, RenderSettings};
use craft_render_gpu::{GpuContext, GpuOptions};
use modelcraft_scene::stage::RenderConfig;
use modelcraft_scene::{Evaluator, Scene};

use crate::camera::Camera;
use crate::drive::{Plan, Rendered, adaptive_of, drive};
use crate::output::{self, Picture};
use crate::trace::{ExportOptions, Lighting, export_builder, export_camera};

/// Where a render runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    /// A hardware GPU when there is one, otherwise the CPU.
    Auto,
    Cpu,
    Gpu,
}

/// Render a scene to a film with the device asked for; the label says what ran. `cancel` stops
/// the render early: the film then holds the samples done so far, or `Err("cancelled")` when
/// none were.
pub fn render_film(
    scene: craft_render_core::Scene,
    settings: RenderSettings,
    samples: u32,
    device: Device,
    cancel: &AtomicBool,
) -> Result<(Film, String), String> {
    let done = render_planned(scene, settings, &Plan::samples(samples), device, cancel)?;
    let label = done.label();
    Ok((done.film, label))
}

/// Render a scene as `plan` says (time limit, buckets) with the device asked for.
pub fn render_planned(scene: craft_render_core::Scene, settings: RenderSettings, plan: &Plan, device: Device, cancel: &AtomicBool) -> Result<Rendered, String> {
    let gpu = match device {
        Device::Cpu => None,
        Device::Gpu => Some(GpuContext::new().ok_or("no graphics card is available; use the processor instead")?),
        Device::Auto => GpuContext::new().filter(|c| !c.caps.software),
    };
    drive(scene, settings, plan, gpu.as_ref(), GpuOptions::default(), device == Device::Auto, cancel, None)
}

/// What a queue renders: the project as it was when the queue started.
#[derive(Clone)]
pub struct Job {
    pub scene: Scene,
    /// The view renders use when the project has no render camera.
    pub viewport: Camera,
    pub lighting: Lighting,
    /// Stand the scene on a plain studio floor.
    pub ground: bool,
    pub config: RenderConfig,
    pub device: Device,
    /// Write files (the render queue) or only keep the pictures.
    pub write: bool,
}

/// One finished frame.
#[derive(Clone, Debug)]
pub struct Frame {
    pub frame: i32,
    pub path: Option<PathBuf>,
    pub picture: Picture,
}

/// What a running queue tells the window; read from any thread.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU32,
    pub total: AtomicU32,
}

/// Render every frame of the job's range. `on_frame` gets each finished frame (with its file, if
/// written); a failure to render or write stops the queue with the reason, naming the frame.
/// Returns the files written. Cancelling stops quietly: what is done stays done.
pub fn run(job: &Job, cancel: &AtomicBool, progress: &Progress, on_frame: &mut dyn FnMut(Frame)) -> Result<Vec<PathBuf>, String> {
    let config = job.config.sanitized();
    let frames = config.frames();
    progress.total.store(frames.len() as u32, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    if job.write && config.output.trim().is_empty() {
        return Err("choose where the frames are written first".into());
    }
    // The colour config and look files are read once, before the first frame.
    let colour = crate::colour::Colour::of(&config)?;
    let mut written = Vec::new();
    // Kept from frame to frame, so only what changes over time is evaluated again.
    let mut eval = Evaluator::new();
    for frame in frames {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let start = Instant::now();
        let mut scene = job.scene.clone();
        scene.set_frame(f64::from(frame));
        // The motion pass is the movement of the camera and the objects since the frame before
        // (one frame, whatever the queue's step), so the vectors are in pixels per frame as
        // compositors expect.
        let mut before = job.scene.clone();
        before.set_frame(f64::from(frame) - 1.0);
        let options = ExportOptions {
            lighting: job.lighting.clone(),
            ground: job.ground,
            aspect: config.width as f32 / config.height as f32,
            picture_height: config.height,
            previous_world: Some(std::sync::Arc::new(crate::trace::world_matrices(&before))),
            // Motion blur: the scene is also evaluated where the shutter opens and closes.
            shutter: config.shutter_interval(f64::from(frame)),
            ..ExportOptions::default()
        };
        let built = export_builder(&scene, &mut eval, &job.viewport, &options).map_err(|e| format!("frame {frame}: {e}"))?.build();
        let previous_camera = Some(export_camera(&before, &job.viewport, &options));
        let mut settings =
            RenderSettings { width: config.width, height: config.height, previous_camera, adaptive: adaptive_of(&config), ..RenderSettings::default() };
        // Each frame draws its own random numbers: with one seed the noise would stand still on the
        // screen while the picture moves under it.
        settings.seed = settings.seed.wrapping_add_signed(frame);
        settings.integrator = IntegratorSettings {
            max_depth: config.bounces,
            max_bounces_by_lobe: config.lobe_bounces,
            clamp_indirect: config.clamp,
            toon: crate::style::toon(&config.toon),
            ..IntegratorSettings::default()
        };
        let done = match render_planned(built, settings, &Plan::of(&config), job.device, cancel) {
            Ok(done) => done,
            Err(e) if e == "cancelled" => break,
            Err(e) => return Err(format!("frame {frame}: {e}")),
        };
        if done.time_limit_hit {
            log::info!("frame {frame}: the time limit stopped the render at {} samples", done.film.samples);
        }
        let label = done.label();
        let film = done.film;
        let filtered = if config.denoise { film.denoise(DenoiseMode::Nfor).ok() } else { None };
        let path = if job.write {
            let path = output::numbered(Path::new(&config.output), frame, config.format);
            output::write_picture_in(&path, &film, filtered.as_deref(), &config, &colour).map_err(|e| format!("frame {frame}: {e}"))?;
            written.push(path.clone());
            Some(path)
        } else {
            None
        };
        let rect = output::crop_rect(film.width, film.height, config.region);
        // The picture shown carries the contour lines the file does.
        let drawn = crate::style::with_contours(&film, filtered.as_deref(), &config.contours);
        let pixels = output::display_pixels_in(&film, drawn.as_deref().or(filtered.as_deref()), config.exposure, &colour);
        let picture = Picture {
            label: format!("Frame {frame} ({label})"),
            size: [rect.2, rect.3],
            pixels: crop_rgba(&pixels, film.width, rect),
            samples: film.samples,
            seconds: start.elapsed().as_secs_f64(),
        };
        progress.done.fetch_add(1, Ordering::Relaxed);
        on_frame(Frame { frame, path, picture });
    }
    Ok(written)
}

/// Cut a rectangle out of RGBA bytes.
pub fn crop_rgba(pixels: &[u8], width: u32, rect: (u32, u32, u32, u32)) -> Vec<u8> {
    let (x, y, w, h) = rect;
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for row in y..y + h {
        let start = (row as usize * width as usize + x as usize) * 4;
        if let Some(line) = pixels.get(start..start + w as usize * 4) {
            out.extend_from_slice(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_scene::{ObjectKind, Primitive, Source, Transform};

    fn cube_scene() -> Scene {
        let mut s = Scene::new();
        let id = s
            .add(
                "Cube",
                ObjectKind::Mesh { source: Source::Primitive { primitive: Primitive::Cube { size: glam::Vec3::splat(2.0), segments: 1 } }, steps: vec![] },
                None,
            )
            .unwrap();
        s.edit(id).unwrap().transform = Transform::default();
        s
    }

    #[test]
    fn the_frame_queue_blurs_moving_objects_over_the_shutter() {
        let mut j = job(RenderConfig { width: 48, height: 32, samples: 8, frame_start: 1, frame_end: 1, ..Default::default() }, false);
        let cube = j.scene.objects().first().map(|o| o.id).unwrap();
        j.scene.set_key(cube, "translate.x", 0.0, Some(-3.0)).unwrap();
        j.scene.set_key(cube, "translate.x", 2.0, Some(3.0)).unwrap();
        let picture = |j: &Job| {
            let mut out = Vec::new();
            run(j, &AtomicBool::new(false), &Progress::default(), &mut |f| out.push(f.picture.pixels)).unwrap();
            out.pop().unwrap()
        };
        let sharp = picture(&j);
        j.config.shutter = 1.0;
        let blurred = picture(&j);
        assert_eq!(sharp.len(), blurred.len());
        let differ = sharp.iter().zip(&blurred).filter(|(a, b)| a.abs_diff(**b) > 8).count();
        assert!(differ > 40, "the moving cube smears: {differ} bytes differ");
    }

    fn job(config: RenderConfig, write: bool) -> Job {
        Job { scene: cube_scene(), viewport: Camera::default(), lighting: Lighting::Studio, ground: true, config, device: Device::Cpu, write }
    }

    fn small(frames: (i32, i32), output: &str) -> RenderConfig {
        RenderConfig { width: 32, height: 24, samples: 2, frame_start: frames.0, frame_end: frames.1, output: output.into(), ..Default::default() }
    }

    #[test]
    fn a_queue_renders_only_its_region_and_refuses_a_missing_look() {
        // The pixels outside the region are never rendered: the picture holds only the region.
        let mut j =
            job(RenderConfig { region: Some([0.5, 0.5, 1.0, 1.0]), view: modelcraft_scene::stage::ViewTransform::AcesStyle, ..small((0, 0), "") }, false);
        let mut pictures = Vec::new();
        run(&j, &AtomicBool::new(false), &Progress::default(), &mut |f| pictures.push(f.picture)).unwrap();
        assert_eq!(pictures[0].size, [16, 12]);
        // A look the project names but that is not there stops the queue before any frame.
        j.config.look = "/nonexistent/look.cube".into();
        let mut frames = 0;
        let e = run(&j, &AtomicBool::new(false), &Progress::default(), &mut |_| frames += 1).unwrap_err();
        assert!(e.contains("look.cube") && frames == 0, "{e}");
    }

    #[test]
    fn a_frame_range_renders_numbered_files_and_reports_each_frame() {
        let dir = std::env::temp_dir().join(format!("mc-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("shot.png");
        let j = job(small((3, 5), &base.display().to_string()), true);
        let progress = Progress::default();
        let mut seen = Vec::new();
        let files = run(&j, &AtomicBool::new(false), &progress, &mut |f| seen.push((f.frame, f.picture.size))).unwrap();
        assert_eq!(seen, vec![(3, [32, 24]), (4, [32, 24]), (5, [32, 24])]);
        let names: Vec<String> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["shot_0003.png", "shot_0004.png", "shot_0005.png"]);
        assert!(files.iter().all(|f| std::fs::metadata(f).unwrap().len() > 0));
        assert_eq!((progress.done.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed)), (3, 3));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn noise_changes_from_frame_to_frame_and_a_frame_is_the_same_in_any_range() {
        let picture = |first, last| {
            let mut out = Vec::new();
            run(&job(small((first, last), ""), false), &AtomicBool::new(false), &Progress::default(), &mut |f| out.push(f.picture.pixels)).unwrap();
            out
        };
        let both = picture(3, 4);
        assert_ne!(both[0], both[1], "nothing moves, so only the noise differs");
        assert_eq!(both[1], picture(4, 4)[0], "frame 4 does not depend on the frames before it");
    }

    #[test]
    fn a_queue_leaves_out_the_studio_floor_when_asked() {
        let picture = |ground| {
            let mut out = Vec::new();
            let j = Job { ground, ..job(small((0, 0), ""), false) };
            run(&j, &AtomicBool::new(false), &Progress::default(), &mut |f| out.push(f.picture.pixels)).unwrap();
            out.pop().unwrap()
        };
        assert_ne!(picture(true), picture(false));
    }

    #[test]
    fn a_queue_can_be_cancelled_between_frames_and_needs_a_place_to_write() {
        let j = job(small((0, 9), ""), true);
        let progress = Progress::default();
        assert!(run(&j, &AtomicBool::new(false), &progress, &mut |_| {}).unwrap_err().contains("where the frames are written"));
        // Cancelled at once, nothing renders; cancelled after the first frame, one is done.
        let cancel = AtomicBool::new(true);
        let none = run(&job(small((0, 9), ""), false), &cancel, &progress, &mut |_| {}).unwrap();
        assert!(none.is_empty() && progress.done.load(Ordering::Relaxed) == 0);
        let cancel = AtomicBool::new(false);
        let mut count = 0;
        run(&job(small((0, 9), ""), false), &cancel, &progress, &mut |_| {
            count += 1;
            cancel.store(true, Ordering::Relaxed);
        })
        .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn keys_change_the_picture_from_frame_to_frame_and_a_region_cuts_it() {
        let mut j = job(RenderConfig { region: Some([0.0, 0.0, 0.5, 0.5]), ..small((0, 10), "") }, false);
        let id = j.scene.objects()[0].id;
        j.scene.set_key(id, "material.base_color.0", 0.0, Some(0.05)).unwrap();
        j.scene.set_key(id, "material.base_color.0", 10.0, Some(0.95)).unwrap();
        let mut pictures = Vec::new();
        let config = RenderConfig { frame_step: 10, ..j.config.clone() };
        j.config = config;
        run(&j, &AtomicBool::new(false), &Progress::default(), &mut |f| pictures.push(f.picture)).unwrap();
        assert_eq!(pictures.len(), 2);
        assert_eq!(pictures[0].size, [16, 12], "the region is a quarter of the picture");
        let red = |p: &Picture| p.pixels.chunks(4).map(|c| u64::from(c[0])).sum::<u64>();
        assert_ne!(red(&pictures[0]), red(&pictures[1]), "frame 0 and frame 10 differ");
    }

    /// The largest motion in a written EXR's `motion.X/Y` channels.
    fn largest_motion(path: &Path) -> f32 {
        use craft_exr::decode::{Limits, Samples, decode_part};
        let part = decode_part(&std::fs::read(path).unwrap(), 0, &|_| true, &Limits::default()).unwrap();
        part.channels
            .iter()
            .filter(|c| c.name.starts_with("motion."))
            .flat_map(|c| match &c.samples {
                Samples::F32(v) => v.clone(),
                _ => Vec::new(),
            })
            .fold(0.0f32, |m, v| m.max(v.abs()))
    }

    #[test]
    fn the_motion_pass_follows_a_moving_render_camera() {
        use modelcraft_scene::stage::{CameraData, OutputFormat, Pass};
        let dir = std::env::temp_dir().join(format!("mc-batch-motion-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut j = job(
            RenderConfig { format: OutputFormat::Exr, passes: vec![Pass::Beauty, Pass::Motion], ..small((5, 6), &dir.join("m.exr").display().to_string()) },
            true,
        );
        let cam = j.scene.add("Camera", ObjectKind::Camera { camera: CameraData::default() }, None).unwrap();
        j.scene.edit(cam).unwrap().transform = Transform { translation: glam::Vec3::new(0.0, 0.0, 8.0), ..Transform::default() };
        j.scene.render.camera = Some(cam);
        // Still: no motion beyond rounding (each sample is projected back through the same camera).
        let still = run(&j, &AtomicBool::new(false), &Progress::default(), &mut |_| {}).unwrap();
        for f in &still {
            let m = largest_motion(f);
            assert!(m < 1e-3, "{}: {m}", f.display());
        }
        // Sliding sideways a little every frame: the cube moves across the picture.
        j.scene.set_key(cam, "translate.x", 0.0, Some(0.0)).unwrap();
        j.scene.set_key(cam, "translate.x", 10.0, Some(2.0)).unwrap();
        let moving = run(&j, &AtomicBool::new(false), &Progress::default(), &mut |_| {}).unwrap();
        assert_eq!(moving.len(), 2);
        for f in &moving {
            let m = largest_motion(f);
            assert!(m > 0.1 && m < 32.0, "{}: {m}", f.display());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The showcase's vault: objects moved under a still camera and the motion pass stayed zero.
    #[test]
    fn the_motion_pass_follows_moving_objects_under_a_still_camera() {
        use modelcraft_scene::stage::{CameraData, OutputFormat, Pass};
        let dir = std::env::temp_dir().join(format!("mc-batch-objmotion-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut j = job(
            RenderConfig { format: OutputFormat::Exr, passes: vec![Pass::Beauty, Pass::Motion], ..small((5, 6), &dir.join("o.exr").display().to_string()) },
            true,
        );
        let cam = j.scene.add("Camera", ObjectKind::Camera { camera: CameraData::default() }, None).unwrap();
        j.scene.edit(cam).unwrap().transform = Transform { translation: glam::Vec3::new(0.0, 0.0, 8.0), ..Transform::default() };
        j.scene.render.camera = Some(cam);
        let object = crate::trace::renderable(&j.scene)[0];
        j.scene.set_key(object, "translate.x", 0.0, Some(0.0)).unwrap();
        j.scene.set_key(object, "translate.x", 10.0, Some(2.0)).unwrap();
        let moving = run(&j, &AtomicBool::new(false), &Progress::default(), &mut |_| {}).unwrap();
        assert_eq!(moving.len(), 2);
        for f in &moving {
            let m = largest_motion(f);
            assert!(m > 0.1 && m < 32.0, "{}: {m}", f.display());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_queue_renders_the_saved_styles_with_contour_layers() {
        use modelcraft_scene::stage::{ContourConfig, OutputFormat, Pass, ToonConfig};
        let dir = std::env::temp_dir().join(format!("mc-batch-toon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let styled = RenderConfig {
            toon: ToonConfig { enabled: true, softness: 0.0, ..ToonConfig::default() },
            contours: ContourConfig { enabled: true, color: [1.0, 0.0, 0.0], ..ContourConfig::default() },
            ..small((0, 0), &dir.join("t.exr").display().to_string())
        };
        let shown = |config: RenderConfig| {
            let mut out = Vec::new();
            run(&job(config, false), &AtomicBool::new(false), &Progress::default(), &mut |f| out.push(f.picture)).unwrap();
            out.remove(0)
        };
        let plain = shown(small((0, 0), ""));
        let picture = shown(styled.clone());
        assert_ne!(plain.pixels, picture.pixels);
        // Red lines round the cube in the picture shown.
        assert!(picture.pixels.chunks(4).any(|c| c[0] > 200 && c[1] < 40 && c[2] < 40), "a red contour pixel");
        assert!(!plain.pixels.chunks(4).any(|c| c[0] > 200 && c[1] < 40 && c[2] < 40));
        // The file: the picture with its lines and the lines as their own layer.
        let files = run(
            &job(RenderConfig { format: OutputFormat::Exr, passes: vec![Pass::Contour], ..styled }, true),
            &AtomicBool::new(false),
            &Progress::default(),
            &mut |_| {},
        )
        .unwrap();
        let part = craft_exr::decode::decode_part(&std::fs::read(&files[0]).unwrap(), 0, &|_| true, &craft_exr::decode::Limits::default()).unwrap();
        let lines = part.channels.iter().find(|c| c.name == "contour.A").unwrap().samples.to_f32();
        assert!(lines.iter().any(|v| *v > 0.9) && lines.iter().all(|v| (0.0..=1.0).contains(v)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cropping_bytes_is_bounded_by_the_picture() {
        let px: Vec<u8> = (0..4 * 4 * 4).map(|i| i as u8).collect();
        assert_eq!(crop_rgba(&px, 4, (1, 1, 2, 2)).len(), 16);
        assert!(crop_rgba(&px, 4, (3, 3, 5, 5)).is_empty(), "rows that do not fit the picture are left out");
    }
}
