// SPDX-License-Identifier: Apache-2.0

//! Cuts a part into islands that can be laid flat. xatlas makes the first
//! pieces; neighbours are then joined again while the stretch stays small,
//! first across borders that are flat and in plain sight, so the seams that
//! stay lie at bends and in hidden places.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use glam::Vec3;
use obvhs::BvhBuildParams;
use obvhs::cwbvh::builder::build_cwbvh;
use obvhs::ray::{Ray, RayHit};
use obvhs::triangle::Triangle;
use peltit_mesh::Part;
use rayon::prelude::*;

use crate::flatten::{Flatten, crosses, flatten};
use crate::measure::fit;
use crate::pack::upright;
use crate::topology::{Island, NONE, pieces, side};
use crate::{Error, Progress};

/// The angle between faces from which an edge with split normals is sharp.
const SHARP: f32 = 40.0;
/// Triangles that xatlas gets in one piece. Its time grows with their
/// square.
const GROUP: usize = 400;

/// What the cutting needs to know of a part.
pub struct Surface<'a> {
    pub part: &'a Part,
    pub number: u32,
    pub twins: Vec<[u32; 3]>,
    normals: Vec<Vec3>,
    middles: Vec<Vec3>,
    areas: Vec<f32>,
}

impl<'a> Surface<'a> {
    pub fn new(part: &'a Part, number: u32) -> Self {
        let faces: Vec<(Vec3, Vec3, f32)> = (0..part.triangles.len())
            .into_par_iter()
            .map(|i| {
                let [a, b, c] = part.corners(i).unwrap_or_default();
                let n = (b - a).cross(c - a);
                let length = n.length();
                ((a + b + c) / 3.0, n.normalize_or_zero(), length / 2.0)
            })
            .collect();
        Self {
            part,
            number,
            twins: crate::topology::twins(part),
            middles: faces.iter().map(|f| f.0).collect(),
            normals: faces.iter().map(|f| f.1).collect(),
            areas: faces.iter().map(|f| f.2).collect(),
        }
    }

    fn twin(&self, at: u32) -> u32 {
        self.twins[at as usize / 3][at as usize % 3]
    }

    /// Whether the shading breaks at a side and the surface bends there.
    fn sharp(&self, at: u32) -> bool {
        let twin = self.twin(at);
        if twin == NONE {
            return true;
        }
        let (t, u) = (at as usize / 3, twin as usize / 3);
        if self.normals[t].dot(self.normals[u]) > SHARP.to_radians().cos() {
            return false;
        }
        let (Some(a), Some(b)) = (self.part.normals.get(t), self.part.normals.get(u)) else {
            return true;
        };
        let (k, l) = (at as usize % 3, twin as usize % 3);
        let same = |a: Vec3, b: Vec3| a.dot(b) > 0.999 * a.length() * b.length();
        !(same(a[k], b[(l + 1) % 3]) && same(a[(k + 1) % 3], b[l]))
    }

    fn length(&self, at: u32) -> f32 {
        let (a, b) = side(self.part.triangles[at as usize / 3], at as usize % 3);
        self.part.points[a as usize].distance(self.part.points[b as usize])
    }

    /// Grows pieces from `seeds` inside `piece` until they meet, along the
    /// flattest ways. Gives the number of the seed for each triangle.
    fn grow(&self, piece: &[u32], seeds: &[u32], open: &dyn Fn(u32) -> bool) -> Vec<u32> {
        let at: HashMap<u32, usize> = piece.iter().enumerate().map(|(i, &t)| (t, i)).collect();
        let mut owner = vec![NONE; piece.len()];
        let mut heap = BinaryHeap::new();
        for (g, &s) in seeds.iter().enumerate() {
            heap.push((Reverse(0u64), Reverse(s), g as u32));
        }
        let size: f32 = piece.iter().map(|&t| self.areas[t as usize]).sum();
        let unit = f64::from(size.sqrt().max(f32::MIN_POSITIVE)) / 1e9;
        while let Some((Reverse(cost), Reverse(t), g)) = heap.pop() {
            let Some(o) = at.get(&t).and_then(|&i| owner.get_mut(i)) else {
                continue;
            };
            if *o != NONE {
                continue;
            }
            *o = g;
            let seed = seeds[g as usize] as usize;
            for k in 0..3 {
                let twin = self.twin(t * 3 + k);
                if twin == NONE || !open(t * 3 + k) {
                    continue;
                }
                let u = twin as usize / 3;
                let gone = self.middles[t as usize].distance(self.middles[u]);
                let bend = 2.0
                    - self.normals[seed].dot(self.normals[u])
                    - self.normals[t as usize].dot(self.normals[u]);
                let step = f64::from(gone * (1.0 + 6.0 * bend)) / unit;
                heap.push((Reverse(cost + step as u64 + 1), Reverse(u as u32), g));
            }
        }
        owner
    }

