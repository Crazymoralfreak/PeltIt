// SPDX-License-Identifier: Apache-2.0

//! The Low-Poly: which of its points lies under a pixel, and where the ray
//! of that point goes.

use std::collections::HashMap;

use glam::{Vec2, Vec3, Vec4};
use peltit_mesh::{Part, Scene};
use rayon::prelude::*;

use crate::ground::{NONE, Ray};
use crate::settings::{Paint, Reach, spread_factor};

struct Tangents<'a> {
    part: &'a Part,
    out: Vec<Vec4>,
}

impl mikktspace::Geometry for Tangents<'_> {
    fn num_faces(&self) -> usize {
        self.part.triangles.len()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        self.part.corners(f).map_or([0.0; 3], |c| c[v].to_array())
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        normals(self.part, f)[v].to_array()
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        // Green looks up the map, while V grows down it.
        let uv = self.part.uvs.get(f).map_or(Vec2::ZERO, |t| t[v]);
        [uv.x, 1.0 - uv.y]
    }
    fn set_tangent_encoded(&mut self, t: [f32; 4], f: usize, v: usize) {
        self.out[f * 3 + v] = t.into();
    }
}

/// Tangents of MikkTSpace for each corner; the last number is the sign of
/// the bitangent.
pub fn tangents(part: &Part) -> Vec<Vec4> {
    let mut all = Tangents {
        part,
        out: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); part.triangles.len() * 3],
    };
    if !part.uvs.is_empty() {
        mikktspace::generate_tangents(&mut all);
    }
    all.out
}

pub fn face_normal([a, b, c]: [Vec3; 3]) -> Vec3 {
    (b - a).cross(c - a).normalize_or(Vec3::Z)
}

/// The normals of the corners, of the face if there are none.
pub fn normals(part: &Part, t: usize) -> [Vec3; 3] {
    let own = part.normals.get(t);
    let fine = own.filter(|n| n.iter().all(|n| n.is_finite() && *n != Vec3::ZERO));
    fine.copied()
        .unwrap_or_else(|| [face_normal(part.corners(t).unwrap_or_default()); 3])
}

/// The mean direction at each point, one for all points in the same place:
/// rays along it leave no gaps at hard edges.
pub fn smooth(part: &Part) -> Vec<Vec3> {
    let mut places: HashMap<[u32; 3], u32> = HashMap::with_capacity(part.points.len());
    let mut sums: Vec<Vec3> = Vec::new();
    let of: Vec<u32> = part
        .points
        .iter()
        .map(|p| {
            // Zero and minus zero are one.
            let key = (*p + Vec3::ZERO).to_array().map(f32::to_bits);
            *places.entry(key).or_insert_with(|| {
                sums.push(Vec3::ZERO);
                sums.len() as u32 - 1
            })
        })
        .collect();
    for (t, tri) in part.triangles.iter().enumerate() {
        let Some(c) = part.corners(t) else { continue };
        let n = face_normal(c);
        for i in 0..3 {
            let (a, b) = (c[(i + 1) % 3] - c[i], c[(i + 2) % 3] - c[i]);
            let angle = a.angle_between(b);
            if angle.is_finite() {
                sums[of[tri[i] as usize] as usize] += n * angle;
            }
        }
    }
    of.iter()
        .map(|&i| sums[i as usize].normalize_or_zero())
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Corner {
    pub point: Vec3,
    pub normal: Vec3,
    pub tangent: Vec4,
    /// Where the rays come from.
    pub out: Vec3,
    /// The point of the cage.
    pub cage: Option<Vec3>,
    pub spread: f32,
    pub lean: f32,
    pub uv: Vec2,
}

pub struct Face {
    pub corners: [Corner; 3],
    pub normal: Vec3,
    pub part: u32,
    pub index: u32,
    pub group: u32,
}

/// A point of the Low-Poly under a sample; `face` is [`NONE`] for none.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub face: u32,
    pub u: f32,
    pub v: f32,
}

pub const NOWHERE: Spot = Spot {
    face: NONE,
    u: 0.0,
    v: 0.0,
};

/// Between the corners, by barycentrics.
pub fn mix<T>(c: [T; 3], u: f32, v: f32) -> T
where
    T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
{
    c[0] * (1.0 - u - v) + c[1] * u + c[2] * v
}

pub struct Surface {
    pub faces: Vec<Face>,
}

impl Surface {
    /// `group` as in [`crate::ground::Ground::new`].
    pub fn new(
        low: &Scene,
        cage: Option<&Scene>,
        paint: &Paint,
        group: &(dyn Fn(u32, u32) -> Option<u32> + Sync),
    ) -> Self {
        let parts = low.parts.par_iter().enumerate();
        let faces = parts.flat_map_iter(|(p, part)| {
            let (tangents, out) = (tangents(part), smooth(part));
            let cage = cage.and_then(|c| c.parts.get(p));
            let spread = paint.spread.get(p).map_or(&[][..], |v| v);
            let lean = paint.lean.get(p).map_or(&[][..], |v| v);
            let faces: Vec<Face> = (0..part.triangles.len())
                .filter_map(|t| {
                    let group = group(p as u32, t as u32)?;
                    let points = part.corners(t)?;
                    let uvs = part.uvs.get(t)?;
                    if !points.iter().all(|p| p.is_finite()) || !uvs.iter().all(|u| u.is_finite()) {
                        return None;
                    }
                    let ids = part.triangles[t].map(|i| i as usize);
                    let cage = cage.and_then(|c| c.corners(t));
                    let (ns, normal) = (normals(part, t), face_normal(points));
                    let corner = |i: usize| Corner {
                        point: points[i],
                        normal: ns[i],
                        tangent: tangents[t * 3 + i],
                        out: match out[ids[i]] {
                            Vec3::ZERO => normal,
                            out => out,
                        },
                        cage: cage.map(|c| c[i]),
                        spread: spread.get(ids[i]).map_or(1.0, |v| spread_factor(*v)),
                        lean: lean.get(ids[i]).map_or(0.0, |v| f32::from(*v) / 255.0),
                        uv: uvs[i],
                    };
                    Some(Face {
                        corners: [corner(0), corner(1), corner(2)],
                        normal,
                        part: p as u32,
                        index: t as u32,
                        group,
                    })
                })
                .collect();
            faces
        });
        Self {
            faces: faces.collect(),
        }
    }

