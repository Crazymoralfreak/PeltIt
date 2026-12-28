// SPDX-License-Identifier: Apache-2.0

//! Tools for islands: into a rectangle, in line, on a grid.

use glam::Vec2;
use peltit_mesh::Part;

use crate::flatten::{crosses, rectangle};
use crate::measure::fit;
use crate::pack::upright;
use crate::topology::Island;

/// Fits `island` into a rectangle, or, if its border has holes, only turns
/// it upright. False when it stays bent.
pub(crate) fn straighten(island: &mut Island, part: &Part) -> bool {
    let old = island.uv.clone();
    let size = island.uv_area();
    let by = Vec2::from_angle(upright(&island.uv));
    for p in &mut island.uv {
        *p = by.rotate(*p);
    }
    if let Some(uv) = rectangle(island, &island.places(part)) {
        let turned = std::mem::replace(&mut island.uv, uv);
        if fit(island, part).turned == 0.0 && !crosses(island) {
            let scale = (size / island.uv_area()).sqrt();
            if scale.is_finite() {
                island.uv.iter_mut().for_each(|p| *p *= scale);
                return true;
            }
        }
        island.uv = turned;
    }
    if island.uv.iter().any(|p| !p.is_finite()) {
        island.uv = old;
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Middle,
    Right,
    Top,
    Centre,
    Bottom,
}

impl Align {
    pub const ALL: [Align; 6] = [
        Align::Left,
        Align::Middle,
        Align::Right,
        Align::Top,
        Align::Centre,
        Align::Bottom,
    ];
}

type Bounds = (Vec2, Vec2);

fn around(boxes: &[Bounds]) -> Bounds {
    boxes
        .iter()
        .fold((Vec2::MAX, Vec2::MIN), |(l, h), b| (l.min(b.0), h.max(b.1)))
}

/// How far to move each box to bring all in line.
pub fn align(boxes: &[Bounds], how: Align) -> Vec<Vec2> {
    let (low, high) = around(boxes);
    let by = |&(l, h): &Bounds| match how {
        Align::Left => Vec2::new(low.x - l.x, 0.0),
        Align::Middle => Vec2::new((low.x + high.x - l.x - h.x) / 2.0, 0.0),
        Align::Right => Vec2::new(high.x - h.x, 0.0),
        Align::Top => Vec2::new(0.0, low.y - l.y),
        Align::Centre => Vec2::new(0.0, (low.y + high.y - l.y - h.y) / 2.0),
        Align::Bottom => Vec2::new(0.0, high.y - h.y),
    };
    boxes.iter().map(by).collect()
}

/// How far to move each box to stand on a grid, `gap` apart, in the order
/// they are read.
pub fn spread(boxes: &[Bounds], gap: f32) -> Vec<Vec2> {
    let mut out = vec![Vec2::ZERO; boxes.len()];
    let (low, _) = around(boxes);
    let cell = boxes.iter().fold(Vec2::ZERO, |c, b| c.max(b.1 - b.0)) + gap;
    let columns = ((boxes.len() as f32 * cell.y / cell.x.max(1e-9))
        .sqrt()
        .ceil())
    .max(1.0);
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    let row = |i: usize| ((boxes[i].0.y - low.y) / cell.y.max(1e-9)).round() as i64;
    order.sort_by(|&a, &b| {
        let x = |i: usize| boxes[i].0.x;
        row(a).cmp(&row(b)).then(x(a).total_cmp(&x(b)))
    });
    for (n, i) in order.into_iter().enumerate() {
        let at = Vec2::new(n as f32 % columns, (n as f32 / columns).floor());
        let size = boxes[i].1 - boxes[i].0;
        out[i] = low + at * cell + (cell - gap - size) / 2.0 - boxes[i].0;
    }
    out
}
