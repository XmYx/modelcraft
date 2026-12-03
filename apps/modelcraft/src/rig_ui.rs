//! Rigging in the app: the Rig menu and its actions (joints, mirroring, orienting, binding a
//! skin, weight tools) and the bones drawn in the viewport. Every action is a command with
//! typed parameters; joints are placed by number (Properties, Transform by Numbers) or with the
//! move gizmo after they are added.

use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{BindMethod, Command, RigCommand, WeightOp};

use crate::app::ModelApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigAction {
    AddJoint,
    OrientJoints,
    MirrorJoints,
    BindSkin,
    UnbindSkin,
    ToggleDualQuaternion,
    NormalizeWeights,
    PruneWeights,
    MirrorWeights,
    AddIk,
    AddSplineIk,
    ConstrainPosition,
    ConstrainRotation,
    ConstrainScale,
    ConstrainAsChild,
    ConstrainLookAt,
    MatchFk,
    MatchIk,
    BakeConstraints,
    RemoveConstraints,
    AddBlendShape,
    AddInBetween,
    AddLattice,
    AddCluster,
    StackEarlier,
    StackLater,
    PlaceJoints,
    PaintWeights,
    FollowSpline,
    Shake,
    BakeSimulation,
    CopyWeights,
    ImportMotion,
    Retarget,
    AddControl,
    MakeCharacterSet,
    KeyCharacterSet,
    CharacterSets,
    AddFaceRig,
    AddShapeSliders,
    PosedCopy,
    AddCorrective,
    AddControl,
    MakeCharacterSet,
    KeyCharacterSet,
    CharacterSets,
    AddBiped,
    AddQuadruped,
    AddMuscle,
}

impl RigAction {
    /// A slice, not an array, so pull requests that each add an action do not have to agree on a count.
    pub const ALL: &[RigAction] = &[
        RigAction::AddJoint,
        RigAction::OrientJoints,
        RigAction::MirrorJoints,
        RigAction::BindSkin,
        RigAction::UnbindSkin,
        RigAction::ToggleDualQuaternion,
        RigAction::NormalizeWeights,
        RigAction::PruneWeights,
        RigAction::MirrorWeights,
        RigAction::AddIk,
        RigAction::AddSplineIk,
        RigAction::ConstrainPosition,
        RigAction::ConstrainRotation,
        RigAction::ConstrainScale,
        RigAction::ConstrainAsChild,
        RigAction::ConstrainLookAt,
        RigAction::MatchFk,
        RigAction::MatchIk,
        RigAction::BakeConstraints,
        RigAction::RemoveConstraints,
        RigAction::AddBlendShape,
        RigAction::AddInBetween,
        RigAction::AddLattice,
        RigAction::AddCluster,
        RigAction::StackEarlier,
        RigAction::StackLater,
        RigAction::PlaceJoints,
        RigAction::PaintWeights,
        RigAction::FollowSpline,
        RigAction::Shake,
        RigAction::BakeSimulation,
        RigAction::CopyWeights,
        RigAction::ImportMotion,
        RigAction::Retarget,
        RigAction::AddControl,
        RigAction::MakeCharacterSet,
        RigAction::KeyCharacterSet,
        RigAction::CharacterSets,
        RigAction::AddFaceRig,
        RigAction::AddShapeSliders,
        RigAction::PosedCopy,
        RigAction::AddCorrective,
        RigAction::AddControl,
        RigAction::MakeCharacterSet,
        RigAction::KeyCharacterSet,
        RigAction::CharacterSets,
        RigAction::AddBiped,
        RigAction::AddQuadruped,
        RigAction::AddMuscle,
    ];

