//! Alembic archives (`.abc`, the Ogawa container): written, and read back with every time
//! sample, for transforms (`Xform`) and polygon meshes (`PolyMesh`).
//!
//! Clean room. The container follows the public Ogawa description (the Alembic project's
//! "Ogawa Specification" page) and a public description of how archives, objects and properties
//! sit in it; the schema conventions (property names, metadata strings, transform operations)
//! follow what Alembic files are observed to hold. No code from the Alembic library was read or
//! copied.
//!
//! - [`write`] makes an archive of [`Object`]s: [`Xform`]s with a matrix per sample, [`Mesh`]es
//!   with fixed polygons and points per sample (an animated cache), face-varying UVs and normals.
//!   Animated values share one uniform time sampling (`fps`, the first sample's time).
//! - [`read`] reads such an archive, and other Ogawa archives' transforms and polygon meshes,
//!   into the same types: every sample of a transform's operations and of a mesh's points.
//!
//! Conventions, as Alembic has them: right-handed, Y up; matrices hold the translation in
//! elements 12 to 14 (row vectors); polygons are given here counter-clockwise and written
//! clockwise, UVs given with the origin at the top left and written bottom-left.
//!
//! Not checked against Alembic's own library: no Alembic reader was available while this was
//! written. Sample keys and object-header hashes are filled with this crate's own digests
//! (FNV-1a), which readers use only to share identical samples.
//!
//! Hostile input is bounded by [`Limits`]: bytes handed out, objects, nesting, samples, points.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod ogawa;
#[cfg(test)]
mod tests;

use ogawa::{DATA_BIT, Reader, Writer};

/// Why an archive could not be written or read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("malformed Alembic: {0}")]
    Malformed(String),
    #[error("Alembic: {0}")]
    TooLarge(String),
    #[error("Alembic: {0}")]
    Unsupported(String),
    #[error("Alembic: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Bounds for reading and writing.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Bytes of groups and data handed out while reading.
    pub max_bytes: usize,
    pub max_objects: usize,
    pub max_depth: usize,
    /// Samples of one property.
    pub max_samples: usize,
    /// Points of one mesh sample, and polygon corners of one mesh.
    pub max_points: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_bytes: 1 << 31, max_objects: 100_000, max_depth: 128, max_samples: 100_000, max_points: 50_000_000 }
    }
}

/// An archive: its objects and the time sampling of animated values.
#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    /// The application named in the archive's metadata.
    pub application: String,
    /// Samples per second of animated values.
    pub fps: f64,
    /// Time of the first sample, in seconds.
    pub start: f64,
    pub objects: Vec<Object>,
}

impl Default for Archive {
    fn default() -> Self {
        Archive { application: String::new(), fps: 24.0, start: 0.0, objects: Vec::new() }
    }
}

/// An object of the hierarchy.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: String,
    pub node: Node,
    pub children: Vec<Object>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Xform(Xform),
    Mesh(Mesh),
    /// An object of another schema (read only): its children are still read.
    Other(String),
}

/// A transform: one matrix per sample (one for a still transform).
#[derive(Clone, Debug, PartialEq)]
pub struct Xform {
    pub matrices: Vec<[f64; 16]>,
    /// Whether the transform applies on top of its parent's (else it replaces it).
    pub inherits: bool,
}

/// A polygon mesh with fixed polygons and points per sample.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Corners of each polygon.
    pub face_counts: Vec<u32>,
    /// Point of each corner, counter-clockwise polygon by polygon.
    pub face_indices: Vec<u32>,
    /// The points, once per sample (one for a still mesh).
    pub positions: Vec<Vec<[f32; 3]>>,
    /// One UV per corner (origin at the top left), if any.
    pub uvs: Option<Vec<[f32; 2]>>,
    /// One normal per corner, if any.
    pub normals: Option<Vec<[f32; 3]>>,
}

// ---------------------------------------------------------------------------- shared constants

const KIND_COMPOUND: u32 = 0;
const KIND_SCALAR: u32 = 1;
const KIND_ARRAY: u32 = 2;
const POD_BOOL: u32 = 0;
const POD_U8: u32 = 1;
const POD_I32: u32 = 6;
const POD_F32: u32 = 10;
const POD_F64: u32 = 11;
/// Size hint 2: header integers are `u32`.
const HINT_U32: u32 = 2 << 2;
const HAS_TIME_SAMPLING: u32 = 0x100;
const HAS_CHANGE_RANGE: u32 = 0x200;
const CONSTANT: u32 = 0x800;
const INLINE_META: u32 = 0xff << 20;
const KEY_BYTES: usize = 16;
const HEADER_HASH_BYTES: usize = 32;
/// The archive and file versions written (Alembic 1.7 layout).
const ARCHIVE_VERSION: i32 = 0;
const FILE_VERSION: i32 = 10_709;
const XFORM_SCHEMA: &str = "AbcGeom_Xform_v3";
const MESH_SCHEMA: &str = "AbcGeom_PolyMesh_v1";
/// The matrix transform operation (kind 3 in the high nibble).
const OP_MATRIX: u8 = 3 << 4;

