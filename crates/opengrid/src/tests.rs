use crate::gpu::test_gpu;
use crate::poisson::{Cycle, Multigrid};
use crate::poisson_gpu::GpuMultigrid;
use crate::{AIR, Dims, FLUID, GridError, SOLID, box_kinds, sanitize_kinds};

/// A small generator for test data (the same on every platform).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// A random right-hand side on the fluid cells.
fn random_rhs(dims: Dims, kinds: &[u32], seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed);
    kinds.iter().take(dims.cells()).map(|k| if *k == FLUID { rng.next() } else { 0.0 }).collect()
}

const OPEN_TOP: [bool; 6] = [false, false, false, true, false, false];

/// A solid ball in the middle of the box.
fn with_ball(dims: Dims, kinds: &mut [u32]) {
    let centre = [dims.nx as f32 * 0.5, dims.ny as f32 * 0.4, dims.nz as f32 * 0.5];
    let radius = dims.nx as f32 * 0.18;
    for k in 0..dims.nz {
        for j in 0..dims.ny {
            for i in 0..dims.nx {
                let d = [(i as f32 + 0.5 - centre[0]), (j as f32 + 0.5 - centre[1]), (k as f32 + 0.5 - centre[2])];
                if dims.is_interior(i, j, k) && (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() < radius {
                    kinds[dims.index(i, j, k)] = SOLID;
                }
            }
        }
    }
}

/// Air in the upper part of the box, as above a liquid, with a wavy surface.
fn with_surface(dims: Dims, kinds: &mut [u32]) {
    for k in 0..dims.nz {
        for j in 0..dims.ny {
            for i in 0..dims.nx {
                let level = dims.ny as f32 * 0.55 + 2.5 * (i as f32 * 0.4).sin() + 1.5 * (k as f32 * 0.3).cos();
                if dims.is_interior(i, j, k) && j as f32 > level {
                    kinds[dims.index(i, j, k)] = AIR;
                }
            }
        }
    }
}

/// The residual after each of `cycles` V-cycles, starting with the residual of zero pressure.
fn history(dims: Dims, kinds: &[u32], cycles: usize) -> Vec<f32> {
    let b = random_rhs(dims, kinds, 7);
    let mut mg = Multigrid::new(dims, kinds).unwrap();
    mg.begin(&b).unwrap();
    let mut out = vec![mg.residual_max()];
    for _ in 0..cycles {
        mg.v_cycle();
        out.push(mg.residual_max());
    }
    out
}

#[test]
fn the_levels_halve_the_interior_and_keep_the_border() {
    let dims = Dims::with_interior([96, 160, 96]).unwrap();
    let levels = dims.levels();
    let interiors: Vec<[u32; 3]> = levels.iter().map(Dims::interior).collect();
    assert_eq!(interiors, vec![[96, 160, 96], [48, 80, 48], [24, 40, 24], [12, 20, 12], [6, 10, 6], [3, 5, 3]]);
    assert_eq!(Dims::with_interior([30, 30, 30]).unwrap().levels().len(), 2, "15 is odd: one coarser level only");
}

#[test]
fn sizes_outside_the_limits_are_refused() {
    assert!(matches!(Dims::with_interior([1, 8, 8]), Err(GridError::BadSize(..))));
    assert!(matches!(Dims::with_interior([600, 8, 8]), Err(GridError::BadSize(..))));
    assert!(matches!(Dims::with_interior([512, 512, 512]), Err(GridError::BadSize(..))), "too many cells in all");
    let dims = Dims::with_interior([8, 8, 8]).unwrap();
    assert!(matches!(Multigrid::new(dims, &[FLUID; 10]), Err(GridError::WrongLength { .. })));
}

#[test]
fn a_border_cell_is_never_fluid_and_unknown_kinds_become_solid() {
    let dims = Dims::with_interior([4, 4, 4]).unwrap();
    let mut kinds = vec![FLUID; dims.cells()];
    kinds[dims.index(2, 2, 2)] = 99;
    sanitize_kinds(dims, &mut kinds);
    assert_eq!(kinds[0], SOLID);
    assert_eq!(kinds[dims.index(2, 2, 2)], SOLID);
    assert_eq!(kinds[dims.index(1, 1, 1)], FLUID);
    let boxed = box_kinds(dims, OPEN_TOP);
    assert_eq!(boxed[dims.index(2, 5, 2)], AIR, "the open top is air");
    assert_eq!(boxed[dims.index(2, 0, 2)], SOLID, "the floor is solid");
    assert_eq!(boxed[dims.index(0, 2, 2)], SOLID);
}

#[test]
fn a_v_cycle_in_an_open_box_cuts_the_residual_several_times_over() {
    let dims = Dims::with_interior([32, 32, 32]).unwrap();
    let kinds = box_kinds(dims, OPEN_TOP);
    let h = history(dims, &kinds, 8);
    eprintln!("open box residuals: {h:?}");
    for pair in h.windows(2).skip(1).take(5) {
        assert!(pair[1] < pair[0] * 0.35, "a cycle only took the residual from {} to {}", pair[0], pair[1]);
    }
    assert!(h[8] < h[0] * 1e-5, "eight cycles left {} of {}", h[8], h[0]);
}

#[test]
fn the_solver_converges_around_an_obstacle_and_under_a_free_surface() {
    let dims = Dims::with_interior([32, 32, 32]).unwrap();
    let mut ball = box_kinds(dims, OPEN_TOP);
    with_ball(dims, &mut ball);
    let h = history(dims, &ball, 12);
    eprintln!("obstacle residuals: {h:?}");
    assert!(h[12] < h[0] * 1e-3, "twelve cycles around a ball left {} of {}", h[12], h[0]);

    let mut pool = box_kinds(dims, [false; 6]);
    with_surface(dims, &mut pool);
    // Under an uneven surface the coarse grids see the air a cell or two away from where it
    // is, so the cycle is slower there: what is asked is that it keeps converging.
    let h = history(dims, &pool, 12);
    eprintln!("free surface residuals: {h:?}");
    assert!(h.windows(2).all(|w| w[1] < w[0]), "every cycle under a surface lowers the residual: {h:?}");
    assert!(h[12] < h[0] * 1e-2, "twelve cycles under a surface left {} of {}", h[12], h[0]);
}

#[test]
fn multigrid_reaches_the_answer_of_plain_relaxation() {
    let dims = Dims::with_interior([16, 16, 16]).unwrap();
    let mut kinds = box_kinds(dims, OPEN_TOP);
    with_ball(dims, &mut kinds);
    let b = random_rhs(dims, &kinds, 3);
    let mut mg = Multigrid::new(dims, &kinds).unwrap();
    let fast = mg.solve(&b, 12).unwrap().to_vec();
    // The same equation by brute force: Gauss-Seidel sweeps on the finest grid alone.
    let mut slow = Multigrid::new(dims, &kinds).unwrap();
    slow.begin(&b).unwrap();
    let mut level = slow.level(0).unwrap().clone();
    for _ in 0..4000 {
        level.smooth(0, 1.0);
        level.smooth(1, 1.0);
    }
    let scale = level.p.iter().fold(0.0f32, |m, p| m.max(p.abs()));
    let worst = fast.iter().zip(&level.p).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(scale > 0.1, "the test problem has a solution of size {scale}");
    assert!(worst < scale * 1e-3, "multigrid and relaxation differ by {worst} of {scale}");
}

#[test]
fn a_cell_walled_in_on_every_side_stays_at_zero_and_nothing_is_ever_not_a_number() {
    let dims = Dims::with_interior([8, 8, 8]).unwrap();
    let mut kinds = vec![SOLID; dims.cells()];
    kinds[dims.index(4, 4, 4)] = FLUID;
    let mut b = vec![0.0; dims.cells()];
    b[dims.index(4, 4, 4)] = 5.0;
    b[3] = f32::NAN;
    let mut mg = Multigrid::new(dims, &kinds).unwrap();
    let p = mg.solve(&b, 3).unwrap();
    assert!(p.iter().all(|v| v.is_finite()));
    assert_eq!(p[dims.index(4, 4, 4)], 0.0);
}

#[test]
fn the_gpu_solver_matches_the_cpu_solver() {
    let Some((gpu, _turn)) = test_gpu() else { return };
    let dims = Dims::with_interior([32, 48, 32]).unwrap();
    for case in 0..3 {
        let mut kinds = box_kinds(dims, if case == 2 { [false; 6] } else { OPEN_TOP });
        match case {
            1 => with_ball(dims, &mut kinds),
            2 => with_surface(dims, &mut kinds),
            _ => {}
        }
        let b = random_rhs(dims, &kinds, 11 + case);
        let mut cpu = Multigrid::new(dims, &kinds).unwrap();
        let expected = cpu.solve(&b, 3).unwrap().to_vec();
        let expected_residual = cpu.residual_max();

        let mg = GpuMultigrid::new(&gpu, dims, Cycle::default()).unwrap();
        assert_eq!(mg.level_count(), cpu.level_count());
        gpu.write(mg.kinds().unwrap(), &kinds);
        gpu.write(mg.rhs().unwrap(), &b);
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        mg.encode_coarsen(&mut enc);
        mg.encode_solve(&mut enc, 3);
        mg.encode_residual(&mut enc);
        gpu.queue.submit([enc.finish()]);
        let got: Vec<f32> = gpu.read(mg.pressure().unwrap(), dims.cells()).unwrap();
        let residual: Vec<f32> = gpu.read(mg.residual().unwrap(), dims.cells()).unwrap();

        let scale = expected.iter().fold(0.0f32, |m, p| m.max(p.abs()));
        let worst = got.iter().zip(&expected).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        let residual_max = residual.iter().fold(0.0f32, |m, r| m.max(r.abs()));
        eprintln!("case {case}: |p| {scale}, GPU differs by {worst}, residual {residual_max} (CPU {expected_residual})");
        assert_eq!(got.len(), expected.len());
        assert!(worst <= scale * 2e-3, "case {case}: the GPU pressure differs by {worst} of {scale}");
        assert!(residual_max <= expected_residual * 1.5 + 1e-4, "case {case}: GPU residual {residual_max}, CPU {expected_residual}");
    }
}

#[test]
fn a_shader_that_does_not_compile_is_an_error_not_a_crash() {
    let Some((gpu, _turn)) = test_gpu() else { return };
    let broken = gpu.kernel("broken", "@compute @workgroup_size(1) fn main() { let x: u32 = 1.5; }", "main", &[]);
    assert!(broken.is_err());
    let missing = gpu.kernel("missing", "@compute @workgroup_size(1) fn main() {}", "other", &[]);
    assert!(missing.is_err());
}
