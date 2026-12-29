// SPDX-License-Identifier: Apache-2.0

use std::sync::atomic::{AtomicU32, Ordering};

use peltit_mesh::Part;

use super::*;

const YES: Progress = &|_| true;

/// A grid of `n * n` cells bent into a surface, with its UV.
fn bent(name: &str, n: usize, at: impl Fn(Vec2) -> (Vec3, Vec3)) -> Part {
    let mut part = Part {
        name: name.into(),
        ..Part::default()
    };
    let uv = |i: usize| Vec2::new((i % (n + 1)) as f32, (i / (n + 1)) as f32) / n as f32;
    let count = (n + 1) * (n + 1);
    part.points = (0..count).map(|i| at(uv(i)).0).collect();
    for y in 0..n {
        for x in 0..n {
            let a = y * (n + 1) + x;
            let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
            for t in [[a, c, b], [b, c, d]] {
                part.triangles.push(t.map(|i| i as u32));
                part.uvs.push(t.map(uv));
                part.normals.push(t.map(|i| at(uv(i)).1));
            }
        }
    }
    part.polygons = (0..part.triangles.len() as u32).collect();
    part
}

fn ball_point(uv: Vec2) -> Vec3 {
    let (s, c) = (uv.x * std::f32::consts::TAU).sin_cos();
    let (h, y) = ((0.05 + uv.y * 0.9) * std::f32::consts::PI).sin_cos();
    Vec3::new(h * s, y, h * c)
}

fn ball(name: &str, n: usize, radius: f32) -> Part {
    bent(name, n, |uv| (ball_point(uv) * radius, ball_point(uv)))
}

/// A floor that looks up.
fn floor(name: &str, n: usize, shift: Vec3, size: f32) -> Part {
    bent(name, n, |uv| {
        let p = (uv - 0.5) * size;
        (Vec3::new(p.x, 0.0, p.y) + shift, Vec3::Y)
    })
}

fn scene(parts: Vec<Part>) -> Arc<Scene> {
    Arc::new(Scene {
        parts,
        ..Scene::default()
    })
}

fn input(low: Vec<Part>, high: Vec<Part>) -> Input {
    Input {
        low: scene(low),
        high: Some(scene(high)),
        tiles: 1,
        ..Input::default()
    }
}

fn small(maps: &[Map]) -> Settings {
    Settings {
        maps: maps.to_vec(),
        size: 64,
        samples: 1,
        padding: 2,
        cpu: true,
        ..Settings::default()
    }
}

fn bake(input: &Input, settings: &Settings) -> Baked {
    Baker::default().bake(input, settings, None, YES).unwrap()
}

fn image(baked: &Baked, map: Map) -> &Image {
    baked.tiles[0].map(&Key::Map(map)).unwrap()
}

fn read(image: &Image, x: u32, y: u32) -> Vec<f32> {
    let p = image.pixel(x, y).iter();
    p.map(|v| f32::from(*v) / 65535.0).collect()
}

fn direction(image: &Image, x: u32, y: u32) -> Vec3 {
    Vec3::from_slice(&read(image, x, y)) * 2.0 - 1.0
}

#[test]
fn the_shader_is_valid_and_fits_the_types() {
    assert_eq!(size_of::<ground::Tri>(), 48);
    assert_eq!(size_of::<Ray>(), 32);
    assert_eq!(size_of::<Probe>(), 28);
    assert_eq!(size_of::<obvhs::cwbvh::node::CwBvhNode>(), 80);
}

#[test]
fn a_model_on_itself_is_flat() {
    let model = ball("ball", 24, 1.0);
    let baked = bake(
        &input(vec![model.clone()], vec![model]),
        &small(&[Map::Normal]),
    );
    let map = image(&baked, Map::Normal);
    for y in 0..64 {
        for x in 0..64 {
            let n = direction(map, x, y);
            assert!(n.z > 0.9999, "{x} {y} {n}");
        }
    }
    let total = baked.report.total();
    assert_eq!((total.pixels, total.missed), (64 * 64, 0));
}

