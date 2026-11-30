//! A surface around liquid particles, for display and render.
//!
//! Every particle adds a smooth bump `(1 − d²/R²)³` (zero beyond `R`, twice the spacing) to a
//! scalar field sampled on a grid half the spacing apart; the surface is where the field crosses
//! a threshold. It is extracted with surface nets ("Constrained Elastic Surface Nets", Gibson,
//! 1998): every grid cell the surface passes through gets one vertex, at the mean of the points
//! where the surface crosses the cell's edges, and every grid edge the surface crosses gets a
//! quad joining the four cells around it, turned so it faces out of the liquid. No lookup tables
//! are needed, and the quads come out evenly sized.
//!
//! The grid is capped at [`MAX_CELLS`] before anything is allocated; a liquid too large for it
//! at its spacing is an error asking for a larger spacing (the drops still show).

use glam::Vec3;
use modelcraft_mesh::{PolyMesh, Polygon};

/// Most grid cells one surface may use.
pub const MAX_CELLS: usize = 4_000_000;
/// The field value the surface is drawn at (a lone particle's bump reaches it at about 0.6 of
/// its radius; inside a full liquid the field is far above it).
const ISO: f32 = 0.25;

/// The surface around `points` (world space), drawn for particles `spacing` apart.
pub fn surface(points: &[Vec3], spacing: f32) -> Result<PolyMesh, String> {
    if points.is_empty() {
        return Ok(PolyMesh::default());
    }
    if spacing.is_nan() || spacing <= 0.0 {
        return Err("the liquid's spacing must be above zero".into());
    }
    let radius = spacing * 2.0;
    let cell = spacing * 0.5;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in points.iter().filter(|p| p.is_finite()) {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return Ok(PolyMesh::default());
    }
    lo -= Vec3::splat(radius + cell);
    hi += Vec3::splat(radius + cell);
    let n = ((hi - lo) / cell).ceil();
    let cells = f64::from(n.x) * f64::from(n.y) * f64::from(n.z);
    if cells > MAX_CELLS as f64 {
        return Err(format!("the liquid's surface would need {cells:.0} grid cells, more than {MAX_CELLS}: make its spacing larger or show drops"));
    }
    let (nx, ny, nz) = (n.x as usize, n.y as usize, n.z as usize);
    // Field samples at the grid corners.
    let (cx, cy, cz) = (nx + 1, ny + 1, nz + 1);
    let corner = |i: usize, j: usize, k: usize| (k * cy + j) * cx + i;
    let mut field = vec![0.0f32; cx * cy * cz];
    let reach = (radius / cell).ceil() as i64;
    let r2 = radius * radius;
    for p in points.iter().filter(|p| p.is_finite()) {
        let g = (*p - lo) / cell;
        let (gi, gj, gk) = (g.x.round() as i64, g.y.round() as i64, g.z.round() as i64);
        for k in (gk - reach).max(0)..=(gk + reach).min(nz as i64) {
            for j in (gj - reach).max(0)..=(gj + reach).min(ny as i64) {
                for i in (gi - reach).max(0)..=(gi + reach).min(nx as i64) {
                    let q = lo + Vec3::new(i as f32, j as f32, k as f32) * cell;
                    let d2 = (q - *p).length_squared();
                    if d2 < r2 {
                        let t = 1.0 - d2 / r2;
                        field[corner(i as usize, j as usize, k as usize)] += t * t * t;
                    }
                }
            }
        }
    }
    let inside = |i: usize, j: usize, k: usize| field[corner(i, j, k)] > ISO;
    // One vertex per cell the surface passes through.
    let mut vertex = vec![u32::MAX; nx * ny * nz];
    let cell_at = |i: usize, j: usize, k: usize| (k * ny + j) * nx + i;
    let mut positions: Vec<Vec3> = Vec::new();
    const EDGES: [([usize; 3], [usize; 3]); 12] = [
        ([0, 0, 0], [1, 0, 0]),
        ([0, 1, 0], [1, 1, 0]),
        ([0, 0, 1], [1, 0, 1]),
        ([0, 1, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 1, 0]),
        ([1, 0, 0], [1, 1, 0]),
        ([0, 0, 1], [0, 1, 1]),
        ([1, 0, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 0, 1]),
        ([1, 0, 0], [1, 0, 1]),
        ([0, 1, 0], [0, 1, 1]),
        ([1, 1, 0], [1, 1, 1]),
    ];
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let mut sum = Vec3::ZERO;
                let mut count = 0.0f32;
                for (a, b) in EDGES {
                    let (fa, fb) = (field[corner(i + a[0], j + a[1], k + a[2])], field[corner(i + b[0], j + b[1], k + b[2])]);
                    if (fa > ISO) != (fb > ISO) {
                        let t = ((ISO - fa) / (fb - fa)).clamp(0.0, 1.0);
                        let pa = Vec3::new((i + a[0]) as f32, (j + a[1]) as f32, (k + a[2]) as f32);
                        let pb = Vec3::new((i + b[0]) as f32, (j + b[1]) as f32, (k + b[2]) as f32);
                        sum += pa + (pb - pa) * t;
                        count += 1.0;
                    }
                }
                if count > 0.0 {
                    vertex[cell_at(i, j, k)] = positions.len() as u32;
                    positions.push(lo + sum / count * cell);
                }
            }
        }
    }
    // One quad per crossed grid edge, joining the four cells around it.
    let mut polygons: Vec<Polygon> = Vec::new();
    let mut quad = |cells: [(usize, usize, usize); 4], flip: bool| {
        let v = cells.map(|(i, j, k)| vertex[cell_at(i, j, k)]);
        if v.contains(&u32::MAX) {
            return;
        }
        let mut verts = v.to_vec();
        if flip {
            verts.reverse();
        }
        polygons.push(Polygon::new(verts));
    };
    for k in 1..nz {
        for j in 1..ny {
            for i in 0..nx {
                // The edge along X from corner (i, j, k).
                let (a, b) = (inside(i, j, k), inside(i + 1, j, k));
                if a != b {
                    quad([(i, j - 1, k - 1), (i, j, k - 1), (i, j, k), (i, j - 1, k)], !a);
                }
            }
        }
    }
    for k in 1..nz {
        for j in 0..ny {
            for i in 1..nx {
                let (a, b) = (inside(i, j, k), inside(i, j + 1, k));
                if a != b {
                    quad([(i - 1, j, k - 1), (i - 1, j, k), (i, j, k), (i, j, k - 1)], !a);
                }
            }
        }
    }
    for k in 0..nz {
        for j in 1..ny {
            for i in 1..nx {
                let (a, b) = (inside(i, j, k), inside(i, j, k + 1));
                if a != b {
                    quad([(i - 1, j - 1, k), (i, j - 1, k), (i, j, k), (i - 1, j, k)], !a);
                }
            }
        }
    }
    PolyMesh::build(positions, polygons).map(|(m, _)| m).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of particles on a lattice.
    fn ball(r: f32, spacing: f32) -> Vec<Vec3> {
        let n = (r / spacing).ceil() as i32;
        let mut out = Vec::new();
        for i in -n..=n {
            for j in -n..=n {
                for k in -n..=n {
                    let p = Vec3::new(i as f32, j as f32, k as f32) * spacing;
                    if p.length() <= r {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn a_ball_of_particles_gives_a_closed_round_surface_facing_out() {
        let pts = ball(0.5, 0.05);
        let m = surface(&pts, 0.05).unwrap();
        assert!(m.face_count() > 100);
        // Every vertex sits near a sphere a little larger than the particles' ball.
        let radii: Vec<f32> = m.positions().iter().map(|p| p.length()).collect();
        let (min, max) = radii.iter().fold((f32::MAX, f32::MIN), |(a, b), r| (a.min(*r), b.max(*r)));
        assert!(min > 0.45 && max < 0.65, "radii from {min} to {max}");
        // The faces point out.
        let outward = (0..m.face_count() as u32).filter(|f| m.face_normal(*f).dot(m.face_center(*f)) > 0.0).count();
        assert!(outward as f32 > 0.95 * m.face_count() as f32, "{outward} of {} faces point out", m.face_count());
    }

    #[test]
    fn empty_far_apart_and_hostile_input_is_handled() {
        assert_eq!(surface(&[], 0.05).unwrap().face_count(), 0);
        assert!(surface(&[Vec3::ZERO], 0.0).is_err());
        assert!(surface(&[Vec3::ZERO], f32::NAN).is_err());
        assert_eq!(surface(&[Vec3::NAN], 0.05).unwrap().face_count(), 0);
        // Two particles a kilometre apart would need a huge grid: refused, not allocated.
        let err = surface(&[Vec3::ZERO, Vec3::splat(1000.0)], 0.05).unwrap_err();
        assert!(err.contains("grid cells"), "{err}");
        // A lone drop still shows.
        assert!(surface(&[Vec3::ONE], 0.1).unwrap().face_count() > 4);
    }
}
