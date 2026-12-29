// SPDX-License-Identifier: Apache-2.0

//! Counting the textures of a graph. What did not change since the last time
//! is taken from there.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use glam::{Vec2, Vec3};
use peltit_texture::{Error, Field, Image, normals, pack, photo, unit};
use rayon::prelude::*;

use crate::noise::{chance, perlin, points, simplex};
use crate::{Baked, Channel, Graph, ImageKind, Kind, Mode, Noise, Op, Pattern, Refusal, Wear};

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("stopped")]
    Cancelled,
    #[error(transparent)]
    Graph(#[from] Refusal),
    #[error("node {0} lacks an input")]
    Input(u32),
    #[error("{map:?} is not baked, node {node} needs it")]
    NotBaked { node: u32, map: Baked },
    #[error("{0}")]
    Image(#[from] Error),
}

pub type Maps = BTreeMap<Channel, Arc<Image>>;

type Stamp = (PathBuf, Option<SystemTime>, u64);

/// Lays an image that repeats on a model; true for one that holds normals.
/// The number changes with what it does.
pub type Wrap = (u64, Arc<dyn Fn(&Image, bool) -> Image + Send + Sync>);

/// Keeps the textures of the last run.
#[derive(Default)]
pub struct Engine {
    made: HashMap<u64, Arc<Image>>,
    /// Files as they were read.
    files: HashMap<Stamp, Arc<Image>>,
    /// Baked maps of the asset, with green up in the normals, and a number
    /// that changes with them.
    baked: HashMap<Baked, (u64, Arc<Image>)>,
    /// What noises, patterns and images go through before all else.
    pub wrap: Option<Wrap>,
}

impl Engine {
    pub fn set_baked(&mut self, baked: HashMap<Baked, (u64, Arc<Image>)>) {
        self.baked = baked;
    }

    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.made.len()
    }

    /// The channels of the material as squares of `size` pixels.
    pub fn maps(
        &mut self,
        graph: &Graph,
        size: u32,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Maps, Failure> {
        let ends: Vec<(Channel, u32)> = graph
            .nodes
            .iter()
            .filter_map(|n| match n.op {
                // An end that nothing leads to is no channel.
                Op::Output { channel } if n.inputs.first()?.is_some() => Some((channel, n.id)),
                _ => None,
            })
            .collect();
        let ids: Vec<u32> = ends.iter().map(|e| e.1).collect();
        let mut made = self.run(graph, &ids, size, go_on)?;
        let of = |(channel, id)| Some((channel, made.remove(&id)?));
        Ok(ends.into_iter().filter_map(of).collect())
    }

    /// What single nodes give, for the small pictures on the canvas.
    pub fn run(
        &mut self,
        graph: &Graph,
        wanted: &[u32],
        size: u32,
        go_on: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<u32, Arc<Image>>, Failure> {
        let kinds = graph.kinds()?;
        let order = graph.order()?;
        let mut needed: std::collections::BTreeSet<u32> = wanted.iter().copied().collect();
        for id in order.iter().rev().filter(|i| graph.node(**i).is_some()) {
            if needed.contains(id) {
                let node = graph.node(*id).into_iter();
                needed.extend(node.flat_map(|n| n.inputs.iter().flatten()));
            }
        }
        let mut keys: BTreeMap<u32, u64> = BTreeMap::new();
        let mut done: BTreeMap<u32, Arc<Image>> = BTreeMap::new();
        for id in order.into_iter().filter(|i| needed.contains(i)) {
            if !go_on() {
                return Err(Failure::Cancelled);
            }
            let node = graph.node(id).ok_or(Refusal::Missing)?;
            for (socket, input) in node.op.sockets().iter().zip(&node.inputs) {
                if socket.needed && input.is_none() {
                    return Err(Failure::Input(id));
                }
            }
            let key = self.key(node, &keys, size);
            let image = match self.made.get(&key) {
                Some(old) => Arc::clone(old),
                None => {
                    let get = |i: usize| node.inputs.get(i).copied().flatten();
                    let inputs: Vec<Option<Arc<Image>>> =
                        (0..3).map(|i| done.get(&get(i)?).cloned()).collect();
                    let kind = kinds.get(&id).copied().unwrap_or(Kind::Grey);
                    let image = self.make(id, &node.op, &inputs, kind, size)?;
                    match self.wrap.as_ref().filter(|_| node.op.repeats()) {
                        Some((_, wrap)) => Arc::new(wrap(&image, kind == Kind::Normal)),
                        None => image,
                    }
                }
            };
            self.made.insert(key, Arc::clone(&image));
            keys.insert(id, key);
            done.insert(id, image);
        }
        // Of older runs only as much is kept as this one takes.
        let used: std::collections::HashSet<u64> = keys.into_values().collect();
        let mut spare = used.len();
        self.made.retain(|key, _| {
            used.contains(key) || {
                spare = spare.saturating_sub(1);
                spare > 0
            }
        });
        done.retain(|id, _| wanted.contains(id));
        Ok(done)
    }

    fn key(&self, node: &crate::Node, keys: &BTreeMap<u32, u64>, size: u32) -> u64 {
        let mut hash = DefaultHasher::new();
        size.hash(&mut hash);
        serde_json::to_vec(&node.op)
            .unwrap_or_default()
            .hash(&mut hash);
        for input in &node.inputs {
            input.and_then(|i| keys.get(&i)).hash(&mut hash);
        }
        match &node.op {
            Op::Image { path, .. } => stamp(path).hash(&mut hash),
            Op::Baked { map } => self.baked.get(map).map(|b| b.0).hash(&mut hash),
            _ => {}
        }
        if node.op.repeats() {
            self.wrap.as_ref().map(|w| w.0).hash(&mut hash);
        }
        hash.finish()
    }

    fn file(&mut self, path: &Path) -> Result<Arc<Image>, Error> {
        let stamp = stamp(path);
        if let Some(image) = self.files.get(&stamp) {
            return Ok(Arc::clone(image));
        }
        let image = Arc::new(Image::read(path)?);
        // The same file as it was before, and more than a material needs.
        self.files.retain(|s, _| s.0 != path);
        if self.files.len() >= 16 {
            self.files.clear();
        }
        self.files.insert(stamp, Arc::clone(&image));
        Ok(image)
    }

    fn make(
        &mut self,
        node: u32,
        op: &Op,
        inputs: &[Option<Arc<Image>>],
        kind: Kind,
        size: u32,
    ) -> Result<Arc<Image>, Failure> {
        let input = |i: usize| inputs.get(i).cloned().flatten().ok_or(Failure::Input(node));
        let grey = |image: &Image| {
            if image.channels == 1 {
                to_field(image)
            } else {
                Field::brightness(image)
            }
        };
        let channels = if kind == Kind::Grey { 1 } else { 3 };
        let image = match op {
            Op::Value { value } => filled(size, &[*value]),
            Op::Color { color } => filled(size, color),
            Op::Noise {
                noise,
                scale,
                octaves,
                rough,
                seed,
            } => noisy(size, *noise, *scale, *octaves, *rough, *seed),
            Op::Pattern {
                pattern,
                scale,
                detail,
                seed,
            } => Field::make(size, size, |x, y| {
                let at = (Vec2::new(x as f32, y as f32) + 0.5) / size as f32;
                patterned(*pattern, at, *scale as i32, *detail, *seed)
            })
            .image(),
            Op::Image { path, kind } => {
                let file = resized(&*self.file(path)?, size);
                match kind {
                    ImageKind::Grey => grey(&file).image(),
                    ImageKind::Red => pack::channel(&file, 0),
                    ImageKind::Green => pack::channel(&file, 1),
                    ImageKind::Blue => pack::channel(&file, 2),
                    ImageKind::Alpha if file.channels == 4 => pack::channel(&file, 3),
                    // Without alpha an image is whole everywhere.
                    ImageKind::Alpha => filled(size, &[1.0]),
                    ImageKind::Color | ImageKind::NormalGl => with_channels(&file, 3),
                    ImageKind::NormalDx => normals::flipped(&with_channels(&file, 3)),
                }
            }
            Op::Baked { map } => {
                let found = self.baked.get(map).map(|b| Arc::clone(&b.1));
                let found = found.ok_or(Failure::NotBaked { node, map: *map })?;
                with_channels(&resized(&found, size), channels)
            }
            Op::Levels {
                from,
                to,
                middle,
                invert,
            } => {
                let span = if (to - from).abs() < 1e-4 {
                    1e-4
                } else {
                    to - from
                };
                each(&*input(0)?, |v| {
                    let v = ((v - from) / span).clamp(0.0, 1.0).powf(*middle);
                    if *invert { 1.0 - v } else { v }
                })
            }
            Op::Ramp { stops } => ramp(&grey(&*input(0)?), stops),
            Op::Blend { mode, amount } => {
                let mask = inputs.get(2).cloned().flatten().map(|m| grey(&m));
                let below = with_channels(&*input(0)?, channels);
                let above = with_channels(&*input(1)?, channels);
                blended(&below, &above, mask.as_ref(), *mode, *amount)
            }
            Op::Tile { times, offset } => {
                let from = input(0)?;
                let times = Vec2::new(times[0] as f32, times[1] as f32);
                sampled(&from, |uv| uv * times + Vec2::from(*offset))
            }
            Op::Blur { radius } => {
                let from = input(0)?;
                let radius = radius / 1000.0 * size as f32;
                let planes: Vec<Field> = (0..from.channels)
                    .map(|c| plane(&from, c).blurred(radius))
                    .collect();
                joined(&planes)
            }
            Op::Warp { amount } => {
                let (from, by) = (input(0)?, grey(&*input(1)?));
                // Along the slope of the second input.
                let reach = (size / 128).max(1);
                sampled_at(&from, |x, y, uv| {
                    let (x, y, r) = (i64::from(x), i64::from(y), i64::from(reach));
                    let across = by.at(x + r, y) - by.at(x - r, y);
                    let down = by.at(x, y + r) - by.at(x, y - r);
                    uv + Vec2::new(across, down) * *amount * 0.5
                })
            }
            Op::Normal { slope, strength } => {
                photo::normal(&grey(&*input(0)?), *slope, *strength, 0.0, false)
            }
            Op::Combine { strength } => normals::combined(&*input(0)?, &*input(1)?, *strength, 1.0),
            Op::Wear {
                wear,
                amount,
                contrast,
                uneven,
            } => {
                let optional = |i: usize| inputs.get(i).cloned().flatten().map(|m| grey(&m));
                let curvature = grey(&*input(0)?);
                let (ao, noise) = (optional(1), optional(2));
                worn(
                    &curvature,
                    ao.as_ref(),
                    noise.as_ref(),
                    *wear,
                    [*amount, *contrast, *uneven],
                )
            }
            Op::Output { .. } => with_channels(&*input(0)?, channels),
        };
        Ok(Arc::new(image))
    }
}

fn stamp(path: &Path) -> Stamp {
    let about = std::fs::metadata(path).ok();
    let time = about.as_ref().and_then(|m| m.modified().ok());
    (path.to_owned(), time, about.map_or(0, |m| m.len()))
}

fn to_field(image: &Image) -> Field {
    plane(image, 0)
}

fn plane(image: &Image, channel: u8) -> Field {
    let n = usize::from(image.channels).max(1);
    let c = usize::from(channel).min(n - 1);
    Field {
        width: image.width,
        height: image.height,
        data: image
            .data
            .par_chunks(n)
            .map(|p| f32::from(p[c]) / 65535.0)
            .collect(),
    }
}

fn joined(planes: &[Field]) -> Image {
    let Some(first) = planes.first() else {
        return Image::default();
    };
    let n = planes.len();
    let mut out = Image::new(first.width, first.height, n as u8);
    out.data
        .par_chunks_mut(n)
        .enumerate()
        .for_each(|(i, pixel)| {
            for (to, plane) in pixel.iter_mut().zip(planes) {
                *to = unit(plane.data[i]);
            }
        });
    out
}

fn filled(size: u32, color: &[f32]) -> Image {
    let mut out = Image::new(size, size, color.len() as u8);
    let color: Vec<u16> = color.iter().map(|c| unit(*c)).collect();
    out.data
        .par_chunks_mut(color.len().max(1))
        .for_each(|p| p.copy_from_slice(&color));
    out
}

/// Grey becomes the same in all channels, colour becomes its brightness.
fn with_channels(image: &Image, wanted: u8) -> Image {
    if image.channels == wanted {
        return image.clone();
    }
    if wanted == 1 {
        return Field::brightness(image).image();
    }
    let n = usize::from(image.channels).max(1);
    let mut out = Image::new(image.width, image.height, wanted);
    out.data
        .par_chunks_mut(usize::from(wanted))
        .zip(image.data.par_chunks(n))
        .for_each(|(to, from)| {
            for (i, to) in to.iter_mut().enumerate() {
                *to = if n >= 3 { from[i.min(n - 1)] } else { from[0] };
            }
        });
    out
}

/// Fills an image by asking for the place in `from` of every pixel.
fn sampled_at(from: &Image, place: impl Fn(u32, u32, Vec2) -> Vec2 + Sync) -> Image {
    let mut out = Image::new(from.width, from.height, from.channels);
    let n = usize::from(from.channels).max(1);
    let size = Vec2::new(from.width as f32, from.height as f32);
    out.data
        .par_chunks_mut((from.width as usize * n).max(1))
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.chunks_mut(n).enumerate() {
                let uv = (Vec2::new(x as f32, y as f32) + 0.5) / size;
                let color = from.sample(place(x as u32, y as u32, uv)).to_array();
                for (to, v) in to.iter_mut().zip(color) {
                    *to = unit(v);
                }
            }
        });
    out
}

