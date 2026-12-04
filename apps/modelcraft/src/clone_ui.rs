//! The Properties section of a clone generator: its layout, counts, offsets, seed and target.
//! Every field has an accessible name; layout and axis are combo boxes, so they work from the
//! keyboard like the rest of the panel.

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::clone::{Axis, KINDS, Layout, MAX_CLONES, PieceGroup};
use modelcraft_engine::scene::{Cloner, ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::panels::{KeyPaths, commit_edit, drag_k, set_name, vec3_row_k};
use crate::theme;

/// The label of a layout (our own names, `docs/feature-names.md`).
pub fn layout_label(kind: &str) -> String {
    match kind {
        "linear" => tl!("Linear"),
        "radial" => tl!("Radial"),
        "grid" => tl!("Grid"),
        "honeycomb" => tl!("Honeycomb"),
        "scatter" => tl!("Scatter"),
        "surface" => tl!("Surface"),
        "vertices" => tl!("Vertices"),
        "spline" => tl!("Along a Spline"),
        "pieces" => tl!("Pieces"),
        _ => kind.to_string(),
    }
}

fn group_label(g: PieceGroup) -> String {
    match g {
        PieceGroup::Piece => tl!("Each piece (letter)"),
        PieceGroup::Word => tl!("Words"),
        PieceGroup::Line => tl!("Lines"),
    }
}

fn axis_label(a: Axis) -> String {
    match a {
        Axis::X => tl!("X axis"),
        Axis::Y => tl!("Y axis"),
        Axis::Z => tl!("Z axis"),
    }
}

/// An integer field with an accessible name.
fn count(ui: &mut egui::Ui, v: &mut u32, name: String) -> egui::Response {
    crate::key_marker::marker(ui, "cloner.count", &name);
    ui.label(name.clone());
    let r = ui.add(egui::DragValue::new(v).speed(0.2).range(1..=MAX_CLONES as u32));
    set_name(ui, &r, name);
    r
}

pub fn fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, cloner: Cloner, target: Option<ObjectId>) {
    let mut q = cloner;
    let mut t = target;
    let mut drags: Vec<egui::Response> = Vec::new();
    // Direct changes (combos, checkboxes) commit at once; drags commit when released.
    let mut discrete = false;

    ui.horizontal(|ui| {
        ui.label(tl!("Layout"));
        let before = q.kind();
        let picked_before = discrete;
        let r = egui::ComboBox::from_id_salt(("clone-layout", id.0)).selected_text(layout_label(before)).show_ui(ui, |ui| {
            for k in KINDS {
                if ui.selectable_label(before == *k, layout_label(k)).clicked() && before != *k {
                    q.layout = Layout::default_of(k).unwrap_or(q.layout);
                    discrete = true;
                }
            }
        });
        set_name(ui, &r.response, tl!("Layout"));
        if discrete && !picked_before {
            r.response.request_focus();
        }
    });

    match &mut q.layout {
        Layout::Linear { count: n, offset, rotation, scale } => {
            ui.horizontal(|ui| drags.push(count(ui, n, tl!("Clone count"))));
            drags.extend(vec3_row_k(ui, &tl!("Offset"), KeyPaths::Index("cloner.offset"), offset, 0.01));
            drags.extend(vec3_row_k(ui, &tl!("Turn per clone"), KeyPaths::Index("cloner.rotation"), rotation, 0.5));
            drags.extend(vec3_row_k(ui, &tl!("Grow per clone"), KeyPaths::Index("cloner.scale"), scale, 0.01));
        }
        Layout::Radial { count: n, radius, axis, start, end, align } => {
            ui.horizontal(|ui| drags.push(count(ui, n, tl!("Clone count"))));
            ui.horizontal(|ui| drags.push(drag_k(ui, "cloner.radius", radius, 0.01, 0.0..=100_000.0, tl!("Radius"))));
            ui.horizontal(|ui| {
                drags.push(drag_k(ui, "cloner.start", start, 0.5, -36_000.0..=36_000.0, tl!("Start angle")));
                drags.push(drag_k(ui, "cloner.end", end, 0.5, -36_000.0..=36_000.0, tl!("End angle")));
            });
            ui.horizontal(|ui| {
                ui.label(tl!("Axis"));
                let picked_before = discrete;
                let r = egui::ComboBox::from_id_salt(("clone-axis", id.0)).selected_text(axis_label(*axis)).show_ui(ui, |ui| {
                    for a in [Axis::X, Axis::Y, Axis::Z] {
                        if ui.selectable_label(*axis == a, axis_label(a)).clicked() && *axis != a {
                            *axis = a;
                            discrete = true;
                        }
                    }
                });
                set_name(ui, &r.response, tl!("Axis"));
                if discrete && !picked_before {
                    r.response.request_focus();
                }
            });
            let r = ui.checkbox(align, tl!("Face outwards"));
            discrete |= r.changed();
        }
        Layout::Grid { count: n, spacing } => {
            ui.horizontal(|ui| {
                for (axis, v) in ["X", "Y", "Z"].iter().zip(n.iter_mut()) {
                    drags.push(count(ui, v, crate::tlf!("Count {axis}", axis = axis)));
                }
            });
            drags.extend(vec3_row_k(ui, &tl!("Spacing"), KeyPaths::Index("cloner.spacing"), spacing, 0.01));
        }
        Layout::Honeycomb { count: n, spacing, axis } => {
            ui.horizontal(|ui| {
                drags.push(count(ui, &mut n[0], tl!("Count across")));
                drags.push(count(ui, &mut n[1], tl!("Rows")));
            });
            ui.horizontal(|ui| drags.push(drag_k(ui, "cloner.spacing", spacing, 0.01, -100_000.0..=100_000.0, tl!("Spacing"))));
            ui.horizontal(|ui| {
                ui.label(tl!("Across axis"));
                let picked_before = discrete;
                let r = egui::ComboBox::from_id_salt(("clone-honey-axis", id.0)).selected_text(axis_label(*axis)).show_ui(ui, |ui| {
                    for a in [Axis::X, Axis::Y, Axis::Z] {
                        if ui.selectable_label(*axis == a, axis_label(a)).clicked() && *axis != a {
                            *axis = a;
                            discrete = true;
                        }
                    }
                });
                set_name(ui, &r.response, tl!("Across axis"));
                if discrete && !picked_before {
                    r.response.request_focus();
                }
            });
        }
        Layout::Scatter { count: n, extent } => {
            ui.horizontal(|ui| drags.push(count(ui, n, tl!("Clone count"))));
            drags.extend(vec3_row_k(ui, &tl!("Box size"), KeyPaths::Index("cloner.extent"), extent, 0.01));
        }
        Layout::Surface { count: n, align } => {
            ui.horizontal(|ui| drags.push(count(ui, n, tl!("Clone count"))));
            let r = ui.checkbox(align, tl!("Stand on surface"));
            discrete |= r.changed();
        }
        Layout::Vertices { align } => {
            let r = ui.checkbox(align, tl!("Follow vertex normal"));
            discrete |= r.changed();
        }
        Layout::Pieces { by } => {
            ui.horizontal(|ui| {
                ui.label(tl!("Move by"));
                let picked_before = discrete;
                let r = egui::ComboBox::from_id_salt(("clone-pieces-by", id.0)).selected_text(group_label(*by)).show_ui(ui, |ui| {
                    for g in PieceGroup::ALL {
                        if ui.selectable_label(*by == g, group_label(g)).clicked() && *by != g {
                            *by = g;
                            discrete = true;
                        }
                    }
                });
                set_name(ui, &r.response, tl!("Move by"));
                if discrete && !picked_before {
                    r.response.request_focus();
                }
            });
            ui.label(
                RichText::new(tl!(
                    "Each piece of the source (a text's letters, a fracture's pieces) is one clone, moved by the clone modifiers about its own centre."
                ))
                .color(theme::text_dim())
                .small(),
            );
        }
        Layout::Spline { count: n, start, end, align } => {
            ui.horizontal(|ui| drags.push(count(ui, n, tl!("Clone count"))));
            ui.horizontal(|ui| {
                drags.push(drag_k(ui, "cloner.start", start, 0.005, 0.0..=1.0, tl!("Start along the spline")));
                drags.push(drag_k(ui, "cloner.end", end, 0.005, 0.0..=1.0, tl!("End along the spline")));
            });
            let r = ui.checkbox(align, tl!("Turn along the curve"));
            discrete |= r.changed();
        }
    }

    if q.layout.is_random() {
        ui.horizontal(|ui| {
            ui.label(tl!("Seed"));
            let r = ui.add(egui::DragValue::new(&mut q.seed).speed(0.2));
            set_name(ui, &r, tl!("Seed"));
            drags.push(r);
        });
    }

    if q.layout.needs_spline() != cloner.layout.needs_spline() {
        // A mesh target does not suit a spline path, nor the other way round.
        t = None;
    }
    if q.layout.needs_target() {
        let candidates: Vec<(ObjectId, String)> = app
            .doc
            .scene
            .objects()
            .iter()
            .filter(|o| {
                let fits = if q.layout.needs_spline() { matches!(o.kind, ObjectKind::Spline { .. }) } else { o.kind.makes_geometry() };
                o.id != id && fits && !app.doc.scene.subtree(id).contains(&o.id)
            })
            .map(|o| (o.id, o.name.clone()))
            .collect();
        let shown = t.and_then(|x| candidates.iter().find(|(i, _)| *i == x)).map_or_else(|| tl!("None"), |(_, n)| n.clone());
        ui.horizontal(|ui| {
            ui.label(tl!("Target object"));
            let picked_before = discrete;
            let r = egui::ComboBox::from_id_salt(("clone-target", id.0)).selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(t.is_none(), tl!("None")).clicked() && t.is_some() {
                    t = None;
                    discrete = true;
                }
                for (cid, name) in &candidates {
                    if ui.selectable_label(t == Some(*cid), name).clicked() && t != Some(*cid) {
                        t = Some(*cid);
                        discrete = true;
                    }
                }
            });
            set_name(ui, &r.response, tl!("Target object"));
            if discrete && !picked_before {
                r.response.request_focus();
            }
            let choices: Vec<ObjectId> = candidates.iter().map(|(c, _)| *c).collect();
            if let Some(v) = crate::link_field::actions(app, ui, &format!("cloner-target-{}", id.0), &tl!("Target object"), t, &choices) {
                t = v;
                discrete = true;
            }
        });
    }

    // Commit: a combo or checkbox change at once, number fields as one undo step per edit.
    let changed = q != cloner || t != target;
    if changed && discrete {
        app.run(Command::SetCloner { id, cloner: q, target: t });
    } else if let Some(r) = drags.iter().find(|r| r.changed() || r.drag_stopped()) {
        commit_edit(app, r, |o| o.kind = ObjectKind::Cloner { cloner: q, target: t }, || Command::SetCloner { id, cloner: q, target: t }, id);
    }

    // What came out.
    let e = app.doc.eval.evaluate(&app.doc.scene, id);
    if let Some(inst) = &e.instances {
        ui.label(crate::tlf!("{count} clones of one mesh", count = inst.clones.len()));
    } else if let Layout::Pieces { by } = q.layout
        && let Some(src) = app.doc.scene.generator_input(id)
    {
        let m = app.doc.eval.evaluate(&app.doc.scene, src).mesh;
        ui.label(crate::tlf!("{count} pieces moved", count = modelcraft_engine::clone::piece_groups(&m, by).len()));
    }
    for err in &e.errors {
        ui.label(RichText::new(&err.message).color(theme::text_dim()).small());
    }
    ui.label(
        RichText::new(crate::tlf!(
            "Up to {max} clones. The first object inside this generator that makes geometry (a mesh, smooth cage or generator) is the source; any other object inside it is drawn as it is.",
            max = MAX_CLONES
        ))
        .color(theme::text_dim())
        .small(),
    );
}
