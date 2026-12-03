//! Projection painting in the Paint workspace: a picture laid over the view and painted onto the
//! selected mesh's texture layer through the camera.
//!
//! Load Projection Image… reads a PNG or JPEG (or any picture `craft-image-codecs` reads), makes
//! it small enough for the engine's limit and adds it to the document (`texture_paint`
//! `add_image`, one undo step). The picture shows over the active view, half see-through; the
//! pane's numeric fields (Image X, Image Y, Image scale, Image turn, Image opacity) place it, or,
//! with Adjust Projection Image on, a drag moves it, Shift+drag turns it and Ctrl+drag scales it.
//!
//! The projection brush decides what the texture brush paints: the picture's colour (Image), or
//! the brush colour where the picture is light (Stencil; Invert Stencil for where it is dark).
//! Project Image lays the whole picture onto every texel that faces the view in one step. Each
//! stroke and projection is one `texture_paint` command carrying the view's matrix, the viewport
//! and the picture's place, so it replays without the live camera.

use std::sync::Arc;

use egui::{Color32, Rect, Stroke, pos2};
use modelcraft_engine::Command;
use modelcraft_engine::TexturePaintCommand as T;
use modelcraft_engine::ops::texpaint::project::{ImageBytes, MAX_SCALE, MIN_SCALE, Overlay, PaintImage, ProjectMode, Projection, fit_image};
use modelcraft_engine::scene::ObjectId;

use crate::app::{ModelApp, Workspace};
use crate::panels::set_name;
use crate::theme;

/// Largest image file read for a projection picture.
pub const MAX_FILE_BYTES: u64 = 256 << 20;
/// Most pixels a file read for a projection picture may have before it is made smaller.
pub const MAX_SOURCE_PIXELS: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Load,
    Project,
    BrushImage,
    BrushStencil,
    InvertStencil,
    Show,
    Adjust,
    Fit,
    Remove,
}

pub const ALL: [Op; 9] = [Op::Load, Op::Project, Op::BrushImage, Op::BrushStencil, Op::InvertStencil, Op::Show, Op::Adjust, Op::Fit, Op::Remove];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Load => tl!("Load Projection Image…"),
            Op::Project => tl!("Project Image"),
            Op::BrushImage => tl!("Paint with Projection Image"),
            Op::BrushStencil => tl!("Paint through Stencil"),
            Op::InvertStencil => tl!("Invert Stencil"),
            Op::Show => tl!("Show or Hide Projection Image"),
            Op::Adjust => tl!("Adjust Projection Image"),
            Op::Fit => tl!("Fit Projection Image to View"),
            Op::Remove => tl!("Remove Projection Image"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Load => "projpaint.load",
            Op::Project => "projpaint.project",
            Op::BrushImage => "projpaint.brush_image",
            Op::BrushStencil => "projpaint.brush_stencil",
            Op::InvertStencil => "projpaint.invert_stencil",
            Op::Show => "projpaint.show",
            Op::Adjust => "projpaint.adjust",
            Op::Fit => "projpaint.fit",
            Op::Remove => "projpaint.remove",
        }
    }
}

/// What the texture brush does with the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Brush {
    /// The picture is only shown; the brush paints its own colour.
    #[default]
    Off,
    /// The brush paints the picture's colour.
    Image,
    /// The brush paints its own colour where the picture is light (dark when inverted).
    Stencil,
}

/// A drag of the picture: where it started and the place then.
#[derive(Clone, Copy, Debug)]
struct DragStart {
    at: egui::Pos2,
    center: [f32; 2],
    scale: f32,
    rotation: f32,
}

pub struct State {
    /// The chosen picture (its id in the document).
    pub image: Option<u64>,
    pub brush: Brush,
    pub invert: bool,
    /// Skip points hidden behind the object's own surface.
    pub occlude: bool,
    /// Draw the picture over the view.
    pub show: bool,
    /// A drag in the view places the picture instead of painting.
    pub adjust: bool,
    /// The picture's centre from the view's top-left corner, in points.
    pub center: [f32; 2],
    /// Points per picture pixel.
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// How see-through the picture is drawn (0 to 1); painting is not affected.
    pub opacity: f32,
    /// How strongly Project Image covers (0 to 1).
    pub strength: f32,
    /// Fit the picture to the view the next time it is drawn.
    pub fit_pending: bool,
    /// The view the picture was last drawn over, and its rectangle.
    pub view: Option<(usize, Rect)>,
    texture: Option<(u64, egui::TextureHandle)>,
    drag: Option<DragStart>,
}

