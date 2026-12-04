// Instanced geometry: a two-level hierarchy (craft-render-bvh::instance). A top tree over the
// instances' world boxes; each instance places one shared mesh, which has its own tree in its own
// space. The ray is moved into the mesh's space (direction not renormalised, so `t` carries over)
// and traced there. Instances do not nest: at most two traversals run at once, each with its own
// fixed stack. Traced in software beside every implementation of `intersect`.
//
// `params.instancing`: x where the top tree's nodes start in `words` (8 words a node), y its node
// count (0: no instances), z where the mesh table starts in `words` (per mesh: where its nodes
// start, how many, its first triangle in `tris` and `attrs`, unused), w where the instances' rows
// start in `blob` (seven per instance in top-tree leaf order: three rows to the world, three to
// the mesh's space, then the mesh, material, object and the instance's number as bits).
// `Hit.inst` is the instance's leaf slot; `Hit.slot` the triangle's place in `tris`.

const INSTANCE_ROWS: u32 = 7u;
const INSTANCE_STACK: u32 = 64u;

fn affine_point(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r0, q), dot(r1, q), dot(r2, q));
}

fn affine_vector(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(r0.xyz, v), dot(r1.xyz, v), dot(r2.xyz, v));
}

// A normal of the mesh's space in the world: the transpose of the to-mesh rows times `n`, made
// unit length (zero when it has no direction; the kernel then uses the face normal).
fn instance_normal(l0: vec4<f32>, l1: vec4<f32>, l2: vec4<f32>, n: vec3<f32>) -> vec3<f32> {
    return normalize_or(l0.xyz * n.x + l1.xyz * n.y + l2.xyz * n.z, vec3<f32>(0.0));
}

// Whether an instanced triangle stops a shadow ray (`blocks` with the instance's object, its
// material and a pattern of the instance's own). An instance whose object casts no shadow never
// does.
fn instance_blocks(s: u32, inst: u32, number: u32, material: u32, object: u32, u: f32, v: f32) -> bool {
    if FEATURE_VISIBILITY && params.visibility.z != 0u && (object_flags(object) & VIS_NO_SHADOWS) != 0u {
        return false;
    }
    let m = materials[material];
    if (m.flags & FLAG_CUTOUTS) == 0u {
        return true;
    }
    let at = attrs[s];
    // Shadow rays carry no cone: the full-size image, on the triangle where the instance puts it
    // (so a triplanar cut-out matches what camera rays see).
    let h = Hit(0.0, u, v, s, inst);
    let opacity = mat_opacity(m, map_point(hit_tri(h), hit_attr(h), u, v, 0.0));
    if opacity >= 1.0 {
        return true;
    }
    let vb = bitcast<u32>(v);
    let pattern = hash_combine(hash_combine(number, at.prim), bitcast<u32>(u) ^ ((vb << 16u) | (vb >> 16u)));
    return opacity > 0.0 && f32(pattern >> 8u) / 16777216.0 < opacity;
}

// The triangles of one leaf of a mesh's tree against the ray in the mesh's space.
fn instance_leaf_hit(first: u32, count: u32, tri_first: u32, inst: u32, info: vec4<u32>, o: vec3<f32>, d: vec3<f32>, mode: u32, best: ptr<function, Hit>) -> bool {
    for (var k = first; k < first + count; k++) {
        let s = tri_first + k;
        let tri = tris[s];
        let p = cross(d, tri.e2);
        let det = dot(tri.e1, p);
        if det == 0.0 {
            continue;
        }
        let idet = 1.0 / det;
        let sv = o - tri.p0;
        let u = dot(sv, p) * idet;
        if !(u >= 0.0 && u <= 1.0) {
            continue;
        }
        let q = cross(sv, tri.e1);
        let v = dot(d, q) * idet;
        if !(v >= 0.0 && u + v <= 1.0) {
            continue;
        }
        let t = dot(tri.e2, q) * idet;
        if t > 0.0 && t < (*best).t {
            if mode == 2u && !instance_blocks(s, inst, info.w, info.y, info.z, u, v) {
                continue;
            }
            *best = Hit(t, u, v, s, inst);
            if mode != 0u {
                return true;
            }
        }
    }
    return false;
}

