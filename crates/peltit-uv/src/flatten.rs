// SPDX-License-Identifier: Apache-2.0

//! Lays an island flat: LSCM (Lévy 2002) keeps the angles as well as it can
//! in one step; ABF++ (Sheffer 2005) first looks for the angles that a flat
//! island can have.

use std::f64::consts::{PI, TAU};

use glam::{DVec2, Vec2, Vec3};

use crate::solve::Matrix;
use crate::topology::{Island, NONE, side};

/// How an island is laid flat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flatten {
    /// Fast.
    Lscm,
    /// Slower, with less stretch on curved islands.
    #[default]
    Abf,
}

/// The inner angles of a triangle.
fn angles(p: [Vec3; 3]) -> [f64; 3] {
    let p = p.map(|p| p.as_dvec3());
    [0, 1, 2].map(|k: usize| {
        let (a, b, c) = (p[k], p[(k + 1) % 3], p[(k + 2) % 3]);
        let (u, v) = (b - a, c - a);
        let angle = u.cross(v).length().atan2(u.dot(v));
        if angle.is_finite() { angle } else { PI / 3.0 }
    })
}

/// A triangle of these angles in a plane.
fn shape(a: [f64; 3]) -> [DVec2; 3] {
    [
        DVec2::ZERO,
        DVec2::new(a[2].sin(), 0.0),
        DVec2::from_angle(a[0]) * a[1].sin(),
    ]
}

const SHARPEST: f64 = 0.002;

fn tame(mut a: [f64; 3]) -> [f64; 3] {
    // Needles would drown all others in the sum.
    a = a.map(|a| a.max(SHARPEST));
    let sum: f64 = a.iter().sum();
    a.map(|a| a * PI / sum)
}

/// Lays `island` flat; None when that cannot be worked out. The answer may
/// have turned triangles: [`crate::measure`] tells.
pub fn flatten(island: &Island, places: &[Vec3], how: Flatten) -> Option<Vec<Vec2>> {
    let border = island.border();
    if border.is_empty() {
        return None;
    }
    let mut a: Vec<[f64; 3]> = island
        .corners
        .iter()
        .map(|t| tame(angles(t.map(|v| places[v as usize]))))
        .collect();
    if how == Flatten::Abf {
        spread(island, places, &border, &mut a);
    }
    let out = conformal(island, places, &border, &a)?;
    // To pictures, where V goes down.
    Some(
        out.iter()
            .map(|p| Vec2::new(p.x as f32, -p.y as f32))
            .collect(),
    )
}

/// The two vertices to hold: far from each other on the border.
fn pins(places: &[Vec3], border: &[[u32; 2]]) -> Option<(usize, usize)> {
    let far = |from: Vec3| {
        border.iter().map(|b| b[0] as usize).max_by(|&a, &b| {
            let d = |i: usize| places[i].distance_squared(from);
            d(a).total_cmp(&d(b)).then(b.cmp(&a))
        })
    };
    let first = far(places[border.first()?[0] as usize])?;
    let second = far(places[first])?;
    (first != second).then_some((first, second))
}

fn conformal(
    island: &Island,
    places: &[Vec3],
    border: &[[u32; 2]],
    angles: &[[f64; 3]],
) -> Option<Vec<DVec2>> {
    let (first, second) = pins(places, border)?;
    let count = island.points.len();
    let length = f64::from(places[first].distance(places[second]));
    let mut name = vec![NONE; count];
    let mut free = Vec::with_capacity(count);
    for i in 0..count {
        if i != first && i != second {
            name[i] = free.len() as u32;
            free.push(places[i]);
        }
    }
    let mut out = vec![DVec2::ZERO; count];
    out[second] = DVec2::new(length, 0.0);
    let mut matrix = Matrix::new(free.len());
    let mut right = vec![DVec2::ZERO; free.len()];
    for (t, a) in island.corners.iter().zip(angles) {
        let z = shape(*a);
        let double = (z[1] - z[0]).perp_dot(z[2] - z[0]).max(1e-12);
        let w = [z[2] - z[1], z[0] - z[2], z[1] - z[0]];
        for i in 0..3 {
            let row = name[t[i] as usize];
            if row == NONE {
                continue;
            }
            for j in 0..3 {
                let value = DVec2::new(w[i].x, -w[i].y).rotate(w[j]) / double;
                let column = name[t[j] as usize];
                if column == NONE {
                    right[row as usize] -= value.rotate(out[t[j] as usize]);
                } else if row <= column {
                    matrix.add(row as usize, column as usize, value);
                }
            }
        }
    }
    let solved = matrix.solve(&right, &free)?;
    for (i, &n) in name.iter().enumerate() {
        if n != NONE {
            out[i] = solved[n as usize];
        }
    }
    out.iter().all(|p| p.is_finite()).then_some(out)
}