    pub fn label(self) -> String {
        match self {
            RigAction::AddJoint => tl!("Add Joint"),
            RigAction::OrientJoints => tl!("Orient Joints"),
            RigAction::MirrorJoints => tl!("Mirror Joints Across X"),
            RigAction::BindSkin => tl!("Bind Skin"),
            RigAction::UnbindSkin => tl!("Unbind Skin"),
            RigAction::ToggleDualQuaternion => tl!("Volume-Preserving Skin"),
            RigAction::NormalizeWeights => tl!("Normalize Skin Weights"),
            RigAction::PruneWeights => tl!("Prune Small Skin Weights"),
            RigAction::MirrorWeights => tl!("Mirror Skin Weights Across X"),
            RigAction::AddIk => tl!("Add IK to Joint Chain"),
            RigAction::AddSplineIk => tl!("Add Spline IK to Joint Chain"),
            RigAction::ConstrainPosition => tl!("Constrain Position"),
            RigAction::ConstrainRotation => tl!("Constrain Rotation"),
            RigAction::ConstrainScale => tl!("Constrain Scale"),
            RigAction::ConstrainAsChild => tl!("Constrain as Child"),
            RigAction::ConstrainLookAt => tl!("Constrain to Look At"),
            RigAction::MatchFk => tl!("Match FK to IK"),
            RigAction::MatchIk => tl!("Match IK to FK"),
            RigAction::BakeConstraints => tl!("Bake Constraints to Keys"),
            RigAction::RemoveConstraints => tl!("Remove Constraints"),
            RigAction::AddBlendShape => tl!("Add Blend Shape from Mesh"),
            RigAction::AddInBetween => tl!("Add In-Between Shape from Mesh"),
            RigAction::AddLattice => tl!("Add Lattice"),
            RigAction::AddCluster => tl!("Add Cluster from Vertices"),
            RigAction::StackEarlier => tl!("Move Deformer Earlier"),
            RigAction::StackLater => tl!("Move Deformer Later"),
            RigAction::PlaceJoints => tl!("Place Joints by Clicking"),
            RigAction::PaintWeights => tl!("Paint Skin Weights"),
            RigAction::FollowSpline => tl!("Follow Spline"),
            RigAction::Shake => tl!("Shake"),
            RigAction::BakeSimulation => tl!("Keys from Simulation"),
            RigAction::CopyWeights => tl!("Copy Skin Weights to Selected"),
            RigAction::ImportMotion => tl!("Import Motion Capture…"),
            RigAction::Retarget => tl!("Retarget Motion to Selected Skeleton"),
            RigAction::AddControl => tl!("Add Control to Joint"),
            RigAction::MakeCharacterSet => tl!("Make Character Set from Selection"),
            RigAction::KeyCharacterSet => tl!("Key Character Set"),
            RigAction::CharacterSets => tl!("Character Sets"),
            RigAction::AddFaceRig => tl!("Add Face Rig to Head Joint"),
            RigAction::AddShapeSliders => tl!("Add Sliders for Blend Shapes"),
            RigAction::PosedCopy => tl!("Copy Posed Mesh for Corrective"),
            RigAction::AddCorrective => tl!("Add Corrective Shape from Mesh"),
            RigAction::AddControl => tl!("Add Control to Joint"),
            RigAction::MakeCharacterSet => tl!("Make Character Set from Selection"),
            RigAction::KeyCharacterSet => tl!("Key Character Set"),
            RigAction::CharacterSets => tl!("Character Sets"),
            RigAction::AddBiped => tl!("Add Biped Rig"),
            RigAction::AddQuadruped => tl!("Add Quadruped Rig"),
            RigAction::AddMuscle => tl!("Add Muscle Between Selected"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            RigAction::AddJoint => "rig.add_joint",
            RigAction::OrientJoints => "rig.orient_joints",
            RigAction::MirrorJoints => "rig.mirror_joints",
            RigAction::BindSkin => "rig.bind_skin",
            RigAction::UnbindSkin => "rig.unbind_skin",
            RigAction::ToggleDualQuaternion => "rig.dual_quaternion",
            RigAction::NormalizeWeights => "rig.normalize_weights",
            RigAction::PruneWeights => "rig.prune_weights",
            RigAction::MirrorWeights => "rig.mirror_weights",
            RigAction::AddIk => "rig.add_ik",
            RigAction::AddSplineIk => "rig.add_spline_ik",
            RigAction::ConstrainPosition => "rig.constrain_position",
            RigAction::ConstrainRotation => "rig.constrain_rotation",
            RigAction::ConstrainScale => "rig.constrain_scale",
            RigAction::ConstrainAsChild => "rig.constrain_as_child",
            RigAction::ConstrainLookAt => "rig.constrain_look_at",
            RigAction::MatchFk => "rig.match_fk",
            RigAction::MatchIk => "rig.match_ik",
            RigAction::BakeConstraints => "rig.bake_constraints",
            RigAction::RemoveConstraints => "rig.remove_constraints",
            RigAction::AddBlendShape => "rig.add_blend_shape",
            RigAction::AddInBetween => "rig.add_in_between",
            RigAction::AddLattice => "rig.add_lattice",
            RigAction::AddCluster => "rig.add_cluster",
            RigAction::StackEarlier => "rig.stack_earlier",
            RigAction::StackLater => "rig.stack_later",
            RigAction::PlaceJoints => "rig.place_joints",
            RigAction::PaintWeights => "rig.paint_weights",
            RigAction::FollowSpline => "rig.follow_spline",
            RigAction::Shake => "rig.shake",
            RigAction::BakeSimulation => "rig.bake_simulation",
            RigAction::CopyWeights => "rig.copy_weights",
            RigAction::ImportMotion => "rig.import_motion",
            RigAction::Retarget => "rig.retarget",
            RigAction::AddControl => "rig.add_control",
            RigAction::MakeCharacterSet => "rig.make_character_set",
            RigAction::KeyCharacterSet => "rig.key_character_set",
            RigAction::CharacterSets => "rig.character_sets",
            RigAction::AddFaceRig => "rig.add_face_rig",
            RigAction::AddShapeSliders => "rig.add_shape_sliders",
            RigAction::PosedCopy => "rig.posed_copy",
            RigAction::AddCorrective => "rig.add_corrective",
            RigAction::AddControl => "rig.add_control",
            RigAction::MakeCharacterSet => "rig.make_character_set",
            RigAction::KeyCharacterSet => "rig.key_character_set",
            RigAction::CharacterSets => "rig.character_sets",
            RigAction::AddBiped => "rig.add_biped",
            RigAction::AddQuadruped => "rig.add_quadruped",
            RigAction::AddMuscle => "rig.add_muscle",
        }
    }

    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            RigAction::AddJoint => Some("Model: J"),
            _ => None,
        }
    }
}