    /// Cuts a piece in two of about the same size.
    fn halve(&self, piece: &[u32], open: &dyn Fn(u32) -> bool) -> [Vec<u32>; 2] {
        // How far apart two triangles are, by place and by direction.
        let size: f32 = piece.iter().map(|&t| self.areas[t as usize]).sum();
        let size = size.sqrt().max(f32::MIN_POSITIVE);
        let far = |from: u32| {
            let d = |t: u32| {
                let (t, f) = (t as usize, from as usize);
                self.middles[t].distance(self.middles[f]) / size + 1.0
                    - self.normals[t].dot(self.normals[f])
            };
            let list = piece.iter().copied();
            list.max_by(|&a, &b| d(a).total_cmp(&d(b)).then(b.cmp(&a)))
        };
        let first = far(piece[0]).unwrap_or(piece[0]);
        let mut second = far(first).unwrap_or(first);
        if first == second {
            second = piece.iter().copied().find(|&t| t != first).unwrap_or(first);
        }
        let owner = self.grow(piece, &[first, second], open);
        let mut out = [Vec::new(), Vec::new()];
        for (&t, &o) in piece.iter().zip(&owner) {
            out[usize::from(o == 1)].push(t);
        }
        out
    }

    /// Lays a piece flat; None when it folds, crosses itself or stretches
    /// more than `limits` allow.
    pub fn lay(
        &self,
        piece: Vec<u32>,
        how: Flatten,
        open: &dyn Fn(u32) -> bool,
        limits: Limits,
    ) -> Option<Island> {
        let mut island = Island::new(self.part, self.number, &self.twins, piece, open);
        island.uv = flatten(&island, &island.places(self.part), how)?;
        let fit = fit(&island, self.part);
        let good = fit.turned <= 1e-5
            && fit.stretch <= limits.stretch
            && fit.squeezed <= limits.squeezed
            && (limits.fill == 0.0 || fill(&island) >= limits.fill)
            && !crosses(&island);
        if !good {
            return None;
        }
        // Lengths are those of the model.
        let scale = (island.area(self.part) / island.uv_area()).sqrt();
        if scale.is_finite() {
            for p in &mut island.uv {
                *p *= scale;
            }
        }
        Some(island)
    }

    /// Lays a piece flat, cutting it further where it cannot be. The number
    /// tells how many times.
    pub fn lay_all(
        &self,
        piece: Vec<u32>,
        how: Flatten,
        open: &(dyn Fn(u32) -> bool + Sync),
        limits: Limits,
    ) -> (Vec<Island>, usize) {
        let mut done = Vec::new();
        let mut cuts = 0;
        let mut todo = vec![piece];
        while let Some(piece) = todo.pop() {
            let last = piece.len() == 1;
            if let Some(island) = self.lay(piece.clone(), how, open, limits) {
                done.push(island);
            } else if last {
                // A triangle without area: a point will do.
                let mut island = Island::new(self.part, self.number, &self.twins, piece, open);
                island.uv = vec![glam::Vec2::ZERO; island.points.len()];
                done.push(island);
            } else {
                cuts += 1;
                todo.extend(
                    self.halve(&piece, open)
                        .into_iter()
                        .filter(|p| !p.is_empty()),
                );
            }
        }
        (done, cuts)
    }
}

fn fill(island: &Island) -> f32 {
    let by = glam::Vec2::from_angle(upright(&island.uv));
    let (mut low, mut high) = (glam::Vec2::MAX, glam::Vec2::MIN);
    for p in &island.uv {
        let p = by.rotate(*p);
        low = low.min(p);
        high = high.max(p);
    }
    // A cross of six squares fills exactly half.
    island.uv_area() / (high - low).element_product() * 1.001
}

