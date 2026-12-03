//! Rig templates: the `add_rig_template` operation of the `rig` command.
//!
//! A template builds a whole starting rig in one undo step: a named, oriented skeleton (a biped
//! standing in a T pose facing +Z, or a quadruped walking along +Z), IK on the limbs with goals
//! and pole objects to grab, curve controls for the body joints, and a character set holding
//! every control, goal and pole so the whole rig keys at once. Left and right joints end in `_L`
//! and `_R`, so mirroring tools pair them. Proportions come from `height` (the biped's height, or
//! the quadruped's height at the back).

use glam::Vec3;
use modelcraft_anim::ik::MAX_CHAIN;
use modelcraft_scene::constraint::IkSolver;
use modelcraft_scene::rig::JOINT_RADIUS;
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

/// Smallest and largest template height.
pub const MIN_HEIGHT: f32 = 1e-3;
pub const MAX_HEIGHT: f32 = 1e4;

/// One joint: its name, the index of its parent, and where it stands (as a fraction of the
/// height; x to the character's left). Side lists index the centre list below its length and
/// their own list above it.
type Spec = (&'static str, Option<usize>, [f32; 3]);

const BIPED_CENTRE: &[Spec] = &[
    ("Hips", None, [0.0, 0.53, 0.0]),
    ("Spine", Some(0), [0.0, 0.62, 0.0]),
    ("Chest", Some(1), [0.0, 0.72, 0.0]),
    ("Neck", Some(2), [0.0, 0.84, 0.0]),
    ("Head", Some(3), [0.0, 0.89, 0.0]),
    ("HeadEnd", Some(4), [0.0, 1.0, 0.0]),
];
const BIPED_SIDE: &[Spec] = &[
    ("Shoulder", Some(2), [0.04, 0.81, 0.0]),
    ("UpperArm", Some(6), [0.1, 0.81, 0.0]),
    ("LowerArm", Some(7), [0.27, 0.81, -0.015]),
    ("Hand", Some(8), [0.43, 0.81, 0.0]),
    ("HandEnd", Some(9), [0.5, 0.81, 0.0]),
    ("UpLeg", Some(0), [0.06, 0.5, 0.0]),
    ("Leg", Some(11), [0.06, 0.28, 0.015]),
    ("Foot", Some(12), [0.06, 0.05, 0.0]),
    ("Toe", Some(13), [0.06, 0.01, 0.07]),
    ("ToeEnd", Some(14), [0.06, 0.01, 0.12]),
];

const QUAD_CENTRE: &[Spec] = &[
    ("Hips", None, [0.0, 0.95, -0.55]),
    ("Spine", Some(0), [0.0, 0.98, -0.2]),
    ("Chest", Some(1), [0.0, 1.0, 0.2]),
    ("Neck", Some(2), [0.0, 1.15, 0.45]),
    ("Head", Some(3), [0.0, 1.3, 0.6]),
    ("HeadEnd", Some(4), [0.0, 1.3, 0.85]),
    ("Tail", Some(0), [0.0, 0.93, -0.75]),
    ("TailMid", Some(6), [0.0, 0.85, -1.0]),
    ("TailEnd", Some(7), [0.0, 0.75, -1.25]),
];
const QUAD_SIDE: &[Spec] = &[
    ("HindLeg", Some(0), [0.18, 0.88, -0.55]),
    ("HindKnee", Some(9), [0.18, 0.5, -0.45]),
    ("HindAnkle", Some(10), [0.18, 0.22, -0.62]),
    ("HindFoot", Some(11), [0.18, 0.02, -0.56]),
    ("HindToe", Some(12), [0.18, 0.0, -0.45]),
    ("FrontLeg", Some(2), [0.18, 0.9, 0.25]),
    ("Elbow", Some(14), [0.18, 0.5, 0.18]),
    ("Wrist", Some(15), [0.18, 0.12, 0.25]),
    ("FrontFoot", Some(16), [0.18, 0.02, 0.28]),
    ("FrontToe", Some(17), [0.18, 0.0, 0.38]),
];

/// A limb with IK: its end joint (by name, without the side), how many bones it bends, and where
/// its pole goes from the middle joint (as a fraction of the height).
struct Limb {
    end: &'static str,
    bones: u32,
    pole: [f32; 3],
}

const BIPED_LIMBS: &[Limb] = &[Limb { end: "Hand", bones: 2, pole: [0.0, 0.0, -0.25] }, Limb { end: "Foot", bones: 2, pole: [0.0, 0.0, 0.3] }];
const QUAD_LIMBS: &[Limb] = &[Limb { end: "HindFoot", bones: 3, pole: [0.0, 0.0, 0.4] }, Limb { end: "FrontFoot", bones: 3, pole: [0.0, 0.0, -0.4] }];

/// Body joints that get a control: the joint, and whether the control also moves it.
const BIPED_CONTROLS: &[(&str, bool)] = &[("Hips", true), ("Spine", false), ("Chest", false), ("Neck", false), ("Head", false)];
const QUAD_CONTROLS: &[(&str, bool)] = &[("Hips", true), ("Spine", false), ("Chest", false), ("Neck", false), ("Head", false), ("Tail", false)];

fn add_joint(doc: &mut Document, name: String, parent: Option<ObjectId>, world: Vec3) -> Result<ObjectId, EngineError> {
    let label = doc.scene.unique_name(&name);
    let id = doc.scene.add(label, ObjectKind::Joint { radius: JOINT_RADIUS }, parent)?;
    let local = match parent {
        Some(p) => doc.scene.world_matrix(p).inverse().transform_point3(world),
        None => world,
    };
    if !local.is_finite() {
        return invalid("a joint of the template is not a number");
    }
    doc.scene.edit(id)?.transform.translation = local;
    Ok(id)
}

fn add_group(doc: &mut Document, name: String, at: Vec3) -> Result<ObjectId, EngineError> {
    let label = doc.scene.unique_name(&name);
    let id = doc.scene.add(label, ObjectKind::Group, None)?;
    doc.scene.edit(id)?.transform.translation = at;
    Ok(id)
}

/// A character-set name not taken yet: `base`, else `base 2`, `base 3`…
fn unique_set_name(doc: &Document, base: &str) -> String {
    let taken = |n: &str| doc.scene.character_sets.iter().any(|s| s.name == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..=modelcraft_scene::character::MAX_CHARACTER_SETS + 1).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let RigCommand::AddRigTemplate { kind, height, name } = cmd else { return invalid("not a rig template") };
    if !height.is_finite() || !(MIN_HEIGHT..=MAX_HEIGHT).contains(height) {
        return invalid(format!("a rig's height is between {MIN_HEIGHT} and {MAX_HEIGHT}"));
    }
    let (centre, side, limbs, controls, default_name) = match kind.as_str() {
        "biped" => (BIPED_CENTRE, BIPED_SIDE, BIPED_LIMBS, BIPED_CONTROLS, "Biped"),
        "quadruped" => (QUAD_CENTRE, QUAD_SIDE, QUAD_LIMBS, QUAD_CONTROLS, "Quadruped"),
        other => return invalid(format!("no rig template {other:?}: biped or quadruped")),
    };
    let h = *height;
    let rig = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(default_name).to_string();
    let at = |p: [f32; 3], mirror: bool| Vec3::new(if mirror { -p[0] } else { p[0] }, p[1], p[2]) * h;
    // The skeleton: the centre, then the left side, then the right side mirrored.
    let mut ids: Vec<ObjectId> = Vec::new();
    for (n, parent, p) in centre {
        let parent = parent.and_then(|i| ids.get(i).copied());
        ids.push(add_joint(doc, (*n).to_string(), parent, at(*p, false))?);
    }
    let mut sides: Vec<(&str, bool, Vec<ObjectId>)> = Vec::new();
    for (suffix, mirror) in [("_L", false), ("_R", true)] {
        let mut own: Vec<ObjectId> = Vec::new();
        for (n, parent, p) in side {
            let parent = parent.and_then(|i| if i < centre.len() { ids.get(i).copied() } else { own.get(i - centre.len()).copied() });
            own.push(add_joint(doc, format!("{n}{suffix}"), parent, at(*p, mirror))?);
        }
        sides.push((suffix, mirror, own));
    }
    let Some(root) = ids.first().copied() else { return invalid("the template has no joints") };
    out.created.extend(ids.iter().copied());
    for (_, _, own) in &sides {
        out.created.extend(own.iter().copied());
    }
    let orient = RigCommand::OrientJoints { ids: vec![root], aim: "y".into(), up: "z".into(), children: true };
    crate::rig::apply(doc, &orient, &mut Outcome::default())?;
    // IK on each limb, with a goal at its end and a pole in front of (or behind) its middle.
    let mut handles: Vec<ObjectId> = Vec::new();
    for (suffix, mirror, own) in &sides {
        for limb in limbs {
            let Some(end) = side.iter().position(|(n, ..)| *n == limb.end).and_then(|i| own.get(i).copied()) else { continue };
            let chain = doc.scene.ik_chain(end, limb.bones);
            let bend = chain.get(chain.len() / 2).copied().unwrap_or(end);
            let mid = doc.scene.world_matrix(bend).transform_point3(Vec3::ZERO);
            let pole = add_group(doc, format!("{}{suffix} pole", limb.end), mid + at(limb.pole, *mirror))?;
            handles.push(pole);
            out.created.push(pole);
            let ik = RigCommand::AddIk {
                end,
                goal: None,
                pole: Some(pole),
                bones: limb.bones.min((MAX_CHAIN - 1) as u32),
                solver: IkSolver::Auto,
                name: Some(format!("{}{suffix} IK", limb.end)),
            };
            // The IK makes its goal at the end joint.
            let mut made = Outcome::default();
            crate::constraints::apply(doc, &ik, &mut made)?;
            handles.extend(made.created.iter().copied());
            out.created.extend(made.created);
        }
    }
    // Controls for the body.
    for (n, moves) in controls {
        let Some(joint) = centre.iter().position(|(c, ..)| c == n).and_then(|i| ids.get(i).copied()) else { continue };
        let mut made = Outcome::default();
        let cmd =
            RigCommand::AddControl { joint, shape: "circle".into(), size: Some(h * 0.18), mode: if *moves { "parent" } else { "rotate" }.into(), name: None };
        crate::character::apply(doc, &cmd, &mut made)?;
        handles.extend(made.created.iter().copied());
        out.created.extend(made.created);
    }
    let set = RigCommand::AddCharacterSet { name: unique_set_name(doc, &rig), objects: handles, paths: Vec::new() };
    crate::character::apply(doc, &set, &mut Outcome::default())?;
    doc.scene.solve_constraints();
    let joints = ids.len() + sides.iter().map(|(_, _, o)| o.len()).sum::<usize>();
    out.warnings.push(format!("{joints} joints, {} IK limbs, {} controls", limbs.len() * 2, controls.len()));
    Ok(())
}
