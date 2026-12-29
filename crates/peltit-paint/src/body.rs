// SPDX-License-Identifier: Apache-2.0

//! The model as the brush feels it.

use std::sync::{Arc, Mutex, PoisonError};

use glam::{Vec2, Vec3, Vec3A};
use obvhs::BvhBuildParams;
use obvhs::aabb::Aabb;
use obvhs::bvh2::Bvh2;
use obvhs::bvh2::builder::build_bvh2_from_tris;
use obvhs::ray::{Ray, RayHit};
use obvhs::triangle::Triangle;
use peltit_mesh::{Part, Scene};

use crate::mark::Spread;
use crate::shots::{Eye, View};

pub(crate) struct Face {
    pub points: [Vec3; 3],
    pub normals: [Vec3; 3],
    pub uv: [Vec2; 3],
    pub part: u32,
    pub index: u32,
}

/// A place on the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: Vec3,
    pub normal: Vec3,
    pub part: u32,
    pub triangle: u32,
    pub uv: Vec2,
    pub(crate) face: u32,
}

pub struct Body {
    pub(crate) faces: Vec<Face>,
    tris: Vec<Triangle>,
    bvh: Option<Bvh2>,
    materials: Vec<Vec<u32>>,
    islands: Vec<Part>,
    /// From corner to corner of the box around it.
    pub size: f32,
    pub middle: Vec3,
    /// How it looks from the places of pictures.
    views: Mutex<Vec<(Eye, Arc<View>)>>,
}

impl Body {
    pub fn new(scene: &Scene) -> Self {
        let mut faces = Vec::new();
        for (p, part) in scene.parts.iter().enumerate() {
            for t in 0..part.triangles.len() {
                let (Some(points), Some(uv)) = (part.corners(t), part.uvs.get(t)) else {
                    continue;
                };
                let flat = (points[1] - points[0]).cross(points[2] - points[0]);
                let fine = points.iter().all(|p| p.is_finite()) && uv.iter().all(|p| p.is_finite());
                if !fine || flat == Vec3::ZERO {
                    continue;
                }
                let flat = flat.normalize_or(Vec3::Z);
                let own = part.normals.get(t).copied().unwrap_or([flat; 3]);
                faces.push(Face {
                    points,
                    normals: own.map(|n| n.try_normalize().unwrap_or(flat)),
                    uv: *uv,
                    part: p as u32,
                    index: t as u32,
                });
            }
        }
        let tris: Vec<Triangle> = faces
            .iter()
            .map(|f| {
                let [v0, v1, v2] = f.points.map(Vec3A::from);
                Triangle { v0, v1, v2 }
            })
            .collect();
        let bvh = (!tris.is_empty()).then(|| {
            let how = BvhBuildParams::fast_build();
            build_bvh2_from_tris(&tris, how, &mut Default::default())
        });
        let all = faces.iter().flat_map(|f| f.points);
        let (low, high) = all.fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
        let known = !faces.is_empty();
        // What an island is asks only for the triangles and their UV.
        let islands = scene.parts.iter().map(|p| Part {
            triangles: p.triangles.clone(),
            uvs: p.uvs.clone(),
            ..Part::default()
        });
        Self {
            size: if known { (high - low).length() } else { 1.0 },
            middle: if known {
                (low + high) / 2.0
            } else {
                Vec3::ZERO
            },
            faces,
            tris,
            bvh,
            materials: scene.parts.iter().map(|p| p.materials.clone()).collect(),
            islands: islands.collect(),
            views: Mutex::default(),
        }
    }

    pub(crate) fn points(&self) -> impl Iterator<Item = Vec3> {
        self.faces.iter().flat_map(|f| f.points)
    }

