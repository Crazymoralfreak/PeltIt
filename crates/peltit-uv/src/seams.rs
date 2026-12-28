// SPDX-License-Identifier: Apache-2.0

//! Seams as the user edits them: edges of the model, by part.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use glam::Vec3;
use peltit_mesh::{Part, Scene};

use crate::topology::{Edge, NONE, edge, side, twins};
use crate::{Cut, Layout};

/// A number that tells whether seams still fit the model: they name points
/// by their place in the list.
pub fn shape(scene: &Scene) -> u64 {
    let mut sum = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |n: u32| {
        sum = (sum ^ u64::from(n)).wrapping_mul(0x0100_0000_01b3);
    };
    for part in &scene.parts {
        add(part.points.len() as u32);
        part.triangles.iter().flatten().for_each(|&i| add(i));
    }
    sum
}

/// The edges of one part, ready to look for ways along them.
pub struct Net {
    twins: Vec<[u32; 3]>,
    near: HashMap<u32, Vec<u32>>,
}

impl Net {
    pub fn new(part: &Part) -> Self {
        let twins = twins(part);
        let mut near: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, &t) in part.triangles.iter().enumerate() {
            for k in 0..3 {
                if hidden(part, &twins, i, k) {
                    continue;
                }
                let (a, b) = side(t, k);
                near.entry(a).or_default().push(b);
                near.entry(b).or_default().push(a);
            }
        }
        for list in near.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        Self { twins, near }
    }

    /// The edge of `triangle` closest to `at`. A line inside a polygon of
    /// the file is no edge.
    pub fn nearest(&self, part: &Part, triangle: u32, at: Vec3) -> Option<Edge> {
        let p = part.corners(triangle as usize)?;
        let t = part.triangles[triangle as usize];
        let far = |k: usize| {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            let along = (b - a).length_squared().max(f32::MIN_POSITIVE);
            let s = ((at - a).dot(b - a) / along).clamp(0.0, 1.0);
            a.lerp(b, s).distance_squared(at)
        };
        let k = (0..3)
            .filter(|&k| !hidden(part, &self.twins, triangle as usize, k))
            .min_by(|&a, &b| far(a).total_cmp(&far(b)))?;
        let (a, b) = side(t, k);
        Some(edge(a, b))
    }

    /// The shortest way along edges from the nearer end of `from` to `to`,
    /// both included.
    pub fn way(&self, part: &Part, from: Edge, to: Edge) -> Vec<Edge> {
        let place = |i: u32| part.points[i as usize];
        let size = part.bounds().map_or(1.0, |(l, h)| (h - l).length());
        let unit = f64::from(size.max(f32::MIN_POSITIVE)) / 1e9;
        let mut last: HashMap<u32, (u64, u32)> = HashMap::new();
        let mut heap = BinaryHeap::new();
        for i in from {
            heap.push((Reverse(0u64), i, NONE));
        }
        let mut end = None;
        while let Some((Reverse(cost), i, before)) = heap.pop() {
            if last.contains_key(&i) {
                continue;
            }
            last.insert(i, (cost, before));
            if to.contains(&i) {
                end = Some(i);
                break;
            }
            for &j in self.near.get(&i).map_or(&[][..], Vec::as_slice) {
                let step = (f64::from(place(i).distance(place(j))) / unit) as u64 + 1;
                heap.push((Reverse(cost + step), j, i));
            }
        }
        let mut out = vec![to];
        let mut at = end;
        while let Some(i) = at {
            let before = last.get(&i).map_or(NONE, |l| l.1);
            if before == NONE {
                break;
            }
            out.push(edge(i, before));
            at = Some(before);
        }
        out.push(from);
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// A line that only parts a polygon into triangles.
fn hidden(part: &Part, twins: &[[u32; 3]], t: usize, k: usize) -> bool {
    let twin = twins[t][k];
    twin != NONE
        && part.polygons.len() == part.triangles.len()
        && part.polygons[t] == part.polygons[twin as usize / 3]
}

/// Goes on from `first` at both ends as straight as edges allow, until they
/// turn, stop or meet.
pub fn loop_of(part: &Part, net: &Net, first: Edge) -> Vec<Edge> {
    let place = |i: u32| part.points[i as usize];
    let mut out = vec![first];
    for (mut a, mut b) in [(first[0], first[1]), (first[1], first[0])] {
        loop {
            let along = (place(b) - place(a)).normalize_or_zero();
            let list = net.near.get(&b).map_or(&[][..], Vec::as_slice);
            let turn = |i: u32| (place(i) - place(b)).normalize_or_zero().dot(along);
            let next = list.iter().copied().filter(|&i| i != a);
            let Some(next) = next.max_by(|&i, &j| turn(i).total_cmp(&turn(j)).then(j.cmp(&i)))
            else {
                break;
            };
            // Two ways of the same worth are a fork, not a line; so is a
            // sharp turn.
            let rivals = list
                .iter()
                .filter(|&&i| i != a && i != next && turn(i) > turn(next) - 0.02)
                .count();
            let step = edge(b, next);
            if turn(next) < 0.6 || rivals > 0 || out.contains(&step) {
                break;
            }
            out.push(step);
            (a, b) = (b, next);
        }
    }
    out.sort_unstable();
    out
}

impl Layout {
    /// The seams of this layout, by part: edges whose two triangles do not
    /// lie together.
    pub fn seams(&self, scene: &Scene) -> Vec<Vec<Edge>> {
        let count = scene.parts.len();
        let mut out = vec![Vec::new(); count];
        // The vertex of the layout under each corner.
        let mut corners: Vec<Vec<[(u32, u32); 3]>> = scene
            .parts
            .iter()
            .map(|p| vec![[(NONE, NONE); 3]; p.triangles.len()])
            .collect();
        for (i, island) in self.islands.iter().enumerate() {
            for (&t, c) in island.triangles.iter().zip(&island.corners) {
                corners[island.part as usize][t as usize] = c.map(|v| (i as u32, v));
            }
        }
        for ((part, corners), out) in scene.parts.iter().zip(&corners).zip(&mut out) {
            for (t, near) in twins(part).iter().enumerate() {
                for k in 0..3 {
                    let twin = near[k];
                    if twin == NONE || (twin as usize) < t * 3 + k {
                        continue;
                    }
                    let (u, l) = (twin as usize / 3, twin as usize % 3);
                    if corners[t][k] != corners[u][(l + 1) % 3]
                        || corners[t][(k + 1) % 3] != corners[u][l]
                    {
                        let (a, b) = side(part.triangles[t], k);
                        out.push(edge(a, b));
                    }
                }
            }
            out.sort_unstable();
            out.dedup();
        }
        out
    }

    /// The same cut with `edges` of `part` as seams, or without them.
    pub fn with_seams(&self, scene: &Scene, part: usize, edges: &[Edge], on: bool) -> Cut {
        let mut all = self.seams(scene);
        if let Some(list) = all.get_mut(part) {
            list.retain(|e| !edges.contains(e));
            if on {
                list.extend_from_slice(edges);
                list.sort_unstable();
            }
        }
        Cut::Seams { edges: all }
    }
}
