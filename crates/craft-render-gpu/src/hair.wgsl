// Hair and fibres: the twin of craft-render-core::hair (the Chiang et al. 2016 fibre model) and
// craft-render-bvh::curves (round-cone segments in their own BVH), which document the sources.
//
// Every curve set has four words in `words` at `params.hair.y + 4 * cset`: where its BVH nodes start
// in `words` (8 words each, the layout of craft-render-bvh's `Node`), how many there are, where
// its segments start in `blob` (two rows each: p0 and r0, p1 and r1) and where its two rows of
// scattering parameters are in `blob` (σa and η; βm, βn and the cuticle tilt).

const TAU: f32 = 6.28318530717959;
const CURVE_STACK: u32 = 64u;

struct CurveHit {
    t: f32,
    cset: u32,
    slot: u32, // NO_HIT: nothing was hit
}

// What the shading needs at a fibre hit (craft-render-bvh's `HitFrame`).
struct Fibre {
    p: vec3<f32>,
    axis_point: vec3<f32>,
    tangent: vec3<f32>,
    normal: vec3<f32>,
    radius: f32,
}

// glam's `any_orthonormal_vector` (Duff et al. 2017).
fn any_orthonormal(n: vec3<f32>) -> vec3<f32> {
    let sign = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    return vec3<f32>(b, sign + n.y * n.y * a, -n.y);
}

fn cnode_entry(base: u32, i: u32, o: vec3<f32>, inv: vec3<f32>, tmax: f32) -> f32 {
    let b = base + i * 8u;
    let lo = vec3<f32>(wordf(b), wordf(b + 1u), wordf(b + 2u));
    let hi = vec3<f32>(wordf(b + 4u), wordf(b + 5u), wordf(b + 6u));
    let t0 = (lo - o) * inv;
    let t1 = (hi - o) * inv;
    let near = max(max3(min(t0, t1)), 0.0);
    let far = min(min(max(t0.x, t1.x), min(max(t0.y, t1.y), max(t0.z, t1.z))), tmax);
    if near <= far {
        return near;
    }
    return INF;
}

fn take_root(t: f32, tmax: f32, best: f32) -> f32 {
    if t > 0.0 && t < tmax && t < best {
        return t;
    }
    return best;
}

// The nearest hit of one round cone inside (0, tmax), INF for none (`Segment::intersect`). The
// quadratics are solved about the point of the ray nearest the segment's middle, so single
// precision keeps the accuracy a thin fibre far from the ray's origin needs.
fn segment_hit(row: u32, o: vec3<f32>, d: vec3<f32>, tmax: f32) -> f32 {
    let a0 = blob[row];
    let a1 = blob[row + 1u];
    let p0 = a0.xyz;
    let p1 = a1.xyz;
    let r0 = a0.w;
    let r1 = a1.w;
    let dd = dot(d, d);
    if !(dd > 0.0) {
        return INF;
    }
    let shift = dot((p0 + p1) * 0.5 - o, d) / dd;
    let os = o + d * shift;
    var best = INF;
    // The end spheres.
    for (var k = 0u; k < 2u; k++) {
        let c = select(p1, p0, k == 0u);
        let r = select(r1, r0, k == 0u);
        if r <= 0.0 {
            continue;
        }
        let w = os - c;
        let b = dot(w, d);
        let cc = dot(w, w) - r * r;
        let disc = b * b - dd * cc;
        if disc >= 0.0 {
            let s = sqrt(disc);
            best = take_root((-b - s) / dd + shift, tmax, best);
            best = take_root((-b + s) / dd + shift, tmax, best);
        }
    }
    // The cone between them.
    let ba = p1 - p0;
    let l2 = dot(ba, ba);
    if l2 > 1e-24 {
        let w = os - p0;
        let s0 = dot(w, ba) / l2;
        let s1 = dot(d, ba) / l2;
        let dr = r1 - r0;
        let av = w - ba * s0;
        let bv = d - ba * s1;
        let ra = r0 + dr * s0;
        let rb = dr * s1;
        let qa = dot(bv, bv) - rb * rb;
        let qb = dot(av, bv) - ra * rb;
        let qc = dot(av, av) - ra * ra;
        let disc = qb * qb - qa * qc;
        if abs(qa) > 1e-18 && disc >= 0.0 {
            let s = sqrt(disc);
            for (var k = 0u; k < 2u; k++) {
                let t = (-qb + select(s, -s, k == 0u)) / qa;
                let along = s0 + t * s1;
                if along >= 0.0 && along <= 1.0 && ra + t * rb >= 0.0 {
                    best = take_root(t + shift, tmax, best);
                }
            }
        }
    }
    return best;
}

