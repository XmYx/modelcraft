// Participating media (smoke, fog, fire): the twin of craft-render-core::medium, which documents
// the sources. Free paths by weighted delta tracking over the three colour channels, shadow rays
// by ratio tracking (a closed form for uniform media), a piecewise-constant majorant walked cell
// by cell, Henyey–Greenstein scattering and black-body glow.
//
// Every medium has MEDIUM_WORDS words in `words` at `params.media.y + MEDIUM_WORDS * m`:
//   0: where its six rows are in `blob`: the world-to-box transform as three rows (xyz and
//      offset), then absorption and anisotropy, scattering and black-body reference, emission
//      and whether it glows (1.0, or 2.0 when its glow is also among the scene's lights);
//   1-3: the size of its majorant grid; 4: where its rates are in `words` (f32 bits, x fastest);
//   5-6: its density, 7-8: its flame, 9-10: its temperature, each a kind (0: the same everywhere,
//        the value's bits next; 1: a grid, where its header is in `words` next; 2: none);
//   11: where its detail settings are in `words` (0: none): octaves, seed, then as f32 bits the
//        cells across the box, the offset, amount, roughness, sharpness and swirl;
//   12: the object it stands for, for light linking (NO_HIT: none).
// A grid's header is eight words: its size, its size in blocks of 8³ voxels, where its block
// table and its values (f32 bits) start in `words` (craft-render-core's `GridParts`).
// The black-body table starts at `params.media.z` in `blob`: a row with the coolest and hottest
// temperatures and the rows per factor of two, then per temperature the colour at unit luminance
// and the logarithm of the luminance.

const MEDIUM_WORDS: u32 = 13u;
// `MEDIA_SLOTS`, the media the scene has, is written in front of the shader (`KernelFeatures`): a ray
// keeps a stream per medium, and slots no medium uses cost every ray registers.
// Most tentative collisions one ray examines (`MAX_TRACK_STEPS`).
const MAX_TRACK_STEPS: u32 = 65536u;
// Most majorant cells one step may cross: the grid has at most 64 cells a side, so a ray crosses
// fewer than 3 × 64; the bound only guards the loop.
const MAX_CELL_STEPS: u32 = 1024u;
const GRID_BLOCK: u32 = 8u;
const TRACK_THROUGH: u32 = 0u;
const TRACK_ABSORBED: u32 = 1u;
const TRACK_SCATTER: u32 = 2u;

// The tracking generator (`medium::Rng`): a Weyl sequence through a mixing function, seeded from
// the path's sampler.
var<private> m_rng: u32;

fn rng_seed() {
    let u = next2();
    m_rng = hash_combine(bitcast<u32>(u.x), bitcast<u32>(u.y));
}

fn rng_next() -> f32 {
    m_rng += 0x9e3779b9u;
    return f32(hash32(m_rng) >> 8u) * (1.0 / 16777216.0);
}

fn medium_word(m: u32, k: u32) -> u32 {
    return words[params.media.y + m * MEDIUM_WORDS + k];
}

fn medium_row(m: u32, k: u32) -> vec4<f32> {
    return blob[medium_word(m, 0u) + k];
}

fn majorant_dims(m: u32) -> vec3<i32> {
    return vec3<i32>(i32(medium_word(m, 1u)), i32(medium_word(m, 2u)), i32(medium_word(m, 3u)));
}

// ---- fields -----------------------------------------------------------------------------------

// The value of voxel (i, j, k) of the grid whose header is at `h`; zero outside it (`Grid::voxel`).
fn grid_voxel(h: u32, dims: vec3<i32>, i: i32, j: i32, k: i32) -> f32 {
    if i < 0 || j < 0 || k < 0 || i >= dims.x || j >= dims.y || k >= dims.z {
        return 0.0;
    }
    let v = vec3<u32>(u32(i), u32(j), u32(k));
    let b = v / GRID_BLOCK;
    let block = b.x + words[h + 3u] * (b.y + words[h + 4u] * b.z);
    let slot = words[words[h + 6u] + block];
    if slot == 0u {
        return 0.0;
    }
    let w = v % GRID_BLOCK;
    let within = w.x + GRID_BLOCK * (w.y + GRID_BLOCK * w.z);
    return bitcast<f32>(words[words[h + 7u] + (slot - 1u) * GRID_BLOCK * GRID_BLOCK * GRID_BLOCK + within]);
}

