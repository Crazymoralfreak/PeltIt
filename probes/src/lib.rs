// SPDX-License-Identifier: Apache-2.0
//! Meshes shared by the probes of stage 1.

use glam::{Vec2, Vec3};

pub struct Grid {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub indices: Vec<[u32; 3]>,
}

/// A cube blown into a ball: six sides of `n` by `n` quads, each with its own
/// island in UV. `bump` moves a point of the unit ball outwards.
pub fn ball(n: usize, bump: impl Fn(Vec3) -> f32 + Sync) -> Grid {
    use rayon::prelude::*;
    let row = n + 1;
    let sides = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    let point = |side: usize, i: f32, j: f32| {
        let (w, u, v) = sides[side];
        let k = |x: f32| ((x / n as f32 * 2.0 - 1.0) * std::f32::consts::FRAC_PI_4).tan();
        (w + u * k(i) + v * k(j)).normalize()
    };
    let at = |side: usize, i: f32, j: f32| {
        let p = point(side, i, j);
        p * (1.0 + bump(p))
    };
    let (positions, rest): (Vec<Vec3>, Vec<(Vec3, Vec2)>) = (0..6 * row * row)
        .into_par_iter()
        .map(|k| {
            let (side, j, i) = (k / (row * row), k / row % row, k % row);
            let (x, y) = (i as f32, j as f32);
            let du = at(side, x + 0.5, y) - at(side, x - 0.5, y);
            let dv = at(side, x, y + 0.5) - at(side, x, y - 0.5);
            let cell = Vec2::new((side % 3) as f32, (side / 3) as f32);
            let inside = Vec2::new(x, y) / n as f32 * 0.98 + 0.01;
            let uv = (cell + inside) * Vec2::new(1.0 / 3.0, 0.5);
            (at(side, x, y), (du.cross(dv).normalize(), uv))
        })
        .unzip();
    let (normals, uvs) = rest.into_iter().unzip();
    let indices = (0..6 * n * n)
        .into_par_iter()
        .flat_map_iter(|k| {
            let (side, j, i) = (k / (n * n), k / n % n, k % n);
            let a = (side * row * row + j * row + i) as u32;
            let (b, c) = (a + 1, a + row as u32);
            [[a, b, c + 1], [a, c + 1, c]]
        })
        .collect();
    Grid {
        positions,
        normals,
        uvs,
        indices,
    }
}

/// Relief of the detailed ball, up to about 0.02.
pub fn relief(p: Vec3) -> f32 {
    let wave = |f: f32| (p.x * f).sin() * (p.y * f * 1.1 + 1.0).sin() * (p.z * f * 0.9 + 2.0).sin();
    0.012 * wave(9.0) + 0.005 * wave(40.0) + 0.0012 * wave(210.0)
}
