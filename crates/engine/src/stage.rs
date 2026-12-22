//! The `stage` command: light and camera objects, and the camera renders look through
//! ([`modelcraft_scene::stage`]).
//!
//! `{"cmd":"stage","op":"add_light","kind":"spot"}`, `{"cmd":"stage","op":"set_camera","id":4,"camera":{"focal_length":85}}`

use glam::{Quat, Vec3};
use modelcraft_scene::stage::{CameraData, LightData, LightKind, LinkMode, RenderConfig};
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError};

// The render settings are the largest variant by far; a command is made once per edit and moved
// into the undo history, so boxing them would only add noise to every caller.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StageCommand {
    /// Add a light (`point`, `spot`, `area`, `sun`, `dome`), at `transform` or where that kind
    /// starts.
    AddLight {
        kind: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default)]
        transform: Option<Transform>,
    },
    /// Change a light's settings.
    SetLight { id: ObjectId, light: LightData },
    /// Light linking: which objects a light reaches (`all`, `include` or `exclude` the listed
    /// objects).
    LinkLight {
        id: ObjectId,
        mode: String,
        #[serde(default)]
        objects: Vec<ObjectId>,
    },
    /// Put a light in a light group (empty: none).
    SetLightGroup { id: ObjectId, group: String },
    /// Add a camera, at `transform` or in front of the origin looking at it.
    AddCamera {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default)]
        transform: Option<Transform>,
    },
    /// Change a camera's lens, film, clipping and focus.
    SetCamera { id: ObjectId, camera: CameraData },
    /// Focus a camera (the render camera when `id` is left out) on a world `point` or on an
    /// `object`'s origin: its focus distance becomes the distance to it along the camera's view
    /// axis. One undo step; auto-key keys the focus distance like any other edit.
    SetFocus {
        #[serde(default)]
        id: Option<ObjectId>,
        #[serde(default)]
        point: Option<[f32; 3]>,
        #[serde(default)]
        object: Option<ObjectId>,
    },
    /// Choose the camera renders look through (`null`: the active viewport's view).
    SetRenderCamera {
        #[serde(default)]
        id: Option<ObjectId>,
    },
    /// Change what renders of the project use: size, frames, format, passes, region, quality.
    SetRenderSettings { config: RenderConfig },
    /// Keep a viewport camera under a name (replacing a saved view of that name).
    SaveView { view: modelcraft_scene::views::SavedView },
    /// Forget the saved view of this name.
    RemoveView { name: String },
}

impl StageCommand {
    pub fn label(&self) -> String {
        match self {
            StageCommand::AddLight { kind, .. } => return format!("Add {kind} light"),
            StageCommand::SetLight { .. } => "Light settings",
            StageCommand::LinkLight { .. } => "Light linking",
            StageCommand::SetLightGroup { .. } => "Light group",
            StageCommand::AddCamera { .. } => "Add camera",
            StageCommand::SetCamera { .. } => "Camera settings",
            StageCommand::SetFocus { .. } => "Set focus",
            StageCommand::SetRenderCamera { .. } => "Render camera",
            StageCommand::SetRenderSettings { .. } => "Render settings",
            StageCommand::SaveView { .. } => "Save view",
            StageCommand::RemoveView { .. } => "Remove saved view",
        }
        .into()
    }

    /// The objects the command changes, to check them for protection.
    pub(crate) fn targets(&self) -> Vec<ObjectId> {
        match self {
            StageCommand::SetLight { id, .. }
            | StageCommand::LinkLight { id, .. }
            | StageCommand::SetLightGroup { id, .. }
            | StageCommand::SetCamera { id, .. } => vec![*id],
            StageCommand::SetFocus { id: Some(id), .. } => vec![*id],
            _ => vec![],
        }
    }
}

/// Where a new light or camera starts: lamps above the origin shining down, the sun slanted, the
/// camera back and up looking at the origin.
pub fn default_light_transform(kind: LightKind) -> Transform {
    let down = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    match kind {
        LightKind::Point => Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..Transform::default() },
        LightKind::Spot | LightKind::Area => Transform { translation: Vec3::new(0.0, 3.0, 0.0), rotation: down, ..Transform::default() },
        // A physical sky's sun comes from where its arrow points away from: slanted like the sun.
        LightKind::Sun | LightKind::Sky => {
            Transform { translation: Vec3::new(0.0, 10.0, 0.0), rotation: Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-1.0), ..Transform::default() }
        }
        LightKind::Dome => Transform::default(),
    }
}

