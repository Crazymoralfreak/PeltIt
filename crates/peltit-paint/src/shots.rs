// SPDX-License-Identifier: Apache-2.0

//! Pictures of the model seen from several places, laid back on its surface.
//! Like strokes they know nothing of the map: a new UV does not touch them.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use peltit_texture::Image;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::body::{Body, Spot};
use crate::dabs::{chance, picture, smooth};

/// The least share of a place that a picture must show well.
const SEEN: f32 = 0.02;
/// Colours farther apart than this do not fit together.
const APART: f32 = 0.16;

/// A camera that makes square pictures.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Eye {
    pub at: Vec3,
    /// Where it looks, of length one.
    pub along: Vec3,
    pub up: Vec3,
    /// Half of what it sees at the distance of one metre.
    pub half: f32,
}

impl Eye {
    /// Looks at the middle of `body` from a direction given by angles, as
    /// close as all of it fits.
    pub fn around(body: &Body, yaw: f32, pitch: f32) -> Self {
        let back = Vec3::new(
            pitch.cos() * yaw.cos(),
            pitch.sin(),
            -pitch.cos() * yaw.sin(),
        );
        let steep = back.y.abs() > 0.999;
        let up = if steep {
            Vec3::new(-yaw.cos(), 0.0, yaw.sin()) * back.y.signum()
        } else {
            Vec3::Y
        };
        let size = body.size.max(1e-6);
        let mut eye = Self {
            at: body.middle + back * size * 2.0,
            along: -back,
            up,
            half: 0.5,
        };
        let (right, up) = eye.sides();
        let ends = body.points().map(|p| {
            let d = p - eye.at;
            let far = d.dot(eye.along).max(1e-6);
            Vec2::new(d.dot(right), d.dot(up)) / far
        });
        let start = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        let (low, high) = ends.fold(start, |(l, h), p| (l.min(p), h.max(p)));
        if low.is_finite() && high.is_finite() {
            let middle = (low + high) / 2.0;
            // Aside, not turned: what is upright stays so.
            eye.at += (right * middle.x + up * middle.y) * size * 2.0;
            eye.half = ((high - low).max_element() / 2.0 * 1.12).max(1e-4);
        }
        eye
    }

    pub fn sides(&self) -> (Vec3, Vec3) {
        let right = self.along.cross(self.up).normalize_or(Vec3::X);
        (right, right.cross(self.along))
    }

    /// From -1 to 1 across the picture, y down, and how far away.
    fn see(&self, (right, up): (Vec3, Vec3), p: Vec3) -> Option<(Vec2, f32)> {
        let d = p - self.at;
        let far = d.dot(self.along);
        let at = Vec2::new(d.dot(right), -d.dot(up)) / (far * self.half);
        (far > 0.0).then_some((at, far))
    }

    pub(crate) fn moved(&self, turn: &dyn Fn(Vec3) -> Vec3, scale: f32) -> Self {
        Self {
            at: turn(self.at) * scale,
            along: turn(self.along),
            up: turn(self.up),
            half: self.half,
        }
    }

    fn is_sound(&self) -> bool {
        let one = |v: Vec3| v.is_finite() && (v.length() - 1.0).abs() < 0.01;
        self.at.is_finite()
            && one(self.along)
            && one(self.up)
            && self.along.cross(self.up).length() > 0.01
            && (1e-5..=100.0).contains(&self.half)
    }
}

/// A picture and where it was taken from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub eye: Eye,
    /// How much it counts against the others.
    pub trust: f32,
    /// PNG or JPEG.
    #[serde(with = "picture")]
    pub picture: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shots {
    pub list: Vec<Shot>,
    /// Colours what no picture shows like what is near.
    pub fill: bool,
    /// Shows how well the pictures fit together instead of their colours.
    #[serde(skip)]
    pub doubt: bool,
}

impl Shots {
    const MOST: usize = 64;
    const LARGEST: usize = 32 << 20;