/// What a game does with the map gives back the normals of the High-Poly.
#[test]
fn normals_survive_the_way_through_the_map() {
    let low = ball("ball", 10, 0.97);
    let input = input(vec![low.clone()], vec![ball("ball", 200, 1.0)]);
    for flip_y in [false, true] {
        let settings = Settings {
            flip_y,
            ..small(&[Map::Normal, Map::WorldNormal, Map::Position])
        };
        let baked = bake(&input, &settings);
        let surface = Surface::new(&input.low, None, &Paint::default(), &|_, _| Some(1));
        let list = tangents(&low);
        let faces: Vec<u32> = (0..surface.faces.len() as u32).collect();
        let mut worst = 0.0f32;
        for y in 0..64 {
            for (x, spot) in surface.row(0, 64, 1, y, &faces).into_iter().enumerate() {
                let frame = Frame::of(&low, &list, spot.face as usize, spot.u, spot.v);
                let mut n = direction(image(&baked, Map::Normal), x as u32, y);
                n.y *= if flip_y { -1.0 } else { 1.0 };
                let world = frame.out(n);
                let object = direction(image(&baked, Map::WorldNormal), x as u32, y);
                let place = read(image(&baked, Map::Position), x as u32, y);
                let (min, max) = bounds(&input.low);
                // On a ball the normal is the direction of the point.
                let place = Vec3::from_slice(&place) * (max - min) + min;
                worst = worst.max(world.angle_between(object));
                if place.length() > 0.98 {
                    worst = worst.max(world.angle_between(place) * 0.1);
                }
            }
        }
        assert!(worst.to_degrees() < 0.2, "{}", worst.to_degrees());
    }
}

#[test]
fn green_looks_up_for_opengl_and_down_for_directx() {
    // A slope that rises towards the top of the map, where V is 0.
    let low = floor("a", 1, Vec3::ZERO, 1.0);
    let n = Vec3::new(0.0, 1.0, 0.5).normalize();
    let high = bent("a", 1, |uv| {
        let p = uv - 0.5;
        (Vec3::new(p.x, -p.y * 0.1, p.y), n)
    });
    // It looks at +Z, which is down the map.
    let input = input(vec![low], vec![high]);
    let gl = bake(&input, &small(&[Map::Normal]));
    let dx = bake(
        &input,
        &Settings {
            flip_y: true,
            ..small(&[Map::Normal])
        },
    );
    let (gl, dx) = (
        direction(image(&gl, Map::Normal), 30, 30),
        direction(image(&dx, Map::Normal), 30, 30),
    );
    assert!(gl.y < -0.4 && dx.y > 0.4 && gl.x.abs() < 0.01, "{gl} {dx}");
}

#[test]
fn soft_maps_tell_corners_from_edges() {
    let wall = |name| {
        bent(name, 8, |uv| {
            (Vec3::new(-0.5, 1.0 - uv.y, 0.5 - uv.x), Vec3::X)
        })
    };
    let low = floor("floor", 1, Vec3::ZERO, 1.0);
    let high = vec![floor("floor", 8, Vec3::ZERO, 1.0), wall("wall")];
    let settings = Settings {
        ao_reach: Some(0.5),
        curvature_reach: Some(0.05),
        cavity_reach: Some(0.05),
        ..small(&[Map::Ao, Map::Curvature, Map::Cavity])
    };
    let baked = bake(&input(vec![low.clone()], high.clone()), &settings);
    let at = |m, x| read(image(&baked, m), x, 32)[0];
    assert!(at(Map::Ao, 1) < 0.7 && at(Map::Ao, 60) > 0.98);
    assert!((at(Map::Curvature, 32) - 0.5).abs() < 0.01);
    assert!(at(Map::Curvature, 0) < 0.4, "{}", at(Map::Curvature, 0));
    assert!(at(Map::Cavity, 0) < 0.8 && at(Map::Cavity, 32) > 0.98);

    let alone = Settings {
        ao_alone: true,
        ..settings
    };
    let baked = bake(&input(vec![low], high), &alone);
    assert!(read(image(&baked, Map::Ao), 1, 32)[0] > 0.98);

    // A ball is an edge everywhere, and thin where rays leave soon.
    let model = ball("ball", 60, 1.0);
    let settings = Settings {
        curvature_reach: Some(0.4),
        thickness_reach: Some(4.0),
        ..small(&[Map::Curvature, Map::Thickness])
    };
    let baked = bake(&input(vec![model.clone()], vec![model]), &settings);
    let bump = read(image(&baked, Map::Curvature), 32, 32)[0];
    let thick = read(image(&baked, Map::Thickness), 32, 32)[0];
    assert!((0.52..0.6).contains(&bump), "{bump}");
    // The mean way through a unit ball is 4/3.
    assert!((thick - 1.0 / 3.0).abs() < 0.04, "{thick}");
}

