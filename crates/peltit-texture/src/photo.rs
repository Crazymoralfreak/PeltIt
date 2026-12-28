// SPDX-License-Identifier: Apache-2.0

//! Maps of a material from a photo. The photo does not know its relief: what
//! is bright is taken as high, so the results are a start and not a measure.

use glam::Vec3;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{Field, Image, normals, unit};

/// How the slope is taken from the pixels around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slope {
    #[default]
    Sobel,
    /// Treats all directions most alike.
    Scharr,
    Prewitt,
}

impl Slope {
    pub const ALL: [Slope; 3] = [Slope::Sobel, Slope::Scharr, Slope::Prewitt];

    /// The weights of the outer and the middle row, one in sum over three.
    fn weights(self) -> (f32, f32) {
        match self {
            Slope::Sobel => (0.25, 0.5),
            Slope::Scharr => (3.0 / 16.0, 10.0 / 16.0),
            Slope::Prewitt => (1.0 / 3.0, 1.0 / 3.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Takes the uneven light of the photo away, from 0 to 1.
    pub even: f32,
    pub seamless: bool,
    /// The share of the image that is mixed at each edge.
    pub overlap: f32,
    /// Dark is high.
    pub invert_height: bool,
    /// How much of the large shapes stays beside the fine ones, 0 to 1.
    pub shapes: f32,
    pub slope: Slope,
    pub strength: f32,
    /// In pixels.
    pub smoothing: f32,
    /// The green channel looks down, as DirectX wants it.
    pub flip_y: bool,
    /// The roughness of an even surface, and how much brightness changes it:
    /// below 0 bright is smooth.
    pub roughness: f32,
    pub roughness_contrast: f32,
    /// What is brighter is metal; 1 makes none.
    pub metal_from: f32,
    /// How softly metal begins.
    pub metal_soft: f32,
    pub metal_invert: bool,
    pub ao_strength: f32,
    /// In shares of the image.
    pub ao_radius: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            even: 0.5,
            seamless: false,
            overlap: 0.2,
            invert_height: false,
            shapes: 0.5,
            slope: Slope::Sobel,
            strength: 1.0,
            smoothing: 0.6,
            flip_y: false,
            roughness: 0.7,
            roughness_contrast: -0.4,
            metal_from: 1.0,
            metal_soft: 0.1,
            metal_invert: false,
            ao_strength: 1.0,
            ao_radius: 0.01,
        }
    }
}

impl Settings {
    /// Whether the numbers are ones the window can set: a file may say
    /// anything.
    pub fn is_sound(&self) -> bool {
        let share = |x: f32| (0.0..=1.0).contains(&x);
        share(self.even)
            && (0.02..=0.5).contains(&self.overlap)
            && share(self.shapes)
            && (0.0..=20.0).contains(&self.strength)
            && (0.0..=64.0).contains(&self.smoothing)
            && share(self.roughness)
            && (-2.0..=2.0).contains(&self.roughness_contrast)
            && share(self.metal_from)
            && share(self.metal_soft)
            && (0.0..=4.0).contains(&self.ao_strength)
            && (0.001..=0.2).contains(&self.ao_radius)
    }
}

/// What a photo gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Maps {
    pub color: Image,
    pub height: Image,
    pub normal: Image,
    pub roughness: Image,
    pub metallic: Image,
    pub ao: Image,
}

