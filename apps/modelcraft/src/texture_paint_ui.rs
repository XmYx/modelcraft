//! Texture painting in the Paint workspace: the brush paints layers of an object's material
//! channels (base colour, roughness, metallic, height, emission) through its UVs instead of its
//! vertex colours.
//!
//! The Layers part of the Paint pane picks the channel and lists that channel's layers, top
//! first; buttons add, delete, move, show or hide, fill and clear the selected layer. The brush
//! shares the vertex brush's radius, strength, falloff, pressure, erase setting and colour; scalar
//! channels paint the value set here. A stroke is previewed dab by dab and becomes one
//! `texture_paint` stroke command when the pointer is released, which paints exactly what the
//! preview showed and undoes in one step. With a projection brush on
//! ([`crate::projection_paint_ui`]), the stroke takes its colour (or a stencil mask) from the
//! picture over the view and becomes a `project_stroke` command instead.

use std::sync::Arc;

use egui::{Color32, Rect, Stroke};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::TexturePaintCommand as T;
use modelcraft_engine::ops::texpaint::brush::{Mask, Surface, apply as apply_mask, dabs};
use modelcraft_engine::ops::texpaint::project::{Projection, Projector};
use modelcraft_engine::ops::texpaint::{Blend, Channel, DEFAULT_SIDE, MAX_SIDE, MIN_SIDE, TexturePaint};
use modelcraft_engine::scene::{ObjectId, ObjectKind, pick};

use crate::app::{ModelApp, Workspace};
use crate::panels::set_name;
use crate::theme;
use crate::viewport::world_ray;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Switch the brush between vertex colours and texture layers.
    Toggle,
    SetUp,
    Remove,
    AddLayer,
    DeleteLayer,
    LayerUp,
    LayerDown,
    ToggleLayer,
    FillLayer,
    ClearLayer,
    NextChannel,
}

pub const ALL: [Op; 11] = [
    Op::Toggle,
    Op::SetUp,
    Op::Remove,
    Op::AddLayer,
    Op::DeleteLayer,
    Op::LayerUp,
    Op::LayerDown,
    Op::ToggleLayer,
    Op::FillLayer,
    Op::ClearLayer,
    Op::NextChannel,
];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Toggle => tl!("Paint Texture Layers"),
            Op::SetUp => tl!("Set Up Texture Paint"),
            Op::Remove => tl!("Remove Texture Paint"),
            Op::AddLayer => tl!("Add Paint Layer"),
            Op::DeleteLayer => tl!("Delete Paint Layer"),
            Op::LayerUp => tl!("Move Paint Layer Up"),
            Op::LayerDown => tl!("Move Paint Layer Down"),
            Op::ToggleLayer => tl!("Show or Hide Paint Layer"),
            Op::FillLayer => tl!("Fill Paint Layer"),
            Op::ClearLayer => tl!("Clear Paint Layer"),
            Op::NextChannel => tl!("Next Paint Channel"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Toggle => "texpaint.toggle",
            Op::SetUp => "texpaint.set_up",
            Op::Remove => "texpaint.remove",
            Op::AddLayer => "texpaint.add_layer",
            Op::DeleteLayer => "texpaint.delete_layer",
            Op::LayerUp => "texpaint.layer_up",
            Op::LayerDown => "texpaint.layer_down",
            Op::ToggleLayer => "texpaint.toggle_layer",
            Op::FillLayer => "texpaint.fill_layer",
            Op::ClearLayer => "texpaint.clear_layer",
            Op::NextChannel => "texpaint.next_channel",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            Op::Toggle => Some("Paint: T"),
            Op::AddLayer => Some("Paint: Shift+N"),
            _ => None,
        }
    }
}

/// The translated name of a channel.
pub fn channel_name(c: Channel) -> String {
    match c {
        Channel::BaseColor => tl!("Base Colour"),
        Channel::Roughness => tl!("Roughness"),
        Channel::Metallic => tl!("Metallic"),
        Channel::Height => tl!("Height"),
        Channel::Emission => tl!("Emission"),
    }
}

