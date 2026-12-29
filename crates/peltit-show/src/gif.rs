// SPDX-License-Identifier: Apache-2.0

//! A GIF has 256 colours. All frames share them, so nothing flickers, and
//! only what has changed is written again.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, EncodingError, Frame, Repeat};
use rayon::prelude::*;

use crate::stage::bayer;
use crate::{Error, Next, Picture, Shot, ShowBack, Stage};

/// The last colour means "as before", or nothing at all.
const NOTHING: u8 = 255;
/// Frames that the colours are chosen from.
const SAMPLES: u32 = 8;
/// Pixels of each of them.
const PIXELS: usize = 60_000;
/// Bits of a channel in the table of colours.
const BITS: usize = 6;

struct Colours {
    list: Vec<u8>,
    /// The nearest colour for every one, coarsely.
    nearest: Vec<u8>,
}

impl Colours {
    fn new(samples: &[u8]) -> Self {
        let net = NeuQuant::new(3, usize::from(NOTHING), samples);
        let mut list = net.color_map_rgb();
        list.resize(256 * 3, 0);
        let side = 1usize << BITS;
        let middle = |i: usize| ((i * 255) as f32 / (side - 1) as f32) as i32;
        let known = &list.as_chunks::<3>().0[..usize::from(NOTHING)];
        let nearest = (0..side * side * side).into_par_iter().map(|i| {
            let c = [i >> (2 * BITS), i >> BITS & (side - 1), i & (side - 1)].map(middle);
            let far = |k: &[u8; 3]| {
                // The eye tells greens best.
                let by = [3, 6, 2];
                (0..3)
                    .map(|j| by[j] * (i32::from(k[j]) - c[j]).pow(2))
                    .sum::<i32>()
            };
            let best = known.iter().enumerate().min_by_key(|(_, k)| far(k));
            best.map_or(0, |b| b.0 as u8)
        });
        Self {
            nearest: nearest.collect(),
            list,
        }
    }

    fn of(&self, picture: &Picture) -> Vec<u8> {
        let width = picture.width as usize;
        let mut out = vec![NOTHING; width * picture.height as usize];
        let rows = out
            .par_chunks_mut(width)
            .zip(picture.pixels.par_chunks(width * 4));
        rows.enumerate().for_each(|(y, (to, from))| {
            for (x, (to, p)) in to.iter_mut().zip(from.as_chunks::<4>().0).enumerate() {
                if p[3] < 128 {
                    continue;
                }
                // The pattern stands still, so it does not swarm.
                let nudge = ((bayer(x, y) - 0.5) * 5.0) as i32;
                let cell = |v: u8| ((i32::from(v) + nudge).clamp(0, 255) as usize) >> (8 - BITS);
                let at = cell(p[0]) << (2 * BITS) | cell(p[1]) << BITS | cell(p[2]);
                *to = self.nearest[at];
            }
        });
        out
    }
}

/// The part of the frame that is not as before, by its corner and size.
fn changed(old: &[u8], new: &[u8], width: usize) -> Option<[usize; 4]> {
    let rows = || old.chunks(width).zip(new.chunks(width)).enumerate();
    let top = rows().find(|(_, (a, b))| a != b)?.0;
    let bottom = rows()
        .filter(|(_, (a, b))| a != b)
        .map(|r| r.0)
        .next_back()?;
    let (mut left, mut right) = (width, 0);
    for (_, (a, b)) in rows().skip(top).take(bottom - top + 1) {
        let differ = |x: &usize| a[*x] != b[*x];
        if let Some(x) = (0..left).find(differ) {
            left = x;
        }
        if let Some(x) = (right..width).rev().find(differ) {
            right = x;
        }
    }
    Some([left, top, right - left + 1, bottom - top + 1])
}

fn failed(e: EncodingError) -> Error {
    match e {
        EncodingError::Io(e) => Error::File(e),
        e => Error::Film(e.to_string()),
    }
}

pub fn write(file: &Path, shot: &Shot, stage: &mut Stage, next: &Next<'_>) -> Result<(), Error> {
    let how = shot.how;
    let frames = shot.frames();
    let mut samples = Vec::new();
    for i in 0..SAMPLES.min(frames) {
        let picture = stage.frame(shot, i * frames / SAMPLES.min(frames))?;
        let pixels = picture.pixels.as_chunks::<4>().0;
        let step = pixels.len().div_ceil(PIXELS) | 1;
        let seen = pixels.iter().step_by(step).filter(|p| p[3] >= 128);
        samples.extend(seen.flat_map(|p| [p[0], p[1], p[2], 255]));
    }
    // It wants more than a few to learn from.
    if samples.len() < 4096 {
        let least: Vec<u8> = samples
            .iter()
            .copied()
            .chain([128, 128, 128, 255])
            .collect();
        samples = least
            .iter()
            .copied()
            .cycle()
            .take(least.len() * 1024)
            .collect();
    }
    let colours = Colours::new(&samples);
    let (width, height) = (how.width as usize, how.height as usize);
    let out = BufWriter::new(File::create(file)?);
    let size = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    let mut out = Encoder::new(out, size(width), size(height), &colours.list).map_err(failed)?;
    out.set_repeat(Repeat::Infinite).map_err(failed)?;
    let clear = how.back == ShowBack::Clear;
    let delay = (100 / how.rate.max(1)) as u16;
    let mut last: Option<Vec<u8>> = None;
    for number in 0..frames {
        let now = colours.of(&next(stage, number)?);
        let mut frame = Frame {
            delay,
            transparent: Some(NOTHING),
            width: size(width),
            height: size(height),
            ..Frame::default()
        };
        let old = last.as_deref().filter(|_| !clear);
        if clear {
            // Else the last frame would shine through the holes of this one.
            frame.dispose = DisposalMethod::Background;
            frame.buffer = Cow::Borrowed(&now);
        } else if let Some(old) = old {
            // A frame has to be there even if nothing has moved.
            let [x, y, w, h] = changed(old, &now, width).unwrap_or([0, 0, 1, 1]);
            (frame.left, frame.top) = (size(x), size(y));
            (frame.width, frame.height) = (size(w), size(h));
            let rows = (y..y + h).flat_map(|y| y * width + x..y * width + x + w);
            let keep = |i: usize| if old[i] == now[i] { NOTHING } else { now[i] };
            frame.buffer = Cow::Owned(rows.map(keep).collect());
        } else {
            frame.buffer = Cow::Borrowed(&now);
        }
        out.write_frame(&frame).map_err(failed)?;
        drop(frame);
        last = Some(now);
    }
    out.into_inner().map_err(failed)?.flush()?;
    Ok(())
}
