//! Picking clones in the viewport for a clone modifier's weight map: while the tool is on, a
//! click on a clone switches it in or out of the modifier (weight 1 or 0), one
//! `set_clone_modifier` step per click; every clone is drawn in the colour of its weight. The
//! typed clone numbers of `crate::clone_weights_ui` set the same map. Escape or a right click
//! ends the tool.

use std::sync::Arc;

use egui::Rect;
use glam::Mat4;
use modelcraft_engine::Command;
use modelcraft_engine::clone::Modifier;
use modelcraft_engine::clone::modifier::set_weights;
use modelcraft_engine::scene::pick::{self, Ray};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::theme;

/// The modifier and the clone generator it sits in, when `id` is a clone modifier inside one.
fn modifier_of(app: &ModelApp, id: ObjectId) -> Option<(Modifier, Option<ObjectId>, ObjectId)> {
    let o = app.doc.scene.get(id)?;
    let ObjectKind::CloneModifier { modifier, target } = &o.kind else { return None };
    let g = o.parent.filter(|p| matches!(app.doc.scene.get(*p).map(|o| &o.kind), Some(ObjectKind::Cloner { .. })))?;
    Some((modifier.clone(), *target, g))
}

/// Switch the tool on for the selected clone modifier, or off.
pub fn toggle(app: &mut ModelApp) {
    if app.clone_pick.take().is_some() {
        app.status = tl!("Clone picking off");
        return;
    }
    let Some(id) = app.selection.last().copied().filter(|id| modifier_of(app, *id).is_some()) else {
        app.status = tl!("Select a clone modifier to pick the clones it acts on");
        return;
    };
    app.clone_pick = Some(id);
    app.status = tl!("Click clones to switch them in or out of the modifier. Escape stops.");
}

/// The layout index of the nearest clone of generator `g` a world ray hits.
pub fn clone_at(app: &mut ModelApp, g: ObjectId, ray: &Ray) -> Option<u32> {
    let world = app.doc.scene.world_matrix(g);
    let inst = app.doc.eval.evaluate(&app.doc.scene, g).instances?;
    let (lo, hi) = inst.source.bounds();
    let mut best: Option<(f32, u32)> = None;
    for c in &inst.clones.instances {
        let m: Mat4 = world * c.matrix;
        if m.determinant().abs() < 1e-12 {
            continue;
        }
        let r = ray.transformed(m.inverse());
        if !pick::ray_aabb(&r, lo, hi) {
            continue;
        }
        if let Some(h) = pick::pick_face(&inst.source, &r) {
            let d = m.transform_vector3(r.dir * h.t).length();
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, c.index));
            }
        }
    }
    best.map(|(_, i)| i)
}

/// Switch clone `index` in or out of modifier `id`'s weight map: a clone with weight above 0
/// goes to 0, any other to 1. Without a map, the map starts with only this clone. One undo step.
pub fn flip(app: &mut ModelApp, id: ObjectId, index: u32) -> bool {
    let Some((modifier, target, g)) = modifier_of(app, id) else { return false };
    let count = app.doc.eval.evaluate(&app.doc.scene, g).instances.map_or(0, |i| i.clones.len());
    if index as usize >= count {
        return false;
    }
    let now = modifier.weights.as_ref().and_then(|w| w.get(index as usize).copied()).unwrap_or(0.0);
    let value = if modifier.weights.is_some() && now > 0.0 { 0.0 } else { 1.0 };
    let weights = set_weights(modifier.weights.as_deref().map(Vec::as_slice), &[index], value, count);
    app.run(Command::SetCloneModifier { id, modifier: Modifier { weights: Some(Arc::new(weights)), ..modifier }, target })
}

/// Pointer input while the tool is on. Returns `true` when it took the input.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    let Some(id) = app.clone_pick else { return false };
    let Some((modifier, _, g)) = modifier_of(app, id) else {
        app.clone_pick = None;
        return false;
    };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || resp.clicked_by(egui::PointerButton::Secondary) {
        toggle(app);
        return true;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return true };
    if resp.clicked_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let ray = crate::viewport::world_ray(&cam, rect, at);
        if let Some(i) = clone_at(app, g, &ray) {
            flip(app, id, i);
        }
    }
    // Every clone in the colour of its weight.
    let world = app.doc.scene.world_matrix(g);
    if let Some(inst) = app.doc.eval.evaluate(&app.doc.scene, g).instances {
        let painter = ui.painter_at(rect);
        for c in &inst.clones.instances {
            let w = modifier.clone_weight(c.index);
            if let Some(p) = crate::viewport::to_screen(&cam, rect, world.transform_point3(c.matrix.w_axis.truncate())) {
                painter.circle_filled(p, 5.0, crate::soft_ui::weight_color(w.max(0.02)));
                painter.circle_stroke(p, 5.0, egui::Stroke::new(1.0, theme::text_dim()));
            }
        }
    }
    true
}