// --------------------------------------------------------------------------------------- write

/// A property to write: a compound of properties, or samples of plain values.
struct Prop {
    name: String,
    meta: String,
    kind: PropKind,
}

enum PropKind {
    Compound(Vec<Prop>),
    /// `samples` raw little-endian values each; arrays also store their element count.
    Values {
        array: bool,
        pod: u32,
        extent: u32,
        samples: Vec<Vec<u8>>,
        animated: bool,
    },
}

fn values(name: &str, meta: &str, array: bool, pod: u32, extent: u32, samples: Vec<Vec<u8>>, animated: bool) -> Prop {
    Prop { name: name.into(), meta: meta.into(), kind: PropKind::Values { array, pod, extent, samples, animated } }
}

fn f32s(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn f64s(v: impl IntoIterator<Item = f64>) -> Vec<u8> {
    v.into_iter().flat_map(f64::to_le_bytes).collect()
}

fn i32s(v: impl IntoIterator<Item = i32>) -> Vec<u8> {
    v.into_iter().flat_map(i32::to_le_bytes).collect()
}

/// A 128-bit digest of `bytes` (two FNV-1a passes), used as a sample key.
fn digest(bytes: &[u8]) -> [u8; KEY_BYTES] {
    let fnv = |seed: u64| bytes.iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    let mut out = [0u8; KEY_BYTES];
    out[..8].copy_from_slice(&fnv(0xcbf2_9ce4_8422_2325).to_le_bytes());
    out[8..].copy_from_slice(&fnv(0x84222325cbf29ce4).to_le_bytes());
    out
}

fn put_u32(out: &mut Vec<u8>, v: usize) -> Result<()> {
    let v = u32::try_from(v).map_err(|_| Error::TooLarge("a header field is larger than 4 GiB".into()))?;
    out.extend_from_slice(&v.to_le_bytes());
    Ok(())
}

fn put_text(out: &mut Vec<u8>, s: &str) -> Result<()> {
    put_u32(out, s.len())?;
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

/// The group of a compound property: one group per property, then the properties' headers.
fn write_compound(w: &mut Writer, props: &[Prop]) -> Result<u64> {
    let mut children = Vec::with_capacity(props.len() + 1);
    let mut headers = Vec::new();
    for p in props {
        match &p.kind {
            PropKind::Compound(inner) => {
                children.push(write_compound(w, inner)?);
                put_u32(&mut headers, (KIND_COMPOUND | HINT_U32 | INLINE_META) as usize)?;
            }
            PropKind::Values { array, pod, extent, samples, animated } => {
                let mut blocks = Vec::with_capacity(samples.len() * 2);
                for s in samples {
                    let mut block = Vec::with_capacity(KEY_BYTES + s.len());
                    block.extend_from_slice(&digest(s));
                    block.extend_from_slice(s);
                    blocks.push(w.data(&block));
                    if *array {
                        let per = (value_size(*pod) * (*extent).max(1) as usize).max(1);
                        blocks.push(w.data(&((s.len() / per) as u64).to_le_bytes()));
                    }
                }
                children.push(w.group(&blocks));
                let kind = if *array { KIND_ARRAY } else { KIND_SCALAR };
                let mut info = kind | HINT_U32 | (pod << 4) | (extent << 12) | INLINE_META;
                if *animated {
                    info |= HAS_TIME_SAMPLING;
                }
                if samples.len() == 1 {
                    info |= CONSTANT;
                }
                put_u32(&mut headers, info as usize)?;
                put_u32(&mut headers, samples.len())?;
                if *animated {
                    put_u32(&mut headers, 1)?;
                }
            }
        }
        put_text(&mut headers, &p.name)?;
        put_text(&mut headers, &p.meta)?;
    }
    children.push(w.data(&headers));
    Ok(w.group(&children))
}

fn value_size(pod: u32) -> usize {
    match pod {
        0..=2 => 1,
        3 | 4 | 9 => 2,
        5 | 6 | 10 => 4,
        _ => 8,
    }
}

fn bounds_bytes(points: &[[f32; 3]]) -> Vec<u8> {
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(f64::from(p[k]));
            hi[k] = hi[k].max(f64::from(p[k]));
        }
    }
    if points.is_empty() {
        (lo, hi) = ([0.0; 3], [0.0; 3]);
    }
    f64s(lo.into_iter().chain(hi))
}

