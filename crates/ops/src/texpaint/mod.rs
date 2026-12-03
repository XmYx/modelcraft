//! Texture painting: layers of texels on an object's material channels, painted in UV space from
//! strokes on the surface.
//!
//! Each channel (base colour, roughness, metallic, height, emission) has a stack of [`Layer`]s,
//! bottom first. A layer is a square of RGBA texels, eight bits each, colour unpremultiplied with
//! alpha as coverage: colour channels keep sRGB-encoded colour (as a PNG would), the other
//! channels keep their value in red, green and blue. Texels are kept in tiles of [`TILE`] × [`TILE`]
//! that are only allocated once painted, shared copy-on-write ([`Arc`]), so a stroke copies only
//! the tiles it touches and an undo step holds only those (the rest is shared with the scene
//! before and after).
//!
//! The image rows run from `v = 1` at the top to `v = 0` at the bottom, as the renderer reads maps.
//!
//! [`brush`] turns strokes into texel changes; [`project`] paints a picture laid over the view
//! onto the surface (projection painting and stencils); [`flatten`] blends a channel's layers over the
//! material's flat value and makes normal maps from height.

pub mod brush;
pub mod flatten;
pub mod project;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Side of a tile in texels.
pub const TILE: u32 = 64;
/// Bytes of one tile (RGBA, eight bits each).
pub const TILE_BYTES: usize = (TILE * TILE * 4) as usize;
/// Smallest and largest side of a paint texture.
pub const MIN_SIDE: u32 = 16;
pub const MAX_SIDE: u32 = 8192;
/// Side a new paint texture gets when none is asked for.
pub const DEFAULT_SIDE: u32 = 1024;
/// Most layers in one channel.
pub const MAX_LAYERS: usize = 64;
/// Most bytes of painted tiles one object may hold, over all its layers.
pub const MAX_PAINT_BYTES: usize = 3 << 30;
/// Longest layer name.
pub const MAX_NAME: usize = 128;

/// A material channel that can be painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    BaseColor,
    Roughness,
    Metallic,
    /// Height, 0.5 is level; turned into a normal map for renders and exports.
    Height,
    Emission,
}

impl Channel {
    pub const ALL: [Channel; 5] = [Channel::BaseColor, Channel::Roughness, Channel::Metallic, Channel::Height, Channel::Emission];

    /// Whether texels hold sRGB colour (else one linear value in red, green and blue).
    pub fn is_colour(self) -> bool {
        matches!(self, Channel::BaseColor | Channel::Emission)
    }

    /// The name in commands and files.
    pub fn id(self) -> &'static str {
        match self {
            Channel::BaseColor => "base_color",
            Channel::Roughness => "roughness",
            Channel::Metallic => "metallic",
            Channel::Height => "height",
            Channel::Emission => "emission",
        }
    }

    /// The English name.
    pub fn title(self) -> &'static str {
        match self {
            Channel::BaseColor => "Base Colour",
            Channel::Roughness => "Roughness",
            Channel::Metallic => "Metallic",
            Channel::Height => "Height",
            Channel::Emission => "Emission",
        }
    }

    pub fn from_id(id: &str) -> Option<Channel> {
        Channel::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// How a layer combines with what is below it (then mixed in by its opacity and coverage).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Add,
    Overlay,
}

impl Blend {
    pub const ALL: [Blend; 4] = [Blend::Normal, Blend::Multiply, Blend::Add, Blend::Overlay];

    pub fn title(self) -> &'static str {
        match self {
            Blend::Normal => "Normal",
            Blend::Multiply => "Multiply",
            Blend::Add => "Add",
            Blend::Overlay => "Overlay",
        }
    }

    /// `top` over `below`, both linear 0 to 1, before opacity.
    pub fn apply(self, below: f32, top: f32) -> f32 {
        match self {
            Blend::Normal => top,
            Blend::Multiply => below * top,
            Blend::Add => (below + top).min(1.0),
            Blend::Overlay => {
                if below < 0.5 {
                    2.0 * below * top
                } else {
                    1.0 - 2.0 * (1.0 - below) * (1.0 - top)
                }
            }
        }
    }
}

