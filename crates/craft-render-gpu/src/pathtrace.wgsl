// The Craft path tracer as one compute kernel. It mirrors craft-render-core statement for
// statement (same sample sequence, same surface model, same estimator); the CPU crate documents
// the sources of each part. One invocation renders `params.samples` samples of one pixel.

struct Params {
    cam_origin: vec4<f32>,   // w: half width of the image plane
    cam_right: vec4<f32>,    // w: half height
    cam_up: vec4<f32>,       // w: aperture radius
    cam_forward: vec4<f32>,  // w: focus distance
    prev_origin: vec4<f32>,  // the previous frame's camera; w: half width
    prev_right: vec4<f32>,   // w: half height
    prev_up: vec4<f32>,      // w: 1 when there is a previous camera
    prev_forward: vec4<f32>, // w: 1 when it is orthographic
    env: vec4<f32>,          // rgb: constant environment radiance, w: probability of choosing the environment
    size: vec2<u32>,
    first_sample: u32,
    samples: u32,
    seed: u32,
    max_depth: u32,
    roulette_start: u32,
    light_count: u32,
    ortho: u32,
    node_count: u32,
    clamp_indirect: f32,
    strategy: u32,        // 0 both estimators (MIS), 1 light sampling only, 2 BSDF sampling only
    z_bits: u32,          // index bits of the z-curve pixel order; 255: every pixel on its own
    light_tree: u32,      // 1: lights with a position are chosen by the light tree
    positional: u32,      // how many light entries have a position
    positional_mass: f32, // probability that one of them is chosen at all
    tree_nodes: u32,      // where the light tree starts in `words` (8 words per node)
    tree_paths: u32,      // where the root-to-leaf turns of every light start in `words` (2 each)
    env_w: u32,           // size of the image of the surroundings; 0: constant environment
    env_h: u32,
    env_pixels: u32,      // where its pixels start in `blob`
    env_marginal: u32,    // where its row table starts in `words`
    env_conditional: u32, // where its per-row column tables start in `words`
    env_turn: f32,
    textures: u32,        // where the texture table starts in `words` (4 words per texture)
    texture_count: u32,
    has_cutouts: u32,
    has_env: u32,
    restir_mode: u32,       // 0 off, 1 unbiased, 2 viewport
    restir_candidates: u32,
    restir_neighbors: u32,
    restir_radius: f32,
    restir_history: f32,
    max_diffuse: u32,       // most bounces by kind of scattering
    max_glossy: u32,
    max_transmission: u32,
    lens: vec4<f32>,          // x: aperture blades (0: round), y: blade turn, z: radial distortion
    white_balance: vec4<f32>, // rgb: gain on every sample
    hair: vec4<u32>,          // x: curve sets, y: where their table starts in `words` (hair.wgsl)
    media: vec4<u32>,         // x: media, y: their table in `words`, z: black-body table in `blob`, w: its rows (media.wgsl)
    motion: vec4<u32>,        // x: where the objects' to-previous rows start in `blob`, y: how many
    // Motion blur: x where the moving triangles' tree starts in `words` (8 words a node), y its
    // nodes (0: nothing moves), z keys per triangle, w where their keyed rows start in `blob`
    shutter: vec4<u32>,
    // x: slot of the first moving triangle in `tris` and `attrs`, y: 1 when the camera moves
    shutter_info: vec4<u32>,
    close_origin: vec4<f32>,  // the camera when the shutter closes (`cam_*` is it when it opens)
    close_right: vec4<f32>,
    close_up: vec4<f32>,
    close_forward: vec4<f32>,
    // x: number of this renderer's first sample, y: samples a pixel takes before adaptive
    // sampling may stop it, z: the noise threshold's bits (0: adaptive sampling off)
    sampling: vec4<u32>,
    tile: vec4<u32>,          // the pixels the main kernel renders: left, top, width, height
    instancing: vec4<u32>,    // instanced geometry (instances.wgsl)
    visibility: vec4<u32>,    // x: where the objects' [flags, id] pairs start in `words`, y: how many
                              // (0: every object default), z: 1 when some object casts no shadow
    links: vec4<u32>,         // light linking and groups: x where the per-light words start in
                              // `words`, y where the per-object link masks start, z how many
                              // objects have a mask, w how many light groups the film has
    toon: vec4<f32>,          // the cel-shading style (toon.wgsl): bands (0: off), softness, shadow, rim
    toon_lights: vec4<u32>,   // x: where its lights' rows start in `blob` (three each), y: how many, z: object centres, w: how many
}

struct Tri {
    p0: vec3<f32>,
    pad0: u32,
    e1: vec3<f32>,
    pad1: u32,
    e2: vec3<f32>,
    pad2: u32,
}

struct Attr {
    n0: vec3<f32>,
    material: u32,
    n1: vec3<f32>,
    light: i32, // entry in `lights`, or -1
    n2: vec3<f32>,
    prim: u32, // the triangle's index in the scene
    uv0: vec2<f32>,
    uv1: vec2<f32>,
    uv2: vec2<f32>,
    pad: vec2<f32>,
}

const FLAG_TRANSMISSIVE: u32 = 1u;
const FLAG_CUTOUTS: u32 = 2u;
const FLAG_AXES: u32 = 4u;

// Per-object visibility flags (in `words`, see `params.visibility`); 0 is the default.
const VIS_NO_CAMERA: u32 = 1u;
const VIS_NO_SECONDARY: u32 = 2u;
const VIS_NO_SHADOWS: u32 = 4u;
const VIS_MATTE: u32 = 8u;

struct Mat {
    base: vec3<f32>, // colour × weight
    metalness: f32,
    specular_color: vec3<f32>,
    roughness: f32,
    transmission_tint: vec3<f32>,
    ior: f32,
    coat_color: vec3<f32>,
    coat: f32,
    fuzz_color: vec3<f32>,
    fuzz: f32,
    absorption: vec3<f32>,
    specular_weight: f32,
    base_color: vec3<f32>, // without the weight (the albedo feature of a path that ends at once)
    opacity: f32,
    diffuse_roughness: f32,
    anisotropy: f32,
    transmission: f32,
    coat_roughness: f32,
    coat_ior: f32,
    fuzz_roughness: f32,
    thin_film: f32,
    thin_film_thickness: f32,
    thin_film_ior: f32,
    normal_scale: f32,
    bump_scale: f32,
    flags: u32,
    base_tex: i32, // textures: an index into the texture table, or -1
    rough_tex: i32,
    metal_tex: i32,
    normal_tex: i32,
    opacity_tex: i32,
    bump_tex: i32,
    subsurface: i32, // where the medium inside starts in `blob` (two rows), or -1 (see `walk`)
    map_flags: u32,  // MAP_TRIPLANAR, MAP_FULL_SIZE: how the colour, roughness, metalness and opacity maps are read
    map_scale: f32,  // world units per repeat of a triplanar map
    map_sharpness: f32, // exponent on |n| of the triplanar blend
    pad1: u32,
    pad2: u32,
}

const MAP_TRIPLANAR: u32 = 1u;
const MAP_FULL_SIZE: u32 = 2u;
// Ray cones (RayCone on the CPU): grazing angles widen a footprint by at most 1 / this cosine,
// and a cone's spread grows to at most this.
const MIN_CONE_COSINE: f32 = 0.05;
const MAX_CONE_SPREAD: f32 = 4.0;

struct LightEntry {
    p0: vec3<f32>,
    kind: u32, // 0 triangle, 1 two-sided triangle, 2 point, 3 directional, 4 environment, 5 spot, 6 sun
    e1: vec3<f32>,
    cdf: f32,
    e2: vec3<f32>,
    area: f32,
    radiance: vec3<f32>,
    pmf: f32,
}

// What a pixel accumulates: the image and the feature images a denoiser reads.
struct Pixel {
    radiance: vec4<f32>, // w: samples
    albedo: vec4<f32>,   // w: distance to the first surface
    normal: vec4<f32>,   // w: squared luminance
    motion: vec4<f32>,   // xy: screen motion in pixels, z: alpha sum, w: bits of sample 0's object ID
    odd: vec4<f32>,      // rgb: radiance of the samples with an odd index, w: how many there are
    diffuse: vec4<f32>,  // rgb: the light passes, which add up to `radiance`
    specular: vec4<f32>,
    emission: vec4<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read> tris: array<Tri>;
@group(0) @binding(3) var<storage, read> attrs: array<Attr>;
@group(0) @binding(4) var<storage, read> materials: array<Mat>;
@group(0) @binding(5) var<storage, read> lights: array<LightEntry>;
// Four-float rows: the albedo table first, then texture and environment pixels.
@group(0) @binding(6) var<storage, read> blob: array<vec4<f32>>;
// Plain words: the light tree, the environment's sampling tables and the texture table.
@group(0) @binding(7) var<storage, read> words: array<u32>;
@group(0) @binding(8) var<storage, read_write> accum: array<Pixel>;
// Resampled direct lighting (only the ReSTIR kernels use these): the first surface of every
// pixel for two samples, and four planes of reservoirs.
@group(0) @binding(9) var<storage, read_write> gbuf: array<GBuf>;
@group(0) @binding(10) var<storage, read_write> resv: array<Resv>;

const PI: f32 = 3.14159265358979;
const INF: f32 = 3.0e38;
const NO_HIT: u32 = 0xffffffffu;
const TABLE: u32 = 32u;
const ALPHA_MIN: f32 = 1e-3;
const MU_82: f32 = 0.142857142857;
const BELOW_ONE: f32 = 0.99999994;

fn wordf(i: u32) -> f32 {
    return bitcast<f32>(words[i]);
}

fn finite(x: f32) -> bool {
    // NaN fails every comparison.
    return x == x && abs(x) < INF;
}

fn finite3(v: vec3<f32>) -> bool {
    return all(v == v) && all(abs(v) < vec3<f32>(INF));
}

// The unit vector along `v`, or `fallback` when `v` has no direction.
fn normalize_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    if l > 0.0 && l < INF {
        let r = v / l;
        if finite3(r) {
            return r;
        }
    }
    return fallback;
}

// ---- sampling ---------------------------------------------------------------------------

var<private> s_index: u32;
var<private> s_seed: u32;
var<private> s_dim: u32;

fn hash32(v: u32) -> u32 {
    var x = v;
    x ^= x >> 16u;
    x *= 0x7feb352du;
    x ^= x >> 15u;
    x *= 0x846ca68bu;
    x ^= x >> 16u;
    return x;
}

fn hash_combine(seed: u32, v: u32) -> u32 {
    return hash32(seed ^ (v * 0x9e3779b9u + 0x85ebca6bu + (seed << 6u) + (seed >> 2u)));
}

fn laine_karras(v: u32, seed: u32) -> u32 {
    var x = v + seed;
    x ^= x * 0x6c50b47cu;
    x ^= x * 0xb82f1e52u;
    x ^= x * 0xc7afe638u;
    x ^= x * 0x8d22f6e6u;
    return x;
}

fn owen(x: u32, seed: u32) -> u32 {
    return reverseBits(laine_karras(reverseBits(x), seed));
}

fn sobol1(index: u32) -> u32 {
    var i = index;
    var v = 0x80000000u;
    var x = 0u;
    while i != 0u {
        if (i & 1u) != 0u {
            x ^= v;
        }
        v ^= v >> 1u;
        i >>= 1u;
    }
    return x;
}

fn spread_bits(value: u32) -> u32 {
    var v = value & 0xffffu;
    v = (v | (v << 8u)) & 0x00ff00ffu;
    v = (v | (v << 4u)) & 0x0f0f0f0fu;
    v = (v | (v << 2u)) & 0x33333333u;
    return (v | (v << 1u)) & 0x55555555u;
}

fn next2() -> vec2<f32> {
    let s = hash_combine(s_seed, s_dim);
    s_dim += 1u;
    let i = owen(s_index, s);
    let x = owen(reverseBits(i), hash32(s ^ 0x68bc21ebu));
    let y = owen(sobol1(i), hash32(s ^ 0x02e5be93u));
    return vec2<f32>(f32(x >> 8u), f32(y >> 8u)) * (1.0 / 16777216.0);
}

fn next1() -> f32 {
    return next2().x;
}

// A uniform point in the regular polygon of `n` sides inscribed in the unit circle, turned by
// `rotation` (the twin of craft-render-core's polygon_point).
fn polygon_point(u: vec2<f32>, n: u32, rotation: f32) -> vec2<f32> {
    let m = max(n, 3u);
    let k = min(u.x * f32(m), f32(m) - 1e-4);
    let i = floor(k);
    let along = k - i;
    let step = 2.0 * PI / f32(m);
    let a0 = rotation + i * step;
    let v0 = vec2<f32>(cos(a0), sin(a0));
    let v1 = vec2<f32>(cos(a0 + step), sin(a0 + step));
    return (v0 * (1.0 - along) + v1 * along) * sqrt(max(u.y, 0.0));
}

fn concentric_disk(u: vec2<f32>) -> vec2<f32> {
    let o = u * 2.0 - vec2<f32>(1.0);
    if o.x == 0.0 && o.y == 0.0 {
        return vec2<f32>(0.0);
    }
    var r: f32;
    var theta: f32;
    if abs(o.x) > abs(o.y) {
        r = o.x;
        theta = PI / 4.0 * (o.y / o.x);
    } else {
        r = o.y;
        theta = PI / 2.0 - PI / 4.0 * (o.x / o.y);
    }
    return vec2<f32>(cos(theta), sin(theta)) * r;
}

fn cosine_hemisphere(u: vec2<f32>) -> vec3<f32> {
    let d = concentric_disk(u);
    return vec3<f32>(d.x, d.y, sqrt(max(1.0 - dot(d, d), 0.0)));
}

fn uniform_sphere(u: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - 2.0 * u.x;
    let r = sqrt(max(1.0 - z * z, 0.0));
    let phi = 2.0 * PI * u.y;
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}

