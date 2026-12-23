//! The Craft render engine on a GPU.
//!
//! [`GpuRenderer`] runs the path tracer of `craft-render-core` as a wgpu compute pipeline: the
//! same BVH bytes, the same sample sequence, the same surface model and estimator, so its images
//! converge to the CPU reference (the tests compare them).
//!
//! It follows RFC-0022 (the shared GPU layer) ahead of the shared `craft-gpu` crates:
//! - capabilities ([`Caps`]) are read from the *created device*, never from the adapter;
//! - no adapter is a defined answer: [`GpuContext::new`] returns `None` and callers use the CPU
//!   renderer;
//! - a scene that does not fit the device's limits is an error ([`GpuError::TooLarge`]), and
//!   validation or device errors come back as [`GpuError::Device`]; nothing here panics.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(not(feature = "hw-ray-query"), forbid(unsafe_code))]
#![cfg_attr(feature = "hw-ray-query", deny(unsafe_code))]

#[cfg(feature = "hw-ray-query")]
mod hw;

/// Whether this build can use hardware ray queries (the `hw-ray-query` feature).
pub const HARDWARE_RAYS_BUILT: bool = cfg!(feature = "hw-ray-query");

use bytemuck::{Pod, Zeroable};
use craft_render_core::bsdf::AlbedoTable;
use craft_render_core::integrator::{MAX_DEPTH, Strategy};
use craft_render_core::medium::{Field, Grid};
use craft_render_core::render::{MAX_SAMPLES, RenderSettings};
use craft_render_core::sampling::{AdaptiveSampling, Tile};
use craft_render_core::scene::Light;
use craft_render_core::spectrum;
use craft_render_core::{Film, Scene};
use std::sync::Arc;
use wgpu::util::DeviceExt;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("the scene needs a {what} of {needed} bytes; this GPU allows {allowed}")]
    TooLarge { what: &'static str, needed: u64, allowed: u64 },
    #[error("the image size {0}×{1} is not renderable")]
    BadImageSize(u32, u32),
    #[error("the GPU path does not render {0} yet; the CPU path does")]
    Unsupported(&'static str),
    #[error("GPU error: {0}")]
    Device(String),
}

/// What the created device can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caps {
    pub adapter: String,
    pub backend: String,
    /// A software rasterizer (for example Mesa's lavapipe) rather than hardware.
    pub software: bool,
    pub max_buffer_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_compute_workgroups_per_dimension: u32,
    /// Storage buffers one shader stage may bind (the resampled direct light kernels need 10).
    pub max_storage_buffers: u32,
    /// The device was opened with ray queries ([`GpuContext::new_hardware`]).
    pub hardware_rays: bool,
    /// Most triangles one acceleration structure may hold (0 without ray queries).
    pub max_blas_primitives: u32,
}

/// Options of one render that are not part of the scene or the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuOptions {
    /// Trace through the GPU's ray-query hardware instead of the shader's own BVH traversal, when
    /// the build and the device have it and the scene suits it (no cut-outs, small enough). Off by
    /// default; anything that does not fit falls back to software without an error.
    pub hardware_rays: bool,
}

/// A device and queue with their capabilities.
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub caps: Caps,
}

impl GpuContext {
    /// A device that can run ray queries; always `None` unless this build has the `hw-ray-query` feature.
    #[cfg(not(feature = "hw-ray-query"))]
    pub fn new_hardware() -> Option<GpuContext> {
        None
    }

    /// Open the most capable adapter without a window. `None` when there is none (the caller
    /// renders on the CPU instead).
    pub fn new() -> Option<GpuContext> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        // Every adapter, best first: hardware before software (Mesa's lavapipe on CI runners is
        // still a real backend that compiles the shader and runs the kernel), and Vulkan, Metal
        // or DX12 before GL. The first one that opens a device wins: an adapter that is listed
        // but cannot open one (a GL context without a display, say) is passed over.
        let mut adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        let rank = |a: &wgpu::Adapter| {
            let info = a.get_info();
            let kind = match info.device_type {
                wgpu::DeviceType::DiscreteGpu => 0,
                wgpu::DeviceType::IntegratedGpu => 1,
                wgpu::DeviceType::VirtualGpu => 2,
                wgpu::DeviceType::Other => 3,
                wgpu::DeviceType::Cpu => 4,
            };
            (kind, u8::from(info.backend == wgpu::Backend::Gl))
        };
        adapters.sort_by_key(rank);
        for adapter in adapters {
            let info = adapter.get_info();
            let have = adapter.limits();
            // Ask for the adapter's buffer sizes (large scenes) on top of the portable defaults;
            // if that is refused, take the defaults.
            let wanted = wgpu::Limits {
                max_buffer_size: have.max_buffer_size,
                max_storage_buffer_binding_size: have.max_storage_buffer_binding_size,
                // Resampled direct lighting binds two more buffers than the portable eight.
                max_storage_buffers_per_shader_stage: have.max_storage_buffers_per_shader_stage.clamp(8, 12),
                ..wgpu::Limits::default()
            };
            let open = |limits: wgpu::Limits| {
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: Some("craft-render"),
                    required_limits: limits,
                    ..Default::default()
                }))
                .ok()
            };
            if let Some((device, queue)) = open(wanted).or_else(|| open(wgpu::Limits::default())) {
                return Some(GpuContext::from_device(device, queue, &info));
            }
            log::debug!("craft-render: {} ({:?}) is listed but did not open a device", info.name, info.backend);
        }
        None
    }

    /// Wrap a device the application already has (the viewport's, for example).
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue, info: &wgpu::AdapterInfo) -> GpuContext {
        let limits = device.limits();
        let caps = Caps {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            software: info.device_type == wgpu::DeviceType::Cpu,
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_compute_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            max_storage_buffers: limits.max_storage_buffers_per_shader_stage,
            hardware_rays: false,
            max_blas_primitives: 0,
        };
        GpuContext { device, queue, caps }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    cam_origin: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_forward: [f32; 4],
    /// The previous frame's camera, for the motion feature image.
    prev_origin: [f32; 4],
    prev_right: [f32; 4],
    prev_up: [f32; 4],
    prev_forward: [f32; 4],
    env: [f32; 4],
    size: [u32; 2],
    first_sample: u32,
    samples: u32,
    seed: u32,
    max_depth: u32,
    roulette_start: u32,
    light_count: u32,
    ortho: u32,
    node_count: u32,
    clamp_indirect: f32,
    strategy: u32,
    /// Index bits of the z-curve pixel order; 255 for independent pixels.
    z_bits: u32,
    light_tree: u32,
    positional: u32,
    positional_mass: f32,
    tree_nodes: u32,
    tree_paths: u32,
    env_w: u32,
    env_h: u32,
    env_pixels: u32,
    env_marginal: u32,
    env_conditional: u32,
    env_turn: f32,
    textures: u32,
    texture_count: u32,
    has_cutouts: u32,
    has_env: u32,
    restir_mode: u32,
    restir_candidates: u32,
    restir_neighbors: u32,
    restir_radius: f32,
    restir_history: f32,
    /// Most bounces by kind of scattering: diffuse, glossy, transmission.
    max_bounces_by_lobe: [u32; 3],
    /// Aperture blades (0: round), blade turn (radians), radial distortion, unused.
    lens: [f32; 4],
    /// The camera's white balance: the gain on every sample (rgb), unused.
    white_balance: [f32; 4],
    /// Hair: curve sets, where their table starts in `words`, unused (see hair.wgsl).
    hair: [u32; 4],
    /// Media: how many, where their table starts in `words`, where the black-body table starts
    /// in `blob` and its rows (see media.wgsl).
    media: [u32; 4],
    /// Object motion: x where the objects' to-previous matrices start in `blob` (three rows of
    /// four each), y how many objects have one (0: none moved).
    motion: [u32; 4],
    /// Motion blur: x where the moving triangles' tree starts in `words` (8 words a node), y its
    /// nodes (0: nothing moves), z keys per triangle, w where their keyed rows start in `blob`
    /// (six a key: corners, then corner normals).
    shutter: [u32; 4],
    /// x: the slot of the first moving triangle in `tris` and `attrs`, y: 1 when the camera moves.
    shutter_info: [u32; 4],
    /// The camera when the shutter closes (the main camera is the one when it opens).
    close_origin: [f32; 4],
    close_right: [f32; 4],
    close_up: [f32; 4],
    close_forward: [f32; 4],
    /// Number of this renderer's first sample, the samples a pixel takes before adaptive sampling
    /// may stop it, the bits of the noise threshold (0: off), unused.
    sampling: [u32; 4],
    /// The pixels the main kernel renders: left, top, width, height.
    tile: [u32; 4],
    /// Instanced geometry (see instances.wgsl): where the top tree's nodes start in `words`, its
    /// node count (0: no instances), where the mesh table starts in `words`, where the instances'
    /// rows start in `blob`.
    instancing: [u32; 4],
    /// Object visibility: x where the objects' `[flags, id]` pairs start in `words`, y how many
    /// objects have one (0: every object is seen by every ray and has its index plus one as ID),
    /// z 1 when some object casts no shadow, w unused.
    visibility: [u32; 4],
    /// Light linking and light groups: x where the per-light words start in `words` (link bit in
    /// the low byte, group in the next), y where the per-object link masks start, z how many
    /// objects have a mask (0: no linking), w how many light groups the film has.
    links: [u32; 4],
    /// The cel-shading style: bands (0: the physically based style), softness, shadow tone, rim.
    toon: [f32; 4],
    /// The cel-shading style's lights: where their rows start in `blob` (three each), how many,
    /// where the object centres start in `blob` (one row each), how many.
    toon_lights: [u32; 4],
}

// The uniform block is padded to 16 bytes in WGSL; keep both sides the same size.
const _: () = assert!(std::mem::size_of::<Params>().is_multiple_of(16));

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuTri {
    p0: [f32; 3],
    pad0: u32,
    e1: [f32; 3],
    pad1: u32,
    e2: [f32; 3],
    pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuAttr {
    n0: [f32; 3],
    material: u32,
    n1: [f32; 3],
    light: i32,
    n2: [f32; 3],
    /// The triangle's index in the scene.
    prim: u32,
    uv: [[f32; 2]; 3],
    pad: [f32; 2],
}

const FLAG_TRANSMISSIVE: u32 = 1;
const FLAG_CUTOUTS: u32 = 2;
/// The shading frame depends on the texture axes (normal map, bump map or anisotropy).
const FLAG_AXES: u32 = 4;

/// Per-object visibility flags as the kernel reads them (0: the default).
const VIS_NO_CAMERA: u32 = 1;
const VIS_NO_SECONDARY: u32 = 2;
const VIS_NO_SHADOWS: u32 = 4;
const VIS_MATTE: u32 = 8;

fn visibility_flags(v: craft_render_core::ObjectVisibility) -> u32 {
    let mut flags = 0;
    if !v.camera {
        flags |= VIS_NO_CAMERA;
    }
    if !v.secondary {
        flags |= VIS_NO_SECONDARY;
    }
    if !v.shadows {
        flags |= VIS_NO_SHADOWS;
    }
    if v.matte {
        flags |= VIS_MATTE;
    }
    flags
}

/// A sanitized [`craft_render_core::Material`] as the kernel reads it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuMaterial {
    base: [f32; 3],
    metalness: f32,
    specular_color: [f32; 3],
    roughness: f32,
    transmission_tint: [f32; 3],
    ior: f32,
    coat_color: [f32; 3],
    coat: f32,
    fuzz_color: [f32; 3],
    fuzz: f32,
    absorption: [f32; 3],
    specular_weight: f32,
    base_color: [f32; 3],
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
    /// Base colour, roughness, metalness, normal, opacity and bump textures (−1: none).
    textures: [i32; 6],
    /// Where the medium inside starts in `blob`, for subsurface walks (−1: none): scattering and
    /// the weight, then extinction and the anisotropy.
    subsurface: i32,
    /// How the colour, roughness, metalness and opacity maps are read: [`MAP_TRIPLANAR`] and
    /// [`MAP_FULL_SIZE`].
    map_flags: u32,
    /// World units per repeat of a triplanar map.
    map_scale: f32,
    /// Exponent on `|n|` of the triplanar blend.
    map_sharpness: f32,
    pad: [u32; 2],
}

/// [`GpuMaterial::map_flags`]: the maps are projected along the world axes.
const MAP_TRIPLANAR: u32 = 1;
/// [`GpuMaterial::map_flags`]: the maps are read at full size (bilinear), never from mip levels.
const MAP_FULL_SIZE: u32 = 2;

