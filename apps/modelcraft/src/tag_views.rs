//! What an object already carries, shown after its stored tags in the Scene panel's row as parts
//! of the same tag column: its material, surface materials, formulas and driven keys, simulation
//! role, hair, deformer weights, UVs and vertex colours, and links. These are views of existing
//! data, not stored tags (no new tag kinds, no file-format change); a click or Enter opens the
//! place where the data is edited. Constraints keep their own switches after the column.

use egui::{Color32, Stroke, vec2};
use modelcraft_engine::scene::constraint::ConstraintKind;
use modelcraft_engine::scene::{Object, ObjectId, ObjectKind, Source};

use crate::app::{ModelApp, PanelId};
use crate::properties_pages::Page;
use crate::theme;

const SIZE: f32 = 16.0;

/// One piece of attached data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Material,
    Surfaces(usize),
    Formulas(usize),
    /// A simulation object under the object, with its kind's name.
    Sim(ObjectId, &'static str),
    Hair(ObjectId),
    Weights(ObjectId),
    Uvs,
    Colours,
    FileReference,
    Instance(ObjectId),
}

/// Whether a constraint is a formula or a driven key (shown as `fx`, not as a constraint mark).
pub fn is_formula(kind: &ConstraintKind) -> bool {
    matches!(kind, ConstraintKind::Expression { .. } | ConstraintKind::Driven { .. })
}

/// The attached data of `o`, in the column's fixed order. Plain scene lookups: no mesh is
/// evaluated, so UVs and vertex colours are read from a stored mesh only.
pub fn of(app: &ModelApp, o: &Object) -> Vec<View> {
    let scene = &app.doc.scene;
    let mut out = vec![View::Material];
    if !o.surface_materials.is_empty() {
        out.push(View::Surfaces(o.surface_materials.len()));
    }
    let formulas = scene.constraints.of(o.id).filter(|c| is_formula(&c.kind)).count();
    if formulas > 0 {
        out.push(View::Formulas(formulas));
    }
    if let Some((sim, s)) = scene.sim_children(o.id).into_iter().next() {
        out.push(View::Sim(sim, s.kind.name()));
    }
    if let Some(h) = scene.hair_of(o.id).into_iter().next() {
        out.push(View::Hair(h));
    }
    let weighted = scene.children(o.id).into_iter().find(|c| scene.get(*c).is_some_and(|d| matches!(&d.kind, ObjectKind::Deformer { weights: Some(_), .. })));
    if let Some(d) = weighted {
        out.push(View::Weights(d));
    }
    if let ObjectKind::Mesh { source: Source::Mesh { mesh }, .. } = &o.kind {
        if mesh.has_uvs() {
            out.push(View::Uvs);
        }
        if mesh.has_colors() {
            out.push(View::Colours);
        }
    }
    if o.link.is_some() {
        out.push(View::FileReference);
    }
    if let ObjectKind::Instance { of } = o.kind {
        out.push(View::Instance(of));
    }
    out
}

/// The part's name, as screen readers read it.
pub fn name(view: View, object: &str) -> String {
    match view {
        View::Material => crate::tlf!("Material tag of {name}", name = object),
        View::Surfaces(_) => crate::tlf!("Surface materials of {name}", name = object),
        View::Formulas(_) => crate::tlf!("Formulas of {name}", name = object),
        View::Sim(..) => crate::tlf!("Simulation of {name}", name = object),
        View::Hair(_) => crate::tlf!("Hair of {name}", name = object),
        View::Weights(_) => crate::tlf!("Deformer weights of {name}", name = object),
        View::Uvs => crate::tlf!("UVs of {name}", name = object),
        View::Colours => crate::tlf!("Vertex colours of {name}", name = object),
        View::FileReference => crate::tlf!("File reference of {name}", name = object),
        View::Instance(_) => crate::tlf!("Instance link of {name}", name = object),
    }
}

