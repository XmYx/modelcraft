//! Polygon edits on the component selection: collapse to a point, poke faces, spin edges and
//! quadrangulate. Each adds one build history step (`CollapseToPoint`, `Poke`, `SpinEdges`,
//! `Quadrangulate`), so it is one undo step and stays editable in the history. A command checks
//! its result first: when nothing would change, no step is added and the status line says why.

use std::sync::Arc;

use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::polyedit::{self, Elements};
use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};

/// Quadrangulate joins triangle pairs whose normals differ by at most this many degrees.
pub const QUAD_ANGLE: f32 = 40.0;

/// The commands of this module (Mesh menu, palette).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Collapse,
    Poke,
    Spin,
    Quadrangulate,
}

pub const ALL: [Op; 4] = [Op::Collapse, Op::Poke, Op::Spin, Op::Quadrangulate];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Collapse => tl!("Collapse to Point"),
            Op::Poke => tl!("Poke Faces"),
            Op::Spin => tl!("Spin Edges"),
            Op::Quadrangulate => tl!("Triangles to Quads"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Collapse => "mesh.collapse_point",
            Op::Poke => "mesh.poke",
            Op::Spin => "mesh.spin_edges",
            Op::Quadrangulate => "mesh.quadrangulate",
        }
    }
}

fn mesh(app: &mut ModelApp) -> Option<Arc<PolyMesh>> {
    let id = app.edit_target()?;
    Some(app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh)
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    let Some(m) = mesh(app) else {
        app.status = tl!("Select a mesh first");
        return;
    };
    let ids: Vec<u32> = app.components.iter().copied().collect();
    let (step, result) = match op {
        Op::Collapse => {
            let elements = match app.mode {
                SelectMode::Vertex => Elements::Vertices,
                SelectMode::Edge => Elements::Edges,
                SelectMode::Face => Elements::Faces,
                SelectMode::Object => {
                    app.status = tl!("Collapse to Point works on selected vertices, edges or faces");
                    return;
                }
            };
            if ids.is_empty() {
                app.status = tl!("Select the vertices, edges or faces to collapse");
                return;
            }
            (StepOp::CollapseToPoint { elements, ids: ids.clone() }, polyedit::collapse(&m, elements, &ids))
        }
        Op::Poke => {
            // The selected faces in face mode; every face otherwise.
            let faces = if app.mode == SelectMode::Face { ids } else { Vec::new() };
            if app.mode == SelectMode::Face && faces.is_empty() {
                app.status = tl!("Select the faces to poke");
                return;
            }
            (StepOp::Poke { faces: faces.clone(), offset: 0.0 }, polyedit::poke(&m, &faces, 0.0))
        }
        Op::Spin => {
            if app.mode != SelectMode::Edge || ids.is_empty() {
                app.status = tl!("Spin Edges needs selected edges (edge mode)");
                return;
            }
            (StepOp::SpinEdges { edges: ids.clone() }, polyedit::spin_edges(&m, &ids).map(|(out, _)| out))
        }
        Op::Quadrangulate => {
            let faces = if app.mode == SelectMode::Face { ids } else { Vec::new() };
            (StepOp::Quadrangulate { faces: faces.clone(), angle: QUAD_ANGLE }, polyedit::quadrangulate(&m, &faces, QUAD_ANGLE).map(|(out, _)| out))
        }
    };
    match result {
        Ok(out) if out != *m => app.add_step(step),
        Ok(_) => {
            app.status = match op {
                Op::Collapse => tl!("Nothing to collapse: the selected vertices share no edge"),
                Op::Poke => tl!("Nothing to poke"),
                Op::Spin => tl!("No edge could turn: border edges, UV seams and edges whose turn already exists stay"),
                Op::Quadrangulate => tl!("No pair of triangles is flat and convex enough to join"),
            };
        }
        Err(e) => app.status = e.to_string(),
    }
}
