//! The ModelCraft engine: a [`Document`] (scene, evaluator, undo history, crash journal and the
//! active sculpt session) changed only through [`Command`]s.
//!
//! Every action of the app, the CLI and the agent channel is a [`Command`]: plain serializable
//! data. That gives three things at once: an unlimited undo history (bounded by a memory budget,
//! oldest entries dropped first), a journal that can rebuild the document after a crash, and
//! scriptability (the CLI and the JSON-lines control channel send the same commands).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod abc_anim;
#[cfg(test)]
mod abc_tests;
pub mod anim;
pub mod attr_graph;
#[cfg(test)]
mod bool_faces_tests;
pub mod character;
pub mod clips;
pub mod clone_dynamics;
mod command;
mod constraints;
pub mod control;
pub mod corrective;
pub mod deformer_weights;
mod deformers;
mod document;
#[cfg(test)]
mod extrude_path_tests;
pub mod face;
mod groups;
pub mod hair;
mod hair_import;
#[cfg(test)]
mod hair_import_tests;
pub mod ik_options;
mod layers;
pub mod links;
pub mod live_bool;
pub mod live_link;
pub mod motion;
pub mod muscle;
pub mod organize;
pub mod parts;
pub mod path_follow;
pub mod pose;
pub mod procedural;
#[cfg(test)]
mod projection_paint_tests;
pub mod quad_remesh;
#[cfg(test)]
mod quad_remesh_tests;
mod reconstruct;
pub mod record;
#[cfg(test)]
mod record_tests;
pub mod retarget;
pub mod retopo;
pub mod rig;
pub mod sculpt_deform;
pub mod sculpt_insert;
pub mod shots;
pub mod sim;
pub mod sim_bake;
mod sim_gas;
mod sim_keys;
mod sim_water;
pub mod spline;
mod spline_bool;
pub mod stage;
pub mod surface_materials;
pub mod template;
pub mod texture_paint;
#[cfg(test)]
mod texture_paint_tests;
pub mod trace;
mod undo;
mod usd_refs;
#[cfg(test)]
mod usd_refs_tests;
pub mod variants;
pub mod volume;
#[cfg(test)]
mod volume_tests;

pub use anim::{AnimCommand, KeyRef, PastedKey};
pub use command::{COMMANDS, Command, DetailOp, MAX_BATCH, MAX_BATCH_DEPTH, MaskOp, MorphOp, Outcome, ShapeOp};
pub use document::{DEFAULT_HISTORY_MAX_BYTES, Document, EngineError, SculptSession};
pub use groups::{GroupOp, RegionAction, VisibilityOp};
pub use hair::{HairCommand, HairExportFormat, HairExportWhat, MapEdit, MapKind};
pub use layers::{MAX_SHAPE_LAYERS, MAX_SHAPE_NAME};
pub use links::LinkCommand;
pub use live_bool::LiveBoolCommand;
pub use organize::OrganizeCommand;
pub use parts::PartsCommand;
pub use pose::PoseCommand;
pub use procedural::ProceduralCommand;
pub use quad_remesh::QuadRemeshJob;
pub use record::{MAX_RECORDED_COMMANDS, Recorded, RecordedCommand, Recorder};
pub use retopo::RetopoCommand;
pub use rig::{BindMethod, RigCommand, WeightOp};
pub use sim::SimCommand;
pub use sim_bake::{BakeJob, BakeResult};
pub use spline::SplineCommand;
pub use stage::StageCommand;
pub use surface_materials::SurfaceMaterialCommand;
pub use texture_paint::TexturePaintCommand;
pub use undo::{UndoEntry, UndoStack};
pub use variants::VariantCommand;
pub use volume::VolumeCommand;

pub use modelcraft_anim as animation;
pub use modelcraft_clone as clone;
pub use modelcraft_field as field;
pub use modelcraft_formats as formats;
pub use modelcraft_mesh as mesh;
pub use modelcraft_ops as ops;
pub use modelcraft_scene as scene;
pub use modelcraft_sculpt as sculpt;
pub use modelcraft_sim as simulation;
pub use modelcraft_spline as curves;
pub use modelcraft_text as text;
pub use modelcraft_uv as uv;
pub use modelcraft_uvpack as uvpack;