// One instance's mesh against the ray in the mesh's space; returns true when an any-hit query
// is answered.
fn instance_mesh_hit(inst: u32, info: vec4<u32>, o: vec3<f32>, d: vec3<f32>, mode: u32, best: ptr<function, Hit>) -> bool {
    let e = params.instancing.z + info.x * 4u;
    let base = words[e];
    let count = words[e + 1u];
    let tri_first = words[e + 2u];
    if count == 0u {
        return false;
    }
    let inv = vec3<f32>(1.0) / d;
    if cnode_entry(base, 0u, o, inv, (*best).t) >= INF {
        return false;
    }
    var stack_node: array<u32, INSTANCE_STACK>;
    var stack_t: array<f32, INSTANCE_STACK>;
    var sp = 0u;
    var at = 0u;
    // A well-formed tree visits each node at most once; the bound only guards against a broken one.
    for (var steps = 0u; steps <= count; steps++) {
        let b = base + at * 8u;
        let a = words[b + 3u];
        let n = words[b + 7u];
        var descend = false;
        if n > 0u {
            if instance_leaf_hit(a, n, tri_first, inst, info, o, d, mode, best) {
                return true;
            }
        } else {
            let l = at + 1u;
            let r = at + a;
            if l < count && r < count && r > at {
                let tl = cnode_entry(base, l, o, inv, (*best).t);
                let tr = cnode_entry(base, r, o, inv, (*best).t);
                if min(tl, tr) < INF {
                    var near = l;
                    var far = r;
                    var tfar = tr;
                    if tr < tl {
                        near = r;
                        far = l;
                        tfar = tl;
                    }
                    if tfar < INF && sp < INSTANCE_STACK {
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
                if stack_t[sp] <= (*best).t {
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
    return false;
}

// The instances against the ray: closest hit (mode 0) into `best`, or any hit (1) or any hit that
// blocks light (2), returning true when found.
fn intersect_instances(o: vec3<f32>, d: vec3<f32>, mode: u32, best: ptr<function, Hit>) -> bool {
    let count = params.instancing.y;
    if count == 0u {
        return false;
    }
    let base = params.instancing.x;
    let inv = vec3<f32>(1.0) / d;
    if cnode_entry(base, 0u, o, inv, (*best).t) >= INF {
        return false;
    }
    var stack_node: array<u32, INSTANCE_STACK>;
    var stack_t: array<f32, INSTANCE_STACK>;
    var sp = 0u;
    var at = 0u;
    for (var steps = 0u; steps <= count; steps++) {
        let b = base + at * 8u;
        let a = words[b + 3u];
        let n = words[b + 7u];
        var descend = false;
        if n > 0u {
            for (var slot = a; slot < a + n; slot++) {
                let row = params.instancing.w + slot * INSTANCE_ROWS;
                let info = bitcast<vec4<u32>>(blob[row + 6u]);
                let l0 = blob[row + 3u];
                let l1 = blob[row + 4u];
                let l2 = blob[row + 5u];
                if instance_mesh_hit(slot, info, affine_point(l0, l1, l2, o), affine_vector(l0, l1, l2, d), mode, best) {
                    return true;
                }
            }
        } else {
            let l = at + 1u;
            let r = at + a;
            if l < count && r < count && r > at {
                let tl = cnode_entry(base, l, o, inv, (*best).t);
                let tr = cnode_entry(base, r, o, inv, (*best).t);
                if min(tl, tr) < INF {
                    var near = l;
                    var far = r;
                    var tfar = tr;
                    if tr < tl {
                        near = r;
                        far = l;
                        tfar = tl;
                    }
                    if tfar < INF && sp < INSTANCE_STACK {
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
                if stack_t[sp] <= (*best).t {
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
    return false;
}

// The triangle a hit is on, in the world.
fn hit_tri(h: Hit) -> Tri {
    if !FEATURE_INSTANCES || h.inst == NO_HIT {
        return slot_tri(h.slot);
    }
    var tri = tris[h.slot];
    {
        let row = params.instancing.w + h.inst * INSTANCE_ROWS;
        let r0 = blob[row];
        let r1 = blob[row + 1u];
        let r2 = blob[row + 2u];
        tri.p0 = affine_point(r0, r1, r2, tri.p0);
        tri.e1 = affine_vector(r0, r1, r2, tri.e1);
        tri.e2 = affine_vector(r0, r1, r2, tri.e2);
    }
    return tri;
}

// The attributes of the triangle a hit is on: world normals, and for an instance its material,
// its object and a number of its own for cut-out patterns; instanced meshes never glow.
fn hit_attr(h: Hit) -> Attr {
    if !FEATURE_INSTANCES || h.inst == NO_HIT {
        return slot_attr(h.slot);
    }
    var at = attrs[h.slot];
    {
        let row = params.instancing.w + h.inst * INSTANCE_ROWS;
        let l0 = blob[row + 3u];
        let l1 = blob[row + 4u];
        let l2 = blob[row + 5u];
        let info = bitcast<vec4<u32>>(blob[row + 6u]);
        at.n0 = instance_normal(l0, l1, l2, at.n0);
        at.n1 = instance_normal(l0, l1, l2, at.n1);
        at.n2 = instance_normal(l0, l1, l2, at.n2);
        at.material = info.y;
        at.light = -1;
        at.prim = hash_combine(info.w, at.prim);
        at.pad = vec2<f32>(bitcast<f32>(info.z), 0.0);
    }
    return at;
}
