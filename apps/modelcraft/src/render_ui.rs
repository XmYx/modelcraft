//! Render settings, the frame queue and the Render menu.
//!
//! The Render Settings window edits what the project keeps for its renders
//! ([`modelcraft_engine::scene::stage::RenderConfig`]): the camera, picture size, the range of
//! frames, how files are saved, which passes an EXR holds, the region kept, quality, and the
//! toon shading and contour lines of the picture. Every
//! change is a `stage` command, so it is undoable and saved with the project.
//!
//! The queue renders the project's frame range on a worker thread from a copy of the scene
//! ([`modelcraft_render::batch`]); it writes numbered files, hands each finished frame to the
//! Picture Viewer, reports its progress through a live region and can be cancelled from the
//! window, the palette or Esc.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use egui::{Key, RichText};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::stage::{
    BucketOrder, MAX_BUCKET, MAX_CONTOUR_WIDTH, MAX_SHUTTER, MAX_SIDE, MAX_TIME_LIMIT, MAX_TOON_BANDS, MIN_BUCKET, OutputFormat, Pass, RenderConfig,
    ShutterOffset, ViewTransform,
};
use modelcraft_engine::{Command, StageCommand};
use modelcraft_render::batch::{self, Frame, Job, Progress};
use modelcraft_render::trace::Lighting;

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderAction {
    /// The Render Settings window.
    Settings,
    /// The Picture Viewer window.
    Pictures,
    /// Render the project's frame range to numbered files.
    RenderFrames,
    CancelFrames,
    /// Draw the render region with the next drag in a viewport.
    DrawRegion,
    /// Render the whole picture again.
    ClearRegion,
    /// Choose a `.cube` file as the look.
    ChooseLook,
    /// Choose a colour config file.
    ChooseColourConfig,
    /// Turn the project's toon shading for renders on or off.
    ToggleToon,
    /// Turn the project's contour lines for renders on or off.
    ToggleContours,
}

impl RenderAction {
    pub const ALL: [RenderAction; 10] = [
        RenderAction::Settings,
        RenderAction::Pictures,
        RenderAction::RenderFrames,
        RenderAction::CancelFrames,
        RenderAction::DrawRegion,
        RenderAction::ClearRegion,
        RenderAction::ChooseLook,
        RenderAction::ChooseColourConfig,
        RenderAction::ToggleToon,
        RenderAction::ToggleContours,
    ];

    pub fn label(self) -> String {
        match self {
            RenderAction::Settings => tl!("Render Settings…"),
            RenderAction::Pictures => tl!("Picture Viewer"),
            RenderAction::RenderFrames => tl!("Render Frames to Files"),
            RenderAction::CancelFrames => tl!("Cancel Frame Render"),
            RenderAction::DrawRegion => tl!("Draw Render Region"),
            RenderAction::ClearRegion => tl!("Clear Render Region"),
            RenderAction::ChooseLook => tl!("Choose Look File…"),
            RenderAction::ChooseColourConfig => tl!("Choose Colour Config…"),
            RenderAction::ToggleToon => tl!("Toon Shading for Renders"),
            RenderAction::ToggleContours => tl!("Contour Lines for Renders"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            RenderAction::Settings => "render.settings",
            RenderAction::Pictures => "render.pictures",
            RenderAction::RenderFrames => "render.frames",
            RenderAction::CancelFrames => "render.cancel_frames",
            RenderAction::DrawRegion => "render.draw_region",
            RenderAction::ClearRegion => "render.clear_region",
            RenderAction::ChooseLook => "render.choose_look",
            RenderAction::ChooseColourConfig => "render.choose_colour_config",
            RenderAction::ToggleToon => "render.toggle_toon",
            RenderAction::ToggleContours => "render.toggle_contours",
        }
    }

    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            RenderAction::Settings => Some("Cmd+Shift+F9"),
            RenderAction::Pictures => Some("Shift+F9"),
            _ => None,
        }
    }
}

/// The Render menu.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Rendering"), |ui| {
        let ctx = ui.ctx().clone();
        for a in [crate::actions::Action::RenderView]
            .into_iter()
            .chain(RenderAction::ALL.map(crate::actions::Action::Render))
            .chain(crate::bake_ui::BakeAction::ALL.map(crate::actions::Action::Bake))
            .chain(crate::matgraph_ui::MatAction::ALL.map(crate::actions::Action::Material))
            .chain(crate::stage_ui::LINK_ACTIONS.map(crate::actions::Action::Stage))
        {
            let b = egui::Button::new(a.label()).shortcut_text(a.shortcut_text(app));
            if ui.add(b).clicked() {
                app.act(&ctx, a);
                ui.close();
            }
        }
    });
}