/// What the part says about the data, and where a click takes you.
fn state(app: &ModelApp, view: View, o: &Object) -> String {
    let named = |id: ObjectId| app.doc.scene.get(id).map(|x| x.name.clone()).unwrap_or_default();
    match view {
        View::Material if o.material.graph.is_some() => tl!("Driven by a node graph; opens Properties, Material"),
        View::Material => tl!("Drag onto another object to give it this material; opens Properties, Material"),
        View::Surfaces(n) => crate::tlf!("{n} materials painted on the surface; opens the Paint panel", n = n),
        View::Formulas(n) => crate::tlf!("{n} formulas or driven keys; opens Properties, Rig", n = n),
        View::Sim(_, kind) => crate::tlf!("Simulated as {kind}; opens the Simulation panel", kind = kind),
        View::Hair(h) => crate::tlf!("Hair: {name}; opens it in Properties", name = named(h)),
        View::Weights(d) => crate::tlf!("Point weights on {name}; opens it in Properties", name = named(d)),
        View::Uvs => tl!("Has UVs; opens the UV Editor"),
        View::Colours => tl!("Has vertex colours; opens the Paint panel"),
        View::FileReference => tl!("Comes from a referenced file; opens Properties, Object"),
        View::Instance(of) => crate::tlf!("Instance of {name}; opens Properties, Tags", name = named(of)),
    }
}

fn rgb(c: [f32; 4]) -> Color32 {
    Color32::from_rgb((c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8)
}

/// Draws the part's picture.
fn glyph(p: &egui::Painter, r: egui::Rect, view: View, o: &Object, col: Color32) {
    let c = r.center();
    let s = Stroke::new(1.0, col);
    let small = |t: &str| p.text(r.right_bottom() + vec2(-1.0, 0.0), egui::Align2::RIGHT_BOTTOM, t, egui::FontId::proportional(7.0), col);
    match view {
        View::Material => {
            p.circle_filled(c, 5.0, rgb(o.material.base_color));
            p.circle_stroke(c, 5.0, Stroke::new(1.0, theme::text_dim()));
            if o.material.graph.is_some() {
                p.circle_stroke(c, 7.0, Stroke::new(1.0, theme::accent()));
            }
        }
        View::Surfaces(n) => {
            for (k, m) in o.surface_materials.iter().take(3).enumerate() {
                let at = c + vec2(-3.0 + 3.0 * k as f32, 2.0 - 2.0 * k as f32);
                p.circle_filled(at, 3.5, rgb(m.material.base_color));
                p.circle_stroke(at, 3.5, Stroke::new(0.7, theme::text_dim()));
            }
            small(&n.min(99).to_string());
        }
        View::Formulas(_) => {
            p.text(c, egui::Align2::CENTER_CENTER, "fx", egui::FontId::proportional(10.0), col);
        }
        View::Sim(..) => {
            // A falling body with motion lines.
            p.circle_stroke(c + vec2(1.5, 1.5), 3.5, s);
            for dy in [-4.0, -1.0] {
                p.line_segment([c + vec2(-5.0, dy), c + vec2(-2.5, dy)], s);
            }
        }
        View::Hair(_) => {
            for dx in [-3.0, 0.0, 3.0] {
                p.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                    [c + vec2(dx, 5.0), c + vec2(dx - 2.0, 0.0), c + vec2(dx + 1.0, -5.0)],
                    false,
                    Color32::TRANSPARENT,
                    s,
                ));
            }
        }
        View::Weights(_) => {
            // A ramp from light to full.
            for k in 0..5 {
                let x = c.x - 5.0 + 2.2 * k as f32;
                p.line_segment([egui::pos2(x, c.y + 5.0), egui::pos2(x, c.y + 5.0 - 2.2 * (k + 1) as f32)], Stroke::new(1.6, col));
            }
        }
        View::Uvs => {
            let b = egui::Rect::from_center_size(c, vec2(10.0, 10.0));
            p.rect_stroke(b, 1.0, s, egui::StrokeKind::Inside);
            p.line_segment([b.left_bottom(), b.right_top()], s);
            p.line_segment([b.center_top(), b.center_bottom()], Stroke::new(0.6, col));
        }
        View::Colours => {
            for (k, colour) in [Color32::from_rgb(220, 80, 70), Color32::from_rgb(90, 190, 90), Color32::from_rgb(80, 120, 230)].into_iter().enumerate() {
                let a = k as f32 * 2.094;
                p.circle_filled(c + vec2(a.cos(), a.sin()) * 3.0, 2.6, colour);
            }
        }
        View::FileReference => {
            let b = egui::Rect::from_center_size(c, vec2(9.0, 11.0));
            p.rect_stroke(b, 1.0, s, egui::StrokeKind::Inside);
            p.line_segment([b.left_center() + vec2(2.0, -1.0), b.right_center() + vec2(-2.0, -1.0)], s);
            p.line_segment([b.left_center() + vec2(2.0, 2.0), b.right_center() + vec2(-2.0, 2.0)], s);
        }
        View::Instance(_) => {
            for d in [-2.0, 2.0] {
                p.rect_stroke(egui::Rect::from_center_size(c + vec2(d, -d), vec2(7.0, 7.0)), 1.0, s, egui::StrokeKind::Inside);
            }
        }
    }
}