    pub(crate) fn is_sound(&self) -> bool {
        self.list.len() <= Self::MOST
            && self.list.iter().all(|s| {
                s.eye.is_sound()
                    && (0.0..=100.0).contains(&s.trust)
                    && s.picture.len() <= Self::LARGEST
            })
    }
}

/// The model as an eye sees it.
pub struct View {
    pub side: usize,
    /// What lies under each pixel.
    pub spots: Vec<Option<Spot>>,
    /// How far it is.
    far: Vec<f32>,
    /// Small beside edges, where a picture is seldom exact.
    calm: Vec<f32>,
}

impl View {
    pub fn new(body: &Body, eye: &Eye, side: usize) -> Self {
        let (right, up) = eye.sides();
        let middle = side as f32 / 2.0;
        let see = |i: usize, off: f32| {
            let x = ((i % side) as f32 + 0.5 + off) / middle - 1.0;
            let y = ((i / side) as f32 + 0.5 + off * 0.7) / middle - 1.0;
            let along = eye.along + (right * x - up * y) * eye.half;
            body.hit(eye.at, along.normalize())
        };
        // Not right through the middle, where models have their edges.
        let see_all = (0..side * side).into_par_iter().map(|i| see(i, 0.011));
        let mut spots: Vec<Option<Spot>> = see_all.collect();
        let far = |s: &Option<Spot>| s.map_or(f32::INFINITY, |s| (s.at - eye.at).dot(eye.along));
        let mut far_all: Vec<f32> = spots.par_iter().map(far).collect();
        // A ray may slip through between two triangles: such a hole is one
        // pixel wide, and one beside it is not there.
        let deep = body.size * 0.01;
        let hole = |i: &usize| {
            let (x, y) = (i % side, i / side);
            let inner = x > 0 && y > 0 && x + 1 < side && y + 1 < side;
            let near = |j: usize| far_all[j] + deep < far_all[*i];
            inner && [i - 1, i + 1, i - side, i + side].into_iter().all(near)
        };
        let holes: Vec<usize> = (0..side * side).into_par_iter().filter(hole).collect();
        for i in holes {
            let other = see(i, 0.2);
            if far(&other) < far_all[i] {
                far_all[i] = far(&other);
                spots[i] = other;
            }
        }
        let far = far_all;
        // A step to what is much farther or nearer than the surface leans.
        let step = |i: usize, j: usize| match (&spots[i], &spots[j]) {
            (Some(a), Some(b)) => (b.at - a.at).dot(a.normal).abs() > body.size * 0.02,
            (a, b) => a.is_some() != b.is_some(),
        };
        let reach = (side / 200).max(1);
        let calm = |i: usize| {
            if spots[i].is_none() {
                return 0.0;
            }
            let (x, y) = (i % side, i / side);
            for r in 1..=reach {
                let near = [
                    (x >= r).then(|| i - r),
                    (x + r < side).then_some(i + r),
                    (y >= r).then(|| i - r * side),
                    (y + r < side).then_some(i + r * side),
                ];
                if near.into_iter().flatten().any(|j| step(i, j)) {
                    return (r - 1) as f32 / reach as f32;
                }
            }
            1.0
        };
        let calm = (0..side * side).into_par_iter().map(calm).collect();
        Self {
            side,
            far,
            calm,
            spots,
        }
    }

    /// The depth as networks know it: near is bright, nothing is black.
    pub fn depth(&self) -> Image {
        let known = || self.far.iter().copied().filter(|f| f.is_finite());
        let (near, far) = known().fold((f32::MAX, 0.0f32), |(a, b), f| (a.min(f), b.max(f)));
        // As the networks learned it, in shares of one over the distance.
        let (near, far) = (1.0 / near.max(1e-6), 1.0 / far.max(1e-6));
        let of = |f: &f32| {
            if !f.is_finite() {
                return 0.0;
            }
            0.12 + 0.88 * (1.0 / f - far) / (near - far).max(1e-9)
        };
        self.grey(self.far.iter().map(of))
    }

