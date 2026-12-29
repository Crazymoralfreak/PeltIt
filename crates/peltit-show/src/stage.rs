// SPDX-License-Identifier: Apache-2.0

//! A model on its own ground, seen by a camera that keeps all of it in the
//! picture while it turns.

use std::sync::LazyLock;

use glam::{DQuat, DVec2, DVec3, Vec3};
use peltit_render::camera::Projection;
use peltit_render::wgpu;
use peltit_render::{Camera, Look, Shading, Skin, Surface, View, Viewport};
use peltit_settings::{Show, ShowBack, ShowDress, ShowWhat};
use peltit_texture::{to_linear, to_srgb};
use peltit_ui_kit::ViewportPalette;
use rayon::prelude::*;

use crate::floor::Floor;
use crate::{Error, Shot};

/// The model is looked at from this many sides to find its place.
const LOOKS: usize = 48;
/// More points say nothing new about where the model ends.
const POINTS: usize = 40_000;

/// Four bytes for a pixel: sRGB, and how solid it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Picture {
    pub fn png(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let mut file = png::Encoder::new(&mut out, self.width, self.height);
        file.set_depth(png::BitDepth::Eight);
        let solid = self.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        file.set_color(if solid {
            png::ColorType::Rgb
        } else {
            png::ColorType::Rgba
        });
        file.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let failed = |e: png::EncodingError| Error::File(std::io::Error::other(e));
        let mut file = file.write_header().map_err(failed)?;
        if solid {
            let three = self
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]]);
            let three: Vec<u8> = three.collect();
            file.write_image_data(&three).map_err(failed)?;
        } else {
            file.write_image_data(&self.pixels).map_err(failed)?;
        }
        file.finish().map_err(failed)?;
        Ok(out)
    }
}

/// What the place of the camera depends on.
type Placing = (Show, Camera);

pub struct Stage {
    device: wgpu::Device,
    queue: wgpu::Queue,
    viewport: Viewport,
    middle: DVec3,
    points: Vec<Vec3>,
    floor: Floor,
    skinned: bool,
    /// The camera for the last question.
    placed: Option<(Placing, Camera)>,
}