impl GpuMaterial {
    fn new(m: &craft_render_core::Material, texture_count: usize) -> GpuMaterial {
        // A texture the scene does not have is no texture, as on the CPU.
        let tex = |id: Option<u32>| id.filter(|t| (*t as usize) < texture_count).map_or(-1, |t| t as i32);
        let textures =
            [tex(m.base_color_texture), tex(m.roughness_texture), tex(m.metalness_texture), tex(m.normal_texture), tex(m.opacity_texture), tex(m.bump_texture)];
        let mut flags = 0;
        if m.is_transmissive() {
            flags |= FLAG_TRANSMISSIVE;
        }
        if m.has_cutouts() {
            flags |= FLAG_CUTOUTS;
        }
        if m.normal_texture.is_some() || m.bump_texture.is_some() || m.specular_roughness_anisotropy > 0.0 {
            flags |= FLAG_AXES;
        }
        GpuMaterial {
            base: (m.base_color * m.base_weight).to_array(),
            metalness: m.base_metalness,
            specular_color: m.specular_color.to_array(),
            roughness: m.specular_roughness,
            transmission_tint: if m.transmission_depth > 0.0 { [1.0; 3] } else { m.transmission_color.to_array() },
            ior: m.specular_ior,
            coat_color: m.coat_color.to_array(),
            coat: m.coat_weight,
            fuzz_color: m.fuzz_color.to_array(),
            fuzz: m.fuzz_weight,
            absorption: glam::Vec3::from(m.absorption()).to_array(),
            specular_weight: m.specular_weight,
            base_color: m.base_color.to_array(),
            opacity: m.geometry_opacity,
            diffuse_roughness: m.base_diffuse_roughness,
            anisotropy: m.specular_roughness_anisotropy,
            transmission: m.transmission_weight,
            coat_roughness: m.coat_roughness,
            coat_ior: m.coat_ior,
            fuzz_roughness: m.fuzz_roughness,
            thin_film: m.thin_film_weight,
            thin_film_thickness: m.thin_film_thickness,
            thin_film_ior: m.thin_film_ior,
            normal_scale: m.normal_scale,
            bump_scale: m.bump_scale,
            flags,
            textures,
            subsurface: -1,
            map_flags: map_flags(&m.map_sampling),
            map_scale: m.map_sampling.triplanar_scale,
            map_sharpness: m.map_sampling.triplanar_sharpness,
            pad: [0; 2],
        }
    }
}

/// The [`GpuMaterial::map_flags`] of a material's map settings.
fn map_flags(s: &craft_render_core::material::MapSampling) -> u32 {
    use craft_render_core::material::{MapFilter, MapProjection};
    let mut flags = 0;
    if s.projection == MapProjection::Triplanar {
        flags |= MAP_TRIPLANAR;
    }
    if s.filter == MapFilter::Bilinear {
        flags |= MAP_FULL_SIZE;
    }
    flags
}

/// What one pixel accumulates on the GPU: radiance and samples, base colour and depth, normal and
/// squared luminance, motion with the alpha sum and the bits of sample 0's object ID, the radiance
/// of the odd samples.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuPixel {
    radiance: [f32; 4],
    albedo: [f32; 4],
    normal: [f32; 4],
    motion: [f32; 4],
    odd: [f32; 4],
    diffuse: [f32; 4],
    specular: [f32; 4],
    emission: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLight {
    p0: [f32; 3],
    kind: u32,
    e1: [f32; 3],
    cdf: f32,
    e2: [f32; 3],
    area: f32,
    radiance: [f32; 3],
    pmf: f32,
}

const KIND_TRI: u32 = 0;
const KIND_TRI_TWO_SIDED: u32 = 1;
const KIND_POINT: u32 = 2;
const KIND_DIRECTIONAL: u32 = 3;
const KIND_ENVIRONMENT: u32 = 4;
const KIND_SPOT: u32 = 5;
const KIND_SUN: u32 = 6;

/// Samples per pixel times pixels one dispatch may cover, so a single submission stays short
/// enough for the driver's watchdog and for the interface to stay responsive.
const WORK_PER_DISPATCH: u64 = 1 << 26;
/// How long one dispatch should take. Drivers stop a dispatch that runs for seconds and lose the
/// device with it, and thick smoke or a dense scene takes hundreds of times longer per sample than
/// an empty one, so a render starts small and sizes each dispatch by the time the last one took.
const DISPATCH_SECONDS: f32 = 0.3;
/// Workgroups (8 by 8 pixels) a dispatch covers at least, and in a render's first one. A dispatch
/// lasts as long as its longest path however few pixels it has, so smaller ones only waste the GPU.
const LEAST_GROUPS: u32 = 128;
/// How long to wait for one submission before the GPU counts as lost.
const LOST_AFTER: std::time::Duration = std::time::Duration::from_secs(120);

/// Workgroups for the next dispatch, after one of `done` workgroups took `seconds`. It grows slowly
/// (the next part of the picture may be far heavier) and shrinks at once.
fn next_groups(groups: u32, done: u32, seconds: f32) -> u32 {
    if seconds > DISPATCH_SECONDS {
        ((done as f32 * DISPATCH_SECONDS / seconds) as u32).clamp(LEAST_GROUPS.min(groups), groups)
    } else if seconds < DISPATCH_SECONDS * 0.5 && done >= groups / 2 {
        groups.saturating_mul(2).min(1 << 20)
    } else {
        groups
    }
}

/// Samples per dispatch for the next batch, after one of `batch` samples whose slowest dispatch
/// took `slowest` seconds. It only grows once a dispatch covers the whole picture (`whole`).
fn next_batch(batch: u32, slowest: f32, whole: bool) -> u32 {
    if slowest > DISPATCH_SECONDS {
        ((batch as f32 * DISPATCH_SECONDS / slowest) as u32).clamp(1, batch)
    } else if whole && slowest < DISPATCH_SECONDS * 0.4 {
        batch.saturating_mul(2).min(64)
    } else {
        batch
    }
}

/// Wait for everything submitted so far. A GPU that stopped answering is an error, not a wait
/// without end.
pub(crate) fn wait_for(ctx: &GpuContext) -> Result<(), GpuError> {
    ctx.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(LOST_AFTER) }).map(|_| ()).map_err(|e| match e {
        wgpu::PollError::Timeout => {
            GpuError::Device(format!("the GPU did not answer for {} seconds; the driver may have stopped the render", LOST_AFTER.as_secs()))
        }
        e => GpuError::Device(e.to_string()),
    })
}

/// The kernels of resampled direct lighting, which run one sample at a time.
struct RestirKernels {
    initial: wgpu::ComputePipeline,
    temporal: wgpu::ComputePipeline,
    spatial: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
}

/// What runs a sample: the one kernel that renders it whole, or the stages of resampled lighting.
enum Kernels {
    Plain(wgpu::ComputePipeline),
    Restir(RestirKernels),
}

/// A progressive render on the GPU. Create one per scene and image size.
pub struct GpuRenderer {
    kernels: Kernels,
    bind_group: wgpu::BindGroup,
    params_buf: wgpu::Buffer,
    accum: wgpu::Buffer,
    params: Params,
    samples: u32,
    /// Number of the first sample this renderer draws.
    sample_offset: u32,
    /// Adaptive sampling as this render applies it.
    adaptive: AdaptiveSampling,
    /// Workgroups the next dispatch covers (see [`LEAST_GROUPS`]), and samples of each pixel in it.
    groups: u32,
    batch: u32,
    hardware: bool,
    /// The scene's light groups, whose images follow the pixels in `accum`.
    group_names: Vec<String>,
    /// Keeps the acceleration structures of the hardware path alive.
    _accel: Option<Box<dyn std::any::Any + Send>>,
}

fn storage<T: Pod>(ctx: &GpuContext, label: &'static str, data: &[T], fallback: T) -> Result<wgpu::Buffer, GpuError> {
    let one = [fallback];
    let data = if data.is_empty() { &one[..] } else { data };
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let needed = bytes.len() as u64;
    let allowed = ctx.caps.max_storage_buffer_binding_size.min(ctx.caps.max_buffer_size);
    if needed > allowed {
        return Err(GpuError::TooLarge { what: label, needed, allowed });
    }
    Ok(ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: bytes, usage: wgpu::BufferUsages::STORAGE }))
}

/// Words per medium in the media table (see media.wgsl).
const MEDIUM_WORDS: usize = 13;
/// Words of a medium's detail settings (see media.wgsl).
const DETAIL_WORDS: usize = 12;

/// A field as two words: its kind (0: the same everywhere, 1: a grid, 2: none) and its value's
/// bits or where its grid starts in `words`.
fn field_words(field: Option<&Field>, words: &mut Vec<u32>, grids: &mut Vec<(Arc<Grid>, u32)>, fits: &Fits<'_>) -> Result<[u32; 2], GpuError> {
    let grid = match field {
        None => return Ok([2, 0]),
        Some(Field::Uniform(v)) => return Ok([0, v.to_bits()]),
        Some(Field::Grid(g)) => g,
    };
    // A grid that several fields share (a fire's density and its flame, say) is stored once.
    if let Some((_, at)) = grids.iter().find(|(g, _)| Arc::ptr_eq(g, grid)) {
        return Ok([1, *at]);
    }
    let parts = grid.parts();
    fits("media grids", words.len(), parts.top.len().saturating_add(parts.data.len()).saturating_add(8), 4)?;
    let at = words.len() as u32;
    let top_at = at + 8;
    let data_at = top_at + parts.top.len() as u32;
    words.extend(parts.dims);
    words.extend(parts.block_dims);
    words.extend([top_at, data_at]);
    words.extend_from_slice(parts.top);
    words.extend(parts.data.iter().map(|v| v.to_bits()));
    grids.push((grid.clone(), at));
    Ok([1, at])
}

type Fits<'a> = dyn Fn(&'static str, usize, usize, u64) -> Result<(), GpuError> + 'a;

/// Smoke, fog and fire: per medium six rows in `blob` (the world-to-box transform as three rows,
/// then absorption and anisotropy, scattering and black-body reference, emission and whether it
/// glows) and [`MEDIUM_WORDS`] words in a table in `words` (where its rows are, its majorant grid's
/// size and where its rates are, its density, flame and temperature fields, where its detail settings
/// are, and the object it stands for), each grid once,
/// and the black-body table. Returns where the table starts, where the black-body table starts in
/// `blob` and its rows.
fn pack_media(scene: &Scene, blob: &mut Vec<[f32; 4]>, words: &mut Vec<u32>, fits: &Fits<'_>) -> Result<(u32, u32, u32), GpuError> {
    if scene.media.is_empty() {
        return Ok((0, 0, 0));
    }
    fits("media", words.len(), scene.media.len().saturating_mul(MEDIUM_WORDS), 4)?;
    let table = words.len() as u32;
    words.resize(words.len() + scene.media.len() * MEDIUM_WORDS, 0);
    let mut grids: Vec<(Arc<Grid>, u32)> = Vec::new();
    for (k, volume) in scene.media.iter().enumerate() {
        let v = volume.parts();
        fits("media", blob.len(), 6, 16)?;
        let rows_at = blob.len() as u32;
        let (m, t) = (v.to_local.matrix3, v.to_local.translation);
        blob.push([m.x_axis.x, m.y_axis.x, m.z_axis.x, t.x]);
        blob.push([m.x_axis.y, m.y_axis.y, m.z_axis.y, t.y]);
        blob.push([m.x_axis.z, m.y_axis.z, m.z_axis.z, t.z]);
        blob.push([v.absorption.x, v.absorption.y, v.absorption.z, v.anisotropy]);
        blob.push([v.scattering.x, v.scattering.y, v.scattering.z, v.blackbody_reference]);
        blob.push([v.emission.x, v.emission.y, v.emission.z, f32::from(u8::from(v.emissive) * (1 + u8::from(v.sampled)))]);
        fits("media majorants", words.len(), v.rates.len(), 4)?;
        let rates_at = words.len() as u32;
        words.extend(v.rates.iter().map(|r| r.to_bits()));
        let density = field_words(Some(v.density), words, &mut grids, fits)?;
        let flame = field_words(Some(v.flame), words, &mut grids, fits)?;
        let temperature = field_words(v.temperature, words, &mut grids, fits)?;
        // The detail carved into the density: its settings, and where they start (0: none; the
        // table itself is never at 0 while there are media with rates before them).
        let mut detail_at = 0;
        if let Some(detail) = v.detail {
            fits("media detail", words.len(), DETAIL_WORDS, 4)?;
            detail_at = words.len() as u32;
            words.extend([detail.octaves, detail.seed]);
            words.extend(detail.cells.to_array().map(f32::to_bits));
            words.extend(detail.offset.to_array().map(f32::to_bits));
            words.extend([detail.amount, detail.roughness, detail.sharpness, detail.swirl].map(f32::to_bits));
        }
        let d = v.majorant_dims;
        let entry = [
            rows_at,
            d[0],
            d[1],
            d[2],
            rates_at,
            density[0],
            density[1],
            flame[0],
            flame[1],
            temperature[0],
            temperature[1],
            detail_at,
            v.object.unwrap_or(u32::MAX),
        ];
        if let Some(row) = words.get_mut(table as usize + k * MEDIUM_WORDS..table as usize + (k + 1) * MEDIUM_WORDS) {
            row.copy_from_slice(&entry);
        }
    }
    // The black-body table: a row with its range and step, then a row per temperature. A body that
    // gives no light has a very large negative logarithm rather than an infinite one.
    let rows = spectrum::blackbody_table();
    fits("black-body table", blob.len(), rows.len().saturating_add(1), 16)?;
    let at = blob.len() as u32;
    blob.push([spectrum::MIN_KELVIN, spectrum::MAX_KELVIN, spectrum::STEPS_PER_OCTAVE, rows.len() as f32]);
    blob.extend(rows.iter().map(|r| [r[0], r[1], r[2], if r[3].is_finite() { r[3] } else { -1e30 }]));
    Ok((table, at, rows.len() as u32))
}