// The grid's value at `p` in the unit cube, interpolated between voxel centres; past the outermost
// centres the outermost values continue to the faces (`Grid::sample`).
fn grid_sample(h: u32, p: vec3<f32>) -> f32 {
    let dims = vec3<i32>(i32(words[h]), i32(words[h + 1u]), i32(words[h + 2u]));
    let g = p * vec3<f32>(dims) - vec3<f32>(0.5);
    if !finite3(g) {
        return 0.0;
    }
    let base = floor(g);
    let f = g - base;
    let last = dims - vec3<i32>(1);
    // Clamped while still a float, so the conversion cannot overflow.
    let b = vec3<i32>(clamp(base, vec3<f32>(-1.0), vec3<f32>(dims)));
    let lo = clamp(b, vec3<i32>(0), last);
    let hi = clamp(b + vec3<i32>(1), vec3<i32>(0), last);
    var acc = 0.0;
    for (var kz = 0u; kz < 2u; kz++) {
        let k = select(lo.z, hi.z, kz == 1u);
        let wz = select(1.0 - f.z, f.z, kz == 1u);
        for (var jy = 0u; jy < 2u; jy++) {
            let j = select(lo.y, hi.y, jy == 1u);
            let wy = select(1.0 - f.y, f.y, jy == 1u);
            let w = wy * wz;
            if w > 0.0 {
                acc += w * (grid_voxel(h, dims, lo.x, j, k) * (1.0 - f.x) + grid_voxel(h, dims, hi.x, j, k) * f.x);
            }
        }
    }
    return acc;
}

// The field whose kind is word `k` of medium `m` (and its value or grid the next word), at `p`.
fn field_at(m: u32, k: u32, p: vec3<f32>) -> f32 {
    let kind = medium_word(m, k);
    let v = medium_word(m, k + 1u);
    if kind == 0u {
        return bitcast<f32>(v);
    }
    if kind == 1u {
        return grid_sample(v, p);
    }
    return 0.0;
}

// ---- detail (craft-render-core::medium_detail) ------------------------------------------------

fn detail_hash(p: vec3<i32>, seed: u32) -> u32 {
    let u = bitcast<vec3<u32>>(p);
    var h = (seed * 0x9E3779B9u) ^ (u.x * 0x85EBCA6Bu);
    h ^= u.y * 0xC2B2AE35u;
    h = ((h << 13u) | (h >> 19u)) ^ (u.z * 0x27D4EB2Fu);
    h ^= h >> 16u;
    h *= 0x7FEB352Du;
    h ^= h >> 15u;
    h *= 0x846CA68Bu;
    return h ^ (h >> 16u);
}

// The dot product with one of the twelve directions to the edges of a cube (`along_edge`).
fn detail_corner(cell: vec3<i32>, corner: vec3<i32>, t: vec3<f32>, seed: u32) -> f32 {
    let d = t - vec3<f32>(corner);
    let k = detail_hash(cell + corner, seed) % 12u;
    let a = select(-1.0, 1.0, (k & 1u) == 0u);
    let b = select(-1.0, 1.0, (k & 2u) == 0u);
    let kind = k >> 2u;
    if kind == 0u {
        return a * d.x + b * d.y;
    }
    if kind == 1u {
        return a * d.x + b * d.z;
    }
    return a * d.y + b * d.z;
}