#[test]
fn rays_that_miss_are_counted() {
    let low = floor("a", 1, Vec3::ZERO, 2.0);
    let high = floor("a", 1, Vec3::new(0.5, 0.0, 0.0), 1.0);
    let baked = bake(
        &input(vec![low], vec![high]),
        &small(&[Map::Normal, Map::Id]),
    );
    let total = baked.report.total();
    assert!((total.good() - 0.25).abs() < 0.03, "{}", total.good());
    let heat = &baked.tiles[0].heat;
    assert_eq!((heat[32 * 64 + 3], heat[0]), (MISS, MISS));
    assert!(heat[32 * 64 + 50] >= 2);
    assert_eq!(image(&baked, Map::Id).pixel(3, 32), [0, 0, 0]);
    assert!(direction(image(&baked, Map::Normal), 3, 32).z > 0.999);
}

#[test]
fn objects_match_by_name() {
    assert_eq!(stem("Blade_low.001"), "blade");
    assert_eq!(stem("blade_HIGH_screws"), "blade");
    assert_eq!(stem("Blade.002"), "blade");
    assert_eq!(stem("low_blade"), "blade");
    assert_eq!(stem("Лезвие_low"), "лезвие");
    assert_eq!(stem("yellow"), "yellow");
    // A lid close above: its rays must not hit the box, nor the other way.
    let lift = Vec3::Y * 0.01;
    let low = vec![floor("box_low", 1, Vec3::ZERO, 1.0)];
    let high = vec![
        floor("lid_high", 1, lift, 1.0),
        floor("box_high", 1, Vec3::ZERO, 1.0),
    ];
    let input = input(low, high);
    let settings = Settings {
        reach: Some(Reach {
            front: 0.1,
            back: 0.1,
        }),
        id_by_object: true,
        ..small(&[Map::Id])
    };
    let any = bake(&input, &settings);
    let named = bake(
        &input,
        &Settings {
            matching: Match::Name,
            ..settings.clone()
        },
    );
    let id = |b: &Baked| Vec3::from_slice(&read(image(b, Map::Id), 5, 5));
    assert!(id(&any).distance(id_color(0)) < 0.01);
    assert!(id(&named).distance(id_color(1)) < 0.01);
    assert!(!named.report.total().alone);

    let strange = Input {
        low: scene(vec![floor("pipe_low", 1, Vec3::ZERO, 1.0)]),
        ..input.clone()
    };
    let lost = bake(
        &strange,
        &Settings {
            matching: Match::Name,
            ..settings.clone()
        },
    );
    assert!(lost.report.parts[0].alone && lost.report.total().good() == 0.0);

    let skipped = bake(
        &input,
        &Settings {
            skip_objects: vec!["lid_high".into()],
            ..settings
        },
    );
    assert!(id(&skipped).distance(id_color(1)) < 0.01);
}

#[test]
fn materials_match_and_colour_the_id() {
    let mut low = floor("a", 1, Vec3::ZERO, 1.0);
    let mut high = floor("b", 2, Vec3::ZERO, 1.0);
    low.materials = vec![0, 0];
    high.materials = vec![0, 0, 1, 1, 0, 0, 1, 1];
    let named = |part, names: &[&str]| {
        Arc::new(Scene {
            parts: vec![part],
            materials: names.iter().map(|n| (*n).to_owned()).collect(),
            ..Scene::default()
        })
    };
    let input = Input {
        low: named(low, &["steel"]),
        high: Some(named(high, &["wood", "steel"])),
        tiles: 1,
        ..Input::default()
    };
    let settings = Settings {
        matching: Match::Material,
        ..small(&[Map::Id])
    };
    let baked = bake(&input, &settings);
    assert!((baked.report.total().good() - 0.5).abs() < 0.03);
    let id = Vec3::from_slice(&read(image(&baked, Map::Id), 50, 10));
    assert!(id.distance(id_color(1)) < 0.01);
    assert_eq!(baked.tiles[0].heat[10 * 64 + 10], MISS);
}

