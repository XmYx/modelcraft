//! The wgpu draw path. See the crate documentation.

use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::buffers::{LineVertex, MeshData, MeshVertex};
use crate::hair_gpu::HairDraw;
use crate::view_maps::{PackedMap, Slot};

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const SAMPLES: u32 = 4;

/// Largest viewport target (per side).
pub const MAX_TARGET: u32 = 8192;

/// A mesh on the GPU. `vertex_count` and the index count are what is drawn (read when the draw
/// is recorded, so a mesh may change them between frames); the buffers may hold more
/// (`vertex_capacity`, `index_capacity`), so a mesh that grows can be appended to in place.
pub struct GpuMesh {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    pub vertex_count: usize,
    vertex_capacity: usize,
    index_capacity: usize,
}

/// Room to leave for `n` items so a growing mesh does not need new buffers every few frames:
/// the next power of two at or above 1.5 · `n` (at least 64).
pub fn grown_capacity(n: usize) -> usize {
    n.saturating_add(n / 2).max(64).checked_next_power_of_two().unwrap_or(usize::MAX)
}

/// True when the items `first..first + len` lie inside a buffer of `capacity` items (and there
/// is something to write). Every partial write checks this first.
pub fn range_fits(first: usize, len: usize, capacity: usize) -> bool {
    len > 0 && first.checked_add(len).is_some_and(|end| end <= capacity)
}

/// Bytes for `items` items of `size` bytes, when the device can hold them in one buffer.
fn buffer_bytes(items: usize, size: usize, max: u64) -> Option<u64> {
    let bytes = u64::try_from(items.checked_mul(size)?).ok()?;
    (bytes <= max).then_some(bytes)
}

impl GpuMesh {
    pub fn new(device: &wgpu::Device, data: &MeshData) -> GpuMesh {
        GpuMesh::with_usage(device, data, wgpu::BufferUsages::empty())
    }

    /// A mesh whose vertices a compute pass may write and read back (GPU subdivision).
    pub fn new_writable(device: &wgpu::Device, data: &MeshData) -> GpuMesh {
        GpuMesh::with_usage(device, data, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC)
    }

    /// The vertex buffer (`MeshVertex` after `MeshVertex`).
    pub fn vertex_buffer(&self) -> &wgpu::Buffer {
        &self.vbuf
    }

    fn with_usage(device: &wgpu::Device, data: &MeshData, extra: wgpu::BufferUsages) -> GpuMesh {
        let verts: &[MeshVertex] = if data.vertices.is_empty() { &[PLACEHOLDER] } else { &data.vertices };
        let idx: &[u32] = if data.indices.is_empty() { &[0, 0, 0] } else { &data.indices };
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("modelcraft mesh vertices"),
            contents: bytemuck::cast_slice(verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | extra,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("modelcraft mesh indices"),
            contents: bytemuck::cast_slice(idx),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        });
        GpuMesh {
            vbuf,
            ibuf,
            index_count: u32::try_from(data.indices.len()).unwrap_or(0),
            vertex_count: data.vertices.len(),
            vertex_capacity: verts.len(),
            index_capacity: idx.len(),
        }
    }

    /// A mesh with room for at least `vertex_capacity` vertices and `index_capacity` indices
    /// (each also at least what `data` holds), drawing `data`. The spare room is filled with a
    /// copy of a harmless vertex and index 0, and both buffers can be rewritten in place
    /// ([`Self::update`], [`Self::update_indices`], [`Self::set_counts`]). None when a buffer
    /// would be larger than the device allows: the caller makes an exactly sized mesh instead.
    pub fn with_capacity(device: &wgpu::Device, data: &MeshData, vertex_capacity: usize, index_capacity: usize) -> Option<GpuMesh> {
        let vcap = vertex_capacity.max(data.vertices.len()).max(1);
        let icap = index_capacity.max(data.indices.len()).max(3);
        let max = device.limits().max_buffer_size;
        buffer_bytes(vcap, std::mem::size_of::<MeshVertex>(), max)?;
        buffer_bytes(icap, std::mem::size_of::<u32>(), max)?;
        let index_count = u32::try_from(data.indices.len()).ok()?;
        let mut verts = Vec::with_capacity(vcap);
        verts.extend_from_slice(&data.vertices);
        verts.resize(vcap, PLACEHOLDER);
        let mut idx = Vec::with_capacity(icap);
        idx.extend_from_slice(&data.indices);
        idx.resize(icap, 0u32);
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("modelcraft growable mesh vertices"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("modelcraft growable mesh indices"),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        });
        Some(GpuMesh { vbuf, ibuf, index_count, vertex_count: data.vertices.len(), vertex_capacity: vcap, index_capacity: icap })
    }

    /// Vertices the vertex buffer can hold.
    pub fn vertex_capacity(&self) -> usize {
        self.vertex_capacity
    }

    /// Indices the index buffer can hold.
    pub fn index_capacity(&self) -> usize {
        self.index_capacity
    }

    /// Indices drawn.
    pub fn index_count(&self) -> usize {
        self.index_count as usize
    }

    /// Overwrite vertices `first..first + verts.len()` (sculpt updates). Returns false, writing
    /// nothing, when the range is empty or does not fit the buffer.
    pub fn update(&self, queue: &wgpu::Queue, first: usize, verts: &[MeshVertex]) -> bool {
        if !range_fits(first, verts.len(), self.vertex_capacity) {
            return false;
        }
        let Some(offset) = first.checked_mul(std::mem::size_of::<MeshVertex>()).and_then(|o| u64::try_from(o).ok()) else { return false };
        queue.write_buffer(&self.vbuf, offset, bytemuck::cast_slice(verts));
        true
    }

    /// Overwrite indices `first..first + indices.len()`. Returns false, writing nothing, when the
    /// range is empty or does not fit the buffer, or when an index names a vertex past the vertex
    /// buffer (it would draw whatever lies there).
    pub fn update_indices(&self, queue: &wgpu::Queue, first: usize, indices: &[u32]) -> bool {
        if !range_fits(first, indices.len(), self.index_capacity) || !indices_fit(indices, self.vertex_capacity) {
            return false;
        }
        let Some(offset) = first.checked_mul(std::mem::size_of::<u32>()).and_then(|o| u64::try_from(o).ok()) else { return false };
        queue.write_buffer(&self.ibuf, offset, bytemuck::cast_slice(indices));
        true
    }

    /// Draw the first `vertices` vertices and `indices` indices from now on. Returns false,
    /// changing nothing, when either is beyond the capacity.
    pub fn set_counts(&mut self, vertices: usize, indices: usize) -> bool {
        let Ok(index_count) = u32::try_from(indices) else { return false };
        if vertices > self.vertex_capacity || indices > self.index_capacity {
            return false;
        }
        self.vertex_count = vertices;
        self.index_count = index_count;
        true
    }
}

