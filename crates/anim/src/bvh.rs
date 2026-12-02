//! Reading BVH motion-capture files: a joint hierarchy with offsets and channels, then one line
//! of channel values per frame.
//!
//! Written from the format's public description: `HIERARCHY`, a `ROOT` and nested `JOINT`
//! blocks, each with an `OFFSET` (its place in its parent), `CHANNELS` (a count and the channel
//! names) and optionally an `End Site` with its own offset; then `MOTION`, `Frames:`,
//! `Frame Time:` (seconds) and the values, in the order the channels were declared, joint by
//! joint in file order. Rotations are in degrees and apply in the order their channels are
//! listed (the first listed is the outermost). Files are hostile: counts, depth and value totals
//! are bounded, and nothing here panics.

use glam::{EulerRot, Quat, Vec3};

/// Most joints one file holds.
pub const MAX_JOINTS: usize = 1024;
/// Most frames one file holds.
pub const MAX_FRAMES: usize = 1_000_000;
/// Most channel values one file holds (frames × channels).
pub const MAX_VALUES: usize = 50_000_000;
/// Deepest joint nesting.
pub const MAX_DEPTH: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Xposition,
    Yposition,
    Zposition,
    Xrotation,
    Yrotation,
    Zrotation,
}

impl Channel {
    fn parse(s: &str) -> Option<Channel> {
        Some(match s.to_ascii_lowercase().as_str() {
            "xposition" => Channel::Xposition,
            "yposition" => Channel::Yposition,
            "zposition" => Channel::Zposition,
            "xrotation" => Channel::Xrotation,
            "yrotation" => Channel::Yrotation,
            "zrotation" => Channel::Zrotation,
            _ => return None,
        })
    }

    pub fn is_position(self) -> bool {
        matches!(self, Channel::Xposition | Channel::Yposition | Channel::Zposition)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    /// The index of the parent joint (`None` for a root).
    pub parent: Option<usize>,
    /// Where the joint sits in its parent's space at rest.
    pub offset: Vec3,
    pub channels: Vec<Channel>,
    /// The `End Site` offset, when the joint has one (the tip of a chain).
    pub end: Option<Vec3>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub joints: Vec<Joint>,
    /// Seconds per frame.
    pub frame_time: f64,
    /// Per frame, every channel value in file order.
    pub frames: Vec<Vec<f32>>,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum BvhError {
    #[error("not a BVH file: {0}")]
    Malformed(String),
    #[error("the BVH file is too large: {0}")]
    TooLarge(String),
}

fn bad<T>(m: impl Into<String>) -> Result<T, BvhError> {
    Err(BvhError::Malformed(m.into()))
}

fn short(s: &str) -> String {
    s.chars().take(32).collect()
}

struct Tokens<'a> {
    it: std::str::SplitWhitespace<'a>,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Result<&'a str, BvhError> {
        self.it.next().ok_or_else(|| BvhError::Malformed("the file ends early".into()))
    }
    fn expect(&mut self, word: &str) -> Result<(), BvhError> {
        let t = self.next()?;
        if t.eq_ignore_ascii_case(word) { Ok(()) } else { bad(format!("expected {word:?}, found {:?}", short(t))) }
    }
    fn number(&mut self) -> Result<f32, BvhError> {
        let t = self.next()?;
        t.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| BvhError::Malformed(format!("expected a number, found {:?}", short(t))))
    }
    fn count(&mut self, what: &str) -> Result<usize, BvhError> {
        self.next()?.parse().map_err(|_| BvhError::Malformed(format!("{what} needs a count")))
    }
    fn vec3(&mut self) -> Result<Vec3, BvhError> {
        Ok(Vec3::new(self.number()?, self.number()?, self.number()?))
    }
}