impl Stage {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: &Surface,
        skin: Option<&Skin>,
    ) -> Result<Self, Error> {
        let fits = skin.is_none_or(|s| Viewport::fits_skin(&device, s.size(), s.images()));
        if !Viewport::fits(&device, surface) || !fits {
            return Err(Error::TooLarge);
        }
        let step = surface.vertices.len().div_ceil(POINTS).max(1);
        let points = surface.vertices.iter().step_by(step);
        let points = points.map(|v| Vec3::from(v.position)).collect();
        let made = guarded(&device, || {
            let mut viewport = Viewport::new(&device);
            viewport.set_surface(&device, Some(surface));
            viewport.set_skin(&device, &queue, skin);
            Ok(viewport)
        })?;
        Ok(Self {
            viewport: made,
            middle: surface.sphere().0,
            points,
            floor: Floor::new(surface),
            skinned: skin.is_some(),
            placed: None,
            device,
            queue,
        })
    }

    /// Whether the model has materials to show.
    pub fn is_dressed(&self) -> bool {
        self.skinned
    }

    /// The picture `number` of all that `shot` asks for.
    pub fn frame(&mut self, shot: &Shot, number: u32) -> Result<Picture, Error> {
        let shot = shot.sound();
        let mut first = shot;
        if let Some(side) = shot.side(number) {
            first.camera.set_view(side);
        }
        self.look(&first, shot.way(number), 2)
    }

    /// The picture after a part `way` of the turn; `fine`: each of its
    /// pixels is counted from so many squared.
    pub fn look(&mut self, shot: &Shot, way: f64, fine: u32) -> Result<Picture, Error> {
        let how = shot.how;
        let (width, height) = (how.width, how.height);
        let mut camera = self.placed(shot);
        let angle = way * std::f64::consts::TAU * if how.clockwise { 1.0 } else { -1.0 };
        let mut light = shot.turn;
        if how.light {
            light += angle as f32;
        } else {
            // The camera and the light go around, so the model turns.
            camera.yaw = (camera.yaw + angle).rem_euclid(std::f64::consts::TAU);
            let off = DQuat::from_rotation_y(angle) * (camera.target - self.middle);
            camera.target = self.middle + off;
            light += angle as f32;
        }
        let limit = self.device.limits().max_texture_dimension_2d;
        // Thin lines would fade.
        let fine = if how.dress == ShowDress::Wires {
            1
        } else {
            fine
        };
        let fine = if width.max(height) * fine > limit {
            1
        } else {
            fine
        };
        if width.max(height) > limit {
            return Err(Error::TooLarge);
        }
        let palette = ViewportPalette::PICTURE;
        let view = View {
            camera,
            look: Look {
                palette,
                marked: palette.faces,
                seam: palette.faces,
                pointed: palette.faces,
                shading: Shading::Material,
                wires: how.dress == ShowDress::Wires,
                grid: false,
                place: shot.place,
                turn: light,
                // Past the right edge: all of it is clay.
                split: (how.dress != ShowDress::Material).then_some(2.0),
                clear: true,
            },
            size: [width * fine, height * fine],
            pixels_per_point: fine as f32,
        };
        let (device, queue, viewport) = (&self.device, &self.queue, &mut self.viewport);
        let raw = guarded(device, || {
            viewport.draw(device, queue, &view);
            read(device, queue, viewport.texture())
        })?;
        Ok(laid(&raw, &how, fine, &camera, &self.floor))
    }

    fn placed(&mut self, shot: &Shot) -> Camera {
        let ask = (shot.how, shot.camera);
        if let Some((last, camera)) = &self.placed
            && *last == ask
        {
            return *camera;
        }
        let camera = if shot.how.whole {
            self.whole(shot)
        } else {
            shot.camera
        };
        self.placed = Some((ask, camera));
        camera
    }

    /// As near as the model may come without leaving the picture.
    fn whole(&self, shot: &Shot) -> Camera {
        let how = &shot.how;
        let turning = how.what == ShowWhat::Turn && !how.light;
        let looks = if turning { LOOKS } else { 1 };
        let mut camera = shot.camera;
        camera.target = self.middle;
        let half = match camera.projection {
            Projection::Perspective { fov_y } => (fov_y / 2.0).tan(),
            Projection::Orthographic => 20f64.to_radians().tan(),
        } * (1.0 - f64::from(how.margin) / 50.0).max(0.1);
        let near = matches!(camera.projection, Projection::Perspective { .. });
        let side = half * f64::from(how.width) / f64::from(how.height);
        // How far the eye must be, and by how much the model is off the
        // middle of the picture, to the right and up.
        let measure = |camera: &Camera| {
            let each = (0..looks).into_par_iter().map(|i| {
                let mut c = *camera;
                c.yaw += i as f64 / looks as f64 * std::f64::consts::TAU;
                let ((right, up), back) = (c.right_up(), c.back());
                let mut far = 0f64;
                let mut ends = [[f64::MAX, f64::MIN]; 2];
                for p in &self.points {
                    let p = p.as_dvec3() - c.target;
                    let (x, y) = (p.dot(right), p.dot(up));
                    let z = if near { p.dot(back) } else { 0.0 };
                    far = far.max((x.abs() / side).max(y.abs() / half) + z);
                    let depth = (camera.distance - z).max(camera.distance * 0.05);
                    for (end, v) in ends.iter_mut().zip([x, y]) {
                        let v = if near { v / depth * camera.distance } else { v };
                        *end = [end[0].min(v), end[1].max(v)];
                    }
                }
                (far, ends)
            });
            let none = || (0f64, [[f64::MAX, f64::MIN]; 2]);
            each.reduce(none, |a, b| {
                let join = |i: usize| [a.1[i][0].min(b.1[i][0]), a.1[i][1].max(b.1[i][1])];
                (a.0.max(b.0), [join(0), join(1)])
            })
        };
        if self.points.is_empty() {
            return camera;
        }
        camera.distance = measure(&camera).0.max(1e-4);
        for _ in 0..6 {
            let (_, [x, y]) = measure(&camera);
            let (right, up) = camera.right_up();
            let (x, y) = ((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
            if turning {
                // It turns around its own middle, so only up and down.
                camera.target.y += y * up.y;
            } else {
                camera.target += right * x + up * y;
            }
            camera.distance = measure(&camera).0.max(1e-4);
        }
        camera
    }
}

/// Runs `work` and turns what the card says into an error.
fn guarded<T>(device: &wgpu::Device, work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let wrong = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let done = work();
    let wrong = pollster::block_on(wrong.pop());
    let memory = pollster::block_on(memory.pop());
    if memory.is_some() {
        return Err(Error::TooLarge);
    }
    match wrong {
        Some(e) => Err(Error::Card(e.to_string())),
        None => done,
    }
}

/// What was drawn, row after row.
fn read(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    from: Option<&wgpu::Texture>,
) -> Result<Vec<u8>, Error> {
    let from = from.ok_or_else(|| Error::Card("nothing was drawn".into()))?;
    let size = from.size();
    let row = size.width * 4;
    let wide = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("picture"),
        size: u64::from(wide) * u64::from(size.height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        from.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(wide),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    let (send, done) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| {
        let _ = send.send(r);
    });
    let failed = |e: &dyn std::fmt::Display| Error::Card(e.to_string());
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| failed(&e))?;
    done.recv()
        .map_err(|e| failed(&e))?
        .map_err(|e| failed(&e))?;
    let mapped = buffer.get_mapped_range(..).map_err(|e| failed(&e))?;
    let mut out = vec![0; row as usize * size.height as usize];
    let rows = out
        .par_chunks_mut(row as usize)
        .zip(mapped.par_chunks(wide as usize));
    rows.for_each(|(to, from)| to.copy_from_slice(&from[..row as usize]));
    Ok(out)
}

