// SPDX-License-Identifier: Apache-2.0

//! The model of the tours: a ball, for the import with some faces turned
//! inside out. It is made here, so the tour needs no file and touches no project.

use std::path::PathBuf;

use eframe::egui_wgpu::RenderState;
use glam::{Vec2, Vec3};
use peltit_mesh::{Part, Repair, Scene};
use peltit_project::{Kind, Slot, Source};

use crate::asset::{Asset, Model};

/// Faces from pole to pole; twice as many around.
const ROWS: u32 = 16;

fn ball(rows: u32, good: bool) -> Scene {
    let columns = 2 * rows;
    let point = |row: u32, column: u32| {
        let up = std::f32::consts::PI * row as f32 / rows as f32;
        let around = std::f32::consts::TAU * (column % columns) as f32 / columns as f32;
        Vec3::new(up.sin() * around.cos(), up.cos(), up.sin() * around.sin())
    };
    let mut part = Part {
        name: "Ball".to_owned(),
        points: vec![Vec3::Y],
        ..Part::default()
    };
    for row in 1..rows {
        part.points
            .extend((0..columns).map(|column| point(row, column)));
    }
    part.points.push(Vec3::NEG_Y);
    let index = |row: u32, column: u32| match row {
        0 => 0,
        _ if row == rows => (rows - 1) * columns + 1,
        _ => 1 + (row - 1) * columns + column % columns,
    };
    for row in 0..rows {
        for column in 0..columns {
            let corner = |r: u32, c: u32| {
                let uv = Vec2::new(c as f32 / columns as f32, r as f32 / rows as f32);
                (index(r, c), uv)
            };
            let (a, b) = (corner(row, column), corner(row, column + 1));
            let (c, d) = (corner(row + 1, column + 1), corner(row + 1, column));
            let turned = !good && (4..8).contains(&row) && column % 8 < 3;
            for mut t in [[a, b, c], [a, c, d]] {
                if t[0].0 == t[1].0 || t[1].0 == t[2].0 {
                    continue;
                }
                if turned {
                    t.swap(1, 2);
                }
                let points = t.map(|(i, _)| i);
                part.triangles.push(points);
                part.uvs.push(t.map(|(_, uv)| uv));
                part.normals.push(points.map(|i| part.points[i as usize]));
                part.polygons.push(row * columns + column);
            }
        }
    }
    for p in &mut part.points {
        *p = (*p + Vec3::Y) * 0.5;
    }
    Scene {
        parts: vec![part],
        ..Scene::default()
    }
}

fn start(render: Option<RenderState>, scene: Scene) -> Asset {
    let source = Source {
        path: PathBuf::from("ball.glb"),
        more: Vec::new(),
        frame: None,
        repair: None,
        reduce: None,
    };
    let mut asset = Asset::with(Slot::Low, Model::new(source, scene));
    asset.view.render = render;
    asset
}

/// A large ball without a UV, for measurements.
#[cfg(test)]
pub fn large(rows: u32) -> Asset {
    let mut scene = ball(rows, true);
    for part in &mut scene.parts {
        part.uvs.clear();
    }
    start(None, scene)
}

/// The asset as `step` of the tour of the UV finds it.
pub fn unwrapped(render: Option<RenderState>, step: usize) -> Asset {
    let mut scene = ball(ROWS, true);
    for part in &mut scene.parts {
        part.uvs.clear();
    }
    let mut asset = start(render, scene);
    if step >= 1 {
        asset.start_uv(peltit_uv::Cut::default());
        asset.unwrap_now();
    }
    asset.uv.cutting = step >= 2;
    asset.uv.view.heat = step == 3;
    if step >= 4
        && let Some(done) = &asset.uv.done
    {
        let first = done.layout.islands.first();
        asset.uv.view.picked.extend(first.map(|i| i.key()));
    }
    asset
}

/// The reach of the rays in the tour of baking: less than the bumps need.
pub const SHORT: f32 = 0.02;

/// The ball with bumps, and a horn that only the brush can reach.
fn bumpy() -> Scene {
    let mut scene = ball(64, true);
    let horn = Vec3::new(0.35, 0.35, 0.87).normalize();
    let bumps: Vec<Vec3> = (0..14)
        .map(|i| {
            let y = 1.0 - (2.0 * i as f32 + 1.0) / 14.0;
            let around = i as f32 * 2.399_963;
            let r = (1.0 - y * y).sqrt();
            Vec3::new(r * around.cos(), y, r * around.sin())
        })
        .filter(|b| b.dot(horn) < 0.8)
        .collect();
    let dome = |far: f32, wide: f32| (1.0 - (far / wide).powi(2)).max(0.0);
    for part in &mut scene.parts {
        for p in &mut part.points {
            let out = (*p - Vec3::Y * 0.5) * 2.0;
            let bump = bumps.iter().map(|b| dome(out.distance(*b), 0.3));
            let high = 0.032 * bump.sum::<f32>() + 0.075 * dome(out.distance(horn), 0.2);
            *p += out * high;
        }
        let mut smooth = vec![Vec3::ZERO; part.points.len()];
        for t in &part.triangles {
            let [a, b, c] = t.map(|i| part.points[i as usize]);
            for i in t {
                smooth[*i as usize] += (b - a).cross(c - a);
            }
        }
        let normal = |i: u32| smooth[i as usize].normalize_or_zero();
        part.normals = part.triangles.iter().map(|t| t.map(normal)).collect();
    }
    scene
}