fn detail_noise(p: vec3<f32>, seed: u32) -> f32 {
    if !finite3(p) || max(abs(p.x), max(abs(p.y), abs(p.z))) > 1e7 {
        return 0.0;
    }
    let f = floor(p);
    let t = p - f;
    let c = vec3<i32>(f);
    let w = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let x00 = mix(detail_corner(c, vec3<i32>(0, 0, 0), t, seed), detail_corner(c, vec3<i32>(1, 0, 0), t, seed), w.x);
    let x10 = mix(detail_corner(c, vec3<i32>(0, 1, 0), t, seed), detail_corner(c, vec3<i32>(1, 1, 0), t, seed), w.x);
    let x01 = mix(detail_corner(c, vec3<i32>(0, 0, 1), t, seed), detail_corner(c, vec3<i32>(1, 0, 1), t, seed), w.x);
    let x11 = mix(detail_corner(c, vec3<i32>(0, 1, 1), t, seed), detail_corner(c, vec3<i32>(1, 1, 1), t, seed), w.x);
    return clamp(mix(mix(x00, x10, w.y), mix(x01, x11, w.y), w.z), -1.0, 1.0);
}

// What the detail at `h` in `words` leaves of `density` at `local` (`Detail::carve`).
fn detail_carve(h: u32, density: f32, local: vec3<f32>) -> f32 {
    if !(density > 0.0) {
        return 0.0;
    }
    let amount = bitcast<f32>(words[h + 8u]);
    let sharpness = bitcast<f32>(words[h + 10u]);
    let x = min(density, 1.0);
    if (x - amount) * sharpness >= 1.0 {
        return density;
    }
    let octaves = min(words[h], 10u);
    let seed = words[h + 1u];
    let cells = vec3<f32>(bitcast<f32>(words[h + 2u]), bitcast<f32>(words[h + 3u]), bitcast<f32>(words[h + 4u]));
    let offset = vec3<f32>(bitcast<f32>(words[h + 5u]), bitcast<f32>(words[h + 6u]), bitcast<f32>(words[h + 7u]));
    let roughness = bitcast<f32>(words[h + 9u]);
    let swirl = bitcast<f32>(words[h + 11u]);
    var p = local * cells + offset;
    if swirl > 0.0 {
        let q = p * 0.5;
        p += vec3<f32>(
            detail_noise(q + vec3<f32>(5.2, 1.3, 8.1), seed ^ 0x51AB17C3u),
            detail_noise(q + vec3<f32>(9.7, 4.4, 2.6), seed ^ 0x2F6E9D05u),
            detail_noise(q + vec3<f32>(3.1, 7.8, 6.9), seed ^ 0x7C04E8B1u),
        ) * swirl;
    }
    var strength = 1.0;
    var total = 0.0;
    for (var o = 0u; o < octaves; o++) {
        total += strength;
        strength *= roughness;
    }
    var sum = 0.0;
    var rest = total;
    strength = 1.0;
    for (var o = 0u; o < octaves; o++) {
        let shift = vec3<f32>(17.3, 41.9, 7.7) * f32(o);
        sum += abs(detail_noise(p + shift, seed + o * 0x68E31DA4u)) * strength;
        rest -= strength;
        // The octaves left can add at most `rest`: once they cannot bring the answer back into the
        // range between nothing and everything, it is known (`Detail::carve`).
        let low = min(2.0 * sum / max(total, 1e-6), 1.0);
        if (x - amount * (1.0 - low)) * sharpness >= 1.01 {
            return density;
        }
        let high = min(2.0 * (sum + rest) / max(total, 1e-6), 1.0);
        if (x - amount * (1.0 - high)) * sharpness <= -0.01 {
            return 0.0;
        }
        strength *= roughness;
        p *= 2.0;
    }
    let humps = clamp(2.0 * sum / max(total, 1e-6), 0.0, 1.0);
    return density * clamp((x - amount * (1.0 - humps)) * sharpness, 0.0, 1.0);
}

// The density of medium `m` at `local`, its detail carved in (`Volume::coefficients`).
fn medium_density(m: u32, local: vec3<f32>) -> f32 {
    let density = field_at(m, 5u, local);
    let detail = medium_word(m, 11u);
    if detail == 0u {
        return density;
    }
    return detail_carve(detail, density, local);
}

// ---- black bodies (craft-render-core::spectrum) ----------------------------------------------

struct Blackbody {
    color: vec3<f32>,
    ln_y: f32,
    ok: bool,
}

