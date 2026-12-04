//! Animation commands: keys, curves, time. One command, `anim`, with the operation in `op`:
//! `{"cmd":"anim","op":"set_key","id":1,"path":"translate.x","frame":12,"value":2}`.

use modelcraft_anim::clock::clamp_frame;
use modelcraft_anim::curve::TIME_EPSILON;
use modelcraft_anim::{Curve, Extrapolation, Interp, Tangent};
use modelcraft_scene::anim::{BASE_LAYER, LayerMode, TRANSFORM_PATHS};
use modelcraft_scene::{ObjectId, Scene, SceneError};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::EngineError;

/// One key, named by its object, attribute and frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyRef {
    pub id: ObjectId,
    pub path: String,
    pub frame: f64,
}

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}
fn axis_y() -> String {
    "y".into()
}

/// A copied key: where it came from and the key itself (value, interpolation, tangents).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PastedKey {
    pub id: ObjectId,
    pub path: String,
    pub key: modelcraft_anim::Key,
}

/// Most keys one paste holds.
pub const MAX_PASTE: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AnimCommand {
    /// Key one attribute. `frame` defaults to the current frame, `value` to the attribute's
    /// current value.
    SetKey {
        id: ObjectId,
        path: String,
        #[serde(default)]
        frame: Option<f64>,
        #[serde(default)]
        value: Option<f64>,
    },
    /// Move a point of an object's motion path: key its position at `frame` so that its origin
    /// is at `position` (world space) on that frame, through its animated parents.
    SetPathPoint {
        id: ObjectId,
        frame: f64,
        position: [f32; 3],
    },
    /// Lift the base-layer curves of `ids` into a new motion clip named `name` (over `start`..
    /// `end`, the span of their keys without them). Without `keep_keys` the keys leave the
    /// timeline and a strip of the clip takes their place, so nothing changes on screen.
    MakeClip {
        name: String,
        ids: Vec<ObjectId>,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default)]
        keep_keys: bool,
    },
    /// Place a clip on the timeline at `start` (the current frame without it).
    AddStrip {
        clip: u32,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        cycles: Option<f64>,
    },
    /// Change a strip: where it starts, its speed, cycles, weight, blend ramps, mute.
    SetStrip {
        index: usize,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        cycles: Option<f64>,
        #[serde(default)]
        weight: Option<f64>,
        #[serde(default)]
        blend_in: Option<f64>,
        #[serde(default)]
        blend_out: Option<f64>,
        #[serde(default)]
        mute: Option<bool>,
    },
    RemoveStrip {
        index: usize,
    },
    /// Remove a clip from the library and every strip of it.
    RemoveClip {
        clip: u32,
    },
    /// Add a shot to the camera sequencer: `camera` is looked through from `start` (after the
    /// last shot) to `end` (48 frames on).
    AddShot {
        #[serde(default)]
        name: Option<String>,
        camera: ObjectId,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
    },
    /// Change a shot: its name, camera, first or last frame.
    SetShot {
        index: usize,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        camera: Option<ObjectId>,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
    },
    RemoveShot {
        index: usize,
    },
    /// Key position, rotation and scale of objects at once.
    KeyTransform {
        ids: Vec<ObjectId>,
        #[serde(default)]
        frame: Option<f64>,
        #[serde(default = "yes")]
        translate: bool,
        #[serde(default = "yes")]
        rotate: bool,
        #[serde(default = "yes")]
        scale: bool,
    },
    RemoveKeys {
        keys: Vec<KeyRef>,
    },
    /// Shift keys by `frames` and `value`.
    MoveKeys {
        keys: Vec<KeyRef>,
        #[serde(default)]
        frames: f64,
        #[serde(default)]
        value: f64,
    },
    /// Scale key times around the frame `pivot` and values around `value_pivot`.
    ScaleKeys {
        keys: Vec<KeyRef>,
        #[serde(default)]
        pivot: f64,
        #[serde(default = "one")]
        time: f64,
        #[serde(default)]
        value_pivot: f64,
        #[serde(default = "one")]
        value: f64,
    },
    /// Change one key: any of its value, interpolation, tangent mode, slopes and handle weights.
    EditKey {
        #[serde(flatten)]
        key: KeyRef,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        interp: Option<Interp>,
        #[serde(default)]
        tangent: Option<Tangent>,
        #[serde(default)]
        in_slope: Option<f64>,
        #[serde(default)]
        out_slope: Option<f64>,
        #[serde(default)]
        in_weight: Option<f64>,
        #[serde(default)]
        out_weight: Option<f64>,
    },
    /// Set interpolation and/or tangent mode of many keys.
    SetKeyShape {
        keys: Vec<KeyRef>,
        #[serde(default)]
        interp: Option<Interp>,
        #[serde(default)]
        tangent: Option<Tangent>,
    },
    SetExtrapolation {
        id: ObjectId,
        path: String,
        #[serde(default)]
        pre: Option<Extrapolation>,
        #[serde(default)]
        post: Option<Extrapolation>,
    },
    /// Remove the curves of an object (one attribute, or all of them without `path`).
    RemoveTrack {
        id: ObjectId,
        #[serde(default)]
        path: Option<String>,
    },
    /// Replace a curve by one linear key every `step` frames over a span (default: the range).
    BakeTrack {
        id: ObjectId,
        path: String,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default = "one")]
        step: f64,
    },
    /// Remove keys a curve does not need, within `tolerance`.
    SimplifyTrack {
        id: ObjectId,
        path: String,
        tolerance: f64,
    },
    /// Rewrite keyed rotations as the equal angles nearest to the key before: removes whole-turn
    /// and flip jumps.
    EulerFilter {
        ids: Vec<ObjectId>,
    },
    /// Spin objects around an axis (`x`, `y` or `z`): `turns` whole turns over the span, linear,
    /// repeating before and after. Replaces the objects' rotation curves.
    Turntable {
        ids: Vec<ObjectId>,
        #[serde(default = "axis_y")]
        axis: String,
        #[serde(default = "one")]
        turns: f64,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
    },
    /// Add an animation layer on top and make it the active one. `mode`: `add` (its curves are
    /// added to what is below) or `override` (they replace it).
    AddLayer {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mode: LayerMode,
    },
    /// Remove a layer and its curves.
    RemoveLayer {
        layer: u32,
    },
    /// Change a layer: any of its name, weight (0..1), mute switch and mode.
    SetLayer {
        layer: u32,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        weight: Option<f64>,
        #[serde(default)]
        mute: Option<bool>,
        #[serde(default)]
        mode: Option<LayerMode>,
        #[serde(default)]
        solo: Option<bool>,
        #[serde(default)]
        lock: Option<bool>,
    },
    /// Key a layer's weight at `frame` (the current frame without it) with `value` (its weight
    /// there without it); `clear` removes every weight key instead.
    KeyLayerWeight {
        layer: u32,
        #[serde(default)]
        frame: Option<f64>,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        clear: bool,
    },
    /// Move a layer up the stack (`delta` 1) or down (−1).
    MoveLayer {
        layer: u32,
        delta: i32,
    },
    /// Paste copied keys into the active layer, `offset` frames later, on the objects they came
    /// from or, with `to`, on that object (attributes it does not have are skipped).
    PasteKeys {
        keys: Vec<PastedKey>,
        #[serde(default)]
        offset: f64,
        #[serde(default)]
        to: Option<ObjectId>,
    },
    /// Set any numeric attribute by its path, without keying it.
    SetAttr {
        id: ObjectId,
        path: String,
        value: f64,
    },
    /// Choose the layer that keys are set and edited in (0 is the base).
    SetActiveLayer {
        layer: u32,
    },
    /// Bake every layer into the base curves (one linear key every `step` frames where layers
    /// overlap an attribute) and remove the layers.
    FlattenLayers {
        #[serde(default = "one")]
        step: f64,
    },
    /// Go to a frame (not an undo step).
    SetTime {
        frame: f64,
    },
    /// Change the playback range and/or the frame rate.
    SetTimeRange {
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
        #[serde(default)]
        fps: Option<f64>,
    },
    SetAutoKey {
        on: bool,
    },
    /// Link a sound file to play with the timeline, or change it: `path` (a new file), `start`
    /// (the scene frame its first sample plays at), `gain` (0..2), `mute`. Without a sound, a
    /// `path` is needed.
    SetSound {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        gain: Option<f32>,
        #[serde(default)]
        mute: Option<bool>,
    },
    /// Unlink the soundtrack.
    RemoveSound,
    /// Set the preview range playback keeps to: `start` and/or `end` (the other end stays, or
    /// is the scene's range when there was none). Neither clears it.
    SetPreviewRange {
        #[serde(default)]
        start: Option<f64>,
        #[serde(default)]
        end: Option<f64>,
    },
    /// Add a marker at `frame` (the current frame when left out).
    AddMarker {
        #[serde(default)]
        frame: Option<f64>,
        #[serde(default)]
        name: String,
        #[serde(default)]
        color: u8,
    },
    /// Move, rename or recolour a marker.
    EditMarker {
        id: u32,
        #[serde(default)]
        frame: Option<f64>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<u8>,
    },
    RemoveMarker {
        id: u32,
    },
    /// Move keys to the nearest whole frame.
    SnapKeys {
        keys: Vec<KeyRef>,
    },
}

