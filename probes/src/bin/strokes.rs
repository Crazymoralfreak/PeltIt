// SPDX-License-Identifier: Apache-2.0
//! The brush of the program, without the window: how long it takes from the
//! places of the pen to the pixels for the card.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use peltit_graph::{Engine, Graph};
use peltit_material::{Builtin, Layer, Look, Stage, Studio, Tools, builtin, wear};
use peltit_mesh::{Part, Scene};
use peltit_paint::{Brush, Ink, Mark, Marks, Point, Tip, What};
use peltit_probes::ball;
use rayon::prelude::*;

fn main() {
    let mesh = ball(65, |_| 0.0);
    let part = Part {
        triangles: mesh.indices.clone(),
        normals: mesh
            .indices
            .iter()
            .map(|t| t.map(|i| mesh.normals[i as usize]))
            .collect(),
        uvs: mesh
            .indices
            .iter()
            .map(|t| t.map(|i| mesh.uvs[i as usize]))
            .collect(),
        points: mesh.positions,
        ..Part::default()
    };
    let scene = Scene {
        parts: vec![part],
        ..Scene::default()
    };
    let (paint, rust) = (builtin(Builtin::Plastic), builtin(Builtin::Rust));
    let adjust = BTreeMap::new();
    let (base, none) = (Look::default(), Graph::default());
    for size in [2048u32, 4096] {
        for ink in [false, true] {
            let look = Look::painted(ink);
            let layer = |graph, look| Layer {
                graph,
                times: [1, 1],
                offset: [0.0; 2],
                adjust: &adjust,
                on: None,
                look,
            };
            let layers = [
                layer(&paint, &base),
                layer(if ink { &none } else { &rust }, &look),
            ];
            let (mut stage, mut studio) = (Stage::default(), Studio::default());
            let start = Instant::now();
            let tools = Tools {
                engine: &mut Engine::default(),
                studio: &mut studio,
                has: &|_| false,
                go_on: &|| true,
                stage: Some((1, &mut stage)),
            };
            let _ = wear(tools, &layers, &scene, (0, size, size / 128));
            println!(
                "{size} {}: ready after {:.0} ms",
                if ink { "colour" } else { "material" },
                start.elapsed().as_secs_f64() * 1e3
            );
            let mut marks = Marks::default();
            for (name, radius, tip) in [
                ("small", 0.02f32, Tip::Round),
                ("middle", 0.1, Tip::Round),
                ("huge", 0.5, Tip::Round),
                ("bristle", 0.1, Tip::Bristle),
            ] {
                let brush = Brush {
                    radius,
                    tip,
                    follow: true,
                    ..Brush::default()
                };
                let mut mark = Mark {
                    what: What::Stroke {
                        brush,
                        paths: Vec::new(),
                        up: Vec3::Y,
                        curve: None,
                    },
                    erase: false,
                    ink: Ink {
                        color: Some([1.0, 0.5, 0.0]),
                        rough: Some(0.3),
                        height: Some(0.6),
                        ..Ink::default()
                    },
                    seed: 1,
                };
                stage.open(&mark);
                let mut times = Vec::new();
                let mut all = Vec::new();
                let mut blocks = 0;
                for frame in 0..150 {
                    let few: Vec<Point> = (0..8)
                        .map(|k| {
                            let t = (frame * 8 + k) as f32 * 0.002;
                            let p = Vec3::new(t.sin() * 0.7, (t * 1.7).sin() * 0.7, t.cos() * 0.7)
                                .normalize();
                            Point::new(p, p)
                        })
                        .collect();
                    all.extend(few.iter().copied());
                    let start = Instant::now();
                    let patches = stage.grow(&[few], false);
                    let pixels: Vec<_> =
                        patches.par_iter().filter_map(|p| stage.pixels(p)).collect();
                    times.push(start.elapsed().as_secs_f64() * 1e3);
                    blocks = blocks.max(pixels.len());
                }
                if let What::Stroke { paths, .. } = &mut mark.what {
                    paths.push(all);
                }
                let mark = Arc::new(mark);
                stage.close(&mark);
                marks = marks.with((*mark).clone());
                times.sort_by(f64::total_cmp);
                let start = Instant::now();
                stage.go_to(&Marks(Arc::new(marks.0[..marks.len() - 1].to_vec())));
                let back = start.elapsed().as_secs_f64() * 1e3;
                let start = Instant::now();
                stage.go_to(&marks);
                println!(
                    "  {name:7}: half of frames under {:.2} ms, 99 % under {:.2} ms, up to {blocks} blocks; taken back in {back:.1} ms, drawn at once in {:.0} ms",
                    times[75],
                    times[148],
                    start.elapsed().as_secs_f64() * 1e3
                );
            }
        }
    }
}
