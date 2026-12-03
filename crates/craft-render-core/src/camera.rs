//! Cameras: perspective (pinhole or thin lens) and orthographic.

use craft_render_bvh::Ray;
use glam::{Vec2, Vec3, Vec3A};

use crate::math::concentric_disk;

/// A camera looking from `eye` at `target`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    /// Vertical field of view in radians (perspective).
    pub fov_y: f32,
    /// `Some(height)` makes the camera orthographic, seeing `height` world units vertically.
    pub ortho_height: Option<f32>,
    /// Lens radius in world units; zero is a pinhole (everything in focus).
    pub aperture_radius: f32,
    /// Distance from the eye to the plane in perfect focus.
    pub focus_distance: f32,
    /// Number of straight blades the aperture has (3 to 16), which gives out-of-focus highlights
    /// that many sides; 0 is a round opening.
    pub blades: u32,
    /// Turn of the blade polygon, radians.
    pub blade_rotation: f32,
    /// Radial lens distortion: positive bows straight lines outwards from the centre (barrel),
    /// negative inwards (pincushion). The image plane point at radius r (in units of half the
    /// picture height) is moved to `r · (1 + k·r²)`.
    pub distortion: f32,
    /// What every sample's radiance is multiplied by: the camera's white balance (ones for none).
    pub white_balance: Vec3,
}

/// Most aperture blades.
pub const MAX_BLADES: u32 = 16;

impl Default for Camera {
    fn default() -> Self {
        Camera {
            eye: Vec3::new(0.0, 1.0, 5.0),
            target: Vec3::ZERO,
            up: Vec3::Y,
            fov_y: 40f32.to_radians(),
            ortho_height: None,
            aperture_radius: 0.0,
            focus_distance: 5.0,
            blades: 0,
            blade_rotation: 0.0,
            distortion: 0.0,
            white_balance: Vec3::ONE,
        }
    }
}

/// A ray cone for choosing mip levels (Akenine-Möller et al., "Texture Level of Detail
/// Strategies for Real-Time Ray Tracing", Ray Tracing Gems, 2019): the cone's width where the
/// ray starts, in world units, and how much it widens per unit of distance (its spread angle,
/// small-angle approximation). The zero cone reads every map at full size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RayCone {
    pub width: f32,
    pub spread: f32,
}

/// Grazing angles widen a footprint by at most 1 / this cosine.
pub const MIN_CONE_COSINE: f32 = 0.05;
/// Most a cone's spread grows to (radians per unit of distance).
pub const MAX_CONE_SPREAD: f32 = 4.0;

impl RayCone {
    pub const ZERO: RayCone = RayCone { width: 0.0, spread: 0.0 };

    /// The width of the footprint on a surface the ray meets at distance `t`, where the cosine
    /// between the ray and the surface normal is `cos`. 0 for anything not finite.
    #[inline]
    pub fn footprint(self, t: f32, cos: f32) -> f32 {
        let f = (self.width + self.spread * t).abs() / cos.abs().max(MIN_CONE_COSINE);
        if f.is_finite() { f } else { 0.0 }
    }

    /// The cone of a ray that goes straight on from distance `t` (a cut-out passed).
    #[inline]
    pub fn advanced(self, t: f32) -> RayCone {
        let width = self.width + self.spread * t;
        RayCone { width: if width.is_finite() { width } else { 0.0 }, spread: self.spread }
    }

    /// The cone of the ray that leaves a surface met at distance `t` by a lobe of microfacet
    /// width `alpha` (1 for a diffuse bounce, 0 for a mirror): the spread grows by `2 × alpha`,
    /// as a reflection about a surface whose normals vary by `alpha` would.
    #[inline]
    pub fn scattered(self, t: f32, alpha: f32) -> RayCone {
        let a = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 };
        let next = self.advanced(t);
        RayCone { width: next.width, spread: (next.spread + 2.0 * a).min(MAX_CONE_SPREAD) }
    }
}

/// A camera resolved for one image aspect ratio.
#[derive(Clone, Copy, Debug)]
pub struct PreparedCamera {
    origin: Vec3A,
    right: Vec3A,
    up: Vec3A,
    forward: Vec3A,
    half_w: f32,
    half_h: f32,
    ortho: bool,
    aperture: f32,
    focus: f32,
    blades: u32,
    blade_rotation: f32,
    distortion: f32,
    white_balance: Vec3A,
}

