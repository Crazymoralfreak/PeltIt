// SPDX-License-Identifier: Apache-2.0

//! Shapes in two ways: a detailed one from a formula that says how far a
//! point is from the surface, and a simple one of a few polygons.

use glam::{Quat, Vec2, Vec3, Vec3Swizzles as _};
use peltit_mesh::Part;
use rayon::prelude::*;

/// How far `p` is from a box with round edges, reaching `half` from its
/// middle.
pub fn slab(p: Vec3, half: Vec3, round: f32) -> f32 {
    let q = p.abs() - half + round;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - round
}

/// The twelve edges of a box as beams `wide` thick.
pub fn frame(p: Vec3, half: Vec3, wide: f32, round: f32) -> f32 {
    let e = wide / 2.0;
    let p = p.abs() - half + e;
    let q = p.abs() - e + round;
    let edge = |a: f32, b: f32, c: f32| {
        // Along one axis the beam goes all the way.
        let v = Vec3::new(a, b, c);
        v.max(Vec3::ZERO).length() + v.max_element().min(0.0) - round
    };
    let long = p - e + round;
    edge(long.x, q.y, q.z)
        .min(edge(q.x, long.y, q.z))
        .min(edge(q.x, q.y, long.z))
}

/// A round bar from `a` to `b`.
pub fn bar(p: Vec3, a: Vec3, b: Vec3, r: f32) -> f32 {
    let (to, along) = (p - a, b - a);
    let t = (to.dot(along) / along.length_squared()).clamp(0.0, 1.0);
    to.distance(along * t) - r
}

/// A disc around the axis Y with round edges.
pub fn disc(p: Vec3, r: f32, half: f32, round: f32) -> f32 {
    let q = Vec2::new(p.xz().length() - r, p.y.abs() - half) + round;
    q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - round
}

/// A ring around the axis Z.
pub fn ring(p: Vec3, r: f32, thick: f32) -> f32 {
    Vec2::new(p.xy().length() - r, p.z).length() - thick
}

/// The head of a rivet that lies on a surface with the normal `up`.
pub fn rivet(p: Vec3, up: Vec3, r: f32) -> f32 {
    let high = p.dot(up);
    let flat = p - up * high;
    ((flat.length_squared() + (high * 1.7).powi(2)).sqrt() - r) * 0.75
}

/// Both at once, with a fillet between them.
pub fn joined(a: f32, b: f32, soft: f32) -> f32 {
    let h = (soft - (a - b).abs()).max(0.0) / soft;
    a.min(b) - h * h * soft / 4.0
}

