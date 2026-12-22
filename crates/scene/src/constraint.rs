//! Constraints: relations that pose objects from other objects.
//!
//! A [`Constraint`] drives its *target* from its *sources*:
//!
//! | Kind | Drives | From |
//! |---|---|---|
//! | point | position | the weighted mean position of the sources |
//! | orient | rotation | the weighted mean rotation of the sources |
//! | scale | scale | the weighted mean scale of the sources |
//! | parent | position and rotation | as if the target were a child of the sources |
//! | aim | rotation | one axis looks at the sources, another keeps up |
//! | ik | the rotations of a joint chain (and its bone lengths when stretching) | the chain's end reaches a goal; a pole sets the bend; joint limits bound the turns |
//! | spline ik | the root's position, the rotations of a joint chain | the joints lie along a spline, by bone length or stretched to its end |
//! | path | position, and rotation when following | a point along a spline, by length |
//! | driven | one attribute | another attribute, through a curve ("driven key") |
//! | expression | one attribute | a formula over attributes and the frame |
//!
//! # How they evaluate
//!
//! The scene always holds the pose of the current frame, so constraints write their results
//! into the objects ([`Scene::solve_constraints`], called after the frame changes and after every
//! command). To keep that repeatable, the transform an object had *before* the constraints ran
//! (its "authored" transform: what the user or the curves set) is kept beside the solved one:
//! every solve starts again from the authored transforms, so a half-weight constraint or an
//! IK/FK blend gives the same result however often it runs, and switching a constraint off puts
//! the object back. A transform that differs from what the last solve wrote was edited since and
//! becomes the new authored transform.
//!
//! Constraints run in dependency order: each one names what it reads and what it writes
//! (object and channel), a constraint that reads what another writes runs after it, and
//! constraints that depend on themselves, directly or through others, are skipped and reported
//! in [`Constraints::problems`] instead of looping.
//!
//! # Formulas
//!
//! An expression constraint is a formula on one attribute (`rig op=set_expression`, or `=` typed
//! into a field). It reads `frame`, `time`, `fps`, `self.<path>`, `@<id>.<path>` and
//! `@<name>.<path>` (the first object with that name; names with dots or spaces need the id).
//! Three things keep formulas cheap and safe:
//!
//! - each formula is parsed once and kept until its text changes;
//! - a solve is skipped when nothing it reads changed since the last one: the frame, the
//!   constraint list and every object's revision and transform make up a key, so drawing the
//!   same frame again costs one pass over the objects, not a solve;
//! - one solve does at most [`MAX_SOLVE_WORK`] steps (formula nodes, IK iterations); what does
//!   not fit is skipped and reported, never run half-way.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use modelcraft_anim::expr::Expr;
use modelcraft_anim::{Curve, ik, skeleton};
use serde::{Deserialize, Serialize};

use crate::{MAX_DEPTH, ObjectId, Scene, SceneError, Transform, attr};

/// Most constraints in one scene.
pub const MAX_CONSTRAINTS: usize = 4096;
/// Most sources of one constraint.
pub const MAX_SOURCES: usize = 16;
/// Longest constraint name.
pub const MAX_NAME: usize = 64;
/// Most steps one solve takes: the nodes of every formula it runs plus the iterations of every IK
/// chain. Constraints beyond it are skipped and reported.
pub const MAX_SOLVE_WORK: usize = 1 << 18;
/// The attribute-path prefix of a constraint's weight on its target: `constraint.<id>.weight`.
pub const WEIGHT_PREFIX: &str = "constraint.";

fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}
fn is_identity(t: &Transform) -> bool {
    *t == Transform::default()
}
fn aim_y() -> u8 {
    1
}
fn aim_z() -> u8 {
    2
}
fn up_y() -> u8 {
    1
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn up_z() -> u8 {
    2
}
fn world_up() -> Vec3 {
    Vec3::Y
}
fn two() -> u32 {
    2
}
fn default_iterations() -> u32 {
    24
}
fn default_tolerance() -> f32 {
    1e-4
}
fn shake_frequency() -> f32 {
    4.0
}

/// Largest shake offset, in units.
pub const MAX_SHAKE_DISTANCE: f32 = 1e4;
/// Largest shake turn, in degrees.
pub const MAX_SHAKE_TURN: f32 = 360.0;
/// Largest shake in size (a fraction; the size never reaches zero).
pub const MAX_SHAKE_SCALE: f32 = 0.95;
/// Most changes a second.
pub const MAX_SHAKE_FREQUENCY: f32 = 240.0;

/// A number in -1..1 for `seed`, `channel` and the whole step `k`, the same every time.
fn shake_lattice(seed: u32, channel: u32, k: i64) -> f32 {
    fn mix(mut z: u64) -> u64 {
        // SplitMix64's finaliser.
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let h = mix(mix(mix(u64::from(seed)) ^ u64::from(channel)) ^ k as u64);
    (h >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
}

/// Smooth noise in -1..1 over time `t` (in steps): values at whole steps, eased between.
pub fn shake_noise(seed: u32, channel: u32, t: f64) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let i = t.floor();
    let f = (t - i) as f32;
    let k = i as i64;
    let (a, b) = (shake_lattice(seed, channel, k), shake_lattice(seed, channel, k.wrapping_add(1)));
    let s = f * f * (3.0 - 2.0 * f);
    a + (b - a) * s
}

/// An object a constraint follows, with its share and its offset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub object: ObjectId,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: f32,
    /// Added to what the source gives: a position offset for point, a rotation for orient, a
    /// factor for scale, a whole transform in the source's space for parent.
    #[serde(default, skip_serializing_if = "is_identity")]
    pub offset: Transform,
}

impl Source {
    pub fn new(object: ObjectId) -> Source {
        Source { object, weight: 1.0, offset: Transform::default() }
    }
}

/// How far a joint of an IK chain may turn, as rotation angles about its own X, Y and Z axes
/// (degrees, the order the rotate attributes use), each between `min` and `max`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointLimit {
    pub joint: ObjectId,
    pub min: Vec3,
    pub max: Vec3,
}

impl JointLimit {
    /// The same limit with every bound finite, within ±360° and `min <= max`.
    pub fn sanitized(self) -> JointLimit {
        let fix = |v: f32, d: f32| if v.is_finite() { v.clamp(-360.0, 360.0) } else { d };
        let (lo, hi) = (self.min.to_array().map(|v| fix(v, -360.0)), self.max.to_array().map(|v| fix(v, 360.0)));
        let (lo, hi) = (Vec3::from_array(lo), Vec3::from_array(hi));
        JointLimit { joint: self.joint, min: lo.min(hi), max: lo.max(hi) }
    }

    /// `rotation` with its angles held between the bounds.
    pub fn apply(&self, rotation: Quat) -> Quat {
        let (x, y, z) = rotation.to_euler(glam::EulerRot::XYZ);
        let a = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
        let held = a.clamp(self.min, self.max);
        if held == a {
            return rotation;
        }
        let q = Quat::from_euler(glam::EulerRot::XYZ, held.x.to_radians(), held.y.to_radians(), held.z.to_radians());
        if q.is_finite() { q.normalize() } else { rotation }
    }
}

/// Which solver an IK constraint uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IkSolver {
    /// The closed form for two bones, forward-and-backward reaching for longer chains.
    #[default]
    Auto,
    TwoBone,
    Fabrik,
    Ccd,
}

