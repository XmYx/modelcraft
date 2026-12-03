//! Rigging commands: joints and skins. One command, `rig`, with the operation in `op`:
//! `{"cmd":"rig","op":"add_joint","parent":3,"position":[0,1,0]}`.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use modelcraft_anim::skeleton;
use modelcraft_anim::skin::{self, MAX_INFLUENCES, MAX_JOINTS, SkinWeights};
use modelcraft_scene::rig::{JOINT_RADIUS, Skin};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Transform};
use serde::{Deserialize, Serialize};

use modelcraft_scene::constraint::IkSolver;

use crate::command::Outcome;
use crate::document::{Document, EngineError};

/// How automatic weights are found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindMethod {
    /// Heat spreading from each bone over the surface: weights follow the mesh.
    #[default]
    Heat,
    /// Straight-line distance to the bones: fast, ignores the mesh's shape.
    Distance,
}

/// A change to the weights of a bound mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "weights", rename_all = "snake_case")]
pub enum WeightOp {
    /// Make every point's weights sum to one.
    Normalize,
    /// Drop weights below `threshold`.
    Prune { threshold: f32 },
    /// Keep at most `max` joints per point.
    Limit { max: usize },
    /// Copy weights from the positive side of a plane (normal `axis`: x, y or z) to the negative
    /// side; joints are paired by replacing `find` with `replace` in their names.
    Mirror {
        #[serde(default = "axis_x")]
        axis: String,
        #[serde(default)]
        find: String,
        #[serde(default)]
        replace: String,
        #[serde(default = "small")]
        tolerance: f32,
    },
    /// Set the weight of `joint` on listed points.
    Set { points: Vec<u32>, joint: ObjectId, weight: f32 },
    /// One dab of a weight brush: points within `radius` of `center` (in the mesh's own space,
    /// before skinning) move their weight for `joint` towards 1 (`strength` > 0) or 0
    /// (`strength` < 0), most at the centre.
    Paint { joint: ObjectId, center: [f32; 3], radius: f32, strength: f32 },
}