/// ABF++: Newton steps to the angles closest to those of the model that
/// close round every inner vertex. The triangles are eliminated by hand, so
/// a step solves for two numbers per inner vertex.
fn spread(island: &Island, places: &[Vec3], border: &[[u32; 2]], angles: &mut [[f64; 3]]) {
    let count = island.points.len();
    let mut name = vec![0u32; count];
    for v in border.iter().flatten() {
        name[*v as usize] = NONE;
    }
    let mut inner = Vec::new();
    for (i, n) in name.iter_mut().enumerate() {
        if *n != NONE {
            *n = inner.len() as u32;
            inner.push(places[i]);
        }
    }
    if inner.is_empty() {
        return;
    }
    // The aim: angles of the model, made to close round inner vertices.
    let mut sums = vec![0.0; inner.len()];
    for (t, a) in island.corners.iter().zip(angles.iter()) {
        for k in 0..3 {
            if let Some(s) = sums.get_mut(name[t[k] as usize] as usize) {
                *s += a[k];
            }
        }
    }
    let mut aim = angles.to_vec();
    for (t, a) in island.corners.iter().zip(&mut aim) {
        for k in 0..3 {
            if let Some(s) = sums.get(name[t[k] as usize] as usize) {
                a[k] *= TAU / s;
            }
        }
    }
    let n = inner.len();
    let mut twice = inner.clone();
    twice.extend(inner);
    let start = angles.to_vec();
    for round in 0..8 {
        // Of vertices: how far the angles are from closing.
        let mut miss = vec![0.0; 2 * n];
        miss[..n].fill(-TAU);
        let mut matrix = Matrix::new(2 * n);
        let mut right = vec![0.0; 2 * n];
        let mut worst: f64 = 0.0;
        for ((t, a), b) in island.corners.iter().zip(angles.iter()).zip(&aim) {
            let (rows, local, terms) = rows(t, a, &name, n, &mut miss);
            let sum: f64 = a.iter().sum::<f64>() - PI;
            worst = worst.max(sum.abs());
            let (project, weight, whole) = eliminate(b);
            let pull = [0, 1, 2].map(|k| 2.0 * (a[k] - b[k]) / (b[k] * b[k]));
            for i in 0..terms {
                let through = project(local[i]);
                let along: f64 = (0..3).map(|k| through[k] * pull[k]).sum();
                let slack: f64 = (0..3).map(|k| local[i][k] * weight[k]).sum();
                right[rows[i]] -= along + slack * sum / whole;
                for j in 0..terms {
                    if rows[i] <= rows[j] {
                        let v = (0..3).map(|k| through[k] * local[j][k]).sum();
                        matrix.add(rows[i], rows[j], v);
                    }
                }
            }
        }
        worst = miss.iter().fold(worst, |w, m| w.max(m.abs()));
        if worst < 1e-3 && round > 0 {
            return;
        }
        for i in 0..2 * n {
            // Keeps rows that depend on each other apart.
            matrix.add(i, i, 1e-9);
        }
        let right: Vec<f64> = right.iter().zip(&miss).map(|(r, m)| r + m).collect();
        let Some(push) = matrix.solve(&right, &twice) else {
            break;
        };
        for ((t, a), b) in island.corners.iter().zip(angles.iter_mut()).zip(&aim) {
            let (rows, local, terms) = rows(t, a, &name, n, &mut []);
            let sum: f64 = a.iter().sum::<f64>() - PI;
            let (project, weight, whole) = eliminate(b);
            let mut force = [0, 1, 2].map(|k| 2.0 * (a[k] - b[k]) / (b[k] * b[k]));
            for i in 0..terms {
                for k in 0..3 {
                    force[k] += local[i][k] * push[rows[i]];
                }
            }
            let step = project(force);
            *a = [0, 1, 2]
                .map(|k| (a[k] - step[k] - weight[k] * sum / whole).clamp(SHARPEST, PI - SHARPEST));
        }
    }
    if angles.iter().flatten().any(|a| !a.is_finite()) {
        angles.copy_from_slice(&start);
    }
    for a in angles {
        *a = tame(*a);
    }
}

