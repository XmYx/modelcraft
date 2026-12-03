//! Text as geometry: a font's glyph outlines laid out into [`modelcraft_spline::Spline`]s, and
//! extruded into a closed solid mesh with one patch per letter.
//!
//! The crate never carries a font. Fonts are registered by name at run time ([`fonts`]): the
//! app registers the faces its build embedded from `storytold/craft-fonts` and egui's own; a
//! script or test may register its own bytes. A character a font has no glyph for is skipped and
//! reported, never drawn as a box.
//!
//! Everything is bounded: the text length, the glyph count, the points a glyph flattens to and
//! the size of the mesh are all capped, and every number is made finite first.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod extrude;
pub mod fonts;
pub mod layout;
pub mod testing;

pub use extrude::{ExtrudeStyle, extrude, extrude_noted};
pub use layout::{Align, Glyph, Layout, TextStyle, layout};

/// Most characters one text object lays out.
pub const MAX_CHARS: usize = 2_000;
/// Most glyph outlines (contours and points counted together) one layout draws.
pub const MAX_OUTLINE_POINTS: usize = 400_000;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum TextError {
    #[error("there is no font called {name:?}; available: {available}")]
    NoFont { name: String, available: String },
    #[error("the font cannot be read: {0}")]
    BadFont(String),
    #[error("the text is {0} characters; at most {MAX_CHARS} are laid out")]
    TooLong(usize),
    #[error("the text would need more than {MAX_OUTLINE_POINTS} outline points")]
    TooComplex,
    #[error("there is no text to draw")]
    Empty,
    #[error("{0}")]
    Mesh(String),
}
