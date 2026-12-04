//! What the viewport's context menu offers ([`crate::context_menu`]): the actions that apply to
//! what is selected and to the current mode. Every entry is an [`Action`] that the menus, the
//! command palette and the shortcuts also run, so nothing here is a feature of its own.
//!
//! - Sculpting: the brushes, the mask and symmetry.
//! - Points, edges or polygons: the Mesh menu's groups, the selection tools and the other modes.
//! - Objects selected: edit (rename, duplicate, delete), show and hide, organise, tag, attributes,
//!   and the component modes for a mesh.
//! - Nothing selected: Create's groups, selection, showing everything and the view presets.

use modelcraft_engine::scene::ObjectKind;

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode, Workspace};
use crate::context_menu::entries;
use crate::object_manager::Op as ObjOp;
use crate::organize_ui::Op as OrgOp;
use crate::view_extras::ViewAction;

/// One part of the menu: a named submenu, or (without a name) entries between separators.
pub type Group = (Option<String>, Vec<Action>);

/// The entries for the viewport's context menu, in groups.
pub fn groups(app: &ModelApp) -> Vec<Group> {
    use modelcraft_engine::sculpt::BrushKind::*;
    if app.workspace == Workspace::Sculpt {
        return vec![
            (None, [Draw, Clay, Smooth, Inflate, Grab, Pinch, Flatten, Crease].into_iter().map(Action::Brush).collect()),
            (Some(tl!("Mask")), vec![Action::MaskClear, Action::MaskInvert, Action::MaskFill]),
            (None, vec![Action::Symmetry, Action::Frame]),
        ];
    }
    if app.mode != SelectMode::Object {
        let mut g: Vec<Group> = crate::menus::mesh_groups().into_iter().filter(|g| !g.items.is_empty()).map(|g| (Some(g.name), g.items)).collect();
        g.push((None, vec![Action::SelectAll, Action::SelectNone, Action::SelectLoop, Action::SelectRing, Action::GrowSelection, Action::ShrinkSelection]));
        // The modes are the row at the top of the menu (`mode_row`).
        return g;
    }
    let selected: Vec<_> = app.selection.iter().filter_map(|id| app.doc.scene.get(*id)).collect();
    if selected.is_empty() {
        let mut g: Vec<Group> = crate::create_menu::groups().into_iter().map(|c| (Some(c.name), c.items)).collect();
        g.retain(|(_, items)| !items.is_empty());
        g.push((None, vec![Action::SelectAll, Action::ViewExtra(ViewAction::ShowAll), Action::Frame]));
        g.push((Some(tl!("View")), vec![Action::ViewPerspective, Action::ViewFront, Action::ViewRight, Action::ViewTop, Action::ToggleQuad, Action::SaveView]));
        return g;
    }
    object_groups(app)
}

/// The groups for the selected objects (the viewport's and the Scene tree's menus).
pub fn object_groups(app: &ModelApp) -> Vec<Group> {
    let selected: Vec<_> = app.selection.iter().filter_map(|id| app.doc.scene.get(*id)).collect();
    let mut edit = vec![Action::Rename, Action::Duplicate, Action::Delete, Action::AddGroup];
    if selected.len() > 1 {
        edit.retain(|a| *a != Action::Rename);
    }
    let mut show = vec![Action::Frame];
    show.extend(ViewAction::ALL.map(Action::ViewExtra));
    let mut organize = vec![OrgOp::Instance, OrgOp::PivotToCenter, OrgOp::NewLayer, OrgOp::ToggleProtection];
    if selected.iter().any(|o| matches!(o.kind, ObjectKind::Instance { .. })) {
        organize.insert(1, OrgOp::MakeUnique);
    }
    let mut attrs = vec![ObjOp::CopyAttributes];
    if app.objects.copied.is_some() {
        attrs.push(ObjOp::PasteAttributes);
    }
    attrs.extend([ObjOp::ToggleLock, ObjOp::ToggleTemplate, ObjOp::SaveSelectionSet]);
    let mut g = vec![
        (None, edit),
        (None, show),
        (Some(tl!("Organize")), organize.into_iter().map(Action::Organize).collect()),
        (Some(tl!("Attributes")), attrs.into_iter().map(Action::Objects).collect()),
    ];
    if selected.len() == 1 && selected.iter().all(|o| matches!(o.kind, ObjectKind::Mesh { .. })) {
        g.push((Some(tl!("Edit Mode")), vec![Action::ModeVertex, Action::ModeEdge, Action::ModeFace]));
    }
    // Stream entries: each area adds the groups that apply to the selected objects, from its own
    // module, one line each (`pub fn context_entries(app: &ModelApp) -> Vec<view_menu::Group>`,
    // empty when nothing applies). Entries are `Action`s, so they are in the palette too.
    g.extend(crate::organize_ui::context_entries(app));
    g.extend(crate::rig_ui::context_entries(app));
    g.extend(crate::anim_ui::context_entries(app));
    g.extend(crate::sim_ui::context_entries(app));
    g.extend(crate::hair_ui::context_entries(app));
    g.extend(crate::proc_ui::context_entries(app));
    g.extend(crate::model_context::context_entries(app));
    g
}

/// Fill an open context menu from groups: a group with a name is a submenu, one without is a
/// run of entries between separators.
pub fn fill(app: &mut ModelApp, ui: &mut egui::Ui, groups: Vec<Group>) {
    let mut first = true;
    for (name, actions) in groups {
        match name {
            Some(name) => {
                ui.menu_button(name, |ui| entries(app, ui, actions));
            }
            None => {
                if !first {
                    ui.separator();
                }
                entries(app, ui, actions);
            }
        }
        first = false;
    }
}

/// The row of selection modes the view's menu starts with: each mode's command, its name and
/// whether it is the current one.
pub fn mode_row_entries(app: &ModelApp) -> Vec<(Action, String, bool)> {
    crate::tool_rail::MODES.iter().map(|(m, a, _)| (*a, crate::tool_rail::mode_name(*m), app.mode == *m)).collect()
}

/// Draw the mode row: one radio entry per mode, the current one checked, disabled with the reason
/// where the workspace cannot use modes.
fn mode_row(app: &mut ModelApp, ui: &mut egui::Ui) {
    let reason = crate::tool_rail::mode_reason(app.workspace);
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        for (a, name, on) in mode_row_entries(app) {
            let r = ui.add_enabled(reason.is_none(), egui::Button::selectable(on, name.clone()));
            ctx.accesskit_node_builder(r.id, |n| {
                n.set_role(egui::accesskit::Role::MenuItemRadio);
                n.set_label(name.clone());
                n.set_toggled(if on { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False });
            });
            let r = match &reason {
                Some(why) => r.on_disabled_hover_text(why.clone()),
                None => r.on_hover_text(crate::tool_rail::with_key(app, a.label(), a)),
            };
            if r.clicked() {
                app.act(&ctx, a);
                ui.close();
            }
        }
    });
    ui.separator();
}

/// The viewport's context menu: the mode row, then what applies.
pub fn items(app: &mut ModelApp, ui: &mut egui::Ui, _view: usize) {
    mode_row(app, ui);
    let g = groups(app);
    fill(app, ui, g);
}
