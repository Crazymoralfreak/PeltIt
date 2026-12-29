// SPDX-License-Identifier: Apache-2.0

//! Noises that repeat after a whole number of cells, so every texture made
//! of them has no seam.

use glam::Vec2;

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32)
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add((y as u32).wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// A number from 0 to 1 for a cell.
pub fn chance(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / 16_777_216.0
}

fn slope(x: i32, y: i32, seed: u32) -> Vec2 {
    Vec2::from_angle(chance(x, y, seed) * std::f32::consts::TAU)
}

/// Both kinds go from about -1 to 1; `cells` is the period.
pub fn perlin(at: Vec2, cells: i32, seed: u32) -> f32 {
    let low = at.floor();
    let part = at - low;
    let (x, y) = (low.x as i32, low.y as i32);
    let corner = |dx: i32, dy: i32| {
        let g = slope((x + dx).rem_euclid(cells), (y + dy).rem_euclid(cells), seed);
        g.dot(part - Vec2::new(dx as f32, dy as f32))
    };
    let t = part * part * part * (part * (part * 6.0 - 15.0) + 10.0);
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * t.x;
    let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * t.x;
    (top + (bottom - top) * t.y) * std::f32::consts::SQRT_2
}

/// Triangles in place of squares, so no direction stands out. An odd period
/// would not close: every second row is moved by half a cell.
pub fn simplex(at: Vec2, cells: i32, seed: u32) -> f32 {
    let cells = (cells + cells % 2) as f32;
    let uv = Vec2::new(at.x + at.y * 0.5, at.y);
    let (cell, part) = (uv.floor(), uv - uv.floor());
    let step = if part.x >= part.y { Vec2::X } else { Vec2::Y };
    let place = |c: Vec2| Vec2::new(c.x - c.y * 0.5, c.y);
    let mut sum = 0.0;
    for corner in [cell, cell + step, cell + Vec2::ONE] {
        let corner = place(corner);
        let away = at - corner;
        let near = (0.8 - away.length_squared()).max(0.0);
        let wrapped = Vec2::new(corner.x.rem_euclid(cells), corner.y.rem_euclid(cells));
        let g = slope(
            (wrapped.x * 2.0).round() as i32,
            wrapped.y.round() as i32,
            seed,
        );
        sum += near.powi(4) * g.dot(away);
    }
    sum * 10.9
}

/// Where the nearest point of a random set is.
pub struct Near {
    /// The distances to the nearest and to the second point, in cells.
    pub first: f32,
    pub second: f32,
    /// A number from 0 to 1 that belongs to the nearest point.
    pub own: f32,
}

/// `jitter`: how far the points may be from the middle of their cells.
pub fn points(at: Vec2, cells: i32, jitter: f32, seed: u32) -> Near {
    let low = at.floor();
    let (x, y) = (low.x as i32, low.y as i32);
    let mut near = Near {
        first: f32::MAX,
        second: f32::MAX,
        own: 0.0,
    };
    for dy in -2..=2 {
        for dx in -2..=2 {
            let (cx, cy) = ((x + dx).rem_euclid(cells), (y + dy).rem_euclid(cells));
            let moved = Vec2::new(chance(cx, cy, seed), chance(cx, cy, seed ^ 0x5bd1));
            let point = low + Vec2::new(dx as f32, dy as f32) + 0.5 + (moved - 0.5) * jitter;
            let distance = point.distance(at);
            if distance < near.first {
                near.second = near.first;
                near.first = distance;
                near.own = chance(cx, cy, seed ^ 0x9e37);
            } else {
                near.second = near.second.min(distance);
            }
        }
    }
    near
}
