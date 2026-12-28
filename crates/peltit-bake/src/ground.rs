// SPDX-License-Identifier: Apache-2.0

//! The surface that rays hit, and the rays on the processor.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec3A};
use obvhs::BvhBuildParams;
use obvhs::cwbvh::CwBvh;
use obvhs::cwbvh::builder::build_cwbvh;
use obvhs::ray::RayHit;
use obvhs::triangle::Triangle;
use peltit_mesh::Scene;
use rayon::prelude::*;

pub const NONE: u32 = u32::MAX;

/// A little over the edge, or a ray may pass between two triangles.
const EDGE: f32 = 1e-6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Tri {
    pub v0: Vec3,
    pub group: u32,
    pub e1: Vec3,
    pub e2: Vec3,
    pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Ray {
    pub origin: Vec3,
    /// 0 hits every triangle, else those of the group.
    pub group: u32,
    pub direction: Vec3,
    pub limit: f32,
}

/// `tri` is [`NONE`] for a miss; `t` is the limit then.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Hit {
    pub t: f32,
    pub u: f32,
    pub v: f32,
    pub tri: u32,
}

/// A point where many rays start.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Probe {
    pub point: Vec3,
    /// Smooth, and of the face.
    pub normal: u32,
    pub face: u32,
    pub seed: u32,
    pub group: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kernel {
    Occlusion = 0,
    Relief = 1,
    Thickness = 2,
}

/// How a [`Kernel`] is run.
#[derive(Clone, Copy, Debug)]
pub struct Gather {
    pub kernel: Kernel,
    pub reach: f32,
    /// How far from the face rays start.
    pub lift: f32,
    pub least: u32,
    pub most: u32,
    /// The squared spread of the mean that is good enough; 0 sends all.
    pub enough: f32,
}

/// Triangles in a tree.
pub struct Ground {
    /// Tells grounds apart, for what is kept of them on the card.
    pub number: u64,
    pub bvh: CwBvh,
    /// In the order of the tree.
    pub tris: Vec<Tri>,
    /// The part and the triangle in it.
    pub owners: Vec<(u32, u32)>,
}