/// True when every index names a vertex below `vertex_capacity`.
pub fn indices_fit(indices: &[u32], vertex_capacity: usize) -> bool {
    indices.iter().all(|i| usize::try_from(*i).is_ok_and(|i| i < vertex_capacity))
}

/// What fills a vertex buffer where there is no vertex yet.
const PLACEHOLDER: MeshVertex = MeshVertex { pos: [0.0; 3], normal: [0.0, 1.0, 0.0], mask: 0.0, patch: 0.0, uv: [0.0; 2], color: crate::buffers::WHITE };

/// Offscreen colour/depth target, resolved into `texture` for display.
pub struct Target {
    pub size: [u32; 2],
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl Target {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Target {
        let size = [size[0].clamp(1, MAX_TARGET), size[1].clamp(1, MAX_TARGET)];
        let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
        let tex = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let msaa = tex("modelcraft msaa", COLOR_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth = tex("modelcraft depth", DEPTH_FORMAT, SAMPLES, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let texture = tex(
            "modelcraft viewport",
            COLOR_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Target {
            size,
            msaa: msaa.create_view(&wgpu::TextureViewDescriptor::default()),
            depth: depth.create_view(&wgpu::TextureViewDescriptor::default()),
            texture,
            view,
        }
    }
}

/// The runs of equal neighbours in `keys`: every index is in exactly one range, in order.
pub fn runs<K: PartialEq>(keys: &[K]) -> Vec<std::ops::Range<u32>> {
    let mut out: Vec<std::ops::Range<u32>> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        let i = i as u32;
        match out.last_mut() {
            Some(run) if keys.get(run.start as usize).is_some_and(|first| first == k) => run.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// What two draws must share to go out in one call: the uploaded mesh and every map of the
/// texture set (a draw without a set samples the neutral texels, as a set with no maps does).
fn batch_key(d: &DrawItem<'_>) -> (usize, TextureSetKey) {
    (std::ptr::from_ref(d.mesh) as usize, d.texture.map_or_else(TextureSetKey::default, |t| t.key))
}

/// The instance ranges of `draws` that go out as one draw call: consecutive draws sharing the
/// same uploaded mesh and the same maps in every texture slot. Every draw is in exactly one
/// range, in order.
pub fn batches(draws: &[DrawItem<'_>]) -> Vec<std::ops::Range<u32>> {
    runs(&draws.iter().map(batch_key).collect::<Vec<_>>())
}

/// One mesh to draw.
pub struct DrawItem<'a> {
    pub mesh: &'a GpuMesh,
    pub model: Mat4,
    pub color: [f32; 4],
    pub selected: bool,
    pub show_mask: bool,
    pub patch_tint: bool,
    /// Draw a checker from the UVs instead of the colour (needs UVs on the mesh).
    pub uv_checker: bool,
    /// Roughness when the texture set has no roughness map (a map replaces it, as in the path
    /// tracer).
    pub roughness: f32,
    /// Metalness when the texture set has no metallic map.
    pub metallic: f32,
    /// Emitted radiance (linear colour × strength) when the texture set has no emission map.
    pub emission: [f32; 3],
    /// The material's maps (`None`: plain numbers): base colour multiplied into the colour,
    /// roughness, metallic, a tangent-space normal map and emission, sampled through the mesh's
    /// UVs. The studio look shades with them.
    pub texture: Option<&'a GpuTexture>,
}

fn new_texture(device: &wgpu::Device, width: u32, height: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewport texture"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// The texture format of a slot: sRGB for colours, plain for numbers and normals.
fn slot_format(slot: Slot) -> wgpu::TextureFormat {
    if slot.srgb() { wgpu::TextureFormat::Rgba8UnormSrgb } else { wgpu::TextureFormat::Rgba8Unorm }
}

/// The binding of a slot's texture in the texture set (binding 1 is the sampler).
fn slot_binding(slot: Slot) -> u32 {
    match slot {
        Slot::BaseColor => 0,
        Slot::Roughness => 2,
        Slot::Metallic => 3,
        Slot::Normal => 4,
        Slot::Emission => 5,
    }
}

/// Largest side of a viewport texture.
pub const MAX_TEXTURE_SIDE: u32 = 4096;

/// Tells texture sets apart for [`batches`]: the id of the map in each [`Slot`] (0: none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextureSetKey(pub [u64; 5]);

static NEXT_MAP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One map uploaded for one slot of a texture set ([`Renderer::map`]).
pub struct GpuMap {
    slot: Slot,
    view: wgpu::TextureView,
    scale: f32,
    id: u64,
}

impl GpuMap {
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// Never shared by two uploads.
    pub fn id(&self) -> u64 {
        self.id
    }
}

/// A draw's textures, sampled with the mesh's UVs (repeating): a map or the neutral texel in
/// every [`Slot`], bound together ([`Renderer::texture_set`]).
pub struct GpuTexture {
    bind: wgpu::BindGroup,
    key: TextureSetKey,
    /// Which slots hold a map, by [`Slot::index`].
    has: [bool; 5],
    /// The emission map's peak radiance.
    emission_scale: f32,
}

impl GpuTexture {
    pub fn key(&self) -> TextureSetKey {
        self.key
    }

    /// Whether the set has a map in `slot`.
    pub fn has(&self, slot: Slot) -> bool {
        self.has.get(slot.index()).copied().unwrap_or(false)
    }
}

pub struct Frame<'a> {
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub clear: [f32; 4],
    pub draws: Vec<DrawItem<'a>>,
    /// Line list in world space.
    pub lines: &'a [LineVertex],
    /// Triangle list in world space, alpha blended over the meshes (selected faces).
    pub overlay: &'a [LineVertex],
    /// Hair strands, drawn as depth-tested lines over the meshes.
    pub hair: Vec<HairDraw<'a>>,
}

/// How the viewport shades surfaces: the studio light on each object's own colour, or one of a
/// library of fixed looks for judging form (sculpting) whatever the materials are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Studio,
    Clay,
    Wax,
    Chrome,
    Toon,
    Normals,
}

impl Look {
    pub const ALL: [Look; 6] = [Look::Studio, Look::Clay, Look::Wax, Look::Chrome, Look::Toon, Look::Normals];

    /// The number the shader reads.
    fn index(self) -> f32 {
        match self {
            Look::Studio => 0.0,
            Look::Clay => 1.0,
            Look::Wax => 2.0,
            Look::Chrome => 3.0,
            Look::Toon => 4.0,
            Look::Normals => 5.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CameraU {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    /// x: the [`Look`].
    look: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DrawU {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    flags: [f32; 4],
    /// x: metalness, y: 1 when the set has a normal map.
    pbr: [f32; 4],
    /// rgb: emitted radiance (the emission map's scale when it has one).
    emission: [f32; 4],
}

/// A number in 0..=1 (anything else, NaN included, is clamped or 0).
fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// Largest emitted radiance a draw passes on.
const MAX_EMISSION: f32 = 1.0e4;

/// What the shader reads for one mesh draw: a map in a slot replaces the draw's number there.
fn draw_values(d: &DrawItem<'_>) -> DrawU {
    let has = |slot: Slot| d.texture.is_some_and(|t| t.has(slot));
    let emission = if has(Slot::Emission) {
        [d.texture.map_or(1.0, |t| t.emission_scale); 3]
    } else {
        d.emission.map(|e| if e.is_finite() { e.clamp(0.0, MAX_EMISSION) } else { 0.0 })
    };
    DrawU {
        model: d.model.to_cols_array_2d(),
        color: d.color,
        flags: [
            f32::from(u8::from(d.selected)),
            f32::from(u8::from(d.show_mask)),
            if d.uv_checker { 2.0 } else { f32::from(u8::from(d.patch_tint)) },
            if has(Slot::Roughness) { 1.0 } else { unit(d.roughness) },
        ],
        pbr: [if has(Slot::Metallic) { 1.0 } else { unit(d.metallic) }, f32::from(u8::from(has(Slot::Normal))), 0.0, 0.0],
        emission: [emission[0], emission[1], emission[2], 0.0],
    }
}

pub struct Renderer {
    mesh_pipe: wgpu::RenderPipeline,
    line_pipe: wgpu::RenderPipeline,
    overlay_pipe: wgpu::RenderPipeline,
    hair_pipe: wgpu::RenderPipeline,
    cam_buf: wgpu::Buffer,
    cam_bg: wgpu::BindGroup,
    draw_layout: wgpu::BindGroupLayout,
    draw_buf: wgpu::Buffer,
    draw_bg: wgpu::BindGroup,
    draw_stride: u64,
    draw_cap: u64,
    /// Every mesh draw's values, packed, read by instance index (see [`batches`]).
    instance_layout: wgpu::BindGroupLayout,
    instance_buf: wgpu::Buffer,
    instance_bg: wgpu::BindGroup,
    instance_cap: u64,
    /// Mesh draws the last frame left out because the device's storage binding could not hold them.
    dropped: u64,
    line_buf: Option<(wgpu::Buffer, u64)>,
    overlay_buf: Option<(wgpu::Buffer, u64)>,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The neutral texels a slot without a map samples (written on the first render): white
    /// (sRGB) and the flat normal.
    white_texture: wgpu::Texture,
    flat_texture: wgpu::Texture,
    white_view: wgpu::TextureView,
    flat_view: wgpu::TextureView,
    neutral_ready: bool,
    /// The set of a draw without maps.
    neutral: GpuTexture,
    look: Look,
}

fn uniform_layout(device: &wgpu::Device, dynamic: bool, label: &str) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None },
            count: None,
        }],
    })
}

impl Renderer {
    pub fn new(device: &wgpu::Device) -> Renderer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("modelcraft shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let cam_layout = uniform_layout(device, false, "camera layout");
        let draw_layout = uniform_layout(device, true, "draw layout");
        let instance_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("instance layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh layout"),
            bind_group_layouts: &[Some(&cam_layout), Some(&draw_layout)],
            immediate_size: 0,
        });
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        // A texture per slot (base colour, roughness, metallic, normal, emission) and one sampler.
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture layout"),
            entries: &[
                texture_entry(slot_binding(Slot::BaseColor)),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(slot_binding(Slot::Roughness)),
                texture_entry(slot_binding(Slot::Metallic)),
                texture_entry(slot_binding(Slot::Normal)),
                texture_entry(slot_binding(Slot::Emission)),
            ],
        });
        let textured_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("textured mesh pipeline layout"),
            bind_group_layouts: &[Some(&cam_layout), Some(&instance_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let line_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("line layout"),
            bind_group_layouts: &[Some(&cam_layout)],
            immediate_size: 0,
        });
        let depth = |write: bool| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let ms = wgpu::MultisampleState { count: SAMPLES, mask: !0, alpha_to_coverage_enabled: false };
        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32, 3 => Float32, 4 => Float32x2, 5 => Float32x4];
        let line_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let mesh_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh pipeline"),
            layout: Some(&textured_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<MeshVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &mesh_attrs,
                })],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(depth(true)),
            multisample: ms,
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mesh"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: COLOR_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let line_like = |label, topology, write| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&line_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_line"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<LineVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &line_attrs,
                    })],
                },
                primitive: wgpu::PrimitiveState { topology, cull_mode: None, ..Default::default() },
                depth_stencil: Some(depth(write)),
                multisample: ms,
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_line"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let line_pipe = line_like("line pipeline", wgpu::PrimitiveTopology::LineList, false);
        let overlay_pipe = line_like("overlay pipeline", wgpu::PrimitiveTopology::TriangleList, false);
        let hair_pipe = crate::hair_gpu::pipeline(device, &shader, &mesh_layout, depth(true), ms, COLOR_FORMAT);
        let cam_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: std::mem::size_of::<CameraU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cam_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera"),
            layout: &cam_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: cam_buf.as_entire_binding() }],
        });
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let draw_stride = (std::mem::size_of::<DrawU>() as u64).div_ceil(align) * align;
        let (draw_buf, draw_bg) = Self::draw_buffer(device, &draw_layout, draw_stride, 64);
        let (instance_buf, instance_bg) = Self::instance_buffer(device, &instance_layout, 64);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("texture sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let white_texture = new_texture(device, 1, 1, slot_format(Slot::BaseColor));
        let flat_texture = new_texture(device, 1, 1, slot_format(Slot::Normal));
        let white_view = white_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let flat_view = flat_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let neutral = GpuTexture {
            bind: Self::bind_set(device, &texture_layout, &sampler, Slot::ALL.map(|s| if s == Slot::Normal { &flat_view } else { &white_view })),
            key: TextureSetKey::default(),
            has: [false; 5],
            emission_scale: 1.0,
        };
        Renderer {
            mesh_pipe,
            line_pipe,
            overlay_pipe,
            hair_pipe,
            cam_buf,
            cam_bg,
            draw_layout,
            draw_buf,
            draw_bg,
            draw_stride,
            draw_cap: 64,
            instance_layout,
            instance_buf,
            instance_bg,
            instance_cap: 64,
            dropped: 0,
            line_buf: None,
            overlay_buf: None,
            texture_layout,
            sampler,
            white_texture,
            flat_texture,
            white_view,
            flat_view,
            neutral_ready: false,
            neutral,
            look: Look::Studio,
        }
    }

    /// A bind group of one view per slot (in [`Slot::ALL`] order) and the sampler.
    fn bind_set(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, views: [&wgpu::TextureView; 5]) -> wgpu::BindGroup {
        let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Slot::ALL
            .iter()
            .zip(views)
            .map(|(slot, view)| wgpu::BindGroupEntry { binding: slot_binding(*slot), resource: wgpu::BindingResource::TextureView(view) })
            .collect();
        entries.push(wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) });
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("texture set"), layout, entries: &entries })
    }

    /// Upload `map` for `slot` (RGBA8, the first row at `v = 0`: see [`crate::view_maps`]);
    /// `None` when its size is out of range, the bytes do not match it or its scale is not a
    /// positive number.
    pub fn map(&self, device: &wgpu::Device, queue: &wgpu::Queue, slot: Slot, map: &PackedMap) -> Option<GpuMap> {
        let (width, height) = (map.width, map.height);
        if width == 0 || height == 0 || width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
            return None;
        }
        let bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if map.texels.len() != bytes || !map.scale.is_finite() || map.scale <= 0.0 {
            return None;
        }
        let texture = new_texture(device, width, height, slot_format(slot));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &map.texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Some(GpuMap { slot, view, scale: map.scale.min(MAX_EMISSION), id: NEXT_MAP.fetch_add(1, std::sync::atomic::Ordering::Relaxed) })
    }

    /// A draw's texture set from the maps in `maps` (by [`Slot::index`]); an empty slot, or a map
    /// made for another slot, samples the neutral texel.
    pub fn texture_set(&self, device: &wgpu::Device, maps: [Option<&GpuMap>; 5]) -> GpuTexture {
        let fitting: [Option<&GpuMap>; 5] = std::array::from_fn(|i| maps.get(i).copied().flatten().filter(|m| m.slot.index() == i));
        let views: [&wgpu::TextureView; 5] = std::array::from_fn(|i| match fitting.get(i).copied().flatten() {
            Some(m) => &m.view,
            None if i == Slot::Normal.index() => &self.flat_view,
            None => &self.white_view,
        });
        GpuTexture {
            bind: Self::bind_set(device, &self.texture_layout, &self.sampler, views),
            key: TextureSetKey(fitting.map(|m| m.map_or(0, |m| m.id))),
            has: fitting.map(|m| m.is_some()),
            emission_scale: fitting.get(Slot::Emission.index()).copied().flatten().map_or(1.0, |m| m.scale),
        }
    }

    /// Upload an sRGB RGBA8 picture of `width` × `height` (the first row at `v = 0`) as a texture
    /// set with only a base colour; `None` when the size is out of range or the bytes do not
    /// match it.
    pub fn texture(&self, device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32, rgba: &[u8]) -> Option<GpuTexture> {
        let map = self.map(device, queue, Slot::BaseColor, &PackedMap { width, height, texels: rgba.to_vec(), scale: 1.0 })?;
        Some(self.texture_set(device, [Some(&map), None, None, None, None]))
    }

    fn draw_buffer(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, stride: u64, cap: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draws"),
            size: stride * cap,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draws"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<DrawU>() as u64),
                }),
            }],
        });
        (buf, bg)
    }

    /// Mesh draws the last frame left out because they did not fit the device's storage binding.
    pub fn dropped_draws(&self) -> u64 {
        self.dropped
    }

    fn instance_buffer(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, cap: u64) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: std::mem::size_of::<DrawU>() as u64 * cap.max(1),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("instances"),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 1, resource: buf.as_entire_binding() }],
        });
        (buf, bg)
    }

    fn upload_lines(device: &wgpu::Device, queue: &wgpu::Queue, slot: &mut Option<(wgpu::Buffer, u64)>, data: &[LineVertex]) {
        if data.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let need = bytes.len() as u64;
        if slot.as_ref().is_none_or(|(_, cap)| *cap < need) {
            let cap = need.next_power_of_two().max(4096);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lines"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            *slot = Some((buf, cap));
        }
        if let Some((buf, _)) = slot {
            queue.write_buffer(buf, 0, bytes);
        }
    }

    /// The look the next frames are shaded with.
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
    }

    /// Render a frame into `target` and submit it.
    pub fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: &Target, frame: &Frame<'_>) {
        if !self.neutral_ready {
            for (texture, texel) in [(&self.white_texture, Slot::BaseColor.neutral()), (&self.flat_texture, Slot::Normal.neutral())] {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    &texel,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
                    wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                );
            }
            self.neutral_ready = true;
        }
        let cam = CameraU { view_proj: frame.view_proj.to_cols_array_2d(), eye: frame.eye.extend(1.0).to_array(), look: [self.look.index(), 0.0, 0.0, 0.0] };
        queue.write_buffer(&self.cam_buf, 0, bytemuck::bytes_of(&cam));
        // As many draws as one storage binding of this device holds (a million clones need about
        // 96 MB, inside the 128 MB every adapter offers); the rest are left out and counted.
        let size = std::mem::size_of::<DrawU>() as u64;
        let limits = device.limits();
        let fit = (limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) / size).max(1);
        let meshes = (frame.draws.len() as u64).min(fit);
        self.dropped = frame.draws.len() as u64 - meshes;
        if meshes > self.instance_cap {
            self.instance_cap = meshes.next_power_of_two().min(fit);
            let (b, g) = Self::instance_buffer(device, &self.instance_layout, self.instance_cap);
            self.instance_buf = b;
            self.instance_bg = g;
        }
        if meshes > 0 {
            let packed: Vec<DrawU> = frame.draws.iter().take(meshes as usize).map(draw_values).collect();
            queue.write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&packed));
        }
        let n = frame.hair.len() as u64;
        if n > self.draw_cap {
            self.draw_cap = n.next_power_of_two();
            let (b, g) = Self::draw_buffer(device, &self.draw_layout, self.draw_stride, self.draw_cap);
            self.draw_buf = b;
            self.draw_bg = g;
        }
        if n > 0 {
            let mut bytes = vec![0u8; (self.draw_stride * n) as usize];
            let hair_uniforms =
                frame.hair.iter().map(|h| DrawU { model: h.model.to_cols_array_2d(), color: h.color, flags: [0.0; 4], pbr: [0.0; 4], emission: [0.0; 4] });
            for (i, u) in hair_uniforms.enumerate() {
                let at = i * self.draw_stride as usize;
                if let Some(slot) = bytes.get_mut(at..at + std::mem::size_of::<DrawU>()) {
                    slot.copy_from_slice(bytemuck::bytes_of(&u));
                }
            }
            queue.write_buffer(&self.draw_buf, 0, &bytes);
        }
        Self::upload_lines(device, queue, &mut self.line_buf, frame.lines);
        Self::upload_lines(device, queue, &mut self.overlay_buf, frame.overlay);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("modelcraft viewport") });
        {
            let [r, g, b, a] = frame.clear.map(f64::from);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.msaa,
                    depth_slice: None,
                    resolve_target: Some(&target.view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.cam_bg, &[]);
            pass.set_pipeline(&self.mesh_pipe);
            pass.set_bind_group(1, &self.instance_bg, &[]);
            // One draw call per run of draws sharing a mesh and a texture set (the clones of one
            // source): the shader reads each instance's matrix, colour and numbers by index.
            for run in batches(&frame.draws) {
                let run = run.start..run.end.min(meshes as u32);
                if run.is_empty() {
                    continue;
                }
                let Some(d) = frame.draws.get(run.start as usize) else { continue };
                if d.mesh.index_count == 0 {
                    continue;
                }
                pass.set_bind_group(2, &d.texture.unwrap_or(&self.neutral).bind, &[]);
                pass.set_vertex_buffer(0, d.mesh.vbuf.slice(..));
                pass.set_index_buffer(d.mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..d.mesh.index_count, 0, run);
            }
            if !frame.hair.is_empty() {
                pass.set_pipeline(&self.hair_pipe);
                for (i, h) in frame.hair.iter().enumerate() {
                    pass.set_bind_group(1, &self.draw_bg, &[(i as u64 * self.draw_stride) as u32]);
                    h.hair.draw(&mut pass, h.fraction);
                }
            }
            if let Some((buf, _)) = &self.overlay_buf
                && !frame.overlay.is_empty()
            {
                pass.set_pipeline(&self.overlay_pipe);
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..frame.overlay.len() as u32, 0..1);
            }
            if let Some((buf, _)) = &self.line_buf
                && !frame.lines.is_empty()
            {
                pass.set_pipeline(&self.line_pipe);
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..frame.lines.len() as u32, 0..1);
            }
        }
        queue.submit([enc.finish()]);
    }

    /// Read the target back as RGBA8 rows (screenshots, tests). Blocks until the GPU is done.
    pub fn readback(device: &wgpu::Device, queue: &wgpu::Queue, target: &Target) -> Option<Vec<u8>> {
        let [w, h] = target.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("readback") });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &target.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let s = (y * row) as usize;
            out.extend_from_slice(data.get(s..s + (w * 4) as usize)?);
        }
        Some(out)
    }
}

