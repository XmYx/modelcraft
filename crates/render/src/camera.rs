//! Orbit camera. Y is up. Angles in radians.

use glam::{Mat4, Vec2, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Perspective,
    Orthographic,
}

/// Fixed views for the four-view layout and the numeric keypad: a perspective view and a flat
/// view from each of the six sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Perspective,
    Front,
    Right,
    Top,
    Back,
    Left,
    Bottom,
}

impl ViewPreset {
    pub fn label(self) -> &'static str {
        match self {
            ViewPreset::Perspective => "Perspective",
            ViewPreset::Front => "Front",
            ViewPreset::Right => "Right",
            ViewPreset::Top => "Top",
            ViewPreset::Back => "Back",
            ViewPreset::Left => "Left",
            ViewPreset::Bottom => "Bottom",
        }
    }

    /// The presets in the order a view menu lists them.
    pub const ALL: [ViewPreset; 7] =
        [ViewPreset::Perspective, ViewPreset::Front, ViewPreset::Back, ViewPreset::Right, ViewPreset::Left, ViewPreset::Top, ViewPreset::Bottom];

    /// Whether the preset looks straight along an axis (every preset but Perspective).
    pub fn is_flat(self) -> bool {
        self != ViewPreset::Perspective
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view (perspective).
    pub fov_y: f32,
    pub projection: Projection,
    /// Turn about the view axis, radians (a camera object looked through may be rolled; the
    /// orbit camera itself stays level).
    pub roll: f32,
    /// The near and far planes of a camera object looked through; `None` picks them from the
    /// distance.
    pub clip: Option<[f32; 2]>,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            target: Vec3::ZERO,
            yaw: 0.6,
            pitch: 0.45,
            distance: 8.0,
            fov_y: 40f32.to_radians(),
            projection: Projection::Perspective,
            roll: 0.0,
            clip: None,
        }
    }
}

impl Camera {
    pub fn preset(p: ViewPreset) -> Camera {
        let mut c = Camera::default();
        match p {
            ViewPreset::Perspective => {}
            ViewPreset::Front => {
                c.yaw = 0.0;
                c.pitch = 0.0;
                c.projection = Projection::Orthographic;
            }
            ViewPreset::Right => {
                c.yaw = std::f32::consts::FRAC_PI_2;
                c.pitch = 0.0;
                c.projection = Projection::Orthographic;
            }
            ViewPreset::Top => {
                c.yaw = 0.0;
                c.pitch = std::f32::consts::FRAC_PI_2 - 1e-3;
                c.projection = Projection::Orthographic;
            }
            ViewPreset::Back => {
                c.yaw = std::f32::consts::PI;
                c.pitch = 0.0;
                c.projection = Projection::Orthographic;
            }
            ViewPreset::Left => {
                c.yaw = -std::f32::consts::FRAC_PI_2;
                c.pitch = 0.0;
                c.projection = Projection::Orthographic;
            }
            ViewPreset::Bottom => {
                c.yaw = 0.0;
                c.pitch = -(std::f32::consts::FRAC_PI_2 - 1e-3);
                c.projection = Projection::Orthographic;
            }
        }
        c
    }

