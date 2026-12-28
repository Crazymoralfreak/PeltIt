// SPDX-License-Identifier: Apache-2.0
//! Reading, checking and repairing a model of 5 M triangles.

use std::time::Instant;

use peltit_mesh::{Format, Repair, check, parse, repair};
use peltit_probes::{ball, relief};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grid = ball(646, relief);
    // Binary STL is the simplest large file; its points come unjoined.
    let mut bytes = vec![0u8; 80];
    bytes.extend((grid.indices.len() as u32).to_le_bytes());
    for t in &grid.indices {
        bytes.extend([0; 12]);
        for &i in t {
            let p = grid.positions[i as usize] * 1000.0;
            for v in [p.x, -p.z, p.y] {
                bytes.extend(v.to_le_bytes());
            }
        }
        bytes.extend([0; 2]);
    }
    let mut start = Instant::now();
    let mut lap = |what: &str| {
        println!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
        start = Instant::now();
    };
    let scene = parse(&bytes, Format::Stl, "ball", None, None, &|| false)?;
    let part = &scene.parts[0];
    lap(&format!(
        "read {} MB, {} triangles, {} points",
        bytes.len() >> 20,
        part.triangles.len(),
        part.points.len()
    ));
    let found = check(part);
    lap("check");
    for f in &found {
        println!("  {:?}: {}", f.fault, f.triangles.len());
    }
    let (_, done) = repair(part, Repair::default());
    lap(&format!("repair {done:?}"));
    Ok(())
}