    /// The normals against the eye: red to the right, green up.
    pub fn normals(&self, eye: &Eye) -> Image {
        let (right, up) = eye.sides();
        let mut out = Image::new(self.side as u32, self.side as u32, 3);
        for (to, spot) in out.data.chunks_mut(3).zip(&self.spots) {
            let n = spot.map_or(Vec3::Z, |s| {
                Vec3::new(
                    s.normal.dot(right),
                    s.normal.dot(up),
                    -s.normal.dot(eye.along),
                )
            });
            for (to, v) in to.iter_mut().zip((n * 0.5 + 0.5).to_array()) {
                *to = peltit_texture::unit(v);
            }
        }
        out
    }

    fn grey(&self, values: impl Iterator<Item = f32>) -> Image {
        let mut out = Image::new(self.side as u32, self.side as u32, 3);
        for (to, v) in out.data.chunks_mut(3).zip(values) {
            to.fill(peltit_texture::unit(v));
        }
        out
    }
}

/// What the pictures say of a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Told {
    pub color: [f32; 3],
    /// How well the best of them shows it, up to its trust.
    pub seen: f32,
    /// How far two good ones are apart.
    pub apart: f32,
}

struct Ready {
    eye: Eye,
    sides: (Vec3, Vec3),
    trust: f32,
    image: Image,
    view: Arc<View>,
}

/// Mean colours of a place and around it, in cells that grow.
struct Around {
    low: Vec3,
    cell: f32,
    levels: Vec<HashMap<[i32; 3], [f32; 4]>>,
}

impl Around {
    fn new(body: &Body, points: &[(Vec3, [f32; 3])]) -> Self {
        let cell = (body.size / 96.0).max(1e-9);
        let low = body.middle - body.size;
        let mut levels = vec![HashMap::new()];
        for (at, c) in points {
            let key = ((*at - low) / cell).floor().as_ivec3().to_array();
            let to: &mut [f32; 4] = levels[0].entry(key).or_default();
            for (to, v) in to.iter_mut().zip([c[0], c[1], c[2], 1.0]) {
                *to += v;
            }
        }
        for _ in 0..8 {
            let mut wider: HashMap<[i32; 3], [f32; 4]> = HashMap::new();
            for (key, sum) in levels.last().into_iter().flatten() {
                let to = wider.entry(key.map(|k| k >> 1)).or_default();
                for (to, v) in to.iter_mut().zip(sum) {
                    *to += v;
                }
            }
            levels.push(wider);
        }
        Self { low, cell, levels }
    }

    fn at(&self, p: Vec3) -> Option<[f32; 3]> {
        let (mut sum, mut left) = ([0.0f32; 3], 1.0f32);
        for (i, level) in self.levels.iter().enumerate() {
            let at = (p - self.low) / (self.cell * (1u32 << i) as f32) - 0.5;
            let from = at.floor();
            let share = at - from;
            let from = from.as_ivec3();
            let (mut own, mut whole) = ([0.0f32; 4], 0.0);
            for k in 0..8 {
                let on = [k & 1, k >> 1 & 1, k >> 2];
                let one = |a: usize| if on[a] == 1 { share[a] } else { 1.0 - share[a] };
                let key = [from.x + on[0], from.y + on[1], from.z + on[2]];
                let Some(cell) = level.get(&key) else {
                    continue;
                };
                let by = one(0) * one(1) * one(2);
                whole += by;
                for (to, v) in own.iter_mut().zip(cell) {
                    *to += v / cell[3] * by;
                }
            }
            if whole <= 1e-4 {
                continue;
            }
            // What is only half around goes on in the wider cells.
            let by = left * smooth(0.0, 0.8, whole);
            for (to, v) in sum.iter_mut().zip(own) {
                *to += v / whole * by;
            }
            left -= by;
            if left < 0.02 {
                break;
            }
        }
        (left < 0.98).then(|| sum.map(|v| v / (1.0 - left)))
    }
}

/// Pictures that are ready to be asked for any place of a model.
pub struct Cast {
    list: Vec<Ready>,
    around: Option<Around>,
}