fn blend_name(b: Blend) -> String {
    match b {
        Blend::Normal => tl!("Normal"),
        Blend::Multiply => tl!("Multiply"),
        Blend::Add => tl!("Add"),
        Blend::Overlay => tl!("Overlay"),
    }
}

/// A stroke in progress.
pub struct Active {
    object: ObjectId,
    channel: Channel,
    layer: u64,
    /// The paint before the stroke: the preview is laid over it, and it comes back at the end.
    before: Arc<TexturePaint>,
    surface: Surface,
    mask: Mask,
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    pressure: Vec<f32>,
    /// The picture the stroke paints from (projection brush), fixed when the stroke starts.
    projection: Option<(Projection, Projector)>,
}

pub struct State {
    /// The brush paints texture layers (else vertex colours).
    pub on: bool,
    pub channel: Channel,
    /// The selected layer of each channel.
    pub layers: std::collections::BTreeMap<Channel, u64>,
    /// The texture side a new setup uses.
    pub size: u32,
    /// The value scalar channels paint, 0 to 1.
    pub value: std::collections::BTreeMap<Channel, f32>,
    pub stroke: Option<Active>,
}

impl Default for State {
    fn default() -> Self {
        State { on: false, channel: Channel::BaseColor, layers: Default::default(), size: DEFAULT_SIDE, value: Default::default(), stroke: None }
    }
}

impl State {
    /// The value a scalar channel paints.
    pub fn scalar(&self, c: Channel) -> f32 {
        self.value.get(&c).copied().unwrap_or(match c {
            Channel::Roughness => 0.8,
            Channel::Metallic => 1.0,
            Channel::Height => 1.0,
            _ => 1.0,
        })
    }
}

/// Texture sides offered for a new setup.
pub const SIZES: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];

pub(crate) fn target(app: &ModelApp) -> Option<ObjectId> {
    let id = app.edit_target()?;
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })).then_some(id)
}

/// The selected layer of the current channel, or its top layer.
pub fn current_layer(app: &ModelApp, id: ObjectId) -> Option<u64> {
    let paint = app.doc.scene.paint(id)?;
    let layers = paint.layers(app.texpaint.channel);
    let want = app.texpaint.layers.get(&app.texpaint.channel).copied();
    layers.iter().find(|l| Some(l.id) == want).or_else(|| layers.last()).map(|l| l.id)
}