pub fn act(app: &mut ModelApp, ctx: &egui::Context, a: RenderAction) {
    match a {
        RenderAction::Settings => {
            app.render_ui.open = !app.render_ui.open;
            app.render_ui.focus_pending = app.render_ui.open;
        }
        RenderAction::Pictures => crate::picture_viewer::toggle(app),
        RenderAction::RenderFrames => start_queue(app, ctx),
        RenderAction::CancelFrames => cancel(app),
        RenderAction::DrawRegion => {
            let tool = &mut app.render_ui.region;
            tool.drawing = !tool.drawing;
            app.status = if tool.drawing {
                tl!("Drag in a viewport's render frame to draw the render region; Esc cancels")
            } else {
                tl!("Drawing the render region cancelled")
            };
        }
        RenderAction::ClearRegion => crate::render_region::set_region(app, None),
        RenderAction::ChooseLook => {
            if let Some(path) = rfd::FileDialog::new().add_filter(tl!("3D LUT"), &["cube"]).pick_file() {
                set_colour_file(app, ColourFile::Look, path.display().to_string());
            }
        }
        RenderAction::ChooseColourConfig => {
            if let Some(path) = rfd::FileDialog::new().add_filter(tl!("Colour config"), &["toml"]).pick_file() {
                set_colour_file(app, ColourFile::Config, path.display().to_string());
            }
        }
        RenderAction::ToggleToon | RenderAction::ToggleContours => {
            let mut c = app.doc.scene.render.clone();
            let on = if a == RenderAction::ToggleToon {
                c.toon.enabled = !c.toon.enabled;
                c.toon.enabled
            } else {
                c.contours.enabled = !c.contours.enabled;
                c.contours.enabled
            };
            app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            app.status = match (a, on) {
                (RenderAction::ToggleToon, true) => tl!("Renders use toon shading"),
                (RenderAction::ToggleToon, false) => tl!("Renders use physically based light"),
                (_, true) => tl!("Renders draw contour lines"),
                (_, false) => tl!("Renders draw no contour lines"),
            };
        }
    }
}

/// The two colour files a project may name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColourFile {
    Look,
    Config,
}

/// Name a look or colour config file in the project (empty: none), one undo step, and say
/// whether it could be read.
pub(crate) fn set_colour_file(app: &mut ModelApp, which: ColourFile, path: String) {
    let mut config = app.doc.scene.render.clone();
    match which {
        ColourFile::Look => config.look = path,
        ColourFile::Config => {
            config.colour_config = path;
            // A view or space of the old config means nothing in the new one.
            if config.colour_config.is_empty() {
                config.config_view.clear();
                if modelcraft_render::colour::Space::builtin(&config.working_space).is_none() {
                    config.working_space = "rec709".into();
                }
            }
        }
    }
    let config = config.sanitized();
    if config != app.doc.scene.render {
        app.run(Command::Stage(StageCommand::SetRenderSettings { config }));
    }
    app.status = match modelcraft_render::colour::Colour::of(&app.doc.scene.render) {
        Ok(_) => tl!("Colour settings changed"),
        Err(e) => crate::tlf!("Colour settings: {error}", error = e),
    };
}

/// The project's colour config, read once per path (and again when the path changes).
pub(crate) fn colour_config(app: &mut ModelApp) -> Result<Option<modelcraft_render::colour::ColourConfig>, String> {
    let path = app.doc.scene.render.colour_config.clone();
    if path.is_empty() {
        return Ok(None);
    }
    if app.render_ui.colour_cache.as_ref().is_none_or(|(p, _)| *p != path) {
        let read = modelcraft_render::colour::ColourConfig::load(std::path::Path::new(&path));
        app.render_ui.colour_cache = Some((path, read));
    }
    match &app.render_ui.colour_cache {
        Some((_, Ok(c))) => Ok(Some(c.clone())),
        Some((_, Err(e))) => Err(e.clone()),
        None => Ok(None),
    }
}

/// Why the project's colour settings cannot be used (a file that cannot be read, a name that
/// is not in the config), checked once per change of the settings rather than every frame.
pub(crate) fn colour_problem(app: &mut ModelApp) -> Option<String> {
    let c = &app.doc.scene.render;
    let key = format!("{}\u{0}{}\u{0}{}\u{0}{}", c.colour_config, c.config_view, c.working_space, c.look);
    if app.render_ui.colour_check.as_ref().is_none_or(|(k, _)| *k != key) {
        let problem = modelcraft_render::colour::Colour::of(c).err();
        app.render_ui.colour_check = Some((key, problem));
    }
    app.render_ui.colour_check.as_ref().and_then(|(_, p)| p.clone())
}

/// A built-in view's name in the interface.
pub(crate) fn view_label(v: ViewTransform) -> String {
    match v {
        ViewTransform::Standard => tl!("Standard (sRGB)"),
        ViewTransform::Rec709 => tl!("Rec. 709 display"),
        ViewTransform::DisplayP3 => tl!("Display P3"),
        ViewTransform::FilmCurve => tl!("Film curve"),
        ViewTransform::AcesStyle => tl!("ACES-style filmic"),
    }
}

