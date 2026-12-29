// SPDX-License-Identifier: Apache-2.0

//! How the images of a material lie on the model.

use glam::{Vec2, Vec3, Vec4};
use peltit_texture::{Image, unit};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::canvas::Places;
use crate::dabs::chance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum Way {
    /// Along the UV of the model.
    #[default]
    Uv,
    /// From three sides, so seams of the UV do not tear it.
    Sides,
    /// As from a camera with these axes.
    Camera { right: Vec3, up: Vec3 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lay {
    #[serde(flatten)]
    pub way: Way,
    /// The side of one repeat in metres; along the UV it has no meaning.
    pub size: f32,
    /// In radians.
    pub turn: f32,
    /// In repeats.
    pub shift: [f32; 2],
    /// How gently the three sides go over into each other.
    pub soft: f32,
    /// Mixes the image with itself from other places, so repeats do not show.
    pub loose: bool,
}

impl Default for Lay {
    fn default() -> Self {
        Self {
            way: Way::Uv,
            size: 1.0,
            turn: 0.0,
            shift: [0.0; 2],
            soft: 0.3,
            loose: false,
        }
    }
}

/// An image at `at`; if `loose`, from three places near by chance.
fn taken(image: &Image, at: Vec2, loose: bool) -> Vec4 {
    if !loose {
        return image.sample(at);
    }
    // Triangles a little smaller than a repeat, each corner with a place of
    // its own in the image (Heitz, Neyret).
    let skewed = Vec2::new(at.x + at.y * 0.577_35, at.y * 1.154_7) * 1.3;
    let cell = skewed.floor();
    let part = skewed - cell;
    let upper = part.x + part.y > 1.0;
    let corners = if upper {
        [
            (Vec2::ONE, part.x + part.y - 1.0),
            (Vec2::X, 1.0 - part.y),
            (Vec2::Y, 1.0 - part.x),
        ]
    } else {
        [
            (Vec2::ZERO, 1.0 - part.x - part.y),
            (Vec2::X, part.x),
            (Vec2::Y, part.y),
        ]
    };
    let (mut sum, mut whole) = (Vec4::ZERO, 0.0);
    for (corner, share) in corners {
        // Sharp, or fine detail would drown in the mean.
        let share = share.max(0.0).powi(5);
        if share < 1e-5 {
            continue;
        }
        let c = cell + corner;
        let own = |k| {
            chance(
                77,
                c.x as i32 as u32,
                (c.y as i32 as u32).wrapping_mul(2).wrapping_add(k),
            )
        };
        sum += image.sample(at + Vec2::new(own(0), own(1))) * share;
        whole += share;
    }
    sum / whole.max(1e-9)
}

impl Lay {
    pub fn is_sound(&self) -> bool {
        let axes = match self.way {
            Way::Camera { right, up } => right.is_finite() && up.is_finite(),
            _ => true,
        };
        axes && (1e-9..=1e9).contains(&self.size)
            && self.turn.is_finite()
            && self.shift.iter().all(|s| s.is_finite())
            && (0.0..=1.0).contains(&self.soft)
    }

    /// Whether the images lie as they are.
    pub fn is_plain(&self) -> bool {
        self.way == Way::Uv && self.turn == 0.0 && self.shift == [0.0; 2] && !self.loose
    }

    /// Whether [`Lay::wrap`] has to know the places of the pixels.
    pub fn needs_places(&self) -> bool {
        self.way != Way::Uv
    }

    /// `image` as it lies on the model, in the pixels of the UV. `normal`:
    /// it holds normals with green up, which turn with it.
    pub fn wrap(&self, image: &Image, normal: bool, places: Option<&Places>) -> Image {
        let n = usize::from(image.channels).max(1);
        let side = image.width as usize;
        let mut out = Image::new(image.width, image.height, image.channels);
        let (sin, cos) = self.turn.sin_cos();
        let turned = |p: Vec2| {
            Vec2::new(p.x * cos + p.y * sin, p.y * cos - p.x * sin) + Vec2::from(self.shift)
        };
        // The normal of the image in its own axes, turned back; y looks up.
        let bump = |c: Vec4| {
            let v = c.truncate() * 2.0 - 1.0;
            Vec3::new(v.x * cos + v.y * sin, v.y * cos - v.x * sin, v.z)
        };
        let sharp = 1.0 + 15.0 * (1.0 - self.soft).powi(2);
        // From one side: `right` and `up` on the model.
        let from_side = |at: Vec3, right: Vec3, up: Vec3| {
            let on = Vec2::new(at.dot(right), -at.dot(up)) / self.size;
            taken(image, turned(on), self.loose)
        };
        let pixel = |i: usize| -> Vec4 {
            let (x, y) = (i % side, i / side);
            if self.way == Way::Uv {
                let uv = (Vec2::new(x as f32, y as f32) + 0.5) / side as f32;
                let c = taken(image, turned(uv - 0.5) + 0.5, self.loose);
                if !normal {
                    return c;
                }
                return (bump(c).normalize_or(Vec3::Z) * 0.5 + 0.5).extend(1.0);
            }
            let Some(places) = places.filter(|p| p.at.len() > i) else {
                return Vec4::ZERO;
            };
            let at = Vec3::from(places.at[i]);
            let n = places.normal(i);
            let (mut sum, mut bent, mut whole) = (Vec4::ZERO, Vec3::ZERO, 0.0);
            let mut add = |right: Vec3, up: Vec3, share: f32| {
                let c = from_side(at, right, up);
                whole += share;
                if normal {
                    let v = bump(c);
                    // The relief on top of the surface as it is there.
                    bent += (right * v.x + up * v.y + n * v.z.max(0.1)) * share;
                } else {
                    sum += c * share;
                }
            };
            match self.way {
                Way::Camera { right, up } => add(right, up, 1.0),
                _ => {
                    let w = n.abs().to_array().map(|w| w.powf(sharp));
                    let all = w[0] + w[1] + w[2];
                    let signs = n.to_array().map(|v| if v < 0.0 { -1.0 } else { 1.0 });
                    let sides = [
                        (Vec3::NEG_Z * signs[0], Vec3::Y),
                        (Vec3::X, Vec3::NEG_Z * signs[1]),
                        (Vec3::X * signs[2], Vec3::Y),
                    ];
                    for (w, (right, up)) in w.into_iter().zip(sides) {
                        if w > all * 0.004 {
                            add(right, up, w);
                        }
                    }
                }
            }
            if !normal {
                return sum / whole.max(1e-9);
            }
            // Into the axes that the normals of the model's map have.
            let t = places.along(i);
            let b = n.cross(t) * if places.flipped[i] { -1.0 } else { 1.0 };
            let v = Vec3::new(bent.dot(t), bent.dot(b), bent.dot(n));
            (v.normalize_or(Vec3::Z) * 0.5 + 0.5).extend(1.0)
        };
        out.data.par_chunks_mut(n).enumerate().for_each(|(i, to)| {
            for (to, v) in to.iter_mut().zip(pixel(i).to_array()) {
                *to = unit(v);
            }
        });
        out
    }
}
