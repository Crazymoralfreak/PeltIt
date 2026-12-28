// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::sync::Arc;

use peltit_texture::{Field, Image};

use super::*;

const GO: &dyn Fn() -> bool = &|| true;

fn noise(noise: Noise, scale: u32) -> Op {
    Op::Noise {
        noise,
        scale,
        octaves: 4,
        rough: 0.5,
        seed: 3,
    }
}

fn one(op: Op, size: u32) -> Arc<Image> {
    let mut graph = Graph::default();
    let id = graph.add(op, &[], [0.0; 2]);
    let mut made = Engine::default().run(&graph, &[id], size, GO).unwrap();
    made.remove(&id).unwrap()
}

/// The largest step between two rows or columns, inside and at the edge.
fn steps(image: &Image) -> (f64, f64) {
    let n = image.width;
    let far = |a: (u32, u32), b: (u32, u32)| {
        f64::from(image.pixel(a.0, a.1)[0].abs_diff(image.pixel(b.0, b.1)[0]))
    };
    let across = |x: u32| (0..n).map(|y| far((x, y), ((x + 1) % n, y))).sum::<f64>();
    let down = |y: u32| (0..n).map(|x| far((x, y), (x, (y + 1) % n))).sum::<f64>();
    let inside = (0..n - 1)
        .map(|i| across(i).max(down(i)))
        .fold(0.0, f64::max);
    (inside, across(n - 1).max(down(n - 1)))
}

#[test]
fn every_texture_by_rule_repeats() {
    let noises = [
        Noise::Perlin,
        Noise::Simplex,
        Noise::Worley,
        Noise::Voronoi,
        Noise::Cracks,
    ];
    for kind in noises {
        for scale in [3, 4] {
            let image = one(noise(kind, scale), 128);
            let (inside, edge) = steps(&image);
            assert!(edge <= inside * 1.05, "{kind:?} {scale}: {edge} {inside}");
            let (low, high) = (image.data.iter().min(), image.data.iter().max());
            let span = high.unwrap() - low.unwrap();
            assert!(span > 20000, "{kind:?} is flat: {span}");
        }
    }
    let patterns = [
        Pattern::Checker,
        Pattern::Stripes,
        Pattern::Gradient,
        Pattern::Bricks,
        Pattern::Wood,
        Pattern::Metal,
    ];
    for pattern in patterns {
        for scale in [1, 3, 4] {
            let op = Op::Pattern {
                pattern,
                scale,
                detail: 0.5,
                seed: 1,
            };
            let (inside, edge) = steps(&one(op, 128));
            assert!(
                edge <= inside * 1.05,
                "{pattern:?} {scale}: {edge} {inside}"
            );
            assert!(inside > 0.0, "{pattern:?} is flat");
        }
    }
}

#[test]
fn joints_that_make_no_sense_are_refused() {
    let mut graph = Graph::default();
    let a = graph.add(noise(Noise::Perlin, 4), &[], [0.0; 2]);
    let blur = graph.add(Op::Blur { radius: 2.0 }, &[Some(a)], [0.0; 2]);
    let warp = graph.add(Op::Warp { amount: 0.1 }, &[Some(blur), Some(a)], [0.0; 2]);
    let end = Op::Output {
        channel: Channel::Normal,
    };
    let end = graph.add(end, &[], [0.0; 2]);
    let before = graph.clone();
    assert_eq!(graph.join(Some(warp), blur, 0), Err(Refusal::Circle));
    assert_eq!(graph.join(Some(warp), end, 0), Err(Refusal::Kind));
    assert_eq!(graph.join(Some(77), blur, 0), Err(Refusal::Missing));
    assert_eq!(graph.join(Some(a), blur, 1), Err(Refusal::Missing));
    assert_eq!(graph, before);
    assert!(graph.check().is_ok());
    graph.remove(a);
    assert_eq!(graph.node(blur).unwrap().inputs, [None]);
    let failed = Engine::default().run(&graph, &[warp], 16, GO);
    assert!(matches!(failed, Err(Failure::Input(_))));
}

#[test]
fn blending_and_colours_work() {
    let mut graph = Graph::default();
    let half = graph.add(Op::Value { value: 0.5 }, &[], [0.0; 2]);
    let red = Op::Color {
        color: [1.0, 0.0, 0.0],
    };
    let red = graph.add(red, &[], [0.0; 2]);
    let mut check = |mode, amount, wanted: [f32; 3]| {
        let id = graph.add(
            Op::Blend { mode, amount },
            &[Some(half), Some(red)],
            [0.0; 2],
        );
        let made = Engine::default().run(&graph, &[id], 4, GO).unwrap();
        for (is, wanted) in made[&id].pixel(1, 1).iter().zip(wanted) {
            let is = f32::from(*is) / 65535.0;
            assert!((is - wanted).abs() < 1e-3, "{mode:?}: {is} {wanted}");
        }
    };
    check(Mode::Mix, 1.0, [1.0, 0.0, 0.0]);
    check(Mode::Mix, 0.5, [0.75, 0.25, 0.25]);
    check(Mode::Multiply, 1.0, [0.5, 0.0, 0.0]);
    check(Mode::Screen, 1.0, [1.0, 0.5, 0.5]);
    check(Mode::Add, 1.0, [1.0, 0.5, 0.5]);
    check(Mode::Subtract, 1.0, [0.0, 0.5, 0.5]);
    let stops = vec![(1.0, [0.0, 0.0, 1.0]), (0.0, [1.0, 1.0, 0.0])];
    let ramp = graph.add(Op::Ramp { stops }, &[Some(half)], [0.0; 2]);
    let made = Engine::default().run(&graph, &[ramp], 4, GO).unwrap();
    assert!(
        made[&ramp]
            .pixel(0, 0)
            .iter()
            .all(|v| v.abs_diff(32768) < 3)
    );
}

