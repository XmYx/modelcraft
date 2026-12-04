//! The Render View: a progressive path-traced image of the scene from the active viewport's
//! camera, in a dock pane that keeps refining and (with "Update while editing") restarts whenever
//! the scene or the camera changes.
//!
//! The render runs on a worker thread through the UI-free engine (`craft-render-core` on the
//! CPU, `craft-render-gpu` on a GPU); this module only starts and stops it and shows its film.
//!
//! The view renders only the project's region when it has one (drawn or dragged on the picture;
//! see [`crate::render_region`]). Exposure, the view transform, the colour config view and the
//! look change only how the film is shown: the picture is redrawn from the light already
//! rendered, without starting again. While a sculpt stroke is under way, a live render restarts
//! at most every [`STROKE_RESTART`] with the stroke so far, instead of after every dab.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::{Key, RichText};
use modelcraft_render::colour::Colour;
use modelcraft_render::drive::{Plan, Step, adaptive_of, drive};
use modelcraft_render::pathtrace::{DenoiseMode, RenderSettings, RestirMode, SceneBuilder};
use modelcraft_render::pathtrace_gpu::{GpuContext, GpuOptions};
use modelcraft_render::trace::{ExportOptions, Lighting, export_builder_report};

use crate::app::ModelApp;
use crate::theme;

/// Where the render runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    /// A hardware GPU when there is one, otherwise the CPU.
    Auto,
    Cpu,
    Gpu,
}

impl Device {
    /// The short name the toolbar shows beside the Device button.
    fn short(self) -> String {
        match self {
            Device::Auto => tl!("Auto"),
            Device::Cpu => tl!("CPU"),
            Device::Gpu => tl!("GPU"),
        }
    }

    fn label(self) -> String {
        match self {
            Device::Auto => tl!("Automatic"),
            Device::Cpu => tl!("Processor (CPU)"),
            Device::Gpu => tl!("Graphics card (GPU)"),
        }
    }
}

/// What lights the render (the scene graph has no light objects yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Light {
    /// A soft sky and one key light sized to the scene.
    Studio,
    /// A physical sky with a sun.
    Daylight,
    /// A panorama picture of the surroundings.
    Panorama,
}

impl Light {
    fn label(self) -> String {
        match self {
            Light::Studio => tl!("Studio"),
            Light::Daylight => tl!("Daylight"),
            Light::Panorama => tl!("Panorama image"),
        }
    }
}

/// What the worker shares with the window.
#[derive(Default)]
struct Shared {
    /// sRGB pixels of the latest pass, or empty before the first one.
    pixels: Vec<u8>,
    samples: u32,
    /// Counts film updates, so the window uploads a texture only when there is a new one.
    generation: u64,
    device: String,
    seconds: f64,
    done: bool,
    error: Option<String>,
    /// The finished film (kept only once the render is done: copying it every pass would cost
    /// as much as the pass), for saving as EXR.
    film: Option<Arc<modelcraft_render::pathtrace::Film>>,
    /// The render ran to its end (its samples, its time limit, or adaptive sampling's
    /// convergence), as opposed to being stopped.
    finished: bool,
    /// The time limit ended it.
    time_limit_hit: bool,
    /// Samples per pixel on average (adaptive sampling gives pixels different counts).
    mean_samples: f64,
    /// Buckets finished and buckets in all, in a bucket render.
    buckets: Option<(usize, usize)>,
    /// The light of the latest pass (filtered when the picture is), so the window can show it
    /// again with other colour settings without rendering it again.
    linear: Option<Arc<Vec<[f32; 3]>>>,
    /// How the worker turns light into the picture: the colour settings and the exposure.
    colour: Option<(Arc<Colour>, f32)>,
}

/// The shortest time between two restarts of a live render while a sculpt stroke runs: each
/// restart exports the scene again, so restarting with every dab would leave no time to render.
pub const STROKE_RESTART: std::time::Duration = std::time::Duration::from_millis(400);