/// What is still a good island.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub stretch: f32,
    pub squeezed: f32,
    /// The least share of its box that it covers: ragged islands waste the
    /// map.
    pub fill: f32,
}

impl Limits {
    pub const NONE: Limits = Limits {
        stretch: f32::INFINITY,
        squeezed: 1.0,
        fill: 0.0,
    };
    const PIECE: Limits = Limits {
        stretch: 1.3,
        squeezed: 0.02,
        fill: 0.0,
    };
    const JOINED: Limits = Limits {
        stretch: 1.08,
        squeezed: 0.002,
        fill: 0.5,
    };
}

/// Islands of a part before they are laid flat.
pub struct Pieces {
    pub triangles: Vec<Vec<u32>>,
    /// By side (`3 * triangle + side`): the triangles lie together there.
    pub glued: Vec<bool>,
}

/// Finds islands for a part.
pub fn automatic(
    surface: &Surface<'_>,
    few: bool,
    sharp: bool,
    progress: Progress<'_>,
) -> Result<Pieces, Error> {
    let part = surface.part;
    // Sides an island may cross.
    let open: Vec<bool> = (0..part.triangles.len() as u32 * 3)
        .into_par_iter()
        .map(|at| surface.twin(at) != NONE && !(sharp && surface.sharp(at)))
        .collect();
    let open = |at: u32| open[at as usize];

    let mut groups = vec![0u32; part.triangles.len()];
    let mut next = 0;
    let parted: Vec<(Vec<u32>, Vec<u32>, usize)> = pieces(&surface.twins, &open)
        .into_par_iter()
        .map(|piece| {
            let count = piece.len().div_ceil(GROUP);
            if count == 1 {
                let owner = vec![0; piece.len()];
                return (piece, owner, 1);
            }
            let seeds: Vec<u32> = (0..count).map(|i| piece[i * piece.len() / count]).collect();
            let owner = surface.grow(&piece, &seeds, &open);
            (piece, owner, count)
        })
        .collect();
    for (piece, owner, count) in parted {
        for (t, o) in piece.into_iter().zip(owner) {
            groups[t as usize] = next + if o == NONE { 0 } else { o };
        }
        next += count as u32;
    }
    if !progress(0.05) {
        return Err(Error::Cancelled);
    }
    let positions: Vec<[f32; 3]> = part.points.iter().map(|p| p.to_array()).collect();
    let mesh = peltit_xatlas::Mesh {
        positions: &positions,
        indices: &part.triangles,
        groups: Some(&groups),
        ..Default::default()
    };
    // Only its cuts are taken: packing on a tiny map costs nothing.
    let options = peltit_xatlas::Options {
        padding: 0,
        resolution: 128,
        ..Default::default()
    };
    let cut = peltit_xatlas::unwrap(&mesh, &options, &|stage, percent| {
        let share = match stage {
            peltit_xatlas::Stage::Charts => percent as f32 / 100.0,
            peltit_xatlas::Stage::Reading => 0.0,
            _ => 1.0,
        };
        progress(0.05 + 0.35 * share)
    })?;
    let names: Vec<u32> = cut
        .indices
        .iter()
        .enumerate()
        .map(|(t, v)| {
            let chart = cut.vertices[v[0] as usize].chart;
            // Empty triangles are in no chart; each stays by itself.
            chart.unwrap_or(cut.charts + t as u32)
        })
        .collect();
    let same = |at: u32| {
        let twin = surface.twin(at);
        open(at) && twin != NONE && names[at as usize / 3] == names[twin as usize / 3]
    };
    let pieces: Vec<Vec<u32>> = pieces(&surface.twins, &same)
        .into_par_iter()
        .flat_map_iter(|piece| {
            let (islands, _) = surface.lay_all(piece, Flatten::Lscm, &same, Limits::PIECE);
            islands.into_iter().map(|i| i.triangles)
        })
        .collect();
    if !progress(0.5) {
        return Err(Error::Cancelled);
    }
    let mut owner = vec![0u32; part.triangles.len()];
    for (i, piece) in pieces.iter().enumerate() {
        for &t in piece {
            owner[t as usize] = i as u32;
        }
    }
    let glued = (0..owner.len() as u32 * 3)
        .map(|at| {
            let twin = surface.twin(at);
            same(at) && owner[at as usize / 3] == owner[twin as usize / 3]
        })
        .collect();
    let pieces = Pieces {
        triangles: pieces,
        glued,
    };
    if few {
        join(surface, pieces, &owner, &open, progress)
    } else {
        Ok(pieces)
    }
}

