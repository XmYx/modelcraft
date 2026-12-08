// The liquid solver's compute kernels.
//
// The file is cut into kernels by lines that start with `//# kernel` (see liquid.rs); the text
// before the first marker goes in front of each. The grid is staggered like the gas solver's:
// cell (i, j, k) stores the velocity component through each of its three low faces, and the
// outermost layer of cells is the ghost border. Positions in cells: cell (i, j, k) spans
// i..i+1.

struct Liquid {
    // nx, ny, nz (ghost border included) and the particle slots in use.
    dims: vec4<u32>,
    // cell size (m), time step (s), the axis a per-axis kernel works on, spare.
    grid: vec4<f32>,
    // gravity (m/s²) and the fastest a particle moves (m/s).
    gravity: vec4<f32>,
    // the world position of the grid's low corner (the border's), and the particles a full
    // cell holds.
    origin: vec4<f32>,
    // the share of a crowded cell's excess that is pushed out per step, the share of its
    // sliding speed a particle loses when it hits a wall, how many times its rest count a cell
    // holds before it counts as crowded, spare.
    tune: vec4<f32>,
    // the world position of the tank's own low corner (one cell in from the grid's), spare.
    low: vec4<f32>,
}

@group(0) @binding(0) var<uniform> liquid: Liquid;

struct Particle {
    // position (m), and 1 for a live particle or 0 for an empty slot.
    place: vec4<f32>,
    // velocity (m/s).
    speed: vec4<f32>,
    // the gradient of each velocity component around the particle (1/s).
    grad_u: vec4<f32>,
    grad_v: vec4<f32>,
    grad_w: vec4<f32>,
}

const KIND_FLUID: u32 = 0u;
const KIND_SOLID: u32 = 1u;
const KIND_AIR: u32 = 2u;

// Sums on the grid are kept as whole numbers so that adding in any order gives the same
// result: a weight of one is WEIGHT_ONE, a weighted speed of 1 m/s is MOMENTUM_ONE.
const WEIGHT_ONE: f32 = 16384.0;
const MOMENTUM_ONE: f32 = 65536.0;

fn inside(c: vec3<i32>) -> bool {
    return all(c >= vec3<i32>(0)) && all(c < vec3<i32>(liquid.dims.xyz));
}

// The index of cell c, clamped into the grid.
fn cell_index(c: vec3<i32>) -> u32 {
    let n = vec3<i32>(liquid.dims.xyz);
    let q = clamp(c, vec3<i32>(0), n - vec3<i32>(1));
    return u32((q.z * n.y + q.y) * n.x + q.x);
}

fn axis_step(axis: i32) -> vec3<i32> {
    return vec3<i32>(i32(axis == 0), i32(axis == 1), i32(axis == 2));
}

// Where in its cell the sample of a velocity component sits: the middle of the low face.
fn face_offset(axis: i32) -> vec3<f32> {
    return vec3<f32>(0.5) - 0.5 * vec3<f32>(axis_step(axis));
}

fn to_cells(p: vec3<f32>) -> vec3<f32> {
    return (p - liquid.origin.xyz) / liquid.grid.x;
}

// The cell a point is in. Whether the point is in the tank is decided first, by the two
// comparisons the host makes (`Tank::contains`), so the two never disagree: measured from the
// grid's corner, a point a rounding step below the tank's floor lands exactly on the floor and
// would count as inside the first cell, where no wall stops it. A point outside the tank is in
// the border on that side; one that is not a number is in no cell.
fn cell_of(p: vec3<f32>) -> vec3<i32> {
    if (!(p.x == p.x && p.y == p.y && p.z == p.z)) {
        return vec3<i32>(-1);
    }
    let n = vec3<i32>(liquid.dims.xyz);
    let from_low = p - liquid.low.xyz;
    let size = vec3<f32>(n - vec3<i32>(2)) * liquid.grid.x;
    var c = clamp(vec3<i32>(floor(to_cells(p))), vec3<i32>(1), n - vec3<i32>(2));
    c = select(c, vec3<i32>(0), from_low < vec3<f32>(0.0));
    c = select(c, n - vec3<i32>(1), from_low >= size);
    return c;
}

fn corner_of(n: i32) -> vec3<i32> {
    return vec3<i32>(n & 1, (n >> 1u) & 1, (n >> 2u) & 1);
}

