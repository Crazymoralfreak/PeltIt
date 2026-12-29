// SPDX-License-Identifier: Apache-2.0

//! What was painted, as it is kept in a project.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::dabs::Tip;
use crate::make::Curve;
use crate::shots::Shots;

/// More points than a hand draws in one stroke; a file may say anything.
const MOST_POINTS: usize = 2_000_000;

/// A place of the brush on the surface.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Point {
    at: [f32; 3],
    normal: [i16; 2],
    /// Against the radius of the brush, 4096 for the same.
    size: u16,
    force: u8,
    turn: u8,
}

pub(crate) fn oct(n: Vec3) -> [i16; 2] {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-20);
    let sign = |x: f32| if x >= 0.0 { 1.0 } else { -1.0 };
    let e = if n.z >= 0.0 {
        [n.x, n.y]
    } else {
        [(1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y)]
    };
    e.map(|x| (x * 32767.0).round() as i16)
}

pub(crate) fn unoct(e: [i16; 2]) -> Vec3 {
    let [x, y] = e.map(|x| (f32::from(x) / 32767.0).max(-1.0));
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).max(0.0);
    let back = |v: f32| if v >= 0.0 { v - t } else { v + t };
    Vec3::new(back(x), back(y), z).normalize_or(Vec3::Z)
}

impl Point {
    pub fn new(at: Vec3, normal: Vec3) -> Self {
        Self {
            at: at.to_array(),
            normal: oct(normal),
            size: 4096,
            force: 255,
            turn: 0,
        }
    }

    /// `size` against the radius, up to 15; `force` from 0 to 1; `turn` in
    /// radians.
    pub fn with(mut self, size: f32, force: f32, turn: f32) -> Self {
        self.size = (size * 4096.0).round().clamp(1.0, 65535.0) as u16;
        self.force = (force * 255.0).round().clamp(0.0, 255.0) as u8;
        self.turn = ((turn / std::f32::consts::TAU).rem_euclid(1.0) * 256.0) as u8;
        self
    }

    pub fn at(&self) -> Vec3 {
        self.at.into()
    }

    pub fn normal(&self) -> Vec3 {
        unoct(self.normal)
    }

    pub fn size(&self) -> f32 {
        f32::from(self.size) / 4096.0
    }

    pub fn force(&self) -> f32 {
        f32::from(self.force) / 255.0
    }

    pub fn turn(&self) -> f32 {
        f32::from(self.turn) / 256.0 * std::f32::consts::TAU
    }

    fn moved(&self, turn: &dyn Fn(Vec3) -> Vec3, scale: f32) -> Self {
        Self {
            at: (turn(self.at()) * scale).to_array(),
            normal: oct(turn(self.normal())),
            ..*self
        }
    }

    pub(crate) fn mirrored(&self, by: Vec3, middle: Vec3) -> Self {
        Self {
            at: ((self.at() - middle) * by + middle).to_array(),
            normal: oct(self.normal() * by),
            ..*self
        }
    }
}

/// Points are many, so they are kept as bytes.
mod packed {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    use super::Point;

    pub fn serialize<S: Serializer>(paths: &[Vec<Point>], s: S) -> Result<S::Ok, S::Error> {
        let one = |p: &Vec<Point>| STANDARD.encode(bytemuck::cast_slice::<Point, u8>(p));
        paths.iter().map(one).collect::<Vec<String>>().serialize(s)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Vec<Vec<Point>>, D::Error> {
        let one = |text: &String| {
            let bytes = STANDARD.decode(text).map_err(D::Error::custom)?;
            let (whole, rest) = bytes.as_chunks::<{ size_of::<Point>() }>();
            if !rest.is_empty() {
                return Err(D::Error::custom("a stroke ends in the middle of a point"));
            }
            Ok(whole
                .iter()
                .map(|b| bytemuck::pod_read_unaligned(b))
                .collect())
        };
        Vec::<String>::deserialize(d)?.iter().map(one).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub tip: Tip,
    /// In metres.
    pub radius: f32,
    /// Where the edge begins to fade, from 0 to 1.
    pub hard: f32,
    /// Between two prints, against the radius.
    pub step: f32,
    /// In radians.
    pub angle: f32,
    /// The prints turn with the way.
    pub follow: bool,
    /// How far prints jump aside, against the radius.
    pub scatter: f32,
    /// How much the size and the angle change by chance, from 0 to 1.
    pub vary_size: f32,
    pub vary_angle: f32,
    /// How much a stroke covers at the most.
    pub strength: f32,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            tip: Tip::Round,
            radius: 0.05,
            hard: 0.7,
            step: 0.15,
            angle: 0.0,
            follow: false,
            scatter: 0.0,
            vary_size: 0.0,
            vary_angle: 0.0,
            strength: 1.0,
        }
    }
}

impl Brush {
    pub fn is_sound(&self) -> bool {
        let share = |x: f32| (0.0..=1.0).contains(&x);
        (1e-9..=1e9).contains(&self.radius)
            && share(self.hard)
            && (0.01..=10.0).contains(&self.step)
            && self.angle.is_finite()
            && (0.0..=10.0).contains(&self.scatter)
            && share(self.vary_size)
            && share(self.vary_angle)
            && share(self.strength)
            && self.tip.is_sound()
    }
}