fn blackbody_lookup(kelvin: f32) -> Blackbody {
    let head = blob[params.media.z];
    let n = params.media.w;
    // NaN fails the comparison.
    if !(kelvin >= head.x) || n < 2u {
        return Blackbody(vec3<f32>(0.0), 0.0, false);
    }
    let x = log2(min(kelvin, head.y) / head.x) * head.z;
    let i = min(u32(max(floor(x), 0.0)), n - 2u);
    let f = clamp(x - f32(i), 0.0, 1.0);
    let a = blob[params.media.z + 1u + i];
    let b = blob[params.media.z + 2u + i];
    return Blackbody(a.rgb + (b.rgb - a.rgb) * f, a.w + (b.w - a.w) * f, true);
}

// The colour of a black body at `kelvin` with a luminance of one (`blackbody_color`).
fn blackbody_color(kelvin: f32) -> vec3<f32> {
    return blackbody_lookup(kelvin).color;
}

// The light of a black body at `kelvin` relative to one at `reference` (`blackbody_relative`).
fn blackbody_relative(kelvin: f32, reference: f32) -> vec3<f32> {
    let a = blackbody_lookup(kelvin);
    let r = blackbody_lookup(reference);
    if !a.ok || !r.ok {
        return vec3<f32>(0.0);
    }
    let scale = exp(a.ln_y - r.ln_y);
    if !finite(scale) {
        return vec3<f32>(0.0);
    }
    return a.color * scale;
}

// Radiance emitted per unit of length at `local` (`Volume::glow`).
fn medium_glow(m: u32, local: vec3<f32>) -> vec3<f32> {
    let f = field_at(m, 7u, local);
    if !(f > 0.0) {
        return vec3<f32>(0.0);
    }
    var tint = vec3<f32>(1.0);
    if medium_word(m, 9u) != 2u {
        let kelvin = field_at(m, 9u, local);
        let reference = medium_row(m, 4u).w;
        if reference > 0.0 {
            tint = blackbody_relative(kelvin, reference);
        } else {
            tint = blackbody_color(kelvin);
        }
    }
    return medium_row(m, 5u).xyz * tint * f;
}

// ---- tentative collisions (`Stream`) ----------------------------------------------------------

// The tentative collisions of one ray with one medium: the ray in the medium's unit cube (its
// parameter is the world's) and where it is in the majorant grid.
struct Stream {
    origin: vec3<f32>,
    dir: vec3<f32>,
    t: f32,
    end: f32,
    cell: vec3<i32>,
    step: vec3<i32>,
    next: vec3<f32>,
    delta: vec3<f32>,
    cell_end: f32,
    rate: f32,
    live: bool, // false: the ray misses the medium
}

fn medium_rate(m: u32, cell: vec3<i32>) -> f32 {
    let d = majorant_dims(m);
    let i = u32(cell.x + d.x * (cell.y + d.y * cell.z));
    return bitcast<f32>(words[medium_word(m, 4u) + i]);
}

