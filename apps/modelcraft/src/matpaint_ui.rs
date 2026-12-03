//! Surface materials in the Paint workspace: a list of materials painted on regions of the
//! selected mesh (slot 0 is the object's own material), the Material Brush that paints the current
//! slot on the faces under it, fills (selected faces, all, a connected region, a patch) and a
//! picker that takes the slot from the surface.
//!
//! A brush stroke is one history step (`MaterialStroke`) holding the points it touched, so it
//! replays exactly and undoes as one step; fills are `FillMaterial` steps through the
//! `surface_material` command. The list changes through that command too. In the viewport each
//! painted region shows its material's base colour (passed as vertex colour, which tints the
//! object); renders and GLB/OBJ exports use the whole material per region.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Rect, RichText, Stroke};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::scene::{Material, Object, ObjectId, ObjectKind, Scene, Step, StepOp, pick};
use modelcraft_engine::surface_materials::{Spread, SurfaceMaterialCommand as Smc};

use crate::app::{ModelApp, SelectMode, Workspace};
use crate::panels::{commit_edit, drag, set_name};
use crate::theme;
use crate::viewport::world_ray;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Switch the Material Brush on or off.
    Brush,
    FillSelection,
    FillAll,
    /// Fill the connected faces of one slot: around the selected faces, or the next one clicked.
    FillRegion,
    /// Fill the patch of the selected faces, or of the next one clicked.
    FillPatch,
    /// Take the current slot from the surface: a selected face, or the next one clicked.
    Pick,
    AddSlot,
    DeleteSlot,
    NextSlot,
    PreviousSlot,
}

pub const ALL: [Op; 10] =
    [Op::Brush, Op::FillSelection, Op::FillAll, Op::FillRegion, Op::FillPatch, Op::Pick, Op::AddSlot, Op::DeleteSlot, Op::NextSlot, Op::PreviousSlot];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Brush => tl!("Material Brush"),
            Op::FillSelection => tl!("Fill Selected Faces with Material"),
            Op::FillAll => tl!("Fill All with Material"),
            Op::FillRegion => tl!("Fill Region with Material"),
            Op::FillPatch => tl!("Fill Patch with Material"),
            Op::Pick => tl!("Pick Material from Surface"),
            Op::AddSlot => tl!("Add Surface Material"),
            Op::DeleteSlot => tl!("Delete Surface Material"),
            Op::NextSlot => tl!("Next Surface Material"),
            Op::PreviousSlot => tl!("Previous Surface Material"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Brush => "paint.material_brush",
            Op::FillSelection => "paint.material_fill_selection",
            Op::FillAll => "paint.material_fill_all",
            Op::FillRegion => "paint.material_fill_region",
            Op::FillPatch => "paint.material_fill_patch",
            Op::Pick => "paint.material_pick",
            Op::AddSlot => "paint.material_add",
            Op::DeleteSlot => "paint.material_delete",
            Op::NextSlot => "paint.material_next",
            Op::PreviousSlot => "paint.material_previous",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        Some(match self {
            Op::Brush => "Paint: M",
            Op::FillSelection => "Paint: Alt+M",
            Op::FillAll => "Paint: Shift+M",
            Op::FillRegion => "Paint: G",
            Op::FillPatch => "Paint: Alt+P",
            Op::Pick => "Paint: I",
            Op::NextSlot => "Paint: Cmd+]",
            Op::PreviousSlot => "Paint: Cmd+[",
            Op::AddSlot | Op::DeleteSlot => return None,
        })
    }
}

/// What a click in the viewport does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Off,
    Brush,
    FillRegion,
    FillPatch,
    Pick,
}

/// A stroke in progress.
pub struct Active {
    object: ObjectId,
    before: Box<Scene>,
    /// The points touched, in the mesh's space.
    points: Vec<Vec3>,
}

/// The viewport's copy of a painted mesh: its corner colours tinted by each face's material.
struct Shown {
    source: Arc<PolyMesh>,
    tints: Vec<[f32; 4]>,
    mesh: Arc<PolyMesh>,
}

