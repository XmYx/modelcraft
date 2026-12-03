//! The Properties section of the procedural generators (connect, thicken, reduce, boolean,
//! fracture, text), and
//! their menu labels. Every control has an accessible name; the pickers are combo
//! boxes, so they work from the keyboard.

use egui::RichText;
use modelcraft_engine::ops::boolean::{BoolOp, OPS};
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, ProceduralCommand};

use crate::app::ModelApp;
use crate::generator_ui::pick;
use crate::panels::{commit_edit, drag, set_name};
use crate::theme;

pub fn generator_label(kind: &str) -> String {
    match kind {
        "connect" => tl!("Connect"),
        "thicken" => tl!("Thicken"),
        "reduce" => tl!("Reduce"),
        "boolean" => tl!("Boolean"),
        "fracture" => tl!("Fracture"),
        "text" => tl!("Text"),
        "metaballs" => tl!("Metaballs"),
        "volume" => tl!("Volume"),
        "wireframe" => tl!("Wireframe"),
        "nurbs_sphere" => tl!("NURBS Sphere"),
        "nurbs_cylinder" => tl!("NURBS Cylinder"),
        "nurbs_torus" => tl!("NURBS Torus"),
        "nurbs_patch" => tl!("NURBS Patch"),
        _ => kind.to_string(),
    }
}

fn direction_label(d: &str) -> String {
    match d {
        "both" => tl!("Both sides"),
        "outward" => tl!("Outward"),
        "inward" => tl!("Inward"),
        _ => d.to_string(),
    }
}

fn op_label(o: &str) -> String {
    match o {
        "union" => tl!("Union"),
        "subtract" => tl!("Subtract"),
        "intersect" => tl!("Intersect"),
        _ => o.to_string(),
    }
}

fn note(ui: &mut egui::Ui, text: String) {
    ui.label(RichText::new(text).color(theme::text_dim()).small());
}