/// Bytes of sRGB as light.
static LIGHT: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| to_linear(i as f32 / 255.0)));

/// Which of 64 pixels in a square is rounded up first.
pub fn bayer(x: usize, y: usize) -> f32 {
    let (x, y) = (x & 7, y & 7);
    let v = (0..3).fold(0, |v, bit| {
        let (a, b) = (x >> bit & 1, y >> bit & 1);
        v << 2 | (a ^ b) << 1 | b
    });
    (v as f32 + 0.5) / 64.0
}

/// Makes the picture smaller by `fine` and lays the background under it.
fn laid(raw: &[u8], how: &Show, fine: u32, camera: &Camera, floor: &Floor) -> Picture {
    let (width, height, fine) = (how.width as usize, how.height as usize, fine as usize);
    let share = 1.0 / (fine * fine) as f32;
    let shadow = how.shadow as f32 / 100.0;
    let clear = how.back == ShowBack::Clear;
    let colours = how.colours.map(|c| c.map(|v| f32::from(v) / 255.0));
    let mut pixels = vec![0u8; width * height * 4];
    pixels
        .par_chunks_mut(width * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let t = match how.back {
                ShowBack::Shades => (y as f32 + 0.5) / height as f32,
                _ => 0.0,
            };
            let back: [f32; 3] = std::array::from_fn(|c| {
                to_linear(colours[0][c] + (colours[1][c] - colours[0][c]) * t)
            });
            for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let mut sum = [0f32; 4];
                for sy in 0..fine {
                    let at = ((y * fine + sy) * width * fine + x * fine) * 4;
                    for p in raw[at..at + fine * 4].as_chunks::<4>().0 {
                        for c in 0..3 {
                            sum[c] += LIGHT[usize::from(p[c])];
                        }
                        sum[3] += f32::from(p[3]) / 255.0;
                    }
                }
                let [r, g, b, solid] = sum.map(|v| v * share);
                let mut dark = 0.0;
                if shadow > 0.0 && solid < 0.999 {
                    let at = DVec2::new(
                        x as f64 + 0.5 - width as f64 / 2.0,
                        y as f64 + 0.5 - height as f64 / 2.0,
                    );
                    let (from, along) = camera.ray(at, width as f64, height as f64);
                    dark = floor.under(from, along) * shadow;
                }
                let rest = 1.0 - solid;
                let (light, solid) = if clear {
                    let whole = solid + dark * rest;
                    let full = if whole > 0.0 { 1.0 / whole } else { 0.0 };
                    ([r, g, b].map(|v| v * full), whole)
                } else {
                    let under = rest * (1.0 - dark);
                    let v = [
                        r + back[0] * under,
                        g + back[1] * under,
                        b + back[2] * under,
                    ];
                    (v, 1.0)
                };
                // Smooth shades have more steps than a byte can tell.
                let nudge = bayer(x, y) - 0.5;
                for c in 0..3 {
                    let v = to_srgb(light[c].clamp(0.0, 1.0)) * 255.0;
                    out[c] = (v + nudge * 0.98).round().clamp(0.0, 255.0) as u8;
                }
                out[3] = (solid * 255.0).round() as u8;
            }
        });
    Picture {
        width: how.width,
        height: how.height,
        pixels,
    }
}
