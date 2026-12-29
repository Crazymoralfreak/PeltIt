// SPDX-License-Identifier: Apache-2.0

//! Ways over the surface: of the hand, along a curve, and those that drops
//! and splashes find by themselves.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::body::{Body, Spot};
use crate::dabs::chance;
use crate::mark::Point;

/// Paints on both sides of planes through a place at once.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Symmetry {
    pub on: [bool; 3],
    pub middle: Vec3,
}

impl Symmetry {
    /// The signs of each copy; the first is the original.
    fn copies(&self) -> Vec<Vec3> {
        let mut out = vec![Vec3::ONE];
        for (axis, by) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            if self.on[axis] {
                let more: Vec<Vec3> = out.iter().map(|s| *s * (Vec3::ONE - by * 2.0)).collect();
                out.extend(more);
            }
        }
        out
    }

    /// `paths` and their mirror images.
    pub fn mirrored(&self, paths: &[Vec<Point>]) -> Vec<Vec<Point>> {
        let one = |by: Vec3| {
            let turn =
                move |p: &Vec<Point>| p.iter().map(|p| p.mirrored(by, self.middle)).collect();
            paths.iter().map(turn)
        };
        self.copies().into_iter().flat_map(one).collect()
    }

    pub fn count(&self) -> usize {
        1 << self.on.iter().filter(|o| **o).count()
    }
}

/// The hand: places that come one after another become paths, a new one
/// where the pen jumps over a gap.
#[derive(Default)]
pub struct Pen {
    last: Option<Point>,
    /// The number of the path under way.
    path: usize,
    /// Behind the hand, for a calm line.
    calm: Option<Vec3>,
}

impl Pen {
    /// Takes a place; gives the path it goes to, and what goes there.
    pub fn go(&mut self, body: &Body, to: Point, radius: f32) -> Option<(usize, Point)> {
        if let Some(last) = self.last {
            let way = to.at() - last.at();
            if way.length_squared() == 0.0 {
                return None;
            }
            let middle = last.at() + way / 2.0;
            // A long step that does not lie on the surface goes over a gap.
            let gap = way.length() > radius && body.nearest(middle, way.length() * 0.45).is_none();
            if gap {
                self.path += 1;
            }
        }
        self.last = Some(to);
        Some((self.path, to))
    }

    /// The way of a hand that is pulled on a string: `by` from 0 to 1.
    pub fn calmed(&mut self, at: Vec3, by: f32) -> Vec3 {
        let next = self
            .calm
            .map_or(at, |c| c.lerp(at, 1.0 - by.clamp(0.0, 0.97)));
        self.calm = Some(next);
        next
    }

    /// The pen left the model.
    pub fn lift(&mut self) {
        if self.last.take().is_some() {
            self.path += 1;
        }
    }
}

/// A point of a curve, with the half of its handle that looks ahead.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knot {
    pub at: Vec3,
    pub normal: Vec3,
    pub handle: Vec3,
    /// Against the radius of the brush.
    pub size: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub knots: Vec<Knot>,
    #[serde(default)]
    pub closed: bool,
}

impl Curve {
    pub(crate) fn is_sound(&self) -> bool {
        self.knots.len() <= 10_000
            && self.knots.iter().all(|k| {
                k.at.is_finite()
                    && k.normal.is_finite()
                    && k.handle.is_finite()
                    && (0.0..=15.0).contains(&k.size)
            })
    }

    /// Adds a point and lays its handle and that of the one before gently.
    pub fn add(&mut self, spot: &Spot) {
        self.knots.push(Knot {
            at: spot.at,
            normal: spot.normal,
            handle: Vec3::ZERO,
            size: 1.0,
        });
        let last = self.knots.len() - 1;
        for i in last.saturating_sub(1)..=last {
            self.smooth(i);
        }
    }

    /// Lets the curve go through a point gently.
    pub fn smooth(&mut self, i: usize) {
        let n = self.knots.len();
        let Some(own) = self.knots.get(i).map(|k| k.at) else {
            return;
        };
        let side = |j: usize| self.knots.get(j).map(|k| k.at);
        let before = if i > 0 {
            side(i - 1)
        } else {
            self.closed.then(|| side(n - 1)).flatten()
        };
        let after = side(i + 1).or(if self.closed { side(0) } else { None });
        let handle = match (before, after) {
            (Some(b), Some(a)) => {
                let long = own.distance(b).min(own.distance(a));
                (a - b).normalize_or_zero() * long / 3.0
            }
            (Some(b), None) => (own - b) / 3.0,
            (None, Some(a)) => (a - own) / 3.0,
            (None, None) => Vec3::ZERO,
        };
        self.knots[i].handle = handle;
    }

