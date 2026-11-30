//! Parts and arrangement: detach or duplicate the selected faces into an object of their own,
//! separate a mesh into its shells, combine meshes, and align or distribute objects along an
//! axis. Each runs one `parts` command ([`modelcraft_engine::PartsCommand`]), so it is one undo
//! step; the commands are in the Mesh menu (Parts and Arrangement) and the palette.

use modelcraft_engine::parts::AlignTo;
use modelcraft_engine::{Command, PartsCommand};

use crate::app::{ModelApp, SelectMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    DetachFaces,
    DuplicateFaces,
    Separate,
    Combine,
    /// Axis 0–2 and where the bounds meet.
    Align(u8, AlignTo),
    Distribute(u8),
}

pub const ALL: [Op; 16] = [
    Op::DetachFaces,
    Op::DuplicateFaces,
    Op::Separate,
    Op::Combine,
    Op::Align(0, AlignTo::Min),
    Op::Align(0, AlignTo::Center),
    Op::Align(0, AlignTo::Max),
    Op::Align(1, AlignTo::Min),
    Op::Align(1, AlignTo::Center),
    Op::Align(1, AlignTo::Max),
    Op::Align(2, AlignTo::Min),
    Op::Align(2, AlignTo::Center),
    Op::Align(2, AlignTo::Max),
    Op::Distribute(0),
    Op::Distribute(1),
    Op::Distribute(2),
];

fn axis_name(a: u8) -> &'static str {
    ["X", "Y", "Z"].get(usize::from(a)).copied().unwrap_or("Z")
}

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::DetachFaces => tl!("Detach Faces"),
            Op::DuplicateFaces => tl!("Duplicate Faces"),
            Op::Separate => tl!("Separate Shells"),
            Op::Combine => tl!("Combine Objects"),
            Op::Align(a, AlignTo::Min) => crate::tlf!("Align Low Sides on {axis}", axis = axis_name(a)),
            Op::Align(a, AlignTo::Center) => crate::tlf!("Align Centres on {axis}", axis = axis_name(a)),
            Op::Align(a, AlignTo::Max) => crate::tlf!("Align High Sides on {axis}", axis = axis_name(a)),
            Op::Distribute(a) => crate::tlf!("Distribute on {axis}", axis = axis_name(a)),
        }
    }
    pub fn id(self) -> String {
        let to = |t: AlignTo| match t {
            AlignTo::Min => "min",
            AlignTo::Center => "center",
            AlignTo::Max => "max",
        };
        match self {
            Op::DetachFaces => "mesh.detach_faces".into(),
            Op::DuplicateFaces => "mesh.duplicate_faces".into(),
            Op::Separate => "mesh.separate".into(),
            Op::Combine => "mesh.combine".into(),
            Op::Align(a, t) => format!("arrange.align_{}_{}", axis_name(a).to_lowercase(), to(t)),
            Op::Distribute(a) => format!("arrange.distribute_{}", axis_name(a).to_lowercase()),
        }
    }
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    let cmd = match op {
        Op::DetachFaces | Op::DuplicateFaces => {
            let Some(id) = app.edit_target() else {
                app.status = tl!("Select a mesh first");
                return;
            };
            if app.mode != SelectMode::Face || app.components.is_empty() {
                app.status = tl!("Select the faces to take out (face mode)");
                return;
            }
            PartsCommand::ExtractFaces { id, faces: app.components.iter().copied().collect(), remove: op == Op::DetachFaces }
        }
        Op::Separate => {
            let Some(id) = app.active() else {
                app.status = tl!("Select a mesh first");
                return;
            };
            PartsCommand::Separate { id }
        }
        Op::Combine | Op::Align(..) | Op::Distribute(_) => {
            // The active object first: it stays where it is and the others line up with it.
            let mut ids = app.selection.clone();
            if let Some(a) = app.active() {
                ids.retain(|i| *i != a);
                ids.insert(0, a);
            }
            let need = if matches!(op, Op::Distribute(_)) { 3 } else { 2 };
            if ids.len() < need {
                app.status = crate::tlf!("Select at least {n} objects", n = need);
                return;
            }
            match op {
                Op::Combine => PartsCommand::Combine { ids },
                Op::Align(axis, to) => PartsCommand::Align { ids, axis, to },
                Op::Distribute(axis) => PartsCommand::Distribute { ids, axis },
                _ => return,
            }
        }
    };
    app.run(Command::Parts(cmd));
}

/// The Mesh menu's submenu.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Parts and Arrangement"), |ui| {
        for (i, o) in ALL.iter().enumerate() {
            if i == 4 || i == 13 {
                ui.separator();
            }
            crate::panels::action_button(app, ui, crate::actions::Action::Parts(*o));
        }
    });
}