/// The surface where `far` is zero, inside of a box, by small quads whose
/// points lie on it.
pub fn sculpt(
    name: &str,
    far: &(dyn Fn(Vec3) -> f32 + Sync),
    low: Vec3,
    high: Vec3,
    cell: f32,
) -> Part {
    let low = low - cell * 2.0;
    let count = ((high - low) / cell + 3.0).as_uvec3();
    let [nx, ny, nz] = count.to_array().map(|n| n as usize);
    let place = |x: usize, y: usize, z: usize| low + Vec3::new(x as f32, y as f32, z as f32) * cell;
    let mut value = vec![0f32; nx * ny * nz];
    value
        .par_chunks_mut(nx * ny)
        .enumerate()
        .for_each(|(z, plane)| {
            for (y, row) in plane.chunks_mut(nx).enumerate() {
                for (x, v) in row.iter_mut().enumerate() {
                    // Never right on the surface: points of several cells would
                    // fall together there.
                    let v0 = far(place(x, y, z));
                    *v = if v0.abs() < cell * 0.06 {
                        (cell * 0.06).copysign(v0)
                    } else {
                        v0
                    };
                }
            }
        });
    settle(&mut value, [nx, ny, nz], cell * 0.06);
    let at = |x: usize, y: usize, z: usize| value[(z * ny + y) * nx + x];
    let slope = |p: Vec3| {
        let d = cell * 0.4;
        let by = |v: Vec3| far(p + v) - far(p - v);
        let g = Vec3::new(by(Vec3::X * d), by(Vec3::Y * d), by(Vec3::Z * d));
        (g.normalize_or(Vec3::Y), g.length() / (2.0 * d))
    };
    // A point for every cell that the surface goes through.
    let found: Vec<Vec<(u32, Vec3, Vec3)>> = (0..nz - 1)
        .into_par_iter()
        .map(|z| {
            let mut out = Vec::new();
            for (y, x) in (0..ny - 1).flat_map(|y| (0..nx - 1).map(move |x| (y, x))) {
                let corner = |i: usize| (x + (i & 1), y + (i >> 1 & 1), z + (i >> 2));
                let v: [f32; 8] = std::array::from_fn(|i| {
                    let (x, y, z) = corner(i);
                    at(x, y, z)
                });
                let inside = v.iter().filter(|v| **v < 0.0).count();
                if inside == 0 || inside == 8 {
                    continue;
                }
                let (mut sum, mut n) = (Vec3::ZERO, 0.0);
                let mut ends = (Vec3::MAX, Vec3::MIN);
                for i in 0..8usize {
                    for j in [i | 1, i | 2, i | 4] {
                        if j != i && (v[i] < 0.0) != (v[j] < 0.0) {
                            let place = |i| {
                                let (x, y, z) = corner(i);
                                place(x, y, z)
                            };
                            let cut = place(i).lerp(place(j), v[i] / (v[i] - v[j]));
                            ends = (ends.0.min(cut), ends.1.max(cut));
                            sum += cut;
                            n += 1.0;
                        }
                    }
                }
                // Pulled onto the surface, but not out of its cell.
                let first = sum / n;
                let mut p = first;
                let tiny = (ends.1 - ends.0).max_element() < cell * 0.3;
                for _ in 0..if tiny { 0 } else { 2 } {
                    let (up, steep) = slope(p);
                    p -= up * far(p) / steep.max(0.5);
                }
                let p = first + (p - first).clamp_length_max(cell * 0.5);
                out.push((((z * ny + y) * nx + x) as u32, p, slope(p).0));
            }
            out
        })
        .collect();
    let found: Vec<_> = found.into_iter().flatten().collect();
    let mut number = vec![u32::MAX; value.len()];
    for (i, (cell, ..)) in found.iter().enumerate() {
        number[*cell as usize] = i as u32;
    }
    let mut part = Part {
        name: name.to_owned(),
        points: found.iter().map(|f| f.1).collect(),
        ..Part::default()
    };
    let steps = [1, nx, nx * ny];
    for (cell, ..) in &found {
        let i = *cell as usize;
        let here = [i % nx, i / nx % ny, i / (nx * ny)];
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let (a, b) = (value[i] < 0.0, value[i + steps[axis]] < 0.0);
            if a == b || here[u] == 0 || here[v] == 0 {
                continue;
            }
            let around = [i, i - steps[u], i - steps[u] - steps[v], i - steps[v]];
            let mut q = around.map(|c| number[c]);
            if q.contains(&u32::MAX) {
                continue;
            }
            if !a {
                q.reverse();
            }
            let polygon = part.triangles.len() as u32 / 2;
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                part.triangles.push(t);
                part.polygons.push(polygon);
                part.normals.push(t.map(|i| found[i as usize].2));
            }
        }
    }
    part
}

/// Where the corners of a square are inside and outside by turns, four faces
/// would meet in one edge: the corner nearest to the surface changes sides.
fn settle(value: &mut [f32], [nx, ny, nz]: [usize; 3], least: f32) {
    for _ in 0..4 {
        let mut calm = true;
        for (a, b) in [(1, nx), (nx, nx * ny), (nx * ny, 1)] {
            for z in 0..nz - 1 {
                for y in 0..ny - 1 {
                    let row = (z * ny + y) * nx;
                    for i in row..row + nx - 1 {
                        let four = [i, i + a, i + a + b, i + b];
                        let inside = four.map(|j| value[j] < 0.0);
                        if inside[0] == inside[1]
                            || inside[0] != inside[2]
                            || inside[1] != inside[3]
                        {
                            continue;
                        }
                        let near =
                            |x: &usize, y: &usize| value[*x].abs().total_cmp(&value[*y].abs());
                        if let Some(j) = four.into_iter().min_by(near) {
                            value[j] = least.copysign(-value[j]);
                            calm = false;
                        }
                    }
                }
            }
        }
        if calm {
            break;
        }
    }
}

/// A simple mesh under construction.
#[derive(Default)]
pub struct Plain(Part);

impl Plain {
    pub fn new(name: &str) -> Self {
        Self(Part {
            name: name.to_owned(),
            ..Part::default()
        })
    }

    pub fn done(self) -> Part {
        self.0
    }

    /// A flat polygon seen from the side where it goes counterclockwise.
    /// `ups`: smooth normals of its corners.
    fn face(&mut self, corners: &[Vec3], ups: Option<&[Vec3]>) {
        let part = &mut self.0;
        let first = part.points.len() as u32;
        part.points.extend(corners);
        let polygon = part.polygons.last().map_or(0, |p| p + 1);
        let up = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or(Vec3::Y);
        for i in 1..corners.len() - 1 {
            let t = [0, i, i + 1];
            part.triangles.push(t.map(|i| first + i as u32));
            part.normals.push(t.map(|i| ups.map_or(up, |u| u[i])));
            part.polygons.push(polygon);
        }
    }