/// The `op` names of the `anim` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "set_key",
        "Key an attribute: id, path (translate.x, rotate.y, scale.z, visible, material.roughness, primitive.radius, step.<id>.distance, …), frame?, value?",
    ),
    ("key_transform", "Key position, rotation and scale: ids, frame?, translate?, rotate?, scale?"),
    ("remove_keys", "Remove keys: keys [{id, path, frame}]"),
    ("move_keys", "Shift keys in time and value: keys, frames, value"),
    ("scale_keys", "Scale keys around a pivot: keys, pivot, time, value_pivot, value"),
    (
        "edit_key",
        "Change one key: id, path, frame, value?, interp? (stepped, linear, bezier), tangent? (auto, flat, free, broken), in_slope?, out_slope?, in_weight?, out_weight?",
    ),
    ("set_key_shape", "Set interpolation and tangent mode of keys: keys, interp?, tangent?"),
    ("set_extrapolation", "What a curve does outside its keys: id, path, pre?, post? (hold, linear, cycle, cycle_offset, ping_pong)"),
    ("remove_track", "Remove an object's curves: id, path? (all without it)"),
    ("bake_track", "Sample a curve into linear keys: id, path, start?, end?, step"),
    ("simplify_track", "Remove keys a curve does not need: id, path, tolerance"),
    ("euler_filter", "Remove whole-turn and flip jumps from keyed rotations: ids"),
    ("turntable", "Spin objects around an axis over a span, repeating: ids, axis (x, y, z; default y), turns (default 1), start?, end?"),
    ("add_layer", "Add an animation layer on top and make it active: name?, mode? (add, override)"),
    ("remove_layer", "Remove a layer and its curves: layer"),
    ("set_layer", "Change a layer: layer, name?, weight? (0..1), mute?, mode?, solo?, lock?"),
    ("key_layer_weight", "Key a layer's weight: layer, frame?, value?, clear? (removes its weight keys)"),
    ("move_layer", "Move a layer up or down the stack: layer, delta"),
    ("set_attr", "Set a numeric attribute by path without keying it: id, path, value"),
    ("add_shot", "Add a camera-sequencer shot: camera, name?, start? (after the last shot), end? (48 frames on)"),
    ("set_shot", "Change a shot: index, name?, camera?, start?, end?"),
    ("remove_shot", "Remove a shot: index"),
    ("set_path_point", "Move a motion-path point: key the position at frame so the origin is at position [x,y,z] in world space"),
    ("make_clip", "Lift objects' base curves into a motion clip, a strip taking their place: name, ids, start?, end?, keep_keys?"),
    ("add_strip", "Place a motion clip on the timeline: clip, start? (current frame), speed?, cycles?"),
    ("set_strip", "Change a clip strip: index, start?, speed?, cycles?, weight?, blend_in?, blend_out?, mute?"),
    ("remove_strip", "Remove a clip strip: index"),
    ("remove_clip", "Remove a motion clip and its strips: clip"),
    ("paste_keys", "Paste copied keys into the active layer: keys [{id, path, key {t, v, …}}], offset? (frames), to? (another object)"),
    ("set_active_layer", "Choose the layer keys are set and edited in: layer (0 is the base)"),
    ("flatten_layers", "Bake every layer into the base curves and remove the layers: step (default 1)"),
    ("set_time", "Go to a frame: frame"),
    ("set_time_range", "Set the playback range and frame rate: start?, end?, fps?"),
    ("set_auto_key", "Key edits automatically: on"),
    ("set_sound", "Link a sound file to the timeline or change it: path?, start? (frame), gain? (0..2), mute?"),
    ("remove_sound", "Unlink the soundtrack"),
];