//# kernel water_scatter
@group(0) @binding(1) var<storage, read> particles: array<Particle>;
@group(0) @binding(2) var<storage, read_write> momentum_u: array<atomic<i32>>;
@group(0) @binding(3) var<storage, read_write> weight_u: array<atomic<i32>>;
@group(0) @binding(4) var<storage, read_write> momentum_v: array<atomic<i32>>;
@group(0) @binding(5) var<storage, read_write> weight_v: array<atomic<i32>>;
@group(0) @binding(6) var<storage, read_write> momentum_w: array<atomic<i32>>;
@group(0) @binding(7) var<storage, read_write> weight_w: array<atomic<i32>>;
@group(0) @binding(8) var<storage, read_write> crowd: array<atomic<u32>>;

// Particles to grid, the affine way (Jiang, Schroeder, Selle, Teran and Stomakhin, "The Affine
// Particle-In-Cell Method", 2015): each particle gives the eight face samples around it its
// velocity as it would be at that sample, weighted trilinearly.
@compute @workgroup_size(64)
fn water_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = gid.x;
    if (n >= liquid.dims.w) {
        return;
    }
    let p = particles[n];
    if (p.place.w < 0.5) {
        return;
    }
    let g = to_cells(p.place.xyz);
    let home = cell_of(p.place.xyz);
    if (!inside(home)) {
        return;
    }
    atomicAdd(&crowd[cell_index(home)], 1u);
    let fastest = liquid.gravity.w;
    for (var axis = 0; axis < 3; axis++) {
        let offset = face_offset(axis);
        let c = g - offset;
        let low = floor(c);
        let f = c - low;
        let b = vec3<i32>(low);
        var along = p.speed.z;
        var grad = p.grad_w.xyz;
        if (axis == 0) {
            along = p.speed.x;
            grad = p.grad_u.xyz;
        } else if (axis == 1) {
            along = p.speed.y;
            grad = p.grad_v.xyz;
        }
        for (var corner = 0; corner < 8; corner++) {
            let d = corner_of(corner);
            let node = b + d;
            if (!inside(node)) {
                continue;
            }
            let w3 = mix(vec3<f32>(1.0) - f, f, vec3<f32>(d));
            let w = w3.x * w3.y * w3.z;
            let arm = (vec3<f32>(node) + offset - g) * liquid.grid.x;
            let value = clamp(along + dot(grad, arm), -fastest, fastest);
            let at = cell_index(node);
            let weight_part = i32(round(w * WEIGHT_ONE));
            let momentum_part = i32(round(w * value * MOMENTUM_ONE));
            if (axis == 0) {
                atomicAdd(&weight_u[at], weight_part);
                atomicAdd(&momentum_u[at], momentum_part);
            } else if (axis == 1) {
                atomicAdd(&weight_v[at], weight_part);
                atomicAdd(&momentum_v[at], momentum_part);
            } else {
                atomicAdd(&weight_w[at], weight_part);
                atomicAdd(&momentum_w[at], momentum_part);
            }
        }
    }
}

//# kernel water_faces
@group(0) @binding(1) var<storage, read> momentum: array<i32>;
@group(0) @binding(2) var<storage, read> weight: array<i32>;
@group(0) @binding(3) var<storage, read_write> velocity: array<f32>;

// The velocity of each face from the sums of the particles around it, with gravity added.
@compute @workgroup_size(4, 4, 4)
fn water_faces(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= liquid.dims.xyz)) {
        return;
    }
    let i = cell_index(vec3<i32>(gid));
    let w = weight[i];
    var out = 0.0;
    if (w > 0) {
        let axis = i32(liquid.grid.z);
        out = f32(momentum[i]) / f32(w) * (WEIGHT_ONE / MOMENTUM_ONE) + liquid.gravity.xyz[axis] * liquid.grid.y;
    }
    velocity[i] = out;
}

//# kernel water_classify
@group(0) @binding(1) var<storage, read> crowd: array<u32>;
// What each cell is when it is empty: solid, or free (fluid inside the border, air on an open
// side).
@group(0) @binding(2) var<storage, read> base_kind: array<u32>;
@group(0) @binding(3) var<storage, read_write> cell_kind: array<u32>;
@group(0) @binding(4) var<storage, read_write> made: array<f32>;

