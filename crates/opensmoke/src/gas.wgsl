// The gas solver's compute kernels.
//
// This file is cut into sections by lines that start with `//#` (see shader.rs): the text before
// the first marker goes in front of every kernel, a `lib` section is added to the kernels that
// `use` it, and each `kernel` section is compiled on its own with the bindings it declares.
// `sampler` and `ranged` lines ask for a trilinear read of one of the kernel's buffers.
//
// The grid is staggered (Harlow and Welch, 1965): smoke, temperature, fuel and pressure live at
// cell centres, and each velocity component lives on the cell faces it crosses. Cell (i, j, k)
// stores the x velocity of its low x face, the y velocity of its low y face and the z velocity
// of its low z face. Positions are in cells: cell (i, j, k) spans i..i+1.

struct Params {
    // nx, ny, nz (ghost border included) and the step number.
    dims: vec4<u32>,
    // cell size (m), time step (s), time (s), seed.
    grid: vec4<f32>,
    // lift per kelvin above ambient (m/s² per K), weight per unit of smoke (m/s²), ambient
    // temperature (K), swirl put back (vorticity confinement).
    lift: vec4<f32>,
    // turbulence: acceleration (m/s²), spatial frequency (1/m), rate of change (1/s), the
    // smoke amount that gets all of it.
    swirl: vec4<f32>,
    // smoke lost per second, heat lost per second, radiative cooling (K/s at the hottest
    // temperature), the hottest temperature (K).
    fade: vec4<f32>,
    // wind (m/s) and how fast the gas takes it up (1/s).
    wind: vec4<f32>,
    // where in its cell the carried field's sample sits (cells), and which face it is on
    // (0, 1, 2 for a velocity component, -1 for a field at cell centres).
    carry: vec4<f32>,
    // fastest speed (m/s), most smoke, 1 if advection is corrected and limited, how fast clean
    // air away from the gas comes to rest (1/s).
    limits: vec4<f32>,
    // octaves of turbulence, the strength of each against the one twice its size, and how fast
    // the gas in a source warms toward the source's temperature (1/s).
    detail: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;

const KIND_FLUID: u32 = 0u;
const KIND_SOLID: u32 = 1u;
const KIND_AIR: u32 = 2u;

fn in_grid(g: vec3<u32>) -> bool {
    return all(g < params.dims.xyz);
}

// The index of cell c, clamped into the grid.
fn cell_index(c: vec3<i32>) -> u32 {
    let n = vec3<i32>(params.dims.xyz);
    let q = clamp(c, vec3<i32>(0), n - vec3<i32>(1));
    return u32((q.z * n.y + q.y) * n.x + q.x);
}

fn axis_step(axis: i32) -> vec3<i32> {
    return vec3<i32>(i32(axis == 0), i32(axis == 1), i32(axis == 2));
}

fn is_number(x: f32) -> bool {
    return x == x && abs(x) < 1.0e30;
}

// A value in -1..1 for a lattice point.
fn hash_cell(c: vec3<i32>, salt: u32) -> f32 {
    var h = (u32(c.x) * 0x9E3779B1u) ^ (u32(c.y) * 0x85EBCA77u) ^ (u32(c.z) * 0xC2B2AE3Du) ^ (salt * 0x27D4EB2Fu);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    h *= 0x297A2D39u;
    h ^= h >> 15u;
    return f32(h >> 8u) * (2.0 / 16777216.0) - 1.0;
}

// Smooth noise at p: xyz is its gradient and w its value (-1..1). The lattice values are blended
// with the quintic fade curve, and the gradient is the derivative of that blend.
fn noise_grad(p: vec3<f32>, salt: u32) -> vec4<f32> {
    let cell = floor(p);
    let f = p - cell;
    let c = vec3<i32>(cell);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let v000 = hash_cell(c, salt);
    let v100 = hash_cell(c + vec3<i32>(1, 0, 0), salt);
    let v010 = hash_cell(c + vec3<i32>(0, 1, 0), salt);
    let v110 = hash_cell(c + vec3<i32>(1, 1, 0), salt);
    let v001 = hash_cell(c + vec3<i32>(0, 0, 1), salt);
    let v101 = hash_cell(c + vec3<i32>(1, 0, 1), salt);
    let v011 = hash_cell(c + vec3<i32>(0, 1, 1), salt);
    let v111 = hash_cell(c + vec3<i32>(1, 1, 1), salt);
    let k1 = v100 - v000;
    let k2 = v010 - v000;
    let k3 = v001 - v000;
    let k4 = v000 - v100 - v010 + v110;
    let k5 = v000 - v010 - v001 + v011;
    let k6 = v000 - v100 - v001 + v101;
    let k7 = -v000 + v100 + v010 - v110 + v001 - v101 - v011 + v111;
    let value = v000 + k1 * u.x + k2 * u.y + k3 * u.z + k4 * u.x * u.y + k5 * u.y * u.z + k6 * u.z * u.x + k7 * u.x * u.y * u.z;
    let grad = du * vec3<f32>(k1 + k4 * u.y + k6 * u.z + k7 * u.y * u.z, k2 + k4 * u.x + k5 * u.z + k7 * u.z * u.x, k3 + k6 * u.x + k5 * u.y + k7 * u.x * u.y);
    return vec4<f32>(grad, value);
}

// A divergence-free vector field: the curl of three noises ("Curl-noise for procedural fluid
// flow", Bridson, Houriham and Nordenstam, 2007).
fn curl_noise(p: vec3<f32>, salt: u32) -> vec3<f32> {
    let g1 = noise_grad(p, salt).xyz;
    let g2 = noise_grad(p + vec3<f32>(31.4, 47.9, 11.3), salt + 1u).xyz;
    let g3 = noise_grad(p + vec3<f32>(73.2, 19.7, 58.1), salt + 2u).xyz;
    return vec3<f32>(g3.y - g2.z, g1.z - g3.x, g2.x - g1.y);
}

//# lib velocity
//# sampler sample_u vel_u
//# sampler sample_v vel_v
//# sampler sample_w vel_w

// The gas velocity (m/s) at a position in cells.
fn velocity_at(g: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(sample_u(g - vec3<f32>(0.0, 0.5, 0.5)), sample_v(g - vec3<f32>(0.5, 0.0, 0.5)), sample_w(g - vec3<f32>(0.5, 0.5, 0.0)));
}

// Where a particle at g is after `cells_per_speed` seconds per cell of travel (negative to go
// back in time), by the midpoint rule.
fn trace(g: vec3<f32>, cells_per_speed: f32) -> vec3<f32> {
    let mid = g + 0.5 * cells_per_speed * velocity_at(g);
    return g + cells_per_speed * velocity_at(mid);
}

//# lib outside_air

// Whether a place (in cells) lies out of the box, past the ghost border: gas traced back to there
// came in through an open side.
fn from_outside(at: vec3<f32>) -> bool {
    let n = vec3<f32>(params.dims.xyz);
    return any(at < vec3<f32>(1.0)) || any(at > n - vec3<f32>(1.0));
}

// The velocity the air outside has along the carried axis: at rest, or the wind's. If air that is
// drawn in kept the speed of the side it came through, an inflow would feed itself and grow until
// it blew the whole box empty.
fn outside_velocity() -> f32 {
    if (params.wind.w > 0.0) {
        return params.wind.xyz[i32(params.carry.w)];
    }
    return 0.0;
}

//# lib carried_state

// What happens to the carried field's sample of cell g: 0 it moves with the gas, 1 it keeps its
// value (it is outside the gas), 2 it is zero (a velocity on the face of a solid).
fn carried_state(g: vec3<i32>) -> u32 {
    let here = cell_kind[cell_index(g)];
    let axis = i32(params.carry.w);
    if (axis < 0) {
        if (here == KIND_FLUID) {
            return 0u;
        }
        return 1u;
    }
    let below = cell_kind[cell_index(g - axis_step(axis))];
    if (here == KIND_SOLID || below == KIND_SOLID) {
        return 2u;
    }
    if (here == KIND_FLUID || below == KIND_FLUID) {
        return 0u;
    }
    return 1u;
}

//# kernel gas_emit
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
// Per cell: smoke per second, fuel per second, the temperature the source holds (K, 0 for
// none), and how much the rates flicker (0..1).
@group(0) @binding(2) var<storage, read> source: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> smoke: array<f32>;
@group(0) @binding(4) var<storage, read_write> heat: array<f32>;
@group(0) @binding(5) var<storage, read_write> fuel: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn gas_emit(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let s = source[i];
    if (cell_kind[i] != KIND_FLUID || (s.x <= 0.0 && s.y <= 0.0 && s.z <= 0.0)) {
        return;
    }
    let dt = params.grid.y;
    // Flicker: a noise with patches about a hand wide (whatever the cell size, or four cells when
    // those are larger) that changes a few times a second scales the rates.
    let where_ = (vec3<f32>(g) + vec3<f32>(0.5)) * params.grid.x * min(6.0, 0.25 / params.grid.x) + params.grid.z * vec3<f32>(0.9, 2.3, 1.7);
    let flicker = max(1.0 + s.w * noise_grad(where_, u32(params.grid.w) + 7u).w * 1.3, 0.0);
    smoke[i] = min(smoke[i] + s.x * flicker * dt, params.limits.y);
    fuel[i] = min(fuel[i] + s.y * flicker * dt, 1.0);
    if (s.z > 0.0) {
        // The source holds its temperature: the gas in it warms toward it.
        let target_k = s.z * mix(1.0, flicker, 0.25);
        heat[i] = max(heat[i], mix(heat[i], target_k, clamp(dt * params.detail.z, 0.0, 1.0)));
    }
}

//# kernel gas_emit_velocity
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
// Per cell: the velocity a source gives the gas (m/s) and how fast the gas takes it (1/s).
@group(0) @binding(2) var<storage, read> source_velocity: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> vel_u: array<f32>;
@group(0) @binding(4) var<storage, read_write> vel_v: array<f32>;
@group(0) @binding(5) var<storage, read_write> vel_w: array<f32>;

fn pushed(old: f32, a: vec4<f32>, b: vec4<f32>, axis: i32) -> f32 {
    let rate = 0.5 * (a.w + b.w);
    if (rate <= 0.0) {
        return old;
    }
    let wanted = (a[axis] * a.w + b[axis] * b.w) / (a.w + b.w);
    return mix(old, wanted, clamp(rate * params.grid.y, 0.0, 1.0));
}

@compute @workgroup_size(4, 4, 4)
fn gas_emit_velocity(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid) || any(gid == vec3<u32>(0u))) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let here = source_velocity[i];
    let kind_here = cell_kind[i];
    for (var axis = 0; axis < 3; axis++) {
        let j = cell_index(g - axis_step(axis));
        let kind_below = cell_kind[j];
        if (kind_here == KIND_SOLID || kind_below == KIND_SOLID || (kind_here != KIND_FLUID && kind_below != KIND_FLUID)) {
            continue;
        }
        let below = source_velocity[j];
        if (axis == 0) {
            vel_u[i] = pushed(vel_u[i], below, here, 0);
        } else if (axis == 1) {
            vel_v[i] = pushed(vel_v[i], below, here, 1);
        } else {
            vel_w[i] = pushed(vel_w[i], below, here, 2);
        }
    }
}

