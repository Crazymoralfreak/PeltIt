// SPDX-License-Identifier: Apache-2.0
//! Compares the Rust ports of MikkTSpace with the C code and with Blender.
//! `tangents DIR`, DIR holds the files of `blender_tangents.py`.

use std::time::Instant;

/// Position, normal, uv, tangent, sign.
const CORNER: usize = 12;

struct Mesh {
    corners: Vec<[f32; CORNER]>,
    out: Vec<[f32; 4]>,
}

impl Mesh {
    fn at(&self, face: usize, vert: usize) -> &[f32; CORNER] {
        &self.corners[face * 3 + vert]
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        let c = self.at(f, v);
        [c[0], c[1], c[2]]
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        let c = self.at(f, v);
        [c[3], c[4], c[5]]
    }
    fn uv(&self, f: usize, v: usize) -> [f32; 2] {
        let c = self.at(f, v);
        [c[6], c[7]]
    }
    fn faces(&self) -> usize {
        self.corners.len() / 3
    }
}

impl mikktspace::Geometry for Mesh {
    fn num_faces(&self) -> usize {
        self.faces()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::position(self, f, v)
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::normal(self, f, v)
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        self.uv(f, v)
    }
    fn set_tangent_encoded(&mut self, t: [f32; 4], f: usize, v: usize) {
        self.out[f * 3 + v] = t;
    }
}

impl bevy_mikktspace::Geometry for Mesh {
    fn num_faces(&self) -> usize {
        self.faces()
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::position(self, f, v)
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::normal(self, f, v)
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        self.uv(f, v)
    }
    fn set_tangent(&mut self, t: Option<bevy_mikktspace::TangentSpace>, f: usize, v: usize) {
        self.out[f * 3 + v] = t.map_or([1.0, 0.0, 0.0, 1.0], |t| t.tangent_encoded());
    }
}

impl mikktspace_sys::MikkTSpaceInterface for Mesh {
    fn get_num_faces(&self) -> usize {
        self.faces()
    }
    fn get_num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn get_position(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::position(self, f, v)
    }
    fn get_normal(&self, f: usize, v: usize) -> [f32; 3] {
        Mesh::normal(self, f, v)
    }
    fn get_tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        self.uv(f, v)
    }
    fn set_tspace_basic(&mut self, t: [f32; 3], sign: f32, f: usize, v: usize) {
        self.out[f * 3 + v] = [t[0], t[1], t[2], sign];
    }
}

/// Corners whose bits differ, whose sign differs, that are off by more than
/// 0.1 degree, and the largest angle in degrees.
fn compare(a: &[[f32; 4]], b: &[[f32; 4]]) -> (usize, usize, usize, f64) {
    let (mut bits, mut signs, mut off, mut worst) = (0, 0, 0, 0.0f64);
    for (a, b) in a.iter().zip(b) {
        bits += usize::from(a != b);
        signs += usize::from((a[3] < 0.0) != (b[3] < 0.0));
        let v = |t: &[f32; 4]| glam::DVec3::new(t[0].into(), t[1].into(), t[2].into());
        let angle = v(a).cross(v(b)).length().atan2(v(a).dot(v(b))).to_degrees();
        off += usize::from(angle > 0.1);
        worst = worst.max(angle);
    }
    (bits, signs, off, worst)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args().nth(1).ok_or("give the folder")?;
    for name in ["mirrored", "hard", "degenerate"] {
        let bytes = std::fs::read(format!("{dir}/{name}.bin"))?;
        let corners: Vec<[f32; CORNER]> = bytemuck::pod_collect_to_vec(&bytes);
        let blender: Vec<[f32; 4]> = corners.iter().map(|c| [c[8], c[9], c[10], c[11]]).collect();
        let n = corners.len();
        let mut mesh = Mesh {
            corners,
            out: vec![[0.0; 4]; n],
        };
        let mut results = Vec::new();
        let start = Instant::now();
        mikktspace_sys::gen_tang_space_default(&mut mesh);
        results.push(("C", start.elapsed(), mesh.out.clone()));
        mesh.out.fill([0.0; 4]);
        let start = Instant::now();
        mikktspace::generate_tangents(&mut mesh);
        results.push(("mikktspace", start.elapsed(), mesh.out.clone()));
        mesh.out.fill([0.0; 4]);
        let start = Instant::now();
        bevy_mikktspace::generate_tangents(&mut mesh).map_err(|e| format!("{e:?}"))?;
        results.push(("bevy_mikktspace", start.elapsed(), mesh.out.clone()));
        println!("{name}: {n} corners");
        for (tool, time, out) in &results {
            println!(
                "  {tool:16} {:6.1} ms  against C {:?}  against Blender {:?}",
                time.as_secs_f64() * 1e3,
                compare(&results[0].2, out),
                compare(&blender, out)
            );
        }
    }
    Ok(())
}