    /// The ray of a spot, and the share of it that is before the surface.
    pub fn ray(&self, spot: Spot, reach: Reach, group: bool) -> (Ray, f32) {
        let face = &self.faces[spot.face as usize];
        let (u, v) = (spot.u, spot.v);
        let at = |f: fn(&Corner) -> Vec3| mix([0, 1, 2].map(|i| f(&face.corners[i])), u, v);
        let one = |f: fn(&Corner) -> f32| mix([0, 1, 2].map(|i| f(&face.corners[i])), u, v);
        let point = at(|c| c.point);
        let spread = one(|c| c.spread);
        let caged = face.corners[0].cage.is_some();
        let cage = caged.then(|| at(|c| c.cage.unwrap_or(c.point)) - point);
        let (out, front) = match cage.map(|c| (c.normalize_or_zero(), c.length() * spread)) {
            Some((out, front)) if out != Vec3::ZERO => (out, front),
            _ => {
                let out = at(|c| c.out).lerp(face.normal, one(|c| c.lean));
                (out.normalize_or(face.normal), reach.front * spread)
            }
        };
        let back = reach.back * spread.max(1.0);
        let limit = (front + back).max(f32::MIN_POSITIVE);
        let ray = Ray {
            origin: point + out * front,
            group: if group { face.group } else { 0 },
            direction: -out,
            limit,
        };
        (ray, front / limit)
    }

    /// The tiles of UDIM the faces lie in, below `most`.
    pub fn tiles(&self, most: u32) -> Vec<u32> {
        let mut found = vec![false; most.max(1) as usize];
        for f in &self.faces {
            let (low, high) = bounds(f);
            // An edge that only touches the next tile is not in it.
            let (low, high) = ((low + 1e-5).floor(), (high - 1e-5).floor());
            for y in (low.y.max(-10.0) as i32)..=(high.y.min(0.0) as i32) {
                for x in (low.x.max(0.0) as i32)..=(high.x.min(9.0) as i32) {
                    if let Some(f) = found.get_mut((x - y * 10) as usize) {
                        *f = true;
                    }
                }
            }
        }
        (0..most.max(1)).filter(|t| found[*t as usize]).collect()
    }

    /// The faces in each band of `rows` rows of a tile.
    pub fn bands(&self, tile: u32, size: u32, rows: u32) -> Vec<Vec<u32>> {
        let shift = corner_of(tile);
        let mut out = vec![Vec::new(); size.div_ceil(rows) as usize];
        for (i, f) in self.faces.iter().enumerate() {
            let (low, high) = bounds(f);
            let (low, high) = ((low - shift) * size as f32, (high - shift) * size as f32);
            let last = size as f32;
            if high.x < 0.0 || low.x > last || high.y < 0.0 || low.y > last {
                continue;
            }
            let band = |y: f32| (y.clamp(0.0, last - 1.0) as u32 / rows) as usize;
            for list in &mut out[band(low.y)..=band(high.y)] {
                list.push(i as u32);
            }
        }
        out
    }

    /// The spots of one row of pixels, `n * n` for each.
    pub fn row(&self, tile: u32, size: u32, n: u32, y: u32, faces: &[u32]) -> Vec<Spot> {
        let shift = corner_of(tile);
        let mut out = vec![NOWHERE; (size * n * n) as usize];
        let step = 1.0 / n as f32;
        for &i in faces {
            let f = &self.faces[i as usize];
            let [a, b, c] = [0, 1, 2].map(|k| (f.corners[k].uv - shift) * size as f32);
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            if high.y < y as f32 || low.y > (y + 1) as f32 {
                continue;
            }
            let (e1, e2) = (b - a, c - a);
            let area = e1.perp_dot(e2);
            if area == 0.0 || !area.is_finite() {
                continue;
            }
            let k = 1.0 / area;
            let clamp = |x: f32| x.clamp(0.0, (size - 1) as f32) as u32;
            for sy in 0..n {
                let py = y as f32 + (sy as f32 + 0.5) * step;
                if py < low.y || py > high.y {
                    continue;
                }
                for x in clamp(low.x)..=clamp(high.x) {
                    for sx in 0..n {
                        let px = x as f32 + (sx as f32 + 0.5) * step;
                        let p = Vec2::new(px, py) - a;
                        let (u, v) = (p.perp_dot(e2) * k, e1.perp_dot(p) * k);
                        // A little over the edge, or rounding leaves holes
                        // between neighbours.
                        if u < -1e-5 || v < -1e-5 || u + v > 1.00001 {
                            continue;
                        }
                        let to = &mut out[((x * n + sy) * n + sx) as usize];
                        if to.face == NONE {
                            *to = Spot { face: i, u, v };
                        }
                    }
                }
            }
        }
        out
    }
}

/// Where a tile of UDIM begins.
fn corner_of(tile: u32) -> Vec2 {
    Vec2::new((tile % 10) as f32, -((tile / 10) as f32))
}

fn bounds(f: &Face) -> (Vec2, Vec2) {
    let [a, b, c] = [0, 1, 2].map(|i| f.corners[i].uv);
    (a.min(b).min(c), a.max(b).max(c))
}
