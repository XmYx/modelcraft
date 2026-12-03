//! What travels between a coordinator and a node: framed messages over a byte stream.
//!
//! A frame is the four bytes `CRFM`, one byte naming the message, the length of the body as a
//! little-endian `u64`, and the body. Numbers in bodies are little-endian. The reader checks the
//! length against the limit for that message before it reads the body, and reads the body as it
//! arrives, so a frame that lies about its length cannot make the reader set aside memory.

use std::io::{Read, Write};

use craft_render_core::render::MAX_IMAGE_SIDE;
use craft_render_core::{Film, MAX_LIGHT_GROUPS};

/// Version of the protocol; both ends must speak the same one. Version 3 sends each pixel's
/// sample counts with a film, version 4 its alpha and object ID too, and version 5 the light group
/// images.
pub const VERSION: u32 = 5;
/// Longest token, in bytes.
pub const MAX_TOKEN: usize = 256;
/// Longest text (a node's name, an error) in bytes.
pub const MAX_TEXT: usize = 4096;
/// Largest job a node accepts unless told otherwise (1 GiB).
pub const DEFAULT_MAX_JOB_BYTES: u64 = 1 << 30;

const MAGIC: [u8; 4] = *b"CRFM";
/// Bytes one pixel of a film takes: 25 numbers of four bytes, its alpha sum and object ID, then
/// its sample count and how many of those samples have an odd index.
const FILM_PIXEL_BYTES: u64 = 116;
/// Bytes one pixel of one light group image takes: three numbers.
const GROUP_PIXEL_BYTES: u64 = 12;
/// Width, height, sample count and the number of light groups.
const FILM_HEADER_BYTES: u64 = 16;
/// Longest light group name, in bytes.
pub const MAX_GROUP_NAME: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("connection: {0}")]
    Io(#[from] std::io::Error),
    #[error("the other end did not send a render farm message")]
    BadFrame,
    #[error("a message of {0} bytes is larger than the {1} bytes allowed for it")]
    TooLarge(u64, u64),
}

/// Upper bounds on what a reader accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest job payload, in bytes.
    pub job_bytes: u64,
    /// Largest film, in pixels (zero: no film is expected).
    pub film_pixels: u64,
}