pub fn default_camera_transform() -> Transform {
    let eye = Vec3::new(0.0, 1.5, 6.0);
    // Looking down -Z at the origin: turn about X by the angle the eye sits above it.
    let pitch = -(eye.y / eye.z).atan();
    Transform { translation: eye, rotation: Quat::from_rotation_x(pitch), ..Transform::default() }
}

/// The focus distance that puts `point` in focus for camera `id`: its distance along the camera's
/// view axis. `None` for a point behind the camera (or too close to focus on), or no camera.
pub fn focus_distance_to(scene: &modelcraft_scene::Scene, id: ObjectId, point: Vec3) -> Option<f32> {
    let (p, _) = scene.camera_view(id)?;
    let d = (point - p.eye).dot(p.forward.normalize_or_zero());
    (point.is_finite() && d.is_finite() && d >= 1e-3).then_some(d.min(1e6))
}

fn scene_name(doc: &Document, name: &Option<String>, fallback: &str) -> String {
    let base = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(fallback);
    doc.scene.unique_name(base)
}

pub fn apply(doc: &mut Document, cmd: &StageCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        StageCommand::AddLight { kind, name, parent, transform } => {
            let kind = LightKind::from_id(kind).ok_or_else(|| EngineError::Invalid(format!("no light kind {kind:?}: point, spot, area, sun or dome")))?;
            let name = scene_name(doc, name, kind.title());
            let id = doc.scene.add(name, ObjectKind::Light { light: LightData::of(kind) }, *parent)?;
            doc.scene.edit(id)?.transform = transform.unwrap_or_else(|| default_light_transform(kind)).sanitized();
            out.created.push(id);
        }
        StageCommand::SetLight { id, light } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Light { light: slot } => *slot = light.sanitized(),
            _ => return Err(EngineError::Invalid("that object is not a light".into())),
        },
        StageCommand::LinkLight { id, mode, objects } => {
            let mode = LinkMode::from_id(mode).ok_or_else(|| EngineError::Invalid(format!("no link mode {mode:?}: all, include or exclude")))?;
            if let Some(missing) = objects.iter().find(|o| doc.scene.get(**o).is_none()) {
                return Err(EngineError::Invalid(format!("there is no object {}", missing.0)));
            }
            match &mut doc.scene.edit(*id)?.kind {
                ObjectKind::Light { light } => {
                    light.link = mode;
                    light.link_objects = if mode == LinkMode::All { Vec::new() } else { objects.iter().copied().filter(|o| o != id).collect() };
                    *light = light.sanitized();
                }
                _ => return Err(EngineError::Invalid("that object is not a light".into())),
            }
        }
        StageCommand::SetLightGroup { id, group } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Light { light } => light.group = modelcraft_scene::stage::group_name(group),
            _ => return Err(EngineError::Invalid("that object is not a light".into())),
        },
        StageCommand::AddCamera { name, parent, transform } => {
            let name = scene_name(doc, name, "Camera");
            let id = doc.scene.add(name, ObjectKind::Camera { camera: CameraData::default() }, *parent)?;
            doc.scene.edit(id)?.transform = transform.unwrap_or_else(default_camera_transform).sanitized();
            out.created.push(id);
        }
        StageCommand::SetCamera { id, camera } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Camera { camera: slot } => *slot = camera.sanitized(),
            _ => return Err(EngineError::Invalid("that object is not a camera".into())),
        },
        StageCommand::SetFocus { id, point, object } => {
            let cam = id.or(doc.scene.render.camera).ok_or_else(|| EngineError::Invalid("name a camera: the project has no render camera".into()))?;
            if doc.scene.camera_data(cam).is_none() {
                return Err(EngineError::Invalid("only a camera object has a focus".into()));
            }
            let target = match (point, object) {
                (Some(p), None) => Vec3::from_array(*p),
                (None, Some(o)) => {
                    if doc.scene.get(*o).is_none() {
                        return Err(EngineError::Invalid(format!("no object {}", o.0)));
                    }
                    doc.scene.world_matrix(*o).transform_point3(Vec3::ZERO)
                }
                _ => return Err(EngineError::Invalid("focus on either a point or an object".into())),
            };
            let distance = focus_distance_to(&doc.scene, cam, target)
                .ok_or_else(|| EngineError::Invalid("that point is behind the camera or too close to focus on".into()))?;
            match &mut doc.scene.edit(cam)?.kind {
                ObjectKind::Camera { camera } => {
                    camera.focus_distance = distance;
                    *camera = camera.sanitized();
                }
                _ => return Err(EngineError::Invalid("only a camera object has a focus".into())),
            }
        }
        StageCommand::SetRenderCamera { id } => {
            if let Some(id) = id
                && doc.scene.camera_data(*id).is_none()
            {
                return Err(EngineError::Invalid("renders can only look through a camera object".into()));
            }
            doc.scene.render.camera = *id;
        }
        StageCommand::SetRenderSettings { config } => {
            // The camera is chosen by its own command, so a settings change cannot name a missing one.
            let mut config = config.sanitized();
            config.camera = config.camera.filter(|c| doc.scene.camera_data(*c).is_some());
            doc.scene.render = config;
        }
        StageCommand::SaveView { view } => modelcraft_scene::views::save(&mut doc.scene.views, view).map_err(EngineError::Invalid)?,
        StageCommand::RemoveView { name } => {
            let before = doc.scene.views.len();
            doc.scene.views.retain(|v| v.name != *name);
            if doc.scene.views.len() == before {
                return Err(EngineError::Invalid(format!("no saved view called {name:?}")));
            }
        }
    }
    Ok(())
}

