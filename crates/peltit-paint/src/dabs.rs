// SPDX-License-Identifier: Apache-2.0

//! The prints of a brush along its way.

use std::sync::{Arc, OnceLock};

use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::mark::{Brush, Point};

/// The side of the prints as pictures.
const SIDE: usize = 128;
/// A way of any length ends sometime.
const MOST: usize = 1_000_000;

/// The shape of a print.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tip {
    #[default]
    Round,
    Square,
    Bristle,
    Splatter,
    Scratches,
    Sponge,
    /// A picture, bright where it paints.
    Picture(#[serde(with = "picture")] Arc<Vec<u8>>),
}

pub(crate) mod picture {
    use std::sync::Arc;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&**bytes))
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        let bytes = STANDARD.decode(String::deserialize(d)?);
        bytes.map(Arc::new).map_err(serde::de::Error::custom)
    }
}

/// From 0 to 1, always the same for the same numbers.
pub(crate) fn chance(seed: u32, a: u32, b: u32) -> f32 {
    let mut x = seed ^ a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

pub(crate) fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A picture of a print, made of dots or lines at places by chance.
fn drawn(make: impl Fn(Vec2) -> f32 + Sync) -> Vec<f32> {
    let of = |i: usize| {
        let at = Vec2::new((i % SIDE) as f32, (i / SIDE) as f32) + 0.5;
        make(at / SIDE as f32 * 2.0 - 1.0)
    };
    (0..SIDE * SIDE).into_par_iter().map(of).collect()
}

impl Tip {
    /// Those that come with the program.
    pub const ALL: [Tip; 6] = [
        Tip::Round,
        Tip::Square,
        Tip::Bristle,
        Tip::Splatter,
        Tip::Scratches,
        Tip::Sponge,
    ];

    /// One from a picture of any size: the brightness of its pixels.
    pub fn from_image(image: &peltit_texture::Image) -> Tip {
        let n = usize::from(image.channels).max(1);
        // A picture with holes says by them where it paints.
        let alpha = n == 4 && image.data.iter().skip(3).step_by(4).any(|a| *a < 65000);
        let long = image.width.max(image.height).max(1) as f32;
        let size = Vec2::new(image.width as f32, image.height as f32);
        let pixels = drawn(|at| {
            let uv = at * 0.5 * long / size + 0.5;
            if uv.min_element() < 0.0 || uv.max_element() >= 1.0 {
                return 0.0;
            }
            let c = image.sample(uv);
            if alpha {
                c.w
            } else if n >= 3 {
                c.truncate().dot(Vec3::new(0.2126, 0.7152, 0.0722))
            } else {
                c.x
            }
        });
        Tip::Picture(Arc::new(
            pixels.iter().map(|v| (v * 255.0).round() as u8).collect(),
        ))
    }

    pub(crate) fn is_sound(&self) -> bool {
        match self {
            Tip::Picture(pixels) => pixels.len() == SIDE * SIDE,
            _ => true,
        }
    }

    /// The picture of the print; None for those that are counted.
    fn pixels(&self) -> Option<Arc<Vec<f32>>> {
        static MADE: [OnceLock<Arc<Vec<f32>>>; 4] = [const { OnceLock::new() }; 4];
        let made = |i: usize, make: &(dyn Fn(Vec2) -> f32 + Sync)| {
            Some(Arc::clone(MADE[i].get_or_init(|| Arc::new(drawn(make)))))
        };
        let dots = |at: Vec2, count: u32, seed: u32, least: f32, most: f32| {
            let one = |i: u32| {
                let c = |k| chance(seed, i, k);
                let (turn, far) = (c(0) * std::f32::consts::TAU, c(1).sqrt() * 0.9);
                let r = least + (most - least) * c(2).powi(3);
                let away = at.distance(Vec2::from_angle(turn) * far.min(0.98 - r));
                1.0 - smooth(r * 0.8, r, away)
            };
            (0..count).map(one).fold(0.0, f32::max)
        };
        match self {
            Tip::Round | Tip::Square => None,
            Tip::Bristle => made(0, &|at| {
                let hair = |i: u32| {
                    let c = |k| chance(11, i, k);
                    let y = c(0) * 1.8 - 0.9;
                    let thick = 0.012 + 0.045 * c(1);
                    let long = (1.0 - y * y).sqrt() * (0.5 + 0.5 * c(3));
                    let on = 1.0 - smooth(thick * 0.5, thick, (at.y - y).abs());
                    on * (0.35 + 0.65 * c(2)) * (1.0 - smooth(long * 0.6, long, at.x.abs()))
                };
                (0..34).map(hair).fold(0.0, f32::max)
            }),
            Tip::Splatter => made(1, &|at| dots(at, 46, 5, 0.02, 0.3)),
            Tip::Scratches => made(2, &|at| {
                let line = |i: u32| {
                    let c = |k| chance(23, i, k);
                    let turn = Vec2::from_angle((c(0) - 0.5) * 0.7);
                    let from = Vec2::new(c(1) - 0.5, c(2) * 1.6 - 0.8);
                    let own = turn.perp().dot(at - from);
                    let along = turn.dot(at - from) / (0.2 + 0.5 * c(3));
                    let thick = (0.03 * (1.0 - along * along)).max(0.0);
                    1.0 - smooth(thick * 0.4, thick + 1e-4, own.abs())
                };
                let edge = 1.0 - smooth(0.85, 1.0, at.length());
                (0..13).map(line).fold(0.0, f32::max) * edge
            }),
            Tip::Sponge => made(3, &|at| {
                let holes = dots(at, 60, 41, 0.05, 0.2);
                let edge = 1.0 - smooth(0.6, 0.98, at.length() + (holes - 0.5) * 0.25);
                edge * (1.0 - holes * 0.85)
            }),
            Tip::Picture(bytes) => {
                let of = |b: &u8| f32::from(*b) / 255.0;
                Some(Arc::new(bytes.iter().map(of).collect()))
            }
        }
    }
}

/// How the prints of a brush cover the surface.
pub(crate) struct Print {
    pixels: Option<Arc<Vec<f32>>>,
    round: bool,
    hard: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dab {
    pub at: Vec3,
    pub normal: Vec3,
    /// Its own axes on the surface.
    right: Vec3,
    down: Vec3,
    pub radius: f32,
    force: f32,
}

impl Print {
    pub fn new(brush: &Brush) -> Self {
        Self {
            pixels: brush.tip.pixels(),
            round: brush.tip == Tip::Round,
            hard: brush.hard.min(0.999),
        }
    }

    /// How far a print reaches, against its radius: its corners stick out.
    pub fn reach(&self) -> f32 {
        if self.round { 1.0 } else { 1.4143 }
    }

    /// How much of the surface at `at` is covered.
    pub fn covers(&self, dab: &Dab, at: Vec3, normal: Vec3) -> f32 {
        // Not through a thin wall.
        if normal.dot(dab.normal) < -0.2 {
            return 0.0;
        }
        let away = (at - dab.at) / dab.radius;
        if self.round {
            return (1.0 - smooth(self.hard, 1.0, away.length())) * dab.force;
        }
        let on = Vec2::new(away.dot(dab.right), away.dot(dab.down));
        let (x, y) = (on.x.abs(), on.y.abs());
        if x >= 1.0 || y >= 1.0 || away.dot(dab.normal).abs() > 1.0 {
            return 0.0;
        }
        let edge = 1.0 - smooth(self.hard, 1.0, x.max(y));
        let Some(pixels) = &self.pixels else {
            return edge * dab.force;
        };
        let at = ((on * 0.5 + 0.5) * SIDE as f32 - 0.5).max(Vec2::ZERO);
        let (x, y) = (at.x as usize, at.y as usize);
        let (x1, y1) = ((x + 1).min(SIDE - 1), (y + 1).min(SIDE - 1));
        let (fx, fy) = (at.x - x as f32, at.y - y as f32);
        let get = |x: usize, y: usize| pixels[y * SIDE + x];
        let top = get(x, y) + (get(x1, y) - get(x, y)) * fx;
        let low = get(x, y1) + (get(x1, y1) - get(x, y1)) * fx;
        (top + (low - top) * fy) * dab.force
    }
}

/// The prints along a way, without the first `skip`. A way that still grows
/// keeps back what depends on where it goes.
pub(crate) fn dabs(
    brush: &Brush,
    path: &[Point],
    up: Vec3,
    (seed, number): (u32, u32),
    skip: usize,
    ended: bool,
) -> Vec<Dab> {
    let mut out = Vec::new();
    let Some(first) = path.first() else {
        return out;
    };
    let mut count = 0usize;
    let mut put = |p: &Point, at: Vec3, way: Vec3| {
        count += 1;
        if count <= skip {
            return;
        }
        let c = |k: u32| {
            chance(
                seed,
                number.wrapping_mul(7919).wrapping_add(count as u32),
                k,
            )
        };
        let normal = p.normal();
        let radius = brush.radius * p.size() * (1.0 - brush.vary_size * c(0));
        let wanted = if brush.follow && way != Vec3::ZERO {
            way
        } else {
            // Prints stand upright: their right is across the way up.
            up.cross(normal)
        };
        let flat = wanted - normal * wanted.dot(normal);
        let along = flat
            .try_normalize()
            .unwrap_or_else(|| normal.any_orthonormal_vector());
        let across = normal.cross(along);
        let turn = brush.angle + p.turn() + (c(1) - 0.5) * std::f32::consts::TAU * brush.vary_angle;
        let (sin, cos) = turn.sin_cos();
        let far = Vec2::from_angle(c(2) * std::f32::consts::TAU)
            * (c(3).sqrt() * brush.scatter * brush.radius * p.size());
        out.push(Dab {
            at: at + along * far.x + across * far.y,
            normal,
            right: along * cos + across * sin,
            // Pictures grow down.
            down: along * sin - across * cos,
            radius,
            force: p.force(),
        });
    };
    let two = path.get(1).map(|p| p.at() - first.at());
    if two.is_some() || ended || !brush.follow {
        put(first, first.at(), two.unwrap_or(Vec3::ZERO));
    }
    let gap = |p: &Point| (brush.radius * p.size() * brush.step).max(brush.radius * 1e-3);
    let mut left = gap(first);
    let mut laid = 1;
    for two in path.windows(2) {
        let (a, b) = (&two[0], &two[1]);
        let way = b.at() - a.at();
        let long = way.length();
        let mut at = left;
        while at <= long && laid < MOST {
            let t = at / long.max(1e-20);
            let mix = |x: f32, y: f32| x + (y - x) * t;
            let normal = a.normal().lerp(b.normal(), t).normalize_or(a.normal());
            let p = Point::new(a.at() + way * t, normal).with(
                mix(a.size(), b.size()),
                mix(a.force(), b.force()),
                if t < 0.5 { a.turn() } else { b.turn() },
            );
            put(&p, p.at(), way);
            laid += 1;
            at += gap(&p);
        }
        left = at - long;
    }
    out
}

/// A stroke of the brush on a sheet of paper, for the lists and the editor:
/// how much each of `width` × `height` pixels is covered.
pub fn stroke_picture(
    brush: &Brush,
    path: &[(Vec2, f32)],
    radius: f32,
    (width, height): (usize, usize),
) -> Vec<u8> {
    let brush = Brush {
        radius,
        ..brush.clone()
    };
    let point = |(at, size): &(Vec2, f32)| {
        Point::new(at.extend(0.0) * Vec3::new(1.0, -1.0, 1.0), Vec3::Z).with(*size, 1.0, 0.0)
    };
    let path: Vec<Point> = path.iter().map(point).collect();
    let print = Print::new(&brush);
    let all = dabs(&brush, &path, Vec3::Y, (1, 0), 0, true);
    let mut out = vec![0u8; width * height];
    out.par_chunks_mut(width.max(1))
        .enumerate()
        .for_each(|(y, row)| {
            let mut line = vec![0f32; row.len()];
            let y = -(y as f32) - 0.5;
            for dab in &all {
                let reach = dab.radius * print.reach();
                if (dab.at.y - y).abs() > reach {
                    continue;
                }
                let from = (dab.at.x - reach).max(0.0) as usize;
                let to = ((dab.at.x + reach).max(0.0) as usize + 1).min(line.len());
                for (x, to) in line.iter_mut().enumerate().take(to).skip(from) {
                    let at = Vec3::new(x as f32 + 0.5, y, 0.0);
                    *to = to.max(print.covers(dab, at, Vec3::Z));
                }
            }
            for (to, v) in row.iter_mut().zip(line) {
                *to = (v * brush.strength * 255.0).round() as u8;
            }
        });
    out
}