/// All that the models of a real bake have, at once.
fn rich() -> (Input, Settings) {
    let relief = |uv: Vec2| {
        let wave = 1.0 + 0.03 * (uv.x * 60.0).sin() * (uv.y * 40.0).cos();
        let p = ball_point(uv);
        (p * wave, p)
    };
    let mut high = vec![
        bent("ball_high", 120, relief),
        floor("ground", 4, -Vec3::Y, 4.0),
    ];
    let colors = high[0].normals.iter();
    high[0].colors = colors
        .map(|n| n.map(|n| (n * 0.5 + 0.5).extend(1.0).to_array()))
        .collect();
    let settings = Settings {
        size: 128,
        samples: 2,
        rays: 32,
        ..small(&Map::ALL)
    };
    (input(vec![ball("ball_low", 16, 1.0)], high), settings)
}

#[test]
fn the_card_and_the_processor_agree() {
    let (input, settings) = rich();
    let cpu = bake(&input, &settings);
    let gpu = bake(
        &input,
        &Settings {
            cpu: false,
            ..settings
        },
    );
    let Some(card) = &gpu.report.card else {
        eprintln!("there is no graphics card: {:?}", gpu.report.fallback);
        return;
    };
    assert!(!card.is_empty());
    for (key, a) in &cpu.tiles[0].maps {
        let b = gpu.tiles[0].map(key).unwrap();
        let far = |(a, b): (&u16, &u16)| a.abs_diff(*b);
        let off: Vec<u16> = a.data.iter().zip(&b.data).map(far).collect();
        // One ray at an edge may go the other way.
        let bad = off.iter().filter(|d| **d > 400).count();
        assert!(
            bad * 500 < off.len(),
            "{}: {bad} of {}",
            key.name(),
            off.len()
        );
    }
}

#[test]
fn a_cage_and_a_brush_send_the_rays() {
    let low = floor("a", 4, Vec3::ZERO, 1.0);
    let high = floor("a", 1, Vec3::Y * 0.3, 1.0);
    let mut cage = low.clone();
    cage.points.iter_mut().for_each(|p| p.y += 0.4);
    let short = Settings {
        reach: Some(Reach {
            front: 0.1,
            back: 0.1,
        }),
        ..small(&[Map::Normal])
    };
    let mut input = input(vec![low.clone()], vec![high]);
    assert_eq!(bake(&input, &short).report.total().good(), 0.0);
    // The distance is found if none is given.
    let found = Settings {
        reach: None,
        ..short.clone()
    };
    let found = bake(&input, &found).report;
    assert!(found.total().good() > 0.99 || found.reach.front < 0.3);

    let mut spread = vec![128u8; low.points.len()];
    spread[..10].fill(255);
    let paint = Paint {
        spread: Arc::new(vec![spread]),
        ..Paint::default()
    };
    let painted = Settings {
        paint,
        ..short.clone()
    };
    let good = bake(&input, &painted).report.total().good();
    assert!((0.2..0.6).contains(&good), "{good}");

    input.cage = Some(scene(vec![cage]));
    assert_eq!(bake(&input, &short).report.total().good(), 1.0);
    input.cage = Some(scene(vec![floor("a", 3, Vec3::Y, 1.0)]));
    let wrong = Baker::default().bake(&input, &short, None, YES);
    assert_eq!(wrong.err(), Some(Error::Cage));
}