/// A working space's name in the interface.
fn space_label(id: &str) -> String {
    match id {
        "rec709" => tl!("Linear Rec. 709 (sRGB primaries)"),
        "acescg" => tl!("ACEScg"),
        other => other.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Output,
    Save,
    Passes,
    Region,
    Colour,
    Quality,
    Sampling,
    Style,
    Frames,
}

impl Category {
    const ALL: [Category; 9] = [
        Category::Output,
        Category::Save,
        Category::Passes,
        Category::Region,
        Category::Colour,
        Category::Quality,
        Category::Sampling,
        Category::Style,
        Category::Frames,
    ];

    fn label(self) -> String {
        match self {
            Category::Output => tl!("Output"),
            Category::Save => tl!("Save"),
            Category::Passes => tl!("Passes"),
            Category::Region => tl!("Region"),
            Category::Colour => tl!("Colour"),
            Category::Quality => tl!("Quality"),
            Category::Sampling => tl!("Sampling"),
            Category::Style => tl!("Toon and contours"),
            Category::Frames => tl!("Frame Queue"),
        }
    }
}

enum Message {
    Frame(Frame),
    Done(Result<Vec<std::path::PathBuf>, String>),
}

struct Queue {
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    rx: Mutex<Receiver<Message>>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The window's state and the queue in progress.
pub struct RenderUi {
    pub open: bool,
    pub category: Category,
    pub focus_pending: bool,
    had_focus: bool,
    queue: Option<Queue>,
    /// The line the window announces: progress, the result, or why the queue stopped.
    pub state: String,
    /// Files the last queue wrote.
    pub written: Vec<std::path::PathBuf>,
    /// The output path while it is being typed.
    output_edit: Option<String>,
    /// Drawing and dragging the render region.
    pub region: crate::render_region::RegionTool,
    /// The colour config file last read, by path.
    colour_cache: Option<(String, Result<modelcraft_render::colour::ColourConfig, String>)>,
    /// The colour settings last checked and what was wrong with them.
    colour_check: Option<(String, Option<String>)>,
}

impl Default for RenderUi {
    fn default() -> Self {
        RenderUi {
            open: false,
            category: Category::Output,
            focus_pending: false,
            had_focus: false,
            queue: None,
            state: String::new(),
            written: Vec::new(),
            output_edit: None,
            region: Default::default(),
            colour_cache: None,
            colour_check: None,
        }
    }
}

impl RenderUi {
    /// Whether a queue is rendering.
    pub fn busy(&self) -> bool {
        self.queue.is_some()
    }

    /// Frames done and frames in all, while a queue runs.
    pub fn progress(&self) -> Option<(u32, u32)> {
        self.queue.as_ref().map(|q| (q.progress.done.load(Ordering::Relaxed), q.progress.total.load(Ordering::Relaxed)))
    }
}

fn start_queue(app: &mut ModelApp, ctx: &egui::Context) {
    if app.render_ui.queue.is_some() {
        app.status = tl!("A frame render is already running");
        return;
    }
    let config = app.doc.scene.render.sanitized();
    if config.output.trim().is_empty() {
        app.render_ui.state = tl!("Choose where the frames are written first (Render Settings, Save).");
        app.render_ui.open = true;
        app.render_ui.category = Category::Save;
        app.render_ui.focus_pending = true;
        return;
    }
    app.doc.sync_sculpt();
    let job = Job {
        scene: app.doc.scene.clone(),
        viewport: app.views[app.active_view.min(3)].camera,
        lighting: lighting_of(app),
        ground: true,
        config,
        device: device_of(app),
        write: true,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Progress::default());
    let (tx, rx) = channel();
    let (c, p, repaint) = (cancel.clone(), progress.clone(), ctx.clone());
    let spawned = std::thread::Builder::new().name("render-frames".into()).spawn(move || {
        let tx_frame = tx.clone();
        let result = batch::run(&job, &c, &p, &mut |f| {
            let _ = tx_frame.send(Message::Frame(f));
            repaint.request_repaint();
        });
        let _ = tx.send(Message::Done(result));
        repaint.request_repaint();
    });
    match spawned {
        Ok(handle) => {
            app.render_ui.queue = Some(Queue { cancel, progress, rx: Mutex::new(rx), handle: Some(handle) });
            app.render_ui.written.clear();
            app.render_ui.state = tl!("Rendering frames…");
        }
        Err(e) => app.render_ui.state = crate::tlf!("Frame render failed: {error}", error = e),
    }
}

fn cancel(app: &mut ModelApp) {
    if let Some(q) = &app.render_ui.queue {
        q.cancel.store(true, Ordering::Relaxed);
        app.render_ui.state = tl!("Cancelling the frame render…");
    }
}

/// The lighting the Render View is set to, so frames match what it shows.
fn lighting_of(app: &ModelApp) -> Lighting {
    let v = &app.render_view;
    match v.light {
        crate::render_view::Light::Studio => Lighting::Studio,
        crate::render_view::Light::Daylight => Lighting::Daylight { elevation: v.sun_elevation.to_radians(), azimuth: v.sun_azimuth.to_radians() },
        crate::render_view::Light::Panorama => match &v.panorama {
            Some((_, image)) => Lighting::Image { image: image.clone(), rotation: v.sun_azimuth.to_radians() },
            None => Lighting::Studio,
        },
    }
}

fn device_of(app: &ModelApp) -> batch::Device {
    match app.render_view.device {
        crate::render_view::Device::Auto => batch::Device::Auto,
        crate::render_view::Device::Cpu => batch::Device::Cpu,
        crate::render_view::Device::Gpu => batch::Device::Gpu,
    }
}

/// Take what the queue has finished: pictures for the viewer, and the end of the run.
pub fn tick(app: &mut ModelApp, ctx: &egui::Context) {
    let mut frames = Vec::new();
    let mut done = None;
    if let Some(q) = &app.render_ui.queue {
        let rx = q.rx.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            match rx.try_recv() {
                Ok(Message::Frame(f)) => frames.push(f),
                Ok(Message::Done(r)) => done = Some(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done.get_or_insert(Err(tl!("the frame render stopped unexpectedly")));
                    break;
                }
            }
        }
    }
    for f in frames {
        if let Some(p) = &f.path {
            app.render_ui.written.push(p.clone());
        }
        app.pictures.add(f.picture);
    }
    if let Some(result) = done {
        let cancelled = app.render_ui.queue.as_ref().is_some_and(|q| q.cancel.load(Ordering::Relaxed));
        app.render_ui.queue = None;
        let n = app.render_ui.written.len();
        app.render_ui.state = match result {
            Err(e) => crate::tlf!("Frame render failed: {error}", error = e),
            Ok(_) if cancelled => crate::tlf!("Frame render cancelled after {count} files", count = n),
            Ok(_) => crate::tlf!("Frame render finished: {count} files", count = n),
        };
        app.status = app.render_ui.state.clone();
    } else if app.render_ui.queue.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Esc closes the settings window when focus is inside it, and cancels a running queue first.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if (app.render_ui.region.drawing || app.render_ui.region.drag.is_some()) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        app.render_ui.region = Default::default();
        app.status = tl!("Drawing the render region cancelled");
        return true;
    }
    if !app.render_ui.open || !app.render_ui.had_focus {
        return false;
    }
    if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return false;
    }
    if app.render_ui.queue.is_some() {
        cancel(app);
    } else {
        app.render_ui.open = false;
        app.render_ui.had_focus = false;
    }
    true
}