/// The texels of a layer: a square of `side` texels in tiles, `None` where nothing is painted
/// (transparent).
#[derive(Clone, Debug, Default)]
pub struct Tiles {
    side: u32,
    tiles: Vec<Option<Arc<Vec<u8>>>>,
}

impl PartialEq for Tiles {
    fn eq(&self, other: &Tiles) -> bool {
        self.side == other.side
            && self.tiles.len() == other.tiles.len()
            && self.tiles.iter().zip(&other.tiles).all(|(a, b)| match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                _ => false,
            })
    }
}

impl Tiles {
    /// An empty square; `side` is clamped to [`MIN_SIDE`]..=[`MAX_SIDE`].
    pub fn new(side: u32) -> Tiles {
        let side = side.clamp(MIN_SIDE, MAX_SIDE);
        let across = side.div_ceil(TILE) as usize;
        Tiles { side, tiles: vec![None; across * across] }
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    /// Tiles along one side.
    pub fn across(&self) -> u32 {
        self.side.div_ceil(TILE)
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// The bytes of tile `i` (row-major tiles; texels row-major inside), when painted.
    pub fn tile(&self, i: usize) -> Option<&[u8]> {
        self.tiles.get(i).and_then(|t| t.as_deref()).map(|v| v.as_slice())
    }

    /// Indices of the painted tiles, in order.
    pub fn painted(&self) -> impl Iterator<Item = usize> + '_ {
        self.tiles.iter().enumerate().filter_map(|(i, t)| t.as_ref().map(|_| i))
    }

    /// Replace tile `i` (for readers): `bytes` must be [`TILE_BYTES`] long; an all-transparent
    /// tile is stored as unpainted. False when `i` or the length is wrong.
    pub fn set_tile(&mut self, i: usize, bytes: Vec<u8>) -> bool {
        if bytes.len() != TILE_BYTES {
            return false;
        }
        let Some(slot) = self.tiles.get_mut(i) else { return false };
        *slot = if bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 0) { None } else { Some(Arc::new(bytes)) };
        true
    }

    /// Heap bytes of the painted tiles.
    pub fn heap_bytes(&self) -> usize {
        self.painted().count() * TILE_BYTES + self.tiles.len() * std::mem::size_of::<Option<Arc<Vec<u8>>>>()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.iter().all(Option::is_none)
    }

    /// The texel at `(x, y)` (row 0 at the top); transparent outside or where unpainted.
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.side || y >= self.side {
            return [0; 4];
        }
        let across = self.across();
        let t = (y / TILE * across + x / TILE) as usize;
        let o = (((y % TILE) * TILE + x % TILE) * 4) as usize;
        match self.tiles.get(t).and_then(|t| t.as_ref()).and_then(|b| b.get(o..o + 4)) {
            Some(p) => [p[0], p[1], p[2], p[3]],
            None => [0; 4],
        }
    }

    /// Every texel set to `px` (a transparent `px` empties the layer).
    pub fn fill(&mut self, px: [u8; 4]) {
        if px[3] == 0 {
            self.tiles.iter_mut().for_each(|t| *t = None);
            return;
        }
        let tile: Arc<Vec<u8>> = Arc::new(px.iter().copied().cycle().take(TILE_BYTES).collect());
        self.tiles.iter_mut().for_each(|t| *t = Some(tile.clone()));
    }

    /// Tiles that differ from `other` (not shared with it): what an undo step of a change from
    /// `other` to `self` holds.
    pub fn changed_bytes(&self, other: &Tiles) -> usize {
        self.tiles
            .iter()
            .enumerate()
            .filter(|(i, t)| match (t, other.tiles.get(*i).and_then(|o| o.as_ref())) {
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                (Some(_), None) => true,
                _ => false,
            })
            .count()
            * TILE_BYTES
    }

    pub(crate) fn slot_mut(&mut self, i: usize) -> Option<&mut Option<Arc<Vec<u8>>>> {
        self.tiles.get_mut(i)
    }
}

