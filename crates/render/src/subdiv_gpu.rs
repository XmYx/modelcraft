//! Subdivision on the GPU: a cage's refined points evaluated from stencils in a compute pass,
//! shaded and written straight into a vertex buffer the renderer draws.
//!
//! The stencils ([`modelcraft_ops::subdivide_stencil`]) and the refined topology are built once
//! on the CPU for a cage's topology and level count; after that a moving cage (animated, sculpted,
//! simulated) costs one upload of its points and two dispatches per frame instead of a CPU
//! subdivision. Pass `refine` sums the weighted cage points of every refined point; pass `shade`
//! gives each refined point the normal `PolyMesh::vertex_normals` would (the fan normals of the
//! faces around it) and writes position and normal into the `MeshVertex` buffer. [`reference`]
//! does the same on the CPU: it is what the GPU output is checked against, and what a machine
//! without a GPU uses.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use modelcraft_mesh::PolyMesh;
use wgpu::util::DeviceExt;

use crate::buffers::{MeshVertex, shared_data};
use crate::gpu::GpuMesh;

/// A stencil table (as `modelcraft_ops::subdivide_stencil::Stencils` makes): refined point `i`
/// is `Σ weights[k] * cage[indices[k]]` for `k` in `offsets[i]..offsets[i + 1]`.
#[derive(Clone, Copy, Debug)]
pub struct StencilTable<'a> {
    pub offsets: &'a [u32],
    pub indices: &'a [u32],
    pub weights: &'a [f32],
    /// Points of the cage the table reads.
    pub cage_points: usize,
}

impl StencilTable<'_> {
    /// Refined points.
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The refined points for the cage points `cage` (missing points count as the origin).
    pub fn apply(&self, cage: &[Vec3]) -> Vec<Vec3> {
        (0..self.len())
            .map(|i| {
                let (a, b) = (self.offsets.get(i).copied().unwrap_or(0) as usize, self.offsets.get(i + 1).copied().unwrap_or(0) as usize);
                let idx = self.indices.get(a..b).unwrap_or(&[]);
                let w = self.weights.get(a..b).unwrap_or(&[]);
                idx.iter().zip(w).map(|(c, w)| cage.get(*c as usize).copied().unwrap_or(Vec3::ZERO) * *w).sum()
            })
            .collect()
    }
}

/// Threads per workgroup (as in the shaders).
const GROUP: u32 = 64;
/// Storage buffers the shading pass binds.
const SHADE_BUFFERS: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Counts {
    points: u32,
    row: u32,
    pad: [u32; 2],
}

/// The faces around every refined point and the corners of every face, as offset tables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adjacency {
    pub vertex_faces_at: Vec<u32>,
    pub vertex_faces: Vec<u32>,
    pub face_corners_at: Vec<u32>,
    pub face_corners: Vec<u32>,
}

/// The adjacency of `m`'s faces and points.
pub fn adjacency(m: &PolyMesh) -> Adjacency {
    let (nv, nf) = (m.vertex_count(), m.face_count());
    let mut face_corners_at = Vec::with_capacity(nf + 1);
    let mut face_corners = Vec::new();
    let mut counts = vec![0u32; nv];
    face_corners_at.push(0);
    for f in 0..nf as u32 {
        for v in m.face_vertices(f) {
            face_corners.push(v);
            if let Some(c) = counts.get_mut(v as usize) {
                *c += 1;
            }
        }
        face_corners_at.push(face_corners.len() as u32);
    }
    let mut vertex_faces_at = Vec::with_capacity(nv + 1);
    vertex_faces_at.push(0u32);
    for c in &counts {
        let last = vertex_faces_at.last().copied().unwrap_or(0);
        vertex_faces_at.push(last + c);
    }
    let mut fill: Vec<u32> = vertex_faces_at.iter().take(nv).copied().collect();
    let mut vertex_faces = vec![0u32; face_corners.len()];
    for f in 0..nf as u32 {
        for v in m.face_vertices(f) {
            if let Some(at) = fill.get_mut(v as usize)
                && let Some(slot) = vertex_faces.get_mut(*at as usize)
            {
                *slot = f;
                *at += 1;
            }
        }
    }
    Adjacency { vertex_faces_at, vertex_faces, face_corners_at, face_corners }
}