struct Job {
    cancel: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    size: [u32; 2],
    target: u32,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct RenderView {
    /// The Render View pane is shown (kept in step with the workspace's dock layout).
    pub open: bool,
    /// The workspace and whether the pane was in its layout, as last seen.
    pane_seen: Option<(crate::app::Workspace, bool)>,
    /// How many passes the Render button's focus has been asked for.
    focus_tries: u8,
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub device: Device,
    /// Restart when the scene or the camera changes.
    pub live: bool,
    /// Learn where light comes from while rendering (path guiding with adaptive splitting; CPU).
    pub learn_light: bool,
    /// Resample direct light between neighbouring pixels and passes (ReSTIR; CPU and GPU).
    pub resample_light: bool,
    /// Filter the noise out of the picture: the interactive filter while passes arrive, the
    /// regression filter on the finished picture.
    pub denoise: bool,
    pub light: Light,
    /// Sun height above the horizon and compass direction, in degrees (Daylight).
    pub sun_elevation: f32,
    pub sun_azimuth: f32,
    /// The panorama picture and where it came from (Panorama); without one the studio light is used.
    pub panorama: Option<(String, modelcraft_render::pathtrace::texture::Image)>,
    /// The state line, announced to assistive technology when it changes.
    pub state: String,
    job: Option<Job>,
    /// What the running job renders: scene revisions, camera and settings.
    key: u64,
    texture: Option<(egui::TextureHandle, u64)>,
    focus_pending: bool,
    /// Whether the keyboard focus was inside the window on the previous frame.
    had_focus: bool,
    /// Film updates already kept in the Picture Viewer, and how many renders it has been given.
    recorded: u64,
    rendered: u32,
    /// The colour settings the picture is shown with, and what they were made from.
    display_key: u64,
    /// When the running render started (live restarts during a sculpt stroke wait for
    /// [`STROKE_RESTART`] after it).
    started: Option<Instant>,
    /// Renders started, and the restarts among them made during sculpt strokes.
    pub starts: u32,
    pub stroke_restarts: u32,
    /// Why the colour settings could not be used, when they could not.
    pub colour_problem: Option<String>,
}

impl Default for RenderView {
    fn default() -> Self {
        RenderView {
            open: false,
            pane_seen: None,
            focus_tries: 0,
            width: 960,
            height: 540,
            samples: 256,
            device: Device::Auto,
            live: true,
            learn_light: false,
            resample_light: false,
            denoise: false,
            light: Light::Studio,
            sun_elevation: 40.0,
            sun_azimuth: 30.0,
            panorama: None,
            state: String::new(),
            job: None,
            key: 0,
            texture: None,
            focus_pending: false,
            had_focus: false,
            recorded: 0,
            rendered: 0,
            display_key: 0,
            started: None,
            starts: 0,
            stroke_restarts: 0,
            colour_problem: None,
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stores what the worker has made, unless the render was cancelled. Stop marks the render done
/// under this lock; a pass that ends after that must not mark it running again, so the check is
/// made with the lock held.
fn store(shared: &Mutex<Shared>, cancel: &AtomicBool, update: impl FnOnce(&mut Shared)) -> bool {
    let mut s = lock(shared);
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    update(&mut s);
    true
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(23)
}

/// The worker: build the scene, then render it through the shared driver (passes or buckets
/// until the target, the time limit, convergence, an error or a cancel), publishing each step.
#[allow(clippy::too_many_arguments)]
fn worker(
    builder: SceneBuilder,
    settings: RenderSettings,
    plan: Plan,
    device: Device,
    denoise: bool,
    contours: modelcraft_engine::scene::stage::ContourConfig,
    cancel: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    ctx: egui::Context,
) {
    let start = Instant::now();
    let scene = builder.build();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut publish = |film: &modelcraft_render::pathtrace::Film, step: &Step| {
        let done = step.last;
        // The picture on screen: the film, or its filtered version (the quick filter while
        // passes are still arriving, the slower regression once it is finished). Buckets not
        // rendered yet stay black, so the finished ones show as they arrive.
        let mode = match (denoise, done) {
            (false, _) => DenoiseMode::Off,
            (true, false) => DenoiseMode::Svgf,
            (true, true) => DenoiseMode::Nfor,
        };
        let filtered = film.denoise(mode).ok().filter(|_| mode != DenoiseMode::Off);
        // The project's contour lines, drawn over the picture in linear light as finished
        // renders draw them; they come from the geometry, so the view and exposure, applied
        // below and on the display side, never draw them again.
        let image = match modelcraft_render::style::with_contours(film, filtered.as_deref(), &contours).or(filtered) {
            Some(image) => image,
            None => film.mean(),
        };
        let (colour, exposure) = lock(&shared).colour.clone().unwrap_or_else(|| (Arc::new(Colour::default()), 0.0));
        let mut pixels = colour.display(&image, exposure);
        let label = match &step.gpu {
            Some(name) => crate::tlf!("GPU: {name}", name = name),
            None => crate::tlf!("CPU: {count} threads", count = threads),
        };
        let stored = store(&shared, &cancel, |s| {
            // The window changed the colour settings while this pass was drawn: draw it again.
            if let Some((now, e)) = &s.colour
                && (!Arc::ptr_eq(now, &colour) || e.to_bits() != exposure.to_bits())
            {
                pixels = now.display(&image, *e);
            }
            s.pixels = pixels;
            s.linear = Some(Arc::new(image));
            s.samples = film.samples;
            s.mean_samples = film.total_samples() as f64 / film.sum.len().max(1) as f64;
            s.buckets = step.buckets;
            s.generation += 1;
            s.device = label;
            s.seconds = start.elapsed().as_secs_f64();
            s.done = done;
            s.finished = done;
            s.time_limit_hit = step.time_limit_hit;
            s.film = done.then(|| Arc::new(film.clone()));
        });
        if stored {
            ctx.request_repaint();
        }
    };
    let fail = |message: String| {
        let mut s = lock(&shared);
        s.error = Some(message);
        s.done = true;
        drop(s);
        ctx.request_repaint();
    };
    let gpu = match device {
        Device::Cpu => None,
        Device::Gpu => GpuContext::new(),
        Device::Auto => GpuContext::new().filter(|c| !c.caps.software),
    };
    if device == Device::Gpu && gpu.is_none() {
        return fail(tl!("No graphics card is available; choose the processor instead."));
    }
    match drive(scene, settings, &plan, gpu.as_ref(), GpuOptions::default(), device == Device::Auto, &cancel, Some(&mut publish)) {
        Ok(r) => {
            if let Some(e) = &r.fallback {
                log::warn!("render view: the GPU could not render this ({e}); the CPU rendered it");
            }
        }
        Err(e) if e == "cancelled" => {}
        Err(e) => fail(e),
    }
}

impl RenderView {
    /// Whether a render is running.
    pub fn rendering(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !lock(&j.shared).done)
    }

    /// Samples in the image on screen and the number the render aims for.
    pub fn progress(&self) -> (u32, u32) {
        self.job.as_ref().map_or((0, self.samples), |j| (lock(&j.shared).samples, j.target))
    }

    /// Buckets finished and buckets in all, while a bucket render runs.
    pub fn bucket_progress(&self) -> Option<(usize, usize)> {
        self.job.as_ref().and_then(|j| lock(&j.shared).buckets)
    }

    pub fn stop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
            lock(&j.shared).done = true;
        }
    }

    /// The finished film, once the render is done.
    pub fn film(&self) -> Option<Arc<modelcraft_render::pathtrace::Film>> {
        let j = self.job.as_ref()?;
        lock(&j.shared).film.clone()
    }

    /// The latest image as sRGB bytes with its size, if a pass has finished.
    pub fn image(&self) -> Option<(Vec<u8>, [u32; 2])> {
        let j = self.job.as_ref()?;
        let s = lock(&j.shared);
        (!s.pixels.is_empty()).then(|| (s.pixels.clone(), j.size))
    }
}

/// What a render of the current scene, camera and settings would be identified by.
fn scene_key(app: &ModelApp) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for o in app.doc.scene.objects() {
        h = mix(mix(h, o.id.0), o.rev);
    }
    let c = &app.views[app.active_view.min(3)].camera;
    for v in [c.target.x, c.target.y, c.target.z, c.yaw, c.pitch, c.distance, c.fov_y] {
        h = mix(h, u64::from(v.to_bits()));
    }
    h = mix(h, c.projection as u64);
    let v = &app.render_view;
    for n in [
        v.width,
        v.height,
        v.samples,
        v.device as u32,
        v.light as u32,
        v.sun_elevation.to_bits(),
        v.sun_azimuth.to_bits(),
        u32::from(v.learn_light),
        u32::from(v.resample_light),
    ] {
        h = mix(h, u64::from(n));
    }
    for b in v.panorama.iter().flat_map(|(path, _)| path.bytes()) {
        h = mix(h, u64::from(b));
    }
    // The cel-shading style and contour lines change the light rendered, so changing them
    // renders again.
    for b in format!("{:?}{:?}", app.doc.scene.render.toon.sanitized(), app.doc.scene.render.contours.sanitized()).bytes() {
        h = mix(h, u64::from(b));
    }
    // The project's sampling settings and region, which the view renders with (the colour
    // settings only change how the light is shown: see `display_key`).
    let r = app.doc.scene.render.sanitized();
    for v in r.region.iter().flatten() {
        h = mix(h, u64::from(v.to_bits()));
    }
    for n in
        [u32::from(r.adaptive), r.noise_threshold.to_bits(), r.min_samples, r.time_limit.to_bits(), u32::from(r.buckets), r.bucket_size, r.bucket_order as u32]
    {
        h = mix(h, u64::from(n));
    }
    h
}