fn axis_x() -> String {
    "x".into()
}
fn axis_y() -> String {
    "y".into()
}
fn axis_z() -> String {
    "z".into()
}
fn small() -> f32 {
    1e-3
}
fn four() -> usize {
    4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RigCommand {
    /// Add a joint under `parent` (a joint or any object; top level without it) at a world
    /// `position` (one unit up its parent's Y axis by default).
    AddJoint {
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default)]
        position: Option<[f32; 3]>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Turn joints so that their `aim` axis points at their first child joint and their `up`
    /// axis points as near to world up as it can. Children stay where they are. With
    /// `children`, the joints below are oriented too.
    OrientJoints {
        ids: Vec<ObjectId>,
        #[serde(default = "axis_y")]
        aim: String,
        #[serde(default = "axis_z")]
        up: String,
        #[serde(default)]
        children: bool,
    },
    /// Copy a joint and the joints below it mirrored across the world plane with normal `axis`,
    /// renaming by replacing `find` with `replace` (for example `_L` → `_R`).
    MirrorJoints {
        id: ObjectId,
        #[serde(default = "axis_x")]
        axis: String,
        #[serde(default)]
        find: String,
        #[serde(default)]
        replace: String,
    },
    /// Bind a mesh to joints with automatic weights.
    BindSkin {
        mesh: ObjectId,
        joints: Vec<ObjectId>,
        #[serde(default)]
        method: BindMethod,
        #[serde(default = "four")]
        influences: usize,
        #[serde(default)]
        dual_quaternion: bool,
    },
    /// Remove the skin of a mesh.
    UnbindSkin {
        mesh: ObjectId,
    },
    /// Switch a skin between linear blending and dual quaternions.
    SetSkin {
        mesh: ObjectId,
        dual_quaternion: bool,
    },
    /// Change a bound mesh's weights.
    EditWeights {
        mesh: ObjectId,
        #[serde(flatten)]
        edit: WeightOp,
    },
    /// Constrain `target` to `sources`: `kind` is point, orient, scale, parent or aim. With
    /// `maintain_offset` (the default) the target stays where it is.
    AddConstraint {
        kind: String,
        target: ObjectId,
        sources: Vec<ObjectId>,
        /// One weight per source (all 1 without it).
        #[serde(default)]
        weights: Vec<f32>,
        #[serde(default = "yes")]
        maintain_offset: bool,
        /// Aim only: the axis that looks at the sources and the axis kept up.
        #[serde(default = "axis_y")]
        aim: String,
        #[serde(default = "axis_z")]
        up: String,
        /// Aim only: an object the up axis points towards (world up without it).
        #[serde(default)]
        up_object: Option<ObjectId>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Inverse kinematics: the joints above `end` (`bones` of them turn) reach for `goal`. A
    /// goal is created at the end joint without one. `solver`: auto, two_bone, fabrik, ccd.
    AddIk {
        end: ObjectId,
        #[serde(default)]
        goal: Option<ObjectId>,
        #[serde(default)]
        pole: Option<ObjectId>,
        #[serde(default = "two_bones")]
        bones: u32,
        #[serde(default)]
        solver: IkSolver,
        #[serde(default)]
        name: Option<String>,
    },
    /// Set a driven key: `path` of `target` follows `driver_path` of `driver`. The key pairs
    /// `driver_value` with `value`; without them, the two attributes' current values.
    SetDrivenKey {
        driver: ObjectId,
        driver_path: String,
        target: ObjectId,
        path: String,
        #[serde(default)]
        driver_value: Option<f64>,
        #[serde(default)]
        value: Option<f64>,
    },
    /// Drive `path` of `target` with a formula (an empty one removes it).
    SetExpression {
        target: ObjectId,
        path: String,
        expr: String,
    },
    /// Shake `target` about where it would be: up to `position` units along each axis,
    /// `rotation` degrees about each and `scale` (a fraction) in size, `frequency` times a
    /// second, the same motion for the same `seed`. One shake per object: this sets it, and all
    /// amounts zero remove it.
    SetShake {
        target: ObjectId,
        #[serde(default)]
        position: [f32; 3],
        #[serde(default)]
        rotation: [f32; 3],
        #[serde(default)]
        scale: f32,
        #[serde(default = "shake_frequency")]
        frequency: f32,
        #[serde(default)]
        seed: u32,
    },
    /// Change a constraint: weight (the IK/FK blend of an IK constraint), on or off, name,
    /// source weights, solver settings, pole.
    SetConstraint {
        id: u32,
        #[serde(default)]
        weight: Option<f32>,
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        source_weights: Option<Vec<f32>>,
        #[serde(default)]
        solver: Option<IkSolver>,
        #[serde(default)]
        iterations: Option<u32>,
        /// An object id, or 0 for no pole.
        #[serde(default)]
        pole: Option<u64>,
    },
    RemoveConstraint {
        id: u32,
    },
    /// Switch an IK constraint without a jump: `to` "fk" copies the solved rotations into the
    /// joints and sets the blend to 0; "ik" moves the goal (and pole) onto the chain and sets it
    /// to 1.
    MatchIk {
        id: u32,
        to: String,
    },
    /// Turn what constraints do into keys: the transforms of `objects` over `start`..`end`
    /// (the playback range without them), one key per `step` frames; the constraints driving
    /// them are then switched off (`keep` leaves them on).
    BakeConstraints {
        objects: Vec<ObjectId>,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default = "one_frame")]
        step: f64,
        #[serde(default)]
        keep: bool,
    },
    /// Add a blend shape to `mesh` from the shape of `from` (a mesh with the same points). With
    /// `target`, the shape becomes an in-between of that target, shown when its weight is `at`.
    AddShape {
        mesh: ObjectId,
        from: ObjectId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        target: Option<usize>,
        #[serde(default = "one_weight")]
        at: f32,
    },
    /// Change a blend shape: its weight (keyable as `target.<index>.weight`), its name.
    SetShape {
        mesh: ObjectId,
        target: usize,
        #[serde(default)]
        weight: Option<f32>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Remove a blend shape, or one of its in-betweens with `frame`.
    RemoveShape {
        mesh: ObjectId,
        target: usize,
        #[serde(default)]
        frame: Option<usize>,
    },
    /// Put a lattice of `divisions` cells around `mesh`; `linear` interpolates cell by cell.
    AddLattice {
        mesh: ObjectId,
        #[serde(default = "two_cells")]
        divisions: [u32; 3],
        #[serde(default)]
        linear: bool,
    },
    /// Move control points of a lattice by `translate` (in the lattice's space, whose box is one
    /// unit wide), or put them at `to`; `reset` puts every point back first.
    EditLattice {
        id: ObjectId,
        #[serde(default)]
        points: Vec<u32>,
        #[serde(default)]
        translate: Option<[f32; 3]>,
        #[serde(default)]
        to: Option<[f32; 3]>,
        #[serde(default)]
        reset: bool,
        #[serde(default)]
        linear: Option<bool>,
    },
    /// Make a cluster on `mesh`: `points` (with `weights`, all 1 without them) and, with
    /// `radius`, every point within it of the points' centre with a smooth falloff. The cluster
    /// is an object at that centre; moving, turning or scaling it moves the points.
    AddCluster {
        mesh: ObjectId,
        #[serde(default)]
        points: Vec<u32>,
        #[serde(default)]
        weights: Vec<f32>,
        #[serde(default)]
        radius: Option<f32>,
        #[serde(default)]
        center: Option<[f32; 3]>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Set the weight of points in a cluster (0 removes them).
    SetClusterWeights {
        id: ObjectId,
        points: Vec<u32>,
        weight: f32,
    },
    /// Move a deformer `delta` places in its mesh's deformer stack (negative: earlier).
    MoveInStack {
        id: ObjectId,
        delta: i32,
    },
    /// Put `target` on `spline` at `position` (0 its start, 1 its end, by length; keyable as
    /// `constraint.<id>.position`). With `follow` (the default) its `aim` axis points along the
    /// curve and its `up` axis keeps up; with `loops`, positions past the ends wrap around. With
    /// `animate`, the position is keyed from 0 at `start` to 1 at `end` (the playback range
    /// without them), in straight lines.
    FollowSpline {
        target: ObjectId,
        spline: ObjectId,
        #[serde(default)]
        position: f32,
        #[serde(default = "yes")]
        follow: bool,
        #[serde(default = "axis_z")]
        aim: String,
        #[serde(default = "axis_y")]
        up: String,
        #[serde(default)]
        loops: bool,
        #[serde(default)]
        animate: bool,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Lay the joint chain ending at `end` (`bones` bones) along `spline`: the root moves to
    /// `start` (0..1 by length) and each joint follows at its bone length; `stretch` scales the
    /// bones so the end reaches the curve's end; `twist` (degrees) turns the chain about its
    /// bones.
    AddSplineIk {
        end: ObjectId,
        spline: ObjectId,
        #[serde(default = "two_bones")]
        bones: u32,
        #[serde(default)]
        start: f32,
        #[serde(default)]
        stretch: bool,
        #[serde(default)]
        twist: f32,
        #[serde(default)]
        name: Option<String>,
    },
    /// Change an IK constraint's options: `stretch` (both kinds), `start` and `twist` (spline
    /// IK), `limit` (bounds on a joint the IK turns, in degrees about its X, Y and Z axes) and
    /// `clear_limit` (a joint whose bounds go).
    SetIk {
        id: u32,
        #[serde(default)]
        stretch: Option<bool>,
        #[serde(default)]
        start: Option<f32>,
        #[serde(default)]
        twist: Option<f32>,
        #[serde(default)]
        limit: Option<crate::ik_options::LimitSpec>,
        #[serde(default)]
        clear_limit: Option<ObjectId>,
    },
    /// Change a path constraint: follow the curve's direction or not, wrap around, the aim and
    /// up axes, another spline.
    SetPath {
        id: u32,
        #[serde(default)]
        follow: Option<bool>,
        #[serde(default)]
        loops: Option<bool>,
        #[serde(default)]
        aim: Option<String>,
        #[serde(default)]
        up: Option<String>,
        #[serde(default)]
        spline: Option<ObjectId>,
    },
    /// Copy a mesh as it looks now (after its skin and other deformers) into a new plain mesh at
    /// the same place, to sculpt a corrective shape on.
    PosedCopy {
        mesh: ObjectId,
        #[serde(default)]
        name: Option<String>,
    },
    /// Make a corrective shape: the difference between `from` (a sculpted posed copy with the
    /// same points) and `mesh` as it looks now becomes a blend-shape target of `mesh`, carried
    /// back through its skin, whose weight is 1 in `joint`'s current pose and falls to 0 `cone`
    /// degrees away from it.
    AddCorrective {
        mesh: ObjectId,
        from: ObjectId,
        joint: ObjectId,
        #[serde(default = "default_cone")]
        cone: f32,
        #[serde(default)]
        name: Option<String>,
    },
    /// Add a muscle to `mesh`'s deformer stack, running from `origin` to `insertion` (usually
    /// joints): the skin bulges over it as the ends come closer and thins as they part
    /// (`radius` thick at rest, 15% of its length without one; `bulge` scales it; `slide` lets
    /// the skin slide over it).
    AddMuscle {
        mesh: ObjectId,
        origin: ObjectId,
        insertion: ObjectId,
        #[serde(default)]
        radius: Option<f32>,
        #[serde(default = "full")]
        bulge: f32,
        #[serde(default = "half")]
        slide: f32,
        #[serde(default)]
        name: Option<String>,
    },
    /// Change a muscle: radius, bulge, slide, or its rest length to how far apart its ends are now.
    SetMuscle {
        id: ObjectId,
        #[serde(default)]
        radius: Option<f32>,
        #[serde(default)]
        bulge: Option<f32>,
        #[serde(default)]
        slide: Option<f32>,
        #[serde(default)]
        rest_now: bool,
    },
    /// Change a corrective shape (blend-shape `target` of `mesh`): its `cone`, its pose set to the
    /// joint's current rotation (`pose_now`), or `clear` to stop driving it (weight 0).
    SetCorrective {
        mesh: ObjectId,
        target: usize,
        #[serde(default)]
        cone: Option<f32>,
        #[serde(default)]
        pose_now: bool,
        #[serde(default)]
        clear: bool,
    },
    /// Add a control for a joint: a curve `shape` (circle, square, star) `size` across (half the
    /// joint's longest bone without one) at the joint, facing along its bone; the joint follows
    /// it by a rotation constraint (`mode` rotate) or an as-child one (`mode` parent).
    AddControl {
        joint: ObjectId,
        #[serde(default = "circle")]
        shape: String,
        #[serde(default)]
        size: Option<f32>,
        #[serde(default = "rotate")]
        mode: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Build a starting rig: a named, oriented `kind` skeleton (biped or quadruped) `height`
    /// tall, IK on its limbs with goals and poles, controls for its body and a character set of
    /// them all.
    AddRigTemplate {
        kind: String,
        #[serde(default = "person_height")]
        height: f32,
        #[serde(default)]
        name: Option<String>,
    },
    /// Add a face rig under the head joint `head`: a jaw joint with a control, two eye joints
    /// aiming at an eyes target, and a character set of the controls (`size`: the head's size,
    /// its longest bone without it).
    AddFaceRig {
        head: ObjectId,
        #[serde(default)]
        size: Option<f32>,
    },
    /// Add a slider beside `mesh` for each of its blend shapes: a knob whose height in its frame
    /// drives the shape's weight from 0 to 1, and a character set of the knobs.
    AddShapeSliders {
        mesh: ObjectId,
        #[serde(default)]
        size: Option<f32>,
    },
    /// Make a character set: attributes of `objects` keyed together (`paths`; their transform
    /// channels without them).
    AddCharacterSet {
        name: String,
        objects: Vec<ObjectId>,
        #[serde(default)]
        paths: Vec<String>,
    },
    RemoveCharacterSet {
        index: usize,
    },
    /// Key every attribute of a character set at `frame` (the current one without it).
    KeyCharacterSet {
        index: usize,
        #[serde(default)]
        frame: Option<f64>,
    },
    /// Turn the baked motion of rigid bodies into keys: the transforms of `meshes` (meshes with
    /// a baked rigid-body simulation) every `step` frames of their caches; the simulations are
    /// then switched off (`keep` leaves them on).
    BakeSimulation {
        meshes: Vec<ObjectId>,
        #[serde(default = "one_frame")]
        step: f64,
        #[serde(default)]
        keep: bool,
    },
    /// Give `to` the weights of the bound mesh `from` at the closest points of its surface (both
    /// in their rest shapes, in world space). `to` is bound to the same joints when it has no skin;
    /// joints its skin lacks are added to it.
    CopyWeights {
        from: ObjectId,
        to: ObjectId,
        #[serde(default = "four")]
        influences: usize,
    },
    /// Read a BVH motion-capture file into joints with keyed curves: positions times `scale`
    /// (BVH files are often in centimetres: 0.01), the first frame at scene frame `start` (the
    /// playback start without it), the root under `parent`.
    ImportMotion {
        path: String,
        #[serde(default = "unit_scale")]
        scale: f32,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        parent: Option<ObjectId>,
    },
    /// Move the skeleton under `to` the way the skeleton under `from` moves, joints paired by
    /// name (or by `map`, `[source name, target name]` pairs), both standing in the same rest pose
    /// at `rest_frame` (the current frame without it); keys over `start`..`end` (the playback
    /// range) every `step` frames; `translate` (the default) moves the top joint too.
    Retarget {
        from: ObjectId,
        to: ObjectId,
        #[serde(default)]
        map: Vec<[String; 2]>,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default = "one_frame")]
        step: f64,
        #[serde(default)]
        rest_frame: Option<f64>,
        #[serde(default = "yes")]
        translate: bool,
    },
}

fn unit_scale() -> f32 {
    1.0
}

fn shake_frequency() -> f32 {
    4.0
}

fn one_weight() -> f32 {
    1.0
}
fn two_cells() -> [u32; 3] {
    [2, 2, 2]
}

fn yes() -> bool {
    true
}
fn full() -> f32 {
    1.0
}

fn half() -> f32 {
    0.5
}

fn default_cone() -> f32 {
    60.0
}

fn person_height() -> f32 {
    1.8
}

fn circle() -> String {
    "circle".into()
}

fn rotate() -> String {
    "rotate".into()
}

fn two_bones() -> u32 {
    2
}
fn one_frame() -> f64 {
    1.0
}

/// The `op` names of the `rig` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("add_joint", "Add a joint: parent?, position? [x,y,z] in world space, name?"),
    ("orient_joints", "Aim joints at their first child joint: ids, aim (x, y, z; default y), up (default z), children?"),
    ("mirror_joints", "Copy a joint chain mirrored across a world plane: id, axis (default x), find?, replace?"),
    ("bind_skin", "Bind a mesh to joints with automatic weights: mesh, joints, method (heat, distance), influences (default 4), dual_quaternion?"),
    ("unbind_skin", "Remove a mesh's skin: mesh"),
    ("set_skin", "Linear blending or dual quaternions: mesh, dual_quaternion"),
    (
        "edit_weights",
        "Change weights: mesh, weights (normalize | prune + threshold | limit + max | mirror + axis, find, replace, tolerance | set + points, joint, weight | paint + joint, center, radius, strength)",
    ),
    (
        "add_constraint",
        "Constrain an object: kind (point, orient, scale, parent, aim), target, sources, weights?, maintain_offset (default true), aim (default y), up (default z), up_object?, name?",
    ),
    ("add_ik", "Inverse kinematics on a joint chain: end, goal? (created without it), pole?, bones (default 2), solver (auto, two_bone, fabrik, ccd), name?"),
    ("set_driven_key", "Make an attribute follow another through a curve: driver, driver_path, target, path, driver_value?, value?"),
    ("set_expression", "Drive an attribute with a formula (frame, time, self.<path>, @<id>.<path>; empty removes): target, path, expr"),
    ("set_constraint", "Change a constraint: id, weight? (IK/FK blend for IK), enabled?, name?, source_weights?, solver?, iterations?, pole? (0: none)"),
    ("remove_constraint", "Remove a constraint: id"),
    ("match_ik", "Switch an IK chain without a jump: id, to (fk, ik)"),
    ("bake_constraints", "Key the transforms constraints give and switch the constraints off: objects, start?, end?, step (default 1), keep?"),
    ("add_shape", "Add a blend shape from another mesh with the same points: mesh, from, name?, target? + at (an in-between of that target)"),
    ("set_shape", "Change a blend shape: mesh, target, weight?, name?"),
    ("remove_shape", "Remove a blend shape or one in-between: mesh, target, frame?"),
    ("add_lattice", "Put a lattice around a mesh: mesh, divisions [x,y,z] (1-8, default 2), linear?"),
    ("edit_lattice", "Move lattice control points: id, points, translate? or to? [x,y,z] in lattice space, reset?, linear?"),
    ("add_cluster", "Make a cluster of points that follows its own transform: mesh, points?, weights?, radius? (soft falloff), center?, name?"),
    ("set_cluster_weights", "Set the weight of points in a cluster: id, points, weight"),
    ("move_in_stack", "Reorder a deformer in its mesh's deformer stack: id, delta"),
    (
        "follow_spline",
        "Put an object on a spline (a path constraint): target, spline, position (0..1 by length), follow (default true), aim (default z), up (default y), loops?, animate? (key 0..1 over start?..end?), name?",
    ),
    ("set_path", "Change a path constraint: id, follow?, loops?, aim?, up?, spline?"),
    ("add_spline_ik", "Lay a joint chain along a spline: end, spline, bones (default 2), start (0..1 by length), stretch?, twist? (degrees), name?"),
    ("set_ik", "Change IK options: id, stretch?, start? and twist? (spline IK), limit? {joint, min [x,y,z], max [x,y,z]} in degrees, clear_limit? (a joint)"),
    ("posed_copy", "Copy a mesh as it looks now (skinned and deformed) into a plain mesh to sculpt a corrective on: mesh, name?"),
    ("add_corrective", "Make a pose-driven corrective blend shape from a sculpted posed copy: mesh, from, joint, cone (degrees, default 60), name?"),
    (
        "add_muscle",
        "Add a muscle that bulges the skin as its ends come closer: mesh, origin, insertion, radius?, bulge (default 1), slide (default 0.5), name?",
    ),
    ("set_muscle", "Change a muscle: id, radius?, bulge?, slide?, rest_now? (its ends' distance now becomes its rest length)"),
    ("set_corrective", "Change a corrective shape: mesh, target (index), cone?, pose_now? (the joint's current rotation), clear?"),
    ("add_control", "Add a curve control a joint follows: joint, shape (circle, square, star), size?, mode (rotate, parent), name?"),
    ("add_rig_template", "Build a starting rig with IK limbs, controls and a character set: kind (biped, quadruped), height (default 1.8), name?"),
    ("add_face_rig", "Add a face rig under a head joint: jaw with a control, eyes aiming at a target, a character set: head, size?"),
    ("add_shape_sliders", "Add a slider per blend shape of a mesh, its knob's height driving the weight 0..1: mesh, size?"),
    ("add_character_set", "Name attributes of several objects to key together: name, objects, paths? (their transform channels)"),
    ("remove_character_set", "Remove a character set: index"),
    ("key_character_set", "Key every attribute of a character set: index, frame?"),
    ("bake_simulation", "Key the baked motion of rigid bodies and switch their simulations off: meshes, step (default 1), keep?"),
    ("copy_weights", "Copy skin weights from a bound mesh to another by closest surface point (binding it when needed): from, to, influences (default 4)"),
    ("import_motion", "Read a BVH motion-capture file into keyed joints: path, scale (default 1; 0.01 for centimetres), start?, parent?"),
    (
        "retarget",
        "Move one skeleton the way another moves, joints paired by name: from, to (root joints), map? [[source, target]], start?, end?, step (default 1), rest_frame?, translate (default true)",
    ),
];

