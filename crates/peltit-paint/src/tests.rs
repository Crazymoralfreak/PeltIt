// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use glam::{Vec2, Vec3};
use peltit_mesh::{Part, Scene};
use peltit_texture::Image;

use super::*;

/// Two squares of a metre side by side in space, far apart on the map, and
/// a third that hangs behind the first.
fn boards() -> Scene {
    let quad = |x: f32, z: f32| {
        [
            Vec3::new(x, 0.0, z),
            Vec3::new(x + 1.0, 0.0, z),
            Vec3::new(x + 1.0, 1.0, z),
            Vec3::new(x, 1.0, z),
        ]
    };
    let mut points = quad(0.0, 0.0).to_vec();
    points.extend(quad(1.0, 0.0));
    points.extend(quad(0.0, -0.01));
    let uv = |x: f32, y: f32| {
        let at = |u: f32, v: f32| Vec2::new(x + u * 0.4, y + (1.0 - v) * 0.4);
        let (a, b, c, d) = (at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0));
        [[a, b, c], [a, c, d]]
    };
    let mut uvs = uv(0.05, 0.05).to_vec();
    uvs.extend(uv(0.55, 0.55));
    uvs.extend(uv(0.55, 0.05));
    let part = Part {
        points,
        // The last one looks the other way.
        triangles: vec![
            [0, 1, 2],
            [0, 2, 3],
            [4, 5, 6],
            [4, 6, 7],
            [8, 10, 9],
            [8, 11, 10],
        ],
        uvs: {
            let swap = |[a, b, c]: [Vec2; 3]| [a, c, b];
            uvs[4] = swap(uvs[4]);
            uvs[5] = swap(uvs[5]);
            uvs
        },
        materials: vec![0, 0, 1, 1, 0, 0],
        ..Part::default()
    };
    Scene {
        parts: vec![part],
        ..Scene::default()
    }
}

fn line(from: Vec3, to: Vec3, steps: usize) -> Vec<Point> {
    let at = |i| Point::new(from.lerp(to, i as f32 / steps as f32), Vec3::Z);
    (0..=steps).map(at).collect()
}

fn stroke(paths: Vec<Vec<Point>>) -> Mark {
    let brush = Brush {
        radius: 0.1,
        hard: 0.9,
        ..Brush::default()
    };
    Mark {
        what: What::Stroke {
            brush,
            paths,
            up: Vec3::Y,
            curve: None,
        },
        erase: false,
        ink: Ink::default(),
        seed: 3,
    }
}

fn frame(size: u32) -> Arc<Frame> {
    Arc::new(Frame::new(Arc::new(Body::new(&boards())), 0, size, 8))
}

fn mask(e: &Easel, x: usize, y: usize) -> f32 {
    e.now().at(x, y).map_or(0.0, |p| {
        f32::from(p[0]) / 65535.0 * f32::from(p[1]) / 65535.0
    })
}

const GO: &dyn Fn() -> bool = &|| true;

#[test]
fn a_stroke_crosses_seams_and_not_walls() {
    let mut e = Easel::new(frame(256), false);
    // Along the middle of both boards.
    let marks = Marks::default().with(stroke(vec![line(
        Vec3::new(0.2, 0.5, 0.0),
        Vec3::new(1.8, 0.5, 0.0),
        8,
    )]));
    assert!(!e.go_to(&marks, GO).unwrap().is_empty());
    let px = |u: f32, v: f32| ((u * 256.0) as usize, (v * 256.0) as usize);
    let (x, y) = px(0.35, 0.25);
    assert_eq!(mask(&e, x, y), 1.0);
    let (x, y) = px(0.75, 0.75);
    assert_eq!(mask(&e, x, y), 1.0);
    // Above the stroke there is nothing, nor on the wall behind.
    let (x, y) = px(0.35, 0.12);
    assert_eq!(mask(&e, x, y), 0.0);
    let (x, y) = px(0.75, 0.25);
    assert_eq!(mask(&e, x, y), 0.0);
    // Beyond the edge of the island it goes on, for a while.
    let (x, y) = px(0.45, 0.25);
    assert_eq!(mask(&e, x + 5, y), 1.0);
    assert_eq!(mask(&e, x + 14, y), 0.0);
}