//# kernel gas_curl
@group(0) @binding(1) var<storage, read> vel_u: array<f32>;
@group(0) @binding(2) var<storage, read> vel_v: array<f32>;
@group(0) @binding(3) var<storage, read> vel_w: array<f32>;
// Per cell: the curl of the velocity (1/s) and its length.
@group(0) @binding(4) var<storage, read_write> curl: array<vec4<f32>>;

// The velocity at the centre of cell c: the mean of its two faces along each axis.
fn centre_velocity(c: vec3<i32>) -> vec3<f32> {
    let i = cell_index(c);
    return 0.5 * vec3<f32>(vel_u[i] + vel_u[cell_index(c + vec3<i32>(1, 0, 0))], vel_v[i] + vel_v[cell_index(c + vec3<i32>(0, 1, 0))], vel_w[i] + vel_w[cell_index(c + vec3<i32>(0, 0, 1))]);
}

@compute @workgroup_size(4, 4, 4)
fn gas_curl(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let g = vec3<i32>(gid);
    let n = vec3<i32>(params.dims.xyz);
    var w = vec3<f32>(0.0);
    if (all(g >= vec3<i32>(1)) && all(g < n - vec3<i32>(1))) {
        let dx = centre_velocity(g + vec3<i32>(1, 0, 0)) - centre_velocity(g - vec3<i32>(1, 0, 0));
        let dy = centre_velocity(g + vec3<i32>(0, 1, 0)) - centre_velocity(g - vec3<i32>(0, 1, 0));
        let dz = centre_velocity(g + vec3<i32>(0, 0, 1)) - centre_velocity(g - vec3<i32>(0, 0, 1));
        w = vec3<f32>(dy.z - dz.y, dz.x - dx.z, dx.y - dy.x) / (2.0 * params.grid.x);
    }
    curl[cell_index(g)] = vec4<f32>(w, length(w));
}