impl RigCommand {
    pub fn label(&self) -> String {
        match self {
            RigCommand::AddJoint { .. } => "Add joint",
            RigCommand::OrientJoints { .. } => "Orient joints",
            RigCommand::MirrorJoints { .. } => "Mirror joints",
            RigCommand::BindSkin { .. } => "Bind skin",
            RigCommand::UnbindSkin { .. } => "Unbind skin",
            RigCommand::SetSkin { .. } => "Skin settings",
            RigCommand::EditWeights { edit, .. } => match edit {
                WeightOp::Normalize => "Normalize weights",
                WeightOp::Prune { .. } => "Prune weights",
                WeightOp::Limit { .. } => "Limit weights",
                WeightOp::Mirror { .. } => "Mirror weights",
                WeightOp::Set { .. } => "Set weights",
                WeightOp::Paint { .. } => "Paint weights",
            },
            RigCommand::AddConstraint { .. } => "Add constraint",
            RigCommand::AddIk { .. } => "Add IK",
            RigCommand::SetDrivenKey { .. } => "Set driven key",
            RigCommand::SetExpression { .. } => "Set expression",
            RigCommand::SetShake { .. } => "Shake",
            RigCommand::SetConstraint { .. } => "Constraint settings",
            RigCommand::RemoveConstraint { .. } => "Remove constraint",
            RigCommand::MatchIk { .. } => "Match IK and FK",
            RigCommand::BakeConstraints { .. } => "Bake constraints",
            RigCommand::AddShape { target: None, .. } => "Add blend shape",
            RigCommand::AddShape { .. } => "Add in-between shape",
            RigCommand::SetShape { .. } => "Blend shape",
            RigCommand::RemoveShape { .. } => "Remove blend shape",
            RigCommand::AddLattice { .. } => "Add lattice",
            RigCommand::EditLattice { .. } => "Edit lattice",
            RigCommand::AddCluster { .. } => "Add cluster",
            RigCommand::SetClusterWeights { .. } => "Cluster weights",
            RigCommand::MoveInStack { .. } => "Reorder deformers",
            RigCommand::FollowSpline { .. } => "Follow spline",
            RigCommand::SetPath { .. } => "Path settings",
            RigCommand::AddSplineIk { .. } => "Add spline IK",
            RigCommand::SetIk { .. } => "IK settings",
            RigCommand::BakeSimulation { .. } => "Bake simulation to keys",
            RigCommand::CopyWeights { .. } => "Copy weights",
            RigCommand::ImportMotion { .. } => "Import motion capture",
            RigCommand::Retarget { .. } => "Retarget motion",
            RigCommand::AddControl { .. } => "Add control",
            RigCommand::AddRigTemplate { .. } => "Add rig template",
            RigCommand::AddCharacterSet { .. } => "Add character set",
            RigCommand::RemoveCharacterSet { .. } => "Remove character set",
            RigCommand::KeyCharacterSet { .. } => "Key character set",
            RigCommand::PosedCopy { .. } => "Copy posed mesh",
            RigCommand::AddMuscle { .. } => "Add muscle",
            RigCommand::SetMuscle { .. } => "Muscle settings",
            RigCommand::AddCorrective { .. } => "Add corrective shape",
            RigCommand::SetCorrective { .. } => "Corrective shape",
            RigCommand::AddControl { .. } => "Add control",
            RigCommand::AddFaceRig { .. } => "Add face rig",
            RigCommand::AddShapeSliders { .. } => "Add shape sliders",
            RigCommand::AddCharacterSet { .. } => "Add character set",
            RigCommand::RemoveCharacterSet { .. } => "Remove character set",
            RigCommand::KeyCharacterSet { .. } => "Key character set",
        }
        .into()
    }
}

