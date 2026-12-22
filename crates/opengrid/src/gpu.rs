//! A GPU without a window, for compute.
//!
//! [`Gpu::new`] opens the most capable adapter and returns `None` when there is none, so callers
//! have a defined CPU answer. Everything that can be refused by the driver or by validation (a
//! shader that does not compile, a buffer too large to bind) goes through an error scope and
//! comes back as a [`GpuError`]; nothing here panics on a bad shader. Errors that escape a scope
//! are logged, not raised.

use std::sync::{Arc, Mutex, MutexGuard};

use bytemuck::Pod;
use wgpu::util::DeviceExt;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GpuError {
    #[error("the GPU refused {what}: {why}")]
    Refused { what: String, why: String },
    #[error("{what} needs {bytes} bytes in one buffer; this GPU binds at most {limit}")]
    TooLarge { what: String, bytes: u64, limit: u64 },
    #[error("the GPU did not hand its results back")]
    Readback,
}

/// How a kernel uses one of its buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bind {
    /// A small block of parameters.
    Uniform,
    /// A storage buffer the kernel only reads.
    Read,
    /// A storage buffer the kernel reads and writes.
    Write,
}

/// A device and its queue, with the limits that matter for grids.
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The adapter's name and backend, for logs and reports.
    pub adapter: String,
    pub backend: String,
    /// A CPU rasteriser standing in for a GPU (slow, but it runs the same kernels).
    pub software: bool,
    /// Most bytes one storage buffer binding holds.
    pub max_binding: u64,
    /// Most storage buffers one kernel binds.
    pub max_storage_buffers: u32,
}

/// The one connection to the graphics drivers every [`Gpu`] of this process is opened from, lent to
/// one thread at a time.
///
/// Neither connecting to the drivers nor listing their adapters is safe to do from two threads at
/// once: it was seen crashing inside the Vulkan loader and failing inside EGL.
fn drivers() -> MutexGuard<'static, Option<wgpu::Instance>> {
    static ONE: Mutex<Option<wgpu::Instance>> = Mutex::new(None);
    // A thread that failed while it held them left nothing half done here.
    ONE.lock().unwrap_or_else(|p| p.into_inner())
}