/// Refuse an edit of a locked light or camera.
pub fn check_unlocked(doc: &Document, cmd: &StageCommand) -> Result<(), EngineError> {
    for id in cmd.targets() {
        if doc.scene.is_locked(id) {
            let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
            return Err(EngineError::Invalid(format!("{name} is locked; unlock it first")));
        }
    }
    Ok(())
}

pub const COMMANDS: &[(&str, &str)] = &[
    ("add_light", "Add a light: kind (point, spot, area, sun, dome), name?, parent?, transform?; it shines along its own -Z"),
    (
        "set_light",
        "Change a light: id, light {kind, color [r,g,b], intensity, size, height, spread, softness, image?, shape (rectangle, disk, sphere; area lights), link (all, include, exclude), link_objects [ids], group}",
    ),
    ("link_light", "Light linking: id, mode (all, include, exclude), objects [ids]: the light reaches only, or all but, the listed objects"),
    ("set_light_group", "Put a light in a light group (its own picture in an EXR with the light_groups pass): id, group (empty: none)"),
    ("add_camera", "Add a camera looking along its own -Z: name?, parent?, transform?"),
    (
        "set_camera",
        "Change a camera: id, camera {focal_length (mm), sensor_width, sensor_height, near, far, focus_distance, f_stop (0: no blur), orthographic, ortho_height, blades (0 round, 3-16), blade_rotation (degrees), distortion (-0.5..0.5, + barrel), white_balance (kelvin, 6500 neutral)}",
    ),
    (
        "set_focus",
        "Focus a camera on a world point or an object's origin (its focus distance becomes the distance along its view axis): id? (default the render camera), point [x,y,z] | object",
    ),
    ("set_render_camera", "Choose the camera renders look through: id? (none: the viewport's view)"),
    (
        "set_render_settings",
        "Change the project's render settings: config {camera?, width, height, samples, bounces, lobe_bounces [diffuse, glossy, transmission], clamp (0 none), frame_start, frame_end, frame_step, format (png, exr), exr_half (16-bit colour layers), exr_parts (one part per layer), passes [albedo, normal, depth, motion, variance], region? [left, top, right, bottom], denoise, exposure, view (standard, rec709, p3, film, aces), working_space (rec709, acescg or a colour config space), colour_config (a TOML file, \"\" none), config_view (a view of the colour config, \"\" none), look (a .cube file, \"\" none), output, adaptive (stop quiet pixels early), noise_threshold (relative error, 0.0001 to 1), min_samples, time_limit (seconds, 0 none), buckets (render tile by tile), bucket_size (16 to 4096 pixels), bucket_order (spiral, rows), shutter (motion blur, fraction of a frame, 0 off, up to 1), shutter_offset (centred, opening)}",
    ),
    ("save_view", "Keep a viewport camera under a name, replacing one of that name: view {name, target [x,y,z], yaw, pitch, distance, fov_y, orthographic}"),
    ("remove_view", "Forget a saved view: name"),
];