pub(crate) fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

pub(crate) fn axis_index(name: &str) -> Result<usize, EngineError> {
    ["x", "y", "z"].iter().position(|a| *a == name).ok_or_else(|| EngineError::Invalid("an axis is x, y or z".into()))
}

fn is_joint(doc: &Document, id: ObjectId) -> bool {
    matches!(doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Joint { .. }))
}

pub(crate) fn transform_of(m: Mat4) -> Transform {
    let (scale, rotation, translation) = m.to_scale_rotation_translation();
    Transform { translation, rotation, scale }.sanitized()
}

/// The id of the mesh's skin object and its skin.
fn skin_of(doc: &Document, mesh: ObjectId) -> Result<(ObjectId, Arc<Skin>), EngineError> {
    if doc.scene.get(mesh).is_none() {
        return Err(SceneError::NoObject(mesh).into());
    }
    doc.scene
        .objects()
        .iter()
        .filter(|o| o.parent == Some(mesh))
        .find_map(|o| match &o.kind {
            ObjectKind::Skin { skin } => Some((o.id, skin.clone())),
            _ => None,
        })
        .ok_or_else(|| EngineError::Invalid(format!("object {} has no skin", mesh.0)))
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::AddConstraint { .. }
        | RigCommand::AddIk { .. }
        | RigCommand::SetDrivenKey { .. }
        | RigCommand::SetExpression { .. }
        | RigCommand::SetShake { .. }
        | RigCommand::SetConstraint { .. }
        | RigCommand::RemoveConstraint { .. }
        | RigCommand::MatchIk { .. }
        | RigCommand::BakeConstraints { .. } => return crate::constraints::apply(doc, cmd, out),
        RigCommand::AddShape { .. }
        | RigCommand::SetShape { .. }
        | RigCommand::RemoveShape { .. }
        | RigCommand::AddLattice { .. }
        | RigCommand::EditLattice { .. }
        | RigCommand::AddCluster { .. }
        | RigCommand::SetClusterWeights { .. }
        | RigCommand::MoveInStack { .. } => return crate::deformers::apply(doc, cmd, out),
        RigCommand::FollowSpline { .. } | RigCommand::SetPath { .. } => return crate::path_follow::apply(doc, cmd, out),
        RigCommand::AddRigTemplate { .. } => return crate::template::apply(doc, cmd, out),
        RigCommand::AddControl { .. } | RigCommand::AddCharacterSet { .. } | RigCommand::RemoveCharacterSet { .. } | RigCommand::KeyCharacterSet { .. } => {
            return crate::character::apply(doc, cmd, out);
        }
        RigCommand::AddSplineIk { .. } | RigCommand::SetIk { .. } => return crate::ik_options::apply(doc, cmd, out),
        RigCommand::PosedCopy { .. } | RigCommand::AddCorrective { .. } | RigCommand::SetCorrective { .. } => return crate::corrective::apply(doc, cmd, out),
        RigCommand::AddFaceRig { .. } | RigCommand::AddShapeSliders { .. } => return crate::face::apply(doc, cmd, out),
        RigCommand::AddControl { .. } | RigCommand::AddCharacterSet { .. } | RigCommand::RemoveCharacterSet { .. } | RigCommand::KeyCharacterSet { .. } => {
            return crate::character::apply(doc, cmd, out);
        }
        RigCommand::AddMuscle { .. } | RigCommand::SetMuscle { .. } => return crate::muscle::apply(doc, cmd, out),
        RigCommand::BakeSimulation { meshes, step, keep } => return crate::sim_keys::bake(doc, meshes, *step, *keep, out),
        RigCommand::ImportMotion { path, scale, start, parent } => return crate::motion::import(doc, path, *scale, *start, *parent, out),
        RigCommand::Retarget { from, to, map, start, end, step, rest_frame, translate } => {
            return crate::retarget::retarget(doc, *from, *to, map, *start, *end, *step, *rest_frame, *translate, out);
        }
        RigCommand::AddJoint { parent, position, name } => {
            let parent_world = match parent {
                Some(p) => {
                    if doc.scene.get(*p).is_none() {
                        return Err(SceneError::NoObject(*p).into());
                    }
                    doc.scene.world_matrix(*p)
                }
                None => Mat4::IDENTITY,
            };
            let local = match position {
                Some(p) => {
                    let p = Vec3::from_array(*p);
                    if !p.is_finite() || !parent_world.inverse().is_finite() {
                        return invalid("a joint needs a finite position");
                    }
                    parent_world.inverse().transform_point3(p)
                }
                None if parent.is_some() => Vec3::Y,
                None => Vec3::ZERO,
            };
            let name = doc.scene.unique_name(name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Joint"));
            let id = doc.scene.add(name, ObjectKind::Joint { radius: JOINT_RADIUS }, *parent)?;
            doc.scene.edit(id)?.transform.translation = local;
            out.created.push(id);
        }
        RigCommand::OrientJoints { ids, aim, up, children } => {
            let (aim, up) = (axis_index(aim)?, axis_index(up)?);
            if aim == up {
                return invalid("the aim and up axes must differ");
            }
            if ids.is_empty() {
                return invalid("nothing to orient");
            }
            let mut todo: Vec<ObjectId> = Vec::new();
            for id in ids {
                if !is_joint(doc, *id) {
                    return invalid(format!("object {} is not a joint", id.0));
                }
                let list = if *children { doc.scene.subtree(*id) } else { vec![*id] };
                for j in list {
                    if is_joint(doc, j) && !todo.contains(&j) {
                        todo.push(j);
                    }
                }
            }
            let mut oriented = 0;
            // Parents first (subtree order), so a child sees its parent's new frame.
            for id in todo {
                let world = doc.scene.world_matrix(id);
                let here = world.transform_point3(Vec3::ZERO);
                let kids: Vec<(ObjectId, Mat4)> = doc.scene.children(id).into_iter().map(|c| (c, doc.scene.world_matrix(c))).collect();
                let target = kids.iter().find(|(c, _)| is_joint(doc, *c)).map(|(_, m)| m.transform_point3(Vec3::ZERO));
                let parent_world = doc.scene.get(id).and_then(|o| o.parent).map_or(Mat4::IDENTITY, |p| doc.scene.world_matrix(p));
                let (_, parent_rot, _) = parent_world.to_scale_rotation_translation();
                // An end joint has nothing to aim at: it lines up with its parent.
                let world_rot = match target.and_then(|t| skeleton::aim_rotation(t - here, Vec3::Y, aim, up)) {
                    Some(q) => q,
                    None if target.is_none() => parent_rot,
                    None => continue,
                };
                let local_rot = (parent_rot.inverse() * world_rot).normalize();
                if !local_rot.is_finite() {
                    continue;
                }
                doc.scene.edit(id)?.transform.rotation = local_rot;
                let new_world = doc.scene.world_matrix(id);
                let back = new_world.inverse();
                if !back.is_finite() {
                    continue;
                }
                for (c, old) in kids {
                    doc.scene.edit(c)?.transform = transform_of(back * old);
                }
                oriented += 1;
            }
            out.warnings.push(format!("{oriented} joints oriented"));
        }
        RigCommand::MirrorJoints { id, axis, find, replace } => {
            let axis = axis_index(axis)?;
            if !is_joint(doc, *id) {
                return invalid(format!("object {} is not a joint", id.0));
            }
            let joints: Vec<ObjectId> = doc.scene.subtree(*id).into_iter().filter(|j| is_joint(doc, *j)).collect();
            let mut map: std::collections::HashMap<ObjectId, ObjectId> = std::collections::HashMap::new();
            for j in joints {
                let Some(o) = doc.scene.get(j).cloned() else { continue };
                // A joint whose parent was not copied (the chain's root) stays under that parent.
                let parent = o.parent.map(|p| map.get(&p).copied().unwrap_or(p));
                let mirrored = skeleton::mirror_matrix(doc.scene.world_matrix(j), axis);
                let parent_world = parent.map_or(Mat4::IDENTITY, |p| doc.scene.world_matrix(p));
                let local = parent_world.inverse() * mirrored;
                if !local.is_finite() {
                    return invalid("a joint cannot be mirrored under a parent with zero scale");
                }
                let renamed = if !find.is_empty() && o.name.contains(find.as_str()) { o.name.replacen(find.as_str(), replace, 1) } else { o.name.clone() };
                let name = doc.scene.unique_name(&renamed);
                let new = doc.scene.add(name, o.kind.clone(), parent)?;
                doc.scene.edit(new)?.transform = transform_of(local);
                map.insert(j, new);
                out.created.push(new);
            }
        }
        RigCommand::BindSkin { mesh, joints, method, influences, dual_quaternion } => {
            if !matches!(doc.scene.get(*mesh).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                return invalid("only mesh objects can be bound to joints");
            }
            if skin_of(doc, *mesh).is_ok() {
                return invalid("the mesh is already bound: unbind it first");
            }
            if joints.is_empty() || joints.len() > MAX_JOINTS {
                return invalid(format!("a skin needs 1 to {MAX_JOINTS} joints"));
            }
            let mut seen = std::collections::HashSet::new();
            if let Some(bad) = joints.iter().find(|j| !is_joint(doc, **j) || !seen.insert(**j)) {
                return invalid(format!("object {} is not a joint, or is listed twice", bad.0));
            }
            let m = doc.eval.evaluate(&doc.scene, *mesh).mesh;
            let world = doc.scene.world_matrix(*mesh);
            if m.vertex_count() == 0 || !world.inverse().is_finite() {
                return invalid("the mesh has no points to bind");
            }
            let points: Vec<Vec3> = m.positions().iter().map(|p| world.transform_point3(*p)).collect();
            // One bone per (joint, child joint) pair, each owned by the joint at its head.
            let mut bones: Vec<(Vec3, Vec3)> = Vec::new();
            let mut owner: Vec<u16> = Vec::new();
            for (i, j) in joints.iter().enumerate() {
                for b in doc.scene.bones_of(*j) {
                    bones.push(b);
                    owner.push(i as u16);
                }
            }
            let per_bone = match method {
                BindMethod::Heat => {
                    let edges: Vec<(u32, u32)> = (0..m.edge_count() as u32).map(|e| m.edge_vertices(e)).collect();
                    skin::heat_weights(&points, &edges, &bones, MAX_INFLUENCES)
                }
                BindMethod::Distance => skin::distance_weights(&points, &bones, MAX_INFLUENCES),
            };
            let mut weights = SkinWeights::new(points.len(), (*influences).clamp(1, MAX_INFLUENCES));
            for v in 0..points.len() {
                let entries: Vec<(u16, f32)> = per_bone.of(v).filter_map(|(b, w)| owner.get(b as usize).map(|o| (*o, w))).collect();
                weights.set(v, &entries);
            }
            let inverse_bind =
                joints.iter().map(|j| doc.scene.world_matrix(*j).inverse() * world).map(|m| if m.is_finite() { m } else { Mat4::IDENTITY }).collect();
            let skin = Skin { joints: joints.clone(), inverse_bind, weights, dual_quaternion: *dual_quaternion };
            let name = doc.scene.unique_name("Skin");
            out.created.push(doc.scene.add(name, ObjectKind::Skin { skin: Arc::new(skin) }, Some(*mesh))?);
        }
        RigCommand::CopyWeights { from, to, influences } => copy_weights(doc, *from, *to, *influences, out)?,
        RigCommand::UnbindSkin { mesh } => {
            let (id, _) = skin_of(doc, *mesh)?;
            doc.scene.remove(id);
        }
        RigCommand::SetSkin { mesh, dual_quaternion } => {
            let (id, _) = skin_of(doc, *mesh)?;
            if let ObjectKind::Skin { skin } = &mut doc.scene.edit(id)?.kind {
                Arc::make_mut(skin).dual_quaternion = *dual_quaternion;
            }
        }
        RigCommand::EditWeights { mesh, edit } => {
            let (id, skin) = skin_of(doc, *mesh)?;
            let mut s = (*skin).clone();
            let joint_index = |j: ObjectId| {
                s.joints.iter().position(|x| *x == j).map(|i| i as u16).ok_or_else(|| EngineError::Invalid(format!("joint {} is not in the skin", j.0)))
            };
            // The mesh as it was bound: history and deformers, without the skin.
            let rest = |doc: &mut Document| -> Vec<Vec3> {
                let mut scene = doc.scene.clone();
                if let Ok(o) = scene.edit(id) {
                    o.visible = false;
                }
                doc.eval.evaluate(&scene, *mesh).mesh.positions().to_vec()
            };
            match edit {
                WeightOp::Normalize => s.weights.normalize(),
                WeightOp::Prune { threshold } => {
                    let n = s.weights.prune(*threshold);
                    out.warnings.push(format!("{n} weights dropped"));
                }
                WeightOp::Limit { max } => s.weights.limit(*max),
                WeightOp::Mirror { axis, find, replace, tolerance } => {
                    let axis = axis_index(axis)?;
                    // Pair joints by name: `find` ↔ `replace`, both ways; unpaired joints map to themselves.
                    let names: Vec<String> = s.joints.iter().map(|j| doc.scene.get(*j).map(|o| o.name.clone()).unwrap_or_default()).collect();
                    let partner = |name: &str| -> Option<usize> {
                        if find.is_empty() || replace.is_empty() {
                            return None;
                        }
                        let other = if name.contains(find.as_str()) {
                            name.replacen(find.as_str(), replace, 1)
                        } else if name.contains(replace.as_str()) {
                            name.replacen(replace.as_str(), find, 1)
                        } else {
                            return None;
                        };
                        names.iter().position(|n| *n == other)
                    };
                    let map: Vec<u16> = names.iter().enumerate().map(|(i, n)| partner(n).unwrap_or(i) as u16).collect();
                    let points = rest(doc);
                    let n = s.weights.mirror(&points, axis, &map, *tolerance);
                    out.warnings.push(format!("{n} points mirrored"));
                }
                WeightOp::Set { points, joint, weight } => {
                    let j = joint_index(*joint)?;
                    if !weight.is_finite() {
                        return invalid("a weight is a number from 0 to 1");
                    }
                    for v in points {
                        s.weights.set_weight(*v as usize, j, *weight);
                    }
                }
                WeightOp::Paint { joint, center, radius, strength } => {
                    let j = joint_index(*joint)?;
                    let c = Vec3::from_array(*center);
                    if !c.is_finite() || !radius.is_finite() || *radius <= 0.0 || !strength.is_finite() {
                        return invalid("a dab needs a finite centre, a positive radius and a finite strength");
                    }
                    let points = rest(doc);
                    let touched = paint_weights(&mut s.weights, j, &points, c, *radius, *strength);
                    out.warnings.push(format!("{touched} points painted"));
                }
            }
            if let ObjectKind::Skin { skin } = &mut doc.scene.edit(id)?.kind {
                *skin = Arc::new(s);
            }
        }
    }
    Ok(())
}