impl Cast {
    /// Pictures that cannot be read are left out.
    pub fn new(body: &Body, shots: &[Shot], fill: bool) -> Self {
        let read = |shot: &Shot| {
            let image = Image::parse(&shot.picture, false).ok()?;
            if image.width != image.height || image.width == 0 || image.channels == 0 {
                return None;
            }
            // Edges need no more, and the views of many pictures are kept.
            let side = image.width.clamp(64, 512) as usize;
            Some(Ready {
                eye: shot.eye,
                sides: shot.eye.sides(),
                trust: shot.trust,
                view: body.view(&shot.eye, side),
                image,
            })
        };
        let list: Vec<Ready> = shots.par_iter().filter_map(read).collect();
        let mut out = Self { list, around: None };
        if fill {
            let points = |r: &Ready| {
                let step = (r.view.side / 192).max(1);
                let mut points = Vec::new();
                for y in (0..r.view.side).step_by(step) {
                    for x in (0..r.view.side).step_by(step) {
                        let i = y * r.view.side + x;
                        let Some(spot) = r.view.spots[i].filter(|_| r.view.calm[i] >= 0.99) else {
                            continue;
                        };
                        let told = out.told(spot.at, spot.normal);
                        if told.seen > 0.2 * r.trust {
                            points.push((spot.at, told.color));
                        }
                    }
                }
                points
            };
            let points: Vec<_> = out.list.par_iter().flat_map_iter(points).collect();
            out.around = (!points.is_empty()).then(|| Around::new(body, &points));
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// How well a picture shows a place, and where on it.
    fn good(ready: &Ready, p: Vec3, n: Vec3) -> Option<(f32, Vec2)> {
        let (at, far) = ready.eye.see(ready.sides, p)?;
        if at.abs().max_element() >= 0.995 {
            return None;
        }
        let facing = n.dot((ready.eye.at - p).normalize_or_zero());
        let facing = smooth(0.08, 0.95, facing);
        if facing <= 0.0 {
            return None;
        }
        let view = &ready.view;
        let side = view.side as f32;
        let on = (at * 0.5 + 0.5) * side - 0.5;
        // The place is on what the pixel shows, or before it.
        let slack = far * ready.eye.half / side + far * 1e-4;
        let there = |i: usize| {
            view.spots[i].is_some_and(|s| {
                let same = s.normal.dot(n) > 0.0;
                far <= view.far[i] || same && (p - s.at).dot(s.normal).abs() <= slack
            })
        };
        let (from, share) = (on.floor(), on - on.floor());
        let mut open = 0.0;
        for k in 0..4 {
            let (i, j) = ((k & 1) as f32, (k >> 1) as f32);
            let q = (from + Vec2::new(i, j)).clamp(Vec2::ZERO, Vec2::splat(side - 1.0));
            let i_at = q.y as usize * view.side + q.x as usize;
            let by = (1.0 - (share.x - i).abs()) * (1.0 - (share.y - j).abs());
            if there(i_at) {
                open += by * (0.03 + 0.97 * view.calm[i_at]);
            }
        }
        let good = open * facing * ready.trust;
        (good > 0.0).then_some((good, at * 0.5 + 0.5))
    }

    /// What the pictures alone say, without filling.
    fn told(&self, p: Vec3, n: Vec3) -> Told {
        let mut best = Told {
            color: [0.5; 3],
            seen: 0.0,
            apart: 0.0,
        };
        let mut all = [(0.0f32, 0.0f32, [0.0f32; 3]); 64];
        let mut count = 0;
        for ready in &self.list {
            let Some((good, at)) = Self::good(ready, p, n) else {
                continue;
            };
            let v = ready.image.sample(at);
            let c = if ready.image.channels < 3 {
                [v.x; 3]
            } else {
                [v.x, v.y, v.z]
            };
            if count < all.len() {
                all[count] = (good, good / ready.trust.max(1e-6), c);
                count += 1;
            }
        }
        let all = &all[..count];
        let Some(top) = all.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0)) else {
            return best;
        };
        best.seen = top.0;
        // The best one leads clearly: mixed evenly, details would blur.
        let (mut sum, mut whole) = ([0.0; 3], 0.0);
        for (good, plain, c) in all {
            let by = (good / top.0).powi(4);
            whole += by;
            for (to, v) in sum.iter_mut().zip(c) {
                *to += v * by;
            }
            if *plain > 0.35 && *good > 0.35 * top.0 {
                let apart = Vec3::from(*c).distance(Vec3::from(top.2));
                best.apart = best.apart.max(apart);
            }
        }
        best.color = sum.map(|v| v / whole);
        best
    }

