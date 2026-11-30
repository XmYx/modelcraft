//! Procedural actions that are not "add an object": binding a wrap deformer to its target.
//! Each is in the command palette and the Create menu's Deformers submenu; the Properties
//! section of the deformer has the same action as a button.

use modelcraft_engine::Command;
use modelcraft_engine::scene::{Deformer, ObjectId, ObjectKind};

use crate::app::ModelApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcAction {
    /// Bind the selected wrap deformer to its target as both are now.
    BindWrap,
}

impl ProcAction {
    pub const ALL: [ProcAction; 1] = [ProcAction::BindWrap];

    pub fn label(self) -> String {
        match self {
            ProcAction::BindWrap => tl!("Bind Wrap"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ProcAction::BindWrap => "deform.bind_wrap",
        }
    }
}

/// The wrap deformer the action works on: the selected one, or the one under the selected mesh.
pub fn wrap_target(app: &ModelApp) -> Option<ObjectId> {
    let scene = &app.doc.scene;
    let is_wrap = |id: ObjectId| matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Deformer { deformer: Deformer::Wrap { .. }, .. }));
    let sel = *app.selection.last()?;
    if is_wrap(sel) {
        return Some(sel);
    }
    scene.children(sel).into_iter().find(|c| is_wrap(*c))
}

pub fn run(app: &mut ModelApp, a: ProcAction) {
    match a {
        ProcAction::BindWrap => match wrap_target(app) {
            None => app.status = tl!("Select a wrap deformer (or the mesh it is in) to bind"),
            Some(id) => {
                if app.run(Command::BindWrap { id }) {
                    app.status = tl!("Wrap bound: the mesh now follows its target");
                }
            }
        },
    }
}
