// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicU64, Ordering};

use egui::Color32;
use egui_wgpu::wgpu;
use peltit_ui_kit::ViewportPalette;
use rayon::prelude::*;
use wgpu::util::DeviceExt as _;

use crate::camera::{Camera, Projection};
use crate::light::{Light, Place};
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
    /// With the skin, see [`Viewport::set_skin`].
    Skin,
    /// As a material in the light of a [`Place`]; without one, as clay.
    Material,
}

impl Shading {
    pub const ALL: [Shading; 6] = [
        Shading::Plain,
        Shading::Normals,
        Shading::Checker,
        Shading::Facing,
        Shading::Skin,
        Shading::Material,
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
    pub place: Place,
    /// How far the light is turned around the model.
    pub turn: f32,
    /// Left of this share of the width the model is drawn as clay.
    pub split: Option<f32>,
    /// No background: nothing is seen where the model is not, and colours
    /// are multiplied by how much of a pixel it covers.
    pub clear: bool,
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
    skin: [f32; 4],
    split: [f32; 4],
    light: Light,
}

/// How a skin is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coat {
    /// As it is, without light.
    Flat,
    /// A normal map in tangent space.
    Normal { flip_y: bool },
    /// [`LAYERS`] images for each tile: the colour; AO, roughness and metal
    /// in red, green and blue; the normals; what shines by itself.
    Material { flip_y: bool },
}

pub const LAYERS: usize = 4;

/// Square images to put on the model, one for each tile of UDIM.
#[derive(Clone)]
pub struct Skin {
    pub coat: Coat,
    /// Tells it apart from others; a change by the brush keeps it.
    number: u64,
    size: u32,
    /// By tile, then by size: each level half of the one before.
    tiles: Vec<Vec<Vec<u8>>>,
}

impl Skin {
    /// `tiles`: RGBA of `size` × `size`. Slow for large ones.
    pub fn new(coat: Coat, size: u32, tiles: Vec<Vec<u8>>) -> Option<Self> {
        let whole = |t: &Vec<u8>| t.len() == size as usize * size as usize * 4;
        let layers = match coat {
            Coat::Material { .. } => LAYERS,
            _ => 1,
        };
        if size == 0
            || !tiles.len().is_multiple_of(layers)
            || tiles.is_empty()
            || !tiles.iter().all(whole)
        {
            return None;
        }
        let tiles = tiles.into_iter().map(|tile| {
            let mut levels = vec![tile];
            let mut side = size as usize;
            while side > 1
                && let Some(last) = levels.last()
            {
                let half = halved(last, side);
                levels.push(half);
                side /= 2;
            }
            levels
        });
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        Some(Self {
            coat,
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            size,
            tiles: tiles.collect(),
        })
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    /// How many images it has, see [`Viewport::fits_skin`].
    pub fn images(&self) -> u32 {
        self.tiles.len() as u32
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    /// RGBA of the largest image `number` at a place from 0 to 1.
    pub fn at(&self, number: usize, x: f32, y: f32) -> Option<[u8; 4]> {
        let image = self.tiles.get(number)?.first()?;
        let of =
            |v: f32| ((v.clamp(0.0, 1.0) * self.size as f32) as usize).min(self.size as usize - 1);
        let i = (of(y) * self.size as usize + of(x)) * 4;
        image.get(i..i + 4)?.try_into().ok()
    }

    /// Puts a block into image `number`, in all sizes.
    pub fn patch(&mut self, number: usize, [x, y]: [u32; 2], block: &Block) {
        let size = self.size as usize;
        let (x, y) = (x as usize, y as usize);
        let Some(levels) = self.tiles.get_mut(number) else {
            return;
        };
        if x + block.wide > size || y + block.high > size {
            return;
        }
        // Halves of a block are halves of the image only on its own grid.
        let grid = |level: usize| [x, y].iter().all(|v| v % (1 << level) == 0);
        for level in 0..levels.len() {
            let (wide, high) = (block.wide >> level, block.high >> level);
            if let Some(from) = block.levels.get(level).filter(|_| grid(level)) {
                let (side, x, y) = (size >> level, x >> level, y >> level);
                for (row, from) in from.chunks_exact(wide * 4).take(high).enumerate() {
                    let to = ((y + row) * side + x) * 4;
                    levels[level][to..to + wide * 4].copy_from_slice(from);
                }
                continue;
            }
            let (low, high_levels) = levels.split_at_mut(level);
            let (from, to) = (&low[level - 1], &mut high_levels[0]);
            let (wide, half) = (size >> (level - 1), size >> level);
            let ends = |a: usize, n: usize| (a >> level, ((a + n - 1) >> level).min(half - 1));
            let ((x0, x1), (y0, y1)) = (ends(x, block.wide), ends(y, block.high));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let pixel = mean(from, wide, x, y);
                    let i = (y * half + x) * 4;
                    to[i..i + 4].copy_from_slice(&pixel);
                }
            }
        }
    }