impl IkSolver {
    pub const ALL: [IkSolver; 4] = [IkSolver::Auto, IkSolver::TwoBone, IkSolver::Fabrik, IkSolver::Ccd];
    pub fn id(self) -> &'static str {
        match self {
            IkSolver::Auto => "auto",
            IkSolver::TwoBone => "two_bone",
            IkSolver::Fabrik => "fabrik",
            IkSolver::Ccd => "ccd",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConstraintKind {
    Point {
        sources: Vec<Source>,
    },
    Orient {
        sources: Vec<Source>,
    },
    Scale {
        sources: Vec<Source>,
    },
    Parent {
        sources: Vec<Source>,
    },
    /// The target's `aim` axis (0 X, 1 Y, 2 Z) points at the sources; its `up` axis points as
    /// near as it can to `up_object` or, without one, along the world vector `up_vector`.
    Aim {
        sources: Vec<Source>,
        #[serde(default = "aim_y")]
        aim: u8,
        #[serde(default = "up_z")]
        up: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up_object: Option<ObjectId>,
        #[serde(default = "world_up")]
        up_vector: Vec3,
        /// Applied after aiming (keeps the rotation the target had when constrained).
        #[serde(default)]
        offset: Quat,
    },
    /// The target is the end joint of a chain of `bones` bones; the joints above it turn so
    /// that it reaches `goal`. The constraint's weight blends from the authored rotations
    /// (forward kinematics, 0) to the solved ones (1).
    Ik {
        goal: ObjectId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pole: Option<ObjectId>,
        #[serde(default = "two")]
        bones: u32,
        #[serde(default)]
        solver: IkSolver,
        #[serde(default = "default_iterations")]
        iterations: u32,
        #[serde(default = "default_tolerance")]
        tolerance: f32,
        /// When the goal is out of reach, the bones lengthen (all by the same factor) so that
        /// the end still reaches it.
        #[serde(default, skip_serializing_if = "is_false")]
        stretch: bool,
        /// Bounds on how far joints of the chain turn (at most one per joint).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        limits: Vec<JointLimit>,
    },
    /// The target is the end joint of a chain of `bones` bones laid along `spline`: the root
    /// moves to `start` (0..1 of the curve's length) and each joint follows at its bone length
    /// along the curve. With `stretch`, the bones scale so that the end reaches the curve's
    /// end. `twist` (degrees) turns the chain about its bones, spread evenly from root to end.
    /// The weight blends from the authored pose.
    SplineIk {
        spline: ObjectId,
        #[serde(default = "two")]
        bones: u32,
        #[serde(default)]
        start: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        stretch: bool,
        #[serde(default)]
        twist: f32,
    },
    /// The target sits `position` of the way along `spline` (0 its start, 1 its end, measured by
    /// length on its first segment; keyable as `constraint.<id>.position`). With `follow`, its
    /// `aim` axis points along the curve and its `up` axis as near as it can to `up_vector`.
    /// With `loops`, positions past either end wrap around instead of stopping there.
    Path {
        spline: ObjectId,
        #[serde(default)]
        position: f32,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        follow: bool,
        #[serde(default = "aim_z")]
        aim: u8,
        #[serde(default = "up_y")]
        up: u8,
        #[serde(default = "world_up")]
        up_vector: Vec3,
        #[serde(default, skip_serializing_if = "is_false")]
        loops: bool,
    },
    /// `path` of the target follows `driver_path` of `driver` through `curve` (the curve's
    /// time axis is the driver's value).
    Driven {
        path: String,
        driver: ObjectId,
        driver_path: String,
        curve: Arc<Curve>,
    },
    /// `path` of the target is the value of `expr` ([`modelcraft_anim::expr`]). Names:
    /// `frame`, `time` (seconds), `fps`, `self.<path>` and `@<object id>.<path>`.
    Expression {
        path: String,
        expr: String,
    },
    /// The target shakes about where it would otherwise be: up to `position` units along each
    /// axis, `rotation` degrees about each axis and `scale` (a fraction) in size, changing
    /// smoothly `frequency` times a second. The shake depends only on `seed` and the frame, so
    /// scrubbing, rendering and replaying give the same motion. The weight scales it.
    Shake {
        #[serde(default)]
        seed: u32,
        #[serde(default)]
        position: Vec3,
        #[serde(default)]
        rotation: Vec3,
        #[serde(default)]
        scale: f32,
        #[serde(default = "shake_frequency")]
        frequency: f32,
    },
}

impl ConstraintKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            ConstraintKind::Point { .. } => "Point",
            ConstraintKind::Orient { .. } => "Orient",
            ConstraintKind::Scale { .. } => "Scale",
            ConstraintKind::Parent { .. } => "Parent",
            ConstraintKind::Aim { .. } => "Aim",
            ConstraintKind::Ik { .. } => "IK",
            ConstraintKind::SplineIk { .. } => "Spline IK",
            ConstraintKind::Path { .. } => "Path",
            ConstraintKind::Driven { .. } => "Driven key",
            ConstraintKind::Expression { .. } => "Expression",
            ConstraintKind::Shake { .. } => "Shake",
        }
    }
    pub fn sources(&self) -> &[Source] {
        match self {
            ConstraintKind::Point { sources }
            | ConstraintKind::Orient { sources }
            | ConstraintKind::Scale { sources }
            | ConstraintKind::Parent { sources }
            | ConstraintKind::Aim { sources, .. } => sources,
            _ => &[],
        }
    }
    pub fn sources_mut(&mut self) -> Option<&mut Vec<Source>> {
        match self {
            ConstraintKind::Point { sources }
            | ConstraintKind::Orient { sources }
            | ConstraintKind::Scale { sources }
            | ConstraintKind::Parent { sources }
            | ConstraintKind::Aim { sources, .. } => Some(sources),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Constraint {
    pub id: u32,
    pub name: String,
    pub target: ObjectId,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// 0 leaves the target as authored, 1 applies the constraint fully. Keyable on the target
    /// as `constraint.<id>.weight`. Driven keys and expressions are either on or off.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: f32,
    #[serde(flatten)]
    pub kind: ConstraintKind,
}

/// Something a solve could not do.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub constraint: u32,
    pub message: String,
}

/// The constraints of a scene and the authored transforms of the objects they drive.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Constraints {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    list: Vec<Constraint>,
    #[serde(default)]
    next_id: u32,
    /// What each driven object's transform is without its constraints.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    authored: BTreeMap<ObjectId, Transform>,
    /// What the last solve wrote (to tell a later edit from the solve's own result). Not saved:
    /// a scene from a file holds the solved pose.
    #[serde(skip)]
    solved: BTreeMap<ObjectId, Transform>,
    #[serde(skip)]
    problems: Vec<Problem>,
    #[serde(skip)]
    cache: SolveCache,
}

/// What a solve keeps for the next one. Not saved and not compared.
#[derive(Clone, Debug, Default)]
struct SolveCache {
    /// Each formula's text and what parsing it gave, by constraint id.
    parsed: HashMap<u32, (String, Result<Arc<Expr>, String>)>,
    /// The key of the scene the last solve left behind (see [`Scene::solve_key`]); `None` after
    /// any change to the constraints.
    key: Option<u64>,
    /// The steps the last solve that ran took.
    work: usize,
    /// How many solves ran (not counting the skipped ones).
    runs: u64,
}

/// The formulas of one solve, parsed, and the object names they use.
#[derive(Default)]
struct Formulas {
    parsed: HashMap<u32, Result<Arc<Expr>, String>>,
    names: HashMap<String, ObjectId>,
}

impl PartialEq for Constraints {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list && self.authored == other.authored
    }
}