/// Rows per instance in `blob` (see instances.wgsl).
const INSTANCE_ROWS: usize = 7;

/// Instanced geometry: each shared mesh's triangles appended to `tris` and `attrs` (in its tree's
/// leaf order, normals and uvs in its own space, no material, light or object), its tree's nodes
/// in `words` with a table of four words per mesh (where the nodes start, how many, its first
/// triangle, unused), the top tree's nodes in `words`, and per instance in the top tree's leaf
/// order seven rows in `blob`: to the world, to the mesh's space, then its mesh, material,
/// object and number as bits. Returns `Params::instancing`.
fn pack_instances(
    scene: &Scene,
    tris: &mut Vec<GpuTri>,
    attrs: &mut Vec<GpuAttr>,
    blob: &mut Vec<[f32; 4]>,
    words: &mut Vec<u32>,
    fits: &Fits<'_>,
) -> Result<[u32; 4], GpuError> {
    let two = &scene.instanced;
    if two.is_empty() {
        return Ok([0; 4]);
    }
    fits("instanced meshes", words.len(), two.meshes.len().saturating_mul(4), 4)?;
    let mesh_table = words.len() as u32;
    words.resize(words.len() + two.meshes.len() * 4, 0);
    for (k, bvh) in two.meshes.iter().enumerate() {
        let mesh = scene.shared.get(k);
        let nodes: &[u32] = bytemuck::cast_slice(&bvh.bvh.nodes);
        fits("instanced mesh trees", words.len(), nodes.len(), 4)?;
        let node_at = words.len() as u32;
        words.extend_from_slice(nodes);
        fits("triangles", tris.len(), bvh.tris.len(), std::mem::size_of::<GpuAttr>() as u64)?;
        let first = tris.len() as u32;
        tris.extend(bvh.tris.iter().map(|t| GpuTri { p0: t.p0.to_array(), pad0: 0, e1: t.e1.to_array(), pad1: 0, e2: t.e2.to_array(), pad2: 0 }));
        attrs.extend(bvh.bvh.prim_order.iter().map(|i| {
            // No normals: zero, and the kernel falls back to the face normal.
            let n = mesh.and_then(|m| m.normals.get(*i as usize)).copied().unwrap_or([glam::Vec3::ZERO; 3]);
            GpuAttr {
                n0: n[0].to_array(),
                material: 0,
                n1: n[1].to_array(),
                light: -1,
                n2: n[2].to_array(),
                prim: *i,
                uv: mesh.and_then(|m| m.uvs.get(*i as usize)).map_or([[0.0; 2]; 3], |t| t.map(|v| v.to_array())),
                pad: [0.0; 2],
            }
        }));
        if let Some(row) = words.get_mut(mesh_table as usize + k * 4..mesh_table as usize + k * 4 + 4) {
            row.copy_from_slice(&[node_at, bvh.bvh.nodes.len() as u32, first, 0]);
        }
    }
    let nodes: &[u32] = bytemuck::cast_slice(&two.tlas.nodes);
    fits("instance tree", words.len(), nodes.len(), 4)?;
    let tlas_at = words.len() as u32;
    words.extend_from_slice(nodes);
    fits("instances", blob.len(), two.tlas.prim_order.len().saturating_mul(INSTANCE_ROWS), 16)?;
    let rows_at = blob.len() as u32;
    for idx in &two.tlas.prim_order {
        let i = *idx as usize;
        match two.instances.get(i) {
            Some(inst) => {
                blob.extend(inst.to_world.rows);
                blob.extend(inst.to_local.rows);
                let (material, object) = (scene.inst_material.get(i).copied().unwrap_or(0), scene.inst_object.get(i).copied().unwrap_or(0));
                blob.push([inst.mesh, material, object, *idx].map(f32::from_bits));
            }
            // Never in a built scene; a zero transform keeps the rows in step and hits nothing.
            None => blob.extend([[0.0; 4]; INSTANCE_ROWS]),
        }
    }
    Ok([tlas_at, two.tlas.nodes.len() as u32, mesh_table, rows_at])
}

/// What answers the kernel's two ray queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Traversal {
    Binary,
    Wide,
    RayQuery,
}

/// The shader: the path tracer with one implementation of the ray queries.
/// Motion blur: the moving triangles' tree as eight words a node in `words` and their keys as six
/// rows each in `blob` (three corners, then three corner normals), in the tree's slot order.
/// Returns [`Params::shutter`].
fn pack_motion(scene: &Scene, blob: &mut Vec<[f32; 4]>, words: &mut Vec<u32>, fits: &Fits<'_>) -> Result<[u32; 4], GpuError> {
    let Some(m) = scene.motion.as_ref().filter(|m| !m.bvh.is_empty()) else { return Ok([0; 4]) };
    let keys = m.bvh.keys;
    fits("moving triangles' tree", words.len(), m.bvh.bvh.nodes.len().saturating_mul(8), 4)?;
    let nodes_at = words.len() as u32;
    for n in &m.bvh.bvh.nodes {
        words.extend(n.min.map(f32::to_bits));
        words.push(n.a);
        words.extend(n.max.map(f32::to_bits));
        words.push(n.count);
    }
    fits("moving triangles", blob.len(), m.bvh.corners.len().saturating_mul(6), 16)?;
    let rows_at = blob.len() as u32;
    for (slot, k) in m.bvh.bvh.prim_order.iter().enumerate() {
        for key in 0..keys {
            let c = m.bvh.corners.get(slot * keys + key).copied().unwrap_or_default();
            let n = m.normals.get(*k as usize * keys + key).copied().unwrap_or_default();
            blob.extend(c.map(|v| v.extend(0.0).to_array()));
            blob.extend(n.map(|v| [v.x, v.y, v.z, 0.0]));
        }
    }
    Ok([nodes_at, m.bvh.bvh.nodes.len() as u32, keys as u32, rows_at])
}

/// The features a scene uses, compiled into its kernel as WGSL constants. Each guard in the
/// shader is `FEATURE_X && <the runtime switch>`, so code for a feature the scene leaves off is
/// dead at compile time and the GPU's compiler does not reserve registers for it. One kernel
/// holding every feature ran scenes that use none of them 6 to 9 times slower
/// ([performance.md](../../../docs/performance.md)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct KernelFeatures {
    hair: bool,
    media: bool,
    instances: bool,
    motion: bool,
    toon: bool,
    subsurface: bool,
    /// Render tags: holdouts, objects hidden from the camera or from reflections, no shadows.
    visibility: bool,
    /// The media a ray keeps track of at once: as many as the scene has.
    media_slots: u32,
}

impl KernelFeatures {
    /// What the packed scene switches on: the same values the shader's runtime guards read.
    fn of(params: &Params, materials: &[GpuMaterial]) -> KernelFeatures {
        KernelFeatures {
            hair: params.hair[0] > 0,
            media: params.media[0] > 0,
            instances: params.instancing[1] != 0,
            motion: params.shutter[1] > 0 || params.shutter_info[1] != 0,
            toon: params.toon[0] > 0.0,
            subsurface: materials.iter().any(|m| m.subsurface >= 0),
            visibility: params.visibility[1] != 0,
            media_slots: params.media[0],
        }
    }

    /// Every feature on: one kernel for any scene (what tests compare against).
    #[cfg(test)]
    const ALL: KernelFeatures =
        KernelFeatures { hair: true, media: true, instances: true, motion: true, toon: true, subsurface: true, visibility: true, media_slots: 16 };

    fn constants(self) -> String {
        format!(
            "const FEATURE_HAIR: bool = {};\nconst FEATURE_MEDIA: bool = {};\nconst FEATURE_INSTANCES: bool = {};\nconst FEATURE_MOTION: bool = {};\nconst FEATURE_TOON: bool = {};\nconst FEATURE_SUBSURFACE: bool = {};\nconst FEATURE_VISIBILITY: bool = {};\nconst MEDIA_SLOTS: u32 = {}u;\n",
            self.hair,
            self.media,
            self.instances,
            self.motion,
            self.toon,
            self.subsurface,
            self.visibility,
            self.media_slots.clamp(1, 16)
        )
    }
}

fn shader_source(traversal: Traversal, features: KernelFeatures) -> String {
    let body = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        features.constants(),
        include_str!("pathtrace.wgsl"),
        include_str!("hair.wgsl"),
        include_str!("media.wgsl"),
        include_str!("instances.wgsl"),
        include_str!("toon.wgsl"),
    );
    match traversal {
        Traversal::Binary => format!("{body}\n{}", include_str!("bvh_binary.wgsl")),
        Traversal::Wide => format!("{body}\n{}", include_str!("bvh_wide.wgsl")),
        // The directive must come before every declaration. Hair fibres are traced in software
        // beside the hardware's triangles.
        Traversal::RayQuery => format!("enable wgpu_ray_query;\n{body}\n{}", include_str!("bvh_rayquery.wgsl")),
    }
}

#[cfg(feature = "hw-ray-query")]
type HardwareAccel = hw::Accel;
#[cfg(not(feature = "hw-ray-query"))]
type HardwareAccel = ();

/// What a renderer keeps so that the acceleration structures outlive its bind group.
fn keep_alive(hardware: Option<HardwareAccel>) -> Option<Box<dyn std::any::Any + Send>> {
    hardware.map(|a| Box::new(a) as Box<dyn std::any::Any + Send>)
}

fn scoped<T>(ctx: &GpuContext, f: impl FnOnce() -> T) -> Result<T, GpuError> {
    let scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let oom = ctx.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let out = f();
    let e1 = pollster::block_on(oom.pop());
    let e2 = pollster::block_on(scope.pop());
    match e1.or(e2) {
        Some(e) => Err(GpuError::Device(e.to_string())),
        None => Ok(out),
    }
}

impl GpuRenderer {
    /// Upload `scene` and prepare to render it at the size in `settings`.
    pub fn new(ctx: &GpuContext, scene: &Scene, settings: RenderSettings) -> Result<GpuRenderer, GpuError> {
        GpuRenderer::with_options(ctx, scene, settings, GpuOptions::default())
    }