pub struct State {
    pub tool: Tool,
    /// The slot strokes and fills paint (0: the object's own material).
    pub slot: u32,
    pub radius: f32,
    pub stroke: Option<Active>,
    /// The name field of the current slot while it is edited.
    pub name: String,
    shown: HashMap<ObjectId, Shown>,
}

impl Default for State {
    fn default() -> Self {
        State { tool: Tool::Off, slot: 1, radius: 0.25, stroke: None, name: String::new(), shown: HashMap::new() }
    }
}

const MIN_RADIUS: f32 = 0.001;
const MAX_RADIUS: f32 = 1e5;

fn target(app: &ModelApp) -> Option<ObjectId> {
    let id = app.edit_target()?;
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })).then_some(id)
}

fn slot_name(o: &Object, slot: u32) -> String {
    match slot.checked_sub(1).and_then(|k| o.surface_materials.get(k as usize)) {
        Some(s) => s.name.clone(),
        None => tl!("Object material"),
    }
}

/// Run a command (`Command::SurfaceMaterial` or a step) on the mesh being painted. In the Sculpt
/// workspace the sculpt session ends around it and resumes, as one undo step.
fn run_cmd(app: &mut ModelApp, label: &str, cmd: Command) -> bool {
    let sculpting = app.doc.sculpt.is_some();
    if !sculpting {
        return app.run(cmd);
    }
    app.doc.begin_group(label);
    let _ = app.doc.execute(Command::EndSculpt);
    let ok = app.run(cmd);
    app.begin_sculpt();
    app.doc.end_group(!ok);
    ok
}

/// The selected faces, when faces are selected.
fn selected_faces(app: &ModelApp) -> Option<Vec<u32>> {
    (app.mode == SelectMode::Face && !app.components.is_empty()).then(|| app.components.iter().copied().collect())
}

fn fill(app: &mut ModelApp, op: Op, faces: Vec<u32>) {
    let Some(id) = target(app) else { return };
    let spread = match op {
        Op::FillRegion => Spread::Region,
        Op::FillPatch => Spread::Patch,
        _ => Spread::Faces,
    };
    let slot = app.matpaint.slot;
    if run_cmd(app, &op.label(), Command::SurfaceMaterial(Smc::Fill { id, slot, faces, spread })) {
        let name = app.doc.scene.get(id).map(|o| slot_name(o, slot)).unwrap_or_default();
        app.status = crate::tlf!("Painted {material}", material = name);
    }
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    let Some(id) = target(app) else {
        app.status = tl!("Select a mesh to paint");
        return;
    };
    let count = app.doc.scene.get(id).map_or(0, |o| o.surface_materials.len()) as u32;
    app.matpaint.slot = app.matpaint.slot.min(count);
    match op {
        Op::Brush => {
            app.matpaint.tool = if app.matpaint.tool == Tool::Brush { Tool::Off } else { Tool::Brush };
            if app.matpaint.tool == Tool::Brush {
                app.paint.brush = false;
                if app.workspace != Workspace::Paint {
                    app.set_workspace(Workspace::Paint);
                }
                app.status = tl!("Material Brush on: drag over the mesh");
            } else {
                app.status = tl!("Material Brush off");
            }
        }
        Op::FillAll => fill(app, op, Vec::new()),
        Op::FillSelection => match selected_faces(app) {
            Some(faces) => fill(app, op, faces),
            None => app.status = tl!("Select faces to fill (face mode)"),
        },
        Op::FillRegion | Op::FillPatch | Op::Pick => match selected_faces(app) {
            Some(faces) if op == Op::Pick => {
                let mesh = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
                let slot = faces.first().map_or(0, |f| mesh.material(*f)).min(count);
                set_slot(app, id, slot);
            }
            Some(faces) => fill(app, op, faces),
            None => {
                app.matpaint.tool = match op {
                    Op::FillRegion => Tool::FillRegion,
                    Op::FillPatch => Tool::FillPatch,
                    _ => Tool::Pick,
                };
                app.paint.brush = false;
                if app.workspace != Workspace::Paint {
                    app.set_workspace(Workspace::Paint);
                }
                app.status = tl!("Click the mesh");
            }
        },
        Op::AddSlot => {
            if run_cmd(app, &op.label(), Command::SurfaceMaterial(Smc::Add { id, name: None, material: None })) {
                let n = app.doc.scene.get(id).map_or(0, |o| o.surface_materials.len()) as u32;
                set_slot(app, id, n);
            }
        }
        Op::DeleteSlot => {
            let slot = app.matpaint.slot;
            if slot == 0 {
                app.status = tl!("The object material cannot be deleted");
                return;
            }
            if run_cmd(app, &op.label(), Command::SurfaceMaterial(Smc::Delete { id, slot })) {
                set_slot(app, id, slot - 1);
                app.status = tl!("Surface material deleted; its faces use the object material");
            }
        }
        Op::NextSlot => set_slot(app, id, if app.matpaint.slot >= count { 0 } else { app.matpaint.slot + 1 }),
        Op::PreviousSlot => set_slot(app, id, if app.matpaint.slot == 0 { count } else { app.matpaint.slot - 1 }),
    }
}

