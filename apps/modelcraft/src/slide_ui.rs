//! Slide, Smooth and Relax: the commands that start them. Each adds its step (`Slide`,
//! `SmoothVertices`) with the last settings and opens the live options window of
//! `modeling_ui`, so the view follows every change, Apply makes it one undo step and Escape
//! takes it back. The same fields stay on the step in the Build History.

use modelcraft_engine::ops::slide::{SlideOf, SmoothOptions};
use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};

/// The commands of this module (Mesh menu, palette).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Slide,
    Smooth,
    Relax,
}

pub const ALL: [Op; 3] = [Op::Slide, Op::Smooth, Op::Relax];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Slide => tl!("Slide…"),
            Op::Smooth => tl!("Smooth Vertices…"),
            Op::Relax => tl!("Relax Vertices…"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Slide => "mesh.slide",
            Op::Smooth => "mesh.smooth",
            Op::Relax => "mesh.relax",
        }
    }
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    let ids: Vec<u32> = app.components.iter().copied().collect();
    match op {
        Op::Slide => {
            let of = match app.mode {
                SelectMode::Edge => SlideOf::Edges,
                SelectMode::Vertex => SlideOf::Vertices,
                _ => {
                    app.status = tl!("Slide needs selected edges (edge mode) or vertices (vertex mode)");
                    return;
                }
            };
            if ids.is_empty() {
                app.status = tl!("Slide needs selected edges (edge mode) or vertices (vertex mode)");
                return;
            }
            let amount = app.modeling.slide_amount;
            crate::modeling_ui::begin(app, StepOp::Slide { of, ids, amount, rail: 0 });
        }
        Op::Smooth | Op::Relax => {
            // The selected vertices in vertex mode; the whole mesh otherwise.
            let verts = if app.mode == SelectMode::Vertex { ids } else { Vec::new() };
            if app.mode == SelectMode::Vertex && verts.is_empty() {
                app.status = tl!("Select the vertices to smooth");
                return;
            }
            let options = SmoothOptions { relax: op == Op::Relax, ..app.modeling.smooth };
            crate::modeling_ui::begin(app, StepOp::SmoothVertices { verts, options });
        }
    }
}
