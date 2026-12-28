// SPDX-License-Identifier: Apache-2.0

use std::time::Instant;

use crate::normals::{combined, flipped, guess, normalized};
use crate::pack::{Fill, channel, pack};
use crate::photo::{Settings, Slope, maps, normal, occlusion, seamless};
use crate::{Field, Image, unit};

/// Round hills that repeat.
fn hills(side: u32) -> Field {
    let turn = std::f32::consts::TAU / side as f32;
    Field::make(side, side, |x, y| {
        0.5 + 0.25 * ((x as f32 * turn * 2.0).sin() + (y as f32 * turn * 3.0).cos())
    })
}

/// A photo that does not repeat and is lit from one side.
fn photo(side: u32) -> Image {
    let mut image = Image::new(side, side, 3);
    for (i, v) in image.data.iter_mut().enumerate() {
        let (x, y) = (i as u32 / 3 % side, i as u32 / 3 / side);
        let noise = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 97;
        *v = unit(0.1 + 0.6 * x as f32 / side as f32 + noise as f32 / 500.0);
    }
    image
}

#[test]
fn a_blur_keeps_the_mean_and_smooths() {
    let mut dot = Field::make(64, 48, |_, _| 0.0);
    dot.data[48 * 32 + 5] = 1.0;
    for radius in [0.5, 2.0, 7.3, 500.0] {
        let soft = dot.blurred(radius);
        assert!((soft.mean() - dot.mean()).abs() < 1e-7, "{radius}");
        assert!(soft.data.iter().all(|v| *v >= -1e-7 && *v < 0.9));
    }
    // The width is what was asked for.
    let line = Field::make(256, 1, |x, _| f32::from(u8::from(x == 128)));
    let soft = line.blurred(6.0);
    let spread: f32 = (0..256)
        .map(|x| soft.data[x] * (x as f32 - 128.0).powi(2))
        .sum();
    assert!((spread.sqrt() - 6.0).abs() < 0.3, "{}", spread.sqrt());
}

#[test]
fn normals_lean_away_from_the_slope() {
    let hills = hills(256);
    for slope in Slope::ALL {
        let map = normal(&hills, slope, 1.0, 0.0, false);
        // At the left edge the hill rises to the right, so it looks left.
        assert!(map.pixel(0, 0)[0] < 32768 - 200, "{slope:?}");
        // Below the top at y = 0 it goes down, so it looks down: OpenGL is
        // below the middle there.
        assert!(map.pixel(32, 10)[1] < 32768 - 200);
        let other = normal(&hills, slope, 1.0, 0.0, true);
        assert!(other.pixel(32, 10)[1] > 32768 + 200);
        assert!(flipped(&map).pixel(32, 10)[1].abs_diff(other.pixel(32, 10)[1]) <= 1);
    }
}

#[test]
fn the_direction_of_green_is_recognized() {
    let map = normal(&hills(256), Slope::Sobel, 1.0, 0.0, false);
    let seen = guess(&map);
    // Hills that are a sum of two waves have no twist at all.
    assert!(seen.is_none_or(|g| g.sure < 0.9));
    let turn = std::f32::consts::TAU / 256.0;
    let bumps = Field::make(256, 256, |x, y| {
        (x as f32 * turn * 5.0).sin() * (y as f32 * turn * 4.0).sin() * 0.5 + 0.5
    });
    for flip_y in [false, true] {
        let map = normal(&bumps, Slope::Scharr, 1.0, 0.0, flip_y);
        let seen = guess(&map).unwrap();
        assert_eq!(seen.directx, flip_y);
        assert!(seen.sure > 0.9, "{seen:?}");
    }
    let mut flat = Image::new(64, 64, 3);
    for p in flat.data.chunks_mut(3) {
        p.copy_from_slice(&[32768, 32768, 65535]);
    }
    assert_eq!(guess(&flat), None);
    assert_eq!(guess(&Image::new(64, 64, 1)), None);
}

#[test]
fn a_flat_detail_changes_nothing() {
    let base = normal(&hills(128), Slope::Sobel, 1.0, 0.0, false);
    let mut flat = Image::new(4, 4, 3);
    for p in flat.data.chunks_mut(3) {
        p.copy_from_slice(&[32768, 32768, 65535]);
    }
    let same = combined(&base, &flat, 1.0, 3.0);
    let far = |a: &Image, b: &Image| {
        let pairs = a.data.iter().zip(&b.data);
        pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    };
    assert!(far(&base, &same) < 8, "{}", far(&base, &same));
    // On a flat map the detail is there as it is.
    let mut plain = base.clone();
    for p in plain.data.chunks_mut(3) {
        p.copy_from_slice(&[32768, 32768, 65535]);
    }
    assert!(far(&combined(&plain, &base, 1.0, 1.0), &base) < 8);
    let mut dull = base.clone();
    dull.data.iter_mut().for_each(|v| *v = *v / 2 + 16384);
    assert!(far(&normalized(&dull), &base) < 40);
}