/// A headless device for tests, benchmarks and the CLI; `None` without a usable adapter.
pub fn headless() -> Option<(wgpu::Device, wgpu::Queue, String)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }),
    )
    .ok()?;
    let name = adapter.get_info().name;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    Some((device, queue, name))
}

/// One GPU device at a time in this crate's test binary. Every test that opens a device holds
/// this from before the device is made until after it is dropped: several devices made or dropped
/// at once from one process have crashed inside a vendor driver on a busy machine (a SIGSEGV that
/// kills the whole test binary). Do not remove it to speed the tests up.
#[cfg(test)]
pub(crate) fn test_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding it leaves it poisoned; the next one still takes its turn.
    TURN.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use modelcraft_mesh::{PolyMesh, Polygon};

    #[test]
    fn partial_writes_are_checked_against_the_capacity() {
        assert!(range_fits(0, 3, 3));
        assert!(range_fits(5, 5, 10));
        assert!(!range_fits(8, 3, 10), "past the end");
        assert!(!range_fits(0, 0, 10), "nothing to write");
        assert!(!range_fits(usize::MAX, 2, usize::MAX), "an overflowing range");
        assert_eq!(grown_capacity(0), 64);
        assert_eq!(grown_capacity(100), 256);
        assert!(grown_capacity(1000) >= 1500);
        assert_eq!(grown_capacity(usize::MAX), usize::MAX);
        assert_eq!(buffer_bytes(10, 4, 40), Some(40));
        assert_eq!(buffer_bytes(11, 4, 40), None, "larger than the device allows");
        assert_eq!(buffer_bytes(usize::MAX, 64, u64::MAX), None, "overflow");
    }

    #[test]
    fn indices_fit_only_below_the_vertex_capacity() {
        assert!(indices_fit(&[0, 1, 7], 8));
        assert!(!indices_fit(&[0, 8], 8));
        assert!(!indices_fit(&[u32::MAX], 8));
        assert!(indices_fit(&[], 0));
    }

    #[test]
    fn a_growable_mesh_refuses_writes_past_its_capacity_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let v = PLACEHOLDER;
        let data = MeshData { vertices: vec![v; 3], indices: vec![0, 1, 2] };
        let mut g = GpuMesh::with_capacity(&device, &data, 8, 12).unwrap();
        assert_eq!((g.vertex_count, g.index_count(), g.vertex_capacity(), g.index_capacity()), (3, 3, 8, 12));
        // Appending within the room works; anything past it is refused and changes nothing.
        assert!(g.update(&queue, 3, &[v; 5]));
        assert!(!g.update(&queue, 4, &[v; 5]));
        assert!(g.update_indices(&queue, 3, &[0, 2, 3, 3, 4, 5]));
        assert!(!g.update_indices(&queue, 10, &[0, 1, 2]));
        assert!(!g.update_indices(&queue, 0, &[]));
        assert!(!g.update_indices(&queue, 0, &[0, 1, 8]), "an index past the vertex buffer is refused");
        assert!(g.set_counts(6, 9));
        assert_eq!((g.vertex_count, g.index_count()), (6, 9));
        assert!(!g.set_counts(9, 9));
        assert!(!g.set_counts(6, 13));
        assert_eq!((g.vertex_count, g.index_count()), (6, 9));
        // More than the device can hold in one buffer: no mesh, so the caller falls back.
        let too_many = usize::try_from(device.limits().max_buffer_size).unwrap_or(usize::MAX);
        assert!(GpuMesh::with_capacity(&device, &data, too_many, 12).is_none());
        // An exactly sized mesh can have its indices rewritten too, within its size.
        let exact = GpuMesh::new(&device, &data);
        assert_eq!((exact.vertex_capacity(), exact.index_capacity()), (3, 3));
        assert!(exact.update_indices(&queue, 0, &[2, 1, 0]));
        assert!(!exact.update(&queue, 1, &[v; 3]));
    }

    #[test]
    fn every_look_shades_the_quad_its_own_way_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        let mesh = GpuMesh::new(&device, &crate::buffers::mesh_data(&m));
        let target = Target::new(&device, [32, 32]);
        let mut r = Renderer::new(&device);
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let mut centres = Vec::new();
        for look in Look::ALL {
            r.set_look(look);
            let frame = Frame {
                view_proj: cam.view_proj(1.0),
                eye: cam.eye(),
                clear: [0.0, 0.0, 0.0, 1.0],
                draws: vec![DrawItem {
                    mesh: &mesh,
                    model: Mat4::IDENTITY,
                    color: [0.8, 0.8, 0.8, 1.0],
                    selected: false,
                    show_mask: false,
                    patch_tint: false,
                    uv_checker: false,
                    roughness: 0.5,
                    metallic: 0.0,
                    emission: [0.0; 3],
                    texture: None,
                }],
                lines: &[],
                overlay: &[],
                hair: Vec::new(),
            };
            r.render(&device, &queue, &target, &frame);
            let px = Renderer::readback(&device, &queue, &target).unwrap();
            let c = (16 * 32 + 16) * 4;
            centres.push([px[c], px[c + 1], px[c + 2]]);
        }
        for a in 0..centres.len() {
            for b in a + 1..centres.len() {
                assert_ne!(centres[a], centres[b], "{:?} and {:?} look the same", Look::ALL[a], Look::ALL[b]);
            }
        }
        // The normals look shows the quad's normal (+Z) as blue.
        let n = centres[5];
        assert!(n[2] > n[0] && n[2] > n[1], "{n:?}");
    }

    #[test]
    fn clones_of_one_mesh_go_out_in_one_draw_each_in_its_own_place_and_colour() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let quad = |s: f32| {
            PolyMesh::build(
                vec![Vec3::new(-s, -s, 0.0), Vec3::new(s, -s, 0.0), Vec3::new(s, s, 0.0), Vec3::new(-s, s, 0.0)],
                vec![Polygon::new(vec![0, 1, 2, 3])],
            )
            .unwrap()
            .0
        };
        let mesh = GpuMesh::new(&device, &crate::buffers::mesh_data(&quad(0.4)));
        let other = GpuMesh::new(&device, &crate::buffers::mesh_data(&quad(0.2)));
        let item = |mesh: &'static GpuMesh, x: f32, color: [f32; 4]| DrawItem {
            mesh,
            model: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
            color,
            selected: false,
            show_mask: false,
            patch_tint: false,
            uv_checker: false,
            roughness: 0.5,
            metallic: 0.0,
            emission: [0.0; 3],
            texture: None,
        };
        let (mesh, other): (&'static GpuMesh, &'static GpuMesh) = (Box::leak(Box::new(mesh)), Box::leak(Box::new(other)));
        // Two clones of one mesh (red at the left, green at the right), then another mesh.
        let draws = vec![item(mesh, -0.5, [1.0, 0.0, 0.0, 1.0]), item(mesh, 0.5, [0.0, 1.0, 0.0, 1.0]), item(other, 0.0, [0.0, 0.0, 1.0, 1.0])];
        assert_eq!(batches(&draws), vec![0..2, 2..3], "the two clones share one draw call");
        let target = Target::new(&device, [64, 32]);
        let mut r = Renderer::new(&device);
        r.set_look(Look::ALL[0]);
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let frame = Frame { view_proj: cam.view_proj(2.0), eye: cam.eye(), clear: [0.0, 0.0, 0.0, 1.0], draws, lines: &[], overlay: &[], hair: Vec::new() };
        r.render(&device, &queue, &target, &frame);
        let px = Renderer::readback(&device, &queue, &target).unwrap();
        // The pixel a world point lands on.
        let vp = cam.view_proj(2.0);
        let at = |x: f32| {
            let c = vp.project_point3(Vec3::new(x, 0.0, 0.0));
            let (px_x, px_y) = (((c.x * 0.5 + 0.5) * 64.0) as usize, ((0.5 - c.y * 0.5) * 32.0) as usize);
            let i = (px_y.min(31) * 64 + px_x.min(63)) * 4;
            [px[i], px[i + 1], px[i + 2]]
        };
        // The first clone (red) at x = -0.65, the second (green) at 0.65, the other mesh (blue)
        // at 0, drawn over both where they meet.
        let (l, m, rr) = (at(-0.65), at(0.0), at(0.65));
        assert!(l[0] > l[1] && l[0] > l[2], "left clone is red: {l:?}");
        assert!(rr[1] > rr[0] && rr[1] > rr[2], "right clone is green: {rr:?}");
        assert!(m[2] > m[0] && m[2] > m[1], "the other mesh is blue: {m:?}");
        // Runs follow the order: a mesh coming back after another starts a new run.
        let again = vec![item(mesh, 0.0, [1.0; 4]), item(other, 0.0, [1.0; 4]), item(mesh, 0.0, [1.0; 4])];
        assert_eq!(batches(&again), vec![0..1, 1..2, 2..3]);
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn a_texture_is_drawn_through_the_uvs_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let mut m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        m.set_uvs(&[glam::Vec2::new(0.0, 1.0), glam::Vec2::new(1.0, 1.0), glam::Vec2::new(1.0, 0.0), glam::Vec2::new(0.0, 0.0)]).unwrap();
        let mesh = GpuMesh::new(&device, &crate::buffers::mesh_data(&m));
        let target = Target::new(&device, [64, 64]);
        let mut r = Renderer::new(&device);
        // Left half red, right half green.
        let tex = r.texture(&device, &queue, 2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        assert!(r.texture(&device, &queue, 2, 1, &[0; 4]).is_none(), "the bytes must match the size");
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let frame = Frame {
            view_proj: cam.view_proj(1.0),
            eye: cam.eye(),
            clear: [0.0, 0.0, 0.0, 1.0],
            draws: vec![DrawItem {
                mesh: &mesh,
                model: Mat4::IDENTITY,
                color: [1.0; 4],
                selected: false,
                show_mask: false,
                patch_tint: false,
                uv_checker: false,
                roughness: 0.5,
                metallic: 0.0,
                emission: [0.0; 3],
                texture: Some(&tex),
            }],
            lines: &[],
            overlay: &[],
            hair: Vec::new(),
        };
        r.render(&device, &queue, &target, &frame);
        let px = Renderer::readback(&device, &queue, &target).unwrap();
        let at = |x: usize, y: usize| [px[(y * 64 + x) * 4], px[(y * 64 + x) * 4 + 1], px[(y * 64 + x) * 4 + 2]];
        let (left, right) = (at(24, 32), at(40, 32));
        assert!(left[0] > left[1] + 40, "left is red: {left:?}");
        assert!(right[1] > right[0] + 40, "right is green: {right:?}");
    }

    #[test]
    fn renders_a_quad_when_a_gpu_is_present() {
        // CI machines without an adapter skip the GPU half (the CPU data path is tested in buffers).
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        let mesh = GpuMesh::new(&device, &crate::buffers::mesh_data(&m));
        let target = Target::new(&device, [64, 64]);
        let mut r = Renderer::new(&device);
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let frame = Frame {
            view_proj: cam.view_proj(1.0),
            eye: cam.eye(),
            clear: [0.0, 0.0, 0.0, 1.0],
            draws: vec![DrawItem {
                mesh: &mesh,
                model: Mat4::IDENTITY,
                color: [0.8, 0.8, 0.8, 1.0],
                selected: false,
                show_mask: false,
                patch_tint: false,
                uv_checker: false,
                roughness: 0.5,
                metallic: 0.0,
                emission: [0.0; 3],
                texture: None,
            }],
            lines: &[],
            overlay: &[],
            hair: Vec::new(),
        };
        r.render(&device, &queue, &target, &frame);
        let px = Renderer::readback(&device, &queue, &target).unwrap();
        let centre = (32 * 64 + 32) * 4;
        assert!(px[centre] > 40, "centre pixel is background");
        assert_eq!(px[0], 0, "corner should be background");
    }

    #[test]
    fn a_uv_checker_draws_two_tones_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let mut m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        m.set_uvs(&[glam::Vec2::new(0.0, 1.0), glam::Vec2::new(1.0, 1.0), glam::Vec2::new(1.0, 0.0), glam::Vec2::new(0.0, 0.0)]).unwrap();
        let mesh = GpuMesh::new(&device, &crate::buffers::mesh_data(&m));
        let target = Target::new(&device, [128, 128]);
        let mut r = Renderer::new(&device);
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let mut shoot = |checker: bool| {
            let frame = Frame {
                view_proj: cam.view_proj(1.0),
                eye: cam.eye(),
                clear: [0.0, 0.0, 0.0, 1.0],
                draws: vec![DrawItem {
                    mesh: &mesh,
                    model: Mat4::IDENTITY,
                    color: [0.8, 0.8, 0.8, 1.0],
                    selected: false,
                    show_mask: false,
                    patch_tint: false,
                    uv_checker: checker,
                    roughness: 0.5,
                    metallic: 0.0,
                    emission: [0.0; 3],
                    texture: None,
                }],
                lines: &[],
                overlay: &[],
                hair: Vec::new(),
            };
            r.render(&device, &queue, &target, &frame);
            Renderer::readback(&device, &queue, &target).unwrap()
        };
        let flat = shoot(false);
        let checked = shoot(true);
        // Sample a row through the quad: without the checker it is one tone, with it two.
        let row = |px: &[u8]| -> Vec<u8> { (40..90).map(|x| px[(64 * 128 + x) * 4]).collect() };
        let spread = |v: &[u8]| v.iter().max().copied().unwrap_or(0) - v.iter().min().copied().unwrap_or(0);
        assert!(spread(&row(&flat)) < 25, "{:?}", row(&flat));
        assert!(spread(&row(&checked)) > 60, "{:?}", row(&checked));
    }

    #[test]
    fn draws_split_wherever_their_texture_sets_differ() {
        // No device needed: the keys batches() compares, as batch_key() makes them.
        let colour = TextureSetKey([1, 0, 0, 0, 0]);
        let colour_and_normal = TextureSetKey([1, 0, 0, 7, 0]);
        let colour_and_rough = TextureSetKey([1, 4, 0, 0, 0]);
        let none = TextureSetKey::default();
        let keys = [(10usize, colour), (10, colour), (10, colour_and_normal), (10, colour_and_rough), (10, none), (10, none), (20, none)];
        assert_eq!(runs(&keys), vec![0..2, 2..3, 3..4, 4..6, 6..7]);
        assert!(runs::<(usize, TextureSetKey)>(&[]).is_empty());
    }

    fn uv_quad(device: &wgpu::Device) -> GpuMesh {
        let mut m = PolyMesh::build(
            vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)],
            vec![Polygon::new(vec![0, 1, 2, 3])],
        )
        .unwrap()
        .0;
        m.set_uvs(&[glam::Vec2::new(0.0, 0.0), glam::Vec2::new(1.0, 0.0), glam::Vec2::new(1.0, 1.0), glam::Vec2::new(0.0, 1.0)]).unwrap();
        GpuMesh::new(device, &crate::buffers::mesh_data(&m))
    }

    fn one_texel(r: &Renderer, device: &wgpu::Device, queue: &wgpu::Queue, slot: Slot, texel: [u8; 4], scale: f32) -> GpuMap {
        r.map(device, queue, slot, &PackedMap { width: 1, height: 1, texels: texel.to_vec(), scale }).unwrap()
    }

    #[test]
    fn texture_sets_batch_by_their_maps_and_hostile_maps_are_refused_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let r = Renderer::new(&device);
        let mesh = uv_quad(&device);
        let base = one_texel(&r, &device, &queue, Slot::BaseColor, [255, 0, 0, 255], 1.0);
        let rough = one_texel(&r, &device, &queue, Slot::Roughness, [0; 4], 1.0);
        assert_ne!(base.id(), rough.id());
        let a = r.texture_set(&device, [Some(&base), None, None, None, None]);
        let same = r.texture_set(&device, [Some(&base), None, None, None, None]);
        let more = r.texture_set(&device, [Some(&base), Some(&rough), None, None, None]);
        // A map given for another slot is left out.
        let misplaced = r.texture_set(&device, [Some(&rough), None, None, None, None]);
        assert_eq!(a.key(), same.key());
        assert_ne!(a.key(), more.key());
        assert_eq!(misplaced.key(), TextureSetKey::default());
        assert!(more.has(Slot::Roughness) && !a.has(Slot::Roughness) && !misplaced.has(Slot::BaseColor));
        let leak = |t: GpuTexture| -> &'static GpuTexture { Box::leak(Box::new(t)) };
        let (a, same, more, misplaced) = (leak(a), leak(same), leak(more), leak(misplaced));
        let mesh: &'static GpuMesh = Box::leak(Box::new(mesh));
        let on = |texture: Option<&'static GpuTexture>| DrawItem {
            mesh,
            model: Mat4::IDENTITY,
            color: [1.0; 4],
            selected: false,
            show_mask: false,
            patch_tint: false,
            uv_checker: false,
            roughness: 0.5,
            metallic: 0.0,
            emission: [0.0; 3],
            texture,
        };
        let draws = vec![on(Some(a)), on(Some(same)), on(Some(more)), on(None), on(Some(misplaced))];
        assert_eq!(batches(&draws), vec![0..2, 2..3, 3..5], "equal sets share a call; a set with another map does not");
        // Hostile maps: wrong byte count, empty, too large, a scale that is not a positive number.
        let map =
            |w: u32, h: u32, n: usize, scale: f32| r.map(&device, &queue, Slot::Emission, &PackedMap { width: w, height: h, texels: vec![255; n], scale });
        assert!(map(2, 2, 15, 1.0).is_none());
        assert!(map(0, 1, 0, 1.0).is_none());
        assert!(map(MAX_TEXTURE_SIDE + 1, 1, 0, 1.0).is_none());
        assert!(map(1, 1, 4, f32::NAN).is_none());
        assert!(map(1, 1, 4, 0.0).is_none());
        assert!(map(1, 1, 4, 2.0).is_some());
    }

    #[test]
    fn roughness_normal_and_emission_maps_change_the_studio_pixels_when_a_gpu_is_present() {
        let _turn = crate::gpu::test_turn();
        let Some((device, queue, _)) = headless() else { return };
        let mesh = uv_quad(&device);
        let target = Target::new(&device, [64, 64]);
        let mut r = Renderer::new(&device);
        r.set_look(Look::Studio);
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 3.0, ..Default::default() };
        let shoot = |r: &mut Renderer, metallic: f32, texture: Option<&GpuTexture>| {
            let frame = Frame {
                view_proj: cam.view_proj(1.0),
                eye: cam.eye(),
                clear: [0.0, 0.0, 0.0, 1.0],
                draws: vec![DrawItem {
                    mesh: &mesh,
                    model: Mat4::IDENTITY,
                    color: [0.8, 0.8, 0.8, 1.0],
                    selected: false,
                    show_mask: false,
                    patch_tint: false,
                    uv_checker: false,
                    roughness: 1.0,
                    metallic,
                    emission: [0.0; 3],
                    texture,
                }],
                lines: &[],
                overlay: &[],
                hair: Vec::new(),
            };
            r.render(&device, &queue, &target, &frame);
            let px = Renderer::readback(&device, &queue, &target).unwrap();
            let c = (32 * 64 + 32) * 4;
            [px[c], px[c + 1], px[c + 2]]
        };
        let diff = |a: [u8; 3], b: [u8; 3]| a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        // Roughness: a smooth map (green 0) replaces the draw's roughness of 1, so the metal
        // mirrors its surround more brightly.
        let smooth = one_texel(&r, &device, &queue, Slot::Roughness, [0, 0, 0, 255], 1.0);
        let smooth = r.texture_set(&device, [None, Some(&smooth), None, None, None]);
        let (rough_plain, rough_mapped) = (shoot(&mut r, 1.0, None), shoot(&mut r, 1.0, Some(&smooth)));
        assert!(rough_mapped[0] > rough_plain[0] + 15, "a smooth map brightens the metal: {rough_plain:?} -> {rough_mapped:?}");
        // Normal: a map tilting the normal along the tangent changes the diffuse light.
        let tilt = one_texel(&r, &device, &queue, Slot::Normal, [255, 128, 128, 255], 1.0);
        let tilt = r.texture_set(&device, [None, None, None, Some(&tilt), None]);
        let (flat, tilted) = (shoot(&mut r, 0.0, None), shoot(&mut r, 0.0, Some(&tilt)));
        assert!(diff(flat, tilted) > 20, "a normal map changes the shading: {flat:?} -> {tilted:?}");
        // A flat normal map leaves it as it was.
        let level = one_texel(&r, &device, &queue, Slot::Normal, [128, 128, 255, 255], 1.0);
        let level = r.texture_set(&device, [None, None, None, Some(&level), None]);
        assert!(diff(flat, shoot(&mut r, 0.0, Some(&level))) <= 3);
        // Emission: a red map glows over the grey.
        let glow = one_texel(&r, &device, &queue, Slot::Emission, [255, 0, 0, 255], 1.0);
        let glow = r.texture_set(&device, [None, None, None, None, Some(&glow)]);
        let glowing = shoot(&mut r, 0.0, Some(&glow));
        assert!(glowing[0] > flat[0] + 40 && glowing[0] > glowing[2] + 40, "an emission map glows red: {flat:?} -> {glowing:?}");
    }
}
