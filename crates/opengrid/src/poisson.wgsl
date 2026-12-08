// The multigrid pressure solver as compute kernels. Each kernel is the twin of a function in
// poisson.rs and does the same arithmetic in the same order; see there for the method.
//
// One bind group serves every kernel of a level: the level's own grids and those of the level
// below it. Cells are stored x fastest; the outermost layer of every grid is the ghost border.

struct LevelInfo {
    // nx, ny, nz of this level, and the red-black parity a smoothing sweep updates.
    fine: vec4<u32>,
    // nx, ny, nz of the level below.
    coarse: vec4<u32>,
    // x: the smoother's relaxation weight.
    weights: vec4<f32>,
}

@group(0) @binding(0) var<uniform> level_info: LevelInfo;
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read_write> pressure: array<f32>;
@group(0) @binding(3) var<storage, read_write> rhs: array<f32>;
@group(0) @binding(4) var<storage, read_write> resid: array<f32>;
@group(0) @binding(5) var<storage, read_write> coarse_kind: array<u32>;
@group(0) @binding(6) var<storage, read_write> coarse_pressure: array<f32>;
@group(0) @binding(7) var<storage, read_write> coarse_rhs: array<f32>;

const KIND_FLUID: u32 = 0u;
const KIND_SOLID: u32 = 1u;
const KIND_AIR: u32 = 2u;

fn fine_index(c: vec3<u32>) -> u32 {
    return (c.z * level_info.fine.y + c.y) * level_info.fine.x + c.x;
}

fn coarse_index(c: vec3<u32>) -> u32 {
    return (c.z * level_info.coarse.y + c.y) * level_info.coarse.x + c.x;
}

fn inside_border(c: vec3<u32>, n: vec3<u32>) -> bool {
    return all(c >= vec3<u32>(1u)) && all(c + vec3<u32>(1u) < n);
}

struct Neighbours {
    // The sum of the fluid neighbours' pressures.
    total: f32,
    // One per fluid neighbour and two per air neighbour (zero pressure on the face between).
    diagonal: f32,
}

fn neighbours_of(i: u32) -> Neighbours {
    let sy = level_info.fine.x;
    let sz = level_info.fine.x * level_info.fine.y;
    var around = array<u32, 6>(i - 1u, i + 1u, i - sy, i + sy, i - sz, i + sz);
    var out = Neighbours(0.0, 0.0);
    for (var q = 0; q < 6; q++) {
        let n = around[q];
        let k = cell_kind[n];
        if (k == KIND_FLUID) {
            out.diagonal += 1.0;
            out.total += pressure[n];
        } else if (k != KIND_SOLID) {
            out.diagonal += 2.0;
        }
    }
    return out;
}

// One Gauss-Seidel half-sweep over the fluid cells of one colour.
@compute @workgroup_size(4, 4, 4)
fn mg_smooth(@builtin(global_invocation_id) g: vec3<u32>) {
    if (!inside_border(g, level_info.fine.xyz)) {
        return;
    }
    if (((g.x + g.y + g.z) & 1u) != level_info.fine.w) {
        return;
    }
    let i = fine_index(g);
    if (cell_kind[i] != KIND_FLUID) {
        return;
    }
    let s = neighbours_of(i);
    let old = pressure[i];
    if (s.diagonal > 0.0) {
        pressure[i] = old + level_info.weights.x * ((rhs[i] + s.total) / s.diagonal - old);
    } else {
        pressure[i] = 0.0;
    }
}

// resid = rhs - A pressure, zero outside the fluid.
@compute @workgroup_size(4, 4, 4)
fn mg_residual(@builtin(global_invocation_id) g: vec3<u32>) {
    if (any(g >= level_info.fine.xyz)) {
        return;
    }
    let i = fine_index(g);
    var out = 0.0;
    if (inside_border(g, level_info.fine.xyz) && cell_kind[i] == KIND_FLUID) {
        let s = neighbours_of(i);
        out = rhs[i] - (s.diagonal * pressure[i] - s.total);
    }
    resid[i] = out;
}

