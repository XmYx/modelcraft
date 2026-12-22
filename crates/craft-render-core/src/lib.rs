//! The Craft render engine: a physically based path tracer.
//!
//! This crate is the CPU reference: scene description, cameras, sampling, the surface model and
//! the integrator. It has no UI and no GPU dependency; `craft-render-gpu` runs the same transport
//! on a GPU and is checked against this crate.
//!
//! Everything here is written from published papers and open specifications (each module names
//! its sources). No other renderer's code was read.
//!
//! ```
//! use craft_render_core::{scenes, RenderSettings, render_image};
//! use std::sync::Arc;
//! let scene = Arc::new(scenes::cornell_box().unwrap());
//! let film = render_image(scene, RenderSettings { width: 32, height: 32, ..Default::default() }, 4).unwrap();
//! assert_eq!(film.samples, 4);
//! ```
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod bsdf;
pub mod camera;
pub mod contour;
pub mod denoise;
pub mod flip;
pub mod guided;
pub mod hair;
pub mod integrator;
pub mod light;
pub mod material;
pub mod math;
pub mod medium;
pub mod medium_detail;
pub mod render;
pub mod restir;
pub mod sampler;
pub mod sampling;
pub mod scene;
pub mod scenes;
pub mod shapes;
pub mod sky;
pub mod spectrum;
pub mod subsurface;
pub mod toon;

pub use camera::Camera;
pub use contour::{ContourInputs, ContourSettings};
pub use craft_render_bvh as bvh;
pub use craft_render_denoise as filters;
pub use craft_render_guide as guide;
pub use craft_texture as texture;
pub use denoise::DenoiseMode;
pub use integrator::{IntegratorSettings, Strategy};
pub use light::{Light, LightSampling, LightTag, MAX_LIGHT_GROUPS, MAX_LINKED_LIGHTS};
pub use material::Material;
pub use medium::{Field, Grid, Medium, MediumError};
pub use render::{Film, LightGroupImage, PixelOrder, RenderSettings, Renderer, mean_rgb, mse, relative_mse, render_image};
pub use restir::{RestirMode, RestirSettings};
pub use sampling::{AdaptiveSampling, BucketOrder, Tile};
pub use scene::{LightLink, LightLinks, LinkCap, MeshHandle, MeshKey, MotionGeometry, ObjectVisibility, Scene, SceneBuilder, SceneError, SharedMesh};
pub use shapes::MeshData;
pub use toon::ToonSettings;

#[cfg(test)]
mod denoise_tests;
#[cfg(test)]
mod hair_tests;
#[cfg(test)]
mod instance_tests;
#[cfg(test)]
mod light_link_tests;
#[cfg(test)]
mod light_pass_tests;
#[cfg(test)]
mod medium_tests;
#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod restir_tests;
#[cfg(test)]
mod sampling_tests;
#[cfg(test)]
mod subsurface_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod texture_lod_tests;
#[cfg(test)]
mod toon_tests;
#[cfg(test)]
mod uniform_golden_tests;
#[cfg(test)]
mod visibility_tests;
