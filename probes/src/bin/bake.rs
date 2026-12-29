// SPDX-License-Identifier: Apache-2.0
//! Normal map of 5 M triangles onto 50 k at 4K, on the GPU and on the CPU.
//! `bake [OUT_DIR]`

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec3A};
use obvhs::{
    BvhBuildParams,
    cwbvh::{CwBvh, builder::build_cwbvh},
    ray::{Ray, RayHit},
    triangle::Triangle,
};
use peltit_probes::{Grid, ball, relief};
use rayon::prelude::*;

type Error = Box<dyn std::error::Error>;

const MAP: usize = 4096;
const TILE: usize = 1024;
const CAGE: f32 = 0.03;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Corner {
    position: Vec3,
    u: f32,
    normal: Vec3,
    v: f32,
    tangent: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Tri {
    v0: Vec3,
    n0: u32,
    e1: Vec3,
    n1: u32,
    e2: Vec3,
    n2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    tile: [u32; 2],
    tile_size: u32,
    samples: u32,
    map_size: u32,
    cage: f32,
    pad: [u32; 2],
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn memory() -> f64 {
    memory_stats::memory_stats().map_or(0.0, |m| m.physical_mem as f64 / 1e6)
}

fn oct(n: Vec3) -> u32 {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs());
    let sign = |x: f32| if x >= 0.0 { 1.0 } else { -1.0 };
    let e = if n.z >= 0.0 {
        Vec2::new(n.x, n.y)
    } else {
        Vec2::new((1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y))
    };
    let q = |x: f32| u32::from((x * 32767.0).round() as i16 as u16);
    q(e.x) | (q(e.y) << 16)
}

fn unoct(x: u32) -> Vec3 {
    let f = |x: u32| f32::from(x as u16 as i16) / 32767.0;
    let e = Vec2::new(f(x), f(x >> 16));
    let mut n = Vec3::new(e.x, e.y, 1.0 - e.x.abs() - e.y.abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize()
}

struct Tangents<'a>(&'a Grid, Vec<[f32; 4]>);

impl mikktspace::Geometry for Tangents<'_> {
    fn num_faces(&self) -> usize {
        self.0.indices.len()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        self.0.positions[self.0.indices[f][v] as usize].into()
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        self.0.normals[self.0.indices[f][v] as usize].into()
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        self.0.uvs[self.0.indices[f][v] as usize].into()
    }
    fn set_tangent_encoded(&mut self, t: [f32; 4], f: usize, v: usize) {
        self.1[f * 3 + v] = t;
    }
}

fn corners(low: &Grid) -> Vec<Corner> {
    let mut tangents = Tangents(low, vec![[0.0; 4]; low.indices.len() * 3]);
    mikktspace::generate_tangents(&mut tangents);
    low.indices
        .iter()
        .flatten()
        .zip(tangents.1)
        .map(|(&i, tangent)| {
            let i = i as usize;
            Corner {
                position: low.positions[i],
                u: low.uvs[i].x,
                normal: low.normals[i],
                v: low.uvs[i].y,
                tangent,
            }
        })
        .collect()
}

fn build(high: &Grid, params: BvhBuildParams) -> (CwBvh, Vec<Tri>) {
    let p = |i: u32| Vec3A::from(high.positions[i as usize]);
    let boxes: Vec<Triangle> = high
        .indices
        .par_iter()
        .map(|t| Triangle {
            v0: p(t[0]),
            v1: p(t[1]),
            v2: p(t[2]),
        })
        .collect();
    let bvh = build_cwbvh(&boxes, params, &mut std::time::Duration::default());
    let tris = bvh
        .primitive_indices
        .par_iter()
        .map(|&i| {
            let t = high.indices[i as usize].map(|v| v as usize);
            let v0 = high.positions[t[0]];
            Tri {
                v0,
                n0: oct(high.normals[t[0]]),
                e1: high.positions[t[1]] - v0,
                n1: oct(high.normals[t[1]]),
                e2: high.positions[t[2]] - v0,
                n2: oct(high.normals[t[2]]),
            }
        })
        .collect();
    (bvh, tris)
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Result<Gpu, Error> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    let limits = adapter.limits();
    println!(
        "{:?}\n  one storage binding up to {} MB, one buffer up to {} MB, hardware ray queries: {}",
        adapter.get_info().name,
        limits.max_storage_buffer_binding_size / 1_000_000,
        limits.max_buffer_size / 1_000_000,
        adapter
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
    );
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: limits,
        ..Default::default()
    }))?;
    Ok(Gpu { device, queue })
}