fn is_joint(app: &ModelApp, id: ObjectId) -> bool {
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Joint { .. }))
}

fn is_mesh(app: &ModelApp, id: ObjectId) -> bool {
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))
}

/// The selected mesh a skin action works on.
fn target_mesh(app: &mut ModelApp) -> Option<ObjectId> {
    let mesh = app.selection.iter().copied().find(|id| is_mesh(app, *id));
    if mesh.is_none() {
        app.status = tl!("Select the skinned mesh first");
    }
    mesh
}

pub fn act(app: &mut ModelApp, a: RigAction) {
    match a {
        RigAction::AddJoint => {
            // Under the selected joint (a chain grows by pressing the key again), else at the origin.
            let parent = app.active().filter(|id| is_joint(app, *id));
            if app.run(Command::Rig(RigCommand::AddJoint { parent, position: None, name: None })) {
                app.status = match parent {
                    Some(_) => tl!("Joint added one unit up its parent; move it with the gizmo or by numbers"),
                    None => tl!("Joint added at the origin; press again to add a child joint"),
                };
            }
        }
        RigAction::OrientJoints => {
            let ids: Vec<ObjectId> = app.selection.iter().copied().filter(|id| is_joint(app, *id)).collect();
            if ids.is_empty() {
                app.status = tl!("Select a joint to orient it and the joints below it");
                return;
            }
            app.run(Command::Rig(RigCommand::OrientJoints { ids, aim: "y".into(), up: "z".into(), children: true }));
        }
        RigAction::MirrorJoints => {
            let Some(id) = app.active().filter(|id| is_joint(app, *id)) else {
                app.status = tl!("Select the first joint of the chain to mirror");
                return;
            };
            // Left ↔ right by the usual suffixes.
            let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
            let (find, replace) =
                [("_L", "_R"), ("_R", "_L"), ("Left", "Right"), ("Right", "Left")].into_iter().find(|(f, _)| name.contains(f)).unwrap_or(("", ""));
            app.run(Command::Rig(RigCommand::MirrorJoints { id, axis: "x".into(), find: find.into(), replace: replace.into() }));
        }
        RigAction::BindSkin => {
            let Some(mesh) = target_mesh(app) else { return };
            // The selected joints and every joint below them.
            let mut joints: Vec<ObjectId> = Vec::new();
            for id in app.selection.clone() {
                if is_joint(app, id) {
                    for j in app.doc.scene.subtree(id) {
                        if is_joint(app, j) && !joints.contains(&j) {
                            joints.push(j);
                        }
                    }
                }
            }
            if joints.is_empty() {
                app.status = tl!("Select the mesh and the first joint of its skeleton, then bind");
                return;
            }
            let n = joints.len();
            if app.run(Command::Rig(RigCommand::BindSkin { mesh, joints, method: BindMethod::Heat, influences: 4, dual_quaternion: false })) {
                app.selection = vec![mesh];
                app.status = crate::tlf!("Skin bound to {count} joints with automatic weights", count = n);
            }
        }
        RigAction::UnbindSkin => {
            if let Some(mesh) = target_mesh(app) {
                app.run(Command::Rig(RigCommand::UnbindSkin { mesh }));
            }
        }
        RigAction::ToggleDualQuaternion => {
            let Some(mesh) = target_mesh(app) else { return };
            let now = app.doc.scene.skins_of(mesh).first().map(|(_, s)| s.dual_quaternion);
            let Some(now) = now else {
                app.status = tl!("The mesh has no skin");
                return;
            };
            if app.run(Command::Rig(RigCommand::SetSkin { mesh, dual_quaternion: !now })) {
                app.status = if now { tl!("Skin blends linearly") } else { tl!("Skin keeps its volume when joints twist") };
            }
        }
        RigAction::NormalizeWeights | RigAction::PruneWeights | RigAction::MirrorWeights => {
            let Some(mesh) = target_mesh(app) else { return };
            let edit = match a {
                RigAction::NormalizeWeights => WeightOp::Normalize,
                RigAction::PruneWeights => WeightOp::Prune { threshold: 0.02 },
                _ => WeightOp::Mirror { axis: "x".into(), find: "_L".into(), replace: "_R".into(), tolerance: 1e-3 },
            };
            app.run(Command::Rig(RigCommand::EditWeights { mesh, edit }));
        }
        RigAction::AddBlendShape
        | RigAction::AddInBetween
        | RigAction::AddLattice
        | RigAction::AddCluster
        | RigAction::StackEarlier
        | RigAction::StackLater
        | RigAction::PosedCopy
        | RigAction::AddCorrective
        | RigAction::AddMuscle => crate::deform_ui::act(app, a),
        RigAction::PlaceJoints | RigAction::PaintWeights => crate::rig_tools::act(app, a),
        RigAction::AddControl | RigAction::MakeCharacterSet | RigAction::KeyCharacterSet | RigAction::CharacterSets => crate::character_ui::act(app, a),
        RigAction::AddBiped | RigAction::AddQuadruped => {
            let kind = if a == RigAction::AddBiped { "biped" } else { "quadruped" };
            let before = app.doc.scene.len();
            if app.run(Command::Rig(RigCommand::AddRigTemplate { kind: kind.into(), height: 1.8, name: None })) {
                // The skeleton's top joint is the first object made.
                if let Some(root) = app.doc.scene.objects().get(before).map(|o| o.id) {
                    app.selection = vec![root];
                }
                app.status =
                    crate::tlf!("Rig added: {summary}. Move the goals and turn the controls; Key Character Set keys them all", summary = app.status.clone());
            }
        }
        RigAction::BakeSimulation => {
            // The selected meshes, or the meshes of selected simulation objects.
            let mut meshes: Vec<ObjectId> = Vec::new();
            for id in app.selection.clone() {
                let mesh = match app.doc.scene.get(id).map(|o| (&o.kind, o.parent)) {
                    Some((ObjectKind::Sim { .. }, Some(parent))) => parent,
                    _ => id,
                };
                if !meshes.contains(&mesh) {
                    meshes.push(mesh);
                }
            }
            if meshes.is_empty() {
                app.status = tl!("Select the rigid bodies to bake to keys");
                return;
            }
            let n = meshes.len();
            if app.run(Command::Rig(RigCommand::BakeSimulation { meshes, step: 1.0, keep: false })) {
                app.status = crate::tlf!("{count} rigid bodies keyed; their simulations are switched off", count = n);
            }
        }
        RigAction::CopyWeights => {
            // From the bound mesh selected first to the active mesh.
            let to = app.active().filter(|id| is_mesh(app, *id));
            let from = app.selection.iter().copied().find(|id| Some(*id) != to && is_mesh(app, *id) && !app.doc.scene.skins_of(*id).is_empty());
            let (Some(from), Some(to)) = (from, to) else {
                app.status = tl!("Select the bound mesh, then the mesh to copy its weights to");
                return;
            };
            if app.run(Command::Rig(RigCommand::CopyWeights { from, to, influences: 4 })) {
                app.status = tl!("Weights copied by closest point; pose a joint to check them");
            }
        }
        RigAction::ImportMotion => {
            if let Some(path) = rfd::FileDialog::new().add_filter(tl!("Motion capture (BVH)"), &["bvh"]).pick_file() {
                import_motion(app, &path);
            }
        }
        RigAction::Retarget => {
            // From the skeleton selected first to the active one; their top joints are the roots.
            let root = |app: &ModelApp, id: ObjectId| {
                let mut r = id;
                for _ in 0..modelcraft_engine::scene::MAX_DEPTH {
                    match app.doc.scene.get(r).and_then(|o| o.parent).filter(|p| is_joint(app, *p)) {
                        Some(p) => r = p,
                        None => break,
                    }
                }
                r
            };
            let to = app.active().filter(|id| is_joint(app, *id)).map(|id| root(app, id));
            let from = app.selection.iter().copied().filter(|id| is_joint(app, *id)).map(|id| root(app, id)).find(|r| Some(*r) != to);
            let (Some(from), Some(to)) = (from, to) else {
                app.status = tl!("Select a joint of the moving skeleton, then a joint of the skeleton to move");
                return;
            };
            let cmd = RigCommand::Retarget { from, to, map: Vec::new(), start: None, end: None, step: 1.0, rest_frame: None, translate: true };
            if app.run(Command::Rig(cmd)) {
                app.status =
                    crate::tlf!("Retargeted over the playback range, with the current frame as the rest pose: {summary}", summary = app.status.clone());
            }
        }
        RigAction::AddFaceRig => {
            let Some(head) = app.active().filter(|id| is_joint(app, *id)) else {
                app.status = tl!("Select the head joint to add a face rig under it");
                return;
            };
            if app.run(Command::Rig(RigCommand::AddFaceRig { head, size: None })) {
                app.status = tl!("Face rig added: move the eyes target to aim the eyes, turn the jaw control to open the mouth");
            }
        }
        RigAction::AddShapeSliders => {
            let Some(mesh) = app.active().filter(|id| is_mesh(app, *id)) else {
                app.status = tl!("Select a mesh with blend shapes to add sliders for them");
                return;
            };
            if app.run(Command::Rig(RigCommand::AddShapeSliders { mesh, size: None })) {
                app.status = crate::tlf!("Sliders added beside the mesh ({summary}): raise a knob to turn its shape on", summary = app.status.clone());
            }
        }
        _ => crate::constraint_ui::act(app, a),
    }
}

pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.menu_button(tl!("Rig"), |ui| {
        for &a in RigAction::ALL {
            if a == RigAction::AddIk || a == RigAction::AddBlendShape {
                ui.separator();
            }
            let action = crate::actions::Action::Rig(a);
            let b = egui::Button::new(action.label()).shortcut_text(action.shortcut_text(app));
            if ui.add(b).clicked() {
                act(app, a);
                ui.close();
            }
        }
    });
}

/// World-space line segments for the skeleton: a bone from every joint to each child joint and
/// a small cross at every joint; selected joints are brighter.
pub fn bone_lines(app: &ModelApp) -> Vec<([f32; 3], [f32; 3], [f32; 4])> {
    let scene = &app.doc.scene;
    let mut out = Vec::new();
    for o in scene.objects().iter().filter(|o| scene.visible(o.id)).take(20_000) {
        let ObjectKind::Joint { radius } = o.kind else { continue };
        let selected = app.selection.contains(&o.id);
        let color = if selected { [1.0, 0.65, 0.3, 1.0] } else { [0.45, 0.8, 0.95, 0.95] };
        let world = scene.world_matrix(o.id);
        let here = world.transform_point3(glam::Vec3::ZERO);
        for axis in [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z] {
            let d = world.transform_vector3(axis).normalize_or_zero() * radius;
            out.push(((here - d).to_array(), (here + d).to_array(), color));
        }
        if let Some(p) = o.parent.filter(|p| is_joint(app, *p)) {
            let head = scene.world_matrix(p).transform_point3(glam::Vec3::ZERO);
            for (a, b) in modelcraft_engine::animation::skeleton::bone_shape(head, here, 0.08) {
                out.push((a.to_array(), b.to_array(), color));
            }
        }
    }
    out.extend(crate::constraint_ui::guide_lines(app));
    out.extend(crate::deform_ui::lattice_lines(app));
    out.extend(crate::rig_tools::weight_lines(app));
    out
}