#[test]
fn a_growing_stroke_is_the_same_as_a_whole_one() {
    for tip in [Tip::Round, Tip::Bristle] {
        let mut mark = stroke(vec![line(
            Vec3::new(0.1, 0.2, 0.0),
            Vec3::new(1.7, 0.8, 0.0),
            40,
        )]);
        let What::Stroke { brush, paths, .. } = &mut mark.what else {
            unreachable!()
        };
        *brush = Brush {
            tip,
            follow: true,
            scatter: 0.4,
            vary_size: 0.5,
            vary_angle: 0.3,
            hard: 0.3,
            ..brush.clone()
        };
        let points = paths[0].clone();
        let mut whole = Easel::new(frame(256), false);
        whole
            .go_to(&Marks::default().with(mark.clone()), GO)
            .unwrap();
        let mut grown = Easel::new(Arc::clone(&whole.frame), false);
        let mut empty = mark.clone();
        let What::Stroke { paths, .. } = &mut empty.what else {
            unreachable!()
        };
        paths.clear();
        let mut open = grown.open(empty).unwrap();
        for few in points.chunks(3) {
            grown.grow(&mut open, &[few.to_vec()], false);
        }
        grown.grow(&mut open, &[], true);
        grown.close(Arc::new(mark));
        for y in 0..256 {
            for x in 0..256 {
                assert_eq!(
                    whole
                        .now()
                        .at(x, y)
                        .map(|p| p.to_vec())
                        .unwrap_or(vec![0; 2]),
                    grown
                        .now()
                        .at(x, y)
                        .map(|p| p.to_vec())
                        .unwrap_or(vec![0; 2]),
                    "{x} {y}"
                );
            }
        }
    }
}

#[test]
fn marks_are_taken_back_and_the_rubber_works() {
    let mut e = Easel::new(frame(128), true);
    let mut red = stroke(vec![line(
        Vec3::new(0.2, 0.5, 0.0),
        Vec3::new(0.8, 0.5, 0.0),
        4,
    )]);
    red.ink = Ink {
        color: Some([1.0, 0.0, 0.0]),
        rough: Some(0.25),
        ..Ink::default()
    };
    let mut away = stroke(vec![line(
        Vec3::new(0.5, 0.5, 0.0),
        Vec3::new(0.51, 0.5, 0.0),
        1,
    )]);
    away.erase = true;
    let one = Marks::default().with(red);
    let two = one.with(away);
    e.go_to(&two, GO).unwrap();
    let middle = (32, 32);
    let at = |e: &Easel, (x, y): (usize, usize)| e.now().at(x, y).unwrap().to_vec();
    assert_eq!(at(&e, middle)[3], 0);
    let left = at(&e, (18, 32));
    assert_eq!(
        (left[0], left[1], left[3], left[4], left[7]),
        (65535, 0, 65535, 16384, 0)
    );
    assert!(!e.go_to(&one, GO).unwrap().is_empty());
    assert_eq!(at(&e, middle)[3], 65535);
    assert!(e.go_to(&one, GO).unwrap().is_empty());
    e.go_to(&Marks::default(), GO).unwrap();
    assert!(e.now().is_empty());
    // Many marks, then back to the middle of them.
    let mut many = Marks::default();
    for _ in 0..60 {
        many = many.with((*one.0[0]).clone());
    }
    e.go_to(&many, GO).unwrap();
    e.go_to(&Marks(Arc::new(many.0[..31].to_vec())), GO)
        .unwrap();
    assert_eq!(at(&e, middle)[3], 65535);
}

#[test]
fn a_filling_keeps_to_its_island() {
    let fill = |spread| {
        let what = What::Fill {
            spread,
            at: Vec3::new(0.5, 0.4, 0.0),
            normal: Vec3::Z,
        };
        let mut e = Easel::new(frame(128), false);
        e.go_to(
            &Marks::default().with(Mark {
                what,
                erase: false,
                ink: Ink::default(),
                seed: 0,
            }),
            GO,
        )
        .unwrap();
        [(32, 32), (96, 96), (96, 32)].map(|(x, y)| mask(&e, x, y) > 0.5)
    };
    assert_eq!(fill(Spread::Island), [true, false, false]);
    assert_eq!(fill(Spread::Material), [true, false, true]);
    assert_eq!(fill(Spread::All), [true; 3]);
}

