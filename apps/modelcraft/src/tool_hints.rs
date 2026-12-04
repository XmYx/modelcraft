//! What the current tool does, said in the status line next to the last result.
//!
//! The hint follows the workspace, the mode and the tool (or the brush when sculpting), and names
//! the modifier keys the viewport really reads. It is plain text, not a live region: it changes
//! with every tool switch, and the result of each action is announced already.

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode, Tool, Workspace};

/// The hint for what the viewport does now, if any.
pub fn hint(app: &ModelApp) -> Option<String> {
    match app.workspace {
        Workspace::Sculpt => {
            if app.doc.sculpt.is_none() {
                return Some(tl!("Select a mesh to sculpt it"));
            }
            Some(crate::tlf!(
                "{brush}: drag over the surface. Ctrl inverts, Shift smooths; {smaller} and {bigger} change the size",
                brush = crate::actions::brush_label(app.brush.kind),
                smaller = Action::BrushSmaller.shortcut_text(app),
                bigger = Action::BrushBigger.shortcut_text(app),
            ))
        }
        w if w.models() => Some(tool_hint(app, app.tool)),
        _ => None,
    }
}

/// What `tool` does in the viewport (also the tool buttons' tooltips).
pub fn tool_hint(app: &ModelApp, tool: Tool) -> String {
    let numbers = Action::TransformDialog.shortcut_text(app);
    let what = if app.mode == SelectMode::Object { tl!("objects") } else { tl!("components") };
    match tool {
        Tool::Select => crate::tlf!("Select: click {what} to select them, Shift+click adds or removes", what = what),
        Tool::Move => crate::tlf!(
            "Move: drag an axis handle to move along it or the centre to move freely; Ctrl switches snapping; {numbers} types the numbers",
            numbers = numbers
        ),
        Tool::Rotate => {
            crate::tlf!("Rotate: drag a handle to turn around its axis; Ctrl switches snapping; {numbers} types the angles", numbers = numbers)
        }
        Tool::Transform => crate::tlf!(
            "Transform: drag an arrow to move, a ring to rotate, a square end to scale, the centre to move freely; Ctrl switches snapping; {numbers} types the numbers",
            numbers = numbers
        ),
        Tool::Scale => crate::tlf!(
            "Scale: drag a handle to scale along its axis or the centre to scale evenly; Ctrl switches snapping; {numbers} types the sizes",
            numbers = numbers
        ),
    }
}