/// The value the brush paints into the current channel (linear).
pub(crate) fn brush_value(app: &ModelApp) -> [f32; 3] {
    let c = app.texpaint.channel;
    if c.is_colour() {
        let l = app.paint.linear();
        [l[0], l[1], l[2]]
    } else {
        [app.texpaint.scalar(c); 3]
    }
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    if op == Op::NextChannel {
        let i = Channel::ALL.iter().position(|c| *c == app.texpaint.channel).unwrap_or(0);
        app.texpaint.channel = Channel::ALL.get((i + 1) % Channel::ALL.len()).copied().unwrap_or(Channel::BaseColor);
        app.status = crate::tlf!("Painting {channel}", channel = channel_name(app.texpaint.channel));
        return;
    }
    let Some(id) = target(app) else {
        app.status = tl!("Select a mesh to paint");
        return;
    };
    let channel = app.texpaint.channel;
    match op {
        Op::Toggle => {
            if app.doc.scene.paint(id).is_none() {
                run(app, Op::SetUp);
                if app.doc.scene.paint(id).is_none() {
                    return;
                }
            }
            app.texpaint.on = !app.texpaint.on;
            if app.texpaint.on {
                app.paint.brush = true;
                app.matpaint.tool = crate::matpaint_ui::Tool::Off;
            }
            app.status = if app.texpaint.on {
                crate::tlf!("The brush paints texture layers: {channel}", channel = channel_name(channel))
            } else {
                tl!("The brush paints vertex colours")
            };
        }
        Op::SetUp => {
            if app.run(Command::TexturePaint(T::Setup { id, size: Some(app.texpaint.size) })) {
                app.status = crate::tlf!("Texture paint set up at {size} × {size}", size = app.texpaint.size);
            }
        }
        Op::Remove => {
            app.texpaint.on = false;
            app.run(Command::TexturePaint(T::Remove { id }));
        }
        Op::AddLayer => {
            if app.doc.scene.paint(id).is_none() && !app.run(Command::TexturePaint(T::Setup { id, size: Some(app.texpaint.size) })) {
                return;
            }
            if app.run(Command::TexturePaint(T::AddLayer { id, channel, name: None })) {
                if let Some(l) = app.doc.scene.paint(id).and_then(|p| p.layers(channel).last()) {
                    app.texpaint.layers.insert(channel, l.id);
                }
                app.status = crate::tlf!("Added a layer to {channel}", channel = channel_name(channel));
            }
        }
        _ => {
            let Some(layer) = current_layer(app, id) else {
                app.status = crate::tlf!("{channel} has no layer: add one first", channel = channel_name(channel));
                return;
            };
            let paint = app.doc.scene.paint(id).cloned();
            let at = paint.as_ref().and_then(|p| p.layers(channel).iter().position(|l| l.id == layer)).unwrap_or(0);
            let cmd = match op {
                Op::DeleteLayer => T::DeleteLayer { id, channel, layer },
                Op::LayerUp => T::MoveLayer { id, channel, layer, to: at + 1 },
                Op::LayerDown => T::MoveLayer { id, channel, layer, to: at.saturating_sub(1) },
                Op::ToggleLayer => {
                    let visible = paint.as_ref().and_then(|p| p.layer(channel, layer)).is_some_and(|l| l.visible);
                    T::SetLayer { id, channel, layer, name: None, opacity: None, blend: None, visible: Some(!visible) }
                }
                Op::FillLayer => T::Fill { id, channel, layer, value: brush_value(app) },
                _ => T::Clear { id, channel, layer },
            };
            app.run(Command::TexturePaint(cmd));
        }
    }
}

/// Take the pointer while the brush paints texture layers.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if app.workspace != Workspace::Paint || !app.texpaint.on || !app.paint.brush {
        return false;
    }
    let Some(id) = target(app) else { return false };
    if resp.clicked_by(egui::PointerButton::Secondary) {
        end_stroke(app, false);
        app.paint.brush = false;
        app.status = tl!("Paint brush off");
        return true;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    let down =
        resp.dragged_by(egui::PointerButton::Primary) || resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked_by(egui::PointerButton::Primary);
    if down && let Some(at) = resp.interact_pointer_pos() {
        let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
        let w = app.doc.scene.world_matrix(id);
        let ray = world_ray(&cam, rect, at).transformed(w.inverse());
        if let Some(hit) = pick::pick_face(&mesh, &ray) {
            if app.texpaint.stroke.is_none() && !begin_stroke(app, id, &mesh, view, rect) {
                return true;
            }
            let normal = mesh.face_normal(hit.face);
            let pressure = crate::viewport::pressure(ui);
            add_dab(app, hit.point, normal, pressure);
        }
    }
    if resp.drag_stopped() || resp.clicked_by(egui::PointerButton::Primary) {
        end_stroke(app, true);
    }
    if let Some(at) = resp.hover_pos() {
        // The brush ring: the size of the stamp on screen, as the vertex brush draws it.
        let ring = crate::paint_ui::ring_radius(app, &cam, rect, id, at);
        let [r, g, b] = if app.texpaint.channel.is_colour() {
            [app.paint.rgba[0], app.paint.rgba[1], app.paint.rgba[2]]
        } else {
            [(app.texpaint.scalar(app.texpaint.channel) * 255.0) as u8; 3]
        };
        ui.painter_at(rect).circle_stroke(at, ring, Stroke::new(1.5, Color32::from_rgb(r, g, b)));
        ui.painter_at(rect).circle_stroke(at, ring + 1.5, Stroke::new(1.0, theme::text_dim()));
    }
    true
}

