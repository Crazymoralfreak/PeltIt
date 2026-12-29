// SPDX-License-Identifier: Apache-2.0

use glam::Vec3;
use peltit_mesh::Part;

use super::*;
use crate::measure::fit;

fn go(_: f32) -> bool {
    true
}

/// A grid of quads bent by `bend`; `around`: its sides are joined.
fn sheet(columns: u32, rows: u32, around: bool, bend: impl Fn(f32, f32) -> Vec3) -> Scene {
    let wide = if around { columns } else { columns + 1 };
    let mut part = Part {
        name: "Sheet".into(),
        ..Part::default()
    };
    for r in 0..=rows {
        for c in 0..wide {
            part.points
                .push(bend(c as f32 / columns as f32, r as f32 / rows as f32));
        }
    }
    for r in 0..rows {
        for c in 0..columns {
            let at = |r: u32, c: u32| r * wide + c % wide;
            let q = [at(r, c), at(r, c + 1), at(r + 1, c + 1), at(r + 1, c)];
            part.triangles.push([q[0], q[1], q[2]]);
            part.triangles.push([q[0], q[2], q[3]]);
            part.polygons.extend([r * columns + c; 2]);
        }
    }
    Scene {
        parts: vec![part],
        ..Scene::default()
    }
}

fn tube() -> Scene {
    sheet(24, 10, true, |u, v| {
        let a = u * std::f32::consts::TAU;
        Vec3::new(a.cos(), v * 3.0, -a.sin())
    })
}

/// A ball without its caps, bumpy enough to stretch.
fn ball(columns: u32, rows: u32) -> Scene {
    sheet(columns, rows, true, |u, v| {
        let (a, b) = (u * std::f32::consts::TAU, 0.05 + v * 3.04);
        let r = 1.0 + 0.1 * (a * 3.0).sin() * (b * 4.0).sin();
        Vec3::new(b.sin() * a.cos(), -b.cos(), -b.sin() * a.sin()) * r
    })
}

fn cube() -> Scene {
    let points = (0..8)
        .map(|i| Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2 & 1) as f32))
        .collect();
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let mut part = Part {
        name: "Cube".into(),
        points,
        ..Part::default()
    };
    for (i, [a, b, c, d]) in quads.into_iter().enumerate() {
        part.triangles.extend([[a, b, c], [a, c, d]]);
        part.polygons.extend([i as u32; 2]);
    }
    Scene {
        parts: vec![part],
        ..Scene::default()
    }
}

/// What must hold for every layout the program makes.
fn sound(scene: &Scene, layout: &Layout) {
    let mut seen: Vec<Vec<u32>> = scene
        .parts
        .iter()
        .map(|p| vec![0; p.triangles.len()])
        .collect();
    for island in layout.islands.iter() {
        for (i, &t) in island.triangles.iter().enumerate() {
            seen[island.part as usize][t as usize] += 1;
            assert!(!mirrored(island.corner_uv(i)), "triangle {t} is mirrored");
        }
        let (low, high) = island.bounds();
        assert!(low.min_element() >= 0.0 && high.max_element() <= 1.0);
    }
    assert!(seen.iter().flatten().all(|n| *n == 1));
    assert!(!layout.over.contains(&true), "islands overlap");
}

