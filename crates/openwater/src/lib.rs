//! OpenWater: water for ModelCraft's effect engines.
//!
//! [`ocean`] is a spectral ocean surface: an empirical wave spectrum (JONSWAP with the finite-depth
//! correction and a directional spreading function) turned into a height field, a choppy
//! horizontal displacement, slopes and a folding measure by inverse FFT, summed over up to four
//! tiles of different size, with a persistent foam field. [`fft`] is the transform it runs on and
//! [`rng`] the small deterministic random generator that draws the wave amplitudes.
//!
//! Everything is deterministic (same parameters, seed and time give bit-identical output, at any
//! thread count), bounded (tile size, tile count and mesh size are capped) and returns errors or
//! sanitised values instead of panicking.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub use opengrid;

pub mod fft;
pub mod liquid;
pub mod ocean;
pub mod rng;
pub mod surface;

pub use ocean::{FilteredSample, Ocean, OceanError, OceanMesh, OceanParams, SurfacePoint, analytic_significant_wave_height};
