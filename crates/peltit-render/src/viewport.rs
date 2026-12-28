// SPDX-License-Identifier: Apache-2.0

use egui::Color32;
use egui_wgpu::wgpu;
use peltit_ui_kit::ViewportPalette;
use wgpu::util::DeviceExt as _;

use crate::camera::{Camera, Projection};
use crate::surface::{Surface, Vertex};

/// Drawn as sRGB, so colours are blended in linear light.
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// How egui reads the same texture: it expects encoded colours.
const SHOWN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shading {
    #[default]
    Plain,
    Normals,
    Checker,
    /// Outsides blue, insides red.
    Facing,
}

impl Shading {
    pub const ALL: [Shading; 4] = [
        Shading::Plain,
        Shading::Normals,
        Shading::Checker,
        Shading::Facing,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub palette: ViewportPalette,
    pub marked: Color32,
    pub seam: Color32,
    /// The line under the pointer.
    pub pointed: Color32,
    pub shading: Shading,
    pub wires: bool,
    pub grid: bool,
}

/// All that a frame depends on; the same view is not drawn twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub camera: Camera,
    pub look: Look,
    /// In pixels.
    pub size: [u32; 2],
    pub pixels_per_point: f32,
}

/// A thick line on the model.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Line {
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// 0 for a seam, 1 for the line under the pointer.
    pub pointed: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    clip: [[f32; 4]; 4],
    unclip: [[f32; 4]; 4],
    eye: [f32; 4],
    back: [f32; 4],
    right: [f32; 4],
    grid: [f32; 4],
    target: [f32; 4],
    top: [f32; 4],
    bottom: [f32; 4],
    minor: [f32; 4],
    major: [f32; 4],
    axis_x: [f32; 4],
    axis_z: [f32; 4],
    faces: [f32; 4],
    wires: [f32; 4],
    marked: [f32; 4],
    seam: [f32; 4],
    pointed: [f32; 4],
}

struct Target {
    size: [u32; 2],
    colour: wgpu::Texture,
    drawn: wgpu::TextureView,
    shown: wgpu::TextureView,
    samples: wgpu::TextureView,
    depth: wgpu::TextureView,
}

struct Buffers {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    wires: Option<wgpu::Buffer>,
}

pub struct Viewport {
    uniforms: wgpu::Buffer,
    group: wgpu::BindGroup,
    background: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    mesh: wgpu::RenderPipeline,
    wire: wgpu::RenderPipeline,
    marked: wgpu::RenderPipeline,
    behind: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    target: Option<Target>,
    buffers: Option<Buffers>,
    marks: Option<wgpu::Buffer>,
    lines: Option<wgpu::Buffer>,
    drawn: Option<View>,
}

fn colour(c: Color32) -> [f32; 4] {
    let [r, g, b] = peltit_ui_kit::color::linear(c);
    [r, g, b, 1.0]
}