#[test]
fn curves_drops_and_mirrors_stay_on_the_surface() {
    let body = Body::new(&boards());
    let on = |p: &Point| (p.at().z).abs() < 1e-5 || (p.at().z + 0.01).abs() < 1e-5;
    let mut curve = Curve::default();
    for at in [
        Vec3::new(0.1, 0.1, 0.0),
        Vec3::new(0.6, 0.8, 0.0),
        Vec3::new(1.8, 0.3, 0.0),
    ] {
        curve.add(&body.nearest(at, 0.1).unwrap());
    }
    let path = curve.path(&body, 0.05);
    assert!(path.len() > 20 && path.iter().all(on));
    let end = path.last().unwrap().at();
    assert!(end.distance(Vec3::new(1.8, 0.3, 0.0)) < 1e-4);
    let from = Point::new(Vec3::new(0.5, 0.9, 0.0), Vec3::Z);
    let drop = drip(&body, &from, 0.02, 0.5, 0.3, 9);
    let low = drop.last().unwrap().at().y;
    assert!((0.38..0.6).contains(&low) && drop.iter().all(on), "{low}");
    let how = Spray {
        dust: false,
        count: 30,
        reach: 0.2,
        fall: 0.7,
        trail: 0.1,
        cling: true,
    };
    let all = spray(&body, &from, 0.05, &how, 4);
    assert!(all.len() > 20 && all.iter().flatten().all(on));
    let mirror = Symmetry {
        on: [true, false, false],
        middle: Vec3::new(1.0, 0.0, 0.0),
    };
    let both = mirror.mirrored(std::slice::from_ref(&drop));
    assert_eq!(both.len(), 2);
    assert!((both[1][0].at() - Vec3::new(1.5, 0.9, 0.0)).length() < 1e-5);
}

#[test]
fn a_picture_from_three_sides_does_not_know_the_uv() {
    // A stripe across the height, seen on both boards at the same height.
    let mut image = Image::new(128, 128, 1);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = if i / 128 < 64 { 65535 } else { 0 };
    }
    let frame = frame(128);
    let places = frame.places(&[]);
    let lay = Lay {
        way: Way::Sides,
        size: 0.5,
        ..Lay::default()
    };
    let out = lay.wrap(&image, false, Some(&places));
    let at = |u: f32, v: f32| out.pixel((u * 128.0) as u32, (v * 128.0) as u32)[0];
    for v in [0.1, 0.17, 0.24, 0.3, 0.37] {
        assert_eq!(at(0.2, v) > 32768, at(0.7, v + 0.5) > 32768, "{v}");
    }
    // Half a turn changes light and dark.
    let half = Lay {
        turn: std::f32::consts::PI,
        ..lay
    }
    .wrap(&image, false, Some(&places));
    let there = |i: &Image| i.pixel(30, 20)[0] > 32768;
    assert_ne!(there(&out), there(&half));
    // A flat normal stays flat, from every side and turned.
    let mut flat = Image::new(128, 128, 3);
    flat.data
        .chunks_mut(3)
        .for_each(|p| p.copy_from_slice(&[32768, 32768, 65535]));
    let turned = Lay {
        turn: 0.7,
        loose: true,
        ..lay
    }
    .wrap(&flat, true, Some(&places));
    let p = turned.pixel(30, 20);
    assert!(p[0].abs_diff(32768) < 40 && p[1].abs_diff(32768) < 40 && p[2] > 65500);
    // Mixed with itself, a grey picture keeps its brightness.
    let mut grey = image.clone();
    grey.data.fill(30000);
    let mixed = Lay {
        loose: true,
        ..Lay::default()
    }
    .wrap(&grey, false, None);
    assert!(mixed.data.iter().all(|v| v.abs_diff(30000) < 3));
}

#[test]
fn every_brush_draws() {
    let path: Vec<(Vec2, f32)> = (0..20)
        .map(|i| (Vec2::new(10.0 + i as f32 * 9.0, 30.0), 1.0))
        .collect();
    for tip in Tip::ALL {
        let brush = Brush {
            tip: tip.clone(),
            follow: true,
            ..Brush::default()
        };
        let out = stroke_picture(&brush, &path, 18.0, (200, 60));
        let sum: u64 = out.iter().map(|v| u64::from(*v)).sum();
        assert!(sum > 40_000, "{tip:?}: {sum}");
        assert_eq!(out[0], 0);
    }
    let mut image = Image::new(20, 10, 1);
    image.data.fill(65535);
    assert!(Tip::from_image(&image).is_sound());
}

#[test]
fn a_set_of_brushes_survives_the_file_and_a_bad_one_is_refused() {
    let mut image = Image::new(20, 10, 1);
    image.data.fill(65535);
    let brushes = [Tip::Sponge, Tip::from_image(&image)].map(|tip| Preset {
        name: format!("{:.8}", format!("{tip:?}")),
        brush: Brush {
            tip,
            ..Brush::default()
        },
        press: Press {
            turn: true,
            ..Press::default()
        },
    });
    let mut kit = Kit {
        name: "Мои".into(),
        brushes: brushes.to_vec(),
    };
    assert_eq!(Kit::read(&kit.to_text()), Some(kit.clone()));
    kit.brushes[0].brush.radius = -1.0;
    assert_eq!(Kit::read(&kit.to_text()), None);
    for bad in [
        "",
        "{}",
        "[]",
        r#"{"name":"a","brushes":[{"name":"b","brush":{"tip":{"picture":"AAAA"}}}]}"#,
    ] {
        assert_eq!(Kit::read(bad), None, "{bad}");
    }
    let press = Press::default();
    assert!((press.of(0.0).0 - 0.1).abs() < 1e-6 && press.of(1.0) == (1.0, 1.0, 0.0));
}

