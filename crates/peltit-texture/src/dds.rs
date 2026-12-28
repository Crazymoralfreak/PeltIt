// SPDX-License-Identifier: Apache-2.0

//! DDS: blocks of 4 × 4 pixels as graphics cards read them, with small
//! copies. BC7 for colour and masks, BC5 for normals, BC4 for grey maps.

use std::io::Write;

use glam::Vec4;
use rayon::prelude::*;

use crate::write::{Holds, byte};
use crate::{Image, to_linear, to_srgb, unit};

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Bc4,
    Bc5,
    Bc7,
}

impl Block {
    fn bytes(self) -> usize {
        if self == Block::Bc4 { 8 } else { 16 }
    }
}

pub(crate) fn write(image: &Image, out: &mut impl Write, holds: Holds) -> std::io::Result<()> {
    let kind = match (holds, image.channels) {
        (Holds::Normal, 3..) => Block::Bc5,
        (_, 1) => Block::Bc4,
        _ => Block::Bc7,
    };
    let levels = image.width.max(image.height).max(1).ilog2() + 1;
    let first = blocks_of(image.width, image.height) * kind.bytes();
    let mut head: Vec<u32> = vec![0; 32];
    head[0] = u32::from_le_bytes(*b"DDS ");
    head[1] = 124;
    // Caps, height, width, format, number of levels, size of the first.
    head[2] = 0x1 | 0x2 | 0x4 | 0x1000 | 0x2_0000 | 0x8_0000;
    head[3] = image.height;
    head[4] = image.width;
    head[5] = u32::try_from(first).unwrap_or(0);
    head[7] = levels;
    head[19] = 32;
    head[20] = 0x4;
    head[21] = u32::from_le_bytes(*b"DX10");
    // Texture with levels.
    head[27] = 0x1000 | 0x8 | 0x40_0000;
    let format = match kind {
        Block::Bc4 => 80,
        Block::Bc5 => 83,
        Block::Bc7 if holds == Holds::Color => 99,
        Block::Bc7 => 98,
    };
    // The format, two dimensions, no flags, one image, alpha unknown.
    head.extend([format, 3, 0, 1, 0]);
    let head: Vec<u8> = head.iter().flat_map(|v| v.to_le_bytes()).collect();
    out.write_all(&head)?;
    out.write_all(&encode(image, kind))?;
    let mut small = std::borrow::Cow::Borrowed(image);
    for _ in 1..levels {
        small = std::borrow::Cow::Owned(half(&small, holds));
        out.write_all(&encode(&small, kind))?;
    }
    Ok(())
}

fn blocks_of(w: u32, h: u32) -> usize {
    w.div_ceil(4) as usize * h.div_ceil(4) as usize
}

/// The image at half its size.
fn half(image: &Image, holds: Holds) -> Image {
    let (w, h) = ((image.width / 2).max(1), (image.height / 2).max(1));
    let mut out = Image::new(w, h, image.channels);
    let n = usize::from(image.channels).max(1);
    let rows = out.data.par_chunks_mut(w as usize * n).enumerate();
    rows.for_each(|(y, row)| {
        for (x, to) in row.chunks_mut(n).enumerate() {
            let mut sum = Vec4::ZERO;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let x = (x as u32 * 2 + dx).min(image.width - 1);
                let y = (y as u32 * 2 + dy).min(image.height - 1);
                for (c, v) in image.pixel(x, y).iter().enumerate() {
                    let v = f32::from(*v) / 65535.0;
                    // Colours are mixed as light.
                    let light = holds == Holds::Color && c < 3;
                    let v = if light { to_linear(v) } else { v };
                    sum[c] += v / 4.0;
                }
            }
            if holds == Holds::Normal && n >= 3 {
                let v = sum.truncate() * 2.0 - 1.0;
                sum = (v.normalize_or(glam::Vec3::Z) * 0.5 + 0.5).extend(sum.w);
            }
            for (c, to) in to.iter_mut().enumerate() {
                let light = holds == Holds::Color && c < 3;
                *to = unit(if light { to_srgb(sum[c]) } else { sum[c] });
            }
        }
    });
    out
}

fn encode(image: &Image, kind: Block) -> Vec<u8> {
    let across = image.width.div_ceil(4) as usize;
    let mut out = vec![0; blocks_of(image.width, image.height) * kind.bytes()];
    let rows = out.par_chunks_mut((across * kind.bytes()).max(1));
    rows.enumerate().for_each(|(by, row)| {
        for (bx, to) in row.chunks_mut(kind.bytes()).enumerate() {
            let pixels: [Vec4; 16] = std::array::from_fn(|i| {
                let x = (bx * 4 + i % 4).min(image.width as usize - 1);
                let y = (by * 4 + i / 4).min(image.height as usize - 1);
                let p = image.pixel(x as u32, y as u32);
                let v = |c: usize| p.get(c).map_or(255.0, |v| f32::from(byte(*v)));
                Vec4::new(v(0), v(1), v(2), v(3))
            });
            match kind {
                Block::Bc4 => to.copy_from_slice(&bc4(&pixels.map(|p| p.x))),
                Block::Bc5 => {
                    to[..8].copy_from_slice(&bc4(&pixels.map(|p| p.x)));
                    to[8..].copy_from_slice(&bc4(&pixels.map(|p| p.y)));
                }
                Block::Bc7 => to.copy_from_slice(&bc7(&pixels)),
            }
        }
    });
    out
}