/// How plainly each triangle is seen from outside, 0 to 1. What faces down
/// counts for less.
fn sight(surface: &Surface<'_>) -> Vec<f32> {
    let part = surface.part;
    let boxes: Vec<Triangle> = (0..part.triangles.len())
        .map(|i| {
            let [v0, v1, v2] = part.corners(i).unwrap_or_default().map(Into::into);
            Triangle { v0, v1, v2 }
        })
        .collect();
    let mut time = std::time::Duration::default();
    let bvh = build_cwbvh(&boxes, BvhBuildParams::fast_build(), &mut time);
    let size = part.bounds().map_or(1.0, |(lo, hi)| (hi - lo).length());
    const RAYS: usize = 24;
    (0..part.triangles.len())
        .into_par_iter()
        .map(|i| {
            let n = surface.normals[i];
            if n == Vec3::ZERO {
                return 0.0;
            }
            let (x, y) = n.any_orthonormal_pair();
            let from = surface.middles[i] + n * size * 1e-4;
            let mut sum = 0.0;
            for r in 0..RAYS {
                let up = 1.0 - (r as f32 + 0.5) / RAYS as f32;
                let around = r as f32 * 2.399_963;
                let flat = (1.0 - up).sqrt();
                let d = n * up.sqrt() + (x * around.cos() + y * around.sin()) * flat;
                let mut hit = RayHit::none();
                let ray = Ray::new(from.into(), d.into(), 0.0, size * 2.0);
                let blocked = bvh.ray_traverse(ray, &mut hit, |ray, id| {
                    boxes[bvh.primitive_indices[id] as usize].intersect(ray)
                });
                if !blocked {
                    sum += if d.y < -0.3 { 0.4 } else { 1.0 };
                }
            }
            sum / RAYS as f32
        })
        .collect()
}

/// The longest stretch of `sides` that hang together; None when that is all
/// of them.
fn longest(surface: &Surface<'_>, sides: &[u32]) -> Option<Vec<u32>> {
    let ends = |at: u32| side(surface.part.triangles[at as usize / 3], at as usize % 3);
    let mut left: Vec<u32> = sides.to_vec();
    let mut best: (f32, Vec<u32>) = (-1.0, Vec::new());
    while let Some(first) = left.pop() {
        let mut chain = vec![first];
        let (a, b) = ends(first);
        let mut points = HashSet::from([a, b]);
        loop {
            let before = chain.len();
            left.retain(|&at| {
                let (a, b) = ends(at);
                let touches = points.contains(&a) || points.contains(&b);
                if touches {
                    points.extend([a, b]);
                    chain.push(at);
                }
                !touches
            });
            if chain.len() == before {
                break;
            }
        }
        let length = chain.iter().map(|&at| surface.length(at)).sum();
        if length > best.0 {
            best = (length, chain);
        }
    }
    (best.1.len() < sides.len()).then_some(best.1)
}

/// The straight run of `sides` that holds the longest one; None when it is
/// short beside a piece of the area `size`: a thin neck is no gain.
fn straight(surface: &Surface<'_>, sides: &[u32], size: f32) -> Option<Vec<u32>> {
    let points = &surface.part.points;
    let ends = |at: u32| side(surface.part.triangles[at as usize / 3], at as usize % 3);
    let along = |at: u32| {
        let (a, b) = ends(at);
        (points[b as usize] - points[a as usize]).normalize_or_zero()
    };
    let first = *sides.iter().max_by(|&&a, &&b| {
        surface
            .length(a)
            .total_cmp(&surface.length(b))
            .then(b.cmp(&a))
    })?;
    let way = along(first);
    let near: Vec<u32> = sides
        .iter()
        .copied()
        .filter(|&at| along(at).dot(way).abs() > 0.98)
        .collect();
    let run = longest(surface, &near).unwrap_or(near);
    let length: f32 = run.iter().map(|&at| surface.length(at)).sum();
    (run.len() < sides.len() && length > 0.3 * size.sqrt()).then_some(run)
}