/// Opens where `view`'s data of object `id` is edited.
pub fn open(app: &mut ModelApp, id: ObjectId, view: View) {
    let select = |app: &mut ModelApp, at: ObjectId| {
        if app.selection != [at] {
            app.select_only(at);
        }
    };
    match view {
        View::Material => {
            select(app, id);
            app.props_pages.pick(Page::Material, false);
        }
        View::Surfaces(_) | View::Colours => {
            select(app, id);
            crate::dock::move_panel(app, PanelId::Paint, crate::dock::Move::Show);
        }
        View::Formulas(_) => {
            select(app, id);
            app.props_pages.pick(Page::Rig, false);
        }
        View::Sim(..) => {
            select(app, id);
            crate::dock::move_panel(app, PanelId::Simulation, crate::dock::Move::Show);
        }
        View::Hair(other) | View::Weights(other) => {
            select(app, other);
            app.props_pages.pick(Page::Object, false);
        }
        View::Uvs => {
            select(app, id);
            if !app.uv.open {
                crate::uv_ui::toggle(app);
            }
        }
        View::FileReference => {
            select(app, id);
            app.props_pages.pick(Page::Object, false);
        }
        View::Instance(_) => {
            select(app, id);
            app.props_pages.pick(Page::Tags, false);
        }
    }
}

/// Draws up to `room` views of `o` as parts of its row, and a "+N" menu of the rest. Returns the
/// view a click, Enter or a menu row asked to open. A drag from the material copies it.
pub fn parts(app: &ModelApp, ui: &mut egui::Ui, o: &Object, room: usize) -> Option<View> {
    let views = of(app, o);
    let mut out = None;
    for view in views.iter().copied().take(room) {
        let id = egui::Id::unique(("tree-view", o.id.0, name(view, "")));
        let (rect, _) = ui.allocate_exact_size(vec2(SIZE, SIZE), egui::Sense::hover());
        let sense = if view == View::Material { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let r = ui.interact(rect, id, sense);
        let label = name(view, &o.name);
        let words = state(app, view, o);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_description(words.clone()));
        let r = r.on_hover_text(crate::tlf!("{part}: {state}", part = label, state = words));
        if view == View::Material {
            r.dnd_set_drag_payload(crate::object_manager::MaterialDrag(o.id));
        }
        let col = if r.hovered() || r.has_focus() { theme::text() } else { theme::text_dim() };
        glyph(ui.painter(), rect, view, o, col);
        if r.has_focus() {
            ui.painter().rect_stroke(rect.expand(1.0), 3.0, Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
        }
        if r.clicked() {
            out = Some(view);
        }
    }
    let rest: Vec<View> = views.iter().copied().skip(room).collect();
    if !rest.is_empty() {
        let r = ui.menu_button(format!("+{}", rest.len()), |ui| {
            for view in &rest {
                if ui.button(name(*view, &o.name)).clicked() {
                    out = Some(*view);
                    ui.close();
                }
            }
        });
        crate::panels::set_name(ui, &r.response, crate::tlf!("{n} more on {name}", n = rest.len(), name = o.name));
    }
    out
}
