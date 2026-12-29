// SPDX-License-Identifier: Apache-2.0

//! The files are read by the libraries of others.

use super::*;

/// A soft picture with a hard edge, as maps are.
fn picture(width: u32, height: u32, channels: u8) -> Image {
    let mut image = Image::new(width, height, channels);
    let n = usize::from(channels);
    for (i, p) in image.data.chunks_mut(n).enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let edge = if x > width / 2 { 0.3 } else { 0.0 };
        let all = [0.2 + u * 0.4 + edge, 0.8 - v * 0.6, 0.5, 1.0 - u * 0.5];
        for (to, v) in p.iter_mut().zip(all) {
            *to = unit(v);
        }
    }
    image
}

fn written(image: &Image, kind: File, holds: Holds, deep: bool) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    image.write(&path, kind, holds, deep).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    std::fs::read(path).unwrap()
}

#[test]
fn tga_reads_back() {
    for channels in [1, 3, 4] {
        let image = picture(37, 21, channels);
        let read = Image::parse(&written(&image, File::Tga, Holds::Data, false), true).unwrap();
        assert_eq!((read.width, read.height), (37, 21));
        assert_eq!(read.channels, channels);
        let far = image
            .data
            .iter()
            .zip(&read.data)
            .map(|(a, b)| a.abs_diff(*b));
        assert!(far.max().unwrap() <= 129);
    }
}

#[test]
fn tiff_reads_back() {
    use tiff::decoder::{Decoder, DecodingResult};
    // One strip, and several.
    for (channels, height) in [(1, 21), (3, 21), (4, 150), (1, 150)] {
        for deep in [false, true] {
            let image = picture(37, height, channels);
            let bytes = written(&image, File::Tiff, Holds::Data, deep);
            let mut decoder = Decoder::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(decoder.dimensions().unwrap(), (37, height));
            match decoder.read_image().unwrap() {
                DecodingResult::U16(data) => assert!(deep && data == image.data),
                DecodingResult::U8(data) => {
                    let own: Vec<u8> = image.data.iter().map(|v| write::byte(*v)).collect();
                    assert!(!deep && data == own);
                }
                _ => unreachable!("another kind of numbers"),
            }
        }
    }
}

#[test]
fn exr_holds_light_in_32_bits() {
    use exr::prelude::*;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.exr");
    for holds in [Holds::Color, Holds::Normal] {
        let image = picture(37, 50, 4);
        image.write(&path, File::Exr, holds, false).unwrap();
        let read = read_first_rgba_layer_from_file(
            &path,
            |size, _| vec![[0f32; 4]; size.area()],
            |to: &mut Vec<[f32; 4]>, at, (r, g, b, a): (f32, f32, f32, f32)| {
                to[at.y() * 37 + at.x()] = [r, g, b, a];
            },
        )
        .unwrap();
        for (p, own) in read
            .layer_data
            .channel_data
            .pixels
            .iter()
            .zip(image.data.chunks(4))
        {
            for c in 0..4 {
                let own = f32::from(own[c]) / 65535.0;
                let light = holds == Holds::Color && c < 3;
                let own = if light { to_linear(own) } else { own };
                assert_eq!(p[c], own);
            }
        }
    }
    let grey = picture(20, 5, 1);
    grey.write(&path, File::Exr, Holds::Data, false).unwrap();
    let read = read_first_flat_layer_from_file(&path).unwrap();
    assert_eq!(read.layer_data.channel_data.list.len(), 1);
}

type Decode = fn(&[u8], &mut [u8]);

/// The mean error of the first level, in steps of 8 bits.
fn far(image: &Image, bytes: &[u8], size: usize, n: usize, decode: Decode) -> f32 {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut sum = 0.0;
    for (i, block) in bytes[148..].chunks(size).take(w / 4 * h / 4).enumerate() {
        let mut out = vec![0u8; 16 * n];
        decode(block, &mut out);
        for (k, p) in out.chunks(n).enumerate() {
            let (x, y) = (i % (w / 4) * 4 + k % 4, i / (w / 4) * 4 + k / 4);
            let own = image.pixel(x as u32, y as u32);
            for (a, b) in p.iter().zip(own) {
                sum += (f32::from(*a) - f32::from(write::byte(*b))).powi(2);
            }
        }
    }
    (sum / (w * h * n) as f32).sqrt()
}

#[test]
fn dds_blocks_are_near_the_image() {
    let chain = |side: usize, block: usize| {
        let sides = std::iter::successors(Some(side), |s| (*s > 1).then_some(s / 2));
        sides.map(|s| s.div_ceil(4).pow(2) * block).sum::<usize>()
    };
    let image = picture(64, 64, 4);
    let bytes = written(&image, File::Dds, Holds::Color, false);
    assert_eq!(bytes.len(), 148 + chain(64, 16));
    assert_eq!(bytes[128], 99);
    let bc7 = far(&image, &bytes, 16, 4, |b, o| bcdec_rs::bc7(b, o, 16));
    assert!(bc7 < 1.5, "{bc7}");
    let image = picture(64, 64, 3);
    let bytes = written(&image, File::Dds, Holds::Normal, false);
    assert_eq!(bytes[128], 83);
    let bc5 = far(&image, &bytes, 16, 2, |b, o| bcdec_rs::bc5(b, o, 8, false));
    assert!(bc5 < 1.5, "{bc5}");
    let image = picture(64, 64, 1);
    let bytes = written(&image, File::Dds, Holds::Data, false);
    assert_eq!((bytes[128], bytes.len()), (80, 148 + chain(64, 8)));
    let bc4 = far(&image, &bytes, 8, 1, |b, o| bcdec_rs::bc4(b, o, 4, false));
    assert!(bc4 < 1.5, "{bc4}");
}

/// Blocks of noise are hard; still they must be the same block.
#[test]
fn hard_blocks_stay_themselves() {
    let mut seed = 7u32;
    let mut image = Image::new(64, 64, 4);
    for v in &mut image.data {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = (seed >> 16) as u16;
    }
    let bytes = written(&image, File::Dds, Holds::Data, false);
    let noise = far(&image, &bytes, 16, 4, |b, o| bcdec_rs::bc7(b, o, 16));
    // The mean colour alone would be 74 away.
    assert!(noise < 66.0, "{noise}");
}

#[test]
#[ignore = "a measurement"]
fn write_times() {
    let image = picture(4096, 4096, 4);
    for kind in File::ALL {
        let start = std::time::Instant::now();
        let bytes = written(&image, kind, Holds::Color, true);
        let mb = bytes.len() as f32 / 1e6;
        println!("{kind:?}: {:?}, {mb:.1} MB", start.elapsed());
    }
}
