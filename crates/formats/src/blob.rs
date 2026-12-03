//! Binary encoding of meshes and sculpt layers inside a project (little-endian):
//!
//! ```text
//! mesh:  "MCMB" u32:version=1 u32:verts u32:faces u32:corners u32:has_uvs
//!        verts × f32[3]  faces × u32 (corner count)  corners × u32 (vertex)
//!        [corners × f32[2] if has_uvs]  faces × u32 (patch)
//!        ["MATS" faces × u32 (surface-material slot)]   only when a face has a slot other than 0;
//!                                                       readers without it ignore the tail
//! layer: "MCSL" u32:version u32:count  count × f32[3]  u32:mask_count  mask_count × f32
//!        version 2 adds:  u32:finer  finer × points   (displacements of the detail levels above)
//!                         u32:shapes shapes × points  (shape-layer offsets, in order)
//!                         points                      (the active shape layer's anchor)
//!        points = u32:count  count × f32[3]
//! paint: "MCTX" u32:version=1 u32:side u32:tile=64 u32:tiles
//!        tiles × (u32:index  tile×tile × u8[4])   (painted tiles of a texture paint layer, RGBA,
//!                                                  rows from the top; missing tiles are clear)
//! volume: "MCVL" u32:version=1 u32:class (0 signed distance, 1 fog) f32:voxel f32[3]:origin
//!        f32:background u32:leaves  leaves × (i32[3]:leaf coordinate  512 × f32, x fastest)
//!                                                 (the leaves of a sparse volume, 8 × 8 × 8 voxels
//!                                                  each; see modelcraft_ops::sparse_volume)
//! ```
//!
//! Version 1 layer blobs (project schema 1) still read.
//!
//! Readers check every count against the bytes actually present before allocating.

use glam::{Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};

use crate::{FormatError, Result};

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or_else(|| FormatError::Malformed("blob length overflow".into()))?;
        let s = self.b.get(self.at..end).ok_or_else(|| FormatError::Malformed("blob is truncated".into()))?;
        self.at = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn left(&self) -> usize {
        self.b.len().saturating_sub(self.at)
    }
    /// Check that `count` items of `size` bytes can still be there.
    fn fits(&self, count: u32, size: usize) -> Result<usize> {
        let n = count as usize;
        if n.saturating_mul(size) > self.left() {
            return Err(FormatError::Malformed("blob count exceeds its data".into()));
        }
        Ok(n)
    }
}