    /// The colour of a place, with what is near where no picture shows it.
    pub fn at(&self, p: Vec3, n: Vec3) -> Told {
        let mut told = self.told(p, n);
        if told.seen < 0.2
            && let Some(near) = self.around.as_ref().and_then(|a| a.at(p))
        {
            let by = smooth(SEEN, 0.2, told.seen);
            for (to, v) in told.color.iter_mut().zip(near) {
                *to = v + (*to - v) * by;
            }
        }
        told
    }

    /// What a layer has at a place; None leaves it open.
    pub(crate) fn paint(&self, p: Vec3, n: Vec3, doubt: bool) -> Option<[f32; 3]> {
        let told = self.at(p, n);
        if doubt {
            // Read without colours too: from dark to bright.
            let grey = 0.3 * told.color[0] + 0.6 * told.color[1] + 0.1 * told.color[2];
            return Some(if told.seen <= SEEN {
                [0.45, 0.15, 0.75]
            } else {
                let by = smooth(APART * 0.6, APART * 1.6, told.apart);
                let plain = [0.25 + 0.3 * grey; 3];
                let warm = [1.0, 0.55, 0.05];
                std::array::from_fn(|i| plain[i] + (warm[i] - plain[i]) * by)
            });
        }
        (self.around.is_some() || told.seen > SEEN).then_some(told.color)
    }

    /// The shares of the surface that no picture shows, and where they do
    /// not fit together.
    pub fn doubts(&self, body: &Body) -> (f32, f32) {
        let areas: Vec<f32> = body.areas().collect();
        let whole: f32 = areas.iter().sum();
        const COUNT: usize = 20_000;
        let step = whole / COUNT as f32;
        if step <= 0.0 || !step.is_finite() {
            return (0.0, 0.0);
        }
        let (mut places, mut next) = (Vec::with_capacity(COUNT), step / 2.0);
        let mut sum = 0.0;
        for (i, area) in areas.iter().enumerate() {
            sum += area;
            while next < sum && places.len() < COUNT {
                let k = places.len() as u32;
                places.push((i, chance(5, k, 1), chance(5, k, 2)));
                next += step;
            }
        }
        let look = |(face, a, b): &(usize, f32, f32)| {
            let (a, b) = if a + b > 1.0 {
                (1.0 - a, 1.0 - b)
            } else {
                (*a, *b)
            };
            let (p, n) = body.inner(*face, a, b);
            let told = self.told(p, n);
            let unseen = told.seen <= SEEN;
            [u32::from(unseen), u32::from(!unseen && told.apart > APART)]
        };
        let sum = places
            .par_iter()
            .map(look)
            .reduce(|| [0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
        let count = places.len().max(1) as f32;
        (sum[0] as f32 / count, sum[1] as f32 / count)
    }

    /// The model as `eye` sees it with these pictures on it, and by pixel how
    /// much is still open: 1 where nothing is known.
    pub fn show(&self, view: &View) -> (Image, Vec<f32>) {
        let side = view.side as u32;
        let mut out = Image::new(side, side, 3);
        let mut open = vec![0.0f32; view.spots.len()];
        let rows = out.data.par_chunks_mut(3).zip(&mut open).zip(&view.spots);
        rows.for_each(|((to, open), spot)| {
            let mut c = [0.5; 3];
            if let Some(spot) = spot {
                let told = self.at(spot.at, spot.normal);
                (c, *open) = (told.color, 1.0 - smooth(0.05, 0.3, told.seen));
            }
            for (to, v) in to.iter_mut().zip(c) {
                *to = peltit_texture::unit(v);
            }
        });
        (out, open)
    }
}