/// The asset as `step` of the tour of baking finds it.
pub fn baked(render: Option<RenderState>, step: usize) -> Asset {
    let source = Source {
        path: PathBuf::from("ball_high.glb"),
        more: Vec::new(),
        frame: None,
        repair: None,
        reduce: None,
    };
    let mut asset = start(render, ball(ROWS, true)).and(Slot::High, Model::new(source, bumpy()));
    let reach = |x: f32| {
        Some(peltit_bake::Reach {
            front: x,
            back: SHORT,
        })
    };
    let long = if step >= 3 { 2.0 } else { 1.0 };
    let how = peltit_bake::Settings {
        size: 1024,
        padding: 8,
        reach: reach(SHORT * long),
        ..Default::default()
    };
    asset.history.change(|p| p.set_bake(Some(how)));
    if step >= 1 {
        asset.bake_now(step < 6);
    }
    if step >= 2 {
        asset.bake.shown = crate::bake::Shown::Heat;
    }
    if step >= 4 {
        asset.bake.brush = Some(crate::brush::Brush::default());
    }
    asset
}

/// The asset as `step` of the tour of materials finds it.
pub fn dressed(render: Option<RenderState>, step: usize) -> Asset {
    let mut asset = start(render, ball(ROWS, true));
    if step >= 1 {
        let graph = peltit_material::builtin(peltit_material::Builtin::Rust);
        asset.put_on("Rust".to_owned(), graph, peltit_project::Area::All);
    }
    asset
}

/// The ball with a material, and the brush in the hand from the second step.
pub fn painted(render: Option<RenderState>, step: usize) -> Asset {
    let mut asset = start(render, ball(ROWS, true));
    let graph = peltit_material::builtin(peltit_material::Builtin::Rust);
    asset.put_on(String::new(), graph, peltit_project::Area::All);
    if step >= 1 {
        asset.start_painting();
    }
    asset
}

/// A folder for the models of the tour that runs a pipeline; gone with it.
pub struct Files(PathBuf);

impl Files {
    pub fn new() -> Option<Self> {
        let name = format!("peltit-tour-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).ok()?;
        let files = Self(folder);
        for (name, scene) in [("ball_low", ball(ROWS, true)), ("ball_high", bumpy())] {
            peltit_mesh::write::save(&files.0.join(name).with_extension("glb"), &scene).ok()?;
        }
        Some(files)
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        // Only what was put there.
        for name in ["ball_low.glb", "ball_high.glb"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// The asset as `step` of the tour of the pipeline finds it.
pub fn piped(render: Option<RenderState>, step: usize, folder: &std::path::Path) -> Asset {
    let mut asset = baked(render, 0);
    asset.history.change(|p| {
        for (slot, name) in [(Slot::Low, "ball_low.glb"), (Slot::High, "ball_high.glb")] {
            if let Some(mut source) = p.source(slot) {
                source.path = folder.join(name);
                p.set_source(slot, Some(source));
            }
        }
        if step >= 3
            && let Some(bake) = p.nodes().iter().find(|n| p.kind(n.id) == Some(Kind::Maps))
        {
            let (id, op) = (bake.id, crate::nodes::retry());
            if let Some(new) = p.add(op, [0.0; 2]) {
                p.join(id.into(), new);
            }
        }
    });
    asset
}

/// The asset as `step` of the tour of the export finds it.
pub fn exported(render: Option<RenderState>, step: usize) -> Asset {
    let mut asset = baked(render, if step >= 2 { 6 } else { 3 });
    asset.bake.brush = None;
    let graph = peltit_material::builtin(peltit_material::Builtin::Rust);
    asset.put_on("Rust".to_owned(), graph, peltit_project::Area::All);
    asset.export.open = step >= 1;
    asset
}

/// What `step` of the tour of the first asset finds if the ones before were
/// not done: nothing at first, then the ball.
pub fn first(render: Option<RenderState>, step: usize) -> Asset {
    let mut asset = match step {
        0 => Asset::default(),
        1 | 2 => baked(render.clone(), 0),
        3 => baked(render.clone(), 6),
        _ => exported(render.clone(), 2),
    };
    asset.view.render = render;
    asset.bake.brush = None;
    asset.export.open = step == 5;
    asset
}

/// The asset as `step` of the tour of the import finds it.
pub fn asset(render: Option<RenderState>, step: usize) -> Asset {
    let mut asset = start(render, ball(ROWS, false));
    if step >= 1 {
        asset.view.shading = peltit_render::Shading::Facing;
    }
    if step >= 3 {
        asset.repair_now(Repair::default());
    }
    if step >= 4 {
        asset.accept(&eframe::egui::Context::default());
    }
    asset
}

#[cfg(test)]
mod tests {
    use super::*;
    use peltit_mesh::Fault;

    #[test]
    fn the_ball_has_turned_faces_and_the_repair_turns_them() {
        let find = |asset: &Asset| -> Vec<(Fault, usize)> {
            let faults = asset.visible().into_iter();
            let faults = faults.flat_map(|m| m.findings.iter().flatten());
            faults.map(|f| (f.fault, f.triangles.len())).collect()
        };
        assert_eq!(find(&asset(None, 0)), [(Fault::Turned, 4 * 12 * 2)]);
        assert_eq!(find(&asset(None, 3)), []);
        let done = asset(None, 4);
        assert!(done.proposal.is_none() && done.history.can_undo());
    }
}