#[test]
fn wear_lies_on_edges_and_dirt_in_hollows() {
    let side = 32u32;
    // Hollow on the left, flat, an edge on the right.
    let curvature = Field::make(side, side, |x, _| match x {
        0..8 => 0.2,
        24..32 => 0.8,
        _ => 0.5,
    });
    let ao = Field::make(side, side, |x, _| if x < 8 { 0.4 } else { 1.0 });
    let mut engine = Engine::default();
    engine.set_baked(HashMap::from([
        (Baked::Curvature, (1, Arc::new(curvature.image()))),
        (Baked::Ao, (1, Arc::new(ao.image()))),
    ]));
    let mut graph = Graph::default();
    let map = |map| Op::Baked { map };
    let curvature = graph.add(map(Baked::Curvature), &[], [0.0; 2]);
    let ao = graph.add(map(Baked::Ao), &[], [0.0; 2]);
    let mut mask = |wear, amount: f32| {
        let op = Op::Wear {
            wear,
            amount,
            contrast: 0.8,
            uneven: 0.0,
        };
        let id = graph.add(op, &[Some(curvature), Some(ao)], [0.0; 2]);
        let made = engine.run(&graph, &[id], side, GO).unwrap();
        [2, 16, 30].map(|x| made[&id].pixel(x, 5)[0])
    };
    let [hollow, flat, edge] = mask(Wear::Edges, 0.6);
    assert!(edge > 60000 && flat < 500 && hollow < 500);
    let [hollow, flat, edge] = mask(Wear::Dirt, 0.6);
    assert!(hollow > 60000 && flat < 500 && edge < 500);
    assert_eq!(mask(Wear::Edges, 0.0), [0; 3]);
    assert_eq!(mask(Wear::Dirt, 1.0)[0], 65535);
    let needs = graph.add(map(Baked::Thickness), &[], [0.0; 2]);
    let failed = engine.run(&graph, &[needs], side, GO);
    assert!(matches!(failed, Err(Failure::NotBaked { .. })));
}

#[test]
fn only_what_changed_is_counted_again() {
    let mut graph = Graph::default();
    let a = graph.add(noise(Noise::Simplex, 4), &[], [0.0; 2]);
    let b = graph.add(Op::Blur { radius: 4.0 }, &[Some(a)], [0.0; 2]);
    let end = |channel| Op::Output { channel };
    graph.add(end(Channel::Roughness), &[Some(b)], [0.0; 2]);
    graph.add(end(Channel::Metallic), &[], [0.0; 2]);
    let mut engine = Engine::default();
    let maps = engine.maps(&graph, 64, GO).unwrap();
    // An end without a joint is no channel.
    assert_eq!(maps.keys().collect::<Vec<_>>(), [&Channel::Roughness]);
    let first = engine.run(&graph, &[a, b], 64, GO).unwrap();
    graph.node_mut(b).unwrap().op = Op::Blur { radius: 8.0 };
    graph.node_mut(a).unwrap().at = [50.0, 9.0];
    let second = engine.run(&graph, &[a, b], 64, GO).unwrap();
    assert!(Arc::ptr_eq(&first[&a], &second[&a]));
    assert!(!Arc::ptr_eq(&first[&b], &second[&b]));
    let stopped = engine.run(&graph, &[a], 32, &|| false);
    assert!(matches!(stopped, Err(Failure::Cancelled)));
    // It does not grow with every change.
    for i in 0..50 {
        graph.node_mut(b).unwrap().op = Op::Blur { radius: i as f32 };
        engine.run(&graph, &[a, b], 16, GO).unwrap();
    }
    assert!(engine.kept() < 8, "{}", engine.kept());
}

#[test]
fn an_image_is_read_again_when_it_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rough.png");
    let write = |v: u16, side: u32| {
        let mut image = Image::new(side, side, 1);
        image.data.fill(v);
        image.write_png(&path, true).unwrap();
    };
    write(10000, 8);
    let op = Op::Image {
        path: path.clone(),
        kind: ImageKind::Grey,
    };
    let mut graph = Graph::default();
    let id = graph.add(op, &[], [0.0; 2]);
    let mut engine = Engine::default();
    let mut value = || {
        engine
            .run(&graph, &[id], 32, GO)
            .map(|m| m[&id].pixel(3, 3)[0])
    };
    assert!(value().unwrap().abs_diff(10000) <= 1);
    write(50000, 100);
    assert!(value().unwrap().abs_diff(50000) <= 1);
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(value(), Err(Failure::Image(_))));
}

#[test]
fn a_graph_from_a_file_is_checked() {
    let mut graph = Graph::default();
    let a = graph.add(noise(Noise::Perlin, 4), &[], [1.0, 2.0]);
    graph.add(Op::Blur { radius: 1.0 }, &[Some(a)], [0.0; 2]);
    let text = serde_json::to_string(&graph).unwrap();
    let back: Graph = serde_json::from_str(&text).unwrap();
    assert_eq!(back, graph);
    let broken = [
        text.replace("\"scale\":4", "\"scale\":0"),
        text.replace("\"id\":2", "\"id\":1"),
        text.replace("\"inputs\":[1]", "\"inputs\":[9]"),
        text.replace("\"inputs\":[1]", "\"inputs\":[2]"),
        text.replace("\"inputs\":[1]", "\"inputs\":[1,1]"),
    ];
    for text in broken {
        let graph: Graph = serde_json::from_str(&text).unwrap();
        assert!(graph.check().is_err(), "{text}");
    }
}