fn sampled(from: &Image, place: impl Fn(Vec2) -> Vec2 + Sync) -> Image {
    sampled_at(from, |_, _, uv| place(uv))
}

/// A square of `size`; when it gets smaller, each pixel is the mean of those
/// it stands for.
fn resized(from: &Image, size: u32) -> Image {
    if from.width == size && from.height == size {
        return from.clone();
    }
    let n = usize::from(from.channels).max(1);
    let mut out = Image::new(size, size, from.channels);
    let (steps_x, steps_y) = (
        from.width.div_ceil(size.max(1)).max(1),
        from.height.div_ceil(size.max(1)).max(1),
    );
    let share = 1.0 / (steps_x * steps_y) as f32;
    out.data
        .par_chunks_mut((size as usize * n).max(1))
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.chunks_mut(n).enumerate() {
                let mut sum = glam::Vec4::ZERO;
                for sy in 0..steps_y {
                    for sx in 0..steps_x {
                        let part = Vec2::new(
                            (sx as f32 + 0.5) / steps_x as f32,
                            (sy as f32 + 0.5) / steps_y as f32,
                        );
                        sum += from.sample((Vec2::new(x as f32, y as f32) + part) / size as f32);
                    }
                }
                for (to, v) in to.iter_mut().zip((sum * share).to_array()) {
                    *to = unit(v);
                }
            }
        });
    out
}