pub fn fields(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, generator: &Generator) {
    if matches!(generator, Generator::Nurbs { .. }) {
        crate::nurbs_ui::fields(app, ui, id, generator);
        return;
    }
    let mut q = generator.clone();
    let mut drags: Vec<egui::Response> = Vec::new();
    let mut discrete = false;
    let mut text_edit: Option<egui::Response> = None;
    match &mut q {
        Generator::Connect { weld } => {
            ui.horizontal(|ui| drags.push(drag(ui, weld, 0.001, 0.0..=1000.0, tl!("Join distance"))));
            note(ui, tl!("Joins every mesh inside into one mesh. A join distance merges points that lie closer than that."));
        }
        Generator::Thicken { amount, direction } => {
            ui.horizontal(|ui| drags.push(drag(ui, amount, 0.005, 0.00001..=100_000.0, tl!("Thickness"))));
            let names = modelcraft_engine::ops::thicken::DIRECTIONS;
            let labels: Vec<String> = names.iter().map(|d| direction_label(d)).collect();
            let cur = names.iter().position(|d| *d == direction.name()).unwrap_or(0);
            if let Some(i) = pick(ui, ("thicken-direction", id.0), tl!("Grow"), cur, &labels)
                && let Some(d) = names.get(i).and_then(|n| modelcraft_engine::ops::thicken::Direction::from_name(n))
            {
                *direction = d;
                discrete = true;
            }
            note(ui, tl!("Gives the first mesh inside a wall. An open sheet becomes a closed solid."));
        }
        Generator::Reduce { ratio } => {
            ui.horizontal(|ui| drags.push(drag(ui, ratio, 0.005, 0.0..=1.0, tl!("Keep"))));
            note(ui, tl!("Keeps about this share of the triangles of the first mesh inside, and follows it when it changes."));
        }
        Generator::Boolean { op } => {
            let labels: Vec<String> = OPS.iter().map(|o| op_label(o)).collect();
            let cur = OPS.iter().position(|o| *o == op.name()).unwrap_or(0);
            if let Some(i) = pick(ui, ("boolean-op", id.0), tl!("Operation"), cur, &labels)
                && let Some(o) = OPS.get(i).and_then(|n| BoolOp::from_name(n))
            {
                *op = o;
                discrete = true;
            }
            note(
                ui,
                tl!(
                    "Combines the first mesh inside with each of the others. An open sheet cuts: Subtract removes the side its normals point to; an open first mesh is trimmed. Move one and the result follows."
                ),
            );
        }
        Generator::Fracture { pieces, seed, gap, from_points } => {
            discrete |= ui.checkbox(from_points, tl!("Seed at the points of the second object inside")).changed();
            ui.horizontal(|ui| {
                let name = tl!("Pieces");
                ui.label(name.clone());
                let r = ui.add(egui::DragValue::new(pieces).speed(0.2).range(1..=modelcraft_engine::ops::fracture::MAX_PIECES));
                set_name(ui, &r, name);
                drags.push(r);
            });
            ui.horizontal(|ui| drags.push(drag(ui, gap, 0.002, 0.0..=1000.0, tl!("Gap"))));
            ui.horizontal(|ui| {
                let name = tl!("Seed");
                ui.label(name.clone());
                let r = ui.add(egui::DragValue::new(seed).speed(0.2));
                set_name(ui, &r, name);
                drags.push(r);
            });
            note(
                ui,
                tl!(
                    "Breaks the first mesh inside into closed pieces around random points in it (or the points of the second object inside), each piece its own patch. The mesh must be closed. Split into Piece Objects makes each piece an object of its own."
                ),
            );
            let action = crate::actions::Action::Proc(crate::proc_ui::ProcAction::SplitPieces);
            if ui.button(action.label()).clicked() {
                app.act(&ui.ctx().clone(), action);
            }
        }
        Generator::Text { text, font, size, depth, letter_spacing, line_spacing, align, bevel } => {
            ui.label(tl!("Text"));
            let r =
                ui.add(egui::TextEdit::multiline(text).desired_rows(2).desired_width(f32::INFINITY).char_limit(modelcraft_engine::scene::generator::MAX_TEXT));
            crate::panels::set_name(ui, &r, tl!("Text"));
            text_edit = Some(r);
            if let Some(f) = crate::text_ui::pick_font(ui, id, font) {
                *font = f;
                discrete = true;
            }
            ui.horizontal(|ui| drags.push(drag(ui, size, 0.01, 0.001..=10_000.0, tl!("Size"))));
            ui.horizontal(|ui| drags.push(drag(ui, depth, 0.005, 0.0001..=10_000.0, tl!("Depth"))));
            ui.horizontal(|ui| drags.push(drag(ui, letter_spacing, 0.005, -10_000.0..=10_000.0, tl!("Letter spacing"))));
            ui.horizontal(|ui| drags.push(drag(ui, line_spacing, 0.01, 0.0..=100.0, tl!("Line spacing"))));
            let labels = [tl!("Left"), tl!("Centre"), tl!("Right")];
            let all = modelcraft_engine::scene::generator::TextAlign::ALL;
            let cur = all.iter().position(|a| a == align).unwrap_or(0);
            if let Some(i) = pick(ui, ("text-align", id.0), tl!("Align"), cur, &labels)
                && let Some(a) = all.get(i)
            {
                *align = *a;
                discrete = true;
            }
            discrete |= crate::bevel_ui::fields(ui, id, bevel, &mut drags, true);
            note(
                ui,
                tl!(
                    "Solid letters, one patch per letter. The text previews while you type and becomes one undo step when the box loses focus. A bevel width above 0 cuts the edges of the letters' faces; it is narrowed on letters too thin for it."
                ),
            );
        }
        Generator::Metaballs { threshold, cell } => {
            ui.horizontal(|ui| drags.push(drag(ui, threshold, 0.005, 0.01..=0.99, tl!("Threshold"))));
            ui.horizontal(|ui| drags.push(drag(ui, cell, 0.002, 0.0..=1e4, tl!("Grid cell"))));
            note(
                ui,
                tl!(
                    "Each mesh inside is a ball the size of its bounds; nearby balls flow together. A lower threshold makes fatter blobs. A grid cell of 0 picks one from the size."
                ),
            );
        }
        Generator::Volume { blend, smooth, cell } => {
            let names = [tl!("Add"), tl!("Subtract"), tl!("Intersect")];
            let all = [
                modelcraft_engine::ops::implicit::Blend::Union,
                modelcraft_engine::ops::implicit::Blend::Subtract,
                modelcraft_engine::ops::implicit::Blend::Intersect,
            ];
            let cur = all.iter().position(|b| b == blend).unwrap_or(0);
            if let Some(i) = pick(ui, ("volume-blend", id.0), tl!("The others"), cur, &names)
                && let Some(b) = all.get(i)
            {
                *blend = *b;
                discrete = true;
            }
            ui.horizontal(|ui| drags.push(drag(ui, smooth, 0.005, 0.0..=1e4, tl!("Smooth join"))));
            ui.horizontal(|ui| drags.push(drag(ui, cell, 0.002, 0.0..=1e4, tl!("Grid cell"))));
            note(
                ui,
                tl!(
                    "The meshes inside as solids: the first, with the others added, cut away or kept where they overlap, joined with a rounded seam. The meshes must be closed."
                ),
            );
        }
        Generator::Wireframe { atom_radius, bond_radius, sides, atoms, bonds } => {
            discrete |= ui.checkbox(atoms, tl!("Atoms")).changed();
            ui.horizontal(|ui| drags.push(drag(ui, atom_radius, 0.002, 0.0..=1e4, tl!("Atom radius"))));
            discrete |= ui.checkbox(bonds, tl!("Bonds")).changed();
            ui.horizontal(|ui| drags.push(drag(ui, bond_radius, 0.001, 0.0..=1e4, tl!("Bond radius"))));
            let max = modelcraft_engine::ops::wireframe::MAX_SIDES;
            let min = modelcraft_engine::ops::wireframe::MIN_SIDES;
            ui.horizontal(|ui| drags.push(crate::sim_ui::count(ui, sides, min..=max, tl!("Sides"))));
            note(
                ui,
                tl!(
                    "A ball on every point of the first mesh inside and a tube along every edge. Balls and tubes are separate patches, so each can have its own material."
                ),
            );
        }
        // Handed to `nurbs_ui::fields` above.
        Generator::Nurbs { .. } => {}
    }
    if let Some(r) = text_edit.as_ref().filter(|r| r.changed() || r.lost_focus()) {
        // The text previews while typing and becomes one undo step when the box loses focus.
        if r.changed() {
            if app.prop_snapshot.is_none() {
                app.prop_snapshot = Some(Box::new(app.doc.scene.clone()));
            }
            if let Ok(o) = app.doc.scene.edit(id) {
                o.kind = ObjectKind::Generator { generator: q.clone() };
            }
        } else if let Some(snapshot) = app.prop_snapshot.take() {
            app.doc.scene = *snapshot;
            app.run(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: q.clone() }));
        }
    } else if q != *generator && discrete {
        app.run(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: q }));
    } else if let Some(r) = drags.iter().find(|r| r.changed() || r.drag_stopped()) {
        let g = q.clone();
        commit_edit(
            app,
            r,
            |o| o.kind = ObjectKind::Generator { generator: g.clone() },
            || Command::Procedural(ProceduralCommand::SetGenerator { id, generator: q.clone() }),
            id,
        );
    }
    let e = app.doc.eval.evaluate(&app.doc.scene, id);
    ui.label(crate::tlf!("{count} faces", count = e.mesh.face_count()));
    for err in e.errors.iter().chain(&e.warnings) {
        note(ui, err.message.clone());
    }
}
