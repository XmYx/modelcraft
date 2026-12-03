//! The rendered layers of a material in the Properties panel: emission, coat, sheen,
//! transmission, index of refraction, the tint light takes inside (colour and distance), and
//! subsurface scattering (how much light goes in, its colour, how far it travels by colour and
//! which way it scatters). The Render View and `modelcraft-cli render` show them; the viewport
//! shows the base colour, metallic and roughness only.

use modelcraft_engine::Command;
use modelcraft_engine::scene::{Material, Object, ObjectId};

use crate::app::ModelApp;
use crate::panels::{commit_edit, drag_k, set_name};

type Field = fn(&mut Material) -> &mut f32;

pub fn rows(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    let sliders: [(&str, String, Field, std::ops::RangeInclusive<f32>); 7] = [
        ("material.coat", tl!("Coat"), |m| &mut m.coat, 0.0..=1.0),
        ("material.coat_roughness", tl!("Coat roughness"), |m| &mut m.coat_roughness, 0.0..=1.0),
        ("material.sheen", tl!("Sheen"), |m| &mut m.sheen, 0.0..=1.0),
        ("material.transmission", tl!("Transmission"), |m| &mut m.transmission, 0.0..=1.0),
        ("material.ior", tl!("Index of refraction"), |m| &mut m.ior, 1.0..=3.0),
        ("material.transmission_depth", tl!("Tint distance"), |m| &mut m.transmission_depth, 0.0..=1000.0),
        ("material.emission_strength", tl!("Emission strength"), |m| &mut m.emission_strength, 0.0..=1000.0),
    ];
    for (path, label, field, range) in sliders {
        let mut m = obj.material.clone();
        ui.horizontal(|ui| {
            let r = drag_k(ui, path, field(&mut m), 0.01, range, label);
            let mm = m.clone();
            commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
        });
    }
    let mut m = obj.material.clone();
    ui.horizontal(|ui| {
        ui.label(tl!("Tint colour"));
        let r = ui.color_edit_button_rgb(&mut m.transmission_color);
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(tl!("Tint colour")));
        let mm = m.clone();
        commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
    });
    subsurface_rows(app, ui, id, obj);
    let mut m = obj.material.clone();
    ui.horizontal(|ui| {
        ui.label(tl!("Emission colour"));
        let r = ui.color_edit_button_rgb(&mut m.emission);
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(tl!("Emission colour")));
        let mm = m.clone();
        commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
    });
}

/// Subsurface scattering: the amount and direction as numbers, the distance with enough decimals
/// for measured substances (a fraction of a millimetre in a scene in metres), and the two colours.
fn subsurface_rows(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    let sliders: [(&str, String, Field, std::ops::RangeInclusive<f32>); 2] = [
        ("material.subsurface", tl!("Subsurface"), |m| &mut m.subsurface, 0.0..=1.0),
        ("material.subsurface_anisotropy", tl!("Scatter direction"), |m| &mut m.subsurface_anisotropy, -0.95..=0.95),
    ];
    for (path, label, field, range) in sliders {
        let mut m = obj.material.clone();
        ui.horizontal(|ui| {
            let r = drag_k(ui, path, field(&mut m), 0.01, range, label);
            let mm = m.clone();
            commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
        });
    }
    let mut m = obj.material.clone();
    ui.horizontal(|ui| {
        let name = tl!("Subsurface distance");
        ui.label(name.clone());
        let r = ui.add(egui::DragValue::new(&mut m.subsurface_radius).speed(1e-4).max_decimals(6).range(1e-6..=1000.0));
        set_name(ui, &r, name);
        let mm = m.clone();
        commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
    });
    type Colour = fn(&mut Material) -> &mut [f32; 3];
    let colours: [(String, Colour); 2] =
        [(tl!("Subsurface colour"), |m| &mut m.subsurface_color), (tl!("Distance by colour"), |m| &mut m.subsurface_radius_scale)];
    for (name, field) in colours {
        let mut m = obj.material.clone();
        ui.horizontal(|ui| {
            ui.label(name.clone());
            let r = ui.color_edit_button_rgb(field(&mut m));
            set_name(ui, &r, name);
            let mm = m.clone();
            commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
        });
    }
}

