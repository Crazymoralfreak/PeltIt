// SPDX-License-Identifier: Apache-2.0

//! The files that engines take. PNG comes from a library, the others are
//! simple enough to be written here.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{Error, Image, dds, to_linear};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum File {
    #[default]
    Png,
    Tga,
    Tiff,
    /// Always numbers of 32 bits.
    Exr,
    /// Packed for the graphics card, with small copies.
    Dds,
}

/// What an image holds: a file may have to say or treat it differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// Colour as screens take it.
    Color,
    /// Colour as light adds up.
    Light,
    Normal,
    Data,
}

impl File {
    pub const ALL: [File; 5] = [File::Png, File::Tga, File::Tiff, File::Exr, File::Dds];

    pub fn extension(self) -> &'static str {
        match self {
            File::Png => "png",
            File::Tga => "tga",
            File::Tiff => "tif",
            File::Exr => "exr",
            File::Dds => "dds",
        }
    }

    /// Whether it can hold 16 bits in a channel when asked to.
    pub fn may_be_deep(self) -> bool {
        matches!(self, File::Png | File::Tiff)
    }
}

/// Runs `write` on a file beside `path` and puts it in place once it is
/// whole.
pub(crate) fn whole(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> Result<(), Error> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let done = (|| {
        let file = std::fs::File::create(&temporary)?;
        let mut out = BufWriter::with_capacity(1 << 20, file);
        write(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        std::fs::rename(&temporary, path)
    })();
    done.map_err(|e: std::io::Error| {
        let _ = std::fs::remove_file(&temporary);
        Error::Io {
            file: path.to_owned(),
            reason: e.to_string(),
        }
    })
}

/// Writes a small file whole or leaves the old one.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    whole(path, |out| out.write_all(bytes))
}

/// 257 is what a step of 8 bits is in 16.
pub(crate) fn byte(v: u16) -> u8 {
    ((u32::from(v) + 128) / 257) as u8
}

fn zlib(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(bytes)?;
    out.finish()
}

impl Image {
    /// Writes the image whole or not at all. `deep`: 16 bits, where the kind
    /// of file has them.
    pub fn write(&self, path: &Path, kind: File, holds: Holds, deep: bool) -> Result<(), Error> {
        whole(path, |out| match kind {
            File::Png => self.encode(out, deep),
            File::Tga => self.tga(out),
            File::Tiff => self.tiff(out, deep),
            File::Exr => self.exr(out, holds),
            File::Dds => dds::write(self, out, holds),
        })
    }

    fn row(&self) -> usize {
        (self.width as usize * usize::from(self.channels)).max(1)
    }

    fn tga(&self, out: &mut impl Write) -> std::io::Result<()> {
        let side = |v: u32| u16::try_from(v).map_err(|_| std::io::ErrorKind::InvalidInput);
        let (w, h) = (side(self.width)?, side(self.height)?);
        let grey = self.channels == 1;
        let mut head = [0u8; 18];
        head[2] = if grey { 3 } else { 2 };
        head[12..14].copy_from_slice(&w.to_le_bytes());
        head[14..16].copy_from_slice(&h.to_le_bytes());
        head[16] = self.channels * 8;
        // The first row is the upper one; the bits of alpha.
        head[17] = 0x20 | if self.channels == 4 { 8 } else { 0 };
        out.write_all(&head)?;
        for band in self.data.chunks(self.row() * 64) {
            let mut bytes: Vec<u8> = band.iter().map(|v| byte(*v)).collect();
            if !grey {
                bytes
                    .chunks_mut(usize::from(self.channels))
                    .for_each(|p| p.swap(0, 2));
            }
            out.write_all(&bytes)?;
        }
        Ok(())
    }

    fn tiff(&self, out: &mut impl Write, deep: bool) -> std::io::Result<()> {
        const ROWS: usize = 64;
        let strips: Vec<Vec<u8>> = self
            .data
            .par_chunks(self.row() * ROWS)
            .map(|band| {
                let bytes: Vec<u8> = if deep {
                    band.iter().flat_map(|v| v.to_le_bytes()).collect()
                } else {
                    band.iter().map(|v| byte(*v)).collect()
                };
                zlib(&bytes)
            })
            .collect::<std::io::Result<_>>()?;
        let n = u32::from(self.channels);
        let count = strips.len() as u32;
        // Head, strips, lists of numbers, then the table that names them.
        let mut at = 8u32;
        let mut offsets = Vec::new();
        for strip in &strips {
            offsets.push(at);
            let len = u32::try_from(strip.len()).ok();
            let next = len.and_then(|l| at.checked_add(l)?.checked_add(1));
            at = next.ok_or(std::io::ErrorKind::FileTooLarge)? & !1;
        }
        let mut lists: Vec<u8> = Vec::new();
        let mut list = |values: &[u32], short: bool| {
            let place = at + lists.len() as u32;
            for v in values {
                if short {
                    lists.extend_from_slice(&(*v as u16).to_le_bytes());
                } else {
                    lists.extend_from_slice(&v.to_le_bytes());
                }
            }
            place
        };
        let depth = if deep { 16 } else { 8 };
        // Up to two short numbers and one long one stand in the table.
        let depths = if n == 1 {
            depth
        } else {
            list(&vec![depth; n as usize], true)
        };
        let sizes: Vec<u32> = strips.iter().map(|s| s.len() as u32).collect();
        let (places, sizes) = if count == 1 {
            (offsets[0], sizes[0])
        } else {
            (list(&offsets, false), list(&sizes, false))
        };
        let (short, long) = (3u16, 4u16);
        let mut tags = vec![
            (256u16, long, 1, self.width),
            (257, long, 1, self.height),
            (258, short, n, depths),
            // Deflate.
            (259, short, 1, 8),
            // Black is zero, or RGB.
            (262, short, 1, if n == 1 { 1 } else { 2 }),
            (273, long, count, places),
            (277, short, 1, n),
            (278, long, 1, ROWS as u32),
            (279, long, count, sizes),
            (284, short, 1, 1),
        ];
        if n == 4 {
            // Alpha that the colours were not multiplied by.
            tags.push((338, short, 1, 2));
        }
        out.write_all(b"II*\0")?;
        out.write_all(&(at + lists.len() as u32).to_le_bytes())?;
        for strip in &strips {
            out.write_all(strip)?;
            if strip.len() % 2 == 1 {
                out.write_all(&[0])?;
            }
        }
        out.write_all(&lists)?;
        out.write_all(&(tags.len() as u16).to_le_bytes())?;
        for (tag, kind, count, value) in tags {
            out.write_all(&tag.to_le_bytes())?;
            out.write_all(&kind.to_le_bytes())?;
            out.write_all(&u32::to_le_bytes(count))?;
            out.write_all(&value.to_le_bytes())?;
        }
        out.write_all(&[0; 4])
    }