impl AnimCommand {
    pub fn label(&self) -> String {
        match self {
            AnimCommand::SetKey { .. } => "Set key",
            AnimCommand::AddShot { .. } => "Add shot",
            AnimCommand::SetShot { .. } => "Shot",
            AnimCommand::RemoveShot { .. } => "Remove shot",
            AnimCommand::SetPathPoint { .. } => "Move path point",
            AnimCommand::MakeClip { .. } => "Make clip",
            AnimCommand::AddStrip { .. } => "Add clip strip",
            AnimCommand::SetStrip { .. } => "Clip strip",
            AnimCommand::RemoveStrip { .. } => "Remove clip strip",
            AnimCommand::RemoveClip { .. } => "Remove clip",
            AnimCommand::KeyTransform { .. } => "Key transform",
            AnimCommand::RemoveKeys { .. } => "Remove keys",
            AnimCommand::MoveKeys { .. } => "Move keys",
            AnimCommand::ScaleKeys { .. } => "Scale keys",
            AnimCommand::EditKey { .. } => "Edit key",
            AnimCommand::SetKeyShape { .. } => "Key interpolation",
            AnimCommand::SetExtrapolation { .. } => "Curve extrapolation",
            AnimCommand::RemoveTrack { .. } => "Remove animation",
            AnimCommand::BakeTrack { .. } => "Bake curve",
            AnimCommand::SimplifyTrack { .. } => "Simplify curve",
            AnimCommand::EulerFilter { .. } => "Euler filter",
            AnimCommand::Turntable { .. } => "Turntable",
            AnimCommand::AddLayer { .. } => "Add animation layer",
            AnimCommand::RemoveLayer { .. } => "Remove animation layer",
            AnimCommand::SetLayer { .. } => "Layer settings",
            AnimCommand::KeyLayerWeight { clear: true, .. } => "Clear layer weight keys",
            AnimCommand::KeyLayerWeight { .. } => "Key layer weight",
            AnimCommand::MoveLayer { .. } => "Move layer",
            AnimCommand::SetAttr { .. } => "Set attribute",
            AnimCommand::PasteKeys { .. } => "Paste keys",
            AnimCommand::SetActiveLayer { .. } => "Active layer",
            AnimCommand::FlattenLayers { .. } => "Flatten layers",
            AnimCommand::SetTime { .. } => "Go to frame",
            AnimCommand::SetTimeRange { .. } => "Time range",
            AnimCommand::SetAutoKey { .. } => "Auto-key",
            AnimCommand::SetSound { path: Some(_), .. } => "Set sound",
            AnimCommand::SetSound { .. } => "Sound settings",
            AnimCommand::RemoveSound => "Remove sound",
            AnimCommand::SetPreviewRange { start: None, end: None } => "Clear preview range",
            AnimCommand::SetPreviewRange { .. } => "Preview range",
            AnimCommand::AddMarker { .. } => "Add marker",
            AnimCommand::EditMarker { frame: Some(_), name: None, color: None, .. } => "Move marker",
            AnimCommand::EditMarker { .. } => "Edit marker",
            AnimCommand::RemoveMarker { .. } => "Remove marker",
            AnimCommand::SnapKeys { .. } => "Snap keys to frames",
        }
        .into()
    }
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn curve_mut<'a>(scene: &'a mut Scene, id: ObjectId, path: &str) -> Result<&'a mut Curve, EngineError> {
    if scene.anim.track(id, path).is_none() {
        return invalid(format!("object {} has no curve on {path:?}", id.0));
    }
    Ok(scene.anim.curve_mut(id, path)?)
}