/// What the picture's colours are made from: exposure, view and the colour files.
fn display_key(app: &ModelApp) -> u64 {
    let c = &app.doc.scene.render;
    let mut h = mix(0x9e37_79b9_7f4a_7c15, u64::from(c.exposure.to_bits()));
    h = mix(h, c.view as u64);
    for text in [&c.working_space, &c.colour_config, &c.config_view, &c.look] {
        for b in text.bytes() {
            h = mix(h, u64::from(b));
        }
        h = mix(h, 0xff);
    }
    h
}

/// The colour settings to show the picture with. A file that cannot be read shows the picture
/// with the built-in view alone, and the window says why.
fn colour_of(app: &mut ModelApp) -> Arc<Colour> {
    match Colour::of(&app.doc.scene.render) {
        Ok(c) => {
            app.render_view.colour_problem = None;
            Arc::new(c)
        }
        Err(e) => {
            app.render_view.colour_problem = Some(crate::tlf!("Colour settings: {error}", error = e));
            Arc::new(Colour::builtin(app.doc.scene.render.view))
        }
    }
}

/// Show the film with the project's current colour settings, when they changed: the worker
/// uses them from its next pass, and the picture on screen is redrawn from the light now.
fn refresh_colours(app: &mut ModelApp) {
    let key = display_key(app);
    if key == app.render_view.display_key {
        return;
    }
    app.render_view.display_key = key;
    let colour = colour_of(app);
    let exposure = app.doc.scene.render.exposure;
    if let Some(j) = &app.render_view.job {
        let mut s = lock(&j.shared);
        s.colour = Some((colour.clone(), exposure));
        if let Some(image) = s.linear.clone() {
            s.pixels = colour.display(&image, exposure);
            s.generation += 1;
        }
    }
}

/// Start (or restart) rendering the scene as it is now.
pub fn start(app: &mut ModelApp, ctx: &egui::Context) {
    app.render_view.job = None;
    app.render_view.recorded = 0;
    app.render_view.started = Some(Instant::now());
    app.render_view.starts += 1;
    app.doc.sync_sculpt();
    let camera = app.views[app.active_view.min(3)].camera;
    let lighting = match app.render_view.light {
        Light::Studio => Lighting::Studio,
        Light::Daylight => Lighting::Daylight { elevation: app.render_view.sun_elevation.to_radians(), azimuth: app.render_view.sun_azimuth.to_radians() },
        Light::Panorama => match &app.render_view.panorama {
            Some((_, image)) => Lighting::Image { image: image.clone(), rotation: app.render_view.sun_azimuth.to_radians() },
            None => Lighting::Studio,
        },
    };
    let aspect = app.render_view.width.max(1) as f32 / app.render_view.height.max(1) as f32;
    // Motion blur from the project's Render Settings, around the current frame.
    let shutter = app.doc.scene.render.shutter_interval(app.doc.scene.anim.frame);
    let options = ExportOptions { lighting, aspect, shutter, picture_height: app.render_view.height.clamp(16, 8192), ..ExportOptions::default() };
    let builder = match export_builder_report(&app.doc.scene, &mut app.doc.eval, &camera, &options) {
        Ok((b, report)) => {
            if report.cap_hit() {
                // The render goes on with less detail; the status bar says where.
                app.status = crate::tlf!("Displacement detail reduced to stay under the triangle limit: {objects}", objects = report.capped.join(", "));
            }
            b
        }
        Err(e) => {
            app.render_view.state = crate::tlf!("Render failed: {error}", error = e);
            return;
        }
    };
    let v = &mut app.render_view;
    let mut settings = RenderSettings { width: v.width.clamp(16, 8192), height: v.height.clamp(16, 8192), ..RenderSettings::default() };
    (settings.integrator.guiding, settings.integrator.adaptive_splitting) = (v.learn_light, v.learn_light);
    // The view accumulates passes on a still picture, which is what temporal reuse needs.
    settings.integrator.restir.mode = if v.resample_light { RestirMode::Viewport } else { RestirMode::Off };
    // The project's toon shading (it replaces the estimators above while it is on).
    settings.integrator.toon = modelcraft_render::style::toon(&app.doc.scene.render.toon);
    let target = v.samples.clamp(1, 1 << 20);
    // Adaptive sampling, the time limit and buckets come from the project's render settings.
    let config = &app.doc.scene.render;
    settings.adaptive = adaptive_of(config);
    // Only the region's pixels are rendered; the film keeps the view's size.
    let region = modelcraft_render::drive::region_tile(config.sanitized().region, settings.width, settings.height);
    let plan = Plan { samples: target, region, ..Plan::of(config) };
    let cancel = Arc::new(AtomicBool::new(false));
    let colour = colour_of(app);
    let shared = Arc::new(Mutex::new(Shared { colour: Some((colour, app.doc.scene.render.exposure)), ..Shared::default() }));
    app.render_view.display_key = display_key(app);
    let contours = app.doc.scene.render.contours;
    let v = &mut app.render_view;
    let (c, s, device, denoise, repaint) = (cancel.clone(), shared.clone(), v.device, v.denoise, ctx.clone());
    let spawned =
        std::thread::Builder::new().name("render-view".into()).spawn(move || worker(builder, settings, plan, device, denoise, contours, c, s, repaint));
    v.key = 0;
    match spawned {
        Ok(_) => {
            v.job = Some(Job { cancel, shared, size: [settings.width, settings.height], target });
            v.state = tl!("Rendering…");
        }
        Err(e) => v.state = crate::tlf!("Render failed: {error}", error = e),
    }
}

/// Open the view (starting a render) or close it.
pub fn toggle(app: &mut ModelApp, ctx: &egui::Context) {
    app.render_view.open = !app.render_view.open;
    if app.render_view.open {
        app.render_view.focus_pending = true;
        start(app, ctx);
        app.render_view.key = scene_key(app);
        // Its tab in front, when the pane is already in the layout behind another.
        let _ = app.layouts.apply(app.workspace, craft_behavior::dock::Action::activate(crate::dock::Pane::RenderView));
        app.layouts.raise(crate::dock::Pane::RenderView);
    } else {
        app.render_view.stop();
    }
}

