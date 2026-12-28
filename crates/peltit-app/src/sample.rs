// SPDX-License-Identifier: Apache-2.0

//! The model of the import tour: a ball with some faces turned inside out.
//! It is made here, so the tour needs no file and touches no project.

use std::path::PathBuf;

use eframe::egui_wgpu::RenderState;
use glam::{Vec2, Vec3};
use peltit_mesh::{Part, Repair, Scene};
use peltit_project::{Slot, Source};

use crate::asset::{Asset, Model};

const ROWS: u32 = 16;
const COLUMNS: u32 = 32;

fn ball() -> Scene {
    let point = |row: u32, column: u32| {
        let up = std::f32::consts::PI * row as f32 / ROWS as f32;
        let around = std::f32::consts::TAU * (column % COLUMNS) as f32 / COLUMNS as f32;
        Vec3::new(up.sin() * around.cos(), up.cos(), up.sin() * around.sin())
    };
    let mut part = Part {
        name: "Ball".to_owned(),
        points: vec![Vec3::Y],
        ..Part::default()
    };
    for row in 1..ROWS {
        part.points
            .extend((0..COLUMNS).map(|column| point(row, column)));
    }
    part.points.push(Vec3::NEG_Y);
    let index = |row: u32, column: u32| match row {
        0 => 0,
        ROWS => (ROWS - 1) * COLUMNS + 1,
        _ => 1 + (row - 1) * COLUMNS + column % COLUMNS,
    };
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let corner = |r: u32, c: u32| {
                let uv = Vec2::new(c as f32 / COLUMNS as f32, r as f32 / ROWS as f32);
                (index(r, c), uv)
            };
            let (a, b) = (corner(row, column), corner(row, column + 1));
            let (c, d) = (corner(row + 1, column + 1), corner(row + 1, column));
            let turned = (4..8).contains(&row) && column % 8 < 3;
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
                part.polygons.push(row * COLUMNS + column);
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

/// The asset as `step` of the tour finds it.
pub fn asset(render: Option<RenderState>, step: usize) -> Asset {
    let source = Source {
        path: PathBuf::from("ball.glb"),
        frame: None,
        repair: None,
    };
    let mut asset = Asset::with(Slot::Low, Model::new(source, ball()));
    asset.view.render = render;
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