impl Constraints {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.authored.is_empty()
    }
    pub fn list(&self) -> &[Constraint] {
        &self.list
    }
    pub fn get(&self, id: u32) -> Option<&Constraint> {
        self.list.iter().find(|c| c.id == id)
    }
    pub fn get_mut(&mut self, id: u32) -> Option<&mut Constraint> {
        self.cache.key = None;
        self.list.iter_mut().find(|c| c.id == id)
    }
    /// The formula on `path` of `object`, if it has one.
    pub fn formula(&self, object: ObjectId, path: &str) -> Option<&Constraint> {
        self.of(object).find(|c| matches!(&c.kind, ConstraintKind::Expression { path: p, .. } if p == path))
    }
    /// How many steps the last solve that ran took (at most [`MAX_SOLVE_WORK`]).
    pub fn last_work(&self) -> usize {
        self.cache.work
    }
    /// How many solves ran on this list; a solve skipped because nothing changed is not counted.
    pub fn solves_run(&self) -> u64 {
        self.cache.runs
    }
    /// The constraints whose target is `object`.
    pub fn of(&self, object: ObjectId) -> impl Iterator<Item = &Constraint> {
        self.list.iter().filter(move |c| c.target == object)
    }
    /// What the last solve skipped, and why.
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }
    /// The transform `object` has without its constraints, when it is driven by one.
    pub fn authored(&self, object: ObjectId) -> Option<Transform> {
        self.authored.get(&object).copied()
    }
    /// Replace the authored transform of a driven object (matching FK to IK).
    pub fn set_authored(&mut self, object: ObjectId, t: Transform) {
        if let Some(slot) = self.authored.get_mut(&object) {
            *slot = t.sanitized();
            self.cache.key = None;
        }
    }
    pub fn heap_bytes(&self) -> usize {
        self.list.iter().map(|c| 160 + c.name.len() + c.kind.sources().len() * 64).sum::<usize>() + self.authored.len() * 96
    }

    /// Add a constraint; its id is assigned here.
    pub fn add(&mut self, name: &str, target: ObjectId, kind: ConstraintKind) -> Result<u32, SceneError> {
        if self.list.len() >= MAX_CONSTRAINTS {
            return Err(SceneError::Invalid(format!("a scene holds at most {MAX_CONSTRAINTS} constraints")));
        }
        self.next_id = self.next_id.max(self.list.iter().map(|c| c.id).max().unwrap_or(0)).saturating_add(1);
        let id = self.next_id;
        let mut c = Constraint { id, name: name.chars().take(MAX_NAME).collect(), target, enabled: true, weight: 1.0, kind };
        sanitize(&mut c);
        self.list.push(c);
        self.cache.key = None;
        Ok(id)
    }

    /// Copy the constraints that drive a copied object, for a duplicate: `copies` maps each
    /// copied object to its copy. Each copy drives the target's copy, and every goal, pole,
    /// source, spline, up object or driver that was copied too is swapped for its copy (one that
    /// was not is shared, like an IK goal outside the duplicated group). The authored transforms
    /// come along. Returns the new constraints' ids; stops at the scene's cap.
    pub fn duplicate_for(&mut self, copies: &HashMap<ObjectId, ObjectId>) -> Vec<u32> {
        let swap = |id: ObjectId| copies.get(&id).copied().unwrap_or(id);
        let originals: Vec<Constraint> = self.list.iter().filter(|c| copies.contains_key(&c.target)).cloned().collect();
        let mut made = Vec::new();
        for c in originals {
            let mut kind = c.kind.clone();
            if let Some(sources) = kind.sources_mut() {
                sources.iter_mut().for_each(|s| s.object = swap(s.object));
            }
            match &mut kind {
                ConstraintKind::Aim { up_object, .. } => *up_object = up_object.map(swap),
                ConstraintKind::Ik { goal, pole, .. } => {
                    *goal = swap(*goal);
                    *pole = pole.map(swap);
                }
                ConstraintKind::SplineIk { spline, .. } | ConstraintKind::Path { spline, .. } => *spline = swap(*spline),
                ConstraintKind::Driven { driver, .. } => *driver = swap(*driver),
                _ => {}
            }
            let Ok(id) = self.add(&c.name, swap(c.target), kind) else { break };
            if let Some(n) = self.get_mut(id) {
                n.enabled = c.enabled;
                n.weight = c.weight;
            }
            made.push(id);
        }
        for (old, new) in copies {
            if let Some(t) = self.authored.get(old).copied() {
                self.authored.insert(*new, t);
            }
        }
        made
    }

    pub fn remove(&mut self, id: u32) -> Option<Constraint> {
        let i = self.list.iter().position(|c| c.id == id)?;
        self.cache.key = None;
        Some(self.list.remove(i))
    }

    /// Forget an object that left the scene: constraints on it go, and it is dropped as a
    /// source, goal, pole or driver (a constraint left with nothing to follow goes too).
    pub fn remove_object(&mut self, id: ObjectId) {
        self.cache.key = None;
        self.list.retain_mut(|c| {
            if c.target == id {
                return false;
            }
            match &mut c.kind {
                ConstraintKind::Ik { goal, pole, limits, .. } => {
                    if *pole == Some(id) {
                        *pole = None;
                    }
                    limits.retain(|l| l.joint != id);
                    *goal != id
                }
                ConstraintKind::SplineIk { spline, .. } => *spline != id,
                ConstraintKind::Driven { driver, .. } => *driver != id,
                ConstraintKind::Path { spline, .. } => *spline != id,
                ConstraintKind::Expression { .. } | ConstraintKind::Shake { .. } => true,
                ConstraintKind::Aim { sources, up_object, .. } => {
                    if *up_object == Some(id) {
                        *up_object = None;
                    }
                    sources.retain(|s| s.object != id);
                    !sources.is_empty()
                }
                ConstraintKind::Point { sources }
                | ConstraintKind::Orient { sources }
                | ConstraintKind::Scale { sources }
                | ConstraintKind::Parent { sources } => {
                    sources.retain(|s| s.object != id);
                    !sources.is_empty()
                }
            }
        });
        self.authored.remove(&id);
        self.solved.remove(&id);
    }

    /// The value of `constraint.<id>.weight` (or `.position` of a path constraint) for a
    /// constraint on `target`.
    pub fn weight_attr(&self, target: ObjectId, path: &str) -> Option<f64> {
        let (id, field) = constraint_attr(path)?;
        let c = self.get(id).filter(|c| c.target == target)?;
        match (field, &c.kind) {
            (Field::Weight, _) => Some(c.weight as f64),
            (Field::Position, ConstraintKind::Path { position, .. }) => Some(*position as f64),
            (Field::Position, _) => None,
        }
    }

    /// Set `constraint.<id>.weight` (or `.position` of a path constraint); `Some(changed)` when
    /// the path names such a number of a constraint on `target`.
    pub fn set_weight_attr(&mut self, target: ObjectId, path: &str, value: f64) -> Option<bool> {
        let (id, field) = constraint_attr(path)?;
        let c = self.get_mut(id).filter(|c| c.target == target)?;
        if !value.is_finite() {
            return matches!((field, &c.kind), (Field::Weight, _) | (Field::Position, ConstraintKind::Path { .. })).then_some(false);
        }
        match (field, &mut c.kind) {
            (Field::Weight, _) => {
                let w = (value as f32).clamp(0.0, 1.0);
                Some(std::mem::replace(&mut c.weight, w) != w)
            }
            (Field::Position, ConstraintKind::Path { position, .. }) => {
                let p = (value as f32).clamp(-MAX_PATH_POSITION, MAX_PATH_POSITION);
                Some(std::mem::replace(position, p) != p)
            }
            (Field::Position, _) => None,
        }
    }

    /// The keyable numbers of the constraints on `target` with their values (attribute paths).
    pub fn attrs_of(&self, target: ObjectId) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for c in self.of(target) {
            out.push((weight_path(c.id), c.weight as f64));
            if let ConstraintKind::Path { position, .. } = &c.kind {
                out.push((position_path(c.id), *position as f64));
            }
        }
        out
    }

    /// Repair constraints read from a file.
    pub(crate) fn repair(&mut self, exists: impl Fn(ObjectId) -> bool) {
        self.list.truncate(MAX_CONSTRAINTS);
        let mut seen = BTreeSet::new();
        self.list.retain(|c| c.id != 0 && seen.insert(c.id) && exists(c.target));
        for c in &mut self.list {
            sanitize(c);
        }
        self.next_id = self.next_id.max(self.list.iter().map(|c| c.id).max().unwrap_or(0));
        self.authored.retain(|id, _| exists(*id));
        for t in self.authored.values_mut() {
            *t = t.sanitized();
        }
        self.solved.clear();
        self.problems.clear();
        self.cache = SolveCache::default();
    }
}

/// The path of a constraint's weight on its target.
pub fn weight_path(id: u32) -> String {
    format!("{WEIGHT_PREFIX}{id}.weight")
}

/// The path of a path constraint's position on its target.
pub fn position_path(id: u32) -> String {
    format!("{WEIGHT_PREFIX}{id}.position")
}

/// Largest position a path constraint keeps (a looping one may go round many times).
pub const MAX_PATH_POSITION: f32 = 1e6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Weight,
    Position,
}

fn constraint_attr(path: &str) -> Option<(u32, Field)> {
    let rest = path.strip_prefix(WEIGHT_PREFIX)?;
    let (id, field) = rest.split_once('.')?;
    let field = match field {
        "weight" => Field::Weight,
        "position" => Field::Position,
        _ => return None,
    };
    Some((id.parse().ok()?, field))
}

