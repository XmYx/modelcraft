// ModelCraft viewport shading: a studio-style key/fill/rim light set over a soft hemisphere,
// with sculpt mask darkening, patch tints and a selection rim. Output is gamma-encoded because
// the target is a plain (non-sRGB) texture that the UI samples as sRGB colour.

struct Camera {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: the look (0 studio, 1 clay, 2 red wax, 3 chrome, 4 toon, 5 normals).
    look: vec4<f32>,
};

struct Draw {
    model: mat4x4<f32>,
    color: vec4<f32>,
    // x: selected, y: show mask, z: patch tint, w: roughness
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> cam: Camera;
// Hair: one draw's values in a uniform (dynamic offset).
@group(1) @binding(0) var<uniform> draw: Draw;
// Meshes: every draw's values in one storage buffer, read by instance index, so the clones of
// one mesh go out in a single instanced draw call.
@group(1) @binding(1) var<storage, read> draws: array<Draw>;
// The material's colour texture (one white texel when it has none), sampled with the UVs.
@group(2) @binding(0) var color_tex: texture_2d<f32>;
@group(2) @binding(1) var color_samp: sampler;

struct VIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) mask: f32,
    @location(3) patch_id: f32,
    @location(4) uv: vec2<f32>,
    @location(5) color: vec4<f32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) mask: f32,
    // Flat: a triangle takes the patch of its first vertex, so shared vertices do not blend ids.
    @location(3) @interpolate(flat) patch_id: f32,
    @location(4) uv: vec2<f32>,
    // Vertex colour: tints the object colour (white when nothing was painted).
    @location(5) color: vec4<f32>,
    // The draw's colour and flags, passed on from the instance's storage entry.
    @location(6) @interpolate(flat) draw_color: vec4<f32>,
    @location(7) @interpolate(flat) draw_flags: vec4<f32>,
};

@vertex
fn vs_mesh(v: VIn, @builtin(instance_index) instance: u32) -> VOut {
    var o: VOut;
    let d = draws[instance];
    let w = d.model * vec4<f32>(v.pos, 1.0);
    o.world = w.xyz;
    o.clip = cam.view_proj * w;
    // Uniform scale assumed for normals; non-uniform scale is renormalised (good enough for a viewport).
    o.normal = (d.model * vec4<f32>(v.normal, 0.0)).xyz;
    o.mask = v.mask;
    o.patch_id = v.patch_id;
    o.uv = v.uv;
    o.color = v.color;
    o.draw_color = d.color;
    o.draw_flags = d.flags;
    return o;
}

fn hash(n: f32) -> vec3<f32> {
    let p = vec3<f32>(n * 12.9898, n * 78.233, n * 37.719);
    return fract(sin(p) * 43758.5453);
}

