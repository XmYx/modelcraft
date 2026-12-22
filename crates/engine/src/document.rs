//! The document and command execution.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use modelcraft_formats::exchange::{self, Item, Kind};
use modelcraft_formats::{FormatError, journal, project, uvlayout};
use modelcraft_ops::deform::Deformer;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{Array, Cloner, Evaluator, Field, Modifier, ObjectId, ObjectKind, Scene, SceneError, SculptLayer, Source, Step, StepOp};
use modelcraft_sculpt::{BrushSettings, Dab, SculptMesh};

use crate::command::{Command, MAX_BATCH, MAX_BATCH_DEPTH, MaskOp, Outcome};
use crate::undo::{UndoEntry, UndoStack};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error("{0}")]
    Invalid(String),
}

pub(crate) fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

/// Largest file the importer reads.
pub const MAX_IMPORT_BYTES: u64 = 2 << 30;

/// An object being sculpted: its sculpt layer lives here until synced back into the scene.
pub struct SculptSession {
    pub id: ObjectId,
    pub step_id: u64,
    pub mesh: SculptMesh,
    /// The layer already carried its own triangles (live detail) when the session began.
    had_topology: bool,
    /// The mesh's triangle revision last written to the layer.
    topo_synced: u64,
    /// The scene's layer is older than `mesh`.
    pub unsynced: bool,
}

/// Where an open undo group started.
struct GroupStart {
    label: String,
    /// `undo.len() + undo.dropped` when the group began, so entries dropped for memory do not
    /// shift the count.
    mark: usize,
}

pub struct Document {
    pub scene: Scene,
    pub eval: Evaluator,
    pub undo: UndoStack,
    pub path: Option<PathBuf>,
    /// Changed since the last save.
    pub dirty: bool,
    pub sculpt: Option<SculptSession>,
    /// What the user does, while a macro is being recorded.
    recorder: Option<crate::record::Recorder>,
    journal: Option<journal::Journal>,
    replaying: bool,
    /// Open undo groups ([`Document::begin_group`]), innermost last.
    groups: Vec<GroupStart>,
    /// Journal entries found next to an opened file, waiting for [`Document::recover`].
    pub pending_recovery: usize,
    /// The frame the journal last recorded (scrubbing is journaled lazily, see `execute`).
    journal_frame: f64,
    /// Store the undo history in saved files, so the next session can undo past the open.
    pub keep_history: bool,
    /// Largest history (in command bytes) a save stores; older steps are left out.
    pub history_max_bytes: usize,
    /// What happened to the stored history on open, for the status bar.
    pub history_note: Option<String>,
    /// Counts the changes made in this session (control clients watch it).
    pub revision: u64,
    /// Counts the changes other than going to a frame (cached playback watches it).
    pub edits: u64,
    /// A bake that ran elsewhere, waiting for the `bake` command to store it ([`Document::store_bake`]).
    pub(crate) sim_ready: Option<crate::sim_bake::BakeResult>,
    /// A quad remesh that ran elsewhere, waiting for the `quad_remesh` command of the same job
    /// ([`Document::ready_quad_remesh`]).
    pub(crate) quad_ready: Option<(crate::quad_remesh::QuadRemeshJob, modelcraft_ops::PolyMesh)>,
    /// Bytes the command being run keeps beyond the scene snapshot's estimate (texture paint
    /// tiles it did not share with the scene before); added to its undo entry.
    pub(crate) undo_extra_bytes: usize,
}