/// A [`PreparedCamera`] as plain numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraData {
    pub origin: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    /// Half the image plane's size at distance 1 (perspective) or in world units (orthographic).
    pub half_width: f32,
    pub half_height: f32,
    pub orthographic: bool,
    pub aperture_radius: f32,
    pub focus_distance: f32,
    /// 0 for a round aperture, else 3 to [`MAX_BLADES`].
    pub blades: u32,
    pub blade_rotation: f32,
    pub distortion: f32,
    pub white_balance: [f32; 3],
}

impl Camera {
    /// Resolve for `aspect` (width / height). Degenerate values are repaired, never rejected.
    pub fn prepare(&self, aspect: f32) -> PreparedCamera {
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
        let eye = if self.eye.is_finite() { self.eye } else { Vec3::new(0.0, 0.0, 5.0) };
        let target = if self.target.is_finite() { self.target } else { Vec3::ZERO };
        let forward = (target - eye).try_normalize().unwrap_or(Vec3::NEG_Z);
        let up_hint = if self.up.is_finite() { self.up } else { Vec3::Y };
        let right = forward.cross(up_hint).try_normalize().unwrap_or_else(|| forward.any_orthonormal_vector());
        let up = right.cross(forward);
        let fov = if self.fov_y.is_finite() { self.fov_y.clamp(1e-3, 3.1) } else { 0.7 };
        let (half_h, ortho) = match self.ortho_height {
            Some(h) if h.is_finite() && h > 0.0 => (h * 0.5, true),
            _ => ((fov * 0.5).tan(), false),
        };
        let aperture = if self.aperture_radius.is_finite() { self.aperture_radius.max(0.0) } else { 0.0 };
        let focus = if self.focus_distance.is_finite() && self.focus_distance > 1e-6 { self.focus_distance } else { (target - eye).length().max(1e-3) };
        let blades = if self.blades >= 3 { self.blades.min(MAX_BLADES) } else { 0 };
        let blade_rotation = if self.blade_rotation.is_finite() { self.blade_rotation.rem_euclid(std::f32::consts::TAU) } else { 0.0 };
        let distortion = if self.distortion.is_finite() { self.distortion.clamp(-0.5, 0.5) } else { 0.0 };
        let white_balance = Vec3A::from(self.white_balance).to_array().map(|g| if g.is_finite() { g.clamp(0.0, 64.0) } else { 1.0 });
        PreparedCamera {
            origin: eye.into(),
            right: right.into(),
            up: up.into(),
            forward: forward.into(),
            half_w: half_h * aspect,
            half_h,
            ortho,
            aperture,
            focus,
            blades,
            blade_rotation,
            distortion,
            white_balance: Vec3A::from_array(white_balance),
        }
    }
}

/// A uniform point in the regular polygon of `n` sides inscribed in the unit circle, turned by
/// `rotation`, from two uniform numbers: the first picks one of the `n` triangles fanning out of
/// the centre (and is reused within it), the second places the point by its distance.
#[inline]
pub fn polygon_point(u: Vec2, n: u32, rotation: f32) -> Vec2 {
    let n = n.max(3);
    let k = (u.x * n as f32).min(n as f32 - 1e-4);
    let i = k.floor();
    let along = k - i;
    let step = std::f32::consts::TAU / n as f32;
    let a0 = rotation + i * step;
    let (v0, v1) = (Vec2::new(a0.cos(), a0.sin()), Vec2::new((a0 + step).cos(), (a0 + step).sin()));
    // Uniform in the triangle (centre, v0, v1): distance from the centre by the square root.
    (v0 * (1.0 - along) + v1 * along) * u.y.max(0.0).sqrt()
}

impl PreparedCamera {
    /// The ray through `ndc` (x and y in -1..1, y up). `lens` picks the point on the aperture.
    #[inline]
    pub fn ray(&self, ndc: Vec2, lens: Vec2) -> Ray {
        let (mut sx, mut sy) = (ndc.x * self.half_w, ndc.y * self.half_h);
        if self.distortion != 0.0 {
            let (u, v) = (sx / self.half_h, sy / self.half_h);
            let f = 1.0 + self.distortion * (u * u + v * v);
            sx *= f;
            sy *= f;
        }
        if self.ortho {
            let origin = self.origin + self.right * sx + self.up * sy;
            return Ray { origin, dir: self.forward, tmin: 0.0, tmax: f32::INFINITY };
        }
        let dir = self.forward + self.right * sx + self.up * sy;
        if self.aperture <= 0.0 {
            return Ray { origin: self.origin, dir: dir.normalize(), tmin: 0.0, tmax: f32::INFINITY };
        }
        // Thin lens: every ray through the lens meets the pinhole ray on the focus plane.
        let focus_point = self.origin + dir * self.focus;
        let l = if self.blades >= 3 { polygon_point(lens, self.blades, self.blade_rotation) } else { concentric_disk(lens) } * self.aperture;
        let origin = self.origin + self.right * l.x + self.up * l.y;
        Ray { origin, dir: (focus_point - origin).normalize(), tmin: 0.0, tmax: f32::INFINITY }
    }