/// A change to the project's render settings: previewed while a drag lasts, one undo step after.
pub(crate) fn commit(app: &mut ModelApp, r: &egui::Response, config: &RenderConfig) {
    let new = config.sanitized();
    if r.changed() && r.dragged() {
        if app.prop_snapshot.is_none() {
            app.prop_snapshot = Some(Box::new(app.doc.scene.clone()));
        }
        app.doc.scene.render = new;
        return;
    }
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        if let Some(s) = app.prop_snapshot.take() {
            app.doc.scene = *s;
        }
        if app.doc.scene.render != new {
            app.run(Command::Stage(StageCommand::SetRenderSettings { config: new }));
        }
    }
}

fn drag_u32(
    app: &mut ModelApp,
    ui: &mut egui::Ui,
    c: &mut RenderConfig,
    name: String,
    range: std::ops::RangeInclusive<u32>,
    pick: impl Fn(&mut RenderConfig) -> &mut u32,
) {
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(pick(c)).range(range));
        set_name(ui, &r, name);
        commit(app, &r, c);
    });
}

fn drag_f32(
    app: &mut ModelApp,
    ui: &mut egui::Ui,
    c: &mut RenderConfig,
    name: String,
    (range, speed): (std::ops::RangeInclusive<f32>, f64),
    pick: impl Fn(&mut RenderConfig) -> &mut f32,
) {
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(pick(c)).range(range).speed(speed).max_decimals(3));
        set_name(ui, &r, name);
        commit(app, &r, c);
    });
}

/// The Toon and contours page: the cel-shading style and the contour lines of renders.
fn style_page(app: &mut ModelApp, ui: &mut egui::Ui, c: &mut RenderConfig) {
    let r = ui.checkbox(&mut c.toon.enabled, tl!("Toon shading"));
    if r.changed() {
        app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
    }
    ui.add_enabled_ui(c.toon.enabled, |ui| {
        drag_u32(app, ui, c, tl!("Tone bands"), 1..=MAX_TOON_BANDS, |c| &mut c.toon.bands);
        drag_f32(app, ui, c, tl!("Tone softness"), (0.0..=1.0, 0.01), |c| &mut c.toon.softness);
        drag_f32(app, ui, c, tl!("Shadow tone"), (0.0..=1.0, 0.01), |c| &mut c.toon.shadow);
        drag_f32(app, ui, c, tl!("Rim light"), (0.0..=4.0, 0.01), |c| &mut c.toon.rim);
    });
    ui.label(
        RichText::new(tl!("Surfaces are drawn in flat tones of their base colour, one step per band, with no reflections or bounced light."))
            .color(theme::text_dim())
            .small(),
    );
    ui.separator();
    let r = ui.checkbox(&mut c.contours.enabled, tl!("Contour lines"));
    if r.changed() {
        app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
    }
    ui.add_enabled_ui(c.contours.enabled, |ui| {
        drag_f32(app, ui, c, tl!("Line width (pixels)"), (0.5..=MAX_CONTOUR_WIDTH, 0.05), |c| &mut c.contours.width);
        for (k, name) in [tl!("Line red"), tl!("Line green"), tl!("Line blue")].into_iter().enumerate() {
            drag_f32(app, ui, c, name, (0.0..=1.0, 0.01), |c| &mut c.contours.color[k]);
        }
        drag_f32(app, ui, c, tl!("Depth step"), (0.001..=10.0, 0.005), |c| &mut c.contours.depth);
        drag_f32(app, ui, c, tl!("Crease angle (degrees)"), (1.0..=180.0, 0.5), |c| &mut c.contours.angle);
    });
    ui.label(
        RichText::new(tl!(
            "Lines are drawn where depth jumps by more than the depth step, or the surface turns by more than the crease angle (180 draws outlines only)."
        ))
        .color(theme::text_dim())
        .small(),
    );
    ui.label(
        RichText::new(tl!("Used by frames written to files, the Render View and the command line; an EXR can keep the lines as their own layer."))
            .color(theme::text_dim())
            .small(),
    );
}

