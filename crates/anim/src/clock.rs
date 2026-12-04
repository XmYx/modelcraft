//! Scene time: the frame rate, the playback range and playback itself.

use serde::{Deserialize, Serialize};

pub const MIN_FPS: f64 = 1.0;
pub const MAX_FPS: f64 = 1000.0;
/// Frames stay within ± this bound (about 11 hours at 24 fps), so frame arithmetic stays exact.
pub const MAX_FRAME: f64 = 1_000_000.0;

fn default_fps() -> f64 {
    24.0
}
fn default_end() -> f64 {
    120.0
}

/// Frame rate and playback range of a scene.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeSettings {
    /// Frames per second.
    #[serde(default = "default_fps")]
    pub fps: f64,
    /// First frame of the playback range.
    #[serde(default)]
    pub start: f64,
    /// Last frame of the playback range (never before `start`).
    #[serde(default = "default_end")]
    pub end: f64,
}

impl Default for TimeSettings {
    fn default() -> Self {
        TimeSettings { fps: default_fps(), start: 0.0, end: default_end() }
    }
}

impl TimeSettings {
    /// Replace non-finite or out-of-range parts.
    pub fn sanitized(mut self) -> TimeSettings {
        self.fps = if self.fps.is_finite() { self.fps.clamp(MIN_FPS, MAX_FPS) } else { default_fps() };
        self.start = clamp_frame(self.start);
        self.end = clamp_frame(self.end).max(self.start);
        self
    }
    pub fn seconds(&self, frame: f64) -> f64 {
        frame / self.fps.max(MIN_FPS)
    }
    pub fn frame_at(&self, seconds: f64) -> f64 {
        seconds * self.fps
    }
    /// Length of the range in frames.
    pub fn span(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }
    pub fn clamp(&self, frame: f64) -> f64 {
        clamp_frame(frame).clamp(self.start, self.end.max(self.start))
    }
}

/// The entry of [`SPEEDS`] nearest to `s` (on a log scale).
fn nearest_speed(s: f64) -> f64 {
    let mut best: f64 = 1.0;
    for c in SPEEDS {
        if (c.ln() - s.ln()).abs() < (best.ln() - s.ln()).abs() {
            best = c;
        }
    }
    best
}

/// A finite frame within ±[`MAX_FRAME`] (0 for a non-finite input).
pub fn clamp_frame(frame: f64) -> f64 {
    if frame.is_finite() { frame.clamp(-MAX_FRAME, MAX_FRAME) } else { 0.0 }
}

/// What playback does at the end of the range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    /// Stop on the last frame.
    Once,
    /// Jump back to the first frame.
    #[default]
    Loop,
    /// Turn around and play backwards.
    PingPong,
}

/// The playback speeds offered, as multiples of the scene's frame rate.
pub const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

/// Playback state. [`Playback::advance`] moves a frame by elapsed wall-clock time, or by one
/// frame a pass in [`Playback::every_frame`] mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    pub playing: bool,
    /// `1.0` forwards, `-1.0` backwards; other magnitudes change the speed.
    pub rate: f64,
    pub mode: LoopMode,
    /// Show whole frames only (the usual way to play keyed animation).
    pub whole_frames: bool,
    /// Every pass shows the next frame (or the previous one backwards), never skipping, however
    /// long a frame took to draw; off, playback keeps to the clock and skips frames to keep up.
    pub every_frame: bool,
    /// Time not yet turned into a whole frame.
    carry: f64,
    /// The frame playback started from, which Stop returns to.
    started_at: Option<f64>,
}

impl Default for Playback {
    fn default() -> Self {
        Playback { playing: false, rate: 1.0, mode: LoopMode::Loop, whole_frames: true, every_frame: false, carry: 0.0, started_at: None }
    }
}

