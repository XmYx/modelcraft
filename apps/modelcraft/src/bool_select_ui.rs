//! Booleans on selected faces (Mesh ▸ Booleans and the palette). "… with Selection" lets the
//! selected faces act on the rest of the same mesh; "… with Object" lets the other selected
//! object act on the selected faces (or, outside face mode, on the whole mesh). An open sheet
//! cuts: Difference removes the side its normals point to, Slice keeps both sides as separate
//! shells. Close Boolean Cuts switches whether the cut is closed with the cutting faces. Each is
//! one undo step (the `boolean_faces` command) and leaves the new edges along the cut selected.

use modelcraft_engine::Command;
use modelcraft_engine::ops::boolean::CutOp;

use crate::app::{ModelApp, SelectMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// The selected faces act on the rest of the mesh.
    Selection(CutOp),
    /// The other selected object acts on the selected faces.
    Object(CutOp),
    /// Close the cut with the cutting faces, or leave it open.
    ToggleCaps,
}

const MODES: [CutOp; 4] = [CutOp::Union, CutOp::Difference, CutOp::Intersect, CutOp::Slice];

pub const ALL: [Op; 9] = [
    Op::Selection(MODES[0]),
    Op::Selection(MODES[1]),
    Op::Selection(MODES[2]),
    Op::Selection(MODES[3]),
    Op::Object(MODES[0]),
    Op::Object(MODES[1]),
    Op::Object(MODES[2]),
    Op::Object(MODES[3]),
    Op::ToggleCaps,
];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Selection(CutOp::Union) => tl!("Union with Selection"),
            Op::Selection(CutOp::Difference) => tl!("Difference with Selection"),
            Op::Selection(CutOp::Intersect) => tl!("Intersect with Selection"),
            Op::Selection(CutOp::Slice) => tl!("Slice with Selection"),
            Op::Object(CutOp::Union) => tl!("Union with Object"),
            Op::Object(CutOp::Difference) => tl!("Difference with Object"),
            Op::Object(CutOp::Intersect) => tl!("Intersect with Object"),
            Op::Object(CutOp::Slice) => tl!("Slice with Object"),
            Op::ToggleCaps => tl!("Close Boolean Cuts"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Selection(CutOp::Union) => "mesh.boolean_selection.union",
            Op::Selection(CutOp::Difference) => "mesh.boolean_selection.difference",
            Op::Selection(CutOp::Intersect) => "mesh.boolean_selection.intersect",
            Op::Selection(CutOp::Slice) => "mesh.boolean_selection.slice",
            Op::Object(CutOp::Union) => "mesh.boolean_object.union",
            Op::Object(CutOp::Difference) => "mesh.boolean_object.difference",
            Op::Object(CutOp::Intersect) => "mesh.boolean_object.intersect",
            Op::Object(CutOp::Slice) => "mesh.boolean_object.slice",
            Op::ToggleCaps => "mesh.boolean_caps",
        }
    }
}

pub fn run(app: &mut ModelApp, op: Op) {
    let (mode, with_object) = match op {
        Op::ToggleCaps => {
            app.modeling.bool_open_cuts = !app.modeling.bool_open_cuts;
            app.status = if app.modeling.bool_open_cuts { tl!("Boolean cuts are left open") } else { tl!("Boolean cuts are closed") };
            return;
        }
        Op::Selection(m) => (m, false),
        Op::Object(m) => (m, true),
    };
    let Some(id) = app.edit_target() else {
        app.status = tl!("Select a mesh first");
        return;
    };
    let cutter = if with_object {
        let others: Vec<_> = app.selection.iter().copied().filter(|o| *o != id && Some(*o) != app.active()).collect();
        match others[..] {
            [c] => Some(c),
            _ => {
                app.status = tl!("Select two objects: the cutter and the mesh to change (its faces in face mode)");
                return;
            }
        }
    } else {
        None
    };
    let faces: Vec<u32> = match app.mode {
        SelectMode::Face if !app.components.is_empty() => app.components.iter().copied().collect(),
        SelectMode::Object if with_object => {
            let m = app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh;
            (0..m.face_count() as u32).collect()
        }
        _ => {
            app.status = tl!("Select faces first (face mode)");
            return;
        }
    };
    let caps = !app.modeling.bool_open_cuts;
    let cmd = Command::BooleanFaces { id, faces, mode, caps, cutter };
    let label = cmd.label();
    match app.doc.execute(cmd) {
        Ok(out) => {
            app.status = match out.warnings.first() {
                Some(w) => crate::tlf!("{action}: {warning}", action = label, warning = w),
                None => crate::tlf!("{action}: {count} new edges along the cut", action = label, count = out.edges.len()),
            };
            // Keep the target selected, with the new edges along the cut.
            app.selection = vec![id];
            app.set_mode(SelectMode::Edge);
            app.components = out.edges.into_iter().collect();
            app.prune_selection();
        }
        Err(e) => app.status = crate::tlf!("{action} failed: {error}", action = label, error = e),
    }
}