// The nearest fibre of one set closer than `limit`, or (with `first_found`) the first one found.
fn curve_set_hit(cset: u32, o: vec3<f32>, d: vec3<f32>, limit: f32, first_found: bool) -> CurveHit {
    var best = CurveHit(limit, cset, NO_HIT);
    let e = params.hair.y + cset * 4u;
    let base = words[e];
    let count = words[e + 1u];
    let segs = words[e + 2u];
    if count == 0u {
        return best;
    }
    let inv = vec3<f32>(1.0) / d;
    if cnode_entry(base, 0u, o, inv, best.t) >= INF {
        return best;
    }
    var stack_node: array<u32, CURVE_STACK>;
    var stack_t: array<f32, CURVE_STACK>;
    var sp = 0u;
    var at = 0u;
    // A well-formed tree visits each node at most once; the bound only guards against a broken one.
    for (var steps = 0u; steps <= count; steps++) {
        let b = base + at * 8u;
        let a = words[b + 3u];
        let n = words[b + 7u];
        var descend = false;
        if n > 0u {
            for (var slot = a; slot < a + n; slot++) {
                let t = segment_hit(segs + slot * 2u, o, d, best.t);
                if t < best.t {
                    best = CurveHit(t, cset, slot);
                    if first_found {
                        return best;
                    }
                }
            }
        } else {
            let l = at + 1u;
            let r = at + a;
            if l < count && r < count && r > at {
                let tl = cnode_entry(base, l, o, inv, best.t);
                let tr = cnode_entry(base, r, o, inv, best.t);
                if min(tl, tr) < INF {
                    var near = l;
                    var far = r;
                    var tfar = tr;
                    if tr < tl {
                        near = r;
                        far = l;
                        tfar = tl;
                    }
                    if tfar < INF && sp < CURVE_STACK {
                        stack_node[sp] = far;
                        stack_t[sp] = tfar;
                        sp += 1u;
                    }
                    at = near;
                    descend = true;
                }
            }
        }
        if !descend {
            var found = false;
            while sp > 0u {
                sp -= 1u;
                if stack_t[sp] <= best.t {
                    at = stack_node[sp];
                    found = true;
                    break;
                }
            }
            if !found {
                break;
            }
        }
    }
    return best;
}

// The nearest fibre of any set closer than `limit` (`Scene::intersect_curves`).
fn curves_closest(o: vec3<f32>, d: vec3<f32>, limit: f32) -> CurveHit {
    var best = CurveHit(limit, 0u, NO_HIT);
    for (var s = 0u; s < params.hair.x; s++) {
        let h = curve_set_hit(s, o, d, best.t, false);
        if h.slot != NO_HIT {
            best = h;
        }
    }
    return best;
}

