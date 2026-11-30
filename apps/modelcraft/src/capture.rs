//! Viewport preview capture: what the Capture Preview window writes.
//!
//! The window steps through the frames, takes a screenshot of the window after each frame is
//! drawn, cuts the active view out of it ([`crop`]) and hands the picture to a [`Sink`]: numbered
//! PNG files ([`frame_path`]) or an H.264 MP4 movie ([`Movie`], craft-video's encoder in
//! craft-media's MP4 muxer). Nothing here draws or holds a window, so it is tested on plain
//! pictures.

use std::path::{Path, PathBuf};

use egui::{Color32, ColorImage, Rect};

/// Most frames one capture takes.
pub const MAX_FRAMES: usize = 100_000;
/// Longest side of a captured picture, in pixels.
pub const MAX_SIDE: usize = 8192;
/// Smallest side a movie takes (4:2:0 needs even sides, the encoder a macroblock).
pub const MIN_MOVIE_SIDE: usize = 16;

/// The part of a window screenshot inside `rect` (in points), at `pixels_per_point`, trimmed to
/// even sides when `even`. `None` when nothing of it is on the picture.
pub fn crop(img: &ColorImage, rect: Rect, pixels_per_point: f32, even: bool) -> Option<ColorImage> {
    let [w, h] = img.size;
    let ppp = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let px = |v: f32, max: usize| -> usize { if v.is_finite() { (v * ppp).round().clamp(0.0, max as f32) as usize } else { 0 } };
    let (x0, x1) = (px(rect.min.x, w), px(rect.max.x, w));
    let (y0, y1) = (px(rect.min.y, h), px(rect.max.y, h));
    let (mut cw, mut ch) = (x1.saturating_sub(x0).min(MAX_SIDE), y1.saturating_sub(y0).min(MAX_SIDE));
    if even {
        cw &= !1;
        ch &= !1;
    }
    if cw == 0 || ch == 0 {
        return None;
    }
    let mut pixels = Vec::with_capacity(cw * ch);
    for y in y0..y0 + ch {
        let row = img.pixels.get(y * w + x0..y * w + x0 + cw)?;
        pixels.extend_from_slice(row);
    }
    Some(ColorImage::new([cw, ch], pixels))
}

/// `base` with the frame number before its extension: `shot.png`, 12 → `shot_0012.png`.
pub fn frame_path(base: &Path, frame: i64) -> PathBuf {
    let stem = base.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("preview");
    let name = if frame < 0 { format!("{stem}_-{:04}.png", frame.unsigned_abs()) } else { format!("{stem}_{frame:04}.png") };
    base.with_file_name(name)
}

/// BT.709 limited-range 4:2:0 planes of a picture, cut to even sides (alpha is ignored; each
/// chroma sample is the mean of its four pixels).
pub fn to_yuv420(img: &ColorImage) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let stride = img.size[0];
    let (w, h) = (img.size[0] & !1, img.size[1] & !1);
    let rgb = |row: usize, col: usize| {
        let c = img.pixels.get(row * stride + col).copied().unwrap_or(Color32::BLACK);
        [f32::from(c.r()), f32::from(c.g()), f32::from(c.b())]
    };
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let mut y = Vec::with_capacity(w * h);
    for row in 0..h {
        for col in 0..w {
            y.push(byte(16.0 + luma(rgb(row, col)) * (219.0 / 255.0)));
        }
    }
    let mut u = Vec::with_capacity((w / 2) * (h / 2));
    let mut v = Vec::with_capacity((w / 2) * (h / 2));
    for row in 0..h / 2 {
        for col in 0..w / 2 {
            let mut m = [0.0f32; 3];
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let c = rgb(row * 2 + dy, col * 2 + dx);
                for (acc, x) in m.iter_mut().zip(c) {
                    *acc += x / 4.0;
                }
            }
            let l = luma(m);
            u.push(byte(128.0 + 224.0 / 255.0 * (m[2] - l) / 1.8556));
            v.push(byte(128.0 + 224.0 / 255.0 * (m[0] - l) / 1.5748));
        }
    }
    (y, u, v)
}