    pub(crate) fn areas(&self) -> impl Iterator<Item = f32> {
        let of = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).length() / 2.0;
        self.faces.iter().map(move |f| of(f.points))
    }

    /// A place of a face by the shares of its second and third corner.
    pub(crate) fn inner(&self, face: usize, u: f32, v: f32) -> (Vec3, Vec3) {
        let f = &self.faces[face];
        let mix = |x: [Vec3; 3]| x[0] * (1.0 - u - v) + x[1] * u + x[2] * v;
        (mix(f.points), mix(f.normals).normalize_or(Vec3::Z))
    }

    /// As `eye` sees it. The last ones are kept.
    pub fn view(&self, eye: &Eye, side: usize) -> Arc<View> {
        const KEPT: usize = 12;
        let kept = || self.views.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |v: &&(Eye, Arc<View>)| v.0 == *eye && v.1.side == side;
        if let Some((_, view)) = kept().iter().find(same) {
            return Arc::clone(view);
        }
        let view = Arc::new(View::new(self, eye, side));
        let mut kept = kept();
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push((*eye, Arc::clone(&view)));
        view
    }

    fn spot(&self, face: u32, at: Vec3) -> Spot {
        let f = &self.faces[face as usize];
        let [a, b, c] = f.points;
        let (e1, e2, w) = (b - a, c - a, at - a);
        let n = e1.cross(e2);
        let whole = n.length_squared().max(1e-38);
        let (u, v) = (w.cross(e2).dot(n) / whole, e1.cross(w).dot(n) / whole);
        let mix = |x: [Vec3; 3]| x[0] * (1.0 - u - v) + x[1] * u + x[2] * v;
        Spot {
            at,
            normal: mix(f.normals).normalize_or(n.normalize_or(Vec3::Z)),
            part: f.part,
            triangle: f.index,
            uv: f.uv[0] * (1.0 - u - v) + f.uv[1] * u + f.uv[2] * v,
            face,
        }
    }

    /// What a ray meets first, from either side.
    pub fn hit(&self, from: Vec3, along: Vec3) -> Option<Spot> {
        let bvh = self.bvh.as_ref()?;
        // The tree goes the wrong way for a minus zero.
        let along = along + Vec3::ZERO;
        let mut hit = RayHit::none();
        let ray = Ray::new_inf(from.into(), along.into());
        let of = |id: usize| bvh.primitive_indices[id] as usize;
        if !bvh.ray_traverse(ray, &mut hit, |ray, id| self.tris[of(id)].intersect(ray)) {
            return None;
        }
        let face = bvh.primitive_indices[hit.primitive_id as usize];
        let mut spot = self.spot(face, from + along * hit.t);
        // Of a side seen from within the normal is that of the outside.
        if self.faces[face as usize].normals[0].dot(along) > 0.0 && spot.normal.dot(along) > 0.0 {
            spot.normal = -spot.normal;
        }
        Some(spot)
    }

    pub(crate) fn near(&self, low: Vec3, high: Vec3, mut take: impl FnMut(u32)) {
        let Some(bvh) = &self.bvh else { return };
        let (low, high) = (Vec3A::from(low), Vec3A::from(high));
        bvh.aabb_traverse(Aabb::new(low, high), |bvh, node| {
            let node = &bvh.nodes[node as usize];
            for i in node.first_index..node.first_index + node.prim_count {
                let id = bvh.primitive_indices[i as usize];
                let t = &self.tris[id as usize];
                let (l, h) = (t.v0.min(t.v1).min(t.v2), t.v0.max(t.v1).max(t.v2));
                if l.cmple(high).all() && h.cmpge(low).all() {
                    take(id);
                }
            }
            true
        });
    }

    /// The nearest place of the surface that is no farther than `within`.
    pub fn nearest(&self, at: Vec3, within: f32) -> Option<Spot> {
        let mut best = (within * within, None);
        let r = Vec3::splat(within);
        self.near(at - r, at + r, |id| {
            let p = closest(self.faces[id as usize].points, at);
            let far = p.distance_squared(at);
            if far <= best.0 {
                best = (far, Some((id, p)));
            }
        });
        best.1.map(|(id, p)| self.spot(id, p))
    }

    /// The nearest place, however far, that looks the same way.
    pub(crate) fn home(&self, at: Vec3, normal: Vec3) -> Option<Spot> {
        let mut within = (self.size * 1e-4).max(1e-9);
        let most = self.size * 4.0 + at.distance(self.middle);
        while within < most {
            let mut best = (within * within, None);
            let r = Vec3::splat(within);
            self.near(at - r, at + r, |id| {
                let face = &self.faces[id as usize];
                let p = closest(face.points, at);
                let far = p.distance_squared(at);
                if far <= best.0 && face.normals[0].dot(normal) > -0.2 {
                    best = (far, Some((id, p)));
                }
            });
            if let Some((id, p)) = best.1 {
                return Some(self.spot(id, p));
            }
            within *= 4.0;
        }
        None
    }

    /// The faces that a filling from `from` covers.
    pub(crate) fn filled(&self, spread: Spread, from: &Spot) -> Vec<u32> {
        let all = 0..self.faces.len() as u32;
        let keep = |on: &dyn Fn(&Face) -> bool| {
            all.clone()
                .filter(|i| on(&self.faces[*i as usize]))
                .collect()
        };
        match spread {
            Spread::All => all.collect(),
            Spread::Part => keep(&|f| f.part == from.part),
            Spread::Triangle => vec![from.face],
            Spread::Island => {
                let on = self.islands.get(from.part as usize);
                let on = on.map(|p| island(p, from.triangle)).unwrap_or_default();
                keep(&|f| f.part == from.part && on.get(f.index as usize) == Some(&true))
            }
            Spread::Material => {
                let of = |p: u32, t: u32| {
                    let list = self.materials.get(p as usize)?;
                    list.get(t as usize)
                };
                let own = of(from.part, from.triangle);
                keep(&|f| of(f.part, f.index) == own)
            }
        }
    }
}

/// The place of a triangle that is nearest to `p` (Ericson).
fn closest([a, b, c]: [Vec3; 3], p: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let whole = 1.0 / (va + vb + vc);
    a + ab * (vb * whole) + ac * (vc * whole)
}

/// The triangles of `part` that hang together with `first` on its map.
pub fn island(part: &Part, first: u32) -> Vec<bool> {
    let mut out = vec![false; part.triangles.len()];
    if part.uvs.len() != out.len() || first as usize >= out.len() {
        return out;
    }
    let side = |t: usize, k: usize| {
        let (points, uv) = (part.triangles[t], part.uvs[t]);
        let end = |k: usize| (points[k], uv[k].to_array().map(f32::to_bits));
        let (a, b) = (end(k), end((k + 1) % 3));
        if a <= b { (a, b) } else { (b, a) }
    };
    let mut beside: std::collections::HashMap<_, Vec<usize>> = Default::default();
    for t in 0..out.len() {
        for k in 0..3 {
            beside.entry(side(t, k)).or_default().push(t);
        }
    }
    let mut left = vec![first as usize];
    out[first as usize] = true;
    while let Some(t) = left.pop() {
        for k in 0..3 {
            for &other in beside.get(&side(t, k)).into_iter().flatten() {
                if !std::mem::replace(&mut out[other], true) {
                    left.push(other);
                }
            }
        }
    }
    out
}