fn put(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn putf(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn write_mesh(m: &PolyMesh) -> Vec<u8> {
    let polys = m.to_polygons();
    let corners: usize = polys.iter().map(|p| p.verts.len()).sum();
    let mut out = Vec::with_capacity(24 + m.vertex_count() * 12 + corners * 12 + polys.len() * 8);
    out.extend_from_slice(b"MCMB");
    for v in [1, m.vertex_count() as u32, polys.len() as u32, corners as u32, u32::from(m.has_uvs())] {
        put(&mut out, v);
    }
    for p in m.positions() {
        for c in p.to_array() {
            putf(&mut out, c);
        }
    }
    for p in &polys {
        put(&mut out, p.verts.len() as u32);
    }
    for p in &polys {
        for v in &p.verts {
            put(&mut out, *v);
        }
    }
    if m.has_uvs() {
        for p in &polys {
            for uv in p.uvs.iter().flatten() {
                putf(&mut out, uv.x);
                putf(&mut out, uv.y);
            }
        }
    }
    for p in &polys {
        put(&mut out, p.patch);
    }
    if m.has_materials() {
        out.extend_from_slice(b"MATS");
        for p in &polys {
            put(&mut out, p.material);
        }
    }
    out
}

pub fn read_mesh(b: &[u8]) -> Result<PolyMesh> {
    let mut r = Rd { b, at: 0 };
    if r.take(4)? != b"MCMB" {
        return Err(FormatError::Malformed("not a mesh blob".into()));
    }
    if r.u32()? != 1 {
        return Err(FormatError::Unsupported("mesh blob version".into()));
    }
    let (nv, nf, nc, has_uv) = (r.u32()?, r.u32()?, r.u32()?, r.u32()? != 0);
    let nv = r.fits(nv, 12)?;
    let mut pos = Vec::with_capacity(nv);
    for _ in 0..nv {
        pos.push(Vec3::new(r.f32()?, r.f32()?, r.f32()?));
    }
    let nf = r.fits(nf, 4)?;
    let mut sizes = Vec::with_capacity(nf);
    for _ in 0..nf {
        sizes.push(r.u32()? as usize);
    }
    let nc = r.fits(nc, 4)?;
    if sizes.iter().try_fold(0usize, |a, s| a.checked_add(*s)) != Some(nc) {
        return Err(FormatError::Malformed("face sizes do not add up to the corners".into()));
    }
    let mut polys = Vec::with_capacity(nf);
    for s in &sizes {
        let mut verts = Vec::with_capacity(*s);
        for _ in 0..*s {
            verts.push(r.u32()?);
        }
        polys.push(Polygon::new(verts));
    }
    if has_uv {
        r.fits(nc as u32, 8)?;
        for p in &mut polys {
            let mut uvs = Vec::with_capacity(p.verts.len());
            for _ in 0..p.verts.len() {
                uvs.push(Vec2::new(r.f32()?, r.f32()?));
            }
            p.uvs = Some(uvs);
        }
    }
    for p in &mut polys {
        p.patch = r.u32()?;
    }
    if r.left() >= 4 && r.b.get(r.at..r.at + 4) == Some(b"MATS".as_slice()) {
        r.take(4)?;
        r.fits(nf as u32, 4)?;
        for p in &mut polys {
            p.material = r.u32()?.min(modelcraft_ops::surface::MAX_SLOT);
        }
    }
    Ok(PolyMesh::build(pos, polys).map_err(|e| FormatError::Malformed(e.to_string()))?.0)
}

/// The bulk arrays of a sculpt layer (everything `project.json` leaves empty).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerBlob {
    pub positions: Vec<Vec3>,
    pub mask: Vec<f32>,
    /// Displacements of the detail levels above the shown one.
    pub finer: Vec<Vec<Vec3>>,
    /// Offsets of the shape layers, in their order.
    pub shapes: Vec<Vec<Vec3>>,
    pub anchor: Vec<Vec3>,
    /// The morph target (empty: none).
    pub morph: Vec<Vec3>,
}

/// Most point arrays one layer blob may list (detail levels plus shape layers).
const MAX_LAYER_ARRAYS: u32 = 4096;

fn put_points(out: &mut Vec<u8>, pts: &[Vec3]) {
    put(out, pts.len() as u32);
    for p in pts {
        for c in p.to_array() {
            putf(out, c);
        }
    }
}

fn read_points(r: &mut Rd) -> Result<Vec<Vec3>> {
    let n = r.u32()?;
    let n = r.fits(n, 12)?;
    let mut pos = Vec::with_capacity(n);
    for _ in 0..n {
        let p = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
        pos.push(if p.is_finite() { p } else { Vec3::ZERO });
    }
    Ok(pos)
}

fn read_point_arrays(r: &mut Rd) -> Result<Vec<Vec<Vec3>>> {
    let n = r.u32()?;
    if n > MAX_LAYER_ARRAYS {
        return Err(FormatError::Malformed("too many arrays in a sculpt layer blob".into()));
    }
    let n = r.fits(n, 4)?;
    (0..n).map(|_| read_points(r)).collect()
}

/// Version 2 adds the detail-level displacements, the shape-layer offsets and the anchor after
/// the version 1 body (positions, mask); version 3 adds the morph target after those.
pub fn write_layer(l: &modelcraft_scene::SculptLayer) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + l.positions.len() * 12 + l.mask.len() * 4);
    out.extend_from_slice(b"MCSL");
    put(&mut out, 3);
    put_points(&mut out, &l.positions);
    put(&mut out, l.mask.len() as u32);
    for m in l.mask.iter() {
        putf(&mut out, *m);
    }
    put(&mut out, l.finer.len() as u32);
    for pts in &l.finer {
        put_points(&mut out, pts);
    }
    put(&mut out, l.shapes.len() as u32);
    for sh in &l.shapes {
        put_points(&mut out, &sh.delta);
    }
    put_points(&mut out, &l.anchor);
    put_points(&mut out, &l.morph);
    out
}