@fragment
fn fs_mesh(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var n = normalize(i.normal);
    if (!front) {
        n = -n;
    }
    let v = normalize(cam.eye.xyz - i.world);
    var base = i.draw_color.rgb * i.color.rgb * textureSample(color_tex, color_samp, i.uv).rgb;
    if (i.draw_flags.z > 1.5) {
        // UV checker: eight cells to the unit square, tinted along u (red) and v (green) so a
        // stretched or mirrored layout shows.
        let cell = floor(i.uv * 8.0);
        let k = abs(fract((cell.x + cell.y) * 0.5) * 2.0);
        let tint = vec3<f32>(0.55 + 0.45 * fract(i.uv.x), 0.55 + 0.45 * fract(i.uv.y), 0.62);
        base = mix(vec3<f32>(0.86), vec3<f32>(0.30), k) * tint;
    } else if (i.draw_flags.z > 0.5) {
        base = mix(base, 0.35 + 0.6 * hash(i.patch_id + 1.0), 0.55);
    }
    // Light rig in view-relative terms so the model always reads well.
    let key = normalize(v + vec3<f32>(0.45, 0.65, 0.2));
    let fill = normalize(vec3<f32>(-0.6, 0.2, 0.4));
    let rough = clamp(i.draw_flags.w, 0.05, 1.0);
    let diff = max(dot(n, key), 0.0) * 0.62 + max(dot(n, fill), 0.0) * 0.12;
    let hemi = mix(vec3<f32>(0.07, 0.065, 0.06), vec3<f32>(0.20, 0.22, 0.25), n.y * 0.5 + 0.5);
    let h = normalize(key + v);
    let shin = mix(96.0, 6.0, rough);
    let spec = pow(max(dot(n, h), 0.0), shin) * (1.0 - rough) * 0.35;
    let rim = pow(1.0 - max(dot(n, v), 0.0), 3.0) * 0.12;
    var c = base * (diff + hemi) + vec3<f32>(spec) + vec3<f32>(rim);
    // A fixed look replaces the studio shading (the vertex colour still tints it).
    let look = i32(cam.look.x + 0.5);
    let tint = i.color.rgb;
    if (look == 1) {
        let d = max(dot(n, key), 0.0) * 0.7 + max(dot(n, fill), 0.0) * 0.15;
        let warm = mix(vec3<f32>(0.12, 0.10, 0.09), vec3<f32>(0.30, 0.28, 0.26), n.y * 0.5 + 0.5);
        c = vec3<f32>(0.78, 0.66, 0.58) * tint * (d + warm) + vec3<f32>(pow(max(dot(n, h), 0.0), 12.0) * 0.06);
    } else if (look == 2) {
        let wrap = max((dot(n, key) + 0.45) / 1.45, 0.0);
        c = vec3<f32>(0.62, 0.12, 0.10) * tint * (wrap * 0.8 + 0.15) + vec3<f32>(pow(max(dot(n, h), 0.0), 40.0) * 0.35)
            + vec3<f32>(0.75, 0.15, 0.12) * rim;
    } else if (look == 3) {
        let r = reflect(-v, n);
        let sky = mix(vec3<f32>(0.55, 0.60, 0.68), vec3<f32>(0.95, 0.97, 1.0), clamp(r.y * 2.0, 0.0, 1.0));
        let ground = mix(vec3<f32>(0.18, 0.17, 0.16), vec3<f32>(0.05, 0.05, 0.05), clamp(-r.y * 3.0, 0.0, 1.0));
        c = select(ground, sky, r.y > 0.0) * 0.9 * tint + vec3<f32>(pow(max(dot(n, h), 0.0), 200.0));
    } else if (look == 4) {
        let d = dot(n, key);
        let band = select(select(0.35, 0.65, d > 0.1), 1.0, d > 0.6);
        c = vec3<f32>(0.85, 0.85, 0.88) * tint * band;
        if (dot(n, v) < 0.22) {
            c = vec3<f32>(0.04, 0.04, 0.05);
        }
    } else if (look == 5) {
        c = n * 0.5 + vec3<f32>(0.5);
    }
    if (i.draw_flags.y > 0.5) {
        c = mix(c, c * vec3<f32>(0.25, 0.27, 0.32), clamp(i.mask, 0.0, 1.0));
    }
    if (i.draw_flags.x > 0.5) {
        c = c + vec3<f32>(1.0, 0.55, 0.15) * pow(1.0 - max(dot(n, v), 0.0), 2.0) * 0.55;
    }
    if (!front) {
        c = c * vec3<f32>(0.55, 0.45, 0.45);
    }
    return vec4<f32>(pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)), 1.0);
}

struct LIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(v: LIn) -> LOut {
    var o: LOut;
    var c = cam.view_proj * vec4<f32>(v.pos, 1.0);
    // Pull lines slightly towards the eye so wireframes sit on top of their surface.
    c.z = c.z - 0.00002 * c.w;
    o.clip = c;
    o.color = v.color;
    return o;
}

@fragment
fn fs_line(i: LOut) -> @location(0) vec4<f32> {
    return vec4<f32>(pow(i.color.rgb, vec3<f32>(1.0 / 2.2)), i.color.a);
}

// Hair: positions only; the colour and model matrix come from the per-draw uniform.
@vertex
fn vs_hair(@location(0) pos: vec3<f32>) -> LOut {
    var o: LOut;
    var c = cam.view_proj * draw.model * vec4<f32>(pos, 1.0);
    c.z = c.z - 0.00002 * c.w;
    o.clip = c;
    o.color = draw.color;
    return o;
}
