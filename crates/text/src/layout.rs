//! Laying text out: each character becomes a glyph outline (a [`Spline`] in layout units, on the
//! XY plane, baseline at y = 0 for the first line, lines running downwards), spaced by the font's
//! advance widths plus a letter spacing in layout units.
//!
//! Kerning pairs and ligatures are not applied; the spacing is the advance width and the
//! numeric letter spacing, so it is predictable and editable by number.

use glam::{Vec2, Vec3};
use modelcraft_spline::{PathBuilder, Spline};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{GlyphId, MetadataProvider};

use crate::{MAX_CHARS, MAX_OUTLINE_POINTS, TextError, fonts};

/// How lines sit against each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// The numbers of a layout. Sizes are in layout units (scene units); a size of 1 makes the
/// em square one unit tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    /// Added to every advance, in layout units (may be negative).
    pub letter_spacing: f32,
    /// A multiple of the font's own line height.
    pub line_spacing: f32,
    pub align: Align,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { size: 1.0, letter_spacing: 0.0, line_spacing: 1.0, align: Align::Left }
    }
}

impl TextStyle {
    pub fn sanitized(self) -> TextStyle {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        TextStyle {
            size: fin(self.size, 1.0).abs().clamp(1e-4, 100_000.0),
            letter_spacing: fin(self.letter_spacing, 0.0).clamp(-100_000.0, 100_000.0),
            line_spacing: fin(self.line_spacing, 1.0).clamp(0.0, 100.0),
            align: self.align,
        }
    }
}

/// One drawn character.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub ch: char,
    /// Its place among the drawn letters (spaces and line breaks do not count): the patch the
    /// extruded letter gets.
    pub letter: u32,
    pub line: u32,
    /// Where its origin sits on the baseline.
    pub origin: Vec2,
    /// Its outline, already moved to `origin` and scaled.
    pub outline: Spline,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub glyphs: Vec<Glyph>,
    /// Characters the font has no glyph for, each once, in order of first use.
    pub missing: Vec<char>,
    pub min: Vec2,
    pub max: Vec2,
    pub lines: u32,
}

/// Collects a glyph's drawing commands into a spline.
struct Pen<'a> {
    path: &'a mut PathBuilder,
    scale: f32,
    at: Vec2,
    points: usize,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> Vec3 {
        Vec3::new(x * self.scale + self.at.x, y * self.scale + self.at.y, 0.0)
    }
}

impl OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.points += 1;
        let p = self.p(x, y);
        self.path.move_to(p);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.points += 1;
        let p = self.p(x, y);
        self.path.line_to(p);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.points += 1;
        let (c, p) = (self.p(cx0, cy0), self.p(x, y));
        self.path.quad_to(c, p);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.points += 1;
        let (a, b, p) = (self.p(cx0, cy0), self.p(cx1, cy1), self.p(x, y));
        self.path.cubic_to(a, b, p);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// Lay out `text` in the font called `font`.
pub fn layout(font: &str, text: &str, style: &TextStyle) -> Result<Layout, TextError> {
    let face = fonts::require(font)?;
    let f = face.font()?;
    let count = text.chars().count();
    if count == 0 {
        return Err(TextError::Empty);
    }
    if count > MAX_CHARS {
        return Err(TextError::TooLong(count));
    }
    let style = style.sanitized();
    let metrics = f.metrics(Size::unscaled(), LocationRef::default());
    let upem = f32::from(metrics.units_per_em.max(1));
    let scale = style.size / upem;
    let line_height = ((metrics.ascent - metrics.descent + metrics.leading) * scale * style.line_spacing).max(0.0);
    let charmap = f.charmap();
    let widths = f.glyph_metrics(Size::unscaled(), LocationRef::default());
    let outlines = f.outline_glyphs();
    let space_advance = style.size * 0.35 + style.letter_spacing;

    // First pass: each line's glyph ids and where along the line they start.
    struct Item {
        ch: char,
        gid: Option<GlyphId>,
        x: f32,
    }
    let mut lines: Vec<Vec<Item>> = vec![Vec::new()];
    let mut line_width = vec![0.0f32];
    let mut missing: Vec<char> = Vec::new();
    for ch in text.chars() {
        if ch == '\n' {
            lines.push(Vec::new());
            line_width.push(0.0);
            continue;
        }
        if ch == '\r' {
            continue;
        }
        let gid = charmap.map(ch).filter(|g| g.to_u32() != 0);
        let advance = match gid {
            Some(g) => widths.advance_width(g).map_or(space_advance, |w| w * scale + style.letter_spacing),
            None => {
                if !ch.is_whitespace() && !missing.contains(&ch) {
                    missing.push(ch);
                }
                space_advance
            }
        };
        if let (Some(items), Some(w)) = (lines.last_mut(), line_width.last_mut()) {
            items.push(Item { ch, gid, x: *w });
            *w += advance;
        }
    }
    let mut out = Layout { missing, lines: lines.len() as u32, ..Layout::default() };
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    let mut letter = 0u32;
    let mut points = 0usize;
    for (li, items) in lines.iter().enumerate() {
        let width = line_width.get(li).copied().unwrap_or(0.0);
        let shift = match style.align {
            Align::Left => 0.0,
            Align::Center => -width * 0.5,
            Align::Right => -width,
        };
        let baseline = -(li as f32) * line_height;
        for it in items {
            let Some(gid) = it.gid else { continue };
            if it.ch.is_whitespace() {
                continue;
            }
            let origin = Vec2::new(it.x + shift, baseline);
            let Some(glyph) = outlines.get(gid) else { continue };
            let mut path = PathBuilder::new();
            let mut pen = Pen { path: &mut path, scale, at: origin, points: 0 };
            glyph.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::default()), &mut pen).map_err(|e| TextError::BadFont(e.to_string()))?;
            points += pen.points;
            if points > MAX_OUTLINE_POINTS {
                return Err(TextError::TooComplex);
            }
            let outline = path.finish();
            if outline.segments.is_empty() {
                continue;
            }
            for s in &outline.segments {
                for k in &s.knots {
                    lo = lo.min(k.pos.truncate());
                    hi = hi.max(k.pos.truncate());
                }
            }
            out.glyphs.push(Glyph { ch: it.ch, letter, line: li as u32, origin, outline });
            letter += 1;
        }
    }
    if out.glyphs.is_empty() {
        lo = Vec2::ZERO;
        hi = Vec2::ZERO;
    }
    out.min = lo;
    out.max = hi;
    Ok(out)
}