impl Playback {
    /// Play forwards at the current speed.
    pub fn play(&mut self) {
        self.playing = true;
        self.carry = 0.0;
        self.rate = self.speed();
    }
    /// Play backwards at the current speed.
    pub fn play_backwards(&mut self) {
        self.play();
        self.rate = -self.rate;
    }
    /// Pause: the playhead stays where it is.
    pub fn stop(&mut self) {
        self.playing = false;
        self.carry = 0.0;
    }
    pub fn toggle(&mut self) {
        if self.playing { self.stop() } else { self.play() }
    }
    /// Remember `frame` as where playback started, for [`Playback::stop_and_return`].
    pub fn start_from(&mut self, frame: f64) {
        self.started_at = Some(clamp_frame(frame));
    }
    /// Stop, and give the frame playback started from (if it was recorded) to go back to.
    pub fn stop_and_return(&mut self) -> Option<f64> {
        self.stop();
        self.started_at.take()
    }
    /// Playing backwards.
    pub fn backwards(&self) -> bool {
        self.rate < 0.0
    }
    /// The speed: the magnitude of the rate, one of [`SPEEDS`] (1 for a broken rate).
    pub fn speed(&self) -> f64 {
        let m = self.rate.abs();
        if m.is_finite() && m > 0.0 { nearest_speed(m) } else { 1.0 }
    }
    /// Set the speed (snapped to [`SPEEDS`]), keeping the direction.
    pub fn set_speed(&mut self, speed: f64) {
        let s = if speed.is_finite() && speed > 0.0 { nearest_speed(speed) } else { 1.0 };
        self.rate = if self.backwards() { -s } else { s };
    }
    /// The next speed up or down the list (`steps` places, clamped at its ends).
    pub fn step_speed(&mut self, steps: i32) {
        let i = SPEEDS.iter().position(|s| *s == self.speed()).unwrap_or(2) as i64 + i64::from(steps);
        let i = i.clamp(0, SPEEDS.len() as i64 - 1) as usize;
        self.set_speed(SPEEDS.get(i).copied().unwrap_or(1.0));
    }

