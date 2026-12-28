// SPDX-License-Identifier: Apache-2.0
//! The brush on a model of 50 k triangles with a 4K map: from the cursor to a
//! finished frame of the map.

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec3A};
use obvhs::{
    BvhBuildParams,
    bvh2::builder::build_bvh2_from_tris,
    ray::{Ray, RayHit},
    triangle::Triangle,
};
use peltit_probes::ball;
use wgpu::{BufferUsages as B, TextureUsages as T};

const MAP: u32 = 4096;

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
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct Dab {
    a: Vec3,
    radius_a: f32,
    b: Vec3,
    radius_b: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct Stroke {
    dabs: [Dab; 16],
    count: u32,
    hardness: f32,
    pad: [f32; 2],
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mesh = ball(65, |_| 0.0);
    let corners: Vec<Corner> = mesh
        .indices
        .iter()
        .flatten()
        .map(|&i| Corner {
            position: mesh.positions[i as usize],
            u: mesh.uvs[i as usize].x,
            normal: mesh.normals[i as usize],
            v: mesh.uvs[i as usize].y,
            tangent: [0.0; 4],
        })
        .collect();
    let tris: Vec<Triangle> = mesh
        .indices
        .iter()
        .map(|t| {
            let [v0, v1, v2] = t.map(|i| Vec3A::from(mesh.positions[i as usize]));
            Triangle { v0, v1, v2 }
        })
        .collect();
    let bvh = build_bvh2_from_tris(&tris, BvhBuildParams::fast_build(), &mut Default::default());

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    let (d, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))?;
    let buffer = |size: usize, usage| {
        d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size as u64,
            usage,
            mapped_at_creation: false,
        })
    };
    let texture = |layers, format, usage| {
        d.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: MAP,
                height: MAP,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if layers == 1 {
                wgpu::TextureViewDimension::D2
            } else {
                wgpu::TextureViewDimension::D2Array
            }),
            ..Default::default()
        })
    };
    let stroke = buffer(size_of::<Stroke>(), B::UNIFORM | B::COPY_DST);
    let square = buffer(16, B::UNIFORM | B::COPY_DST);
    let vertices = buffer(size_of_val(&corners[..]), B::STORAGE | B::COPY_DST);
    queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&corners));
    let index = buffer(corners.len() * 4, B::INDEX | B::COPY_DST);
    let mask = texture(
        1,
        wgpu::TextureFormat::R16Float,
        T::RENDER_ATTACHMENT | T::TEXTURE_BINDING,
    );
    let layers = texture(
        8,
        wgpu::TextureFormat::Rgba8Unorm,
        T::TEXTURE_BINDING | T::COPY_DST,
    );
    let result = texture(3, wgpu::TextureFormat::Rgba8Unorm, T::STORAGE_BINDING);
    let source = include_str!("../paint.wgsl");
    let (draw_code, blend_code) = source
        .split_once("// Eight layers")
        .ok_or("the shader has two parts")?;
    let blend_code = &format!("//{blend_code}");
    let module = |code: &str| {
        d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(code.to_owned().into()),
        })
    };
    let (draw_code, blend_code) = (module(draw_code), module(blend_code));
    let max = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Max,
    };
    let draw = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &draw_code,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &draw_code,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::R16Float,
                blend: Some(wgpu::BlendState {
                    color: max,
                    alpha: max,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let blend = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &blend_code,
        entry_point: Some("blend"),
        compilation_options: Default::default(),
        cache: None,
    });
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    let draw_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &draw.get_bind_group_layout(0),
        entries: &[
            entry(0, stroke.as_entire_binding()),
            entry(1, vertices.as_entire_binding()),
        ],
    });
    let view = wgpu::BindingResource::TextureView;
    let blend_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &blend.get_bind_group_layout(0),
        entries: &[
            entry(0, square.as_entire_binding()),
            entry(1, view(&mask)),
            entry(2, view(&layers)),
            entry(3, view(&result)),
        ],
    });

    for (name, radius) in [("small", 0.02f32), ("middle", 0.1), ("huge", 0.5)] {
        let mut times = Vec::new();
        let mut cpu = Vec::new();
        let mut touched = 0;
        let mut last: Option<Vec3> = None;
        for frame in 0..400 {
            let start = Instant::now();
            let mut data = Stroke {
                hardness: 0.5,
                ..Default::default()
            };
            let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
            // A pen sends up to about 8 places a frame.
            for k in 0..8 {
                let t = (frame * 8 + k) as f32 * 0.002;
                let to = Vec3::new(t.sin() * 0.7, (t * 1.7).sin() * 0.7, t.cos() * 0.7);
                let from = to.normalize() * 3.0;
                let ray = Ray::new_inf(from.into(), (-from.normalize()).into());
                let mut hit = RayHit::none();
                if !bvh.ray_traverse(ray, &mut hit, |ray, id| {
                    tris[bvh.primitive_indices[id] as usize].intersect(ray)
                }) {
                    last = None;
                    continue;
                }
                let at = from - from.normalize() * hit.t;
                let a = last.unwrap_or(at);
                data.dabs[data.count as usize] = Dab {
                    a,
                    radius_a: radius,
                    b: at,
                    radius_b: radius,
                };
                data.count += 1;
                lo = lo.min(a).min(at);
                hi = hi.max(a).max(at);
                last = Some(at);
            }
            let area = obvhs::aabb::Aabb::new((lo - radius).into(), (hi + radius).into());
            let mut list: Vec<u32> = Vec::new();
            let (mut uv0, mut uv1) = (Vec2::ONE, Vec2::ZERO);
            bvh.aabb_traverse(area, |bvh, node| {
                let node = &bvh.nodes[node as usize];
                for i in node.first_index..node.first_index + node.prim_count {
                    let first = bvh.primitive_indices[i as usize] * 3;
                    for c in first..first + 3 {
                        list.push(c);
                        let uv = Vec2::new(corners[c as usize].u, corners[c as usize].v);
                        uv0 = uv0.min(uv);
                        uv1 = uv1.max(uv);
                    }
                }
                true
            });
            touched = touched.max(list.len() / 3);
            queue.write_buffer(&stroke, 0, bytemuck::bytes_of(&data));
            queue.write_buffer(&index, 0, bytemuck::cast_slice(&list));
            let from = (uv0 * MAP as f32).as_uvec2();
            let size = (uv1 * MAP as f32)
                .ceil()
                .as_uvec2()
                .min(glam::UVec2::splat(MAP))
                - from;
            queue.write_buffer(
                &square,
                0,
                bytemuck::cast_slice(&[from.x, from.y, size.x, size.y]),
            );
            let mut encoder = d.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &mask,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&draw);
                pass.set_bind_group(0, &draw_group, &[]);
                pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..list.len() as u32, 0, 0..1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&blend);
                pass.set_bind_group(0, &blend_group, &[]);
                pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
            }
            queue.submit([encoder.finish()]);
            cpu.push(start.elapsed().as_secs_f64() * 1e3);
            d.poll(wgpu::PollType::wait_indefinitely())?;
            // The first frames also clear the textures.
            if frame >= 20 {
                times.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        times.sort_by(f64::total_cmp);
        cpu.sort_by(f64::total_cmp);
        println!(
            "{name:6} brush: half of frames under {:.2} ms, 99 % under {:.2} ms (processor {:.2}), up to {touched} triangles",
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            cpu[cpu.len() / 2]
        );
    }
    Ok(())
}