fn curves_any(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> bool {
    for (var s = 0u; s < params.hair.x; s++) {
        if curve_set_hit(s, o, d, tmax, true).slot != NO_HIT {
            return true;
        }
    }
    return false;
}

// Whether triangles (cut-outs by opacity) or fibres lie on the ray before `tmax` (`Scene::blocked`).
fn blocked(o: vec3<f32>, d: vec3<f32>, tmax: f32) -> bool {
    return trace_any(o, d, tmax) || curves_any(o, d, tmax);
}

// The frame of a fibre at a hit (`Segment::frame_at`).
fn fibre_at(h: CurveHit, o: vec3<f32>, d: vec3<f32>) -> Fibre {
    let segs = words[params.hair.y + h.cset * 4u + 2u];
    let a0 = blob[segs + h.slot * 2u];
    let a1 = blob[segs + h.slot * 2u + 1u];
    let x = o + d * h.t;
    let ba = a1.xyz - a0.xyz;
    let l2 = dot(ba, ba);
    var s = 0.0;
    if l2 > 1e-24 {
        s = clamp(dot(x - a0.xyz, ba) / l2, 0.0, 1.0);
    }
    let axis_point = a0.xyz + ba * s;
    let tangent = normalize_or(ba, vec3<f32>(0.0, 1.0, 0.0));
    let radial = x - axis_point;
    let perp = radial - tangent * dot(radial, tangent);
    let normal = normalize_or(perp, any_orthonormal(tangent));
    return Fibre(x, axis_point, tangent, normal, a0.w + (a1.w - a0.w) * s);
}

// Where a ray leaving the fibre along `dir` starts: just outside the cylinder, from the axis
// (`leave_fibre`), so it cannot hit the fibre it left.
fn leave_fibre(f: Fibre, dir: vec3<f32>) -> vec3<f32> {
    let along = dot(dir, f.tangent);
    let across = sqrt(max(1.0 - along * along, 1e-4));
    return f.axis_point + dir * (f.radius / across * 1.002 + 1e-6);
}

fn occluded_from_fibre(f: Fibre, dir: vec3<f32>, distance: f32) -> bool {
    let o = leave_fibre(f, dir);
    if distance >= INF {
        return blocked(o, dir, INF);
    }
    let to = f.p + dir * distance - o;
    let len = length(to);
    let tmax = len * (1.0 - 2e-4) - 1e-5;
    if tmax <= 0.0 {
        return false;
    }
    return blocked(o, to / len, tmax);
}

// ---- the fibre scattering model (`HairBsdf`) ------------------------------------------------

struct Hair {
    sin_o: f32,
    phi_o: f32,
    sin_t: vec4<f32>,
    cos_t: vec4<f32>,
    v: vec4<f32>,
    phi_c: vec4<f32>,
    a0: vec3<f32>,
    a1: vec3<f32>,
    a2: vec3<f32>,
    a3: vec3<f32>,
    p: vec4<f32>,
    s: f32,
}

fn log_i0(x_in: f32) -> f32 {
    let x = abs(x_in);
    if x < 12.0 {
        // Power series: Σ (x²/4)^k / (k!)².
        let q = x * x * 0.25;
        var term = 1.0;
        var sum = 1.0;
        for (var k = 1u; k < 40u; k++) {
            term *= q / f32(k * k);
            sum += term;
            if term < 1e-9 * sum {
                break;
            }
        }
        return log(sum);
    }
    // Asymptotic expansion.
    return x - 0.5 * log(TAU * x) + log(1.0 + 1.0 / (8.0 * x) + 9.0 / (128.0 * x * x));
}

// ln(2 v sinh(1/v)), stable for small v.
fn log_norm(v: f32) -> f32 {
    let x = 1.0 / v;
    return log(2.0 * v) + x + log(max(1.0 - exp(-2.0 * x), 1e-30)) - log(2.0);
}

fn logistic_pdf(x: f32, s: f32) -> f32 {
    let e = exp(-abs(x) / s);
    return e / (s * (1.0 + e) * (1.0 + e));
}

fn logistic_cdf(x: f32, s: f32) -> f32 {
    return 1.0 / (1.0 + exp(-x / s));
}

fn trimmed_logistic(x: f32, s: f32) -> f32 {
    if abs(x) > PI {
        return 0.0;
    }
    return logistic_pdf(x, s) / max(logistic_cdf(PI, s) - logistic_cdf(-PI, s), 1e-12);
}

fn sample_trimmed_logistic(u: f32, s: f32) -> f32 {
    let lo = logistic_cdf(-PI, s);
    let hi = logistic_cdf(PI, s);
    let p = clamp(lo + clamp(u, 0.0, 1.0) * (hi - lo), 1e-7, 1.0 - 1e-7);
    return clamp(-s * log(1.0 / p - 1.0), -PI, PI);
}

fn wrap_angle(x: f32) -> f32 {
    let y = x + PI;
    return y - TAU * floor(y / TAU) - PI;
}

// `wo` is the direction to the viewer in the fibre frame (x along the fibre, y along the normal,
// z across). `cset` picks the curve set's parameters.
fn hair_new(cset: u32, wo_in: vec3<f32>) -> Hair {
    let at = words[params.hair.y + cset * 4u + 3u];
    let pa = blob[at];
    let pb = blob[at + 1u];
    let sigma_a = pa.xyz;
    let eta = pa.w;
    let bm = pb.x;
    let bn = pb.y;
    let alpha = pb.z;
    let wo = normalize_or(wo_in, vec3<f32>(0.0, 1.0, 0.0));
    let sin_o = clamp(wo.x, -1.0, 1.0);
    let cos_o = sqrt(max(1.0 - sin_o * sin_o, 1e-8));
    let phi_o = atan2(wo.z, wo.y);
    let gamma_o = phi_o;
    let h = sin(gamma_o);
    let eta_p = sqrt(max(eta * eta - sin_o * sin_o, 1e-6)) / cos_o;
    let gamma_t = asin(clamp(h / eta_p, -1.0, 1.0));
    let sin_theta_t = sin_o / eta;
    let cos_theta_t = sqrt(max(1.0 - sin_theta_t * sin_theta_t, 1e-8));
    let path = 2.0 * cos(gamma_t) / cos_theta_t;
    let t = exp(-sigma_a * path);
    let f = fresnel_dielectric(cos_o * abs(cos(gamma_o)), eta);
    let a1 = t * ((1.0 - f) * (1.0 - f));
    let a2 = a1 * t * f;
    let a3 = a2 * t * f / max(vec3<f32>(1.0) - t * f, vec3<f32>(1e-4));
    let a0 = vec3<f32>(f);
    let r = 0.726 * bm + 0.812 * bm * bm + 3.7 * pow(bm, 20.0);
    let v0 = max(r * r, 1e-4);
    let v = vec4<f32>(v0, v0 * 0.5, v0 * 2.0, v0 * 2.0);
    let tilt = vec4<f32>(-2.0 * alpha, alpha, 4.0 * alpha, 4.0 * alpha);
    let st = sin(tilt);
    let ct = abs(cos(tilt));
    let sin_t = sin_o * ct + cos_o * st;
    let cos_t = cos_o * ct - sin_o * st;
    let phi_c = vec4<f32>(-2.0 * gamma_o, 2.0 * gamma_t - 2.0 * gamma_o + PI, 4.0 * gamma_t - 2.0 * gamma_o + 2.0 * PI, 0.0);
    let lum = max(vec4<f32>(luminance(a0), luminance(a1), luminance(a2), luminance(a3)), vec4<f32>(0.0));
    let total = lum.x + lum.y + lum.z + lum.w;
    var p = vec4<f32>(0.0);
    if total > 1e-12 {
        p = lum / total;
    }
    let s = sqrt(PI / 8.0) * (0.265 * bn + 1.194 * bn * bn + 5.372 * pow(bn, 22.0));
    return Hair(sin_o, phi_o, sin_t, cos_t, v, phi_c, a0, a1, a2, a3, p, max(s, 0.01));
}

// The longitudinal term of lobe `k` times its azimuthal density.
fn hair_lobe(hb: Hair, k: u32, sin_i: f32, cos_i: f32, dphi: f32) -> f32 {
    let v = hb.v[k];
    let a = cos_i * hb.cos_t[k] / v;
    let b = sin_i * hb.sin_t[k] / v;
    let m = exp(log_i0(a) - b - log_norm(v));
    var dn = 1.0 / TAU;
    if k != 3u {
        dn = trimmed_logistic(wrap_angle(dphi - hb.phi_c[k]), hb.s);
    }
    return m * dn;
}

// f · cosθi (rgb) and the density (w) for the incident direction `wi` in the fibre frame.
fn hair_eval(hb: Hair, wi_in: vec3<f32>) -> vec4<f32> {
    let wi = normalize_or(wi_in, vec3<f32>(0.0, 1.0, 0.0));
    let sin_i = clamp(wi.x, -1.0, 1.0);
    let cos_i = sqrt(max(1.0 - sin_i * sin_i, 0.0));
    let dphi = atan2(wi.z, wi.y) - hb.phi_o;
    let m0 = hair_lobe(hb, 0u, sin_i, cos_i, dphi);
    let m1 = hair_lobe(hb, 1u, sin_i, cos_i, dphi);
    let m2 = hair_lobe(hb, 2u, sin_i, cos_i, dphi);
    let m3 = hair_lobe(hb, 3u, sin_i, cos_i, dphi);
    let f = hb.a0 * m0 + hb.a1 * m1 + hb.a2 * m2 + hb.a3 * m3;
    let pdf = hb.p.x * m0 + hb.p.y * m1 + hb.p.z * m2 + hb.p.w * m3;
    if finite3(f) && finite(pdf) {
        return vec4<f32>(f, pdf);
    }
    return vec4<f32>(0.0);
}

struct HairSample {
    wi: vec3<f32>,
    weight: vec3<f32>,
    pdf: f32, // 0: no sample
}

fn hair_sample(hb: Hair, lobe: f32, u: vec2<f32>, u_phi: f32) -> HairSample {
    let none = HairSample(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    var k = 0u;
    var acc = 0.0;
    for (var i = 0u; i < 4u; i++) {
        acc += hb.p[i];
        k = i;
        if lobe < acc {
            break;
        }
    }
    if hb.p[k] <= 0.0 {
        return none;
    }
    // Longitudinal: a von Mises–Fisher direction around the mirrored, tilted outgoing direction.
    let v = hb.v[k];
    let u0 = clamp(u.x, 1e-5, 1.0);
    let cos_g = clamp(1.0 + v * log(u0 + (1.0 - u0) * exp(-2.0 / v)), -1.0, 1.0);
    let sin_g = sqrt(max(1.0 - cos_g * cos_g, 0.0));
    let axis = vec3<f32>(-hb.sin_t[k], hb.cos_t[k], 0.0);
    let e1 = any_orthonormal(axis);
    let e2 = cross(axis, e1);
    let ang = TAU * u.y;
    let dir = axis * cos_g + (e1 * cos(ang) + e2 * sin(ang)) * sin_g;
    let sin_i = clamp(dir.x, -1.0, 1.0);
    let cos_i = sqrt(max(1.0 - sin_i * sin_i, 0.0));
    // Azimuth.
    var dphi = (u_phi - 0.5) * TAU;
    if k != 3u {
        dphi = hb.phi_c[k] + sample_trimmed_logistic(u_phi, hb.s);
    }
    let phi = hb.phi_o + dphi;
    let wi = vec3<f32>(sin_i, cos_i * cos(phi), cos_i * sin(phi));
    let fe = hair_eval(hb, wi);
    if fe.w <= 0.0 || max3(fe.rgb) <= 0.0 {
        return none;
    }
    return HairSample(wi, fe.rgb / fe.w, fe.w);
}

// One path vertex on a fibre (`fibre_step`): direct light from one chosen light (already
// weighted), then the continuing ray, its throughput factor and the density of its direction.
struct FibreStep {
    direct: vec3<f32>,
    info: u32, // the light `direct` came from (light groups)
    o: vec3<f32>,
    d: vec3<f32>,
    weight: vec3<f32>,
    pdf: f32, // 0: the path ends
}

fn fibre_step(cset: u32, f: Fibre, d: vec3<f32>) -> FibreStep {
    let to_viewer = -d;
    let t = f.tangent;
    var n = f.normal;
    if dot(n, to_viewer) < 0.0 {
        n = -n;
    }
    let w = cross(t, n);
    let hb = hair_new(cset, vec3<f32>(dot(to_viewer, t), dot(to_viewer, n), dot(to_viewer, w)));
    var direct = vec3<f32>(0.0);
    var info = NO_INFO;
    if params.strategy != 2u && params.light_count > 0u {
        let pick = next1();
        let u = next2();
        let ls = sample_light(f.p, pick, u);
        if ls.pdf > 0.0 {
            let fe = hair_eval(hb, vec3<f32>(dot(ls.wi, t), dot(ls.wi, n), dot(ls.wi, w)));
            if max3(fe.rgb) > 0.0 && !occluded_from_fibre(f, ls.wi, ls.distance) {
                var weight = 1.0;
                if !ls.delta && params.strategy == 0u {
                    weight = power_heuristic(ls.pdf, fe.w);
                }
                direct = sanitize(fe.rgb * shadow_media(f.p, ls.wi, ls.distance) * ls.radiance * (weight / ls.pdf));
                info = light_info(ls.entry);
            }
        }
    }
    let lobe = next1();
    let u = next2();
    let u_phi = next1();
    let hs = hair_sample(hb, lobe, u, u_phi);
    if !(hs.pdf > 0.0) {
        return FibreStep(direct, info, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    }
    let wi = normalize_or(t * hs.wi.x + n * hs.wi.y + w * hs.wi.z, vec3<f32>(0.0, 1.0, 0.0));
    return FibreStep(direct, info, leave_fibre(f, wi), wi, hs.weight, hs.pdf);
}
