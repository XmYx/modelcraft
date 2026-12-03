//! The Properties section of a NURBS object and its control net in the viewport.
//!
//! Every edit has a numeric path: a control point is chosen by number and moved with its
//! Point X/Y/Z and Point weight fields (one undo step each), a knot goes in with a direction, a
//! position and the Insert Knot button, and the tolerance sets how finely it is meshed.

use egui::RichText;
use modelcraft_engine::scene::Tessellation;
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::scene::nurbs_object::{self, KnotDirection, NurbsCurve, SurfaceEdge};
use modelcraft_engine::scene::splines::SplineSource;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, ProceduralCommand, SplineCommand};

use crate::app::ModelApp;
use crate::generator_ui::pick;
use crate::panels::{commit_edit, drag, set_name};
use crate::theme;

/// The 1-based control point chosen in the Properties of object `id`.
fn point_key(id: ObjectId) -> egui::Id {
    egui::Id::unique(("nurbs-point", id.0))
}

fn knot_key(id: ObjectId) -> egui::Id {
    egui::Id::unique(("nurbs-knot", id.0))
}

fn note(ui: &mut egui::Ui, text: String) {
    ui.label(RichText::new(text).color(theme::text_dim()).small());
}

pub fn fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, generator: &Generator) {
    let Generator::Nurbs { shape, surface, tolerance, trims } = generator else { return };
    let ((pu, pv), (nu, nv)) = (surface.degrees(), surface.counts());
    note(ui, crate::tlf!("Degree {u} by {v}, {nu} by {nv} control points", u = pu, v = pv, nu = nu, nv = nv));

    // Tolerance: how close the mesh stays to the exact surface.
    let mut tol = *tolerance;
    let (lo, hi) = nurbs_object::TOLERANCE_RANGE;
    let r = ui.horizontal(|ui| drag(ui, &mut tol, 0.0005, lo..=hi, tl!("Tolerance"))).inner;
    if r.changed() || r.drag_stopped() {
        let g = Generator::Nurbs { shape: *shape, surface: surface.clone(), tolerance: tol, trims: trims.clone() };
        let preview = g.clone();
        commit_edit(
            app,
            &r,
            |o| o.kind = ObjectKind::Generator { generator: preview },
            || Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g }),
            id,
        );
    }

    if let Some((index, v, r)) = point_fields(ui, id, surface.points(), surface.weights()) {
        let preview = nurbs_object::set_point(surface, index, glam::DVec3::new(v[0], v[1], v[2]), v[3]).ok();
        let (shape, tolerance, trims) = (*shape, *tolerance, trims.clone());
        commit_edit(
            app,
            &r,
            |o| {
                if let Some(surface) = preview {
                    o.kind = ObjectKind::Generator { generator: Generator::Nurbs { shape, surface, tolerance, trims } };
                }
            },
            || Command::Procedural(ProceduralCommand::SetNurbsPoint { id, index, position: [v[0], v[1], v[2]], weight: v[3] }),
            id,
        );
    }

    // Knot insertion: more control points, the same shape.
    let (mut along_v, mut at) = ui.data(|d| d.get_temp::<(bool, f32)>(knot_key(id))).unwrap_or((false, 0.5));
    let labels = [tl!("Along U"), tl!("Along V")];
    if let Some(i) = pick(ui, ("nurbs-knot-direction", id.0), tl!("Knot direction"), usize::from(along_v), &labels) {
        along_v = i == 1;
    }
    ui.horizontal(|ui| drag(ui, &mut at, 0.005, 0.01..=0.99, tl!("Knot position")));
    ui.data_mut(|d| d.insert_temp(knot_key(id), (along_v, at)));
    if ui.button(tl!("Insert Knot")).clicked() {
        let direction = if along_v { KnotDirection::V } else { KnotDirection::U };
        app.run(Command::Procedural(ProceduralCommand::InsertNurbsKnot { id, direction, at: f64::from(at) }));
    }
    // Rebuild: a plain B-spline surface of the chosen degree and point count through its points.
    let rebuild_key = egui::Id::unique(("nurbs-rebuild", id.0));
    let mut r = ui.data(|d| d.get_temp::<[u32; 4]>(rebuild_key)).unwrap_or([pu as u32, pv as u32, nu as u32, nv as u32]);
    let most = modelcraft_engine::scene::nurbs_object::MAX_REBUILD_POINTS as u32;
    let top = modelcraft_engine::scene::nurbs_object::MAX_DEGREE as u32;
    ui.horizontal(|ui| crate::sim_ui::count(ui, &mut r[0], 1..=top, tl!("Rebuild degree U")));
    ui.horizontal(|ui| crate::sim_ui::count(ui, &mut r[1], 1..=top, tl!("Rebuild degree V")));
    ui.horizontal(|ui| crate::sim_ui::count(ui, &mut r[2], 2..=most, tl!("Rebuild points U")));
    ui.horizontal(|ui| crate::sim_ui::count(ui, &mut r[3], 2..=most, tl!("Rebuild points V")));
    ui.data_mut(|d| d.insert_temp(rebuild_key, r));
    if ui.button(tl!("Rebuild Surface")).clicked() {
        let [degree_u, degree_v, count_u, count_v] = r.map(|x| x as usize);
        app.run(Command::Procedural(ProceduralCommand::RebuildNurbs { id, degree_u, degree_v, count_u, count_v }));
        ui.data_mut(|d| d.remove::<[u32; 4]>(rebuild_key));
    }
    // Blend to another selected NURBS object: a surface between an edge of each, tangent to both.
    if let Some(other) = other_nurbs(app, id) {
        let key = egui::Id::unique(("nurbs-blend", id.0));
        let (mut mine, mut theirs, mut tension) = ui.data(|d| d.get_temp::<(usize, usize, f32)>(key)).unwrap_or((0, 0, 1.0));
        let labels = [tl!("Nearest"), tl!("U start"), tl!("U end"), tl!("V start"), tl!("V end")];
        if let Some(i) = pick(ui, ("nurbs-blend-mine", id.0), tl!("This edge"), mine, &labels) {
            mine = i;
        }
        if let Some(i) = pick(ui, ("nurbs-blend-theirs", id.0), tl!("Other edge"), theirs, &labels) {
            theirs = i;
        }
        ui.horizontal(|ui| drag(ui, &mut tension, 0.01, 0.01..=10.0, tl!("Tension")));
        ui.data_mut(|d| d.insert_temp(key, (mine, theirs, tension)));
        if ui.button(tl!("Blend Surfaces")).clicked() {
            let edge = |i: usize| i.checked_sub(1).and_then(|k| SurfaceEdge::ALL.get(k).copied());
            app.run(Command::Procedural(ProceduralCommand::BlendNurbs {
                a: id,
                edge_a: edge(mine),
                b: other,
                edge_b: edge(theirs),
                tension: f64::from(tension),
            }));
        }
        // Fillet with the same other object: a rolling ball rounding where the two meet.
        let key = egui::Id::unique(("nurbs-fillet", id.0));
        let (mut radius, mut flip_a, mut flip_b, mut trim) =
            ui.data(|d| d.get_temp::<(f32, bool, bool, bool)>(key)).unwrap_or((default_radius(app, id, other) as f32, false, false, true));
        ui.horizontal(|ui| drag(ui, &mut radius, 0.01, 0.0001..=1000.0, tl!("Fillet radius")));
        ui.checkbox(&mut flip_a, tl!("Round on this surface's back"));
        ui.checkbox(&mut flip_b, tl!("Round on the other surface's back"));
        ui.checkbox(&mut trim, tl!("Trim both back to the fillet"));
        ui.data_mut(|d| d.insert_temp(key, (radius, flip_a, flip_b, trim)));
        if ui.button(tl!("Fillet Surfaces")).clicked() {
            app.run(Command::Procedural(ProceduralCommand::FilletNurbs { a: id, b: other, radius: f64::from(radius), flip_a, flip_b, trim }));
        }
    }
    // Trims: each one listed, with a button that removes it.
    if !trims.is_empty() {
        let mut remove = None;
        for (k, t) in trims.iter().enumerate() {
            ui.horizontal(|ui| {
                let n = k + 1;
                ui.label(if t.hole { crate::tlf!("Trim {n}: a hole", n = n) } else { crate::tlf!("Trim {n}: the outline kept", n = n) });
                if ui.button(crate::tlf!("Remove Trim {n}", n = n)).clicked() {
                    remove = Some(k);
                }
            });
        }
        if let Some(index) = remove {
            app.run(Command::Procedural(ProceduralCommand::RemoveTrim { id, index }));
        }
    }
    // With other surfaces selected too: join them all into one mesh without cracks.
    let surfaces: Vec<ObjectId> = app.selection.iter().copied().filter(|s| app.doc.scene.get(*s).is_some_and(|o| o.kind.makes_geometry())).collect();
    if surfaces.len() >= 2 && ui.button(tl!("Stitch Selected Surfaces")).clicked() {
        app.run(Command::Procedural(ProceduralCommand::StitchNurbs { ids: surfaces, gap: 0.0 }));
    }
    note(
        ui,
        tl!(
            "An exact curved surface, shown as a mesh within the tolerance. Pick a control point by number to move it or change its weight; a knot adds a row of points without changing the shape."
        ),
    );

    let e = app.doc.eval.evaluate(&app.doc.scene, id);
    ui.label(crate::tlf!("{count} faces", count = e.mesh.face_count()));
    for err in e.errors.iter().chain(&e.warnings) {
        note(ui, err.message.clone());
    }
}