fn mesh_props(m: &Mesh, samples: usize) -> Result<Vec<Prop>> {
    let corners = m.face_indices.len();
    let total: u64 = m.face_counts.iter().map(|c| u64::from(*c)).sum();
    if total != corners as u64 {
        return Err(Error::Invalid(format!("the polygons have {total} corners but {corners} point indices are given")));
    }
    let points = m.positions.first().map_or(0, Vec::len);
    if m.positions.iter().any(|p| p.len() != points) {
        return Err(Error::Invalid("every sample of a mesh must have the same number of points".into()));
    }
    if let Some(bad) = m.face_indices.iter().find(|i| **i as usize >= points) {
        return Err(Error::Invalid(format!("point index {bad} is past the {points} points")));
    }
    if m.uvs.as_ref().is_some_and(|u| u.len() != corners) || m.normals.as_ref().is_some_and(|n| n.len() != corners) {
        return Err(Error::Invalid("UVs and normals are given once per polygon corner".into()));
    }
    let animated = m.positions.len() > 1;
    check_samples(m.positions.len(), samples)?;
    // Corner order reversed polygon by polygon: clockwise, as Alembic has it.
    let mut order = Vec::with_capacity(corners);
    let mut k = 0usize;
    for c in &m.face_counts {
        let n = *c as usize;
        order.extend((k..k + n).rev());
        k += n;
    }
    let indices: Vec<i32> = order.iter().filter_map(|&c| m.face_indices.get(c)).map(|i| *i as i32).collect();
    let counts: Vec<i32> = m.face_counts.iter().map(|c| *c as i32).collect();
    let mut geom = vec![
        values("P", "geoScope=vtx;interpretation=point", true, POD_F32, 3, m.positions.iter().map(|p| f32s(p.iter().flatten().copied())).collect(), animated),
        values(".faceIndices", "", true, POD_I32, 1, vec![i32s(indices)], false),
        values(".faceCounts", "", true, POD_I32, 1, vec![i32s(counts)], false),
        values(".selfBnds", "interpretation=box", false, POD_F64, 6, m.positions.iter().map(|p| bounds_bytes(p)).collect(), animated),
    ];
    if let Some(n) = &m.normals {
        let flipped = order.iter().filter_map(|&c| n.get(c)).flatten().copied();
        geom.push(values("N", "geoScope=fvr;interpretation=normal", true, POD_F32, 3, vec![f32s(flipped)], false));
    }
    if let Some(uv) = &m.uvs {
        let flipped = order.iter().filter_map(|&c| uv.get(c)).flat_map(|[u, v]| [*u, 1.0 - *v]);
        let vals = values(".vals", "geoScope=fvr;interpretation=vector", true, POD_F32, 2, vec![f32s(flipped)], false);
        geom.push(Prop { name: "uv".into(), meta: "geoScope=fvr;isGeomParam=true;podExtent=2;podName=float32_t".into(), kind: PropKind::Compound(vec![vals]) });
    }
    Ok(vec![Prop { name: ".geom".into(), meta: format!("schema={MESH_SCHEMA}"), kind: PropKind::Compound(geom) }])
}

fn xform_props(x: &Xform, samples: usize) -> Result<Vec<Prop>> {
    check_samples(x.matrices.len(), samples)?;
    if x.matrices.iter().flatten().any(|v| !v.is_finite()) {
        return Err(Error::Invalid("a transform has values that are not finite".into()));
    }
    let animated = x.matrices.len() > 1;
    let inner = vec![
        values(".inherits", "", false, POD_BOOL, 1, vec![vec![u8::from(x.inherits)]], false),
        values(".ops", "", false, POD_U8, 1, vec![vec![OP_MATRIX]], false),
        values(".vals", "", false, POD_F64, 16, x.matrices.iter().map(|m| f64s(m.iter().copied())).collect(), animated),
    ];
    Ok(vec![Prop { name: ".xform".into(), meta: format!("schema={XFORM_SCHEMA}"), kind: PropKind::Compound(inner) }])
}

fn check_samples(n: usize, samples: usize) -> Result<()> {
    if n == 0 || (n > 1 && n != samples) {
        return Err(Error::Invalid(format!("a value has {n} samples; give one, or one per sample of the archive ({samples})")));
    }
    Ok(())
}