/// One layer of a channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Unique within the object's paint; strokes name layers by it.
    pub id: u64,
    pub name: String,
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default)]
    pub blend: Blend,
    #[serde(default = "yes")]
    pub visible: bool,
    /// The texels: stored apart from the JSON (a project blob).
    #[serde(skip)]
    pub texels: Tiles,
}

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}

/// The layers of one channel, bottom first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelLayers {
    pub channel: Channel,
    #[serde(default)]
    pub layers: Vec<Layer>,
}

/// An object's paint: the texture side and the layers of each painted channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TexturePaint {
    pub size: u32,
    #[serde(default)]
    pub channels: Vec<ChannelLayers>,
    /// The id the next layer gets.
    #[serde(default)]
    pub next_id: u64,
    /// How steep a full step of height is in the normal map made from the height channel.
    #[serde(default = "one")]
    pub bump: f32,
}

impl TexturePaint {
    /// Paint of `size` texels square with no layers. `None` outside [`MIN_SIDE`]..=[`MAX_SIDE`].
    pub fn new(size: u32) -> Option<TexturePaint> {
        (MIN_SIDE..=MAX_SIDE).contains(&size).then_some(TexturePaint { size, channels: Vec::new(), next_id: 1, bump: 1.0 })
    }

    /// The layers of `channel`, bottom first (empty when it has none).
    pub fn layers(&self, channel: Channel) -> &[Layer] {
        self.channels.iter().find(|c| c.channel == channel).map_or(&[], |c| c.layers.as_slice())
    }

    pub fn layers_mut(&mut self, channel: Channel) -> Option<&mut Vec<Layer>> {
        self.channels.iter_mut().find(|c| c.channel == channel).map(|c| &mut c.layers)
    }

    pub fn layer(&self, channel: Channel, id: u64) -> Option<&Layer> {
        self.layers(channel).iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, channel: Channel, id: u64) -> Option<&mut Layer> {
        self.layers_mut(channel)?.iter_mut().find(|l| l.id == id)
    }

    /// Whether `channel` has a visible layer with something painted.
    pub fn shows(&self, channel: Channel) -> bool {
        self.layers(channel).iter().any(|l| l.visible && l.opacity > 0.0 && !l.texels.is_empty())
    }

    /// Add an empty layer on top of `channel`; its id.
    pub fn add_layer(&mut self, channel: Channel, name: Option<String>) -> Result<u64, String> {
        if self.layers(channel).len() >= MAX_LAYERS {
            return Err(format!("a channel holds at most {MAX_LAYERS} layers"));
        }
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let n = self.layers(channel).len() + 1;
        let name = clean_name(name.unwrap_or_default()).unwrap_or_else(|| format!("Layer {n}"));
        let layer = Layer { id, name, opacity: 1.0, blend: Blend::Normal, visible: true, texels: Tiles::new(self.size) };
        match self.layers_mut(channel) {
            Some(l) => l.push(layer),
            None => {
                self.channels.push(ChannelLayers { channel, layers: vec![layer] });
                self.channels.sort_by_key(|c| c.channel);
            }
        }
        Ok(id)
    }

    /// Heap bytes of every painted tile.
    pub fn heap_bytes(&self) -> usize {
        self.channels.iter().flat_map(|c| &c.layers).map(|l| l.texels.heap_bytes()).sum()
    }

    /// Bytes of tiles in `self` not shared with `before`: what keeping both costs.
    pub fn changed_bytes(&self, before: Option<&TexturePaint>) -> usize {
        let mut n = 0;
        for c in &self.channels {
            for l in &c.layers {
                n += match before.and_then(|b| b.layer(c.channel, l.id)).filter(|b| b.texels.side == l.texels.side) {
                    Some(b) => l.texels.changed_bytes(&b.texels),
                    None => l.texels.painted().count() * TILE_BYTES,
                };
            }
        }
        n
    }