fn sanitize(c: &mut Constraint) {
    if c.name.chars().count() > MAX_NAME {
        c.name = c.name.chars().take(MAX_NAME).collect();
    }
    c.weight = if c.weight.is_finite() { c.weight.clamp(0.0, 1.0) } else { 1.0 };
    if let Some(sources) = c.kind.sources_mut() {
        sources.truncate(MAX_SOURCES);
        for s in sources {
            s.weight = if s.weight.is_finite() { s.weight.clamp(0.0, 1e6) } else { 1.0 };
            // An offset may hold a zero scale on purpose only for scale constraints; sanitized
            // keeps it finite and non-zero, which is right for all four kinds.
            s.offset = s.offset.sanitized();
        }
    }
    match &mut c.kind {
        ConstraintKind::Aim { aim, up, up_vector, offset, .. } => {
            if *aim > 2 || *up > 2 || *aim == *up {
                (*aim, *up) = (aim_y(), up_z());
            }
            if !up_vector.is_finite() || up_vector.length_squared() < 1e-12 {
                *up_vector = Vec3::Y;
            }
            *offset = if offset.is_finite() && offset.length() > 1e-6 { offset.normalize() } else { Quat::IDENTITY };
        }
        ConstraintKind::Ik { bones, iterations, tolerance, limits, .. } => {
            *bones = (*bones).clamp(1, (ik::MAX_CHAIN - 1).min(MAX_DEPTH - 1) as u32);
            *iterations = (*iterations).clamp(1, ik::MAX_ITERATIONS);
            *tolerance = if tolerance.is_finite() { tolerance.clamp(1e-6, 1.0) } else { default_tolerance() };
            limits.truncate(ik::MAX_CHAIN);
            let mut seen = BTreeSet::new();
            limits.retain(|l| seen.insert(l.joint));
            for l in limits.iter_mut() {
                *l = l.sanitized();
            }
        }
        ConstraintKind::SplineIk { bones, start, twist, .. } => {
            *bones = (*bones).clamp(1, (ik::MAX_CHAIN - 1).min(MAX_DEPTH - 1) as u32);
            *start = if start.is_finite() { start.clamp(0.0, 1.0) } else { 0.0 };
            *twist = if twist.is_finite() { twist.clamp(-3600.0, 3600.0) } else { 0.0 };
        }
        ConstraintKind::Driven { path, driver_path, curve, .. } => {
            truncate(path, attr::MAX_PATH);
            truncate(driver_path, attr::MAX_PATH);
            Arc::make_mut(curve).sanitize();
        }
        ConstraintKind::Expression { path, expr } => {
            truncate(path, attr::MAX_PATH);
            truncate(expr, modelcraft_anim::expr::MAX_SOURCE);
        }
        ConstraintKind::Shake { position, rotation, scale, frequency, .. } => {
            let amount = |v: f32, max: f32| if v.is_finite() { v.abs().min(max) } else { 0.0 };
            *position = Vec3::from_array(position.to_array().map(|v| amount(v, MAX_SHAKE_DISTANCE)));
            *rotation = Vec3::from_array(rotation.to_array().map(|v| amount(v, MAX_SHAKE_TURN)));
            *scale = amount(*scale, MAX_SHAKE_SCALE);
            *frequency = if frequency.is_finite() { frequency.clamp(0.0, MAX_SHAKE_FREQUENCY) } else { shake_frequency() };
        }
        ConstraintKind::Path { position, aim, up, up_vector, .. } => {
            *position = if position.is_finite() { position.clamp(-MAX_PATH_POSITION, MAX_PATH_POSITION) } else { 0.0 };
            if *aim > 2 || *up > 2 || *aim == *up {
                (*aim, *up) = (aim_z(), up_y());
            }
            if !up_vector.is_finite() || up_vector.length_squared() < 1e-12 {
                *up_vector = Vec3::Y;
            }
        }
        _ => {}
    }
}

fn truncate(s: &mut String, max: usize) {
    while s.len() > max {
        s.pop();
    }
}

/// A channel of an object, as fine as the dependency order needs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Chan {
    Translate,
    Rotate,
    Scale,
    /// One axis of a transform channel (0 translate, 1 rotate, 2 scale; axis 0..3), as formulas
    /// and driven keys read and write it. It overlaps the whole channel.
    Part(u8, u8),
    Attr(String),
}

impl Chan {
    /// The slots a read of `slot` depends on: itself, and the whole channel or its axes.
    fn overlapping(slot: &Slot) -> Vec<Slot> {
        let (o, c) = slot;
        let whole = |k: u8| match k {
            0 => Chan::Translate,
            1 => Chan::Rotate,
            _ => Chan::Scale,
        };
        match c {
            Chan::Part(k, _) => vec![slot.clone(), (*o, whole(*k))],
            Chan::Translate | Chan::Rotate | Chan::Scale => {
                let k = match c {
                    Chan::Translate => 0,
                    Chan::Rotate => 1,
                    _ => 2,
                };
                let mut v = vec![slot.clone()];
                v.extend((0..3).map(|a| (*o, Chan::Part(k, a))));
                v
            }
            Chan::Attr(_) => vec![slot.clone()],
        }
    }
}

type Slot = (ObjectId, Chan);

fn chan_of(path: &str) -> Chan {
    let mut parts = path.split('.');
    let channel = match parts.next() {
        Some("translate") => 0,
        Some("rotate") => 1,
        Some("scale") => 2,
        _ => return Chan::Attr(path.to_string()),
    };
    match (parts.next(), parts.next()) {
        (Some("x"), None) => Chan::Part(channel, 0),
        (Some("y"), None) => Chan::Part(channel, 1),
        (Some("z"), None) => Chan::Part(channel, 2),
        _ => match channel {
            0 => Chan::Translate,
            1 => Chan::Rotate,
            _ => Chan::Scale,
        },
    }
}

/// What a constraint reads and writes.
#[derive(Default)]
struct Io {
    reads: Vec<Slot>,
    writes: Vec<Slot>,
}

fn rotation_of(m: Mat4) -> Quat {
    let (_, r, _) = m.to_scale_rotation_translation();
    if r.is_finite() { r.normalize() } else { Quat::IDENTITY }
}

fn scale_of(m: Mat4) -> Vec3 {
    let (s, _, _) = m.to_scale_rotation_translation();
    if s.is_finite() { s } else { Vec3::ONE }
}

fn position_of(m: Mat4) -> Vec3 {
    m.transform_point3(Vec3::ZERO)
}

/// The weighted mean of rotations (signs aligned to the first, then normalized).
fn mean_rotation(items: &[(Quat, f32)]) -> Option<Quat> {
    let first = items.iter().find(|(_, w)| *w > 0.0)?.0;
    let mut sum = glam::Vec4::ZERO;
    for (q, w) in items {
        let v = glam::Vec4::from(*q);
        sum += if q.dot(first) < 0.0 { -v } else { v } * *w;
    }
    let q = Quat::from_vec4(sum);
    (q.is_finite() && q.length() > 1e-6).then(|| q.normalize())
}

impl Scene {
    /// The joints of an IK chain ending at `end`, root first: `bones + 1` objects, or fewer when
    /// the tree is not that deep.
    pub fn ik_chain(&self, end: ObjectId, bones: u32) -> Vec<ObjectId> {
        let mut chain = vec![end];
        let mut at = end;
        for _ in 0..(bones as usize).min(MAX_DEPTH) {
            match self.get(at).and_then(|o| o.parent) {
                Some(p) if self.get(p).is_some() => {
                    chain.push(p);
                    at = p;
                }
                _ => break,
            }
        }
        chain.reverse();
        chain
    }

    /// The objects whose transform a constraint writes.
    pub fn constraint_drives(&self, c: &Constraint) -> Vec<ObjectId> {
        match &c.kind {
            ConstraintKind::Ik { bones, stretch, .. } => {
                let mut chain = self.ik_chain(c.target, *bones);
                if !*stretch {
                    chain.pop();
                }
                chain
            }
            ConstraintKind::SplineIk { bones, .. } => self.ik_chain(c.target, *bones),
            ConstraintKind::Driven { .. } | ConstraintKind::Expression { .. } => Vec::new(),
            _ => vec![c.target],
        }
    }

    fn world_reads(&self, id: ObjectId, out: &mut Vec<Slot>) {
        let mut at = Some(id);
        for _ in 0..=MAX_DEPTH {
            let Some(o) = at.and_then(|i| self.get(i)) else { break };
            out.extend([(o.id, Chan::Translate), (o.id, Chan::Rotate), (o.id, Chan::Scale)]);
            at = o.parent;
        }
    }

