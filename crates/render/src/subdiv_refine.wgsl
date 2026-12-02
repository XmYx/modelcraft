// Subdivision on the GPU, pass 1: refined point i is the sum of weights[k] * cage[indices[k]]
// over k in offsets[i]..offsets[i + 1] (the stencils of modelcraft_ops::subdivide_stencil).

struct Counts {
    points: u32,
    // Threads per row of the dispatch grid (rows are used once a dimension's limit is reached).
    row: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> counts: Counts;
@group(0) @binding(1) var<storage, read> offsets: array<u32>;
@group(0) @binding(2) var<storage, read> indices: array<u32>;
@group(0) @binding(3) var<storage, read> weights: array<f32>;
@group(0) @binding(4) var<storage, read> cage: array<f32>;
@group(0) @binding(5) var<storage, read_write> refined: array<f32>;

@compute @workgroup_size(64)
fn refine(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + id.y * counts.row;
    if (i >= counts.points) {
        return;
    }
    var p = vec3<f32>(0.0, 0.0, 0.0);
    for (var k = offsets[i]; k < offsets[i + 1u]; k = k + 1u) {
        let c = indices[k] * 3u;
        p = p + weights[k] * vec3<f32>(cage[c], cage[c + 1u], cage[c + 2u]);
    }
    refined[i * 3u] = p.x;
    refined[i * 3u + 1u] = p.y;
    refined[i * 3u + 2u] = p.z;
}
