//! Bake Maps: capture a dense mesh's normals, height, occlusion, curvature, cavities and colour
//! onto the UV layout of a simpler one ([`modelcraft_bake`]).
//!
//! The window takes the selected object as the target and bakes from every other visible surface
//! (or from the other selected objects). The bake runs on a worker thread from a copy of the
//! meshes, reports its rows through a live progress bar, can be cancelled from the window, the
//! palette or Esc, writes one file per map and hands each map to the Picture Viewer.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use egui::{Key, RichText};
use modelcraft_bake::{BakeError, MapKind, Options, Output, Prepared, Progress};
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakeAction {
    /// The Bake Maps window.
    Window,
    /// Bake the selected object now, with the window's settings.
    Run,
    Cancel,
    /// Lay the selected mesh's vertex colours out on its UVs as a picture.
    VertexColoursToTexture,
    /// Read a picture through the selected mesh's UVs into its vertex colours.
    TextureToVertexColours,
    /// Lay what was sculpted on the selected object's detail level out on its UVs as 3D offsets.
    VectorDisplacement,
}

impl BakeAction {
    pub const ALL: [BakeAction; 6] = [
        BakeAction::Window,
        BakeAction::Run,
        BakeAction::Cancel,
        BakeAction::VertexColoursToTexture,
        BakeAction::TextureToVertexColours,
        BakeAction::VectorDisplacement,
    ];