    /// Direction from the target to the eye.
    pub fn back(&self) -> Vec3 {
        Vec3::new(self.pitch.cos() * self.yaw.sin(), self.pitch.sin(), self.pitch.cos() * self.yaw.cos())
    }
    pub fn eye(&self) -> Vec3 {
        self.target + self.back() * self.distance
    }
    /// The up direction on screen: world up, turned by [`Camera::roll`] about the view axis.
    pub fn up(&self) -> Vec3 {
        let forward = -self.back();
        if self.roll == 0.0 || !self.roll.is_finite() {
            return Vec3::Y;
        }
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        glam::Quat::from_axis_angle(forward, -self.roll) * up
    }
    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_at_mat4(self.eye(), self.target, self.up())
    }
    /// The near and far planes: a looked-through camera's own when valid, else from the distance.
    pub fn near_far(&self) -> (f32, f32) {
        if let Some([n, f]) = self.clip
            && n.is_finite()
            && f.is_finite()
            && n > 0.0
            && f > n * 1.0001
        {
            return (n, f);
        }
        let d = self.distance.max(1e-3);
        (d * 0.01, d * 100.0 + 100.0)
    }
    pub fn proj(&self, aspect: f32) -> Mat4 {
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
        let (n, f) = self.near_far();
        match self.projection {
            Projection::Perspective => glam::camera::rh::proj::directx::perspective(self.fov_y, aspect, n, f),
            Projection::Orthographic => {
                let h = self.distance * (self.fov_y * 0.5).tan();
                glam::camera::rh::proj::directx::orthographic(-h * aspect, h * aspect, -h, h, -f, f)
            }
        }
    }
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    /// Turn around the target. The projection stays: an orthographic view orbits orthographic.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx;
        self.pitch = (self.pitch + dy).clamp(-1.55, 1.55);
    }
    /// Pan by a fraction of the view height.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let fwd = -self.back();
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        let scale = self.distance * (self.fov_y * 0.5).tan() * 2.0;
        self.target += (-right * dx + up * dy) * scale;
    }
    pub fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(0.01, 1e5);
        }
    }
    /// Zoom by `factor` towards (below 1) or away from the world point `at`: `at` stays where it
    /// is on screen, as the target and the distance scale about it.
    pub fn zoom_at(&mut self, factor: f32, at: Vec3) {
        if !(factor.is_finite() && factor > 0.0 && at.is_finite()) {
            return;
        }
        let before = self.distance;
        self.zoom(factor);
        let ratio = self.distance / before.max(1e-6);
        self.target = at + (self.target - at) * ratio;
    }

    /// The point under normalised device coordinates `ndc` on the plane through the target that
    /// faces the view: where a zoom to the pointer zooms to. `None` when the ray misses it.
    pub fn point_at_target_depth(&self, ndc: Vec2, aspect: f32) -> Option<Vec3> {
        let (origin, dir) = self.ray(ndc, aspect);
        let n = self.back();
        let denom = dir.dot(n);
        if denom.abs() < 1e-6 {
            return None;
        }
        let t = (self.target - origin).dot(n) / denom;
        let p = origin + dir * t;
        p.is_finite().then_some(p)
    }

    /// Frame a bounding box.
    pub fn frame(&mut self, lo: Vec3, hi: Vec3) {
        if !(lo.is_finite() && hi.is_finite()) || hi.cmplt(lo).any() {
            return;
        }
        self.target = (lo + hi) * 0.5;
        let r = ((hi - lo).length() * 0.5).max(0.05);
        self.distance = r / (self.fov_y * 0.5).sin() * 1.1;
    }

    /// World-space ray through a point in normalised device coordinates (-1..1, y up).
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> (Vec3, Vec3) {
        let inv = self.view_proj(aspect).inverse();
        let near = inv.project_point3(ndc.extend(0.0));
        let far = inv.project_point3(ndc.extend(1.0));
        let origin = if self.projection == Projection::Perspective { self.eye() } else { near - (far - near).normalize_or_zero() * self.distance * 100.0 };
        (origin, (far - near).normalize_or(-self.back()))
    }

    /// World point to normalised device coordinates; `None` behind the camera.
    pub fn project(&self, p: Vec3, aspect: f32) -> Option<Vec2> {
        let c = self.view_proj(aspect) * p.extend(1.0);
        (c.w > 1e-6).then(|| Vec2::new(c.x / c.w, c.y / c.w))
    }

    /// World units per pixel at a point (for constant-size gizmos).
    pub fn world_per_pixel(&self, p: Vec3, viewport_height: f32) -> f32 {
        let h = viewport_height.max(1.0);
        match self.projection {
            Projection::Perspective => (p - self.eye()).length() * (self.fov_y * 0.5).tan() * 2.0 / h,
            Projection::Orthographic => self.distance * (self.fov_y * 0.5).tan() * 2.0 / h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_clip_range_is_used_when_valid() {
        let mut c = Camera::default();
        let auto = c.near_far();
        c.clip = Some([0.5, 40.0]);
        assert_eq!(c.near_far(), (0.5, 40.0));
        for bad in [[0.0, 10.0], [5.0, 1.0], [f32::NAN, 3.0], [1.0, f32::INFINITY]] {
            c.clip = Some(bad);
            assert_eq!(c.near_far(), auto, "{bad:?} falls back");
        }
    }

    #[test]
    fn roll_turns_the_picture_about_the_view_axis() {
        let mut c = Camera { yaw: 0.0, pitch: 0.0, ..Default::default() };
        assert!((c.up() - Vec3::Y).length() < 1e-5);
        c.roll = std::f32::consts::FRAC_PI_2;
        let up = c.up();
        assert!(up.y.abs() < 1e-5 && (up.length() - 1.0).abs() < 1e-5, "a quarter turn lays up sideways: {up:?}");
        assert!(up.dot(-c.back()).abs() < 1e-5, "up stays across the view");
    }

    #[test]
    fn rays_go_through_projected_points() {
        for p in [ViewPreset::Perspective, ViewPreset::Front, ViewPreset::Top] {
            let c = Camera::preset(p);
            let target = Vec3::new(0.3, 0.2, -0.1);
            let ndc = c.project(target, 1.5).unwrap();
            let (o, d) = c.ray(ndc, 1.5);
            let closest = o + d * (target - o).dot(d);
            assert!(closest.distance(target) < 1e-2, "{p:?}: {closest} vs {target}");
        }
    }

    #[test]
    fn navigation_is_bounded() {
        let mut c = Camera::default();
        c.orbit(0.0, 100.0);
        assert!(c.pitch <= 1.55);
        c.zoom(f32::NAN);
        c.zoom(1e-9);
        assert!(c.distance >= 0.01);
        c.frame(Vec3::splat(-1.0), Vec3::splat(1.0));
        assert!(c.distance > 1.0 && c.target == Vec3::ZERO);
        c.pan(0.1, 0.0);
        assert!(c.target != Vec3::ZERO);
    }

    #[test]
    fn each_flat_preset_looks_from_its_side() {
        for (p, side) in [
            (ViewPreset::Front, Vec3::Z),
            (ViewPreset::Back, Vec3::NEG_Z),
            (ViewPreset::Right, Vec3::X),
            (ViewPreset::Left, Vec3::NEG_X),
            (ViewPreset::Top, Vec3::Y),
            (ViewPreset::Bottom, Vec3::NEG_Y),
        ] {
            let c = Camera::preset(p);
            assert!(c.back().dot(side) > 0.99, "{p:?}: {:?}", c.back());
            assert_eq!(c.projection, Projection::Orthographic);
            assert!(p.is_flat());
        }
        assert!(!ViewPreset::Perspective.is_flat());
        assert_eq!(ViewPreset::ALL.len(), 7);
    }

    #[test]
    fn orbiting_an_orthographic_view_keeps_it_orthographic() {
        let mut c = Camera::preset(ViewPreset::Front);
        c.orbit(0.5, 0.2);
        assert_eq!(c.projection, Projection::Orthographic);
    }

    #[test]
    fn zooming_at_a_point_keeps_it_under_the_pointer() {
        for preset in [ViewPreset::Perspective, ViewPreset::Front] {
            let c0 = Camera::preset(preset);
            let ndc = Vec2::new(0.4, -0.3);
            let p = c0.point_at_target_depth(ndc, 1.5).expect("a point");
            let mut c = c0;
            c.zoom_at(0.5, p);
            assert!((c.distance - c0.distance * 0.5).abs() < 1e-4);
            let back = c.project(p, 1.5).expect("in front");
            assert!((back - ndc).length() < 1e-3, "{preset:?}: the point stays put: {back:?}");
        }
        let mut c = Camera::default();
        let t = c.target;
        c.zoom_at(f32::NAN, Vec3::ONE);
        c.zoom_at(0.5, Vec3::splat(f32::INFINITY));
        assert_eq!(c.target, t, "bad input changes nothing");
    }
}