/// The Control point picker and the chosen point's Point X/Y/Z and Point weight fields: the
/// point's index, its new values and the field that changed, when one did.
fn point_fields(ui: &mut egui::Ui, id: ObjectId, points: &[glam::DVec3], weights: &[f64]) -> Option<(usize, [f64; 4], egui::Response)> {
    let count = points.len().max(1) as u32;
    let mut chosen = ui.data(|d| d.get_temp::<u32>(point_key(id))).unwrap_or(1).clamp(1, count);
    ui.horizontal(|ui| {
        let name = tl!("Control point");
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(&mut chosen).speed(0.2).range(1..=count));
        set_name(ui, &r, name);
    });
    ui.data_mut(|d| d.insert_temp(point_key(id), chosen));
    let index = (chosen - 1) as usize;
    let (p, w) = (points.get(index)?, weights.get(index)?);
    let original = [p.x, p.y, p.z, *w];
    let mut shown = original.map(|v| v as f32);
    let names = [tl!("Point X"), tl!("Point Y"), tl!("Point Z"), tl!("Point weight")];
    let mut edited: Option<egui::Response> = None;
    for (k, name) in names.into_iter().enumerate() {
        let range = if k == 3 { 0.001..=1000.0 } else { -1e6..=1e6 };
        let r = ui.horizontal(|ui| drag(ui, &mut shown[k], 0.01, range, name)).inner;
        if r.changed() || r.drag_stopped() {
            edited = Some(r);
        }
    }
    // Only a field that changed takes the shown (single precision) number.
    let mut v = original;
    for k in 0..4 {
        if shown[k] != original[k] as f32 {
            v[k] = f64::from(shown[k]);
        }
    }
    edited.map(|r| (index, v, r))
}

