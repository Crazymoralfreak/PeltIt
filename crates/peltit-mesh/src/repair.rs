// SPDX-License-Identifier: Apache-2.0

//! Repairs of a mesh. The part given stays as it is, so the result can be
//! looked at first.

use glam::Vec3;
use rayon::prelude::*;

use crate::Part;
use crate::check::{Edges, doubles, is_empty, listed, near};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Repair {
    /// Join points that lie together.
    pub join: bool,
    /// Remove triangles without an area, copies and broken numbers.
    pub clean: bool,
    /// Make neighbours face one way and closed shells face outwards.
    pub turn: bool,
    /// Work out normals that are missing.
    pub normals: bool,
}

impl Default for Repair {
    fn default() -> Self {
        Self {
            join: true,
            clean: true,
            turn: true,
            normals: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Repaired {
    pub joined: usize,
    pub removed: usize,
    pub turned: usize,
    pub normals: usize,
}

/// Edges sharper than this stay hard when normals are worked out, degrees.
const HARD: f32 = 60.0;

pub fn repair(part: &Part, what: Repair) -> (Part, Repaired) {
    let mut out = part.clone();
    let mut done = Repaired::default();
    if what.clean {
        let keep: Vec<bool> = (0..out.triangles.len())
            .into_par_iter()
            .map(|t| {
                out.corners(t)
                    .is_some_and(|c| c.iter().all(|p| p.is_finite()))
            })
            .collect();
        done.removed += remove(&mut out, &keep);
    }
    if what.join {
        let target = near(&out);
        done.joined = target
            .iter()
            .enumerate()
            .filter(|(i, t)| *i as u32 != **t)
            .count();
        if done.joined > 0 {
            out.merge_points(&target);
        }
    }
    if what.clean {
        let mut keep: Vec<bool> = (0..out.triangles.len())
            .into_par_iter()
            .map(|t| out.corners(t).is_some_and(|c| !is_empty(c)))
            .collect();
        for t in doubles(&out) {
            keep[t as usize] = false;
        }
        done.removed += remove(&mut out, &keep);
    }
    if what.turn {
        let edges = Edges::of(&out);
        let shells = shells(&out, &edges);
        let mut turn = vec![false; out.triangles.len()];
        for t in shells.turned() {
            turn[t as usize] = true;
        }
        for t in shells.inside(&out) {
            turn[t as usize] ^= true;
        }
        for (t, _) in turn.iter().enumerate().filter(|(_, t)| **t) {
            flip(&mut out, t);
            done.turned += 1;
        }
    }
    if what.normals {
        done.normals = mend_normals(&mut out);
    }
    (out, done)
}

fn remove(part: &mut Part, keep: &[bool]) -> usize {
    let count = keep.iter().filter(|k| !**k).count();
    if count > 0 {
        part.retain_triangles(keep);
        part.drop_loose_points();
    }
    count
}

fn flip(part: &mut Part, t: usize) {
    if let Some(v) = part.triangles.get_mut(t) {
        v.swap(1, 2);
    }
    if let Some(n) = part.normals.get_mut(t) {
        n.swap(1, 2);
        *n = n.map(|n| -n);
    }
    if let Some(uv) = part.uvs.get_mut(t) {
        uv.swap(1, 2);
    }
    if let Some(c) = part.colors.get_mut(t) {
        c.swap(1, 2);
    }
}

/// Connected pieces of the surface.
pub(crate) struct Shells {
    /// The piece of each triangle.
    of: Vec<u32>,
    /// The triangle faces against the most of its piece.
    turned: Vec<bool>,
    /// No open edges, and every edge has two sides.
    closed: Vec<bool>,
}

/// Walks over edges with exactly two sides: across others "one way" has no
/// meaning.
pub(crate) fn shells(part: &Part, edges: &Edges) -> Shells {
    let count = part.triangles.len();
    let mut across = vec![[u32::MAX; 3]; count];
    let mut open = vec![false; count];
    for group in edges.groups() {
        if let [(_, a), (_, b)] = group {
            across[*a as usize / 3][*a as usize % 3] = *b;
            across[*b as usize / 3][*b as usize % 3] = *a;
        } else {
            for (_, side) in group {
                open[*side as usize / 3] = true;
            }
        }
    }
    let start = |side: u32| part.triangles[side as usize / 3][side as usize % 3];
    let mut out = Shells {
        of: vec![u32::MAX; count],
        turned: vec![false; count],
        closed: Vec::new(),
    };
    let mut todo = Vec::new();
    for first in 0..count {
        if out.of[first] != u32::MAX {
            continue;
        }
        let shell = out.closed.len() as u32;
        out.of[first] = shell;
        out.closed.push(true);
        todo.push(first);
        let mut members = Vec::new();
        while let Some(t) = todo.pop() {
            members.push(t);
            if open[t] {
                out.closed[shell as usize] = false;
            }
            for (k, &other) in across[t].iter().enumerate() {
                if other == u32::MAX {
                    continue;
                }
                let n = other as usize / 3;
                if out.of[n] == u32::MAX {
                    out.of[n] = shell;
                    // Both walk the shared edge the same way: one is turned.
                    let against = start((t * 3 + k) as u32) == start(other);
                    out.turned[n] = out.turned[t] ^ against;
                    todo.push(n);
                }
            }
        }
        // The first triangle may be the wrong one: the larger side is right.
        if members.iter().filter(|&&t| out.turned[t]).count() * 2 > members.len() {
            for t in members {
                out.turned[t] ^= true;
            }
        }
    }
    out
}

impl Shells {
    pub fn turned(&self) -> Vec<u32> {
        listed(&self.turned)
    }

    /// The triangles of closed shells whose volume is negative, taking the
    /// turned ones as mended.
    pub fn inside(&self, part: &Part) -> Vec<u32> {
        // From a point near the part: far from the origin the sum would
        // drown in rounding.
        let middle = part.bounds().map_or(Vec3::ZERO, |(lo, hi)| (lo + hi) / 2.0);
        let mut volume = vec![0.0f64; self.closed.len()];
        for (t, &shell) in self.of.iter().enumerate() {
            if let Some(corners) = part.corners(t) {
                let [a, b, c] = corners.map(|p| (p - middle).as_dvec3());
                let v = a.dot(b.cross(c));
                volume[shell as usize] += if self.turned[t] { -v } else { v };
            }
        }
        self.of
            .iter()
            .enumerate()
            .filter(|(_, s)| self.closed[**s as usize] && volume[**s as usize] < 0.0)
            .map(|(t, _)| t as u32)
            .collect()
    }
}

/// Gives normals to the triangles without them: smooth, but hard over sharp
/// edges. Returns how many triangles got them.
fn mend_normals(part: &mut Part) -> usize {
    let whole = part.normals.len() != part.triangles.len();
    let missing: Vec<bool> = if whole {
        vec![true; part.triangles.len()]
    } else {
        part.normals
            .iter()
            .map(|n| {
                n.iter()
                    .any(|n| !n.is_finite() || n.length_squared() < 0.25)
            })
            .collect()
    };
    let count = missing.iter().filter(|m| **m).count();
    if count == 0 {
        return 0;
    }
    // Weighted by the angle at the corner, so the way a polygon is cut into
    // triangles does not matter.
    let faces: Vec<(Vec3, [f32; 3])> = (0..part.triangles.len())
        .into_par_iter()
        .map(|t| {
            let Some([a, b, c]) = part.corners(t) else {
                return (Vec3::ZERO, [0.0; 3]);
            };
            let angle = |p: Vec3, q: Vec3, r: Vec3| {
                (q - p)
                    .normalize_or_zero()
                    .dot((r - p).normalize_or_zero())
                    .clamp(-1.0, 1.0)
                    .acos()
            };
            (
                (b - a).cross(c - a).normalize_or_zero(),
                [angle(a, b, c), angle(b, c, a), angle(c, a, b)],
            )
        })
        .collect();
    // The corners at each point, one list after another.
    let mut start = vec![0u32; part.points.len() + 1];
    for &v in part.triangles.iter().flatten() {
        start[v as usize + 1] += 1;
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    let mut fill = start.clone();
    let mut corners = vec![0u32; part.triangles.len() * 3];
    for (i, &v) in part.triangles.iter().flatten().enumerate() {
        corners[fill[v as usize] as usize] = i as u32;
        fill[v as usize] += 1;
    }
    let limit = HARD.to_radians().cos();
    let fresh: Vec<[Vec3; 3]> = part
        .triangles
        .par_iter()
        .enumerate()
        .map(|(t, v)| {
            let own = faces[t].0;
            v.map(|v| {
                let around = start[v as usize] as usize..start[v as usize + 1] as usize;
                corners[around]
                    .iter()
                    .map(|&c| {
                        let (normal, angles) = faces[c as usize / 3];
                        if normal.dot(own) >= limit {
                            normal * angles[c as usize % 3]
                        } else {
                            Vec3::ZERO
                        }
                    })
                    .sum::<Vec3>()
                    .try_normalize()
                    .unwrap_or(own)
            })
        })
        .collect();
    if whole {
        part.normals = fresh;
    } else {
        for ((normal, new), missing) in part.normals.iter_mut().zip(fresh).zip(missing) {
            if missing {
                *normal = new;
            }
        }
    }
    count
}