/// What a node reports after building a job's scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prepared {
    /// A number that is the same on every machine that built the same scene (see
    /// [`crate::node::fingerprint`]).
    pub fingerprint: u64,
    pub width: u32,
    pub height: u32,
    /// Corners of the scene's bounding box (minimum, then maximum).
    pub bounds: [f32; 6],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Coordinator → node: the protocol version and the shared token.
    Hello { version: u32, token: Vec<u8> },
    /// Node → coordinator: the token was right; the node's name.
    Welcome { label: String },
    /// Coordinator → node: the scene to build, as the application encodes it.
    Job { payload: Vec<u8> },
    /// Node → coordinator: the scene is built.
    Ready(Prepared),
    /// Coordinator → node: render `samples` samples of every pixel, starting at number `first_sample`.
    Render { first_sample: u32, samples: u32 },
    /// Node → coordinator: the samples asked for.
    Film(Box<Film>),
    /// Either way: the request could not be served.
    Failed(String),
    /// Coordinator → node: nothing more to do.
    Bye,
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.bytes.len() < n {
            return Err(WireError::BadFrame);
        }
        let (head, tail) = self.bytes.split_at(n);
        self.bytes = tail;
        Ok(head)
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes(<[u8; 4]>::try_from(b).map_err(|_| WireError::BadFrame)?))
    }
    fn u64(&mut self) -> Result<u64, WireError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes(<[u8; 8]>::try_from(b).map_err(|_| WireError::BadFrame)?))
    }
    fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn text(&mut self) -> Result<String, WireError> {
        let n = self.u32()? as usize;
        if n > MAX_TEXT {
            return Err(WireError::BadFrame);
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn done(&self) -> Result<(), WireError> {
        if self.bytes.is_empty() { Ok(()) } else { Err(WireError::BadFrame) }
    }
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    // Cut at a character boundary so the text stays valid.
    let mut end = text.len().min(MAX_TEXT);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = text.as_bytes().get(..end).unwrap_or_default();
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn put_rows<const N: usize>(out: &mut Vec<u8>, rows: &[[f32; N]]) {
    for row in rows {
        for v in row {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// A number from the network that goes into a picture: anything that is not a number becomes zero.
fn clean(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn get_rows<const N: usize>(r: &mut Reader<'_>, into: &mut [[f32; N]]) -> Result<(), WireError> {
    let bytes = r.take(into.len() * N * 4)?;
    for (row, chunk) in into.iter_mut().zip(bytes.chunks_exact(N * 4)) {
        for (v, b) in row.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *v = clean(f32::from_le_bytes(*b));
        }
    }
    Ok(())
}

/// Most bytes a film's header may take with its light group names.
fn film_header_limit() -> u64 {
    FILM_HEADER_BYTES + MAX_LIGHT_GROUPS as u64 * (4 + MAX_GROUP_NAME as u64)
}

/// The bytes of a film: width, height, sample count and the number of light groups, the groups'
/// names, then its twelve images one after another, then the samples of every pixel and the odd ones
/// among them, then the light group images.
pub fn encode_film(film: &Film) -> Vec<u8> {
    let groups = &film.light_groups[..film.light_groups.len().min(MAX_LIGHT_GROUPS)];
    let per_pixel = FILM_PIXEL_BYTES + GROUP_PIXEL_BYTES * groups.len() as u64;
    let mut out = Vec::with_capacity((film_header_limit() + film.sum.len() as u64 * per_pixel) as usize);
    for v in [film.width, film.height, film.samples, groups.len() as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for g in groups {
        let mut end = g.name.len().min(MAX_GROUP_NAME);
        while end > 0 && !g.name.is_char_boundary(end) {
            end -= 1;
        }
        let name = g.name.as_bytes().get(..end).unwrap_or_default();
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name);
    }
    put_rows(&mut out, &film.sum);
    put_rows(&mut out, &film.albedo);
    put_rows(&mut out, &film.normal);
    for v in &film.depth {
        out.extend_from_slice(&v.to_le_bytes());
    }
    put_rows(&mut out, &film.motion);
    for v in &film.luminance_sq {
        out.extend_from_slice(&v.to_le_bytes());
    }
    put_rows(&mut out, &film.odd);
    put_rows(&mut out, &film.diffuse);
    put_rows(&mut out, &film.specular);
    put_rows(&mut out, &film.emission);
    for v in &film.alpha {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in &film.object_id {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for i in 0..film.sum.len() {
        out.extend_from_slice(&film.count(i).to_le_bytes());
    }
    for i in 0..film.sum.len() {
        out.extend_from_slice(&film.odd_count(i).to_le_bytes());
    }
    for g in groups {
        // A group image of the wrong size is sent as black rather than as a broken film.
        if g.sum.len() == film.sum.len() {
            put_rows(&mut out, &g.sum);
        } else {
            put_rows(&mut out, &vec![[0.0f32; 3]; film.sum.len()]);
        }
    }
    out
}

/// A film from bytes written by [`encode_film`]. The size is checked before anything is set aside.
pub fn decode_film(bytes: &[u8]) -> Result<Film, WireError> {
    let mut r = Reader { bytes };
    let (width, height, samples, groups) = (r.u32()?, r.u32()?, r.u32()?, r.u32()? as usize);
    if width == 0 || height == 0 || width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE || groups > MAX_LIGHT_GROUPS {
        return Err(WireError::BadFrame);
    }
    let mut names = Vec::with_capacity(groups);
    for _ in 0..groups {
        let n = r.u32()? as usize;
        if n > MAX_GROUP_NAME {
            return Err(WireError::BadFrame);
        }
        names.push(String::from_utf8_lossy(r.take(n)?).into_owned());
    }
    let pixels = u64::from(width) * u64::from(height);
    if r.bytes.len() as u64 != pixels * (FILM_PIXEL_BYTES + GROUP_PIXEL_BYTES * groups as u64) {
        return Err(WireError::BadFrame);
    }
    let mut film = Film::new(width, height).map_err(|_| WireError::BadFrame)?;
    film.samples = samples;
    film.set_light_groups(&names);
    get_rows(&mut r, &mut film.sum)?;
    get_rows(&mut r, &mut film.albedo)?;
    get_rows(&mut r, &mut film.normal)?;
    for v in &mut film.depth {
        *v = clean(r.f32()?);
    }
    get_rows(&mut r, &mut film.motion)?;
    for v in &mut film.luminance_sq {
        *v = clean(r.f32()?);
    }
    get_rows(&mut r, &mut film.odd)?;
    get_rows(&mut r, &mut film.diffuse)?;
    get_rows(&mut r, &mut film.specular)?;
    get_rows(&mut r, &mut film.emission)?;
    for v in &mut film.alpha {
        *v = clean(r.f32()?);
    }
    for v in &mut film.object_id {
        *v = r.u32()?;
    }
    let n = film.sum.len();
    let mut counts = Vec::with_capacity(n);
    for _ in 0..n {
        counts.push(r.u32()?);
    }
    let mut odd_counts = Vec::with_capacity(n);
    for _ in 0..n {
        odd_counts.push(r.u32()?);
    }
    for g in &mut film.light_groups {
        get_rows(&mut r, &mut g.sum)?;
    }
    r.done()?;
    // A pixel cannot hold more samples than the film says it was given, nor more odd ones than it holds.
    if counts.iter().zip(&odd_counts).any(|(c, o)| *c > samples || o > c) {
        return Err(WireError::BadFrame);
    }
    film.set_counts(counts, odd_counts).map_err(|_| WireError::BadFrame)?;
    Ok(film)
}

impl Message {
    fn tag(&self) -> u8 {
        match self {
            Message::Hello { .. } => 1,
            Message::Welcome { .. } => 2,
            Message::Job { .. } => 3,
            Message::Ready(_) => 4,
            Message::Render { .. } => 5,
            Message::Film(_) => 6,
            Message::Failed(_) => 7,
            Message::Bye => 8,
        }
    }

    /// Send the message as one frame.
    pub fn write(&self, w: &mut impl Write) -> Result<(), WireError> {
        let mut body = Vec::new();
        let payload: &[u8] = match self {
            Message::Hello { version, token } => {
                body.extend_from_slice(&version.to_le_bytes());
                let token = token.get(..token.len().min(MAX_TOKEN)).unwrap_or_default();
                body.extend_from_slice(&(token.len() as u32).to_le_bytes());
                body.extend_from_slice(token);
                &body
            }
            Message::Welcome { label } => {
                put_text(&mut body, label);
                &body
            }
            Message::Job { payload } => payload,
            Message::Ready(p) => {
                body.extend_from_slice(&p.fingerprint.to_le_bytes());
                body.extend_from_slice(&p.width.to_le_bytes());
                body.extend_from_slice(&p.height.to_le_bytes());
                for v in p.bounds {
                    body.extend_from_slice(&v.to_le_bytes());
                }
                &body
            }
            Message::Render { first_sample, samples } => {
                body.extend_from_slice(&first_sample.to_le_bytes());
                body.extend_from_slice(&samples.to_le_bytes());
                &body
            }
            Message::Film(film) => {
                body = encode_film(film);
                &body
            }
            Message::Failed(text) => {
                put_text(&mut body, text);
                &body
            }
            Message::Bye => &body,
        };
        let mut header = [0u8; 13];
        header[..4].copy_from_slice(&MAGIC);
        header[4] = self.tag();
        header[5..].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        w.write_all(&header)?;
        w.write_all(payload)?;
        w.flush()?;
        Ok(())
    }

    /// Read one frame. `limits` bounds the two messages whose size the sender chooses.
    pub fn read(r: &mut impl Read, limits: &Limits) -> Result<Message, WireError> {
        let mut header = [0u8; 13];
        r.read_exact(&mut header)?;
        let (magic, rest) = header.split_at(4);
        let (Some(tag), Some(length)) = (rest.first().copied(), rest.get(1..).and_then(|b| <[u8; 8]>::try_from(b).ok())) else {
            return Err(WireError::BadFrame);
        };
        if magic != MAGIC {
            return Err(WireError::BadFrame);
        }
        let length = u64::from_le_bytes(length);
        let text = MAX_TEXT as u64 + 4;
        let allowed = match tag {
            1 => 8 + MAX_TOKEN as u64,
            2 | 7 => text,
            3 => limits.job_bytes,
            4 => 40,
            5 => 8,
            6 => film_header_limit().saturating_add(limits.film_pixels.saturating_mul(FILM_PIXEL_BYTES + GROUP_PIXEL_BYTES * MAX_LIGHT_GROUPS as u64)),
            8 => 0,
            _ => return Err(WireError::BadFrame),
        };
        if length > allowed {
            return Err(WireError::TooLarge(length, allowed));
        }
        let mut body = Vec::new();
        r.take(length).read_to_end(&mut body)?;
        if body.len() as u64 != length {
            return Err(WireError::Io(std::io::ErrorKind::UnexpectedEof.into()));
        }
        let mut b = Reader { bytes: &body };
        let message = match tag {
            1 => {
                let version = b.u32()?;
                let n = b.u32()? as usize;
                if n > MAX_TOKEN {
                    return Err(WireError::BadFrame);
                }
                Message::Hello { version, token: b.take(n)?.to_vec() }
            }
            2 => Message::Welcome { label: b.text()? },
            3 => return Ok(Message::Job { payload: body }),
            4 => {
                let (fingerprint, width, height) = (b.u64()?, b.u32()?, b.u32()?);
                let mut bounds = [0.0f32; 6];
                for v in &mut bounds {
                    *v = b.f32()?;
                }
                Message::Ready(Prepared { fingerprint, width, height, bounds })
            }
            5 => Message::Render { first_sample: b.u32()?, samples: b.u32()? },
            6 => {
                // The length allowed for a film leaves room for light groups; a film without them
                // may still not have more pixels than asked for.
                let film = decode_film(&body)?;
                if u64::from(film.width) * u64::from(film.height) > limits.film_pixels {
                    return Err(WireError::TooLarge(length, allowed));
                }
                return Ok(Message::Film(Box::new(film)));
            }
            7 => Message::Failed(b.text()?),
            _ => Message::Bye,
        };
        b.done()?;
        Ok(message)
    }
}

/// Whether two tokens are equal, in a time that does not depend on where they differ.
pub fn same_token(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8 | u8::from(a.len() != b.len());
    for i in 0..MAX_TOKEN {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0 && a.len() <= MAX_TOKEN
}