impl Default for State {
    fn default() -> Self {
        State {
            image: None,
            brush: Brush::Off,
            invert: false,
            occlude: true,
            show: true,
            adjust: false,
            center: [0.0, 0.0],
            scale: 1.0,
            rotation: 0.0,
            opacity: 0.5,
            strength: 1.0,
            fit_pending: false,
            view: None,
            texture: None,
            drag: None,
        }
    }
}

/// The picture in use: the chosen one, or the last one added.
pub fn image(app: &ModelApp) -> Option<PaintImage> {
    let images = &app.doc.scene.paint_images;
    let chosen = app.projpaint.image.and_then(|id| images.iter().find(|i| i.id == id));
    chosen.or_else(|| images.last()).filter(|i| i.has_pixels()).cloned()
}

/// The picture's place, with every number in range.
pub fn overlay_of(st: &State) -> Overlay {
    Overlay { center: st.center, scale: st.scale, rotation: st.rotation }.sanitized()
}

fn mode_of(st: &State) -> ProjectMode {
    match (st.brush, st.invert) {
        (Brush::Stencil, false) => ProjectMode::Stencil,
        (Brush::Stencil, true) => ProjectMode::InvertedStencil,
        _ => ProjectMode::Image,
    }
}

/// The projection of the picture onto object `id` as view `view` (in `rect`) sees it now.
pub fn projection(app: &ModelApp, id: ObjectId, view: usize, rect: Rect) -> Option<(Projection, PaintImage)> {
    let img = image(app)?;
    let cam = app.views.get(view)?.camera;
    if !(rect.width() >= 1.0 && rect.height() >= 1.0) {
        return None;
    }
    let clip = cam.view_proj(rect.aspect_ratio()) * app.doc.scene.world_matrix(id);
    let p = Projection {
        image: img.id,
        clip: clip.to_cols_array(),
        viewport: [rect.width(), rect.height()],
        overlay: overlay_of(&app.projpaint),
        mode: mode_of(&app.projpaint),
        occlude: app.projpaint.occlude,
    };
    Some((p, img))
}

/// The projection a texture brush stroke starting now paints from, when a projection brush is on.
pub fn stroke_projection(app: &ModelApp, id: ObjectId, view: usize, rect: Rect) -> Option<(Projection, PaintImage)> {
    if app.projpaint.brush == Brush::Off {
        return None;
    }
    projection(app, id, view, rect)
}

/// Read a picture file as RGBA pixels small enough for a projection picture.
pub fn read_image(path: &std::path::Path) -> Result<(u32, u32, Vec<u8>), String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(crate::tlf!("the file is larger than {mb} MB", mb = MAX_FILE_BYTES >> 20));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let image = craft_image_codecs::decode(&bytes).map_err(|e| e.to_string())?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_SOURCE_PIXELS {
        return Err(crate::tlf!("the image is {w} by {h} pixels; at most {n} million can be read", w = w, h = h, n = MAX_SOURCE_PIXELS >> 20));
    }
    let rgba = image.convert(craft_image_codecs::ChannelLayout::Rgba, craft_image_codecs::SampleType::U8);
    fit_image(w, h, rgba.data()).ok_or_else(|| tl!("the image has no pixels to read"))
}

/// Load the picture at `path` into the document and choose it; its id.
pub fn load_file(app: &mut ModelApp, path: &std::path::Path) -> Option<u64> {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (w, h, rgba) = match read_image(path) {
        Ok(v) => v,
        Err(e) => {
            app.status = crate::tlf!("Load projection image failed: {error}", error = e);
            return None;
        }
    };
    let rgba = Arc::new(rgba);
    let img = match PaintImage::new(&name, w, h, rgba.clone()) {
        Ok(i) => i,
        Err(e) => {
            app.status = crate::tlf!("Load projection image failed: {error}", error = e.to_string());
            return None;
        }
    };
    if !app.run(Command::TexturePaint(T::AddImage { name: img.name.clone(), width: w, height: h, rgba: ImageBytes(rgba) })) {
        return None;
    }
    let st = &mut app.projpaint;
    st.image = Some(img.id);
    st.show = true;
    st.rotation = 0.0;
    match st.view {
        Some((_, rect)) => fit(st, &img, rect),
        None => st.fit_pending = true,
    }
    app.status = crate::tlf!("Projection image {name} loaded ({w} × {h} pixels)", name = img.name, w = w, h = h);
    Some(img.id)
}

