// Subdivision on the GPU, pass 2: each refined point's normal is the sum of the fan normals of
// the faces around it (as PolyMesh::vertex_normals), and its position and normal go into the
// vertex buffer, whose vertices are MeshVertex: 14 floats (position 3, normal 3, mask, patch,
// uv 2, colour 4; the others are left as they were uploaded).

struct Counts {
    points: u32,
    row: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> counts: Counts;
@group(0) @binding(1) var<storage, read> points: array<f32>;
@group(0) @binding(2) var<storage, read> vertex_faces_at: array<u32>;
@group(0) @binding(3) var<storage, read> vertex_faces: array<u32>;
@group(0) @binding(4) var<storage, read> face_corners_at: array<u32>;
@group(0) @binding(5) var<storage, read> face_corners: array<u32>;
@group(0) @binding(6) var<storage, read_write> vertices: array<f32>;

fn point(i: u32) -> vec3<f32> {
    return vec3<f32>(points[i * 3u], points[i * 3u + 1u], points[i * 3u + 2u]);
}

@compute @workgroup_size(64)
fn shade(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + id.y * counts.row;
    if (i >= counts.points) {
        return;
    }
    var n = vec3<f32>(0.0, 0.0, 0.0);
    for (var k = vertex_faces_at[i]; k < vertex_faces_at[i + 1u]; k = k + 1u) {
        let f = vertex_faces[k];
        let first = face_corners_at[f];
        let last = face_corners_at[f + 1u];
        let a = point(face_corners[first]);
        for (var c = first + 1u; c + 1u < last; c = c + 1u) {
            n = n + cross(point(face_corners[c]) - a, point(face_corners[c + 1u]) - a);
        }
    }
    let len = length(n);
    var normal = vec3<f32>(0.0, 1.0, 0.0);
    if (len > 1e-20) {
        normal = n / len;
    }
    let p = point(i);
    let o = i * 14u;
    vertices[o] = p.x;
    vertices[o + 1u] = p.y;
    vertices[o + 2u] = p.z;
    vertices[o + 3u] = normal.x;
    vertices[o + 4u] = normal.y;
    vertices[o + 5u] = normal.z;
}
