// SPDX-License-Identifier: Apache-2.0

//! A model made ready for the graphics card. This is slow for millions of
//! triangles and runs outside the interface thread.

use glam::{DVec3, Vec2, Vec3, Vec4};
use peltit_mesh::{Part, Scene};
use rayon::prelude::*;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Octahedral, two signed 16-bit numbers.
    pub normal: [i16; 2],
    /// Octahedral too; an odd second number turns the bitangent around.
    pub tangent: [i16; 2],
    pub uv: [f32; 2],
}

/// In place of a normal: the shader takes that of the triangle, so its
/// corners can be shared. `octahedral` never gives it.
const FLAT: [i16; 2] = [-32767; 2];

/// More triangles than this get no wireframe: it would be a solid colour.
const WIRE_LIMIT: usize = 3_000_000;

#[derive(Clone, Debug, Default)]
pub struct Surface {
    pub vertices: Vec<Vertex>,
    /// Triangles of all parts, one part after another.
    pub indices: Vec<u32>,
    /// Edges of the polygons, two vertices each.
    pub wires: Vec<u32>,
    /// The first triangle of each part.
    pub starts: Vec<u32>,
    pub low: Vec3,
    pub high: Vec3,
}

fn octahedral(n: Vec3) -> [i16; 2] {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-20);
    let flat = Vec2::new(n.x, n.y);
    let v = if n.z >= 0.0 {
        flat
    } else {
        let sign = |x: f32| if x >= 0.0 { 1.0 } else { -1.0 };
        Vec2::new((1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y))
    };
    (v * 32766.0).round().to_array().map(|x| x as i16)
}

fn packed_tangent(t: Vec4) -> [i16; 2] {
    let [x, y] = octahedral(t.truncate());
    [x, (y & !1) | i16::from(t.w < 0.0)]
}

/// Normal, tangent and UV.
type Corner = ([i16; 2], [i16; 2], [f32; 2]);

/// Joins corners that share a point, a normal, a tangent and a UV.
/// `tangents`: three for each triangle, or none.
fn part(part: &Part, tangents: &[Vec4]) -> (Vec<Vertex>, Vec<u32>, Vec<u32>) {
    let normals = part.normals.len() == part.triangles.len();
    let uvs = part.uvs.len() == part.triangles.len();
    let tangent = |i: usize| tangents.get(i).map_or([0; 2], |t| packed_tangent(*t));
    let corners: Vec<[Corner; 3]> = part
        .triangles
        .par_iter()
        .enumerate()
        .map(|(t, _)| {
            std::array::from_fn(|k| {
                let n = normals.then(|| part.normals[t][k].try_normalize());
                let uv = if uvs { part.uvs[t][k] } else { Vec2::ZERO };
                let normal = n.flatten().map_or(FLAT, octahedral);
                (normal, tangent(t * 3 + k), uv.to_array())
            })
        })
        .collect();
    let mut vertices: Vec<Vertex> = Vec::with_capacity(part.points.len());
    let mut indices = Vec::with_capacity(part.triangles.len() * 3);
    // The vertices of one point are a chain, most often of one link.
    const END: u32 = u32::MAX;
    let mut first = vec![END; part.points.len()];
    let mut next: Vec<u32> = Vec::with_capacity(part.points.len());
    for (t, corners) in part.triangles.iter().zip(&corners) {
        for (&point, &(normal, tangent, uv)) in t.iter().zip(corners) {
            let mut at = first[point as usize];
            while at != END {
                let v = &vertices[at as usize];
                if v.normal == normal && v.tangent == tangent && v.uv == uv {
                    break;
                }
                at = next[at as usize];
            }
            if at == END {
                at = vertices.len() as u32;
                let p = part.points[point as usize];
                vertices.push(Vertex {
                    position: if p.is_finite() { p } else { Vec3::ZERO }.to_array(),
                    normal,
                    tangent,
                    uv,
                });
                next.push(first[point as usize]);
                first[point as usize] = at;
            }
            indices.push(at);
        }
    }
    (vertices, indices, wires(part, &first))
}

/// The outlines of the polygons, not the cuts inside of them.
fn wires(part: &Part, vertex: &[u32]) -> Vec<u32> {
    if part.triangles.len() > WIRE_LIMIT {
        return Vec::new();
    }
    let mut sides: Vec<(u32, u32, u32)> = part
        .triangles
        .par_iter()
        .enumerate()
        .flat_map_iter(|(t, v)| {
            let polygon = part.polygons.get(t).copied().unwrap_or(t as u32);
            (0..3).map(move |k| {
                let (a, b) = (v[k], v[(k + 1) % 3]);
                (a.min(b), a.max(b), polygon)
            })
        })
        .collect();
    sides.par_sort_unstable();
    sides
        .chunk_by(|a, b| (a.0, a.1) == (b.0, b.1))
        // Two sides of one polygon are a cut.
        .filter(|g| g.len() != 2 || g[0].2 != g[1].2)
        .flat_map(|g| [vertex[g[0].0 as usize], vertex[g[0].1 as usize]])
        .collect()
}

impl Surface {
    pub fn new(scene: &Scene) -> Self {
        Self::with_tangents(scene, &[])
    }