/// A buffer with `data`, sent in pieces: one big staging buffer would double
/// the memory.
fn upload<T: Pod>(gpu: &Gpu, data: &[T]) -> wgpu::Buffer {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    for (i, part) in bytes.chunks(32 << 20).enumerate() {
        gpu.queue
            .write_buffer(&buffer, (i as u64) * (32 << 20), part);
        gpu.queue.submit([]);
    }
    buffer
}

struct Baker {
    draw: wgpu::RenderPipeline,
    bake: wgpu::ComputePipeline,
}

fn pipelines(gpu: &Gpu) -> Baker {
    let shader = gpu
        .device
        .create_shader_module(wgpu::include_wgsl!("../bake.wgsl"));
    let draw = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba32Uint.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
    let bake = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("bake"),
            compilation_options: Default::default(),
            cache: None,
        });
    Baker { draw, bake }
}

struct Scene {
    corners: wgpu::Buffer,
    count: u32,
    tris: wgpu::Buffer,
    nodes: wgpu::Buffer,
}

/// The map and the longest tile, ms.
fn bake_gpu(
    gpu: &Gpu,
    baker: &Baker,
    scene: &Scene,
    samples: usize,
) -> Result<(Vec<[u16; 4]>, f64), Error> {
    let d = &gpu.device;
    let side = (TILE * samples) as u32;
    let view = d
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Uint,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let size = (TILE * TILE * 8) as u64;
    let buffer = |size, usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    use wgpu::BufferUsages as U;
    let params = buffer(size_of::<Params>() as u64, U::UNIFORM | U::COPY_DST);
    let out = buffer(size, U::STORAGE | U::COPY_SRC);
    let staging = buffer(size, U::MAP_READ | U::COPY_DST);
    let draw_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &baker.draw.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: scene.corners.as_entire_binding(),
            },
        ],
    });
    let resources = [&params, &scene.corners, &scene.tris, &scene.nodes];
    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = resources
        .iter()
        .enumerate()
        .map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    entries.push(wgpu::BindGroupEntry {
        binding: 4,
        resource: wgpu::BindingResource::TextureView(&view),
    });
    entries.push(wgpu::BindGroupEntry {
        binding: 5,
        resource: out.as_entire_binding(),
    });
    let bake_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &baker.bake.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut map = vec![[0u16; 4]; MAP * MAP];
    let mut longest = 0.0f64;
    for ty in 0..MAP / TILE {
        for tx in 0..MAP / TILE {
            let start = Instant::now();
            let p = Params {
                tile: [(tx * TILE) as u32, (ty * TILE) as u32],
                tile_size: TILE as u32,
                samples: samples as u32,
                map_size: MAP as u32,
                cage: CAGE,
                pad: [0; 2],
            };
            gpu.queue.write_buffer(&params, 0, bytemuck::bytes_of(&p));
            let mut encoder = d.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&baker.draw);
                pass.set_bind_group(0, &draw_group, &[]);
                pass.draw(0..scene.count, 0..1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&baker.bake);
                pass.set_bind_group(0, &bake_group, &[]);
                pass.dispatch_workgroups(TILE as u32 / 8, TILE as u32 / 8, 1);
            }
            encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, size);
            gpu.queue.submit([encoder.finish()]);
            staging.map_async(wgpu::MapMode::Read, .., |_| {});
            d.poll(wgpu::PollType::wait_indefinitely())?;
            {
                let bytes = staging.get_mapped_range(..)?;
                let texels: &[[u16; 4]] = bytemuck::cast_slice(&bytes);
                for (y, row) in texels.chunks(TILE).enumerate() {
                    let at = (ty * TILE + y) * MAP + tx * TILE;
                    map[at..at + TILE].copy_from_slice(row);
                }
            }
            staging.unmap();
            longest = longest.max(ms(start));
        }
    }
    Ok((map, longest))
}