fn drag_i32(app: &mut ModelApp, ui: &mut egui::Ui, c: &mut RenderConfig, name: String, pick: impl Fn(&mut RenderConfig) -> &mut i32) {
    ui.horizontal(|ui| {
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(pick(c)).range(-1_000_000..=1_000_000));
        set_name(ui, &r, name);
        commit(app, &r, c);
    });
}

fn camera_name(app: &ModelApp, id: Option<ObjectId>) -> String {
    id.and_then(|i| app.doc.scene.get(i)).map_or_else(|| tl!("Viewport view"), |o| o.name.clone())
}

fn page(app: &mut ModelApp, ui: &mut egui::Ui, category: Category, c: &mut RenderConfig) {
    match category {
        Category::Output => {
            ui.horizontal(|ui| {
                ui.label(tl!("Camera"));
                let shown = camera_name(app, app.doc.scene.render_camera());
                let r = egui::ComboBox::from_id_salt("render-camera").selected_text(shown).show_ui(ui, |ui| {
                    let current = app.doc.scene.render_camera();
                    if ui.selectable_label(current.is_none(), tl!("Viewport view")).clicked() && current.is_some() {
                        app.run(Command::Stage(StageCommand::SetRenderCamera { id: None }));
                    }
                    for id in app.doc.scene.cameras() {
                        let name = camera_name(app, Some(id));
                        if ui.selectable_label(current == Some(id), name).clicked() && current != Some(id) {
                            app.run(Command::Stage(StageCommand::SetRenderCamera { id: Some(id) }));
                        }
                    }
                });
                set_name(ui, &r.response, tl!("Camera"));
            });
            drag_u32(app, ui, c, tl!("Width"), 16..=MAX_SIDE, |c| &mut c.width);
            drag_u32(app, ui, c, tl!("Height"), 16..=MAX_SIDE, |c| &mut c.height);
            drag_i32(app, ui, c, tl!("First frame"), |c| &mut c.frame_start);
            drag_i32(app, ui, c, tl!("Last frame"), |c| &mut c.frame_end);
            drag_u32(app, ui, c, tl!("Frame step"), 1..=10_000, |c| &mut c.frame_step);
            let [w, h] = c.output_size();
            ui.label(
                RichText::new(crate::tlf!("{count} frames, each {width} by {height} pixels", count = c.frames().len(), width = w, height = h))
                    .color(theme::text_dim()),
            );
        }
        Category::Save => {
            ui.horizontal(|ui| {
                ui.label(tl!("Format"));
                let name = |f: OutputFormat| match f {
                    OutputFormat::Png => tl!("PNG (8-bit)"),
                    OutputFormat::Exr => tl!("EXR (float)"),
                };
                let r = egui::ComboBox::from_id_salt("render-format").selected_text(name(c.format)).show_ui(ui, |ui| {
                    for f in [OutputFormat::Png, OutputFormat::Exr] {
                        ui.selectable_value(&mut c.format, f, name(f));
                    }
                });
                set_name(ui, &r.response, tl!("Format"));
                if c.format != app.doc.scene.render.format {
                    app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                    r.response.request_focus();
                }
            });
            let r = ui.add_enabled(c.format == OutputFormat::Exr, egui::Checkbox::new(&mut c.exr_half, tl!("Half floats (16-bit EXR)")));
            if r.changed() {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            }
            let r = ui.add_enabled(c.format == OutputFormat::Exr, egui::Checkbox::new(&mut c.exr_parts, tl!("One part per layer (multi-part EXR)")));
            if r.changed() {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            }
            ui.horizontal(|ui| {
                ui.label(tl!("Frames go to"));
                // The text is kept while it is edited, and follows the project otherwise.
                let mut text = app.render_ui.output_edit.clone().unwrap_or_else(|| c.output.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(tl!("a file name, such as shot.png or shot_####.png")).desired_width(280.0));
                set_name(ui, &r, tl!("Frames go to"));
                if r.changed() {
                    app.render_ui.output_edit = Some(text);
                }
                if r.lost_focus()
                    && let Some(t) = app.render_ui.output_edit.take()
                    && t != c.output
                {
                    c.output = t;
                    app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                }
                if ui.button(tl!("Choose…")).clicked()
                    && let Some(path) = rfd::FileDialog::new().set_file_name("render.png").save_file()
                {
                    c.output = path.display().to_string();
                    app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                }
            });
            ui.horizontal(|ui| {
                ui.label(tl!("Exposure (stops)"));
                let r = ui.add(egui::DragValue::new(&mut c.exposure).speed(0.05).range(-16.0..=16.0));
                set_name(ui, &r, tl!("Exposure (stops)"));
                commit(app, &r, c);
            });
            ui.horizontal(|ui| {
                ui.label(tl!("View transform"));
                let name = view_label;
                let r = egui::ComboBox::from_id_salt("render-view-transform").selected_text(name(c.view)).show_ui(ui, |ui| {
                    for v in ViewTransform::ALL {
                        ui.selectable_value(&mut c.view, v, name(v));
                    }
                });
                set_name(ui, &r.response, tl!("View transform"));
                if c.view != app.doc.scene.render.view {
                    app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                    r.response.request_focus();
                }
            });
            let r = ui.checkbox(&mut c.denoise, tl!("Denoise finished pictures"));
            if r.changed() {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            }
        }
        Category::Passes => {
            ui.label(
                RichText::new(tl!("An EXR file keeps these as layers next to the picture. A PNG holds the picture only.")).color(theme::text_dim()).small(),
            );
            let enabled = c.format == OutputFormat::Exr;
            let before = c.passes.clone();
            for pass in Pass::ALL.into_iter().filter(|p| *p != Pass::Beauty) {
                let mut on = c.passes.contains(&pass);
                let r = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, tl!(pass.title())));
                if r.changed() {
                    if on {
                        c.passes.push(pass);
                    } else {
                        c.passes.retain(|p| *p != pass);
                    }
                }
            }
            if c.passes != before {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            }
            if !enabled {
                ui.label(RichText::new(tl!("Choose the EXR format on the Save page to keep passes.")).color(theme::text_dim()).small());
            }
        }
        Category::Region => {
            let mut on = c.region.is_some();
            if ui.checkbox(&mut on, tl!("Keep only a region of the picture")).changed() {
                c.region = on.then_some([0.0, 0.0, 1.0, 1.0]);
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            }
            if let Some(mut r) = c.region {
                for (k, name) in [tl!("Left"), tl!("Top"), tl!("Right"), tl!("Bottom")].into_iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(name.clone());
                        let resp = ui.add(egui::DragValue::new(&mut r[k]).speed(0.005).range(0.0..=1.0).max_decimals(3));
                        set_name(ui, &resp, name);
                        if resp.changed() {
                            c.region = Some(r);
                        }
                        commit(app, &resp, c);
                    });
                }
                ui.label(
                    RichText::new(tl!("Only the region is rendered. PNG pictures are cut to it; EXR files keep its place in the whole picture."))
                        .color(theme::text_dim())
                        .small(),
                );
            }
            ui.horizontal(|ui| {
                if ui.button(tl!("Draw in Viewport")).clicked() {
                    let ctx = ui.ctx().clone();
                    act(app, &ctx, RenderAction::DrawRegion);
                }
                if ui.add_enabled(c.region.is_some(), egui::Button::new(tl!("Clear Region"))).clicked() {
                    crate::render_region::set_region(app, None);
                    c.region = None;
                }
            });
        }
        Category::Colour => colour_page(app, ui, c),
        Category::Quality => {
            drag_u32(app, ui, c, tl!("Samples per pixel"), 1..=65_536, |c| &mut c.samples);
            drag_u32(app, ui, c, tl!("Light bounces"), 1..=64, |c| &mut c.bounces);
            drag_u32(app, ui, c, tl!("Diffuse bounces"), 0..=64, |c| &mut c.lobe_bounces[0]);
            drag_u32(app, ui, c, tl!("Glossy bounces"), 0..=64, |c| &mut c.lobe_bounces[1]);
            drag_u32(app, ui, c, tl!("Transmission bounces"), 0..=64, |c| &mut c.lobe_bounces[2]);
            ui.horizontal(|ui| {
                ui.label(tl!("Brightest indirect sample"));
                let r = ui.add(egui::DragValue::new(&mut c.clamp).speed(0.1).range(0.0..=1.0e6));
                set_name(ui, &r, tl!("Brightest indirect sample"));
                commit(app, &r, c);
            });
            ui.label(RichText::new(tl!("0 leaves indirect light unbounded; a limit removes bright specks.")).color(theme::text_dim()).small());
            ui.label(
                RichText::new(tl!("These are used for frames written to files. The Render View has its own, lighter settings."))
                    .color(theme::text_dim())
                    .small(),
            );
        }
        Category::Sampling => sampling_page(app, ui, c),
        Category::Style => style_page(app, ui, c),
        Category::Frames => {
            ui.horizontal(|ui| {
                let busy = app.render_ui.busy();
                let go = ui.add_enabled(!busy, egui::Button::new(tl!("Render Frames")));
                if std::mem::take(&mut app.render_ui.focus_pending) {
                    go.request_focus();
                }
                if go.clicked() {
                    let ctx = ui.ctx().clone();
                    act(app, &ctx, RenderAction::RenderFrames);
                }
                if ui.add_enabled(busy, egui::Button::new(tl!("Cancel"))).clicked() {
                    cancel(app);
                }
            });
            if let Some((done, total)) = app.render_ui.progress() {
                let bar = ui.add(egui::ProgressBar::new(if total > 0 { done as f32 / total as f32 } else { 0.0 }).text(crate::tlf!(
                    "{done} of {total} frames",
                    done = done,
                    total = total
                )));
                set_name(ui, &bar, crate::tlf!("Frame render progress: {done} of {total} frames", done = done, total = total));
            }
            for p in app.render_ui.written.iter().rev().take(5) {
                ui.label(RichText::new(p.display().to_string()).color(theme::text_dim()).small());
            }
        }
    }
}