/// The benchmark character of `docs/performance.md`: a tube of about `verts` vertices with a
/// chain of `joints` joints up its middle, bound with `method` (4 influences), every joint keyed
/// on two rotation channels over `frames` frames so that every point moves on every frame.
/// Returns the mesh, its skin and the joints. `modelcraft-cli bench-skin` and the app's
/// `--bench-skin` measure the same character.
pub fn bench_character(
    doc: &mut Document,
    verts: usize,
    joints: usize,
    frames: usize,
    method: BindMethod,
) -> Result<(ObjectId, ObjectId, Vec<ObjectId>), EngineError> {
    use crate::{AnimCommand, Command};
    let joints = joints.clamp(2, 1000);
    let frames = frames.clamp(2, 100_000);
    // Enough sides that the ring count stays within the primitive's limit.
    let sides = (verts as u32).div_ceil(1000).clamp(64, 1024);
    let rings = ((verts as u32 / sides).saturating_sub(1)).clamp(joints as u32, 1024);
    let height = joints as f32;
    let first = |out: Outcome| out.created.first().copied().ok_or_else(|| EngineError::Invalid("nothing was created".into()));
    let mesh = first(doc.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None })?)?;
    let primitive = modelcraft_ops::primitives::Primitive::Cylinder { radius: 1.0, height, sides, rings, caps: false };
    doc.execute(Command::SetPrimitive { id: mesh, primitive })?;
    let mut chain = Vec::with_capacity(joints);
    for i in 0..joints {
        let y = -height / 2.0 + height * i as f32 / (joints - 1) as f32;
        chain.push(first(doc.execute(Command::Rig(RigCommand::AddJoint { parent: chain.last().copied(), position: Some([0.0, y, 0.0]), name: None }))?)?);
    }
    let skin = first(doc.execute(Command::Rig(RigCommand::BindSkin { mesh, joints: chain.clone(), method, influences: 4, dual_quaternion: false }))?)?;
    // Every joint sways on Z and twists on Y, out of phase.
    let end = frames as f64 - 1.0;
    for (i, j) in chain.iter().enumerate() {
        for (path, amount) in [("rotate.z", 4.0), ("rotate.y", 6.0)] {
            for (frame, sign) in [(0.0, 1.0), (end / 2.0, -1.0), (end, 1.0)] {
                let value = sign * amount * if i % 2 == 0 { 1.0 } else { -1.0 };
                doc.execute(Command::Anim(AnimCommand::SetKey { id: *j, path: path.into(), frame: Some(frame), value: Some(value) }))?;
            }
        }
    }
    doc.execute(Command::Anim(AnimCommand::SetTimeRange { start: Some(0.0), end: Some(end), fps: Some(24.0) }))?;
    Ok((mesh, skin, chain))
}