/// The refined points and normals for the cage points `cage`, on the CPU: what the two passes
/// compute.
pub fn reference(s: &StencilTable<'_>, adj: &Adjacency, cage: &[Vec3]) -> (Vec<Vec3>, Vec<Vec3>) {
    let points = s.apply(cage);
    let at = |i: usize| points.get(i).copied().unwrap_or(Vec3::ZERO);
    let normals = (0..points.len())
        .map(|i| {
            let (a, b) = (adj.vertex_faces_at.get(i).copied().unwrap_or(0) as usize, adj.vertex_faces_at.get(i + 1).copied().unwrap_or(0) as usize);
            let mut n = Vec3::ZERO;
            for &f in adj.vertex_faces.get(a..b).unwrap_or(&[]) {
                let (c0, c1) = (
                    adj.face_corners_at.get(f as usize).copied().unwrap_or(0) as usize,
                    adj.face_corners_at.get(f as usize + 1).copied().unwrap_or(0) as usize,
                );
                let corners = adj.face_corners.get(c0..c1).unwrap_or(&[]);
                let Some(&first) = corners.first() else { continue };
                let p0 = at(first as usize);
                for w in corners.get(1..).unwrap_or(&[]).windows(2) {
                    n += (at(w[0] as usize) - p0).cross(at(w[1] as usize) - p0);
                }
            }
            n.normalize_or(Vec3::Y)
        })
        .collect();
    (points, normals)
}

/// One cage's subdivision on the GPU: the refined mesh in a vertex buffer, updated from the cage
/// points by [`GpuSubdivision::update`].
pub struct GpuSubdivision {
    mesh: GpuMesh,
    cage: wgpu::Buffer,
    cage_points: usize,
    refine: (wgpu::ComputePipeline, wgpu::BindGroup),
    shade: (wgpu::ComputePipeline, wgpu::BindGroup),
    grid: (u32, u32),
}

/// A storage buffer of `data`, at least four bytes (bindings may not be empty).
fn storage<T: Pod>(device: &wgpu::Device, label: &str, data: &[T], extra: wgpu::BufferUsages) -> wgpu::Buffer {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let pad = [0u8; 4];
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: if bytes.is_empty() { &pad } else { bytes },
        usage: wgpu::BufferUsages::STORAGE | extra,
    })
}

fn bind(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, buffers: &[&wgpu::Buffer]) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> =
        buffers.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("subdivision"), layout: &pipeline.get_bind_group_layout(0), entries: &entries })
}