pub fn read_layer(b: &[u8]) -> Result<LayerBlob> {
    let mut r = Rd { b, at: 0 };
    if r.take(4)? != b"MCSL" {
        return Err(FormatError::Malformed("not a sculpt layer blob".into()));
    }
    let version = r.u32()?;
    if !(1..=3).contains(&version) {
        return Err(FormatError::Malformed("not a sculpt layer blob".into()));
    }
    let positions = read_points(&mut r)?;
    let k = r.u32()?;
    let k = r.fits(k, 4)?;
    let mut mask = Vec::with_capacity(k);
    for _ in 0..k {
        let m = r.f32()?;
        mask.push(if m.is_finite() { m.clamp(0.0, 1.0) } else { 0.0 });
    }
    let mut out = LayerBlob { positions, mask, ..LayerBlob::default() };
    if version >= 2 {
        out.finer = read_point_arrays(&mut r)?;
        out.shapes = read_point_arrays(&mut r)?;
        out.anchor = read_points(&mut r)?;
    }
    if version >= 3 {
        out.morph = read_points(&mut r)?;
    }
    Ok(out)
}

/// The painted tiles of a texture paint layer.
pub fn write_paint_layer(t: &modelcraft_ops::texpaint::Tiles) -> Vec<u8> {
    let painted: Vec<usize> = t.painted().collect();
    let mut out = Vec::with_capacity(20 + painted.len() * (4 + modelcraft_ops::texpaint::TILE_BYTES));
    out.extend_from_slice(b"MCTX");
    put(&mut out, 1);
    put(&mut out, t.side());
    put(&mut out, modelcraft_ops::texpaint::TILE);
    put(&mut out, painted.len() as u32);
    for i in painted {
        if let Some(bytes) = t.tile(i) {
            put(&mut out, i as u32);
            out.extend_from_slice(bytes);
        }
    }
    out
}

/// Read a texture paint layer of `side` texels square: the side and every tile index are
/// checked, a tile given twice is refused.
pub fn read_paint_layer(b: &[u8], side: u32) -> Result<modelcraft_ops::texpaint::Tiles> {
    use modelcraft_ops::texpaint::{TILE, TILE_BYTES, Tiles};
    let mut r = Rd { b, at: 0 };
    if r.take(4)? != b"MCTX" || r.u32()? != 1 {
        return Err(FormatError::Malformed("not a paint layer blob".into()));
    }
    let (s, tile) = (r.u32()?, r.u32()?);
    if s != side || tile != TILE {
        return Err(FormatError::Malformed(format!("a paint layer blob is {s} texels in tiles of {tile}, the paint is {side} in tiles of {TILE}")));
    }
    let mut t = Tiles::new(side);
    if t.side() != side {
        return Err(FormatError::Malformed(format!("a paint layer of {side} texels is out of range")));
    }
    let count = r.u32()?;
    let count = r.fits(count, 4 + TILE_BYTES)?;
    if count > t.tile_count() {
        return Err(FormatError::Malformed("a paint layer blob has more tiles than its texture".into()));
    }
    let mut seen = vec![false; t.tile_count()];
    for _ in 0..count {
        let i = r.u32()? as usize;
        match seen.get_mut(i) {
            Some(s) if !*s => *s = true,
            _ => return Err(FormatError::Malformed("a paint layer blob names a tile twice or past its texture".into())),
        }
        let bytes = r.take(TILE_BYTES)?.to_vec();
        if !t.set_tile(i, bytes) {
            return Err(FormatError::Malformed("a paint layer tile is malformed".into()));
        }
    }
    Ok(t)
}