/// Default bound on the history a save stores: 256 MiB of commands.
pub const DEFAULT_HISTORY_MAX_BYTES: usize = 256 << 20;

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Document {
            scene: Scene::new(),
            eval: Evaluator::new(),
            undo: UndoStack::default(),
            path: None,
            dirty: false,
            sculpt: None,
            journal: None,
            recorder: None,
            replaying: false,
            groups: Vec::new(),
            pending_recovery: 0,
            journal_frame: 0.0,
            keep_history: true,
            history_max_bytes: DEFAULT_HISTORY_MAX_BYTES,
            history_note: None,
            revision: 0,
            edits: 0,
            sim_ready: None,
            quad_ready: None,
            undo_extra_bytes: 0,
        }
    }

    pub fn from_scene(scene: Scene) -> Self {
        let journal_frame = scene.anim.frame;
        let mut d = Document { scene, journal_frame, ..Self::new() };
        d.undo.set_base(d.scene.clone());
        d
    }

    /// Go to a frame and pose the scene there. Not an undo step and not a change to save; the
    /// journal records the frame with the next command that depends on it.
    pub fn set_frame(&mut self, frame: f64) {
        self.scene.set_frame(frame);
    }

    /// Open a project. If a journal of unsaved work lies next to it, `pending_recovery` says how
    /// many commands it holds; call [`Document::recover`] to replay them or
    /// [`Document::discard_recovery`] to drop them.
    ///
    /// When the file stores an undo history, it is rebuilt by replaying its commands on the
    /// stored base scene; if the replay does not reproduce the saved scene exactly, the history is
    /// dropped, the saved scene opens as it is, and `history_note` says why.
    pub fn open(path: &Path) -> Result<Document, EngineError> {
        Self::open_with(path, true)
    }

    /// Open a project as it was saved, without rebuilding its stored undo history: the history
    /// is not read or replayed, so a file with thousands of steps opens as fast as one without.
    /// Undo starts at the open. Batch tools that only read or render use this.
    pub fn open_without_history(path: &Path) -> Result<Document, EngineError> {
        Self::open_with(path, false)
    }

    fn open_with(path: &Path, with_history: bool) -> Result<Document, EngineError> {
        let (scene, history) = if with_history { project::open_with_history::<Command>(path)? } else { (project::open(path)?, project::HistoryRead::None) };
        let mut d = match history {
            project::HistoryRead::None => Document::from_scene(scene),
            project::HistoryRead::Dropped(why) => {
                let mut d = Document::from_scene(scene);
                d.history_note = Some(format!("The undo history in the file could not be read ({why}); it starts here."));
                d
            }
            project::HistoryRead::Found(h) => {
                let steps = h.done.len();
                match Document::rebuilt(*h, &scene) {
                    Ok(d) => {
                        let mut d = d;
                        d.history_note = (steps > 0).then(|| format!("Restored {steps} undo steps from the last session."));
                        d
                    }
                    Err(why) => {
                        let mut d = Document::from_scene(scene);
                        d.history_note = Some(format!("The undo history in the file was left out ({why}); it starts here."));
                        d
                    }
                }
            }
        };
        d.path = Some(path.to_path_buf());
        let jp = journal::path_for(path);
        if jp.is_file() {
            d.pending_recovery = journal::read::<Command>(&jp).map(|v| v.len()).unwrap_or(0);
        }
        if d.pending_recovery == 0 {
            d.journal = journal::Journal::create(&jp).ok();
        }
        Ok(d)
    }

    /// Rebuild a document with its undo history: replay `done` and `undone` on the base, undo
    /// the `undone` part, and check that the result is the `saved` scene.
    fn rebuilt(h: project::History<Command>, saved: &Scene) -> Result<Document, String> {
        let mut d = Document::from_scene(h.base);
        d.replaying = true;
        let redo = h.undone.len();
        for (n, c) in h.done.into_iter().chain(h.undone).enumerate() {
            if matches!(c, Command::Undo | Command::Redo | Command::EndSculpt) {
                return Err(format!("step {} is not an edit", n + 1));
            }
            let label = c.label();
            d.execute(c).map_err(|e| format!("step {} ({label}) failed: {e}", n + 1))?;
        }
        for _ in 0..redo {
            d.undo_once();
        }
        d.sync_sculpt();
        d.sculpt = None;
        d.replaying = false;
        d.dirty = false;
        // Going to a frame is not an undo step, so the replay ends on the frame of the last edit;
        // the saved scene is posed at the frame it was saved on.
        if d.scene.anim.frame != saved.anim.frame {
            d.scene.set_frame(saved.anim.frame);
        }
        if !same_content(&d.scene, saved) {
            return Err("replaying it does not give the saved scene".into());
        }
        // The saved scene is the truth; keep it (revisions included) with the rebuilt stack.
        d.scene = saved.clone();
        d.eval = Evaluator::new();
        Ok(d)
    }

    /// Replay the journal found by [`Document::open`] (or at `journal_path`).
    pub fn recover_from(&mut self, journal_path: &Path) -> Result<usize, EngineError> {
        let cmds: Vec<Command> = journal::read(journal_path)?;
        self.replaying = true;
        let mut n = 0;
        for c in &cmds {
            // A command that fails during replay failed the same way originally.
            if self.execute(c.clone()).is_ok() {
                n += 1;
            }
        }
        self.replaying = false;
        self.journal = journal::Journal::append(journal_path, cmds.len() as u64).ok();
        self.pending_recovery = 0;
        self.dirty = n > 0;
        Ok(n)
    }

    pub fn recover(&mut self) -> Result<usize, EngineError> {
        let Some(p) = self.path.clone() else { return invalid("the document has no file") };
        self.recover_from(&journal::path_for(&p))
    }

    pub fn discard_recovery(&mut self) {
        if let Some(p) = &self.path {
            self.journal = journal::Journal::create(&journal::path_for(p)).ok();
        }
        self.pending_recovery = 0;
    }

    /// Stop journaling (batch tools that save explicitly); an empty journal file is removed.
    pub fn detach_journal(&mut self) {
        if let Some(j) = self.journal.take() {
            let p = j.path().to_path_buf();
            drop(j);
            if std::fs::metadata(&p).is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    /// Journal every following command to `path` (truncating it).
    pub fn attach_journal(&mut self, path: &Path) -> Result<(), EngineError> {
        self.journal = Some(journal::Journal::create(path)?);
        Ok(())
    }

    pub fn journal_path(&self) -> Option<&Path> {
        self.journal.as_ref().map(|j| j.path())
    }

    /// Write the scene to `snapshot` and restart the journal next to it (autosave of an
    /// untitled document).
    pub fn checkpoint(&mut self, snapshot: &Path) -> Result<(), EngineError> {
        self.sync_sculpt();
        project::save_with_history(&self.scene, self.stored_history().as_ref(), snapshot)?;
        self.journal = Some(journal::Journal::create(&journal::path_for(snapshot))?);
        Ok(())
    }

    /// The history a save stores, if any (see [`Document::keep_history`]).
    fn stored_history(&self) -> Option<project::History<Command>> {
        if !self.keep_history {
            return None;
        }
        self.undo.persisted(self.history_max_bytes).map(|(base, done, undone)| project::History { base, done, undone })
    }

    pub fn save(&mut self) -> Result<(), EngineError> {
        let Some(p) = self.path.clone() else { return invalid("choose a file name first") };
        self.save_as(&p)
    }

    /// Atomic save; the journal restarts empty next to the new file.
    pub fn save_as(&mut self, path: &Path) -> Result<(), EngineError> {
        self.sync_sculpt();
        project::save_with_history(&self.scene, self.stored_history().as_ref(), path)?;
        self.path = Some(path.to_path_buf());
        self.journal = journal::Journal::create(&journal::path_for(path)).ok();
        self.dirty = false;
        Ok(())
    }

    pub fn sync_journal(&mut self) {
        if let Some(j) = &mut self.journal {
            let _ = j.sync();
        }
    }

    fn log(&mut self, cmd: &Command) {
        if self.replaying {
            return;
        }
        if let Some(j) = &mut self.journal
            && j.write(cmd).is_err()
        {
            // A journal that cannot be written is dropped rather than retried every command.
            self.journal = None;
        }
    }

    // ---- sculpt session ----

    /// Write the session's positions and mask back into the scene's sculpt layer.
    pub fn sync_sculpt(&mut self) {
        let Some(s) = &mut self.sculpt else { return };
        if !s.unsynced {
            return;
        }
        s.unsynced = false;
        let (pos, mask) = (Arc::new(s.mesh.positions.clone()), Arc::new(s.mesh.mask.clone()));
        let (id, step_id) = (s.id, s.step_id);
        // Live detail changed the triangles: the layer takes them over (or gives them back
        // when every live stroke has been undone).
        let topology = (s.mesh.topology_rev() != s.topo_synced).then(|| {
            s.topo_synced = s.mesh.topology_rev();
            if s.mesh.topology_changed() || s.had_topology { s.mesh.to_poly_mesh().ok().filter(|m| m.vertex_count() == pos.len()).map(Arc::new) } else { None }
        });
        if let Ok(o) = self.scene.edit(id)
            && let ObjectKind::Mesh { steps, .. } = &mut o.kind
            && let Some(step) = steps.iter_mut().find(|st| st.id == step_id)
            && let StepOp::Sculpt { layer } = &mut step.op
        {
            layer.positions = pos;
            layer.mask = mask;
            if let Some(t) = topology {
                layer.topology = t;
                // The faces changed with the triangles: patches kept on the layer follow.
                if !layer.patches.is_empty() {
                    layer.patches = Arc::new(s.mesh.face_patches());
                }
            }
        }
    }

    /// Make sure a session exists for `id` when its last step is a sculpt layer (no scene change).
    pub fn ensure_session(&mut self, id: ObjectId) -> Result<(), EngineError> {
        if self.sculpt.as_ref().is_some_and(|s| s.id == id) {
            return Ok(());
        }
        self.sync_sculpt();
        self.sculpt = None;
        let o = self.scene.get(id).ok_or(SceneError::NoObject(id))?;
        let steps = o.steps();
        let Some((last, Step { id: step_id, op: StepOp::Sculpt { layer }, .. })) = steps.len().checked_sub(1).and_then(|i| steps.get(i).map(|s| (i, s))) else {
            return invalid("the object has no sculpt layer");
        };
        let (step_id, layer) = (*step_id, layer.clone());
        let input = match &layer.topology {
            Some(t) => Arc::clone(t),
            None => self.eval.steps_output(&self.scene, id, last).mesh,
        };
        let input = crate::layers::level_mesh(&input, layer.level)?;
        if layer.positions.len() != input.vertex_count() {
            return invalid("the sculpt layer no longer matches the mesh (an earlier step changed the vertex count)");
        }
        let mut mesh = SculptMesh::new(&input, Some(&layer.positions), Some(&layer.mask));
        mesh.set_morph((!layer.morph.is_empty()).then(|| Arc::clone(&layer.morph)));
        if layer.patches.len() == mesh.face_count() {
            mesh.set_face_patches(&layer.patches);
        }
        if layer.hidden.len() == mesh.face_count() {
            mesh.set_face_hidden(&layer.hidden);
        }
        self.sculpt = Some(SculptSession { id, step_id, mesh, unsynced: false, had_topology: layer.topology.is_some(), topo_synced: 0 });
        Ok(())
    }

    /// After the scene's sculpt layer changed under the session: reuse the session when only
    /// positions moved, rebuild it when the detail level (the topology) changed.
    fn refresh_session(&mut self, id: ObjectId) -> Result<(), EngineError> {
        let positions = self.sculpt_layer(id).map(|l| (Arc::clone(&l.positions), Arc::clone(&l.morph)));
        let same = match (&mut self.sculpt, positions) {
            (Some(s), Some((p, morph))) if s.id == id => {
                s.unsynced = false;
                s.mesh.set_morph((!morph.is_empty()).then_some(morph));
                s.mesh.set_positions(&p)
            }
            _ => false,
        };
        if !same {
            self.sculpt = None;
            self.ensure_session(id)?;
        }
        Ok(())
    }

    /// Why live detail cannot be used on `id` right now (None: it can). Detail levels and shape
    /// layers hold one value per vertex of fixed triangles, which live detail would change.
    pub fn live_detail_blocked(&self, id: ObjectId) -> Option<&'static str> {
        let l = self.sculpt_layer(id)?;
        if l.level != 0 || !l.finer.is_empty() {
            Some("live detail needs a single detail level: use Collapse to This Level first")
        } else if !l.shapes.is_empty() {
            Some("merge or remove the shape layers before using live detail")
        } else if !l.hidden.is_empty() {
            Some("show everything before using live detail")
        } else {
            None
        }
    }

    /// Interactive stroke: begin (requires a session).
    pub fn stroke_begin(&mut self, mut brush: BrushSettings) -> bool {
        // A drag stroke re-places its dab on every move, which live detail cannot take back.
        if brush.live_detail.is_some()
            && (brush.stroke == modelcraft_sculpt::StrokeMode::Drag || self.sculpt.as_ref().is_some_and(|s| self.live_detail_blocked(s.id).is_some()))
        {
            brush.live_detail = None;
        }
        match &mut self.sculpt {
            Some(s) => {
                s.mesh.set_pictures(&self.scene.stamps);
                s.mesh.begin_stroke(brush);
                true
            }
            None => false,
        }
    }

    pub fn stroke_dab(&mut self, dab: Dab) {
        if let Some(s) = &mut self.sculpt {
            s.mesh.dab(dab);
            s.unsynced = true;
        }
    }

    /// Take back what the open stroke has done so far (drag strokes).
    pub fn stroke_rewind(&mut self) -> bool {
        self.sculpt.as_mut().is_some_and(|s| s.mesh.rewind_stroke())
    }

    /// Finish the stroke: one undo entry and one journal line.
    pub fn stroke_end(&mut self) {
        let Some(s) = &mut self.sculpt else { return };
        let id = s.id;
        let Some((change, stroke)) = s.mesh.end_stroke() else { return };
        if change.is_empty() {
            return;
        }
        let cmd = Command::SculptStroke { id, stroke };
        self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id, change });
        self.log(&cmd);
        if let Some(rec) = self.recorder.as_mut().filter(|r| !r.paused) {
            rec.push(crate::record::Recorded {
                label: None,
                commands: vec![crate::record::RecordedCommand { command: cmd.clone(), created: Vec::new() }],
                undoable: true,
            });
        }
        self.dirty = true;
        self.revision += 1;
        self.edits += 1;
        self.sync_boolean_part();
    }

    // ---- execution ----

    /// Run a command: apply it, record undo, write the journal (and the macro recording, if one
    /// is running).
    pub fn execute(&mut self, cmd: Command) -> Result<Outcome, EngineError> {
        if self.recorder.as_ref().is_none_or(|r| r.paused) {
            return self.execute_command(cmd);
        }
        let before = self.undo_mark();
        let in_group = !self.groups.is_empty();
        let frame = self.scene.anim.frame;
        let saved = cmd.clone();
        let result = self.execute_command(cmd);
        if let Ok(out) = &result {
            self.record(saved, out.created.clone(), before, in_group, frame);
        }
        result
    }

    // ---- macro recording ----

    /// Start recording what is executed from now on (see [`crate::record`]).
    pub fn start_recording(&mut self) {
        self.recorder = Some(crate::record::Recorder::new(self.scene.anim.frame));
    }

    pub fn is_recording(&self) -> bool {
        self.recorder.is_some()
    }

    /// Steps recorded so far.
    pub fn recording_steps(&self) -> usize {
        self.recorder.as_ref().map_or(0, |r| r.len())
    }

    /// Stop recording and hand back the record.
    pub fn stop_recording(&mut self) -> Option<crate::record::Recorder> {
        self.recorder.take()
    }

    /// Record nothing while `paused` (for changes the user did not make, such as callbacks).
    pub fn pause_recording(&mut self, paused: bool) {
        if let Some(r) = &mut self.recorder {
            r.paused = paused;
        }
    }

    fn record(&mut self, cmd: Command, created: Vec<ObjectId>, before: usize, in_group: bool, frame: f64) {
        use crate::record::{Recorded, RecordedCommand};
        let made = self.undo_mark() > before;
        let now = self.scene.anim.frame;
        let Some(rec) = self.recorder.as_mut() else { return };
        let single =
            |command: Command, created: Vec<ObjectId>, undoable: bool| Recorded { label: None, commands: vec![RecordedCommand { command, created }], undoable };
        match &cmd {
            Command::Undo => rec.undo(),
            Command::Redo => rec.redo(),
            Command::Anim(crate::anim::AnimCommand::SetTime { .. }) => {
                rec.note_frame(now);
                if !in_group {
                    rec.push(single(cmd, created, false));
                }
            }
            _ => {
                if in_group {
                    rec.in_group(cmd, created);
                    return;
                }
                // The frame is part of the state a command may depend on: note it first.
                if rec.frame() != frame {
                    rec.note_frame(frame);
                    rec.push(single(Command::Anim(crate::anim::AnimCommand::SetTime { frame }), Vec::new(), false));
                }
                if made {
                    rec.push(single(cmd, created, true));
                } else if matches!(cmd, Command::BeginSculpt { .. } | Command::EndSculpt | Command::SculptTopoPairs { .. }) {
                    rec.push(single(cmd, created, false));
                }
            }
        }
    }

    fn execute_command(&mut self, cmd: Command) -> Result<Outcome, EngineError> {
        // Scrubbing is not journaled; record the frame before a command that may depend on it.
        if !self.replaying && self.scene.anim.frame != self.journal_frame && !matches!(cmd, Command::Anim(crate::anim::AnimCommand::SetTime { .. })) {
            self.journal_frame = self.scene.anim.frame;
            self.log(&Command::Anim(crate::anim::AnimCommand::SetTime { frame: self.journal_frame }));
        }
        if !self.groups.is_empty() && matches!(cmd, Command::Undo | Command::Redo) {
            return invalid("undo and redo are not available inside an undo group");
        }
        let out = match &cmd {
            Command::Anim(crate::anim::AnimCommand::SetTime { frame }) => {
                if !frame.is_finite() {
                    return invalid("the frame must be a finite number");
                }
                self.set_frame(*frame);
                self.journal_frame = self.scene.anim.frame;
                self.log(&cmd);
                return Ok(Outcome::default());
            }
            Command::Undo => {
                self.undo_once();
                Outcome::default()
            }
            Command::Redo => {
                self.redo_once();
                Outcome::default()
            }
            Command::BeginSculpt { id } => {
                let id = *id;
                let needs_layer = !matches!(self.scene.get(id).ok_or(SceneError::NoObject(id))?.steps().last(), Some(Step { op: StepOp::Sculpt { .. }, .. }));
                if !matches!(self.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                    return invalid("only mesh objects can be sculpted");
                }
                if let Some(o) = self.scene.get(id).filter(|o| o.locked) {
                    return invalid(format!("{} is locked; unlock it first", o.name));
                }
                if needs_layer {
                    let input = self.eval.steps_output(&self.scene, id, usize::MAX).mesh;
                    let layer = SculptLayer::new(input.positions().to_vec());
                    self.scene_change(&cmd, |doc| {
                        let sid = doc.scene.fresh_id();
                        if let ObjectKind::Mesh { steps, .. } = &mut doc.scene.edit(id)?.kind {
                            steps.push(Step { id: sid, enabled: true, op: StepOp::Sculpt { layer } });
                        }
                        Ok(Outcome::default())
                    })?;
                }
                self.ensure_session(id)?;
                Outcome::default()
            }
            Command::EndSculpt => {
                self.sync_sculpt();
                self.sculpt = None;
                Outcome::default()
            }
            Command::SculptStroke { id, stroke } => {
                self.ensure_session(*id)?;
                if stroke.brush.live_detail.is_some()
                    && let Some(why) = self.live_detail_blocked(*id)
                {
                    return invalid(why);
                }
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                s.mesh.set_pictures(&self.scene.stamps);
                let change = s.mesh.replay(stroke);
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id: *id, change });
                }
                Outcome::default()
            }
            Command::SculptMask { id, op } => {
                self.ensure_session(*id)?;
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                let change = match op {
                    MaskOp::Clear => s.mesh.mask_all(0.0),
                    MaskOp::Fill => s.mesh.mask_all(1.0),
                    MaskOp::Invert => s.mesh.mask_invert(),
                    MaskOp::Patch { triangle } => s.mesh.mask_patch(*triangle),
                    MaskOp::Blur => s.mesh.mask_blur(),
                    MaskOp::Sharpen => s.mesh.mask_sharpen(),
                    MaskOp::Grow => s.mesh.mask_grow(),
                    MaskOp::Shrink => s.mesh.mask_shrink(),
                    MaskOp::Hollows => s.mesh.mask_by_bend(false),
                    MaskOp::Ridges => s.mesh.mask_by_bend(true),
                    MaskOp::Occlusion => s.mesh.mask_by_occlusion(),
                };
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id: *id, change });
                }
                Outcome::default()
            }
            Command::SculptRegion { id, region, action: action @ (crate::groups::RegionAction::Mask | crate::groups::RegionAction::Unmask) } => {
                self.ensure_session(*id)?;
                if !region.is_valid() {
                    return invalid("the region needs 3 to 4096 corners with finite numbers");
                }
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                if s.mesh.in_stroke() {
                    return invalid("finish the stroke first");
                }
                let change = s.mesh.mask_region(region, if *action == crate::groups::RegionAction::Mask { 1.0 } else { 0.0 });
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id: *id, change });
                }
                Outcome::default()
            }
            Command::SculptClip { id, point, normal } => {
                self.ensure_session(*id)?;
                if !point.is_finite() || !normal.is_finite() || normal.length_squared() == 0.0 {
                    return invalid("the plane needs a finite point and a normal with a length");
                }
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                if s.mesh.in_stroke() {
                    return invalid("finish the stroke first");
                }
                let change = s.mesh.clip_plane(*point, *normal);
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id: *id, change });
                }
                Outcome::default()
            }
            Command::SculptProject { id, source, reach } => {
                let (id, source) = (*id, *source);
                self.ensure_session(id)?;
                if source == id {
                    return invalid("an object cannot be projected onto itself");
                }
                if reach.is_some_and(|r| !(r.is_finite() && r > 0.0)) {
                    return invalid("the reach must be a number above zero");
                }
                if self.scene.get(source).is_none() {
                    return Err(SceneError::NoObject(source).into());
                }
                let mesh = self.eval.evaluate(&self.scene, source).mesh;
                if mesh.face_count() == 0 {
                    return invalid("the source object has no surface");
                }
                // The source, in the space of the object being sculpted.
                let to_target = self.scene.world_matrix(id).inverse() * self.scene.world_matrix(source);
                let mut moved = (*mesh).clone();
                moved.map_positions(|_, p| to_target.transform_point3(p));
                let surface = SculptMesh::new(&moved, None, None);
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                if s.mesh.in_stroke() {
                    return invalid("finish the stroke first");
                }
                let size = s.mesh.positions.iter().fold((glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
                let reach = reach.unwrap_or(((size.1 - size.0).length() * 0.1).max(1e-6));
                let change = s.mesh.project_onto(&surface, reach);
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id, change });
                }
                Outcome::default()
            }
            Command::SculptTopoPairs { id, edge, axis } => {
                self.ensure_session(*id)?;
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                if s.mesh.in_stroke() {
                    return invalid("finish the stroke first");
                }
                s.mesh.find_topo_pairs(edge.map(|[a, b]| (a, b)), usize::from(*axis)).map_err(|e| EngineError::Invalid(e.to_string()))?;
                Outcome::default()
            }
            Command::SculptDeform { id, deformer, axis, center } => {
                let id = *id;
                self.ensure_session(id)?;
                if !crate::sculpt_deform::fits(deformer) {
                    return invalid(format!("a sculpt deform takes one of: {}", crate::sculpt_deform::KINDS.join(", ")));
                }
                let Some(s) = &mut self.sculpt else { return invalid("not sculpting") };
                if s.mesh.in_stroke() {
                    return invalid("finish the stroke first");
                }
                let center = center.unwrap_or_else(|| s.mesh.bounds_center());
                let Some(frame) = crate::sculpt_deform::frame(axis.unwrap_or(glam::Vec3::Y), center) else {
                    return invalid("the axis must be a direction and the centre a point");
                };
                let targets = crate::sculpt_deform::targets(&s.mesh.positions, deformer, frame);
                let change = s.mesh.move_to(&targets);
                s.unsynced = true;
                if !change.is_empty() {
                    self.undo.push(UndoEntry::Sculpt { label: cmd.label(), cmd: Box::new(cmd.clone()), id, change });
                }
                Outcome::default()
            }
            Command::SculptInsert { .. } | Command::SculptTube { .. } => self.sculpt_add(&cmd)?,
            Command::SculptGroups { id, .. } | Command::SculptVisibility { id, .. } | Command::SculptRegion { id, .. } | Command::SculptExtract { id, .. } => {
                let id = *id;
                self.ensure_session(id)?;
                if self.sculpt.as_ref().is_some_and(|s| s.mesh.in_stroke()) {
                    return invalid("finish the stroke first");
                }
                let c = cmd.clone();
                let out = self.scene_change(&cmd, move |doc| match &c {
                    Command::SculptGroups { op, .. } => doc.apply_groups(id, *op),
                    Command::SculptVisibility { op, .. } => doc.apply_visibility(id, *op),
                    Command::SculptRegion { region, action, .. } => doc.apply_region_view(id, region, *action == crate::groups::RegionAction::Isolate),
                    Command::SculptExtract { thickness, .. } => doc.apply_extract(id, *thickness),
                    _ => Ok(Outcome::default()),
                })?;
                self.sync_session_view(id)?;
                out
            }
            Command::SculptDetail { id, .. } | Command::SculptShape { id, .. } | Command::SculptMorph { id, .. } => {
                let id = *id;
                self.ensure_session(id)?;
                if self.sculpt.as_ref().is_some_and(|s| s.mesh.in_stroke()) {
                    return invalid("finish the stroke first");
                }
                let c = cmd.clone();
                self.scene_change(&cmd, move |doc| match &c {
                    Command::SculptDetail { op, .. } => doc.apply_detail(id, *op).map(|()| Outcome::default()),
                    Command::SculptShape { op, .. } => doc.apply_shape(id, op).map(|()| Outcome::default()),
                    Command::SculptMorph { op, .. } => doc.apply_morph(id, *op).map(|()| Outcome::default()),
                    _ => Ok(Outcome::default()),
                })?;
                if matches!(cmd, Command::SculptDetail { op: crate::DetailOp::Flatten, .. }) {
                    // The layer now sculpts its own mesh: start the session over on it, so it
                    // knows to keep that mesh when every live-detail stroke is undone.
                    self.sculpt = None;
                    self.ensure_session(id)?;
                } else {
                    // Reconstructing keeps the vertex count but renumbers the vertices: a new session.
                    if matches!(cmd, Command::SculptDetail { op: crate::DetailOp::Reconstruct, .. }) {
                        self.sculpt = None;
                    }
                    self.refresh_session(id)?;
                }
                Outcome::default()
            }
            _ => {
                let c = cmd.clone();
                self.scene_change(&cmd, move |doc| doc.apply_scene(&c))?
            }
        };
        // A boolean part sculpted (or a stroke undone): the boolean follows.
        self.sync_boolean_part();
        self.log(&cmd);
        if !matches!(cmd, Command::BeginSculpt { .. } | Command::EndSculpt | Command::SculptTopoPairs { .. }) {
            self.dirty = true;
            self.revision += 1;
        }
        if !matches!(cmd, Command::Anim(crate::anim::AnimCommand::SetTime { .. })) {
            self.edits += 1;
        }
        Ok(out)
    }

    /// Run a scene-changing closure with undo snapshots; on error the scene is left untouched.
    fn scene_change(&mut self, cmd: &Command, f: impl FnOnce(&mut Document) -> Result<Outcome, EngineError>) -> Result<Outcome, EngineError> {
        self.sync_sculpt();
        let before = self.scene.clone();
        self.undo_extra_bytes = 0;
        match f(self) {
            Ok(out) => {
                if self.scene.anim.auto_key && !matches!(cmd, Command::Anim(_)) {
                    modelcraft_scene::anim::auto_key(&before, &mut self.scene);
                }
                // A graph's formulas follow objects and attributes that came or went.
                if !self.scene.attr_graph.is_empty() {
                    crate::attr_graph::sync(self);
                }
                // Constraints follow whatever the command moved.
                self.scene.solve_constraints();
                let after = self.scene.clone();
                let bytes =
                    512 + self.scene.len() * 300 + self.scene.anim.heap_bytes() + self.scene.poses_heap_bytes() + std::mem::take(&mut self.undo_extra_bytes);
                self.undo.push(UndoEntry::Scene { label: cmd.label(), cmd: Box::new(cmd.clone()), before: Box::new(before), after: Box::new(after), bytes });
                self.check_session();
                self.eval.retain(&self.scene);
                Ok(out)
            }
            Err(e) => {
                self.scene = before;
                Err(e)
            }
        }
    }

    /// Drop the session if its object or layer is gone.
    fn check_session(&mut self) {
        let keep = self.sculpt.as_ref().is_some_and(|s| {
            self.scene.get(s.id).is_some_and(|o| o.steps().last().is_some_and(|st| st.id == s.step_id && matches!(st.op, StepOp::Sculpt { .. })))
        });
        if !keep {
            self.sculpt = None;
        }
    }

    fn undo_once(&mut self) {
        let Some(e) = self.undo.pop_undo() else { return };
        match &e {
            UndoEntry::Scene { before, .. } => {
                self.sync_sculpt();
                let sculpting = self.sculpt.take().map(|s| s.id);
                let frame = self.scene.anim.frame;
                self.scene = (**before).clone().repaired_or(before);
                self.scene.set_frame(frame);
                // Keep sculpting the same object when it still has its sculpt layer.
                if let Some(id) = sculpting {
                    let _ = self.ensure_session(id);
                }
            }
            UndoEntry::Sculpt { id, change, .. } => {
                if self.ensure_session(*id).is_ok()
                    && let Some(s) = &mut self.sculpt
                {
                    s.mesh.apply_undo(change, false);
                    s.unsynced = true;
                }
            }
        }
        self.undo.push_redo(e);
        self.dirty = true;
    }

    fn redo_once(&mut self) {
        let Some(e) = self.undo.pop_redo() else { return };
        match &e {
            UndoEntry::Scene { after, .. } => {
                self.sync_sculpt();
                let sculpting = self.sculpt.take().map(|s| s.id);
                let frame = self.scene.anim.frame;
                self.scene = (**after).clone().repaired_or(after);
                self.scene.set_frame(frame);
                // Keep sculpting the same object when it still has its sculpt layer.
                if let Some(id) = sculpting {
                    let _ = self.ensure_session(id);
                }
            }
            UndoEntry::Sculpt { id, change, .. } => {
                if self.ensure_session(*id).is_ok()
                    && let Some(s) = &mut self.sculpt
                {
                    s.mesh.apply_undo(change, true);
                    s.unsynced = true;
                }
            }
        }
        self.undo.push_done(e);
        self.dirty = true;
    }

    fn mesh_steps(&mut self, id: ObjectId) -> Result<&mut Vec<Step>, EngineError> {
        match &mut self.scene.edit(id)?.kind {
            ObjectKind::Mesh { steps, .. } => Ok(steps),
            _ => invalid("not a mesh object"),
        }
    }

    /// Add a generator object around `input` (which moves inside it); without an input it makes a
    /// cube to work on, so a first click shows something.
    fn add_generator(&mut self, name: &str, kind: ObjectKind, input: Option<ObjectId>, out: &mut Outcome) -> Result<(), EngineError> {
        if let Some(i) = input
            && !self.scene.get(i).is_some_and(|o| o.kind.makes_geometry())
        {
            return invalid("a generator needs a mesh or another generator as its input");
        }
        let parent = input.and_then(|i| self.scene.get(i)).and_then(|o| o.parent);
        let unique = self.scene.unique_name(name);
        let id = self.scene.add(unique, kind, parent)?;
        match input {
            Some(i) => self.scene.reparent(i, Some(id))?,
            None => {
                let primitive = Primitive::Cube { size: glam::Vec3::splat(1.0), segments: 1 };
                let cube = self.scene.unique_name("Cube");
                self.scene.add(cube, ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, Some(id))?;
            }
        }
        out.warnings.extend(self.eval.evaluate(&self.scene, id).errors.iter().map(|e| e.message.clone()));
        out.created.push(id);
        Ok(())
    }

    fn apply_batch(&mut self, commands: &[Command], depth: usize, out: &mut Outcome) -> Result<(), EngineError> {
        if depth >= MAX_BATCH_DEPTH {
            return invalid("batches are nested too deeply");
        }
        if commands.len() > MAX_BATCH {
            return invalid(format!("a batch holds at most {MAX_BATCH} commands"));
        }
        for (i, c) in commands.iter().enumerate() {
            let r = match c {
                Command::Batch { commands, .. } => {
                    let mut inner = Outcome::default();
                    self.apply_batch(commands, depth + 1, &mut inner).map(|()| inner)
                }
                _ => self.apply_scene(c),
            };
            match r {
                Ok(o) => {
                    out.created.extend(o.created);
                    out.warnings.extend(o.warnings);
                }
                Err(e) => return invalid(format!("batch command {} ({}): {e}", i + 1, c.label())),
            }
        }
        Ok(())
    }

    fn apply_scene(&mut self, cmd: &Command) -> Result<Outcome, EngineError> {
        self.check_unlocked(cmd)?;
        self.apply_scene_unchecked(cmd)
    }

    /// Refuse an edit of a locked object.
    fn check_unlocked(&self, cmd: &Command) -> Result<(), EngineError> {
        let ids: Vec<ObjectId> = match cmd {
            Command::Delete { ids } => ids.clone(),
            Command::Duplicate { .. } | Command::SetVisible { .. } | Command::SetLocked { .. } | Command::SetTemplate { .. } => return Ok(()),
            Command::Organize(o) => return crate::organize::check_unlocked(self, o),
            Command::Procedural(p) => return crate::procedural::check_unlocked(self, p),
            Command::LiveBool(c) => return crate::live_bool::check_unlocked(self, c),
            Command::Volume(c) => return crate::volume::check_unlocked(self, c),
            Command::Parts(p) => return crate::parts::check_unlocked(self, p),
            Command::SurfaceMaterial(c) => return crate::surface_materials::check_unlocked(self, c),
            Command::Retopo(r) => return crate::retopo::check_unlocked(self, r),
            Command::Stage(c) => return crate::stage::check_unlocked(self, c),
            Command::Spline(s) => return crate::spline::check_unlocked(self, s),
            Command::SetTransform { id, transform } => {
                if let Some(o) = self.scene.get(*id)
                    && let Some(channel) = self.scene.protected_channel(*id, &o.transform, &transform.sanitized())
                {
                    return invalid(format!("{} is protected: its {channel} cannot change until the protection tag is removed", o.name));
                }
                vec![*id]
            }
            Command::Rename { id, .. }
            | Command::Reparent { id, .. }
            | Command::PlaceInTree { id, .. }
            | Command::SetMaterial { id, .. }
            | Command::SetPrimitive { id, .. }
            | Command::SetCageLevels { id, .. }
            | Command::SetCageRenderLevels { id, .. }
            | Command::SetDeformer { id, .. }
            | Command::BindWrap { id }
            | Command::DeformerWeights { id, .. }
            | Command::SetArray { id, .. }
            | Command::SetSymmetry { id, .. }
            | Command::SetField { id, .. }
            | Command::SetCloneModifier { id, .. }
            | Command::SetCloner { id, .. }
            | Command::AddStep { id, .. }
            | Command::BooleanFaces { id, .. }
            | Command::TransferUvs { id, .. }
            | Command::TransferAttributes { id, .. }
            | Command::SetStep { id, .. }
            | Command::EnableStep { id, .. }
            | Command::RemoveStep { id, .. }
            | Command::Collapse { id }
            | Command::BakeToMesh { id } => vec![*id],
            Command::Link(l) => crate::links::targets(l),
            _ => return Ok(()),
        };
        for id in ids {
            if self.scene.is_locked(id) {
                let name = self.scene.get(id).map_or("an object", |o| o.name.as_str());
                return invalid(format!("{name} is locked; unlock it first"));
            }
        }
        Ok(())
    }

    fn apply_scene_unchecked(&mut self, cmd: &Command) -> Result<Outcome, EngineError> {
        let mut out = Outcome::default();
        match cmd {
            Command::AddPrimitive { kind, name, parent } => {
                let primitive = Primitive::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown primitive {kind:?}")))?;
                let base = name.clone().unwrap_or_else(|| title(kind));
                let name = self.scene.unique_name(&base);
                let id = self.scene.add(name, ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, *parent)?;
                out.created.push(id);
            }
            Command::AddGroup { name } => {
                let name = self.scene.unique_name(name.as_deref().unwrap_or("Group"));
                out.created.push(self.scene.add(name, ObjectKind::Group, None)?);
            }
            Command::AddSmoothCage { input, levels } => {
                let parent = input.and_then(|i| self.scene.get(i)).and_then(|o| o.parent);
                let name = self.scene.unique_name("Smooth cage");
                let cage = self.scene.add(name, ObjectKind::SmoothCage { levels: (*levels).min(6), render_levels: None }, parent)?;
                if let Some(i) = input {
                    self.scene.reparent(*i, Some(cage))?;
                }
                out.created.push(cage);
            }
            Command::AddArray { kind, input } => {
                let array = Array::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown array layout {kind:?}")))?;
                self.add_generator("Array", ObjectKind::Array { array }, *input, &mut out)?;
            }
            Command::AddSymmetry { input, axis } => {
                self.add_generator("Symmetry", ObjectKind::Symmetry { axis: (*axis).min(2), weld: 1e-4 }, *input, &mut out)?;
            }
            Command::AddCloner { kind, input } => {
                let cloner = Cloner::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown clone layout {kind:?}")))?;
                // A spline given to the Spline layout is the path the clones follow, not their source.
                let path = input.filter(|i| cloner.layout.needs_spline() && self.scene.is_spline(*i));
                let input = input.filter(|_| path.is_none());
                if let Some(i) = input
                    && !self.scene.get(i).is_some_and(|o| o.kind.makes_geometry())
                {
                    return invalid("clones need an object that makes geometry as their source: a mesh, smooth cage, generator or spline generator");
                }
                let parent = input.or(path).and_then(|i| self.scene.get(i)).and_then(|o| o.parent);
                let name = self.scene.unique_name("Clones");
                let id = self.scene.add(name, ObjectKind::Cloner { cloner, target: path }, parent)?;
                match input {
                    Some(i) => self.scene.reparent(i, Some(id))?,
                    None => {
                        let primitive = Primitive::Cube { size: glam::Vec3::splat(0.5), segments: 1 };
                        let name = self.scene.unique_name("Clone source");
                        self.scene.add(name, ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, Some(id))?;
                    }
                }
                out.warnings.extend(self.eval.evaluate(&self.scene, id).errors.iter().map(|e| e.message.clone()));
                out.created.push(id);
            }
            Command::AddDeformer { kind, target } => {
                let deformer = Deformer::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown deformer {kind:?}")))?;
                // Under a mesh it deforms that mesh; under a group, every mesh inside the group,
                // over its own box (the box a mesh would fit is per mesh, so it is not used).
                let limits = match self.scene.get(*target).map(|o| &o.kind) {
                    Some(ObjectKind::Mesh { .. }) => modelcraft_ops::deform::Limits::default(),
                    Some(ObjectKind::Group) => modelcraft_ops::deform::Limits { whole_group: true, fit_to_parent: false, ..Default::default() },
                    _ => return invalid("deformers go under a mesh object or a group"),
                };
                let name = self.scene.unique_name(&title(kind));
                out.created.push(self.scene.add(name, ObjectKind::Deformer { deformer, limits, target: None, weights: None }, Some(*target))?);
            }
            Command::AddCloneModifier { kind, cloner } => {
                let modifier = Modifier::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown clone modifier {kind:?}")))?;
                if !matches!(self.scene.get(*cloner).map(|o| &o.kind), Some(ObjectKind::Cloner { .. })) {
                    return invalid("clone modifiers go inside a clone generator");
                }
                let name = self.scene.unique_name(&format!("{} modifier", title(kind)));
                let id = self.scene.add(name, ObjectKind::CloneModifier { modifier, target: None }, Some(*cloner))?;
                out.warnings.extend(self.eval.evaluate(&self.scene, *cloner).errors.iter().map(|e| e.message.clone()));
                out.created.push(id);
            }
            Command::AddField { kind, target } => {
                let field = Field::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown field {kind:?}")))?;
                if !matches!(self.scene.get(*target).map(|o| &o.kind), Some(ObjectKind::Deformer { .. } | ObjectKind::CloneModifier { .. })) {
                    return invalid("falloff fields go inside a deformer or a clone modifier");
                }
                let name = self.scene.unique_name(&format!("{} field", title(kind)));
                out.created.push(self.scene.add(name, ObjectKind::Field { field }, Some(*target))?);
            }
            Command::Delete { ids } => {
                for id in ids {
                    if self.scene.get(*id).is_none() {
                        return Err(SceneError::NoObject(*id).into());
                    }
                }
                crate::organize::realize_instances_of(self, ids);
                for id in ids {
                    self.scene.remove(*id);
                }
            }
            Command::Duplicate { id } => {
                let ids = self.scene.subtree(*id);
                if ids.is_empty() {
                    return Err(SceneError::NoObject(*id).into());
                }
                let mut map = std::collections::HashMap::new();
                for old in ids {
                    let Some(o) = self.scene.get(old).cloned() else { continue };
                    let parent = if old == *id { o.parent } else { o.parent.and_then(|p| map.get(&p).copied()) };
                    let name = if old == *id { self.scene.unique_name(&o.name) } else { o.name.clone() };
                    let nid = self.scene.add(name, o.kind.clone(), parent)?;
                    let n = self.scene.edit(nid)?;
                    n.transform = o.transform;
                    n.material = o.material.clone();
                    n.visible = o.visible;
                    n.pivot = o.pivot;
                    n.layer = o.layer;
                    n.user = o.user.clone();
                    n.tags = o.tags.iter().filter(|t| !matches!(t, modelcraft_scene::Tag::LookAt { .. })).cloned().collect();
                    map.insert(old, nid);
                    out.created.push(nid);
                }
                // The copies refer to each other, not to the originals: a duplicated character
                // gets its own skeleton, skins and IK (references to objects outside what was
                // duplicated stay shared).
                let copy_of = |id: ObjectId| map.get(&id).copied();
                for nid in map.values() {
                    if let Ok(o) = self.scene.edit(*nid) {
                        o.kind.remap_ids(&copy_of);
                    }
                }
                self.scene.constraints.duplicate_for(&map);
            }
            Command::Rename { id, name } => {
                let name = name.trim();
                if name.is_empty() {
                    return invalid("a name cannot be empty");
                }
                self.scene.edit(*id)?.name = name.chars().take(256).collect();
            }
            Command::Reparent { id, parent } => self.scene.reparent(*id, *parent)?,
            Command::PlaceInTree { id, parent, index } => self.scene.place_in_tree(*id, *parent, *index)?,
            Command::SetTransform { id, transform } => self.scene.edit(*id)?.transform = transform.sanitized(),
            Command::SetVisible { id, visible } => self.scene.edit(*id)?.visible = *visible,
            Command::SetMaterial { id, material } => {
                let mut m = material.clone();
                m.base_color = m.base_color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 });
                m.metallic = if m.metallic.is_finite() { m.metallic.clamp(0.0, 1.0) } else { 0.0 };
                m.roughness = if m.roughness.is_finite() { m.roughness.clamp(0.0, 1.0) } else { 0.5 };
                m.displacement = m.displacement.sanitized();
                m.maps = m.maps.sanitized();
                self.scene.edit(*id)?.material = m;
            }
            Command::SetPrimitive { id, primitive } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::Mesh { source, .. } if matches!(source, Source::Primitive { .. }) => *source = Source::Primitive { primitive: *primitive },
                _ => return invalid("not a primitive"),
            },
            Command::SetCageLevels { id, levels } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::SmoothCage { levels: l, .. } => *l = (*levels).min(6),
                _ => return invalid("not a smooth cage"),
            },
            Command::SetCageRenderLevels { id, levels } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::SmoothCage { render_levels, .. } => *render_levels = levels.map(|l| l.min(6)),
                _ => return invalid("not a smooth cage"),
            },
            Command::SetArray { id, array } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::Array { array: a } => *a = array.sanitized(),
                _ => return invalid("not an array"),
            },
            Command::SetSymmetry { id, axis, weld } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::Symmetry { axis: a, weld: w } => {
                    *a = (*axis).min(2);
                    *w = if weld.is_finite() { weld.abs().min(10.0) } else { 1e-4 };
                }
                _ => return invalid("not a symmetry generator"),
            },
            Command::SetDeformer { id, deformer, limits, target, clear_target } => {
                let mesh = self.scene.get(*id).and_then(|o| o.parent);
                if let Some(t) = target
                    && (self.scene.get(*t).is_none() || Some(*t) == mesh || *t == *id || mesh.is_some_and(|m| self.scene.subtree(m).contains(t)))
                {
                    return invalid("the target must be another object, not the mesh being deformed or anything inside it");
                }
                if let Some(t) = target
                    && deformer.needs_curve()
                    && !self.scene.is_spline(*t)
                {
                    return invalid("an along-spline deformer follows a spline object");
                }
                if let (Some(t), Some(m)) = (target, mesh)
                    && modelcraft_scene::rig::target_reaches(&self.scene, *t, m)
                {
                    return invalid("that target is itself shrink-wrapped to this mesh: the wraps would form a loop");
                }
                match &mut self.scene.edit(*id)?.kind {
                    ObjectKind::Deformer { deformer: d, limits: l, target: tg, .. } => {
                        let old_bind = match d {
                            Deformer::Wrap { bind, .. } => bind.take(),
                            _ => None,
                        };
                        *d = deformer.sanitized();
                        if let Some(new) = limits {
                            *l = new.sanitized();
                        }
                        let before = *tg;
                        if *clear_target {
                            *tg = None;
                        } else if target.is_some() {
                            *tg = *target;
                        }
                        // A wrap set without a binding keeps its old one, which belongs to the
                        // target it was made with: a new target leaves it unbound.
                        if let Deformer::Wrap { bind, .. } = d
                            && bind.is_none()
                            && *tg == before
                        {
                            *bind = old_bind;
                        }
                    }
                    _ => return invalid("not a deformer"),
                }
            }
            Command::DeformerWeights { id, op } => crate::deformer_weights::apply(self, *id, op)?,
            Command::BindWrap { id } if matches!(self.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Deformer { deformer: Deformer::Wire { .. }, .. })) => {
                // A wire records its spline as it is now (its first curve), in the mesh's space.
                let Some((mesh, target)) = self.scene.get(*id).and_then(|o| match &o.kind {
                    ObjectKind::Deformer { target, .. } => Some((o.parent?, *target)),
                    _ => None,
                }) else {
                    return invalid("a wire deformer goes under a mesh");
                };
                let Some(target) = target.filter(|t| self.scene.is_spline(*t)) else {
                    return invalid("choose the spline the wire follows first");
                };
                let to_mesh = self.scene.world_matrix(mesh).inverse() * self.scene.world_matrix(target);
                let rest: Vec<glam::Vec3> = self
                    .eval
                    .spline(&self.scene, target)
                    .and_then(|s| {
                        s.lines.first().map(|l| {
                            let mut pts: Vec<glam::Vec3> = l.points.iter().map(|p| to_mesh.transform_point3(*p)).collect();
                            if let Some(first) = pts.first().copied().filter(|_| l.closed) {
                                pts.push(first);
                            }
                            pts
                        })
                    })
                    .unwrap_or_default();
                if rest.len() < 2 || rest.len() > modelcraft_ops::deform::MAX_CURVE_POINTS || !rest.iter().all(|p| p.is_finite()) {
                    return invalid("the spline has no curve the wire can follow");
                }
                if let ObjectKind::Deformer { deformer: Deformer::Wire { rest: r, .. }, .. } = &mut self.scene.edit(*id)?.kind {
                    *r = Some(Arc::new(rest));
                }
            }
            Command::BindWrap { id } => {
                let (mesh, target) = match self.scene.get(*id).map(|o| (o.parent, &o.kind)) {
                    Some((Some(m), ObjectKind::Deformer { deformer: Deformer::Wrap { .. }, target, .. })) => (m, *target),
                    _ => return invalid("not a wrap deformer under a mesh"),
                };
                let Some(target) = target.filter(|t| self.scene.get(*t).is_some()) else {
                    return invalid("choose the object to wrap to first");
                };
                // The mesh as it enters its deformers, and the target as it is shown, both in the
                // mesh's space.
                let points = self.eval.steps_output(&self.scene, mesh, usize::MAX).mesh;
                let surface = self.eval.evaluate(&self.scene, target).mesh;
                let to_mesh = self.scene.world_matrix(mesh).inverse() * self.scene.world_matrix(target);
                if points.vertex_count() > modelcraft_ops::deform::MAX_WRAP_POINTS {
                    return invalid(format!("a wrap binds at most {} points", modelcraft_ops::deform::MAX_WRAP_POINTS));
                }
                let bvh = modelcraft_ops::bvh::TriBvh::from_mesh(&surface, to_mesh);
                let Some(bind) = modelcraft_ops::deform::bind_wrap(points.positions(), &bvh) else {
                    return invalid("the target has no surface to wrap to");
                };
                if let ObjectKind::Deformer { deformer: Deformer::Wrap { bind: b, .. }, .. } = &mut self.scene.edit(*id)?.kind {
                    *b = Some(Arc::new(bind));
                }
            }
            Command::SetField { id, field } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::Field { field: f } => *f = field.sanitized(),
                _ => return invalid("not a falloff field"),
            },
            Command::SetCloneModifier { id, modifier, target } => {
                let parent = self.scene.get(*id).and_then(|o| o.parent);
                if target.is_some_and(|t| t == *id || Some(t) == parent || self.scene.get(t).is_none()) {
                    return invalid("the target must be another object in the scene, not the clone generator");
                }
                match &mut self.scene.edit(*id)?.kind {
                    ObjectKind::CloneModifier { modifier: m, target: t } => {
                        *m = modifier.clone().sanitized();
                        *t = *target;
                    }
                    _ => return invalid("not a clone modifier"),
                }
                if let Some(p) = parent {
                    out.warnings.extend(self.eval.evaluate(&self.scene, p).errors.iter().map(|e| e.message.clone()));
                }
            }
            Command::SetCloner { id, cloner, target } => {
                if target.is_some_and(|t| t == *id || self.scene.get(t).is_none()) {
                    return invalid("the target must be another object in the scene");
                }
                if cloner.layout.needs_spline() && target.is_some_and(|t| !self.scene.is_spline(t)) {
                    return invalid("the Spline layout follows a spline object; choose a spline as its target");
                }
                match &mut self.scene.edit(*id)?.kind {
                    ObjectKind::Cloner { cloner: c, target: t } => {
                        *c = cloner.sanitized();
                        *t = *target;
                    }
                    _ => return invalid("not a clone generator"),
                }
                // A missing source or target, or a cut-off count, reaches the status line (a
                // live region) so it is announced where the edit was made.
                out.warnings.extend(self.eval.evaluate(&self.scene, *id).errors.iter().map(|e| e.message.clone()));
            }
            Command::AddStep { id, op } => {
                if matches!(op, StepOp::Sculpt { .. }) {
                    return invalid("sculpt layers are added by begin_sculpt");
                }
                let sid = self.scene.fresh_id();
                self.mesh_steps(*id)?.push(Step { id: sid, enabled: true, op: op.clone() });
                let e = self.eval.evaluate(&self.scene, *id);
                out.warnings.extend(e.errors.iter().chain(&e.warnings).map(|e| e.message.clone()));
            }
            Command::BooleanFaces { id, faces, mode, caps, cutter } => {
                let id = *id;
                if !matches!(self.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                    return invalid("a boolean on faces needs a mesh object");
                }
                let mesh = self.eval.steps_output(&self.scene, id, usize::MAX).mesh;
                let cutter_mesh = match cutter {
                    None => None,
                    Some(c) => {
                        if *c == id {
                            return invalid("the cutter must be another object");
                        }
                        if self.scene.get(*c).is_none() {
                            return invalid("the cutter object does not exist");
                        }
                        let from = self.eval.evaluate(&self.scene, *c).mesh;
                        if from.face_count() == 0 {
                            return invalid("the cutter has no faces");
                        }
                        let to_target = self.scene.world_matrix(id).inverse() * self.scene.world_matrix(*c);
                        if !to_target.is_finite() {
                            return invalid("the two objects' placements cannot be combined");
                        }
                        let mut moved = (*from).clone();
                        moved.map_positions(|_, p| to_target.transform_point3(p));
                        Some(std::sync::Arc::new(moved))
                    }
                };
                // Run it once here so that a boolean that cannot be made is refused instead of
                // leaving a failing step behind.
                let limits = modelcraft_ops::boolean::Limits::interactive();
                let r = match &cutter_mesh {
                    None => modelcraft_ops::boolean::boolean_faces(&mesh, faces, *mode, *caps, &limits),
                    Some(c) => modelcraft_ops::boolean::boolean_faces_with(&mesh, faces, c, *mode, *caps, &limits),
                }
                .map_err(|e| EngineError::Invalid(e.to_string()))?;
                let sid = self.scene.fresh_id();
                let op = StepOp::BooleanFaces { faces: faces.clone(), mode: *mode, caps: *caps, cutter: cutter_mesh };
                self.mesh_steps(id)?.push(Step { id: sid, enabled: true, op });
                out.edges = r.cut_edge_ids();
                let e = self.eval.evaluate(&self.scene, id);
                out.warnings.extend(e.errors.iter().chain(&e.warnings).map(|e| e.message.clone()));
            }
            Command::ExtrudeAlongSpline { id, faces, spline, segments, twist, taper, caps, individual } => {
                let (id, spline) = (*id, *spline);
                if !matches!(self.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                    return invalid("extrude along a spline works on a mesh object");
                }
                if faces.is_empty() {
                    return invalid("select the faces to extrude");
                }
                let Some(curve) = self.eval.spline(&self.scene, spline) else {
                    return invalid("pick a spline object to extrude along");
                };
                if let Some(e) = &curve.error {
                    return invalid(format!("the spline cannot be used: {e}"));
                }
                let Some(line) = curve.lines.iter().find(|l| l.points.len() >= 2) else {
                    return invalid("the spline has no curve to follow");
                };
                // The curve as placed in the scene, in the mesh's own space, from its start.
                let to_mesh = self.scene.world_matrix(id).inverse() * self.scene.world_matrix(spline);
                let mut pts: Vec<glam::Vec3> = line.points.iter().map(|p| to_mesh.transform_point3(*p)).collect();
                if line.closed
                    && let Some(first) = pts.first().copied()
                {
                    pts.push(first);
                }
                let Some(path) = modelcraft_ops::extrude_path::clean_path(&pts) else {
                    return invalid("the spline has no length to extrude along");
                };
                let mesh = self.eval.steps_output(&self.scene, id, usize::MAX).mesh;
                if let Some(f) = faces.iter().find(|f| **f as usize >= mesh.face_count()) {
                    return invalid(format!("face {f} does not exist (the mesh has {})", mesh.face_count()));
                }
                let op = StepOp::ExtrudeAlongPath {
                    faces: faces.clone(),
                    path: std::sync::Arc::new(path.iter().map(|p| p.to_array()).collect()),
                    segments: (*segments).clamp(1, modelcraft_ops::extrude_path::MAX_PATH_SEGMENTS),
                    twist: if twist.is_finite() { *twist } else { 0.0 },
                    taper: if taper.is_finite() { *taper } else { 1.0 },
                    caps: *caps,
                    individual: *individual,
                };
                let sid = self.scene.fresh_id();
                self.mesh_steps(id)?.push(Step { id: sid, enabled: true, op });
                let e = self.eval.evaluate(&self.scene, id);
                out.warnings.extend(e.errors.iter().chain(&e.warnings).map(|e| e.message.clone()));
            }
            Command::TransferUvs { id, source, max_distance, per_island } => {
                let (id, source) = (*id, *source);
                if source == id {
                    return invalid("an object cannot take UVs from itself");
                }
                if max_distance.is_some_and(|d| !(d.is_finite() && d >= 0.0)) {
                    return invalid("the distance limit must be a number, zero or more");
                }
                let from = self.eval.evaluate(&self.scene, source).mesh;
                if !matches!(self.scene.get(source).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) || !from.has_uvs() {
                    return invalid("the source must be a mesh object with UVs");
                }
                let to = self.eval.evaluate(&self.scene, id).mesh;
                if !matches!(self.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) || to.face_count() == 0 {
                    return invalid("the target must be a mesh object with faces");
                }
                // The source in the space of the target, and the distance limit from world units into it.
                let (world_to, world_from) = (self.scene.world_matrix(id), self.scene.world_matrix(source));
                let to_target = world_to.inverse() * world_from;
                let mut moved = (*from).clone();
                moved.map_positions(|_, p| to_target.transform_point3(p));
                let scale = world_to.transform_vector3(glam::Vec3::X).length().max(1e-12);
                let opts = modelcraft_uv::TransferOptions { max_distance: max_distance.map(|d| d / scale), per_island: *per_island };
                let (uvs, report) = modelcraft_uv::transfer_uvs(&moved, &to, &opts).map_err(|e| EngineError::Invalid(e.to_string()))?;
                let sid = self.scene.fresh_id();
                let uvs: Vec<[f32; 2]> = uvs.iter().map(|u| u.to_array()).collect();
                self.mesh_steps(id)?.push(Step { id: sid, enabled: true, op: StepOp::SetUvs { uvs: std::sync::Arc::new(uvs) } });
                if report.too_far > 0 {
                    out.warnings.push(format!("{} of {} corners were further than the distance limit and kept their UVs", report.too_far, report.corners));
                }
                let e = self.eval.evaluate(&self.scene, id);
                out.warnings.extend(e.errors.iter().map(|e| e.message.clone()));
            }
            Command::TransferAttributes { id, source, positions, normals, sample, max_distance } => {
                use modelcraft_ops::transfer::{Sample, TransferOptions};
                let (id, source) = (*id, *source);
                if source == id {
                    return invalid("an object cannot take attributes from itself");
                }
                let is_mesh = |o: ObjectId| matches!(self.scene.get(o).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }));
                if !is_mesh(source) || !is_mesh(id) {
                    return invalid("transfer attributes between two mesh objects");
                }
                let from = self.eval.evaluate(&self.scene, source).mesh;
                let to = self.eval.evaluate(&self.scene, id).mesh;
                if to.face_count() == 0 {
                    return invalid("the target must be a mesh object with faces");
                }
                // By closest point the source is moved into the target's space (normals by the
                // inverse transpose) and the limit scaled into it; by order both stay as they are.
                let (world_to, world_from) = (self.scene.world_matrix(id), self.scene.world_matrix(source));
                let to_target = world_to.inverse() * world_from;
                let mut moved = (*from).clone();
                let mut limit = *max_distance;
                if *sample == Sample::Closest {
                    moved.map_positions(|_, p| to_target.transform_point3(p));
                    if moved.has_custom_normals() {
                        let nmat = glam::Mat3::from_mat4(to_target).inverse().transpose();
                        let ns: Vec<glam::Vec3> = moved.corner_normals().iter().map(|n| nmat * *n).collect();
                        moved.set_custom_normals(&ns).map_err(|e| EngineError::Invalid(e.to_string()))?;
                    }
                    let scale = world_to.transform_vector3(glam::Vec3::X).length().max(1e-12);
                    limit = limit.map(|d| d / scale);
                }
                let opts = TransferOptions { positions: *positions, normals: *normals, sample: *sample, max_distance: limit };
                let t = modelcraft_ops::transfer::transfer(&moved, &to, &opts).map_err(|e| EngineError::Invalid(e.to_string()))?;
                let steps = [
                    t.positions.map(|p| StepOp::SetPositions { positions: std::sync::Arc::new(p.iter().map(|v| v.to_array()).collect()) }),
                    t.normals.map(|n| StepOp::SetCornerNormals { normals: std::sync::Arc::new(n.iter().map(|v| v.to_array()).collect()) }),
                ];
                for op in steps.into_iter().flatten() {
                    let sid = self.scene.fresh_id();
                    self.mesh_steps(id)?.push(Step { id: sid, enabled: true, op });
                }
                if t.too_far > 0 {
                    out.warnings.push(format!("{} of {} points were further than the distance limit and kept their values", t.too_far, to.vertex_count()));
                }
                let e = self.eval.evaluate(&self.scene, id);
                out.warnings.extend(e.errors.iter().map(|e| e.message.clone()));
            }
            Command::SetStep { id, index, op } => {
                let steps = self.mesh_steps(*id)?;
                let s = steps.get_mut(*index).ok_or_else(|| EngineError::Invalid(format!("no step {index}")))?;
                if matches!(op, StepOp::Sculpt { .. }) || matches!(s.op, StepOp::Sculpt { .. }) {
                    return invalid("sculpt layers change by sculpting");
                }
                s.op = op.clone();
            }
            Command::EnableStep { id, index, enabled } => {
                self.mesh_steps(*id)?.get_mut(*index).ok_or_else(|| EngineError::Invalid(format!("no step {index}")))?.enabled = *enabled;
            }
            Command::RemoveStep { id, index } => {
                let steps = self.mesh_steps(*id)?;
                if *index >= steps.len() {
                    return invalid(format!("no step {index}"));
                }
                steps.remove(*index);
            }
            Command::Collapse { id } => self.scene.collapse(*id, &mut self.eval)?,
            Command::BakeToMesh { id } => self.bake_to_mesh(*id)?,
            Command::QuadRemesh { .. } => {
                let job = self.quad_remesh_job(cmd)?;
                let id = job.source;
                let Some(o) = self.scene.get(id).cloned() else { return Err(SceneError::NoObject(id).into()) };
                // A result computed on a worker for this very job; otherwise (a replay, the CLI) here.
                let ready = self.quad_ready.take().filter(|(j, _)| *j == job).map(|(_, m)| m);
                let result = match ready {
                    Some(m) => m,
                    None => modelcraft_ops::quad_remesh::quad_remesh(&job.mesh, &job.options).map_err(|e| EngineError::Invalid(e.to_string()))?.0,
                };
                let name = self.scene.unique_name(&format!("{} quads", o.name));
                let nid = self.scene.add(name, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(result) }, steps: vec![] }, o.parent)?;
                let n = self.scene.edit(nid)?;
                n.transform = o.transform;
                n.material = o.material.clone();
                n.layer = o.layer;
                out.created.push(nid);
            }
            Command::Import { path, up, scale } => {
                let p = Path::new(path);
                let kind =
                    Kind::from_path(p).ok_or_else(|| EngineError::Invalid(format!("{path}: not a glTF, GLB, OBJ, STL, PLY, FBX, 3MF, USD or Alembic file")))?;
                let meta = std::fs::metadata(p).map_err(|e| FormatError::io(p, e))?;
                if meta.len() > MAX_IMPORT_BYTES {
                    return invalid(format!("{path} is too large"));
                }
                let bytes = std::fs::read(p).map_err(|e| FormatError::io(p, e))?;
                let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
                let mut resolve = |name: &str| -> Option<Vec<u8>> {
                    // Only relative paths inside the file's folder: no root, no `..`.
                    let rel = Path::new(name);
                    if name.is_empty() || !rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
                        return None;
                    }
                    let q = dir.join(rel);
                    (std::fs::metadata(&q).ok()?.len() <= MAX_IMPORT_BYTES).then(|| std::fs::read(q).ok()).flatten()
                };
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Import").to_string();
                // A glTF with skins, morph targets or clips keeps them: joints, skins, blend
                // shapes and curves (glTF is Y up and in metres by its specification).
                if matches!(kind, Kind::Glb | Kind::Gltf) && modelcraft_formats::gltf_rig::file_has_rig(&bytes) {
                    let root = self.scene.add(self.scene.unique_name(&stem), ObjectKind::Group, None)?;
                    let (created, warnings) = modelcraft_formats::gltf_rig::import_into(&mut self.scene, &bytes, &mut resolve, Some(root), None)?;
                    out.created.push(root);
                    out.created.extend(created);
                    out.warnings = warnings;
                    return Ok(out);
                }
                let (items, warnings) = exchange::import_with(&bytes, kind, &mut resolve, exchange::Convert { up: *up, scale: *scale })?;
                out.warnings = warnings;
                let root = if items.len() > 1 { Some(self.scene.add(self.scene.unique_name(&stem), ObjectKind::Group, None)?) } else { None };
                out.created.extend(root);
                let mut ids: Vec<ObjectId> = Vec::with_capacity(items.len());
                for it in items {
                    let parent = it.parent.and_then(|i| ids.get(i).copied()).or(root);
                    let kind = match it.mesh {
                        Some(mesh) => ObjectKind::Mesh { source: Source::Mesh { mesh }, steps: vec![] },
                        None => ObjectKind::Group,
                    };
                    let id = self.scene.add(self.scene.unique_name(&it.name), kind, parent)?;
                    let o = self.scene.edit(id)?;
                    o.transform = it.transform;
                    o.material = it.material;
                    o.surface_materials = it.surface_materials;
                    ids.push(id);
                }
                // An Alembic cache's later samples: moving points play as a Cache simulation,
                // moving transforms as keys ([`crate::abc_anim`]).
                if kind == Kind::Abc {
                    let converted = *up == exchange::Up::Z || scale.is_some_and(|s| (s - 1.0).abs() > 1e-9);
                    let notes = crate::abc_anim::apply(self, &bytes, &ids, converted);
                    out.warnings.extend(notes);
                }
                out.created.extend(ids);
            }
            Command::Anim(a) => crate::anim::apply(&mut self.scene, a, &mut out)?,
            Command::AddMesh { name, parent, positions, faces } => {
                if faces.is_empty() {
                    return invalid("a mesh needs at least one face");
                }
                let pos: Vec<glam::Vec3> = positions.iter().map(|p| glam::Vec3::from_array(*p)).collect();
                let polys: Vec<modelcraft_mesh::Polygon> = faces.iter().map(|f| modelcraft_mesh::Polygon::new(f.clone())).collect();
                let (mesh, report) = modelcraft_mesh::PolyMesh::build(pos, polys).map_err(|e| EngineError::Invalid(e.to_string()))?;
                if mesh.face_count() == 0 {
                    return invalid("none of the faces fit the vertices");
                }
                if report.dropped > 0 {
                    out.warnings.push(format!("{} faces were dropped (an index out of range, fewer than three corners or a repeated vertex)", report.dropped));
                }
                if report.fixed_positions > 0 {
                    out.warnings.push(format!("{} non-finite positions were moved to the origin", report.fixed_positions));
                }
                let name = self.scene.unique_name(name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Mesh"));
                let id = self.scene.add(name, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, *parent)?;
                out.created.push(id);
            }
            Command::SetPositions { id, positions } => match &mut self.scene.edit(*id)?.kind {
                ObjectKind::Mesh { source: Source::Mesh { mesh }, .. } => {
                    let pos: Vec<glam::Vec3> = positions.iter().map(|p| glam::Vec3::from_array(*p)).collect();
                    let mut m = (**mesh).clone();
                    m.set_positions(&pos).map_err(|e| EngineError::Invalid(e.to_string()))?;
                    *mesh = Arc::new(m);
                }
                _ => return invalid("only objects that store their own mesh have positions to set (collapse a primitive first)"),
            },
            Command::Batch { commands, .. } => self.apply_batch(commands, 0, &mut out)?,
            Command::Rig(r) => crate::rig::apply(self, r, &mut out)?,
            Command::Organize(o) => crate::organize::apply(self, o, &mut out)?,
            Command::Hair(h) => crate::hair::apply(self, h, &mut out)?,
            Command::Sim(c) => crate::sim::apply(self, c, &mut out)?,
            Command::Procedural(c) => crate::procedural::apply(self, c, &mut out)?,
            Command::LiveBool(c) => crate::live_bool::apply(self, c, &mut out)?,
            Command::Volume(c) => crate::volume::apply(self, c, &mut out)?,
            Command::Parts(c) => crate::parts::apply(self, c, &mut out)?,
            Command::SurfaceMaterial(c) => crate::surface_materials::apply(self, c, &mut out)?,
            Command::Retopo(c) => crate::retopo::apply(self, c, &mut out)?,
            Command::Stage(c) => crate::stage::apply(self, c, &mut out)?,
            Command::Spline(c) => crate::spline::apply(self, c, &mut out)?,
            Command::Variant(c) => crate::variants::apply(self, c, &mut out)?,
            Command::TraceClones { cloner, mode } => crate::trace::apply(self, *cloner, mode, &mut out)?,
            Command::SimulateClones { id } => crate::clone_dynamics::simulate(self, *id, &mut out)?,
            Command::AttrGraph(c) => crate::attr_graph::apply(self, c, &mut out)?,
            Command::Pose(c) => crate::pose::apply(&mut self.scene, c, &mut out)?,
            Command::Link(c) => crate::links::apply(self, c, &mut out)?,
            Command::TexturePaint(c) => crate::texture_paint::apply(self, c, &mut out)?,
            Command::SetLocked { ids, locked } => {
                for id in ids {
                    self.scene.edit(*id)?.locked = *locked;
                }
            }
            Command::SetTemplate { ids, template } => {
                for id in ids {
                    self.scene.edit(*id)?.template = *template;
                }
            }
            Command::AddSelectionSet { name, ids } => {
                let name: String = name.trim().chars().take(256).collect();
                if name.is_empty() {
                    return invalid("a selection set needs a name");
                }
                if self.scene.sets.len() >= modelcraft_scene::MAX_SETS {
                    return invalid("too many selection sets");
                }
                let mut ids: Vec<ObjectId> = ids.iter().copied().filter(|i| self.scene.get(*i).is_some()).collect();
                ids.dedup();
                if ids.is_empty() {
                    return invalid("select objects first");
                }
                self.scene.sets.push(modelcraft_scene::SelectionSet { name, ids });
            }
            Command::RemoveSelectionSet { index } => {
                if *index >= self.scene.sets.len() {
                    return invalid(format!("no selection set {index}"));
                }
                self.scene.sets.remove(*index);
            }
            Command::AddStampPicture { name, side, pixels } => {
                let picture = modelcraft_sculpt::StampPicture::new(name, *side, pixels.clone()).map_err(|e| EngineError::Invalid(e.to_string()))?;
                let stamps = std::sync::Arc::make_mut(&mut self.scene.stamps);
                if let Some(old) = stamps.iter_mut().find(|p| p.id == picture.id) {
                    old.name = picture.name;
                } else {
                    if stamps.len() >= modelcraft_sculpt::alpha::MAX_PICTURES {
                        return invalid(format!("a document keeps at most {} stamp pictures; remove one first", modelcraft_sculpt::alpha::MAX_PICTURES));
                    }
                    stamps.push(picture);
                }
            }
            Command::RemoveStampPicture { id } => {
                let stamps = std::sync::Arc::make_mut(&mut self.scene.stamps);
                let Some(at) = stamps.iter().position(|p| p.id == *id) else { return invalid(format!("no stamp picture {id}")) };
                stamps.remove(at);
            }
            Command::Undo
            | Command::Redo
            | Command::BeginSculpt { .. }
            | Command::EndSculpt
            | Command::SculptStroke { .. }
            | Command::SculptMask { .. }
            | Command::SculptDetail { .. }
            | Command::SculptGroups { .. }
            | Command::SculptVisibility { .. }
            | Command::SculptRegion { .. }
            | Command::SculptClip { .. }
            | Command::SculptExtract { .. }
            | Command::SculptProject { .. }
            | Command::SculptDeform { .. }
            | Command::SculptInsert { .. }
            | Command::SculptTube { .. }
            | Command::SculptTopoPairs { .. }
            | Command::SculptShape { .. }
            | Command::SculptMorph { .. } => {
                return invalid("not a scene command");
            }
        }
        Ok(out)
    }

    // ---- undo groups ----

    /// Start an undo group: every change until the matching [`Document::end_group`] becomes one
    /// undo step named `label`. Groups nest; only the outermost one makes a step.
    pub fn begin_group(&mut self, label: &str) {
        self.sync_sculpt();
        let mark = self.undo.len() + self.undo.dropped;
        self.groups.push(GroupStart { label: label.to_string(), mark });
    }

    /// Close the innermost group. With `rollback` its changes are undone and forgotten (no redo
    /// step is left); otherwise the entries it made are merged into one. Sculpt strokes inside a
    /// group stay separate entries (they store vertex deltas, not scenes). Returns how many
    /// entries the group made.
    pub fn end_group(&mut self, rollback: bool) -> usize {
        let Some(g) = self.groups.pop() else { return 0 };
        self.sync_sculpt();
        let made = (self.undo.len() + self.undo.dropped).saturating_sub(g.mark).min(self.undo.len());
        if rollback {
            for _ in 0..made {
                self.undo_once();
            }
            self.undo.clear_redo();
            if self.groups.is_empty()
                && let Some(rec) = self.recorder.as_mut()
            {
                rec.close_group(&g.label, false, false);
            }
            return made;
        }
        if made > 1 && self.groups.is_empty() {
            self.fold_last(made, &g.label);
        }
        if self.groups.is_empty()
            && let Some(rec) = self.recorder.as_mut()
        {
            rec.close_group(&g.label, true, made > 0);
        }
        made
    }

    /// Merge the newest `n` undo entries into one step named `label`, when they are all scene
    /// changes (the step then replays as one batch). Returns whether it did; otherwise the
    /// entries are left as they were.
    fn fold_last(&mut self, n: usize, label: &str) -> bool {
        if n == 0 {
            return false;
        }
        let entries = self.undo.take_last(n);
        if entries.len() == n
            && entries.iter().all(|e| matches!(e, UndoEntry::Scene { .. }))
            && let (Some(UndoEntry::Scene { before, .. }), Some(UndoEntry::Scene { after, .. })) = (entries.first(), entries.last())
        {
            let (before, after) = (before.clone(), after.clone());
            let bytes = 512 + self.scene.len() * 300;
            let mut commands = Vec::new();
            for e in &entries {
                match e.command() {
                    // Flatten, so merging again and again does not nest batches without end.
                    Command::Batch { commands: inner, .. } => commands.extend(inner.iter().cloned()),
                    c => commands.push(c.clone()),
                }
            }
            let cmd = Command::Batch { label: Some(label.to_string()), commands };
            self.undo.push_done(UndoEntry::Scene { label: label.to_string(), cmd: Box::new(cmd), before, after, bytes });
            return true;
        }
        for e in entries {
            self.undo.push_done(e);
        }
        false
    }

    /// A place in the undo history, for [`Document::fold_undo_since`]. It stays valid when old
    /// entries are dropped to stay within the memory budget.
    pub fn undo_mark(&self) -> usize {
        self.undo.len() + self.undo.dropped
    }

    /// Merge the undo entries made since `mark` into one step. Without `into_previous` the step is
    /// named `label`; with it the entry just before `mark` (the user's step the changes answer)
    /// joins them and keeps its own name. Does not touch the redo history. Only scene changes
    /// merge (a sculpt stroke before the mark is never joined); returns how many entries became
    /// one, or 0 when nothing was merged.
    pub fn fold_undo_since(&mut self, mark: usize, label: &str, into_previous: bool) -> usize {
        self.sync_sculpt();
        let made = self.undo_mark().saturating_sub(mark).min(self.undo.len());
        if made == 0 {
            return 0;
        }
        let mut n = made;
        let mut name = label.to_string();
        if into_previous && let Some(UndoEntry::Scene { label, .. }) = self.undo.newest(made) {
            name = label.clone();
            n += 1;
        }
        if self.fold_last(n, &name) { n } else { 0 }
    }

    /// How many undo groups are open.
    pub fn group_depth(&self) -> usize {
        self.groups.len()
    }

    // ---- export ----

    /// The scene as export items: evaluated meshes, smooth cages replacing their inputs.
    pub fn export_items(&mut self) -> Vec<Item> {
        self.export_items_indexed().0
    }

    /// [`Document::export_items`] and the item each exported object became.
    pub(crate) fn export_items_indexed(&mut self) -> (Vec<Item>, std::collections::HashMap<ObjectId, usize>) {
        self.sync_sculpt();
        let order = self.scene.tree_order();
        let mut index: std::collections::HashMap<ObjectId, usize> = std::collections::HashMap::new();
        let mut items = Vec::new();
        for (id, _) in order {
            let Some(o) = self.scene.get(id).cloned() else { continue };
            if self.scene.is_cage_input(id)
                || matches!(o.kind, ObjectKind::Deformer { .. } | ObjectKind::CloneModifier { .. } | ObjectKind::Skin { .. } | ObjectKind::PointDeformer { .. })
                // A curve has no surface; the generators that use it export their mesh.
                || matches!(o.kind, ObjectKind::Spline { .. })
                // A cache that deforms a mesh is no object of its own; a particle system exports as instances.
                || (matches!(o.kind, ObjectKind::Sim { .. }) && !self.scene.is_particles(id))
                || !self.scene.renders(id)
            {
                continue;
            }
            let evaluated = match o.kind {
                // Joints export as empty nodes; a skinned mesh exports in its current pose.
                ObjectKind::Group | ObjectKind::Joint { .. } => None,
                _ => Some(self.eval.evaluate(&self.scene, id)),
            };
            let parent = o.parent.and_then(|p| index.get(&p).copied());
            index.insert(id, items.len());
            // A clone generator exports as a group with one node per clone, all sharing the source
            // mesh (glTF nodes may share a mesh).
            let instances = evaluated.as_ref().and_then(|e| e.instances.clone());
            let mesh = if instances.is_some() { None } else { evaluated.map(|e| e.mesh) };
            let here = items.len();
            items.push(Item {
                name: o.name.clone(),
                parent,
                transform: o.effective_transform(),
                mesh,
                material: o.material.clone(),
                surface_materials: o.surface_materials.clone(),
            });
            if let Some(inst) = instances {
                // Instanced fur without a mesh of its own takes the hair's colour.
                let material = inst
                    .source_object
                    .and_then(|s| self.scene.get(s))
                    .map(|s| s.material.clone())
                    .or_else(|| matches!(o.kind, ObjectKind::Hair { .. }).then(|| o.material.clone()))
                    .unwrap_or_default();
                let mut baked_vertices = 0usize;
                for c in &inst.clones.instances {
                    let (transform, mesh) = clone_node(c.matrix, &inst.source, &mut baked_vertices);
                    items.push(Item {
                        name: format!("{} {}", o.name, c.index + 1),
                        parent: Some(here),
                        transform,
                        mesh: Some(mesh),
                        material: material.clone(),
                        surface_materials: Vec::new(),
                    });
                }
            }
        }
        (items, index)
    }

    /// The painted maps of the exported items that have texture paint, by item index.
    fn painted_maps(&mut self, items: &[Item], index: &std::collections::HashMap<ObjectId, usize>) -> Result<Vec<(usize, exchange::ItemMaps)>, EngineError> {
        let mut found: Vec<(usize, ObjectId)> = index.iter().map(|(id, i)| (*i, *id)).collect();
        found.sort_unstable_by_key(|(i, _)| *i);
        let mut out = Vec::new();
        for (i, id) in found {
            let Some(item) = items.get(i) else { continue };
            let Some(mesh) = &item.mesh else { continue };
            let Some(paint) = self.scene.paint(id).cloned() else { continue };
            out.push((i, modelcraft_formats::paint_export::item_maps(&paint, &item.material, mesh)?));
        }
        Ok(out)
    }

    pub fn export(&mut self, path: &Path) -> Result<(), EngineError> {
        self.export_with(path, exchange::Convert::default())
    }

    /// Export into another up axis or unit (`convert.scale`: metres per file unit).
    pub fn export_with(&mut self, path: &Path, convert: exchange::Convert) -> Result<(), EngineError> {
        self.export_report(path, convert).map(|_| ())
    }

    /// [`Document::export_with`], returning what the format could not keep. A `.glb` of a scene
    /// with skins, blend shapes, curves or constraints is written with them (joints, weights,
    /// morph targets and one clip of the playback range) instead of as the posed mesh.
    pub fn export_report(&mut self, path: &Path, convert: exchange::Convert) -> Result<Vec<String>, EngineError> {
        let kind = Kind::from_path(path)
            .filter(|k| k.can_write())
            .ok_or_else(|| EngineError::Invalid("export to .glb, .obj, .stl, .fbx, .3mf, .usda, .usdz or .abc".into()))?;
        if kind == Kind::Glb && convert == exchange::Convert::default() && modelcraft_formats::gltf_rig::scene_has_rig(&self.scene) {
            self.sync_sculpt();
            let (bytes, warnings) = modelcraft_formats::gltf_rig::export_glb(&self.scene)?;
            craft_atomic_write(path, &bytes)?;
            return Ok(warnings);
        }
        if kind == Kind::Abc {
            let bytes = self.alembic(convert)?;
            craft_atomic_write(path, &bytes)?;
            return Ok(Vec::new());
        }
        let usdz = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("usdz"));
        let mut notes = Vec::new();
        let mut bytes = if kind == Kind::Usda && !self.scene.variants.list.is_empty() {
            self.usd_with_variants(convert, (!usdz).then_some(path), &mut notes)?
        } else if kind == Kind::Usda && !usdz {
            // Text USD keeps file references to other USD files as references; a package must
            // hold everything, so a .usdz copies them.
            let (items, index) = self.export_items_indexed();
            let (references, why) = crate::usd_refs::references(self, &index, path, convert);
            notes.extend(why);
            exchange::export_usd_referencing(&items, &references, convert)?
        } else if kind == Kind::Glb && !self.scene.texture_paint.is_empty() {
            let (items, index) = self.export_items_indexed();
            let maps = self.painted_maps(&items, &index)?;
            exchange::export_with_maps(&items, kind, convert, &maps)?
        } else {
            exchange::export_with(&self.export_items(), kind, convert)?
        };
        if usdz {
            bytes = modelcraft_formats::usd::package(&bytes)?;
        }
        craft_atomic_write(path, &bytes)?;
        Ok(notes)
    }

    /// The scene as an Alembic archive. A scene with keys or simulations is sampled at every frame
    /// of the playback range (transforms and points move, polygons stay); a still one is one
    /// sample.
    fn alembic(&mut self, convert: exchange::Convert) -> Result<Vec<u8>, EngineError> {
        self.sync_sculpt();
        let time = self.scene.anim.time;
        let fps = if time.fps.is_finite() && time.fps > 0.0 { time.fps } else { 24.0 };
        let moves = !self.scene.anim.is_empty() || self.scene.objects().iter().any(|o| matches!(o.kind, ObjectKind::Sim { .. }));
        let (first, last) = (time.start.floor(), time.end.floor().max(time.start.floor()));
        if !moves || !(first.is_finite() && last.is_finite()) || last <= first {
            return Ok(exchange::export_abc_frames(&[self.export_items()], fps, self.scene.anim.frame / fps, convert)?);
        }
        let count = (last - first) as usize + 1;
        if count > modelcraft_formats::abc_write::MAX_FRAMES {
            return Err(EngineError::Invalid(format!(
                "the playback range has {count} frames; an Alembic export holds at most {}",
                modelcraft_formats::abc_write::MAX_FRAMES
            )));
        }
        // A copy plays the frames, so the open scene stays where it is.
        let mut d = Document::from_scene(self.scene.clone());
        let mut frames = Vec::with_capacity(count);
        for k in 0..count {
            d.scene.set_frame(first + k as f64);
            frames.push(d.export_items());
        }
        Ok(exchange::export_abc_frames(&frames, fps, first / fps, convert)?)
    }

    /// USD text with the scene variants as a variant set: the main scene and each variant applied
    /// to a copy of the scene, exported the same way ([`exchange::export_usd_variants`]).
    /// With `referencing` (the exported file), file references to other USD files stay
    /// references ([`crate::usd_refs`]); `notes` gets why others were copied.
    fn usd_with_variants(&mut self, convert: exchange::Convert, referencing: Option<&Path>, notes: &mut Vec<String>) -> Result<Vec<u8>, EngineError> {
        self.sync_sculpt();
        let items_with =
            |scene: &modelcraft_scene::Scene, which: Option<u32>| -> Result<(Vec<Item>, std::collections::HashMap<ObjectId, usize>), EngineError> {
                let mut s = scene.clone();
                s.switch_variant(which)?;
                Ok(Document::from_scene(s).export_items_indexed())
            };
        let (main, index) = items_with(&self.scene, None)?;
        let mut variants = Vec::new();
        for v in self.scene.variants.list.clone() {
            variants.push((v.name.clone(), items_with(&self.scene, Some(v.id))?.0));
        }
        let references = match referencing {
            Some(out) => {
                let (references, why) = crate::usd_refs::references(self, &index, out, convert);
                notes.extend(why);
                references
            }
            None => Vec::new(),
        };
        Ok(exchange::export_usd_variants_referencing(&main, &variants, &references, convert)?)
    }

    /// Replace a generator with a mesh object of what it shows ([`Command::BakeToMesh`]). Refused
    /// for anything that is not a generator, for a generator with errors (what it shows is not
    /// what it would make) and for instanced clones (they are not part of its mesh).
    fn bake_to_mesh(&mut self, id: ObjectId) -> Result<(), EngineError> {
        let o = self.scene.get(id).ok_or(SceneError::NoObject(id))?;
        let name = o.name.clone();
        let spline_gen = matches!(o.kind, ObjectKind::SplineGenerator { .. });
        match o.kind {
            ObjectKind::Generator { .. }
            | ObjectKind::SplineGenerator { .. }
            | ObjectKind::Array { .. }
            | ObjectKind::Symmetry { .. }
            | ObjectKind::SmoothCage { .. }
            | ObjectKind::Cloner { .. } => {}
            ObjectKind::Mesh { .. } => return invalid(format!("{name} is a mesh already: Collapse History bakes its steps")),
            _ => return invalid(format!("{name} is not a generator: only a generator, array, symmetry, smooth cage or clone generator bakes into a mesh")),
        }
        let e = self.eval.evaluate(&self.scene, id);
        if let Some(err) = e.errors.first() {
            return invalid(format!("{name} cannot be baked while it has an error: {}", err.message));
        }
        if e.instances.is_some() {
            return invalid(format!("{name}'s clones are instances: turn instancing off to bake them into one mesh"));
        }
        if e.mesh.face_count() == 0 {
            return invalid(format!("{name} shows no mesh to bake"));
        }
        // The inputs it used: those shown through it, and a spline generator's splines.
        let mut inputs: Vec<ObjectId> = self.scene.children(id).into_iter().filter(|c| self.scene.is_cage_input(*c)).collect();
        if spline_gen {
            inputs.extend(self.scene.spline_children(id));
        }
        crate::organize::realize_instances_of(self, &inputs);
        for c in &inputs {
            self.scene.remove(*c);
        }
        self.scene.edit(id)?.kind = ObjectKind::Mesh { source: Source::Mesh { mesh: e.mesh.clone() }, steps: Vec::new() };
        Ok(())
    }

    /// Bake the vertices of one object over a run of frames: its final mesh (history, deformers,
    /// animated parameters) at every `step` frames from `start` to `end`, in the object's own
    /// space or, with `world`, in world space with its animated transform applied. The current
    /// frame is restored afterwards. Fails when the vertex count changes during the span.
    pub fn bake_points(
        &mut self,
        id: ObjectId,
        start: f64,
        end: f64,
        step: f64,
        world: bool,
    ) -> Result<modelcraft_formats::pointcache::PointCache, EngineError> {
        if self.scene.get(id).is_none() {
            return Err(SceneError::NoObject(id).into());
        }
        if !(start.is_finite() && end.is_finite() && step.is_finite()) || end < start || step <= 0.0 || (end - start) / step > 1_000_000.0 {
            return invalid("a bake needs start <= end, a positive step and at most a million samples");
        }
        self.sync_sculpt();
        let now = self.scene.anim.frame;
        let frames = ((end - start) / step).floor() as usize + 1;
        let mut cache: Option<modelcraft_formats::pointcache::PointCache> = None;
        let mut failed = None;
        for i in 0..frames {
            let f = start + i as f64 * step;
            self.scene.set_frame(f);
            let mesh = self.eval.evaluate(&self.scene, id).mesh;
            let m = if world { self.scene.world_matrix(id) } else { glam::Mat4::IDENTITY };
            let pts: Vec<glam::Vec3> = mesh.positions().iter().map(|p| m.transform_point3(*p)).collect();
            let c = cache.get_or_insert_with(|| modelcraft_formats::pointcache::PointCache::new(self.scene.anim.time.fps, start, step, pts.len()));
            if let Err(e) = c.push(&pts) {
                failed = Some(EngineError::Invalid(format!("frame {f}: {e} (the mesh must keep its vertex count)")));
                break;
            }
        }
        self.scene.set_frame(now);
        match (failed, cache) {
            (Some(e), _) => Err(e),
            (None, Some(c)) => Ok(c),
            (None, None) => invalid("nothing to bake"),
        }
    }

    /// [`Document::bake_points`] written as an Alembic archive (one mesh whose points are
    /// sampled per frame), with the polygons of the object's mesh as it is now.
    pub fn bake_points_abc(&mut self, id: ObjectId, start: f64, end: f64, step: f64, world: bool) -> Result<Vec<u8>, EngineError> {
        let cache = self.bake_points(id, start, end, step, world)?;
        let mesh = self.eval.evaluate(&self.scene, id).mesh;
        let (mut counts, mut indices) = (Vec::with_capacity(mesh.face_count()), Vec::new());
        for f in 0..mesh.face_count() as u32 {
            let before = indices.len();
            indices.extend(mesh.face_vertices(f));
            counts.push((indices.len() - before) as u32);
        }
        let name = self.scene.get(id).map(|o| o.name.clone()).unwrap_or_else(|| "object".into());
        cache.to_abc(&name, counts, indices).map_err(|e| EngineError::Invalid(e.to_string()))
    }

    /// Write the UV layout of a mesh object as `.svg` or `.png`: the given object, or the first
    /// visible mesh that has UVs. `size` is the picture's side in pixels.
    pub fn export_uv_layout(&mut self, path: &Path, object: Option<ObjectId>, size: u32) -> Result<(), EngineError> {
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        if ext != "svg" && ext != "png" {
            return Err(EngineError::Invalid("export the UV layout to .svg or .png".into()));
        }
        self.sync_sculpt();
        let id = match object {
            Some(id) => id,
            None => {
                let ids: Vec<ObjectId> = self.scene.tree_order().into_iter().map(|(id, _)| id).collect();
                ids.into_iter()
                    .find(|id| {
                        matches!(self.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))
                            && self.scene.visible(*id)
                            && self.eval.evaluate(&self.scene, *id).mesh.has_uvs()
                    })
                    .ok_or_else(|| EngineError::Invalid("no visible mesh has UVs".into()))?
            }
        };
        if self.scene.get(id).is_none() {
            return Err(EngineError::Invalid(format!("no object {}", id.0)));
        }
        let mesh = self.eval.evaluate(&self.scene, id).mesh;
        let bytes = if ext == "svg" { uvlayout::svg(&mesh, size)?.into_bytes() } else { uvlayout::png(&mesh, size)? };
        craft_atomic_write(path, &bytes)
    }

    /// Write one layout picture per UDIM tile the mesh's UVs lie in, named `stem.1001.ext`,
    /// `stem.1002.ext`, … next to `path`'s stem (`path` has the `.svg` or `.png` extension).
    /// Returns the files written; a mesh whose UVs lie in no tile writes none and is an error.
    pub fn export_uv_layout_udim(&mut self, path: &Path, object: Option<ObjectId>, size: u32) -> Result<Vec<std::path::PathBuf>, EngineError> {
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        if ext != "svg" && ext != "png" {
            return Err(EngineError::Invalid("export the UV layout to .svg or .png".into()));
        }
        self.sync_sculpt();
        let id = match object {
            Some(id) => id,
            None => {
                let ids: Vec<ObjectId> = self.scene.tree_order().into_iter().map(|(id, _)| id).collect();
                ids.into_iter()
                    .find(|id| {
                        matches!(self.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))
                            && self.scene.visible(*id)
                            && self.eval.evaluate(&self.scene, *id).mesh.has_uvs()
                    })
                    .ok_or_else(|| EngineError::Invalid("no visible mesh has UVs".into()))?
            }
        };
        if self.scene.get(id).is_none() {
            return Err(EngineError::Invalid(format!("no object {}", id.0)));
        }
        let mesh = self.eval.evaluate(&self.scene, id).mesh;
        let tiles = modelcraft_uvpack::udim_tiles(&mesh);
        if tiles.is_empty() {
            return Err(EngineError::Invalid("the UVs lie in no UDIM tile (1001 to 1100)".into()));
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("uv-layout").to_string();
        let mut written = Vec::with_capacity(tiles.len());
        for number in tiles {
            let Some((column, row)) = modelcraft_uvpack::tile_of_number(number) else { continue };
            let bytes = if ext == "svg" {
                uvlayout::svg_tile(&mesh, size, column as u32, row as u32)?.into_bytes()
            } else {
                uvlayout::png_tile(&mesh, size, column as u32, row as u32)?
            };
            let file = path.with_file_name(format!("{stem}.{number}.{ext}"));
            craft_atomic_write(&file, &bytes)?;
            written.push(file);
        }
        Ok(written)
    }

    /// Total triangles of everything visible (for the status bar).
    pub fn triangle_count(&mut self) -> usize {
        let ids: Vec<ObjectId> = self.scene.objects().iter().map(|o| o.id).collect();
        ids.into_iter()
            .filter(|id| !self.scene.is_cage_input(*id))
            .map(|id| match &self.sculpt {
                Some(s) if s.id == id => s.mesh.triangle_count(),
                _ => {
                    let e = self.eval.evaluate(&self.scene, id);
                    e.mesh.triangle_count() + e.instances.map_or(0, |i| i.triangle_count())
                }
            })
            .sum()
    }
}