    /// [`GpuRenderer::new`] with options.
    pub fn with_options(ctx: &GpuContext, scene: &Scene, settings: RenderSettings, options: GpuOptions) -> Result<GpuRenderer, GpuError> {
        let (w, h) = (settings.width, settings.height);
        // As on the CPU, a scene with hair or media uses the plain estimator whatever the settings
        // ask for: resampling, guiding and splitting do not trace fibres or media, nor at a moment
        // of the shutter (motion blur). The cel-shading style traces first surfaces only, with
        // the plain kernel.
        let toon = settings.integrator.toon.map(|t| t.sanitized());
        let no_hair = scene.curves.is_empty() && scene.media.is_empty() && !scene.has_motion() && toon.is_none();
        let restir = no_hair && settings.integrator.restir.active(&settings.integrator, w as usize * h as usize) && !scene.lights.is_empty();
        if (settings.integrator.guiding || settings.integrator.adaptive_splitting) && !restir && no_hair {
            return Err(GpuError::Unsupported("path guiding and adaptive splitting"));
        }
        if restir && ctx.caps.max_storage_buffers < 10 {
            return Err(GpuError::Unsupported("resampled direct lighting on a device with fewer than ten storage buffers per stage"));
        }
        let max_side = ctx.caps.max_compute_workgroups_per_dimension.saturating_mul(8).min(craft_render_core::render::MAX_IMAGE_SIDE);
        if w == 0 || h == 0 || w > max_side || h > max_side {
            return Err(GpuError::BadImageSize(w, h));
        }
        let order = &scene.accel.bvh.prim_order;
        let lights = &scene.lights;
        let emissive_count = lights.emissive.len();
        let mut tris: Vec<GpuTri> =
            scene.accel.tris.iter().map(|t| GpuTri { p0: t.p0.to_array(), pad0: 0, e1: t.e1.to_array(), pad1: 0, e2: t.e2.to_array(), pad2: 0 }).collect();
        // Moving triangles follow the still ones, in their own tree's slot order (motion blur).
        let first_moving = tris.len() as u32;
        let moving: Vec<u32> =
            scene.motion.as_ref().map_or(Vec::new(), |m| m.bvh.bvh.prim_order.iter().filter_map(|k| m.tris.get(*k as usize).copied()).collect());
        for i in &moving {
            let t = scene.positions.get(*i as usize).copied().unwrap_or([glam::Vec3::ZERO; 3]);
            tris.push(GpuTri { p0: t[0].to_array(), pad0: 0, e1: (t[1] - t[0]).to_array(), pad1: 0, e2: (t[2] - t[0]).to_array(), pad2: 0 });
        }
        let mut attrs: Vec<GpuAttr> = order
            .iter()
            .chain(&moving)
            .map(|i| {
                let n = scene.normals.get(*i as usize).copied().unwrap_or([glam::Vec3::Z; 3]);
                GpuAttr {
                    n0: n[0].to_array(),
                    material: scene.tri_material.get(*i as usize).copied().unwrap_or(0),
                    n1: n[1].to_array(),
                    light: lights.emissive_slot(*i).map_or(-1, |s| s as i32),
                    n2: n[2].to_array(),
                    prim: *i,
                    uv: scene.uvs.get(*i as usize).map_or([[0.0; 2]; 3], |t| t.map(|v| v.to_array())),
                    // The object the triangle belongs to, for object motion.
                    pad: [f32::from_bits(scene.tri_object.get(*i as usize).copied().unwrap_or(0)), 0.0],
                }
            })
            .collect();
        let mut materials: Vec<GpuMaterial> = scene.materials.iter().map(|m| GpuMaterial::new(m, scene.textures.len())).collect();
        let cdf = lights.selection_cdf();
        let mut entries: Vec<GpuLight> = Vec::with_capacity(cdf.len());
        for (k, e) in lights.emissive.iter().enumerate() {
            let t = scene.positions.get(e.tri as usize).copied().unwrap_or([glam::Vec3::ZERO; 3]);
            entries.push(GpuLight {
                p0: t[0].to_array(),
                kind: if e.two_sided { KIND_TRI_TWO_SIDED } else { KIND_TRI },
                e1: (t[1] - t[0]).to_array(),
                cdf: cdf.get(k).copied().unwrap_or(1.0),
                e2: (t[2] - t[0]).to_array(),
                area: e.area,
                radiance: e.radiance.to_array(),
                pmf: lights.pmf(k),
            });
        }
        for (j, l) in lights.analytic.iter().enumerate() {
            let k = emissive_count + j;
            // `e1` carries a spot's axis, `e2.x` the cosine where its fall-off starts, and `area`
            // the cosine of its cone (spot) or the tangent of its angular radius (sun).
            let (kind, p0, radiance, e1, e2, area) = match *l {
                Light::Point { position, intensity } => (KIND_POINT, position, intensity, glam::Vec3::ZERO, 0.0, 0.0),
                Light::Spot { position, direction, intensity, cone_angle, blend } => {
                    let outer = cone_angle.clamp(1e-3, std::f32::consts::PI);
                    (KIND_SPOT, position, intensity, direction.normalize_or_zero(), (outer * (1.0 - blend.clamp(0.0, 1.0))).cos(), outer.cos())
                }
                Light::Directional { direction, irradiance } => (KIND_DIRECTIONAL, direction.normalize_or_zero(), irradiance, glam::Vec3::ZERO, 0.0, 0.0),
                Light::Sun { direction, irradiance, angular_radius } => {
                    (KIND_SUN, direction.normalize_or_zero(), irradiance, glam::Vec3::ZERO, 0.0, angular_radius.clamp(0.0, 0.5).tan())
                }
            };
            entries.push(GpuLight {
                p0: p0.to_array(),
                kind,
                e1: e1.to_array(),
                cdf: cdf.get(k).copied().unwrap_or(1.0),
                e2: [e2, 0.0, 0.0],
                area,
                radiance: radiance.to_array(),
                pmf: lights.pmf(k),
            });
        }
        if entries.len() < cdf.len() {
            let k = cdf.len() - 1;
            entries.push(GpuLight {
                p0: [0.0; 3],
                kind: KIND_ENVIRONMENT,
                e1: [0.0; 3],
                cdf: 1.0,
                e2: [0.0; 3],
                area: 0.0,
                radiance: lights.environment.to_array(),
                pmf: lights.pmf(k),
            });
        }
        let light_count = entries.len() as u32;

        // One buffer of four-float rows (the albedo table, then texture and environment pixels)
        // and one of plain words (texture table, light tree, environment sampling tables), so
        // the kernel stays within the eight storage buffers every device offers.
        let limit = ctx.caps.max_storage_buffer_binding_size.min(ctx.caps.max_buffer_size);
        let mut blob: Vec<[f32; 4]> = AlbedoTable::get().ab.clone();
        let mut words: Vec<u32> = Vec::new();
        let fits = |what: &'static str, have: usize, more: usize, each: u64| -> Result<(), GpuError> {
            let needed = (have as u64).saturating_add(more as u64).saturating_mul(each);
            if needed > limit || needed / each > u64::from(u32::MAX) { Err(GpuError::TooLarge { what, needed, allowed: limit }) } else { Ok(()) }
        };
        let push_image = |blob: &mut Vec<[f32; 4]>, image: &craft_render_core::texture::Image| -> Result<u32, GpuError> {
            let at = blob.len();
            let data = image.data();
            if image.is_gray() {
                fits("textures", at, data.len(), 16)?;
                blob.extend(data.iter().map(|v| [*v, *v, *v, 1.0]));
            } else {
                fits("textures", at, data.len() / 4, 16)?;
                blob.extend(data.as_chunks::<4>().0.iter().copied());
            }
            Ok(at as u32)
        };
        // Per texture: where its pixels start, its size, and a word with the gray flag in bit 0
        // and the number of levels above it. A texture's mip levels follow level 0 in order
        // (each halves each side, rounding down, keeping at least 1, as the kernel walks them).
        let texture_table = words.len() as u32;
        for (i, image) in scene.textures.iter().enumerate() {
            let at = push_image(&mut blob, image)?;
            let mut levels = 1u32;
            if let Some(Some(chain)) = scene.texture_mips.get(i) {
                for level in chain.levels().iter().skip(1) {
                    push_image(&mut blob, level)?;
                    levels += 1;
                }
            }
            words.extend([at, image.width(), image.height(), u32::from(image.is_gray()) | (levels << 1)]);
        }
        let (tree, paths) = lights.tree_words();
        fits("light tree", words.len(), tree.len() + paths.len() * 2, 4)?;
        let tree_nodes = words.len() as u32;
        words.extend(tree);
        let tree_paths = words.len() as u32;
        words.extend(paths.iter().flat_map(|p| [*p as u32, (*p >> 32) as u32]));
        // Object motion: an affine matrix per object, as three rows.
        // The media inside subsurface objects: two rows per material that has one.
        let walkers: Vec<(usize, craft_render_core::subsurface::Coefficients, f32)> =
            scene.materials.iter().enumerate().filter_map(|(i, m)| m.subsurface().map(|c| (i, c, m.subsurface_weight))).collect();
        fits("subsurface media", blob.len(), walkers.len().saturating_mul(2), 16)?;
        for (i, c, weight) in walkers {
            if let Some(gm) = materials.get_mut(i) {
                gm.subsurface = blob.len() as i32;
                blob.push([c.scattering.x, c.scattering.y, c.scattering.z, weight]);
                blob.push([c.extinction.x, c.extinction.y, c.extinction.z, c.anisotropy]);
            }
        }
        let motion_at = blob.len() as u32;
        fits("object motion", blob.len(), scene.object_motion.len() * 3, 16)?;
        for m in &scene.object_motion {
            let t = m.transpose();
            blob.extend([t.x_axis.to_array(), t.y_axis.to_array(), t.z_axis.to_array()]);
        }
        // Light linking and light groups: a word per light entry, then a link mask per object.
        let group_names: Vec<String> = scene.links.group_names.iter().take(craft_render_core::MAX_LIGHT_GROUPS).cloned().collect();
        let masks = &scene.links.object_mask;
        let mut links = [0u32; 4];
        if !group_names.is_empty() || !masks.is_empty() {
            fits("light links", words.len(), entries.len() + masks.len(), 4)?;
            links[0] = words.len() as u32;
            words.extend((0..entries.len() as u32).map(|k| {
                let tag = lights.tag(k);
                u32::from(tag.link) | u32::from(tag.group) << 8
            }));
            links[1] = words.len() as u32;
            words.extend_from_slice(masks);
            links[2] = masks.len() as u32;
            links[3] = group_names.len() as u32;
        }
        // Object visibility and IDs: a pair of words per object, when any object asks for more
        // than the defaults.
        let visibility_at = words.len() as u32;
        let objects = if scene.object_visibility.is_empty() && scene.object_ids.is_empty() {
            0
        } else {
            // Instances are objects of their own (`inst_object`), numbered with the meshes.
            scene
                .tri_object
                .iter()
                .chain(scene.inst_object.iter())
                .copied()
                .max()
                .map_or(0, |m| m as usize + 1)
                .max(scene.object_visibility.len())
                .max(scene.object_ids.len())
        };
        fits("object visibility", words.len(), objects * 2, 4)?;
        for o in 0..objects as u32 {
            words.extend([visibility_flags(scene.visibility_of(o)), scene.id_of(o)]);
        }
        // The cel-shading style's lights, three rows each (`toon::ToonLight`).
        let toon_lights_at = blob.len() as u32;
        let toon_cache = toon.map(|_| craft_render_core::toon::cache(scene));
        let (toon_lights, toon_centres): (&[craft_render_core::toon::ToonLight], &[glam::Vec3A]) =
            toon_cache.map_or((&[], &[]), |c| (c.lights.as_slice(), c.centres.as_slice()));
        fits("toon lights", blob.len(), toon_lights.len() * 3 + toon_centres.len(), 16)?;
        for l in toon_lights {
            blob.push([l.position.x, l.position.y, l.position.z, l.kind as u32 as f32]);
            blob.push([l.color.x, l.color.y, l.color.z, l.a]);
            blob.push([l.axis.x, l.axis.y, l.axis.z, l.b]);
        }
        let toon_centres_at = blob.len() as u32;
        blob.extend(toon_centres.iter().map(|c| [c.x, c.y, c.z, 0.0]));
        let (mut env_w, mut env_h, mut env_pixels, mut env_marginal, mut env_conditional, mut env_turn) = (0, 0, 0, 0, 0, 0.0);
        if let Some(map) = &lights.env_map {
            (env_w, env_h, env_turn) = (map.image.width(), map.image.height(), map.turn);
            env_pixels = push_image(&mut blob, &map.image)?;
            let (marginal, conditional) = map.sampling_tables();
            fits("environment tables", words.len(), marginal.len() + conditional.len(), 4)?;
            env_marginal = words.len() as u32;
            words.extend(marginal.iter().map(|v| v.to_bits()));
            env_conditional = words.len() as u32;
            words.extend(conditional.iter().map(|v| v.to_bits()));
        }
        // Hair: per curve set its BVH nodes (in `words`), its segments and its scattering
        // parameters (in `blob`), and a table of four words per set saying where they are.
        fits("hair curves", words.len(), scene.curves.len().saturating_mul(4), 4)?;
        let curve_table = words.len() as u32;
        words.resize(words.len() + scene.curves.len() * 4, 0);
        for (k, set) in scene.curves.iter().enumerate() {
            let nodes: &[u32] = bytemuck::cast_slice(&set.bvh.bvh.nodes);
            fits("hair curve tree", words.len(), nodes.len(), 4)?;
            let node_at = words.len() as u32;
            words.extend_from_slice(nodes);
            let segments = &set.bvh.segments;
            fits("hair curves", blob.len(), segments.len().saturating_mul(2).saturating_add(2), 16)?;
            let p = set.params.sanitized();
            let param_at = blob.len() as u32;
            blob.push([p.sigma_a.x, p.sigma_a.y, p.sigma_a.z, p.eta]);
            blob.push([p.beta_m, p.beta_n, p.alpha, 0.0]);
            let segment_at = blob.len() as u32;
            blob.extend(segments.iter().flat_map(|s| [[s.p0.x, s.p0.y, s.p0.z, s.r0], [s.p1.x, s.p1.y, s.p1.z, s.r1]]));
            let entry = [node_at, set.bvh.bvh.nodes.len() as u32, segment_at, param_at];
            if let Some(row) = words.get_mut(curve_table as usize + k * 4..curve_table as usize + k * 4 + 4) {
                row.copy_from_slice(&entry);
            }
        }
        let (media_table, blackbody_at, blackbody_rows) = pack_media(scene, &mut blob, &mut words, &fits)?;
        // Instanced meshes' triangles follow the moving ones in `tris` and `attrs`.
        let instancing = pack_instances(scene, &mut tris, &mut attrs, &mut blob, &mut words, &fits)?;
        let shutter = pack_motion(scene, &mut blob, &mut words, &fits)?;