/// One dab of the weight brush on `weights`: points of `rest` (the mesh as it was bound) within
/// `radius` of `center` move their weight for joint `j` towards 1 (`strength` > 0) or 0, most
/// at the centre. Returns how many points it touched. The `edit_weights` paint operation and
/// the viewport brush's preview both run this.
pub fn paint_weights(weights: &mut SkinWeights, j: u16, rest: &[Vec3], center: Vec3, radius: f32, strength: f32) -> usize {
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 || !strength.is_finite() {
        return 0;
    }
    let mut touched = 0;
    for (v, p) in rest.iter().enumerate().take(weights.points()) {
        let d = p.distance(center) / radius;
        if d >= 1.0 {
            continue;
        }
        // Smooth falloff: full at the centre, none at the rim.
        let f = 1.0 - d * d * (3.0 - 2.0 * d);
        let now = weights.weight(v, j);
        weights.set_weight(v, j, (now + strength.clamp(-1.0, 1.0) * f).clamp(0.0, 1.0));
        touched += 1;
    }
    touched
}

/// World rotation of an object (for tools that aim things).
pub fn world_rotation(doc: &Document, id: ObjectId) -> Quat {
    doc.scene.world_matrix(id).to_scale_rotation_translation().1
}

/// The world positions of a mesh in its rest shape: history and deformers, without `skin`.
fn rest_world(doc: &mut Document, mesh: ObjectId, skin: Option<ObjectId>) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut scene = doc.scene.clone();
    if let Some(s) = skin
        && let Ok(o) = scene.edit(s)
    {
        o.visible = false;
    }
    let m = doc.eval.evaluate(&scene, mesh).mesh;
    let world = scene.world_matrix(mesh);
    (m.positions().iter().map(|p| world.transform_point3(*p)).collect(), m.triangulate().0)
}

