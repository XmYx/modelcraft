// Combustion: the reaction stage the gas solver runs after its sources (see opensmoke's Stage).
// The gas solver's shared text (its parameters as `params`, `cell_index`, `in_grid`, the cell
// kinds) comes in front of this file.

struct Fire {
    // The temperature fuel starts to burn at (K), fuel burnt per second where it burns, the
    // temperature rise per unit of fuel burnt (K), and the volume of gas made per unit of fuel
    // burnt (burning gas expands).
    burn: vec4<f32>,
    // Smoke left per unit of fuel burnt, the hottest the flame gets (K), the width of the band
    // above the ignition temperature over which burning sets in (K), and how much hot soot
    // glows (flame reported per unit of smoke that is still hot).
    products: vec4<f32>,
    // How much the burning gas itself glows.
    glow: vec4<f32>,
    spare_b: vec4<f32>,
}

@group(0) @binding(1) var<uniform> fire: Fire;
@group(0) @binding(2) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(3) var<storage, read_write> heat: array<f32>;
@group(0) @binding(4) var<storage, read_write> fuel: array<f32>;
@group(0) @binding(5) var<storage, read_write> smoke: array<f32>;
@group(0) @binding(6) var<storage, read_write> flame: array<f32>;
@group(0) @binding(7) var<storage, read_write> made: array<f32>;

// Fuel above its ignition temperature burns: it turns into heat (up to the flame temperature),
// soot and a larger volume of gas, the last of which the pressure solve turns into the outward
// push of a flame (Feldman, O'Brien and Arikan, "Animating Suspended Particle Explosions",
// 2003). What is reported as flame is the share of the full burn rate a cell burns at, or the
// glow of soot that is still hot, whichever is larger; the renderer gives it the colour of a
// black body at the cell's temperature.
@compute @workgroup_size(4, 4, 4)
fn fire_react(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) {
        return;
    }
    let i = cell_index(vec3<i32>(gid));
    if (cell_kind[i] != KIND_FLUID) {
        flame[i] = 0.0;
        made[i] = 0.0;
        return;
    }
    let dt = params.grid.y;
    var kelvin = heat[i];
    var left = fuel[i];
    var soot = smoke[i];
    if (!is_number(kelvin) || !is_number(left) || !is_number(soot)) {
        flame[i] = 0.0;
        made[i] = 0.0;
        return;
    }
    let ignition = fire.burn.x;
    let ready = smoothstep(ignition, ignition + max(fire.products.z, 1.0), kelvin);
    // Rich gas burns at the full rate, the last of it more slowly, so a flame tapers.
    let full = fire.burn.y * dt;
    let burnt = min(left, full * ready * mix(0.3, 1.0, clamp(left, 0.0, 1.0)));
    left -= burnt;
    kelvin = min(kelvin + burnt * fire.burn.z, max(fire.products.y, kelvin));
    soot = min(soot + burnt * fire.products.x, params.limits.y);
    let rate = burnt / max(full, 1.0e-9);
    let ember = clamp(soot * fire.products.w, 0.0, 1.0) * smoothstep(ignition * 0.8, ignition + 500.0, kelvin);
    heat[i] = kelvin;
    fuel[i] = left;
    smoke[i] = soot;
    flame[i] = clamp(max(rate * fire.glow.x, ember), 0.0, 1.0);
    made[i] = fire.burn.w * burnt / dt;
}
