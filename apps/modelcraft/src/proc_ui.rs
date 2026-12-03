//! Procedural actions that are not "add an object": binding a wrap deformer to its target, and
//! tracing a clone generator's clones into splines.
//! Each is in the command palette and the Create menu's Deformers submenu; the Properties
//! section of the deformer has the same action as a button.

use modelcraft_engine::Command;
use modelcraft_engine::scene::{Deformer, ObjectId, ObjectKind};

use crate::app::ModelApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcAction {
    /// Bind the selected wrap deformer to its target as both are now.
    BindWrap,
    /// Bind the selected wire deformer to its spline in the spline's rest shape.
    BindWire,
    /// One spline per clone of the selected clone generator, through where it is over the
    /// timeline's playback range.
    TracePaths,
    /// One spline through the selected clone generator's clones as they are now.
    ConnectClones,
    /// Paint the selected deformer's weights per point in the viewport (on, or off again).
    PaintDeformerWeights,
    /// Pick the clones the selected clone modifier acts on, in the viewport (on, or off again).
    PickClones,
    /// Pick and drag the selected lattice's control points in the viewport (on, or off again).
    EditLatticePoints,
    /// Make each piece of the selected fracture (each patch of its result) an object of its own.
    SplitPieces,
    /// Simulate the clones of the selected Dynamics clone modifier's generator as rigid bodies.
    SimulateClones,
}

impl ProcAction {
    pub const ALL: [ProcAction; 9] = [
        ProcAction::BindWrap,
        ProcAction::BindWire,
        ProcAction::TracePaths,
        ProcAction::ConnectClones,
        ProcAction::PaintDeformerWeights,
        ProcAction::PickClones,
        ProcAction::EditLatticePoints,
        ProcAction::SplitPieces,
        ProcAction::SimulateClones,
    ];

    pub fn label(self) -> String {
        match self {
            ProcAction::BindWrap => tl!("Bind Wrap"),
            ProcAction::BindWire => tl!("Bind Wire"),
            ProcAction::TracePaths => tl!("Trace Clone Paths"),
            ProcAction::ConnectClones => tl!("Connect Clones"),
            ProcAction::PaintDeformerWeights => tl!("Paint Deformer Weights"),
            ProcAction::PickClones => tl!("Pick Clones"),
            ProcAction::EditLatticePoints => tl!("Edit Lattice Points"),
            ProcAction::SplitPieces => tl!("Split into Piece Objects"),
            ProcAction::SimulateClones => tl!("Simulate Clones"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ProcAction::BindWrap => "deform.bind_wrap",
            ProcAction::BindWire => "deform.bind_wire",
            ProcAction::TracePaths => "clone.trace_paths",
            ProcAction::ConnectClones => "clone.connect",
            ProcAction::PaintDeformerWeights => "deform.paint_weights",
            ProcAction::PickClones => "clone.pick",
            ProcAction::EditLatticePoints => "deform.lattice_points",
            ProcAction::SplitPieces => "fracture.pieces",
            ProcAction::SimulateClones => "clone.simulate",
        }
    }
}

/// The wrap deformer the action works on: the selected one, or the one under the selected mesh.
pub fn wrap_target(app: &ModelApp) -> Option<ObjectId> {
    let scene = &app.doc.scene;
    let is_wrap =
        |id: ObjectId| matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Deformer { deformer: Deformer::Wrap { .. } | Deformer::Wire { .. }, .. }));
    let sel = *app.selection.last()?;
    if is_wrap(sel) {
        return Some(sel);
    }
    scene.children(sel).into_iter().find(|c| is_wrap(*c))
}

/// The clone generator the trace actions work on: the selected one, or the one holding the
/// selected clone modifier.
pub fn cloner_target(app: &ModelApp) -> Option<ObjectId> {
    let scene = &app.doc.scene;
    let sel = *app.selection.last()?;
    let is_cloner = |id: ObjectId| matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::Cloner { .. }));
    if is_cloner(sel) {
        return Some(sel);
    }
    scene.get(sel).and_then(|o| o.parent).filter(|p| is_cloner(*p))
}

