//! Topological symmetry while sculpting: find which vertex mirrors which from the mesh's
//! connectivity (`Command::SculptTopoPairs`), then strokes carry the seed edge in their brush
//! (`symmetry.topo`) so a replay finds the same pairs.
//!
//! The seed is the edge selected in edge mode (kept when the Sculpt workspace opens, which
//! clears the component selection), or without one an edge the engine finds on the X plane.

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode};
use crate::theme;

/// The edge the next search starts from: the one selected now, else the one kept for `id`.
fn seed_edge(app: &mut ModelApp, id: ObjectId) -> Option<[u32; 2]> {
    if app.mode == SelectMode::Edge
        && app.components.len() == 1
        && let Some(e) = app.components.first().copied()
        && app.edit_target() == Some(id)
    {
        let m = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
        if (e as usize) < m.edge_count() {
            let (a, b) = m.edge_vertices(e);
            return Some([a, b]);
        }
    }
    app.topo_edge.filter(|(o, _)| *o == id).map(|(_, e)| e)
}

/// Before the Sculpt workspace clears the component selection: keep a single selected edge as
/// the seed for "Find Pairs from the Selected Edge".
pub fn remember_edge(app: &mut ModelApp) {
    let Some(id) = app.edit_target() else { return };
    if app.mode == SelectMode::Edge && app.components.len() == 1 {
        app.topo_edge = None;
        if let Some(e) = seed_edge(app, id) {
            app.topo_edge = Some((id, e));
        }
    }
}

/// Find the pairs and switch strokes to topological symmetry; says why when the topology is
/// not symmetric.
pub fn find_pairs(app: &mut ModelApp) {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else {
        app.status = crate::tl!("Start sculpting a mesh first");
        return;
    };
    let edge = seed_edge(app, id);
    if !app.run(Command::SculptTopoPairs { id, edge, axis: 0 }) {
        // The status bar already names the reason (with the count of unmatched vertices).
        return;
    }
    let found = app.doc.sculpt.as_mut().and_then(|s| s.mesh.cached_topo_pairs());
    let Some(pairs) = found else { return };
    app.brush.symmetry.topo = Some(pairs.seed());
    let mirrored = pairs.len().saturating_sub(pairs.seam_count());
    app.status = crate::tlf!("Topological symmetry on: {pairs} vertices mirrored, {seam} on the seam", pairs = mirrored, seam = pairs.seam_count());
}

/// Turn topological symmetry off, or on by finding the pairs.
pub fn toggle(app: &mut ModelApp) {
    if app.brush.symmetry.topo.take().is_some() {
        app.status = crate::tl!("Topological symmetry off");
    } else {
        find_pairs(app);
    }
}

/// Before a stroke: say so when the pairs no longer fit (the triangles changed, or the mesh is
/// not symmetric from the seed); the stroke then uses the axis mirrors.
pub fn check_before_stroke(app: &mut ModelApp) {
    let Some(seed) = app.brush.symmetry.topo else { return };
    let Some(s) = app.doc.sculpt.as_mut() else { return };
    if let Err(e) = s.mesh.topo_pairs(seed) {
        app.status = crate::tlf!("Topological symmetry is off for this stroke: {reason}. Find the pairs again.", reason = e);
    }
}

/// The Sculpt panel row: the mode switch, the search and what it found.
pub fn row(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let mut on = app.brush.symmetry.topo.is_some();
    let tip = format!(
        "{} ({})",
        crate::tl!("Mirror strokes onto the vertex paired by the mesh's connectivity, so it works after posing"),
        Action::TopoSymmetry.shortcut_text(app)
    );
    if ui.checkbox(&mut on, crate::tl!("Topological symmetry")).on_hover_text(tip).changed() {
        app.act(&ctx, Action::TopoSymmetry);
    }
    let tip = format!(
        "{} ({})",
        crate::tl!("Select an edge on the mirror line in edge mode first; without one the X plane is searched"),
        Action::FindTopoPairs.shortcut_text(app)
    );
    if ui.button(Action::FindTopoPairs.label()).on_hover_text(tip).clicked() {
        app.act(&ctx, Action::FindTopoPairs);
    }
    if let Some(seed) = app.brush.symmetry.topo {
        let state = app.doc.sculpt.as_mut().map(|s| s.mesh.topo_pairs(seed));
        let text = match state {
            Some(Ok(p)) => crate::tlf!("Paired from the edge {a}–{b}: {seam} vertices on the seam", a = seed.a, b = seed.b, seam = p.seam_count()),
            Some(Err(e)) => crate::tlf!("No pairs: {reason}", reason = e),
            None => String::new(),
        };
        ui.label(RichText::new(text).color(theme::text_dim()).small());
    }
}
