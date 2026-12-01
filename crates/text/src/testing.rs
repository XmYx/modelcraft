//! A tiny TrueType font made in memory, for tests and for checking a pipeline without a real
//! font. It has three glyphs besides `.notdef`: `A` (a triangle), `O` (a square ring: an outer
//! contour with a hole) and the space. Units per em: 1000.

use crate::TextError;

fn be16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn be16s(v: &mut Vec<u8>, x: i16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn be32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

/// A simple glyph from contours of `(x, y)` points, all on the curve.
fn glyph(contours: &[&[(i16, i16)]]) -> Vec<u8> {
    let pts: Vec<(i16, i16)> = contours.iter().flat_map(|c| c.iter().copied()).collect();
    let (x0, x1) = pts.iter().fold((i16::MAX, i16::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (y0, y1) = pts.iter().fold((i16::MAX, i16::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    let mut g = Vec::new();
    be16s(&mut g, contours.len() as i16);
    for v in [x0, y0, x1, y1] {
        be16s(&mut g, v);
    }
    let mut end = 0usize;
    for c in contours {
        end += c.len();
        be16(&mut g, (end - 1) as u16);
    }
    be16(&mut g, 0); // no instructions
    g.extend(std::iter::repeat_n(1u8, pts.len())); // on the curve, 16-bit deltas
    let mut prev = 0i16;
    for p in &pts {
        be16s(&mut g, p.0 - prev);
        prev = p.0;
    }
    prev = 0;
    for p in &pts {
        be16s(&mut g, p.1 - prev);
        prev = p.1;
    }
    while g.len() % 4 != 0 {
        g.push(0);
    }
    g
}

/// The font's bytes.
pub fn tiny_font() -> Vec<u8> {
    // Outer contours run clockwise and holes counter-clockwise, as TrueType does.
    let a: &[(i16, i16)] = &[(50, 0), (300, 700), (550, 0)];
    let o_outer: &[(i16, i16)] = &[(50, 0), (50, 700), (550, 700), (550, 0)];
    let o_hole: &[(i16, i16)] = &[(200, 150), (400, 150), (400, 550), (200, 550)];
    let glyphs = [Vec::new(), glyph(&[a]), glyph(&[o_outer, o_hole]), Vec::new()];
    let advances: [u16; 4] = [500, 600, 600, 400];

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for g in &glyphs {
        be32(&mut loca, glyf.len() as u32);
        glyf.extend_from_slice(g);
    }
    be32(&mut loca, glyf.len() as u32);

    let mut head = Vec::new();
    be32(&mut head, 0x0001_0000);
    be32(&mut head, 0); // font revision
    be32(&mut head, 0); // checksum adjustment
    be32(&mut head, 0x5F0F_3CF5);
    be16(&mut head, 0);
    be16(&mut head, 1000);
    head.extend_from_slice(&[0; 16]);
    for v in [0i16, 0, 600, 700] {
        be16s(&mut head, v);
    }
    be16(&mut head, 0);
    be16(&mut head, 8);
    be16s(&mut head, 2);
    be16s(&mut head, 1); // long loca
    be16s(&mut head, 0);

    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0001_0000);
    be16(&mut maxp, glyphs.len() as u16);
    for v in [8u16, 2, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0] {
        be16(&mut maxp, v);
    }

    let mut hhea = Vec::new();
    be32(&mut hhea, 0x0001_0000);
    be16s(&mut hhea, 800);
    be16s(&mut hhea, -200);
    be16s(&mut hhea, 100);
    be16(&mut hhea, 600);
    for v in [0i16, 0, 600, 1, 0, 0, 0, 0, 0, 0, 0] {
        be16s(&mut hhea, v);
    }
    be16(&mut hhea, advances.len() as u16);

    let mut hmtx = Vec::new();
    for a in advances {
        be16(&mut hmtx, a);
        be16s(&mut hmtx, 0);
    }

    // cmap format 4: ' ' → 3, 'A' → 1, 'O' → 2.
    let segs: [(u16, u16, i16); 4] = [(0x20, 0x20, 3 - 0x20), (0x41, 0x41, 1 - 0x41), (0x4F, 0x4F, 2 - 0x4F), (0xFFFF, 0xFFFF, 1)];
    let mut sub = Vec::new();
    be16(&mut sub, 4);
    be16(&mut sub, (16 + segs.len() * 8) as u16);
    be16(&mut sub, 0);
    be16(&mut sub, (segs.len() * 2) as u16);
    be16(&mut sub, 8);
    be16(&mut sub, 2);
    be16(&mut sub, 0);
    for s in &segs {
        be16(&mut sub, s.1);
    }
    be16(&mut sub, 0);
    for s in &segs {
        be16(&mut sub, s.0);
    }
    for s in &segs {
        be16s(&mut sub, s.2);
    }
    for _ in &segs {
        be16(&mut sub, 0);
    }
    let mut cmap = Vec::new();
    be16(&mut cmap, 0);
    be16(&mut cmap, 1);
    be16(&mut cmap, 3);
    be16(&mut cmap, 1);
    be32(&mut cmap, 12);
    cmap.extend_from_slice(&sub);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> =
        vec![(b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    tables.sort_by_key(|t| *t.0);
    let n = tables.len();
    let mut out = Vec::new();
    be32(&mut out, 0x0001_0000);
    be16(&mut out, n as u16);
    be16(&mut out, 64);
    be16(&mut out, 2);
    be16(&mut out, (n * 16).saturating_sub(64) as u16);
    let offset = 12 + n * 16;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        be32(&mut out, 0);
        be32(&mut out, (offset + body.len()) as u32);
        be32(&mut out, data.len() as u32);
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    out.extend_from_slice(&body);
    out
}

/// Register the tiny font under the name `"Tiny"`.
pub fn register_tiny() -> Result<(), TextError> {
    crate::fonts::register("Tiny", tiny_font(), 0)
}

#[cfg(test)]
mod tests {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::{FontRef, MetadataProvider};

    #[test]
    fn the_tiny_font_parses_with_three_drawable_glyphs() {
        let bytes = super::tiny_font();
        let f = FontRef::new(&bytes).unwrap();
        let cm = f.charmap();
        assert_eq!((cm.map('A').map(|g| g.to_u32()), cm.map('O').map(|g| g.to_u32()), cm.map(' ').map(|g| g.to_u32())), (Some(1), Some(2), Some(3)));
        assert!(cm.map('B').is_none());
        let m = f.metrics(Size::unscaled(), LocationRef::default());
        assert_eq!((m.units_per_em, m.ascent as i32, m.descent as i32), (1000, 800, -200));
        let o = f.outline_glyphs();
        assert!(o.get(skrifa::GlyphId::new(1)).is_some() && o.get(skrifa::GlyphId::new(2)).is_some());
    }
}
