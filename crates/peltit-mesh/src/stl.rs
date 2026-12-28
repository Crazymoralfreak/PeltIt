// SPDX-License-Identifier: Apache-2.0

//! STL, text and binary: triangles only. Its units are not known; they are
//! taken as millimetres, as 3D printing does, and Z is up.

use glam::Vec3;

use crate::{Error, MAX_COUNT, Part, Scene, damaged};

pub fn parse(bytes: &[u8]) -> Result<Scene, Error> {
    // Binary files may start with "solid" too, so their size decides.
    let count = bytes
        .get(80..84)
        .and_then(|b| b.try_into().ok())
        .map(|b| u32::from_le_bytes(b) as usize);
    let places: Vec<Vec3> = match count {
        Some(n) if n.checked_mul(50).and_then(|s| s.checked_add(84)) == Some(bytes.len()) => {
            binary(&bytes[84..])
        }
        _ if bytes.trim_ascii_start().starts_with(b"solid") => text(bytes)?,
        Some(n) if n > 0 && n.saturating_mul(50).saturating_add(84) < bytes.len() => {
            binary(&bytes[84..84 + n * 50])
        }
        _ => return Err(damaged("STL is cut short")),
    };
    if places.len() > MAX_COUNT {
        return Err(damaged("too many triangles"));
    }
    let points: Vec<Vec3> = places
        .into_iter()
        .map(|p| Vec3::new(p.x, p.z, -p.y) * 0.001)
        .collect();
    let triangles: Vec<[u32; 3]> = (0..points.len() as u32 / 3)
        .map(|t| [t * 3, t * 3 + 1, t * 3 + 2])
        .collect();
    let mut part = Part {
        polygons: (0..triangles.len() as u32).collect(),
        points,
        triangles,
        ..Part::default()
    };
    part.join_equal_points();
    Ok(Scene {
        parts: vec![part],
        ..Scene::default()
    })
}

fn binary(records: &[u8]) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(records.len() / 50 * 3);
    for record in records.as_chunks::<50>().0 {
        // The normal comes first; it is worked out from the corners anyway.
        for corner in record[12..48].as_chunks::<12>().0 {
            let v = |i: usize| {
                f32::from_le_bytes([corner[i], corner[i + 1], corner[i + 2], corner[i + 3]])
            };
            out.push(Vec3::new(v(0), v(4), v(8)));
        }
    }
    out
}

fn text(bytes: &[u8]) -> Result<Vec<Vec3>, Error> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut words = line.split_ascii_whitespace();
        if words.next() != Some("vertex") {
            continue;
        }
        let mut number = || {
            words
                .next()
                .and_then(|w| w.parse::<f32>().ok())
                .ok_or_else(|| damaged(format!("line {} is not a vertex", i + 1)))
        };
        out.push(Vec3::new(number()?, number()?, number()?));
    }
    if out.len() % 3 != 0 {
        return Err(damaged("the last triangle is cut short"));
    }
    Ok(out)
}