fn hit_tri(tri: &Tri, o: Vec3, d: Vec3) -> Option<(f32, f32, f32)> {
    let p = d.cross(tri.e2);
    let det = tri.e1.dot(p);
    if det == 0.0 {
        return None;
    }
    let k = 1.0 / det;
    let s = o - tri.v0;
    let q = s.cross(tri.e1);
    let (u, v, t) = (s.dot(p) * k, d.dot(q) * k, tri.e2.dot(q) * k);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t >= 0.0).then_some((t, u, v))
}

fn shade(c: &[Corner], b: Vec3, bvh: &CwBvh, tris: &[Tri]) -> [u16; 4] {
    let mix = |f: fn(&Corner) -> Vec3| f(&c[0]) * b.x + f(&c[1]) * b.y + f(&c[2]) * b.z;
    let position = mix(|c| c.position);
    let n = mix(|c| c.normal);
    let t = mix(|c| Vec3::new(c.tangent[0], c.tangent[1], c.tangent[2]));
    let bi = c[0].tangent[3] * n.cross(t);
    let dir = n.normalize();
    let (o, d) = (position + dir * CAGE, -dir);
    let mut hit = RayHit::none();
    let ray = Ray::new(o.into(), d.into(), 0.0, 2.0 * CAGE);
    let found = bvh.ray_traverse(ray, &mut hit, |_, id| {
        hit_tri(&tris[id], o, d).map_or(f32::INFINITY, |h| h.0)
    });
    let mut out = Vec3::Z;
    if found {
        let tri = &tris[hit.primitive_id as usize];
        if let Some((_, u, v)) = hit_tri(tri, o, d) {
            let high =
                (unoct(tri.n0) * (1.0 - u - v) + unoct(tri.n1) * u + unoct(tri.n2) * v).normalize();
            let k = t.dot(bi.cross(n)).signum();
            out = (k * Vec3::new(
                high.dot(bi.cross(n)),
                high.dot(n.cross(t)),
                high.dot(t.cross(bi)),
            ))
            .normalize();
        }
    }
    let q = |x: f32| ((x * 0.5 + 0.5) * 65535.0).round() as u16;
    [q(out.x), q(out.y), q(out.z), 1 + u16::from(found)]
}

/// One sample per pixel, in bands of rows.
fn bake_cpu(corners: &[Corner], bvh: &CwBvh, tris: &[Tri]) -> Vec<[u16; 4]> {
    const BAND: usize = 16;
    let size = MAP as f32;
    let mut bands: Vec<Vec<u32>> = vec![Vec::new(); MAP / BAND];
    for (i, c) in corners.chunks(3).enumerate() {
        let ys = [c[0].v * size, c[1].v * size, c[2].v * size];
        let lo = ys[0].min(ys[1]).min(ys[2]) as usize / BAND;
        let hi = (ys[0].max(ys[1]).max(ys[2]) as usize / BAND).min(bands.len() - 1);
        for band in &mut bands[lo..=hi] {
            band.push(i as u32);
        }
    }
    let mut map = vec![[0u16; 4]; MAP * MAP];
    map.par_chunks_mut(BAND * MAP)
        .zip(&bands)
        .enumerate()
        .for_each(|(band, (rows, list))| {
            for &i in list {
                let c = &corners[i as usize * 3..][..3];
                let p = |k: usize| Vec2::new(c[k].u, c[k].v) * size;
                let (a, ab, ac) = (p(0), p(1) - p(0), p(2) - p(0));
                let area = ab.perp_dot(ac);
                let lo = p(0).min(p(1)).min(p(2));
                let hi = p(0).max(p(1)).max(p(2));
                let y0 = (lo.y as usize).max(band * BAND);
                let y1 = (hi.y as usize + 1).min((band + 1) * BAND);
                for y in y0..y1 {
                    for x in lo.x as usize..(hi.x as usize + 1).min(MAP) {
                        let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                        let u = q.perp_dot(ac) / area;
                        let v = ab.perp_dot(q) / area;
                        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                            rows[(y - band * BAND) * MAP + x] =
                                shade(c, Vec3::new(1.0 - u - v, u, v), bvh, tris);
                        }
                    }
                }
            }
        });
    map
}

fn direction(p: &[u16; 4]) -> Vec3 {
    Vec3::new(p[0].into(), p[1].into(), p[2].into()) / 65535.0 * 2.0 - 1.0
}

