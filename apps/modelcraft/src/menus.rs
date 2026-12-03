//! The Mesh menu, grouped into submenus by what a tool does, and the Window menu, which lists
//! every window and panel of the app in one place.
//!
//! Both menus only arrange existing actions: every entry is the same [`Action`] the command
//! palette and the shortcuts run.

use crate::actions::Action;
use crate::app::{ModelApp, PanelId};
use crate::dock::Move;
use crate::panels::action_button;

/// One submenu of the Mesh menu.
pub struct MeshGroup {
    pub name: String,
    pub items: Vec<Action>,
}

/// The Mesh menu's submenus, in order.
pub fn mesh_groups() -> Vec<MeshGroup> {
    let mut cut = vec![Action::LoopCut];
    cut.extend(crate::cut_ui::ALL.iter().map(|o| Action::Cut(*o)));
    vec![
        MeshGroup {
            name: tl!("Add Geometry"),
            items: vec![
                Action::Extrude,
                Action::ExtrudeAlongSpline,
                Action::Inset,
                Action::Bevel,
                Action::Bridge,
                Action::BridgeOp(crate::bridge_ui::Op::BridgeLoops),
                Action::BridgeOp(crate::bridge_ui::Op::GridFill),
                Action::FillHole,
                Action::Subdivide,
            ],
        },
        MeshGroup { name: tl!("Cut"), items: cut },
        MeshGroup { name: tl!("Slide and Smooth"), items: crate::slide_ui::ALL.iter().map(|o| Action::Slide(*o)).collect() },
        MeshGroup { name: tl!("Merge and Remove"), items: vec![Action::Merge, Action::Collapse, Action::BakeToMesh] },
        MeshGroup { name: tl!("Mirror"), items: vec![Action::Mirror(0), Action::Mirror(1), Action::Mirror(2)] },
        MeshGroup {
            name: tl!("Polygons and Normals"),
            items: [Action::Triangulate, Action::Flip, Action::QuadRemesh]
                .into_iter()
                .chain(crate::crease_ui::ALL.iter().map(|o| Action::Crease(*o)))
                .chain(crate::normals_ui::ALL.iter().map(|o| Action::Normals(*o)))
                .collect(),
        },
        MeshGroup { name: tl!("Booleans"), items: crate::bool_select_ui::ALL.iter().map(|o| Action::BoolSelect(*o)).collect() },
        MeshGroup { name: tl!("Transfer"), items: crate::transfer_ui::ALL.iter().map(|o| Action::Transfer(*o)).collect() },
        MeshGroup { name: tl!("More Edits"), items: crate::poly_ui::ALL.iter().map(|o| Action::Poly(*o)).collect() },
        MeshGroup { name: tl!("Retopology"), items: crate::retopo_ui::ALL.iter().map(|o| Action::Retopo(*o)).collect() },
        MeshGroup { name: tl!("Patches and Cleanup"), items: crate::mesh_tools::ALL.iter().map(|t| Action::MeshTool(*t)).collect() },
        MeshGroup { name: tl!("Parts and Arrangement"), items: crate::parts_ui::ALL.iter().map(|o| Action::Parts(*o)).collect() },
    ]
}

/// The Mesh menu: a submenu per group.
pub fn mesh_menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Mesh"), |ui| {
        for g in mesh_groups() {
            if g.items.is_empty() {
                continue;
            }
            ui.menu_button(g.name, |ui| {
                for a in g.items {
                    action_button(app, ui, a);
                }
            });
        }
    });
}

/// The windows the Window menu opens, in order.
pub fn windows() -> Vec<Action> {
    use crate::render_ui::RenderAction;
    vec![
        Action::SceneNodes,
        Action::AttributeNodes,
        Action::Material(crate::matgraph_ui::MatAction::Window),
        Action::RenderView,
        Action::Render(RenderAction::Settings),
        Action::Render(RenderAction::Pictures),
        Action::Uv(crate::uv_ui::UvAction::Editor),
        Action::Anim(crate::anim_ui::AnimAction::TogglePanel),
        Action::Organize(crate::organize_ui::Op::Layers),
        Action::CoordinatePanel,
        Action::VariantsPanel,
        Action::ScriptWindow,
        Action::PluginsWindow,
        Action::Preferences,
        Action::KeyboardShortcuts,
        Action::Palette,
    ]
}

/// The Window menu: every window, then a tick per dockable panel of this workspace.
pub fn window_menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Window"), |ui| {
        for a in windows() {
            action_button(app, ui, a);
        }
        ui.separator();
        ui.menu_button(tl!("Panels"), |ui| {
            for p in PanelId::ALL {
                let mut shown = app.layouts.shown(app.workspace, p);
                if ui.checkbox(&mut shown, p.label()).changed() {
                    crate::dock::move_panel(app, p, if shown { Move::Show } else { Move::Hide });
                }
            }
        });
    });
}