impl Motion {
    /// Parse a BVH file.
    pub fn parse(text: &str) -> Result<Motion, BvhError> {
        let mut t = Tokens { it: text.split_whitespace() };
        t.expect("HIERARCHY")?;
        let mut joints: Vec<Joint> = Vec::new();
        // Open blocks: the joint index, or `None` for an End Site.
        let mut stack: Vec<Option<usize>> = Vec::new();
        loop {
            let word = t.next()?;
            match word.to_ascii_uppercase().as_str() {
                "ROOT" | "JOINT" => {
                    let is_root = word.eq_ignore_ascii_case("ROOT");
                    if joints.len() >= MAX_JOINTS {
                        return Err(BvhError::TooLarge(format!("more than {MAX_JOINTS} joints")));
                    }
                    let name: String = t.next()?.chars().take(256).collect();
                    let parent = match (is_root, stack.last()) {
                        (true, None) => None,
                        (false, Some(Some(p))) => Some(*p),
                        _ => return bad(format!("{} {:?} is in the wrong place", word.to_ascii_uppercase(), short(&name))),
                    };
                    t.expect("{")?;
                    if stack.len() >= MAX_DEPTH {
                        return Err(BvhError::TooLarge(format!("joints nest more than {MAX_DEPTH} deep")));
                    }
                    joints.push(Joint { name, parent, offset: Vec3::ZERO, channels: Vec::new(), end: None });
                    stack.push(Some(joints.len() - 1));
                }
                "END" => {
                    t.expect("Site")?;
                    t.expect("{")?;
                    if !matches!(stack.last(), Some(Some(_))) {
                        return bad("an End Site outside a joint");
                    }
                    stack.push(None);
                }
                "OFFSET" => {
                    let v = t.vec3()?;
                    match stack.last().copied() {
                        Some(Some(j)) => {
                            if let Some(joint) = joints.get_mut(j) {
                                joint.offset = v;
                            }
                        }
                        Some(None) => {
                            let owner = stack.iter().rev().nth(1).copied().flatten();
                            if let Some(joint) = owner.and_then(|j| joints.get_mut(j)) {
                                joint.end = Some(v);
                            }
                        }
                        None => return bad("an OFFSET outside a joint"),
                    }
                }
                "CHANNELS" => {
                    let n = t.count("CHANNELS")?;
                    if n > 6 {
                        return bad(format!("a joint has {n} channels; BVH has at most 6"));
                    }
                    let Some(Some(j)) = stack.last().copied() else { return bad("CHANNELS outside a joint") };
                    let mut list = Vec::with_capacity(n);
                    for _ in 0..n {
                        let name = t.next()?;
                        list.push(Channel::parse(name).ok_or_else(|| BvhError::Malformed(format!("no channel {:?}", short(name))))?);
                    }
                    if let Some(joint) = joints.get_mut(j) {
                        joint.channels = list;
                    }
                }
                "}" => {
                    if stack.pop().is_none() {
                        return bad("a closing brace too many");
                    }
                }
                "MOTION" => {
                    if !stack.is_empty() {
                        return bad("MOTION before every joint is closed");
                    }
                    break;
                }
                _ => return bad(format!("unexpected {:?}", short(word))),
            }
        }
        if joints.is_empty() {
            return bad("no joints");
        }
        t.expect("Frames:")?;
        let count = t.count("Frames:")?;
        t.expect("Frame")?;
        t.expect("Time:")?;
        let frame_time = f64::from(t.number()?);
        if frame_time <= 0.0 {
            return bad("the frame time must be above zero");
        }
        let per_frame: usize = joints.iter().map(|j| j.channels.len()).sum();
        if count > MAX_FRAMES || count.saturating_mul(per_frame) > MAX_VALUES {
            return Err(BvhError::TooLarge(format!("{count} frames of {per_frame} values")));
        }
        let mut frames = Vec::with_capacity(count);
        for f in 0..count {
            let mut row = Vec::with_capacity(per_frame);
            for _ in 0..per_frame {
                row.push(t.number().map_err(|e| BvhError::Malformed(format!("frame {f}: {e}")))?);
            }
            frames.push(row);
        }
        Ok(Motion { joints, frame_time, frames })
    }

    /// Where each joint's values start in a frame's row.
    pub fn columns(&self) -> Vec<usize> {
        let mut at = 0;
        self.joints
            .iter()
            .map(|j| {
                let start = at;
                at += j.channels.len();
                start
            })
            .collect()
    }

    /// The local translation and rotation of joint `j` at frame `f`: the offset (replaced by the
    /// position channels when the joint has them) and the rotation channels composed in their
    /// listed order. `columns` is [`Motion::columns`].
    pub fn local(&self, j: usize, f: usize, columns: &[usize]) -> (Vec3, Quat) {
        let Some(joint) = self.joints.get(j) else { return (Vec3::ZERO, Quat::IDENTITY) };
        let row = self.frames.get(f).map(Vec::as_slice).unwrap_or(&[]);
        let start = columns.get(j).copied().unwrap_or(0);
        let mut pos = if joint.channels.iter().any(|c| c.is_position()) { Vec3::ZERO } else { joint.offset };
        let mut rot = Quat::IDENTITY;
        for (k, c) in joint.channels.iter().enumerate() {
            let v = row.get(start + k).copied().unwrap_or(0.0);
            match c {
                Channel::Xposition => pos.x = v,
                Channel::Yposition => pos.y = v,
                Channel::Zposition => pos.z = v,
                Channel::Xrotation => rot *= Quat::from_rotation_x(v.to_radians()),
                Channel::Yrotation => rot *= Quat::from_rotation_y(v.to_radians()),
                Channel::Zrotation => rot *= Quat::from_rotation_z(v.to_radians()),
            }
        }
        (pos, rot.normalize())
    }
}

/// XYZ Euler angles in degrees of `q` (the order the scene's rotation attributes use), each moved
/// by whole turns to within a half turn of `near`, so curves do not jump between frames.
pub fn euler_xyz_near(q: Quat, near: Option<[f32; 3]>) -> [f32; 3] {
    let (x, y, z) = q.to_euler(EulerRot::XYZ);
    let mut e = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
    if let Some(prev) = near {
        for (v, p) in e.iter_mut().zip(prev) {
            *v += ((p - *v) / 360.0).round() * 360.0;
        }
    }
    e
}

#[cfg(test)]
#[path = "bvh_tests.rs"]
mod tests;