// A free cell with particles in it is liquid; without, it is air. A cell that holds clearly
// more particles than a full cell should (jittered particles at rest already vary by a few) is
// told to expand, which the pressure solve turns into a push apart: this keeps liquid from
// piling into itself without inflating liquid at rest (Kugelstadt, Longva, Thuerey and Bender,
// "Implicit Density Projection for Volume Conserving Liquids", 2019, in its simplest form).
@compute @workgroup_size(4, 4, 4)
fn water_classify(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= liquid.dims.xyz)) {
        return;
    }
    let i = cell_index(vec3<i32>(gid));
    let base = base_kind[i];
    var kind = KIND_AIR;
    var push = 0.0;
    if (base == KIND_SOLID) {
        kind = KIND_SOLID;
    } else if (base == KIND_FLUID && crowd[i] > 0u) {
        kind = KIND_FLUID;
        let excess = max(f32(crowd[i]) / max(liquid.origin.w, 1.0) - max(liquid.tune.z, 1.0), 0.0);
        push = min(liquid.tune.x * excess, 0.25) / liquid.grid.y;
    }
    cell_kind[i] = kind;
    made[i] = push;
}

//# kernel water_divergence
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> vel_u: array<f32>;
@group(0) @binding(3) var<storage, read> vel_v: array<f32>;
@group(0) @binding(4) var<storage, read> vel_w: array<f32>;
@group(0) @binding(5) var<storage, read> made: array<f32>;
// The right-hand side of the pressure equation, -h² (div u - made).
@group(0) @binding(6) var<storage, read_write> rhs: array<f32>;

// A face velocity, zero on the face of a solid.
fn through(value: f32, across: u32) -> f32 {
    if (across == KIND_SOLID) {
        return 0.0;
    }
    return value;
}

@compute @workgroup_size(4, 4, 4)
fn water_divergence(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= liquid.dims.xyz)) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    var out = 0.0;
    if (cell_kind[i] == KIND_FLUID) {
        let xp = cell_index(g + vec3<i32>(1, 0, 0));
        let yp = cell_index(g + vec3<i32>(0, 1, 0));
        let zp = cell_index(g + vec3<i32>(0, 0, 1));
        let flow = through(vel_u[xp], cell_kind[xp]) - through(vel_u[i], cell_kind[cell_index(g - vec3<i32>(1, 0, 0))])
            + through(vel_v[yp], cell_kind[yp]) - through(vel_v[i], cell_kind[cell_index(g - vec3<i32>(0, 1, 0))])
            + through(vel_w[zp], cell_kind[zp]) - through(vel_w[i], cell_kind[cell_index(g - vec3<i32>(0, 0, 1))]);
        let h = liquid.grid.x;
        out = -h * flow + h * h * made[i];
        if (!(out == out) || abs(out) > 1.0e30) {
            out = 0.0;
        }
    }
    rhs[i] = out;
}

//# kernel water_gradient
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> pressure: array<f32>;
@group(0) @binding(3) var<storage, read_write> vel_u: array<f32>;
@group(0) @binding(4) var<storage, read_write> vel_v: array<f32>;
@group(0) @binding(5) var<storage, read_write> vel_w: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn water_gradient(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid >= liquid.dims.xyz) || any(gid == vec3<u32>(0u))) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let kind_here = cell_kind[i];
    let fastest = liquid.gravity.w;
    for (var axis = 0; axis < 3; axis++) {
        let j = cell_index(g - axis_step(axis));
        let kind_below = cell_kind[j];
        var value = vel_w[i];
        if (axis == 0) {
            value = vel_u[i];
        } else if (axis == 1) {
            value = vel_v[i];
        }
        if (kind_here == KIND_SOLID || kind_below == KIND_SOLID) {
            value = 0.0;
        } else if (kind_here == KIND_FLUID || kind_below == KIND_FLUID) {
            // The pressure is zero on the face between the liquid and the air: the air cell
            // mirrors the liquid cell (as the pressure solve assumes).
            var p_here = pressure[i];
            var p_below = pressure[j];
            if (kind_here != KIND_FLUID) {
                p_here = -p_below;
            } else if (kind_below != KIND_FLUID) {
                p_below = -p_here;
            }
            value -= (p_here - p_below) / liquid.grid.x;
        }
        if (!(value == value)) {
            value = 0.0;
        }
        value = clamp(value, -fastest, fastest);
        if (axis == 0) {
            vel_u[i] = value;
        } else if (axis == 1) {
            vel_v[i] = value;
        } else {
            vel_w[i] = value;
        }
    }
}