/// Working space, colour config, view and look.
fn colour_page(app: &mut ModelApp, ui: &mut egui::Ui, c: &mut RenderConfig) {
    let file_config = colour_config(app);
    let (spaces, views) = match &file_config {
        Ok(Some(f)) => (f.space_names(), f.views.iter().map(|v| v.name.clone()).collect::<Vec<_>>()),
        _ => (modelcraft_engine::scene::stage::WORKING_SPACES.iter().map(|s| s.to_string()).collect(), Vec::new()),
    };
    ui.horizontal(|ui| {
        ui.label(tl!("Working colour space"));
        let r = egui::ComboBox::from_id_salt("render-working-space").selected_text(space_label(&c.working_space)).show_ui(ui, |ui| {
            for s in &spaces {
                ui.selectable_value(&mut c.working_space, s.clone(), space_label(s));
            }
        });
        set_name(ui, &r.response, tl!("Working colour space"));
        if c.working_space != app.doc.scene.render.working_space {
            app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            r.response.request_focus();
        }
    });
    ui.label(
        RichText::new(tl!("Light is traced with Rec. 709 primaries; EXR files hold it converted into the working space and say which."))
            .color(theme::text_dim())
            .small(),
    );
    ui.horizontal(|ui| {
        ui.label(tl!("View"));
        let shown = if c.config_view.is_empty() { view_label(c.view) } else { c.config_view.clone() };
        let r = egui::ComboBox::from_id_salt("render-colour-view").selected_text(shown).show_ui(ui, |ui| {
            for v in ViewTransform::ALL {
                if ui.selectable_label(c.config_view.is_empty() && c.view == v, view_label(v)).clicked() {
                    c.view = v;
                    c.config_view.clear();
                }
            }
            for name in &views {
                if ui.selectable_label(c.config_view == *name, name.clone()).clicked() {
                    c.config_view = name.clone();
                }
            }
        });
        set_name(ui, &r.response, tl!("View"));
        if c.view != app.doc.scene.render.view || c.config_view != app.doc.scene.render.config_view {
            app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
            r.response.request_focus();
        }
    });
    for (which, label, current) in [(ColourFile::Look, tl!("Look file"), c.look.clone()), (ColourFile::Config, tl!("Colour config"), c.colour_config.clone())] {
        ui.horizontal(|ui| {
            ui.label(label.clone());
            let shown = if current.is_empty() { tl!("none") } else { current.clone() };
            ui.label(RichText::new(shown).color(theme::text_dim()));
            let choose = ui.button(tl!("Choose…"));
            set_name(ui, &choose, crate::tlf!("Choose {what}", what = label.clone()));
            if choose.clicked() {
                let ctx = ui.ctx().clone();
                act(app, &ctx, if which == ColourFile::Look { RenderAction::ChooseLook } else { RenderAction::ChooseColourConfig });
            }
            let clear = ui.add_enabled(!current.is_empty(), egui::Button::new(tl!("Clear")));
            set_name(ui, &clear, crate::tlf!("Clear {what}", what = label));
            if clear.clicked() {
                set_colour_file(app, which, String::new());
            }
        });
    }
    let problem = match &file_config {
        Err(e) => Some(e.clone()),
        Ok(_) => colour_problem(app),
    };
    if let Some(e) = problem {
        let line = ui.label(RichText::new(crate::tlf!("Colour settings: {error}", error = e)).color(theme::text()));
        ui.ctx().accesskit_node_builder(line.id, |n| n.set_live(egui::accesskit::Live::Polite));
    }
    ui.label(
        RichText::new(tl!("A look is a .cube 3D LUT applied to the picture's display colours. A colour config (TOML) adds working spaces and views."))
            .color(theme::text_dim())
            .small(),
    );
}