fn set_slot(app: &mut ModelApp, id: ObjectId, slot: u32) {
    app.matpaint.slot = slot;
    app.matpaint.name.clear();
    let name = app.doc.scene.get(id).map(|o| slot_name(o, slot)).unwrap_or_default();
    app.status = crate::tlf!("Painting with {material}", material = name);
}

/// Take the pointer while a tool of this module is on in the Paint workspace.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if app.workspace != Workspace::Paint || app.matpaint.tool == Tool::Off {
        return false;
    }
    let Some(id) = target(app) else { return false };
    if resp.clicked_by(egui::PointerButton::Secondary) {
        end_stroke(app, false);
        app.matpaint.tool = Tool::Off;
        app.status = tl!("Material Brush off");
        return true;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    let hit_at = |app: &mut ModelApp, at: egui::Pos2| {
        let mesh = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
        let w = app.doc.scene.world_matrix(id);
        let ray = world_ray(&cam, rect, at).transformed(w.inverse());
        pick::pick_face(&mesh, &ray).map(|h| (h, mesh))
    };
    let tool = app.matpaint.tool;
    if tool != Tool::Brush {
        if resp.clicked_by(egui::PointerButton::Primary)
            && let Some(at) = resp.interact_pointer_pos()
            && let Some((hit, mesh)) = hit_at(app, at)
        {
            app.matpaint.tool = Tool::Off;
            match tool {
                Tool::Pick => {
                    let count = app.doc.scene.get(id).map_or(0, |o| o.surface_materials.len()) as u32;
                    set_slot(app, id, mesh.material(hit.face).min(count));
                }
                Tool::FillPatch => fill(app, Op::FillPatch, vec![hit.face]),
                _ => fill(app, Op::FillRegion, vec![hit.face]),
            }
        }
        return true;
    }
    let down =
        resp.dragged_by(egui::PointerButton::Primary) || resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked_by(egui::PointerButton::Primary);
    if down
        && let Some(at) = resp.interact_pointer_pos()
        && let Some((hit, _)) = hit_at(app, at)
    {
        if app.matpaint.stroke.is_none() {
            let before = Box::new(app.doc.scene.clone());
            app.matpaint.stroke = Some(Active { object: id, before, points: Vec::new() });
        }
        let spacing = (app.matpaint.radius * 0.25).max(1e-6);
        if let Some(s) = app.matpaint.stroke.as_mut()
            && s.points.last().is_none_or(|l| l.distance(hit.point) >= spacing)
            && s.points.len() < modelcraft_engine::ops::surface::MAX_STAMPS
        {
            s.points.push(hit.point);
            preview(app);
        }
    }
    if resp.drag_stopped() || resp.clicked_by(egui::PointerButton::Primary) {
        end_stroke(app, true);
    }
    if let Some(at) = resp.hover_pos() {
        let colour = app.doc.scene.get(id).map(|o| o.slot_material(app.matpaint.slot).base_color).unwrap_or([1.0; 4]);
        let c = Color32::from_rgb(srgb8(colour[0]), srgb8(colour[1]), srgb8(colour[2]));
        let ring = ring_radius(app, &cam, rect, id, at);
        ui.painter_at(rect).circle_stroke(at, ring, Stroke::new(1.5, c));
        ui.painter_at(rect).circle_stroke(at, ring + 1.5, Stroke::new(1.0, theme::text_dim()));
    }
    true
}