    /// The frame after `dt` seconds of playback from `frame`. Stops itself at the end of the
    /// range in [`LoopMode::Once`]. A long pause (a stalled window) never skips more than one
    /// pass over the range.
    pub fn advance(&mut self, frame: f64, dt: f64, time: &TimeSettings) -> f64 {
        if !self.playing || !dt.is_finite() || dt <= 0.0 {
            return frame;
        }
        let time = time.sanitized();
        let span = time.span();
        if span <= 0.0 {
            self.stop();
            return time.start;
        }
        let mut step = dt * time.fps * self.rate + self.carry;
        if self.every_frame {
            self.carry = 0.0;
            step = if self.rate < 0.0 { -1.0 } else { 1.0 };
        } else if self.whole_frames {
            let whole = step.trunc();
            self.carry = step - whole;
            step = whole;
            if step == 0.0 {
                return frame;
            }
        } else {
            self.carry = 0.0;
        }
        // In a range of `span` frames, frame `end` and frame `start` are distinct when looping:
        // a loop is `span + 1` whole frames long, a ping-pong `2·span`.
        let x = clamp_frame(frame) - time.start + step.clamp(-4.0 * span - 4.0, 4.0 * span + 4.0);
        match self.mode {
            LoopMode::Once => {
                if x >= span || x <= 0.0 {
                    let end = if x >= span { time.end } else { time.start };
                    if (self.rate > 0.0) == (x >= span) {
                        self.stop();
                    }
                    return end;
                }
                time.start + x
            }
            LoopMode::Loop => {
                let period = if self.whole_frames { span + 1.0 } else { span };
                time.start + x.rem_euclid(period)
            }
            LoopMode::PingPong => {
                let y = x.rem_euclid(2.0 * span);
                if y > span {
                    self.rate = -self.rate;
                    time.start + 2.0 * span - y
                } else {
                    if x < 0.0 || x >= 2.0 * span {
                        // Bounced off the start (or went all the way round): direction unchanged
                        // only after an even number of bounces.
                        let bounces = (x / span).floor() as i64;
                        if bounces.rem_euclid(2) != 0 {
                            self.rate = -self.rate;
                        }
                    }
                    time.start + y
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_repaired() {
        let t = TimeSettings { fps: f64::NAN, start: 50.0, end: 10.0 }.sanitized();
        assert_eq!((t.fps, t.start, t.end), (24.0, 50.0, 50.0));
        let t = TimeSettings { fps: 1e9, start: f64::INFINITY, end: -f64::INFINITY }.sanitized();
        assert_eq!((t.fps, t.start, t.end), (MAX_FPS, 0.0, 0.0));
        let t = TimeSettings::default();
        assert_eq!(t.seconds(48.0), 2.0);
        assert_eq!(t.frame_at(0.5), 12.0);
        assert_eq!(t.clamp(500.0), 120.0);
    }

    #[test]
    fn playback_runs_at_the_scene_rate_in_whole_frames() {
        let time = TimeSettings { fps: 24.0, start: 0.0, end: 48.0 };
        let mut p = Playback::default();
        assert_eq!(p.advance(0.0, 1.0, &time), 0.0, "stopped");
        p.play();
        let mut f = 0.0;
        // 60 display frames = one second = 24 scene frames.
        for _ in 0..60 {
            f = p.advance(f, 1.0 / 60.0, &time);
            assert_eq!(f, f.round());
        }
        assert!((f - 24.0).abs() <= 1.0, "{f}");
        p.whole_frames = false;
        assert!((p.advance(10.0, 0.01, &time) - 10.24).abs() < 1e-9);
    }

    #[test]
    fn every_frame_steps_one_frame_a_pass_whatever_the_time() {
        let time = TimeSettings { fps: 24.0, start: 0.0, end: 100.0 };
        let mut p = Playback { every_frame: true, ..Playback::default() };
        p.play();
        // A slow pass (half a second) and a fast one each show exactly the next frame.
        assert_eq!(p.advance(10.0, 0.5, &time), 11.0);
        assert_eq!(p.advance(11.0, 0.001, &time), 12.0);
        // Backwards one frame a pass; a zero or broken time step shows nothing new.
        p.play_backwards();
        assert_eq!(p.advance(12.0, 3.0, &time), 11.0);
        assert_eq!(p.advance(11.0, 0.0, &time), 11.0);
        assert_eq!(p.advance(11.0, f64::NAN, &time), 11.0);
        // Loop modes still apply at the ends.
        assert_eq!(p.advance(0.0, 0.1, &time), 100.0);
        p.mode = LoopMode::Once;
        assert_eq!(p.advance(0.0, 0.1, &time), 0.0);
        assert!(!p.playing, "stops at the start when playing backwards once");
    }

    #[test]
    fn play_backwards_speed_and_stop_return() {
        let time = TimeSettings { fps: 10.0, start: 0.0, end: 100.0 };
        let mut p = Playback::default();
        p.play_backwards();
        assert!(p.backwards() && p.playing);
        assert_eq!(p.advance(50.0, 1.0, &time), 40.0);
        // Play always plays forwards, at the same speed.
        p.set_speed(2.0);
        assert_eq!(p.rate, -2.0);
        p.play();
        assert_eq!(p.rate, 2.0);
        assert_eq!(p.advance(50.0, 1.0, &time), 70.0);
        // Speeds snap to the list and stop at its ends.
        p.set_speed(3.1);
        assert_eq!(p.speed(), 4.0);
        p.step_speed(1);
        assert_eq!(p.speed(), 4.0);
        for _ in 0..10 {
            p.step_speed(-1);
        }
        assert_eq!(p.speed(), 0.25);
        p.set_speed(f64::NAN);
        assert_eq!(p.speed(), 1.0);
        p.rate = f64::INFINITY;
        assert_eq!(p.speed(), 1.0);
        // Stop returns to where playback started; Pause does not forget it, a second Stop has
        // nothing to return to.
        p.start_from(12.0);
        p.play();
        p.stop();
        assert_eq!(p.stop_and_return(), Some(12.0));
        assert!(!p.playing);
        assert_eq!(p.stop_and_return(), None);
        p.start_from(f64::NAN);
        assert_eq!(p.stop_and_return(), Some(0.0));
    }

    #[test]
    fn loop_modes() {
        let time = TimeSettings { fps: 10.0, start: 10.0, end: 20.0 };
        let mut p = Playback::default();
        p.play();
        // Looping shows frame 20, then frame 10.
        assert_eq!(p.advance(19.0, 0.1, &time), 20.0);
        assert_eq!(p.advance(20.0, 0.1, &time), 10.0);
        p.mode = LoopMode::Once;
        assert_eq!(p.advance(19.0, 0.5, &time), 20.0);
        assert!(!p.playing, "stops at the end");
        p.mode = LoopMode::PingPong;
        p.play();
        assert_eq!(p.advance(19.0, 0.3, &time), 18.0);
        assert_eq!(p.rate, -1.0);
        assert_eq!(p.advance(11.0, 0.3, &time), 12.0);
        assert_eq!(p.rate, 1.0);
        // A stalled frame or an empty range cannot hang or escape the range.
        let f = p.advance(15.0, 1e12, &time);
        assert!((10.0..=20.0).contains(&f));
        let empty = TimeSettings { fps: 24.0, start: 5.0, end: 5.0 };
        assert_eq!(p.advance(5.0, 1.0, &empty), 5.0);
        assert!(!p.playing);
    }
}
