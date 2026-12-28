// SPDX-License-Identifier: Apache-2.0
//! Larger textures and clean maps with the real libraries, in a process of
//! their own: `ai <folder of the components> [fast]`.

use std::path::PathBuf;
use std::time::Instant;

use peltit_ai::{Ai, Enlarge, Holds, Quality};
use peltit_texture::Image;

fn noise(x: u32) -> f32 {
    let x = x.wrapping_mul(0x9e37_79b9) ^ (x >> 15);
    let x = x.wrapping_mul(0x85eb_ca6b);
    ((x ^ (x >> 13)) & 0xffff) as f32 / 65535.0
}

/// Soft waves; `grain` adds what a bake with few rays has.
fn picture(side: u32, channels: u8, grain: f32) -> Image {
    let mut image = Image::new(side, side, channels);
    let step = usize::from(channels);
    for (i, pixel) in image.data.chunks_exact_mut(step).enumerate() {
        let (x, y) = ((i as u32 % side) as f32, (i as u32 / side) as f32);
        for (c, value) in pixel.iter_mut().enumerate() {
            let wave = ((x / (17.0 + c as f32)).sin() * (y / 23.0).cos() + 1.0) * 0.5;
            let grain = (noise((i * step + c) as u32) - 0.5) * grain;
            *value = peltit_texture::unit((wave * 0.8 + 0.1 + grain).clamp(0.0, 1.0));
        }
    }
    image
}

/// The mean difference in parts of a hundred.
fn apart(a: &Image, b: &Image) -> f32 {
    let sum: f64 = (a.data.iter().zip(&b.data))
        .map(|(a, b)| f64::from(a.abs_diff(*b)))
        .sum();
    (sum / a.data.len() as f64 / 655.35) as f32
}

fn smaller(image: &Image, times: u32) -> Image {
    let mut out = Image::new(image.width / times, image.height / times, image.channels);
    let step = usize::from(image.channels);
    for (i, pixel) in out.data.chunks_exact_mut(step).enumerate() {
        let (x, y) = (
            i as u32 % (image.width / times),
            i as u32 / (image.width / times),
        );
        for (c, value) in pixel.iter_mut().enumerate() {
            let mut sum = 0;
            for at in 0..times * times {
                let near = image.pixel(x * times + at % times, y * times + at / times);
                sum += u32::from(near[c]);
            }
            *value = (sum / (times * times)) as u16;
        }
    }
    out
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().unwrap_or_default();
    if first == peltit_worker::ARGUMENT {
        let _ = peltit_worker::run();
        return;
    }
    let ai = Ai::new(PathBuf::from(first));
    let quality = match args.next() {
        Some(_) => Quality::Fast,
        None => Quality::Fine,
    };
    for (side, times, channels, cpu) in [
        (256, 2, 3, false),
        (256, 4, 1, false),
        (512, 2, 3, false),
        (2048, 2, 3, false),
        (128, 2, 3, true),
    ] {
        if side > 512 && quality == Quality::Fine {
            continue;
        }
        let image = picture(side, channels, 0.0);
        let how = Enlarge {
            times,
            quality,
            holds: Holds::Values,
            wraps: false,
            cpu,
        };
        let start = Instant::now();
        match ai.enlarge(&image, how, &|_| true) {
            Ok(big) => println!(
                "{quality:?} {side} x{times} channels {channels} cpu {cpu}: {:.2} s, {} wide, back to small differs by {:.2}%",
                start.elapsed().as_secs_f32(),
                big.width,
                apart(&smaller(&big, times), &image)
            ),
            Err(e) => println!("{quality:?} {side} x{times} cpu {cpu}: {e}"),
        }
    }
    for (side, channels, cpu) in [
        (1024, 1, false),
        (4096, 1, false),
        (4096, 1, true),
        (512, 3, false),
    ] {
        let (clean, rough) = (picture(side, channels, 0.0), picture(side, channels, 0.2));
        let start = Instant::now();
        match ai.denoise(&rough, cpu, &|| true) {
            Ok(done) => println!(
                "denoise {side} channels {channels} cpu {cpu}: {:.2} s, error {:.2}% -> {:.2}%",
                start.elapsed().as_secs_f32(),
                apart(&rough, &clean),
                apart(&done, &clean)
            ),
            Err(e) => println!("denoise {side} cpu {cpu}: {e}"),
        }
    }
}