fn copy_weights(doc: &mut Document, from: ObjectId, to: ObjectId, influences: usize, out: &mut Outcome) -> Result<(), EngineError> {
    if from == to {
        return invalid("copy weights from one mesh to another");
    }
    if !matches!(doc.scene.get(to).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
        return invalid("weights can be copied only to a mesh object");
    }
    let (src_id, src) = skin_of(doc, from)?;
    let target = skin_of(doc, to).ok();
    let (src_points, triangles) = rest_world(doc, from, Some(src_id));
    let (dst_points, _) = rest_world(doc, to, target.as_ref().map(|(id, _)| *id));
    if dst_points.is_empty() {
        return invalid("the target mesh has no points");
    }
    let from_world = doc.scene.world_matrix(from);
    let to_world = doc.scene.world_matrix(to);
    // The joints' bind-time world matrices, as the source skin keeps them.
    let bind_world = |i: usize| -> Mat4 { src.inverse_bind.get(i).map_or(Mat4::IDENTITY, |ib| from_world * ib.inverse()) };
    let mut skin = match &target {
        Some((_, s)) => (**s).clone(),
        None => Skin { joints: Vec::new(), inverse_bind: Vec::new(), weights: SkinWeights::new(0, 1), dual_quaternion: src.dual_quaternion },
    };
    let mut joint_map: Vec<Option<u16>> = Vec::with_capacity(src.joints.len());
    let mut added = 0usize;
    for (i, j) in src.joints.iter().enumerate() {
        let index = match skin.joints.iter().position(|x| x == j) {
            Some(k) => k,
            None => {
                if skin.joints.len() >= MAX_JOINTS {
                    return invalid(format!("a skin holds at most {MAX_JOINTS} joints"));
                }
                let ib = bind_world(i).inverse() * to_world;
                skin.joints.push(*j);
                skin.inverse_bind.push(if ib.is_finite() { ib } else { Mat4::IDENTITY });
                added += 1;
                skin.joints.len() - 1
            }
        };
        joint_map.push(Some(index as u16));
    }
    let k = influences.clamp(1, MAX_INFLUENCES);
    let (weights, stats) = modelcraft_anim::transfer::transfer_weights(&src_points, &triangles, &src.weights, &joint_map, &dst_points, k);
    skin.weights = weights;
    if stats.matched < dst_points.len() {
        out.warnings.push(format!("{} points found no source point and have no weights", dst_points.len() - stats.matched));
    }
    match target {
        Some((id, _)) => {
            if let ObjectKind::Skin { skin: slot } = &mut doc.scene.edit(id)?.kind {
                *slot = Arc::new(skin);
            }
            if added > 0 {
                out.warnings.push(format!("{added} joints added to the target's skin"));
            }
        }
        None => {
            let name = doc.scene.unique_name("Skin");
            out.created.push(doc.scene.add(name, ObjectKind::Skin { skin: Arc::new(skin) }, Some(to))?);
        }
    }
    Ok(())
}
