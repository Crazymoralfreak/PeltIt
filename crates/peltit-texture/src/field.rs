// SPDX-License-Identifier: Apache-2.0

//! One number in every pixel, for counting between images.

use rayon::prelude::*;

use crate::{Image, unit};

/// Rows from the top.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

impl Field {
    /// Asks `value` for every pixel.
    pub fn make(width: u32, height: u32, value: impl Fn(u32, u32) -> f32 + Sync) -> Self {
        let mut data = vec![0.0; width as usize * height as usize];
        data.par_chunks_mut((width as usize).max(1))
            .enumerate()
            .for_each(|(y, row)| {
                for (x, to) in row.iter_mut().enumerate() {
                    *to = value(x as u32, y as u32);
                }
            });
        Self {
            width,
            height,
            data,
        }
    }

    /// How bright the image looks, from 0 to 1.
    pub fn brightness(image: &Image) -> Self {
        Self::make(image.width, image.height, |x, y| {
            let c = image.rgba(x, y);
            c.x * 0.2126 + c.y * 0.7152 + c.z * 0.0722
        })
    }

    /// The pixel at a place that may lie outside: the field repeats.
    pub fn at(&self, x: i64, y: i64) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let x = x.rem_euclid(i64::from(self.width)) as usize;
        let y = y.rem_euclid(i64::from(self.height)) as usize;
        self.data[y * self.width as usize + x]
    }

    pub fn map(mut self, change: impl Fn(f32) -> f32 + Sync) -> Self {
        self.data.par_iter_mut().for_each(|v| *v = change(*v));
        self
    }

    pub fn mean(&self) -> f32 {
        let sum: f64 = self.data.par_iter().map(|v| f64::from(*v)).sum();
        (sum / self.data.len().max(1) as f64) as f32
    }

    /// Stretches the values to 0..1, leaving out the `cut` share at each end.
    pub fn stretched(self, cut: f32) -> Self {
        const STEPS: usize = 4096;
        let (low, high) = self
            .data
            .par_iter()
            .map(|v| (*v, *v))
            .reduce(|| (f32::MAX, f32::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        // Nothing to stretch, or not numbers.
        if !(high - low > 1e-6 && (high - low).is_finite()) {
            return self;
        }
        let mut counts = vec![0usize; STEPS];
        for v in &self.data {
            let step = ((v - low) / (high - low) * (STEPS - 1) as f32) as usize;
            counts[step.min(STEPS - 1)] += 1;
        }
        let limit = (self.data.len() as f32 * cut.clamp(0.0, 0.4)) as usize;
        let edge = |mut steps: Box<dyn Iterator<Item = usize>>| {
            let mut sum = 0;
            let found = steps.by_ref().find(|i| {
                sum += counts[*i];
                sum > limit
            });
            low + found.unwrap_or(0) as f32 / (STEPS - 1) as f32 * (high - low)
        };
        let (from, to) = (edge(Box::new(0..STEPS)), edge(Box::new((0..STEPS).rev())));
        let span = (to - from).max(1e-6);
        self.map(|v| ((v - from) / span).clamp(0.0, 1.0))
    }

    /// Smooths over about `radius` pixels; the field repeats.
    pub fn blurred(&self, radius: f32) -> Self {
        if radius.is_nan() || radius < 0.3 || self.data.is_empty() {
            return self.clone();
        }
        // Three means in a row are nearly a Gaussian of this width.
        let box_radius = (((radius * radius * 4.0 + 1.0).sqrt() - 1.0) / 2.0).max(0.15);
        let once = |f: &Self| {
            f.averaged(box_radius)
                .averaged(box_radius)
                .averaged(box_radius)
        };
        once(&once(self).turned()).turned()
    }

    /// The mean along each row over `radius` pixels to both sides; a part of
    /// a pixel counts in part.
    fn averaged(&self, radius: f32) -> Self {
        let n = self.width as usize;
        // More than the whole row is the row again.
        let radius = radius.min((n as f32 - 1.0) / 2.0).max(0.0);
        let (whole, part) = (radius as usize, f64::from(radius.fract()));
        let share = 1.0 / (f64::from(radius) * 2.0 + 1.0);
        let mut out = vec![0.0; self.data.len()];
        out.par_chunks_mut(n)
            .zip(self.data.par_chunks(n))
            .for_each(|(to, from)| {
                let v = |i: usize| f64::from(from[i % n]);
                let mut sum: f64 = (0..=whole * 2).map(|i| v(i + n - whole)).sum();
                for (x, to) in to.iter_mut().enumerate() {
                    let (left, right) = (x + n - whole, x + whole + 1);
                    let edges = v(left + n - 1) + v(right);
                    *to = ((sum + edges * part) * share) as f32;
                    sum += v(right) - v(left);
                }
            });
        Self { data: out, ..*self }
    }

    /// Rows become columns.
    fn turned(&self) -> Self {
        let n = self.width as usize;
        Self::make(self.height, self.width, |x, y| {
            self.data[x as usize * n + y as usize]
        })
    }

    pub fn image(&self) -> Image {
        Image {
            width: self.width,
            height: self.height,
            channels: 1,
            data: self.data.par_iter().map(|v| unit(*v)).collect(),
        }
    }
}
