// SPDX-License-Identifier: Apache-2.0

//! Rays on the graphics card, a chunk at a time: the window keeps its share
//! of the card, and no chunk is long enough for the driver to give up.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};

use crate::Error;
use crate::ground::{Gather, Ground, Hit, Probe, Ray};

/// The most rays sent at once.
const CHUNK: usize = 1 << 19;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    first: u32,
    count: u32,
    kernel: u32,
    cull: u32,
    least: u32,
    most: u32,
    reach: f32,
    lift: f32,
    enough: f32,
    pad: [u32; 3],
}

pub struct Gpu {
    pub name: String,
    device: wgpu::Device,
    queue: wgpu::Queue,
    send: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    /// The ground that lies on the card, by its number.
    ground: Option<(u64, wgpu::Buffer, wgpu::Buffer)>,
    input: Option<wgpu::Buffer>,
    output: Option<wgpu::Buffer>,
    staging: Option<wgpu::Buffer>,
    lost: Arc<AtomicBool>,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Gpu(e.to_string())
}

fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// A buffer of at least `size`, the old one if it is large enough.
fn room<'a>(
    device: &wgpu::Device,
    old: &'a mut Option<wgpu::Buffer>,
    size: u64,
    usage: wgpu::BufferUsages,
) -> &'a wgpu::Buffer {
    if old.as_ref().is_some_and(|b| b.size() < size) {
        *old = None;
    }
    old.get_or_insert_with(|| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    })
}

impl Gpu {
    pub fn new() -> Result<Self, Error> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(failed)?;
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu {
            return Err(Error::Gpu("there is no graphics card".into()));
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(failed)?;
        let lost = Arc::new(AtomicBool::new(false));
        let mark = lost.clone();
        device.set_device_lost_callback(move |_, _| mark.store(true, Ordering::Relaxed));
        // Errors are asked for where they matter; the rest must not panic.
        device.on_uncaptured_error(Arc::new(|_| {}));
        let module = device.create_shader_module(wgpu::include_wgsl!("rays.wgsl"));
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            name: info.name,
            send: pipeline("send"),
            gather: pipeline("gather"),
            device,
            queue,
            ground: None,
            input: None,
            output: None,
            staging: None,
            lost,
        })
    }

    /// Runs `work` and turns what the card says into an error.
    fn guarded<T>(&mut self, work: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let wrong = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let done = work(self);
        let wrong = pollster::block_on(wrong.pop());
        let memory = pollster::block_on(memory.pop());
        if let Some(e) = memory.or(wrong) {
            return Err(failed(e));
        }
        if self.lost.load(Ordering::Relaxed) {
            return Err(Error::Gpu("the graphics card was lost".into()));
        }
        done
    }

    fn upload(&self, bytes: &[u8]) -> Result<wgpu::Buffer, Error> {
        let limits = self.device.limits();
        let most = limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size);
        if bytes.len() as u64 > most {
            return Err(Error::Gpu(
                "the model is too large for the graphics card".into(),
            ));
        }
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // One large staging buffer would double the memory.
        for (i, chunk) in bytes.chunks(32 << 20).enumerate() {
            self.queue
                .write_buffer(&buffer, (i as u64) * (32 << 20), chunk);
            self.queue.submit([]);
        }
        Ok(buffer)
    }

    fn run<T: Pod, R: Pod>(
        &mut self,
        ground: &Ground,
        data: &[T],
        out: &mut Vec<R>,
        chunk: usize,
        params: Params,
        gather: bool,
    ) -> Result<(), Error> {
        use wgpu::BufferUsages as Use;
        if data.is_empty() {
            return Ok(());
        }
        if self.ground.as_ref().is_none_or(|g| g.0 != ground.number) {
            self.ground = None;
            let kept = self.guarded(|gpu| {
                Ok((
                    ground.number,
                    gpu.upload(bytemuck::cast_slice(&ground.tris))?,
                    gpu.upload(bytemuck::cast_slice(&ground.bvh.nodes))?,
                ))
            })?;
            self.ground = Some(kept);
        }
        self.guarded(|gpu| {
            let device = &gpu.device;
            let Some((_, tris, nodes)) = &gpu.ground else {
                return Ok(());
            };
            for data in data.chunks(chunk) {
                let bytes: &[u8] = bytemuck::cast_slice(data);
                let size = std::mem::size_of_val(data) as u64;
                let back = (data.len() * size_of::<R>()) as u64;
                let input = room(device, &mut gpu.input, size, Use::STORAGE | Use::COPY_DST);
                let output = room(device, &mut gpu.output, back, Use::STORAGE | Use::COPY_SRC);
                let staging = room(
                    device,
                    &mut gpu.staging,
                    back,
                    Use::MAP_READ | Use::COPY_DST,
                );
                gpu.queue.write_buffer(input, 0, bytes);
                let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: size_of::<Params>() as u64,
                    usage: Use::UNIFORM | Use::COPY_DST,
                    mapped_at_creation: false,
                });
                let params = Params {
                    count: data.len() as u32,
                    ..params
                };
                gpu.queue
                    .write_buffer(&uniform, 0, bytemuck::bytes_of(&params));
                let pipeline = if gather { &gpu.gather } else { &gpu.send };
                let (from, to) = if gather { (5, 6) } else { (3, 4) };
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[
                        entry(0, &uniform),
                        entry(1, tris),
                        entry(2, nodes),
                        entry(from, input),
                        entry(to, output),
                    ],
                });
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.dispatch_workgroups((data.len() as u32).div_ceil(64), 1, 1);
                }
                encoder.copy_buffer_to_buffer(output, 0, staging, 0, back);
                gpu.queue.submit([encoder.finish()]);
                staging.map_async(wgpu::MapMode::Read, ..back, |_| {});
                device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .map_err(failed)?;
                {
                    let bytes = staging.get_mapped_range(..back).map_err(failed)?;
                    out.extend_from_slice(bytemuck::cast_slice(&bytes));
                }
                staging.unmap();
            }
            Ok(())
        })
    }

    pub fn trace(&mut self, ground: &Ground, rays: &[Ray], cull: bool) -> Result<Vec<Hit>, Error> {
        let mut out = Vec::with_capacity(rays.len());
        let params = Params {
            cull: u32::from(cull),
            ..Params::zeroed()
        };
        self.run(ground, rays, &mut out, CHUNK, params, false)?;
        Ok(out)
    }

    pub fn gather(
        &mut self,
        ground: &Ground,
        probes: &[Probe],
        g: &Gather,
    ) -> Result<Vec<f32>, Error> {
        let mut out = Vec::with_capacity(probes.len());
        let params = Params {
            kernel: g.kernel as u32,
            least: g.least,
            most: g.most,
            reach: g.reach,
            lift: g.lift,
            enough: g.enough,
            ..Params::zeroed()
        };
        // Some 8 million rays at once.
        let chunk = ((8 << 20) / g.most.max(1) as usize).clamp(1024, CHUNK);
        self.run(ground, probes, &mut out, chunk, params, true)?;
        Ok(out)
    }
}