    fn io(&self, c: &Constraint, f: &Formulas) -> Io {
        let mut io = Io::default();
        let parent = self.get(c.target).and_then(|o| o.parent);
        let t = c.target;
        match &c.kind {
            ConstraintKind::Point { sources } | ConstraintKind::Orient { sources } | ConstraintKind::Scale { sources } | ConstraintKind::Parent { sources } => {
                for s in sources {
                    self.world_reads(s.object, &mut io.reads);
                }
                if let Some(p) = parent {
                    self.world_reads(p, &mut io.reads);
                }
                match &c.kind {
                    ConstraintKind::Point { .. } => io.writes.push((t, Chan::Translate)),
                    ConstraintKind::Orient { .. } => io.writes.push((t, Chan::Rotate)),
                    ConstraintKind::Scale { .. } => io.writes.push((t, Chan::Scale)),
                    _ => io.writes.extend([(t, Chan::Translate), (t, Chan::Rotate)]),
                }
            }
            ConstraintKind::Aim { sources, up_object, .. } => {
                for s in sources {
                    self.world_reads(s.object, &mut io.reads);
                }
                if let Some(u) = up_object {
                    self.world_reads(*u, &mut io.reads);
                }
                if let Some(p) = parent {
                    self.world_reads(p, &mut io.reads);
                }
                io.reads.push((t, Chan::Translate));
                io.writes.push((t, Chan::Rotate));
            }
            ConstraintKind::Ik { goal, pole, bones, stretch, .. } => {
                let chain = self.ik_chain(t, *bones);
                self.world_reads(*goal, &mut io.reads);
                if let Some(p) = pole {
                    self.world_reads(*p, &mut io.reads);
                }
                if let Some(above) = chain.first().and_then(|r| self.get(*r)).and_then(|o| o.parent) {
                    self.world_reads(above, &mut io.reads);
                }
                for (i, j) in chain.iter().enumerate() {
                    io.reads.push((*j, Chan::Scale));
                    // A stretching chain sets the bone lengths itself (from the authored ones).
                    if *stretch && i > 0 {
                        io.writes.push((*j, Chan::Translate));
                    } else {
                        io.reads.push((*j, Chan::Translate));
                    }
                    if i + 1 < chain.len() {
                        io.writes.push((*j, Chan::Rotate));
                    }
                }
            }
            ConstraintKind::SplineIk { spline, bones, stretch, .. } => {
                let chain = self.ik_chain(t, *bones);
                self.world_reads(*spline, &mut io.reads);
                if let Some(above) = chain.first().and_then(|r| self.get(*r)).and_then(|o| o.parent) {
                    self.world_reads(above, &mut io.reads);
                }
                for (i, j) in chain.iter().enumerate() {
                    io.reads.push((*j, Chan::Scale));
                    if i == 0 || *stretch {
                        io.writes.push((*j, Chan::Translate));
                    } else {
                        io.reads.push((*j, Chan::Translate));
                    }
                    io.writes.push((*j, Chan::Rotate));
                }
            }
            ConstraintKind::Path { spline, follow, .. } => {
                self.world_reads(*spline, &mut io.reads);
                if let Some(p) = parent {
                    self.world_reads(p, &mut io.reads);
                }
                io.writes.push((t, Chan::Translate));
                if *follow {
                    io.writes.push((t, Chan::Rotate));
                }
            }
            ConstraintKind::Driven { path, driver, driver_path, .. } => {
                io.reads.push((*driver, chan_of(driver_path)));
                io.writes.push((t, chan_of(path)));
            }
            ConstraintKind::Shake { .. } => io.writes.extend([(t, Chan::Translate), (t, Chan::Rotate), (t, Chan::Scale)]),
            ConstraintKind::Expression { path, .. } => {
                if let Some(Ok(e)) = f.parsed.get(&c.id) {
                    for v in e.variables() {
                        if let Some((object, p)) = variable_target(v, t, &f.names) {
                            io.reads.push((object, chan_of(p)));
                        }
                    }
                }
                io.writes.push((t, chan_of(path)));
            }
        }
        io
    }