/// Read a BVH file into keyed joints at the start of the playback range. BVH files are usually
/// in centimetres; the `rig import_motion` command takes another scale.
pub fn import_motion(app: &mut ModelApp, path: &std::path::Path) {
    let cmd = RigCommand::ImportMotion { path: path.to_string_lossy().into_owned(), scale: 0.01, start: None, parent: None };
    if app.run(Command::Rig(cmd)) {
        app.status = crate::tlf!("Motion capture read (centimetres to metres): {summary}", summary = app.status.clone());
    }
}

/// The rig entries of the object menu (viewport and Scene tree) for the selection: joint tools
/// for joints, weight tools for skinned meshes, binding when a mesh and joints are selected,
/// following a spline, and baking or removing constraints. Empty when none apply.
pub fn context_entries(app: &ModelApp) -> Vec<crate::view_menu::Group> {
    let scene = &app.doc.scene;
    let sel: Vec<ObjectId> = app.selection.iter().copied().filter(|id| scene.get(*id).is_some()).collect();
    let joint = sel.iter().any(|id| is_joint(app, *id));
    let mesh = sel.iter().any(|id| is_mesh(app, *id));
    let skinned = sel.iter().any(|id| !scene.skins_of(*id).is_empty());
    let spline = sel.iter().any(|id| matches!(scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Spline { .. })));
    let constrained = sel.iter().any(|id| scene.constraints.of(*id).next().is_some());
    let mut v: Vec<RigAction> = Vec::new();
    if joint {
        v.extend([RigAction::AddJoint, RigAction::AddIk, RigAction::AddSplineIk, RigAction::OrientJoints, RigAction::MirrorJoints, RigAction::AddControl]);
        if app.active().is_some_and(|id| is_joint(app, id)) {
            v.push(RigAction::AddFaceRig);
        }
        if mesh && !skinned {
            v.push(RigAction::BindSkin);
        }
    }
    if skinned {
        v.extend([RigAction::PaintWeights, RigAction::NormalizeWeights, RigAction::MirrorWeights, RigAction::ToggleDualQuaternion, RigAction::UnbindSkin]);
        // A corrective starts from a posed copy; with the sculpted copy also selected, it is made.
        v.push(if sel.iter().filter(|id| is_mesh(app, **id)).count() > 1 { RigAction::AddCorrective } else { RigAction::PosedCopy });
    }
    // Sliders for the active mesh's blend shapes.
    let shaped = app.active().is_some_and(|id| {
        is_mesh(app, id)
            && scene.children(id).into_iter().any(|c| {
                matches!(
                    scene.get(c).map(|o| &o.kind),
                    Some(ObjectKind::PointDeformer { deformer: modelcraft_engine::scene::point_deform::PointDeformer::BlendShapes { .. } })
                )
            })
    });
    if shaped {
        v.push(RigAction::AddShapeSliders);
    }
    // Several objects key together as a character set; members of one key it.
    if sel.len() > 1 {
        v.push(RigAction::MakeCharacterSet);
    }
    if !crate::character_ui::sets_of_selection(app).is_empty() {
        v.push(RigAction::KeyCharacterSet);
    }
    // A muscle runs between two selected ends (joints) over the active mesh.
    if app.active().is_some_and(|id| is_mesh(app, id)) && sel.iter().filter(|id| !is_mesh(app, **id)).count() >= 2 {
        v.push(RigAction::AddMuscle);
    }
    if spline && sel.len() > 1 {
        v.push(RigAction::FollowSpline);
    }
    if constrained {
        v.extend([RigAction::BakeConstraints, RigAction::RemoveConstraints]);
    }
    if v.is_empty() { Vec::new() } else { vec![(None, v.into_iter().map(crate::actions::Action::Rig).collect())] }
}