    /// The cone of a camera ray in an image `height` pixels tall: a pinhole's rays start at a
    /// point and widen by one pixel per unit of distance; an orthographic camera's start one
    /// pixel wide and stay so. The lens's aperture and distortion are left out.
    pub fn pixel_cone(&self, height: u32) -> RayCone {
        let step = 2.0 * self.half_h / height.max(1) as f32;
        let step = if step.is_finite() { step } else { 0.0 };
        if self.ortho { RayCone { width: step, spread: 0.0 } } else { RayCone { width: 0.0, spread: step } }
    }

    pub fn forward(&self) -> Vec3A {
        self.forward
    }

    /// The camera a fraction `t` of the way from this one to `to` (a moving camera during the
    /// shutter): the position in a straight line, the axes turned between the two (renormalised,
    /// so small steps are exact to first order). The lens and the picture stay this camera's.
    #[inline]
    pub fn lerp(&self, to: &PreparedCamera, t: f32) -> PreparedCamera {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.5 };
        let forward = self.forward.lerp(to.forward, t).normalize_or(self.forward);
        let right = forward.cross(self.up.lerp(to.up, t)).normalize_or(self.right);
        PreparedCamera { origin: self.origin.lerp(to.origin, t), right, up: right.cross(forward), forward, ..*self }
    }

    /// The gain every sample's radiance is multiplied by (the camera's white balance).
    #[inline]
    pub fn white_balance(&self) -> Vec3A {
        self.white_balance
    }

    /// Where a world point appears, in the same coordinates [`PreparedCamera::ray`] takes;
    /// `None` behind a perspective camera. Lens distortion is left out (the motion feature
    /// image of a distorting lens is approximate).
    #[inline]
    pub fn project(&self, p: Vec3A) -> Option<Vec2> {
        let d = p - self.origin;
        let (x, y, z) = (d.dot(self.right), d.dot(self.up), d.dot(self.forward));
        if self.ortho {
            return Some(Vec2::new(x / self.half_w, y / self.half_h));
        }
        (z > 1e-6).then(|| Vec2::new(x / (z * self.half_w), y / (z * self.half_h)))
    }

    /// The resolved camera as plain numbers (what a GPU implementation uploads).
    pub fn data(&self) -> CameraData {
        CameraData {
            origin: self.origin.to_array(),
            right: self.right.to_array(),
            up: self.up.to_array(),
            forward: self.forward.to_array(),
            half_width: self.half_w,
            half_height: self.half_h,
            orthographic: self.ortho,
            aperture_radius: self.aperture,
            focus_distance: self.focus,
            blades: self.blades,
            blade_rotation: self.blade_rotation,
            distortion: self.distortion,
            white_balance: self.white_balance.to_array(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinhole_and_orthographic_rays() {
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: std::f32::consts::FRAC_PI_2, ..Camera::default() };
        let p = cam.prepare(2.0);
        let c = p.ray(Vec2::ZERO, Vec2::splat(0.5));
        assert!((c.dir - Vec3A::NEG_Z).length() < 1e-6);
        // 90° vertical field of view: the top edge is 45° up; the right edge is twice as far out.
        let top = p.ray(Vec2::new(0.0, 1.0), Vec2::ZERO);
        assert!((top.dir.y - top.dir.z.abs()).abs() < 1e-5);
        let right = p.ray(Vec2::new(1.0, 0.0), Vec2::ZERO);
        assert!((right.dir.x - 2.0 * right.dir.z.abs()).abs() < 1e-5);
        let o = Camera { ortho_height: Some(2.0), ..cam }.prepare(1.0);
        let r = o.ray(Vec2::new(1.0, -1.0), Vec2::ZERO);
        assert!((r.origin - Vec3A::new(1.0, -1.0, 4.0)).length() < 1e-5 && r.dir == Vec3A::NEG_Z);
    }

    #[test]
    fn thin_lens_rays_meet_on_the_focus_plane() {
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, aperture_radius: 0.3, focus_distance: 4.0, ..Camera::default() };
        let p = cam.prepare(1.0);
        let ndc = Vec2::new(0.4, -0.3);
        let pinhole = Camera { aperture_radius: 0.0, ..cam }.prepare(1.0).ray(ndc, Vec2::ZERO);
        let on_plane = pinhole.at(4.0 / pinhole.dir.dot(Vec3A::NEG_Z));
        for lens in [Vec2::new(0.1, 0.9), Vec2::new(0.8, 0.2), Vec2::new(0.5, 0.5)] {
            let r = p.ray(ndc, lens);
            let t = (on_plane - r.origin).dot(Vec3A::NEG_Z) / r.dir.dot(Vec3A::NEG_Z);
            assert!((r.at(t) - on_plane).length() < 1e-4);
        }
    }

    #[test]
    fn hostile_cameras_are_repaired() {
        let cam = Camera {
            eye: Vec3::splat(f32::NAN),
            target: Vec3::ZERO,
            up: Vec3::ZERO,
            fov_y: f32::INFINITY,
            ortho_height: Some(-1.0),
            aperture_radius: f32::NAN,
            focus_distance: 0.0,
            blades: 1000,
            blade_rotation: f32::NAN,
            distortion: f32::INFINITY,
            white_balance: Vec3::new(f32::NAN, -1.0, 1e9),
        };
        let r = cam.prepare(f32::NAN).ray(Vec2::new(0.3, 0.3), Vec2::splat(0.2));
        assert!(r.origin.is_finite() && r.dir.is_finite() && (r.dir.length() - 1.0).abs() < 1e-4);
        let same = Camera { eye: Vec3::ONE, target: Vec3::ONE, ..Camera::default() }.prepare(1.0).ray(Vec2::ZERO, Vec2::ZERO);
        assert!(same.dir.is_finite());
    }

    #[test]
    fn distortion_bends_the_edges_and_leaves_the_centre() {
        let base = Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, ..Camera::default() };
        let angle = |k: f32, ndc: Vec2| {
            let r = Camera { distortion: k, ..base }.prepare(1.5).ray(ndc, Vec2::ZERO);
            r.dir.dot(Vec3A::NEG_Z).clamp(-1.0, 1.0).acos()
        };
        assert!((angle(0.3, Vec2::ZERO) - angle(0.0, Vec2::ZERO)).abs() < 1e-6);
        let corner = Vec2::new(0.9, 0.8);
        assert!(angle(0.3, corner) > angle(0.0, corner) + 0.01, "barrel looks further out at the edge");
        assert!(angle(-0.3, corner) < angle(0.0, corner) - 0.01, "pincushion looks further in");
    }

    #[test]
    fn a_bladed_aperture_samples_its_polygon_evenly() {
        // Every point lies inside the hexagon (within the apothem of each edge's normal), the
        // corners are reached, and both halves of the polygon get half the points.
        let (n, rot) = (6u32, 0.3f32);
        let apothem = (std::f32::consts::PI / n as f32).cos();
        let mut far = 0.0f32;
        let mut upper = 0;
        let count = 64 * 64;
        for i in 0..64 {
            for j in 0..64 {
                let p = polygon_point(Vec2::new((i as f32 + 0.5) / 64.0, (j as f32 + 0.5) / 64.0), n, rot);
                for e in 0..n {
                    let mid = rot + (e as f32 + 0.5) * std::f32::consts::TAU / n as f32;
                    assert!(p.dot(Vec2::new(mid.cos(), mid.sin())) <= apothem + 1e-4, "{p:?} outside edge {e}");
                }
                far = far.max(p.length());
                upper += usize::from(p.y > 0.0);
            }
        }
        assert!(far > 0.97, "corners reached: {far}");
        assert!((upper as f32 / count as f32 - 0.5).abs() < 0.03, "{upper} of {count} above the middle");
        // Thin-lens focus still holds with blades: every lens point meets on the focus plane.
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, aperture_radius: 0.3, focus_distance: 4.0, blades: 5, ..Camera::default() };
        let p = cam.prepare(1.0);
        let on_plane = Camera { aperture_radius: 0.0, ..cam }.prepare(1.0).ray(Vec2::new(0.2, 0.1), Vec2::ZERO);
        let target = on_plane.at(4.0 / on_plane.dir.dot(Vec3A::NEG_Z));
        for lens in [Vec2::new(0.1, 0.9), Vec2::new(0.7, 0.4)] {
            let r = p.ray(Vec2::new(0.2, 0.1), lens);
            let t = (target - r.origin).dot(Vec3A::NEG_Z) / r.dir.dot(Vec3A::NEG_Z);
            assert!((r.at(t) - target).length() < 1e-4);
        }
    }
}