fn srgb8(linear: f32) -> u8 {
    let c = if linear.is_finite() { linear.clamp(0.0, 1.0) } else { 1.0 };
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// How many points on screen the brush radius is, at the surface under the pointer.
fn ring_radius(app: &mut ModelApp, cam: &modelcraft_render::Camera, rect: Rect, id: ObjectId, at: egui::Pos2) -> f32 {
    let mesh = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
    let w = app.doc.scene.world_matrix(id);
    let ray = world_ray(cam, rect, at).transformed(w.inverse());
    let centre = pick::pick_face(&mesh, &ray).map(|h| w.transform_point3(h.point)).unwrap_or(cam.target);
    let right = (cam.target - cam.eye()).cross(Vec3::Y).normalize_or_zero();
    let scale = w.transform_vector3(Vec3::X).length().max(1e-9);
    match (crate::viewport::to_screen(cam, rect, centre), crate::viewport::to_screen(cam, rect, centre + right * app.matpaint.radius * scale)) {
        (Some(a), Some(b)) => a.distance(b).clamp(3.0, 600.0),
        _ => 12.0,
    }
}

fn stroke_op(app: &ModelApp, points: Vec<Vec3>) -> StepOp {
    StepOp::MaterialStroke { points, radius: app.matpaint.radius, slot: app.matpaint.slot }
}

/// Show the stroke so far: the scene as it was plus the stroke as one more step.
fn preview(app: &mut ModelApp) {
    let Some(s) = &app.matpaint.stroke else { return };
    let (object, mut scene, points) = (s.object, (*s.before).clone(), s.points.clone());
    let op = stroke_op(app, points);
    if let Ok(o) = scene.edit(object)
        && let ObjectKind::Mesh { steps, .. } = &mut o.kind
    {
        steps.push(Step { id: u64::MAX, enabled: true, op });
    }
    app.doc.scene = scene;
}

/// End the stroke: the preview is taken back and the stroke becomes one history step.
pub fn end_stroke(app: &mut ModelApp, keep: bool) {
    let Some(s) = app.matpaint.stroke.take() else { return };
    app.doc.scene = *s.before;
    if keep && !s.points.is_empty() {
        let op = stroke_op(app, s.points);
        app.run(Command::AddStep { id: s.object, op });
    }
}

/// Escape takes back a stroke being drawn, or leaves a tool waiting for a click.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let waiting = matches!(app.matpaint.tool, Tool::FillRegion | Tool::FillPatch | Tool::Pick);
    if (app.matpaint.stroke.is_none() && !waiting) || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    end_stroke(app, false);
    if waiting {
        app.matpaint.tool = Tool::Off;
        app.status = tl!("Cancelled");
    }
    true
}