/// The Properties section of a NURBS spline: its degree, tolerance, control points and knots.
pub fn curve_fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, curve: &NurbsCurve, tolerance: f32, tess: Tessellation) {
    let n = curve.points().len();
    note(ui, crate::tlf!("Degree {d}, {n} control points", d = curve.degree(), n = n));
    let spline = |c: NurbsCurve, t: f32| ObjectKind::Spline { source: SplineSource::Nurbs { curve: c, tolerance: t }, tess };

    let most = n.saturating_sub(1).clamp(1, modelcraft_engine::scene::nurbs_object::MAX_DEGREE) as u32;
    let mut degree = (curve.degree() as u32).clamp(1, most);
    let r = ui.horizontal(|ui| crate::sim_ui::count(ui, &mut degree, 1..=most, tl!("Degree"))).inner;
    if (r.changed() || r.drag_stopped()) && degree as usize != curve.degree() {
        let preview = nurbs_object::curve_with_degree(curve, degree as usize).ok();
        commit_edit(
            app,
            &r,
            |o| {
                if let Some(c) = preview {
                    o.kind = spline(c, tolerance);
                }
            },
            || Command::Spline(SplineCommand::SetNurbsDegree { id, degree: degree as usize }),
            id,
        );
    }

    let mut tol = tolerance;
    let (lo, hi) = nurbs_object::TOLERANCE_RANGE;
    let r = ui.horizontal(|ui| drag(ui, &mut tol, 0.0005, lo..=hi, tl!("Tolerance"))).inner;
    if r.changed() || r.drag_stopped() {
        let preview = spline(curve.clone(), tol);
        commit_edit(app, &r, |o| o.kind = preview, || Command::Spline(SplineCommand::SetNurbsTolerance { id, tolerance: tol }), id);
    }

    if let Some((index, v, r)) = point_fields(ui, id, curve.points(), curve.weights()) {
        let preview = nurbs_object::curve_set_point(curve, index, glam::DVec3::new(v[0], v[1], v[2]), v[3]).ok();
        commit_edit(
            app,
            &r,
            |o| {
                if let Some(c) = preview {
                    o.kind = spline(c, tolerance);
                }
            },
            || Command::Spline(SplineCommand::SetNurbsPoint { id, index, position: [v[0], v[1], v[2]], weight: v[3] }),
            id,
        );
    }

    let mut at = ui.data(|d| d.get_temp::<(bool, f32)>(knot_key(id))).map_or(0.5, |k| k.1);
    ui.horizontal(|ui| drag(ui, &mut at, 0.005, 0.01..=0.99, tl!("Knot position")));
    ui.data_mut(|d| d.insert_temp(knot_key(id), (false, at)));
    if ui.button(tl!("Insert Knot")).clicked() {
        app.run(Command::Spline(SplineCommand::InsertNurbsKnot { id, at: f64::from(at) }));
    }
    note(
        ui,
        tl!(
            "An exact curve, drawn and used by generators within the tolerance. Pick a control point by number to move it or change its weight; a knot adds a point without changing the shape. Make Spline Editable turns it into ordinary points."
        ),
    );
}