fn bucket_order_label(o: BucketOrder) -> String {
    match o {
        BucketOrder::Spiral => tl!("Spiral from the centre"),
        BucketOrder::Rows => tl!("Rows"),
    }
}

/// Adaptive sampling, the time limit and buckets: how a render spends its samples.
fn shutter_offset_label(o: ShutterOffset) -> String {
    match o {
        ShutterOffset::Centred => tl!("Centred on the frame"),
        ShutterOffset::Opening => tl!("Opening at the frame"),
    }
}

/// Motion blur: the shutter's length and where it sits around the frame.
fn motion_blur_section(app: &mut ModelApp, ui: &mut egui::Ui, c: &mut RenderConfig) {
    ui.horizontal(|ui| {
        ui.label(tl!("Shutter (frames, 0 for no motion blur)"));
        let r = ui.add(egui::DragValue::new(&mut c.shutter).speed(0.01).range(0.0..=MAX_SHUTTER).max_decimals(3));
        set_name(ui, &r, tl!("Shutter (frames, 0 for no motion blur)"));
        commit(app, &r, c);
    });
    ui.add_enabled_ui(c.shutter > 0.0, |ui| {
        ui.horizontal(|ui| {
            ui.label(tl!("Shutter opens"));
            let r = egui::ComboBox::from_id_salt("render-shutter-offset").selected_text(shutter_offset_label(c.shutter_offset)).show_ui(ui, |ui| {
                for o in ShutterOffset::ALL {
                    ui.selectable_value(&mut c.shutter_offset, o, shutter_offset_label(o));
                }
            });
            set_name(ui, &r.response, tl!("Shutter opens"));
            if c.shutter_offset != app.doc.scene.render.shutter_offset {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                r.response.request_focus();
            }
        });
    });
    ui.label(
        RichText::new(tl!("Objects that move or change shape, and a moving camera, blur over this part of a frame. 0.5 is a common film look."))
            .color(theme::text_dim())
            .small(),
    );
}