#[test]
fn textures_come_to_the_new_uv() {
    let dir = std::env::temp_dir().join(format!("peltit-bake-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut picture = Image::new(256, 256, 3);
    let mut bumps = Image::new(256, 256, 3);
    let slope = Vec3::new(0.3, 0.5, 0.8).normalize();
    for i in 0..256 * 256 {
        let (x, y) = (i % 256, i / 256);
        let c = [x as f32 / 255.0, y as f32 / 255.0, 0.5].map(unit);
        picture.data[i * 3..i * 3 + 3].copy_from_slice(&c);
        let n = (slope * 0.5 + 0.5).to_array().map(unit);
        bumps.data[i * 3..i * 3 + 3].copy_from_slice(&n);
    }
    let (color, bump) = (dir.join("Цвет.png"), dir.join("bump.png"));
    picture.write_png(&color, true).unwrap();
    bumps.write_png(&bump, true).unwrap();

    let old = floor("a", 4, Vec3::ZERO, 1.0);
    let mut new = old.clone();
    // A quarter turn and half the size.
    for uv in new.uvs.iter_mut().flatten() {
        *uv = Vec2::new(1.0 - uv.y, uv.x) * 0.5;
    }
    let transfer = |path: &PathBuf, kind, from| Transfer {
        path: path.clone(),
        kind,
        from,
        flip_y: false,
    };
    for from in [From::Old, From::High] {
        let input = Input {
            low: scene(vec![new.clone()]),
            old: Some(scene(vec![old.clone()])),
            high: Some(scene(vec![old.clone()])),
            tiles: 1,
            ..Input::default()
        };
        let settings = Settings {
            transfers: vec![
                transfer(&color, Kind::Color, from),
                transfer(&bump, Kind::Normal, from),
            ],
            ..small(&[])
        };
        let baked = bake(&input, &settings);
        let map = |i: usize| &baked.tiles[0].maps[i].1;
        assert_eq!(baked.tiles[0].maps[0].0.name(), "Цвет");
        for (x, y) in [(5, 5), (20, 9), (13, 28)] {
            // The place of the pixel in the old UV.
            let uv = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / 32.0;
            let was = Vec2::new(uv.y, 1.0 - uv.x);
            let c = read(map(0), x, y);
            assert!(
                (c[0] - was.x).abs() < 0.01 && (c[1] - was.y).abs() < 0.01,
                "{c:?} {was}"
            );
            // The slope turned with the UV.
            let n = direction(map(1), x, y);
            assert!((n.length() - 1.0).abs() < 0.01 && (n.z - slope.z).abs() < 0.01);
            let turned = Vec2::new(slope.y, -slope.x);
            assert!(n.truncate().distance(turned) < 0.02, "{n}");
        }
    }
    let gone = Settings {
        transfers: vec![transfer(&dir.join("no.png"), Kind::Color, From::Old)],
        ..small(&[])
    };
    let missing = Baker::default().bake(&input(vec![old.clone()], vec![old]), &gone, None, YES);
    assert!(matches!(missing.err(), Some(Error::Image(_))));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn decals_lie_over_the_model() {
    let mut decal = floor("decal", 1, Vec3::new(0.25, 0.005, 0.0), 0.5);
    decal.colors = vec![[[1.0, 0.0, 0.0, 1.0]; 3]; 2];
    decal.normals = vec![[Vec3::new(0.6, 0.8, 0.0); 3]; 2];
    let model = floor("a", 1, Vec3::ZERO, 1.0);
    let mut input = input(vec![model.clone()], vec![model]);
    input.decals = Some(scene(vec![decal]));
    let settings = Settings {
        reach: Some(Reach {
            front: 0.05,
            back: 0.05,
        }),
        ..small(&[Map::Color, Map::Normal])
    };
    let baked = bake(&input, &settings);
    let color = image(&baked, Map::Color);
    assert_eq!(color.pixel(48, 32), [65535, 0, 0]);
    assert_eq!(color.pixel(10, 32), [65535, 65535, 65535]);
    let normal = image(&baked, Map::Normal);
    assert!((direction(normal, 48, 32).x - 0.6).abs() < 0.01);
    assert!(direction(normal, 10, 32).z > 0.999);
}

#[test]
fn what_did_not_change_is_not_baked_again() {
    let (input, settings) = rich();
    let mut baker = Baker::default();
    let first = baker.bake(&input, &settings, None, YES).unwrap();
    let second = Settings {
        flip_y: true,
        ao_reach: Some(0.1),
        ..settings.clone()
    };
    let next = baker.bake(&input, &second, Some(&first), YES).unwrap();
    assert_eq!(next.report.reused, Map::ALL.len() - 2);
    for m in Map::ALL {
        let key = Key::Map(m);
        let (a, b) = (
            first.tiles[0].map(&key).unwrap(),
            next.tiles[0].map(&key).unwrap(),
        );
        let changed = matches!(m, Map::Normal | Map::Ao);
        assert_eq!(Arc::ptr_eq(a, b), !changed, "{m:?}");
    }
    let fresh = bake(&input, &second);
    assert_eq!(image(&next, Map::Normal), image(&fresh, Map::Normal));
    let larger = Settings { size: 32, ..second };
    let third = baker.bake(&input, &larger, Some(&next), YES).unwrap();
    assert_eq!((third.report.reused, image(&third, Map::Ao).width), (0, 32));
}

#[test]
fn it_can_be_stopped_at_any_step() {
    let (input, settings) = rich();
    let steps = AtomicU32::new(0);
    let count = |_: f32| {
        steps.fetch_add(1, Ordering::Relaxed);
        true
    };
    let mut baker = Baker::default();
    baker.bake(&input, &settings, None, &count).unwrap();
    for stop in 0..steps.load(Ordering::Relaxed) {
        let left = AtomicU32::new(stop);
        let go = |_: f32| {
            let all = left.try_update(Ordering::Relaxed, Ordering::Relaxed, |x| x.checked_sub(1));
            all.is_ok()
        };
        let done = baker.bake(&input, &settings, None, &go);
        assert_eq!(done.err(), Some(Error::Cancelled));
    }
}

#[test]
fn islands_grow_and_tiles_are_apart() {
    let mut low = floor("a", 1, Vec3::ZERO, 1.0);
    for uv in low.uvs.iter_mut().flatten() {
        *uv = *uv * 0.5 + Vec2::new(1.25, 0.25);
    }
    let mut input = input(vec![low.clone()], vec![low.clone()]);
    let settings = Settings {
        padding: 4,
        id_by_object: true,
        ..small(&[Map::Id])
    };
    // One tile is all there is, and the model is not on it.
    let none = Baker::default().bake(&input, &settings, None, YES);
    assert_eq!(none.err(), Some(Error::NoUv));
    input.tiles = 2;
    let baked = bake(&input, &settings);
    assert_eq!((baked.tiles.len(), baked.tiles[0].number), (1, 1));
    let map = image(&baked, Map::Id);
    let full = (0..64).filter(|x| map.pixel(*x, 32) != [0; 3]).count();
    assert_eq!(full, 32 + 8);
    let painted = baked.painted(Map::Id);
    let c = painted.parts[0].colors[0][0];
    assert!((to_srgb(c[0]) - id_color(0).x).abs() < 0.01);
}

#[test]
fn settings_survive_a_file_and_bad_ones_are_told() {
    let settings = Settings {
        paint: Paint {
            shape: 5,
            spread: Arc::new(vec![vec![1, 2, 255], vec![]]),
            lean: Arc::default(),
        },
        reach: Some(Reach {
            front: 0.1,
            back: 0.2,
        }),
        transfers: vec![Transfer {
            path: "a.png".into(),
            kind: Kind::Normal,
            from: From::High,
            flip_y: true,
        }],
        ..Settings::default()
    };
    let text = serde_json::to_string(&settings).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), settings);
    assert_eq!(
        serde_json::from_str::<Settings>("{}").unwrap(),
        Settings::default()
    );
    assert!(settings.is_sound() && settings.draft().is_sound());
    for bad in [
        r#"{"size":1}"#,
        r#"{"samples":3}"#,
        r#"{"rays":9999999}"#,
        r#"{"ao_reach":-1.0}"#,
        r#"{"reach":{"front":0,"back":0}}"#,
    ] {
        assert!(
            !serde_json::from_str::<Settings>(bad).unwrap().is_sound(),
            "{bad}"
        );
    }
}

/// How long the goals of MY-70 take. Run with `--release -- --ignored`.
#[test]
#[ignore]
fn how_long_a_large_bake_takes() {
    let n = 1581;
    let relief = |uv: Vec2| {
        let wave = 1.0 + 0.004 * (uv.x * 300.0).sin() * (uv.y * 200.0).cos();
        let p = ball_point(uv);
        (p * wave, p)
    };
    let high = bent("a", n, relief);
    println!("High-Poly: {} triangles", high.triangles.len());
    let input = input(vec![ball("a", 158, 1.0)], vec![high]);
    let mut baker = Baker::default();
    let run = |baker: &mut Baker, name: &str, settings: Settings| {
        let baked = baker.bake(&input, &settings, None, YES).unwrap();
        let r = &baked.report;
        println!(
            "{name}: {:.2} s on {:?}, {:.2} % hit",
            r.seconds,
            r.card,
            r.total().good() * 100.0
        );
    };
    let normal = Settings {
        maps: vec![Map::Normal],
        ..Settings::default()
    };
    run(&mut baker, "Normal, first", normal.clone());
    run(&mut baker, "Normal, again", normal.clone());
    run(&mut baker, "Normal + AO + Curvature", Settings::default());
    run(
        &mut baker,
        "all maps",
        Settings {
            maps: Map::ALL.to_vec(),
            ..Settings::default()
        },
    );
    run(&mut baker, "draft", Settings::default().draft());
    baker.forget();
    let cpu = Settings {
        cpu: true,
        ..normal
    };
    run(&mut baker, "Normal on the processor", cpu);
}
