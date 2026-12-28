// SPDX-License-Identifier: Apache-2.0

//! Work on maps of normals.

use glam::Vec3;
use rayon::prelude::*;

use crate::{Image, unit};

pub(crate) fn encode(n: Vec3) -> [u16; 3] {
    let n = n.try_normalize().unwrap_or(Vec3::Z);
    (n * 0.5 + 0.5).to_array().map(unit)
}

fn decode(pixel: &[u16]) -> Vec3 {
    let v = |i: usize| f32::from(pixel.get(i).copied().unwrap_or(32768)) / 65535.0 * 2.0 - 1.0;
    let (x, y) = (v(0), v(1));
    match pixel.len() {
        3 | 4 => Vec3::new(x, y, v(2)),
        _ => Vec3::Z,
    }
}

fn changed(map: &Image, change: impl Fn(u32, u32, Vec3) -> Vec3 + Sync) -> Image {
    let mut out = map.clone();
    let n = usize::from(map.channels);
    if n < 3 || map.width == 0 {
        return out;
    }
    out.data
        .par_chunks_mut(map.width as usize * n)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, pixel) in row.chunks_mut(n).enumerate() {
                let new = encode(change(x as u32, y as u32, decode(pixel)));
                pixel[..3].copy_from_slice(&new);
            }
        });
    out
}

/// From OpenGL to DirectX or back.
pub fn flipped(map: &Image) -> Image {
    let mut out = map.clone();
    let n = usize::from(map.channels);
    if n >= 3 {
        out.data
            .par_chunks_mut(n)
            .for_each(|pixel| pixel[1] = 65535 - pixel[1]);
    }
    out
}

/// Every normal has the length 1 again and looks out of the surface.
pub fn normalized(map: &Image) -> Image {
    changed(map, |_, _, n| Vec3::new(n.x, n.y, n.z.max(1e-3)))
}

/// The relief of `detail`, `repeats` times over the map, laid on `base`.
/// Both must look the same way in green.
pub fn combined(base: &Image, detail: &Image, strength: f32, repeats: f32) -> Image {
    if detail.channels < 3 {
        return base.clone();
    }
    let size = glam::Vec2::new(base.width as f32, base.height as f32);
    changed(base, |x, y, n| {
        let uv = (glam::Vec2::new(x as f32, y as f32) + 0.5) / size * repeats;
        let d = detail.sample(uv).truncate() * 2.0 - 1.0;
        let d = Vec3::new(d.x * strength, d.y * strength, d.z.max(1e-3)).normalize();
        // Turns the detail so that its plane is the one of the base.
        let t = Vec3::new(n.x, n.y, n.z + 1.0);
        let u = Vec3::new(-d.x, -d.y, d.z);
        if t.z < 1e-3 {
            n
        } else {
            t * (t.dot(u) / t.z) - u
        }
    })
}

/// Which way green looks in a map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guess {
    pub directx: bool,
    /// From 0, cannot tell, to 1.
    pub sure: f32,
}

/// A real relief has the same height whichever way one walks around a pixel.
/// That holds for one direction of green only.
pub fn guess(map: &Image) -> Option<Guess> {
    if map.channels < 3 || map.width < 8 || map.height < 8 {
        return None;
    }
    // A part of the rows is enough to tell.
    let step = (map.height / 512).max(1);
    let slope = |x: u32, y: u32| {
        let n = decode(map.pixel(x, y));
        let z = n.z.max(0.1);
        (f64::from(-n.x / z), f64::from(n.y / z))
    };
    let (opengl, directx) = (0..(map.height - 1) / step)
        .into_par_iter()
        .map(|row| {
            let y = row * step;
            let mut sums = (0.0, 0.0);
            for x in 0..map.width - 1 {
                let (a, b) = (slope(x, y), slope(x + 1, y));
                let (c, d) = (slope(x, y + 1), slope(x + 1, y + 1));
                let down = (c.0 + d.0) - (a.0 + b.0);
                let across = (b.1 + d.1) - (a.1 + c.1);
                sums.0 += (down - across).powi(2);
                sums.1 += (down + across).powi(2);
            }
            sums
        })
        .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    let (less, more) = (opengl.min(directx), opengl.max(directx));
    // Rounding to 8 bits alone makes this much in every pixel.
    let rows = f64::from((map.height - 1) / step);
    if more < 1e-4 * rows * f64::from(map.width) {
        return None;
    }
    Some(Guess {
        directx: directx < opengl,
        sure: (1.0 - less / more) as f32,
    })
}