#[test]
fn a_tube_with_one_seam_becomes_a_rectangle() {
    let scene = tube();
    let part = &scene.parts[0];
    let net = Net::new(part);
    // The line up the side, from any edge of it.
    let seam = loop_of(part, &net, [5 * 24, 6 * 24]);
    assert_eq!(seam.len(), 10);
    let settings = Settings {
        cut: Cut::Seams {
            edges: vec![seam.clone()],
        },
        shape: shape(&scene),
        ..Settings::default()
    };
    for flatten in [Flatten::Lscm, Flatten::Abf] {
        let settings = Settings {
            flatten,
            ..settings.clone()
        };
        let layout = unwrap(&scene, &settings, None, &go).unwrap();
        sound(&scene, &layout);
        assert_eq!((layout.islands.len(), layout.cuts()), (1, 0));
        let fit = fit(&layout.islands[0], part);
        assert!(fit.stretch < 1.001, "{flatten:?} {fit:?}");
        // Its seams are the ones it was made with.
        assert_eq!(layout.seams(&scene), std::slice::from_ref(&seam));
        // 6.26 by 3 metres fill the width.
        let (low, high) = layout.islands[0].bounds();
        let size = high - low;
        assert!(size.max_element() > 0.98, "{size}");
        assert!((size.max_element() / size.min_element() - 6.265 / 3.0).abs() < 0.01);
    }
}

#[test]
fn a_closed_tube_and_a_ball_are_cut_and_told() {
    for scene in [cube(), ball(24, 12)] {
        let settings = Settings {
            cut: Cut::Seams { edges: Vec::new() },
            shape: shape(&scene),
            ..Settings::default()
        };
        let layout = unwrap(&scene, &settings, None, &go).unwrap();
        sound(&scene, &layout);
        assert!(layout.cuts() > 0);
    }
}

#[test]
fn the_automatic_cut_heeds_sharp_edges_and_joins_the_rest() {
    let count = |scene: &Scene, few, sharp| {
        let settings = Settings {
            cut: Cut::Auto { few, sharp },
            ..Settings::default()
        };
        let layout = unwrap(scene, &settings, None, &go).unwrap();
        sound(scene, &layout);
        for island in layout.islands.iter() {
            let fit = fit(island, &scene.parts[0]);
            assert!(fit.stretch < 1.31, "{fit:?}");
        }
        layout.islands.len()
    };
    // Six sides, or one unfolded cross.
    assert_eq!(count(&cube(), true, true), 6);
    assert_eq!(count(&cube(), true, false), 1);
    let ball = ball(48, 24);
    let (few, many) = (count(&ball, true, true), count(&ball, false, true));
    assert!(few < many, "{few} {many}");
}

#[test]
fn abf_stretches_a_bent_island_less_than_lscm() {
    // Half of a ball.
    let scene = sheet(24, 24, false, |u, v| {
        let (x, y) = (u * 2.0 - 1.0, 1.0 - v * 2.0);
        let (x, y) = (
            x * (1.0 - y * y / 2.0).sqrt(),
            y * (1.0 - x * x / 2.0).sqrt(),
        );
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        Vec3::new(-x, y, z * 1.2)
    });
    let part = &scene.parts[0];
    let measure = |how| {
        let twins = topology::twins(part);
        let all = (0..part.triangles.len() as u32).collect();
        let mut island = Island::new(part, 0, &twins, all, &|_| true);
        island.uv = flatten::flatten(&island, &island.places(part), how).unwrap();
        fit(&island, part)
    };
    let (lscm, abf) = (measure(Flatten::Lscm), measure(Flatten::Abf));
    println!("{lscm:?} {abf:?}");
    assert!(abf.turned == 0.0 && abf.stretch <= lscm.stretch * 1.001);
}

#[test]
fn only_what_changed_is_worked_out_again() {
    let scene = tube();
    let mut settings = Settings {
        shape: shape(&scene),
        ..Settings::default()
    };
    let first = unwrap(&scene, &settings, None, &go).unwrap();
    let key = first.islands[0].key();
    settings.edit(key).shift = Vec2::new(0.25, 0.0);
    let moved = unwrap(&scene, &settings, Some(&first), &go).unwrap();
    assert!(Arc::ptr_eq(&first.placed, &moved.placed));
    let far = moved.islands[0].uv[0] - first.islands[0].uv[0];
    assert!((far - Vec2::new(0.25, 0.0)).length() < 1e-6);
    settings.padding = 64;
    let packed = unwrap(&scene, &settings, Some(&moved), &go).unwrap();
    assert!(Arc::ptr_eq(&first.flat, &packed.flat));
    assert!(!Arc::ptr_eq(&first.placed, &packed.placed));
    settings.cut = Cut::Auto {
        few: false,
        sharp: false,
    };
    let cut = unwrap(&scene, &settings, Some(&packed), &go).unwrap();
    assert!(!Arc::ptr_eq(&first.flat, &cut.flat));
    // The same settings give the same UV, or a texture would not fit the
    // model after the project is opened again.
    let again = unwrap(&scene, &settings, None, &go).unwrap();
    assert_eq!(cut.islands, again.islands);
}