fn begin_stroke(app: &mut ModelApp, id: ObjectId, mesh: &modelcraft_engine::mesh::PolyMesh, view: usize, rect: Rect) -> bool {
    let channel = app.texpaint.channel;
    let Some(paint) = app.doc.scene.paint(id).cloned() else {
        app.status = tl!("Set up texture paint first");
        return false;
    };
    let layer = match current_layer(app, id) {
        Some(l) => l,
        None => {
            run(app, Op::AddLayer);
            match current_layer(app, id) {
                Some(l) => l,
                None => return false,
            }
        }
    };
    // The layer may have just been added.
    let paint = app.doc.scene.paint(id).cloned().unwrap_or(paint);
    let surface = match Surface::new(mesh, paint.size, app.paint.radius) {
        Ok(s) => s,
        Err(e) => {
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            app.status = modelcraft_engine::texture_paint::surface_message(&name, &e);
            return false;
        }
    };
    // A projection brush paints from the picture over the view (not when erasing).
    let projection = match crate::projection_paint_ui::stroke_projection(app, id, view, rect) {
        Some((p, image)) if !app.paint.erase => match Projector::new(&image, &p, &surface, channel, brush_value(app)) {
            Ok(mut projector) => {
                projector.keep_tiles();
                Some((p, projector))
            }
            Err(e) => {
                app.status = e.to_string();
                return false;
            }
        },
        _ => None,
    };
    app.texpaint.stroke = Some(Active {
        object: id,
        channel,
        layer,
        mask: Mask::new(paint.size),
        before: paint,
        surface,
        points: Vec::new(),
        normals: Vec::new(),
        pressure: Vec::new(),
        projection,
    });
    true
}

/// One more dab: stamped into the stroke's mask, and the layer shown with it.
fn add_dab(app: &mut ModelApp, point: Vec3, normal: Vec3, pressure: f32) {
    let spacing = (app.paint.radius * 0.25).max(1e-6);
    let use_pressure = app.paint.pressure;
    let (radius, strength, falloff, erase) = (app.paint.radius, app.paint.strength, app.paint.falloff, app.paint.erase);
    let value = brush_value(app);
    let Some(s) = app.texpaint.stroke.as_mut() else { return };
    if s.points.last().is_some_and(|l| l.distance(point) < spacing) || s.points.len() >= modelcraft_engine::ops::texpaint::brush::MAX_DABS {
        return;
    }
    s.points.push(point);
    s.normals.push(normal);
    s.pressure.push(if use_pressure { pressure } else { 1.0 });
    let i = s.points.len() - 1;
    let d = dabs(&s.points[i..], &s.normals[i..], &s.pressure[i..], radius, strength.clamp(0.0, 1.0));
    if let Err(e) = s.mask.add(&s.surface, &d, &|x| falloff.weight(x)) {
        app.status = e.to_string();
        return;
    }
    let Some(layer) = s.before.layer(s.channel, s.layer) else { return };
    let texels = match s.projection.as_mut() {
        Some((_, projector)) => projector.paint(&s.surface, &layer.texels, 1.0, Some(&s.mask)),
        None => apply_mask(&layer.texels, &s.mask, s.channel, value, erase),
    };
    let texels = match texels {
        Ok(t) => t,
        Err(e) => {
            app.status = e.to_string();
            return;
        }
    };
    let mut p = (*s.before).clone();
    if let Some(l) = p.layer_mut(s.channel, s.layer) {
        l.texels = texels;
    }
    let object = s.object;
    app.doc.scene.set_paint(object, Some(Arc::new(p)));
}

