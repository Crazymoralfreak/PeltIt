// SPDX-License-Identifier: Apache-2.0
//! Automatic unwrap of 100 k triangles by xatlas, whole and in groups.

use std::time::Instant;

use glam::{Vec2, Vec3};
use peltit_probes::{ball, relief};

/// Largest and mean stretch of angles, and flipped triangles.
fn quality(
    positions: &[[f32; 3]],
    tris: impl Iterator<Item = ([u32; 3], [[f32; 2]; 3])>,
) -> String {
    let (mut worst, mut sum, mut area, mut flipped, mut empty) = (1.0f32, 0.0, 0.0, 0usize, 0usize);
    let mut sign = 0i64;
    for (source, uv) in tris {
        let p = source.map(|i| Vec3::from(positions[i as usize]));
        let [a, b, c] = uv.map(Vec2::from);
        let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
        let (d1, d2) = (b - a, c - a);
        let det = d1.perp_dot(d2);
        if det == 0.0 {
            empty += 1;
            continue;
        }
        flipped += usize::from(det < 0.0);
        sign += if det < 0.0 { -1 } else { 1 };
        let s = (e1 * d2.y - e2 * d1.y) / det;
        let t = (e2 * d1.x - e1 * d2.x) / det;
        let (a, b, c) = (s.length_squared(), s.dot(t), t.length_squared());
        let root = ((a - c).powi(2) + 4.0 * b * b).sqrt();
        let ratio = ((a + c + root) / (a + c - root).max(1e-12)).sqrt();
        let weight = e1.cross(e2).length();
        worst = worst.max(ratio);
        sum += ratio * weight;
        area += weight;
    }
    format!(
        "angle stretch mean {:.3}, worst {worst:.1}; flipped {}, empty {empty}",
        sum / area,
        if sign < 0 { "all but " } else { "" }.to_owned() + &flipped.to_string()
    )
}

/// Splits the triangles into connected groups that face much the same way:
/// seeds grow together, the cheapest triangle first.
fn groups(positions: &[[f32; 3]], indices: &[[u32; 3]], count: usize) -> Vec<u32> {
    use std::cmp::Reverse;
    let p = |i: u32| Vec3::from(positions[i as usize]);
    let faces: Vec<(Vec3, Vec3, f32)> = indices
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(p);
            let n = (b - a).cross(c - a);
            ((a + b + c) / 3.0, n.normalize_or_zero(), n.length() / 2.0)
        })
        .collect();
    let mut edges = std::collections::HashMap::with_capacity(indices.len() * 3 / 2);
    let mut near = vec![[u32::MAX; 3]; indices.len()];
    for (f, t) in indices.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if let Some((g, j)) = edges.insert((a.min(b), a.max(b)), (f, k)) {
                near[f][k] = g as u32;
                near[g][j] = f as u32;
            }
        }
    }
    let radius = (faces.iter().map(|f| f.2).sum::<f32>() / count as f32).sqrt();
    let mut seeds: Vec<usize> = (0..count).map(|i| i * faces.len() / count).collect();
    let mut owner = Vec::new();
    for _ in 0..4 {
        owner = vec![u32::MAX; faces.len()];
        let mut heap = std::collections::BinaryHeap::new();
        for (g, &s) in seeds.iter().enumerate() {
            heap.push((Reverse(0u32), s as u32, g as u32));
        }
        while let Some((_, f, g)) = heap.pop() {
            if owner[f as usize] != u32::MAX {
                continue;
            }
            owner[f as usize] = g;
            let seed = faces[seeds[g as usize]];
            for &n in near[f as usize].iter().filter(|&&n| n != u32::MAX) {
                if owner[n as usize] == u32::MAX {
                    let face = faces[n as usize];
                    let cost = (1.0 - face.1.dot(seed.1)) + face.0.distance(seed.0) / radius * 0.3;
                    heap.push((Reverse((cost * 1e6) as u32), n, g));
                }
            }
        }
        // The next seed is the triangle nearest to the middle of the group.
        let mut middle = vec![(Vec3::ZERO, 0.0f32); count];
        for (f, &g) in faces.iter().zip(&owner) {
            if let Some(m) = middle.get_mut(g as usize) {
                m.0 += f.0 * f.2;
                m.1 += f.2;
            }
        }
        let mut best = vec![f32::MAX; count];
        for (i, (f, &g)) in faces.iter().zip(&owner).enumerate() {
            if let Some(m) = middle.get(g as usize) {
                let d = f.0.distance(m.0 / m.1);
                if d < best[g as usize] {
                    best[g as usize] = d;
                    seeds[g as usize] = i;
                }
            }
        }
    }
    owner
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grid = ball(91, |p| relief(p) * 6.0);
    // Welded, or the sides of the cube would be islands already.
    let mut seen = std::collections::HashMap::new();
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let map: Vec<u32> = grid
        .positions
        .iter()
        .map(|p| {
            *seen
                .entry((*p * 1e5).round().as_ivec3())
                .or_insert_with(|| {
                    positions.push((*p).into());
                    positions.len() as u32 - 1
                })
        })
        .collect();
    let indices: Vec<[u32; 3]> = grid
        .indices
        .iter()
        .map(|t| t.map(|i| map[i as usize]))
        .collect();
    println!("{} triangles, {} vertices", indices.len(), positions.len());

    for count in [16, 64, 256] {
        let start = Instant::now();
        let groups = (count > 0).then(|| groups(&positions, &indices, count));
        let grouped = start.elapsed().as_secs_f64() * 1e3;
        let mesh = peltit_xatlas::Mesh {
            positions: &positions,
            indices: &indices,
            groups: groups.as_deref(),
            ..Default::default()
        };
        let options = peltit_xatlas::Options::default();
        let times = std::sync::Mutex::new([0.0f64; 4]);
        let note = |stage: peltit_xatlas::Stage, _: u32| {
            if let Ok(mut t) = times.lock() {
                t[stage as usize] = start.elapsed().as_secs_f64() * 1e3;
            }
            true
        };
        let out = peltit_xatlas::unwrap(&mesh, &options, &note)?;
        println!(
            "{count:3} groups in {grouped:.0} ms; all {:.0} ms (ends of stages {:.0?}), {} islands, {}x{}",
            start.elapsed().as_secs_f64() * 1e3,
            times.into_inner().unwrap_or_default(),
            out.charts,
            out.width,
            out.height
        );
        let at = |i: u32| out.vertices[i as usize];
        println!(
            "    {}",
            quality(
                &positions,
                out.indices
                    .iter()
                    .map(|t| (t.map(|i| at(i).source), t.map(|i| at(i).uv)))
            )
        );
    }
    Ok(())
}