#[test]
fn a_seamless_photo_has_no_step_at_its_edge() {
    let photo = photo(200);
    let step = |image: &Image| {
        let row = |y: u32| image.pixel(0, y)[0].abs_diff(image.pixel(199, y)[0]);
        (0..200).map(|y| u64::from(row(y))).sum::<u64>() / 200
    };
    let whole = seamless(&photo, 0.25);
    // What is left is the noise between any two pixels.
    let noise: u64 = (0..200)
        .map(|y| u64::from(photo.pixel(100, y)[0].abs_diff(photo.pixel(101, y)[0])))
        .sum::<u64>()
        / 200;
    assert!(step(&photo) > 30000, "{}", step(&photo));
    assert!(step(&whole) < noise * 3, "{} {noise}", step(&whole));
    // The middle stays as it was.
    assert_eq!(whole.pixel(100, 100), photo.pixel(100, 100));
}

#[test]
fn a_photo_gives_all_maps() {
    let how = Settings {
        seamless: true,
        metal_from: 0.5,
        ..Settings::default()
    };
    assert!(how.is_sound());
    let photo = photo(128);
    let made = maps(&photo, &how, &|| true).unwrap();
    for (map, channels) in [
        (&made.color, 3),
        (&made.height, 1),
        (&made.normal, 3),
        (&made.roughness, 1),
        (&made.metallic, 1),
        (&made.ao, 1),
    ] {
        assert_eq!((map.width, map.height, map.channels), (128, 128, channels));
    }
    assert_eq!(maps(&photo, &how, &|| false), None);
    // The light from one side is mostly gone.
    let sides = |image: &Image| {
        let bright = Field::brightness(image);
        let part = |from: u32| {
            (0..32)
                .map(|x| bright.at(i64::from(from + x), 64))
                .sum::<f32>()
        };
        (part(96) - part(0)).abs() / 32.0
    };
    let evened = crate::photo::evened(&photo, 1.0);
    assert!(sides(&evened) < sides(&photo) * 0.5);
    let bad = Settings {
        strength: f32::NAN,
        ..how
    };
    assert!(!bad.is_sound());
}

#[test]
fn hollows_lie_in_the_shade() {
    let hills = hills(256);
    let ao = occlusion(&hills, 1.0, 0.02);
    let (mut top, mut bottom) = ((0.0, 0.0), (1.0, 0.0));
    for (h, a) in hills.data.iter().zip(&ao.data) {
        if *h > top.0 {
            top = (*h, *a);
        }
        if *h < bottom.0 {
            bottom = (*h, *a);
        }
    }
    assert!(
        top.1 > 0.99 && bottom.1 < top.1 - 0.02,
        "{top:?} {bottom:?}"
    );
}

#[test]
fn packed_channels_come_back() {
    let grey = |seed: u32| Image {
        width: 16,
        height: 8,
        channels: 1,
        data: (0..128u32).map(|i| (i * seed % 65536) as u16).collect(),
    };
    let (a, b) = (grey(977), grey(3331));
    let from = |image, invert| Fill::From {
        image,
        channel: 0,
        invert,
    };
    let packed = pack(&[from(&a, false), from(&b, true), Fill::Value(1.0)]).unwrap();
    assert_eq!((packed.width, packed.channels), (16, 3));
    assert_eq!(channel(&packed, 0), a);
    assert!(
        channel(&packed, 1)
            .data
            .iter()
            .zip(&b.data)
            .all(|(x, y)| *x == 65535 - y)
    );
    assert!(channel(&packed, 2).data.iter().all(|v| *v == 65535));
    // A smaller map is brought to the size of the others.
    let small = Image {
        width: 1,
        height: 1,
        channels: 1,
        data: vec![1234],
    };
    let packed = pack(&[
        from(&a, false),
        from(&small, false),
        Fill::Value(0.0),
        from(&b, false),
    ]);
    assert!(
        channel(&packed.unwrap(), 1)
            .data
            .iter()
            .all(|v| v.abs_diff(1234) <= 1)
    );
    assert!(pack(&[Fill::Value(0.0)]).is_err());
}

/// The goals of MY-70 for 4K: a normal map below 1 s, packing below 0.5 s.
#[test]
#[ignore = "a measurement, for a release build"]
fn speed_4k() {
    let photo = photo(4096);
    let time = |what: &str, run: &dyn Fn()| {
        run();
        let start = Instant::now();
        run();
        println!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
    };
    let bright = Field::brightness(&photo);
    time("normal", &|| {
        normal(&bright, Slope::Sobel, 1.0, 1.0, false);
    });
    time("all maps", &|| {
        maps(&photo, &Settings::default(), &|| true);
    });
    let grey = bright.image();
    let from = Fill::From {
        image: &grey,
        channel: 0,
        invert: false,
    };
    time("pack", &|| {
        pack(&[from; 3]).unwrap();
    });
}