/// The control nets of the selected NURBS objects and splines: lines between neighbouring control
/// points.
pub fn net_lines(app: &ModelApp) -> Vec<([f32; 3], [f32; 3], [f32; 4])> {
    let color = [0.95, 0.75, 0.35, 0.9];
    let mut out = Vec::new();
    let mut budget = 200_000usize;
    for id in app.selection.iter().copied() {
        let Some(o) = app.doc.scene.get(id) else { continue };
        if let ObjectKind::Spline { source: SplineSource::Nurbs { curve, .. }, .. } = &o.kind {
            if app.doc.scene.visible(id) {
                let w = app.doc.scene.world_matrix(id);
                for pair in curve.points().windows(2).take(budget) {
                    budget -= 1;
                    out.push((w.transform_point3(pair[0].as_vec3()).to_array(), w.transform_point3(pair[1].as_vec3()).to_array(), color));
                }
            }
            continue;
        }
        let ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } = &o.kind else { continue };
        if !app.doc.scene.visible(id) {
            continue;
        }
        let w = app.doc.scene.world_matrix(id);
        let (nu, nv) = surface.counts();
        let at = |i: usize, j: usize| surface.points().get(i * nv + j).map(|p| w.transform_point3(p.as_vec3()).to_array());
        for i in 0..nu {
            for j in 0..nv {
                for (a, b) in [((i, j), (i + 1, j)), ((i, j), (i, j + 1))] {
                    if budget == 0 {
                        return out;
                    }
                    if b.0 < nu
                        && b.1 < nv
                        && let (Some(p), Some(q)) = (at(a.0, a.1), at(b.0, b.1))
                    {
                        budget -= 1;
                        out.push((p, q, color));
                    }
                }
            }
        }
    }
    out
}