        // What answers the ray queries: the GPU's own ray-query hardware when asked for and available
        // (anything that does not fit falls back), else the compressed 8-wide hierarchy if the scene
        // has it, else the binary one.
        #[cfg(feature = "hw-ray-query")]
        let hardware = if options.hardware_rays && ctx.caps.hardware_rays {
            match hw::build(ctx, scene) {
                Ok(a) => Some(a),
                Err(e) => {
                    log::info!("craft-render: hardware rays are not used for this scene ({e}); tracing in software");
                    None
                }
            }
        } else {
            None
        };
        #[cfg(not(feature = "hw-ray-query"))]
        let hardware: Option<()> = {
            let _ = options;
            None
        };
        let wide = scene.accel.wide.as_ref();
        let traversal = if hardware.is_some() {
            Traversal::RayQuery
        } else if wide.is_some() {
            Traversal::Wide
        } else {
            Traversal::Binary
        };
        let nodes_buf = match (&hardware, wide) {
            (Some(_), _) => storage(ctx, "unused", &[0u32], 0u32)?,
            (None, Some(w)) => storage(ctx, "bvh nodes (8-wide)", bytemuck::cast_slice::<_, u32>(&w.nodes), 0u32)?,
            (None, None) => storage(ctx, "bvh nodes", &scene.accel.bvh.nodes, Zeroable::zeroed())?,
        };
        let node_count = wide.map_or(scene.accel.bvh.nodes.len(), |w| w.nodes.len()).max(1) as u32;
        let tris_buf = storage(ctx, "triangles", &tris, Zeroable::zeroed())?;
        let attrs_buf = storage(ctx, "triangle attributes", &attrs, Zeroable::zeroed())?;
        let mats_buf = storage(ctx, "materials", &materials, Zeroable::zeroed())?;
        let lights_buf = storage(ctx, "lights", &entries, Zeroable::zeroed())?;
        let blob_buf = storage(ctx, "tables and textures", &blob, [0.0f32; 4])?;
        let words_buf = storage(ctx, "light tree and sampling tables", &words, 0u32)?;
        // The pixels, then the light group images: a four-float row per pixel and group, eight
        // rows to a pixel's size.
        let group_rows = (u64::from(w) * u64::from(h)).saturating_mul(group_names.len() as u64).div_ceil(8);
        let accum_size = (u64::from(w) * u64::from(h)).saturating_add(group_rows).saturating_mul(std::mem::size_of::<GpuPixel>() as u64);
        let allowed = ctx.caps.max_storage_buffer_binding_size.min(ctx.caps.max_buffer_size);
        if accum_size > allowed {
            return Err(GpuError::TooLarge { what: "image", needed: accum_size, allowed });
        }

        let restir_cfg = settings.integrator.restir.clamped();
        // Resampled direct light renders whole-image samples: adaptive sampling does not apply.
        let adaptive = if restir { AdaptiveSampling::OFF } else { settings.adaptive.clamped() };
        // A camera moving while the shutter is open: the main camera is the one when it opens.
        let shutter_cams = scene.shutter_cameras.map(|c| c.map(|c| c.prepare(w as f32 / h as f32).data()));
        let cam = shutter_cams.map_or_else(|| scene.camera.prepare(w as f32 / h as f32).data(), |c| c[0]);
        let with = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let i = settings.integrator;
        let env = lights.environment;
        let has_env = lights.has_environment();
        let env_pmf = if has_env { lights.pmf(cdf.len().saturating_sub(1)) } else { 0.0 };
        let aspect = w as f32 / h as f32;
        // Without a previous camera, moving objects still move against the camera that stayed.
        let prev = settings.previous_camera.or_else(|| (!scene.object_motion.is_empty()).then_some(scene.camera)).map(|c| c.prepare(aspect).data());
        let prev_or = |f: fn(&craft_render_core::camera::CameraData) -> [f32; 3], w: f32| prev.as_ref().map_or([0.0; 4], |c| with(f(c), w));
        let params = Params {
            cam_origin: with(cam.origin, cam.half_width),
            cam_right: with(cam.right, cam.half_height),
            cam_up: with(cam.up, cam.aperture_radius),
            cam_forward: with(cam.forward, cam.focus_distance),
            prev_origin: prev_or(|c| c.origin, prev.as_ref().map_or(1.0, |c| c.half_width)),
            prev_right: prev_or(|c| c.right, prev.as_ref().map_or(1.0, |c| c.half_height)),
            prev_up: prev_or(|c| c.up, 1.0),
            prev_forward: prev_or(|c| c.forward, prev.as_ref().map_or(0.0, |c| f32::from(u8::from(c.orthographic)))),
            env: [env.x, env.y, env.z, env_pmf],
            size: [w, h],
            first_sample: 0,
            samples: 0,
            seed: settings.seed,
            max_depth: i.max_depth.min(MAX_DEPTH),
            roulette_start: i.roulette_start,
            light_count,
            ortho: u32::from(cam.orthographic),
            node_count,
            clamp_indirect: if i.clamp_indirect.is_finite() && i.clamp_indirect > 0.0 { i.clamp_indirect } else { 0.0 },
            strategy: match i.strategy {
                Strategy::Mis => 0,
                Strategy::LightOnly => 1,
                Strategy::BsdfOnly => 2,
            },
            z_bits: match settings.pixel_order {
                craft_render_core::PixelOrder::ZCurve => craft_render_core::sampler::z_order_bits(w, h),
                craft_render_core::PixelOrder::Independent => 255,
            },
            light_tree: u32::from(i.light_sampling == craft_render_core::LightSampling::Tree),
            positional: lights.positional_count() as u32,
            positional_mass: lights.positional_mass(),
            tree_nodes,
            tree_paths,
            env_w,
            env_h,
            env_pixels,
            env_marginal,
            env_conditional,
            env_turn,
            textures: texture_table,
            texture_count: scene.textures.len() as u32,
            has_cutouts: u32::from(scene.has_cutouts),
            has_env: u32::from(has_env),
            restir_mode: if restir { restir_cfg.mode as u32 } else { 0 },
            restir_candidates: restir_cfg.candidates,
            restir_neighbors: restir_cfg.neighbors,
            restir_radius: restir_cfg.radius,
            restir_history: restir_cfg.history,
            max_bounces_by_lobe: i.max_bounces_by_lobe.map(|n| n.min(MAX_DEPTH)),
            lens: [cam.blades as f32, cam.blade_rotation, cam.distortion, 0.0],
            white_balance: [cam.white_balance[0], cam.white_balance[1], cam.white_balance[2], 0.0],
            hair: [scene.curves.len() as u32, curve_table, 0, 0],
            media: [scene.media.len() as u32, media_table, blackbody_at, blackbody_rows],
            motion: [motion_at, scene.object_motion.len() as u32, 0, 0],
            shutter,
            shutter_info: [first_moving, u32::from(shutter_cams.is_some()), 0, 0],
            close_origin: shutter_cams.map_or([0.0; 4], |c| with(c[1].origin, 1.0)),
            close_right: shutter_cams.map_or([0.0; 4], |c| with(c[1].right, 0.0)),
            close_up: shutter_cams.map_or([0.0; 4], |c| with(c[1].up, 0.0)),
            close_forward: shutter_cams.map_or([0.0; 4], |c| with(c[1].forward, 0.0)),
            sampling: [0, adaptive.min_samples, adaptive.threshold.to_bits(), 0],
            tile: [0, 0, w, h],
            instancing,
            visibility: [visibility_at, objects as u32, u32::from(scene.has_shadow_skips), 0],
            links,
            toon: toon.map_or([0.0; 4], |t| [t.bands as f32, t.softness, t.shadow, t.rim]),
            toon_lights: [toon_lights_at, toon_lights.len() as u32, toon_centres_at, toon_centres.len() as u32],
        };

        let pixels = u64::from(w) * u64::from(h);
        // Two samples of first surfaces (48 bytes) and four planes of reservoirs (32 bytes).
        let (gbuf_size, resv_size) = (pixels * 48 * 2, pixels * 32 * 4);
        if restir && gbuf_size.max(resv_size) > allowed {
            return Err(GpuError::TooLarge { what: "reservoirs", needed: gbuf_size.max(resv_size), allowed });
        }