impl Gpu {
    /// Open the most capable adapter without a window. `None` when there is none.
    pub fn new() -> Option<Gpu> {
        // Held until the end, so that the adapters passed over are let go before the next thread's turn.
        let mut drivers = drivers();
        let instance = drivers.get_or_insert_with(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env()));
        // Hardware before software, and Vulkan, Metal or DX12 before GL. The first adapter that
        // opens a device wins: one that is listed but cannot open a device is passed over.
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
            // Grids are large: ask for the adapter's buffer sizes on top of the portable
            // defaults, and take the defaults if that is refused.
            let wanted = wgpu::Limits {
                max_buffer_size: have.max_buffer_size,
                max_storage_buffer_binding_size: have.max_storage_buffer_binding_size,
                max_storage_buffers_per_shader_stage: have.max_storage_buffers_per_shader_stage.clamp(8, 16),
                ..wgpu::Limits::default()
            };
            let open = |limits: wgpu::Limits| {
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("opengrid"), required_limits: limits, ..Default::default() }))
                    .ok()
            };
            if let Some((device, queue)) = open(wanted).or_else(|| open(wgpu::Limits::default())) {
                return Some(Gpu::from_device(device, queue, &info));
            }
            log::debug!("opengrid: {} ({:?}) is listed but did not open a device", info.name, info.backend);
        }
        None
    }

    /// Wrap a device the application already has.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue, info: &wgpu::AdapterInfo) -> Gpu {
        // An error outside every scope is reported, never raised.
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| log::error!("opengrid: GPU error: {e}")));
        let limits = device.limits();
        Gpu {
            device,
            queue,
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            software: info.device_type == wgpu::DeviceType::Cpu,
            max_binding: limits.max_storage_buffer_binding_size.min(limits.max_buffer_size),
            max_storage_buffers: limits.max_storage_buffers_per_shader_stage,
        }
    }

    /// Run `work`; a validation or out-of-memory error it raises on the device becomes an `Err`.
    pub fn checked<T>(&self, what: &str, work: impl FnOnce() -> T) -> Result<T, GpuError> {
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let out = work();
        let invalid = pollster::block_on(validation.pop());
        let exhausted = pollster::block_on(memory.pop());
        match invalid.or(exhausted) {
            Some(e) => Err(GpuError::Refused { what: what.to_string(), why: e.to_string() }),
            None => Ok(out),
        }
    }

    fn fits(&self, what: &str, bytes: u64) -> Result<(), GpuError> {
        if bytes > self.max_binding { Err(GpuError::TooLarge { what: what.to_string(), bytes, limit: self.max_binding }) } else { Ok(()) }
    }

    /// A zeroed storage buffer of `len` values of four bytes each (at least one).
    pub fn storage(&self, label: &str, len: usize) -> Result<wgpu::Buffer, GpuError> {
        self.storage_bytes(label, len as u64 * 4)
    }

    /// A zeroed storage buffer of `bytes` bytes (rounded up to four, at least four).
    pub fn storage_bytes(&self, label: &str, bytes: u64) -> Result<wgpu::Buffer, GpuError> {
        let bytes = bytes.max(4).next_multiple_of(4);
        self.fits(label, bytes)?;
        self.checked(label, || {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    /// A storage buffer holding `data` (at least four bytes).
    pub fn storage_from<T: Pod>(&self, label: &str, data: &[T]) -> Result<wgpu::Buffer, GpuError> {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        self.fits(label, bytes.len() as u64)?;
        let pad = [0u8; 4];
        self.checked(label, || {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: if bytes.is_empty() { &pad } else { bytes },
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            })
        })
    }

    /// A uniform buffer holding `value`, which [`Gpu::write`] can replace.
    pub fn uniform<T: Pod>(&self, label: &str, value: &T) -> Result<wgpu::Buffer, GpuError> {
        self.checked(label, || {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(value),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        })
    }

    /// Replace the start of `buffer` with `data` at the next submission. Data longer than the
    /// buffer is cut to fit.
    pub fn write<T: Pod>(&self, buffer: &wgpu::Buffer, data: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let fit = (bytes.len() as u64).min(buffer.size()) as usize / 4 * 4;
        if let Some(bytes) = bytes.get(..fit)
            && !bytes.is_empty()
        {
            self.queue.write_buffer(buffer, 0, bytes);
        }
    }

    /// Compile the entry point `entry` of the WGSL `source` into a kernel whose bindings
    /// `0..binds.len()` of group 0 are used as `binds` says.
    pub fn kernel(&self, label: &str, source: &str, entry: &str, binds: &[Bind]) -> Result<Kernel, GpuError> {
        let storage = binds.iter().filter(|b| **b != Bind::Uniform).count() as u32;
        if storage > self.max_storage_buffers {
            return Err(GpuError::Refused {
                what: label.to_string(),
                why: format!("it binds {storage} storage buffers and this GPU allows {}", self.max_storage_buffers),
            });
        }
        self.checked(label, || {
            let entries: Vec<wgpu::BindGroupLayoutEntry> = binds
                .iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupLayoutEntry {
                    binding: i as u32,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: match b {
                            Bind::Uniform => wgpu::BufferBindingType::Uniform,
                            Bind::Read => wgpu::BufferBindingType::Storage { read_only: true },
                            Bind::Write => wgpu::BufferBindingType::Storage { read_only: false },
                        },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                })
                .collect();
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &entries });
            let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) });
            let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            Kernel { pipeline, layout, label: label.to_string(), bindings: binds.len() }
        })
    }

    /// The first `count` values of `buffer`, read back. Blocks until the GPU is done.
    pub fn read<T: Pod>(&self, buffer: &wgpu::Buffer, count: usize) -> Result<Vec<T>, GpuError> {
        let size = ((count * std::mem::size_of::<T>()) as u64).min(buffer.size()) / 4 * 4;
        if size == 0 {
            return Ok(Vec::new());
        }
        let staging = self.checked("readback", || {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("opengrid readback"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        })?;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("opengrid readback") });
        enc.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
        self.queue.submit([enc.finish()]);
        let slice = staging.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|_| GpuError::Readback)?;
        let data = slice.get_mapped_range().map_err(|_| GpuError::Readback)?;
        let bytes: &[u8] = &data;
        let whole = bytes.len() / std::mem::size_of::<T>().max(1) * std::mem::size_of::<T>();
        Ok(bytemuck::pod_collect_to_vec(bytes.get(..whole).unwrap_or(&[])))
    }

    /// Wait until everything submitted so far has run.
    pub fn finish(&self) -> Result<(), GpuError> {
        self.device.poll(wgpu::PollType::wait_indefinitely()).map(|_| ()).map_err(|_| GpuError::Readback)
    }
}

/// A compiled compute kernel with the layout of its buffers.
pub struct Kernel {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    label: String,
    bindings: usize,
}

impl Kernel {
    /// The buffers the kernel will run on, in binding order.
    pub fn bind(&self, gpu: &Gpu, buffers: &[&wgpu::Buffer]) -> Result<wgpu::BindGroup, GpuError> {
        if buffers.len() != self.bindings {
            return Err(GpuError::Refused { what: self.label.clone(), why: format!("it takes {} buffers and was given {}", self.bindings, buffers.len()) });
        }
        gpu.checked(&self.label, || {
            let entries: Vec<wgpu::BindGroupEntry> =
                buffers.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(&self.label), layout: &self.layout, entries: &entries })
        })
    }

    /// Run the kernel over `groups` workgroups on the buffers of `bind`.
    pub fn run(&self, pass: &mut wgpu::ComputePass<'_>, bind: &wgpu::BindGroup, groups: [u32; 3]) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(groups[0].max(1), groups[1].max(1), groups[2].max(1));
    }
}

/// One GPU test at a time, and a clear line when there is no adapter.
#[cfg(test)]
pub(crate) fn test_gpu() -> Option<(Gpu, std::sync::MutexGuard<'static, ()>)> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    match Gpu::new() {
        Some(gpu) => {
            eprintln!("GPU test on {} ({}, software: {})", gpu.adapter, gpu.backend, gpu.software);
            Some((gpu, turn))
        }
        None => {
            eprintln!("skipped: no GPU adapter on this machine; the CPU reference covers this path");
            None
        }
    }
}