/// Another selected NURBS object than `id` (the last selected first).
fn other_nurbs(app: &ModelApp, id: ObjectId) -> Option<ObjectId> {
    app.selection.iter().rev().copied().find(|o| *o != id && is_nurbs(app, *o))
}

fn is_nurbs(app: &ModelApp, id: ObjectId) -> bool {
    app.doc.scene.get(id).is_some_and(|o| matches!(o.kind, ObjectKind::Generator { generator: Generator::Nurbs { .. } }))
}

/// NURBS actions for the menus and the command palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NurbsAction {
    /// A surface between the two selected NURBS objects' nearest edges, tangent to both.
    Blend,
    /// A rolling-ball fillet where the two selected NURBS objects meet, both trimmed back to it.
    Fillet,
}

impl NurbsAction {
    pub const ALL: [NurbsAction; 2] = [NurbsAction::Blend, NurbsAction::Fillet];

    pub fn label(self) -> String {
        match self {
            NurbsAction::Blend => tl!("Blend NURBS Surfaces"),
            NurbsAction::Fillet => tl!("Fillet NURBS Surfaces"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            NurbsAction::Blend => "nurbs.blend",
            NurbsAction::Fillet => "nurbs.fillet",
        }
    }
}

pub fn act(app: &mut ModelApp, a: NurbsAction) {
    match a {
        NurbsAction::Blend => {
            let picked: Vec<ObjectId> = app.selection.iter().copied().filter(|o| is_nurbs(app, *o)).collect();
            match picked.as_slice() {
                [.., first, second] => {
                    let (a, b) = (*first, *second);
                    app.run(Command::Procedural(ProceduralCommand::BlendNurbs { a, edge_a: None, b, edge_b: None, tension: 1.0 }));
                }
                _ => app.status = tl!("Select two NURBS objects to blend between"),
            }
        }
        NurbsAction::Fillet => {
            let picked: Vec<ObjectId> = app.selection.iter().copied().filter(|o| is_nurbs(app, *o)).collect();
            match picked.as_slice() {
                [.., first, second] => {
                    let (a, b) = (*first, *second);
                    let radius = default_radius(app, a, b);
                    app.run(Command::Procedural(ProceduralCommand::FilletNurbs { a, b, radius, flip_a: false, flip_b: false, trim: true }));
                }
                _ => app.status = tl!("Select two NURBS objects that meet to fillet between"),
            }
        }
    }
}

/// A fillet radius in scale with two NURBS objects: a tenth of the smaller one's control-point
/// extent, as placed.
fn default_radius(app: &ModelApp, a: ObjectId, b: ObjectId) -> f64 {
    let extent = |id: ObjectId| -> Option<f64> {
        let o = app.doc.scene.get(id)?;
        let ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } = &o.kind else { return None };
        let m = app.doc.scene.world_matrix(id).as_dmat4();
        let mut lo = glam::DVec3::splat(f64::INFINITY);
        let mut hi = glam::DVec3::splat(f64::NEG_INFINITY);
        for p in surface.points() {
            let q = m.transform_point3(*p);
            (lo, hi) = (lo.min(q), hi.max(q));
        }
        let size = (hi - lo).max_element();
        (size.is_finite() && size > 0.0).then_some(size)
    };
    match (extent(a), extent(b)) {
        (Some(x), Some(y)) => 0.1 * x.min(y),
        _ => 0.1,
    }
}