/// The border between two pieces.
#[derive(Default)]
struct Border {
    /// What it is worth to lose it.
    worth: f32,
    /// Its sides, each from one of its triangles.
    sides: Vec<u32>,
}

/// Joins neighbours while the result lies well.
fn join(
    surface: &Surface<'_>,
    pieces: Pieces,
    owner: &[u32],
    open: &(dyn Fn(u32) -> bool + Sync),
    progress: Progress<'_>,
) -> Result<Pieces, Error> {
    let seen = sight(surface);
    let mut glued = pieces.glued;
    let start = pieces.triangles.len();
    // Names of joined pieces are new, so a failed pair is never tried again.
    let size = |piece: &Vec<u32>| {
        let sum: f32 = piece.iter().map(|&t| surface.areas[t as usize]).sum();
        sum.max(f32::MIN_POSITIVE)
    };
    let mut areas: Vec<f32> = pieces.triangles.iter().map(size).collect();
    let mut pieces: Vec<Option<Vec<u32>>> = pieces.triangles.into_iter().map(Some).collect();
    let mut borders: HashMap<(u32, u32), Border> = HashMap::new();
    for at in 0..owner.len() as u32 * 3 {
        let twin = surface.twin(at);
        if twin == NONE || twin < at || !open(at) {
            continue;
        }
        let (t, u) = (at as usize / 3, twin as usize / 3);
        let (a, b) = (owner[t], owner[u]);
        if a != b {
            let flat = (1.0 + surface.normals[t].dot(surface.normals[u])) / 2.0;
            let sight = 0.3 + (seen[t] + seen[u]) / 2.0;
            let border = borders.entry((a.min(b), a.max(b))).or_default();
            border.worth += surface.length(at) * flat * flat * sight;
            border.sides.push(at);
        }
    }
    let mut failed: HashSet<(u32, u32)> = HashSet::new();
    loop {
        let mut list: Vec<(f32, (u32, u32))> = borders
            .iter()
            .filter(|(pair, _)| !failed.contains(*pair))
            // Small pairs first: an island that took its neighbours one by
            // one would be laid flat anew for each.
            .map(|(&pair, border)| {
                (
                    border.worth / (areas[pair.0 as usize] + areas[pair.1 as usize]),
                    pair,
                )
            })
            .collect();
        list.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut busy = HashSet::new();
        list.retain(|(_, (a, b))| {
            let free = !busy.contains(a) && !busy.contains(b);
            // A better pair of the same pieces goes first, this round or
            // the next.
            busy.insert(*a);
            busy.insert(*b);
            free
        });
        if list.is_empty() {
            break;
        }
        let left = pieces.iter().flatten().count();
        if !progress(0.5 + 0.4 * (1.0 - left as f32 / start as f32)) {
            return Err(Error::Cancelled);
        }
        type Tried = ((u32, u32), Option<Vec<u32>>);
        let tried: Vec<Tried> = list
            .into_par_iter()
            .map(|(_, pair)| {
                let get = |i: u32| pieces[i as usize].iter().flatten().copied();
                let both: Vec<u32> = get(pair.0).chain(get(pair.1)).collect();
                let lies = |sides: &[u32]| {
                    let sides: HashSet<u32> = sides.iter().copied().collect();
                    let within = |at: u32| {
                        glued[at as usize]
                            || sides.contains(&at)
                            || sides.contains(&surface.twin(at))
                    };
                    let island = surface.lay(both.clone(), Flatten::Lscm, &within, Limits::JOINED);
                    island.is_some()
                };
                let sides = &borders[&pair].sides;
                // The two halves of a tube meet twice: one seam has to stay.
                let sides = if lies(sides) {
                    Some(sides.clone())
                } else {
                    let area = |i| get(i).map(|t| surface.areas[t as usize]).sum::<f32>();
                    longest(surface, sides)
                        .filter(|part| lies(part))
                        .or_else(|| {
                            let size = area(pair.0).min(area(pair.1));
                            straight(surface, sides, size).filter(|part| lies(part))
                        })
                };
                (pair, sides)
            })
            .collect();
        for ((a, b), sides) in tried {
            let Some(sides) = sides else {
                failed.insert((a, b));
                continue;
            };
            for at in sides {
                glued[at as usize] = true;
                glued[surface.twin(at) as usize] = true;
            }
            let new = pieces.len() as u32;
            let mut joined = pieces[a as usize].take().unwrap_or_default();
            joined.extend(pieces[b as usize].take().unwrap_or_default());
            areas.push(size(&joined));
            pieces.push(Some(joined));
            borders.remove(&(a, b));
            let mut touched: Vec<((u32, u32), Border)> = borders
                .extract_if(|(x, y), _| [x, y].into_iter().any(|i| *i == a || *i == b))
                .collect();
            // A map has no order, but the same model must give the same cut.
            touched.sort_unstable_by_key(|t| t.0);
            for ((x, y), border) in touched {
                let other = if x == a || x == b { y } else { x };
                // What did not lie with a part will not lie with the whole.
                if failed.contains(&(x, y)) {
                    failed.insert((other, new));
                }
                let sum = borders.entry((other, new)).or_default();
                sum.worth += border.worth;
                sum.sides.extend(border.sides);
            }
        }
    }
    let mut out = Pieces {
        triangles: pieces.into_iter().flatten().collect(),
        glued,
    };
    smooth(surface, &mut out, open);
    Ok(out)
}