/// Each pass: `open` and the Render View pane in the workspace's dock layout follow each other.
/// Opening the view docks the pane under the viewport, or tabs it with a node pane or the
/// Animation pane when one is shown; closing its tab, or Window ▸ Panels, closes the view and
/// stops the render (showing it there starts one).
pub fn sync_pane(app: &mut ModelApp, ctx: &egui::Context) {
    use crate::app::PanelId;
    let ws = app.workspace;
    let shown = app.layouts.shown(ws, PanelId::RenderView);
    if let Some((w, was)) = app.render_view.pane_seen
        && w == ws
        && was != shown
        && shown != app.render_view.open
    {
        toggle(app, ctx);
    }
    if app.render_view.open != shown {
        let status = std::mem::take(&mut app.status);
        let m = if app.render_view.open {
            let beside =
                [PanelId::Animation, PanelId::SceneNodes, PanelId::AttributeNodes, PanelId::MaterialNodes].into_iter().find(|p| app.layouts.shown(ws, *p));
            match beside {
                Some(p) => crate::dock::Move::TabWith(p),
                None => crate::dock::Move::Below,
            }
        } else {
            crate::dock::Move::Hide
        };
        crate::dock::move_panel(app, PanelId::RenderView, m);
        app.status = status;
    }
    let shown = app.layouts.shown(ws, PanelId::RenderView);
    if !shown {
        app.render_view.had_focus = false;
    }
    app.render_view.pane_seen = Some((ws, shown));
}

/// Esc with the keyboard focus on one of the view's controls gives the focus back to the app (the
/// pane stays, and so does its render). Called before the app's own shortcuts, where Esc clears
/// the selection; returns whether it used the key.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let v = &mut app.render_view;
    // An open popover (Lighting, Render Options) takes Esc itself.
    if v.open && v.had_focus && !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
        v.had_focus = false;
        return true;
    }
    false
}

/// Save the picture: an `.exr` name writes the finished film's linear radiance and every
/// feature layer, any other name the picture as shown, as PNG.
pub(crate) fn save_image(app: &mut ModelApp, path: &Path) {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exr")) {
        let Some(film) = app.render_view.film() else {
            app.status = tl!("An EXR can be saved once the render has finished");
            return;
        };
        let passes: Vec<modelcraft_engine::scene::stage::Pass> =
            modelcraft_engine::scene::stage::Pass::ALL.into_iter().filter(|p| *p != modelcraft_engine::scene::stage::Pass::Beauty).collect();
        let contours = app.doc.scene.render.contours;
        let options = modelcraft_render::output::ExrOptions {
            contour: modelcraft_render::style::coverage(&film, &contours),
            contour_color: contours.sanitized().color,
            ..modelcraft_render::output::ExrOptions::default()
        };
        app.status = match modelcraft_render::output::write_exr(path, &film, None, &passes, None, &options) {
            Ok(()) => crate::tlf!("Saved {file}", file = path.display()),
            Err(e) => crate::tlf!("Save failed: {error}", error = e),
        };
        return;
    }
    let Some((pixels, [w, h])) = app.render_view.image() else { return };
    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
    app.status = match crate::viewport::save_png(path, &img) {
        Ok(()) => crate::tlf!("Saved {file}", file = path.display()),
        Err(e) => crate::tlf!("Save failed: {error}", error = e),
    };
}

fn name(ui: &egui::Ui, r: &egui::Response, label: String) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(label));
}

/// Each pass while the view is open (its pane in front or not): restart a live render when what
/// it shows changed, take what the worker published, and keep finished pictures.
pub fn update(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.render_view.open {
        return;
    }
    // Opening the view puts the focus on its Render button (the pane asks for it while this is
    // pending); after a few passes without it, stop asking.
    let v = &mut app.render_view;
    if v.focus_pending {
        if v.focus_tries >= 8 {
            v.focus_pending = false;
            v.focus_tries = 0;
        } else {
            v.focus_tries += 1;
            ctx.request_repaint();
        }
    } else {
        v.focus_tries = 0;
    }
    // Live update: restart when anything the image depends on changed. A sculpt stroke keeps
    // its changes in the sculpt session until it ends; while it runs, the render restarts with
    // the stroke so far at most every `STROKE_RESTART` (start syncs the session into the scene).
    let stroking = app.doc.sculpt.as_ref().is_some_and(|s| s.unsynced);
    let due = app.render_view.started.is_none_or(|t| t.elapsed() >= STROKE_RESTART);
    if app.render_view.live && app.render_view.job.is_some() && stroking {
        if due {
            start(app, ctx);
            app.render_view.stroke_restarts += 1;
            app.render_view.key = scene_key(app);
        } else {
            ctx.request_repaint_after(STROKE_RESTART);
        }
    }
    let key = scene_key(app);
    if app.render_view.live && app.render_view.job.is_some() && app.render_view.key != key {
        start(app, ctx);
    }
    app.render_view.key = key;
    refresh_colours(app);

    // Take what the worker has published.
    let mut finished_now = None;
    let mut keep = None;
    if let Some(j) = &app.render_view.job {
        let s = lock(&j.shared);
        let stale = app.render_view.texture.as_ref().is_none_or(|(_, g)| *g != s.generation);
        if stale && !s.pixels.is_empty() {
            let img = egui::ColorImage::from_rgba_unmultiplied([j.size[0] as usize, j.size[1] as usize], &s.pixels);
            let tex = ctx.load_texture("render-view", img, egui::TextureOptions::LINEAR);
            app.render_view.texture = Some((tex, s.generation));
        }
        if let Some(e) = &s.error {
            finished_now = Some(crate::tlf!("Render failed: {error}", error = e));
        } else if s.done && s.finished {
            if app.render_view.recorded != s.generation && !s.pixels.is_empty() {
                keep = Some((s.generation, s.pixels.clone(), j.size, s.samples, s.seconds));
            }
            let seconds = format!("{:.1}", s.seconds);
            finished_now = Some(if s.time_limit_hit {
                crate::tlf!(
                    "Render reached its time limit: {samples} samples in {seconds} s ({device})",
                    samples = s.samples,
                    seconds = seconds,
                    device = s.device
                )
            } else if s.mean_samples + 0.005 < f64::from(s.samples) && s.buckets.is_none_or(|(done, all)| done == all) {
                // Adaptive sampling stopped some pixels early.
                crate::tlf!(
                    "Render finished: {samples} samples at most, {mean} on average, in {seconds} s ({device})",
                    samples = s.samples,
                    mean = format!("{:.1}", s.mean_samples),
                    seconds = seconds,
                    device = s.device
                )
            } else {
                crate::tlf!("Render finished: {samples} samples in {seconds} s ({device})", samples = s.samples, seconds = seconds, device = s.device)
            });
        } else if s.done {
            finished_now = Some(crate::tlf!("Render stopped at {samples} samples", samples = s.samples));
        }
    }
    if let Some(text) = finished_now
        && app.render_view.state != text
    {
        app.render_view.state = text;
    }
    // A finished picture goes to the Picture Viewer's history.
    if let Some((generation, pixels, size, samples, seconds)) = keep {
        app.render_view.recorded = generation;
        app.render_view.rendered += 1;
        let label = crate::tlf!("Render {number}", number = app.render_view.rendered);
        app.pictures.add(modelcraft_render::output::Picture { label, size, pixels, samples, seconds });
    }
    if app.render_view.rendering() {
        // Keep the progress line moving even if a repaint request was missed.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn svg(name: &'static str) -> craft_ui::primitives::IconSpec<'static> {
    craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(name))
}