/// End the stroke: the preview is taken back and the stroke runs as one command.
pub fn end_stroke(app: &mut ModelApp, keep: bool) {
    let Some(s) = app.texpaint.stroke.take() else { return };
    app.doc.scene.set_paint(s.object, Some(s.before));
    if !keep || s.points.is_empty() {
        return;
    }
    // A mouse (pressure 1 everywhere): nothing to keep.
    let pressure = if s.pressure.iter().any(|p| *p < 1.0) { s.pressure } else { Vec::new() };
    if let Some((projection, _)) = s.projection {
        let cmd = T::ProjectStroke {
            id: s.object,
            channel: s.channel,
            layer: s.layer,
            projection,
            points: s.points,
            normals: s.normals,
            pressure,
            radius: app.paint.radius,
            strength: app.paint.strength.clamp(0.0, 1.0),
            falloff: app.paint.falloff,
            value: brush_value(app),
        };
        app.run(Command::TexturePaint(cmd));
        return;
    }
    let cmd = T::Stroke {
        id: s.object,
        channel: s.channel,
        layer: s.layer,
        points: s.points,
        normals: s.normals,
        pressure,
        radius: app.paint.radius,
        strength: app.paint.strength.clamp(0.0, 1.0),
        falloff: app.paint.falloff,
        value: brush_value(app),
        erase: app.paint.erase,
    };
    app.run(Command::TexturePaint(cmd));
}

/// Escape takes back a stroke being drawn.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if app.texpaint.stroke.is_none() || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    end_stroke(app, false);
    true
}

/// The Paint menu: vertex colour and texture paint commands.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    for o in crate::paint_ui::ALL {
        crate::panels::action_button(app, ui, crate::actions::Action::Paint(o));
    }
    ui.separator();
    for o in ALL {
        crate::panels::action_button(app, ui, crate::actions::Action::TexPaint(o));
    }
    ui.separator();
    for o in crate::projection_paint_ui::ALL {
        crate::panels::action_button(app, ui, crate::actions::Action::ProjPaint(o));
    }
}

