//! The Scene panel's own menu row (Edit, View, Objects, Sets), so the panel works on its own
//! when it floats, and its kind filters: View lists the kinds of object and hides the rows of the
//! kinds switched off (their parents stay, like a search).

use modelcraft_engine::scene::{Object, ObjectKind};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::panels::{action_button, set_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Meshes,
    Generators,
    Deformers,
    Fields,
    LightsAndCameras,
    Rig,
    Simulation,
    Other,
}

pub const KINDS: [Kind; 8] = [Kind::Meshes, Kind::Generators, Kind::Deformers, Kind::Fields, Kind::LightsAndCameras, Kind::Rig, Kind::Simulation, Kind::Other];

impl Kind {
    pub fn label(self) -> String {
        match self {
            Kind::Meshes => tl!("Meshes"),
            Kind::Generators => tl!("Generators and clones"),
            Kind::Deformers => tl!("Deformers"),
            Kind::Fields => tl!("Fields"),
            Kind::LightsAndCameras => tl!("Lights and cameras"),
            Kind::Rig => tl!("Rig"),
            Kind::Simulation => tl!("Simulation and hair"),
            Kind::Other => tl!("Groups, splines and others"),
        }
    }
    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

pub fn kind_of(k: &ObjectKind) -> Kind {
    match k {
        ObjectKind::Mesh { .. } | ObjectKind::Instance { .. } => Kind::Meshes,
        ObjectKind::SmoothCage { .. }
        | ObjectKind::Array { .. }
        | ObjectKind::Symmetry { .. }
        | ObjectKind::Generator { .. }
        | ObjectKind::SplineGenerator { .. }
        | ObjectKind::Cloner { .. }
        | ObjectKind::CloneModifier { .. } => Kind::Generators,
        ObjectKind::Deformer { .. } | ObjectKind::PointDeformer { .. } => Kind::Deformers,
        ObjectKind::Field { .. } => Kind::Fields,
        ObjectKind::Light { .. } | ObjectKind::Camera { .. } => Kind::LightsAndCameras,
        ObjectKind::Joint { .. } | ObjectKind::Skin { .. } => Kind::Rig,
        ObjectKind::Sim { .. } | ObjectKind::Hair { .. } => Kind::Simulation,
        _ => Kind::Other,
    }
}

/// Whether the tree lists rows of this object's kind.
pub fn kind_shown(app: &ModelApp, o: &Object) -> bool {
    app.objects.hidden_kinds & kind_of(&o.kind).bit() == 0
}

/// The menu row at the top of the Scene panel.
pub fn menu_row(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let menu = |ui: &mut egui::Ui, app: &mut ModelApp, label: String, body: &dyn Fn(&mut egui::Ui, &mut ModelApp)| {
            let r = ui.menu_button(label.clone(), |ui| body(ui, app));
            set_name(ui, &r.response, crate::tlf!("{menu} menu of the Scene panel", menu = label));
        };
        menu(ui, app, tl!("Edit"), &|ui, app| {
            for a in [Action::Undo, Action::Redo, Action::Rename, Action::Duplicate, Action::Delete] {
                action_button(app, ui, a);
            }
            ui.separator();
            for o in crate::object_manager::ALL {
                action_button(app, ui, Action::Objects(*o));
            }
        });
        menu(ui, app, tl!("View"), &|ui, app| {
            for k in KINDS {
                let mut shown = app.objects.hidden_kinds & k.bit() == 0;
                if ui.checkbox(&mut shown, k.label()).changed() {
                    app.objects.hidden_kinds ^= k.bit();
                }
            }
            ui.separator();
            if ui.button(tl!("Show Every Kind")).clicked() {
                app.objects.hidden_kinds = 0;
                ui.close();
            }
        });
        menu(ui, app, tl!("Objects"), &|ui, app| {
            action_button(app, ui, Action::AddGroup);
            for o in crate::organize_ui::ALL {
                action_button(app, ui, Action::Organize(*o));
            }
        });
        menu(ui, app, tl!("Sets"), &|ui, app| {
            let sets = app.doc.scene.sets.clone();
            for s in &sets {
                let r = ui.button(crate::tlf!("{name} ({count})", name = s.name, count = s.ids.len()));
                set_name(ui, &r, crate::tlf!("Select set {name} from the menu", name = s.name));
                if r.clicked() {
                    app.selection = s.ids.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect();
                    app.status = crate::tlf!("Selected the set {name}", name = s.name);
                    ui.close();
                }
            }
            if !sets.is_empty() {
                ui.separator();
            }
            action_button(app, ui, Action::Objects(crate::object_manager::Op::SaveSelectionSet));
        });
        if app.objects.hidden_kinds != 0 {
            ui.label(egui::RichText::new(tl!("Filtered")).color(crate::theme::accent_text()).small());
        }
    });
}