/// An icon button of the view's own (no command of the app's behind it): with a `reason` it is
/// disabled, the reason in its tooltip and description.
fn icon_button(
    ui: &mut egui::Ui,
    icon: craft_ui::primitives::IconSpec<'static>,
    label: String,
    tip: String,
    salt: &'static str,
    reason: Option<String>,
) -> egui::Response {
    icon_button_focus(ui, icon, label, tip, salt, reason, false)
}

/// [`icon_button`] that takes the keyboard focus this pass when `take_focus` (through the suite's
/// focus runtime, which owns the focus of its controls).
fn icon_button_focus(
    ui: &mut egui::Ui,
    icon: craft_ui::primitives::IconSpec<'static>,
    label: String,
    tip: String,
    salt: &'static str,
    reason: Option<String>,
    take_focus: bool,
) -> egui::Response {
    use craft_ui::contract::{Props as _, Show as _};
    let mut b = craft_ui::buttons::IconButton::new(icon).label(label).id_salt(("render-view", salt));
    if take_focus {
        b = b.request_focus(craft_ui::runtime::focus::FocusRequest::Take);
    }
    b = match reason {
        Some(r) => b.tooltip(format!("{tip}\n{r}")).description(r).enabled(false),
        None => b.tooltip(tip),
    };
    b.show(ui).response
}

/// A number field with a short visible label before it; the field's name starts with the label.
fn small_field(ui: &mut egui::Ui, label: String, name_text: String, field: egui::DragValue<'_>) -> egui::Response {
    ui.label(egui::RichText::new(label).small());
    let r = ui.add(field);
    name(ui, &r, name_text);
    r
}

/// The one toolbar: Render, Stop, Save Image; the size and samples; Device and Lighting menus
/// and the Options popover; exposure and the view transform; Clear Region; Settings and Pictures
/// in More.
fn toolbar(app: &mut ModelApp, ui: &mut egui::Ui, save_to: &mut Option<std::path::PathBuf>) {
    use crate::toolbar::Item;
    let rendering = app.render_view.rendering();
    let has_image = app.render_view.image().is_some();
    let open_key = crate::keys::shortcut_text(app, crate::actions::Action::RenderView);
    let mut items: Vec<Item<'_>> = Vec::new();
    items.push(Item::custom("render.render", 28.0, move |app, ui| {
        let tip = if open_key.is_empty() {
            tl!("Render the view again")
        } else {
            crate::tlf!("Render the view again ({key} opens and closes the view)", key = open_key.clone())
        };
        // Opening the view puts the focus here, until the button has it (`update` stops asking
        // after a few passes).
        let r = icon_button_focus(ui, svg("sparkles"), tl!("Render"), tip, "render", None, app.render_view.focus_pending);
        if r.has_focus() {
            app.render_view.focus_pending = false;
        }
        if r.clicked() {
            let ctx = ui.ctx().clone();
            start(app, &ctx);
            app.render_view.key = scene_key(app);
        }
    }));
    items.push(Item::custom("render.stop", 28.0, move |app, ui| {
        let reason = (!rendering).then(|| tl!("Nothing is rendering"));
        if icon_button(ui, crate::glyphs::spec(crate::glyphs::Glyph::Stop), tl!("Stop"), tl!("Stop the render where it is"), "stop", reason).clicked() {
            app.render_view.stop();
        }
    }));
    let save = &mut *save_to;
    items.push(Item::custom("render.save", 28.0, move |_, ui| {
        let reason = (!has_image).then(|| tl!("The picture appears after the first pass"));
        if icon_button(ui, svg("save"), tl!("Save Image…"), tl!("Save the picture as PNG, or as EXR once finished"), "save", reason).clicked() {
            *save = rfd::FileDialog::new().add_filter("PNG", &["png"]).add_filter("OpenEXR", &["exr"]).set_file_name("render.png").save_file();
        }
    }));
    items.push(
        Item::custom("render.size", 150.0, |app, ui| {
            let v = &mut app.render_view;
            small_field(ui, tl!("Width"), tl!("Width"), egui::DragValue::new(&mut v.width).range(16..=8192));
            small_field(ui, tl!("Height"), tl!("Height"), egui::DragValue::new(&mut v.height).range(16..=8192));
        })
        .section(1),
    );
    items.push(
        Item::custom("render.samples", 90.0, |app, ui| {
            small_field(ui, tl!("Samples"), tl!("Samples"), egui::DragValue::new(&mut app.render_view.samples).range(1..=65_536));
        })
        .section(1),
    );
    let device = app.render_view.device;
    items.push(
        Item::menu("render.device", svg("monitor"), tl!("Device"), tl!("Where the render runs"), |app, ui| {
            for d in [Device::Auto, Device::Cpu, Device::Gpu] {
                if ui.radio(app.render_view.device == d, d.label()).clicked() {
                    app.render_view.device = d;
                    ui.close();
                }
            }
        })
        .value(device.short())
        .section(1),
    );
    let light = app.render_view.light;
    items.push(Item::popover("render.light", svg("sun"), tl!("Lighting"), tl!("What lights the render"), lighting).value(light.label()).section(1));
    items.push(
        Item::popover("render.options", svg("settings"), tl!("Render Options"), tl!("Update while editing, light learning, denoising, resampling"), options)
            .section(1),
    );
    items.push(Item::custom("render.exposure", 130.0, exposure).section(2));
    items.push(Item::custom("render.view", 150.0, view_transform).section(2));
    let reason = app.doc.scene.render.region.is_none().then(|| tl!("There is no region: drag on the picture to draw one"));
    let clear = crate::actions::Action::Render(crate::render_ui::RenderAction::ClearRegion);
    items.push(Item::icon(clear, svg("x_circle"), tl!("Clear Region"), tl!("Render the whole picture again")).disabled(reason).section(3));
    items.push(Item::action(crate::actions::Action::Render(crate::render_ui::RenderAction::Settings)).section(4).in_more());
    items.push(Item::action(crate::actions::Action::Render(crate::render_ui::RenderAction::Pictures)).section(4).in_more());
    crate::toolbar::strip_named(app, ui, "render-view-toolbar", tl!("More Render View commands"), items);
}