#[test]
fn density_tiles_and_padding_are_kept() {
    let scene = ball(32, 16);
    let base = Settings {
        size: 1024,
        padding: 8,
        ..Settings::default()
    };
    let fill = unwrap(&scene, &base, None, &go).unwrap();
    assert!(fill.used > 0.45, "{}", fill.used);
    let wanted = fill.density * 0.5;
    let fixed = Settings {
        density: Some(wanted),
        ..base.clone()
    };
    let layout = unwrap(&scene, &fixed, Some(&fill), &go).unwrap();
    assert!((layout.density / wanted - 1.0).abs() < 0.01 && !layout.cramped());
    let far = Settings {
        density: Some(fill.density * 3.0),
        ..base.clone()
    };
    assert!(unwrap(&scene, &far, Some(&fill), &go).unwrap().cramped());

    // Many islands, or the largest one alone would set the scale.
    let mut tiled = Settings {
        cut: Cut::Auto {
            few: false,
            sharp: true,
        },
        ..base.clone()
    };
    let one = unwrap(&scene, &tiled, None, &go).unwrap();
    tiled.tiles = 4;
    let layout = unwrap(&scene, &tiled, Some(&one), &go).unwrap();
    assert!(layout.density > one.density * 1.4);
    let tiles: std::collections::BTreeSet<i32> = layout
        .islands
        .iter()
        .map(|i| {
            let (low, high) = i.bounds();
            // No island lies on the border of two tiles.
            assert_eq!(low.floor(), high.floor());
            assert_eq!(low.y.floor(), 0.0);
            low.x.floor() as i32
        })
        .collect();
    assert!(tiles.len() > 1 && tiles.iter().all(|t| (0..4).contains(t)));

    // Islands keep their distance: grown by just under half of the padding
    // they still do not touch.
    let near = |layout: &Layout| {
        let border = |i: &Island| -> Vec<Vec2> {
            let line = |[a, b]: [u32; 2]| {
                let (a, b) = (i.uv[a as usize], i.uv[b as usize]);
                (0..8).map(move |s| a.lerp(b, s as f32 / 8.0))
            };
            i.border().into_iter().flat_map(line).collect()
        };
        let list: Vec<Vec<Vec2>> = layout.islands.iter().map(border).collect();
        let mut least = f32::INFINITY;
        for (i, a) in list.iter().enumerate() {
            for b in &list[i + 1..] {
                for p in a {
                    least = b.iter().fold(least, |l, q| l.min(p.distance(*q)));
                }
            }
        }
        least * 1024.0
    };
    assert!(near(&fill) >= 8.0, "{}", near(&fill));
}

#[test]
fn the_uv_of_the_file_can_be_kept() {
    let mut scene = tube();
    let keep = Settings {
        cut: Cut::Keep { pack: false },
        ..Settings::default()
    };
    assert!(matches!(unwrap(&scene, &keep, None, &go), Err(Error::NoUv)));
    let made = unwrap(&scene, &Settings::default(), None, &go).unwrap();
    scene = made.apply(&scene);
    let kept = unwrap(&scene, &keep, None, &go).unwrap();
    assert_eq!(kept.islands.len(), made.islands.len());
    assert_eq!(kept.apply(&scene), scene);
    let packed = Settings {
        cut: Cut::Keep { pack: true },
        padding: 64,
        ..keep
    };
    sound(&scene, &unwrap(&scene, &packed, None, &go).unwrap());
}

