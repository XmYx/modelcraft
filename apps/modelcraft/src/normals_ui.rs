//! Custom shading normals: Harden Normals, Average Normals, Average Normals by Face Area and
//! Reset Normals add a `SetNormals` step (one undo step) on the selected vertices, edges or faces,
//! or on the whole mesh in object mode. All are in Mesh ▸ Polygons and Normals and the palette.

use modelcraft_engine::ops::normals::NormalMode;
use modelcraft_engine::ops::polyedit::Elements;
use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Harden,
    Average,
    AreaWeighted,
    Reset,
}

pub const ALL: [Op; 4] = [Op::Harden, Op::Average, Op::AreaWeighted, Op::Reset];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Harden => tl!("Harden Normals"),
            Op::Average => tl!("Average Normals"),
            Op::AreaWeighted => tl!("Average Normals by Face Area"),
            Op::Reset => tl!("Reset Normals"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Harden => "mesh.harden_normals",
            Op::Average => "mesh.average_normals",
            Op::AreaWeighted => "mesh.area_weighted_normals",
            Op::Reset => "mesh.reset_normals",
        }
    }
    fn mode(self) -> NormalMode {
        match self {
            Op::Harden => NormalMode::Harden,
            Op::Average => NormalMode::Average,
            Op::AreaWeighted => NormalMode::AreaWeighted,
            Op::Reset => NormalMode::Reset,
        }
    }
}

/// The selected components in vertex, edge or face mode; the whole mesh in object mode or with
/// nothing selected.
pub fn run(app: &mut ModelApp, op: Op) {
    let elements = match app.mode {
        SelectMode::Vertex => Elements::Vertices,
        SelectMode::Edge => Elements::Edges,
        SelectMode::Face | SelectMode::Object => Elements::Faces,
    };
    let ids: Vec<u32> = if app.mode == SelectMode::Object { Vec::new() } else { app.components.iter().copied().collect() };
    app.add_step(StepOp::SetNormals { mode: op.mode(), elements, ids });
}