/// The Lighting popover: the light and its own settings.
fn lighting(app: &mut ModelApp, ui: &mut egui::Ui) {
    let v = &mut app.render_view;
    for l in [Light::Studio, Light::Daylight, Light::Panorama] {
        if ui.radio(v.light == l, l.label()).clicked() {
            v.light = l;
        }
    }
    if v.light == Light::Daylight {
        ui.horizontal(|ui| {
            ui.label(tl!("Sun height"));
            let r = ui.add(egui::DragValue::new(&mut v.sun_elevation).range(-10.0..=90.0).suffix("°"));
            name(ui, &r, tl!("Sun height"));
        });
        ui.horizontal(|ui| {
            ui.label(tl!("Sun direction"));
            let r = ui.add(egui::DragValue::new(&mut v.sun_azimuth).range(-360.0..=360.0).suffix("°"));
            name(ui, &r, tl!("Sun direction"));
        });
    }
    if v.light == Light::Panorama {
        let shown = v.panorama.as_ref().map_or_else(|| tl!("none"), |(path, _)| path.clone());
        ui.add(egui::Label::new(RichText::new(shown).color(theme::text_dim())).truncate());
        if ui.button(tl!("Choose Panorama…")).clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter(tl!("HDR picture"), &["hdr", "exr"]).pick_file()
        {
            let path = path.display().to_string();
            match modelcraft_render::trace::load_panorama(&path) {
                Ok(image) => v.panorama = Some((path, image)),
                Err(e) => v.state = crate::tlf!("Render failed: {error}", error = e),
            }
        }
        ui.horizontal(|ui| {
            ui.label(tl!("Turn"));
            let r = ui.add(egui::DragValue::new(&mut v.sun_azimuth).range(-360.0..=360.0).suffix("°"));
            name(ui, &r, tl!("Turn"));
        });
    }
}

/// The Options popover: how the view renders.
fn options(app: &mut ModelApp, ui: &mut egui::Ui) {
    let v = &mut app.render_view;
    ui.checkbox(&mut v.live, tl!("Update while editing"));
    ui.checkbox(&mut v.learn_light, tl!("Learn where light comes from"))
        .on_hover_text(tl!("Cleaner pictures of rooms lit indirectly, after a noisier start. Renders on the processor."));
    ui.checkbox(&mut v.denoise, tl!("Denoise"))
        .on_hover_text(tl!("Smooths the noise away while keeping edges and textures; a finished picture gets the slower, better filter."));
    ui.checkbox(&mut v.resample_light, tl!("Resample direct light"))
        .on_hover_text(tl!("Cleaner pictures with many lights, a little darker (a few percent) near shadows. Takes longer per pass."));
}

/// Exposure: how the picture is shown (the project's own setting, one undo step a change).
fn exposure(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut c = app.doc.scene.render.clone();
    let r = small_field(ui, tl!("Exposure"), tl!("Exposure (stops)"), egui::DragValue::new(&mut c.exposure).speed(0.05).range(-16.0..=16.0).max_decimals(2));
    crate::render_ui::commit(app, &r, &c);
}

/// The view transform (or a view of the colour config) the picture is shown with.
fn view_transform(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut c = app.doc.scene.render.clone();
    let views: Vec<String> = match crate::render_ui::colour_config(app) {
        Ok(Some(f)) => f.views.iter().map(|v| v.name.clone()).collect(),
        _ => Vec::new(),
    };
    let shown = if c.config_view.is_empty() { crate::render_ui::view_label(c.view) } else { c.config_view.clone() };
    ui.label(egui::RichText::new(tl!("View")).small());
    let r = egui::ComboBox::from_id_salt("render-view-view").width(110.0).selected_text(shown).show_ui(ui, |ui| {
        for v in modelcraft_engine::scene::stage::ViewTransform::ALL {
            if ui.selectable_label(c.config_view.is_empty() && c.view == v, crate::render_ui::view_label(v)).clicked() {
                c.view = v;
                c.config_view.clear();
            }
        }
        for n in &views {
            if ui.selectable_label(c.config_view == *n, n.clone()).clicked() {
                c.config_view = n.clone();
            }
        }
    });
    name(ui, &r.response, tl!("View"));
    if c.view != app.doc.scene.render.view || c.config_view != app.doc.scene.render.config_view {
        app.run(modelcraft_engine::Command::Stage(modelcraft_engine::StageCommand::SetRenderSettings { config: c.sanitized() }));
        r.response.request_focus();
    }
}

/// The status strip under the picture: the state line (a live region), the progress, the colour
/// problem when there is one, and how the region works.
fn status_strip(app: &mut ModelApp, ui: &mut egui::Ui) {
    let (done, target) = app.render_view.progress();
    ui.horizontal_wrapped(|ui| {
        let state = ui.label(RichText::new(&app.render_view.state).color(theme::text()));
        ui.ctx().accesskit_node_builder(state.id, |n| n.set_live(egui::accesskit::Live::Polite));
        if app.render_view.rendering() {
            let line = match app.render_view.bucket_progress() {
                Some((finished, all)) => crate::tlf!("{done} of {total} buckets", done = finished, total = all),
                None => crate::tlf!("{done} of {target} samples", done = done, target = target),
            };
            ui.label(RichText::new(line).color(theme::text_dim()));
        }
    });
    if let Some(problem) = app.render_view.colour_problem.clone() {
        let line = ui.add(egui::Label::new(RichText::new(problem).color(theme::text())).wrap());
        ui.ctx().accesskit_node_builder(line.id, |n| n.set_live(egui::accesskit::Live::Polite));
    }
    let hint = if app.doc.scene.render.region.is_some() {
        tl!("Only the region renders. Drag inside it to move it, outside to draw a new one.")
    } else {
        tl!("Drag on the picture to render only a region.")
    };
    ui.add(egui::Label::new(RichText::new(hint).color(theme::text_dim()).small()).wrap());
}