impl Ground {
    /// `group` names the group of a triangle; None leaves it out.
    pub fn new(scene: &Scene, group: &(dyn Fn(u32, u32) -> Option<u32> + Sync)) -> Option<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let all: Vec<(u32, u32, u32)> = scene
            .parts
            .par_iter()
            .enumerate()
            .flat_map(|(p, part)| {
                (0..part.triangles.len())
                    .into_par_iter()
                    .filter_map(move |t| {
                        let [a, b, c] = part.corners(t)?;
                        // One broken point must not spoil the tree.
                        let fine = a.is_finite() && b.is_finite() && c.is_finite();
                        let group = group(p as u32, t as u32).filter(|_| fine)?;
                        Some((p as u32, t as u32, group))
                    })
            })
            .collect();
        if all.is_empty() {
            return None;
        }
        let corners = |&(p, t, _): &(u32, u32, u32)| {
            let part = &scene.parts[p as usize];
            part.corners(t as usize).unwrap_or_default()
        };
        let boxes: Vec<Triangle> = all
            .par_iter()
            .map(|one| {
                let [v0, v1, v2] = corners(one).map(Vec3A::from);
                Triangle { v0, v1, v2 }
            })
            .collect();
        let bvh = build_cwbvh(
            &boxes,
            BvhBuildParams::very_fast_build(),
            &mut Duration::default(),
        );
        drop(boxes);
        let tris = bvh
            .primitive_indices
            .par_iter()
            .map(|&i| {
                let one = &all[i as usize];
                let [v0, b, c] = corners(one);
                Tri {
                    v0,
                    group: one.2,
                    e1: b - v0,
                    e2: c - v0,
                    pad: [0.0; 2],
                }
            })
            .collect();
        let owners = bvh
            .primitive_indices
            .par_iter()
            .map(|&i| (all[i as usize].0, all[i as usize].1))
            .collect();
        Some(Self {
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            bvh,
            tris,
            owners,
        })
    }

    pub fn trace(&self, o: Vec3, d: Vec3, limit: f32, group: u32, cull: bool) -> Hit {
        // The tree goes the wrong way for a minus zero.
        let d = d + Vec3::ZERO;
        let mut found = Hit {
            t: limit,
            u: 0.0,
            v: 0.0,
            tri: NONE,
        };
        let ray = obvhs::ray::Ray::new(o.into(), d.into(), 0.0, limit);
        let mut hit = RayHit::none();
        self.bvh.ray_traverse(ray, &mut hit, |_, id| {
            let tri = &self.tris[id];
            if group != 0 && tri.group != group {
                return f32::INFINITY;
            }
            let p = d.cross(tri.e2);
            let det = tri.e1.dot(p);
            if det == 0.0 || (cull && det < 0.0) {
                return f32::INFINITY;
            }
            let k = 1.0 / det;
            let s = o - tri.v0;
            let q = s.cross(tri.e1);
            let (u, v, t) = (s.dot(p) * k, d.dot(q) * k, tri.e2.dot(q) * k);
            if u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && t >= 0.0 && t < found.t {
                found = Hit {
                    t,
                    u,
                    v,
                    tri: id as u32,
                };
                return t;
            }
            f32::INFINITY
        });
        found
    }

    /// The mean of what many rays from `probe` say; see `rays.wgsl`.
    pub fn gather(&self, probe: &Probe, g: &Gather) -> f32 {
        let inward = g.kernel == Kernel::Thickness;
        let side = if inward { -1.0 } else { 1.0 };
        let n = unoct(probe.normal) * side;
        let face = unoct(probe.face) * side;
        let s = if n.z >= 0.0 { 1.0 } else { -1.0 };
        let a = -1.0 / (s + n.z);
        let b = n.x * n.y * a;
        let t1 = Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
        let t2 = Vec3::new(b, s + n.y * n.y * a, -n.y);
        let h = hash(probe.seed);
        let turn = Vec2::new((h & 0xffff) as f32, (h >> 16) as f32) / 65536.0;
        let (mut sum, mut squares, mut count) = (0.0f32, 0.0f32, 0.0f32);
        for k in 0..g.most {
            if k >= g.least && k % 8 == 0 && count > 0.0 {
                let mean = sum / count;
                if (squares / count - mean * mean).max(0.0) < g.enough * count {
                    break;
                }
            }
            let x = turn + k as f32 * Vec2::new(0.754_877_7, 0.569_840_3);
            let x = x - x.floor();
            let (sin, cos) = (std::f32::consts::TAU * x.y).sin_cos();
            let across = (t1 * cos + t2 * sin) * x.x.sqrt();
            let value = if g.kernel == Kernel::Relief {
                // A wall on the way there: down from behind it, a ray would see
                // the inside of the model.
                let from = probe.point + face * g.lift;
                let up = across + n;
                if self.trace(from, up, g.reach, probe.group, false).tri != NONE {
                    sum += 1.0;
                    squares += 1.0;
                    count += 1.0;
                    continue;
                }
                let o = probe.point + up * g.reach;
                1.0 - self.trace(o, -n, 2.0 * g.reach, probe.group, false).t / g.reach
            } else {
                let d = across + n * (1.0 - x.x).max(0.0).sqrt();
                if d.dot(face) <= 0.0 {
                    continue;
                }
                let o = probe.point + face * g.lift;
                let far = self.trace(o, d, g.reach, probe.group, false).t / g.reach;
                let far = far.min(1.0);
                if inward { far } else { far * far }
            };
            sum += value;
            squares += value * value;
            count += 1.0;
        }
        if count > 0.0 { sum / count } else { 1.0 }
    }
}

fn hash(x: u32) -> u32 {
    let s = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

/// A direction in 32 bits.
pub fn oct(n: Vec3) -> u32 {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs());
    let sign = |x: f32| if x >= 0.0 { 1.0 } else { -1.0 };
    let e = if n.z >= 0.0 {
        Vec2::new(n.x, n.y)
    } else {
        Vec2::new((1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y))
    };
    let q = |x: f32| u32::from((x * 32767.0).round() as i16 as u16);
    q(e.x) | (q(e.y) << 16)
}

pub fn unoct(x: u32) -> Vec3 {
    let f = |x: u32| (f32::from(x as u16 as i16) / 32767.0).max(-1.0);
    let e = Vec2::new(f(x), f(x >> 16));
    let mut n = Vec3::new(e.x, e.y, 1.0 - e.x.abs() - e.y.abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize()
}
