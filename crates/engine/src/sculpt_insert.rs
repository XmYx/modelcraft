//! Brushes that add geometry to the mesh being sculpted (`Command::SculptInsert`,
//! `Command::SculptTube`): a copy of a built-in part or of another mesh object stood on the
//! surface, or a tube along a stroke. Both become new shells in a new patch of the sculpt, one
//! undo step each, replayed exactly from the command (the tube's points are in it).

use modelcraft_scene::{ObjectId, SceneError};
use modelcraft_sculpt::Symmetry;
use modelcraft_sculpt::insert::{self, Part, PartShape, Placement, TubeSpec};
use serde::{Deserialize, Serialize};

use crate::command::{Command, Outcome};
use crate::document::{Document, EngineError, invalid};
use crate::undo::UndoEntry;

/// What an insert copies: a built-in part (`"sphere"`) or a mesh object (`{"object": 3}`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InsertPart {
    Builtin(PartShape),
    Object { object: ObjectId },
}

impl Default for InsertPart {
    fn default() -> Self {
        InsertPart::Builtin(PartShape::Sphere)
    }
}

fn err(e: insert::InsertError) -> EngineError {
    EngineError::Invalid(e.to_string())
}

impl Document {
    /// Run `SculptInsert` or `SculptTube`.
    pub(crate) fn sculpt_add(&mut self, cmd: &Command) -> Result<Outcome, EngineError> {
        let (id, symmetry) = match cmd {
            Command::SculptInsert { id, symmetry, .. } | Command::SculptTube { id, symmetry, .. } => (*id, *symmetry),
            _ => return invalid("not an insert"),
        };
        self.ensure_session(id)?;
        // Detail levels and shape layers keep one value per vertex of fixed triangles.
        if let Some(l) = self.sculpt_layer(id) {
            if l.level != 0 || !l.finer.is_empty() {
                return invalid("parts and tubes go on the base detail level only, with no finer levels kept");
            }
            if !l.shapes.is_empty() {
                return invalid("merge or remove the shape layers before adding parts or tubes");
            }
            if !l.hidden.is_empty() {
                return invalid("show everything before adding parts or tubes");
            }
        }
        // A mesh object to copy, in its own space.
        let source = match cmd {
            Command::SculptInsert { part: InsertPart::Object { object }, .. } => {
                if *object == id {
                    return invalid("an object cannot be inserted into itself");
                }
                if self.scene.get(*object).is_none() {
                    return Err(SceneError::NoObject(*object).into());
                }
                let mesh = self.eval.evaluate(&self.scene, *object).mesh;
                Some(Part::from_mesh(&mesh).map_err(err)?)
            }
            _ => None,
        };
        let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
        let geometry = match cmd {
            Command::SculptInsert { part, place, .. } => {
                let m = place.matrix(s.mesh.max_insert_size()).map_err(err)?;
                let part = match (part, source) {
                    (InsertPart::Builtin(shape), _) => Part::builtin(*shape),
                    (InsertPart::Object { .. }, Some(p)) => p,
                    (InsertPart::Object { .. }, None) => return invalid("the object has no surface"),
                };
                part.transformed(m)
            }
            Command::SculptTube { tube, .. } => insert::tube(tube, s.mesh.max_insert_size() * 0.5).map_err(err)?,
            _ => return invalid("not an insert"),
        };
        let change = s.mesh.add_geometry(&geometry, &symmetry).map_err(err)?;
        s.unsynced = true;
        self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id, change });
        Ok(Outcome::default())
    }
}

/// A tube command for `id` along `points` (object space).
pub fn tube_command(id: ObjectId, tube: TubeSpec, symmetry: Symmetry) -> Command {
    Command::SculptTube { id, tube, symmetry }
}

/// An insert command for `id`.
pub fn insert_command(id: ObjectId, part: InsertPart, place: Placement, symmetry: Symmetry) -> Command {
    Command::SculptInsert { id, part, place, symmetry }
}
