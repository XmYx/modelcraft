//! The pose library: named poses of several objects (a character's joints and controls), saved in
//! the scene and shared between projects as a file.
//!
//! A [`Pose`] keeps the local transform of each object it was saved from, with the object's name.
//! Applying it finds each object by id when the id still names an object of that name (the same
//! scene), and by name otherwise (another scene, a re-imported rig), so a library saved from one
//! project poses the same rig in another. A blend between 0 and 1 moves part of the way from the
//! current pose: positions and scales are interpolated, rotations take the shorter arc.

use serde::{Deserialize, Serialize};

use crate::{ObjectId, Scene, SceneError, Transform};

/// Most poses one scene keeps.
pub const MAX_POSES: usize = 1000;
/// Most objects one pose holds.
pub const MAX_POSE_OBJECTS: usize = 10_000;
/// Longest pose name, in characters.
pub const MAX_POSE_NAME: usize = 256;

/// One object's part of a pose.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseEntry {
    /// The object it was saved from.
    pub id: ObjectId,
    /// That object's name when saved: how the entry finds its object in another scene.
    pub name: String,
    pub transform: Transform,
}

/// A named pose of several objects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub name: String,
    pub entries: Vec<PoseEntry>,
}

/// A file of poses shared between projects (`.mcposes`, JSON).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PoseLibrary {
    /// Always [`PoseLibrary::FORMAT`].
    pub format: String,
    pub poses: Vec<Pose>,
}

impl PoseLibrary {
    pub const FORMAT: &'static str = "modelcraft-poses-1";

    pub fn new(poses: Vec<Pose>) -> PoseLibrary {
        PoseLibrary { format: Self::FORMAT.into(), poses }
    }

    /// Parse a pose file. Hostile input gives an error or a repaired library, never a panic.
    pub fn from_json(bytes: &[u8]) -> Result<PoseLibrary, SceneError> {
        let mut lib: PoseLibrary = serde_json::from_slice(bytes).map_err(|e| SceneError::Invalid(format!("not a pose library: {e}")))?;
        if lib.format != Self::FORMAT {
            return Err(SceneError::Invalid(format!("not a pose library (format {:?})", lib.format.chars().take(40).collect::<String>())));
        }
        repair_poses(&mut lib.poses);
        Ok(lib)
    }

    pub fn to_json(&self) -> Result<Vec<u8>, SceneError> {
        serde_json::to_vec_pretty(self).map_err(|e| SceneError::Invalid(e.to_string()))
    }
}

/// A trimmed, bounded name; `None` when nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let n: String = name.trim().chars().take(MAX_POSE_NAME).collect();
    (!n.is_empty()).then_some(n)
}

impl Pose {
    /// Save the local transforms of `ids` (each once, in the order given) under `name`.
    pub fn capture(scene: &Scene, ids: &[ObjectId], name: &str) -> Result<Pose, SceneError> {
        let name = clean_name(name).ok_or_else(|| SceneError::Invalid("a pose needs a name".into()))?;
        if ids.len() > MAX_POSE_OBJECTS {
            return Err(SceneError::Invalid(format!("a pose holds at most {MAX_POSE_OBJECTS} objects")));
        }
        let mut seen = std::collections::HashSet::with_capacity(ids.len());
        let mut entries: Vec<PoseEntry> = Vec::with_capacity(ids.len());
        for id in ids {
            if !seen.insert(*id) {
                continue;
            }
            let o = scene.get(*id).ok_or(SceneError::NoObject(*id))?;
            entries.push(PoseEntry { id: *id, name: o.name.clone(), transform: o.transform });
        }
        if entries.is_empty() {
            return Err(SceneError::Invalid("select the objects to save in the pose".into()));
        }
        Ok(Pose { name, entries })
    }

    /// The object each entry poses in `scene`: the saved id when it still names an object of the
    /// saved name, else the only object with that name. Entries with no such object are left out;
    /// with `only`, so are objects not in it. Each object is posed at most once.
    pub fn resolve(&self, scene: &Scene, only: Option<&[ObjectId]>) -> Vec<(ObjectId, Transform)> {
        let mut by_name: std::collections::HashMap<&str, Option<ObjectId>> = std::collections::HashMap::new();
        for o in scene.objects() {
            by_name.entry(o.name.as_str()).and_modify(|v| *v = None).or_insert(Some(o.id));
        }
        let only: Option<std::collections::HashSet<ObjectId>> = only.map(|ids| ids.iter().copied().collect());
        let mut done = std::collections::HashSet::with_capacity(self.entries.len());
        let mut out: Vec<(ObjectId, Transform)> = Vec::with_capacity(self.entries.len());
        for e in &self.entries {
            let same = scene.get(e.id).is_some_and(|o| o.name == e.name);
            let Some(id) = (if same { Some(e.id) } else { by_name.get(e.name.as_str()).copied().flatten() }) else { continue };
            if only.as_ref().is_some_and(|ids| !ids.contains(&id)) || !done.insert(id) {
                continue;
            }
            out.push((id, e.transform));
        }
        out
    }
}

/// `from` moved `t` (0..1) of the way to `to`: positions and scales straight, rotation along the
/// shorter arc.
pub fn blend(from: Transform, to: Transform, t: f32) -> Transform {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    if t >= 1.0 {
        return to;
    }
    let mut b = to.rotation;
    if from.rotation.dot(b) < 0.0 {
        b = -b;
    }
    Transform { translation: from.translation.lerp(to.translation, t), rotation: from.rotation.slerp(b, t), scale: from.scale.lerp(to.scale, t) }.sanitized()
}

/// Bound a hostile list of poses: counts, names and transforms.
pub fn repair_poses(poses: &mut Vec<Pose>) {
    poses.truncate(MAX_POSES);
    poses.retain_mut(|p| {
        p.name = p.name.chars().take(MAX_POSE_NAME).collect();
        p.entries.truncate(MAX_POSE_OBJECTS);
        for e in &mut p.entries {
            e.name = e.name.chars().take(MAX_POSE_NAME).collect();
            e.transform = e.transform.sanitized();
        }
        !p.name.trim().is_empty() && !p.entries.is_empty()
    });
}

impl Scene {
    /// Memory the pose library holds, for the undo history's size estimate.
    pub fn poses_heap_bytes(&self) -> usize {
        self.poses
            .iter()
            .map(|p| p.name.len() + p.entries.len() * std::mem::size_of::<PoseEntry>() + p.entries.iter().map(|e| e.name.len()).sum::<usize>())
            .sum::<usize>()
            + self.poses.len() * std::mem::size_of::<Pose>()
    }

    /// The index of the pose called `name`.
    pub fn pose_index(&self, name: &str) -> Option<usize> {
        self.poses.iter().position(|p| p.name == name)
    }
}
