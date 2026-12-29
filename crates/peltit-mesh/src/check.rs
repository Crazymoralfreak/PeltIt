// SPDX-License-Identifier: Apache-2.0

//! Faults of a mesh that spoil an unwrap or a bake.

use std::collections::HashMap;

use glam::Vec3;
use rayon::prelude::*;

use crate::{Part, repair};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fault {
    /// A coordinate that is not a number.
    NotFinite,
    /// A triangle without an area.
    Empty,
    /// The same triangle twice.
    Double,
    /// An edge of more than two triangles.
    ManyOnEdge,
    /// Neighbours that face opposite ways.
    Turned,
    /// A closed shell that faces inwards.
    Inside,
    /// Points that lie together but are not joined.
    Unjoined,
    /// Normals that are missing or zero.
    NoNormals,
    NoUv,
}

impl Fault {
    /// Baking gives a wrong result with it, not only a worse one.
    pub fn serious(self) -> bool {
        !matches!(self, Fault::NoUv | Fault::Unjoined | Fault::Empty)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub fault: Fault,
    /// Triangles of the part, in order. Empty when it is the whole part.
    pub triangles: Vec<u32>,
}

/// Points closer than this share of the size count as one.
pub(crate) const JOIN: f32 = 1e-5;

pub(crate) fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// Twice the area of a triangle, squared, against its longest side: tells a
/// sliver from a small triangle.
pub(crate) fn is_empty([a, b, c]: [Vec3; 3]) -> bool {
    let (ab, ac, bc) = (b - a, c - a, c - b);
    let longest = ab
        .length_squared()
        .max(ac.length_squared())
        .max(bc.length_squared());
    // Within the rounding of the coordinates themselves.
    longest == 0.0 || ab.as_dvec3().cross(ac.as_dvec3()).length() <= f64::from(longest) * 1e-7
}

pub fn check(part: &Part) -> Vec<Finding> {
    let bad: Vec<u32> = filter(part, |c| !c.iter().all(|p| p.is_finite()));
    let empty = filter(part, |c| c.iter().all(|p| p.is_finite()) && is_empty(c));
    let mut out = Vec::new();
    let mut add = |fault, triangles: Vec<u32>| {
        if !triangles.is_empty() {
            out.push(Finding { fault, triangles });
        }
    };
    add(Fault::NotFinite, bad);
    add(Fault::Empty, empty);
    add(Fault::Double, doubles(part));

    let edges = Edges::of(part);
    add(Fault::ManyOnEdge, edges.many(part));
    let shells = repair::shells(part, &edges);
    add(Fault::Turned, shells.turned());
    add(Fault::Inside, shells.inside(part));
    add(Fault::Unjoined, unjoined(part));
    if part.normals.is_empty() {
        out.push(Finding {
            fault: Fault::NoNormals,
            triangles: Vec::new(),
        });
    } else {
        let list: Vec<u32> = (0..part.normals.len())
            .filter(|&t| {
                part.normals[t]
                    .iter()
                    .any(|n| !n.is_finite() || n.length_squared() < 0.25)
            })
            .map(|t| t as u32)
            .collect();
        if !list.is_empty() {
            out.push(Finding {
                fault: Fault::NoNormals,
                triangles: list,
            });
        }
    }
    if part.uvs.is_empty() {
        out.push(Finding {
            fault: Fault::NoUv,
            triangles: Vec::new(),
        });
    }
    out
}

fn filter(part: &Part, wrong: impl Fn([Vec3; 3]) -> bool + Sync) -> Vec<u32> {
    (0..part.triangles.len())
        .into_par_iter()
        .filter(|&t| part.corners(t).is_some_and(&wrong))
        .map(|t| t as u32)
        .collect()
}

/// Later copies of a triangle, whichever way they face.
pub(crate) fn doubles(part: &Part) -> Vec<u32> {
    let mut all: Vec<([u32; 3], u32)> = part
        .triangles
        .par_iter()
        .enumerate()
        .map(|(i, t)| {
            let mut t = *t;
            t.sort_unstable();
            (t, i as u32)
        })
        .collect();
    all.par_sort_unstable();
    let mut out: Vec<u32> = all
        .windows(2)
        .filter(|w| w[0].0 == w[1].0)
        .map(|w| w[1].1)
        .collect();
    out.sort_unstable();
    out
}

/// The sides of triangles sorted by their edge, so that those of one edge
/// lie together.
pub(crate) struct Edges(pub Vec<((u32, u32), u32)>);

impl Edges {
    pub fn of(part: &Part) -> Self {
        let mut list: Vec<((u32, u32), u32)> = part
            .triangles
            .par_iter()
            .enumerate()
            .flat_map_iter(|(t, v)| {
                (0..3).map(move |k| (key(v[k], v[(k + 1) % 3]), (t * 3 + k) as u32))
            })
            .filter(|((a, b), _)| a != b)
            .collect();
        list.par_sort_unstable();
        Self(list)
    }

    /// The sides on each edge: triangle × 3 + side.
    pub fn groups(&self) -> impl Iterator<Item = &[((u32, u32), u32)]> {
        self.0.chunk_by(|a, b| a.0 == b.0)
    }

    fn many(&self, part: &Part) -> Vec<u32> {
        let mut wrong = vec![false; part.triangles.len()];
        for group in self.groups().filter(|g| g.len() > 2) {
            for (_, side) in group {
                wrong[*side as usize / 3] = true;
            }
        }
        listed(&wrong)
    }
}

pub(crate) fn listed(wrong: &[bool]) -> Vec<u32> {
    wrong
        .iter()
        .enumerate()
        .filter(|(_, w)| **w)
        .map(|(i, _)| i as u32)
        .collect()
}

/// The point each point can be joined to: the first one near it.
pub(crate) fn near(part: &Part) -> Vec<u32> {
    let mut target: Vec<u32> = (0..part.points.len() as u32).collect();
    let Some((lo, hi)) = part.bounds() else {
        return target;
    };
    let reach = (hi - lo).length() * JOIN;
    if !(reach.is_finite() && reach > 0.0) {
        return target;
    }
    let cell = |p: Vec3| ((p - lo) / reach).floor().as_ivec3();
    // Cells as large as the reach: neighbours lie in the 27 around.
    let mut cells: HashMap<glam::IVec3, Vec<u32>> = HashMap::with_capacity(part.points.len());
    for (i, &p) in part.points.iter().enumerate() {
        if !p.is_finite() {
            continue;
        }
        let at = cell(p);
        let mut found = None;
        'search: for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    let Some(list) = cells.get(&(at + glam::ivec3(x, y, z))) else {
                        continue;
                    };
                    found = list.iter().copied().find(|&j| {
                        part.points[j as usize].distance_squared(p) <= reach * reach
                            && part.skin.get(j as usize) == part.skin.get(i)
                    });
                    if found.is_some() {
                        break 'search;
                    }
                }
            }
        }
        match found {
            Some(j) => target[i] = j,
            None => cells.entry(at).or_default().push(i as u32),
        }
    }
    target
}

fn unjoined(part: &Part) -> Vec<u32> {
    let target = near(part);
    let mut moved: Vec<bool> = target
        .iter()
        .enumerate()
        .map(|(i, &t)| i as u32 != t)
        .collect();
    for (i, &t) in target.iter().enumerate() {
        if i as u32 != t {
            moved[t as usize] = true;
        }
    }
    let wrong: Vec<bool> = part
        .triangles
        .iter()
        .map(|t| t.iter().any(|&v| moved[v as usize]))
        .collect();
    listed(&wrong)
}
