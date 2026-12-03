//! The camera sequencer: the `add_shot`, `set_shot` and `remove_shot` operations of the `anim`
//! command ([`modelcraft_scene::shots`]).

use modelcraft_scene::shots::{MAX_NAME, MAX_SHOTS, Shot, sort};
use modelcraft_scene::{ObjectId, Scene, SceneError};

use crate::anim::AnimCommand;
use crate::command::Outcome;
use crate::document::EngineError;

/// Frames a new shot lasts when no end is given.
pub const DEFAULT_LENGTH: f64 = 48.0;

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn need_camera(scene: &Scene, id: ObjectId) -> Result<(), EngineError> {
    if scene.get(id).is_none() {
        return Err(SceneError::NoObject(id).into());
    }
    if scene.camera_data(id).is_none() {
        return invalid("a shot looks through a camera object");
    }
    Ok(())
}

fn finite(v: Option<f64>, what: &str) -> Result<(), EngineError> {
    match v {
        Some(x) if !x.is_finite() => invalid(format!("the {what} is a number")),
        _ => Ok(()),
    }
}

pub fn apply(scene: &mut Scene, cmd: &AnimCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        AnimCommand::AddShot { name, camera, start, end } => {
            need_camera(scene, *camera)?;
            finite(*start, "start")?;
            finite(*end, "end")?;
            if scene.shots.len() >= MAX_SHOTS {
                return invalid(format!("the sequencer holds at most {MAX_SHOTS} shots"));
            }
            // After the last shot, or at the start of the playback range.
            let from = start.unwrap_or_else(|| scene.shots.iter().map(|s| s.end + 1.0).fold(scene.anim.time.start, f64::max));
            let to = end.unwrap_or(from + DEFAULT_LENGTH - 1.0);
            if to < from {
                return invalid("a shot ends after it starts");
            }
            let label =
                name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| format!("Shot {}", scene.shots.len() + 1));
            scene.shots.push(Shot { name: label.chars().take(MAX_NAME).collect(), camera: *camera, start: from, end: to });
            sort(&mut scene.shots);
            out.warnings.push(format!("frames {from} to {to}"));
        }
        AnimCommand::SetShot { index, name, camera, start, end } => {
            finite(*start, "start")?;
            finite(*end, "end")?;
            if let Some(c) = camera {
                need_camera(scene, *c)?;
            }
            let s = scene.shots.get_mut(*index).ok_or_else(|| EngineError::Invalid(format!("no shot {index}")))?;
            let (from, to) = (start.unwrap_or(s.start), end.unwrap_or(s.end));
            if to < from {
                return invalid("a shot ends after it starts");
            }
            (s.start, s.end) = (from, to);
            if let Some(c) = camera {
                s.camera = *c;
            }
            if let Some(n) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                s.name = n.chars().take(MAX_NAME).collect();
            }
            sort(&mut scene.shots);
        }
        AnimCommand::RemoveShot { index } => {
            if *index >= scene.shots.len() {
                return invalid(format!("no shot {index}"));
            }
            scene.shots.remove(*index);
        }
        _ => return invalid("not a shot operation"),
    }
    Ok(())
}
