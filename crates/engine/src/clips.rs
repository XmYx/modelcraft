//! Motion clips: the `make_clip`, `add_strip`, `set_strip`, `remove_strip` and `remove_clip`
//! operations of the `anim` command ([`modelcraft_scene::clips`]).

use modelcraft_scene::anim::BASE_LAYER;
use modelcraft_scene::clips::{Clip, ClipTrack, MAX_CLIP_TRACKS, MAX_CYCLES, MAX_NAME, MAX_SPEED, MAX_STRIPS, MIN_SPEED, Strip};
use modelcraft_scene::{Scene, SceneError};

use crate::anim::AnimCommand;
use crate::command::Outcome;
use crate::document::EngineError;

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn finite(v: Option<f64>, what: &str) -> Result<(), EngineError> {
    match v {
        Some(x) if !x.is_finite() => invalid(format!("the {what} is a number")),
        _ => Ok(()),
    }
}

pub fn apply(scene: &mut Scene, cmd: &AnimCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let now = scene.anim.frame;
    match cmd {
        AnimCommand::MakeClip { name, ids, start, end, keep_keys } => {
            finite(*start, "start")?;
            finite(*end, "end")?;
            let label: String = name.trim().chars().take(MAX_NAME).collect();
            if label.is_empty() {
                return invalid("a clip needs a name");
            }
            for id in ids {
                if scene.get(*id).is_none() {
                    return Err(SceneError::NoObject(*id).into());
                }
            }
            // The base curves of the objects, lifted off the timeline (or copied).
            let mut tracks: Vec<ClipTrack> = Vec::new();
            for id in ids {
                let taken = scene.anim.take_tracks(*id, BASE_LAYER);
                if *keep_keys {
                    for (path, curve) in &taken {
                        *scene.anim.curve_mut_in(*id, path, BASE_LAYER)? = (**curve).clone();
                    }
                }
                tracks.extend(taken.into_iter().map(|(path, curve)| ClipTrack { target: *id, path, curve }));
            }
            if tracks.is_empty() {
                return invalid("the objects have no keys to make a clip of");
            }
            if tracks.len() > MAX_CLIP_TRACKS {
                return invalid(format!("a clip holds at most {MAX_CLIP_TRACKS} curves"));
            }
            let span = tracks.iter().flat_map(|t| t.curve.keys.iter().map(|k| k.t)).fold((f64::MAX, f64::MIN), |(a, b), t| (a.min(t), b.max(t)));
            let (from, to) = (start.unwrap_or(span.0), end.unwrap_or(span.1));
            if !(from.is_finite() && to.is_finite()) || to <= from {
                return invalid("a clip needs an end after its start");
            }
            let clip = Clip { id: 0, name: label, start: from, end: to, tracks };
            let id = scene.anim.clips.add(clip).ok_or_else(|| EngineError::Invalid("the clip library is full".into()))?;
            // Lifted keys keep playing: the clip goes back on the timeline where it was.
            if !*keep_keys && scene.anim.clips.strips.len() < MAX_STRIPS {
                scene.anim.clips.strips.push(Strip::new(id, from));
            }
            out.warnings.push(format!("clip {id}"));
        }
        AnimCommand::AddStrip { clip, start, speed, cycles } => {
            finite(*start, "start")?;
            finite(*speed, "speed")?;
            finite(*cycles, "cycles")?;
            if scene.anim.clips.clip(*clip).is_none() {
                return invalid(format!("no clip {clip}"));
            }
            if scene.anim.clips.strips.len() >= MAX_STRIPS {
                return invalid(format!("the timeline holds at most {MAX_STRIPS} strips"));
            }
            let mut s = Strip::new(*clip, start.unwrap_or(now));
            s.speed = speed.unwrap_or(1.0);
            s.cycles = cycles.unwrap_or(1.0);
            scene.anim.clips.strips.push(s.sanitized());
        }
        AnimCommand::SetStrip { index, start, speed, cycles, weight, blend_in, blend_out, mute } => {
            for (v, what) in
                [(*start, "start"), (*speed, "speed"), (*cycles, "cycles"), (*weight, "weight"), (*blend_in, "blend in"), (*blend_out, "blend out")]
            {
                finite(v, what)?;
            }
            if speed.is_some_and(|v| !(MIN_SPEED..=MAX_SPEED).contains(&v)) {
                return invalid(format!("a speed is from {MIN_SPEED} to {MAX_SPEED}"));
            }
            if cycles.is_some_and(|v| !(0.0..=MAX_CYCLES).contains(&v)) {
                return invalid(format!("cycles are from 0 to {MAX_CYCLES}"));
            }
            let s = scene.anim.clips.strips.get_mut(*index).ok_or_else(|| EngineError::Invalid(format!("no strip {index}")))?;
            s.start = start.unwrap_or(s.start);
            s.speed = speed.unwrap_or(s.speed);
            s.cycles = cycles.unwrap_or(s.cycles);
            s.weight = weight.unwrap_or(s.weight);
            s.blend_in = blend_in.unwrap_or(s.blend_in);
            s.blend_out = blend_out.unwrap_or(s.blend_out);
            s.mute = mute.unwrap_or(s.mute);
            *s = s.clone().sanitized();
        }
        AnimCommand::RemoveStrip { index } => {
            if *index >= scene.anim.clips.strips.len() {
                return invalid(format!("no strip {index}"));
            }
            scene.anim.clips.strips.remove(*index);
        }
        AnimCommand::RemoveClip { clip } => {
            let at = scene.anim.clips.clips.iter().position(|c| c.id == *clip).ok_or_else(|| EngineError::Invalid(format!("no clip {clip}")))?;
            scene.anim.clips.clips.remove(at);
            scene.anim.clips.strips.retain(|s| s.clip != *clip);
        }
        _ => return invalid("not a clip operation"),
    }
    scene.set_frame(now);
    Ok(())
}