/// None if `go_on` said no.
pub fn maps(photo: &Image, how: &Settings, go_on: &dyn Fn() -> bool) -> Option<Maps> {
    let mut color = evened(photo, how.even);
    if !go_on() {
        return None;
    }
    if how.seamless {
        color = seamless(&color, how.overlap);
    }
    if !go_on() {
        return None;
    }
    let bright = Field::brightness(&color);
    let height = height(&bright, how);
    if !go_on() {
        return None;
    }
    let ao = occlusion(&height, how.ao_strength, how.ao_radius);
    if !go_on() {
        return None;
    }
    let mean = bright.mean();
    let rough = |v: f32| how.roughness + (v - mean) * how.roughness_contrast;
    let metal = |v: f32| {
        let v = if how.metal_invert { 1.0 - v } else { v };
        let soft = how.metal_soft.max(1e-3);
        let t = ((v - how.metal_from) / soft).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    Some(Maps {
        normal: normal(&height, how.slope, how.strength, how.smoothing, how.flip_y),
        height: height.image(),
        roughness: bright.clone().map(rough).image(),
        metallic: bright.map(metal).image(),
        ao: ao.image(),
        color,
    })
}

/// The photo without its large bright and dark patches.
pub fn evened(photo: &Image, amount: f32) -> Image {
    if amount <= 0.0 {
        return photo.clone();
    }
    let bright = Field::brightness(photo);
    let mean = bright.mean();
    let wide = bright.blurred(photo.width.min(photo.height) as f32 / 12.0);
    let n = usize::from(photo.channels);
    let mut out = photo.clone();
    out.data
        .par_chunks_mut(n)
        .zip(wide.data.par_iter())
        .for_each(|(pixel, wide)| {
            // Hardly any light holds no colour to bring back.
            let gain = (mean / wide.max(0.02)).clamp(0.25, 4.0).powf(amount);
            for v in pixel.iter_mut().take(if n == 1 { 1 } else { 3 }) {
                *v = unit(f32::from(*v) / 65535.0 * gain);
            }
        });
    out
}

/// The image so that it repeats without a seam. Near an edge it goes over
/// into itself moved by half, first sideways, then upwards.
pub fn seamless(image: &Image, overlap: f32) -> Image {
    let across = joined(image, overlap, false);
    joined(&across, overlap, true)
}

fn joined(image: &Image, overlap: f32, upwards: bool) -> Image {
    let (w, h, n) = (image.width, image.height, usize::from(image.channels));
    let length = if upwards { h } else { w };
    if length < 4 {
        return image.clone();
    }
    let means: Vec<f32> = (0..n)
        .map(|c| {
            let sum: u64 = image
                .data
                .par_iter()
                .skip(c)
                .step_by(n)
                .map(|v| u64::from(*v))
                .sum();
            (sum as f64 / (f64::from(w) * f64::from(h))) as f32
        })
        .collect();
    let reach = (length as f32 * overlap.clamp(0.02, 0.5)).max(1.0);
    let mut out = image.clone();
    out.data
        .par_chunks_mut(w as usize * n)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.chunks_mut(n).enumerate() {
                let (x, y) = (x as u32, y as u32);
                let at = if upwards { y } else { x };
                let edge = at.min(length - 1 - at) as f32 / reach;
                if edge >= 1.0 {
                    continue;
                }
                let t = 1.0 - edge;
                let moved = t * t * (3.0 - 2.0 * t);
                let from = if upwards {
                    image.pixel(x, (y + h / 2) % h)
                } else {
                    image.pixel((x + w / 2) % w, y)
                };
                // Two mixed images have less contrast than one: give it back.
                let gain = (moved * moved + (1.0 - moved) * (1.0 - moved)).sqrt();
                for ((to, from), mean) in to.iter_mut().zip(from).zip(&means) {
                    let mix = f32::from(*to) * (1.0 - moved) + f32::from(*from) * moved;
                    *to = (mean + (mix - mean) / gain + 0.5).clamp(0.0, 65535.0) as u16;
                }
            }
        });
    out
}

fn height(bright: &Field, how: &Settings) -> Field {
    let wide = bright.blurred(bright.width.min(bright.height) as f32 / 40.0);
    let sign = if how.invert_height { -1.0 } else { 1.0 };
    let shapes = how.shapes;
    let mut out = bright.clone();
    out.data
        .par_iter_mut()
        .zip(&wide.data)
        .for_each(|(v, wide)| *v = sign * ((*v - wide) + wide * shapes));
    out.stretched(0.001)
}

/// How much of the light from around reaches each point: a place lower than
/// what is near it lies in the shade.
pub fn occlusion(height: &Field, strength: f32, radius: f32) -> Field {
    let side = height.width.min(height.height) as f32;
    let mut out = Field {
        data: vec![0.0; height.data.len()],
        ..*height
    };
    // Narrow cracks and wide hollows both count.
    const WIDTHS: [f32; 3] = [0.25, 1.0, 4.0];
    for width in WIDTHS {
        let around = height.blurred((side * radius * width).max(0.5));
        out.data
            .par_iter_mut()
            .zip(&around.data)
            .zip(&height.data)
            .for_each(|((sum, around), own)| *sum += (around - own).max(0.0));
    }
    out.map(|deep| 1.0 / (1.0 + deep * strength * 4.0))
}

/// The normals of a relief.
pub fn normal(height: &Field, slope: Slope, strength: f32, smoothing: f32, flip_y: bool) -> Image {
    let smooth = height.blurred(smoothing);
    let (outer, middle) = slope.weights();
    // The same photo with more pixels has the same relief.
    let scale = strength * height.width.max(height.height) as f32 / 1024.0 * 4.0;
    let across = |x: i64, y: i64| {
        let row = |dy: i64| smooth.at(x + 1, y + dy) - smooth.at(x - 1, y + dy);
        (outer * (row(-1) + row(1)) + middle * row(0)) * 0.5
    };
    let down = |x: i64, y: i64| {
        let column = |dx: i64| smooth.at(x + dx, y + 1) - smooth.at(x + dx, y - 1);
        (outer * (column(-1) + column(1)) + middle * column(0)) * 0.5
    };
    let mut out = Image::new(height.width, height.height, 3);
    let green = if flip_y { -1.0 } else { 1.0 };
    out.data
        .par_chunks_mut((height.width as usize * 3).max(1))
        .enumerate()
        .for_each(|(y, row)| {
            for (x, to) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (x, y) = (x as i64, y as i64);
                let n = Vec3::new(-across(x, y) * scale, green * down(x, y) * scale, 1.0);
                *to = normals::encode(n);
            }
        });
    out
}