/// An H.264 MP4 being written: pictures go in one by one, [`Movie::finish`] closes it. It is
/// written next to its path as `<name>.part` and renamed when finished, so a cancelled or failed
/// capture never leaves a broken movie under the chosen name.
pub struct Movie {
    mux: craft_media::isobmff::Mp4Writer<std::fs::File>,
    enc: Box<craft_video::h264::Encoder>,
    track: usize,
    size: [usize; 2],
    index: i64,
    part: PathBuf,
    path: PathBuf,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Movie {
    /// Start a movie of `size` pictures (even sides from [`MIN_MOVIE_SIDE`] to [`MAX_SIDE`]) at
    /// `fps` (1 to 240).
    pub fn create(path: &Path, size: [usize; 2], fps: u32) -> Result<Movie, String> {
        use craft_media::isobmff::{Brand, Mp4Writer, TrackConfig, WriterOptions};
        use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, RateControl};
        let [w, h] = size;
        if w % 2 == 1 || h % 2 == 1 || w < MIN_MOVIE_SIDE || h < MIN_MOVIE_SIDE || w > MAX_SIDE || h > MAX_SIDE {
            return Err(format!("a movie needs even sides from {MIN_MOVIE_SIDE} to {MAX_SIDE} pixels, not {w}×{h}"));
        }
        let fps = fps.clamp(1, 240);
        let mut cfg = EncoderConfig::new(w as u32, h as u32, fps, 1);
        cfg.format = PacketFormat::LengthPrefixed;
        cfg.bframes = 0;
        cfg.keyint = fps * 2;
        cfg.rate = RateControl::Crf(20.0);
        cfg.writer = format!("ModelCraft {}", env!("CARGO_PKG_VERSION"));
        let enc = Box::new(Encoder::new(cfg).map_err(err)?);
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let file = std::fs::File::create(&part).map_err(err)?;
        let started = (|| {
            let mut mux = Mp4Writer::new(file, WriterOptions::new(Brand::Mp4)).map_err(err)?;
            let track = mux.add_track(TrackConfig::new(Self::entry(&enc, w, h)?, fps)).map_err(err)?;
            Ok::<_, String>((mux, track))
        })();
        match started {
            Ok((mux, track)) => Ok(Movie { mux, enc, track, size, index: 0, part, path: path.to_path_buf() }),
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    }

    fn entry(enc: &craft_video::h264::Encoder, w: usize, h: usize) -> Result<craft_media::isobmff::SampleEntry, String> {
        use craft_media::isobmff::{AvcConfig, SampleEntry};
        Ok(SampleEntry::avc(AvcConfig::parse(&enc.avcc()).map_err(err)?, w as u16, h as u16))
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// Pictures added so far.
    pub fn frames(&self) -> i64 {
        self.index
    }

    fn write(&mut self, packets: Vec<craft_video::h264::Packet>) -> Result<(), String> {
        use craft_media::isobmff::WriteSample;
        for pk in packets {
            let composition_offset = (pk.pts - pk.dts).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            self.mux.write_sample(self.track, WriteSample { data: &pk.data, duration: 1, composition_offset, is_sync: pk.keyframe }).map_err(err)?;
        }
        Ok(())
    }

    /// Add one picture of the movie's size.
    pub fn add(&mut self, img: &ColorImage) -> Result<(), String> {
        if img.size != self.size {
            return Err(format!("a picture of {}×{} does not fit a {}×{} movie", img.size[0], img.size[1], self.size[0], self.size[1]));
        }
        let (y, u, v) = to_yuv420(img);
        let w = self.size[0];
        let frame = craft_video::h264::YuvFrame { y: &y, u: &u, v: &v, y_stride: w, uv_stride: w / 2 };
        let packets = self.enc.encode(&frame, self.index).map_err(err)?;
        self.index += 1;
        self.write(packets)
    }

    /// Write what the encoder still holds, close the file and give it its name.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        let packets = self.enc.flush();
        let done = (|| {
            self.write(packets)?;
            let entry = Self::entry(&self.enc, self.size[0], self.size[1])?;
            self.mux.set_sample_entry(self.track, entry).map_err(err)?;
            Ok::<_, String>(())
        })();
        if let Err(e) = done {
            self.abandon();
            return Err(e);
        }
        let Movie { mux, part, path, .. } = self;
        let file = match mux.finish() {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(err(e));
            }
        };
        file.sync_all().map_err(err)?;
        drop(file);
        std::fs::rename(&part, &path).map_err(err)?;
        Ok(path)
    }

    /// Stop without a movie: the part file is removed.
    pub fn abandon(self) {
        let Movie { mux, part, .. } = self;
        drop(mux);
        let _ = std::fs::remove_file(part);
    }
}

/// Where captured pictures go.
pub enum Sink {
    /// Numbered PNG files named after this path.
    Pictures(PathBuf),
    /// One movie; created on the first picture, when its size is known.
    Movie { path: PathBuf, fps: u32, movie: Option<Movie> },
}

impl Sink {
    /// A movie for `.mp4` paths, numbered pictures otherwise.
    pub fn for_path(path: &Path, fps: f64) -> Sink {
        let movie = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
        if movie {
            let fps = if fps.is_finite() { fps.round().clamp(1.0, 240.0) as u32 } else { 24 };
            Sink::Movie { path: path.to_path_buf(), fps, movie: None }
        } else {
            Sink::Pictures(path.to_path_buf())
        }
    }

    /// Whether pictures for this sink need even sides.
    pub fn even(&self) -> bool {
        matches!(self, Sink::Movie { .. })
    }

    /// Store the picture of scene frame `frame`.
    pub fn add(&mut self, frame: i64, img: &ColorImage) -> Result<(), String> {
        match self {
            Sink::Pictures(base) => crate::viewport::save_png(&frame_path(base, frame), img),
            Sink::Movie { path, fps, movie } => {
                if movie.is_none() {
                    *movie = Some(Movie::create(path, img.size, *fps)?);
                }
                match movie {
                    Some(m) => m.add(img),
                    None => Err("the movie could not be started".into()),
                }
            }
        }
    }

    /// Close the sink: the movie's path, or the first picture's.
    pub fn finish(self, first: i64) -> Result<PathBuf, String> {
        match self {
            Sink::Pictures(base) => Ok(frame_path(&base, first)),
            Sink::Movie { movie: Some(m), .. } => m.finish(),
            Sink::Movie { .. } => Err("no picture was captured".into()),
        }
    }

    /// Stop early: a half-written movie is removed (pictures already written stay).
    pub fn abandon(self) {
        if let Sink::Movie { movie: Some(m), .. } = self {
            m.abandon();
        }
    }
}