    /// The order the enabled constraints run in (indices into the list) and the ones that
    /// depend on themselves.
    fn constraint_order(&self, f: &Formulas) -> (Vec<usize>, Vec<usize>) {
        let list = &self.constraints.list;
        let active: Vec<usize> = (0..list.len()).filter(|i| list.get(*i).is_some_and(|c| c.enabled)).collect();
        let ios: HashMap<usize, Io> = active.iter().filter_map(|i| list.get(*i).map(|c| (*i, self.io(c, f)))).collect();
        let mut writers: HashMap<&Slot, Vec<usize>> = HashMap::new();
        for i in &active {
            for w in ios.get(i).map(|io| io.writes.as_slice()).unwrap_or(&[]) {
                writers.entry(w).or_default().push(*i);
            }
        }
        // Edges writer → reader, each once.
        let mut after: HashMap<usize, BTreeSet<usize>> = HashMap::new();
        let mut waits: HashMap<usize, usize> = active.iter().map(|i| (*i, 0)).collect();
        for r in &active {
            let mut before: BTreeSet<usize> = BTreeSet::new();
            for slot in ios.get(r).map(|io| io.reads.as_slice()).unwrap_or(&[]) {
                for s in Chan::overlapping(slot) {
                    before.extend(writers.get(&s).into_iter().flatten().copied());
                }
            }
            for w in before {
                if after.entry(w).or_default().insert(*r) {
                    *waits.entry(*r).or_default() += 1;
                }
            }
        }
        // Kahn's algorithm; among the ready, list order.
        let mut ready: BTreeSet<usize> = waits.iter().filter(|(_, n)| **n == 0).map(|(i, _)| *i).collect();
        let mut order = Vec::with_capacity(active.len());
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for r in after.get(&i).into_iter().flatten() {
                if let Some(n) = waits.get_mut(r) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        ready.insert(*r);
                    }
                }
            }
        }
        let ran: BTreeSet<usize> = order.iter().copied().collect();
        let cyclic: Vec<usize> = active.into_iter().filter(|i| !ran.contains(i)).collect();
        (order, cyclic)
    }

    /// Put the authored transforms back and forget them: the scene is then as it is without
    /// constraints, until the next [`Scene::solve_constraints`]. Curves are applied in between.
    pub(crate) fn unsolve_constraints(&mut self) {
        if self.constraints.authored.is_empty() {
            return;
        }
        let authored = std::mem::take(&mut self.constraints.authored);
        let solved = std::mem::take(&mut self.constraints.solved);
        for o in &mut self.objects {
            if let Some(a) = authored.get(&o.id) {
                // Only where the solve's result is still there; an edit made since stays.
                if solved.get(&o.id).is_none_or(|s| *s == o.transform) {
                    o.transform = *a;
                }
            }
        }
    }

    /// Run every enabled constraint, in dependency order, from the authored transforms. Returns
    /// how many objects changed. See the module documentation.
    pub fn solve_constraints(&mut self) -> usize {
        if self.constraints.is_empty() {
            self.constraints.problems.clear();
            self.constraints.cache.key = None;
            return 0;
        }
        let key = self.solve_key();
        if self.constraints.cache.key == Some(key) {
            // Nothing a constraint reads changed since the last solve: its result stands.
            return 0;
        }
        let mut driven: BTreeSet<ObjectId> = BTreeSet::new();
        for c in self.constraints.list.iter().filter(|c| c.enabled) {
            driven.extend(self.constraint_drives(c));
        }
        // Where every object that may change stands now.
        let involved: BTreeSet<ObjectId> = driven.iter().copied().chain(self.constraints.authored.keys().copied()).collect();
        let mut start: BTreeMap<ObjectId, Transform> = BTreeMap::new();
        let mut authored = std::mem::take(&mut self.constraints.authored);
        let solved = std::mem::take(&mut self.constraints.solved);
        for o in &mut self.objects {
            if !involved.contains(&o.id) {
                continue;
            }
            start.insert(o.id, o.transform);
            let edited = solved.get(&o.id).is_some_and(|s| *s != o.transform);
            if driven.contains(&o.id) {
                match authored.get(&o.id) {
                    Some(a) if !edited => o.transform = *a,
                    _ => {
                        authored.insert(o.id, o.transform);
                    }
                }
            } else if let Some(a) = authored.remove(&o.id) {
                // No longer driven: back to what it was, unless it was edited since.
                if !edited {
                    o.transform = a;
                }
            }
        }
        authored.retain(|id, _| driven.contains(id));
        self.constraints.authored = authored;

        let formulas = self.formulas();
        let (order, cyclic) = self.constraint_order(&formulas);
        let mut problems = Vec::new();
        for i in cyclic {
            if let Some(c) = self.constraints.list.get(i) {
                problems.push(Problem { constraint: c.id, message: format!("{} depends on its own result (a cycle) and was skipped", c.name) });
            }
        }
        let mut attr_changes = 0;
        let mut work = 0usize;
        for i in order {
            let Some(c) = self.constraints.list.get(i).cloned() else { continue };
            let cost = match &c.kind {
                ConstraintKind::Expression { .. } => formulas.parsed.get(&c.id).and_then(|e| e.as_ref().ok()).map_or(1, |e| e.cost()),
                ConstraintKind::Ik { iterations, bones, .. } => (*iterations as usize).saturating_mul(*bones as usize + 1).max(1),
                ConstraintKind::Path { spline, .. } => self.path_cost(*spline),
                ConstraintKind::SplineIk { spline, bones, .. } => self.path_cost(*spline).saturating_add(*bones as usize + 1),
                _ => 1,
            };
            if work.saturating_add(cost) > MAX_SOLVE_WORK {
                problems.push(Problem {
                    constraint: c.id,
                    message: format!("{} was skipped: the constraints of this scene need more than {MAX_SOLVE_WORK} steps a frame", c.name),
                });
                continue;
            }
            work += cost;
            match self.run_constraint(&c, &formulas) {
                Ok(changed) => attr_changes += usize::from(changed),
                Err(message) => problems.push(Problem { constraint: c.id, message: format!("{}: {message}", c.name) }),
            }
        }
        self.constraints.problems = problems;

        let mut changed = attr_changes;
        let mut solved = BTreeMap::new();
        for o in &mut self.objects {
            let Some(before) = start.get(&o.id) else { continue };
            o.transform = o.transform.sanitized();
            if driven.contains(&o.id) {
                solved.insert(o.id, o.transform);
            }
            if *before != o.transform {
                o.rev = crate::next_rev();
                changed += 1;
            }
        }
        self.constraints.solved = solved;
        self.constraints.cache.work = work;
        self.constraints.cache.runs += 1;
        self.constraints.cache.key = Some(self.solve_key());
        changed
    }

    /// A key of everything a solve reads: the frame, the frame rate, and every object's
    /// revision, parent and transform (the constraint list clears the stored key whenever it
    /// changes). Equal keys mean a solve would give the same result.
    fn solve_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.anim.frame.to_bits().hash(&mut h);
        self.anim.time.fps.to_bits().hash(&mut h);
        self.objects.len().hash(&mut h);
        for o in &self.objects {
            (o.id.0, o.rev, o.parent.map(|p| p.0)).hash(&mut h);
            let t = &o.transform;
            for v in t.translation.to_array().into_iter().chain(t.rotation.to_array()).chain(t.scale.to_array()) {
                v.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    /// Parse the formulas whose text changed since the last solve and gather the object names
    /// they use.
    fn formulas(&mut self) -> Formulas {
        let cons = &mut self.constraints;
        let mut live = BTreeSet::new();
        for c in &cons.list {
            if let ConstraintKind::Expression { expr, .. } = &c.kind {
                live.insert(c.id);
                if cons.cache.parsed.get(&c.id).is_none_or(|(src, _)| src != expr) {
                    let parsed = Expr::parse(expr).map(Arc::new).map_err(|e| e.to_string());
                    cons.cache.parsed.insert(c.id, (expr.clone(), parsed));
                }
            }
        }
        cons.cache.parsed.retain(|id, _| live.contains(id));
        let parsed: HashMap<u32, Result<Arc<Expr>, String>> = cons.cache.parsed.iter().map(|(id, (_, e))| (*id, e.clone())).collect();
        let named = parsed.values().filter_map(|e| e.as_ref().ok()).flat_map(|e| e.variables()).any(|v| uses_name(v));
        let mut names = HashMap::new();
        if named {
            for o in &self.objects {
                names.entry(o.name.clone()).or_insert(o.id);
            }
        }
        Formulas { parsed, names }
    }

    /// The sources that exist and count, with their world matrices.
    fn gather<'a>(&self, sources: &'a [Source]) -> Result<Vec<(Mat4, &'a Source)>, String> {
        let found: Vec<(Mat4, &Source)> = sources
            .iter()
            .filter(|s| s.weight > 0.0 && self.get(s.object).is_some())
            .map(|s| (self.world_matrix(s.object), s))
            .filter(|(m, _)| m.is_finite())
            .collect();
        if found.is_empty() { Err("it has nothing to follow".into()) } else { Ok(found) }
    }

    fn local_mut(&mut self, id: ObjectId) -> Option<&mut Transform> {
        self.object_mut(id).map(|o| &mut o.transform)
    }

    /// Run one constraint. `Ok(true)` when it changed an attribute through [`Scene::set_attr`]
    /// (transform writes are counted by the caller).
    fn run_constraint(&mut self, c: &Constraint, f: &Formulas) -> Result<bool, String> {
        let target = self.get(c.target).ok_or("its object is gone")?;
        let parent_world = target.parent.map_or(Mat4::IDENTITY, |p| self.world_matrix(p));
        let to_parent = parent_world.inverse();
        if !to_parent.is_finite() {
            return Err("the parent has no size".into());
        }
        let parent_rot = rotation_of(parent_world);
        let now = target.transform;
        let w = c.weight.clamp(0.0, 1.0);
        let mut next = now;
        match &c.kind {
            ConstraintKind::Point { sources } => {
                let found = self.gather(sources)?;
                let total: f32 = found.iter().map(|(_, s)| s.weight).sum();
                let goal = found.iter().map(|(m, s)| (position_of(*m) + s.offset.translation) * s.weight).sum::<Vec3>() / total;
                next.translation = now.translation.lerp(to_parent.transform_point3(goal), w);
            }
            ConstraintKind::Orient { sources } => {
                let found = self.gather(sources)?;
                let rots: Vec<(Quat, f32)> = found.iter().map(|(m, s)| ((rotation_of(*m) * s.offset.rotation).normalize(), s.weight)).collect();
                let goal = mean_rotation(&rots).ok_or("its sources cancel out")?;
                next.rotation = now.rotation.slerp((parent_rot.inverse() * goal).normalize(), w);
            }
            ConstraintKind::Scale { sources } => {
                let found = self.gather(sources)?;
                let total: f32 = found.iter().map(|(_, s)| s.weight).sum();
                let goal = found.iter().map(|(m, s)| scale_of(*m) * s.offset.scale * s.weight).sum::<Vec3>() / total;
                let ps = scale_of(parent_world);
                let local = Vec3::new(goal.x / ps.x, goal.y / ps.y, goal.z / ps.z);
                if !local.is_finite() {
                    return Err("the parent has no size".into());
                }
                next.scale = now.scale.lerp(local, w);
            }
            ConstraintKind::Parent { sources } => {
                let found = self.gather(sources)?;
                let total: f32 = found.iter().map(|(_, s)| s.weight).sum();
                let goals: Vec<(Mat4, f32)> = found.iter().map(|(m, s)| (*m * s.offset.matrix(), s.weight)).collect();
                let position = goals.iter().map(|(m, sw)| position_of(*m) * *sw).sum::<Vec3>() / total;
                let rots: Vec<(Quat, f32)> = goals.iter().map(|(m, sw)| (rotation_of(*m), *sw)).collect();
                let rotation = mean_rotation(&rots).ok_or("its sources cancel out")?;
                next.translation = now.translation.lerp(to_parent.transform_point3(position), w);
                next.rotation = now.rotation.slerp((parent_rot.inverse() * rotation).normalize(), w);
            }
            ConstraintKind::Aim { sources, aim, up, up_object, up_vector, offset } => {
                let found = self.gather(sources)?;
                let total: f32 = found.iter().map(|(_, s)| s.weight).sum();
                let at = found.iter().map(|(m, s)| (position_of(*m) + s.offset.translation) * s.weight).sum::<Vec3>() / total;
                let here = parent_world.transform_point3(now.translation);
                let hint = match up_object.filter(|u| self.get(*u).is_some()) {
                    Some(u) => position_of(self.world_matrix(u)) - here,
                    None => *up_vector,
                };
                let aimed = skeleton::aim_rotation(at - here, hint, *aim as usize, *up as usize).ok_or("it is on top of what it aims at")?;
                next.rotation = now.rotation.slerp((parent_rot.inverse() * aimed * *offset).normalize(), w);
            }
            ConstraintKind::Path { spline, position, follow, aim, up, up_vector, loops } => {
                let (at, tangent) = self.path_point(*spline, *position, *loops)?;
                next.translation = now.translation.lerp(to_parent.transform_point3(at), w);
                if *follow {
                    let aimed = skeleton::aim_rotation(tangent, *up_vector, *aim as usize, *up as usize).ok_or("the curve has no direction there")?;
                    next.rotation = now.rotation.slerp((parent_rot.inverse() * aimed).normalize(), w);
                }
            }
            ConstraintKind::Ik { goal, pole, bones, solver, iterations, tolerance, stretch, limits } => {
                let settings = IkSettings { solver: *solver, iterations: *iterations, tolerance: *tolerance, stretch: *stretch, limits };
                self.solve_ik(c.target, *goal, *pole, *bones, &settings, w)?;
                return Ok(false);
            }
            ConstraintKind::SplineIk { spline, bones, start, stretch, twist } => {
                self.solve_spline_ik(c.target, *spline, *bones, *start, *stretch, *twist, w)?;
                return Ok(false);
            }
            ConstraintKind::Driven { path, driver, driver_path, curve } => {
                let input = self.attr(*driver, driver_path).ok_or_else(|| format!("its driver has no attribute {driver_path:?}"))?;
                let value = curve.eval(input).ok_or("its curve has no keys")?;
                return self.set_attr(c.target, path, value).map_err(|e| e.to_string());
            }
            ConstraintKind::Shake { seed, position, rotation, scale, frequency } => {
                let fps = self.anim.time.fps;
                let t = if fps > 0.0 { self.anim.frame / fps * f64::from(*frequency) } else { 0.0 };
                let n = |channel: u32| shake_noise(*seed, channel, t);
                let moved = Vec3::new(n(0), n(1), n(2)) * *position * w;
                let turned = Vec3::new(n(3), n(4), n(5)) * *rotation * w;
                next.translation = now.translation + moved;
                let q = Quat::from_euler(glam::EulerRot::XYZ, turned.x.to_radians(), turned.y.to_radians(), turned.z.to_radians());
                next.rotation = (now.rotation * q).normalize();
                next.scale = now.scale * (1.0 + n(6) * *scale * w);
            }
            ConstraintKind::Expression { path, expr } => {
                let e = match f.parsed.get(&c.id) {
                    Some(parsed) => parsed.clone()?,
                    None => Arc::new(Expr::parse(expr).map_err(|e| e.to_string())?),
                };
                let frame = self.anim.frame;
                let fps = self.anim.time.fps;
                let value = e
                    .eval(&|name| match name {
                        "frame" => Some(frame),
                        "fps" => Some(fps),
                        "time" => Some(if fps > 0.0 { frame / fps } else { 0.0 }),
                        _ => variable_target(name, c.target, &f.names).and_then(|(object, p)| self.attr(object, p)),
                    })
                    .map_err(|e| e.to_string())?;
                return self.set_attr(c.target, path, value).map_err(|e| e.to_string());
            }
        }
        if !next.translation.is_finite() || !next.rotation.is_finite() || !next.scale.is_finite() {
            return Err("its result is not a number".into());
        }
        if let Some(t) = self.local_mut(c.target) {
            *t = next;
        }
        Ok(false)
    }

    /// The work a path constraint on `spline` costs: its samples.
    fn path_cost(&self, spline: ObjectId) -> usize {
        match self.get(spline).map(|o| &o.kind) {
            Some(crate::ObjectKind::Spline { source, .. }) => source.spline().segments.first().map_or(1, |s| s.piece_count().saturating_mul(PATH_STEPS).max(1)),
            _ => 1,
        }
    }

    /// The world position and direction `position` (0..1 of the length) along the first segment
    /// of a spline object.
    fn path_point(&self, spline: ObjectId, position: f32, loops: bool) -> Result<(Vec3, Vec3), String> {
        let Some(crate::ObjectKind::Spline { source, .. }) = self.get(spline).map(|o| &o.kind) else {
            return Err("it follows something that is not a spline".into());
        };
        let curve = source.spline();
        let segment = curve.segments.first().ok_or("its spline is empty")?;
        let world = self.world_matrix(spline);
        let (p, d) = path_sample(segment, position, loops).ok_or("its spline has no length")?;
        let (p, d) = (world.transform_point3(p), world.transform_vector3(d));
        if !p.is_finite() || !d.is_finite() {
            return Err("its spline is not a number".into());
        }
        Ok((p, d))
    }

    fn solve_ik(&mut self, end: ObjectId, goal: ObjectId, pole: Option<ObjectId>, bones: u32, settings: &IkSettings<'_>, blend: f32) -> Result<(), String> {
        let chain = self.ik_chain(end, bones);
        if chain.len() < 2 {
            return Err("the end joint has no parent to turn".into());
        }
        if self.get(goal).is_none() {
            return Err("its goal is gone".into());
        }
        let goal_at = position_of(self.world_matrix(goal));
        let pole_at = pole.filter(|p| self.get(*p).is_some()).map(|p| position_of(self.world_matrix(p)));
        let mut points: Vec<Vec3> = chain.iter().map(|j| position_of(self.world_matrix(*j))).collect();
        if !goal_at.is_finite() || points.iter().any(|p| !p.is_finite()) {
            return Err("a joint position is not a number".into());
        }
        if settings.stretch {
            let reach: f32 = points.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.distance(*b))).sum();
            let wanted = points.first().map_or(0.0, |r| r.distance(goal_at));
            if reach > 1e-6 && wanted > reach {
                let factor = 1.0 + (wanted / reach - 1.0) * blend;
                self.scale_bones(&chain, factor);
                points = chain.iter().map(|j| position_of(self.world_matrix(*j))).collect();
            }
        }
        let two = points.len() == 3 && matches!(settings.solver, IkSolver::Auto | IkSolver::TwoBone);
        let solved = if two {
            match points.as_slice() {
                [a, b, c] => {
                    let (mid, tip) = ik::two_bone(*a, *b, *c, goal_at, pole_at);
                    vec![*a, mid, tip]
                }
                _ => points.clone(),
            }
        } else {
            let mut p = match settings.solver {
                IkSolver::Ccd => ik::ccd(&points, goal_at, settings.iterations, settings.tolerance),
                _ => ik::fabrik(&points, goal_at, settings.iterations, settings.tolerance),
            };
            if let Some(pole_at) = pole_at {
                ik::apply_pole(&mut p, pole_at);
            }
            p
        };
        self.turn_chain_onto(&chain, &solved, blend, settings.limits, 0.0);
        Ok(())
    }

    /// Lengthen every bone of `chain` (the joints after its root) by `factor`.
    fn scale_bones(&mut self, chain: &[ObjectId], factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        for j in chain.iter().skip(1) {
            if let Some(t) = self.local_mut(*j) {
                t.translation *= factor;
            }
        }
    }

    /// Turn the joints of `chain`, root first, so that each bone points along the one between
    /// the `solved` positions; `blend` mixes from the joints' own rotations, `limits` bound the
    /// result, and `twist` (degrees) turns the chain about its bones, spread evenly.
    fn turn_chain_onto(&mut self, chain: &[ObjectId], solved: &[Vec3], blend: f32, limits: &[JointLimit], twist: f32) {
        let bones = chain.len().saturating_sub(1).max(1) as f32;
        let twist_each = (twist / bones).to_radians();
        for (i, joint) in chain.iter().enumerate().take(chain.len().saturating_sub(1)) {
            let (Some(child), Some(want_here), Some(want_child)) = (chain.get(i + 1), solved.get(i), solved.get(i + 1)) else { continue };
            let Some(o) = self.get(*joint) else { continue };
            let fk = o.transform.rotation;
            let parent_rot = o.parent.map_or(Quat::IDENTITY, |p| rotation_of(self.world_matrix(p)));
            let world = self.world_matrix(*joint);
            let have = position_of(self.world_matrix(*child)) - position_of(world);
            let turn = ik::aim_delta(have, *want_child - *want_here);
            let world_rot = (parent_rot * fk).normalize();
            let mut local = (parent_rot.inverse() * turn * world_rot).normalize();
            if twist_each.abs() > 1e-9 {
                // About the bone, which is the child's offset in this joint's own space.
                let bone = self.get(*child).map(|c| c.transform.translation).unwrap_or(Vec3::ZERO);
                if let Some(axis) = bone.try_normalize() {
                    local = (local * Quat::from_axis_angle(axis, twist_each)).normalize();
                }
            }
            if let Some(l) = limits.iter().find(|l| l.joint == *joint) {
                local = l.apply(local);
            }
            if !local.is_finite() {
                continue;
            }
            if let Some(t) = self.local_mut(*joint) {
                t.rotation = fk.slerp(local, blend).normalize();
            }
        }
    }

    /// Lay the chain ending at `end` along `spline` (see [`ConstraintKind::SplineIk`]).
    #[allow(clippy::too_many_arguments)]
    fn solve_spline_ik(&mut self, end: ObjectId, spline: ObjectId, bones: u32, start: f32, stretch: bool, twist: f32, blend: f32) -> Result<(), String> {
        let chain = self.ik_chain(end, bones);
        if chain.len() < 2 {
            return Err("the end joint has no parent to turn".into());
        }
        let Some(crate::ObjectKind::Spline { source, .. }) = self.get(spline).map(|o| &o.kind) else {
            return Err("it follows something that is not a spline".into());
        };
        let curve = source.spline();
        let segment = curve.segments.first().ok_or("its spline is empty")?;
        let table = PathTable::new(segment).ok_or("its spline has no length")?;
        let world = self.world_matrix(spline);
        // Lengths along the curve are measured in world space.
        let scale = world.transform_vector3(Vec3::X).length().max(world.transform_vector3(Vec3::Y).length()).max(world.transform_vector3(Vec3::Z).length());
        let curve_len = table.total * scale;
        if !curve_len.is_finite() || curve_len <= 1e-9 {
            return Err("its spline has no length".into());
        }
        let points: Vec<Vec3> = chain.iter().map(|j| position_of(self.world_matrix(*j))).collect();
        if points.iter().any(|p| !p.is_finite()) {
            return Err("a joint position is not a number".into());
        }
        let lengths: Vec<f32> = points.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.distance(*b))).collect();
        let reach: f32 = lengths.iter().sum();
        let start = start.clamp(0.0, 1.0);
        let room = (1.0 - start) * curve_len;
        // The root onto the curve, blended from where it stands.
        let (root_at, _) = table.at(start, false).ok_or("its spline has no length")?;
        let root_at = world.transform_point3(root_at);
        if let (Some(root), Some(first)) = (chain.first(), points.first()) {
            let target = first.lerp(root_at, blend);
            let to_parent = self.get(*root).and_then(|o| o.parent).map_or(Mat4::IDENTITY, |p| self.world_matrix(p)).inverse();
            let local = to_parent.transform_point3(target);
            if local.is_finite()
                && let Some(t) = self.local_mut(*root)
            {
                t.translation = local;
            }
        }
        let factor = if stretch && reach > 1e-6 && room > 1e-6 { 1.0 + (room / reach - 1.0) * blend } else { 1.0 };
        if (factor - 1.0).abs() > 1e-7 {
            self.scale_bones(&chain, factor);
        }
        // Each joint at its distance along the curve; past the end, straight on along its tangent.
        let (end_at, end_dir) = table.at(1.0, false).ok_or("its spline has no length")?;
        let (end_at, end_dir) = (world.transform_point3(end_at), world.transform_vector3(end_dir).normalize_or(Vec3::Y));
        let mut solved = Vec::with_capacity(chain.len());
        let mut along = start * curve_len;
        solved.push(root_at);
        for l in &lengths {
            along += l * factor;
            let p = if along <= curve_len {
                table.at(along / curve_len, false).map(|(p, _)| world.transform_point3(p)).unwrap_or(end_at)
            } else {
                end_at + end_dir * (along - curve_len)
            };
            solved.push(p);
        }
        if solved.iter().any(|p| !p.is_finite()) {
            return Err("its spline is not a number".into());
        }
        // Blend the solved positions toward where the joints stand so a part weight is a mix.
        let solved: Vec<Vec3> = if blend >= 1.0 {
            solved
        } else {
            let now: Vec<Vec3> = chain.iter().map(|j| position_of(self.world_matrix(*j))).collect();
            solved.iter().zip(&now).map(|(s, n)| n.lerp(*s, blend)).collect()
        };
        self.turn_chain_onto(&chain, &solved, 1.0, &[], twist * blend);
        Ok(())
    }

    /// Fill a new constraint's offsets so that it leaves its target where it is now.
    pub fn keep_offsets(&self, target: ObjectId, kind: &mut ConstraintKind) {
        let world = self.world_matrix(target);
        let (here, rot, scale) = (position_of(world), rotation_of(world), scale_of(world));
        let source_world = |s: &Source| self.world_matrix(s.object);
        match kind {
            ConstraintKind::Point { sources } => {
                for s in sources {
                    s.offset.translation = here - position_of(source_world(s));
                }
            }
            ConstraintKind::Orient { sources } => {
                for s in sources {
                    s.offset.rotation = (rotation_of(source_world(s)).inverse() * rot).normalize();
                }
            }
            ConstraintKind::Scale { sources } => {
                for s in sources {
                    let ss = scale_of(source_world(s));
                    let f = Vec3::new(scale.x / ss.x, scale.y / ss.y, scale.z / ss.z);
                    s.offset.scale = if f.is_finite() { f } else { Vec3::ONE };
                }
            }
            ConstraintKind::Parent { sources } => {
                for s in sources {
                    let m = source_world(s).inverse() * world;
                    if m.is_finite() {
                        let (sc, r, t) = m.to_scale_rotation_translation();
                        s.offset = Transform { translation: t, rotation: r, scale: sc }.sanitized();
                    }
                }
            }
            ConstraintKind::Aim { sources, aim, up, up_object, up_vector, offset } => {
                let weights: f32 = sources.iter().map(|s| s.weight).sum();
                if weights <= 0.0 {
                    return;
                }
                let at = sources.iter().map(|s| position_of(source_world(s)) * s.weight).sum::<Vec3>() / weights;
                let hint = match up_object {
                    Some(u) => position_of(self.world_matrix(*u)) - here,
                    None => *up_vector,
                };
                if let Some(aimed) = skeleton::aim_rotation(at - here, hint, *aim as usize, *up as usize) {
                    *offset = (aimed.inverse() * rot).normalize();
                }
            }
            _ => {}
        }
    }
}