/// Takes the teeth off the seams: a triangle that hangs on its island by one
/// side goes to the neighbour that holds it by more, or by the inner line of
/// a polygon.
fn smooth(surface: &Surface<'_>, pieces: &mut Pieces, open: &dyn Fn(u32) -> bool) {
    let part = surface.part;
    let whole = part.polygons.len() == part.triangles.len();
    let mut owner = vec![0u32; part.triangles.len()];
    let mut count = vec![0usize; pieces.triangles.len()];
    for (i, piece) in pieces.triangles.iter().enumerate() {
        count[i] = piece.len();
        for &t in piece {
            owner[t as usize] = i as u32;
        }
    }
    let glued = &mut pieces.glued;
    for _ in 0..4 {
        let mut moved = false;
        for t in 0..owner.len() {
            let mine = owner[t];
            let sides = [0, 1, 2].map(|k| (t * 3 + k) as u32);
            let held = sides.iter().filter(|&&at| glued[at as usize]).count();
            if held != 1 || count[mine as usize] < 3 {
                continue;
            }
            // Who is across the free sides, and what holding there is worth.
            let across: Vec<(u32, u32, bool)> = sides
                .iter()
                .filter(|&&at| !glued[at as usize] && open(at))
                .map(|&at| {
                    let other = surface.twin(at) / 3;
                    let inner = whole && part.polygons[t] == part.polygons[other as usize];
                    (at, owner[other as usize], inner)
                })
                .collect();
            let to = match across[..] {
                [a, b] if a.1 == b.1 && a.1 != mine => Some(a.1),
                _ => {
                    let inner = across.iter().find(|a| a.2 && a.1 != mine);
                    inner.map(|a| a.1)
                }
            };
            // The line of a polygon that holds it here must not be cut.
            let kept = sides.iter().any(|&at| {
                let twin = surface.twin(at);
                glued[at as usize] && whole && part.polygons[t] == part.polygons[twin as usize / 3]
            });
            let Some(to) = to.filter(|_| !kept) else {
                continue;
            };
            for &at in &sides {
                let twin = surface.twin(at);
                if glued[at as usize] {
                    glued[at as usize] = false;
                    glued[twin as usize] = false;
                }
            }
            for (at, other, _) in across {
                if other == to {
                    glued[at as usize] = true;
                    glued[surface.twin(at) as usize] = true;
                }
            }
            owner[t] = to;
            count[mine as usize] -= 1;
            count[to as usize] += 1;
            moved = true;
        }
        if !moved {
            break;
        }
    }
    for piece in &mut pieces.triangles {
        piece.clear();
    }
    for (t, &o) in owner.iter().enumerate() {
        pieces.triangles[o as usize].push(t as u32);
    }
}