pub fn run(app: &mut ModelApp, a: ProcAction) {
    match a {
        ProcAction::PickClones => crate::clone_pick_ui::toggle(app),
        ProcAction::EditLatticePoints => crate::lattice_pick_ui::toggle(app),
        ProcAction::SplitPieces => {
            let id = app.selection.last().copied().filter(|id| app.doc.scene.get(*id).is_some_and(|o| o.kind.makes_geometry()));
            match id {
                None => app.status = tl!("Select a fracture (or another object made of pieces) to split"),
                Some(id) => {
                    if app.run(Command::Parts(modelcraft_engine::parts::PartsCommand::Pieces { id })) {
                        app.status = tl!("Each piece is now an object of its own; the original is hidden");
                    }
                }
            }
        }
        ProcAction::SimulateClones => {
            let scene = &app.doc.scene;
            let is_dynamics =
                |id: ObjectId| matches!(scene.get(id).map(|o| &o.kind), Some(ObjectKind::CloneModifier { modifier, .. }) if modifier.kind() == "dynamics");
            // The selected Dynamics modifier, or the first one in the selected clone generator.
            let id = app.selection.last().copied().and_then(|s| if is_dynamics(s) { Some(s) } else { scene.children(s).into_iter().find(|c| is_dynamics(*c)) });
            match id {
                None => app.status = tl!("Select a Dynamics clone modifier (or its clone generator) to simulate"),
                Some(id) => {
                    if app.run(Command::SimulateClones { id }) {
                        app.status = tl!("Clones simulated: play the timeline to see them fall");
                    }
                }
            }
        }
        ProcAction::PaintDeformerWeights => {
            let sel = app.selection.last().copied();
            crate::deformer_weights_ui::toggle(app, sel);
        }
        ProcAction::TracePaths | ProcAction::ConnectClones => {
            let Some(cloner) = cloner_target(app) else {
                app.status = tl!("Select a clone generator to trace");
                return;
            };
            let time = app.doc.scene.anim.time;
            let mode = if a == ProcAction::TracePaths {
                modelcraft_engine::trace::TraceMode::Paths { start: time.start, end: time.end, step: 1.0 }
            } else {
                modelcraft_engine::trace::TraceMode::Connect { closed: false }
            };
            // The status line shows the result or its warnings (clones left out).
            app.run(Command::TraceClones { cloner, mode });
        }
        ProcAction::BindWrap | ProcAction::BindWire => match wrap_target(app) {
            None => {
                app.status = if a == ProcAction::BindWire {
                    tl!("Select a wire deformer (or the mesh it is in) to bind")
                } else {
                    tl!("Select a wrap deformer (or the mesh it is in) to bind")
                }
            }
            Some(id) => {
                if app.run(Command::BindWrap { id }) {
                    app.status = if a == ProcAction::BindWire {
                        tl!("Wire bound: the mesh near the spline now follows it")
                    } else {
                        tl!("Wrap bound: the mesh now follows its target")
                    };
                }
            }
        },
    }
}

/// The procedural groups of the object menu (the viewport's and the Scene tree's,
/// `view_menu::object_groups`) for the active object, only those that apply to it: deform or
/// clone a mesh, add a clone modifier or a falloff field, and the actions of a deformer, clone
/// generator, clone modifier, lattice or object made of pieces. Every entry is an [`Action`], so
/// the palette and the Create menu run the same thing.
pub fn context_entries(app: &ModelApp) -> Vec<crate::view_menu::Group> {
    use crate::actions::{Action, CLONERS, DEFORMERS, FIELDS, MODIFIERS};
    use modelcraft_engine::scene::point_deform::PointDeformer;
    let Some(id) = app.active() else { return Vec::new() };
    let scene = &app.doc.scene;
    let Some(o) = scene.get(id) else { return Vec::new() };
    let is_dynamics = |c: ObjectId| matches!(scene.get(c).map(|o| &o.kind), Some(ObjectKind::CloneModifier { modifier, .. }) if modifier.kind() == "dynamics");
    let fields = || (Some(tl!("Add Falloff Field")), FIELDS.iter().map(|f| Action::AddField(f)).collect::<Vec<_>>());
    let mut groups: Vec<crate::view_menu::Group> = Vec::new();
    let mut own: Vec<ProcAction> = Vec::new();
    match &o.kind {
        ObjectKind::Mesh { .. } => groups.push((Some(tl!("Add Deformer")), DEFORMERS.iter().map(|d| Action::AddDeformer(d)).collect())),
        ObjectKind::Deformer { deformer, .. } => {
            match deformer {
                Deformer::Wrap { .. } => own.push(ProcAction::BindWrap),
                Deformer::Wire { .. } => own.push(ProcAction::BindWire),
                _ => {}
            }
            own.push(ProcAction::PaintDeformerWeights);
            groups.push(fields());
        }
        ObjectKind::PointDeformer { deformer: PointDeformer::Lattice { .. } } => own.push(ProcAction::EditLatticePoints),
        ObjectKind::Cloner { .. } => {
            groups.push((Some(tl!("Add Clone Modifier")), MODIFIERS.iter().map(|m| Action::AddCloneModifier(m)).collect()));
            own.extend([ProcAction::TracePaths, ProcAction::ConnectClones]);
            if scene.children(id).into_iter().any(is_dynamics) {
                own.push(ProcAction::SimulateClones);
            }
        }
        ObjectKind::CloneModifier { .. } => {
            own.push(ProcAction::PickClones);
            if is_dynamics(id) {
                own.push(ProcAction::SimulateClones);
            }
            groups.push(fields());
        }
        ObjectKind::Generator { generator, .. } if matches!(generator.kind(), "fracture" | "text") => own.push(ProcAction::SplitPieces),
        _ => {}
    }
    let mut actions: Vec<Action> = own.into_iter().map(Action::Proc).collect();
    // Clone it: anything that makes geometry is a source (the spline layout needs a spline, so
    // it is offered on splines instead, where the spline becomes the path).
    if o.kind.makes_geometry() {
        groups.push((Some(tl!("Clone")), CLONERS.iter().filter(|c| **c != "spline").map(|c| Action::AddCloner(c)).collect()));
    } else if scene.is_spline(id) {
        actions.push(Action::AddCloner("spline"));
    }
    if !actions.is_empty() {
        groups.insert(0, (None, actions));
    }
    groups
}