/// A ball of a metre with a map by its angles.
fn globe() -> Scene {
    const N: usize = 48;
    let mut part = Part::default();
    for j in 0..=N {
        for i in 0..=2 * N {
            let (a, b) = (i as f32 / N as f32, j as f32 / N as f32);
            let (a, b) = (a * std::f32::consts::PI, b * std::f32::consts::PI);
            part.points
                .push(Vec3::new(b.sin() * a.cos(), b.cos(), -b.sin() * a.sin()));
        }
    }
    for j in 0..N {
        for i in 0..2 * N {
            let at = |i: usize, j: usize| (j * (2 * N + 1) + i) as u32;
            let uv = |i: usize, j: usize| {
                Vec2::new(i as f32 / N as f32 / 2.0, j as f32 / N as f32) * 0.96 + 0.02
            };
            for t in [
                [(i, j), (i, j + 1), (i + 1, j + 1)],
                [(i, j), (i + 1, j + 1), (i + 1, j)],
            ] {
                part.triangles.push(t.map(|(i, j)| at(i, j)));
                part.uvs.push(t.map(|(i, j)| uv(i, j)));
                part.normals
                    .push(t.map(|(i, j)| part.points[at(i, j) as usize]));
            }
        }
    }
    Scene {
        parts: vec![part],
        ..Scene::default()
    }
}

fn png(image: &Image) -> Arc<Vec<u8>> {
    let file = tempfile::NamedTempFile::new().unwrap();
    image.write_png(file.path(), false).unwrap();
    Arc::new(std::fs::read(file.path()).unwrap())
}

/// Takes a picture of colours that hang on the place only.
fn taken(body: &Body, yaw: f32, pitch: f32, side: usize, of: impl Fn(Vec3) -> [f32; 3]) -> Shot {
    let eye = Eye::around(body, yaw, pitch);
    let view = body.view(&eye, side);
    let mut image = Image::new(side as u32, side as u32, 3);
    for (to, spot) in image.data.chunks_mut(3).zip(&view.spots) {
        let c = spot.map_or([1.0, 0.0, 1.0], |s| of(s.at));
        to.copy_from_slice(&c.map(peltit_texture::unit));
    }
    Shot {
        eye,
        trust: 1.0,
        picture: png(&image),
    }
}

fn shade(p: Vec3) -> [f32; 3] {
    (p * 0.4 + 0.5).to_array()
}

fn around(body: &Body, side: usize) -> Vec<Shot> {
    let quarter = std::f32::consts::FRAC_PI_2;
    let sides = (0..4).map(|i| (i as f32 * quarter, 0.0));
    let all = sides.chain([(0.0, quarter), (0.0, -quarter)]);
    all.map(|(yaw, pitch)| taken(body, yaw, pitch, side, shade))
        .collect()
}

fn shots(list: Vec<Shot>, fill: bool) -> Marks {
    Marks::default().with(Mark {
        what: What::Shots(Shots {
            list,
            fill,
            doubt: false,
        }),
        erase: false,
        ink: Ink::default(),
        seed: 0,
    })
}

#[test]
fn pictures_from_all_sides_come_back_to_their_places() {
    let body = Arc::new(Body::new(&globe()));
    let list = around(&body, 512);
    let cast = Cast::new(&body, &list, false);
    let (unseen, apart) = cast.doubts(&body);
    assert!(unseen < 0.001 && apart < 0.001, "{unseen} {apart}");
    let frame = Arc::new(Frame::new(Arc::clone(&body), 0, 512, 4));
    let mut easel = Easel::new(Arc::clone(&frame), true);
    let marks = shots(list, false);
    assert!(marks.is_sound());
    easel.go_to(&marks, &|| true).unwrap();
    let places = frame.places(&[]);
    let (mut worst, mut count) = (0.0f32, 0);
    for y in 16..496 {
        for x in 12..500 {
            let p = Vec3::from(places.at[y * 512 + x]);
            let pixel = easel.now().at(x, y).unwrap();
            assert_eq!(pixel[3], u16::MAX, "{x} {y}");
            for (v, wanted) in pixel.iter().zip(shade(p)) {
                worst = worst.max((f32::from(*v) / 65535.0 - wanted).abs());
            }
            count += 1;
        }
    }
    assert!(worst < 0.02 && count > 200_000, "{worst} of {count}");
    // The brush goes over it, the eraser through it, and back.
    let mut wiped = stroke(vec![vec![Point::new(Vec3::X, Vec3::X)]]);
    wiped.erase = true;
    let with = marks.with(wiped);
    let changed = easel.go_to(&with, &|| true).unwrap();
    assert!(!changed.is_empty() && changed.len() < 30);
    assert_eq!(easel.go_to(&marks, &|| true).unwrap(), changed);
}