/// What a stroke puts on a layer of colours; None leaves a channel alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ink {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rough: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metal: Option<f32>,
    /// A half is level with what lies below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

impl Ink {
    fn is_sound(&self) -> bool {
        let share = |x: f32| (0.0..=1.0).contains(&x);
        self.color.is_none_or(|c| c.into_iter().all(share))
            && [self.rough, self.metal, self.height]
                .into_iter()
                .flatten()
                .all(share)
    }
}

/// How far a filling goes from the place it was put.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    #[default]
    All,
    Part,
    Island,
    /// What has the same material in the file.
    Material,
    Triangle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    Stroke {
        brush: Brush,
        #[serde(with = "packed")]
        paths: Vec<Vec<Point>>,
        /// The way up of prints that do not turn with the stroke.
        up: Vec3,
        /// Its points can still be moved; `paths` follow from it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<Curve>,
    },
    Fill {
        spread: Spread,
        at: Vec3,
        normal: Vec3,
    },
    /// Pictures from several sides; only on layers of colours.
    Shots(Shots),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    #[serde(flatten)]
    pub what: What,
    #[serde(default)]
    pub erase: bool,
    /// Only layers of colours have it.
    #[serde(default)]
    pub ink: Ink,
    #[serde(default)]
    pub seed: u32,
}

impl Mark {
    fn check(&self) -> bool {
        self.ink.is_sound()
            && match &self.what {
                What::Fill { at, normal, .. } => at.is_finite() && normal.is_finite(),
                What::Shots(shots) => shots.is_sound(),
                What::Stroke {
                    brush,
                    paths,
                    up,
                    curve,
                } => {
                    let points = paths.iter().map(Vec::len).sum::<usize>();
                    brush.is_sound()
                        && up.is_finite()
                        && points <= MOST_POINTS
                        && paths.iter().flatten().all(|p| p.at().is_finite())
                        && curve.as_ref().is_none_or(Curve::is_sound)
                }
            }
    }
}

/// The marks of a layer, the first at the bottom. Copies are cheap.
#[derive(Clone, Debug, Default)]
pub struct Marks(pub Arc<Vec<Arc<Mark>>>);

impl PartialEq for Marks {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || self.0.len() == other.0.len()
                && self.0.iter().zip(&*other.0).all(|(a, b)| same(a, b))
    }
}

/// Strokes are long; most often two equal ones are one.
pub(crate) fn same(a: &Arc<Mark>, b: &Arc<Mark>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl Marks {
    pub const MOST: usize = 100_000;

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn with(&self, mark: impl Into<Arc<Mark>>) -> Self {
        let mut list = (*self.0).clone();
        list.push(mark.into());
        Self(Arc::new(list))
    }

    /// With another one in the place `at`; None takes it out.
    pub fn changed(&self, at: usize, mark: Option<Mark>) -> Self {
        let mut list = (*self.0).clone();
        match mark {
            Some(mark) if at < list.len() => list[at] = Arc::new(mark),
            None if at < list.len() => {
                list.remove(at);
            }
            _ => {}
        }
        Self(Arc::new(list))
    }

    /// As the model has moved: `turn` turns about the origin.
    pub fn moved(&self, turn: &dyn Fn(Vec3) -> Vec3, scale: f32) -> Self {
        let one = |mark: &Arc<Mark>| {
            let mut mark = Mark::clone(mark);
            match &mut mark.what {
                What::Stroke {
                    brush,
                    paths,
                    up,
                    curve,
                } => {
                    brush.radius *= scale;
                    *up = turn(*up);
                    for point in paths.iter_mut().flatten() {
                        *point = point.moved(turn, scale);
                    }
                    for knot in curve.iter_mut().flat_map(|c| &mut c.knots) {
                        knot.at = turn(knot.at) * scale;
                        knot.handle = turn(knot.handle) * scale;
                        knot.normal = turn(knot.normal);
                    }
                }
                What::Fill { at, normal, .. } => {
                    *at = turn(*at) * scale;
                    *normal = turn(*normal);
                }
                What::Shots(shots) => {
                    for shot in &mut shots.list {
                        shot.eye = shot.eye.moved(turn, scale);
                    }
                }
            }
            Arc::new(mark)
        };
        Self(Arc::new(self.0.iter().map(one).collect()))
    }

    pub fn is_sound(&self) -> bool {
        self.0.len() <= Self::MOST && self.0.iter().all(|m| m.check())
    }
}

impl Serialize for Marks {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.0.iter().map(|m| &**m))
    }
}

impl<'d> Deserialize<'d> for Marks {
    fn deserialize<D: serde::Deserializer<'d>>(d: D) -> Result<Self, D::Error> {
        let list = Vec::<Mark>::deserialize(d)?;
        Ok(Self(Arc::new(list.into_iter().map(Arc::new).collect())))
    }
}