fn power_heuristic(a: f32, b: f32) -> f32 {
    if a >= INF {
        return 1.0;
    }
    let a2 = a * a;
    let b2 = b * b;
    if a2 + b2 > 0.0 {
        return a2 / (a2 + b2);
    }
    return 0.0;
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn max3(v: vec3<f32>) -> f32 {
    return max(v.x, max(v.y, v.z));
}

fn sanitize(c: vec3<f32>) -> vec3<f32> {
    // NaN fails every comparison, so `c == c` is false exactly for NaN.
    if !(all(c == c) && all(abs(c) < vec3<f32>(INF))) {
        return vec3<f32>(0.0);
    }
    return max(c, vec3<f32>(0.0));
}

// ---- textures ---------------------------------------------------------------------------

// One texel of a level of `w` × `h` texels whose pixels start at `base` in `blob`, repeating.
fn level_texel(base: u32, w: i32, h: i32, x: i32, y: i32) -> vec4<f32> {
    let xi = ((x % w) + w) % w;
    let yi = ((y % h) + h) % h;
    return blob[base + u32(yi) * u32(w) + u32(xi)];
}

// Bilinear, repeating, in one level; pixel centres sit at (i + 0.5) / size.
fn level_bilinear(base: u32, wu: u32, hu: u32, uv: vec2<f32>) -> vec4<f32> {
    let w = i32(wu);
    let h = i32(hu);
    let u = min(uv.x - floor(uv.x), BELOW_ONE);
    let v = min(uv.y - floor(uv.y), BELOW_ONE);
    let fx = u * f32(wu) - 0.5;
    let fy = v * f32(hu) - 0.5;
    let x0 = floor(fx);
    let y0 = floor(fy);
    let tx = fx - x0;
    let ty = fy - y0;
    let xi = i32(x0);
    let yi = i32(y0);
    return level_texel(base, w, h, xi, yi) * ((1.0 - tx) * (1.0 - ty)) + level_texel(base, w, h, xi + 1, yi) * (tx * (1.0 - ty))
        + level_texel(base, w, h, xi, yi + 1) * ((1.0 - tx) * ty) + level_texel(base, w, h, xi + 1, yi + 1) * (tx * ty);
}

// Bilinear, repeating, at full size.
fn tex_sample(id: i32, uv: vec2<f32>) -> vec4<f32> {
    if !(finite(uv.x) && finite(uv.y)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let t = params.textures + u32(id) * 4u;
    return level_bilinear(words[t], words[t + 1u], words[t + 2u], uv);
}

// Trilinear between the two mip levels around `lod` when `mipmapped` and `lod` is above 0, else
// bilinear at full size (MipChain::sample_lod on the CPU). The levels follow level 0 in `blob`,
// each halving each side (rounding down, at least 1).
fn tex_sample_lod(id: i32, uv: vec2<f32>, lod: f32, mipmapped: bool) -> vec4<f32> {
    if !(finite(uv.x) && finite(uv.y)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let t = params.textures + u32(id) * 4u;
    let levels = max(words[t + 3u] >> 1u, 1u);
    var base = words[t];
    var w = words[t + 1u];
    var h = words[t + 2u];
    if !(mipmapped && lod > 0.0 && lod < INF) || levels <= 1u {
        return level_bilinear(base, w, h, uv);
    }
    let d = min(lod, f32(levels - 1u));
    let fl = floor(d);
    let level = min(u32(fl), levels - 1u);
    let blend = d - fl;
    for (var k = 0u; k < level; k++) {
        base += w * h;
        w = max(w / 2u, 1u);
        h = max(h / 2u, 1u);
    }
    var s = level_bilinear(base, w, h, uv) * (1.0 - blend);
    if blend > 0.0 && level + 1u < levels {
        base += w * h;
        w = max(w / 2u, 1u);
        h = max(h / 2u, 1u);
        s += level_bilinear(base, w, h, uv) * blend;
    }
    return s;
}

fn tex_is_gray(id: i32) -> bool {
    return (words[params.textures + u32(id) * 4u + 3u] & 1u) != 0u;
}

fn tex_gray(id: i32, uv: vec2<f32>) -> f32 {
    let p = tex_sample(id, uv);
    if tex_is_gray(id) {
        return p.x;
    }
    return luminance(p.rgb);
}

// Where a map is read (MapPoint on the CPU): texture coordinate, footprint width in world units,
// texture-coordinate units per world unit, world position and normal before maps.
struct MapPt {
    uv: vec2<f32>,
    footprint: f32,
    density: f32,
    p: vec3<f32>,
    n: vec3<f32>,
}

// The map point of a triangle at barycentrics (u, v) for a footprint `footprint` wide
// (Scene::surface and Scene::map_point on the CPU).
fn map_point(tri: Tri, at: Attr, u: f32, v: f32, footprint: f32) -> MapPt {
    let bw = 1.0 - u - v;
    var mp: MapPt;
    mp.uv = at.uv0 * bw + at.uv1 * u + at.uv2 * v;
    mp.footprint = footprint;
    let gn = cross(tri.e1, tri.e2);
    let gl = length(gn);
    let d1 = at.uv1 - at.uv0;
    let d2 = at.uv2 - at.uv0;
    var density = sqrt(abs(d1.x * d2.y - d1.y * d2.x) / gl);
    if !finite(density) {
        density = 0.0;
    }
    mp.density = density;
    mp.p = tri.p0 + tri.e1 * u + tri.e2 * v;
    mp.n = normalize_or(at.n0 * bw + at.n1 * u + at.n2 * v, gn / max(gl, 1e-30));
    return mp;
}

// The width of a cone's footprint at distance t on a surface at cosine `c` (RayCone::footprint).
fn cone_footprint(cone: vec2<f32>, t: f32, c: f32) -> f32 {
    let f = abs(cone.x + cone.y * t) / max(abs(c), MIN_CONE_COSINE);
    return select(0.0, f, finite(f));
}

// RayCone::advanced: the cone of a ray that goes straight on from distance t.
fn cone_advanced(cone: vec2<f32>, t: f32) -> vec2<f32> {
    let w = cone.x + cone.y * t;
    return vec2<f32>(select(0.0, w, finite(w)), cone.y);
}

// RayCone::scattered: a bounce by a lobe of microfacet width `alpha` (1: diffuse).
fn cone_scattered(cone: vec2<f32>, t: f32, alpha: f32) -> vec2<f32> {
    let a = select(1.0, clamp(alpha, 0.0, 1.0), finite(alpha));
    let next = cone_advanced(cone, t);
    return vec2<f32>(next.x, min(next.y + 2.0 * a, MAX_CONE_SPREAD));
}

// The camera rays' cone: a pinhole's start at a point and widen by a pixel per unit of distance,
// an orthographic camera's start a pixel wide (PreparedCamera::pixel_cone).
fn camera_cone() -> vec2<f32> {
    var step = 2.0 * params.cam_right.w / f32(max(params.size.y, 1u));
    if !finite(step) {
        step = 0.0;
    }
    if params.ortho != 0u {
        return vec2<f32>(step, 0.0);
    }
    return vec2<f32>(0.0, step);
}

// Image `id` at a map point, projected and filtered as the material says (Material::sample_map).
fn map_sample(m: Mat, id: i32, mp: MapPt) -> vec4<f32> {
    let t = params.textures + u32(id) * 4u;
    let size = sqrt(f32(words[t + 1u]) * f32(words[t + 2u]));
    let mipmapped = (m.map_flags & MAP_FULL_SIZE) == 0u;
    if (m.map_flags & MAP_TRIPLANAR) != 0u && finite3(mp.p) {
        let a = abs(mp.n);
        var w = vec3<f32>(0.0);
        if a.x > 0.0 {
            w.x = pow(a.x, m.map_sharpness);
        }
        if a.y > 0.0 {
            w.y = pow(a.y, m.map_sharpness);
        }
        if a.z > 0.0 {
            w.z = pow(a.z, m.map_sharpness);
        }
        let sum = w.x + w.y + w.z;
        if sum > 0.0 && sum < INF {
            w = w / sum;
            let density = 1.0 / m.map_scale;
            let lod = log2(mp.footprint * density * size);
            var o = vec4<f32>(0.0);
            if w.x > 0.0 {
                o += tex_sample_lod(id, vec2<f32>(mp.p.z, -mp.p.y) * density, lod, mipmapped) * w.x;
            }
            if w.y > 0.0 {
                o += tex_sample_lod(id, vec2<f32>(mp.p.x, mp.p.z) * density, lod, mipmapped) * w.y;
            }
            if w.z > 0.0 {
                o += tex_sample_lod(id, vec2<f32>(mp.p.x, -mp.p.y) * density, lod, mipmapped) * w.z;
            }
            return o;
        }
    }
    let lod = log2(mp.footprint * mp.density * size);
    return tex_sample_lod(id, mp.uv, lod, mipmapped);
}

fn mat_opacity(m: Mat, mp: MapPt) -> f32 {
    if m.opacity_tex < 0 {
        return m.opacity;
    }
    let s = map_sample(m, m.opacity_tex, mp);
    var a = s.w;
    if tex_is_gray(m.opacity_tex) {
        a = s.x;
    }
    return m.opacity * clamp(a, 0.0, 1.0);
}

// ---- intersection -----------------------------------------------------------------------

struct Hit {
    t: f32,
    u: f32,
    v: f32,
    slot: u32,
    inst: u32, // the instance (instances.wgsl), or NO_HIT for the scene's own triangles
}

// Visibility flags of object `o`.
fn object_flags(o: u32) -> u32 {
    if o >= params.visibility.y {
        return 0u;
    }
    return words[params.visibility.x + 2u * o];
}

// The object-ID image's value for object `o` (NO_HIT: nothing was hit, 0).
fn object_id(o: u32) -> u32 {
    if o == NO_HIT {
        return 0u;
    }
    if o >= params.visibility.y {
        return o + 1u;
    }
    return words[params.visibility.x + 2u * o + 1u];
}

// Whether the surface at a hit stops a shadow ray. Objects that cast no shadow never do;
// cut-outs block in proportion to their opacity (a fixed pattern per point decides, so the
// answer is repeatable).
fn blocks(slot: u32, u: f32, v: f32) -> bool {
    let at = attrs[slot];
    if FEATURE_VISIBILITY && params.visibility.z != 0u && (object_flags(bitcast<u32>(at.pad.x)) & VIS_NO_SHADOWS) != 0u {
        return false;
    }
    let m = materials[at.material];
    if (m.flags & FLAG_CUTOUTS) == 0u {
        return true;
    }
    // Shadow rays carry no cone: the full-size image.
    let opacity = mat_opacity(m, map_point(tris[slot], at, u, v, 0.0));
    if opacity >= 1.0 {
        return true;
    }
    let vb = bitcast<u32>(v);
    let pattern = hash_combine(at.prim, bitcast<u32>(u) ^ ((vb << 16u) | (vb >> 16u)));
    return opacity > 0.0 && f32(pattern >> 8u) / 16777216.0 < opacity;
}

// Test the triangles of a leaf against the ray; returns true when the query is answered
// (any hit found). `best` is the closest hit so far.
fn leaf_hit(first: u32, count: u32, o: vec3<f32>, d: vec3<f32>, mode: u32, best: ptr<function, Hit>) -> bool {
    for (var slot = first; slot < first + count; slot++) {
        let tri = tris[slot];
        let p = cross(d, tri.e2);
        let det = dot(tri.e1, p);
        if det == 0.0 {
            continue;
        }
        let idet = 1.0 / det;
        let s = o - tri.p0;
        let u = dot(s, p) * idet;
        if !(u >= 0.0 && u <= 1.0) {
            continue;
        }
        let q = cross(s, tri.e1);
        let v = dot(d, q) * idet;
        if !(v >= 0.0 && u + v <= 1.0) {
            continue;
        }
        let t = dot(tri.e2, q) * idet;
        if t > 0.0 && t < (*best).t {
            if mode == 2u && !blocks(slot, u, v) {
                continue;
            }
            *best = Hit(t, u, v, slot, NO_HIT);
            if mode != 0u {
                return true;
            }
        }
    }
    return false;
}

// The two ray queries the kernel makes. Everything above is one implementation of them (BVH
// traversal in the shader); another backend, such as hardware ray queries, replaces these two.
// Instances (instances.wgsl) are traced in software after them, whichever implementation it is.
fn trace_closest(o: vec3<f32>, d: vec3<f32>) -> Hit {
    var best = intersect(o, d, INF, 0u);
    if FEATURE_INSTANCES && params.instancing.y != 0u {
        intersect_instances(o, d, 0u, &best);
    }
    if FEATURE_MOTION && params.shutter.y != 0u {
        best = motion_intersect(o, d, best, 0u);
    }
    return best;
}

fn trace_any(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> bool {
    // Mode 2 (look at each hit) when cut-outs or objects that cast no shadow are in the scene.
    let mode = select(1u, 2u, params.has_cutouts != 0u || (FEATURE_VISIBILITY && params.visibility.z != 0u));
    if intersect(o, d, tmax, mode).slot != NO_HIT {
        return true;
    }
    if FEATURE_INSTANCES && params.instancing.y != 0u {
        var best = Hit(tmax, 0.0, 0.0, NO_HIT, NO_HIT);
        if intersect_instances(o, d, mode, &best) {
            return true;
        }
    }
    return FEATURE_MOTION && params.shutter.y > 0u && motion_intersect(o, d, Hit(tmax, 0.0, 0.0, NO_HIT, NO_HIT), mode).slot != NO_HIT;
}

// ---- motion blur ------------------------------------------------------------------------
// Triangles that move while the shutter is open have their corners at `params.shutter.z` keys
// spread over it and move in straight lines between keys; every path is traced at its own
// moment `g_time` (0: open, 1: closed). They have their own tree (bounding every key) in `words`
// and six rows per key in `blob` (three corners, three corner normals), in the tree's slot order;
// in `tris` and `attrs` they follow the still triangles. Mirrors craft-render-bvh's motion module.

var<private> g_time: f32;

// The key before `g_time` and how far towards the next, as (key, fraction).
fn motion_key() -> vec2<f32> {
    let segments = f32(max(params.shutter.z, 2u) - 1u);
    let t = clamp(g_time, 0.0, 1.0) * segments;
    let k = min(floor(t), segments - 1.0);
    return vec2<f32>(k, t - k);
}

fn motion_row(slot: u32, key: u32, row: u32) -> vec3<f32> {
    return blob[params.shutter.w + (slot * params.shutter.z + key) * 6u + row].xyz;
}

// Corner (rows 0 to 2) or corner normal (rows 3 to 5) of moving slot `slot` at `g_time`.
fn motion_at(slot: u32, row: u32) -> vec3<f32> {
    let k = motion_key();
    let key = u32(k.x);
    return mix(motion_row(slot, key, row), motion_row(slot, key + 1u, row), k.y);
}

fn motion_tri(slot: u32) -> Tri {
    let p0 = motion_at(slot, 0u);
    return Tri(p0, 0u, motion_at(slot, 1u) - p0, 0u, motion_at(slot, 2u) - p0, 0u);
}

// The triangle and the attributes at a slot of `tris` and `attrs` that is not an instance's
// (instances.wgsl's `hit_tri` and `hit_attr` handle those), moving ones where they are at
// `g_time`. Moving slots follow the still ones; instanced meshes' slots follow the moving ones.
fn slot_tri(slot: u32) -> Tri {
    if FEATURE_MOTION && params.shutter.y > 0u && slot >= params.shutter_info.x {
        return motion_tri(slot - params.shutter_info.x);
    }
    return tris[slot];
}

fn slot_attr(slot: u32) -> Attr {
    var at = attrs[slot];
    if FEATURE_MOTION && params.shutter.y > 0u && slot >= params.shutter_info.x {
        let m = slot - params.shutter_info.x;
        at.n0 = motion_at(m, 3u);
        at.n1 = motion_at(m, 4u);
        at.n2 = motion_at(m, 5u);
    }
    return at;
}

fn motion_box(index: u32, o: vec3<f32>, inv: vec3<f32>, tmax: f32) -> f32 {
    let at = params.shutter.x + index * 8u;
    let lo = vec3<f32>(wordf(at), wordf(at + 1u), wordf(at + 2u));
    let hi = vec3<f32>(wordf(at + 4u), wordf(at + 5u), wordf(at + 6u));
    let t0 = (lo - o) * inv;
    let t1 = (hi - o) * inv;
    let near = max(max(min(t0.x, t1.x), max(min(t0.y, t1.y), min(t0.z, t1.z))), 0.0);
    let far = min(min(max(t0.x, t1.x), min(max(t0.y, t1.y), max(t0.z, t1.z))), tmax);
    if near <= far {
        return near;
    }
    return INF;
}

// `best` with the moving triangles taken into account: the closest hit (mode 0), any hit (mode 1)
// or any hit that blocks light (mode 2), at `g_time`.
fn motion_intersect(o: vec3<f32>, d: vec3<f32>, start: Hit, mode: u32) -> Hit {
    var best = start;
    let inv = vec3<f32>(1.0) / d;
    if motion_box(0u, o, inv, best.t) >= INF {
        return best;
    }
    var stack: array<u32, 64>;
    var sp = 0u;
    var at = 0u;
    for (var guard = 0u; guard < 1048576u; guard++) {
        let base = params.shutter.x + at * 8u;
        let a = words[base + 3u];
        let count = words[base + 7u];
        var next_node = NO_HIT;
        if count > 0u {
            for (var slot = a; slot < a + count; slot++) {
                let tri = motion_tri(slot);
                let p = cross(d, tri.e2);
                let det = dot(tri.e1, p);
                if det == 0.0 {
                    continue;
                }
                let idet = 1.0 / det;
                let s = o - tri.p0;
                let u = dot(s, p) * idet;
                if !(u >= 0.0 && u <= 1.0) {
                    continue;
                }
                let q = cross(s, tri.e1);
                let v = dot(d, q) * idet;
                if !(v >= 0.0 && u + v <= 1.0) {
                    continue;
                }
                let t = dot(tri.e2, q) * idet;
                if t > 0.0 && t < best.t {
                    let gslot = params.shutter_info.x + slot;
                    if mode == 2u && !blocks(gslot, u, v) {
                        continue;
                    }
                    best = Hit(t, u, v, gslot, NO_HIT);
                    if mode != 0u {
                        return best;
                    }
                }
            }
        } else {
            let l = at + 1u;
            let r = at + a;
            let tl = motion_box(l, o, inv, best.t);
            let tr = motion_box(r, o, inv, best.t);
            if tl < INF && tr < INF {
                next_node = select(r, l, tl <= tr);
                if sp < 64u {
                    stack[sp] = select(l, r, tl <= tr);
                    sp += 1u;
                }
            } else if tl < INF {
                next_node = l;
            } else if tr < INF {
                next_node = r;
            }
        }
        if next_node == NO_HIT {
            if sp == 0u {
                break;
            }
            sp -= 1u;
            next_node = stack[sp];
        }
        at = next_node;
    }
    return best;
}

// The moment of the shutter a sample is traced at, drawn as craft-render-core's
// `Sampler::draw_time` does: from a branch of the sample's sequence, leaving the rest unchanged.
fn draw_time() -> f32 {
    let seed = s_seed;
    let dim = s_dim;
    s_seed = hash_combine(seed ^ 0x3c6ef372u, 0x74696d65u);
    s_dim = 0u;
    let t = next2().x;
    s_seed = seed;
    s_dim = dim;
    return t;
}

fn spawn_origin(p: vec3<f32>, ng: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let eps = 4e-5 * (1.0 + max3(abs(p)));
    let side = select(-1.0, 1.0, dot(dir, ng) >= 0.0);
    return p + ng * (eps * side);
}

fn occluded(p: vec3<f32>, ng: vec3<f32>, dir: vec3<f32>, distance: f32) -> bool {
    let o = spawn_origin(p, ng, dir);
    if distance >= INF {
        return blocked(o, dir, INF);
    }
    // Aim from the offset origin at the point on the light and stop just short of it.
    let to = p + dir * distance - o;
    let len = length(to);
    let tmax = len * (1.0 - 2e-4) - 1e-5;
    if tmax <= 0.0 {
        return false;
    }
    return blocked(o, to / len, tmax);
}

// ---- surface model ----------------------------------------------------------------------

fn ggx_d(h: vec3<f32>, ax: f32, ay: f32) -> f32 {
    let d = h.x * h.x / (ax * ax) + h.y * h.y / (ay * ay) + h.z * h.z;
    return 1.0 / (PI * ax * ay * d * d);
}

fn ggx_lambda(w: vec3<f32>, ax: f32, ay: f32) -> f32 {
    let z2 = w.z * w.z;
    if z2 <= 0.0 {
        return INF;
    }
    let t2 = (ax * ax * w.x * w.x + ay * ay * w.y * w.y) / z2;
    return (sqrt(1.0 + t2) - 1.0) * 0.5;
}

fn sample_visible_normal(wo: vec3<f32>, ax: f32, ay: f32, u: vec2<f32>) -> vec3<f32> {
    let vh = normalize(vec3<f32>(ax * wo.x, ay * wo.y, wo.z));
    let len2 = vh.x * vh.x + vh.y * vh.y;
    var t1 = vec3<f32>(1.0, 0.0, 0.0);
    if len2 > 0.0 {
        t1 = vec3<f32>(-vh.y, vh.x, 0.0) / sqrt(len2);
    }
    let t2 = cross(vh, t1);
    let r = sqrt(u.x);
    let phi = 2.0 * PI * u.y;
    let p1 = r * cos(phi);
    let s = 0.5 * (1.0 + vh.z);
    let p2 = (1.0 - s) * sqrt(max(1.0 - p1 * p1, 0.0)) + s * r * sin(phi);
    let nh = t1 * p1 + t2 * p2 + vh * sqrt(max(1.0 - p1 * p1 - p2 * p2, 0.0));
    return normalize(vec3<f32>(ax * nh.x, ay * nh.y, max(nh.z, 1e-6)));
}

fn schlick_weight(c: f32) -> f32 {
    let m = clamp(1.0 - c, 0.0, 1.0);
    let m2 = m * m;
    return m2 * m2 * m;
}

// The F82-tint edge term μ (1 − μ)^6.
fn edge_weight(cos_in: f32) -> f32 {
    let c = clamp(cos_in, 0.0, 1.0);
    let m = 1.0 - c;
    let m2 = m * m;
    return c * m2 * m2 * m2;
}

// Unpolarized Fresnel reflectance of a dielectric interface (1 under total internal reflection).
fn fresnel_dielectric(cos_i: f32, eta: f32) -> f32 {
    let c = clamp(cos_i, 0.0, 1.0);
    let s2 = (1.0 - c * c) / (eta * eta);
    if s2 >= 1.0 {
        return 1.0;
    }
    let ct = sqrt(1.0 - s2);
    let rs = (c - eta * ct) / (c + eta * ct);
    let rp = (eta * c - ct) / (eta * c + ct);
    return 0.5 * (rs * rs + rp * rp);
}

fn airy(a: f32, b: f32, cp: f32) -> f32 {
    return (a * a + b * b + 2.0 * a * b * cp) / (1.0 + a * a * b * b + 2.0 * a * b * cp);
}

// Reflectance of a base under a thin film, seen from air: the Airy formula averaged over
// polarization and three wavelengths per channel.
fn thin_film_reflectance(cos_i: f32, n_film: f32, n_base: f32, thickness: f32) -> vec3<f32> {
    let c1 = clamp(cos_i, 1e-4, 1.0);
    let s1 = max(1.0 - c1 * c1, 0.0);
    let s2 = s1 / (n_film * n_film);
    let s3 = s1 / (n_base * n_base);
    if s2 >= 1.0 || s3 >= 1.0 {
        return vec3<f32>(1.0);
    }
    let c2 = sqrt(1.0 - s2);
    let c3 = sqrt(1.0 - s3);
    let r12s = (c1 - n_film * c2) / (c1 + n_film * c2);
    let r12p = (n_film * c1 - c2) / (n_film * c1 + c2);
    let r23s = (n_film * c2 - n_base * c3) / (n_film * c2 + n_base * c3);
    let r23p = (n_base * c2 - n_film * c3) / (n_base * c2 + n_film * c3);
    let path = 4.0 * PI * n_film * thickness * c2;
    var lambdas = array<vec3<f32>, 3>(vec3<f32>(0.580, 0.610, 0.640), vec3<f32>(0.520, 0.545, 0.570), vec3<f32>(0.440, 0.460, 0.480));
    var out = vec3<f32>(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        var acc = 0.0;
        for (var k = 0u; k < 3u; k++) {
            let cp = cos(path / lambdas[ch][k]);
            acc += airy(r12s, r23s, cp);
            acc += airy(r12p, r23p, cp);
        }
        out[ch] = acc / 6.0;
    }
    return clamp(out, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn fuzz_alpha(roughness: f32) -> f32 {
    return clamp(roughness, 0.05, 1.0);
}

// The fuzz lobe without colour or weight: D · V.
fn fuzz_dv(wo: vec3<f32>, wi: vec3<f32>, alpha: f32) -> f32 {
    let h = normalize_or(wo + wi, vec3<f32>(0.0));
    let sin2 = max(1.0 - h.z * h.z, 0.0);
    let inv = 1.0 / alpha;
    var shape = 0.0;
    if sin2 > 0.0 {
        shape = pow(sin2, 0.5 * inv);
    }
    let d = (2.0 + inv) * shape / (2.0 * PI);
    return d / max(4.0 * (wi.z + wo.z - wi.z * wo.z), 1e-4);
}

// [a, b, c, fuzz] at a cosine and a roughness, bilinearly interpolated.
fn albedo_lookup(c: f32, roughness: f32) -> vec4<f32> {
    let m = f32(TABLE - 1u);
    let x = clamp(c, 0.0, 1.0) * m;
    let y = clamp(roughness, 0.0, 1.0) * m;
    let x0 = min(u32(x), TABLE - 2u);
    let y0 = min(u32(y), TABLE - 2u);
    let fx = x - f32(x0);
    let fy = y - f32(y0);
    let p00 = blob[y0 * TABLE + x0];
    let p10 = blob[y0 * TABLE + x0 + 1u];
    let p01 = blob[(y0 + 1u) * TABLE + x0];
    let p11 = blob[(y0 + 1u) * TABLE + x0 + 1u];
    return (p00 * (1.0 - fx) + p10 * fx) * (1.0 - fy) + (p01 * (1.0 - fx) + p11 * fx) * fy;
}

// The numbers the scattering model reads at one point, after textures.
struct Surf {
    base: vec3<f32>,
    diffuse_roughness: f32,
    specular_color: vec3<f32>,
    metalness: f32,
    transmission_tint: vec3<f32>,
    specular_weight: f32,
    coat_color: vec3<f32>,
    roughness: f32,
    fuzz_color: vec3<f32>,
    anisotropy: f32,
    ior: f32,
    transmission: f32,
    subsurface: f32,
    coat: f32,
    coat_roughness: f32,
    coat_ior: f32,
    fuzz: f32,
    fuzz_roughness: f32,
    thin_film: f32,
    thin_film_thickness: f32,
    thin_film_ior: f32,
}

fn surface_params(m: Mat, mp: MapPt) -> Surf {
    var s: Surf;
    s.base = m.base;
    if m.base_tex >= 0 {
        s.base *= clamp(map_sample(m, m.base_tex, mp).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    s.roughness = m.roughness;
    if m.rough_tex >= 0 {
        s.roughness = clamp(m.roughness * map_sample(m, m.rough_tex, mp).y, 0.0, 1.0);
    }
    s.metalness = m.metalness;
    if m.metal_tex >= 0 {
        s.metalness = clamp(m.metalness * map_sample(m, m.metal_tex, mp).z, 0.0, 1.0);
    }
    s.diffuse_roughness = m.diffuse_roughness;
    s.specular_weight = m.specular_weight;
    s.specular_color = m.specular_color;
    s.anisotropy = m.anisotropy;
    s.ior = m.ior;
    s.transmission = m.transmission;
    s.transmission_tint = m.transmission_tint;
    s.subsurface = 0.0;
    if FEATURE_SUBSURFACE && m.subsurface >= 0 && m.transmission < 1.0 {
        s.subsurface = blob[u32(m.subsurface)].w;
    }
    s.coat = m.coat;
    s.coat_color = m.coat_color;
    s.coat_roughness = m.coat_roughness;
    s.coat_ior = m.coat_ior;
    s.fuzz = m.fuzz;
    s.fuzz_color = m.fuzz_color;
    s.fuzz_roughness = m.fuzz_roughness;
    s.thin_film = m.thin_film;
    s.thin_film_thickness = m.thin_film_thickness;
    s.thin_film_ior = m.thin_film_ior;
    return s;
}

const FUZZ: u32 = 0u;
const COAT: u32 = 1u;
const SPEC: u32 = 2u;
const DIFFUSE: u32 = 3u;
const TRANSMIT: u32 = 4u;
const SUBSURFACE: u32 = 5u;

// A material resolved at one point for one outgoing direction.
struct Bsdf {
    wo: vec3<f32>,
    ax: f32,
    metal_f0: vec3<f32>,
    ay: f32,
    metal_edge: vec3<f32>,
    eta: f32,
    metal_scale: vec3<f32>,
    sigma: f32,
    diel_scale: vec3<f32>,
    coat: f32,
    diffuse: vec3<f32>,
    coat_f0: f32,
    transmit: vec3<f32>,
    coat_alpha: f32,
    fuzz: vec3<f32>,
    fuzz_alpha: f32,
    film: vec4<f32>, // weight, thickness, film index, base index
    subsurface: vec3<f32>, // the light that enters for a subsurface walk
    p: array<f32, 6>,
}

fn bsdf_new(m: Surf, wo_in: vec3<f32>, inside: bool) -> Bsdf {
    var wo = wo_in;
    if !(wo.z > 1e-4) {
        wo = normalize(vec3<f32>(wo.x, wo.y, 1e-4));
    }
    let alpha = max(m.roughness * m.roughness, ALPHA_MIN);
    let thin = 1.0 - m.anisotropy;
    let stretch = sqrt(2.0 / (1.0 + thin * thin));
    let ax = min(alpha * stretch, 1.0);
    let ay = max(thin * ax, ALPHA_MIN);
    var eta = m.ior;
    if inside {
        eta = 1.0 / m.ior;
    }
    if abs(eta - 1.0) < 1e-4 {
        eta = 1.0001;
    }
    var b: Bsdf;
    b.wo = wo;
    b.ax = ax;
    b.ay = ay;
    b.metal_f0 = vec3<f32>(0.0);
    b.metal_edge = vec3<f32>(0.0);
    b.metal_scale = vec3<f32>(0.0);
    b.diel_scale = vec3<f32>(1.0);
    b.eta = eta;
    b.film = vec4<f32>(0.0);
    b.diffuse = vec3<f32>(0.0);
    b.sigma = 0.0;
    b.transmit = vec3<f32>(1.0);
    b.coat = 0.0;
    b.coat_f0 = 0.0;
    b.coat_alpha = ALPHA_MIN;
    b.fuzz = vec3<f32>(0.0);
    b.fuzz_alpha = 1.0;
    b.subsurface = vec3<f32>(0.0);
    b.p = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    if inside {
        let f = clamp(fresnel_dielectric(wo.z, eta), 0.1, 0.9);
        b.p[SPEC] = f;
        b.p[TRANSMIT] = 1.0 - f;
        return b;
    }
    let t = albedo_lookup(wo.z, sqrt(sqrt(ax * ay)));
    let e = clamp(t.x + t.y, 1e-4, 1.0);
    let k = (1.0 - e) / e;

    // Fuzz on top.
    b.fuzz_alpha = fuzz_alpha(m.fuzz_roughness);
    let e_fuzz_lobe = albedo_lookup(wo.z, m.fuzz_roughness).w;
    let fuzz_norm = 1.0 / max(e_fuzz_lobe, 1.0);
    let e_fuzz = clamp(m.fuzz * e_fuzz_lobe * fuzz_norm, 0.0, 1.0);
    b.fuzz = m.fuzz_color * (m.fuzz * fuzz_norm);
    let under_fuzz = 1.0 - e_fuzz;

    // Coat.
    let rc = (m.coat_ior - 1.0) / (m.coat_ior + 1.0);
    b.coat_f0 = rc * rc;
    b.coat_alpha = max(m.coat_roughness * m.coat_roughness, ALPHA_MIN);
    let ct = albedo_lookup(wo.z, m.coat_roughness);
    let ce = clamp(ct.x + ct.y, 1e-4, 1.0);
    let coat_ms = 1.0 + b.coat_f0 * (1.0 - ce) / ce;
    let e_coat = clamp(m.coat * (b.coat_f0 * ct.x + ct.y) * coat_ms, 0.0, 1.0);
    b.coat = under_fuzz * m.coat * coat_ms;
    let base_scale = (vec3<f32>(1.0) + (m.coat_color - vec3<f32>(1.0)) * m.coat) * (under_fuzz * (1.0 - e_coat));

    // Metal.
    let mt = m.metalness;
    let dl = 1.0 - m.metalness;
    let metal_ms = vec3<f32>(1.0) + m.base * k;
    let schlick_82 = m.base + (vec3<f32>(1.0) - m.base) * schlick_weight(MU_82);
    let tint = m.specular_color * m.specular_weight + vec3<f32>(1.0 - m.specular_weight);
    b.metal_f0 = m.base;
    b.metal_edge = schlick_82 * (vec3<f32>(1.0) - tint) / edge_weight(MU_82);
    b.metal_scale = metal_ms * base_scale * mt;
    let metal_e = clamp((m.base * t.x + vec3<f32>(t.y) - b.metal_edge * t.z) * metal_ms, vec3<f32>(0.0), vec3<f32>(1.0));

    // Dielectric interface.
    let r = (m.ior - 1.0) / (m.ior + 1.0);
    var d0 = r * r;
    if m.thin_film > 0.0 {
        b.film = vec4<f32>(m.thin_film, m.thin_film_thickness, m.thin_film_ior, m.ior);
        let film0 = luminance(thin_film_reflectance(1.0, m.thin_film_ior, m.ior, m.thin_film_thickness));
        d0 += (film0 - d0) * m.thin_film;
    }
    d0 = d0 * m.specular_weight;
    let diel_ms = 1.0 + d0 * k;
    let diel_e = clamp((d0 * t.x + m.specular_weight * t.y) * diel_ms, 0.0, 1.0);
    b.diel_scale = m.specular_color * base_scale * (m.specular_weight * diel_ms * dl);

    // Under the interface: diffuse, subsurface or transmission.
    let below = base_scale * (dl * (1.0 - diel_e));
    b.diffuse = m.base * below * ((1.0 - m.transmission) * (1.0 - m.subsurface));
    b.subsurface = below * ((1.0 - m.transmission) * m.subsurface);
    b.sigma = m.diffuse_roughness;
    b.transmit = m.transmission_tint * base_scale * (dl * m.transmission);

    let scale = luminance(base_scale);
    var w = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    w[FUZZ] = e_fuzz * luminance(m.fuzz_color);
    w[COAT] = under_fuzz * e_coat;
    w[SPEC] = scale * (mt * luminance(metal_e) + dl * luminance(m.specular_color) * diel_e);
    w[DIFFUSE] = luminance(b.diffuse);
    w[TRANSMIT] = luminance(b.transmit) * (1.0 - diel_e);
    w[SUBSURFACE] = luminance(b.subsurface);
    if w[TRANSMIT] > 0.0 {
        // Glass seen at a grazing angle is mostly mirror; keep that lobe well sampled.
        w[SPEC] = max(w[SPEC], 0.1 * w[TRANSMIT]);
    }
    let total = w[0] + w[1] + w[2] + w[3] + w[4] + w[5];
    if total > 0.0 {
        for (var i = 0u; i < 6u; i++) {
            b.p[i] = w[i] / total;
        }
    }
    return b;
}

fn dielectric_fresnel(b: Bsdf, c: f32) -> vec3<f32> {
    let exact = vec3<f32>(fresnel_dielectric(c, b.eta));
    if b.film.x > 0.0 {
        return exact + (thin_film_reflectance(c, b.film.z, b.film.w, b.film.y) - exact) * b.film.x;
    }
    return exact;
}

// rgb: f·|cos|, w: pdf, for the incoming direction `wi` (below the surface for transmission).
fn bsdf_eval(b: Bsdf, wi: vec3<f32>) -> vec4<f32> {
    let wo = b.wo;
    e_wide = vec3<f32>(0.0);
    var f = vec3<f32>(0.0);
    var pdf = 0.0;
    if wi.z > 0.0 {
        let cos_pdf = wi.z / PI;
        if max3(b.fuzz) > 0.0 {
            f += b.fuzz * (fuzz_dv(wo, wi, b.fuzz_alpha) * wi.z);
            pdf += b.p[FUZZ] * cos_pdf;
        }
        if max3(b.diffuse) > 0.0 {
            var shape = 1.0;
            if b.sigma > 0.0 {
                let a = 1.0 / (1.0 + (0.5 - 2.0 / (3.0 * PI)) * b.sigma);
                let s = dot(wi, wo) - wi.z * wo.z;
                var t = 1.0;
                if s > 0.0 {
                    t = max(wi.z, wo.z);
                }
                shape = a * (1.0 + b.sigma * s / t);
            }
            f += b.diffuse * (cos_pdf * shape);
            pdf += b.p[DIFFUSE] * cos_pdf;
        }
        e_wide = f;
        let h = normalize_or(wo + wi, vec3<f32>(0.0));
        if h.z > 0.0 {
            let cos_h = dot(wo, h);
            if b.coat > 0.0 {
                let a = b.coat_alpha;
                let lo = ggx_lambda(wo, a, a);
                let dv = ggx_d(h, a, a) / (4.0 * wo.z);
                if finite(dv) {
                    let fr = b.coat_f0 + (1.0 - b.coat_f0) * schlick_weight(cos_h);
                    f += vec3<f32>(b.coat * fr * dv / (1.0 + lo + ggx_lambda(wi, a, a)));
                    pdf += b.p[COAT] * dv / (1.0 + lo);
                }
            }
            if b.p[SPEC] > 0.0 {
                let lo = ggx_lambda(wo, b.ax, b.ay);
                let dv = ggx_d(h, b.ax, b.ay) / (4.0 * wo.z);
                if finite(dv) {
                    var fr = b.diel_scale * dielectric_fresnel(b, cos_h);
                    if max3(b.metal_scale) > 0.0 {
                        let metal = b.metal_f0 + (vec3<f32>(1.0) - b.metal_f0) * schlick_weight(cos_h) - b.metal_edge * edge_weight(cos_h);
                        fr += b.metal_scale * max(metal, vec3<f32>(0.0));
                    }
                    f += fr * (dv / (1.0 + lo + ggx_lambda(wi, b.ax, b.ay)));
                    pdf += b.p[SPEC] * dv / (1.0 + lo);
                }
            }
        }
    } else if wi.z < 0.0 && b.p[TRANSMIT] > 0.0 {
        // Refraction: the half vector that bends `wo` into `wi`.
        var h = -normalize_or(wo + wi * b.eta, vec3<f32>(0.0));
        if h.z < 0.0 {
            h = -h;
        }
        let co = dot(wo, h);
        let ci = dot(wi, h);
        if h.z > 0.0 && co > 0.0 && ci < 0.0 {
            let denom = co + b.eta * ci;
            let jac = b.eta * b.eta * abs(ci) / (denom * denom);
            let lo = ggx_lambda(wo, b.ax, b.ay);
            let dvis = ggx_d(h, b.ax, b.ay) * co / (wo.z * (1.0 + lo));
            let g_ratio = (1.0 + lo) / (1.0 + lo + ggx_lambda(wi, b.ax, b.ay));
            let through = vec3<f32>(1.0) - dielectric_fresnel(b, co);
            let v = dvis * jac;
            if finite(v) {
                f += b.transmit * through * (v * g_ratio);
                pdf += b.p[TRANSMIT] * v;
            }
        }
    }
    return vec4<f32>(f, pdf);
}

struct BsdfSample {
    wi: vec3<f32>,
    pdf: f32, // 0 when no direction was produced
    weight: vec3<f32>,
    lobe: u32, // 0 diffuse, 1 glossy, 2 transmission, 3 into the object for a subsurface walk (counts as diffuse)
}

fn bsdf_sample(b: Bsdf, lobe: f32, u: vec2<f32>) -> BsdfSample {
    var none = BsdfSample(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0u);
    var p = b.p;
    var acc = 0.0;
    var pick = DIFFUSE;
    for (var i = 0u; i < 6u; i++) {
        acc += p[i];
        if p[i] > 0.0 {
            pick = i;
            if lobe < acc {
                break;
            }
        }
    }
    let wo = b.wo;
    if pick == SUBSURFACE {
        // Into the object, as a diffuse transmission; the walk decides where light comes out.
        let d = cosine_hemisphere(u);
        let weight = b.subsurface / p[SUBSURFACE];
        if p[SUBSURFACE] > 0.0 && d.z > 0.0 && finite3(weight) {
            return BsdfSample(vec3<f32>(d.x, d.y, -d.z), p[SUBSURFACE] * d.z / PI, weight, 3u);
        }
        return none;
    }
    var wi: vec3<f32>;
    if pick == COAT {
        let h = sample_visible_normal(wo, b.coat_alpha, b.coat_alpha, u);
        wi = h * (2.0 * dot(wo, h)) - wo;
    } else if pick == SPEC {
        let h = sample_visible_normal(wo, b.ax, b.ay, u);
        wi = h * (2.0 * dot(wo, h)) - wo;
    } else if pick == TRANSMIT {
        let h = sample_visible_normal(wo, b.ax, b.ay, u);
        let c = dot(wo, h);
        let k = 1.0 - (1.0 - c * c) / (b.eta * b.eta);
        if k <= 0.0 {
            // Total internal reflection: this microfacet only reflects.
            return none;
        }
        wi = normalize(-wo / b.eta + h * (c / b.eta - sqrt(k)));
    } else {
        wi = cosine_hemisphere(u);
    }
    var kind = 0u;
    if pick == COAT || pick == SPEC {
        kind = 1u;
    } else if pick == TRANSMIT {
        kind = 2u;
    }
    let fe = bsdf_eval(b, wi);
    if fe.w > 0.0 && finite3(fe.rgb) {
        return BsdfSample(wi, fe.w, fe.rgb / fe.w, kind);
    }
    return none;
}

// ---- lights -----------------------------------------------------------------------------

fn env_uv(dir: vec3<f32>) -> vec2<f32> {
    let u = atan2(dir.z, dir.x) / (2.0 * PI) + 0.5 - params.env_turn;
    return vec2<f32>(u - floor(u), acos(clamp(dir.y, -1.0, 1.0)) / PI);
}

fn env_cell(uv: vec2<f32>) -> vec2<u32> {
    return vec2<u32>(min(u32(uv.x * f32(params.env_w)), params.env_w - 1u), min(u32(uv.y * f32(params.env_h)), params.env_h - 1u));
}

// Radiance arriving from `dir` from outside the scene.
fn env_radiance(dir: vec3<f32>) -> vec3<f32> {
    if params.env_w == 0u {
        return params.env.rgb;
    }
    let cell = env_cell(env_uv(dir));
    let c = blob[params.env_pixels + cell.y * params.env_w + cell.x].rgb;
    if finite3(c) {
        return max(c, vec3<f32>(0.0));
    }
    return vec3<f32>(0.0);
}

fn table_step(base: u32, i: u32, first: u32) -> f32 {
    var below = 0.0;
    if i > first {
        below = wordf(base + i - 1u);
    }
    return wordf(base + i) - below;
}

// Density over solid angle with which the image of the surroundings is sampled towards `dir`.
fn env_map_pdf(dir: vec3<f32>) -> f32 {
    let s = sqrt(max(1.0 - dir.y * dir.y, 0.0));
    if s <= 1e-6 {
        return 0.0;
    }
    let cell = env_cell(env_uv(dir));
    let row = cell.y * params.env_w;
    let pdf_uv = table_step(params.env_marginal, cell.y, 0u) * table_step(params.env_conditional, row + cell.x, row) * f32(params.env_w * params.env_h);
    return pdf_uv / (2.0 * PI * PI * s);
}

// Density with which light sampling picks direction `dir` leaving the scene.
fn pdf_environment(dir: vec3<f32>) -> f32 {
    if params.has_env == 0u {
        return 0.0;
    }
    if params.env_w == 0u {
        return params.env.w / (4.0 * PI);
    }
    return params.env.w * env_map_pdf(dir);
}

// The first entry of `count` table entries from `base` that is above `r`, and where `r` lies
// within it (x: index, y: fraction).
fn table_pick(base: u32, count: u32, r: f32) -> vec2<f32> {
    var lo = 0u;
    var hi = count;
    while lo < hi {
        let mid = (lo + hi) / 2u;
        if wordf(base + mid) <= r {
            lo = mid + 1u;
        } else {
            hi = mid;
        }
    }
    let i = min(lo, count - 1u);
    var below = 0.0;
    if i > 0u {
        below = wordf(base + i - 1u);
    }
    let span = wordf(base + i) - below;
    var frac = 0.5;
    if span > 0.0 {
        frac = clamp((r - below) / span, 0.0, 0.999999);
    }
    return vec2<f32>(f32(i), frac);
}

fn env_map_sample(u: vec2<f32>) -> vec3<f32> {
    let y = table_pick(params.env_marginal, params.env_h, u.y);
    let x = table_pick(params.env_conditional + u32(y.x) * params.env_w, params.env_w, u.x);
    let uv = vec2<f32>((x.x + x.y) / f32(params.env_w), (y.x + y.y) / f32(params.env_h));
    let theta = uv.y * PI;
    let phi = (uv.x + params.env_turn - 0.5) * 2.0 * PI;
    return vec3<f32>(sin(theta) * cos(phi), cos(theta), sin(theta) * sin(phi));
}

// How much a node of the light tree matters at `p`: its power over its squared distance.
fn tree_importance(node: u32, p: vec3<f32>) -> f32 {
    let b = params.tree_nodes + node * 8u;
    let d = vec3<f32>(wordf(b), wordf(b + 1u), wordf(b + 2u)) - p;
    // Inside the node's sphere distance says nothing; treat the lights as one radius away.
    return wordf(b + 4u) / max(max(dot(d, d), wordf(b + 3u)), 1e-12);
}

// Probability of going left at an interior node when shading `p`.
fn tree_left(b: u32, p: vec3<f32>) -> f32 {
    let l = tree_importance(words[b + 5u], p);
    let r = tree_importance(words[b + 6u], p);
    if l + r > 0.0 && l + r < INF {
        return l / (l + r);
    }
    return 0.5;
}

// x: the light, y: the probability with which it was chosen (0: none).
fn tree_sample(p: vec3<f32>, u_in: f32) -> vec2<f32> {
    var u = u_in;
    var node = 0u;
    var pdf = 1.0;
    for (var i = 0u; i < 64u; i++) {
        let b = params.tree_nodes + node * 8u;
        if words[b + 6u] == NO_HIT {
            return vec2<f32>(f32(words[b + 5u]), pdf);
        }
        let pl = tree_left(b, p);
        if u < pl {
            u /= pl;
            pdf *= pl;
            node = words[b + 5u];
        } else {
            u = (u - pl) / (1.0 - pl);
            pdf *= 1.0 - pl;
            node = words[b + 6u];
        }
    }
    return vec2<f32>(0.0);
}

// Probability with which `tree_sample` returns `light` when shading `p`.
fn tree_pdf(light: u32, p: vec3<f32>) -> f32 {
    if light >= params.positional {
        return 0.0;
    }
    var lo = words[params.tree_paths + light * 2u];
    var hi = words[params.tree_paths + light * 2u + 1u];
    var node = 0u;
    var pdf = 1.0;
    for (var i = 0u; i < 64u; i++) {
        let b = params.tree_nodes + node * 8u;
        if words[b + 6u] == NO_HIT {
            if words[b + 5u] == light {
                return pdf;
            }
            return 0.0;
        }
        let pl = tree_left(b, p);
        if (lo & 1u) == 0u {
            pdf *= pl;
            node = words[b + 5u];
        } else {
            pdf *= 1.0 - pl;
            node = words[b + 6u];
        }
        lo = (lo >> 1u) | (hi << 31u);
        hi = hi >> 1u;
    }
    return 0.0;
}

// Probability of choosing light entry `entry` (one with a position) when shading `p`.
fn select_pdf(entry: u32, p: vec3<f32>) -> f32 {
    if params.light_tree != 0u {
        return params.positional_mass * tree_pdf(entry, p);
    }
    return lights[entry].pmf;
}

const SUN_DISK_MIN: f32 = 1e-6;

// Density over solid angle of a point of a sun's disk, `c` (a cosine) away from its axis.
fn sun_density(tan_radius: f32, c: f32) -> f32 {
    return 1.0 / (PI * tan_radius * tan_radius * c * c * c);
}

// rgb: radiance of the sun disks around `dir` (a direction that leaves the scene), w: the density
// with which light sampling picks `dir` on them. Lights without a position follow those with one.
fn sun_radiance(dir: vec3<f32>) -> vec4<f32> {
    var out = vec4<f32>(0.0);
    for (var i = params.positional; i < params.light_count; i++) {
        let l = lights[i];
        if l.kind == 6u && l.area > SUN_DISK_MIN {
            let c = dot(dir, l.p0);
            if c > 0.0 && max(1.0 - c * c, 0.0) <= l.area * l.area * c * c {
                let density = sun_density(l.area, c);
                out += vec4<f32>(l.radiance * density, l.pmf * density);
            }
        }
    }
    return out;
}

struct LightSample {
    wi: vec3<f32>,
    distance: f32,
    radiance: vec3<f32>,
    pdf: f32, // 0 when no sample was produced
    delta: bool,
    entry: u32,
}

struct Pick {
    entry: u32,
    pmf: f32, // 0: nothing was chosen
}

// Choose a light for the shading point `p` (`Lights::pick`).
fn pick_light(p: vec3<f32>, pick: f32) -> Pick {
    var entry = 0u;
    var pmf = 0.0;
    if params.light_tree != 0u && pick < params.positional_mass {
        let chosen = tree_sample(p, pick / params.positional_mass);
        entry = u32(chosen.x);
        pmf = chosen.y * params.positional_mass;
    } else {
        var lo = 0u;
        var hi = params.light_count;
        while lo < hi {
            let mid = (lo + hi) / 2u;
            if lights[mid].cdf <= pick {
                lo = mid + 1u;
            } else {
                hi = mid;
            }
        }
        entry = min(lo, params.light_count - 1u);
        pmf = lights[entry].pmf;
    }
    if !(pmf > 0.0) {
        return Pick(0u, 0.0);
    }
    return Pick(entry, pmf);
}

// A point on a light as seen from one shading point (`LightPoint`): `contrib` is radiance
// times the geometry term, `density` the density of the point on its light in its measure,
// `to_solid` takes that density to solid angle.
struct LPoint {
    wi: vec3<f32>,
    distance: f32,
    contrib: vec3<f32>,
    density: f32,
    to_solid: f32,
    delta: bool,
    ok: bool,
}

fn no_point() -> LPoint {
    return LPoint(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0, 1.0, false, false);
}

fn light_point(entry: u32, p: vec3<f32>, u: vec2<f32>) -> LPoint {
    let l = lights[entry];
    if l.kind <= 1u {
        let s = sqrt(max(u.x, 0.0));
        let q = l.p0 + l.e1 * (1.0 - s) + l.e2 * (u.y * s);
        let d = q - p;
        let dist2 = dot(d, d);
        if dist2 <= 0.0 {
            return no_point();
        }
        let dist = sqrt(dist2);
        let wi = d / dist;
        let c = -dot(wi, normalize_or(cross(l.e1, l.e2), vec3<f32>(0.0)));
        if c == 0.0 || (c < 0.0 && l.kind == 0u) || l.area <= 0.0 {
            return no_point();
        }
        let ac = abs(c);
        return LPoint(wi, dist, l.radiance * (ac / dist2), 1.0 / l.area, dist2 / ac, false, true);
    }
    if l.kind == 2u {
        let d = l.p0 - p;
        let dist2 = dot(d, d);
        if dist2 <= 0.0 {
            return no_point();
        }
        return LPoint(d / sqrt(dist2), sqrt(dist2), l.radiance / dist2, 1.0, 1.0, true, true);
    }
    if l.kind == 3u {
        return LPoint(l.p0, INF, l.radiance, 1.0, 1.0, true, true);
    }
    if l.kind == 5u {
        let d = l.p0 - p;
        let dist2 = dot(d, d);
        if dist2 <= 0.0 {
            return no_point();
        }
        let wi = d / sqrt(dist2);
        let c = -dot(wi, l.e1);
        let co = l.area;
        let ci = l.e2.x;
        var falloff = 1.0;
        if c <= co {
            return no_point();
        } else if c < ci && ci - co >= 1e-6 {
            let t = (c - co) / (ci - co);
            falloff = t * t * (3.0 - 2.0 * t);
        }
        return LPoint(wi, sqrt(dist2), l.radiance * (falloff / dist2), 1.0, 1.0, true, true);
    }
    if l.kind == 6u {
        let disk = concentric_disk(u) * l.area;
        let n = l.p0;
        let sign = select(-1.0, 1.0, n.z >= 0.0);
        let fa = -1.0 / (sign + n.z);
        let fb = n.x * n.y * fa;
        let tx = vec3<f32>(1.0 + sign * n.x * n.x * fa, sign * fb, -sign * n.x);
        let ty = vec3<f32>(fb, sign + n.y * n.y * fa, -n.y);
        let local = normalize(vec3<f32>(disk.x, disk.y, 1.0));
        let wi = tx * local.x + ty * local.y + n * local.z;
        if l.area > SUN_DISK_MIN {
            // A disk in the sky: radiance and a density over solid angle, whose ratio is the irradiance.
            let density = sun_density(l.area, local.z);
            return LPoint(wi, INF, l.radiance * density, density, 1.0, false, true);
        }
        return LPoint(wi, INF, l.radiance, 1.0, 1.0, true, true);
    }
    if params.env_w != 0u {
        let wi = env_map_sample(u);
        let pdf = env_map_pdf(wi);
        if !(pdf > 0.0) {
            return no_point();
        }
        return LPoint(wi, INF, env_radiance(wi), pdf, 1.0, false, true);
    }
    return LPoint(uniform_sphere(u), INF, l.radiance, 1.0 / (4.0 * PI), 1.0, false, true);
}

fn sample_light(p: vec3<f32>, pick: f32, u: vec2<f32>) -> LightSample {
    let out = LightSample(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0, false, 0u);
    let pk = pick_light(p, pick);
    if !(pk.pmf > 0.0) {
        return out;
    }
    let lp = light_point(pk.entry, p, u);
    if !lp.ok {
        return out;
    }
    return LightSample(lp.wi, lp.distance, lp.contrib * lp.to_solid, pk.pmf * lp.density * lp.to_solid, lp.delta, pk.entry);
}


// ---- resampled direct lighting (ReSTIR DI; craft-render-core::restir documents it) ---------

const RS_NONE: u32 = 0xffffffffu;
const SALT_CANDIDATES: u32 = 0x9e3779b1u;
const SALT_SPATIAL: u32 = 0x7f4a7c15u;
const SALT_TEMPORAL: u32 = 0x2545f491u;
const DEPTH_TOLERANCE: f32 = 0.1;
const NORMAL_COSINE: f32 = 0.9;
const MAX_NEIGHBORS: u32 = 16u;

// The first surface a camera sample sees (slot: its place in the triangle table).
struct GBuf {
    slot: u32,
    u: f32,
    v: f32,
    t: f32,
    dir: vec3<f32>,
    inst: u32, // the instance (instances.wgsl), or NO_HIT
    n: vec4<f32>,
}

// A reservoir: the kept point of a light and its unbiased contribution weight.
struct Resv {
    entry: u32,
    ux: f32,
    uy: f32,
    w: f32,
    m: f32,
    pa: u32,
    pb: u32,
    pc: u32,
}

fn gbuf_empty() -> GBuf {
    return GBuf(RS_NONE, 0.0, 0.0, 0.0, vec3<f32>(0.0), NO_HIT, vec4<f32>(0.0));
}

fn resv_empty() -> Resv {
    return Resv(RS_NONE, 0.0, 0.0, 0.0, 0.0, 0u, 0u, 0u);
}

// ---- transport --------------------------------------------------------------------------

// What the path saw at its first surface (the feature images).
var<private> f_albedo: vec3<f32>;
var<private> f_normal: vec3<f32>;
var<private> f_depth: f32;
var<private> f_position: vec3<f32>;
var<private> f_has_position: bool;
var<private> f_object: u32;
// The camera ray's first hit is a holdout: the sample adds no radiance and no alpha.
var<private> f_matte: bool;

// Where the first surface's point was in the previous frame: its object's motion applied.
fn position_before() -> vec3<f32> {
    if f_object >= params.motion.y {
        return f_position;
    }
    let at = params.motion.x + f_object * 3u;
    let p = vec4<f32>(f_position, 1.0);
    return vec3<f32>(dot(blob[at], p), dot(blob[at + 1u], p), dot(blob[at + 2u], p));
}

// The path's light passes (diffuse, specular, emission), which add up to what `radiance` returns.
var<private> f_diffuse: vec3<f32>;
var<private> f_specular: vec3<f32>;
var<private> f_emission: vec3<f32>;
// The diffuse lobes' part of the last `bsdf_eval` (the rest of its value is specular).
var<private> e_wide: vec3<f32>;

// Light passes: route 0 emission, 1 diffuse, 2 specular, 3 diffuse by `share` and specular the rest.
fn deposit(c: vec3<f32>, route: u32, share: vec3<f32>) {
    if route == 0u {
        f_emission += c;
    } else if route == 1u {
        f_diffuse += c;
    } else if route == 2u {
        f_specular += c;
    } else {
        f_diffuse += c * share;
        f_specular += c * (vec3<f32>(1.0) - share);
    }
}

// ---- light linking and light groups (craft-render-core::scene::LightLinks) ----------------

// A light in no group that reaches every object.
const NO_INFO: u32 = 0xffffu;
// The pixel `radiance` is rendering, for the light group images.
var<private> g_pixel: u32;

// Light entry `entry`'s link bit (low byte; 255: it reaches every object) and light group (next
// byte; 255: none).
fn light_info(entry: u32) -> u32 {
    if (params.links.z == 0u && params.links.w == 0u) || entry >= params.light_count {
        return NO_INFO;
    }
    return words[params.links.x + entry];
}

// Whether a light with `info` reaches a surface of object `object` (NO_HIT: a point of no object,
// which every light reaches).
fn reaches(info: u32, object: u32) -> bool {
    let bit = info & 0xffu;
    if bit >= 32u || object >= params.links.z {
        return true;
    }
    return (words[params.links.y + object] & (1u << bit)) == 0u;
}

// Add `c` to the light group image of the light with `info`. The images follow the pixels in
// `accum`, one four-float row per pixel and group, eight rows to a `Pixel`; each invocation writes
// only its own pixel's rows.
fn deposit_group(c: vec3<f32>, info: u32) {
    let g = (info >> 8u) & 0xffu;
    if g >= params.links.w {
        return;
    }
    let k = g_pixel * params.links.w + g;
    let at = params.size.x * params.size.y + k / 8u;
    let v = vec4<f32>(c * params.white_balance.rgb, 0.0);
    switch k % 8u {
        case 0u: { accum[at].radiance += v; }
        case 1u: { accum[at].albedo += v; }
        case 2u: { accum[at].normal += v; }
        case 3u: { accum[at].motion += v; }
        case 4u: { accum[at].odd += v; }
        case 5u: { accum[at].diffuse += v; }
        case 6u: { accum[at].specular += v; }
        default: { accum[at].emission += v; }
    }
}

// The diffuse share of a BSDF value whose diffuse part is `wide`, per channel.
fn diffuse_share(wide: vec3<f32>, total: vec3<f32>) -> vec3<f32> {
    return select(vec3<f32>(1.0), clamp(wide / max(total, vec3<f32>(1e-30)), vec3<f32>(0.0), vec3<f32>(1.0)), total > vec3<f32>(0.0));
}

struct Frame {
    t: vec3<f32>,
    b: vec3<f32>,
    n: vec3<f32>,
}

// An orthonormal basis around `n` (Duff et al. 2017).
fn frame_new(n: vec3<f32>) -> Frame {
    let sign = select(-1.0, 1.0, n.z >= 0.0);
    let fa = -1.0 / (sign + n.z);
    let fb = n.x * n.y * fa;
    return Frame(vec3<f32>(1.0 + sign * n.x * n.x * fa, sign * fb, -sign * n.x), vec3<f32>(fb, sign + n.y * n.y * fa, -n.y), n);
}

fn to_local(f: Frame, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(v, f.t), dot(v, f.b), dot(v, f.n));
}

fn to_world(f: Frame, v: vec3<f32>) -> vec3<f32> {
    return f.t * v.x + f.b * v.y + f.n * v.z;
}

// Apply the material's normal map, bump map and anisotropy direction to the shading frame.
fn shading_frame(m: Mat, tri: Tri, at: Attr, uv: vec2<f32>, ng: vec3<f32>, frame: Frame) -> Frame {
    // The directions in which the texture coordinates grow across the triangle.
    let d1 = at.uv1 - at.uv0;
    let d2 = at.uv2 - at.uv0;
    let det = d1.x * d2.y - d1.y * d2.x;
    if !(abs(det) >= 1e-12) || !finite(det) {
        return frame;
    }
    let dpdu = (tri.e1 * d2.y - tri.e2 * d1.y) / det;
    let dpdv = (tri.e2 * d1.x - tri.e1 * d2.x) / det;
    if !(finite3(dpdu) && finite3(dpdv) && dot(dpdu, dpdu) > 0.0 && dot(dpdv, dpdv) > 0.0) {
        return frame;
    }
    var n = frame.n;
    let tangent = normalize_or(dpdu - n * dot(n, dpdu), vec3<f32>(0.0));
    if all(tangent == vec3<f32>(0.0)) {
        return frame;
    }
    var bitangent = cross(n, tangent);
    if dot(bitangent, dpdv) < 0.0 {
        bitangent = -bitangent;
    }
    if m.normal_tex >= 0 {
        let s = tex_sample(m.normal_tex, uv);
        let x = (s.x * 2.0 - 1.0) * m.normal_scale;
        let y = (s.y * 2.0 - 1.0) * m.normal_scale;
        let z = max(s.z * 2.0 - 1.0, 1e-3);
        n = normalize_or(tangent * x + bitangent * y + n * z, n);
    }
    if m.bump_tex >= 0 {
        // Finite differences of the height, one texel apart (Blinn 1978).
        let t = params.textures + u32(m.bump_tex) * 4u;
        let du = 1.0 / f32(max(words[t + 1u], 1u));
        let dv = 1.0 / f32(max(words[t + 2u], 1u));
        let h0 = tex_gray(m.bump_tex, uv);
        let dhdu = (tex_gray(m.bump_tex, uv + vec2<f32>(du, 0.0)) - h0) / du * m.bump_scale;
        let dhdv = (tex_gray(m.bump_tex, uv + vec2<f32>(0.0, dv)) - h0) / dv * m.bump_scale;
        n = normalize_or(n - dpdu * (dhdu / dot(dpdu, dpdu)) - dpdv * (dhdv / dot(dpdv, dpdv)), n);
    }
    if dot(n, ng) <= 0.0 {
        // A map may not turn the surface away from the side it is seen from.
        n = normalize_or(n - ng * (dot(n, ng) - 1e-3), ng);
    }
    let t = normalize_or(tangent - n * dot(n, tangent), vec3<f32>(0.0));
    if all(t == vec3<f32>(0.0)) {
        return frame_new(n);
    }
    return Frame(t, cross(n, t), n);
}

// ---- subsurface walks (craft-render-core::subsurface) ---------------------------------------

const MAX_WALK_STEPS: u32 = 512u;

// A walk draws from the tracking generator and samples the phase function of media.wgsl
// (`rng_seed`, `rng_next`, `sample_phase`), as the CPU walk reuses craft-render-core::medium.

struct Exit {
    ok: bool,
    p: vec3<f32>,
    ng: vec3<f32>, // out of the object
    n: vec3<f32>,
}

// Follow light that entered at `p0` (normal `ng0` on the side it came from) along `dir` through
// the medium of material `m` until it leaves; `beta` takes what the medium does to it.
fn walk(p0: vec3<f32>, ng0: vec3<f32>, dir: vec3<f32>, m: Mat, beta: ptr<function, vec3<f32>>) -> Exit {
    var ex: Exit;
    ex.ok = false;
    if m.subsurface < 0 {
        return ex;
    }
    let at = u32(m.subsurface);
    let scatter = blob[at].xyz;
    let sigma_t = blob[at + 1u].xyz;
    let g = blob[at + 1u].w;
    let inv_eta = 1.0 / clamp(m.ior, 1.0, 5.0);
    rng_seed();
    var o = spawn_origin(p0, ng0, dir);
    var d = dir;
    for (var i = 0u; i < MAX_WALK_STEPS; i++) {
        let w = max(*beta, vec3<f32>(0.0));
        let sum = w.x + w.y + w.z;
        if !(sum > 0.0 && finite(sum)) {
            return ex;
        }
        let pick = rng_next() * sum;
        var sigma = sigma_t.z;
        if pick < w.x {
            sigma = sigma_t.x;
        } else if pick < w.x + w.y {
            sigma = sigma_t.y;
        }
        let t = -log(1.0 - rng_next()) / sigma;
        let hit = trace_closest(o, d);
        if hit.slot != NO_HIT && hit.t <= t {
            let tr = exp(-sigma_t * hit.t);
            let pdf = dot(w * tr, vec3<f32>(1.0)) / sum;
            if !(pdf > 0.0) {
                return ex;
            }
            *beta = *beta * tr / pdf;
            let tri = tris[hit.slot];
            let ta = attrs[hit.slot];
            let gn = cross(tri.e1, tri.e2);
            let gl = length(gn);
            if !(gl > 0.0) {
                return ex;
            }
            // Facing the inside, where the walk comes from.
            var ng = gn / gl;
            if dot(ng, d) >= 0.0 {
                ng = -ng;
            }
            let bw = 1.0 - hit.u - hit.v;
            var ns = normalize_or(ta.n0 * bw + ta.n1 * hit.u + ta.n2 * hit.v, ng);
            if dot(ns, ng) < 0.0 {
                ns = -ns;
            }
            let p = tri.p0 + tri.e1 * hit.u + tri.e2 * hit.v;
            if rng_next() < fresnel_dielectric(abs(dot(d, ng)), inv_eta) {
                d = normalize_or(d - ng * (2.0 * dot(d, ng)), ng);
                o = spawn_origin(p, ng, d);
                continue;
            }
            ex.ok = true;
            ex.p = p;
            ex.ng = -ng;
            ex.n = -ns;
            return ex;
        }
        let tr = exp(-sigma_t * t);
        let pdf = dot(w * sigma_t * tr, vec3<f32>(1.0)) / sum;
        if !(pdf > 0.0) {
            return ex;
        }
        *beta = *beta * scatter * tr / pdf;
        if !finite3(*beta) {
            return ex;
        }
        o = o + d * t;
        let u1 = rng_next();
        let u2 = rng_next();
        d = sample_phase(d, g, vec2<f32>(u1, u2));
    }
    return ex;
}

// Resampled direct lighting at the first surface: set by the shading kernel before `radiance`.
var<private> rs_active: bool;
var<private> rs_resv: Resv;
var<private> rs_killed: bool;
// The diffuse share of the resampled direct light `restir_direct` last returned.
var<private> rs_share: vec3<f32>;
// The light information of the light `restir_direct` last used.
var<private> rs_info: u32;

fn radiance(origin: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    var o = origin;
    var d = direction;
    var total = vec3<f32>(0.0);
    var throughput = vec3<f32>(1.0);
    var prev_pdf = INF;
    var clamp_to = INF;
    if params.clamp_indirect > 0.0 {
        clamp_to = params.clamp_indirect;
    }
    var first = true;
    f_albedo = vec3<f32>(0.0);
    f_normal = vec3<f32>(0.0);
    f_depth = 0.0;
    f_position = vec3<f32>(0.0);
    f_has_position = false;
    f_object = 0xffffffffu;
    f_matte = false;
    f_diffuse = vec3<f32>(0.0);
    f_specular = vec3<f32>(0.0);
    f_emission = vec3<f32>(0.0);
    // Where light found after the first surface goes (see `deposit`), set when the path leaves it.
    var route = 0u;
    // Absorption of the object the path is inside, if any.
    var medium = vec3<f32>(0.0);
    var in_medium = false;
    // Cut-outs passed without spending a bounce (bounded, so a stack of them cannot loop forever).
    var passes = 0u;
    var depth = 0u;
    // Bounces taken by kind (diffuse, glossy, transmission); `last` ends the path at this vertex
    // when the bounce that led here went over its kind's limit.
    var bounces = vec3<u32>(0u);
    var last = false;
    // The ray's cone (width, spread), for the mip levels of image maps.
    var cone = camera_cone();
    // The object of the surface the path last left (light linking); NO_HIT from the camera or a
    // fibre, which every light reaches.
    // (A medium that is an object counts like a surface; the scene's air is no object.)
    var came_from = NO_HIT;
    loop {
        if depth > params.max_depth {
            break;
        }
        let hit = trace_closest(o, d);
        var ch = CurveHit(hit.t, 0u, NO_HIT);
        if FEATURE_HAIR && params.hair.x > 0u {
            ch = curves_closest(o, d, hit.t);
        }
        if FEATURE_MEDIA && params.media.x > 0u {
            // Smoke, fog and fire between here and the nearest surface or fibre (media.wgsl).
            var glow = vec3<f32>(0.0);
            let by_chance = depth == 0u || prev_pdf >= INF || params.strategy == 2u;
            let tr = track(o, d, ch.t, &throughput, &glow, by_chance);
            var gc = sanitize(glow);
            if depth > 0u {
                gc = min(gc, vec3<f32>(clamp_to));
            }
            total += gc;
            deposit(gc, select(0u, route, depth > 0u), vec3<f32>(1.0));
            if tr.kind == TRACK_ABSORBED {
                break;
            }
            if tr.kind == TRACK_SCATTER {
                let p = o + d * tr.t;
                if in_medium {
                    throughput *= exp(-medium * tr.t);
                }
                if first {
                    first = false;
                    f_albedo = tr.albedo;
                    f_normal = vec3<f32>(0.0);
                    f_depth = tr.t;
                    f_position = p;
                    f_has_position = true;
                }
                if depth == params.max_depth {
                    break;
                }
                // Light passes: light scattered by a medium is diffuse, as on the CPU.
                if depth == 0u {
                    route = 1u;
                }
                let ms = medium_step(p, d, tr.anisotropy, tr.object);
                let added = min(sanitize(throughput * ms.direct), vec3<f32>(clamp_to));
                total += added;
                deposit(added, route, vec3<f32>(1.0));
                deposit_group(added, ms.info);
                came_from = tr.object;
                prev_pdf = ms.pdf;
                if depth >= params.roulette_start {
                    let q = min(max3(throughput), 0.95);
                    if q <= 0.0 || next1() >= q {
                        break;
                    }
                    throughput /= q;
                }
                if !finite3(throughput) {
                    break;
                }
                o = p;
                d = ms.wi;
                cone = cone_scattered(cone, tr.t, 1.0);
                depth += 1u;
                continue;
            }
        }
        // A hair fibre in front of the surface (hair.wgsl).
        if ch.slot != NO_HIT {
            let fb = fibre_at(ch, o, d);
            if first {
                first = false;
                let at = words[params.hair.y + ch.cset * 4u + 3u];
                f_albedo = exp(-blob[at].xyz);
                f_normal = fb.normal;
                f_depth = ch.t;
                f_position = fb.p;
                f_has_position = true;
            }
            if depth == params.max_depth || last {
                break;
            }
            // Light passes: hair is specular, as on the CPU.
            if depth == 0u {
                route = 2u;
            }
            let step = fibre_step(ch.cset, fb, d);
            let added = min(sanitize(throughput * step.direct), vec3<f32>(clamp_to));
            total += added;
            deposit(added, route, vec3<f32>(1.0));
            deposit_group(added, step.info);
            came_from = NO_HIT;
            if !(step.pdf > 0.0) {
                break;
            }
            throughput *= step.weight;
            prev_pdf = step.pdf;
            if depth >= params.roulette_start {
                let q = min(max3(throughput), 0.95);
                if q <= 0.0 || next1() >= q {
                    break;
                }
                throughput /= q;
            }
            if !finite3(throughput) {
                break;
            }
            o = step.o;
            d = step.d;
            cone = cone_scattered(cone, ch.t, 1.0);
            depth += 1u;
            continue;
        }
        if hit.slot == NO_HIT {
            if first {
                f_albedo = min(env_radiance(d), vec3<f32>(1.0));
            }
            let sun = sun_radiance(d);
            if sun.w > 0.0 {
                // The path found a sun's disk by itself; light sampling could have aimed at it too.
                var w = 1.0;
                if prev_pdf < INF {
                    if params.strategy == 0u {
                        w = power_heuristic(prev_pdf, sun.w);
                    } else if params.strategy == 1u {
                        w = 0.0;
                    }
                }
                // Each disk on its own, for linking and groups (`Lights::sun_hits`).
                for (var i = params.positional; i < params.light_count; i++) {
                    let l = lights[i];
                    if l.kind == 6u && l.area > SUN_DISK_MIN {
                        let cs = dot(d, l.p0);
                        let info = light_info(i);
                        if cs > 0.0 && max(1.0 - cs * cs, 0.0) <= l.area * l.area * cs * cs && reaches(info, came_from) {
                            var c = sanitize(throughput * l.radiance * sun_density(l.area, cs) * w);
                            if depth > 0u {
                                c = min(c, vec3<f32>(clamp_to));
                            }
                            total += c;
                            deposit(c, select(0u, route, depth > 0u), vec3<f32>(1.0));
                            deposit_group(c, info);
                        }
                    }
                }
            }
            let env_info = light_info(params.light_count - 1u);
            if params.has_env != 0u && reaches(env_info, came_from) {
                var w = 1.0;
                if prev_pdf < INF {
                    if params.strategy == 0u {
                        w = power_heuristic(prev_pdf, pdf_environment(d));
                    } else if params.strategy == 1u {
                        w = 0.0;
                    }
                }
                var c = sanitize(throughput * env_radiance(d) * w);
                if depth > 0u {
                    c = min(c, vec3<f32>(clamp_to));
                }
                total += c;
                deposit(c, select(0u, route, depth > 0u), vec3<f32>(1.0));
                deposit_group(c, env_info);
            }
            break;
        }
        let tri = hit_tri(hit);
        let at = hit_attr(hit);
        let bw = 1.0 - hit.u - hit.v;
        let p = tri.p0 + tri.e1 * hit.u + tri.e2 * hit.v;
        let gn = cross(tri.e1, tri.e2);
        let gl = length(gn);
        if !(gl > 0.0) {
            break;
        }
        var ng = gn / gl;
        let front = dot(ng, d) < 0.0;
        if !front {
            ng = -ng;
        }
        var ns = normalize_or(at.n0 * bw + at.n1 * hit.u + at.n2 * hit.v, ng);
        if dot(ns, ng) < 0.0 {
            ns = -ns;
        }
        let uv = at.uv0 * bw + at.uv1 * hit.u + at.uv2 * hit.v;
        let m = materials[at.material];
        let mp = map_point(tri, at, hit.u, hit.v, cone_footprint(cone, hit.t, dot(ng, d)));
        if in_medium {
            throughput *= exp(-medium * hit.t);
        }
        if FEATURE_VISIBILITY && params.visibility.y != 0u {
            let flags = object_flags(bitcast<u32>(at.pad.x));
            // Camera rays (depth 0) and later rays each skip the objects hidden from them.
            if (flags & select(VIS_NO_SECONDARY, VIS_NO_CAMERA, depth == 0u)) != 0u && passes < 256u {
                passes += 1u;
                o = spawn_origin(p, ng, d);
                cone = cone_advanced(cone, hit.t);
                continue;
            }
            if depth == 0u && (flags & VIS_MATTE) != 0u {
                f_albedo = m.base_color;
                f_normal = ns;
                f_depth = hit.t;
                f_position = p;
                f_has_position = true;
                f_object = bitcast<u32>(at.pad.x);
                f_matte = true;
                // A holdout adds nothing to the picture or to any light pass.
                f_diffuse = vec3<f32>(0.0);
                f_specular = vec3<f32>(0.0);
                f_emission = vec3<f32>(0.0);
                return vec3<f32>(0.0);
            }
        }
        if (m.flags & FLAG_CUTOUTS) != 0u && passes < 256u {
            let opacity = mat_opacity(m, mp);
            if opacity < 1.0 && next1() >= opacity {
                passes += 1u;
                o = spawn_origin(p, ng, d);
                cone = cone_advanced(cone, hit.t);
                continue;
            }
        }
        let here = bitcast<u32>(at.pad.x);
        if at.light >= 0 {
            let l = lights[u32(at.light)];
            let info = light_info(u32(at.light));
            if (front || l.kind == 1u) && reaches(info, came_from) {
                var w = 1.0;
                if prev_pdf < INF {
                    if params.strategy == 0u {
                        let c = abs(dot(ng, d));
                        var pdf_light = 0.0;
                        if c > 0.0 && l.area > 0.0 {
                            pdf_light = select_pdf(u32(at.light), o) * hit.t * hit.t / (l.area * c);
                        }
                        w = power_heuristic(prev_pdf, pdf_light);
                    } else if params.strategy == 1u {
                        w = 0.0;
                    }
                }
                var c = sanitize(throughput * l.radiance * w);
                if depth > 0u {
                    c = min(c, vec3<f32>(clamp_to));
                }
                total += c;
                deposit(c, select(0u, route, depth > 0u), vec3<f32>(1.0));
                deposit_group(c, info);
            }
        }
        var frame = frame_new(ns);
        if depth == params.max_depth || last {
            if first {
                f_albedo = m.base_color;
                f_normal = frame.n;
                f_depth = hit.t;
                f_position = p;
                f_has_position = true;
                f_object = bitcast<u32>(at.pad.x);
            }
            break;
        }
        if (m.flags & FLAG_AXES) != 0u {
            frame = shading_frame(m, tri, at, uv, ng, frame);
        }
        let transmissive = (m.flags & FLAG_TRANSMISSIVE) != 0u;
        let inside = transmissive && !front;
        let surf = surface_params(m, mp);
        if first {
            first = false;
            f_albedo = surf.base;
            f_normal = frame.n;
            f_depth = hit.t;
            f_position = p;
            f_has_position = true;
            f_object = bitcast<u32>(at.pad.x);
        }
        let bsdf = bsdf_new(surf, to_local(frame, -d), inside);

        // Direct light from one chosen light.
        if depth == 0u && rs_active {
            // The first surface's direct light comes from its resampled reservoir.
            rs_share = vec3<f32>(1.0);
            rs_info = NO_INFO;
            let c = restir_direct(p, ng, frame, bsdf, transmissive, here);
            let added = min(sanitize(throughput * c), vec3<f32>(clamp_to));
            total += added;
            deposit(added, 3u, rs_share);
            deposit_group(added, rs_info);
        } else if params.strategy != 2u && params.light_count > 0u {
            let pick = next1();
            let u = next2();
            let ls = sample_light(p, pick, u);
            let info = light_info(ls.entry);
            if ls.pdf > 0.0 && reaches(info, here) {
                let wi = to_local(frame, ls.wi);
                // The shading and the real surface must agree on which side the light is.
                let side = dot(ls.wi, ng);
                if side * wi.z > 0.0 && (side > 0.0 || transmissive) {
                    let fe = bsdf_eval(bsdf, wi);
                    let share = diffuse_share(e_wide, fe.rgb);
                    if max3(fe.rgb) > 0.0 && !occluded(p, ng, ls.wi, ls.distance) {
                        var w = 1.0;
                        if !ls.delta && params.strategy == 0u {
                            w = power_heuristic(ls.pdf, fe.w);
                        }
                        let through = shadow_media(p, ls.wi, ls.distance);
                        let added = min(sanitize(throughput * fe.rgb * through * ls.radiance * (w / ls.pdf)), vec3<f32>(clamp_to));
                        total += added;
                        deposit(added, select(route, 3u, depth == 0u), share);
                        deposit_group(added, info);
                    }
                }
            }
        }

        // Continue the path.
        let lobe = next1();
        let u = next2();
        let bs = bsdf_sample(bsdf, lobe, u);
        if !(bs.pdf > 0.0) {
            break;
        }
        let wi = to_world(frame, bs.wi);
        let side = dot(wi, ng);
        if side * bs.wi.z <= 0.0 {
            // The shading normal sent the direction to the other side of the real surface.
            break;
        }
        if FEATURE_SUBSURFACE && bs.lobe == 3u {
            // Into the object: the path goes on where the light comes out (a diffuse bounce).
            if depth == 0u {
                route = 1u;
            }
            bounces[0] += 1u;
            last = bounces[0] > params.max_diffuse;
            throughput *= bs.weight;
            cone = cone_scattered(cone, hit.t, 1.0);
            let ex = walk(p, ng, wi, m, &throughput);
            if !ex.ok {
                break;
            }
            // Direct light through the diffuse exit.
            if params.strategy != 2u && params.light_count > 0u {
                let pick = next1();
                let u = next2();
                let ls = sample_light(ex.p, pick, u);
                let info = light_info(ls.entry);
                if ls.pdf > 0.0 && reaches(info, here) {
                    let c = dot(ls.wi, ex.n);
                    if c > 0.0 && dot(ls.wi, ex.ng) > 0.0 && !occluded(ex.p, ex.ng, ls.wi, ls.distance) {
                        let f = c / PI;
                        var w = 1.0;
                        if !ls.delta && params.strategy == 0u {
                            w = power_heuristic(ls.pdf, f);
                        }
                        // Smoke or fog outside the object between the exit and the light.
                        let through = shadow_media(ex.p, ls.wi, ls.distance);
                        let added = min(sanitize(throughput * sanitize(through * ls.radiance * (f * w / ls.pdf))), vec3<f32>(clamp_to));
                        total += added;
                        deposit(added, route, vec3<f32>(1.0));
                        deposit_group(added, info);
                    }
                }
            }
            let local = cosine_hemisphere(next2());
            let next = to_world(frame_new(ex.n), local);
            if !(dot(next, ex.ng) > 0.0 && local.z > 0.0) {
                break;
            }
            prev_pdf = local.z / PI;
            if depth >= params.roulette_start {
                let q = min(max3(throughput), 0.95);
                if q <= 0.0 || next1() >= q {
                    break;
                }
                throughput /= q;
            }
            if !finite3(throughput) {
                break;
            }
            o = spawn_origin(ex.p, ex.ng, next);
            d = next;
            depth += 1u;
            continue;
        }
        if side < 0.0 {
            // Crossed the surface: entering sets the object's absorption, leaving clears it.
            in_medium = front && max3(m.absorption) > 0.0;
            medium = m.absorption;
        }
        if depth == 0u {
            route = select(2u, 1u, bs.lobe == 0u);
        }
        bounces[bs.lobe] += 1u;
        let limits = vec3<u32>(params.max_diffuse, params.max_glossy, params.max_transmission);
        last = bounces[bs.lobe] > limits[bs.lobe];
        throughput *= bs.weight;
        prev_pdf = bs.pdf;
        if depth >= params.roulette_start {
            let q = min(max3(throughput), 0.95);
            if q <= 0.0 || next1() >= q {
                break;
            }
            throughput /= q;
        }
        if !finite3(throughput) {
            break;
        }
        o = spawn_origin(p, ng, wi);
        d = wi;
        cone = cone_scattered(cone, hit.t, select(surf.roughness * surf.roughness, 1.0, bs.lobe == 0u));
        came_from = here;
        depth += 1u;
    }
    return total;
}

// Where a world point appeared in the previous frame, in the coordinates of `ndc`
// (z: 0 when it was behind the camera).
fn project_previous(p: vec3<f32>) -> vec3<f32> {
    let d = p - params.prev_origin.xyz;
    let x = dot(d, params.prev_right.xyz);
    let y = dot(d, params.prev_up.xyz);
    let z = dot(d, params.prev_forward.xyz);
    if params.prev_forward.w != 0.0 {
        return vec3<f32>(x / params.prev_origin.w, y / params.prev_right.w, 1.0);
    }
    if z > 1e-6 {
        return vec3<f32>(x / (z * params.prev_origin.w), y / (z * params.prev_right.w), 1.0);
    }
    return vec3<f32>(0.0);
}


struct CamRay {
    o: vec3<f32>,
    d: vec3<f32>,
    ndc: vec2<f32>,
}

// The camera ray through a point of pixel (x, y) and a point of the lens.
fn camera_ray(x: u32, y: u32, jitter: vec2<f32>, lens: vec2<f32>) -> CamRay {
    let ndc = vec2<f32>(
        (f32(x) + jitter.x) / f32(params.size.x) * 2.0 - 1.0,
        1.0 - (f32(y) + jitter.y) / f32(params.size.y) * 2.0,
    );
    var sx = ndc.x * params.cam_origin.w;
    var sy = ndc.y * params.cam_right.w;
    if params.lens.z != 0.0 {
        let uv = vec2<f32>(sx, sy) / params.cam_right.w;
        let f = 1.0 + params.lens.z * dot(uv, uv);
        sx *= f;
        sy *= f;
    }
    var o = params.cam_origin.xyz;
    var c_right = params.cam_right.xyz;
    var c_up = params.cam_up.xyz;
    var c_forward = params.cam_forward.xyz;
    if FEATURE_MOTION && params.shutter_info.y != 0u {
        // A camera moving while the shutter is open, as PreparedCamera::lerp.
        let t = clamp(g_time, 0.0, 1.0);
        o = mix(o, params.close_origin.xyz, t);
        c_forward = normalize_or(mix(c_forward, params.close_forward.xyz, t), params.cam_forward.xyz);
        c_right = normalize_or(cross(c_forward, mix(c_up, params.close_up.xyz, t)), params.cam_right.xyz);
        c_up = cross(c_right, c_forward);
    }
    var d = c_forward;
    if params.ortho != 0u {
        o += c_right * sx + c_up * sy;
    } else {
        let dir = c_forward + c_right * sx + c_up * sy;
        d = normalize(dir);
        if params.cam_up.w > 0.0 {
            let focus = o + dir * params.cam_forward.w;
            var l = concentric_disk(lens) * params.cam_up.w;
            if params.lens.x >= 3.0 {
                l = polygon_point(lens, u32(params.lens.x), params.lens.y) * params.cam_up.w;
            }
            o += c_right * l.x + c_up * l.y;
            d = normalize(focus - o);
        }
    }
    return CamRay(o, d, ndc);
}

// The estimated relative error of a pixel's mean luminance: the larger of the standard error
// from the samples' variance and half the difference between the even and odd halves, over the
// mean (kept above a dark floor). Mirrors craft-render-core's sampling::relative_error.
fn relative_error(n: f32, n_odd: f32, sum: vec3<f32>, odd: vec3<f32>, lum_sq: f32) -> f32 {
    // Sums that are not numbers never converge (max() would hide them).
    let big = vec3<f32>(1e30);
    if n < 2.0 || !(all(abs(sum) < big) && all(abs(odd) < big) && abs(lum_sq) < 1e30) {
        return 1e30;
    }
    let l = luminance(sum) / n;
    let v = max(lum_sq / n - l * l, 0.0) * n / (n - 1.0);
    var err = sqrt(v / n);
    let n_even = n - n_odd;
    if n_odd > 0.0 && n_even > 0.0 {
        let lo = luminance(odd) / n_odd;
        let le = (luminance(sum) - luminance(odd)) / n_even;
        err = max(err, abs(le - lo) * 0.5);
    }
    let e = err / max(l, 0.01);
    // Not a number, or infinite: never converged.
    if !(e < 1e30) {
        return 1e30;
    }
    return e;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let px = gid.x + params.tile.x;
    let py = gid.y + params.tile.y;
    if gid.x >= params.tile.z || gid.y >= params.tile.w || px >= params.size.x || py >= params.size.y {
        return;
    }
    let pixel = py * params.size.x + px;
    let held = accum[pixel];
    // The pixel's own next sample: the image's unless adaptive sampling stopped it or a bucket
    // render has not reached it yet.
    let start = params.sampling.x + u32(held.radiance.w);
    let threshold = bitcast<f32>(params.sampling.z);
    let adaptive = threshold > 0.0;
    let seed = hash_combine(hash_combine(params.seed, px), py);
    g_pixel = pixel;
    // The sums go on from what the pixel holds, sample by sample, so how many samples one dispatch
    // takes does not change the film.
    var acc = held.radiance.rgb;
    var albedo = held.albedo.rgb;
    var normal = held.normal.rgb;
    var depth = held.albedo.w;
    var luminance_sq = held.normal.w;
    var motion = held.motion.xy;
    var odd = held.odd.rgb;
    var alpha = held.motion.z;
    var has_id = false;
    var id = 0u;
    var p_diffuse = held.diffuse.rgb;
    var p_specular = held.specular.rgb;
    var p_emission = held.emission.rgb;
    var done = 0u;
    var odd_done = 0u;
    for (var s = 0u; s < params.samples; s++) {
        if adaptive {
            let n = held.radiance.w + f32(done);
            if n >= f32(params.sampling.y)
                && relative_error(n, held.odd.w + f32(odd_done), acc, odd, luminance_sq) < threshold {
                break;
            }
        }
        let index = start + s;
        s_index = index;
        s_seed = seed;
        s_dim = 0u;
        // Pixels share one sequence along the z-curve while its 32-bit index lasts.
        if params.z_bits < 32u && (params.z_bits == 0u || s_index < (1u << (32u - params.z_bits))) {
            s_index = (s_index << params.z_bits) | spread_bits(px) | (spread_bits(py) << 1u);
            s_seed = hash32(params.seed ^ 0x5bd1e995u);
        }
        g_time = 0.5;
        if FEATURE_MOTION && (params.shutter.y > 0u || params.shutter_info.y != 0u) {
            g_time = draw_time();
        }
        let jitter = next2();
        let lens = next2();
        let cr = camera_ray(px, py, jitter, lens);
        let ndc = cr.ndc;
        let o = cr.o;
        let d = cr.d;
        var l = vec3<f32>(0.0);
        if FEATURE_TOON && params.toon.x > 0.0 {
            l = toon_radiance(o, d) * params.white_balance.rgb;
        } else {
            l = radiance(o, d) * params.white_balance.rgb;
        }
        acc += l;
        p_diffuse += f_diffuse * params.white_balance.rgb;
        p_specular += f_specular * params.white_balance.rgb;
        p_emission += f_emission * params.white_balance.rgb;
        if (index & 1u) == 1u {
            odd += l;
            odd_done += 1u;
        }
        done += 1u;
        let lum = luminance(l);
        luminance_sq += lum * lum;
        albedo += f_albedo;
        normal += f_normal;
        depth += f_depth;
        alpha += select(1.0, 0.0, f_matte);
        if index == 0u {
            has_id = true;
            id = object_id(f_object);
        }
        if f_has_position && params.prev_up.w != 0.0 {
            let before = project_previous(position_before());
            if before.z != 0.0 {
                motion += vec2<f32>((ndc.x - before.x) * 0.5 * f32(params.size.x), (before.y - ndc.y) * 0.5 * f32(params.size.y));
            }
        }
    }
    if done == 0u {
        return;
    }
    accum[pixel].radiance = vec4<f32>(acc, held.radiance.w + f32(done));
    accum[pixel].albedo = vec4<f32>(albedo, depth);
    accum[pixel].normal = vec4<f32>(normal, luminance_sq);
    accum[pixel].motion = add_motion(vec4<f32>(0.0, 0.0, 0.0, held.motion.w), motion, alpha, has_id, id);
    accum[pixel].odd = vec4<f32>(odd, held.odd.w + f32(odd_done));
    accum[pixel].diffuse = vec4<f32>(p_diffuse, held.diffuse.w);
    accum[pixel].specular = vec4<f32>(p_specular, held.specular.w);
    accum[pixel].emission = vec4<f32>(p_emission, held.emission.w);
}

// A pixel's motion row after one pass: xy the motion sum, z the alpha sum, w the bits of the
// object ID of sample 0 (copied, never added: the bits of a small integer are a denormal float).
fn add_motion(old: vec4<f32>, motion: vec2<f32>, alpha: f32, has_id: bool, id: u32) -> vec4<f32> {
    var w = old.w;
    if has_id {
        w = bitcast<f32>(id);
    }
    return vec4<f32>(old.xy + motion, old.z + alpha, w);
}

// ---- resampled direct lighting kernels ----------------------------------------------------

// The sampler of one phase of sample `s` of pixel (x, y) (the render's seed salted per phase).
fn init_sampler(x: u32, y: u32, s: u32, salt: u32) {
    let base = params.seed ^ salt;
    s_index = s;
    s_dim = 0u;
    s_seed = hash_combine(hash_combine(base, x), y);
    if params.z_bits < 32u && (params.z_bits == 0u || s < (1u << (32u - params.z_bits))) {
        s_index = (s << params.z_bits) | spread_bits(x) | (spread_bits(y) << 1u);
        s_seed = hash32(base ^ 0x5bd1e995u);
    }
}

// A first surface ready to be lit.
struct Shd {
    ok: bool,
    p: vec3<f32>,
    ng: vec3<f32>,
    frame: Frame,
    bsdf: Bsdf,
    transmissive: bool,
    object: u32, // light linking
}

fn shade_gbuf(g: GBuf) -> Shd {
    var sh: Shd;
    sh.ok = false;
    if g.slot == RS_NONE {
        return sh;
    }
    let gh = Hit(g.t, g.u, g.v, g.slot, g.inst);
    let tri = hit_tri(gh);
    let at = hit_attr(gh);
    let bw = 1.0 - g.u - g.v;
    let d = g.dir;
    let p = tri.p0 + tri.e1 * g.u + tri.e2 * g.v;
    let gn = cross(tri.e1, tri.e2);
    let gl = length(gn);
    if !(gl > 0.0) {
        return sh;
    }
    var ng = gn / gl;
    let front = dot(ng, d) < 0.0;
    if !front {
        ng = -ng;
    }
    var ns = normalize_or(at.n0 * bw + at.n1 * g.u + at.n2 * g.v, ng);
    if dot(ns, ng) < 0.0 {
        ns = -ns;
    }
    let uv = at.uv0 * bw + at.uv1 * g.u + at.uv2 * g.v;
    let m = materials[at.material];
    var frame = frame_new(ns);
    if (m.flags & FLAG_AXES) != 0u {
        frame = shading_frame(m, tri, at, uv, ng, frame);
    }
    let transmissive = (m.flags & FLAG_TRANSMISSIVE) != 0u;
    let inside = transmissive && !front;
    // The reservoirs' surface reads maps at full size, as on the CPU.
    let surf = surface_params(m, map_point(tri, at, g.u, g.v, 0.0));
    sh.bsdf = bsdf_new(surf, to_local(frame, -d), inside);
    sh.p = p;
    sh.ng = ng;
    sh.frame = frame;
    sh.transmissive = transmissive;
    sh.object = bitcast<u32>(at.pad.x);
    sh.ok = true;
    return sh;
}

// The first surface of a camera sample, passing through cut-outs as `radiance` does.
fn primary_surface(origin: vec3<f32>, d: vec3<f32>) -> GBuf {
    var o = origin;
    var passes = 0u;
    for (var k = 0u; k < 1024u; k++) {
        let hit = trace_closest(o, d);
        if hit.slot == NO_HIT {
            return gbuf_empty();
        }
        let tri = hit_tri(hit);
        let at = hit_attr(hit);
        let bw = 1.0 - hit.u - hit.v;
        let p = tri.p0 + tri.e1 * hit.u + tri.e2 * hit.v;
        let gn = cross(tri.e1, tri.e2);
        let gl = length(gn);
        if !(gl > 0.0) {
            return gbuf_empty();
        }
        var ng = gn / gl;
        if dot(ng, d) >= 0.0 {
            ng = -ng;
        }
        let m = materials[at.material];
        if (object_flags(bitcast<u32>(at.pad.x)) & VIS_NO_CAMERA) != 0u && passes < 256u {
            passes += 1u;
            o = spawn_origin(p, ng, d);
            continue;
        }
        if (m.flags & FLAG_CUTOUTS) != 0u && passes < 256u {
            let opacity = mat_opacity(m, map_point(tri, at, hit.u, hit.v, 0.0));
            if opacity < 1.0 && next1() >= opacity {
                passes += 1u;
                o = spawn_origin(p, ng, d);
                continue;
            }
        }
        return GBuf(hit.slot, hit.u, hit.v, hit.t, d, hit.inst, vec4<f32>(0.0));
    }
    return gbuf_empty();
}

struct EvalR {
    f: vec3<f32>,
    pdf: f32,
    ok: bool,
}

// What the surface sends back per unit of the point's measure, and the BSDF's density of the direction.
fn rs_eval(s: ptr<function, Shd>, lp: LPoint) -> EvalR {
    var r = EvalR(vec3<f32>(0.0), 0.0, false);
    let wi = to_local((*s).frame, lp.wi);
    let side = dot(lp.wi, (*s).ng);
    if side * wi.z > 0.0 && (side > 0.0 || (*s).transmissive) {
        let fe = bsdf_eval((*s).bsdf, wi);
        if max3(fe.rgb) > 0.0 {
            r = EvalR(fe.rgb, fe.w, true);
        }
    }
    return r;
}

// The target function: luminance of the unshadowed contribution of a point of light `entry` (zero
// where the light does not reach the surface's object).
fn rs_target(s: ptr<function, Shd>, entry: u32, lp: LPoint) -> f32 {
    if !reaches(light_info(entry), (*s).object) {
        return 0.0;
    }
    let e = rs_eval(s, lp);
    if !e.ok {
        return 0.0;
    }
    let t = luminance(sanitize(e.f * lp.contrib));
    if finite(t) {
        return t;
    }
    return 0.0;
}

fn rs_visible(s: ptr<function, Shd>, lp: LPoint) -> bool {
    return !occluded((*s).p, (*s).ng, lp.wi, lp.distance);
}

// `candidates` points drawn like next-event estimation draws them, one kept, checked for visibility.
fn initial_reservoir(at: ptr<function, Shd>) -> Resv {
    var w_sum = 0.0;
    var entry = RS_NONE;
    var keep_u = vec2<f32>(0.0);
    var keep_target = 0.0;
    for (var i = 0u; i < params.restir_candidates; i++) {
        let pick = next1();
        let u = next2();
        let rand = next1();
        let pk = pick_light((*at).p, pick);
        if !(pk.pmf > 0.0) {
            continue;
        }
        let lp = light_point(pk.entry, (*at).p, u);
        if !lp.ok {
            continue;
        }
        let t = rs_target(at, pk.entry, lp);
        let src = pk.pmf * lp.density;
        if !(t > 0.0 && src > 0.0) {
            continue;
        }
        let w = t / src;
        if !finite(w) {
            continue;
        }
        w_sum += w;
        if rand * w_sum < w {
            entry = pk.entry;
            keep_u = u;
            keep_target = t;
        }
    }
    var r = Resv(entry, keep_u.x, keep_u.y, 0.0, f32(params.restir_candidates), 0u, 0u, 0u);
    if entry != RS_NONE && keep_target > 0.0 {
        r.w = w_sum / (f32(params.restir_candidates) * keep_target);
        let lp = light_point(entry, (*at).p, keep_u);
        if !lp.ok || !rs_visible(at, lp) {
            r.w = 0.0;
        }
    }
    return r;
}

fn similar(g: GBuf, o: GBuf) -> bool {
    return o.slot != RS_NONE && abs(o.t - g.t) <= DEPTH_TOLERANCE * max(g.t, o.t) && dot(g.n.xyz, o.n.xyz) >= NORMAL_COSINE;
}

// Streaming merge of reservoirs for one pixel.
struct Merger {
    w_sum: f32,
    entry: u32,
    u: vec2<f32>,
    tgt: f32,
    m: f32,
    origin: u32,
}

fn merger_new() -> Merger {
    return Merger(0.0, RS_NONE, vec2<f32>(0.0), 0.0, 0.0, 0u);
}

fn merger_add(mg: ptr<function, Merger>, at: ptr<function, Shd>, r: Resv, m: f32, rand: f32, id: u32) {
    (*mg).m += m;
    if r.entry == RS_NONE || !(r.w > 0.0) {
        return;
    }
    let u = vec2<f32>(r.ux, r.uy);
    let lp = light_point(r.entry, (*at).p, u);
    if !lp.ok {
        return;
    }
    let t = rs_target(at, r.entry, lp);
    if !(t > 0.0) {
        return;
    }
    let w = t * r.w * m;
    if !finite(w) || w <= 0.0 {
        return;
    }
    (*mg).w_sum += w;
    if rand * (*mg).w_sum < w {
        (*mg).entry = r.entry;
        (*mg).u = u;
        (*mg).tgt = t;
        (*mg).origin = id;
    }
}

fn finish_biased(m: Merger) -> Resv {
    if m.entry == RS_NONE || !(m.tgt > 0.0) || !(m.m > 0.0) {
        return Resv(RS_NONE, 0.0, 0.0, 0.0, m.m, 0u, 0u, 0u);
    }
    return Resv(m.entry, m.u.x, m.u.y, m.w_sum / (m.m * m.tgt), m.m, 0u, 0u, 0u);
}

// 0: the pixel could not have produced the point; 1: it could; 2: it has a target for the point
// but cannot see it.
fn z_domain(sh: ptr<function, Shd>, entry: u32, u: vec2<f32>, known_visible: bool) -> u32 {
    let lp = light_point(entry, (*sh).p, u);
    if !lp.ok {
        return 0u;
    }
    if !(rs_target(sh, entry, lp) > 0.0) {
        return 0u;
    }
    if known_visible || rs_visible(sh, lp) {
        return 1u;
    }
    return 2u;
}

// The exact normalisation: Z counts the candidates of every merged pixel that could have produced
// the kept point; the point must also be visible from this pixel.
fn finish_unbiased(mg: ptr<function, Merger>, at: ptr<function, Shd>, used: ptr<function, array<i32, 17>>, count: u32, src_plane: u32, cur: u32, me: u32) -> Resv {
    let n = params.size.x * params.size.y;
    let empty = Resv(RS_NONE, 0.0, 0.0, 0.0, (*mg).m, 0u, 0u, 0u);
    if (*mg).entry == RS_NONE || !((*mg).tgt > 0.0) {
        return empty;
    }
    let origin = (*used)[(*mg).origin];
    var z = 0.0;
    for (var j = 0u; j < count; j++) {
        let pi = (*used)[j];
        var code = 0u;
        if u32(pi) == me {
            code = z_domain(at, (*mg).entry, (*mg).u, pi == origin);
            if code == 2u {
                // Not visible from this pixel: nothing to shade.
                return empty;
            }
        } else {
            var other = shade_gbuf(gbuf[cur * n + u32(pi)]);
            if !other.ok {
                continue;
            }
            code = z_domain(&other, (*mg).entry, (*mg).u, pi == origin);
        }
        if code == 1u {
            z += resv[src_plane * n + u32(pi)].m;
        }
    }
    if !(z > 0.0) {
        return empty;
    }
    return Resv((*mg).entry, (*mg).u.x, (*mg).u.y, (*mg).w_sum / (z * (*mg).tgt), (*mg).m, 0u, 0u, 0u);
}

// Stage 1: the first surface and the initial reservoir of every pixel of sample `first_sample`.
@compute @workgroup_size(8, 8)
fn restir_initial(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.size.x || gid.y >= params.size.y {
        return;
    }
    let s = params.first_sample;
    let n = params.size.x * params.size.y;
    let i = gid.y * params.size.x + gid.x;
    init_sampler(gid.x, gid.y, s, 0u);
    let jitter = next2();
    let lens = next2();
    let cr = camera_ray(gid.x, gid.y, jitter, lens);
    var g = primary_surface(cr.o, cr.d);
    var r = resv_empty();
    var sh = shade_gbuf(g);
    if sh.ok {
        g.n = vec4<f32>(sh.frame.n, 0.0);
        if params.light_count > 0u {
            init_sampler(gid.x, gid.y, s, SALT_CANDIDATES);
            r = initial_reservoir(&sh);
        }
    } else {
        g = gbuf_empty();
    }
    gbuf[(s & 1u) * n + i] = g;
    resv[i] = r;
}

// Stage 2 (viewport only): merge the previous sample's final reservoir at the same pixel.
@compute @workgroup_size(8, 8)
fn restir_temporal(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.size.x || gid.y >= params.size.y {
        return;
    }
    let s = params.first_sample;
    let n = params.size.x * params.size.y;
    let i = gid.y * params.size.x + gid.x;
    let cur = s & 1u;
    let prev = cur ^ 1u;
    let g = gbuf[cur * n + i];
    let own = resv[i];
    var out = own;
    init_sampler(gid.x, gid.y, s, SALT_TEMPORAL);
    let r_own = next1();
    let r_hist = next1();
    if s > 0u && g.slot != RS_NONE {
        var at = shade_gbuf(g);
        if at.ok {
            let past = resv[(2u + prev) * n + i];
            var mg = merger_new();
            merger_add(&mg, &at, own, own.m, r_own, 0u);
            if similar(g, gbuf[prev * n + i]) {
                let m = min(past.m, params.restir_history * f32(params.restir_candidates));
                merger_add(&mg, &at, past, m, r_hist, 1u);
            }
            out = finish_biased(mg);
        }
    }
    resv[n + i] = out;
}

// Stage 3: merge neighbours' reservoirs into each pixel's.
@compute @workgroup_size(8, 8)
fn restir_spatial(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.size.x || gid.y >= params.size.y {
        return;
    }
    let s = params.first_sample;
    let n = params.size.x * params.size.y;
    let i = gid.y * params.size.x + gid.x;
    let cur = s & 1u;
    let src_plane = select(0u, 1u, params.restir_mode == 2u);
    let g = gbuf[cur * n + i];
    let own = resv[src_plane * n + i];
    var out = own;
    init_sampler(gid.x, gid.y, s, SALT_SPATIAL);
    let k = min(params.restir_neighbors, MAX_NEIGHBORS);
    var picks: array<i32, 16>;
    for (var j = 0u; j < k; j++) {
        let d = concentric_disk(next2()) * params.restir_radius;
        let nx = floor(f32(gid.x) + d.x + 0.5);
        let ny = floor(f32(gid.y) + d.y + 0.5);
        picks[j] = -1;
        if nx >= 0.0 && ny >= 0.0 && nx < f32(params.size.x) && ny < f32(params.size.y) && !(u32(nx) == gid.x && u32(ny) == gid.y) {
            picks[j] = i32(u32(ny) * params.size.x + u32(nx));
        }
    }
    var rands: array<f32, 17>;
    for (var j = 0u; j <= k; j++) {
        rands[j] = next1();
    }
    if g.slot != RS_NONE && k > 0u {
        var at = shade_gbuf(g);
        if at.ok {
            var mg = merger_new();
            merger_add(&mg, &at, own, own.m, rands[0], 0u);
            var used: array<i32, 17>;
            used[0] = i32(i);
            var count = 1u;
            for (var j = 0u; j < k; j++) {
                let ni = picks[j];
                if ni < 0 {
                    continue;
                }
                if !similar(g, gbuf[cur * n + u32(ni)]) {
                    continue;
                }
                let nr = resv[src_plane * n + u32(ni)];
                merger_add(&mg, &at, nr, nr.m, rands[j + 1u], count);
                used[count] = ni;
                count += 1u;
            }
            if count > 1u {
                if params.restir_mode == 1u {
                    out = finish_unbiased(&mg, &at, &used, count, src_plane, cur, i);
                } else {
                    out = finish_biased(mg);
                }
            }
        }
    }
    resv[(2u + cur) * n + i] = out;
}

// Probability of choosing light entry `entry` when shading `p`.
fn selection_pdf(entry: u32, p: vec3<f32>) -> f32 {
    if entry < params.positional {
        return select_pdf(entry, p);
    }
    return lights[entry].pmf;
}

// The direct light of the first surface from its final reservoir (called by `radiance`).
fn restir_direct(p: vec3<f32>, ng: vec3<f32>, frame: Frame, bsdf: Bsdf, transmissive: bool, object: u32) -> vec3<f32> {
    let r = rs_resv;
    if r.entry == RS_NONE || !(r.w > 0.0) {
        return vec3<f32>(0.0);
    }
    let info = light_info(r.entry);
    if !reaches(info, object) {
        return vec3<f32>(0.0);
    }
    let lp = light_point(r.entry, p, vec2<f32>(r.ux, r.uy));
    if !lp.ok {
        return vec3<f32>(0.0);
    }
    let wi = to_local(frame, lp.wi);
    let side = dot(lp.wi, ng);
    if !(side * wi.z > 0.0 && (side > 0.0 || transmissive)) {
        return vec3<f32>(0.0);
    }
    let fe = bsdf_eval(bsdf, wi);
    if !(max3(fe.rgb) > 0.0) {
        return vec3<f32>(0.0);
    }
    if params.restir_mode != 1u && occluded(p, ng, lp.wi, lp.distance) {
        rs_killed = true;
        return vec3<f32>(0.0);
    }
    let source = selection_pdf(r.entry, p) * lp.density * lp.to_solid;
    var weight = 1.0;
    if !lp.delta && params.strategy != 1u {
        weight = power_heuristic(source, fe.w);
    }
    rs_share = diffuse_share(e_wide, fe.rgb);
    rs_info = info;
    return fe.rgb * lp.contrib * (r.w * weight);
}

// Stage 4: shade every pixel with its final reservoir and continue the path.
@compute @workgroup_size(8, 8)
fn restir_shade(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.size.x || gid.y >= params.size.y {
        return;
    }
    let s = params.first_sample;
    let n = params.size.x * params.size.y;
    let i = gid.y * params.size.x + gid.x;
    let plane = 2u + (s & 1u);
    init_sampler(gid.x, gid.y, s, 0u);
    let jitter = next2();
    let lens = next2();
    let cr = camera_ray(gid.x, gid.y, jitter, lens);
    rs_active = true;
    rs_killed = false;
    rs_resv = resv[plane * n + i];
    g_pixel = i;
    let l = radiance(cr.o, cr.d) * params.white_balance.rgb;
    if rs_killed {
        // The kept point is hidden from this pixel: the history it would leave counts for nothing.
        resv[plane * n + i] = resv_empty();
    }
    let lum = luminance(l);
    var motion = vec2<f32>(0.0);
    if f_has_position && params.prev_up.w != 0.0 {
        let before = project_previous(position_before());
        if before.z != 0.0 {
            motion = vec2<f32>((cr.ndc.x - before.x) * 0.5 * f32(params.size.x), (before.y - cr.ndc.y) * 0.5 * f32(params.size.y));
        }
    }
    accum[i].radiance += vec4<f32>(l, 1.0);
    accum[i].albedo += vec4<f32>(f_albedo, f_depth);
    accum[i].normal += vec4<f32>(f_normal, lum * lum);
    accum[i].motion = add_motion(accum[i].motion, motion, select(1.0, 0.0, f_matte), s == 0u, object_id(f_object));
    accum[i].diffuse += vec4<f32>(f_diffuse * params.white_balance.rgb, 0.0);
    accum[i].specular += vec4<f32>(f_specular * params.white_balance.rgb, 0.0);
    accum[i].emission += vec4<f32>(f_emission * params.white_balance.rgb, 0.0);
    if (s & 1u) == 1u {
        accum[i].odd += vec4<f32>(l, 1.0);
    }
}