fn pipeline(device: &wgpu::Device, source: &str, entry: &str) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("subdivision"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("subdivision"),
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

impl GpuSubdivision {
    /// Put the refined mesh `refined` and its stencils `s` on the GPU. Fails, so the caller falls
    /// back to the CPU, when the device cannot hold the tables or bind enough buffers.
    pub fn new(device: &wgpu::Device, refined: &PolyMesh, s: &StencilTable<'_>) -> Result<GpuSubdivision, String> {
        let n = refined.vertex_count();
        if s.len() != n {
            return Err(format!("the stencils hold {} points, the mesh {n}", s.len()));
        }
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < SHADE_BUFFERS {
            return Err("the GPU binds too few storage buffers for subdivision".into());
        }
        let adj = adjacency(refined);
        let biggest = [s.indices.len() * 4, s.weights.len() * 4, adj.vertex_faces.len() * 4, n * std::mem::size_of::<MeshVertex>(), n * 12]
            .into_iter()
            .max()
            .unwrap_or(0) as u64;
        if biggest > limits.max_storage_buffer_binding_size {
            return Err(format!("a subdivision table of {biggest} bytes is more than the GPU binds"));
        }
        let groups = (n as u32).div_ceil(GROUP).max(1);
        let gx = groups.min(limits.max_compute_workgroups_per_dimension.max(1));
        let gy = groups.div_ceil(gx);
        if gy > limits.max_compute_workgroups_per_dimension {
            return Err("too many subdivided points for one dispatch".into());
        }
        let counts = Counts { points: n as u32, row: gx * GROUP, pad: [0; 2] };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("subdivision counts"),
            contents: bytemuck::bytes_of(&counts),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let data = shared_data(refined.positions(), &refined.vertex_normals(), None, &refined.triangulate().0);
        let mesh = GpuMesh::new_writable(device, &data);
        let cage = storage(device, "subdivision cage", &vec![0.0f32; s.cage_points.max(1) * 3], wgpu::BufferUsages::COPY_DST);
        let offsets = storage(device, "subdivision offsets", s.offsets, wgpu::BufferUsages::empty());
        let indices = storage(device, "subdivision indices", s.indices, wgpu::BufferUsages::empty());
        let weights = storage(device, "subdivision weights", s.weights, wgpu::BufferUsages::empty());
        let points = storage(device, "subdivision points", &vec![0.0f32; n.max(1) * 3], wgpu::BufferUsages::empty());
        let vfa = storage(device, "subdivision vertex faces at", &adj.vertex_faces_at, wgpu::BufferUsages::empty());
        let vf = storage(device, "subdivision vertex faces", &adj.vertex_faces, wgpu::BufferUsages::empty());
        let fca = storage(device, "subdivision face corners at", &adj.face_corners_at, wgpu::BufferUsages::empty());
        let fc = storage(device, "subdivision face corners", &adj.face_corners, wgpu::BufferUsages::empty());
        let refine = pipeline(device, include_str!("subdiv_refine.wgsl"), "refine");
        let shade = pipeline(device, include_str!("subdiv_shade.wgsl"), "shade");
        let refine_bg = bind(device, &refine, &[&uniform, &offsets, &indices, &weights, &cage, &points]);
        let shade_bg = bind(device, &shade, &[&uniform, &points, &vfa, &vf, &fca, &fc, mesh.vertex_buffer()]);
        Ok(GpuSubdivision { mesh, cage, cage_points: s.cage_points, refine: (refine, refine_bg), shade: (shade, shade_bg), grid: (gx, gy) })
    }

    /// The refined mesh, drawn like any other.
    pub fn mesh(&self) -> &GpuMesh {
        &self.mesh
    }

    /// Recompute the refined mesh for the cage points `cage` (as many as the cage the stencils
    /// were built for, all finite; anything else is refused and returns false).
    pub fn update(&self, device: &wgpu::Device, queue: &wgpu::Queue, cage: &[Vec3]) -> bool {
        if cage.len() != self.cage_points || cage.is_empty() || cage.iter().any(|p| !p.is_finite()) {
            return false;
        }
        let flat: Vec<f32> = cage.iter().flat_map(|p| p.to_array()).collect();
        queue.write_buffer(&self.cage, 0, bytemuck::cast_slice(&flat));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("subdivision") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("subdivision"), timestamp_writes: None });
            for (p, bg) in [&self.refine, &self.shade] {
                pass.set_pipeline(p);
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(self.grid.0, self.grid.1, 1);
            }
        }
        queue.submit([enc.finish()]);
        true
    }

    /// The vertex buffer read back (tests). Blocks until the GPU is done.
    pub fn read_vertices(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<MeshVertex>> {
        let size = (self.mesh.vertex_count * std::mem::size_of::<MeshVertex>()) as u64;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("subdivision readback"),
            size: size.max(4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("subdivision readback") });
        enc.copy_buffer_to_buffer(self.mesh.vertex_buffer(), 0, &buf, 0, size);
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let bytes = data.get(..size as usize)?;
        Some(bytemuck::pod_collect_to_vec(bytes))
    }
}

#[cfg(test)]
#[path = "subdiv_gpu_tests.rs"]
mod tests;