/// The leaves of a sparse volume.
pub fn write_volume(g: &modelcraft_ops::sparse_volume::SparseGrid) -> Vec<u8> {
    use modelcraft_ops::sparse_volume::{GridClass, LEAF_VOXELS};
    let mut out = Vec::with_capacity(40 + g.leaf_count() * (12 + LEAF_VOXELS * 4));
    out.extend_from_slice(b"MCVL");
    put(&mut out, 1);
    put(&mut out, u32::from(g.class() == GridClass::Fog));
    putf(&mut out, g.voxel());
    for c in g.origin().to_array() {
        putf(&mut out, c);
    }
    putf(&mut out, g.background());
    put(&mut out, g.leaf_count() as u32);
    for (key, leaf) in g.leaves() {
        for c in key {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for v in leaf {
            putf(&mut out, *v);
        }
    }
    out
}

/// Read a sparse volume: the counts are checked against the bytes present and the leaf limit
/// before anything is allocated, and the volume itself checks every value and leaf
/// ([`modelcraft_ops::sparse_volume::SparseGrid::from_parts`]).
pub fn read_volume(b: &[u8]) -> Result<modelcraft_ops::sparse_volume::SparseGrid> {
    use modelcraft_ops::sparse_volume::{GridClass, LEAF_VOXELS, Leaf, MAX_LEAVES, SparseGrid};
    let mut r = Rd { b, at: 0 };
    if r.take(4)? != b"MCVL" {
        return Err(FormatError::Malformed("not a volume blob".into()));
    }
    if r.u32()? != 1 {
        return Err(FormatError::Unsupported("volume blob version".into()));
    }
    let class = match r.u32()? {
        0 => GridClass::Sdf,
        1 => GridClass::Fog,
        other => return Err(FormatError::Malformed(format!("volume blob kind {other}"))),
    };
    let voxel = r.f32()?;
    let origin = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
    let background = r.f32()?;
    let count = r.u32()?;
    let count = r.fits(count, 12 + LEAF_VOXELS * 4)?;
    if count > MAX_LEAVES {
        return Err(FormatError::Malformed(format!("a volume blob holds {count} leaves, more than {MAX_LEAVES}")));
    }
    let mut leaves: Vec<([i32; 3], Leaf)> = Vec::with_capacity(count);
    for _ in 0..count {
        let key = [r.u32()? as i32, r.u32()? as i32, r.u32()? as i32];
        let mut leaf: Leaf = Box::new([0.0; LEAF_VOXELS]);
        for v in leaf.iter_mut() {
            *v = r.f32()?;
        }
        leaves.push((key, leaf));
    }
    SparseGrid::from_parts(class, voxel, origin, background, leaves).map_err(|e| FormatError::Malformed(format!("volume blob: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_ops::primitives::Primitive;
    use proptest::prelude::*;

    #[test]
    fn volumes_round_trip_and_hostile_volume_blobs_are_refused() {
        use modelcraft_ops::sparse_volume::{self, GridClass};
        let m = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
        for class in [GridClass::Sdf, GridClass::Fog] {
            let g = sparse_volume::from_mesh(&m, class, 0.2, 2.0, true).unwrap();
            assert!(!g.is_empty());
            assert_eq!(read_volume(&write_volume(&g)).unwrap(), g);
        }
        let g = sparse_volume::from_mesh(&m, GridClass::Sdf, 0.2, 2.0, true).unwrap();
        let bytes = write_volume(&g);
        // Truncated, a leaf count past the data, another kind, a bad voxel size.
        assert!(read_volume(&bytes[..bytes.len() - 1]).is_err());
        let mut more = bytes.clone();
        more[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_volume(&more).is_err());
        let mut kind = bytes.clone();
        kind[8..12].copy_from_slice(&7u32.to_le_bytes());
        assert!(read_volume(&kind).is_err());
        let mut voxel = bytes.clone();
        voxel[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(read_volume(&voxel).is_err());
        // A leaf given twice.
        let mut twice = bytes[..36].to_vec();
        twice[32..36].copy_from_slice(&2u32.to_le_bytes());
        let leaf = &bytes[36..36 + 12 + 2048];
        twice.extend_from_slice(leaf);
        twice.extend_from_slice(leaf);
        assert!(read_volume(&twice).is_err());
        assert!(read_volume(b"MCVL").is_err());
    }

    #[test]
    fn mesh_and_layer_round_trip() {
        let m = Primitive::Torus { radius: 1.0, tube: 0.3, segments: 12, sides: 8 }.build().unwrap();
        assert_eq!(read_mesh(&write_mesh(&m)).unwrap(), m);
        let p = vec![Vec3::X, Vec3::Y];
        let l = LayerBlob {
            positions: p.clone(),
            mask: vec![0.5],
            finer: vec![vec![Vec3::Z; 3], vec![]],
            shapes: vec![p.clone()],
            anchor: p.clone(),
            morph: vec![Vec3::Z, Vec3::NEG_Z],
        };
        let layer = modelcraft_scene::SculptLayer {
            positions: p.clone().into(),
            mask: vec![0.5].into(),
            level: 1,
            finer: l.finer.iter().cloned().map(Into::into).collect(),
            shapes: vec![modelcraft_scene::ShapeLayer { name: "A".into(), strength: 1.0, delta: p.clone().into() }],
            active_shape: None,
            anchor: p.clone().into(),
            morph: vec![Vec3::Z, Vec3::NEG_Z].into(),
            topology: None,
            ..Default::default()
        };
        assert_eq!(read_layer(&write_layer(&layer)).unwrap(), l);
        // A version 1 blob (positions and mask only) still reads.
        let mut v1 = b"MCSL".to_vec();
        put(&mut v1, 1);
        put_points(&mut v1, &p);
        put(&mut v1, 1);
        putf(&mut v1, 0.5);
        assert_eq!(read_layer(&v1).unwrap(), LayerBlob { positions: p, mask: vec![0.5], ..LayerBlob::default() });
    }

    #[test]
    fn surface_material_slots_round_trip_and_older_blobs_read_as_slot_0() {
        let plain = Primitive::default_of("cube").unwrap().build().unwrap();
        let painted = modelcraft_ops::surface::fill(&plain, &[1, 4], 3).unwrap();
        let bytes = write_mesh(&painted);
        assert_eq!(read_mesh(&bytes).unwrap(), painted);
        // A blob written before the slots (no tail) reads with every face on slot 0, and a mesh
        // without slots writes no tail.
        assert_eq!(bytes.len(), write_mesh(&plain).len() + 4 + 4 * plain.face_count());
        assert!(!read_mesh(&write_mesh(&plain)).unwrap().has_materials());
        // A truncated tail is an error, not a panic.
        assert!(read_mesh(&bytes[..bytes.len() - 2]).is_err());
    }

    #[test]
    fn paint_layers_round_trip_and_bad_ones_are_refused() {
        use modelcraft_ops::texpaint::{TILE_BYTES, Tiles};
        let mut t = Tiles::new(200);
        assert!(t.set_tile(3, vec![7; TILE_BYTES]));
        assert!(t.set_tile(15, vec![9; TILE_BYTES]));
        let b = write_paint_layer(&t);
        assert_eq!(read_paint_layer(&b, 200).unwrap(), t);
        assert!(read_paint_layer(&b, 256).is_err(), "another size");
        assert!(read_paint_layer(&b[..b.len() - 1], 200).is_err(), "truncated");
        // The second tile renamed to the first: named twice.
        let mut twice = b.clone();
        let second = 20 + 4 + TILE_BYTES;
        twice[second..second + 4].copy_from_slice(&3u32.to_le_bytes());
        assert!(read_paint_layer(&twice, 200).is_err());
        let mut past = b.clone();
        past[second..second + 4].copy_from_slice(&9999u32.to_le_bytes());
        assert!(read_paint_layer(&past, 200).is_err());
        // A count far past the data, and a huge side.
        let mut many = b.clone();
        many[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_paint_layer(&many, 200).is_err());
        let mut huge = b;
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_paint_layer(&huge, u32::MAX).is_err());
    }

    proptest! {
        #[test]
        fn garbage_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..400), cut in 0usize..400) {
            let _ = read_mesh(&bytes);
            let _ = read_layer(&bytes);
            let _ = read_paint_layer(&bytes, 64);
            let good = write_mesh(&Primitive::Cube { size: Vec3::ONE, segments: 2 }.build().unwrap());
            let _ = read_mesh(good.get(..cut.min(good.len())).unwrap_or_default());
            let mut flipped = good.clone();
            for (i, b) in bytes.iter().enumerate() {
                if let Some(x) = flipped.get_mut((i * 7) % good.len()) { *x ^= *b; }
            }
            let _ = read_mesh(&flipped);
        }
    }
}