    /// The way of the curve over the surface.
    pub fn path(&self, body: &Body, radius: f32) -> Vec<Point> {
        let spot = |at: Vec3, normal: Vec3, size: f32, within: f32| {
            let on = body.nearest(at, within);
            let (at, normal) = on.map_or((at, normal), |s| (s.at, s.normal));
            Point::new(at, normal).with(size, 1.0, 0.0)
        };
        let mut out = Vec::new();
        if let Some(k) = self.knots.first() {
            out.push(spot(k.at, k.normal, k.size, radius));
        }
        let n = self.knots.len();
        let spans = if self.closed && n > 2 {
            n
        } else {
            n.saturating_sub(1)
        };
        for i in 0..spans {
            let (a, b) = (&self.knots[i], &self.knots[(i + 1) % n]);
            let (p1, p2) = (a.at + a.handle, b.at - b.handle);
            let long = a.at.distance(p1) + p1.distance(p2) + p2.distance(b.at);
            let steps = ((long / (radius * 0.4)).ceil() as usize).clamp(4, 400);
            for k in 1..=steps {
                let t = k as f32 / steps as f32;
                let s = 1.0 - t;
                let at = a.at * (s * s * s)
                    + p1 * (3.0 * s * s * t)
                    + p2 * (3.0 * s * t * t)
                    + b.at * (t * t * t);
                let normal = a.normal.lerp(b.normal, t).normalize_or(a.normal);
                let size = a.size + (b.size - a.size) * t;
                // As far as the straight way may leave a curved surface.
                out.push(spot(at, normal, size, long.max(radius)));
            }
        }
        out
    }
}

/// What flies off the brush.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spray {
    /// Single specks rather than drops that run.
    pub dust: bool,
    pub count: u32,
    /// How far they fly, in metres.
    pub reach: f32,
    /// How strongly they are drawn down, from 0 to 1.
    pub fall: f32,
    /// How long a way they leave, in metres.
    pub trail: f32,
    /// They stay on the surface where it bends.
    pub cling: bool,
}

/// A step over the surface; None where it ends.
fn step(body: &Body, from: &Point, way: Vec3, cling: bool) -> Option<Spot> {
    let long = way.length();
    let to = from.at() + way;
    let within = if cling { long * 1.5 } else { long * 0.2 };
    body.nearest(to, within)
        .filter(|s| cling || s.normal.dot(from.normal()) > 0.7)
}

/// The ways of drops from one place, `radius` that of the brush.
pub fn spray(body: &Body, from: &Point, radius: f32, how: &Spray, seed: u32) -> Vec<Vec<Point>> {
    let normal = from.normal();
    let along = normal.any_orthonormal_vector();
    let across = normal.cross(along);
    let one = |i: u32| {
        let c = |k| chance(seed, i, k);
        let turn = c(0) * std::f32::consts::TAU;
        let way = along * turn.cos() + across * turn.sin();
        let far = c(1).sqrt() * how.reach;
        let start = from.at() + way * far + normal * radius * 0.1;
        let on = body.nearest(start, (far * 0.6).max(radius))?;
        // Many small ones and few large.
        let size = 0.12 + 0.5 * c(2).powi(3);
        let first = Point::new(on.at, on.normal).with(size, 0.5 + 0.5 * c(3), turn);
        let mut out = vec![first];
        if how.dust || how.trail <= 0.0 {
            return Some(out);
        }
        let long = how.trail * (0.3 + 0.7 * c(4));
        let steps = 14u32;
        let mut way = way;
        for k in 1..=steps {
            let last = *out.last()?;
            way = (way * (1.0 - how.fall * 0.35) + Vec3::NEG_Y * how.fall * 0.35).normalize_or(way);
            let flat = way - last.normal() * way.dot(last.normal());
            let Some(on) = step(
                body,
                &last,
                flat.normalize_or_zero() * long / steps as f32,
                how.cling,
            ) else {
                break;
            };
            let thin = size * (1.0 - 0.75 * k as f32 / steps as f32);
            out.push(Point::new(on.at, on.normal).with(thin, first.force(), turn));
        }
        Some(out)
    };
    (0..how.count.min(500)).filter_map(one).collect()
}

/// A drop that runs down from a place: it wanders a little, gets thinner,
/// and ends in a bead.
pub fn drip(
    body: &Body,
    from: &Point,
    radius: f32,
    long: f32,
    wander: f32,
    seed: u32,
) -> Vec<Point> {
    let pace = (radius * 0.5).max(long / 400.0);
    let steps = (long / pace).ceil() as u32;
    let mut out = vec![*from];
    let mut aside = 0.0f32;
    for k in 1..=steps {
        let Some(last) = out.last().copied() else {
            break;
        };
        let n = last.normal();
        let down = Vec3::NEG_Y - n * -n.y;
        // On level ground it stays where it is.
        if down.length() < 0.08 {
            break;
        }
        let down = down.normalize_or_zero();
        aside = aside * 0.85 + (chance(seed, k, 0) - 0.5) * wander;
        let way = (down + n.cross(down) * aside).normalize_or_zero() * pace;
        let Some(on) = step(body, &last, way, true) else {
            break;
        };
        let t = k as f32 / steps as f32;
        let bead = 1.0 - ((t - 0.95) / 0.05).abs().min(1.0);
        let size = 0.75 - 0.35 * t + 0.35 * bead;
        out.push(Point::new(on.at, on.normal).with(size, last.force(), 0.0));
    }
    out
}