/// Draws every element of an index buffer.
fn elements(pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline, list: &wgpu::Buffer) {
    pass.set_pipeline(pipeline);
    pass.set_index_buffer(list.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(0..(list.size() / 4) as u32, 0, 0..1);
}

impl Viewport {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("view.wgsl"));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("view"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x2, 2 => Float32x2];
        let vertex = wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        };
        let vertex_slot = Some(vertex);
        let ends = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32];
        let line_slot = Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Line>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ends,
        });
        let make = |name: &str, compare, write, bias: i32, lines| {
            let screen = matches!(name, "fs_background" | "fs_grid");
            let thick = name == "fs_line";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipelines),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(match (screen, thick) {
                        (true, _) => "vs_screen",
                        (_, true) => "vs_line",
                        _ => "vs_mesh",
                    }),
                    compilation_options: Default::default(),
                    buffers: if screen {
                        &[]
                    } else if thick {
                        std::slice::from_ref(&line_slot)
                    } else {
                        std::slice::from_ref(&vertex_slot)
                    },
                },
                primitive: wgpu::PrimitiveState {
                    topology: if lines {
                        wgpu::PrimitiveTopology::LineList
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: bias,
                        slope_scale: bias as f32 / 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::CompareFunction::{Always, Less, LessEqual};
        // The surface steps back, so lines and marks lie clean on it.
        Self {
            background: make("fs_background", Always, false, 0, false),
            grid: make("fs_grid", Less, false, 0, false),
            mesh: make("fs_mesh", Less, true, 2, false),
            wire: make("fs_wire", LessEqual, false, 0, true),
            marked: make("fs_marked", LessEqual, false, 0, false),
            behind: make("fs_marked_behind", Always, false, 0, false),
            line: make("fs_line", LessEqual, false, -4, false),
            uniforms,
            group,
            target: None,
            buffers: None,
            marks: None,
            lines: None,
            drawn: None,
        }
    }

    /// Whether the card can hold `surface` in one piece.
    pub fn fits(device: &wgpu::Device, surface: &Surface) -> bool {
        let limit = device.limits().max_buffer_size;
        [
            size_of_val(&surface.vertices[..]),
            size_of_val(&surface.indices[..]),
            size_of_val(&surface.wires[..]),
        ]
        .into_iter()
        .all(|size| size as u64 <= limit)
    }

    /// Takes the mesh to draw; None leaves the view empty.
    pub fn set_surface(&mut self, device: &wgpu::Device, surface: Option<&Surface>) {
        let make = |data: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh"),
                contents: data,
                usage,
            })
        };
        self.buffers = surface.filter(|s| !s.indices.is_empty()).map(|s| Buffers {
            vertices: make(
                bytemuck::cast_slice(&s.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: make(bytemuck::cast_slice(&s.indices), wgpu::BufferUsages::INDEX),
            wires: (!s.wires.is_empty())
                .then(|| make(bytemuck::cast_slice(&s.wires), wgpu::BufferUsages::INDEX)),
        });
        self.marks = None;
        self.lines = None;
        self.drawn = None;
    }

    /// Takes the thick lines to draw on the model.
    pub fn set_lines(&mut self, device: &wgpu::Device, lines: &[Line]) {
        // What does not fit is left out rather than ending the program.
        let most = device.limits().max_buffer_size as usize / size_of::<Line>();
        let lines = &lines[..lines.len().min(most)];
        self.lines = (!lines.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lines"),
                contents: bytemuck::cast_slice(lines),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        self.drawn = None;
    }

    /// Marks triangles, given by their indices.
    pub fn set_marks(&mut self, device: &wgpu::Device, indices: &[u32]) {
        self.marks = (!indices.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("marks"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            })
        });
        self.drawn = None;
    }

    /// The picture for egui; a new one after every change of size.
    pub fn picture(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.shown)
    }

    pub fn texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.colour)
    }

    /// Draws `view` unless it is what was drawn last. True when the texture
    /// is a new one.
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, view: &View) -> bool {
        let limit = device.limits().max_texture_dimension_2d;
        let size = view.size.map(|s| s.clamp(1, limit));
        let fresh = self.target.as_ref().is_none_or(|t| t.size != size);
        if fresh {
            self.target = Some(target(device, size));
        } else if self.drawn.as_ref() == Some(view) {
            return false;
        }
        let Some(target) = &self.target else {
            return false;
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms(view, size)));
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.samples,
                    depth_slice: None,
                    resolve_target: Some(&target.drawn),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_pipeline(&self.background);
            pass.draw(0..3, 0..1);
            if let Some(b) = &self.buffers {
                pass.set_vertex_buffer(0, b.vertices.slice(..));
                elements(&mut pass, &self.mesh, &b.indices);
                if let Some(wires) = b.wires.as_ref().filter(|_| view.look.wires) {
                    elements(&mut pass, &self.wire, wires);
                }
                if let Some(marks) = &self.marks {
                    elements(&mut pass, &self.marked, marks);
                }
            }
            if view.look.grid {
                pass.set_pipeline(&self.grid);
                pass.draw(0..3, 0..1);
            }
            if let (Some(b), Some(lines)) = (&self.buffers, &self.lines) {
                pass.set_pipeline(&self.line);
                pass.set_vertex_buffer(0, lines.slice(..));
                let count = lines.size() / size_of::<Line>() as u64;
                pass.draw(0..6, 0..count as u32);
                pass.set_vertex_buffer(0, b.vertices.slice(..));
            }
            if let (Some(_), Some(marks)) = (&self.buffers, &self.marks) {
                elements(&mut pass, &self.behind, marks);
            }
        }
        queue.submit([encoder.finish()]);
        self.drawn = Some(*view);
        fresh
    }
}

fn target(device: &wgpu::Device, size: [u32; 2]) -> Target {
    let make = |format, samples, usage, views: &[wgpu::TextureFormat]| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("view"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: views,
        })
    };
    use wgpu::TextureUsages as Use;
    let colour = make(
        COLOR,
        1,
        Use::RENDER_ATTACHMENT | Use::TEXTURE_BINDING | Use::COPY_SRC,
        &[SHOWN],
    );
    let plain = wgpu::TextureViewDescriptor::default();
    Target {
        size,
        drawn: colour.create_view(&plain),
        shown: colour.create_view(&wgpu::TextureViewDescriptor {
            format: Some(SHOWN),
            usage: Some(Use::TEXTURE_BINDING),
            ..Default::default()
        }),
        samples: make(COLOR, SAMPLES, Use::RENDER_ATTACHMENT, &[]).create_view(&plain),
        depth: make(DEPTH, SAMPLES, Use::RENDER_ATTACHMENT, &[]).create_view(&plain),
        colour,
    }
}

fn uniforms(view: &View, size: [u32; 2]) -> Uniforms {
    let camera = &view.camera;
    let clip = camera.eye_relative_view_projection(f64::from(size[0]) / f64::from(size[1]));
    let (eye, back) = (camera.eye(), camera.back());
    let (right, _) = camera.right_up();
    let four = |v: glam::DVec3, w: f32| v.as_vec3().extend(w).to_array();
    // Lines about 12 points apart at the least; the finest level fades as
    // the next one takes its place.
    let points = f64::from(size[1]) / f64::from(view.pixels_per_point);
    let level = (camera.units_per_point(points) * 12.0).log10();
    let reach = camera.view_height()
        * match camera.projection {
            Projection::Perspective { .. } => 6.0,
            Projection::Orthographic => 4.0,
        };
    let p = &view.look.palette;
    Uniforms {
        clip: clip.to_cols_array_2d(),
        unclip: clip.inverse().to_cols_array_2d(),
        eye: four(eye, size[0] as f32),
        back: four(back, view.look.shading as u32 as f32),
        right: four(right, size[1] as f32),
        grid: [
            10f64.powf(level.ceil()) as f32,
            (1.0 - (level.ceil() - level)) as f32,
            reach as f32 * 0.4,
            reach as f32,
        ],
        target: four(camera.target - eye, view.pixels_per_point),
        top: colour(p.background_top),
        bottom: colour(p.background_bottom),
        minor: colour(p.grid_minor),
        major: colour(p.grid_major),
        axis_x: colour(p.axis_x),
        axis_z: colour(p.axis_z),
        faces: colour(p.faces),
        wires: colour(p.edges),
        marked: colour(view.look.marked),
        seam: colour(view.look.seam),
        pointed: colour(view.look.pointed),
    }
}