/// How the render places and filters the material's image maps (a linked `.mcmat`'s, the node
/// graph's and painted ones): texture coordinates or three projections along the world axes
/// (with their size and how sharply they meet), and whether maps seen small read smaller copies.
/// Each change is one `SetMaterial` command.
pub fn map_rows(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    use modelcraft_engine::scene::{MapFilter, MapProjection};
    let maps = obj.material.maps;
    ui.label(egui::RichText::new(tl!("Image maps")).strong());
    ui.horizontal(|ui| {
        ui.label(tl!("Projection"));
        for (value, name) in [(MapProjection::Uv, tl!("UV")), (MapProjection::Triplanar, tl!("Triplanar"))] {
            if ui.radio(maps.projection == value, name).clicked() && maps.projection != value {
                let mut m = obj.material.clone();
                m.maps.projection = value;
                app.run(Command::SetMaterial { id, material: m });
            }
        }
    });
    let triplanar = maps.projection == MapProjection::Triplanar;
    type MapField = fn(&mut Material) -> &mut f32;
    let fields: [(String, MapField, std::ops::RangeInclusive<f32>, f64); 2] = [
        (tl!("Triplanar scale"), |m| &mut m.maps.triplanar_scale, modelcraft_engine::scene::MAP_SCALE_RANGE, 0.01),
        (tl!("Blend sharpness"), |m| &mut m.maps.triplanar_sharpness, modelcraft_engine::scene::MAP_SHARPNESS_RANGE, 0.1),
    ];
    for (name, field, range, speed) in fields {
        let mut m = obj.material.clone();
        ui.horizontal(|ui| {
            ui.label(name.clone());
            let r = ui.add_enabled(triplanar, egui::DragValue::new(field(&mut m)).speed(speed).max_decimals(4).range(range));
            set_name(ui, &r, name);
            let mm = m.clone();
            commit_edit(app, &r, |o| o.material = mm.clone(), || Command::SetMaterial { id, material: mm.clone() }, id);
        });
    }
    ui.horizontal(|ui| {
        ui.label(tl!("Filtering"));
        for (value, name) in [(MapFilter::Mipmapped, tl!("Mipmapped")), (MapFilter::Bilinear, tl!("Bilinear"))] {
            if ui.radio(maps.filter == value, name).clicked() && maps.filter != value {
                let mut m = obj.material.clone();
                m.maps.filter = value;
                app.run(Command::SetMaterial { id, material: m });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use crate::app::ModelApp;
    use crate::args::Cli;
    use egui::{Key, Modifiers};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use modelcraft_engine::Command;

    #[test]
    fn material_layers_are_named_and_editable_from_the_keyboard() {
        let ctx = egui::Context::default();
        let mut app = ModelApp::with_context(&ctx, Cli::default());
        let id = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
        app.select_only(id);
        let mut h = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1500.0, 950.0))
            .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
        h.run();
        h.get_by_label("Material").click();
        h.run();
        for label in ["Coat", "Coat roughness", "Sheen", "Transmission", "Index of refraction", "Emission strength", "Emission colour"] {
            assert!(h.get_all_by_label(label).count() >= 1, "{label} is named");
        }
        // Focus the Transmission field and raise it with the arrow key: each step is a command.
        let field = h
            .get_all_by_label("Transmission")
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::SpinButton)
            .expect("a spin button named Transmission");
        field.focus();
        h.run();
        for _ in 0..5 {
            h.key_press(Key::ArrowUp);
            h.run();
        }
        let after = h.state().doc.scene.get(id).unwrap().material.transmission;
        assert!(after > 0.0 && after <= 1.0, "transmission after five steps: {after}");
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert!(h.state().doc.scene.get(id).unwrap().material.transmission < after, "undo steps back");
    }

    #[test]
    fn image_map_settings_are_named_and_set_from_the_keyboard() {
        use modelcraft_engine::scene::{MapFilter, MapProjection, Material};
        let ctx = egui::Context::default();
        let mut app = ModelApp::with_context(&ctx, Cli::default());
        let id = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
        // The settings show for a material with maps: one linked from MaterialCraft here.
        let linked = Material { linked: Some("tiles.mcmat".into()), ..Material::default() };
        app.doc.execute(Command::SetMaterial { id, material: linked }).unwrap();
        app.select_only(id);
        let mut h = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1500.0, 950.0))
            .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
        h.run();
        h.get_by_label("Material").click();
        h.run();
        let role = |h: &Harness<'static, ModelApp>, label: &str, role: egui::accesskit::Role| {
            h.get_all_by_label(label).filter(|n| n.accesskit_node().role() == role).count()
        };
        for label in ["UV", "Triplanar", "Mipmapped", "Bilinear"] {
            assert_eq!(role(&h, label, egui::accesskit::Role::RadioButton), 1, "{label} is one named radio button");
        }
        for label in ["Triplanar scale", "Blend sharpness"] {
            assert_eq!(role(&h, label, egui::accesskit::Role::SpinButton), 1, "{label} is one named spin button");
        }
        let maps = |h: &Harness<'static, ModelApp>| h.state().doc.scene.get(id).unwrap().material.maps;
        // Choose triplanar from the keyboard: focus the radio button and press Space.
        h.get_all_by_label("Triplanar").find(|n| n.accesskit_node().role() == egui::accesskit::Role::RadioButton).expect("the Triplanar radio button").focus();
        h.run();
        h.key_press(Key::Space);
        h.run();
        assert_eq!(maps(&h).projection, MapProjection::Triplanar);
        // Raise the scale with the arrow key: each step is a command.
        h.get_all_by_label("Triplanar scale").find(|n| n.accesskit_node().role() == egui::accesskit::Role::SpinButton).expect("the scale field").focus();
        h.run();
        for _ in 0..5 {
            h.key_press(Key::ArrowUp);
            h.run();
        }
        assert!(maps(&h).triplanar_scale > 1.0, "scale after five steps: {}", maps(&h).triplanar_scale);
        h.get_all_by_label("Bilinear").find(|n| n.accesskit_node().role() == egui::accesskit::Role::RadioButton).expect("the Bilinear radio button").focus();
        h.run();
        h.key_press(Key::Space);
        h.run();
        assert_eq!(maps(&h).filter, MapFilter::Bilinear);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(maps(&h).filter, MapFilter::Mipmapped, "undo steps back");
        assert_eq!(maps(&h).projection, MapProjection::Triplanar, "one step only");
    }
}
