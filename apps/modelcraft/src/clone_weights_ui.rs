//! The weight map of a clone modifier in Properties: type the clone numbers ("0-4, 7, 10-20:2"),
//! choose a weight and set it, or let the modifier act on every clone again. Each change is one
//! `set_clone_modifier` command, so one undo step. A clone selection is a map of ones and zeros.

use std::sync::Arc;

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::clone::Modifier;
use modelcraft_engine::clone::modifier::{parse_indices, set_weights};
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// What the section keeps between frames (the text being typed and the weight to set).
#[derive(Clone, Debug)]
struct Draft {
    text: String,
    weight: f32,
}

/// How many clones the generator holding modifier `id` makes now.
fn clone_count(app: &mut ModelApp, id: ObjectId) -> usize {
    let Some(parent) = app.doc.scene.get(id).and_then(|o| o.parent) else { return 0 };
    app.doc.eval.evaluate(&app.doc.scene, parent).instances.map_or(0, |i| i.clones.len())
}

pub fn section(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, modifier: &Modifier, target: Option<ObjectId>) {
    egui::CollapsingHeader::new(tl!("Clone weights")).id_salt(("clone-weights", id.0)).default_open(modifier.weights.is_some()).show(ui, |ui| {
        let key = egui::Id::unique(("clone-weights-draft", id.0));
        let mut draft = ui.data_mut(|d| d.get_temp::<Draft>(key)).unwrap_or(Draft { text: String::new(), weight: 1.0 });
        let count = clone_count(app, id);
        ui.horizontal(|ui| {
            let name = tl!("Clone numbers");
            ui.label(name.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut draft.text).hint_text("0-4, 7, 10-20:2").desired_width(160.0));
            set_name(ui, &r, name);
        });
        ui.horizontal(|ui| {
            let name = tl!("Weight");
            ui.label(name.clone());
            let r = ui.add(egui::DragValue::new(&mut draft.weight).speed(0.01).range(0.0..=1.0));
            set_name(ui, &r, name);
        });
        let parsed = parse_indices(&draft.text, count);
        let mut run: Option<Option<Vec<f32>>> = None;
        ui.horizontal(|ui| {
            let set_label = tl!("Set Weight");
            let r = ui.add_enabled(parsed.as_ref().is_ok_and(|v| !v.is_empty()), egui::Button::new(set_label.clone()));
            set_name(ui, &r, set_label);
            if r.clicked()
                && let Ok(indices) = &parsed
            {
                run = Some(Some(set_weights(modifier.weights.as_deref().map(Vec::as_slice), indices, draft.weight, count)));
            }
            let all_label = tl!("Use Every Clone");
            let r = ui.add_enabled(modifier.weights.is_some(), egui::Button::new(all_label.clone()));
            set_name(ui, &r, all_label);
            if r.clicked() {
                run = Some(None);
            }
        });
        let note = match (&parsed, &modifier.weights) {
            (Err(e), _) => e.clone(),
            (Ok(_), None) => crate::tlf!("Acts on every clone ({count} now).", count = count),
            (Ok(_), Some(w)) => {
                let on = w.iter().take(count).filter(|v| **v > 0.0).count();
                crate::tlf!("Acts on {on} of {count} clones, by their weights.", on = on, count = count)
            }
        };
        ui.label(RichText::new(note).color(theme::text_dim()).small());
        ui.data_mut(|d| d.insert_temp(key, draft));
        if let Some(weights) = run {
            let m = Modifier { weights: weights.map(Arc::new), ..modifier.clone() };
            app.run(Command::SetCloneModifier { id, modifier: m, target });
        }
    });
}
