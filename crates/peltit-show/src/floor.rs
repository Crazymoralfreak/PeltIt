// SPDX-License-Identifier: Apache-2.0

//! The soft shadow a model leaves on the ground: dark where it stands, and
//! fainter the higher it hangs.

use glam::{DVec3, Vec2, Vec3};
use peltit_render::Surface;
use rayon::prelude::*;

/// Cells along a side.
const SIDE: usize = 256;

pub struct Floor {
    pub height: f64,
    corner: Vec2,
    cell: f32,
    dark: Vec<f32>,
}

/// Three passes of a mean over `2 r + 1` cells are almost a bell.
fn blurred(mut from: Vec<f32>, r: usize) -> Vec<f32> {
    let share = 1.0 / (2 * r + 1) as f32;
    for _ in 0..3 {
        for _ in 0..2 {
            // Along the rows, and turned over: twice is both ways.
            let mut to = vec![0.0; SIDE * SIDE];
            to.par_chunks_mut(SIDE).enumerate().for_each(|(x, out)| {
                let at = |y: isize| {
                    let inside = (0..SIDE as isize).contains(&y);
                    if inside {
                        from[x * SIDE + y as usize]
                    } else {
                        0.0
                    }
                };
                let r = r as isize;
                let mut sum: f32 = (-r..=r).map(at).sum();
                for (y, o) in out.iter_mut().enumerate() {
                    *o = sum * share;
                    let y = y as isize;
                    sum += at(y + r + 1) - at(y - r);
                }
            });
            let row = |y: usize| (0..SIDE).map(move |x| (x, y));
            from = (0..SIDE)
                .flat_map(row)
                .map(|(x, y)| to[x * SIDE + y])
                .collect();
        }
    }
    from
}

impl Floor {
    pub fn new(surface: &Surface) -> Self {
        let (low, high) = (surface.low, surface.high);
        let size = high - low;
        let reach = size.x.max(size.z).max(size.y * 0.5).max(1e-6);
        let side = reach * 2.6;
        let middle = Vec2::new(low.x + high.x, low.z + high.z) / 2.0;
        let (corner, cell) = (middle - side / 2.0, side / SIDE as f32);
        let mut lowest = vec![f32::MAX; SIDE * SIDE];
        let point = |i: u32| {
            let v = surface.vertices.get(i as usize);
            v.map_or(Vec3::ZERO, |v| Vec3::from(v.position))
        };
        for t in surface.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(point);
            let flat = |p: Vec3| (Vec2::new(p.x, p.z) - corner) / cell;
            let [fa, fb, fc] = [a, b, c].map(flat);
            let (from, to) = (fa.min(fb).min(fc), fa.max(fb).max(fc));
            let bound = |v: f32| (v.max(0.0) as usize).min(SIDE - 1);
            // The middle of a cell may lie in none of the small triangles.
            let own = (bound(fa.y) * SIDE + bound(fa.x), a.y);
            lowest[own.0] = lowest[own.0].min(own.1);
            let whole = (fb - fa).perp_dot(fc - fa);
            if whole.abs() < 1e-9 {
                continue;
            }
            for y in bound(from.y)..=bound(to.y) {
                for x in bound(from.x)..=bound(to.x) {
                    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let v = (p - fa).perp_dot(fc - fa) / whole;
                    let w = (fb - fa).perp_dot(p - fa) / whole;
                    if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
                        let up = a.y + (b.y - a.y) * v + (c.y - a.y) * w;
                        let cell = &mut lowest[y * SIDE + x];
                        *cell = cell.min(up);
                    }
                }
            }
        }
        let near = |far: f32| {
            let share = |h: &f32| {
                if *h == f32::MAX {
                    0.0
                } else {
                    (-(h - low.y) / far).exp()
                }
            };
            lowest.iter().map(share).collect::<Vec<f32>>()
        };
        let (touch, wide) = rayon::join(
            || blurred(near(reach * 0.05), SIDE / 128),
            || blurred(near(reach * 0.6), SIDE / 14),
        );
        let dark = touch.iter().zip(&wide);
        Self {
            height: f64::from(low.y),
            corner,
            cell,
            dark: dark
                .map(|(t, w)| 1.0 - (1.0 - 0.6 * t) * (1.0 - 0.8 * (1.4 * w).min(1.0)))
                .collect(),
        }
    }

    /// How dark the ground is where a ray meets it, from 0 to 1.
    pub fn under(&self, from: DVec3, along: DVec3) -> f32 {
        if along.y > -1e-4 {
            return 0.0;
        }
        let far = (self.height - from.y) / along.y;
        if far <= 0.0 {
            return 0.0;
        }
        let hit = (from + along * far).as_vec3();
        let at = (Vec2::new(hit.x, hit.z) - self.corner) / self.cell - 0.5;
        let most = (SIDE - 1) as f32;
        if at.min_element() < 0.0 || at.max_element() >= most || !at.is_finite() {
            return 0.0;
        }
        let (x, y) = (at.x as usize, at.y as usize);
        let part = at - at.floor();
        let dark = |x: usize, y: usize| self.dark[y * SIDE + x];
        let row = |y: usize| dark(x, y) * (1.0 - part.x) + dark(x + 1, y) * part.x;
        row(y) * (1.0 - part.y) + row(y + 1) * part.y
    }
}