/// Two values and six between them.
fn bc4(values: &[f32; 16]) -> [u8; 8] {
    let high = values.iter().copied().fold(0.0, f32::max);
    let low = values.iter().copied().fold(255.0, f32::min);
    let mut bits = 0u64;
    if high > low {
        for (i, v) in values.iter().enumerate() {
            // Steps down from the high end; the ends have the numbers 0, 1.
            let step = ((high - v) / (high - low) * 7.0).round() as u64;
            let index = match step {
                0 => 0,
                7 => 1,
                s => s + 1,
            };
            bits |= index << (i * 3);
        }
    }
    let mut out = [0; 8];
    (out[0], out[1]) = (high as u8, low as u8);
    out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    out
}

/// The shares of the second end, in 64ths.
const WEIGHTS: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// Mode 6: one line through the colours of the block, 16 places on it.
fn bc7(pixels: &[Vec4; 16]) -> [u8; 16] {
    let mean = pixels.iter().sum::<Vec4>() / 16.0;
    // The direction in which the colours differ most.
    let mut axis = pixels
        .iter()
        .map(|p| *p - mean)
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or(Vec4::ZERO);
    for _ in 0..4 {
        let next: Vec4 = pixels
            .iter()
            .map(|p| (*p - mean) * (*p - mean).dot(axis))
            .sum();
        axis = next.normalize_or_zero();
    }
    let along = pixels.map(|p| (p - mean).dot(axis));
    let low = along.iter().copied().fold(f32::MAX, f32::min);
    let high = along.iter().copied().fold(f32::MIN, f32::max);
    let mut best = Line::new(pixels, mean + axis * low, mean + axis * high);
    // The ends that suit the places which were chosen, twice.
    for _ in 0..2 {
        let Some((a, b)) = best.refit(pixels) else {
            break;
        };
        let next = Line::new(pixels, a, b);
        if next.error >= best.error {
            break;
        }
        best = next;
    }
    best.bits()
}

struct Line {
    /// Seven bits for each channel, and the last bit they share.
    ends: [([u32; 4], u32); 2],
    places: [usize; 16],
    error: f32,
}

fn end(v: Vec4) -> ([u32; 4], u32) {
    let with = |bit: u32| {
        let q = v.to_array().map(|x| {
            let x = ((x - bit as f32) / 2.0).round();
            x.clamp(0.0, 127.0) as u32
        });
        let error = value((q, bit)).distance_squared(v);
        ((q, bit), error)
    };
    let (zero, one) = (with(0), with(1));
    if one.1 < zero.1 { one.0 } else { zero.0 }
}

fn value((q, bit): ([u32; 4], u32)) -> Vec4 {
    Vec4::from_array(q.map(|x| (x * 2 + bit) as f32))
}

impl Line {
    fn new(pixels: &[Vec4; 16], a: Vec4, b: Vec4) -> Self {
        let ends = [end(a), end(b)];
        let (a, b) = (value(ends[0]), value(ends[1]));
        let steps = WEIGHTS.map(|w| ((a * (64 - w) as f32 + b * w as f32 + 32.0) / 64.0).floor());
        let mut error = 0.0;
        let places = pixels.map(|p| {
            let far = |s: &Vec4| s.distance_squared(p);
            let all = steps.iter().map(far).enumerate();
            let (place, e) = all.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
            error += e;
            place
        });
        Self {
            ends,
            places,
            error,
        }
    }

    /// The best ends for the places, by least squares.
    fn refit(&self, pixels: &[Vec4; 16]) -> Option<(Vec4, Vec4)> {
        let (mut aa, mut ab, mut bb) = (0.0, 0.0, 0.0);
        let (mut ap, mut bp) = (Vec4::ZERO, Vec4::ZERO);
        for (p, place) in pixels.iter().zip(self.places) {
            let b = WEIGHTS[place] as f32 / 64.0;
            let a = 1.0 - b;
            aa += a * a;
            ab += a * b;
            bb += b * b;
            ap += *p * a;
            bp += *p * b;
        }
        let d = aa * bb - ab * ab;
        (d.abs() > 1e-4).then(|| ((ap * bb - bp * ab) / d, (bp * aa - ap * ab) / d))
    }

    fn bits(mut self) -> [u8; 16] {
        // The first place has one bit less: it must be in the lower half.
        if self.places[0] > 7 {
            self.ends.swap(0, 1);
            self.places = self.places.map(|p| 15 - p);
        }
        let mut out = 1u128 << 6;
        let mut at = 7;
        let mut put = |v: u32, n: u32| {
            out |= u128::from(v) << at;
            at += n;
        };
        for c in 0..4 {
            put(self.ends[0].0[c], 7);
            put(self.ends[1].0[c], 7);
        }
        put(self.ends[0].1, 1);
        put(self.ends[1].1, 1);
        for (i, place) in self.places.iter().enumerate() {
            put(*place as u32, if i == 0 { 3 } else { 4 });
        }
        out.to_le_bytes()
    }
}