/// The group of an object: its properties, its children, their headers.
fn write_object(w: &mut Writer, props: &[Prop], children: &[Object], samples: usize, depth: usize, count: &mut usize, limits: &Limits) -> Result<u64> {
    if depth > limits.max_depth {
        return Err(Error::Invalid(format!("objects nest deeper than {}", limits.max_depth)));
    }
    let mut refs = vec![write_compound(w, props)?];
    let mut headers = Vec::new();
    for c in children {
        *count += 1;
        if *count > limits.max_objects {
            return Err(Error::TooLarge(format!("more than {} objects", limits.max_objects)));
        }
        let (props, meta) = match &c.node {
            Node::Xform(x) => (xform_props(x, samples)?, format!("schema={XFORM_SCHEMA};schemaObjTitle={XFORM_SCHEMA}:.xform")),
            Node::Mesh(m) => (mesh_props(m, samples)?, format!("schema={MESH_SCHEMA};schemaObjTitle={MESH_SCHEMA}:.geom")),
            Node::Other(s) => return Err(Error::Unsupported(format!("writing objects of schema {s}"))),
        };
        if c.name.is_empty() || c.name.contains('/') {
            return Err(Error::Invalid(format!("object name {:?} is empty or holds a slash", c.name)));
        }
        refs.push(write_object(w, &props, &c.children, samples, depth + 1, count, limits)?);
        put_text(&mut headers, &c.name)?;
        headers.push(0xff);
        put_text(&mut headers, &meta)?;
    }
    headers.extend_from_slice(&digest(&headers));
    headers.extend_from_slice(&[0u8; HEADER_HASH_BYTES - KEY_BYTES]);
    refs.push(w.data(&headers));
    Ok(w.group(&refs))
}

/// The most samples any value of `objects` has.
fn sample_count(objects: &[Object]) -> usize {
    objects
        .iter()
        .map(|o| {
            let own = match &o.node {
                Node::Xform(x) => x.matrices.len(),
                Node::Mesh(m) => m.positions.len(),
                Node::Other(_) => 1,
            };
            own.max(sample_count(&o.children))
        })
        .max()
        .unwrap_or(1)
}

/// Write `archive` as an Ogawa `.abc` file.
pub fn write(archive: &Archive, limits: &Limits) -> Result<Vec<u8>> {
    if !(archive.fps.is_finite() && archive.fps > 0.0 && archive.start.is_finite()) {
        return Err(Error::Invalid("the frame rate must be positive and the start time finite".into()));
    }
    let samples = sample_count(&archive.objects);
    if samples > limits.max_samples {
        return Err(Error::TooLarge(format!("more than {} samples", limits.max_samples)));
    }
    let mut w = Writer::new();
    let mut count = 0;
    let top = write_object(&mut w, &[], &archive.objects, samples, 0, &mut count, limits)?;
    let version = w.data(&ARCHIVE_VERSION.to_le_bytes());
    let file_version = w.data(&FILE_VERSION.to_le_bytes());
    let mut meta = String::from("_ai_AlembicVersion=Alembic 1.7.9 (written by craft-abc)");
    if !archive.application.is_empty() {
        let app: String = archive.application.chars().filter(|c| *c != ';' && *c != '=' && !c.is_control()).collect();
        meta = format!("_ai_Application={app};{meta}");
    }
    let meta = w.data(meta.as_bytes());
    // Time samplings: 0 is the one every archive has (one sample at 0), 1 the uniform one of
    // animated values: a sample every 1 / fps seconds from `start`.
    let mut ts = Vec::new();
    ts.extend_from_slice(&1u32.to_le_bytes());
    ts.extend_from_slice(&1.0f64.to_le_bytes());
    ts.extend_from_slice(&1u32.to_le_bytes());
    ts.extend_from_slice(&0.0f64.to_le_bytes());
    ts.extend_from_slice(&(samples as u32).to_le_bytes());
    ts.extend_from_slice(&(1.0 / archive.fps).to_le_bytes());
    ts.extend_from_slice(&1u32.to_le_bytes());
    ts.extend_from_slice(&archive.start.to_le_bytes());
    let ts = w.data(&ts);
    let indexed = w.data(&[]);
    let root = w.group(&[version, file_version, top, meta, ts, indexed]);
    Ok(w.finish(root))
}

// ---------------------------------------------------------------------------------------- read

