// SPDX-License-Identifier: Apache-2.0

//! Images of PeltIt. Every image is kept with 16 bits in a channel, so that
//! nothing is lost between baking, changing and writing.

mod dds;
mod field;
pub mod normals;
pub mod pack;
pub mod photo;
mod write;

use std::io::Write;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec4};
use rayon::prelude::*;

pub use field::Field;
pub use write::{File, Holds, write_bytes};

/// The longest side of an image that is read or made.
pub const MAX_SIDE: u32 = 16384;
/// Files above this are refused before they are read.
const MAX_FILE: u64 = 1 << 30;

/// The kinds of files that can be read.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "tga"];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("{file}: {reason}", file = .file.display())]
    Io { file: PathBuf, reason: String },
    #[error("the image is larger than {MAX_SIDE} pixels")]
    TooLarge,
    #[error("the image is damaged: {0}")]
    Damaged(String),
}

/// Rows from the top, channels side by side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// 1 for grey, 3 for RGB, 4 with alpha.
    pub channels: u8,
    pub data: Vec<u16>,
}

/// From 0..1 to the numbers of an image.
pub fn unit(x: f32) -> u16 {
    // A NaN becomes 0.
    (x * 65535.0 + 0.5) as u16
}

pub fn to_linear(x: f32) -> f32 {
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(x: f32) -> f32 {
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

impl Image {
    pub fn new(width: u32, height: u32, channels: u8) -> Self {
        let count = width as usize * height as usize * usize::from(channels);
        Self {
            width,
            height,
            channels,
            data: vec![0; count],
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> &[u16] {
        let n = usize::from(self.channels);
        let at = (y as usize * self.width as usize + x as usize) * n;
        self.data.get(at..at + n).unwrap_or(&[])
    }

    fn rgba(&self, x: u32, y: u32) -> Vec4 {
        let v = |x: u16| f32::from(x) / 65535.0;
        match *self.pixel(x, y) {
            [g] => Vec4::new(v(g), v(g), v(g), 1.0),
            [r, g, b] => Vec4::new(v(r), v(g), v(b), 1.0),
            [r, g, b, a] => Vec4::new(v(r), v(g), v(b), v(a)),
            _ => Vec4::ZERO,
        }
    }

    /// The colour at `uv`, smoothed between pixels; the image repeats.
    pub fn sample(&self, uv: Vec2) -> Vec4 {
        if self.width == 0 || self.height == 0 || !uv.is_finite() {
            return Vec4::ZERO;
        }
        let size = Vec2::new(self.width as f32, self.height as f32);
        let at = (uv - uv.floor()) * size - 0.5;
        let (low, part) = (at.floor(), at - at.floor());
        let wrap = |x: f32, n: u32| (x as i64).rem_euclid(i64::from(n)) as u32;
        let (x0, y0) = (wrap(low.x, self.width), wrap(low.y, self.height));
        let (x1, y1) = ((x0 + 1) % self.width, (y0 + 1) % self.height);
        let top = self.rgba(x0, y0).lerp(self.rgba(x1, y0), part.x);
        let bottom = self.rgba(x0, y1).lerp(self.rgba(x1, y1), part.x);
        top.lerp(bottom, part.y)
    }

    /// Reads a file; the kind is told by its contents.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let io = |e: std::io::Error| Error::Io {
            file: path.to_owned(),
            reason: e.to_string(),
        };
        if std::fs::metadata(path).map_err(io)?.len() > MAX_FILE {
            return Err(Error::TooLarge);
        }
        let bytes = std::fs::read(path).map_err(io)?;
        let tga = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tga"));
        Self::parse(&bytes, tga)
    }

    /// `tga`: such a file has no mark of its own.
    pub fn parse(bytes: &[u8], tga: bool) -> Result<Self, Error> {
        use image::{DynamicImage, ImageError, ImageFormat, ImageReader};
        let mut reader = ImageReader::new(std::io::Cursor::new(bytes));
        reader = reader
            .with_guessed_format()
            .map_err(|e| Error::Damaged(e.to_string()))?;
        if reader.format().is_none() && tga {
            reader.set_format(ImageFormat::Tga);
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(4 << 30);
        reader.limits(limits);
        let read = reader.decode().map_err(|e| match e {
            ImageError::Limits(_) => Error::TooLarge,
            e => Error::Damaged(e.to_string()),
        })?;
        let (width, height) = (read.width(), read.height());
        let (channels, data) = match read {
            DynamicImage::ImageLuma8(_) | DynamicImage::ImageLuma16(_) => {
                (1, read.into_luma16().into_raw())
            }
            _ if read.color().has_alpha() => (4, read.into_rgba16().into_raw()),
            _ => (3, read.into_rgb16().into_raw()),
        };
        Ok(Self {
            width,
            height,
            channels,
            data,
        })
    }

    /// The image with its colours as light instead of as screens take them.
    pub fn linear(&self) -> Self {
        let table: Vec<u16> = (0..=u16::MAX)
            .map(|v| unit(to_linear(f32::from(v) / 65535.0)))
            .collect();
        let mut out = self.clone();
        let n = usize::from(self.channels).max(1);
        out.data.par_chunks_mut(n).for_each(|p| {
            for v in p.iter_mut().take(3) {
                *v = table[usize::from(*v)];
            }
        });
        out
    }

    /// A rectangle of it; what lies outside is left black.
    pub fn part(&self, x: u32, y: u32, width: u32, height: u32) -> Self {
        let mut out = Self::new(width, height, self.channels);
        out.lay(self, (x, y), (0, 0));
        out
    }

    /// Copies `from`, beginning at `at` in it, to `to` here, as far as both go.
    pub fn lay(&mut self, from: &Self, at: (u32, u32), to: (u32, u32)) {
        let left = |all: u32, start: u32| all.saturating_sub(start);
        let width = left(self.width, to.0).min(left(from.width, at.0)) as usize;
        let height = left(self.height, to.1).min(left(from.height, at.1));
        if width == 0 || self.channels != from.channels {
            return;
        }
        let n = usize::from(self.channels);
        let start = |of: &Self, x: u32, y: u32| (y as usize * of.width as usize + x as usize) * n;
        for row in 0..height {
            let (a, b) = (start(from, at.0, at.1 + row), start(self, to.0, to.1 + row));
            self.data[b..b + width * n].copy_from_slice(&from.data[a..a + width * n]);
        }
    }

    /// The same colours in another size.
    pub fn resized(&self, width: u32, height: u32) -> Self {
        use image::{ImageBuffer, Rgb, imageops};
        if (width, height) == (self.width, self.height) || self.channels != 3 {
            return self.clone();
        }
        let own = ImageBuffer::<Rgb<u16>, _>::from_raw(self.width, self.height, &*self.data);
        own.map_or_else(
            || Self::new(width, height, 3),
            |own| Self {
                width,
                height,
                channels: 3,
                data: imageops::resize(&own, width, height, imageops::FilterType::CatmullRom)
                    .into_raw(),
            },
        )
    }

    /// The bytes of a PNG with 8 bits in a channel.
    pub fn to_png(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let done = self.encode(&mut out, false);
        done.map_err(|e| Error::Damaged(e.to_string()))?;
        Ok(out)
    }

    /// The bytes of a JPEG, for pictures whose size matters more than the
    /// last bit. Three channels only.
    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>, Error> {
        use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
        let mut out = Vec::new();
        let bytes: Vec<u8> = self.data.iter().map(|v| write::byte(*v)).collect();
        let done = JpegEncoder::new_with_quality(&mut out, quality).encode(
            &bytes,
            self.width,
            self.height,
            ExtendedColorType::Rgb8,
        );
        done.map_err(|e| Error::Damaged(e.to_string()))?;
        Ok(out)
    }

    /// Writes a PNG with 8 or 16 bits in a channel, whole or not at all.
    pub fn write_png(&self, path: &Path, deep: bool) -> Result<(), Error> {
        write::whole(path, |out| self.encode(out, deep))
    }

    fn encode(&self, out: &mut impl Write, deep: bool) -> std::io::Result<()> {
        let mut encoder = png::Encoder::new(out, self.width, self.height);
        encoder.set_color(match self.channels {
            1 => png::ColorType::Grayscale,
            3 => png::ColorType::Rgb,
            _ => png::ColorType::Rgba,
        });
        encoder.set_depth(if deep {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        });
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        // By bands, so a large map is not in memory twice.
        let row = self.width as usize * usize::from(self.channels);
        for band in self.data.chunks((row * 64).max(1)) {
            let bytes: Vec<u8> = if deep {
                band.iter().flat_map(|v| v.to_be_bytes()).collect()
            } else {
                band.iter().map(|v| write::byte(*v)).collect()
            };
            stream.write_all(&bytes)?;
        }
        stream.finish()?;
        writer.finish()?;
        Ok(())
    }

    /// RGBA with 8 bits for the screen, no side longer than `most`: each
    /// pixel is the mean of those it stands for.
    pub fn preview(&self, most: u32) -> (u32, u32, Vec<u8>) {
        let step = self.width.max(self.height).div_ceil(most.max(1)).max(1);
        let (w, h) = (self.width.div_ceil(step), self.height.div_ceil(step));
        let n = usize::from(self.channels);
        let mut out = vec![0u8; w as usize * h as usize * 4];
        if w == 0 {
            return (w, h, out);
        }
        out.par_chunks_mut(w as usize * 4)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (mut sum, mut count) = ([0u64; 4], 0u64);
                    let y0 = y as u32 * step;
                    let x0 = x as u32 * step;
                    for y in y0..(y0 + step).min(self.height) {
                        for x in x0..(x0 + step).min(self.width) {
                            for (s, v) in sum.iter_mut().zip(self.pixel(x, y)) {
                                *s += u64::from(*v);
                            }
                            count += 1;
                        }
                    }
                    let v = |i: usize| ((sum[i] / count.max(1) + 128) / 257) as u8;
                    to.copy_from_slice(&match n {
                        1 => [v(0), v(0), v(0), 255],
                        3 => [v(0), v(1), v(2), 255],
                        _ => [v(0), v(1), v(2), v(3)],
                    });
                }
            });
        (w, h, out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod maps_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod write_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn ramp(channels: u8) -> Image {
        let mut image = Image::new(7, 5, channels);
        for (i, v) in image.data.iter_mut().enumerate() {
            *v = (i as u32 * 9973 % 65536) as u16;
        }
        image
    }

    #[test]
    fn a_written_image_reads_back_the_same() {
        let dir = tempfile::tempdir().unwrap();
        for channels in [1, 3, 4] {
            let path = dir.path().join("карта.png");
            let image = ramp(channels);
            image.write_png(&path, true).unwrap();
            assert_eq!(Image::read(&path).unwrap(), image);
            image.write_png(&path, false).unwrap();
            let read = Image::read(&path).unwrap();
            let far = |(a, b): (&u16, &u16)| a.abs_diff(*b);
            assert!(read.data.iter().zip(&image.data).map(far).max() <= Some(129));
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn sampling_is_smooth_and_repeats() {
        let mut image = Image::new(2, 1, 1);
        image.data = vec![0, 65535];
        let at = |u: f32| image.sample(Vec2::new(u, 0.5)).x;
        assert!((at(0.25) - 0.0).abs() < 1e-5 && (at(0.75) - 1.0).abs() < 1e-5);
        assert!((at(0.5) - 0.5).abs() < 1e-5 && (at(0.0) - 0.5).abs() < 1e-5);
        assert_eq!(at(1.75), at(0.75));
        assert_eq!(at(f32::NAN), 0.0);
    }

    #[test]
    fn damaged_files_are_refused() {
        let mut bytes = Vec::new();
        ramp(3).encode(&mut bytes, true).unwrap();
        assert!(Image::parse(&bytes, false).is_ok());
        let mut seed = 7u64;
        for _ in 0..2000 {
            let mut broken = bytes.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let at = (seed >> 33) as usize % broken.len();
                broken[at] = (seed >> 24) as u8;
            }
            // Any answer is fine, a panic is not.
            let _ = Image::parse(&broken, seed & 1 == 0);
            let _ = Image::parse(&broken[..broken.len() / 2], true);
        }
        assert!(Image::parse(b"", false).is_err());
    }

    #[test]
    fn a_preview_is_the_mean() {
        let mut image = Image::new(4, 4, 1);
        image.data = (0..16)
            .map(|i| if i % 2 == 0 { 0 } else { 65535 })
            .collect();
        let (w, h, data) = image.preview(2);
        assert_eq!((w, h, data.len()), (2, 2, 16));
        assert!(data.chunks(4).all(|p| p[0] == 127 || p[0] == 128));
    }
}
