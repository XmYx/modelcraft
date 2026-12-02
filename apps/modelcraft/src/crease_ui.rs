//! Edge creases and hard edges. Set Crease adds a `SetCrease` step on the selected edges and
//! opens the live options window (the subdivided result follows the number; Apply makes it one
//! undo step); Mark Hard and Mark Soft add a `SetHard` step. All are in the Mesh menu and the
//! palette, and work in edge mode.

use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Crease,
    ClearCrease,
    Hard,
    Soft,
}

pub const ALL: [Op; 4] = [Op::Crease, Op::ClearCrease, Op::Hard, Op::Soft];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Crease => tl!("Set Crease…"),
            Op::ClearCrease => tl!("Clear Crease"),
            Op::Hard => tl!("Mark Hard Edges"),
            Op::Soft => tl!("Mark Soft Edges"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Crease => "mesh.crease",
            Op::ClearCrease => "mesh.clear_crease",
            Op::Hard => "mesh.hard_edges",
            Op::Soft => "mesh.soft_edges",
        }
    }
}

pub fn run(app: &mut ModelApp, op: Op) {
    if app.mode != SelectMode::Edge || app.components.is_empty() {
        app.status = tl!("Select edges first (edge mode)");
        return;
    }
    let edges: Vec<u32> = app.components.iter().copied().collect();
    match op {
        Op::Crease => {
            let crease = app.modeling.crease;
            crate::modeling_ui::begin(app, StepOp::SetCrease { edges, crease });
        }
        Op::ClearCrease => app.add_step(StepOp::SetCrease { edges, crease: 0.0 }),
        Op::Hard => app.add_step(StepOp::SetHard { edges, hard: true }),
        Op::Soft => app.add_step(StepOp::SetHard { edges, hard: false }),
    }
}