// The part of the ray from `o` along `d` up to `limit` that lies inside medium `m`
// (`Stream::new`); `live` is false when it misses.
fn stream_new(m: u32, o: vec3<f32>, d: vec3<f32>, limit: f32) -> Stream {
    var s: Stream;
    s.live = false;
    let r0 = medium_row(m, 0u);
    let r1 = medium_row(m, 1u);
    let r2 = medium_row(m, 2u);
    let origin = vec3<f32>(dot(r0.xyz, o) + r0.w, dot(r1.xyz, o) + r1.w, dot(r2.xyz, o) + r2.w);
    let dir = vec3<f32>(dot(r0.xyz, d), dot(r1.xyz, d), dot(r2.xyz, d));
    if !finite3(origin) || !finite3(dir) {
        return s;
    }
    var t0 = 0.0;
    var t1 = limit;
    for (var a = 0u; a < 3u; a++) {
        if abs(dir[a]) < 1e-30 {
            if origin[a] < 0.0 || origin[a] > 1.0 {
                return s;
            }
            continue;
        }
        let near = (0.0 - origin[a]) / dir[a];
        let far = (1.0 - origin[a]) / dir[a];
        t0 = max(t0, min(near, far));
        t1 = min(t1, max(near, far));
    }
    // NaN fails the comparison and also counts as a miss.
    if !(t1 > t0) {
        return s;
    }
    let dims = majorant_dims(m);
    // The cell is found a little inside the box, where rounding cannot put it outside.
    let inside = t0 + min(t1 - t0, 1.0) * 1e-4;
    s.cell = vec3<i32>(0);
    s.step = vec3<i32>(0);
    s.next = vec3<f32>(INF);
    s.delta = vec3<f32>(INF);
    for (var a = 0u; a < 3u; a++) {
        let n = f32(dims[a]);
        let g = (origin[a] + dir[a] * inside) * n;
        s.cell[a] = i32(clamp(floor(g), 0.0, n - 1.0));
        let dg = dir[a] * n;
        if abs(dg) > 1e-30 {
            s.step[a] = select(-1, 1, dg > 0.0);
            let boundary = select(f32(s.cell[a]), f32(s.cell[a]) + 1.0, dg > 0.0);
            s.next[a] = (boundary / n - origin[a]) / dir[a];
            s.delta[a] = 1.0 / abs(dg);
        }
    }
    s.origin = origin;
    s.dir = dir;
    s.t = t0;
    s.end = t1;
    s.cell_end = min(min(s.next.x, s.next.y), min(s.next.z, t1));
    s.rate = medium_rate(m, s.cell);
    s.live = true;
    return s;
}

// The next tentative collision of the stream `s` of medium `m`, or -1 when the ray has left the
// medium (`Stream::advance`).
fn advance(m: u32, s: ptr<function, Stream>) -> f32 {
    for (var guard = 0u; guard < MAX_CELL_STEPS; guard++) {
        if (*s).t >= (*s).end {
            return -1.0;
        }
        let rate = (*s).rate;
        if rate > 0.0 {
            // Distances between collisions are exponential; a step that crosses into the next
            // cell is drawn again there, which is exact because the process has no memory.
            let dt = -log(1.0 - rng_next()) / rate;
            if (*s).t + dt < (*s).cell_end {
                (*s).t += dt;
                return (*s).t;
            }
        }
        (*s).t = max((*s).t, (*s).cell_end);
        if (*s).t >= (*s).end {
            return -1.0;
        }
        // The axis whose wall comes first, as a mask: indexing a vector by a variable would put the
        // stream in memory.
        let nx = (*s).next;
        let x = nx.x <= nx.y && nx.x <= nx.z;
        let y = !x && nx.y <= nx.z;
        let axis = vec3<bool>(x, y, !x && !y);
        let step = select(vec3<i32>(0), (*s).step, axis);
        let cell = (*s).cell + step;
        (*s).cell = cell;
        if all(step == vec3<i32>(0)) || any(cell < vec3<i32>(0)) || any(cell >= majorant_dims(m)) {
            (*s).t = (*s).end;
            return -1.0;
        }
        let n = select(nx, nx + (*s).delta, axis);
        (*s).next = n;
        (*s).cell_end = min(min(n.x, n.y), min(n.z, (*s).end));
        (*s).rate = medium_rate(m, cell);
    }
    (*s).t = (*s).end;
    return -1.0;
}

// ---- free paths and shadows -------------------------------------------------------------------

// What happened to a ray on its way to the nearest surface (`Tracked`): it went through, was
// absorbed, or was scattered at distance `t` by a medium with this anisotropy, `albedo` being the
// share of the light met there that is scattered on.
struct Tracked {
    kind: u32,
    t: f32,
    anisotropy: f32,
    albedo: vec3<f32>,
    object: u32, // the object the medium stands for (light linking), or NO_HIT
}

