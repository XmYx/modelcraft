//! Reconstruct Lower Levels: the dense mesh being sculpted becomes the top detail level over the
//! coarse levels it was subdivided from. The status bar (a live region) says how many levels
//! were found, or why there are none.

use modelcraft_engine::{Command, DetailOp};

use crate::app::ModelApp;

pub fn reconstruct(app: &mut ModelApp) {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else {
        app.status = crate::tl!("Detail levels and shape layers work in the Sculpt workspace");
        return;
    };
    if app.run(Command::SculptDetail { id, op: DetailOp::Reconstruct }) {
        let levels = app.doc.sculpt_layer(id).map(|l| l.level).unwrap_or(0);
        app.status = crate::tlf!("Reconstructed {levels} lower levels: this is level {levels}", levels = levels);
    }
}
