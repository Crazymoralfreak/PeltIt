// SPDX-License-Identifier: Apache-2.0

//! Fewer triangles for the same shape: a Low-Poly from a High-Poly, and
//! levels of detail from a Low-Poly. Points never move, some of them go.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use meshopt::{SimplifyOptions, SimplifyVertex, VertexDataAdapter};
use rayon::prelude::*;

use crate::{Part, Scene};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Only the shape: the UV and normals are to be made anew.
    Shape,
    /// The islands of the UV, normals and colours too.
    Surface,
}

/// The scene with about `target` triangles. Objects shrink alike, and none
/// is lost.
pub fn simplify(scene: &Scene, target: usize, keep: Keep) -> Scene {
    let share = target as f64 / scene.triangles().max(1) as f64;
    let parts = scene.parts.par_iter().map(|part| {
        let target = (part.triangles.len() as f64 * share).round() as usize;
        reduce(part, target.max(4), keep)
    });
    Scene {
        parts: parts.collect(),
        materials: scene.materials.clone(),
        joints: scene.joints.clone(),
        notes: Vec::new(),
    }
}

/// What makes two corners one vertex.
type Vertex = ([u32; 3], [u32; 3], [u32; 2], [u32; 4], u32);

fn reduce(part: &Part, target: usize, keep: Keep) -> Part {
    if part.triangles.len() <= target && keep == Keep::Surface {
        return part.clone();
    }
    let surface = keep == Keep::Surface;
    // Each vertex: a corner that has it.
    let mut of: HashMap<Vertex, u32> = HashMap::with_capacity(part.points.len());
    let mut corners: Vec<(u32, u8)> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(part.triangles.len() * 3);
    // Zero and minus zero are one.
    let bits = |v: Vec3| (v + Vec3::ZERO).to_array().map(f32::to_bits);
    for t in 0..part.triangles.len() {
        let Some(c) = part.corners(t) else { continue };
        if !c.iter().all(|p| p.is_finite()) {
            continue;
        }
        let vertex = |i: usize| -> Vertex {
            let normal = part.normals.get(t).filter(|_| surface);
            let uv = part.uvs.get(t).filter(|_| surface);
            let color = part.colors.get(t).filter(|_| surface);
            (
                bits(c[i]),
                normal.map_or([0; 3], |n| bits(n[i])),
                uv.map_or([0; 2], |u| (u[i] + Vec2::ZERO).to_array().map(f32::to_bits)),
                color.map_or([0; 4], |c| c[i].map(f32::to_bits)),
                part.materials.get(t).copied().unwrap_or(0),
            )
        };
        let ids = [0, 1, 2].map(|i| {
            *of.entry(vertex(i)).or_insert_with(|| {
                corners.push((t as u32, i as u8));
                corners.len() as u32 - 1
            })
        });
        // Not even a line is left of such a triangle.
        if ids[0] != ids[1] && ids[1] != ids[2] && ids[2] != ids[0] {
            indices.extend(ids);
        }
    }
    drop(of);
    if indices.is_empty() {
        return Part {
            name: part.name.clone(),
            ..Part::default()
        };
    }
    let points: Vec<Vec3> = corners
        .iter()
        .map(|&(t, i)| part.corners(t as usize).unwrap_or_default()[i as usize])
        .collect();
    let normals: Vec<f32> = corners
        .iter()
        .flat_map(|&(t, i)| {
            let n = part
                .normals
                .get(t as usize)
                .map_or(Vec3::ZERO, |n| n[i as usize]);
            let uv = part
                .uvs
                .get(t as usize)
                .map_or(Vec2::ZERO, |u| u[i as usize]);
            let fine = |x: f32| if x.is_finite() { x } else { 0.0 };
            [n.x, n.y, n.z, uv.x, uv.y].map(fine)
        })
        .collect();
    let weights = if surface {
        [0.4, 0.4, 0.4, 1.0, 1.0]
    } else {
        // The smooth normals of a sculpture tell where its detail is.
        [0.1, 0.1, 0.1, 0.0, 0.0]
    };
    // Never moved for the sake of the triangles alone.
    let locks = vec![SimplifyVertex::None; points.len()];
    let bytes: &[u8] = meshopt::typed_to_bytes(&points);
    let mut found = indices.clone();
    if indices.len() / 3 > target
        && let Ok(adapter) = VertexDataAdapter::new(bytes, size_of::<Vec3>(), 0)
    {
        for options in [
            SimplifyOptions::Prune,
            // Where seams or broken edges stand in the way.
            SimplifyOptions::Prune | SimplifyOptions::Permissive,
        ] {
            found = meshopt::simplify_with_attributes_and_locks(
                &indices,
                &adapter,
                &normals,
                &weights,
                5 * size_of::<f32>(),
                &locks,
                target * 3,
                1.0,
                options,
                None,
            );
            // A lost object is worse than a heavy one.
            if found.is_empty() {
                found = indices.clone();
            }
            if surface || found.len() <= target * 3 * 5 / 4 {
                break;
            }
        }
    }

    let mut out = Part {
        name: part.name.clone(),
        ..Part::default()
    };
    let mut places: HashMap<u32, u32> = HashMap::new();
    let mut points = Vec::new();
    for tri in found.as_chunks::<3>().0 {
        let own = tri.map(|v| corners[v as usize]);
        let ids = own.map(|(t, i)| part.triangles[t as usize][i as usize]);
        out.triangles.push(ids.map(|id| {
            *places.entry(id).or_insert_with(|| {
                points.push(id);
                points.len() as u32 - 1
            })
        }));
        out.polygons.push(out.polygons.len() as u32);
        let at = |(t, i): (u32, u8)| (t as usize, i as usize);
        if surface && !part.normals.is_empty() {
            out.normals
                .push(own.map(|c| part.normals[at(c).0][at(c).1]));
        }
        if surface && !part.uvs.is_empty() {
            out.uvs.push(own.map(|c| part.uvs[at(c).0][at(c).1]));
        }
        if surface && !part.colors.is_empty() {
            out.colors.push(own.map(|c| part.colors[at(c).0][at(c).1]));
        }
        if !part.materials.is_empty() {
            out.materials.push(part.materials[own[0].0 as usize]);
        }
    }
    let pick = |i: &u32| *i as usize;
    out.points = points.iter().map(|i| part.points[pick(i)]).collect();
    if !part.skin.is_empty() {
        out.skin = points.iter().map(|i| part.skin[pick(i)]).collect();
    }
    for morph in &part.morphs {
        out.morphs.push(crate::Morph {
            name: morph.name.clone(),
            offsets: points.iter().map(|i| morph.offsets[pick(i)]).collect(),
        });
    }
    if surface {
        return out;
    }
    let made = crate::repair::Repair {
        join: true,
        clean: true,
        turn: false,
        normals: true,
    };
    crate::repair::repair(&out, made).0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A ball of `n * n` cells with UV; `cut` splits it into two materials.
    fn ball(n: usize) -> Scene {
        let at = |x: usize, y: usize| {
            let (s, c) = ((x % n) as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            let (h, y) = ((y as f32 / n as f32 * 0.98 + 0.01) * std::f32::consts::PI).sin_cos();
            Vec3::new(h * s, y, h * c)
        };
        let mut part = Part {
            name: "ball".into(),
            ..Part::default()
        };
        for y in 0..=n {
            for x in 0..=n {
                part.points.push(at(x, y));
            }
        }
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                for t in [[a, a + n + 1, a + 1], [a + 1, a + n + 1, a + n + 2]] {
                    part.triangles.push(t.map(|i| i as u32));
                    part.normals.push(t.map(|i| part.points[i]));
                    let uv =
                        |i: usize| Vec2::new((i % (n + 1)) as f32, (i / (n + 1)) as f32) / n as f32;
                    part.uvs.push(t.map(uv));
                    part.materials.push(u32::from(y >= n / 2));
                }
            }
        }
        part.polygons = (0..part.triangles.len() as u32).collect();
        part.skin = vec![[(0, 1.0); 4]; part.points.len()];
        Scene {
            parts: vec![part],
            materials: vec!["a".into(), "b".into()],
            ..Scene::default()
        }
    }

    fn whole(part: &Part) {
        let (n, t) = (part.points.len() as u32, part.triangles.len());
        assert!(part.triangles.iter().flatten().all(|i| *i < n));
        assert!([0, t].contains(&part.normals.len()) && [0, t].contains(&part.uvs.len()));
        assert_eq!((part.polygons.len(), part.materials.len()), (t, t));
    }

    #[test]
    fn a_low_poly_keeps_the_shape() {
        let high = ball(200);
        let low = simplify(&high, 2000, Keep::Shape);
        let part = &low.parts[0];
        whole(part);
        assert!(
            (1500..=2100).contains(&part.triangles.len()),
            "{}",
            part.triangles.len()
        );
        assert!(part.uvs.is_empty() && !part.normals.is_empty());
        // The middle of each face is still close to the ball.
        for t in 0..part.triangles.len() {
            let [a, b, c] = part.corners(t).unwrap();
            assert!(((a + b + c) / 3.0).length() > 0.96);
            assert!((b - a).cross(c - a).dot(a) > 0.0, "a face looks inside");
        }
    }

    #[test]
    fn levels_keep_uv_and_seams() {
        let mut last = ball(60);
        for share in [2, 4, 8] {
            let target = ball(60).triangles() / share;
            let next = simplify(&ball(60), target, Keep::Surface);
            let part = &next.parts[0];
            whole(part);
            assert!(next.triangles() < last.triangles() && next.triangles() <= target * 5 / 4);
            assert_eq!(part.skin.len(), part.points.len());
            for (uv, n) in part.uvs.iter().zip(&part.normals) {
                // No triangle spans the seam, and the UV still fit the place.
                let far = (uv[0] - uv[1]).abs().max((uv[1] - uv[2]).abs());
                assert!(far.x < 0.5, "{uv:?}");
                assert!(
                    (n[0].y - ((uv[0].y * 0.98 + 0.01) * std::f32::consts::PI).cos()).abs() < 1e-4
                );
            }
            last = next;
        }
    }

    #[test]
    fn odd_models_do_no_harm() {
        let mut scene = ball(8);
        scene.parts[0].points[3] = Vec3::NAN;
        scene.parts.push(Part::default());
        scene.parts.push(ball(2).parts.remove(0));
        for keep in [Keep::Shape, Keep::Surface] {
            for target in [0, 1, 20, 1000] {
                let out = simplify(&scene, target, keep);
                assert_eq!(out.parts.len(), 3);
                assert!(!out.parts[0].triangles.is_empty());
            }
        }
    }
}
