//! What modeling, UVs, baking and splines add to the object context menu (the viewport's and the
//! Scene tree row's, [`crate::view_menu::object_groups`]). Every entry is an [`Action`] that the
//! menus, the command palette and the shortcuts also run.
//!
//! - One mesh selected: Subdivide and Triangulate, the UV entries (unwrap, pack, the editor), the
//!   bake entries, and the Sculpt and Paint workspaces.
//! - One spline selected: Make Spline Editable for a primitive one, Reverse, and the generators
//!   that take it (extrude, revolve, loft, sweep).
//!
//! Anything else gets nothing from here, so no entry is dead.

use modelcraft_engine::scene::{ObjectKind, SplineSource};

use crate::actions::Action;
use crate::app::{ModelApp, Workspace};
use crate::bake_ui::BakeAction;
use crate::spline_ui::SplineAction;
use crate::uv_ui::UvAction;
use crate::view_menu::Group;

/// The generators offered for a selected spline (the NURBS ones belong to the NURBS menu).
const GENERATORS: [&str; 4] = ["extrude", "revolve", "loft", "sweep"];

/// The groups for the selected objects that this area adds (empty when none apply).
pub fn context_entries(app: &ModelApp) -> Vec<Group> {
    let selected: Vec<_> = app.selection.iter().filter_map(|id| app.doc.scene.get(*id)).collect();
    let [object] = selected.as_slice() else {
        return Vec::new();
    };
    match &object.kind {
        ObjectKind::Mesh { .. } => vec![
            (None, vec![Action::Subdivide, Action::Triangulate]),
            (Some(tl!("UVs")), [UvAction::Unwrap, UvAction::Pack, UvAction::Editor].map(Action::Uv).to_vec()),
            (Some(tl!("Bake")), [BakeAction::Window, BakeAction::VertexColoursToTexture].map(Action::Bake).to_vec()),
            (None, vec![Action::Workspace(Workspace::Sculpt), Action::Workspace(Workspace::Paint)]),
        ],
        ObjectKind::Spline { source, .. } => {
            let mut edit = Vec::new();
            if matches!(source, SplineSource::Primitive { .. }) {
                edit.push(Action::Spline(SplineAction::MakeEditable));
            }
            edit.push(Action::Spline(SplineAction::Reverse));
            vec![(None, edit), (Some(tl!("Generators")), GENERATORS.map(|k| Action::Spline(SplineAction::AddGenerator(k))).to_vec())]
        }
        _ => Vec::new(),
    }
}