//# kernel gas_cell_force
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> curl: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> smoke: array<f32>;
@group(0) @binding(4) var<storage, read> heat: array<f32>;
// Per cell: the acceleration (m/s²) the swirl and the turbulence give the gas there.
@group(0) @binding(5) var<storage, read_write> cell_force: array<vec4<f32>>;

@compute @workgroup_size(4, 4, 4)
fn gas_cell_force(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    var a = vec3<f32>(0.0);
    if (cell_kind[i] == KIND_FLUID) {
        let h = params.grid.x;
        // Vorticity confinement (Fedkiw, Stam and Jensen, "Visual Simulation of Smoke", 2001):
        // push across the swirl, toward where it is stronger.
        if (params.lift.w > 0.0) {
            let toward = vec3<f32>(
                curl[cell_index(g + vec3<i32>(1, 0, 0))].w - curl[cell_index(g - vec3<i32>(1, 0, 0))].w,
                curl[cell_index(g + vec3<i32>(0, 1, 0))].w - curl[cell_index(g - vec3<i32>(0, 1, 0))].w,
                curl[cell_index(g + vec3<i32>(0, 0, 1))].w - curl[cell_index(g - vec3<i32>(0, 0, 1))].w,
            );
            let len = length(toward);
            if (len > 1.0e-6) {
                a += params.lift.w * h * cross(toward / len, curl[i].xyz);
            }
        }
        // Turbulence where there is smoke or heat: octaves of curl noise drifting in time, each
        // about half the size of the one before it.
        if (params.swirl.x > 0.0) {
            let hot = max(heat[i] - params.lift.z, 0.0) / max(params.fade.w - params.lift.z, 1.0);
            let amount = clamp(smoke[i] / max(params.swirl.w, 1.0e-6) + hot * 4.0, 0.0, 1.0);
            if (amount > 0.0) {
                let p = (vec3<f32>(g) + vec3<f32>(0.5)) * h * params.swirl.y;
                let drift = params.grid.z * params.swirl.z * vec3<f32>(0.13, 0.71, 0.29);
                let salt = u32(params.grid.w);
                var field = vec3<f32>(0.0);
                var share = 1.0;
                var at = p;
                var moved = drift;
                for (var o = 0u; o < u32(params.detail.x); o++) {
                    field += share * curl_noise(at + moved, salt + 5u * o);
                    share *= params.detail.y;
                    at *= 2.03;
                    moved *= -1.7;
                }
                a += params.swirl.x * amount * field;
            }
        }
    }
    cell_force[i] = vec4<f32>(a, 0.0);
}

