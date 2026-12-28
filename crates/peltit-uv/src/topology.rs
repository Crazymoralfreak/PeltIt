// SPDX-License-Identifier: Apache-2.0

//! How triangles lie next to each other, and islands made of them.

use glam::{Vec2, Vec3};
use peltit_mesh::Part;
use rayon::prelude::*;

pub const NONE: u32 = u32::MAX;

/// An edge by its points, the lower first.
pub type Edge = [u32; 2];

pub fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

/// Side `k` of a triangle goes from its corner `k` to the next.
pub fn side(t: [u32; 3], k: usize) -> (u32, u32) {
    (t[k], t[(k + 1) % 3])
}

/// The triangle across each side of each triangle, as `3 * triangle + side`.
/// Sides with more or fewer than two triangles have none, and so have two
/// that go the same way round.
pub fn twins(part: &Part) -> Vec<[u32; 3]> {
    let mut sides: Vec<(Edge, u32, bool)> = part
        .triangles
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, t)| {
            let t = *t;
            (0..3).filter_map(move |k| {
                let (a, b) = side(t, k);
                (a != b).then_some((edge(a, b), (i * 3 + k) as u32, a < b))
            })
        })
        .collect();
    sides.par_sort_unstable();
    let mut out = vec![[NONE; 3]; part.triangles.len()];
    for group in sides.chunk_by(|a, b| a.0 == b.0) {
        if let [a, b] = group
            && a.2 != b.2
            && a.1 / 3 != b.1 / 3
        {
            out[a.1 as usize / 3][a.1 as usize % 3] = b.1;
            out[b.1 as usize / 3][b.1 as usize % 3] = a.1;
        }
    }
    out
}

/// A piece of the surface that is laid flat as a whole. `uv` is as in a
/// picture: V grows down, so seen from outside its triangles go clockwise
/// in numbers and are not mirrored to the eye.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Island {
    pub part: u32,
    /// The triangles of the part, in order.
    pub triangles: Vec<u32>,
    /// The same triangles by the vertices of the island.
    pub corners: Vec<[u32; 3]>,
    /// The point of the part under each vertex.
    pub points: Vec<u32>,
    pub uv: Vec<Vec2>,
}

/// Parents of a union-find.
fn root(parents: &mut [u32], mut i: u32) -> u32 {
    while parents[i as usize] != i {
        let up = parents[parents[i as usize] as usize];
        parents[i as usize] = up;
        i = up;
    }
    i
}

impl Island {
    /// Joins `triangles` along the sides `open` says yes to (asked with
    /// `3 * triangle + side`); a seam inside them stays open.
    pub fn new(
        part: &Part,
        number: u32,
        twins: &[[u32; 3]],
        mut triangles: Vec<u32>,
        open: &dyn Fn(u32) -> bool,
    ) -> Self {
        triangles.sort_unstable();
        let at = |t: u32| triangles.binary_search(&t).ok();
        let mut parents: Vec<u32> = (0..triangles.len() as u32 * 3).collect();
        for (i, &t) in triangles.iter().enumerate() {
            for k in 0..3u32 {
                let twin = twins[t as usize][k as usize];
                if twin == NONE || twin < t * 3 + k || !open(t * 3 + k) {
                    continue;
                }
                let Some(j) = at(twin / 3) else { continue };
                let (i, j, l) = (i as u32, j as u32, twin % 3);
                // The sides run against each other.
                for (a, b) in [
                    (i * 3 + k, j * 3 + (l + 1) % 3),
                    (i * 3 + (k + 1) % 3, j * 3 + l),
                ] {
                    let (a, b) = (root(&mut parents, a), root(&mut parents, b));
                    parents[a.max(b) as usize] = a.min(b);
                }
            }
        }
        let mut names = vec![NONE; parents.len()];
        let mut points = Vec::new();
        let corners = (0..triangles.len())
            .map(|i| {
                [0, 1, 2].map(|k| {
                    let r = root(&mut parents, (i * 3 + k) as u32) as usize;
                    if names[r] == NONE {
                        names[r] = points.len() as u32;
                        points.push(part.triangles[triangles[i] as usize][k]);
                    }
                    names[r]
                })
            })
            .collect();
        Self {
            part: number,
            triangles,
            corners,
            uv: Vec::new(),
            points,
        }
    }

    /// Names the island in the project: it lasts while the seams do.
    pub fn key(&self) -> (u32, u32) {
        (self.part, self.triangles.first().copied().unwrap_or(NONE))
    }

    pub fn places(&self, part: &Part) -> Vec<Vec3> {
        let of = |&p: &u32| part.points[p as usize];
        self.points.iter().map(of).collect()
    }

    /// The sides on the border, going round the island.
    pub fn border(&self) -> Vec<[u32; 2]> {
        let mut sides: Vec<(Edge, [u32; 2])> = self
            .corners
            .iter()
            .flat_map(|&t| {
                (0..3).map(move |k| {
                    let (a, b) = side(t, k);
                    (edge(a, b), [a, b])
                })
            })
            .collect();
        sides.sort_unstable();
        sides
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|g| match g {
                [one] => Some(one.1),
                _ => None,
            })
            .collect()
    }

    pub fn bounds(&self) -> (Vec2, Vec2) {
        self.uv.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        })
    }

    pub fn corner_uv(&self, i: usize) -> [Vec2; 3] {
        self.corners[i].map(|v| self.uv[v as usize])
    }

    pub fn uv_area(&self) -> f32 {
        let area = |i| {
            let [a, b, c] = self.corner_uv(i);
            ((b - a).perp_dot(c - a) / 2.0).abs() as f64
        };
        (0..self.corners.len()).map(area).sum::<f64>() as f32
    }

    /// The area on the model.
    pub fn area(&self, part: &Part) -> f32 {
        let areas = self.triangles.iter().filter_map(|&t| {
            let [a, b, c] = part.corners(t as usize)?;
            Some(f64::from((b - a).cross(c - a).length() / 2.0))
        });
        areas.sum::<f64>() as f32
    }
}

/// Parts the triangles into connected pieces that `open` sides join.
pub fn pieces(twins: &[[u32; 3]], open: &dyn Fn(u32) -> bool) -> Vec<Vec<u32>> {
    let mut seen = vec![false; twins.len()];
    let mut out = Vec::new();
    for first in 0..twins.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut piece = vec![first as u32];
        let mut next = 0;
        while let Some(&t) = piece.get(next) {
            next += 1;
            for k in 0..3 {
                let twin = twins[t as usize][k as usize];
                if twin != NONE
                    && open(t * 3 + k)
                    && !std::mem::replace(&mut seen[twin as usize / 3], true)
                {
                    piece.push(twin / 3);
                }
            }
        }
        out.push(piece);
    }
    out
}