struct Header {
    name: String,
    meta: String,
    kind: u32,
    pod: u32,
    next: usize,
    first: usize,
    last: usize,
    time_sampling: usize,
    group: u64,
}

fn meta_get<'m>(meta: &'m str, key: &str) -> Option<&'m str> {
    meta.split(';').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| v)
}

struct Cur<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.pos.checked_add(n).and_then(|e| self.b.get(self.pos..e)).ok_or_else(|| Error::Malformed("a header ends early".into()))?;
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f64(&mut self) -> Result<f64> {
        let s = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(f64::from_le_bytes(a))
    }
    fn hinted(&mut self, hint: u32) -> Result<usize> {
        Ok(match hint {
            0 => self.u8()? as usize,
            1 => {
                let s = self.take(2)?;
                u16::from_le_bytes([s[0], s[1]]) as usize
            }
            2 => self.u32()? as usize,
            _ => return Err(Error::Malformed(format!("size hint {hint}"))),
        })
    }
    fn text(&mut self, n: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

struct Read<'a, 'l> {
    r: Reader<'a>,
    limits: &'l Limits,
    indexed: Vec<String>,
    objects: usize,
    /// Time samplings: (seconds per cycle, first stored time).
    samplings: Vec<(f64, f64)>,
    /// The time sampling animated values use, if any.
    used: Option<usize>,
    samples: usize,
}

impl Read<'_, '_> {
    fn compound(&mut self, g: u64) -> Result<Vec<Header>> {
        let children = self.r.group(g)?;
        let Some(&last) = children.last().filter(|c| **c & DATA_BIT != 0) else { return Ok(Vec::new()) };
        let block = self.r.data(last)?;
        let mut c = Cur { b: block, pos: 0 };
        let mut out = Vec::new();
        while c.pos < block.len() {
            let info = c.u32()?;
            let hint = (info >> 2) & 3;
            let kind = info & 3;
            let mut h =
                Header { name: String::new(), meta: String::new(), kind, pod: (info >> 4) & 0xf, next: 0, first: 0, last: 0, time_sampling: 0, group: 0 };
            if kind != KIND_COMPOUND {
                h.next = c.hinted(hint)?;
                if info & HAS_CHANGE_RANGE != 0 {
                    h.first = c.hinted(hint)?;
                    h.last = c.hinted(hint)?;
                } else if info & CONSTANT == 0 {
                    h.first = 1;
                    h.last = h.next.saturating_sub(1);
                }
                if info & HAS_TIME_SAMPLING != 0 {
                    h.time_sampling = c.hinted(hint)?;
                }
            }
            let n = c.hinted(hint)?;
            h.name = c.text(n)?;
            let index = ((info >> 20) & 0xff) as usize;
            h.meta = if index == 0xff {
                let n = c.hinted(hint)?;
                c.text(n)?
            } else {
                self.indexed.get(index).cloned().unwrap_or_default()
            };
            h.group = children.get(out.len()).copied().ok_or_else(|| Error::Malformed(format!("property {:?} has no group", h.name)))?;
            out.push(h);
        }
        Ok(out)
    }

    /// The stored slot of logical sample `i`.
    fn slot(h: &Header, i: usize) -> usize {
        if h.first == 0 || i < h.first {
            0
        } else if i >= h.last {
            h.last - h.first + 1
        } else {
            i - h.first + 1
        }
    }

    /// Every logical sample of a property, as numbers.
    fn samples(&mut self, h: &Header) -> Result<Vec<Vec<f64>>> {
        if h.next > self.limits.max_samples {
            return Err(Error::TooLarge(format!("property {:?} has more than {} samples", h.name, self.limits.max_samples)));
        }
        if h.next > 1 && h.time_sampling > 0 {
            self.used.get_or_insert(h.time_sampling);
            self.samples = self.samples.max(h.next);
        }
        let blocks = self.r.group(h.group)?;
        let stride = if h.kind == KIND_ARRAY { 2 } else { 1 };
        let mut cache: Vec<Option<Vec<f64>>> = Vec::new();
        let mut out = Vec::with_capacity(h.next.max(1));
        for i in 0..h.next.max(1) {
            let slot = Self::slot(h, i);
            if cache.get(slot).is_none() {
                cache.resize(slot + 1, None);
            }
            let vals = match cache.get(slot).cloned().flatten() {
                Some(v) => v,
                None => {
                    let Some(&b) = blocks.get(slot * stride) else { return Err(Error::Malformed(format!("property {:?} lacks sample {i}", h.name))) };
                    let raw = self.r.data(b)?;
                    let raw =
                        if raw.is_empty() { raw } else { raw.get(KEY_BYTES..).ok_or_else(|| Error::Malformed("a sample is shorter than its key".into()))? };
                    let v = decode(h.pod, raw)?;
                    self.r.charge(v.len().saturating_mul(8))?;
                    if let Some(c) = cache.get_mut(slot) {
                        *c = Some(v.clone());
                    }
                    v
                }
            };
            out.push(vals);
        }
        Ok(out)
    }

    fn object(&mut self, g: u64, depth: usize) -> Result<Vec<Object>> {
        if depth > self.limits.max_depth {
            return Err(Error::Malformed("objects nest too deeply".into()));
        }
        let children = self.r.group(g)?;
        let Some(&last) = children.last().filter(|c| **c & DATA_BIT != 0) else { return Ok(Vec::new()) };
        let block = self.r.data(last)?;
        let body = block.get(..block.len().saturating_sub(HEADER_HASH_BYTES)).unwrap_or_default();
        let mut c = Cur { b: body, pos: 0 };
        let mut heads = Vec::new();
        while c.pos < body.len() {
            let n = c.u32()? as usize;
            let name = c.text(n)?;
            let index = c.u8()?;
            let meta = if index == 0xff {
                let n = c.u32()? as usize;
                c.text(n)?
            } else {
                self.indexed.get(index as usize).cloned().unwrap_or_default()
            };
            heads.push((name, meta));
        }
        let mut out = Vec::new();
        for (i, (name, meta)) in heads.into_iter().enumerate() {
            self.objects += 1;
            if self.objects > self.limits.max_objects {
                return Err(Error::TooLarge(format!("more than {} objects", self.limits.max_objects)));
            }
            let Some(&group) = children.get(i + 1).filter(|g| **g & DATA_BIT == 0) else {
                return Err(Error::Malformed(format!("object {name:?} has no group")));
            };
            let kids = self.r.group(group)?;
            let props = match kids.first() {
                Some(&p) if p & DATA_BIT == 0 => self.compound(p)?,
                _ => Vec::new(),
            };
            let schema = meta_get(&meta, "schema").unwrap_or_default().to_string();
            let node = if schema.starts_with("AbcGeom_Xform") {
                match find_schema(&props, &schema, ".xform") {
                    Some(x) => Node::Xform(self.xform(x.group)?),
                    None => Node::Other(schema),
                }
            } else if schema.starts_with("AbcGeom_PolyMesh") {
                match find_schema(&props, &schema, ".geom") {
                    Some(gp) => Node::Mesh(self.mesh(gp.group)?),
                    None => Node::Other(schema),
                }
            } else {
                Node::Other(schema)
            };
            let children = self.object(group, depth + 1)?;
            out.push(Object { name, node, children });
        }
        Ok(out)
    }

    fn xform(&mut self, g: u64) -> Result<Xform> {
        let props = self.compound(g)?;
        let get = |n: &str| props.iter().find(|p| p.name == n);
        let ops = match get(".ops") {
            Some(p) => self.samples(p)?.into_iter().next().unwrap_or_default(),
            None => Vec::new(),
        };
        let vals = match get(".vals") {
            Some(p) => self.samples(p)?,
            None => vec![Vec::new()],
        };
        let inherits = match get(".inherits") {
            Some(p) => self.samples(p)?.first().and_then(|v| v.first().copied()).is_none_or(|v| v != 0.0),
            None => true,
        };
        let matrices = vals.iter().map(|v| compose(&ops, v)).collect::<Result<Vec<_>>>()?;
        Ok(Xform { matrices, inherits })
    }

    fn mesh(&mut self, g: u64) -> Result<Mesh> {
        let props = self.compound(g)?;
        let find = |n: &str| props.iter().find(|p| p.name == n);
        let (Some(p), Some(fi), Some(fc)) = (find("P"), find(".faceIndices"), find(".faceCounts")) else {
            return Err(Error::Malformed("a PolyMesh lacks P, .faceIndices or .faceCounts".into()));
        };
        let positions: Vec<Vec<[f32; 3]>> =
            self.samples(p)?.into_iter().map(|s| s.as_chunks::<3>().0.iter().map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect()).collect();
        let points = positions.first().map_or(0, Vec::len);
        if points > self.limits.max_points {
            return Err(Error::TooLarge(format!("more than {} points", self.limits.max_points)));
        }
        let raw_indices = self.samples(fi)?.into_iter().next().unwrap_or_default();
        let raw_counts = self.samples(fc)?.into_iter().next().unwrap_or_default();
        if raw_indices.len() > self.limits.max_points {
            return Err(Error::TooLarge(format!("more than {} polygon corners", self.limits.max_points)));
        }
        let mut face_counts = Vec::with_capacity(raw_counts.len());
        let mut order = Vec::with_capacity(raw_indices.len());
        let mut k = 0usize;
        for c in &raw_counts {
            if *c < 0.0 || !c.is_finite() {
                return Err(Error::Malformed(format!("a polygon with {c} corners")));
            }
            let n = *c as usize;
            let end = k.checked_add(n).filter(|e| *e <= raw_indices.len()).ok_or_else(|| Error::Malformed("polygons run past the point indices".into()))?;
            order.extend((k..end).rev());
            face_counts.push(n as u32);
            k = end;
        }
        let mut face_indices = Vec::with_capacity(order.len());
        for &c in &order {
            let i = raw_indices.get(c).copied().unwrap_or(-1.0);
            if i < 0.0 || i as usize >= points {
                return Err(Error::Malformed(format!("point index {i} is out of range")));
            }
            face_indices.push(i as u32);
        }
        let corners = order.len();
        let normals = match find("N") {
            Some(n) if meta_get(&n.meta, "geoScope").is_none_or(|s| s == "fvr") => {
                let v = self.samples(n)?.into_iter().next().unwrap_or_default();
                let all: Vec<[f32; 3]> = v.as_chunks::<3>().0.iter().map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect();
                (all.len() == corners).then(|| order.iter().filter_map(|&c| all.get(c).copied()).collect())
            }
            _ => None,
        };
        let uvs = match find("uv") {
            Some(u) if u.kind == KIND_COMPOUND && meta_get(&u.meta, "geoScope").is_none_or(|s| s == "fvr") => {
                let inner = self.compound(u.group)?;
                match (inner.iter().find(|p| p.name == ".vals"), inner.iter().find(|p| p.name == ".indices")) {
                    (Some(v), ix) => {
                        let vals = self.samples(v)?.into_iter().next().unwrap_or_default();
                        let pool: Vec<[f32; 2]> = vals.as_chunks::<2>().0.iter().map(|c| [c[0] as f32, 1.0 - c[1] as f32]).collect();
                        let per_corner: Option<Vec<[f32; 2]>> = match ix {
                            Some(ix) => {
                                let ix = self.samples(ix)?.into_iter().next().unwrap_or_default();
                                (ix.len() == corners).then(|| ix.iter().map(|i| pool.get(*i as usize).copied().unwrap_or_default()).collect())
                            }
                            None => (pool.len() == corners).then_some(pool),
                        };
                        per_corner.map(|pc| order.iter().filter_map(|&c| pc.get(c).copied()).collect())
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        Ok(Mesh { face_counts, face_indices, positions, uvs, normals })
    }
}

fn find_schema<'h>(props: &'h [Header], schema: &str, name: &str) -> Option<&'h Header> {
    let compounds = || props.iter().filter(|p| p.kind == KIND_COMPOUND);
    compounds().find(|p| meta_get(&p.meta, "schema") == Some(schema)).or_else(|| compounds().find(|p| p.name == name))
}

fn decode(pod: u32, raw: &[u8]) -> Result<Vec<f64>> {
    Ok(match pod {
        0 | 1 => raw.iter().map(|v| f64::from(*v)).collect(),
        2 => raw.iter().map(|v| f64::from(*v as i8)).collect(),
        3 => raw.as_chunks::<2>().0.iter().map(|c| f64::from(u16::from_le_bytes(*c))).collect(),
        4 => raw.as_chunks::<2>().0.iter().map(|c| f64::from(i16::from_le_bytes(*c))).collect(),
        5 => raw.as_chunks::<4>().0.iter().map(|c| f64::from(u32::from_le_bytes(*c))).collect(),
        6 => raw.as_chunks::<4>().0.iter().map(|c| f64::from(i32::from_le_bytes(*c))).collect(),
        7 => raw.as_chunks::<8>().0.iter().map(|c| u64::from_le_bytes(*c) as f64).collect(),
        8 => raw.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c) as f64).collect(),
        10 => raw.as_chunks::<4>().0.iter().map(|c| f64::from(f32::from_le_bytes(*c))).collect(),
        11 => raw.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect(),
        other => return Err(Error::Unsupported(format!("values of data type {other}"))),
    })
}

/// `a * b` of matrices stored column by column (element `col * 4 + row`): the layout of
/// Alembic's row-vector matrices read as column vectors, translation in elements 12 to 14.
fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut m = [0.0; 16];
    for (i, v) in m.iter_mut().enumerate() {
        let (col, row) = (i / 4, i % 4);
        *v = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
    }
    m
}