//# kernel gas_forces
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> smoke: array<f32>;
@group(0) @binding(3) var<storage, read> heat: array<f32>;
@group(0) @binding(4) var<storage, read> cell_force: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> vel_u: array<f32>;
@group(0) @binding(6) var<storage, read_write> vel_v: array<f32>;
@group(0) @binding(7) var<storage, read_write> vel_w: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn gas_forces(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid) || any(gid == vec3<u32>(0u))) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let dt = params.grid.y;
    let kind_here = cell_kind[i];
    let force_here = cell_force[i].xyz;
    for (var axis = 0; axis < 3; axis++) {
        let j = cell_index(g - axis_step(axis));
        let kind_below = cell_kind[j];
        var old = vel_w[i];
        if (axis == 0) {
            old = vel_u[i];
        } else if (axis == 1) {
            old = vel_v[i];
        }
        var new_ = old;
        if (kind_here == KIND_SOLID || kind_below == KIND_SOLID) {
            new_ = 0.0;
        } else if (kind_here == KIND_FLUID || kind_below == KIND_FLUID) {
            var a = 0.5 * (force_here[axis] + cell_force[j].xyz[axis]);
            if (axis == 1) {
                // Hot gas is lighter than the air around it and smoke is heavier.
                let warm = 0.5 * (heat[i] + heat[j]) - params.lift.z;
                a += params.lift.x * warm - params.lift.y * 0.5 * (smoke[i] + smoke[j]);
            }
            new_ = old + a * dt;
            if (params.wind.w > 0.0) {
                new_ = mix(new_, params.wind.xyz[axis], clamp(params.wind.w * dt, 0.0, 1.0));
            } else if (params.limits.w > 0.0) {
                // Clean air away from the gas comes to rest. The box is a cut-out of a still
                // room: without this, nothing damps the air between the plume and the open
                // sides, and a circulation as large as the box builds up and blows the plume about.
                let warm_here = 0.5 * (heat[i] + heat[j]) - params.lift.z;
                let busy = clamp(0.5 * (smoke[i] + smoke[j]) / max(params.swirl.w, 1.0e-6) + max(warm_here, 0.0) / 40.0, 0.0, 1.0);
                new_ *= mix(exp(-params.limits.w * dt), 1.0, busy);
            }
        }
        if (axis == 0) {
            vel_u[i] = new_;
        } else if (axis == 1) {
            vel_v[i] = new_;
        } else {
            vel_w[i] = new_;
        }
    }
}

