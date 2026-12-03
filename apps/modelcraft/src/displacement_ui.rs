//! The Displacement block of a material in the Properties panel: whether renders move the
//! surface by the material's height map, how far, the height that stays put, and how finely the
//! surface is split (most halvings and the edge length in pixels it aims for). Renders only; the
//! viewport shows the plain mesh.

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::scene::displacement::{EDGE_PIXELS_RANGE, MAX_LEVEL, MAX_SCALE};
use modelcraft_engine::scene::{Material, Object, ObjectId};

use crate::app::ModelApp;
use crate::panels::{commit_edit, set_name};
use crate::theme;

pub fn rows(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    ui.label(RichText::new(tl!("Displacement")).strong());
    let mut m = obj.material.clone();
    let r = ui.checkbox(&mut m.displacement.on, tl!("Displace at render time"));
    if r.changed() {
        app.run(Command::SetMaterial { id, material: m });
    }
    ui.label(RichText::new(tl!("Moves the surface by the material's height map: a linked material's or the painted height.")).small().color(theme::text_dim()));
    let on = obj.material.displacement.on;
    ui.add_enabled_ui(on, |ui| {
        type Field = fn(&mut Material) -> &mut f32;
        let numbers: [(String, Field, f64, std::ops::RangeInclusive<f32>, usize); 3] = [
            (tl!("Displacement height"), |m| &mut m.displacement.scale, 0.005, -MAX_SCALE..=MAX_SCALE, 4),
            (tl!("Neutral height"), |m| &mut m.displacement.midlevel, 0.01, 0.0..=1.0, 3),
            (tl!("Edge length in pixels"), |m| &mut m.displacement.edge_pixels, 0.1, EDGE_PIXELS_RANGE.0..=EDGE_PIXELS_RANGE.1, 2),
        ];
        for (name, field, speed, range, decimals) in numbers {
            let mut m = obj.material.clone();
            ui.horizontal(|ui| {
                ui.label(name.clone());
                let r = ui.add(egui::DragValue::new(field(&mut m)).speed(speed).max_decimals(decimals).range(range));
                set_name(ui, &r, name);
                let mm = m.clone();
                commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
            });
        }
        let mut m = obj.material.clone();
        ui.horizontal(|ui| {
            let name = tl!("Subdivision limit");
            ui.label(name.clone());
            // One step per key press: the number of times an edge may be halved.
            let r = ui.add(egui::DragValue::new(&mut m.displacement.max_level).speed(1.0).range(0..=MAX_LEVEL));
            set_name(ui, &r, name);
            let mm = m.clone();
            commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
        });
    });
}
