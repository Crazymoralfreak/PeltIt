// SPDX-License-Identifier: Apache-2.0

//! Several grey maps in the channels of one image.

use rayon::prelude::*;

use crate::{Error, Image, unit};

/// What fills a channel.
#[derive(Clone, Copy, Debug)]
pub enum Fill<'a> {
    /// The same number everywhere, from 0 to 1.
    Value(f32),
    /// A channel of an image, upside down if `invert`.
    From {
        image: &'a Image,
        channel: u8,
        invert: bool,
    },
}

impl Fill<'_> {
    fn image(&self) -> Option<&Image> {
        match self {
            Fill::From { image, .. } => Some(image),
            Fill::Value(_) => None,
        }
    }
}

/// Three or four channels as one image. Its size is that of the largest map,
/// smaller ones are smoothed up to it; without maps it is a single pixel.
pub fn pack(channels: &[Fill<'_>]) -> Result<Image, Error> {
    let count = match channels.len() {
        3 => 3u8,
        4 => 4,
        n => return Err(Error::Damaged(format!("{n} channels"))),
    };
    let images = || channels.iter().filter_map(Fill::image);
    let width = images().map(|i| i.width).max().unwrap_or(1);
    let height = images().map(|i| i.height).max().unwrap_or(1);
    let mut out = Image::new(width, height, count);
    let n = usize::from(count);
    out.data
        .par_chunks_mut((width as usize * n).max(1))
        .enumerate()
        .for_each(|(y, row)| {
            for (c, fill) in channels.iter().enumerate() {
                let to = row.iter_mut().skip(c).step_by(n);
                match *fill {
                    Fill::Value(v) => to.for_each(|t| *t = unit(v)),
                    Fill::From {
                        image,
                        channel,
                        invert,
                    } => {
                        let same = image.width == width && image.height == height;
                        let c = usize::from(channel);
                        for (x, to) in to.enumerate() {
                            let v = if same {
                                let pixel = image.pixel(x as u32, y as u32);
                                pixel.get(c).or(pixel.first()).copied().unwrap_or(0)
                            } else {
                                let at = glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                                let size = glam::Vec2::new(width as f32, height as f32);
                                unit(image.sample(at / size)[c.min(3)])
                            };
                            *to = if invert { 65535 - v } else { v };
                        }
                    }
                }
            }
        });
    Ok(out)
}

/// One channel as a grey image.
pub fn channel(image: &Image, channel: u8) -> Image {
    let n = usize::from(image.channels).max(1);
    let c = usize::from(channel).min(n - 1);
    Image {
        channels: 1,
        data: image.data.par_chunks(n).map(|p| p[c]).collect(),
        ..*image
    }
}