#[cfg(test)]
mod abc_cache_tests;
#[cfg(test)]
mod anim_tests;
#[cfg(test)]
mod attr_graph_tests;
#[cfg(test)]
mod bake_mesh_tests;
#[cfg(test)]
mod cage_tests;
#[cfg(test)]
mod character_tests;
#[cfg(test)]
mod clips_tests;
#[cfg(test)]
mod clone_dynamics_tests;
#[cfg(test)]
mod clone_source_tests;
#[cfg(test)]
mod collide_wrap_tests;
#[cfg(test)]
mod constraint_tests;
#[cfg(test)]
mod copy_weights_tests;
#[cfg(test)]
mod corrective_tests;
#[cfg(test)]
mod deformer_tests;
#[cfg(test)]
mod deformer_weights_tests;
#[cfg(test)]
mod displacement_tests;
#[cfg(test)]
mod face_tests;
#[cfg(test)]
mod field_time_tests;
#[cfg(test)]
mod formats_tests;
#[cfg(test)]
mod gltf_tests;
#[cfg(test)]
mod group_deformer_tests;
#[cfg(test)]
mod groups_tests;
#[cfg(test)]
mod hair_geo_tests;
#[cfg(test)]
mod hair_tests;
#[cfg(test)]
mod history_frame_tests;
#[cfg(test)]
mod ik_options_tests;
#[cfg(test)]
mod implicit_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod live_bool_tests;
#[cfg(test)]
mod live_detail_tests;
#[cfg(test)]
mod map_settings_tests;
#[cfg(test)]
mod morph_tests;
#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod muscle_tests;
#[cfg(test)]
mod nurbs_curve_tests;
#[cfg(test)]
mod nurbs_object_tests;
#[cfg(test)]
mod organize_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod parts_tests;
#[cfg(test)]
mod path_follow_tests;
#[cfg(test)]
mod path_point_tests;
#[cfg(test)]
mod picture_effector_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod pose_tests;
#[cfg(test)]
mod procedural_tests;
#[cfg(test)]
mod reconstruct_tests;
#[cfg(test)]
mod retarget_tests;
#[cfg(test)]
mod retopo_tests;
#[cfg(test)]
mod rig_tests;
#[cfg(test)]
mod sculpt_insert_tests;
#[cfg(test)]
mod shots_tests;
#[cfg(test)]
mod sim_cloth_tests;
#[cfg(test)]
mod sim_force_tests;
#[cfg(test)]
mod sim_gas_tests;
#[cfg(test)]
mod sim_grab_tests;
#[cfg(test)]
mod sim_keys_tests;
#[cfg(test)]
mod sim_liquid_tests;
#[cfg(test)]
mod sim_particle_attr_tests;
#[cfg(test)]
mod sim_particle_tests;
#[cfg(test)]
mod sim_pins_tests;
#[cfg(test)]
mod sim_push_tests;
#[cfg(test)]
mod sim_rigid_tests;
#[cfg(test)]
mod sim_rope_tests;
#[cfg(test)]
mod sim_smoke_tests;
#[cfg(test)]
mod sim_soft_tests;
#[cfg(test)]
mod sim_tear_tests;
#[cfg(test)]
mod sim_tests;
#[cfg(test)]
mod sim_water_tests;
#[cfg(test)]
mod sound_tests;
#[cfg(test)]
mod spline_bool_tests;
#[cfg(test)]
mod spline_explode_tests;
#[cfg(test)]
mod spline_tests;
#[cfg(test)]
mod stage_tests;
#[cfg(test)]
mod stamp_tests;
#[cfg(test)]
mod surface_materials_tests;
#[cfg(test)]
mod template_tests;
#[cfg(test)]
mod text_outline_tests;
#[cfg(test)]
mod text_pieces_tests;
#[cfg(test)]
mod text_tests;
#[cfg(test)]
mod topo_sym_tests;
#[cfg(test)]
mod trace_tests;
#[cfg(test)]
mod tree_place_tests;
#[cfg(test)]
mod uv_udim_tests;
#[cfg(test)]
mod variants_tests;
#[cfg(test)]
mod wind_melt_tests;
#[cfg(test)]
mod wire_tests;
#[cfg(test)]
mod wireframe_tests;
