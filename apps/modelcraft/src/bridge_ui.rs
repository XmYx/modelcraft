//! Bridge Edge Loops and Grid Fill on the selected border edges (edge mode). Each adds its
//! history step (`BridgeLoops`, `GridFill`) and opens the live options window of `modeling_ui`
//! (rows across the bridge, the grid's corner offset): Apply makes one undo step, Escape takes it
//! back. In the Mesh menu and the palette.

use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    BridgeLoops,
    GridFill,
}

pub const ALL: [Op; 2] = [Op::BridgeLoops, Op::GridFill];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::BridgeLoops => tl!("Bridge Edge Loops…"),
            Op::GridFill => tl!("Grid Fill…"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::BridgeLoops => "mesh.bridge_loops",
            Op::GridFill => "mesh.grid_fill",
        }
    }
}

pub fn run(app: &mut ModelApp, op: Op) {
    if app.mode != SelectMode::Edge || app.components.is_empty() {
        app.status = match op {
            Op::BridgeLoops => tl!("Bridge Edge Loops needs border edges of two holes (edge mode); one edge on each is enough"),
            Op::GridFill => tl!("Grid Fill needs a border edge of a hole (edge mode)"),
        };
        return;
    }
    let edges: Vec<u32> = app.components.iter().copied().collect();
    match op {
        Op::BridgeLoops => crate::modeling_ui::begin(app, StepOp::BridgeLoops { edges, segments: 1 }),
        Op::GridFill => crate::modeling_ui::begin(app, StepOp::GridFill { edges, offset: 0 }),
    }
}
