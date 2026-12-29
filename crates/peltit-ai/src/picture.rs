// SPDX-License-Identifier: Apache-2.0

//! What the networks do with textures.

use peltit_texture::{Image, MAX_SIDE};
use peltit_worker::protocol::{Answer, Request};

use crate::{Ai, Fault, catalog, wrong};

/// The models give pictures of four times the size.
const TIMES: u32 = 4;

/// Hears the share that is done; false stops the work.
type Progress<'a> = &'a (dyn Fn(f32) -> bool + Sync);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Quality {
    #[default]
    Fast,
    Fine,
}

impl Quality {
    pub fn item(self) -> &'static str {
        match self {
            Quality::Fast => catalog::FAST,
            Quality::Fine => catalog::FINE,
        }
    }

    /// The side of the squares a picture is cut into, and how far they
    /// reach over each other.
    fn cut(self) -> (u32, u32) {
        match self {
            Quality::Fast => (512, 16),
            Quality::Fine => (128, 10),
        }
    }
}

/// What the numbers of a texture mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Holds {
    /// Colours or plain values.
    #[default]
    Values,
    /// Directions; they must keep the length of one.
    Normals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Enlarge {
    /// 2 or 4.
    pub times: u32,
    pub quality: Quality,
    pub holds: Holds,
    /// The texture repeats: its edges go on at the other side.
    pub wraps: bool,
    pub cpu: bool,
}

/// The pixel a coordinate outside the picture stands for.
fn inside(x: i64, side: u32, wraps: bool) -> u32 {
    let side = i64::from(side);
    if wraps {
        x.rem_euclid(side) as u32
    } else {
        x.clamp(0, side - 1) as u32
    }
}

/// Makes all directions one long again.
fn straighten(image: &mut Image) {
    let step = usize::from(image.channels);
    if step < 3 {
        return;
    }
    for pixel in image.data.chunks_exact_mut(step) {
        let v = [0, 1, 2].map(|c| f32::from(pixel[c]) / 32767.5 - 1.0);
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 1e-6 {
            for (c, x) in v.into_iter().enumerate() {
                pixel[c] = peltit_texture::unit((x / length + 1.0) * 0.5);
            }
        }
    }
}

impl Ai {
    /// Makes a texture larger.
    pub fn enlarge(
        &self,
        image: &Image,
        how: Enlarge,
        progress: Progress<'_>,
    ) -> Result<Image, Fault> {
        let runtime = self.store.file(catalog::RUNTIME)?;
        let model = self.store.file(how.quality.item())?;
        let shrink = match how.times {
            2 => 2,
            4 => 1,
            _ => return Err(Fault::TooLarge),
        };
        let (width, height) = (image.width, image.height);
        if width == 0 || height == 0 || width.max(height) > MAX_SIDE / how.times {
            return Err(Fault::TooLarge);
        }
        let channels = usize::from(image.channels);
        // Transparency goes through the model by itself, if there is any.
        let clear = channels == 4 && image.data.iter().skip(3).step_by(4).any(|a| *a != u16::MAX);
        let passes: &[[usize; 3]] = match channels {
            1 => &[[0, 0, 0]],
            2 => &[[0, 0, 0], [1, 1, 1]],
            4 if clear => &[[0, 1, 2], [3, 3, 3]],
            _ => &[[0, 1, 2]],
        };
        let (side, reach) = how.quality.cut();
        let mut out = Image::new(width * how.times, height * how.times, image.channels);
        if channels == 4 && !clear {
            out.data
                .iter_mut()
                .skip(3)
                .step_by(4)
                .for_each(|a| *a = u16::MAX);
        }
        let go_on = || progress(-1.0);
        self.work(|helper| {
            let open = Request::Open {
                runtime,
                model,
                side,
                cpu: how.cpu,
            };
            let side = match helper.ask(&open, &[], &go_on)?.0 {
                Answer::Open { side, .. } if side > reach * 2 => side,
                other => return Err(wrong(&other, &open)),
            };
            let step = side - reach * 2;
            let (columns, rows) = (width.div_ceil(step), height.div_ceil(step));
            let all = (columns * rows) as usize * passes.len();
            let mut done = 0;
            let mut square = Vec::with_capacity((side * side * 3) as usize);
            for pass in passes {
                for at in 0..columns * rows {
                    let (x0, y0) = (at % columns * step, at / columns * step);
                    square.clear();
                    for y in 0..side {
                        let y = i64::from(y0 + y) - i64::from(reach);
                        let y = inside(y, height, how.wraps);
                        for x in 0..side {
                            let x = i64::from(x0 + x) - i64::from(reach);
                            let pixel = image.pixel(inside(x, width, how.wraps), y);
                            square.extend(pass.map(|c| pixel[c]));
                        }
                    }
                    let request = Request::Enlarge { side, shrink };
                    let (answer, big) = helper.ask(&request, &square, &go_on)?;
                    let own = (side * how.times) as usize;
                    if big.len() != own * own * 3 {
                        return Err(wrong(&answer, &request));
                    }
                    let edge = (reach * how.times) as usize;
                    let (left, top) = ((x0 * how.times) as usize, (y0 * how.times) as usize);
                    let across = ((step * how.times) as usize).min(out.width as usize - left);
                    let down = ((step * how.times) as usize).min(out.height as usize - top);
                    let wide = out.width as usize;
                    for y in 0..down {
                        for x in 0..across {
                            let from = ((y + edge) * own + x + edge) * 3;
                            let to = ((y + top) * wide + x + left) * channels;
                            if pass[0] == pass[1] {
                                let sum: u32 =
                                    big[from..from + 3].iter().map(|v| u32::from(*v)).sum();
                                out.data[to + pass[0]] = (sum / 3) as u16;
                            } else {
                                out.data[to..to + 3].copy_from_slice(&big[from..from + 3]);
                            }
                        }
                    }
                    done += 1;
                    if !progress(done as f32 / all as f32) {
                        return Err(Fault::Cancelled);
                    }
                }
            }
            Ok(())
        })?;
        debug_assert_eq!(TIMES / shrink, how.times);
        if how.holds == Holds::Normals {
            straighten(&mut out);
        }
        Ok(out)
    }

    /// Takes the noise out of a map.
    pub fn denoise(
        &self,
        image: &Image,
        cpu: bool,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Image, Fault> {
        let library = self.store.file(catalog::OIDN)?;
        let request = Request::Denoise {
            library,
            width: image.width,
            height: image.height,
            channels: u32::from(image.channels),
            cpu,
        };
        let (answer, data) = self.work(|helper| helper.ask(&request, &image.data, go_on))?;
        if data.len() != image.data.len() {
            return Err(wrong(&answer, &request));
        }
        Ok(Image {
            data,
            ..Image::new(image.width, image.height, image.channels)
        })
    }
}