/// Ask for a picture file, then [`load_file`].
pub fn load_dialog(app: &mut ModelApp) {
    let exts = ["png", "jpg", "jpeg", "tif", "tiff", "exr", "bmp", "tga", "webp", "psd"];
    if let Some(p) = rfd::FileDialog::new().add_filter(crate::tl!("Images"), &exts).pick_file() {
        load_file(app, &p);
    }
}

/// Centre the picture in `rect`, as large as fits in four fifths of it, unturned.
fn fit(st: &mut State, img: &PaintImage, rect: Rect) {
    let s = (rect.width() * 0.8 / img.width as f32).min(rect.height() * 0.8 / img.height as f32);
    st.scale = if s.is_finite() { s.clamp(MIN_SCALE, MAX_SCALE) } else { 1.0 };
    st.center = [rect.width() * 0.5, rect.height() * 0.5];
    st.rotation = 0.0;
    st.fit_pending = false;
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    match op {
        Op::Load => load_dialog(app),
        Op::Project => project_now(app),
        Op::BrushImage => set_brush(app, Brush::Image),
        Op::BrushStencil => set_brush(app, Brush::Stencil),
        Op::InvertStencil => {
            app.projpaint.invert = !app.projpaint.invert;
            app.status =
                if app.projpaint.invert { tl!("The stencil paints where the image is dark") } else { tl!("The stencil paints where the image is light") };
        }
        Op::Show => {
            app.projpaint.show = !app.projpaint.show;
            app.status = if app.projpaint.show { tl!("Projection image shown") } else { tl!("Projection image hidden") };
        }
        Op::Adjust => {
            app.projpaint.adjust = !app.projpaint.adjust;
            app.projpaint.drag = None;
            app.status = if app.projpaint.adjust {
                tl!("Drag to move the projection image; Shift+drag turns it, Ctrl+drag scales it")
            } else {
                tl!("Dragging paints again")
            };
        }
        Op::Fit => {
            let Some(img) = image(app) else {
                app.status = tl!("Load a projection image first");
                return;
            };
            match app.projpaint.view {
                Some((_, rect)) => fit(&mut app.projpaint, &img, rect),
                None => app.projpaint.fit_pending = true,
            }
        }
        Op::Remove => {
            let Some(img) = image(app) else {
                app.status = tl!("There is no projection image");
                return;
            };
            app.projpaint.brush = Brush::Off;
            if app.run(Command::TexturePaint(T::RemoveImage { image: img.id })) {
                app.projpaint.image = None;
                app.projpaint.texture = None;
                app.status = crate::tlf!("Projection image {name} removed", name = img.name);
            }
        }
    }
}

/// Switch the projection brush to `brush` (or off when it is on already); a projection brush
/// turns the texture brush on.
fn set_brush(app: &mut ModelApp, brush: Brush) {
    if image(app).is_none() {
        app.status = tl!("Load a projection image first");
        return;
    }
    if app.projpaint.brush == brush {
        app.projpaint.brush = Brush::Off;
        app.status = tl!("The brush paints its own colour");
        return;
    }
    if !app.texpaint.on {
        crate::texture_paint_ui::run(app, crate::texture_paint_ui::Op::Toggle);
        if !app.texpaint.on {
            return;
        }
    }
    app.paint.brush = true;
    app.projpaint.adjust = false;
    app.projpaint.brush = brush;
    app.status = match brush {
        Brush::Image => tl!("The brush paints the projection image"),
        Brush::Stencil if app.projpaint.invert => tl!("The brush paints where the stencil is dark"),
        Brush::Stencil => tl!("The brush paints where the stencil is light"),
        Brush::Off => tl!("The brush paints its own colour"),
    };
}

