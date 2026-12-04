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
// along `n`, plus every light of the table at its own band: its irradiance at `centre` (the hit
// object's centre; `ToonLight::irradiance`) · tone / π, its direction and shadow from `p`
// (`ToonLight::toward`). `kind` says how visibility is tested: 0 from a surface (`ng` its real
// normal), 1 from a fibre.
fn toon_direct(p: vec3<f32>, centre: vec3<f32>, n: vec3<f32>, ng: vec3<f32>, kind: u32, fb: Fibre) -> vec3<f32> {
    var total = vec3<f32>(0.0);
    if params.has_env != 0u {
        total = sanitize(env_radiance(n));
    }
    for (var k = 0u; k < params.toon_lights.y; k++) {
        let row = params.toon_lights.x + k * 3u;
        let r0 = blob[row];
        let r1 = blob[row + 1u];
        let r2 = blob[row + 2u];
        let lk = u32(r0.w + 0.5);
        var wi = r0.xyz;
        var distance = INF;
        var e = r1.rgb;
        if lk != 4u {
            let d = r0.xyz - p;
            let dist2 = dot(d, d);
            if !(dist2 > 1e-12) || !finite(dist2) {
                continue;
            }
            let dist = sqrt(dist2);
            wi = d / dist;
            distance = dist;
            if lk == 1u || lk == 2u {
                distance = max(dist - max(r2.w, 0.0), 0.0);
            }
            // The brightness, measured at the object's centre.
            let dc = r0.xyz - centre;
            let c2 = dot(dc, dc);
            if !(c2 > 1e-12) || !finite(c2) {
                continue;
            }
            let wc = dc / sqrt(c2);
            var scale = 1.0;
            if lk == 1u {
                scale = max(dot(-wc, r2.xyz), 0.0) + r1.w;
            } else if lk == 2u {
                scale = abs(dot(wc, r2.xyz)) + r1.w;
            } else if lk == 3u {
                let c = -dot(wc, r2.xyz);
                if c <= r1.w {
                    scale = 0.0;
                } else if c < r2.w && r2.w - r1.w >= 1e-6 {
                    let t = (c - r1.w) / (r2.w - r1.w);
                    scale = t * t * (3.0 - 2.0 * t);
                }
            }
            e = r1.rgb * (scale / c2);
        }
        if max3(e) <= 0.0 {
            continue;
        }
        let c = dot(n, wi);
        var x = 0.0;
        if c > 0.0 {
            var visible = false;
            if kind == 1u {
                visible = !occluded_from_fibre(fb, wi, distance);
            } else {
                visible = dot(ng, wi) > 0.0 && !occluded(p, ng, wi, distance);
            }
            if visible {
                x = c;
            }
        }
        total += sanitize(e * (toon_tone(x) / PI));
    }
    return total;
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
        if FEATURE_HAIR && params.hair.x > 0u {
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
                let lit = toon_direct(fb.p, fb.p, n, n, 1u, fb);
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
        // Full-size maps (no footprint), placed as the material says (UV or triplanar).
        let mp = map_point(tri, at, hit.u, hit.v, 0.0);
        let m = materials[at.material];
        if (m.flags & FLAG_CUTOUTS) != 0u && passes < 256u {
            let opacity = mat_opacity(m, mp);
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
        let base = surface_params(m, mp).base;
        f_albedo = base;
        f_normal = frame.n;
        f_depth = hit.t;
        f_position = p;
        f_has_position = true;
        f_object = bitcast<u32>(at.pad.x);
        var centre = p;
        if f_object < params.toon_lights.w {
            centre = blob[params.toon_lights.z + f_object].xyz;
        }
        let lit = toon_direct(p, centre, frame.n, ng, 0u, no_fibre);
        f_diffuse = sanitize(base * lit + base * toon_rim(dot(frame.n, -d)));
        break;
    }
    return f_diffuse + f_emission;
}
