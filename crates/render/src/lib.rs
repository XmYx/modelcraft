//! The viewport renderer.
//!
//! - [`camera`]: an orbit camera with perspective and orthographic views, screen↔world rays.
//! - [`buffers`]: CPU-side vertex data for meshes (with auto-smoothed corner normals), sculpt
//!   meshes (shared vertices, chunked updates), wireframes, the grid and overlays. Pure data,
//!   tested without a GPU.
//! - [`gpu`]: the wgpu draw path (offscreen colour + depth with 4× MSAA, resolved to a texture
//!   the UI shows). It follows RFC-0022's rules ahead of the shared GPU crates: capabilities come
//!   from the created device, a device that cannot be created means "no GPU" (the app falls back
//!   to its CPU wireframe view), and nothing here panics.
//! - [`view_maps`]: the material maps the viewport shows (base colour, roughness, metallic,
//!   normal and emission), from the same linked materials, graphs and paint as the path tracer,
//!   turned the viewport's way up.
//! - [`hair_gpu`]: hair strands as line strips with a percentage display by index prefix.
//! - [`lens`]: what the lens and film add after tracing (glare, vignetting, aberration, grain) and
//!   the colour grade, in linear light before the view.
//! - [`output`]: saving renders (PNG, EXR with passes, a region), numbered frame files and the
//!   picture history behind the picture viewer.
//! - [`colour`]: working spaces, views (display and tone curves), `.cube` looks and the colour
//!   config file, through `craft-cms`.
//! - [`style`]: the project's cel-shading style and contour lines as the engine takes them.
//! - [`batch`]: a queue of frames rendered to numbered files on a worker thread.
//! - [`drive`]: a render run to its end (samples, time limit, adaptive sampling, buckets) on the
//!   CPU or a GPU, shared by the queue, the Render View and the command line.
//! - [`displace`]: render-time displacement, the surface split per edge by its size in the
//!   picture and moved by the material's height map.
//! - [`atmosphere_media`]: the scene's air (depth fog, haze thinning with height) as one medium.
//! - [`trace`]: the scene graph exported to the Craft render engine (the path tracer in the
//!   `craft-render-*` crates, re-exported here as [`pathtrace`] and [`pathtrace_gpu`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod atmosphere_media;
pub mod batch;
pub mod buffers;
pub mod camera;
pub mod colour;
pub mod displace;
pub mod drive;
pub mod gpu;
pub mod hair_gpu;
pub mod hair_trace;
pub mod lens;
pub mod output;
pub mod paint_maps;
pub mod preview;
pub mod smoke_media;
pub mod style;
pub mod subdiv_gpu;
pub mod trace;
pub mod view_maps;
pub mod volume_media;
#[cfg(test)]
mod volume_media_tests;

pub use craft_render_core as pathtrace;
pub use craft_render_gpu as pathtrace_gpu;

pub use buffers::{LineVertex, MeshVertex};
pub use camera::{Camera, Projection, ViewPreset};