/// Project Image: the whole picture onto the selected mesh's current layer, in one step.
fn project_now(app: &mut ModelApp) {
    let Some(id) = crate::texture_paint_ui::target(app) else {
        app.status = tl!("Select a mesh to paint");
        return;
    };
    if image(app).is_none() {
        app.status = tl!("Load a projection image first");
        return;
    }
    let Some((view, rect)) = app.projpaint.view else {
        app.status = tl!("Open the Paint workspace's view first: the image is placed over it");
        return;
    };
    if app.doc.scene.paint(id).is_none() && !app.run(Command::TexturePaint(T::Setup { id, size: Some(app.texpaint.size) })) {
        return;
    }
    let channel = app.texpaint.channel;
    let layer = match crate::texture_paint_ui::current_layer(app, id) {
        Some(l) => l,
        None => {
            crate::texture_paint_ui::run(app, crate::texture_paint_ui::Op::AddLayer);
            match crate::texture_paint_ui::current_layer(app, id) {
                Some(l) => l,
                None => return,
            }
        }
    };
    let Some((projection, img)) = projection(app, id, view, rect) else { return };
    let strength = if app.projpaint.strength.is_finite() { app.projpaint.strength.clamp(0.0, 1.0) } else { 1.0 };
    let value = crate::texture_paint_ui::brush_value(app);
    if app.run(Command::TexturePaint(T::Project { id, channel, layer, projection, strength, value })) {
        app.status = crate::tlf!("Projected {name} onto {channel}", name = img.name, channel = crate::texture_paint_ui::channel_name(channel));
    }
}

/// The picture's texture, made once per picture.
fn texture(app: &mut ModelApp, ctx: &egui::Context, img: &PaintImage) -> egui::TextureHandle {
    if let Some((id, t)) = &app.projpaint.texture
        && *id == img.id
    {
        return t.clone();
    }
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba.0);
    let t = ctx.load_texture(format!("projection-image-{}", img.id), ci, egui::TextureOptions::LINEAR);
    app.projpaint.texture = Some((img.id, t.clone()));
    t
}