/// Most vertices all the baked clones of one generator may add to an export.
const MAX_BAKED_VERTICES: usize = 16_000_000;

/// The node for one clone. A glTF node carries translation, rotation and scale only, so a clone
/// whose matrix has shear (a stretch applied after a rotation) cannot be one node over the shared
/// mesh: it gets its own copy of the mesh with the matrix applied to the points, and an identity
/// transform. `baked_vertices` counts those copies; past [`MAX_BAKED_VERTICES`] a sheared clone
/// falls back to its nearest rotation and scale.
fn clone_node(
    matrix: glam::Mat4,
    source: &std::sync::Arc<modelcraft_scene::PolyMesh>,
    baked_vertices: &mut usize,
) -> (modelcraft_scene::Transform, std::sync::Arc<modelcraft_scene::PolyMesh>) {
    let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
    let rebuilt = glam::Mat4::from_scale_rotation_translation(scale, rotation, translation);
    let tolerance = 1e-4 * matrix.to_cols_array().iter().fold(1.0f32, |m, v| m.max(v.abs()));
    let trs = rebuilt.to_cols_array().iter().zip(matrix.to_cols_array()).all(|(a, b)| (a - b).abs() <= tolerance);
    if trs || !matrix.is_finite() || *baked_vertices + source.vertex_count() > MAX_BAKED_VERTICES {
        return (modelcraft_scene::Transform { translation, rotation, scale }.sanitized(), source.clone());
    }
    *baked_vertices += source.vertex_count();
    let mut baked = (**source).clone();
    baked.map_positions(|_, p| matrix.transform_point3(p));
    // A matrix that mirrors turns the faces inside out; put them back the right way round.
    if matrix.determinant() < 0.0 {
        let all: Vec<u32> = (0..baked.face_count() as u32).collect();
        if let Ok(flipped) = modelcraft_ops::edit::flip_faces(&baked, &all) {
            baked = flipped;
        }
    }
    (modelcraft_scene::Transform::default(), std::sync::Arc::new(baked))
}

fn craft_atomic_write(path: &Path, bytes: &[u8]) -> Result<(), EngineError> {
    craft_atomic::atomic_write(path, bytes).map_err(|e| FormatError::io(path, e).into())
}

fn title(kind: &str) -> String {
    let s = kind.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    }
}

/// Two scenes hold the same objects (revisions, which are cache keys, aside).
fn same_content(a: &Scene, b: &Scene) -> bool {
    a.len() == b.len()
        && a.objects().iter().zip(b.objects()).all(|(x, y)| {
            let mut x = x.clone();
            x.rev = y.rev;
            x == *y
        })
}

trait RepairedOr {
    fn repaired_or(self, fallback: &Scene) -> Scene;
}

impl RepairedOr for Scene {
    /// Bump revisions on a restored snapshot so caches re-evaluate.
    fn repaired_or(self, fallback: &Scene) -> Scene {
        self.repaired().unwrap_or_else(|_| fallback.clone())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
