// SPDX-License-Identifier: Apache-2.0

//! How good a layout is: stretch, turned triangles and overlaps.

use glam::{Vec2, Vec3};
use peltit_mesh::Part;
use rayon::prelude::*;

use crate::topology::Island;

/// How many UV units a metre of the model takes, along the most and the
/// least stretched direction. None for a triangle without area.
pub fn scales(p: [Vec3; 3], uv: [Vec2; 3]) -> Option<(f32, f32)> {
    let p = p.map(|p| p.as_dvec3());
    let uv = uv.map(|p| p.as_dvec2());
    let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
    let normal = e1.cross(e2);
    let area = normal.length();
    if !(area > 0.0 && area.is_finite()) {
        return None;
    }
    let x = e1.normalize();
    let y = (normal / area).cross(x);
    let (a, b, c) = (e1.length(), e2.dot(x), e2.dot(y));
    let (d1, d2) = (uv[1] - uv[0], uv[2] - uv[0]);
    let s = d1 / a;
    let t = (d2 - s * b) / c;
    let (e, f, g) = (s.length_squared(), s.dot(t), t.length_squared());
    let root = ((e - g).powi(2) + 4.0 * f * f).sqrt();
    let big = ((e + g + root) / 2.0).sqrt();
    let small = ((e + g - root) / 2.0).max(0.0).sqrt();
    (big.is_finite() && small.is_finite()).then_some((big as f32, small as f32))
}

/// Whether a triangle is mirrored to the eye.
pub fn mirrored([a, b, c]: [Vec2; 3]) -> bool {
    (b - a).perp_dot(c - a) > 0.0
}

/// How an island lies.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// The share of its area that is mirrored against the rest.
    pub turned: f32,
    /// Mean stretch (Sander 2001), 1 for none.
    pub stretch: f32,
    /// The share of its area drawn at less than half the usual scale.
    pub squeezed: f32,
}

pub fn fit(island: &Island, part: &Part) -> Fit {
    let (mut area, mut flat, mut sum, mut turned) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut list = Vec::with_capacity(island.triangles.len());
    for (i, &t) in island.triangles.iter().enumerate() {
        let Some(p) = part.corners(t as usize) else {
            continue;
        };
        let uv = island.corner_uv(i);
        let Some((big, small)) = scales(p, uv) else {
            continue;
        };
        let (big, small) = (f64::from(big), f64::from(small));
        let a = f64::from((p[1] - p[0]).cross(p[2] - p[0]).length());
        area += a;
        flat += a * big * small;
        sum += a * (big * big + small * small) / 2.0;
        if mirrored(uv) {
            turned += a;
        }
        list.push((a, big * small));
    }
    if area <= 0.0 || flat <= 0.0 {
        return Fit {
            stretch: if area <= 0.0 { 1.0 } else { f32::INFINITY },
            ..Fit::default()
        };
    }
    let usual = flat / area;
    let squeezed: f64 = list
        .iter()
        .filter(|(_, s)| *s < usual / 4.0)
        .map(|(a, _)| a)
        .sum();
    Fit {
        turned: (turned.min(area - turned) / area) as f32,
        stretch: (sum / flat).sqrt() as f32,
        squeezed: (squeezed / area) as f32,
    }
}

/// How far each triangle is from the mean scale of `density` UV units in a
/// metre: 1 is perfect, 2 is twice too large or too small somewhere.
pub fn stretch(island: &Island, part: &Part, density: f32) -> Vec<f32> {
    let of = |(i, &t): (usize, &u32)| {
        let (big, small) = scales(part.corners(t as usize)?, island.corner_uv(i))?;
        Some((big / density).max(density / small.max(1e-9)))
    };
    let list = island.triangles.iter().enumerate();
    list.map(|x| of(x).unwrap_or(1.0)).collect()
}

/// Looks at the layout through a grid: the share of the first `tiles` that
/// is covered, and the islands that lie on others or on themselves.
pub fn cover(islands: &[Island], tiles: u32) -> (f32, Vec<bool>) {
    const SIDE: usize = 1024;
    let mut order: Vec<((i32, i32), u32)> = Vec::new();
    for (i, island) in islands.iter().enumerate() {
        let (low, high) = island.bounds();
        if !(low.is_finite() && high.is_finite()) || (high - low).max_element() > 64.0 {
            continue;
        }
        let (from, to) = (low.floor().as_ivec2(), high.ceil().as_ivec2());
        for y in from.y..to.y.max(from.y + 1) {
            for x in from.x..to.x.max(from.x + 1) {
                order.push(((x, y), i as u32));
            }
        }
    }
    order.sort_unstable();
    let groups: Vec<_> = order.chunk_by(|a, b| a.0 == b.0).collect();
    let results: Vec<(usize, Vec<u32>)> = groups
        .par_iter()
        .map(|group| {
            let corner = Vec2::new(group[0].0.0 as f32, group[0].0.1 as f32);
            let mut owner = vec![0u32; SIDE * SIDE];
            let mut bad = Vec::new();
            for &(_, i) in *group {
                let island = &islands[i as usize];
                for t in 0..island.corners.len() {
                    let uv = island.corner_uv(t).map(|p| (p - corner) * SIDE as f32);
                    centres(uv, SIDE, |at| {
                        if owner[at] != 0 {
                            bad.push(owner[at] - 1);
                            bad.push(i);
                        }
                        owner[at] = i + 1;
                    });
                }
                bad.sort_unstable();
                bad.dedup();
            }
            let (x, y) = group[0].0;
            // Tiles go to the right and then up.
            let number = i64::from(x) - i64::from(y) * 10;
            let counts = (0..10).contains(&x) && y <= 0 && number < i64::from(tiles);
            let filled = owner.iter().filter(|o| **o != 0).count();
            (if counts { filled } else { 0 }, bad)
        })
        .collect();
    let mut over = vec![false; islands.len()];
    let mut filled = 0;
    for (count, bad) in results {
        filled += count;
        for i in bad {
            over[i as usize] = true;
        }
    }
    let share = filled as f64 / (SIDE * SIDE) as f64 / f64::from(tiles.max(1));
    (share as f32, over)
}

/// Calls `paint` for each pixel whose centre is inside. A centre on a side
/// shared by two triangles belongs to one of them.
fn centres(mut p: [Vec2; 3], side: usize, mut paint: impl FnMut(usize)) {
    if mirrored(p) {
        p.swap(1, 2);
    }
    let [a, b, c] = p.map(|p| p.as_dvec2());
    let low = a.min(b).min(c);
    let high = a.max(b).max(c);
    let clamp = |v: f64| v.clamp(0.0, side as f64) as usize;
    for y in clamp((low.y - 0.5).ceil())..clamp((high.y - 0.5).floor() + 1.0) {
        for x in clamp((low.x - 0.5).ceil())..clamp((high.x - 0.5).floor() + 1.0) {
            let at = glam::DVec2::new(x as f64 + 0.5, y as f64 + 0.5);
            let inside = [(a, b), (b, c), (c, a)].into_iter().all(|(s, e)| {
                // The same number for the side seen from its other triangle.
                let forward = (s.y, s.x) < (e.y, e.x);
                let (l, h) = if forward { (s, e) } else { (e, s) };
                let turn = (h - l).perp_dot(at - l);
                let turn = if forward { turn } else { -turn };
                turn < 0.0 || turn == 0.0 && forward
            });
            if inside {
                paint(y * side + x);
            }
        }
    }
}