/// Draw the picture over view `i` (the active view in the Paint workspace).
pub fn overlay(app: &mut ModelApp, ui: &egui::Ui, i: usize, rect: Rect) {
    if app.workspace != Workspace::Paint || i != app.active_view {
        return;
    }
    let Some(img) = image(app) else { return };
    app.projpaint.view = Some((i, rect));
    if app.projpaint.fit_pending {
        fit(&mut app.projpaint, &img, rect);
    }
    if !app.projpaint.show {
        return;
    }
    let tex = texture(app, ui.ctx(), &img);
    let o = overlay_of(&app.projpaint);
    let corners = o.corners(img.width, img.height).map(|c| rect.min + egui::vec2(c[0], c[1]));
    if !corners.iter().all(|c| c.x.is_finite() && c.y.is_finite()) {
        return;
    }
    let opacity = if app.projpaint.opacity.is_finite() { app.projpaint.opacity.clamp(0.0, 1.0) } else { 0.5 };
    let tint = Color32::from_white_alpha((opacity * 255.0).round() as u8);
    let mut mesh = egui::Mesh::with_texture(tex.id());
    for (c, uv) in corners.iter().zip([pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
        mesh.vertices.push(egui::epaint::Vertex { pos: *c, uv, color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    let painter = ui.painter_at(rect);
    painter.add(egui::Shape::mesh(mesh));
    let mut outline = corners.to_vec();
    outline.extend(corners.first().copied());
    let color = if app.projpaint.adjust { theme::accent() } else { theme::text_dim() };
    painter.add(egui::Shape::line(outline, Stroke::new(1.0, color)));
}

/// With Adjust Projection Image on, a drag in the view places the picture: it moves it, Shift
/// turns it and Ctrl (Cmd) scales it. Returns whether the pointer was taken.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, _view: usize, _rect: Rect) -> bool {
    if !app.projpaint.adjust || image(app).is_none() {
        return false;
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let (center, scale, rotation) = (app.projpaint.center, app.projpaint.scale, app.projpaint.rotation);
        app.projpaint.drag = Some(DragStart { at, center, scale, rotation });
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let (Some(d), Some(at)) = (app.projpaint.drag, resp.interact_pointer_pos())
    {
        let delta = at - d.at;
        let mods = ui.input(|i| i.modifiers);
        let st = &mut app.projpaint;
        if mods.shift {
            st.rotation = (d.rotation + delta.x * 0.5).rem_euclid(360.0);
        } else if mods.command {
            st.scale = (d.scale * (delta.x / 200.0).exp()).clamp(MIN_SCALE, MAX_SCALE);
        } else {
            st.center = [d.center[0] + delta.x, d.center[1] + delta.y];
        }
    }
    if resp.drag_stopped() {
        app.projpaint.drag = None;
    }
    true
}

/// The projection part of the Paint pane.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new(tl!("Projection image")).strong());
    if ui.button(Op::Load.label()).clicked() {
        run(app, Op::Load);
    }
    let Some(img) = image(app) else {
        ui.label(
            egui::RichText::new(tl!("Load a picture to lay over the view, then project it onto the texture or paint with it as a stencil."))
                .color(theme::text_dim())
                .small(),
        );
        return;
    };
    ui.label(egui::RichText::new(crate::tlf!("{name}, {w} × {h} pixels", name = img.name, w = img.width, h = img.height)).color(theme::text_dim()).small());
    // What the brush does with the picture: a radio group, so the arrow keys move between them.
    ui.horizontal_wrapped(|ui| {
        for (b, name) in [(Brush::Off, tl!("Off")), (Brush::Image, tl!("Image")), (Brush::Stencil, tl!("Stencil"))] {
            let r = ui.radio(app.projpaint.brush == b, name.clone());
            set_name(ui, &r, crate::tlf!("Projection brush: {mode}", mode = name));
            if r.clicked() && app.projpaint.brush != b {
                match b {
                    Brush::Off => app.projpaint.brush = Brush::Off,
                    other => set_brush(app, other),
                }
            }
        }
    });
    let st = &mut app.projpaint;
    for (v, name) in [
        (&mut st.invert, tl!("Invert stencil")),
        (&mut st.show, tl!("Show projection image")),
        (&mut st.occlude, tl!("Skip hidden surfaces")),
        (&mut st.adjust, tl!("Adjust projection image by dragging")),
    ] {
        let r = ui.checkbox(v, name.clone());
        set_name(ui, &r, name);
    }
    // The picture's place: a number for each, so nothing needs a drag.
    ui.horizontal(|ui| {
        let _ = crate::panels::drag(ui, &mut st.center[0], 1.0, -10_000.0..=10_000.0, tl!("Image X"));
        let _ = crate::panels::drag(ui, &mut st.center[1], 1.0, -10_000.0..=10_000.0, tl!("Image Y"));
    });
    ui.horizontal(|ui| {
        let _ = crate::panels::drag(ui, &mut st.scale, 0.01, MIN_SCALE..=100.0, tl!("Image scale"));
        let _ = crate::panels::drag(ui, &mut st.rotation, 1.0, -360.0..=360.0, tl!("Image turn"));
    });
    ui.horizontal(|ui| {
        let _ = crate::panels::drag(ui, &mut st.opacity, 0.01, 0.0..=1.0, tl!("Image opacity"));
        let _ = crate::panels::drag(ui, &mut st.strength, 0.01, 0.0..=1.0, tl!("Projection strength"));
    });
    let o = overlay_of(st);
    (st.center, st.scale, st.rotation) = (o.center, o.scale, o.rotation.clamp(-360.0, 360.0));
    st.opacity = if st.opacity.is_finite() { st.opacity.clamp(0.0, 1.0) } else { 0.5 };
    st.strength = if st.strength.is_finite() { st.strength.clamp(0.0, 1.0) } else { 1.0 };
    ui.horizontal_wrapped(|ui| {
        for op in [Op::Fit, Op::Project, Op::Remove] {
            if ui.button(op.label()).clicked() {
                run(app, op);
            }
        }
    });
    ui.label(
        egui::RichText::new(tl!(
            "Project Image paints every texel of the current layer that faces the view and lies under the picture; the projection brush paints it stroke by stroke."
        ))
        .color(theme::text_dim())
        .small(),
    );
}
