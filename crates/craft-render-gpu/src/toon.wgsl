// The cel-shading style (`craft_render_core::toon`, which documents it): the first surface in
// flat bands of light. Same steps and random numbers as the CPU.

fn toon_smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return select(0.0, 1.0, x > edge0);
    }
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// `ToonSettings::tone`: params.toon is (bands, softness, shadow, rim), already clamped.
fn toon_tone(x_in: f32) -> f32 {
    let bands = max(params.toon.x, 1.0);
    var x = 0.0;
    if finite(x_in) {
        x = clamp(x_in, 0.0, 1.0);
    }
    let t = x * bands;
    let i = floor(t);
    let steps = min(i + toon_smoothstep(0.0, params.toon.y, t - i), bands);
    return params.toon.z + (1.0 - params.toon.z) * (steps / bands);
}

const TOON_RIM_EDGE: f32 = 0.65;

fn toon_rim(n_dot_v: f32) -> f32 {
    if params.toon.w <= 0.0 {
        return 0.0;
    }
    let r = 1.0 - clamp(n_dot_v, 0.0, 1.0);
    let half = params.toon.y * 0.25;
    return params.toon.w * toon_smoothstep(TOON_RIM_EDGE - half, TOON_RIM_EDGE + half, r);
}

// The light at `p` (normal `n`), as `toon::direct`: the surroundings flatly by their radiance
// along `n`, plus one chosen light's banded term: radiance · tone / (π · density).
// `kind` says how visibility is tested: 0 from a surface (`ng` its real normal), 1 from a fibre.
fn toon_direct(p: vec3<f32>, n: vec3<f32>, ng: vec3<f32>, kind: u32, fb: Fibre) -> vec3<f32> {
    var ambient = vec3<f32>(0.0);
    if params.has_env != 0u {
        ambient = sanitize(env_radiance(n));
    }
    if params.light_count == 0u {
        return ambient;
    }
    let pick = next1();
    let u = next2();
    // The surroundings left out of the choice (`params.env.w` is their share).
    var rest = 1.0;
    if params.has_env != 0u {
        rest = 1.0 - params.env.w;
    }
    if !(rest > 1e-6) {
        return ambient;
    }
    let pk = pick_light(p, pick * rest);
    if !(pk.pmf > 0.0) || lights[pk.entry].kind == 4u {
        return ambient;
    }
    let lp = light_point(pk.entry, p, u);
    if !lp.ok {
        return ambient;
    }
    let pdf = pk.pmf / rest * lp.density * lp.to_solid;
    if !(pdf > 0.0) {
        return ambient;
    }
    let c = dot(n, lp.wi);
    var x = 0.0;
    if c > 0.0 {
        var visible = false;
        if kind == 1u {
            visible = !occluded_from_fibre(fb, lp.wi, lp.distance);
        } else {
            visible = dot(ng, lp.wi) > 0.0 && !occluded(p, ng, lp.wi, lp.distance);
        }
        if visible {
            x = c;
        }
    }
    return ambient + sanitize(lp.contrib * lp.to_solid * (toon_tone(x) / (PI * pdf)));
}

fn toon_radiance(origin: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    var o = origin;
    let d = direction;
    f_albedo = vec3<f32>(0.0);
    f_normal = vec3<f32>(0.0);
    f_depth = 0.0;
    f_position = vec3<f32>(0.0);
    f_has_position = false;
    f_object = 0xffffffffu;
    f_diffuse = vec3<f32>(0.0);
    f_specular = vec3<f32>(0.0);
    f_emission = vec3<f32>(0.0);
    let no_fibre = Fibre(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    var passes = 0u;
    loop {
        let hit = trace_closest(o, d);
        if params.hair.x > 0u {
            let ch = curves_closest(o, d, hit.t);
            if ch.slot != NO_HIT {
                let fb = fibre_at(ch, o, d);
                let at = words[params.hair.y + ch.cset * 4u + 3u];
                let base = exp(-blob[at].xyz);
                f_albedo = base;
                f_normal = fb.normal;
                f_depth = ch.t;
                f_position = fb.p;
                f_has_position = true;
                var n = fb.normal;
                if dot(n, -d) < 0.0 {
                    n = -n;
                }
                let lit = toon_direct(fb.p, n, n, 1u, fb);
                f_diffuse = sanitize(base * lit + base * toon_rim(dot(n, -d)));
                break;
            }
        }
        if hit.slot == NO_HIT {
            f_albedo = min(env_radiance(d), vec3<f32>(1.0));
            let sun = sun_radiance(d);
            if sun.w > 0.0 {
                f_emission += sanitize(sun.rgb);
            }
            if params.has_env != 0u {
                f_emission += sanitize(env_radiance(d));
            }
            break;
        }
        let tri = tris[hit.slot];
        let at = attrs[hit.slot];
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
        if (m.flags & FLAG_CUTOUTS) != 0u && passes < 256u {
            let opacity = mat_opacity(m, uv);
            if opacity < 1.0 && next1() >= opacity {
                passes += 1u;
                o = spawn_origin(p, ng, d);
                continue;
            }
        }
        if at.light >= 0 {
            let l = lights[u32(at.light)];
            if front || l.kind == 1u {
                f_emission += sanitize(l.radiance);
            }
        }
        var frame = frame_new(ns);
        if (m.flags & FLAG_AXES) != 0u {
            frame = shading_frame(m, tri, at, uv, ng, frame);
        }
        let base = surface_params(m, uv).base;
        f_albedo = base;
        f_normal = frame.n;
        f_depth = hit.t;
        f_position = p;
        f_has_position = true;
        f_object = bitcast<u32>(at.pad.x);
        let lit = toon_direct(p, frame.n, ng, 0u, no_fibre);
        f_diffuse = sanitize(base * lit + base * toon_rim(dot(frame.n, -d)));
        break;
    }
    return f_diffuse + f_emission;
}