    fn exr(&self, out: &mut impl Write, holds: Holds) -> std::io::Result<()> {
        const ROWS: usize = 16;
        // By their names in the order of letters.
        let channels: &[(&str, usize)] = match self.channels {
            1 => &[("Y", 0)],
            3 => &[("B", 2), ("G", 1), ("R", 0)],
            _ => &[("A", 3), ("B", 2), ("G", 1), ("R", 0)],
        };
        let mut head: Vec<u8> = vec![0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0];
        let mut tell = |name: &str, kind: &str, value: &[u8]| {
            for text in [name, kind] {
                head.extend_from_slice(text.as_bytes());
                head.push(0);
            }
            head.extend_from_slice(&(value.len() as u32).to_le_bytes());
            head.extend_from_slice(value);
        };
        let mut list = Vec::new();
        for (name, _) in channels {
            list.extend_from_slice(name.as_bytes());
            list.push(0);
            for v in [2u32, 0, 1, 1] {
                list.extend_from_slice(&v.to_le_bytes());
            }
        }
        list.push(0);
        let corner = [
            0,
            0,
            self.width.saturating_sub(1),
            self.height.saturating_sub(1),
        ];
        let window: Vec<u8> = corner.iter().flat_map(|v| v.to_le_bytes()).collect();
        tell("channels", "chlist", &list);
        // ZIP, sixteen rows at a time.
        tell("compression", "compression", &[3]);
        tell("dataWindow", "box2i", &window);
        tell("displayWindow", "box2i", &window);
        tell("lineOrder", "lineOrder", &[0]);
        tell("pixelAspectRatio", "float", &1f32.to_le_bytes());
        tell("screenWindowCenter", "v2f", &[0; 8]);
        tell("screenWindowWidth", "float", &1f32.to_le_bytes());
        head.push(0);
        let n = usize::from(self.channels).max(1);
        let light = holds == Holds::Color;
        let blocks: Vec<Vec<u8>> = self
            .data
            .par_chunks(self.row() * ROWS)
            .map(|band| {
                let mut raw = Vec::with_capacity(band.len() * 4);
                for row in band.chunks(self.row()) {
                    for (name, c) in channels {
                        for p in row.chunks(n) {
                            let v = f32::from(p[*c]) / 65535.0;
                            // The format holds light, not what screens take.
                            let v = if light && *name != "A" {
                                to_linear(v)
                            } else {
                                v
                            };
                            raw.extend_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                let packed = zlib(&foretold(&raw))?;
                // A block that did not get smaller is kept as it was.
                Ok(if packed.len() < raw.len() {
                    packed
                } else {
                    raw
                })
            })
            .collect::<std::io::Result<_>>()?;
        out.write_all(&head)?;
        let mut at = (head.len() + blocks.len() * 8) as u64;
        for block in &blocks {
            out.write_all(&at.to_le_bytes())?;
            at += 8 + block.len() as u64;
        }
        for (i, block) in blocks.iter().enumerate() {
            out.write_all(&((i * ROWS) as u32).to_le_bytes())?;
            out.write_all(&(block.len() as u32).to_le_bytes())?;
            out.write_all(block)?;
        }
        Ok(())
    }
}

/// The order of bytes that EXR packs: the even ones, the odd ones, and of
/// each only how it differs from the one before.
fn foretold(raw: &[u8]) -> Vec<u8> {
    let even = raw.iter().step_by(2);
    let mut out: Vec<u8> = even.chain(raw.iter().skip(1).step_by(2)).copied().collect();
    let mut last = 0;
    for (i, v) in out.iter_mut().enumerate() {
        let now = *v;
        if i > 0 {
            *v = now.wrapping_sub(last).wrapping_add(128);
        }
        last = now;
    }
    out
}