    /// A box, thinner by `less` at its top.
    pub fn block(&mut self, middle: Vec3, half: Vec3, less: f32) {
        let corner = |i: usize| {
            let sign = Vec3::from([1, 2, 4].map(|b| if i & b == 0 { -1.0 } else { 1.0 }));
            let mut at = half * sign;
            if sign.y > 0.0 {
                at -= Vec3::new(sign.x, 0.0, sign.z) * less;
            }
            middle + at
        };
        for side in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            self.face(&side.map(corner), None);
        }
    }

    /// A tube along `path` with flat ends; closed if it ends where it begins.
    pub fn tube(&mut self, path: &[Vec3], r: f32, sides: usize) {
        let count = path.len();
        let closed = path[0].distance(path[count - 1]) < 1e-5;
        let mut turn = Quat::from_rotation_arc(Vec3::Z, (path[1] - path[0]).normalize());
        let mut last = path[1] - path[0];
        let mut rings: Vec<Vec<(Vec3, Vec3)>> = Vec::new();
        for (i, at) in path.iter().enumerate() {
            let after = path.get(i + 1).copied().or(closed.then(|| path[1]));
            let before = i.checked_sub(1).map(|b| path[b]);
            let before = before.or(closed.then(|| path[count - 2]));
            let along = match (before, after) {
                (Some(a), Some(b)) => (*at - a).normalize() + (b - *at).normalize(),
                (Some(a), None) => *at - a,
                (None, Some(b)) => b - *at,
                _ => last,
            };
            turn = Quat::from_rotation_arc(last.normalize(), along.normalize()) * turn;
            // The ring lies askew at a bend, so the tube keeps its width.
            let bend = before.map_or(1.0, |a| (*at - a).normalize().dot(along.normalize()));
            last = along;
            let out = |k: usize| {
                let a = k as f32 / sides as f32 * std::f32::consts::TAU;
                let up = turn * Vec3::new(a.cos(), a.sin(), 0.0);
                (*at + up * r / bend.max(0.6).sqrt(), up)
            };
            rings.push((0..sides).map(out).collect());
        }
        for pair in rings.windows(2) {
            for k in 0..sides {
                let next = (k + 1) % sides;
                let four = [pair[0][k], pair[0][next], pair[1][next], pair[1][k]];
                self.face(&four.map(|c| c.0), Some(&four.map(|c| c.1)));
            }
        }
        if !closed {
            let end = |ring: &[(Vec3, Vec3)]| ring.iter().map(|c| c.0).collect::<Vec<_>>();
            let mut first = end(&rings[0]);
            first.reverse();
            self.face(&first, None);
            self.face(&end(&rings[count - 1]), None);
        }
    }

    /// A profile of (radius, height) turned around the axis Y, from the top
    /// down on the outside. Bends sharper than `sharp` degrees are edges.
    pub fn turned(&mut self, profile: &[Vec2], sides: usize, sharp: f32) {
        let up_of = |a: Vec2, b: Vec2| Vec2::new(a.y - b.y, b.x - a.x).normalize_or(Vec2::Y);
        let ups: Vec<Vec2> = profile.windows(2).map(|w| up_of(w[0], w[1])).collect();
        let at = |p: Vec2, k: usize| {
            let a = (k % sides) as f32 / sides as f32 * std::f32::consts::TAU;
            Vec3::new(p.x * a.cos(), p.y, -p.x * a.sin())
        };
        let near = |i: usize, other: Option<&Vec2>| match other {
            Some(o) if ups[i].dot(*o) > sharp.to_radians().cos() => (ups[i] + *o).normalize(),
            _ => ups[i],
        };
        for (i, w) in profile.windows(2).enumerate() {
            let above = near(i, i.checked_sub(1).and_then(|b| ups.get(b)));
            let below = near(i, ups.get(i + 1));
            for k in 0..sides {
                let mut corners = vec![(w[0], above, k), (w[1], below, k), (w[1], below, k + 1)];
                if w[1].x < 1e-6 {
                    corners.pop();
                }
                if w[0].x > 1e-6 {
                    corners.push((w[0], above, k + 1));
                }
                let points: Vec<Vec3> = corners.iter().map(|c| at(c.0, c.2)).collect();
                let ups: Vec<Vec3> = corners.iter().map(|c| at(c.1, c.2)).collect();
                self.face(&points, Some(&ups));
            }
        }
    }
}

/// Joins the points that lie in one place, so the mesh is whole.
pub fn welded(part: Part) -> Part {
    peltit_mesh::repair(&part, peltit_mesh::Repair::default()).0
}