//# kernel gas_divergence
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> vel_u: array<f32>;
@group(0) @binding(3) var<storage, read> vel_v: array<f32>;
@group(0) @binding(4) var<storage, read> vel_w: array<f32>;
// Gas made per second per volume (burning gas expands).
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
fn gas_divergence(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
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
        let h = params.grid.x;
        out = -h * flow + h * h * made[i];
        if (!is_number(out)) {
            out = 0.0;
        }
    }
    rhs[i] = out;
}

//# kernel gas_gradient
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> pressure: array<f32>;
@group(0) @binding(3) var<storage, read_write> vel_u: array<f32>;
@group(0) @binding(4) var<storage, read_write> vel_v: array<f32>;
@group(0) @binding(5) var<storage, read_write> vel_w: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn gas_gradient(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid) || any(gid == vec3<u32>(0u))) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let kind_here = cell_kind[i];
    let fastest = params.limits.x;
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
            // The pressure is zero on the face between the gas and the open air: the air cell
            // mirrors the gas cell (as the pressure solve assumes).
            var p_here = pressure[i];
            var p_below = pressure[j];
            if (kind_here != KIND_FLUID) {
                p_here = -p_below;
            } else if (kind_below != KIND_FLUID) {
                p_below = -p_here;
            }
            value -= (p_here - p_below) / params.grid.x;
        }
        if (!is_number(value)) {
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

//# kernel gas_advect_forward
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> vel_u: array<f32>;
@group(0) @binding(3) var<storage, read> vel_v: array<f32>;
@group(0) @binding(4) var<storage, read> vel_w: array<f32>;
@group(0) @binding(5) var<storage, read> carried: array<f32>;
@group(0) @binding(6) var<storage, read_write> carried_out: array<f32>;
//# use velocity
//# use outside_air
//# use carried_state
//# sampler sample_carried carried

// Semi-Lagrangian advection (Stam, "Stable Fluids", 1999): each sample takes the value found
// where the gas that reaches it came from.
@compute @workgroup_size(4, 4, 4)
fn gas_advect_forward(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let state = carried_state(g);
    if (state == 1u) {
        carried_out[i] = carried[i];
        return;
    }
    if (state == 2u) {
        carried_out[i] = 0.0;
        return;
    }
    let at = vec3<f32>(g) + params.carry.xyz;
    let back = trace(at, -params.grid.y / params.grid.x);
    if (params.carry.w >= 0.0 && from_outside(back)) {
        carried_out[i] = outside_velocity();
        return;
    }
    carried_out[i] = sample_carried(back - params.carry.xyz);
}

//# kernel gas_advect_correct
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read> vel_u: array<f32>;
@group(0) @binding(3) var<storage, read> vel_v: array<f32>;
@group(0) @binding(4) var<storage, read> vel_w: array<f32>;
@group(0) @binding(5) var<storage, read> carried: array<f32>;
// The result of gas_advect_forward on `carried`.
@group(0) @binding(6) var<storage, read> forward: array<f32>;
@group(0) @binding(7) var<storage, read_write> carried_out: array<f32>;
//# use velocity
//# use outside_air
//# use carried_state
//# sampler sample_forward forward
//# ranged range_carried carried

// The correction of Selle, Fedkiw, Kim, Liu and Rossignac, "An Unconditionally Stable
// MacCormack Method" (2008): carry the forward result back again, take half of what that round
// trip lost, and keep the answer within the values the forward step read from.
@compute @workgroup_size(4, 4, 4)
fn gas_advect_correct(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let g = vec3<i32>(gid);
    let i = cell_index(g);
    let state = carried_state(g);
    if (state == 1u) {
        carried_out[i] = carried[i];
        return;
    }
    if (state == 2u) {
        carried_out[i] = 0.0;
        return;
    }
    let first = forward[i];
    if (params.limits.z < 0.5) {
        carried_out[i] = first;
        return;
    }
    let at = vec3<f32>(g) + params.carry.xyz;
    let cells_per_speed = params.grid.y / params.grid.x;
    let back = trace(at, -cells_per_speed);
    if (params.carry.w >= 0.0 && from_outside(back)) {
        carried_out[i] = first;
        return;
    }
    let again = sample_forward(trace(at, cells_per_speed) - params.carry.xyz);
    let came_from = range_carried(back - params.carry.xyz);
    let corrected = first + 0.5 * (carried[i] - again);
    var out = clamp(corrected, came_from.y, came_from.z);
    if (!is_number(out)) {
        out = first;
    }
    carried_out[i] = out;
}

//# kernel gas_reflect
@group(0) @binding(1) var<storage, read> projected: array<f32>;
@group(0) @binding(2) var<storage, read_write> before: array<f32>;

// The reflection of Zehnder, Narain and Thomaszewski, "An Advection-Reflection Solver for
// Detail-Preserving Fluid Simulation" (2018): twice the projected velocity minus the velocity
// before projection, which puts back the energy the projection took out.
@compute @workgroup_size(4, 4, 4)
fn gas_reflect(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let i = cell_index(vec3<i32>(gid));
    before[i] = 2.0 * projected[i] - before[i];
}

//# kernel gas_settle
@group(0) @binding(1) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(2) var<storage, read_write> smoke: array<f32>;
@group(0) @binding(3) var<storage, read_write> heat: array<f32>;
@group(0) @binding(4) var<storage, read_write> fuel: array<f32>;

// Smoke thins out, heat is lost to the air and as light, and everything stays a number.
@compute @workgroup_size(4, 4, 4)
fn gas_settle(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let i = cell_index(vec3<i32>(gid));
    let ambient = params.lift.z;
    if (cell_kind[i] != KIND_FLUID) {
        smoke[i] = 0.0;
        heat[i] = ambient;
        fuel[i] = 0.0;
        return;
    }
    let dt = params.grid.y;
    var s = smoke[i];
    var t = heat[i];
    var f = fuel[i];
    // Beside an open side the gas is on its way out: it thins and cools there, so that what
    // leaves the box does not pile up against its edge as a visible sheet.
    let g = vec3<i32>(gid);
    var leaving = false;
    for (var axis = 0; axis < 3; axis++) {
        let e = axis_step(axis);
        if (cell_kind[cell_index(g + e)] == KIND_AIR || cell_kind[cell_index(g - e)] == KIND_AIR) {
            leaving = true;
        }
    }
    if (leaving) {
        let kept = exp(-12.0 * dt);
        s *= kept;
        f *= kept;
        t = ambient + (t - ambient) * kept;
    }
    if (!is_number(s)) {
        s = 0.0;
    }
    if (!is_number(t)) {
        t = ambient;
    }
    if (!is_number(f)) {
        f = 0.0;
    }
    s = clamp(s * exp(-params.fade.x * dt), 0.0, params.limits.y);
    let hottest = max(params.fade.w, ambient + 1.0);
    var above = max(t - ambient, 0.0);
    // Mixing with the air: a share of the excess per second.
    above *= exp(-params.fade.y * dt);
    // Radiation: the loss grows with the fourth power of the excess (Nguyen, Fedkiw and
    // Jensen, "Physically Based Modeling and Animation of Fire", 2002).
    let share = clamp(above / (hottest - ambient), 0.0, 1.5);
    above = max(above - params.fade.z * dt * share * share * share * share, 0.0);
    smoke[i] = s;
    heat[i] = min(ambient + above, hottest * 1.25);
    fuel[i] = clamp(f, 0.0, 1.0);
}