/// The mesh the viewport draws for `o`: a copy whose corner colours carry each face's surface
/// material colour when the object has painted materials (`None` otherwise). `own_white` draws
/// slot 0 white, for an object whose own colour comes from a texture.
pub fn shown_mesh(state: &mut State, o: &Object, m: &Arc<PolyMesh>, own_white: bool) -> Option<Arc<PolyMesh>> {
    if o.surface_materials.is_empty() || !m.has_materials() || o.display_color.is_some() {
        state.shown.remove(&o.id);
        return None;
    }
    let tints: Vec<[f32; 4]> =
        (0..=o.surface_materials.len() as u32).map(|s| if s == 0 && own_white { [1.0; 4] } else { o.slot_material(s).base_color }).collect();
    if let Some(e) = state.shown.get(&o.id)
        && Arc::ptr_eq(&e.source, m)
        && e.tints == tints
    {
        return Some(e.mesh.clone());
    }
    let own = tints.first().copied().unwrap_or([1.0; 4]);
    let mut colors = Vec::with_capacity(m.corner_count());
    for h in 0..m.corner_count() as u32 {
        let f = m.face_of(h);
        let t = tints.get(m.material(f) as usize).copied().unwrap_or(own);
        let c = if m.has_colors() { m.color(h) } else { [1.0; 4] };
        colors.push([c[0] * t[0], c[1] * t[1], c[2] * t[2], c[3]]);
    }
    let mut out = (**m).clone();
    out.set_colors(&colors).ok()?;
    let out = Arc::new(out);
    state.shown.insert(o.id, Shown { source: m.clone(), tints, mesh: out.clone() });
    Some(out)
}

/// Forget the viewport copies of objects that are gone.
pub fn retain_shown(state: &mut State, scene: &Scene) {
    state.shown.retain(|id, _| scene.get(*id).is_some());
}

/// The Materials on Surface part of the Paint pane.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.separator();
    ui.label(RichText::new(tl!("Materials on surface")).strong());
    let Some(id) = target(app) else {
        ui.label(RichText::new(tl!("Select a mesh to paint materials on it.")).color(theme::text_dim()).small());
        return;
    };
    let Some(o) = app.doc.scene.get(id).cloned() else { return };
    let count = o.surface_materials.len() as u32;
    app.matpaint.slot = app.matpaint.slot.min(count);
    let mesh = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
    let usage = modelcraft_engine::ops::surface::usage(&mesh);
    // The list: one selectable row per slot, the object's own material first.
    let list = ui.vertical(|ui| {
        for slot in 0..=count {
            let m = o.slot_material(slot);
            let faces = usage.get(slot as usize).copied().unwrap_or(0);
            ui.horizontal(|ui| {
                let (sw, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(sw, 2.0, Color32::from_rgb(srgb8(m.base_color[0]), srgb8(m.base_color[1]), srgb8(m.base_color[2])));
                ui.painter().rect_stroke(sw, 2.0, Stroke::new(1.0, theme::text_dim()), egui::StrokeKind::Inside);
                let name = slot_name(&o, slot);
                let text = crate::tlf!("{material} ({count} faces)", material = name.clone(), count = faces);
                let r = ui.selectable_label(app.matpaint.slot == slot, text);
                let selected = app.matpaint.slot == slot;
                ui.ctx().accesskit_node_builder(r.id, |n| {
                    n.set_role(egui::accesskit::Role::ListItem);
                    n.set_label(name.clone());
                    n.set_selected(selected);
                    n.set_description(crate::tlf!("{count} faces", count = faces));
                });
                if r.clicked() {
                    set_slot(app, id, slot);
                }
            });
        }
    });
    ui.ctx().accesskit_node_builder(list.response.id, |n| {
        n.set_role(egui::accesskit::Role::List);
        n.set_label(tl!("Materials on surface"));
    });
    ui.horizontal_wrapped(|ui| {
        for op in [Op::AddSlot, Op::DeleteSlot] {
            if ui.button(op.label()).clicked() {
                run(app, op);
            }
        }
    });
    // The current slot's name and material.
    let slot = app.matpaint.slot;
    if let Some(entry) = slot.checked_sub(1).and_then(|k| o.surface_materials.get(k as usize)) {
        ui.horizontal(|ui| {
            ui.label(tl!("Name"));
            if app.matpaint.name.is_empty() {
                app.matpaint.name = entry.name.clone();
            }
            let r = ui.add(egui::TextEdit::singleline(&mut app.matpaint.name).desired_width(140.0));
            set_name(ui, &r, tl!("Surface material name"));
            if r.lost_focus() && app.matpaint.name.trim() != entry.name && !app.matpaint.name.trim().is_empty() {
                let name = app.matpaint.name.clone();
                run_cmd(app, &tl!("Rename"), Command::SurfaceMaterial(Smc::Rename { id, slot, name }));
                app.matpaint.name.clear();
            }
        });
        material_fields(app, ui, id, slot, &entry.material);
        if ui.button(tl!("Copy Object Material")).clicked() {
            run_cmd(app, &tl!("Copy Object Material"), Command::SurfaceMaterial(Smc::Set { id, slot, material: o.material.clone() }));
        }
    } else {
        ui.label(RichText::new(tl!("Slot 0 is the object's own material (Properties).")).color(theme::text_dim()).small());
    }
    ui.separator();
    ui.horizontal(|ui| {
        drag(ui, &mut app.matpaint.radius, 0.01, MIN_RADIUS..=MAX_RADIUS, tl!("Material brush radius"));
    });
    app.matpaint.radius = if app.matpaint.radius.is_finite() { app.matpaint.radius.clamp(MIN_RADIUS, MAX_RADIUS) } else { 0.25 };
    let mut on = app.matpaint.tool == Tool::Brush;
    let r = ui.checkbox(&mut on, Op::Brush.label());
    set_name(ui, &r, Op::Brush.label());
    if r.changed() {
        run(app, Op::Brush);
    }
    ui.horizontal_wrapped(|ui| {
        for op in [Op::FillSelection, Op::FillAll, Op::FillRegion, Op::FillPatch, Op::Pick] {
            if ui.button(op.label()).clicked() {
                app.act(&ctx, crate::actions::Action::MatPaint(op));
            }
        }
    });
    ui.label(
        RichText::new(tl!(
            "Each stroke or fill is one undo step. Regions show their material's colour here; renders and GLB or OBJ exports use the whole material."
        ))
        .color(theme::text_dim())
        .small(),
    );
}