//# kernel water_gather
@group(0) @binding(1) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(2) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(3) var<storage, read> vel_u: array<f32>;
@group(0) @binding(4) var<storage, read> vel_v: array<f32>;
@group(0) @binding(5) var<storage, read> vel_w: array<f32>;

fn blocked(p: vec3<f32>) -> bool {
    let c = cell_of(p);
    if (!inside(c)) {
        return true;
    }
    return cell_kind[cell_index(c)] == KIND_SOLID;
}

// Grid to particles: each particle takes the velocity of the faces around it and the gradient
// of that velocity, then moves. It slides along solid cells one axis at a time, and a particle
// that leaves through an open side is gone.
@compute @workgroup_size(64)
fn water_gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = gid.x;
    if (n >= liquid.dims.w) {
        return;
    }
    var p = particles[n];
    if (p.place.w < 0.5) {
        return;
    }
    let h = liquid.grid.x;
    let dt = liquid.grid.y;
    let g = to_cells(p.place.xyz);
    var vel = vec3<f32>(0.0);
    for (var axis = 0; axis < 3; axis++) {
        let offset = face_offset(axis);
        let c = g - offset;
        let low = floor(c);
        let f = c - low;
        let b = vec3<i32>(low);
        var value = 0.0;
        var grad = vec3<f32>(0.0);
        for (var corner = 0; corner < 8; corner++) {
            let d = corner_of(corner);
            let node = b + d;
            if (!inside(node)) {
                continue;
            }
            let pick = vec3<f32>(d);
            let w3 = mix(vec3<f32>(1.0) - f, f, pick);
            // Each factor of the weight changes by +1/h or -1/h per metre.
            let dw3 = (2.0 * pick - vec3<f32>(1.0)) / h;
            let at = cell_index(node);
            var face = vel_w[at];
            if (axis == 0) {
                face = vel_u[at];
            } else if (axis == 1) {
                face = vel_v[at];
            }
            value += w3.x * w3.y * w3.z * face;
            grad += vec3<f32>(dw3.x * w3.y * w3.z, w3.x * dw3.y * w3.z, w3.x * w3.y * dw3.z) * face;
        }
        if (axis == 0) {
            vel.x = value;
            p.grad_u = vec4<f32>(grad, 0.0);
        } else if (axis == 1) {
            vel.y = value;
            p.grad_v = vec4<f32>(grad, 0.0);
        } else {
            vel.z = value;
            p.grad_w = vec4<f32>(grad, 0.0);
        }
    }
    let fastest = liquid.gravity.w;
    let rate = length(vel);
    if (rate > fastest) {
        vel *= fastest / rate;
    }
    // No further than a cell and a half in one step.
    var travel = vel * dt;
    let far = length(travel);
    if (far > 1.5 * h) {
        travel *= 1.5 * h / far;
    }
    let keep = 1.0 - clamp(liquid.tune.y, 0.0, 1.0);
    var q = p.place.xyz;
    if (blocked(q + vec3<f32>(travel.x, 0.0, 0.0))) {
        vel = vec3<f32>(0.0, vel.y * keep, vel.z * keep);
    } else {
        q.x += travel.x;
    }
    if (blocked(q + vec3<f32>(0.0, travel.y, 0.0))) {
        vel = vec3<f32>(vel.x * keep, 0.0, vel.z * keep);
    } else {
        q.y += travel.y;
    }
    if (blocked(q + vec3<f32>(0.0, 0.0, travel.z))) {
        vel = vec3<f32>(vel.x * keep, vel.y * keep, 0.0);
    } else {
        q.z += travel.z;
    }
    var alive = 1.0;
    let cell = cell_of(q);
    let n_cells = vec3<i32>(liquid.dims.xyz);
    let on_border = any(cell <= vec3<i32>(0)) || any(cell >= n_cells - vec3<i32>(1));
    if (!(q.x == q.x && q.y == q.y && q.z == q.z) || !(vel.x == vel.x && vel.y == vel.y && vel.z == vel.z)) {
        alive = 0.0;
        q = liquid.origin.xyz;
        vel = vec3<f32>(0.0);
    } else if (on_border && cell_kind[cell_index(cell)] != KIND_SOLID) {
        // Through an open side.
        alive = 0.0;
    }
    p.place = vec4<f32>(q, alive);
    p.speed = vec4<f32>(vel, 0.0);
    particles[n] = p;
}