    /// A tile with as few pixels as do for a side of `wanted`, none longer
    /// than `most`: its side and RGBA.
    pub fn fitting(&self, number: usize, wanted: u32, most: u32) -> Option<(u32, &[u8])> {
        let levels = self.tiles.get(number)?.iter().enumerate();
        let sides = levels.map(|(i, l)| (self.size >> i, l.as_slice()));
        let mut sides = sides.filter(|(side, _)| *side <= most);
        let first = sides.next()?;
        let rest = sides.take_while(|(side, _)| *side >= wanted);
        Some(rest.last().unwrap_or(first))
    }
}

/// A part of an image with its smaller sizes, made ready on another thread.
pub struct Block {
    wide: usize,
    high: usize,
    /// Never empty.
    levels: Vec<Vec<u8>>,
}

impl Block {
    /// None when `pixels` are not whole rows of `wide` pixels.
    pub fn new(wide: u32, pixels: Vec<u8>) -> Option<Self> {
        let wide = wide as usize;
        if wide == 0 || pixels.is_empty() || !pixels.len().is_multiple_of(wide * 4) {
            return None;
        }
        let high = pixels.len() / (wide * 4);
        let mut levels = vec![pixels];
        let mut side = wide;
        while wide == high && side > 1 && side.is_multiple_of(2) {
            let from = &levels[levels.len() - 1];
            let half = side / 2;
            let one = |i| mean(from, side, i % half, i / half);
            let level = (0..half * half).flat_map(one).collect();
            levels.push(level);
            side = half;
        }
        Some(Self { wide, high, levels })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.wide as u32, self.high as u32]
    }
}

/// What pixel `x`, `y` of the half size covers in an image `side` wide.
fn mean(from: &[u8], side: usize, x: usize, y: usize) -> [u8; 4] {
    let at = |x: usize, y: usize| (y * side + x) * 4;
    let four = [
        at(2 * x, 2 * y),
        at(2 * x + 1, 2 * y),
        at(2 * x, 2 * y + 1),
        at(2 * x + 1, 2 * y + 1),
    ];
    std::array::from_fn(|c| {
        let sum: u32 = four.iter().map(|i| u32::from(from[i + c])).sum();
        ((sum + 2) / 4) as u8
    })
}

/// An image of `side` pixels at half the size.
fn halved(from: &[u8], side: usize) -> Vec<u8> {
    let half = side / 2;
    let mut out = vec![0; half * half * 4];
    out.par_chunks_mut(half * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *to = mean(from, side, x, y);
            }
        });
    out
}