/// The Render View pane: one toolbar, the picture, and the status strip under it.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    let area = ui.max_rect();
    let mut save_to = None;
    ui.horizontal(|ui| toolbar(app, ui, &mut save_to));
    egui::Panel::bottom("render-view-status").resizable(false).show(ui, |ui| status_strip(app, ui));
    let done = app.render_view.progress().0;
    match app.render_view.texture.as_ref().map(|(tex, _)| (tex.id(), tex.size_vec2())) {
        Some((tex, size)) => {
            let avail = ui.available_size().max(egui::vec2(64.0, 64.0));
            let scale = (avail.x / size.x).min(avail.y / size.y).min(1.0);
            let r = ui.add(egui::Image::new(egui::load::SizedTexture::new(tex, size * scale)).sense(egui::Sense::drag()));
            let label = match app.doc.scene.render.region {
                Some(g) => crate::tlf!(
                    "Rendered image, {width} by {height} pixels, {samples} samples, region {left}, {top} to {right}, {bottom}",
                    width = size.x as u32,
                    height = size.y as u32,
                    samples = done,
                    left = format!("{:.2}", g[0]),
                    top = format!("{:.2}", g[1]),
                    right = format!("{:.2}", g[2]),
                    bottom = format!("{:.2}", g[3])
                ),
                None => {
                    crate::tlf!("Rendered image, {width} by {height} pixels, {samples} samples", width = size.x as u32, height = size.y as u32, samples = done)
                }
            };
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_role(egui::accesskit::Role::Image);
                n.set_label(label);
            });
            // Drag on the picture to draw the region, or inside it to move it.
            if let Some(region) = crate::render_region::follow(app, &r, r.rect, None) {
                crate::render_region::set_region(app, Some(region));
            }
            if let Some(region) = crate::render_region::shown(app, None) {
                crate::render_region::paint(ui, r.rect, region, r.rect);
            }
        }
        None => {
            ui.label(RichText::new(tl!("The image appears after the first pass.")).color(theme::text_dim()));
        }
    }
    app.render_view.had_focus = crate::node_panes::focus_within(ui, area);
    if let Some(path) = save_to {
        save_image(app, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Cli;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use modelcraft_engine::Command;

    fn harness() -> Harness<'static, ModelApp> {
        let ctx = egui::Context::default();
        let mut app = ModelApp::with_context(&ctx, Cli::default());
        // Small and on the CPU, so the test is quick and the same everywhere.
        app.render_view = RenderView { width: 64, height: 48, samples: 4, device: Device::Cpu, ..RenderView::default() };
        app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
        Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1500.0, 950.0))
            .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
    }

    /// A pass that finishes after Stop leaves the render stopped (it used to mark it running
    /// again, so the view showed "Rendering" for a render nothing was doing).
    #[test]
    fn a_pass_ending_after_stop_does_not_restart_the_render() {
        let cancel = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut view = RenderView { job: Some(Job { cancel: cancel.clone(), shared: shared.clone(), size: [4, 4], target: 8 }), ..RenderView::default() };
        assert!(store(&shared, &cancel, |s| s.samples = 1));
        assert!(view.rendering());
        view.stop();
        assert!(!view.rendering());
        // The worker was in the middle of a pass when Stop came; now it publishes it.
        assert!(!store(&shared, &cancel, |s| {
            s.samples = 2;
            s.done = false;
        }));
        assert!(!view.rendering(), "a stopped render stays stopped");
        assert_eq!(view.progress(), (1, 8), "the picture is the one shown when Stop was pressed");
    }

    /// Opens a toolbar popover (Render Options, Lighting) by keyboard: focus and Enter.
    fn open_popover(h: &mut Harness<'static, ModelApp>, name: &str) {
        h.get_by_label(name).focus();
        h.step();
        h.key_press(Key::Enter);
        h.step();
        h.step();
    }

    /// [`open_popover`], then wait (a bounded number of passes) for its control `inside` to show:
    /// a pass or two may go by while a render publishes its passes.
    ///
    /// The open is tried again when the control does not show: the Render button may still be
    /// asking for the focus it takes when the view opens, and so take it back before the Enter.
    /// The tries are bounded; the caller's query fails if the popover never opens.
    fn open_popover_with(h: &mut Harness<'static, ModelApp>, name: &str, inside: &str) {
        for _ in 0..40 {
            if !h.state().render_view.focus_pending {
                break;
            }
            h.step();
        }
        for _ in 0..5 {
            open_popover(h, name);
            for _ in 0..10 {
                if h.query_by_label(inside).is_some() {
                    return;
                }
                h.step();
            }
            // Not open: close whatever did open and try again from the button.
            h.key_press(Key::Escape);
            h.step();
        }
    }

    fn wait_until_done(h: &mut Harness<'static, ModelApp>) {
        // `step`, not `run`: a running render asks for repaints, which `run` would wait out.
        for _ in 0..1500 {
            h.step();
            if !h.state().render_view.rendering() {
                h.step();
                h.step();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the render did not finish: {}", h.state().render_view.state);
    }

    #[test]
    fn f9_opens_the_render_view_renders_and_esc_closes_it() {
        let mut h = harness();
        h.run();
        h.key_press(Key::F9);
        h.step();
        h.step();
        // The pane docks on the next pass and its Render button takes the focus after it.
        for _ in 0..4 {
            h.step();
        }
        assert!(h.state().render_view.open);
        // Focus moves into the pane, onto its first control.
        assert!(h.get_by_role_and_label(Role::Button, "Render").accesskit_node().is_focused());
        for label in ["Width", "Height", "Samples", "Device"] {
            assert!(h.get_all_by_label(label).count() >= 1, "{label} has an accessible name");
        }
        // The view docks under the viewport.
        assert!(h.state().layouts.shown(h.state().workspace, crate::app::PanelId::RenderView));
        // The render's switches are in the Render Options popover.
        open_popover(&mut h, "Render Options");
        h.get_by_role_and_label(Role::CheckBox, "Update while editing");
        assert!(!h.state().render_view.learn_light);
        h.get_by_role_and_label(Role::CheckBox, "Learn where light comes from");
        h.key_press(Key::Escape);
        h.step();
        wait_until_done(&mut h);
        let state = h.state().render_view.state.clone();
        assert!(state.starts_with("Render finished: 4 samples"), "{state}");
        assert!(state.contains("CPU"), "{state}");
        // The state line is a live region and the image says what it is.
        let line = h.get_by_label(&state);
        assert_eq!(line.accesskit_node().live(), egui::accesskit::Live::Polite);
        let image = h.get_by_role(Role::Image);
        assert!(image.accesskit_node().label().is_some_and(|l| l.starts_with("Rendered image, 64 by 48 pixels, 4 samples")));
        let (pixels, size) = h.state().render_view.image().unwrap();
        assert_eq!((pixels.len(), size), (64 * 48 * 4, [64, 48]));
        // The cube is lit: the picture is not one flat colour.
        assert!(pixels.chunks(4).any(|p| p[0] > 120) && pixels.chunks(4).any(|p| p[0] < 100));
        // Esc with the focus in the pane gives the keyboard back; the pane stays. F9 closes it.
        h.get_by_role_and_label(Role::Button, "Render").focus();
        h.step();
        h.step();
        assert!(h.state().render_view.had_focus);
        h.key_press(Key::Escape);
        h.step();
        h.step();
        assert!(h.state().render_view.open && !h.state().render_view.had_focus);
        h.key_press(Key::F9);
        h.step();
        h.step();
        assert!(!h.state().render_view.open);
        assert!(!h.state().layouts.shown(h.state().workspace, crate::app::PanelId::RenderView), "closing the view closes its pane");
    }

    #[test]
    fn learning_where_light_comes_from_renders_on_the_processor() {
        let mut h = harness();
        h.run();
        h.key_press(Key::F9);
        wait_until_done(&mut h);
        let plain = h.state().render_view.image().unwrap().0;
        // Reach the checkbox with the keyboard and switch it on with Space.
        open_popover_with(&mut h, "Render Options", "Learn where light comes from");
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "Learn where light comes from");
        checkbox.focus();
        h.step();
        h.key_press(Key::Space);
        h.step();
        assert!(h.state().render_view.learn_light);
        // The setting is part of what a live render shows, so the render starts again.
        h.step();
        wait_until_done(&mut h);
        let state = h.state().render_view.state.clone();
        assert!(state.starts_with("Render finished: 4 samples") && state.contains("CPU"), "{state}");
        let learned = h.state().render_view.image().unwrap().0;
        assert_eq!(learned.len(), plain.len());
        assert!(learned.chunks(4).any(|p| p[0] > 120), "the picture is lit");
    }

    #[test]
    fn resampling_direct_light_is_a_keyboard_option_that_restarts_the_render() {
        let mut h = harness();
        h.run();
        h.key_press(Key::F9);
        wait_until_done(&mut h);
        assert!(!h.state().render_view.resample_light);
        open_popover_with(&mut h, "Render Options", "Resample direct light");
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "Resample direct light");
        checkbox.focus();
        h.step();
        h.key_press(Key::Space);
        h.step();
        assert!(h.state().render_view.resample_light);
        h.step();
        wait_until_done(&mut h);
        let state = h.state().render_view.state.clone();
        assert!(state.starts_with("Render finished: 4 samples"), "{state}");
        let (pixels, _) = h.state().render_view.image().unwrap();
        assert!(pixels.chunks(4).any(|p| p[0] > 120), "the picture is lit");
    }

    #[test]
    fn denoising_is_a_keyboard_option_and_renders_a_lit_picture() {
        let mut h = harness();
        h.run();
        h.key_press(Key::F9);
        wait_until_done(&mut h);
        let plain = h.state().render_view.image().unwrap().0;
        assert!(!h.state().render_view.denoise);
        open_popover_with(&mut h, "Render Options", "Denoise");
        let checkbox = h.get_by_role_and_label(Role::CheckBox, "Denoise");
        checkbox.focus();
        h.step();
        h.key_press(Key::Space);
        h.step();
        assert!(h.state().render_view.denoise);
        h.step();
        wait_until_done(&mut h);
        let state = h.state().render_view.state.clone();
        assert!(state.starts_with("Render finished: 4 samples"), "{state}");
        let filtered = h.state().render_view.image().unwrap().0;
        assert_eq!(filtered.len(), plain.len());
        assert!(filtered.chunks(4).any(|p| p[0] > 120), "the picture is lit");
    }

    #[test]
    fn editing_the_scene_restarts_a_live_render_only() {
        let mut h = harness();
        h.run();
        h.key_press(Key::F9);
        wait_until_done(&mut h);
        let id = h.state().doc.scene.objects()[0].id;
        let recolour = |h: &mut Harness<'static, ModelApp>, red: f32| {
            let material = modelcraft_engine::scene::Material { base_color: [red, 0.1, 0.1, 1.0], metallic: 0.0, roughness: 0.5, ..Default::default() };
            h.state_mut().doc.execute(Command::SetMaterial { id, material }).unwrap();
        };
        let centre = |h: &Harness<'static, ModelApp>| {
            let (pixels, _) = h.state().render_view.image().unwrap();
            let i = (24 * 64 + 32) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        let grey = centre(&h);
        recolour(&mut h, 0.9);
        h.step();
        assert!(h.state().render_view.rendering() || h.state().render_view.progress().0 == 4, "a change restarts the render");
        wait_until_done(&mut h);
        let red = centre(&h);
        assert!(red[0] > red[1].saturating_add(40) && grey[0].abs_diff(grey[1]) < 30, "grey {grey:?} then red {red:?}");
        // With live update off the image stays until Render is pressed. A render still finishing
        // from before the switch is waited out first (on a busy machine it can take more than a
        // frame or two); then an edit starts nothing and leaves the picture as it was.
        h.state_mut().render_view.live = false;
        wait_until_done(&mut h);
        let before = centre(&h);
        recolour(&mut h, 0.05);
        for _ in 0..5 {
            h.step();
            assert!(!h.state().render_view.rendering(), "an edit with live update off starts no render");
        }
        assert_eq!(centre(&h), before);
        assert_eq!(before, red, "the picture is still the red one");
        h.get_by_role_and_label(Role::Button, "Render").click();
        h.step();
        wait_until_done(&mut h);
        assert!(centre(&h)[0] < red[0]);
        // Daylight shows its two sun fields and renders a different picture.
        let studio = centre(&h);
        assert!(h.query_by_label("Sun height").is_none());
        h.state_mut().render_view.light = Light::Daylight;
        h.step();
        open_popover(&mut h, "Lighting");
        assert!(h.get_all_by_label("Sun height").count() >= 1 && h.get_all_by_label("Sun direction").count() >= 1);
        h.key_press(Key::Escape);
        h.step();
        h.get_by_role_and_label(Role::Button, "Render").click();
        h.step();
        wait_until_done(&mut h);
        assert_ne!(centre(&h), studio);
        assert!(h.state().render_view.state.starts_with("Render finished"), "{}", h.state().render_view.state);
        // A panorama lights the scene with its own colour; the picker is a named button.
        let image = modelcraft_render::pathtrace::texture::Image::filled(8, 4, modelcraft_render::pathtrace::texture::Kind::Color, [0.0, 0.0, 3.0, 1.0]);
        h.state_mut().render_view.panorama = Some(("blue.hdr".into(), image));
        h.state_mut().render_view.light = Light::Panorama;
        h.step();
        open_popover(&mut h, "Lighting");
        h.get_by_role_and_label(Role::Button, "Choose Panorama…");
        assert!(h.get_all_by_label("Turn").count() >= 1);
        h.key_press(Key::Escape);
        h.step();
        h.get_by_role_and_label(Role::Button, "Render").click();
        h.step();
        wait_until_done(&mut h);
        let blue = centre(&h);
        assert!(blue[2] > blue[0].saturating_add(30), "lit by a blue panorama: {blue:?}");
        // Stop is a keyboard-reachable button and reports where it stopped.
        h.state_mut().render_view.samples = 60_000;
        h.get_by_role_and_label(Role::Button, "Render").click();
        h.step();
        h.step();
        assert!(h.state().render_view.rendering());
        h.get_by_role_and_label(Role::Button, "Stop").click();
        h.step();
        h.step();
        assert!(!h.state().render_view.rendering());
        assert!(h.state().render_view.state.starts_with("Render stopped at"), "{}", h.state().render_view.state);
    }
}
