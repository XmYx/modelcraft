//! One picture rendered by several machines.
//!
//! A render of N samples per pixel is N independent samples of every pixel, numbered 0 to N − 1;
//! which machine draws which numbers does not matter. A coordinator cuts the numbers into chunks
//! and hands each chunk to the next free node; every node renders its chunk of the same sample
//! sequence ([`craft_render_core::Renderer::set_first_sample`]) and sends back a film; the
//! coordinator adds the films up in chunk order ([`craft_render_core::Film::merge`]). The sum is
//! the picture one machine would have rendered with the same seed, whatever the number of nodes
//! and whichever of them was fastest. A node that fails or disappears costs only its chunk, which
//! goes to another node.
//!
//! The crate does not know how scenes are stored. A job is a block of bytes that the application
//! understands (`modelcraft-cli` sends the project and the render options); every node builds
//! the scene from it with the application's own loader, exactly as the coordinator did, and
//! reports a fingerprint of what it built. A node whose scene differs (a missing file, another
//! version of the program) is refused before it renders anything.
//!
//! # Trust
//!
//! Nodes and coordinator share a token; a node answers only a coordinator that presents it. The
//! connection is plain TCP: the token and the scene travel unencrypted, so run a farm on a
//! network you trust (a LAN or a VPN), not across the open internet. A node does nothing but
//! build scenes and render them, and it runs no code from the job (an application's node may
//! put the job's own files into a private temporary folder to load them). Every length read from
//! the network is checked against a limit before memory is set aside for it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod coordinator;
pub mod node;
pub mod wire;

pub use coordinator::{FarmError, FarmJob, FarmOptions, FarmReport, NodeReport, render};
pub use node::{CpuNode, Node, Prepared, ServeOptions, fingerprint, prepared, serve};

/// The port a node listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 47_180;

#[cfg(test)]
mod tests;