    /// Repair paint read from a file: the size in range, numbers finite, unique layer ids,
    /// channels once each, at most [`MAX_LAYERS`] layers, texels the right size.
    pub fn repaired(mut self) -> TexturePaint {
        self.size = self.size.clamp(MIN_SIDE, MAX_SIDE);
        self.bump = if self.bump.is_finite() { self.bump.clamp(0.0, 100.0) } else { 1.0 };
        let mut seen_channels = std::collections::BTreeSet::new();
        self.channels.retain(|c| seen_channels.insert(c.channel));
        self.channels.sort_by_key(|c| c.channel);
        let mut ids = std::collections::BTreeSet::new();
        let mut top = 0;
        for c in &mut self.channels {
            c.layers.truncate(MAX_LAYERS);
            c.layers.retain(|l| l.id != 0 && ids.insert(l.id));
            for l in &mut c.layers {
                top = top.max(l.id);
                l.opacity = if l.opacity.is_finite() { l.opacity.clamp(0.0, 1.0) } else { 1.0 };
                l.name = clean_name(std::mem::take(&mut l.name)).unwrap_or_else(|| "Layer".into());
                if l.texels.side != self.size {
                    l.texels = Tiles::new(self.size);
                }
            }
        }
        self.next_id = self.next_id.max(top.saturating_add(1)).max(1);
        self
    }
}

/// A layer name trimmed and cut to [`MAX_NAME`] characters without control characters; `None`
/// when nothing is left.
pub fn clean_name(name: String) -> Option<String> {
    let n: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    let n = n.trim();
    (!n.is_empty()).then(|| n.to_string())
}

/// sRGB 8-bit to linear.
pub fn srgb_to_linear(b: u8) -> f32 {
    SRGB.get(b as usize).copied().unwrap_or(0.0)
}

/// Linear to the nearest sRGB 8-bit code (a search of the table, so it agrees with
/// [`srgb_to_linear`] exactly).
pub fn linear_to_srgb(v: f32) -> u8 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    if v >= 1.0 {
        return 255;
    }
    // The first code whose value is at least v, then the nearer of it and the one before.
    let i = SRGB.partition_point(|x| *x < v).min(255);
    if i > 0 && (v - SRGB[i - 1]) <= (SRGB[i] - v) { (i - 1) as u8 } else { i as u8 }
}

/// A linear value 0 to 1 to eight bits.
pub fn unit_to_u8(v: f32) -> u8 {
    if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }
}

/// The sRGB decoding table (IEC 61966-2-1), computed once.
static SRGB: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
    let mut t = [0.0f32; 256];
    for (i, v) in t.iter_mut().enumerate() {
        let c = i as f64 / 255.0;
        *v = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } as f32;
    }
    t
});

/// A texel's value as linear numbers: colour decoded from sRGB, or the stored value, and the
/// coverage.
pub fn decode(channel: Channel, p: [u8; 4]) -> [f32; 4] {
    if channel.is_colour() {
        [srgb_to_linear(p[0]), srgb_to_linear(p[1]), srgb_to_linear(p[2]), f32::from(p[3]) / 255.0]
    } else {
        let v = f32::from(p[0]) / 255.0;
        [v, v, v, f32::from(p[3]) / 255.0]
    }
}

/// [`decode`] the other way.
pub fn encode(channel: Channel, c: [f32; 4]) -> [u8; 4] {
    if channel.is_colour() {
        [linear_to_srgb(c[0]), linear_to_srgb(c[1]), linear_to_srgb(c[2]), unit_to_u8(c[3])]
    } else {
        let v = unit_to_u8(c[0]);
        [v, v, v, unit_to_u8(c[3])]
    }
}