// Follow the ray from `o` along `d` through the media up to `limit` (`medium::track`): `beta` is
// multiplied by what the media do to it, and the glow met on the way, weighted by the
// throughput, is added to `glow`. `by_chance`: light sampling could not have found that glow;
// without it, media whose glow is among the lights add none.
fn track(o: vec3<f32>, d: vec3<f32>, limit: f32, beta: ptr<function, vec3<f32>>, glow: ptr<function, vec3<f32>>, by_chance: bool) -> Tracked {
    rng_seed();
    let count = min(params.media.x, MEDIA_SLOTS);
    var streams: array<Stream, MEDIA_SLOTS>;
    var pending: array<f32, MEDIA_SLOTS>;
    var found = false;
    for (var i = 0u; i < MEDIA_SLOTS; i++) {
        pending[i] = INF;
    }
    for (var i = 0u; i < count; i++) {
        var s = stream_new(i, o, d, limit);
        if s.live {
            let first = advance(i, &s);
            streams[i] = s;
            if first >= 0.0 {
                pending[i] = first;
                found = true;
            }
        }
    }
    if !found {
        return Tracked(TRACK_THROUGH, 0.0, 0.0, vec3<f32>(0.0), NO_HIT);
    }
    // Media may overlap: their collisions are independent, so the nearest pending one comes next.
    for (var n = 0u; n < MAX_TRACK_STEPS; n++) {
        var nearest = 0u;
        var t = INF;
        for (var i = 0u; i < count; i++) {
            if pending[i] < t {
                t = pending[i];
                nearest = i;
            }
        }
        if !(t < INF) {
            return Tracked(TRACK_THROUGH, 0.0, 0.0, vec3<f32>(0.0), NO_HIT);
        }
        let m = nearest;
        var s = streams[m];
        let local = s.origin + s.dir * t;
        let density = medium_density(m, local);
        let absorb = medium_row(m, 3u).xyz * density;
        let scatter = medium_row(m, 4u).xyz * density;
        let rate = s.rate;
        let glows = medium_row(m, 5u).w;
        if glows > 0.0 && (by_chance || glows < 1.5) {
            *glow += *beta * medium_glow(m, local) / rate;
        }
        let unseen = max(vec3<f32>(rate) - absorb - scatter, vec3<f32>(0.0));
        // A real scattering or no collision, chosen by what each would leave of the path's light
        // summed over the channels; absorption is carried in the weights.
        let ws = dot(*beta, scatter);
        let wn = dot(*beta, unseen);
        let sum = ws + wn;
        if !(sum > 0.0) {
            *beta = vec3<f32>(0.0);
            return Tracked(TRACK_ABSORBED, 0.0, 0.0, vec3<f32>(0.0), NO_HIT);
        }
        if rng_next() * sum < ws {
            *beta *= scatter * (sum / (ws * rate));
            let total = absorb + scatter;
            let albedo = select(vec3<f32>(0.0), scatter / max(total, vec3<f32>(1e-30)), total > vec3<f32>(0.0));
            return Tracked(TRACK_SCATTER, t, medium_row(m, 3u).w, albedo, medium_word(m, 12u));
        }
        *beta *= unseen * (sum / (wn * rate));
        let later = advance(m, &s);
        streams[m] = s;
        pending[m] = select(INF, later, later >= 0.0);
    }
    *beta = vec3<f32>(0.0);
    return Tracked(TRACK_ABSORBED, 0.0, 0.0, vec3<f32>(0.0), NO_HIT);
}

// The share of light, by channel, that the media let through from `o` along `d` over `distance`
// (`medium::transmittance`; surfaces are not looked at).
fn transmittance(o: vec3<f32>, d: vec3<f32>, distance: f32) -> vec3<f32> {
    var through = vec3<f32>(1.0);
    var seeded = false;
    let count = min(params.media.x, MEDIA_SLOTS);
    for (var m = 0u; m < count; m++) {
        var s = stream_new(m, o, d, distance);
        if !s.live {
            continue;
        }
        if medium_word(m, 5u) == 0u && medium_word(m, 11u) == 0u {
            // Beer–Lambert law.
            let density = bitcast<f32>(medium_word(m, 6u));
            let depth = (medium_row(m, 3u).xyz + medium_row(m, 4u).xyz) * (density * (s.end - s.t));
            through *= exp(-depth);
            continue;
        }
        if !seeded {
            rng_seed();
            seeded = true;
        }
        for (var steps = 0u; steps <= MAX_TRACK_STEPS; steps++) {
            let t = advance(m, &s);
            if t < 0.0 {
                break;
            }
            if steps == MAX_TRACK_STEPS {
                return vec3<f32>(0.0);
            }
            let local = s.origin + s.dir * t;
            let density = medium_density(m, local);
            let extinction = (medium_row(m, 3u).xyz + medium_row(m, 4u).xyz) * density;
            through *= max(vec3<f32>(1.0) - extinction / s.rate, vec3<f32>(0.0));
            let most = max3(through);
            if !(most > 0.0) {
                return vec3<f32>(0.0);
            }
            // Nearly opaque: stop at random rather than refine a value close to zero.
            if most < 0.05 {
                let keep = most / 0.05;
                if rng_next() >= keep {
                    return vec3<f32>(0.0);
                }
                through /= keep;
            }
        }
    }
    return through;
}