fn first_child(c: u32, coarse: u32, fine: u32) -> u32 {
    if (c == 0u) {
        return 0u;
    }
    if (c + 1u == coarse) {
        return fine - 1u;
    }
    return 2u * c - 1u;
}

fn child_count(c: u32, coarse: u32) -> u32 {
    if (c == 0u || c + 1u == coarse) {
        return 1u;
    }
    return 2u;
}

// The kinds of the level below: air if any child is air, else fluid if any is fluid, else solid.
@compute @workgroup_size(4, 4, 4)
fn mg_coarsen(@builtin(global_invocation_id) g: vec3<u32>) {
    let nc = level_info.coarse.xyz;
    if (any(g >= nc)) {
        return;
    }
    let nf = level_info.fine.xyz;
    let lo = vec3<u32>(first_child(g.x, nc.x, nf.x), first_child(g.y, nc.y, nf.y), first_child(g.z, nc.z, nf.z));
    let count = vec3<u32>(child_count(g.x, nc.x), child_count(g.y, nc.y), child_count(g.z, nc.z));
    var has_air = false;
    var has_fluid = false;
    for (var z = 0u; z < count.z; z++) {
        for (var y = 0u; y < count.y; y++) {
            for (var x = 0u; x < count.x; x++) {
                let k = cell_kind[fine_index(lo + vec3<u32>(x, y, z))];
                if (k == KIND_AIR) {
                    has_air = true;
                }
                if (k == KIND_FLUID) {
                    has_fluid = true;
                }
            }
        }
    }
    var out = KIND_SOLID;
    if (has_air) {
        out = KIND_AIR;
    } else if (has_fluid) {
        out = KIND_FLUID;
    }
    coarse_kind[coarse_index(g)] = out;
}

// The residual onto the right-hand side of the level below, whose correction starts at zero.
@compute @workgroup_size(4, 4, 4)
fn mg_restrict(@builtin(global_invocation_id) g: vec3<u32>) {
    let nc = level_info.coarse.xyz;
    if (any(g >= nc)) {
        return;
    }
    let at = coarse_index(g);
    var out = 0.0;
    if (inside_border(g, nc) && coarse_kind[at] == KIND_FLUID) {
        let lo = 2u * g - vec3<u32>(1u);
        for (var z = 0u; z < 2u; z++) {
            for (var y = 0u; y < 2u; y++) {
                for (var x = 0u; x < 2u; x++) {
                    out += resid[fine_index(lo + vec3<u32>(x, y, z))];
                }
            }
        }
        out *= 0.5;
    }
    coarse_rhs[at] = out;
    coarse_pressure[at] = 0.0;
}

// Add the correction of the level below, interpolated trilinearly.
@compute @workgroup_size(4, 4, 4)
fn mg_prolong(@builtin(global_invocation_id) g: vec3<u32>) {
    if (!inside_border(g, level_info.fine.xyz)) {
        return;
    }
    let i = fine_index(g);
    if (cell_kind[i] != KIND_FLUID) {
        return;
    }
    let parent = (g + vec3<u32>(1u)) / 2u;
    // An odd index is the lower of its parent's two cells: its other neighbours are below.
    let toward = select(vec3<i32>(1), vec3<i32>(-1), (g & vec3<u32>(1u)) == vec3<u32>(1u));
    let pc = coarse_index(parent);
    var here = 0.0;
    if (coarse_kind[pc] == KIND_FLUID) {
        here = coarse_pressure[pc];
    }
    var acc = 0.0;
    for (var dz = 0; dz < 2; dz++) {
        for (var dy = 0; dy < 2; dy++) {
            for (var dx = 0; dx < 2; dx++) {
                let q = vec3<u32>(vec3<i32>(parent) + vec3<i32>(dx, dy, dz) * toward);
                let qc = coarse_index(q);
                let k = coarse_kind[qc];
                var value = here;
                if (k == KIND_FLUID) {
                    value = coarse_pressure[qc];
                } else if (k == KIND_AIR) {
                    value = -here;
                }
                let weight = select(0.75, 0.25, dx == 1) * select(0.75, 0.25, dy == 1) * select(0.75, 0.25, dz == 1);
                acc += weight * value;
            }
        }
    }
    pressure[i] = pressure[i] + acc;
}