        scoped(ctx, || {
            let device = &ctx.device;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("craft path tracer"),
                source: wgpu::ShaderSource::Wgsl(shader_source(traversal, KernelFeatures::of(&params, &materials)).into()),
            });
            let params_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let accum = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("accumulation"),
                size: accum_size,
                // Copied out for the film, and cleared by `restart`.
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut buffers = vec![&params_buf, &nodes_buf, &tris_buf, &attrs_buf, &mats_buf, &lights_buf, &blob_buf, &words_buf, &accum];
            let rs_buffers;
            if restir {
                let make = |label: &'static str, size: u64| {
                    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false })
                };
                rs_buffers = [make("first surfaces", gbuf_size), make("reservoirs", resv_size)];
                buffers.extend(rs_buffers.iter());
            }
            #[cfg(feature = "hw-ray-query")]
            let tlas = hardware.as_ref().map(|a| &a.tlas);
            let entries: Vec<wgpu::BindGroupEntry<'_>> = buffers
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    #[cfg(feature = "hw-ray-query")]
                    if i == 1
                        && let Some(t) = tlas
                    {
                        return wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::AccelerationStructure(t) };
                    }
                    wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }
                })
                .collect();
            let is_hardware = hardware.is_some();
            if !restir {
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("craft path tracer"),
                    layout: None,
                    module: &module,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("craft path tracer"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &entries,
                });
                return GpuRenderer {
                    kernels: Kernels::Plain(pipeline),
                    bind_group,
                    params_buf,
                    accum,
                    params,
                    samples: 0,
                    sample_offset: 0,
                    adaptive,
                    // Careful at first: nothing is known yet about how long a sample takes.
                    groups: LEAST_GROUPS,
                    batch: 1,
                    hardware: is_hardware,
                    group_names,
                    _accel: keep_alive(hardware),
                };
            }
            // The stages share one layout: the kernels use different subsets of the bindings.
            let layout_entries: Vec<wgpu::BindGroupLayoutEntry> = (0..buffers.len() as u32)
                .map(|binding| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: if binding == 1 && is_hardware {
                        wgpu::BindingType::AccelerationStructure { vertex_return: false }
                    } else {
                        wgpu::BindingType::Buffer {
                            ty: if binding == 0 {
                                wgpu::BufferBindingType::Uniform
                            } else {
                                wgpu::BufferBindingType::Storage { read_only: (1..=7).contains(&binding) }
                            },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        }
                    },
                    count: None,
                })
                .collect();
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("craft restir"), entries: &layout_entries });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("craft restir"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let kernel = |name: &'static str| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: None,
                })
            };
            let kernels = RestirKernels {
                initial: kernel("restir_initial"),
                temporal: kernel("restir_temporal"),
                spatial: kernel("restir_spatial"),
                shade: kernel("restir_shade"),
            };
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("craft restir"), layout: &layout, entries: &entries });
            GpuRenderer {
                kernels: Kernels::Restir(kernels),
                bind_group,
                params_buf,
                accum,
                params,
                samples: 0,
                sample_offset: 0,
                adaptive,
                // Careful at first: nothing is known yet about how long a sample takes.
                groups: LEAST_GROUPS,
                batch: 1,
                hardware: is_hardware,
                group_names,
                _accel: keep_alive(hardware),
            }
        })
    }

    /// Whether the ray queries run on the GPU's ray-query hardware (see [`GpuOptions`]).
    pub fn uses_hardware(&self) -> bool {
        self.hardware
    }

    /// Start at sample number `first` instead of zero, as [`craft_render_core::Renderer::set_first_sample`]
    /// does on the CPU: the film then holds the samples `first..` of the render. Call it before
    /// the first pass.
    pub fn set_first_sample(&mut self, first: u32) {
        self.sample_offset = first.min(MAX_SAMPLES);
    }

    /// Forget the samples accumulated so far and start again at sample number `first`, keeping
    /// the uploaded scene and the compiled kernels: the next range of a render split across
    /// machines costs no new set-up. (Resampled lighting in its viewport mode keeps its history.)
    pub fn restart(&mut self, ctx: &GpuContext, first: u32) -> Result<(), GpuError> {
        scoped(ctx, || {
            let mut enc = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("film restart") });
            enc.clear_buffer(&self.accum, 0, None);
            ctx.queue.submit([enc.finish()]);
        })?;
        self.samples = 0;
        self.sample_offset = first.min(MAX_SAMPLES);
        Ok(())
    }

    /// Samples accumulated in every pixel so far.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Add `samples` samples to every pixel and wait for the GPU to finish them.
    pub fn render(&mut self, ctx: &GpuContext, samples: u32) -> Result<(), GpuError> {
        let mut left = samples.min(MAX_SAMPLES.saturating_sub(self.sample_offset).saturating_sub(self.samples));
        let (gx, gy) = (self.params.size[0].div_ceil(8), self.params.size[1].div_ceil(8));
        if let Kernels::Restir(k) = &self.kernels {
            // One sample at a time: reuse needs the reservoirs of the whole image for one sample.
            // The queue orders each parameter write before its dispatches, so several samples go
            // in flight before the CPU waits.
            while left > 0 {
                let batch = left.min(16);
                scoped(ctx, || {
                    for _ in 0..batch {
                        self.params.first_sample = self.sample_offset + self.samples;
                        self.params.samples = 1;
                        ctx.queue.write_buffer(&self.params_buf, 0, bytemuck::bytes_of(&self.params));
                        let mut enc = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft restir") });
                        let viewport = self.params.restir_mode == 2;
                        let stages = [Some(&k.initial), viewport.then_some(&k.temporal), Some(&k.spatial), Some(&k.shade)];
                        for pipeline in stages.into_iter().flatten() {
                            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("craft restir"), timestamp_writes: None });
                            pass.set_pipeline(pipeline);
                            pass.set_bind_group(0, &self.bind_group, &[]);
                            pass.dispatch_workgroups(gx, gy, 1);
                        }
                        ctx.queue.submit([enc.finish()]);
                        self.samples += 1;
                    }
                    wait_for(ctx)
                })??;
                left -= batch;
            }
            return Ok(());
        }
        let full = Tile { x: 0, y: 0, width: self.params.size[0], height: self.params.size[1] };
        self.dispatch(ctx, full, left)?;
        self.samples += left;
        Ok(())
    }

    /// Add `samples` samples to the pixels inside `region` only, as
    /// [`craft_render_core::Renderer::render_region`] does on the CPU: the kernel runs over the
    /// region's pixels and nothing else, the pixels outside keep their counts (none in a fresh
    /// film), and [`GpuRenderer::samples`] rises by `samples`. A region covering the whole
    /// image, an empty one, or a render that cannot go by buckets (resampled direct light)
    /// renders every pixel.
    pub fn render_region(&mut self, ctx: &GpuContext, samples: u32, region: Tile) -> Result<(), GpuError> {
        let (w, h) = (self.params.size[0], self.params.size[1]);
        let region = region.clipped(w, h);
        let whole = region.x == 0 && region.y == 0 && region.width == w && region.height == h;
        if whole || region.is_empty() || !self.renders_buckets() {
            return self.render(ctx, samples);
        }
        let left = samples.min(MAX_SAMPLES.saturating_sub(self.sample_offset).saturating_sub(self.samples));
        if left == 0 {
            return Ok(());
        }
        // Each pixel starts from the count it holds, so the order of the two lines does not
        // change which samples it draws (as in a bucket render).
        self.samples += left;
        self.dispatch(ctx, region, left)
    }

    /// Run the main kernel over `tile` until each of its pixels has `samples` more samples (or
    /// adaptive sampling stopped it). How the work is split into dispatches does not change the
    /// film: a pixel's sums go on sample by sample from what it holds.
    fn dispatch(&mut self, ctx: &GpuContext, tile: Tile, samples: u32) -> Result<(), GpuError> {
        let Kernels::Plain(pipeline) = &self.kernels else { return Ok(()) };
        let pixels = u64::from(self.params.size[0]) * u64::from(self.params.size[1]);
        let per_dispatch = (WORK_PER_DISPATCH / pixels.max(1)).clamp(1, 64) as u32;
        let gx = tile.width.div_ceil(8);
        self.params.sampling[0] = self.sample_offset;
        let mut left = samples;
        while left > 0 {
            let n = left.min(per_dispatch).min(self.batch);
            let mut slowest = 0.0f32;
            self.params.first_sample = self.sample_offset + self.samples;
            self.params.samples = n;
            // The batch goes in pieces: the same pixels get the same samples, in dispatches short
            // enough for the driver. A piece is part of one row of workgroups, or whole rows.
            let (mut x, mut y) = (0, 0);
            while y < tile.height {
                let (width, height) = if x == 0 && self.groups >= gx {
                    (tile.width, (self.groups / gx).saturating_mul(8).min(tile.height - y))
                } else {
                    (self.groups.saturating_mul(8).min(tile.width - x), 8.min(tile.height - y))
                };
                self.params.tile = [tile.x + x, tile.y + y, width, height];
                let started = std::time::Instant::now();
                scoped(ctx, || {
                    ctx.queue.write_buffer(&self.params_buf, 0, bytemuck::bytes_of(&self.params));
                    let mut enc = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("craft path tracer") });
                    {
                        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("craft path tracer"), timestamp_writes: None });
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &self.bind_group, &[]);
                        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
                    }
                    ctx.queue.submit([enc.finish()]);
                    wait_for(ctx)
                })??;
                let seconds = started.elapsed().as_secs_f32();
                slowest = slowest.max(seconds);
                self.groups = next_groups(self.groups, width.div_ceil(8) * height.div_ceil(8), seconds);
                x += width;
                if x >= tile.width {
                    (x, y) = (0, y + height);
                }
            }
            if n == self.batch || slowest > DISPATCH_SECONDS {
                self.batch = next_batch(n, slowest, self.groups >= gx * tile.height.div_ceil(8));
            }
            left -= n;
        }
        Ok(())
    }

    /// Whether this render can go bucket by bucket (resampled direct light needs whole-image
    /// passes, and renders the image as one bucket).
    pub fn renders_buckets(&self) -> bool {
        matches!(self.kernels, Kernels::Plain(_))
    }

    /// Adaptive sampling as this render applies it.
    pub fn adaptive(&self) -> AdaptiveSampling {
        self.adaptive
    }

    /// Render `samples` samples of every pixel bucket by bucket, as
    /// [`craft_render_core::Renderer::render_buckets`] does on the CPU: the result is the film
    /// `render(samples)` makes. `on_tile` gets the index of each finished bucket and stops the
    /// render by returning `false` (the finished buckets stay). Returns whether every bucket was
    /// rendered.
    pub fn render_buckets(
        &mut self,
        ctx: &GpuContext,
        samples: u32,
        tiles: &[Tile],
        on_tile: &mut dyn FnMut(&mut GpuRenderer, &GpuContext, usize) -> bool,
    ) -> Result<bool, GpuError> {
        if !self.renders_buckets() {
            self.render(ctx, samples)?;
            return Ok(on_tile(self, ctx, tiles.len().saturating_sub(1)));
        }
        let left = samples.min(MAX_SAMPLES.saturating_sub(self.sample_offset).saturating_sub(self.samples));
        if left == 0 {
            return Ok(true);
        }
        // As on the CPU, the render is given its samples up front; pixels of buckets not rendered
        // yet hold fewer.
        self.samples += left;
        for (k, tile) in tiles.iter().enumerate() {
            let tile = tile.clipped(self.params.size[0], self.params.size[1]);
            if tile.is_empty() {
                continue;
            }
            self.dispatch(ctx, tile, left)?;
            if !on_tile(self, ctx, k) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether adaptive sampling has stopped every pixel (reads the film back; `false` when
    /// adaptive sampling is off).
    pub fn converged(&self, ctx: &GpuContext) -> Result<bool, GpuError> {
        if !self.adaptive.active() {
            return Ok(false);
        }
        Ok(self.film(ctx)?.unconverged(&self.adaptive) == 0)
    }

    /// Copy the accumulated image back.
    pub fn film(&self, ctx: &GpuContext) -> Result<Film, GpuError> {
        let (w, h) = (self.params.size[0], self.params.size[1]);
        let mut film = Film::new(w, h).map_err(|_| GpuError::BadImageSize(w, h))?;
        film.set_light_groups(&self.group_names);
        let size = self.accum.size();
        let data = scoped(ctx, || -> Result<Vec<u8>, GpuError> {
            let staging = ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("film readback"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("film readback") });
            enc.copy_buffer_to_buffer(&self.accum, 0, &staging, 0, size);
            ctx.queue.submit([enc.finish()]);
            let slice = staging.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            wait_for(ctx)?;
            let view = slice.get_mapped_range().map_err(|e| GpuError::Device(e.to_string()))?;
            Ok(view.to_vec())
        })??;
        let pixels: &[GpuPixel] = bytemuck::try_cast_slice(&data).map_err(|e| GpuError::Device(e.to_string()))?;
        let n = film.sum.len();
        let (mut counts, mut odd_counts) = (vec![0u32; n], vec![0u32; n]);
        // Counts are whole numbers below 2^24, exact in a float; anything else is held in range.
        let whole = |v: f32| if v.is_finite() { v.round().clamp(0.0, MAX_SAMPLES as f32) as u32 } else { 0 };
        for (i, src) in pixels.iter().enumerate().take(n) {
            if let (Some(c), Some(o)) = (counts.get_mut(i), odd_counts.get_mut(i)) {
                *c = whole(src.radiance[3]);
                *o = whole(src.odd[3]).min(*c);
            }
            film.sum[i] = [src.radiance[0], src.radiance[1], src.radiance[2]];
            film.albedo[i] = [src.albedo[0], src.albedo[1], src.albedo[2]];
            film.normal[i] = [src.normal[0], src.normal[1], src.normal[2]];
            film.depth[i] = src.albedo[3];
            film.luminance_sq[i] = src.normal[3];
            film.motion[i] = [src.motion[0], src.motion[1]];
            film.odd[i] = [src.odd[0], src.odd[1], src.odd[2]];
            film.alpha[i] = src.motion[2];
            film.object_id[i] = src.motion[3].to_bits();
            film.diffuse[i] = [src.diffuse[0], src.diffuse[1], src.diffuse[2]];
            film.specular[i] = [src.specular[0], src.specular[1], src.specular[2]];
            film.emission[i] = [src.emission[0], src.emission[1], src.emission[2]];
        }
        // The light group images follow the pixels, a row per pixel and group.
        let groups = film.light_groups.len();
        if groups > 0 {
            let rows: &[[f32; 4]] = bytemuck::try_cast_slice(pixels.get(film.sum.len()..).unwrap_or_default()).map_err(|e| GpuError::Device(e.to_string()))?;
            for (k, row) in rows.iter().enumerate().take(film.sum.len() * groups) {
                if let Some(to) = film.light_groups.get_mut(k % groups).and_then(|g| g.sum.get_mut(k / groups)) {
                    *to = [row[0], row[1], row[2]];
                }
            }
        }
        film.samples = self.samples;
        film.set_counts(counts, odd_counts).map_err(|e| GpuError::Device(e.to_string()))?;
        Ok(film)
    }
}

#[cfg(test)]
mod denoise_tests;

#[cfg(test)]
mod hw_tests;

#[cfg(test)]
mod instance_tests;

#[cfg(test)]
mod wide_tests;

#[cfg(test)]
mod restir_tests;

#[cfg(test)]
mod sampling_tests;

#[cfg(test)]
mod hair_tests;
#[cfg(test)]
mod visibility_tests;

#[cfg(test)]
mod light_link_tests;
#[cfg(test)]
mod subsurface_tests;

#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod toon_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_render_core::integrator::IntegratorSettings;
    use craft_render_core::{Material, mean_rgb, render_image, scenes};
    use std::sync::Arc;

    /// One GPU test at a time: several devices opened at once from one process have crashed
    /// inside a vendor driver on a busy machine.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(crate) struct TestGpu {
        ctx: GpuContext,
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    impl std::ops::Deref for TestGpu {
        type Target = GpuContext;
        fn deref(&self) -> &GpuContext {
            &self.ctx
        }
    }

    /// The GPU for a test, or `None` (with a note) on machines without an adapter.
    /// The turn to hold while a test opens a device of its own.
    #[cfg(feature = "hw-ray-query")]
    pub(crate) fn gpu_turn() -> std::sync::MutexGuard<'static, ()> {
        ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn gpu() -> Option<TestGpu> {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
        let ctx = GpuContext::new();
        match &ctx {
            Some(c) => eprintln!("GPU test on {} ({}, software: {})", c.caps.adapter, c.caps.backend, c.caps.software),
            None => eprintln!("skipped: no GPU adapter on this machine; the CPU reference covers this path"),
        }
        ctx.map(|ctx| TestGpu { ctx, _turn: turn })
    }

    fn both(scene: Scene, size: u32, spp: u32, integrator: IntegratorSettings) -> Option<(Film, Film)> {
        let ctx = gpu()?;
        let settings = RenderSettings { width: size, height: size, integrator, seed: 5, ..RenderSettings::default() };
        let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        r.render(&ctx, spp).unwrap();
        let g = r.film(&ctx).unwrap();
        let c = render_image(Arc::new(scene), settings, spp).unwrap();
        Some((g, c))
    }

    #[test]
    fn gpu_matches_the_cpu_reference_on_the_cornell_box() {
        let Some((g, c)) = both(scenes::cornell_box().unwrap(), 32, 64, IntegratorSettings { max_depth: 5, ..IntegratorSettings::default() }) else { return };
        assert_eq!(g.samples, 64);
        let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
        for k in 0..3 {
            assert!((gm[k] - cm[k]).abs() < 0.02 * cm[k], "gpu {gm:?} cpu {cm:?}");
        }
        // The two run the same samples, so the images agree far better than two independent
        // renders would (differences come from floating-point order only).
        let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
        assert!(err < 2e-3, "relative MSE between GPU and CPU: {err}");
    }

    /// Object motion on the GPU matches the CPU's motion image.
    #[test]
    fn gpu_object_motion_matches_the_cpu() {
        let mut scene = scenes::cornell_box().unwrap();
        // Every object slid 0.2 to the left since the previous frame.
        scene.object_motion = vec![glam::Mat4::from_translation(glam::Vec3::new(-0.2, 0.0, 0.0)); 16];
        let Some((g, c)) = both(scene, 32, 8, IntegratorSettings::default()) else { return };
        let mean = |f: &Film| f.motion.iter().map(|m| f64::from(m[0])).sum::<f64>() / (f.motion.len() as f64 * f64::from(f.samples));
        let (gm, cm) = (mean(&g), mean(&c));
        assert!(cm > 0.5, "the CPU sees the motion: {cm}");
        assert!((gm - cm).abs() < 0.02 * cm, "gpu {gm} cpu {cm}");
    }

    /// The light passes match the CPU's pass by pass, and add up to the image, plain and with
    /// resampled direct light.
    #[test]
    fn gpu_light_passes_match_the_cpu_and_add_up() {
        let resampled = IntegratorSettings {
            restir: craft_render_core::RestirSettings { mode: craft_render_core::RestirMode::Unbiased, ..Default::default() },
            ..IntegratorSettings::default()
        };
        for (scene, integrator) in [
            (scenes::showcase().unwrap(), IntegratorSettings::default()),
            (scenes::night_street().unwrap(), resampled),
            (scenes::fur(2000).unwrap(), IntegratorSettings { max_depth: 2, ..IntegratorSettings::default() }),
        ] {
            let Some((g, c)) = both(scene, 32, 32, integrator) else { return };
            for i in 0..g.sum.len() {
                for k in 0..3 {
                    let parts = g.diffuse[i][k] + g.specular[i][k] + g.emission[i][k];
                    assert!((parts - g.sum[i][k]).abs() <= 1e-3 * (1.0 + g.sum[i][k].abs()), "pixel {i}: {parts} against {}", g.sum[i][k]);
                }
            }
            for (what, gp, cp) in [("diffuse", &g.diffuse, &c.diffuse), ("specular", &g.specular, &c.specular), ("emission", &g.emission, &c.emission)] {
                let (gm, cm) = (mean_rgb(&g.mean_of(gp)), mean_rgb(&c.mean_of(cp)));
                for k in 0..3 {
                    assert!((gm[k] - cm[k]).abs() <= 0.03 * cm[k] + 1e-4, "{what}: gpu {gm:?} cpu {cm:?}");
                }
            }
        }
    }

    #[test]
    fn gpu_renders_the_water_scene_like_the_cpu() {
        let Some((g, c)) = both(scenes::water().unwrap(), 32, 32, IntegratorSettings::default()) else { return };
        let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
        assert!(err < 2e-3, "relative MSE between GPU and CPU: {err}");
    }

    #[test]
    fn gpu_bounce_limits_by_kind_match_the_cpu() {
        // The showcase has diffuse, glossy and glass surfaces: each limit cuts its own paths the
        // same way on both devices.
        for limits in [[1, 64, 64], [64, 0, 64], [64, 64, 1]] {
            let integrator = IntegratorSettings { max_bounces_by_lobe: limits, ..IntegratorSettings::default() };
            let Some((g, c)) = both(scenes::showcase().unwrap(), 32, 32, integrator) else { return };
            let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
            assert!(err < 2e-3, "{limits:?}: relative MSE between GPU and CPU: {err}");
        }
    }

    /// Motion blur: moving and deforming triangles and a moving camera, traced at each sample's
    /// moment of the shutter, agree with the CPU (the same samples, so far closer than two seeds).
    #[test]
    fn gpu_motion_blur_matches_the_cpu() {
        use craft_render_core::scene::{MeshKey, SceneBuilder};
        use craft_render_core::shapes::{quad, uv_sphere};
        use glam::{Mat4, Vec3};
        let make = || {
            let mut b = SceneBuilder::new();
            let white = b.add_material(Material::diffuse(Vec3::splat(0.8))).unwrap();
            let red = b.add_material(Material::diffuse(Vec3::new(0.8, 0.1, 0.1))).unwrap();
            b.add_mesh(&quad(Vec3::new(-4.0, -0.5, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0), Mat4::IDENTITY, white).unwrap();
            let sphere = uv_sphere(Vec3::ZERO, 0.4, 16, 8);
            let (a, c) = (Mat4::from_translation(Vec3::new(-0.7, 0.0, 0.0)), Mat4::from_translation(Vec3::new(0.7, 0.2, 0.0)));
            b.add_moving_mesh(
                &sphere,
                &[MeshKey { transform: a, mesh: None }, MeshKey { transform: Mat4::IDENTITY, mesh: None }, MeshKey { transform: c, mesh: None }],
                red,
            )
            .unwrap();
            let flat = quad(Vec3::new(0.6, -0.5, -1.0), Vec3::X * 0.5, Vec3::Y);
            let mut tall = flat.clone();
            tall.positions[2].y += 0.8;
            b.add_moving_mesh(&flat, &[MeshKey { transform: Mat4::IDENTITY, mesh: None }, MeshKey { transform: Mat4::IDENTITY, mesh: Some(&tall) }], white)
                .unwrap();
            b.add_light(craft_render_core::Light::Point { position: Vec3::new(1.0, 3.0, 2.0), intensity: Vec3::splat(12.0) }).unwrap();
            b.set_environment(Vec3::splat(0.3));
            let cam = craft_render_core::Camera { eye: Vec3::new(0.0, 0.4, 4.0), target: Vec3::ZERO, ..craft_render_core::Camera::default() };
            b.set_camera(cam);
            b.set_shutter_cameras(cam, craft_render_core::Camera { eye: Vec3::new(0.15, 0.4, 4.0), ..cam });
            b.build()
        };
        let scene = make();
        assert!(scene.motion.is_some() && scene.shutter_cameras.is_some());
        let Some((g, c)) = both(scene, 32, 64, IntegratorSettings::default()) else { return };
        let other = render_image(Arc::new(make()), RenderSettings { width: 32, height: 32, seed: 6, ..RenderSettings::default() }, 64).unwrap();
        let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
        for k in 0..3 {
            assert!((gm[k] - cm[k]).abs() < 0.02 * cm[k], "gpu {gm:?} cpu {cm:?}");
        }
        let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
        let seeds = craft_render_core::relative_mse(&c.mean(), &other.mean());
        assert!(err < 0.5 * seeds, "relative MSE between GPU and CPU {err}, between two CPU seeds {seeds}");
    }

    #[test]
    fn gpu_lens_blades_distortion_and_white_balance_match_the_cpu() {
        let mut scene = scenes::showcase().unwrap();
        scene.camera.aperture_radius = 0.12;
        scene.camera.blades = 6;
        scene.camera.blade_rotation = 0.4;
        scene.camera.distortion = 0.2;
        scene.camera.white_balance = glam::Vec3::new(1.3, 1.0, 0.7);
        let Some((g, c)) = both(scene, 32, 64, IntegratorSettings::default()) else { return };
        let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
        assert!(err < 2e-3, "relative MSE between GPU and CPU: {err}");
    }

    #[test]
    fn gpu_passes_the_furnace_and_matches_analytic_lights() {
        let Some((g, c)) = both(scenes::furnace(Material::metal(glam::Vec3::ONE, 0.6)).unwrap(), 32, 64, IntegratorSettings::default()) else { return };
        let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
        assert!((gm[0] - 1.0).abs() < 0.02 && (gm[0] - cm[0]).abs() < 0.01, "gpu {gm:?} cpu {cm:?}");
        let Some((g, c)) = both(scenes::material_row().unwrap(), 32, 32, IntegratorSettings::default()) else { return };
        let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
        for k in 0..3 {
            assert!((gm[k] - cm[k]).abs() < 0.05 * cm[k], "gpu {gm:?} cpu {cm:?}");
        }
    }

    #[test]
    fn gpu_handles_empty_scenes_progressive_passes_and_limits() {
        let Some(ctx) = gpu() else { return };
        let empty = craft_render_core::SceneBuilder::new().build();
        let settings = RenderSettings { width: 9, height: 5, ..RenderSettings::default() };
        let mut r = GpuRenderer::new(&ctx, &empty, settings).unwrap();
        r.render(&ctx, 2).unwrap();
        r.render(&ctx, 3).unwrap();
        let f = r.film(&ctx).unwrap();
        assert_eq!((f.samples, f.sum.len()), (5, 45));
        assert!(f.sum.iter().all(|p| *p == [0.0; 3]));
        assert!(matches!(GpuRenderer::new(&ctx, &empty, RenderSettings { width: 0, ..settings }), Err(GpuError::BadImageSize(0, 5))));
        // A device with tiny limits refuses a scene instead of crashing.
        let small = GpuContext { device: ctx.device.clone(), queue: ctx.queue.clone(), caps: Caps { max_storage_buffer_binding_size: 64, ..ctx.caps.clone() } };
        assert!(matches!(GpuRenderer::new(&small, &scenes::cornell_box().unwrap(), settings), Err(GpuError::TooLarge { .. })));
    }

    #[test]
    fn gpu_renders_spots_and_suns_like_the_cpu() {
        use craft_render_core::shapes::quad;
        use craft_render_core::{Camera, Light, SceneBuilder};
        use glam::{Mat4, Vec3};
        let build = |light: Light| {
            let mut b = SceneBuilder::new();
            let grey = b.add_material(Material::diffuse(Vec3::splat(0.5))).unwrap();
            b.add_mesh(&quad(Vec3::new(-5.0, 0.0, -5.0), Vec3::Z * 10.0, Vec3::X * 10.0), Mat4::IDENTITY, grey).unwrap();
            b.add_mesh(&craft_render_core::shapes::uv_sphere(Vec3::new(0.0, 0.5, 0.0), 0.5, 24, 12), Mat4::IDENTITY, grey).unwrap();
            b.add_light(light).unwrap();
            b.set_camera(Camera { eye: Vec3::new(0.0, 4.0, 6.0), target: Vec3::ZERO, ..Camera::default() });
            b.build()
        };
        let spot = Light::Spot {
            position: Vec3::new(1.0, 3.0, 1.0),
            direction: Vec3::new(-0.3, -1.0, -0.3),
            intensity: Vec3::splat(20.0),
            cone_angle: 0.6,
            blend: 0.3,
        };
        let sun = Light::Sun { direction: Vec3::new(0.4, 0.8, 0.3), irradiance: Vec3::splat(2.0), angular_radius: 0.05 };
        for light in [spot, sun] {
            let Some((g, c)) = both(build(light), 32, 32, IntegratorSettings::default()) else { return };
            let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
            assert!(err < 2e-3 && mean_rgb(&c.mean())[0] > 0.01, "{light:?}: relative MSE {err}");
        }
    }

    /// The largest difference a feature image shows between the two devices, as a mean.
    fn mean_abs(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
        a.iter().zip(b).map(|(p, q)| (0..3).map(|k| f64::from((p[k] - q[k]).abs())).sum::<f64>()).sum::<f64>() / (a.len() * 3) as f64
    }

    fn agree(name: &str, g: &Film, c: &Film) {
        let err = craft_render_core::relative_mse(&g.mean(), &c.mean());
        let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
        eprintln!("{name}: relative MSE between GPU and CPU {err:.6}, means {gm:?} {cm:?}");
        assert!(err < 2e-3, "{name}: relative MSE between GPU and CPU: {err}");
        assert!(cm[1] > 0.01, "{name}: the reference is black");
    }

    #[test]
    fn gpu_matches_the_cpu_on_layered_materials_and_textures() {
        // Glass (clear, rough, absorbing), coat, anisotropic metal, fuzz over a rough diffuse
        // base, a thin film, a bump map and a textured floor.
        let Some((g, c)) = both(scenes::showcase().unwrap(), 48, 64, IntegratorSettings::default()) else { return };
        agree("showcase", &g, &c);
    }

    #[test]
    fn gpu_matches_the_cpu_under_a_panorama() {
        let Some((g, c)) = both(scenes::studio().unwrap(), 48, 64, IntegratorSettings::default()) else { return };
        agree("studio", &g, &c);
        // The panorama alone, seen directly and reflected, with each estimator on its own.
        for strategy in [Strategy::Mis, Strategy::BsdfOnly] {
            let mut b = craft_render_core::SceneBuilder::new();
            let sky = craft_render_core::texture::Image::generate_uv(64, 32, craft_render_core::texture::Kind::Color, |u, v| {
                let patch = if (0.2..0.3).contains(&u) && (0.2..0.35).contains(&v) { 40.0 } else { 0.0 };
                [0.3 + patch, 0.4 + patch, 0.6 * (1.0 - v) + patch, 1.0]
            });
            b.set_environment_map(sky, 1.1);
            let grey = b.add_material(Material { base_color: glam::Vec3::splat(0.6), specular_roughness: 0.4, ..Material::default() }).unwrap();
            b.add_mesh(&craft_render_core::shapes::uv_sphere(glam::Vec3::ZERO, 1.0, 32, 16), glam::Mat4::IDENTITY, grey).unwrap();
            b.set_camera(craft_render_core::Camera { eye: glam::Vec3::new(0.0, 1.0, 4.0), target: glam::Vec3::ZERO, ..Default::default() });
            let Some((g, c)) = both(b.build(), 32, 64, IntegratorSettings { strategy, ..IntegratorSettings::default() }) else { return };
            agree("panorama", &g, &c);
        }
    }

    #[test]
    fn gpu_matches_the_cpu_with_the_light_tree_and_by_power() {
        for light_sampling in [craft_render_core::LightSampling::Tree, craft_render_core::LightSampling::Power] {
            let integrator = IntegratorSettings { light_sampling, ..IntegratorSettings::default() };
            let Some((g, c)) = both(scenes::night_street().unwrap(), 48, 64, integrator) else { return };
            agree("night-street", &g, &c);
        }
        let Some((g, c)) = both(scenes::interior().unwrap(), 32, 64, IntegratorSettings { clamp_indirect: 4.0, ..IntegratorSettings::default() }) else {
            return;
        };
        agree("interior", &g, &c);
    }

    #[test]
    fn gpu_matches_the_cpu_on_cutouts_and_normal_maps() {
        use craft_render_core::shapes::quad;
        use craft_render_core::texture::{Image, Kind};
        use craft_render_core::{Camera, Light, SceneBuilder};
        use glam::{Mat4, Vec3};
        let mut b = SceneBuilder::new();
        // A leaf-like card: holes from the alpha channel, over a floor with a normal map and
        // textured roughness and metalness; a half-transparent pane casts a partial shadow.
        let holes = b.add_texture(Image::generate(32, 32, Kind::Color, |x, y| [0.2, 0.7, 0.3, if (x / 4 + y / 4) % 2 == 0 { 1.0 } else { 0.0 }])).unwrap();
        let waves = b
            .add_texture(Image::generate_uv(64, 64, Kind::Color, |u, v| {
                let (x, y) = ((u * 25.0).sin() * 0.4, (v * 19.0).cos() * 0.4);
                [x * 0.5 + 0.5, y * 0.5 + 0.5, 0.9, 1.0]
            }))
            .unwrap();
        let packed = b.add_texture(Image::generate_uv(16, 16, Kind::Color, |u, v| [1.0, 0.3 + 0.7 * u, v, 1.0])).unwrap();
        let floor = b
            .add_material(Material {
                base_color: Vec3::new(0.7, 0.6, 0.5),
                specular_roughness: 0.8,
                base_metalness: 1.0,
                roughness_texture: Some(packed),
                metalness_texture: Some(packed),
                normal_texture: Some(waves),
                normal_scale: 1.0,
                ..Material::default()
            })
            .unwrap();
        let card = b.add_material(Material { base_color_texture: Some(holes), opacity_texture: Some(holes), ..Material::diffuse(Vec3::ONE) }).unwrap();
        let pane = b.add_material(Material { geometry_opacity: 0.5, ..Material::diffuse(Vec3::new(0.8, 0.2, 0.2)) }).unwrap();
        b.add_mesh(&quad(Vec3::new(-4.0, 0.0, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0), Mat4::IDENTITY, floor).unwrap();
        b.add_mesh(&quad(Vec3::new(-1.5, 0.2, 0.0), Vec3::X * 1.5, Vec3::Y * 1.5), Mat4::IDENTITY, card).unwrap();
        b.add_mesh(&quad(Vec3::new(0.3, 0.2, 0.3), Vec3::X * 1.2, Vec3::Y * 1.2), Mat4::IDENTITY, pane).unwrap();
        b.add_light(Light::Point { position: Vec3::new(0.0, 3.0, 3.0), intensity: Vec3::splat(40.0) }).unwrap();
        b.set_environment(Vec3::splat(0.3));
        b.set_camera(Camera { eye: Vec3::new(0.0, 2.5, 4.5), target: Vec3::new(0.0, 0.5, 0.0), ..Camera::default() });
        let Some((g, c)) = both(b.build(), 48, 64, IntegratorSettings::default()) else { return };
        agree("cut-outs and maps", &g, &c);
    }

    #[test]
    fn gpu_matches_the_cpu_on_mip_levels_and_triplanar_maps() {
        use craft_render_core::material::{MapFilter, MapProjection, MapSampling};
        use craft_render_core::shapes::{cuboid, quad};
        use craft_render_core::texture::{Image, Kind};
        use craft_render_core::{Camera, Light, SceneBuilder};
        use glam::{Mat4, Vec3};
        let build = |filter: MapFilter| {
            let mut b = SceneBuilder::new();
            // A checker of single texels on a floor seen at a slant: far parts read small mip
            // levels, blended trilinearly; the near part is magnified.
            let checker = b
                .add_texture(Image::generate(256, 256, Kind::Color, |x, y| if (x + y) % 2 == 0 { [0.9, 0.8, 0.2, 1.0] } else { [0.1, 0.2, 0.6, 1.0] }))
                .unwrap();
            let ramp = b.add_texture(Image::generate(64, 8, Kind::Color, |x, y| [(x as f32 + 0.5) / 64.0, (y as f32 + 0.5) / 8.0, 0.4, 1.0])).unwrap();
            let floor = b
                .add_material(Material {
                    base_color: Vec3::ONE,
                    base_color_texture: Some(checker),
                    specular_roughness: 0.5,
                    map_sampling: MapSampling { filter, ..MapSampling::default() },
                    ..Material::default()
                })
                .unwrap();
            // A box without texture coordinates, coloured by three projections along the axes.
            let boxed = b
                .add_material(Material {
                    base_color: Vec3::ONE,
                    base_color_texture: Some(ramp),
                    roughness_texture: Some(ramp),
                    specular_roughness: 0.6,
                    map_sampling: MapSampling { projection: MapProjection::Triplanar, triplanar_scale: 0.7, triplanar_sharpness: 3.0, filter },
                    ..Material::default()
                })
                .unwrap();
            b.add_mesh(&quad(Vec3::new(-6.0, 0.0, -12.0), Vec3::Z * 16.0, Vec3::X * 12.0), Mat4::IDENTITY, floor).unwrap();
            let mut cube = cuboid(Vec3::new(-0.6, 0.0, -0.6), Vec3::new(0.6, 1.2, 0.6));
            cube.uvs = None;
            b.add_mesh(&cube, Mat4::from_rotation_y(0.5), boxed).unwrap();
            b.add_light(Light::Point { position: Vec3::new(1.0, 4.0, 3.0), intensity: Vec3::splat(60.0) }).unwrap();
            b.set_environment(Vec3::splat(0.3));
            b.set_camera(Camera { eye: Vec3::new(0.0, 1.5, 4.0), target: Vec3::new(0.0, 0.4, -2.0), ..Camera::default() });
            b.build()
        };
        for filter in [MapFilter::Mipmapped, MapFilter::Bilinear] {
            let Some((g, c)) = both(build(filter), 48, 64, IntegratorSettings::default()) else { return };
            agree(&format!("mip levels and triplanar maps, {filter:?}"), &g, &c);
        }
    }

    #[test]
    fn gpu_fills_the_feature_images_like_the_cpu() {
        let Some(ctx) = gpu() else { return };
        let scene = scenes::showcase().unwrap();
        let moved = craft_render_core::Camera { eye: scene.camera.eye + glam::Vec3::new(0.3, 0.0, 0.0), ..scene.camera };
        let settings = RenderSettings { width: 40, height: 24, seed: 9, previous_camera: Some(moved), ..RenderSettings::default() };
        let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        r.render(&ctx, 16).unwrap();
        r.render(&ctx, 16).unwrap();
        let g = r.film(&ctx).unwrap();
        let c = render_image(Arc::new(scene), settings, 32).unwrap();
        let albedo = mean_abs(&g.mean_of(&g.albedo), &c.mean_of(&c.albedo));
        let normal = mean_abs(&g.mean_of(&g.normal), &c.mean_of(&c.normal));
        assert!(albedo < 2e-3 && normal < 2e-3, "albedo {albedo}, normal {normal}");
        let n = g.depth.len() as f64;
        let depth = g.depth.iter().zip(&c.depth).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>() / n / 32.0;
        let motion = g.motion.iter().zip(&c.motion).map(|(a, b)| f64::from((a[0] - b[0]).abs() + (a[1] - b[1]).abs())).sum::<f64>() / n / 32.0;
        assert!(depth < 2e-2 && motion < 2e-2, "depth {depth}, motion {motion}");
        assert!(c.motion.iter().any(|m| m[0].abs() > 1.0), "the camera moved, so something moved on screen");
        // The per-pixel variance estimate has the same total on both devices.
        let (gv, cv): (f64, f64) = (g.variance().iter().map(|v| f64::from(*v)).sum(), c.variance().iter().map(|v| f64::from(*v)).sum());
        assert!(cv > 0.0 && (gv - cv).abs() < 0.1 * cv, "variance {gv} against {cv}");
    }

    #[test]
    fn gpu_declines_learned_sampling() {
        // Path guiding and adaptive splitting exist on the CPU only; callers fall back to it.
        let Some(ctx) = gpu() else { return };
        let scene = scenes::cornell_box().unwrap();
        for (guiding, adaptive_splitting) in [(true, false), (false, true)] {
            let integrator = IntegratorSettings { guiding, adaptive_splitting, ..IntegratorSettings::default() };
            let settings = RenderSettings { width: 16, height: 16, integrator, ..RenderSettings::default() };
            assert!(matches!(GpuRenderer::new(&ctx, &scene, settings), Err(GpuError::Unsupported(_))));
        }
    }

    #[test]
    fn ranges_of_samples_add_up_to_the_whole_render() {
        let Some(ctx) = gpu() else { return };
        let scene = scenes::cornell_box().unwrap();
        let settings = RenderSettings { width: 32, height: 32, seed: 9, ..RenderSettings::default() };
        let mut all = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        all.render(&ctx, 12).unwrap();
        let whole = all.film(&ctx).unwrap();
        // Samples 0..5, then 5..12 after a restart, as a node of a render farm draws them.
        let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        r.render(&ctx, 5).unwrap();
        let mut sum = r.film(&ctx).unwrap();
        r.restart(&ctx, 5).unwrap();
        assert_eq!(r.samples(), 0);
        r.render(&ctx, 7).unwrap();
        let second = r.film(&ctx).unwrap();
        sum.merge(&second).unwrap();
        assert_eq!(sum.samples, 12);
        let close = |a: &[[f32; 3]], b: &[[f32; 3]]| craft_render_core::relative_mse(a, b) < 1e-9;
        assert!(close(&sum.mean(), &whole.mean()));
        // The two half renderings a denoiser reads add up as well.
        assert!(close(&sum.halves().unwrap().1, &whole.halves().unwrap().1));
        // A new renderer told where to start draws the same samples as the restarted one.
        let mut fresh = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        fresh.set_first_sample(5);
        fresh.render(&ctx, 7).unwrap();
        assert!(close(&fresh.film(&ctx).unwrap().mean(), &second.mean()));
        // Past the last sample there is nothing to draw.
        fresh.restart(&ctx, u32::MAX).unwrap();
        fresh.render(&ctx, 3).unwrap();
        assert_eq!(fresh.samples(), 0);
    }
}

#[cfg(test)]
mod kernel_feature_tests {
    use super::*;

    fn features(bits: u32) -> KernelFeatures {
        KernelFeatures {
            hair: bits & 1 != 0,
            media: bits & 2 != 0,
            instances: bits & 4 != 0,
            motion: bits & 8 != 0,
            toon: bits & 16 != 0,
            subsurface: bits & 32 != 0,
            visibility: bits & 64 != 0,
            media_slots: 3,
        }
    }

    #[test]
    fn a_kernel_switches_on_only_what_the_packed_scene_uses() {
        let plain = Params::zeroed();
        let mut still = GpuMaterial::zeroed();
        still.subsurface = -1;
        assert_eq!(KernelFeatures::of(&plain, &[still]), KernelFeatures::default(), "a plain scene compiles every feature out");
        let mut busy = Params::zeroed();
        busy.hair[0] = 2;
        busy.media[0] = 16;
        busy.instancing[1] = 5;
        busy.shutter_info[1] = 1;
        busy.toon[0] = 3.0;
        busy.visibility[1] = 4;
        let mut walker = still;
        walker.subsurface = 40;
        assert_eq!(KernelFeatures::of(&busy, &[still, walker]), KernelFeatures::ALL);
        // A moving object without a moving camera is motion too.
        let mut moving = Params::zeroed();
        moving.shutter[1] = 3;
        assert!(KernelFeatures::of(&moving, &[]).motion);
        // Every constant the shader's guards read is declared, before the shader's own code.
        let source = shader_source(Traversal::Binary, KernelFeatures::ALL);
        for name in ["HAIR", "MEDIA", "INSTANCES", "MOTION", "TOON", "SUBSURFACE", "VISIBILITY"] {
            let decl = format!("const FEATURE_{name}: bool = true;");
            assert!(source.starts_with("const FEATURE_") && source.contains(&decl), "{decl}");
        }
        // Room for the scene's own media and no more (a scene without any still needs valid code).
        assert!(source.contains("const MEDIA_SLOTS: u32 = 16u;"));
        assert!(shader_source(Traversal::Binary, KernelFeatures::default()).contains("const MEDIA_SLOTS: u32 = 1u;"));
        assert!(shader_source(Traversal::RayQuery, KernelFeatures::default()).starts_with("enable wgpu_ray_query;\nconst FEATURE_HAIR: bool = false;"));
    }

    /// Every combination of features (all 128) is a valid shader (a guard that only compiles with its
    /// feature on would otherwise show up only in the scene that leaves it off).
    #[test]
    fn every_combination_of_kernel_features_is_a_valid_shader_when_a_gpu_is_present() {
        let Some(ctx) = tests::gpu() else { return };
        for bits in 0..128 {
            for traversal in [Traversal::Binary, Traversal::Wide] {
                let made = scoped(&ctx, || {
                    ctx.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("feature check"),
                        source: wgpu::ShaderSource::Wgsl(shader_source(traversal, features(bits)).into()),
                    })
                });
                assert!(made.is_ok(), "features {:?} ({traversal:?}): {:?}", features(bits), made.err());
            }
        }
    }
}
