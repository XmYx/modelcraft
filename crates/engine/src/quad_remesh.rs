//! What a `quad_remesh` command runs on: the evaluated surface of the source, its density (from
//! the sculpt mask, the vertex colours or weights in the command) and the curves of the guide
//! splines taken into the source's own space ([`Document::quad_remesh_job`]).
//!
//! The remesh itself ([`modelcraft_ops::quad_remesh`]) can run anywhere: the app runs it on a
//! worker thread with progress and cancel, then hands the result over with
//! [`Document::ready_quad_remesh`] and executes the command, which uses that result when its job
//! is the same and computes it otherwise. A replay of the journal computes it again; the remesh
//! is deterministic, so it makes the same mesh.

use std::collections::HashSet;
use std::sync::Arc;

use modelcraft_ops::PolyMesh;
use modelcraft_ops::quad_remesh::{GuideCurve, QuadRemeshOptions};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};

use crate::command::Command;
use crate::document::{Document, EngineError, invalid};

/// Most guide splines one quad remesh takes.
pub const MAX_GUIDE_SPLINES: usize = 64;

/// The input of one quad remesh.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadRemeshJob {
    /// The object remeshed.
    pub source: ObjectId,
    /// Its evaluated surface, in its own space.
    pub mesh: Arc<PolyMesh>,
    pub options: QuadRemeshOptions,
}

impl Document {
    /// The input a `quad_remesh` command runs on, checked: a mesh object, a density its source
    /// can give, spline objects as guides.
    pub fn quad_remesh_job(&mut self, cmd: &Command) -> Result<QuadRemeshJob, EngineError> {
        let Command::QuadRemesh { id, target_faces, edge_length, crease_angle, guides, symmetry, density, guide_splines } = cmd else {
            return invalid("not a quad remesh command");
        };
        let id = *id;
        let Some(o) = self.scene.get(id) else { return Err(SceneError::NoObject(id).into()) };
        if !matches!(o.kind, ObjectKind::Mesh { .. } | ObjectKind::SmoothCage { .. }) {
            return invalid("quad remesh needs a mesh object");
        }
        self.sync_sculpt();
        let mesh = self.eval.evaluate(&self.scene, id).mesh;
        let density = match density {
            None => None,
            Some(spec) => {
                let mask = crate::hair::sculpt_mask(self, id, mesh.vertex_count());
                Some(spec.resolve(&mesh, mask.as_deref()).map_err(|e| EngineError::Invalid(e.to_string()))?)
            }
        };
        if guide_splines.len() > MAX_GUIDE_SPLINES {
            return invalid(format!("{} guide splines; quad remesh takes at most {MAX_GUIDE_SPLINES}", guide_splines.len()));
        }
        // The splines as placed in the scene, in the source's own space.
        let to_mesh = self.scene.world_matrix(id).inverse();
        let mut guide_curves = Vec::new();
        let mut seen = HashSet::new();
        for s in guide_splines {
            if !seen.insert(*s) {
                continue;
            }
            let Some(curve) = self.eval.spline(&self.scene, *s) else {
                return invalid(format!("object {} is not a spline to follow", s.0));
            };
            if let Some(e) = &curve.error {
                return invalid(format!("the spline cannot be used: {e}"));
            }
            let m = to_mesh * self.scene.world_matrix(*s);
            for line in &curve.lines {
                guide_curves.push(GuideCurve { points: line.points.iter().map(|p| m.transform_point3(*p).to_array()).collect(), closed: line.closed });
            }
        }
        Ok(QuadRemeshJob {
            source: id,
            mesh,
            options: QuadRemeshOptions {
                target_faces: *target_faces,
                edge_length: *edge_length,
                crease_angle: *crease_angle,
                guides: guides.clone(),
                symmetry_x: *symmetry,
                density,
                guide_curves,
            },
        })
    }

    /// Hand over a result computed elsewhere for `job`: the next `quad_remesh` command whose job
    /// is the same uses it instead of computing it again (any other command leaves it waiting,
    /// and a different job drops it).
    pub fn ready_quad_remesh(&mut self, job: QuadRemeshJob, result: PolyMesh) {
        self.quad_ready = Some((job, result));
    }
}