    /// `tangents`: for each part, three for each triangle; a normal map is
    /// drawn right only with those it was baked for.
    pub fn with_tangents(scene: &Scene, tangents: &[Vec<Vec4>]) -> Self {
        let mut out = Self {
            low: Vec3::splat(f32::MAX),
            high: Vec3::splat(f32::MIN),
            ..Self::default()
        };
        for (i, p) in scene.parts.iter().enumerate() {
            out.starts.push((out.indices.len() / 3) as u32);
            let shift = out.vertices.len() as u32;
            let (vertices, indices, wires) = part(p, tangents.get(i).map_or(&[], |t| t));
            if shift == 0 {
                (out.vertices, out.indices, out.wires) = (vertices, indices, wires);
            } else {
                out.vertices.extend(vertices);
                out.indices.extend(indices.iter().map(|i| i + shift));
                out.wires.extend(wires.iter().map(|i| i + shift));
            }
            if let Some((lo, hi)) = p.bounds() {
                out.low = out.low.min(lo);
                out.high = out.high.max(hi);
            }
        }
        if !out.low.cmple(out.high).all() {
            (out.low, out.high) = (Vec3::ZERO, Vec3::ZERO);
        }
        out
    }

    /// The middle of the model and how far it reaches from there.
    pub fn sphere(&self) -> (DVec3, f64) {
        let (lo, hi) = (self.low.as_dvec3(), self.high.as_dvec3());
        ((lo + hi) / 2.0, (hi - lo).length() / 2.0)
    }

    /// The indices of the triangles `list` of part `part`.
    pub fn some(&self, part: usize, list: &[u32]) -> Vec<u32> {
        let Some(&start) = self.starts.get(part) else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|t| {
                let at = (start + t) as usize * 3;
                self.indices.get(at..at + 3)
            })
            .flatten()
            .copied()
            .collect()
    }
}

/// A triangle under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub part: usize,
    pub triangle: u32,
    pub distance: f64,
}

/// The nearest triangle on a ray.
pub fn pick(scene: &Scene, from: DVec3, along: DVec3) -> Option<Hit> {
    scene
        .parts
        .iter()
        .enumerate()
        .filter_map(|(i, part)| {
            (0..part.triangles.len())
                .into_par_iter()
                .with_min_len(4096)
                .filter_map(|t| {
                    let distance = cross(part.corners(t)?, from, along)?;
                    Some(Hit {
                        part: i,
                        triangle: t as u32,
                        distance,
                    })
                })
                .min_by(|a, b| a.distance.total_cmp(&b.distance))
        })
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
}

/// How far along the ray it meets the triangle, from either side.
fn cross(corners: [Vec3; 3], from: DVec3, along: DVec3) -> Option<f64> {
    let [a, b, c] = corners.map(|p| p.as_dvec3());
    let (ab, ac) = (b - a, c - a);
    let p = along.cross(ac);
    let det = ab.dot(p);
    if det == 0.0 {
        return None;
    }
    let s = from - a;
    let u = s.dot(p) / det;
    let q = s.cross(ab);
    let v = along.dot(q) / det;
    let t = ac.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Two squares that share an edge, each of two triangles.
    fn strip() -> Scene {
        let at = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let part = Part {
            points: vec![
                at(0.0, 0.0),
                at(1.0, 0.0),
                at(2.0, 0.0),
                at(0.0, 1.0),
                at(1.0, 1.0),
                at(2.0, 1.0),
            ],
            triangles: vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
            polygons: vec![0, 0, 1, 1],
            ..Part::default()
        };
        Scene {
            parts: vec![part.clone(), part],
            ..Scene::default()
        }
    }

    #[test]
    fn corners_are_shared_and_cuts_are_not_drawn() {
        let surface = Surface::new(&strip());
        assert_eq!(surface.vertices.len(), 12);
        assert!(surface.vertices.iter().all(|v| v.normal == FLAT));
        assert_eq!(surface.starts, [0, 4]);
        // Seven edges of two squares, in two parts.
        assert_eq!(surface.wires.len(), 7 * 2 * 2);
        assert_eq!(surface.some(1, &[0]), [6, 7, 8]);
        assert!(surface.some(2, &[0]).is_empty() && surface.some(1, &[9]).is_empty());
    }

    #[test]
    fn mirrored_tangents_part_a_vertex() {
        let mut scene = strip();
        scene.parts.truncate(1);
        let one = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 12];
        let mut two = one.clone();
        for t in &mut two[6..] {
            t.w = -1.0;
        }
        assert_eq!(Surface::with_tangents(&scene, &[one]).vertices.len(), 6);
        // The two points on the middle line are now two each.
        let parted = Surface::with_tangents(&scene, &[two]);
        assert_eq!(parted.vertices.len(), 8);
        let odd = parted.vertices.iter().filter(|v| v.tangent[1] & 1 == 1);
        assert_eq!(odd.count(), 4);
    }

    #[test]
    fn the_nearest_triangle_is_picked() {
        let mut scene = strip();
        for p in &mut scene.parts[1].points {
            p.z = 1.0;
        }
        let from = DVec3::new(1.2, 0.1, 5.0);
        let hit = pick(&scene, from, DVec3::NEG_Z).unwrap();
        assert_eq!((hit.part, hit.triangle), (1, 2));
        assert!((hit.distance - 4.0).abs() < 1e-9);
        assert_eq!(pick(&scene, from, DVec3::Z), None);
    }
}