fn each(image: &Image, change: impl Fn(f32) -> f32 + Sync) -> Image {
    let mut out = image.clone();
    out.data
        .par_iter_mut()
        .for_each(|v| *v = unit(change(f32::from(*v) / 65535.0)));
    out
}

fn noisy(size: u32, noise: Noise, scale: u32, octaves: u32, rough: f32, seed: u32) -> Image {
    let value = |at: Vec2, cells: i32, seed: u32| match noise {
        Noise::Perlin => perlin(at, cells, seed) * 0.5 + 0.5,
        Noise::Simplex => simplex(at, cells, seed) * 0.5 + 0.5,
        Noise::Worley => points(at, cells, 1.0, seed).first,
        Noise::Voronoi => points(at, cells, 1.0, seed).own,
        Noise::Cracks => {
            let near = points(at, cells, 1.0, seed);
            ((near.second - near.first) * 4.0).min(1.0)
        }
    };
    Field::make(size, size, |x, y| {
        let at = (Vec2::new(x as f32, y as f32) + 0.5) / size as f32;
        let (mut sum, mut whole, mut share) = (0.0, 0.0, 1.0);
        let mut cells = scale;
        for octave in 0..octaves {
            // Finer than the pixels there is nothing to see.
            if octave > 0 && cells * 2 > size {
                break;
            }
            // Simplex closes only after an even number.
            let even = if noise == Noise::Simplex {
                cells + cells % 2
            } else {
                cells
            };
            sum += share * value(at * even as f32, even as i32, seed.wrapping_add(octave));
            whole += share;
            share *= rough;
            cells *= 2;
        }
        sum / whole
    })
    .image()
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn patterned(pattern: Pattern, at: Vec2, scale: i32, detail: f32, seed: u32) -> f32 {
    let cells = at * scale as f32;
    let cell = cells.floor();
    let part = cells - cell;
    match pattern {
        // An odd number of squares would not close.
        Pattern::Checker => {
            let cell = (at * (scale * 2) as f32).floor();
            (cell.x + cell.y).rem_euclid(2.0)
        }
        Pattern::Stripes => {
            let soft = detail * 0.25 + 1e-3;
            let away = (part.x - 0.5).abs();
            smooth((away - 0.25) / soft + 0.5)
        }
        Pattern::Gradient => 1.0 - (part.y * 2.0 - 1.0).abs(),
        Pattern::Bricks => {
            // Two rows of bricks twice as long as high.
            let rows = scale * 2;
            let row = (at.y * rows as f32).floor();
            let moved = at.x * scale as f32 + (row.rem_euclid(2.0)) * 0.5;
            let inside = Vec2::new(moved - moved.floor(), at.y * rows as f32 - row);
            // In heights of a brick, so joints are alike both ways.
            let edge = (inside.x.min(1.0 - inside.x) * 2.0).min(inside.y.min(1.0 - inside.y));
            let joint = detail * 0.25;
            let brick = (moved.floor() as i32).rem_euclid(scale);
            let shade = 0.65 + 0.35 * chance(brick, row as i32, seed);
            smooth((edge - joint) / 0.05 + 0.5) * shade
        }
        Pattern::Wood => {
            // Long fibres: a noise that is stretched along the board.
            let bent = wrapped_perlin(at, scale, 2, seed) * 0.6;
            let rings = (at.x * scale as f32 + bent * 2.0).fract().abs();
            let ring = smooth((rings - 0.5).abs() * 2.0);
            let fibre = wrapped_perlin(at, scale * 24, 4, seed ^ 7) * 0.5 + 0.5;
            (ring * (1.0 - detail * 0.5) + fibre * detail * 0.5).clamp(0.0, 1.0)
        }
        Pattern::Metal => {
            let fine = wrapped_perlin(at, scale * 32, 2, seed);
            let wide = wrapped_perlin(at, scale * 6, 1, seed ^ 3);
            (0.5 + (fine * 0.7 + wide * 0.3) * detail).clamp(0.0, 1.0)
        }
    }
}

/// Perlin noise with other numbers of cells across and down; both close.
fn wrapped_perlin(at: Vec2, across: i32, down: i32, seed: u32) -> f32 {
    let across = across.max(1);
    let down = down.max(1);
    // Rows of one noise with the period `across`, mixed between them.
    let y = at.y * down as f32;
    let row = y.floor();
    let line = |r: i32| {
        let r = r.rem_euclid(down) as u32;
        let own = seed.wrapping_add(r.wrapping_mul(7919));
        perlin(Vec2::new(at.x * across as f32, 0.5), across, own)
    };
    let t = smooth(y - row);
    line(row as i32) * (1.0 - t) + line(row as i32 + 1) * t
}

fn ramp(from: &Field, stops: &[(f32, [f32; 3])]) -> Image {
    let mut stops = stops.to_vec();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let color = |v: f32| -> Vec3 {
        let next = stops.partition_point(|s| s.0 <= v);
        let above = stops.get(next).or(stops.last());
        let below = stops.get(next.wrapping_sub(1)).or(stops.first());
        let (Some(a), Some(b)) = (below, above) else {
            return Vec3::ZERO;
        };
        let t = ((v - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
        Vec3::from(a.1).lerp(Vec3::from(b.1), t)
    };
    let mut out = Image::new(from.width, from.height, 3);
    out.data
        .par_chunks_mut(3)
        .zip(&from.data)
        .for_each(|(to, v)| to.copy_from_slice(&color(*v).to_array().map(unit)));
    out
}

fn blended(below: &Image, above: &Image, mask: Option<&Field>, mode: Mode, amount: f32) -> Image {
    let n = usize::from(below.channels).max(1);
    let mut out = below.clone();
    out.data
        .par_chunks_mut(n)
        .zip(above.data.par_chunks(n))
        .enumerate()
        .for_each(|(i, (to, above))| {
            let share = amount * mask.and_then(|m| m.data.get(i)).copied().unwrap_or(1.0);
            for (to, b) in to.iter_mut().zip(above) {
                let (a, b) = (f32::from(*to) / 65535.0, f32::from(*b) / 65535.0);
                *to = unit(a + (mode.of(a, b) - a) * share);
            }
        });
    out
}

/// `curvature` is a half where the surface is flat and more at edges.
fn worn(
    curvature: &Field,
    ao: Option<&Field>,
    noise: Option<&Field>,
    wear: Wear,
    [amount, contrast, uneven]: [f32; 3],
) -> Image {
    let soft = (1.0 - contrast) * 0.4 + 0.01;
    // Curvature is mostly small, so the first steps count more.
    let from = (1.0 - amount).powi(2) + soft;
    let mut out = curvature.clone();
    out.data.par_iter_mut().enumerate().for_each(|(i, v)| {
        let at = |f: Option<&Field>| f.and_then(|f| f.data.get(i)).copied();
        let base = match wear {
            Wear::Edges => (*v - 0.5) * 2.0,
            Wear::Dirt => ((0.5 - *v) * 2.0).max(1.0 - at(ao).unwrap_or(1.0)),
        };
        let broken = base + (at(noise).unwrap_or(0.5) - 0.5) * uneven;
        *v = smooth((broken - from + soft) / (soft * 2.0)) * (amount * 20.0).min(1.0);
    });
    out.image()
}