// The share of a light's radiance the media let through to `p` (all of it without media, which
// then draws no random numbers; `shadow_media`).
fn shadow_media(p: vec3<f32>, wi: vec3<f32>, distance: f32) -> vec3<f32> {
    if !FEATURE_MEDIA || params.media.x == 0u {
        return vec3<f32>(1.0);
    }
    return transmittance(p, wi, distance);
}

// Whether a surface or fibre blocks the segment from `p`, a point in open space, along `dir` up to
// `distance` (`Scene::occluded_from_point`).
fn occluded_from_point(p: vec3<f32>, dir: vec3<f32>, distance: f32) -> bool {
    var tmax = INF;
    if distance < INF {
        tmax = distance * (1.0 - 2e-4) - 1e-5;
    }
    return tmax > 0.0 && blocked(p, dir, tmax);
}

// ---- scattering -------------------------------------------------------------------------------

// The Henyey–Greenstein phase function (`medium::phase`).
fn phase_hg(c: f32, g: f32) -> f32 {
    let dd = max(1.0 + g * g - 2.0 * g * c, 1e-8);
    return (1.0 - g * g) / (4.0 * PI * dd * sqrt(dd));
}

// A direction scattered from light travelling along `dir`, drawn in proportion to the phase
// function (`medium::sample_phase`).
fn sample_phase(dir: vec3<f32>, g: f32, u: vec2<f32>) -> vec3<f32> {
    var c = 1.0 - 2.0 * u.x;
    if abs(g) >= 1e-3 {
        let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * u.x);
        c = clamp((1.0 + g * g - s * s) / (2.0 * g), -1.0, 1.0);
    }
    let sn = sqrt(max(1.0 - c * c, 0.0));
    let phi = 2.0 * PI * u.y;
    return normalize_or(to_world(frame_new(dir), vec3<f32>(sn * cos(phi), sn * sin(phi), c)), dir);
}

// One path vertex inside a medium (`medium_step`): direct light from one chosen light, already
// weighted, then the direction the path goes on in and its density.
struct MediumStep {
    direct: vec3<f32>,
    info: u32, // the light `direct` came from (light groups); a point in a medium is lit by every light
    wi: vec3<f32>,
    pdf: f32,
}

fn medium_step(p: vec3<f32>, dir: vec3<f32>, g: f32, object: u32) -> MediumStep {
    var direct = vec3<f32>(0.0);
    var info = NO_INFO;
    if params.strategy != 2u && params.light_count > 0u {
        let pick = next1();
        let u = next2();
        let ls = sample_light(p, pick, u);
        if ls.pdf > 0.0 && reaches(light_info(ls.entry), object) {
            let f = phase_hg(dot(dir, ls.wi), g);
            if f > 0.0 && !occluded_from_point(p, ls.wi, ls.distance) {
                var weight = 1.0;
                if !ls.delta && params.strategy == 0u {
                    weight = power_heuristic(ls.pdf, f);
                }
                direct = sanitize(transmittance(p, ls.wi, ls.distance) * ls.radiance * (f * weight / ls.pdf));
                info = light_info(ls.entry);
            }
        }
    }
    let wi = sample_phase(dir, g, next2());
    return MediumStep(direct, info, wi, phase_hg(dot(dir, wi), g));
}