/// Group key references by track and resolve them to indices; unknown keys are an error.
fn resolve(scene: &Scene, keys: &[KeyRef]) -> Result<Vec<(ObjectId, String, Vec<usize>)>, EngineError> {
    let mut out: Vec<(ObjectId, String, Vec<usize>)> = Vec::new();
    for k in keys {
        let c = scene.anim.curve(k.id, &k.path).ok_or_else(|| EngineError::Invalid(format!("object {} has no curve on {:?}", k.id.0, k.path)))?;
        let i = c.key_at(k.frame).ok_or_else(|| EngineError::Invalid(format!("no key at frame {} on {:?}", k.frame, k.path)))?;
        match out.iter_mut().find(|(id, p, _)| *id == k.id && *p == k.path) {
            Some((_, _, v)) => v.push(i),
            None => out.push((k.id, k.path.clone(), vec![i])),
        }
    }
    Ok(out)
}

/// Apply a scene-changing animation command. The pose is re-evaluated afterwards, so the scene
/// shows the edited curves at the current frame.
pub fn apply(scene: &mut Scene, cmd: &AnimCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let now = scene.anim.frame;
    match cmd {
        AnimCommand::AddShot { .. } | AnimCommand::SetShot { .. } | AnimCommand::RemoveShot { .. } => return crate::shots::apply(scene, cmd, out),
        AnimCommand::MakeClip { .. }
        | AnimCommand::AddStrip { .. }
        | AnimCommand::SetStrip { .. }
        | AnimCommand::RemoveStrip { .. }
        | AnimCommand::RemoveClip { .. } => {
            return crate::clips::apply(scene, cmd, out);
        }
        AnimCommand::SetKey { id, path, frame, value } => {
            if scene.get(*id).is_none() {
                return Err(SceneError::NoObject(*id).into());
            }
            scene.set_key(*id, path, frame.unwrap_or(now), *value)?;
        }
        AnimCommand::SetPathPoint { id, frame, position } => {
            let p = glam::Vec3::from_array(*position);
            if !frame.is_finite() || !p.is_finite() {
                return invalid("a path point needs a finite frame and position");
            }
            let t = scene.transform_at(*id, *frame).ok_or(SceneError::NoObject(*id))?;
            let o = scene.get(*id).ok_or(SceneError::NoObject(*id))?;
            let parent = o.parent.map_or(glam::Mat4::IDENTITY, |q| scene.world_matrix_at(q, *frame));
            let to_parent = parent.inverse();
            // The origin sits at translation + (rotation, scale) applied to minus the pivot.
            let offset = glam::Mat4::from_scale_rotation_translation(t.scale, t.rotation, glam::Vec3::ZERO).transform_point3(-o.pivot);
            let local = to_parent.transform_point3(p) - offset;
            if !to_parent.is_finite() || !local.is_finite() {
                return invalid("the parent has no size on that frame");
            }
            const AXES: [&str; 3] = ["translate.x", "translate.y", "translate.z"];
            // An axis without a curve keeps its value at the other position keys, so only this
            // frame of the path moves.
            let mut times: Vec<f64> = AXES.iter().filter_map(|p| scene.anim.curve(*id, p)).flat_map(|c| c.keys.iter().map(|k| k.t)).collect();
            times.sort_by(f64::total_cmp);
            times.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
            for (i, path) in AXES.iter().enumerate() {
                if scene.anim.curve(*id, path).is_none() {
                    let still = f64::from(t.translation[i]);
                    for at in times.iter().filter(|at| (**at - *frame).abs() > 1e-9) {
                        scene.set_key(*id, path, *at, Some(still))?;
                    }
                }
            }
            for (path, v) in AXES.into_iter().zip(local.to_array()) {
                scene.set_key(*id, path, *frame, Some(f64::from(v)))?;
            }
        }
        AnimCommand::KeyTransform { ids, frame, translate, rotate, scale } => {
            if ids.is_empty() {
                return invalid("nothing to key");
            }
            for id in ids {
                if scene.get(*id).is_none() {
                    return Err(SceneError::NoObject(*id).into());
                }
                for (i, path) in TRANSFORM_PATHS.iter().enumerate() {
                    if [*translate, *rotate, *scale].get(i / 3).copied().unwrap_or(false) {
                        scene.set_key(*id, path, frame.unwrap_or(now), None)?;
                    }
                }
            }
        }
        AnimCommand::RemoveKeys { keys } => {
            for (id, path, mut idx) in resolve(scene, keys)? {
                idx.sort_unstable();
                idx.dedup();
                let c = curve_mut(scene, id, &path)?;
                for i in idx.into_iter().rev() {
                    c.remove(i);
                }
            }
            scene.anim.prune();
        }
        AnimCommand::MoveKeys { keys, frames, value } => {
            if !frames.is_finite() || !value.is_finite() {
                return invalid("a move needs finite numbers");
            }
            for (id, path, idx) in resolve(scene, keys)? {
                curve_mut(scene, id, &path)?.move_keys(&idx, *frames, *value);
            }
        }
        AnimCommand::SnapKeys { keys } => {
            for (id, path, idx) in resolve(scene, keys)? {
                curve_mut(scene, id, &path)?.snap_keys(&idx);
            }
        }
        AnimCommand::ScaleKeys { keys, pivot, time, value_pivot, value } => {
            if ![*pivot, *time, *value_pivot, *value].iter().all(|v| v.is_finite()) || time.abs() < 1e-6 {
                return invalid("a scale needs finite numbers and a time factor that is not zero");
            }
            for (id, path, idx) in resolve(scene, keys)? {
                curve_mut(scene, id, &path)?.scale_keys(&idx, *pivot, *time, *value_pivot, *value);
            }
        }
        AnimCommand::EditKey { key, value, interp, tangent, in_slope, out_slope, in_weight, out_weight } => {
            let numbers = [value, in_slope, out_slope, in_weight, out_weight];
            if numbers.iter().any(|n| n.is_some_and(|v| !v.is_finite())) {
                return invalid("a key needs finite numbers");
            }
            let c = curve_mut(scene, key.id, &key.path)?;
            let i = c.key_at(key.frame).ok_or_else(|| EngineError::Invalid(format!("no key at frame {}", key.frame)))?;
            let Some(k) = c.keys.get_mut(i) else { return invalid("no such key") };
            if let Some(v) = value {
                k.v = *v;
            }
            if let Some(i) = interp {
                k.interp = *i;
            }
            // Giving a slope by hand makes the tangent the user's, unless a mode is named too.
            match (tangent, in_slope, out_slope) {
                (Some(t), _, _) => k.tangent = *t,
                (None, Some(_), Some(_)) => k.tangent = Tangent::Broken,
                (None, Some(_), None) | (None, None, Some(_)) if !matches!(k.tangent, Tangent::Broken) => k.tangent = Tangent::Free,
                _ => {}
            }
            if let Some(s) = out_slope {
                k.out_slope = *s;
            }
            if let Some(s) = in_slope {
                k.in_slope = *s;
                if k.tangent == Tangent::Free && out_slope.is_none() {
                    k.out_slope = *s;
                }
            }
            if let Some(w) = in_weight {
                k.in_weight = w.clamp(0.0, 1.0);
            }
            if let Some(w) = out_weight {
                k.out_weight = w.clamp(0.0, 1.0);
            }
            c.retangent();
        }
        AnimCommand::SetKeyShape { keys, interp, tangent } => {
            for (id, path, idx) in resolve(scene, keys)? {
                let c = curve_mut(scene, id, &path)?;
                for i in idx {
                    if let Some(k) = c.keys.get_mut(i) {
                        k.interp = interp.unwrap_or(k.interp);
                        k.tangent = tangent.unwrap_or(k.tangent);
                    }
                }
                c.retangent();
            }
        }
        AnimCommand::SetExtrapolation { id, path, pre, post } => {
            let c = curve_mut(scene, *id, path)?;
            c.pre = pre.unwrap_or(c.pre);
            c.post = post.unwrap_or(c.post);
        }
        AnimCommand::RemoveTrack { id, path } => match path {
            Some(p) => {
                if !scene.anim.remove_track(*id, p) {
                    return invalid(format!("object {} has no curve on {p:?}", id.0));
                }
            }
            None => {
                if !scene.anim.remove_object_tracks(*id) {
                    return invalid(format!("object {} has no curves in the active layer", id.0));
                }
            }
        },
        AnimCommand::BakeTrack { id, path, start, end, step } => {
            let (a, b) = (start.unwrap_or(scene.anim.time.start), end.unwrap_or(scene.anim.time.end));
            if !(a.is_finite() && b.is_finite() && step.is_finite()) || b < a || *step <= 0.0 {
                return invalid("bake needs start <= end and a positive step");
            }
            if (b - a) / step > 1_000_000.0 {
                return invalid("too many samples");
            }
            curve_mut(scene, *id, path)?.bake(clamp_frame(a), clamp_frame(b), *step);
        }
        AnimCommand::SimplifyTrack { id, path, tolerance } => {
            let removed = curve_mut(scene, *id, path)?.simplify(*tolerance);
            out.warnings.push(format!("{removed} keys removed"));
        }
        AnimCommand::EulerFilter { ids } => {
            if ids.is_empty() {
                return invalid("nothing to filter");
            }
            let mut changed = 0;
            for id in ids {
                if scene.get(*id).is_none() {
                    return Err(SceneError::NoObject(*id).into());
                }
                let take = |scene: &Scene, p: &str| scene.anim.curve(*id, p).cloned().unwrap_or_default();
                let (mut x, mut y, mut z) = (take(scene, "rotate.x"), take(scene, "rotate.y"), take(scene, "rotate.z"));
                let n = modelcraft_anim::euler::euler_filter(&mut x, &mut y, &mut z);
                if n > 0 {
                    for (p, c) in [("rotate.x", x), ("rotate.y", y), ("rotate.z", z)] {
                        if !c.is_empty() {
                            *scene.anim.curve_mut(*id, p)? = c;
                        }
                    }
                }
                changed += n;
            }
            out.warnings.push(format!("{changed} keys changed"));
        }
        AnimCommand::Turntable { ids, axis, turns, start, end } => {
            let (a, b) = (start.unwrap_or(scene.anim.time.start), end.unwrap_or(scene.anim.time.end));
            if !["x", "y", "z"].contains(&axis.as_str()) {
                return invalid("the axis is x, y or z");
            }
            if !(a.is_finite() && b.is_finite() && turns.is_finite()) || b <= a || turns.abs() > 10_000.0 || ids.is_empty() {
                return invalid("a turntable needs objects, start < end and a finite number of turns");
            }
            let spin = ["x", "y", "z"].iter().position(|x| *x == axis).unwrap_or(1);
            let paths = ["rotate.x", "rotate.y", "rotate.z"];
            for id in ids {
                // The rotation at the start, as the Euler triple whose other two angles are
                // smallest, so that raising the spin angle turns the object the same way whatever
                // triple the rotation happened to be read back as.
                let t = scene.transform_at(*id, a).ok_or(SceneError::NoObject(*id))?;
                let e = t.euler_degrees().to_array().map(f64::from);
                let from = modelcraft_scene::anim::plain_euler(e, spin);
                for (p, v) in paths.iter().zip(from) {
                    scene.anim.remove_track(*id, p);
                    scene.set_key(*id, p, clamp_frame(a), Some(v))?;
                }
                let path = paths.get(spin).copied().unwrap_or("rotate.y");
                scene.set_key(*id, path, clamp_frame(b), Some(from.get(spin).copied().unwrap_or(0.0) + 360.0 * turns))?;
                let c = scene.anim.curve_mut(*id, path)?;
                for k in &mut c.keys {
                    k.interp = Interp::Linear;
                }
                c.pre = Extrapolation::CycleOffset;
                c.post = Extrapolation::CycleOffset;
                c.retangent();
            }
        }
        AnimCommand::AddLayer { name, mode } => {
            let id = scene.anim.add_layer(name.as_deref().unwrap_or(""), *mode)?;
            scene.anim.set_active_layer(id);
        }
        AnimCommand::RemoveLayer { layer } => {
            if !scene.anim.remove_layer(*layer) {
                return invalid(format!("no animation layer {layer}"));
            }
        }
        AnimCommand::KeyLayerWeight { layer, frame, value, clear } => {
            let at = frame.unwrap_or(scene.anim.frame);
            if !at.is_finite() || value.is_some_and(|v| !v.is_finite()) {
                return invalid("a key needs a finite frame and value");
            }
            let l = scene.anim.layer_mut(*layer).ok_or_else(|| EngineError::Invalid(format!("no animation layer {layer}")))?;
            if *clear {
                l.weight_curve = None;
            } else {
                let v = value.unwrap_or_else(|| l.weight_at(at)).clamp(0.0, 1.0);
                let curve = l.weight_curve.get_or_insert_with(|| std::sync::Arc::new(Curve::new()));
                std::sync::Arc::make_mut(curve).set_key(at, v).ok_or_else(|| EngineError::Invalid("the curve is full".into()))?;
            }
        }
        AnimCommand::PasteKeys { keys, offset, to } => {
            if keys.is_empty() || keys.len() > MAX_PASTE {
                return invalid(format!("a paste holds 1 to {MAX_PASTE} keys"));
            }
            if !offset.is_finite() {
                return invalid("the offset is a number of frames");
            }
            let (mut pasted, mut skipped) = (0, 0);
            for k in keys {
                let target = to.unwrap_or(k.id);
                let frame = k.key.t + offset;
                if scene.attr(target, &k.path).is_none() || !frame.is_finite() || !k.key.v.is_finite() {
                    skipped += 1;
                    continue;
                }
                // Through `set_key` first: it keeps the three angles of a rotation together and
                // gives a layer its base key; then the copied key's own shape goes in.
                scene.set_key(target, &k.path, frame, Some(k.key.v))?;
                let mut key = k.key;
                key.t = frame;
                scene.anim.curve_mut(target, &k.path)?.insert(key).ok_or_else(|| EngineError::Invalid("the curve is full".into()))?;
                pasted += 1;
            }
            if pasted == 0 {
                return invalid("none of the copied attributes exist on the target");
            }
            out.warnings.push(if skipped == 0 { format!("{pasted} keys pasted") } else { format!("{pasted} keys pasted, {skipped} skipped") });
        }
        AnimCommand::SetAttr { id, path, value } => {
            if scene.get(*id).is_none() {
                return Err(modelcraft_scene::SceneError::NoObject(*id).into());
            }
            scene.set_attr(*id, path, *value)?;
            // Not keyed: on an animated attribute it lasts until the frame changes.
            return Ok(());
        }
        AnimCommand::MoveLayer { layer, delta } => {
            if scene.anim.layer(*layer).is_none() {
                return invalid(format!("no animation layer {layer}"));
            }
            if !scene.anim.move_layer(*layer, *delta) {
                out.warnings.push("the layer is already at the end of the stack".into());
            }
        }
        AnimCommand::SetLayer { layer, name, weight, mute, mode, solo, lock } => {
            if weight.is_some_and(|w| !w.is_finite()) {
                return invalid("a weight is a number from 0 to 1");
            }
            let l = scene.anim.layer_mut(*layer).ok_or_else(|| EngineError::Invalid(format!("no animation layer {layer}")))?;
            if let Some(n) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                l.name = n.chars().take(128).collect();
            }
            l.weight = weight.map_or(l.weight, |w| w.clamp(0.0, 1.0));
            l.mute = mute.unwrap_or(l.mute);
            l.mode = mode.unwrap_or(l.mode);
            l.solo = solo.unwrap_or(l.solo);
            l.lock = lock.unwrap_or(l.lock);
        }
        AnimCommand::SetActiveLayer { layer } => {
            if !scene.anim.set_active_layer(*layer) {
                return invalid(format!("no animation layer {layer}"));
            }
        }
        AnimCommand::FlattenLayers { step } => {
            if !step.is_finite() || *step <= 0.0 {
                return invalid("the step must be positive");
            }
            if scene.anim.layers().is_empty() {
                return invalid("there are no layers to flatten");
            }
            let mut baked: Vec<(ObjectId, String, Curve)> = Vec::new();
            for (id, path) in scene.anim.animated() {
                let tracks: Vec<_> = scene.anim.tracks().iter().filter(|t| t.target == id && t.path == path).collect();
                if tracks.iter().all(|t| t.layer == BASE_LAYER) {
                    continue;
                }
                let span = tracks
                    .iter()
                    .filter_map(|t| t.curve.time_range())
                    .fold(None, |r: Option<(f64, f64)>, (a, b)| Some(r.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b)))));
                let Some((a, b)) = span else { continue };
                if (b - a) / step > 1_000_000.0 {
                    return invalid("too many samples");
                }
                let n = ((b - a) / step).ceil() as usize;
                let mut c = Curve::new();
                for i in 0..=n {
                    let t = (a + i as f64 * step).min(b);
                    if let Some(v) = scene.anim.value_at(id, path, t) {
                        c.keys.push(modelcraft_anim::Key::new(t, v).with_interp(Interp::Linear));
                    }
                }
                c.sanitize();
                baked.push((id, path.to_string(), c));
            }
            let layers: Vec<u32> = scene.anim.layers().iter().map(|l| l.id).collect();
            for l in layers {
                scene.anim.remove_layer(l);
            }
            scene.anim.set_active_layer(BASE_LAYER);
            for (id, path, c) in baked {
                *scene.anim.curve_mut(id, &path)? = c;
            }
        }
        AnimCommand::SetTimeRange { start, end, fps } => {
            let mut t = scene.anim.time;
            t.start = start.unwrap_or(t.start);
            t.end = end.unwrap_or(t.end);
            t.fps = fps.unwrap_or(t.fps);
            if ![t.start, t.end, t.fps].iter().all(|v| v.is_finite()) || t.end < t.start || t.fps <= 0.0 {
                return invalid("the range needs start <= end and a positive frame rate");
            }
            scene.anim.time = t.sanitized();
        }
        AnimCommand::SetAutoKey { on } => scene.anim.auto_key = *on,
        AnimCommand::SetSound { path, start, gain, mute } => {
            if start.is_some_and(|s| !s.is_finite()) || gain.is_some_and(|g| !g.is_finite()) {
                return invalid("the sound's start and gain are numbers");
            }
            let mut s = match (scene.anim.sound.clone(), path) {
                (Some(mut s), Some(p)) => {
                    s.path = p.clone();
                    s
                }
                (None, Some(p)) => modelcraft_scene::sound::SoundTrack::new(p),
                (Some(s), None) => s,
                (None, None) => return invalid("link a sound file first (path)"),
            };
            s.start = start.unwrap_or(s.start);
            s.gain = gain.unwrap_or(s.gain);
            s.mute = mute.unwrap_or(s.mute);
            if !s.sanitize() {
                return invalid("a sound needs a file path");
            }
            scene.anim.sound = Some(s);
        }
        AnimCommand::RemoveSound => {
            if scene.anim.sound.take().is_none() {
                return invalid("there is no sound to remove");
            }
        }
        AnimCommand::SetPreviewRange { start, end } => {
            if start.is_some_and(|s| !s.is_finite()) || end.is_some_and(|e| !e.is_finite()) {
                return invalid("the preview range needs frame numbers");
            }
            scene.anim.preview = match (start, end) {
                (None, None) => None,
                _ => {
                    let (time, old) = (scene.anim.time, scene.anim.preview);
                    let s = start.or(old.map(|p| p.start)).unwrap_or(time.start);
                    let e = end.or(old.map(|p| p.end)).unwrap_or(time.end);
                    // Setting one end past the other moves the other end with it.
                    let (s, e) = match (*start, *end) {
                        (Some(s), None) => (s, e.max(s)),
                        (None, Some(e)) => (s.min(e), e),
                        _ => (s, e),
                    };
                    modelcraft_scene::markers::PreviewRange::new(s, e)
                }
            };
        }
        AnimCommand::AddMarker { frame, name, color } => {
            let at = frame.unwrap_or(scene.anim.frame);
            scene.anim.markers.add(at, name, *color).map_err(|e| EngineError::Invalid(e.to_string()))?;
        }
        AnimCommand::EditMarker { id, frame, name, color } => {
            scene.anim.markers.edit(*id, *frame, name.as_deref(), *color).map_err(|e| EngineError::Invalid(e.to_string()))?;
        }
        AnimCommand::RemoveMarker { id } => {
            scene.anim.markers.remove(*id).map_err(|e| EngineError::Invalid(e.to_string()))?;
        }
        AnimCommand::SetTime { .. } => return invalid("not a scene command"),
    }
    scene.apply_animation();
    Ok(())
}

/// The frame a key reference names, snapped to the key that is there.
pub fn key_ref(id: ObjectId, path: &str, frame: f64) -> KeyRef {
    KeyRef { id, path: path.to_string(), frame }
}

/// True when two frames name the same key.
pub fn same_frame(a: f64, b: f64) -> bool {
    (a - b).abs() < TIME_EPSILON
}