/// The solver settings of an IK constraint, as one value.
struct IkSettings<'a> {
    solver: IkSolver,
    iterations: u32,
    tolerance: f32,
    stretch: bool,
    limits: &'a [JointLimit],
}

/// Samples per piece when measuring a spline for a path constraint.
pub const PATH_STEPS: usize = 32;

/// A spline segment measured once, for finding many points along it by length.
pub struct PathTable {
    pieces: Vec<modelcraft_spline::Piece>,
    /// Cumulative length at the end of each sample step, piece by piece.
    lengths: Vec<f32>,
    /// The segment's length (in its own space).
    pub total: f32,
}

impl PathTable {
    /// `None` when the segment has no length.
    pub fn new(segment: &modelcraft_spline::Segment) -> Option<PathTable> {
        use modelcraft_spline::eval_piece;
        let pieces = segment.pieces();
        let mut lengths: Vec<f32> = Vec::with_capacity(pieces.len().saturating_mul(PATH_STEPS));
        let mut total = 0.0f32;
        for p in &pieces {
            let mut prev = p[0];
            for k in 1..=PATH_STEPS {
                let q = eval_piece(p, k as f32 / PATH_STEPS as f32);
                total += prev.distance(q);
                prev = q;
                lengths.push(total);
            }
        }
        (total.is_finite() && total > 1e-9 && !pieces.is_empty()).then_some(PathTable { pieces, lengths, total })
    }