/// Sends a part of an image of the skin in one of its sizes to the card.
fn send(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    skin: &Skin,
    (z, level): (u32, u32),
    [x0, y0, x1, y1]: [u32; 4],
) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let side = u64::from(skin.size >> level);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d { x: x0, y: y0, z },
            aspect: wgpu::TextureAspect::All,
        },
        &skin.tiles[z as usize][level as usize],
        wgpu::TexelCopyBufferLayout {
            offset: (u64::from(y0) * side + u64::from(x0)) * 4,
            bytes_per_row: Some(side as u32 * 4),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width: x1 - x0,
            height: y1 - y0,
            depth_or_array_layers: 1,
        },
    );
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
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    /// What the shader has to know of the skin.
    skin: [f32; 4],
    /// The images of the skin, and which skin it is.
    images: Option<(u64, wgpu::Texture)>,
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
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let group = bind(device, &layout, &uniforms, &skin_texture(device, 1, 1, 1));
        let pipelines = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("view"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x2, 3 => Snorm16x2, 2 => Float32x2];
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
            layout,
            group,
            skin: [0.0; 4],
            images: None,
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

    /// Whether the card can hold `tiles` images of `size` × `size`.
    pub fn fits_skin(device: &wgpu::Device, size: u32, tiles: u32) -> bool {
        let limits = device.limits();
        size <= limits.max_texture_dimension_2d && tiles <= limits.max_texture_array_layers
    }

    /// Takes the images for [`Shading::Skin`].
    pub fn set_skin(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, skin: Option<&Skin>) {
        self.drawn = None;
        let skin = skin.filter(|s| Self::fits_skin(device, s.size, s.tiles.len() as u32));
        let Some(skin) = skin else {
            let none = skin_texture(device, 1, 1, 1);
            self.group = bind(device, &self.layout, &self.uniforms, &none);
            self.skin = [0.0; 4];
            self.images = None;
            return;
        };
        let count = skin.tiles.len() as u32;
        let levels = skin.size.ilog2() + 1;
        let texture = skin_texture(device, skin.size, count, levels);
        for z in 0..count {
            for level in 0..levels {
                let side = skin.size >> level;
                send(queue, &texture, skin, (z, level), [0, 0, side, side]);
            }
        }
        self.group = bind(device, &self.layout, &self.uniforms, &texture);
        let (kind, flip) = match skin.coat {
            Coat::Flat => (1.0, 0.0),
            Coat::Normal { flip_y } => (2.0, f32::from(flip_y)),
            Coat::Material { flip_y } => (3.0, f32::from(flip_y)),
        };
        let count = match skin.coat {
            Coat::Material { .. } => count / LAYERS as u32,
            _ => count,
        };
        self.skin = [kind, count as f32, flip, 0.0];
        self.images = Some((skin.number, texture));
    }

    /// Sends what [`Skin::patch`] has changed: images and the pixels of
    /// their largest size, from left, top to right, bottom. False when the
    /// card has another skin.
    pub fn patch_skin(
        &mut self,
        queue: &wgpu::Queue,
        skin: &Skin,
        places: &[(u32, [u32; 4])],
    ) -> bool {
        let Some((_, texture)) = self.images.as_ref().filter(|i| i.0 == skin.number) else {
            return false;
        };
        for (z, [x0, y0, x1, y1]) in places {
            let levels = skin.tiles.get(*z as usize).map_or(0, Vec::len) as u32;
            for level in 0..levels {
                let side = skin.size >> level;
                let end = |v: u32| (((v.max(1) - 1) >> level) + 1).min(side);
                let place = [x0 >> level, y0 >> level, end(*x1), end(*y1)];
                send(queue, texture, skin, (*z, level), place);
            }
        }
        self.drawn = None;
        true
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
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::bytes_of(&uniforms(view, size, self.skin)),
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.samples,
                    depth_slice: None,
                    resolve_target: Some(&target.drawn),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
            if !view.look.clear {
                pass.set_pipeline(&self.background);
                pass.draw(0..3, 0..1);
            }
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

fn skin_texture(device: &wgpu::Device, size: u32, tiles: u32, levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("skin"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: tiles,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    skin: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = skin.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("skin"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("view"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    })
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

fn uniforms(view: &View, size: [u32; 2], skin: [f32; 4]) -> Uniforms {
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
        skin,
        split: [
            view.look.split.unwrap_or(0.0) * size[0] as f32,
            f32::from(view.look.split.is_some()),
            0.0,
            0.0,
        ],
        light: view.look.place.light(view.look.turn),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_small_change_gives_what_a_new_skin_would() {
        let size = 32usize;
        let mut image: Vec<u8> = (0..size * size * 4).map(|i| (i * 7 % 251) as u8).collect();
        let mut skin = Skin::new(Coat::Flat, size as u32, vec![image.clone()]).unwrap();
        for ([x, y], side, high) in [([5, 9], 7, 3), ([24, 24], 8, 8), ([0, 0], 1, 1)] {
            let pixels: Vec<u8> = (0..side * high * 4).map(|i| (i * 13 % 256) as u8).collect();
            for (i, p) in pixels.chunks(4).enumerate() {
                let to = ((y + i / side) * size + x + i % side) * 4;
                image[to..to + 4].copy_from_slice(p);
            }
            let block = Block::new(side as u32, pixels).unwrap();
            skin.patch(0, [x as u32, y as u32], &block);
        }
        let new = Skin::new(Coat::Flat, size as u32, vec![image]).unwrap();
        assert_eq!(skin.tiles, new.tiles);
        // What does not fit is left alone.
        let nines = Block::new(8, vec![9; 8 * 4]).unwrap();
        skin.patch(0, [30, 0], &nines);
        skin.patch(3, [0, 0], &nines);
        assert!(Block::new(8, vec![9; 7]).is_none());
        assert_eq!(skin.tiles, new.tiles);
    }
}
