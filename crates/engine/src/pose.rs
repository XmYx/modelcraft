//! The `pose` command: save, apply, rename and remove poses in the scene's pose library, and
//! bring in poses from a pose file ([`modelcraft_scene::pose`]).

use modelcraft_scene::anim::TRANSFORM_PATHS;
use modelcraft_scene::pose::{MAX_POSES, Pose, PoseLibrary, blend, clean_name};
use modelcraft_scene::{ObjectId, Scene};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::EngineError;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PoseCommand {
    /// Save the local transforms of `ids` as the pose `name`; a pose of that name is replaced.
    Save {
        name: String,
        ids: Vec<ObjectId>,
    },
    /// Pose the objects of `pose` (with `ids`, only those of them), `blend` of the way from where
    /// they are (1: all the way). With `key`, their transforms are keyed at the current frame.
    Apply {
        pose: String,
        #[serde(default)]
        ids: Option<Vec<ObjectId>>,
        #[serde(default = "one")]
        blend: f32,
        #[serde(default)]
        key: bool,
    },
    Rename {
        pose: String,
        name: String,
    },
    Remove {
        pose: String,
    },
    /// Add poses (from a pose file): a pose whose name is taken replaces the old one with
    /// `replace`, and gets a numbered name without it.
    Import {
        poses: Vec<Pose>,
        #[serde(default)]
        replace: bool,
    },
}

fn one() -> f32 {
    1.0
}

/// The `op` names of the `pose` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("save", "Save the local transforms of objects as a named pose (replaces a pose of that name): name, ids"),
    ("apply", "Pose objects from the library: pose, ids? (only these), blend (0..1, default 1), key? (key the transforms)"),
    ("rename", "Rename a pose: pose, name"),
    ("remove", "Remove a pose: pose"),
    ("import", "Add poses from a pose file's \"poses\" list: poses, replace? (same names replace; numbered otherwise)"),
];

impl PoseCommand {
    pub fn label(&self) -> String {
        match self {
            PoseCommand::Save { .. } => "Save pose",
            PoseCommand::Apply { key: true, .. } => "Apply and key pose",
            PoseCommand::Apply { .. } => "Apply pose",
            PoseCommand::Rename { .. } => "Rename pose",
            PoseCommand::Remove { .. } => "Remove pose",
            PoseCommand::Import { .. } => "Import poses",
        }
        .into()
    }
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn index(scene: &Scene, name: &str) -> Result<usize, EngineError> {
    scene.pose_index(name).ok_or_else(|| EngineError::Invalid(format!("no pose called {name:?}")))
}

/// Names not yet used, handed out in turn: `base`, else `base 2`, `base 3`, …. Each base
/// remembers the last number it gave, so naming `n` poses after one taken name takes about `n`
/// lookups, not `n²`.
pub struct FreeNames {
    taken: std::collections::HashSet<String>,
    next: std::collections::HashMap<String, usize>,
    /// Candidate names looked up so far (tests bound the work with it).
    pub lookups: usize,
}

impl FreeNames {
    pub fn new<'a>(taken: impl IntoIterator<Item = &'a str>) -> FreeNames {
        FreeNames { taken: taken.into_iter().map(str::to_string).collect(), next: Default::default(), lookups: 0 }
    }

    pub fn is_taken(&self, name: &str) -> bool {
        self.taken.contains(name)
    }

    /// A free name for `base`, now taken.
    pub fn take(&mut self, base: &str) -> String {
        self.lookups += 1;
        if !self.taken.contains(base) {
            self.taken.insert(base.to_string());
            return base.to_string();
        }
        let mut i = self.next.get(base).copied().unwrap_or(2);
        loop {
            let candidate = format!("{base} {i}");
            self.lookups += 1;
            i += 1;
            if !self.taken.contains(&candidate) {
                self.next.insert(base.to_string(), i);
                self.taken.insert(candidate.clone());
                return candidate;
            }
        }
    }
}

pub fn apply(scene: &mut Scene, cmd: &PoseCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        PoseCommand::Save { name, ids } => {
            let pose = Pose::capture(scene, ids, name)?;
            match scene.pose_index(&pose.name) {
                Some(i) => {
                    if let Some(p) = scene.poses.get_mut(i) {
                        *p = pose;
                    }
                }
                None if scene.poses.len() >= MAX_POSES => return invalid(format!("the library holds at most {MAX_POSES} poses")),
                None => scene.poses.push(pose),
            }
        }
        PoseCommand::Apply { pose, ids, blend: t, key } => {
            if !t.is_finite() || !(0.0..=1.0).contains(t) {
                return invalid("the blend is a number from 0 to 1");
            }
            let i = index(scene, pose)?;
            let targets = scene.poses.get(i).map(|p| p.resolve(scene, ids.as_deref())).unwrap_or_default();
            if targets.is_empty() {
                return invalid(format!("none of the objects in {pose:?} are in the scene{}", if ids.is_some() { " and selected" } else { "" }));
            }
            let missing = scene.poses.get(i).map_or(0, |p| p.entries.len()).saturating_sub(targets.len());
            if missing > 0 && ids.is_none() {
                out.warnings.push(format!("{missing} objects of the pose were not found"));
            }
            let now = scene.anim.frame;
            for (id, to) in targets {
                let o = scene.edit(id)?;
                o.transform = blend(o.transform, to, *t);
                if *key {
                    for path in TRANSFORM_PATHS {
                        scene.set_key(id, path, now, None)?;
                    }
                }
            }
        }
        PoseCommand::Rename { pose, name } => {
            let i = index(scene, pose)?;
            let name = clean_name(name).ok_or_else(|| EngineError::Invalid("a pose needs a name".into()))?;
            if scene.pose_index(&name).is_some_and(|j| j != i) {
                return invalid(format!("a pose called {name:?} exists"));
            }
            if let Some(p) = scene.poses.get_mut(i) {
                p.name = name;
            }
        }
        PoseCommand::Remove { pose } => {
            let i = index(scene, pose)?;
            scene.poses.remove(i);
        }
        PoseCommand::Import { poses, replace } => {
            // Repair a copy the same way a file is repaired: the command may come from a script.
            let mut incoming = poses.clone();
            modelcraft_scene::pose::repair_poses(&mut incoming);
            if incoming.is_empty() {
                return invalid("no poses to import");
            }
            let mut names = FreeNames::new(scene.poses.iter().map(|p| p.name.as_str()));
            let mut at: std::collections::HashMap<String, usize> = scene.poses.iter().enumerate().map(|(i, p)| (p.name.clone(), i)).collect();
            for mut p in incoming {
                match (at.get(&p.name).copied(), replace) {
                    (Some(i), true) => {
                        if let Some(old) = scene.poses.get_mut(i) {
                            *old = p;
                        }
                        continue;
                    }
                    (Some(_), false) => p.name = names.take(&p.name),
                    (None, _) => {
                        names.take(&p.name);
                    }
                }
                if scene.poses.len() >= MAX_POSES {
                    return invalid(format!("the library holds at most {MAX_POSES} poses"));
                }
                at.insert(p.name.clone(), scene.poses.len());
                scene.poses.push(p);
            }
        }
    }
    Ok(())
}

/// The scene's poses (all, or the ones named) as a pose file.
pub fn export(scene: &Scene, names: &[String]) -> Result<Vec<u8>, EngineError> {
    let poses: Vec<Pose> = scene.poses.iter().filter(|p| names.is_empty() || names.contains(&p.name)).cloned().collect();
    if poses.is_empty() {
        return invalid("no poses to export");
    }
    Ok(PoseLibrary::new(poses).to_json()?)
}