/// What the triangle `t` has to do with the vertices round it: the rows, by
/// each of its angles, and how many there are. Adds to `miss`, if any.
fn rows(
    t: &[u32; 3],
    a: &[f64; 3],
    name: &[u32],
    n: usize,
    miss: &mut [f64],
) -> ([usize; 6], [[f64; 3]; 6], usize) {
    let (mut rows, mut local, mut terms) = ([0; 6], [[0.0; 3]; 6], 0);
    for k in 0..3 {
        let v = name[t[k] as usize];
        if v == NONE {
            continue;
        }
        let (next, last) = ((k + 1) % 3, (k + 2) % 3);
        rows[terms] = v as usize;
        local[terms][k] = 1.0;
        rows[terms + 1] = n + v as usize;
        local[terms + 1][next] = 1.0 / a[next].tan();
        local[terms + 1][last] = -1.0 / a[last].tan();
        terms += 2;
        if !miss.is_empty() {
            miss[v as usize] += a[k];
            miss[n + v as usize] += a[next].sin().ln() - a[last].sin().ln();
        }
    }
    (rows, local, terms)
}

/// Takes the sum of angles of a triangle out of the system: a projection,
/// the weights of the angles and their sum.
fn eliminate(b: &[f64; 3]) -> (impl Fn([f64; 3]) -> [f64; 3] + use<>, [f64; 3], f64) {
    let weight = b.map(|b| b * b / 2.0);
    let whole: f64 = weight.iter().sum();
    let project = move |v: [f64; 3]| {
        let mean = (0..3).map(|k| v[k] * weight[k]).sum::<f64>() / whole;
        [0, 1, 2].map(|k| weight[k] * (v[k] - mean))
    };
    (project, weight, whole)
}

/// Fits a strip-like island into a rectangle: the corners of its box become
/// the corners, the sides keep their lengths on the model.
pub fn rectangle(island: &Island, places: &[Vec3]) -> Option<Vec<Vec2>> {
    let ring = ring(&island.border())?;
    let ends = corners_of(island, &ring)?;
    let gone = |i: usize| (ends[(i + 1) % 4] + ring.len() - ends[i]) % ring.len();
    // In a picture V grows down: the ring starts down along the left side.
    let space = |i: usize| places[ring[i % ring.len()] as usize].as_dvec3();
    let mut sides: [Vec<f64>; 4] = Default::default();
    for i in 0..4 {
        let mut sum = 0.0;
        for j in 0..gone(i) {
            sides[i].push(sum);
            sum += space(ends[i] + j).distance(space(ends[i] + j + 1));
        }
        sides[i].push(sum);
    }
    let whole = |i: usize| sides[i].last().copied().unwrap_or(0.0);
    let (tall, wide) = ((whole(0) + whole(2)) / 2.0, (whole(1) + whole(3)) / 2.0);
    if !(wide > 0.0 && tall > 0.0) {
        return None;
    }
    let far = DVec2::new(wide, tall);
    let corners = [DVec2::ZERO, far.with_x(0.0), far, far.with_y(0.0)];
    let mut fixed = vec![None; island.points.len()];
    for i in 0..4 {
        for (j, along) in sides[i].iter().enumerate() {
            let t = along / whole(i).max(1e-30);
            let v = ring[(ends[i] + j) % ring.len()] as usize;
            fixed[v] = Some(corners[i].lerp(corners[(i + 1) % 4], t));
        }
    }
    harmonic(island, places, &fixed)
}

/// The four corners of a strip on its border: where it turns the most. The
/// first is the one closest to the upper left.
fn corners_of(island: &Island, ring: &[u32]) -> Option<[usize; 4]> {
    let n = ring.len();
    let at = |i: usize| island.uv[ring[i % n] as usize];
    let turn = |i: usize| {
        let (a, b, c) = (at(i + n - 1), at(i), at(i + 1));
        // Outer corners of a ring in a picture turn below zero.
        -(b - a).angle_to(c - b)
    };
    let mut order: Vec<(usize, f32)> = (0..n).map(|i| (i, turn(i))).collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut ends = [0; 4];
    for (e, (i, turn)) in ends.iter_mut().zip(order) {
        // Not a corner: this shape has fewer than four.
        if turn < 0.5 {
            return None;
        }
        *e = i;
    }
    ends.sort_unstable();
    let (low, _) = island.bounds();
    let first = (0..4).min_by(|&a, &b| {
        let far = |i: usize| at(ends[i]).distance_squared(low);
        far(a).total_cmp(&far(b))
    })?;
    ends.rotate_left(first);
    Some(ends)
}