/// Pixels hit by both, by one only, off by more than 0.1 and 1 degree.
fn compare(a: &[[u16; 4]], b: &[[u16; 4]]) -> [usize; 4] {
    a.par_iter()
        .zip(b)
        .map(|(a, b)| {
            if (a[3] == 2) != (b[3] == 2) {
                return [0, 1, 0, 0];
            }
            if a[3] != 2 {
                return [0; 4];
            }
            let (a, b) = (direction(a), direction(b));
            let angle = a.cross(b).length().atan2(a.dot(b)).to_degrees();
            [1, 0, usize::from(angle > 0.1), usize::from(angle > 1.0)]
        })
        .reduce(|| [0; 4], |a, b| [0, 1, 2, 3].map(|i| a[i] + b[i]))
}

fn save(path: &str, map: &[[u16; 4]]) -> Result<(), Error> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, MAP as u32, MAP as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Sixteen);
    encoder.set_compression(png::Compression::Fast);
    let bytes: Vec<u8> = map
        .par_iter()
        .flat_map_iter(|p| [p[0], p[1], p[2]].into_iter().flat_map(u16::to_be_bytes))
        .collect();
    encoder.write_header()?.write_image_data(&bytes)?;
    Ok(())
}

fn main() -> Result<(), Error> {
    let start = Instant::now();
    let high = ball(646, relief);
    let low = ball(65, |_| 0.0);
    println!(
        "high {} triangles, low {}, made in {:.0} ms",
        high.indices.len(),
        low.indices.len(),
        ms(start)
    );
    let start = Instant::now();
    let corners = corners(&low);
    println!("tangents {:.0} ms", ms(start));

    let start = Instant::now();
    let gpu = gpu()?;
    println!("  device {:.0} ms", ms(start));
    let start = Instant::now();
    let baker = pipelines(&gpu);
    println!("  pipelines {:.0} ms", ms(start));

    let mut keep = None;
    for (name, params) in [
        ("fastest", BvhBuildParams::fastest_build()),
        ("very fast", BvhBuildParams::very_fast_build()),
        ("fast", BvhBuildParams::fast_build()),
        ("medium", BvhBuildParams::medium_build()),
    ] {
        let start = Instant::now();
        let (bvh, tris) = build(&high, params);
        let built = ms(start);
        let start = Instant::now();
        let scene = Scene {
            count: corners.len() as u32,
            corners: upload(&gpu, &corners),
            tris: upload(&gpu, &tris),
            nodes: upload(&gpu, &bvh.nodes),
        };
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        let sent = ms(start);
        let buffers = (scene.tris.size() + scene.nodes.size()) as f64 / 1e6;
        let start = Instant::now();
        let (one, tile1) = bake_gpu(&gpu, &baker, &scene, 1)?;
        let t1 = ms(start);
        let start = Instant::now();
        let (_, tile4) = bake_gpu(&gpu, &baker, &scene, 2)?;
        let t4 = ms(start);
        println!(
            "{name:10} BVH {built:.0} ms, upload {sent:.0} ms ({buffers:.0} MB), GPU 1 sample {t1:.0} ms (tile {tile1:.0}), 4 samples {t4:.0} ms (tile {tile4:.0}), RAM {:.0} MB",
            memory()
        );
        keep.get_or_insert((bvh, tris, one));
    }
    let Some((bvh, tris, one)) = keep else {
        return Ok(());
    };
    let start = Instant::now();
    let cpu = bake_cpu(&corners, &bvh, &tris);
    println!("CPU 1 sample {:.0} ms", ms(start));
    let [both, single, tenth, degree] = compare(&one, &cpu);
    println!(
        "GPU against CPU: {both} pixels in both, {single} in one only, {tenth} off by more than 0.1 degree, {degree} by more than 1"
    );
    println!(
        "missed inside islands: GPU {}, CPU {}",
        one.iter().filter(|p| p[3] == 1).count(),
        cpu.iter().filter(|p| p[3] == 1).count()
    );
    if let Some(dir) = std::env::args().nth(1) {
        let start = Instant::now();
        save(&format!("{dir}/gpu.png"), &one)?;
        println!("PNG, 16 bit: {:.0} ms", ms(start));
        save(&format!("{dir}/cpu.png"), &cpu)?;
    }
    Ok(())
}
