// SPDX-License-Identifier: Apache-2.0
//! The whole way of UV: `uv <model or number of triangles> [few|fast] [png]`.

use std::time::Instant;

use glam::Vec2;
use peltit_mesh::{Part, Scene};
use peltit_uv::{Cut, Flatten, Settings, unwrap};

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map_or("50000", String::as_str);
    let scene = if let Ok(count) = what.parse::<usize>() {
        let mesh = peltit_probes::ball((count / 12).isqrt(), peltit_probes::relief);
        // The sides of the ball are joined, as a file reader does it.
        let mut first = std::collections::HashMap::new();
        let mut points = Vec::new();
        let names: Vec<u32> = mesh
            .positions
            .iter()
            .map(|p| {
                let p = *p;
                let key = (p * 1e5).round().as_ivec3();
                *first.entry(key).or_insert_with(|| {
                    points.push(p);
                    points.len() as u32 - 1
                })
            })
            .collect();
        let named = |t: &[u32; 3]| t.map(|i| names[i as usize]);
        Scene {
            parts: vec![Part {
                name: "Ball".into(),
                points,
                triangles: mesh.indices.iter().map(named).collect(),
                ..Part::default()
            }],
            ..Scene::default()
        }
    } else {
        peltit_mesh::load(std::path::Path::new(what), None, &|| false)?
    };
    let few = args.get(1).is_none_or(|a| a != "fast");
    println!("{} triangles", scene.triangles());
    let mut last = None;
    for (name, settings) in [
        (
            "LSCM",
            Settings {
                cut: Cut::Auto { few, sharp: true },
                flatten: Flatten::Lscm,
                ..Settings::default()
            },
        ),
        (
            "ABF",
            Settings {
                cut: Cut::Auto { few, sharp: true },
                ..Settings::default()
            },
        ),
        (
            "ABF, 16 tiles",
            Settings {
                cut: Cut::Auto { few, sharp: true },
                tiles: 16,
                ..Settings::default()
            },
        ),
    ] {
        let start = Instant::now();
        let steps = std::sync::Mutex::new(Vec::new());
        let layout = unwrap(&scene, &settings, last.as_ref(), &|x| {
            if let Ok(mut steps) = steps.lock()
                && steps.last().is_none_or(|(y, _)| x >= y + 0.1)
            {
                steps.push((x, start.elapsed().as_millis()));
            }
            true
        })?;
        println!(
            "{name}: {} ms, {} islands, {} overlap, used {:.1}%, density {:.0} px/m",
            start.elapsed().as_millis(),
            layout.islands.len(),
            layout.over.iter().filter(|o| **o).count(),
            layout.used * 100.0,
            layout.density
        );
        println!("  steps {:?}", steps.into_inner()?);
        if name == "ABF"
            && let Some(file) = args.get(2)
        {
            picture(&layout, file)?;
        }
        last = Some(layout);
    }
    Ok(())
}

fn picture(layout: &peltit_uv::Layout, file: &str) -> Result<(), Error> {
    const SIDE: usize = 1024;
    let mut rgb = vec![24u8; SIDE * SIDE * 3];
    for (n, island) in layout.islands.iter().enumerate() {
        let hue = |k: usize| (90 + (n * (37 + k * 29) + k * 80) % 150) as u8;
        for i in 0..island.corners.len() {
            let p = island.corner_uv(i).map(|p| p * SIDE as f32);
            let low = p[0].min(p[1]).min(p[2]).max(Vec2::ZERO);
            let high = p[0].max(p[1]).max(p[2]).min(Vec2::splat(SIDE as f32 - 1.0));
            for y in low.y as usize..=high.y as usize {
                for x in low.x as usize..=high.x as usize {
                    let at = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let turn = |k: usize| (p[(k + 1) % 3] - p[k]).perp_dot(at - p[k]);
                    if (0..3).all(|k| turn(k) <= 0.0) {
                        for k in 0..3 {
                            rgb[(y * SIDE + x) * 3 + k] = hue(k);
                        }
                    }
                }
            }
        }
    }
    let out = std::io::BufWriter::new(std::fs::File::create(file)?);
    let mut encoder = png::Encoder::new(out, SIDE as u32, SIDE as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