/// Spreads the inner vertices between the `fixed` ones. The weights are
/// positive, so a convex border gives no turned triangles.
fn harmonic(island: &Island, places: &[Vec3], fixed: &[Option<DVec2>]) -> Option<Vec<Vec2>> {
    let mut name = vec![NONE; fixed.len()];
    let mut free = Vec::new();
    for (i, f) in fixed.iter().enumerate() {
        if f.is_none() {
            name[i] = free.len() as u32;
            free.push(places[i]);
        }
    }
    let mut matrix = Matrix::new(free.len());
    let mut right = vec![DVec2::ZERO; free.len()];
    for t in &island.corners {
        let a = tame(angles(t.map(|v| places[v as usize])));
        for k in 0..3 {
            let (i, j) = side(*t, k);
            let weight = (0.5 / a[(k + 2) % 3].tan()).max(0.01);
            for (i, j) in [(i, j), (j, i)] {
                let row = name[i as usize];
                if row == NONE {
                    continue;
                }
                matrix.add(row as usize, row as usize, DVec2::new(weight, 0.0));
                match fixed[j as usize] {
                    Some(p) => right[row as usize] += p * weight,
                    None if row < name[j as usize] => {
                        let value = DVec2::new(-weight, 0.0);
                        matrix.add(row as usize, name[j as usize] as usize, value);
                    }
                    None => {}
                }
            }
        }
    }
    let solved = matrix.solve(&right, &free)?;
    let of = |(i, f): (usize, &Option<DVec2>)| f.unwrap_or_else(|| solved[name[i] as usize]);
    Some(fixed.iter().enumerate().map(|x| of(x).as_vec2()).collect())
}

/// The border as one ring of vertices; None when there are more.
fn ring(border: &[[u32; 2]]) -> Option<Vec<u32>> {
    let mut next: Vec<[u32; 2]> = border.to_vec();
    next.sort_unstable();
    if next.windows(2).any(|w| w[0][0] == w[1][0]) {
        return None;
    }
    let first = next.first()?[0];
    let mut out = vec![first];
    loop {
        let last = *out.last()?;
        let i = next.binary_search_by_key(&last, |s| s[0]).ok()?;
        let to = next[i][1];
        if to == first {
            break;
        }
        out.push(to);
        if out.len() > next.len() {
            return None;
        }
    }
    (out.len() == next.len() && out.len() >= 4).then_some(out)
}

/// Whether the border crosses itself.
pub fn crosses(island: &Island) -> bool {
    let border = island.border();
    let (low, high) = island.bounds();
    let count = border.len().max(1);
    let grid = (count as f32).sqrt().ceil().clamp(1.0, 512.0);
    let cell = ((high - low).max_element() / grid).max(f32::MIN_POSITIVE);
    let mut cells: Vec<(u32, u32)> = Vec::with_capacity(count * 2);
    let line = |i: u32| border[i as usize].map(|v| island.uv[v as usize]);
    for i in 0..border.len() as u32 {
        let [a, b] = line(i);
        let from = ((a.min(b) - low) / cell).floor().max(Vec2::ZERO).as_uvec2();
        let to = ((a.max(b) - low) / cell).floor().max(Vec2::ZERO).as_uvec2();
        for y in from.y..=to.y.min(grid as u32) {
            for x in from.x..=to.x.min(grid as u32) {
                cells.push((y * 1024 + x, i));
            }
        }
    }
    cells.sort_unstable();
    let turn = |a: Vec2, b: Vec2, c: Vec2| {
        let (a, b, c) = (a.as_dvec2(), b.as_dvec2(), c.as_dvec2());
        (b - a).perp_dot(c - a)
    };
    cells.chunk_by(|a, b| a.0 == b.0).any(|group| {
        group.iter().enumerate().any(|(n, &(_, i))| {
            group[n + 1..].iter().any(|&(_, j)| {
                let (s, t) = (border[i as usize], border[j as usize]);
                if s.iter().any(|v| t.contains(v)) {
                    return false;
                }
                let ([a, b], [c, d]) = (line(i), line(j));
                turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0
            })
        })
    })
}