const IDENTITY: [f64; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn axis_angle(axis: [f64; 3], degrees: f64) -> [f64; 16] {
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if len <= 1e-12 {
        return IDENTITY;
    }
    let [x, y, z] = axis.map(|v| v / len);
    let (s, c) = degrees.to_radians().sin_cos();
    let t = 1.0 - c;
    [
        t * x * x + c,
        t * x * y + s * z,
        t * x * z - s * y,
        0.0,
        t * x * y - s * z,
        t * y * y + c,
        t * y * z + s * x,
        0.0,
        t * x * z + s * y,
        t * y * z - s * x,
        t * z * z + c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// The matrix of transform operations `ops` (one code each, the kind in the high nibble) with
/// their channel values `v`.
fn compose(ops: &[f64], v: &[f64]) -> Result<[f64; 16]> {
    let mut m = IDENTITY;
    let mut ch = 0usize;
    for op in ops {
        let kind = (*op as u32) >> 4;
        let n = match kind {
            0 | 1 => 3,
            2 => 4,
            3 => 16,
            4..=6 => 1,
            _ => return Err(Error::Malformed(format!("transform operation {kind}"))),
        };
        let Some(x) = v.get(ch..ch + n) else { return Err(Error::Malformed("a transform has fewer values than its operations need".into())) };
        ch += n;
        let op_m = match kind {
            0 => [x[0], 0.0, 0.0, 0.0, 0.0, x[1], 0.0, 0.0, 0.0, 0.0, x[2], 0.0, 0.0, 0.0, 0.0, 1.0],
            1 => [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x[0], x[1], x[2], 1.0],
            2 => axis_angle([x[0], x[1], x[2]], x[3]),
            3 => {
                let mut a = [0.0; 16];
                a.copy_from_slice(x);
                a
            }
            4 => axis_angle([1.0, 0.0, 0.0], x[0]),
            5 => axis_angle([0.0, 1.0, 0.0], x[0]),
            _ => axis_angle([0.0, 0.0, 1.0], x[0]),
        };
        // The last operation applies to the points first (`m * op`).
        m = mul(&m, &op_m);
    }
    if !m.iter().all(|x| x.is_finite()) {
        return Err(Error::Malformed("a transform has values that are not finite".into()));
    }
    Ok(m)
}

/// Read an Ogawa `.abc` archive's transforms and polygon meshes with every sample.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Archive> {
    if bytes.starts_with(b"\x89HDF\r\n\x1a\n") {
        return Err(Error::Unsupported("HDF5-based Alembic (re-export it as Alembic Ogawa)".into()));
    }
    let (mut r, root) = Reader::new(bytes, limits.max_bytes)?;
    let top = r.group(root)?;
    let is_data = |i: usize| top.get(i).is_some_and(|c| c & DATA_BIT != 0);
    if top.len() < 6 || !(0..6).all(|i| is_data(i) != (i == 2)) {
        return Err(Error::Malformed("the archive group does not have the Alembic layout".into()));
    }
    let mut indexed = vec![String::new()];
    let block = r.data(top[5])?;
    let mut c = Cur { b: block, pos: 0 };
    while c.pos < block.len() && indexed.len() < 255 {
        let n = c.u8()? as usize;
        indexed.push(c.text(n)?);
    }
    let meta = String::from_utf8_lossy(r.data(top[3])?).into_owned();
    let application = meta_get(&meta, "_ai_Application").unwrap_or_default().to_string();
    let ts = r.data(top[4])?;
    let mut c = Cur { b: ts, pos: 0 };
    let mut samplings = Vec::new();
    while c.pos < ts.len() && samplings.len() < 4096 {
        let _max = c.u32()?;
        let per_cycle = c.f64()?;
        let n = c.u32()? as usize;
        let mut first = 0.0;
        for k in 0..n {
            let t = c.f64()?;
            if k == 0 {
                first = t;
            }
        }
        samplings.push((per_cycle, first));
    }
    let mut read = Read { r, limits, indexed, objects: 0, samplings, used: None, samples: 1 };
    let objects = read.object(top[2], 0)?;
    let (fps, start) = match read.used.and_then(|i| read.samplings.get(i)) {
        Some((per, first)) if *per > 0.0 && per.is_finite() => (1.0 / per, *first),
        _ => (24.0, 0.0),
    };
    Ok(Archive { application, fps, start, objects })
}