fn sampling_page(app: &mut ModelApp, ui: &mut egui::Ui, c: &mut RenderConfig) {
    let r = ui
        .checkbox(&mut c.adaptive, tl!("Adaptive sampling"))
        .on_hover_text(tl!("Pixels stop taking samples once their noise is below the threshold; the sample count becomes the most a pixel takes."));
    if r.changed() {
        app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
    }
    ui.add_enabled_ui(c.adaptive, |ui| {
        ui.horizontal(|ui| {
            ui.label(tl!("Noise threshold"));
            let r = ui.add(egui::DragValue::new(&mut c.noise_threshold).speed(0.001).range(0.0001..=1.0).max_decimals(4));
            set_name(ui, &r, tl!("Noise threshold"));
            commit(app, &r, c);
        });
        drag_u32(app, ui, c, tl!("Minimum samples"), 2..=65_536, |c| &mut c.min_samples);
    });
    ui.label(
        RichText::new(tl!("The threshold is the relative error a pixel may keep: 0.01 is one percent. Lower is cleaner and slower."))
            .color(theme::text_dim())
            .small(),
    );
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(tl!("Time limit (seconds)"));
        let r = ui.add(egui::DragValue::new(&mut c.time_limit).speed(1.0).range(0.0..=MAX_TIME_LIMIT).max_decimals(1));
        set_name(ui, &r, tl!("Time limit (seconds)"));
        commit(app, &r, c);
    });
    ui.label(
        RichText::new(tl!("0 is no limit. A render stops at the end of the pass running when the time is up; frames each get the limit."))
            .color(theme::text_dim())
            .small(),
    );
    ui.separator();
    let r = ui
        .checkbox(&mut c.buckets, tl!("Buckets"))
        .on_hover_text(tl!("Render the picture square by square, each finished before the next starts. The picture is the same."));
    if r.changed() {
        app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
    }
    ui.add_enabled_ui(c.buckets, |ui| {
        drag_u32(app, ui, c, tl!("Bucket size (pixels)"), MIN_BUCKET..=MAX_BUCKET, |c| &mut c.bucket_size);
        ui.horizontal(|ui| {
            ui.label(tl!("Bucket order"));
            let r = egui::ComboBox::from_id_salt("render-bucket-order").selected_text(bucket_order_label(c.bucket_order)).show_ui(ui, |ui| {
                for o in BucketOrder::ALL {
                    ui.selectable_value(&mut c.bucket_order, o, bucket_order_label(o));
                }
            });
            set_name(ui, &r.response, tl!("Bucket order"));
            if c.bucket_order != app.doc.scene.render.bucket_order {
                app.run(Command::Stage(StageCommand::SetRenderSettings { config: c.sanitized() }));
                r.response.request_focus();
            }
        });
    });
    ui.separator();
    motion_blur_section(app, ui, c);
    ui.label(RichText::new(tl!("These apply to the Render View and to frames written to files.")).color(theme::text_dim()).small());
}

/// The Render Settings window.
pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.render_ui.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "render-settings",
        egui::Window::new(tl!("Render Settings")).id(egui::Id::unique("render-settings")).open(&mut open).collapsible(false).default_size([520.0, 360.0]),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "render-settings", egui::Id::unique("render-settings"));
        let mut config = app.doc.scene.render.clone();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(120.0);
                for (n, cat) in Category::ALL.into_iter().enumerate() {
                    let r = ui.selectable_label(app.render_ui.category == cat, cat.label());
                    if n == 0 && std::mem::take(&mut app.render_ui.focus_pending) && app.render_ui.category != Category::Frames {
                        r.request_focus();
                    }
                    if r.clicked() {
                        app.render_ui.category = cat;
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                let category = app.render_ui.category;
                page(app, ui, category, &mut config);
            });
        });
        ui.separator();
        let line = ui.label(RichText::new(&app.render_ui.state).color(theme::text()));
        ui.ctx().accesskit_node_builder(line.id, |n| n.set_live(egui::accesskit::Live::Polite));
        let layer = ui.layer_id();
        app.render_ui.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.render_ui.open = false;
    }
}