#[test]
fn an_arc_is_straightened_and_a_mirrored_island_is_mirrored() {
    // A bent road: a quarter of a ring.
    let scene = sheet(20, 3, false, |u, v| {
        let a = u * std::f32::consts::FRAC_PI_2;
        let r = 4.0 + v;
        Vec3::new(a.cos() * r, 0.0, a.sin() * r)
    });
    let mut settings = Settings {
        cut: Cut::Seams { edges: Vec::new() },
        shape: shape(&scene),
        ..Settings::default()
    };
    let bent = unwrap(&scene, &settings, None, &go).unwrap();
    assert_eq!(bent.islands.len(), 1);
    let key = bent.islands[0].key();
    settings.edit(key).straight = true;
    let layout = unwrap(&scene, &settings, Some(&bent), &go).unwrap();
    sound(&scene, &layout);
    assert_eq!(layout.bent(), 0);
    let island = &layout.islands[0];
    let (low, high) = island.bounds();
    let full = (high - low).element_product();
    assert!((island.uv_area() / full - 1.0).abs() < 1e-3);
    settings.edit(key).mirror = true;
    let layout = unwrap(&scene, &settings, Some(&layout), &go).unwrap();
    assert!((0..island.triangles.len()).all(|i| mirrored(layout.islands[0].corner_uv(i))));
}

#[test]
fn seams_of_another_shape_are_given_up() {
    let settings = Settings {
        cut: Cut::Seams {
            edges: vec![vec![[0, 9999]]],
        },
        shape: 1,
        ..Settings::default()
    };
    let scene = cube();
    let layout = unwrap(&scene, &settings, None, &go).unwrap();
    assert!(layout.lost);
    sound(&scene, &layout);
}

#[test]
fn an_edge_is_picked_a_way_is_found_and_a_cancel_stops() {
    let scene = tube();
    let part = &scene.parts[0];
    let net = Net::new(part);
    // The first quad: its inner line is no edge.
    let [a, _, c] = part.corners(0).unwrap();
    let near = net
        .nearest(part, 0, (a + c) / 2.0 + Vec3::Y * -0.01)
        .unwrap();
    assert!(near == [0, 1] || near == [1, 25]);
    let way = net.way(part, [0, 24], [5 * 24, 6 * 24]);
    assert_eq!(way.len(), 6);
    let layout = unwrap(&scene, &Settings::default(), None, &go).unwrap();
    let Cut::Seams { edges } = layout.with_seams(&scene, 0, &way, true) else {
        unreachable!()
    };
    assert!(way.iter().all(|e| edges[0].contains(e)));
    let stop = |x: f32| x < 0.3;
    assert!(matches!(
        unwrap(&scene, &Settings::default(), None, &stop),
        Err(Error::Cancelled)
    ));
}

#[test]
fn broken_triangles_are_survived() {
    let mut scene = cube();
    let part = &mut scene.parts[0];
    part.points.push(Vec3::new(f32::NAN, 0.0, 0.0));
    part.points.push(Vec3::new(0.5, 0.0, 0.0));
    // Empty, turned, three on an edge.
    part.triangles
        .extend([[0, 0, 1], [0, 1, 9], [1, 3, 0], [3, 1, 6], [0, 1, 5]]);
    part.polygons.extend([10, 11, 12, 13, 14]);
    for few in [false, true] {
        let settings = Settings {
            cut: Cut::Auto { few, sharp: false },
            ..Settings::default()
        };
        // A point that is not a number is the only thing refused.
        assert!(unwrap(&scene, &settings, None, &go).is_err());
    }
    scene.parts[0].points[8] = Vec3::ZERO;
    let layout = unwrap(&scene, &Settings::default(), None, &go).unwrap();
    let sum: usize = layout.islands.iter().map(|i| i.triangles.len()).sum();
    assert_eq!(sum, 17);
}