#[test]
fn what_no_picture_shows_is_filled_or_left_and_told() {
    let body = Arc::new(Body::new(&globe()));
    let front = taken(&body, 0.0, 0.0, 256, |_| [0.8, 0.2, 0.1]);
    let cast = Cast::new(&body, std::slice::from_ref(&front), false);
    let (unseen, apart) = cast.doubts(&body);
    assert!((0.5..0.75).contains(&unseen), "{unseen}");
    assert_eq!(apart, 0.0);
    assert_eq!(cast.at(-Vec3::X, -Vec3::X).seen, 0.0);
    let filled = Cast::new(&body, std::slice::from_ref(&front), true);
    let told = filled.at(-Vec3::X, -Vec3::X);
    assert!((told.color[0] - 0.8).abs() < 0.03, "{told:?}");
    // Another one from the same place says something else.
    let mut other = taken(&body, 0.3, 0.0, 256, |_| [0.1, 0.2, 0.8]);
    other.trust = 0.9;
    let cast = Cast::new(&body, &[front, other], false);
    assert!(cast.doubts(&body).1 > 0.15);
}

#[test]
fn a_picture_does_not_go_through_what_stands_before() {
    let body = Arc::new(Body::new(&boards()));
    // From the front the third board is behind the first, and looks away.
    let front = taken(&body, -std::f32::consts::FRAC_PI_2, 0.0, 256, |p| {
        [if p.z < -0.005 { 1.0 } else { 0.0 }, 1.0, 0.0]
    });
    let cast = Cast::new(&body, &[front], false);
    let (p, back) = (Vec3::new(0.5, 0.5, 0.0), Vec3::new(0.5, 0.5, -0.01));
    assert!(cast.at(p, Vec3::Z).seen > 0.8);
    assert_eq!(cast.at(back, Vec3::NEG_Z).seen, 0.0);
    assert_eq!(cast.at(back, Vec3::Z).seen, 0.0);
}

#[test]
fn pictures_are_kept_and_move_with_the_model() {
    let body = Arc::new(Body::new(&globe()));
    let marks = shots(vec![taken(&body, 0.4, 0.2, 128, shade)], true);
    let text = serde_json::to_string(&marks).unwrap();
    let back: Marks = serde_json::from_str(&text).unwrap();
    assert_eq!(back, marks);
    // Turned upright and as large again, it says the same of the same place.
    let turn = |v: Vec3| Vec3::new(v.x, -v.z, v.y);
    let mut scene = globe();
    let part = &mut scene.parts[0];
    part.points.iter_mut().for_each(|p| *p = turn(*p) * 2.0);
    part.normals
        .iter_mut()
        .flatten()
        .for_each(|n| *n = turn(*n));
    let moved = marks.moved(&turn, 2.0);
    let list = |m: &Marks| match &m.0[0].what {
        What::Shots(s) => s.list.clone(),
        _ => unreachable!(),
    };
    let there = Cast::new(&Body::new(&scene), &list(&moved), false);
    let here = Cast::new(&body, &list(&marks), false);
    let p = Vec3::new(0.8, 0.1, -0.4).normalize();
    let (a, b) = (here.at(p, p), there.at(turn(p) * 2.0, turn(p)));
    assert!(a.seen > 0.5 && (a.seen - b.seen).abs() < 0.02);
    assert!(Vec3::from(a.color).distance(Vec3::from(b.color)) < 0.01);
}

#[test]
#[ignore = "a measurement"]
fn pictures_at_4k() {
    let body = Arc::new(Body::new(&globe()));
    let start = std::time::Instant::now();
    let list = around(&body, 1024);
    println!("views {:?}", start.elapsed());
    let frame = Arc::new(Frame::new(Arc::clone(&body), 0, 4096, 16));
    let mut easel = Easel::new(frame, true);
    let start = std::time::Instant::now();
    easel.go_to(&shots(list, true), &|| true).unwrap();
    println!("4K {:?}", start.elapsed());
}