    pub fn label(self) -> String {
        match self {
            BakeAction::Window => tl!("Bake Maps…"),
            BakeAction::Run => tl!("Bake Maps Now"),
            BakeAction::Cancel => tl!("Cancel Bake"),
            BakeAction::VertexColoursToTexture => tl!("Vertex Colours to Texture"),
            BakeAction::TextureToVertexColours => tl!("Texture to Vertex Colours…"),
            BakeAction::VectorDisplacement => tl!("Bake Vector Displacement"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            BakeAction::Window => "uv.bake_maps",
            BakeAction::Run => "uv.bake_maps_now",
            BakeAction::Cancel => "uv.cancel_bake",
            BakeAction::VertexColoursToTexture => "uv.vertex_colours_to_texture",
            BakeAction::TextureToVertexColours => "uv.texture_to_vertex_colours",
            BakeAction::VectorDisplacement => "uv.bake_vector_displacement",
        }
    }
}

pub fn act(app: &mut ModelApp, ctx: &egui::Context, a: BakeAction) {
    match a {
        BakeAction::Window => {
            app.bake.open = !app.bake.open;
            app.bake.focus_pending = app.bake.open;
        }
        BakeAction::Run => start(app, ctx),
        BakeAction::Cancel => cancel(app),
        BakeAction::VertexColoursToTexture => {
            app.bake.state = match vertex_colours_to_texture(app) {
                Ok(path) => crate::tlf!("Vertex colours written to {path}", path = path.display()),
                Err(e) => crate::tlf!("Vertex colours to texture failed: {error}", error = e),
            };
            app.status = app.bake.state.clone();
        }
        BakeAction::VectorDisplacement => {
            app.bake.state = match vector_displacement(app) {
                Ok(path) => crate::tlf!("Vector displacement written to {path}", path = path.display()),
                Err(e) => crate::tlf!("Bake vector displacement failed: {error}", error = e),
            };
            app.status = app.bake.state.clone();
        }
        BakeAction::TextureToVertexColours => {
            if let Some(p) = rfd::FileDialog::new().add_filter(tl!("Images"), &["png", "jpg", "jpeg", "exr", "tif", "tiff", "bmp", "tga", "webp"]).pick_file() {
                texture_to_vertex_colours(app, &p);
            }
        }
    }
}

/// Write what was sculpted on the selected object's sculpt layer, as 3D offsets from the smooth
/// surface of its detail level laid out on that surface's UVs, as `<prefix>_vector_displacement.exr`
/// (32-bit float; the window's size and padding; tangent or object space).
pub fn vector_displacement(app: &mut ModelApp) -> Result<PathBuf, String> {
    let id = target_of(app).ok_or_else(|| tl!("select the sculpted mesh first"))?;
    if app.bake.prefix.trim().is_empty() {
        app.bake.open = true;
        return Err(tl!("choose where the maps are written first"));
    }
    let (smooth, sculpted) = app.doc.sculpted_offsets(id).map_err(|e| e.to_string())?;
    if !smooth.has_uvs() {
        return Err(tl!("the mesh has no UVs to lay the offsets out on"));
    }
    let o = app.bake.options.sanitized();
    let space = if app.bake.vector_object { modelcraft_bake::VectorSpace::Object } else { modelcraft_bake::VectorSpace::Tangent };
    let map = modelcraft_bake::vector_displacement_map(&smooth, &sculpted, o.width, o.height, o.padding, space).map_err(|e| e.to_string())?;
    let path = PathBuf::from(format!("{}_vector_displacement.exr", app.bake.prefix));
    map.write_exr(&path).map_err(|e| e.to_string())?;
    app.bake.files.push(path.clone());
    Ok(path)
}

/// Write the selected mesh's vertex colours, laid out on its UVs, as `<prefix>_vertex_colour.png`
/// (the window's size and padding).
pub fn vertex_colours_to_texture(app: &mut ModelApp) -> Result<PathBuf, String> {
    let id = target_of(app).ok_or_else(|| tl!("select the mesh first"))?;
    if app.bake.prefix.trim().is_empty() {
        app.bake.open = true;
        return Err(tl!("choose where the maps are written first"));
    }
    app.doc.sync_sculpt();
    let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
    if !mesh.has_colors() {
        return Err(tl!("the mesh has no vertex colours"));
    }
    let o = app.bake.options.sanitized();
    let map = modelcraft_bake::vertex_colour_map(&mesh, o.width, o.height, o.padding).map_err(|e| e.to_string())?;
    let path = PathBuf::from(format!("{}_vertex_colour.png", app.bake.prefix));
    map.write_png(&path).map_err(|e| e.to_string())?;
    let name = app.doc.scene.get(id).map_or_else(String::new, |o| o.name.clone());
    app.pictures.add(modelcraft_render::output::Picture {
        label: crate::tlf!("Vertex colours of {name}", name = name),
        size: [map.width, map.height],
        pixels: map.to_rgba8(),
        samples: 0,
        seconds: 0.0,
    });
    app.bake.files.push(path.clone());
    Ok(path)
}

/// Read the picture at `path` through the selected mesh's UVs into its vertex colours: one
/// history step (`corner_colors`), so it undoes in one go and replays without the file.
pub fn texture_to_vertex_colours(app: &mut ModelApp, path: &std::path::Path) -> bool {
    let result = (|| -> Result<usize, String> {
        let id = target_of(app).ok_or_else(|| tl!("select the mesh first"))?;
        let (w, h, pixels) = read_linear_rgba(path)?;
        app.doc.sync_sculpt();
        let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
        let rgba = modelcraft_engine::ops::paint::colors_from_picture(&mesh, w, h, &pixels).map_err(|e| e.to_string())?;
        let corners = rgba.len();
        let op = modelcraft_engine::scene::StepOp::CornerColors { rgba: modelcraft_engine::ops::paint::encode_rgba(&rgba) };
        app.doc.execute(modelcraft_engine::Command::AddStep { id, op }).map_err(|e| e.to_string())?;
        Ok(corners)
    })();
    app.bake.state = match &result {
        Ok(n) => crate::tlf!("Vertex colours read from the picture: {count} corners", count = n),
        Err(e) => crate::tlf!("Texture to vertex colours failed: {error}", error = e),
    };
    app.status = app.bake.state.clone();
    result.is_ok()
}

/// Largest picture file read into vertex colours.
const MAX_PICTURE_BYTES: u64 = 256 << 20;

/// A picture file as linear RGBA (8- and 16-bit pictures are taken as sRGB colour).
pub(crate) fn read_linear_rgba(path: &std::path::Path) -> Result<(u32, u32, Vec<[f32; 4]>), String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_PICTURE_BYTES {
        return Err(tl!("the picture file is too large"));
    }
    let image = craft_image_codecs::decode(&std::fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let integer = matches!(image.sample_type(), craft_image_codecs::SampleType::U8 | craft_image_codecs::SampleType::U16);
    let rgba = image.convert(craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::F32);
    let values = rgba.to_f32_samples().ok_or_else(|| tl!("the picture has no samples"))?;
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let px: Vec<[f32; 4]> = values.as_chunks::<4>().0.iter().map(|p| if integer { [lin(p[0]), lin(p[1]), lin(p[2]), p[3]] } else { *p }).collect();
    Ok((rgba.width(), rgba.height(), px))
}

enum Message {
    Done(Result<Output, BakeError>),
}

struct Running {
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    rx: Mutex<Receiver<Message>>,
    handle: Option<JoinHandle<()>>,
    name: String,
    target: ObjectId,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct BakeUi {
    pub open: bool,
    pub focus_pending: bool,
    had_focus: bool,
    pub options: Options,
    /// Bake from every other visible surface (else from the other selected objects).
    pub from_all: bool,
    /// Write EXR files instead of PNG.
    pub exr: bool,
    /// Put the colour, occlusion and normal maps on the target's material when the bake ends
    /// (the occlusion and normal maps are then written as EXR, so their values stay as baked).
    pub attach: bool,
    /// Bake Vector Displacement writes object-space offsets instead of tangent-space ones.
    pub vector_object: bool,
    /// Where the files go: this plus `_<map>.png`.
    pub prefix: String,
    job: Option<Running>,
    /// What the window announces.
    pub state: String,
    pub files: Vec<PathBuf>,
}

impl Default for BakeUi {
    fn default() -> Self {
        BakeUi {
            open: false,
            focus_pending: false,
            had_focus: false,
            options: Options { width: 1024, height: 1024, maps: vec![MapKind::Normal, MapKind::Occlusion], ..Options::default() },
            from_all: true,
            exr: false,
            attach: false,
            vector_object: false,
            prefix: String::new(),
            job: None,
            state: String::new(),
            files: Vec::new(),
        }
    }
}

impl BakeUi {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Rows done and rows in all, while a bake runs.
    pub fn progress(&self) -> Option<(u32, u32)> {
        self.job.as_ref().map(|j| (j.progress.rows_done.load(Ordering::Relaxed), j.progress.rows_total.load(Ordering::Relaxed)))
    }
}

fn target_of(app: &ModelApp) -> Option<ObjectId> {
    app.active().filter(|id| {
        app.doc
            .scene
            .get(*id)
            .is_some_and(|o| matches!(o.kind, modelcraft_engine::scene::ObjectKind::Mesh { .. } | modelcraft_engine::scene::ObjectKind::SmoothCage { .. }))
    })
}

fn start(app: &mut ModelApp, ctx: &egui::Context) {
    if app.bake.job.is_some() {
        app.status = tl!("A bake is already running");
        return;
    }
    let Some(target) = target_of(app) else {
        app.bake.state = tl!("Select the mesh to bake onto first.");
        return;
    };
    if app.bake.prefix.trim().is_empty() {
        app.bake.state = tl!("Choose where the maps are written first.");
        app.bake.open = true;
        return;
    }
    let sources: Vec<ObjectId> = if app.bake.from_all { Vec::new() } else { app.selection.iter().copied().filter(|id| *id != target).collect() };
    if !app.bake.from_all && sources.is_empty() {
        app.bake.state = tl!("Select the dense meshes too, or bake from every other surface.");
        return;
    }
    app.doc.sync_sculpt();
    let prepared = match Prepared::from_scene(&app.doc.scene, &mut app.doc.eval, target, &sources) {
        Ok(p) => p,
        Err(e) => {
            app.bake.state = crate::tlf!("Bake failed: {error}", error = e);
            return;
        }
    };
    if prepared.source_count() == 0 {
        app.bake.state = tl!("There is no dense mesh to bake from.");
        return;
    }
    let name = app.doc.scene.get(target).map_or_else(String::new, |o| o.name.clone());
    let options = app.bake.options.sanitized();
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(Progress::default());
    let (tx, rx) = channel();
    let (c, p, o, repaint) = (cancel.clone(), progress.clone(), options.clone(), ctx.clone());
    let spawned = std::thread::Builder::new().name("bake-maps".into()).spawn(move || {
        let _ = tx.send(Message::Done(prepared.bake(&o, &c, &p)));
        repaint.request_repaint();
    });
    match spawned {
        Ok(handle) => {
            app.bake.job = Some(Running { cancel, progress, rx: Mutex::new(rx), handle: Some(handle), name, target });
            app.bake.files.clear();
            app.bake.state = tl!("Baking…");
        }
        Err(e) => app.bake.state = crate::tlf!("Bake failed: {error}", error = e),
    }
}

fn cancel(app: &mut ModelApp) {
    if let Some(j) = &app.bake.job {
        j.cancel.store(true, Ordering::Relaxed);
        app.bake.state = tl!("Cancelling the bake…");
    }
}

/// Take the finished bake: write its files and keep its pictures.
pub fn tick(app: &mut ModelApp, ctx: &egui::Context) {
    let mut done = None;
    if let Some(j) = &app.bake.job {
        let rx = j.rx.lock().unwrap_or_else(|p| p.into_inner());
        match rx.try_recv() {
            Ok(Message::Done(r)) => done = Some(r),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => done = Some(Err(BakeError::Cancelled)),
        }
    }
    let Some(result) = done else {
        if app.bake.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        return;
    };
    let job = app.bake.job.take();
    let (name, exr) = (job.as_ref().map(|j| j.name.clone()).unwrap_or_default(), app.bake.exr);
    let target = job.as_ref().map(|j| j.target);
    let attach = app.bake.attach;
    let mut maps = modelcraft_bake::attach::Attach::default();
    app.bake.state = match result {
        Err(BakeError::Cancelled) => tl!("Bake cancelled"),
        Err(e) => crate::tlf!("Bake failed: {error}", error = e),
        Ok(out) => {
            let mut failed = None;
            for map in &out.maps {
                // A map the material reads as data keeps its values in an EXR.
                let data = attach && matches!(map.kind, MapKind::Normal | MapKind::Occlusion);
                let exr = exr || data;
                let path = PathBuf::from(format!("{}_{}.{}", app.bake.prefix, map.kind.id(), if exr { "exr" } else { "png" }));
                let written = if exr { map.write_exr(&path) } else { map.write_png(&path) };
                let file = Some(path.display().to_string());
                match map.kind {
                    MapKind::Colour => maps.colour = file,
                    MapKind::Occlusion => maps.occlusion = file,
                    MapKind::Normal => maps.normal = file,
                    _ => {}
                }
                match written {
                    Ok(()) => app.bake.files.push(path),
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
                app.pictures.add(modelcraft_render::output::Picture {
                    label: crate::tlf!("Bake of {name}: {map}", name = name, map = tl!(map.kind.title())),
                    size: [map.width, map.height],
                    pixels: map.to_rgba8(),
                    samples: 0,
                    seconds: 0.0,
                });
            }
            match failed {
                Some(e) => crate::tlf!("Bake failed: {error}", error = e),
                None => {
                    let finished = crate::tlf!("Bake finished: {count} maps, {missed} texels found no surface", count = out.maps.len(), missed = out.missed);
                    match target.filter(|_| attach) {
                        Some(id) => match attach_to(app, id, &maps) {
                            Ok(true) => crate::tlf!("{finished}; the maps are on the target's material", finished = finished),
                            Ok(false) => finished,
                            Err(e) => crate::tlf!("{finished}; attaching them failed: {error}", finished = finished, error = e),
                        },
                        None => finished,
                    }
                }
            }
        }
    };
    app.status = app.bake.state.clone();
}

/// Link the baked files into the material of `id` (one undo step). False when there was nothing
/// to attach.
pub fn attach_to(app: &mut ModelApp, id: ObjectId, maps: &modelcraft_bake::attach::Attach) -> Result<bool, String> {
    let Some(material) = app.doc.scene.get(id).map(|o| o.material.clone()) else { return Err(tl!("the target is gone")) };
    let out = modelcraft_bake::attach::attach(&material, maps).map_err(|e| e.to_string())?;
    if out == material {
        return Ok(false);
    }
    app.doc.execute(modelcraft_engine::Command::SetMaterial { id, material: out }).map(|_| true).map_err(|e| e.to_string())
}

/// Esc cancels a running bake, or closes the window when focus is inside it.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if !app.bake.open || !app.bake.had_focus {
        return false;
    }
    if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return false;
    }
    if app.bake.job.is_some() {
        cancel(app);
    } else {
        app.bake.open = false;
        app.bake.had_focus = false;
    }
    true
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.bake.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "bake-maps",
        egui::Window::new(tl!("Bake Maps")).id(egui::Id::unique("bake-maps")).open(&mut open).collapsible(false).default_size([440.0, 420.0]),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "bake-maps", egui::Id::unique("bake-maps"));
        let target = target_of(app);
        let app_busy = app.bake.busy();
        let shown = target.and_then(|t| app.doc.scene.get(t)).map_or_else(|| tl!("none selected"), |o| o.name.clone());
        ui.label(RichText::new(crate::tlf!("Bake onto: {name}", name = shown)).strong());
        let b = &mut app.bake;
        let r = ui.checkbox(&mut b.from_all, tl!("Bake from every other visible surface"));
        if std::mem::take(&mut b.focus_pending) {
            r.request_focus();
        }
        ui.label(
            RichText::new(tl!("The target needs a UV layout. Without the box ticked, the other selected objects are the dense meshes."))
                .color(theme::text_dim())
                .small(),
        );
        ui.separator();
        ui.label(RichText::new(tl!("Maps")).strong());
        for kind in MapKind::ALL {
            let mut on = b.options.maps.contains(&kind);
            if ui.checkbox(&mut on, tl!(kind.title())).changed() {
                if on {
                    b.options.maps.push(kind);
                } else {
                    b.options.maps.retain(|k| *k != kind);
                }
            }
        }
        ui.separator();
        let side = |ui: &mut egui::Ui, v: &mut u32, name: String, range: std::ops::RangeInclusive<u32>| {
            ui.horizontal(|ui| {
                ui.label(name.clone());
                let r = ui.add(egui::DragValue::new(v).range(range));
                set_name(ui, &r, name);
            });
        };
        side(ui, &mut b.options.width, tl!("Width"), 1..=modelcraft_bake::MAX_SIDE);
        side(ui, &mut b.options.height, tl!("Height"), 1..=modelcraft_bake::MAX_SIDE);
        side(ui, &mut b.options.rays, tl!("Occlusion rays"), 1..=modelcraft_bake::MAX_RAYS);
        side(ui, &mut b.options.padding, tl!("Padding (texels)"), 0..=256);
        for (v, name, speed) in [(&mut b.options.cage, tl!("Cage distance"), 0.005f32), (&mut b.options.distance, tl!("Ray distance"), 0.005)] {
            ui.horizontal(|ui| {
                ui.label(name.clone());
                let r = ui.add(egui::DragValue::new(v).speed(speed).range(0.0..=1e6).max_decimals(4));
                set_name(ui, &r, name);
            });
        }
        ui.checkbox(&mut b.options.flip_green, tl!("Flip the normal map's green channel"));
        ui.checkbox(&mut b.exr, tl!("Write EXR files"));
        ui.checkbox(&mut b.attach, tl!("Attach the maps to the target's material")).on_hover_text(tl!(
            "Colour drives the base colour, occlusion darkens it and the normal map shapes the surface; the occlusion and normal maps are written as EXR"
        ));
        ui.horizontal(|ui| {
            ui.label(tl!("Write to"));
            let r = ui.add(egui::TextEdit::singleline(&mut b.prefix).hint_text(tl!("a path such as /folder/rock (then _normal.png …)")).desired_width(240.0));
            set_name(ui, &r, tl!("Write to"));
            if ui.button(tl!("Choose…")).clicked()
                && let Some(path) = rfd::FileDialog::new().set_file_name("bake").save_file()
            {
                b.prefix = path.with_extension("").display().to_string();
            }
        });
        ui.separator();
        let busy = app_busy;
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(tl!("Bake"))).clicked() {
                let ctx = ui.ctx().clone();
                act(app, &ctx, BakeAction::Run);
            }
            if ui.add_enabled(busy, egui::Button::new(tl!("Cancel"))).clicked() {
                cancel(app);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for a in [BakeAction::VertexColoursToTexture, BakeAction::TextureToVertexColours, BakeAction::VectorDisplacement] {
                if ui.add_enabled(!busy, egui::Button::new(a.label())).clicked() {
                    let ctx = ui.ctx().clone();
                    act(app, &ctx, a);
                }
            }
        });
        ui.checkbox(&mut app.bake.vector_object, tl!("Vector displacement in object space"))
            .on_hover_text(tl!("Off: the offsets follow the surface (tangent, bitangent, normal), so they bend with it. On: the object's X, Y and Z."));
        if let Some((done, total)) = app.bake.progress() {
            let bar = ui.add(egui::ProgressBar::new(if total > 0 { done as f32 / total as f32 } else { 0.0 }).text(crate::tlf!(
                "{done} of {total} rows",
                done = done,
                total = total
            )));
            set_name(ui, &bar, crate::tlf!("Bake progress: {done} of {total} rows", done = done, total = total));
        }
        let line = ui.label(RichText::new(&app.bake.state).color(theme::text()));
        ui.ctx().accesskit_node_builder(line.id, |n| n.set_live(egui::accesskit::Live::Polite));
        for f in app.bake.files.iter().take(8) {
            ui.label(RichText::new(f.display().to_string()).color(theme::text_dim()).small());
        }
        let layer = ui.layer_id();
        app.bake.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.bake.open = false;
    }
}