    /// The point and direction at `position` (0..1) of the length.
    pub fn at(&self, position: f32, loops: bool) -> Option<(Vec3, Vec3)> {
        use modelcraft_spline::{derivative_piece, eval_piece};
        let t = if !position.is_finite() {
            0.0
        } else if loops {
            position.rem_euclid(1.0)
        } else {
            position.clamp(0.0, 1.0)
        };
        let want = t * self.total;
        let step = self.lengths.partition_point(|l| *l < want).min(self.lengths.len().checked_sub(1)?);
        let end = self.lengths.get(step).copied().unwrap_or(self.total);
        let start = if step == 0 { 0.0 } else { self.lengths.get(step - 1).copied().unwrap_or(0.0) };
        let f = if end - start > 1e-12 { ((want - start) / (end - start)).clamp(0.0, 1.0) } else { 0.0 };
        let piece = self.pieces.get(step / PATH_STEPS)?;
        let u = ((step % PATH_STEPS) as f32 + f) / PATH_STEPS as f32;
        let mut d = derivative_piece(piece, u);
        if d.length_squared() < 1e-12 {
            // A cusp or a zero handle: the direction of the chord around it.
            let (a, b) = ((u - 0.01).max(0.0), (u + 0.01).min(1.0));
            d = eval_piece(piece, b) - eval_piece(piece, a);
        }
        Some((eval_piece(piece, u), d))
    }
}

/// The point and direction at `position` (0..1) of the length of `segment`, in its own space.
/// Measured on [`PATH_STEPS`] samples per piece; `None` when the segment has no length.
pub fn path_sample(segment: &modelcraft_spline::Segment, position: f32, loops: bool) -> Option<(Vec3, Vec3)> {
    PathTable::new(segment)?.at(position, loops)
}

/// The object and attribute path a variable of an expression names: `self.<path>`,
/// `@<id>.<path>` or `@<name>.<path>` (looked up in `names`).
fn variable_target<'a>(name: &'a str, this: ObjectId, names: &HashMap<String, ObjectId>) -> Option<(ObjectId, &'a str)> {
    if let Some(path) = name.strip_prefix("self.") {
        return Some((this, path));
    }
    let (object, path) = name.strip_prefix('@')?.split_once('.')?;
    if object.bytes().all(|b| b.is_ascii_digit()) {
        return Some((ObjectId(object.parse().ok()?), path));
    }
    Some((*names.get(object)?, path))
}

/// Whether a variable names an object by its name rather than its id.
fn uses_name(v: &str) -> bool {
    v.strip_prefix('@').and_then(|r| r.split_once('.')).is_some_and(|(o, _)| !o.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
#[path = "constraint_tests.rs"]
mod tests;