/// The texture part of the Paint pane: what the brush paints, the channel, the layers.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new(tl!("Texture layers")).strong());
    let Some(id) = target(app) else {
        ui.label(egui::RichText::new(tl!("Select a mesh to paint its textures")).color(theme::text_dim()).small());
        return;
    };
    let mut on = app.texpaint.on;
    let r = ui.checkbox(&mut on, tl!("Paint texture layers"));
    set_name(ui, &r, tl!("Paint texture layers"));
    if on != app.texpaint.on {
        run(app, Op::Toggle);
    }
    let Some(paint) = app.doc.scene.paint(id).cloned() else {
        ui.horizontal(|ui| {
            ui.label(tl!("Texture size"));
            let mut size = app.texpaint.size;
            let r = egui::ComboBox::from_id_salt("texpaint-size").selected_text(format!("{size} × {size}")).show_ui(ui, |ui| {
                for s in SIZES {
                    ui.selectable_value(&mut size, s, format!("{s} × {s}"));
                }
            });
            set_name(ui, &r.response, tl!("Texture size"));
            app.texpaint.size = size.clamp(MIN_SIDE, MAX_SIDE);
        });
        if ui.button(Op::SetUp.label()).clicked() {
            run(app, Op::SetUp);
        }
        ui.label(
            egui::RichText::new(tl!("Texture paint keeps layers of base colour, roughness, metallic, height and emission on the object's UVs."))
                .color(theme::text_dim())
                .small(),
        );
        return;
    };
    ui.label(egui::RichText::new(crate::tlf!("{size} × {size} texels", size = paint.size)).color(theme::text_dim()).small());
    // The channel: a radio group, so the arrow keys move between them.
    ui.horizontal_wrapped(|ui| {
        for c in Channel::ALL {
            let name = channel_name(c);
            let painted = paint.shows(c);
            let text = if painted { crate::tlf!("{channel} (painted)", channel = name) } else { name.clone() };
            let r = ui.radio_value(&mut app.texpaint.channel, c, text);
            set_name(ui, &r, crate::tlf!("Paint channel: {channel}", channel = name));
        }
    });
    let channel = app.texpaint.channel;
    if !channel.is_colour() {
        let mut v = app.texpaint.scalar(channel);
        let name = crate::tlf!("{channel} value", channel = channel_name(channel));
        let r = ui.add(egui::Slider::new(&mut v, 0.0..=1.0).text(name.clone()));
        set_name(ui, &r, name);
        app.texpaint.value.insert(channel, if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 });
    } else {
        ui.label(egui::RichText::new(tl!("Paints the colour above.")).color(theme::text_dim()).small());
    }
    if channel == Channel::Height {
        let mut bump = paint.bump;
        let r = ui.add(egui::Slider::new(&mut bump, 0.0..=10.0).text(tl!("Bump strength")));
        set_name(ui, &r, tl!("Bump strength"));
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            app.run(Command::TexturePaint(T::SetBump { id, bump }));
        }
    }
    // The layers, top first: a list of selectable items.
    let selected = current_layer(app, id);
    let layers: Vec<_> = paint.layers(channel).iter().rev().cloned().collect();
    let list = ui.scope(|ui| {
        if layers.is_empty() {
            ui.label(egui::RichText::new(tl!("No layers in this channel")).color(theme::text_dim()).small());
        }
        for l in &layers {
            let is = Some(l.id) == selected;
            let shown = if l.visible { tl!("shown") } else { tl!("hidden") };
            let text = if l.visible { l.name.clone() } else { crate::tlf!("{name} (hidden)", name = l.name) };
            let r = ui.add(egui::Button::selectable(is, text));
            let label = crate::tlf!(
                "{name}, {blend}, {opacity} %, {shown}",
                name = l.name,
                blend = blend_name(l.blend),
                opacity = (l.opacity * 100.0).round() as i32,
                shown = shown
            );
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_role(egui::accesskit::Role::ListItem);
                n.set_label(label);
                n.set_selected(is);
            });
            if r.clicked() {
                app.texpaint.layers.insert(channel, l.id);
            }
        }
    });
    ui.ctx().accesskit_node_builder(list.response.id, |n| {
        n.set_role(egui::accesskit::Role::List);
        n.set_label(tl!("Paint layers"));
    });
    ui.horizontal_wrapped(|ui| {
        for op in [Op::AddLayer, Op::DeleteLayer, Op::LayerUp, Op::LayerDown, Op::ToggleLayer, Op::FillLayer, Op::ClearLayer] {
            if ui.button(op.label()).clicked() {
                run(app, op);
            }
        }
    });
    // The selected layer's blend mode and opacity.
    if let Some(layer) = selected.and_then(|l| paint.layer(channel, l)).cloned() {
        ui.horizontal(|ui| {
            ui.label(tl!("Blend"));
            let mut blend = layer.blend;
            let r = egui::ComboBox::from_id_salt("texpaint-blend").selected_text(blend_name(blend)).show_ui(ui, |ui| {
                for b in Blend::ALL {
                    ui.selectable_value(&mut blend, b, blend_name(b));
                }
            });
            set_name(ui, &r.response, tl!("Layer blend mode"));
            if blend != layer.blend {
                app.run(Command::TexturePaint(T::SetLayer { id, channel, layer: layer.id, name: None, opacity: None, blend: Some(blend), visible: None }));
            }
        });
        let mut opacity = layer.opacity;
        let r = ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).text(tl!("Layer opacity")));
        set_name(ui, &r, tl!("Layer opacity"));
        if (r.drag_stopped() || (r.changed() && !r.dragged())) && opacity.is_finite() {
            app.run(Command::TexturePaint(T::SetLayer { id, channel, layer: layer.id, name: None, opacity: Some(opacity), blend: None, visible: None }));
        }
    }
    if ui.button(Op::Remove.label()).clicked() {
        run(app, Op::Remove);
    }
    ui.label(
        egui::RichText::new(tl!(
            "Strokes paint the selected layer through the UVs; the viewport shows the base colour, renders and GLB exports use every channel."
        ))
        .color(theme::text_dim())
        .small(),
    );
}
