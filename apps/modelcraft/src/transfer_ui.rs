//! Transfer attributes between two meshes: select the source, then the target. Transfer Positions
//! and Transfer Normals look each point up at the closest point of the source's surface; Copy
//! Positions by Point Order copies point by point between meshes of the same topology. Each is
//! one undo step (Mesh ▸ Transfer and the palette); UVs have Transfer UVs in the UV menu.

use modelcraft_engine::Command;
use modelcraft_engine::ops::transfer::Sample;

use crate::app::ModelApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Positions,
    Normals,
    PositionsByOrder,
}

pub const ALL: [Op; 3] = [Op::Positions, Op::Normals, Op::PositionsByOrder];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Positions => tl!("Transfer Positions"),
            Op::Normals => tl!("Transfer Normals"),
            Op::PositionsByOrder => tl!("Copy Positions by Point Order"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Positions => "mesh.transfer_positions",
            Op::Normals => "mesh.transfer_normals",
            Op::PositionsByOrder => "mesh.copy_positions_by_order",
        }
    }
}

pub fn run(app: &mut ModelApp, op: Op) {
    let ids = app.selection.clone();
    let [source, id] = ids[..] else {
        app.status = tl!("Select two meshes: the source first, then the one to change");
        return;
    };
    let (positions, normals, sample) = match op {
        Op::Positions => (true, false, Sample::Closest),
        Op::Normals => (false, true, Sample::Closest),
        Op::PositionsByOrder => (true, false, Sample::Order),
    };
    if app.run(Command::TransferAttributes { id, source, positions, normals, sample, max_distance: None }) {
        app.selection = vec![id];
        app.components.clear();
    }
}