/// Base colour, metallic, roughness and glow of a surface material, each change one undo step.
fn material_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, slot: u32, m: &Material) {
    let index = (slot - 1) as usize;
    let commit = |app: &mut ModelApp, r: &egui::Response, done: Material| {
        let d2 = done.clone();
        commit_edit(
            app,
            r,
            move |o| {
                if let Some(e) = o.surface_materials.get_mut(index) {
                    e.material = d2;
                }
            },
            || Command::SurfaceMaterial(Smc::Set { id, slot, material: done }),
            id,
        );
    };
    ui.horizontal_wrapped(|ui| {
        for (i, name) in [tl!("Red"), tl!("Green"), tl!("Blue")].into_iter().enumerate() {
            let mut mm = m.clone();
            let mut v = u32::from(srgb8(m.base_color.get(i).copied().unwrap_or(1.0)));
            ui.label(name.clone());
            let r = ui.add(egui::DragValue::new(&mut v).range(0..=255));
            set_name(ui, &r, crate::tlf!("Material {channel}", channel = name));
            if let Some(c) = mm.base_color.get_mut(i) {
                *c = linear(v.min(255) as u8);
            }
            commit(app, &r, mm);
        }
    });
    for (label, field) in
        [(tl!("Metallic"), (|m: &mut Material| &mut m.metallic) as fn(&mut Material) -> &mut f32), (tl!("Roughness"), |m: &mut Material| &mut m.roughness)]
    {
        let mut mm = m.clone();
        let r = ui.horizontal(|ui| drag(ui, field(&mut mm), 0.01, 0.0..=1.0, crate::tlf!("Material {channel}", channel = label))).inner;
        commit(app, &r, mm);
    }
    let mut mm = m.clone();
    let r = ui.horizontal(|ui| drag(ui, &mut mm.emission_strength, 0.05, 0.0..=100.0, tl!("Material glow"))).inner;
    if mm.emission_strength > 0.0 && m.emission_strength == 0.0 {
        mm.emission = [m.base_color[0], m.base_color[1], m.base_color[2]];
    }
    commit(app, &r, mm);
}
