// SPDX-License-Identifier: Apache-2.0

//! The brush for the cage: it changes how far from the Low-Poly the rays
//! begin and how they lean, right where the heat map shows trouble.

use std::sync::Arc;

use eframe::egui::{self, Pos2, Rect, Stroke, Ui, vec2};
use glam::{DVec3, Vec3};
use peltit_bake::Paint;
use peltit_i18n::Localizer;
use peltit_mesh::Scene;
use peltit_render::Camera;
use peltit_ui_kit::controls;
use peltit_ui_kit::{Icon, Palette};

use crate::asset::Asset;

/// [`Paint::spread`] that changes nothing.
const EVEN: f32 = 128.0;
/// More dots than this only slow the view down.
const DOTS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// The rays begin farther out.
    Farther,
    Nearer,
    /// The rays follow the faces rather than the smooth surface.
    Straight,
    /// Back to what the program does by itself.
    Erase,
}

impl Tool {
    const ALL: [Tool; 4] = [Tool::Farther, Tool::Nearer, Tool::Straight, Tool::Erase];

    fn name_key(self) -> &'static str {
        match self {
            Tool::Farther => "brush-farther",
            Tool::Nearer => "brush-nearer",
            Tool::Straight => "brush-straight",
            Tool::Erase => "brush-erase",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Tool::Farther => Icon::PLUS,
            Tool::Nearer => Icon::MINUS,
            Tool::Straight => Icon::STRAIGHT,
            Tool::Erase => Icon::ERASER,
        }
    }
}

pub struct Brush {
    pub tool: Tool,
    /// Against the size of the model.
    pub size: f32,
    /// What the stroke under way has made of the paint, by part and point.
    stroke: Option<Stroked>,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            tool: Tool::Farther,
            size: 0.12,
            stroke: None,
        }
    }
}

struct Stroked {
    spread: Vec<Vec<f32>>,
    lean: Vec<Vec<f32>>,
}

impl Stroked {
    fn new(scene: &Scene, paint: Option<&Paint>) -> Self {
        let read = |list: Option<&Arc<Vec<Vec<u8>>>>, empty: f32| -> Vec<Vec<f32>> {
            let parts = scene.parts.iter().enumerate();
            let one = |(i, part): (usize, &peltit_mesh::Part)| {
                let old = list.and_then(|l| l.get(i));
                let at = |p: usize| old.and_then(|o| o.get(p)).map_or(empty, |v| f32::from(*v));
                (0..part.points.len()).map(at).collect()
            };
            parts.map(one).collect()
        };
        Self {
            spread: read(paint.map(|p| &p.spread), EVEN),
            lean: read(paint.map(|p| &p.lean), 0.0),
        }
    }

    /// One touch at `at` of a brush of `radius`; `force` 1 is all the way.
    fn dab(&mut self, scene: &Scene, tool: Tool, at: (usize, u32, Vec3), radius: f32, force: f32) {
        let mut near = false;
        for (i, part) in scene.parts.iter().enumerate() {
            for (k, p) in part.points.iter().enumerate() {
                let far = p.distance(at.2) / radius;
                if far < 1.0 {
                    near = true;
                    let soft = 1.0 - far * far;
                    self.touch(tool, (i, k), force * soft * soft);
                }
            }
        }
        // Between the points of large faces the brush still does something.
        let corners = scene.parts.get(at.0);
        let corners = corners.and_then(|p| Some((p, p.triangles.get(at.1 as usize)?)));
        if let Some((part, corners)) = corners.filter(|_| !near) {
            let far = |i: &u32| {
                let p = part.points.get(*i as usize);
                p.map_or(f32::MAX, |p| p.distance_squared(at.2))
            };
            let place = |i: &u32| part.points.get(*i as usize).copied();
            let nearest = corners.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
            let Some(spot) = nearest.and_then(place) else {
                return;
            };
            // All points in that place: the surface must not tear.
            for (i, part) in scene.parts.iter().enumerate() {
                for (k, p) in part.points.iter().enumerate() {
                    if *p == spot {
                        self.touch(tool, (i, k), force);
                    }
                }
            }
        }
    }

    fn touch(&mut self, tool: Tool, (part, point): (usize, usize), force: f32) {
        let spread = &mut self.spread[part][point];
        let lean = &mut self.lean[part][point];
        let toward = |v: &mut f32, to: f32| *v += (to - *v) * force.min(1.0);
        match tool {
            Tool::Farther => *spread = (*spread + 127.0 * force).min(255.0),
            Tool::Nearer => *spread = (*spread - 127.0 * force).max(1.0),
            Tool::Straight => *lean = (*lean + 255.0 * force).min(255.0),
            Tool::Erase => {
                toward(spread, EVEN);
                toward(lean, 0.0);
            }
        }
    }

    fn paint(&self, scene: &Scene) -> Paint {
        let pack = |list: &Vec<Vec<f32>>, empty: f32| {
            let all: Vec<Vec<u8>> = list
                .iter()
                .map(|p| p.iter().map(|v| v.round() as u8).collect())
                .collect();
            let touched = all.iter().flatten().any(|v| f32::from(*v) != empty);
            Arc::new(if touched { all } else { Vec::new() })
        };
        let (spread, lean) = (pack(&self.spread, EVEN), pack(&self.lean, 0.0));
        if spread.is_empty() && lean.is_empty() {
            return Paint::default();
        }
        Paint {
            shape: peltit_uv::shape(scene),
            spread,
            lean,
        }
    }
}

/// The brush on the model. `under`: the part, triangle and point under the
/// pointer.
pub fn work(
    ui: &Ui,
    response: &egui::Response,
    asset: &mut Asset,
    under: Option<(usize, u32, Vec3)>,
) {
    let Some(low) = asset.low() else { return };
    let (scene, size) = (Arc::clone(&low.scene), low.surface.sphere().1 as f32);
    let paint = asset.history.now().bake().map(|b| b.paint.clone());
    let Some(brush) = &mut asset.bake.brush else {
        return;
    };
    let held = response.is_pointer_button_down_on()
        && ui.input(|i| i.pointer.primary_down() && !i.modifiers.alt);
    if held {
        let fresh = brush.stroke.is_none();
        let stroke = brush.stroke.get_or_insert_with(|| {
            let shape = peltit_uv::shape(&scene);
            Stroked::new(&scene, paint.as_ref().filter(|p| p.shape == shape))
        });
        if let Some(at) = under {
            // A single click counts for a tenth of a second.
            let time = ui.input(|i| i.stable_dt).min(0.05);
            let force = if fresh { 0.1 } else { time } * 1.5;
            stroke.dab(&scene, brush.tool, at, size * brush.size, force);
        }
        ui.ctx().request_repaint();
    } else if let Some(stroke) = brush.stroke.take() {
        let paint = stroke.paint(&scene);
        let before = asset.history.now().bake().map(|b| b.paint.clone());
        if before.as_ref() != Some(&paint) {
            asset.change_bake(|s| s.paint = paint);
            asset.start_bake(true);
        }
    }
}

/// The ring of the brush and a dot on every point it changed.
pub fn paint(
    ui: &Ui,
    rect: Rect,
    asset: &Asset,
    camera: &Camera,
    pointer: Option<(Pos2, Vec3)>,
    p: &Palette,
) {
    let (Some(brush), Some(low)) = (&asset.bake.brush, asset.low()) else {
        return;
    };
    let painter = ui.painter_at(rect);
    let project = camera.projector(f64::from(rect.width()), f64::from(rect.height()));
    let place = |at: Vec3| -> Option<Pos2> {
        let v = project(at.as_dvec3())?;
        Some(rect.center() + vec2(v.x as f32, v.y as f32))
    };
    let stored;
    let stroke = match &brush.stroke {
        Some(stroke) => stroke,
        None => {
            let paint = asset.history.now().bake().map(|b| &b.paint);
            let paint = paint.filter(|p| !p.spread.is_empty() || !p.lean.is_empty());
            let Some(paint) = paint.filter(|p| p.shape == peltit_uv::shape(&low.scene)) else {
                return ring(
                    &painter,
                    camera,
                    brush,
                    low.surface.sphere().1,
                    pointer,
                    &place,
                    p,
                );
            };
            stored = Stroked::new(&low.scene, Some(paint));
            &stored
        }
    };
    let mut left = DOTS;
    for (i, part) in low.scene.parts.iter().enumerate() {
        for (k, at) in part.points.iter().enumerate() {
            let (spread, lean) = (stroke.spread[i][k] - EVEN, stroke.lean[i][k]);
            let force = (spread.abs() / 127.0).max(lean / 255.0);
            if force < 0.02 || left == 0 {
                continue;
            }
            left -= 1;
            let tone = match spread {
                s if s > 1.0 => p.warning,
                s if s < -1.0 => p.accent,
                _ => p.success,
            };
            if let Some(at) = place(*at) {
                painter.circle(at, 2.0 + 3.0 * force, tone, Stroke::new(1.0, p.surface));
            }
        }
    }
    ring(
        &painter,
        camera,
        brush,
        low.surface.sphere().1,
        pointer,
        &place,
        p,
    );
}

fn ring(
    painter: &egui::Painter,
    camera: &Camera,
    brush: &Brush,
    size: f64,
    pointer: Option<(Pos2, Vec3)>,
    place: &dyn Fn(Vec3) -> Option<Pos2>,
    p: &Palette,
) {
    let Some((at, on)) = pointer else { return };
    let (right, _) = camera.right_up();
    let side: DVec3 = right * size * f64::from(brush.size);
    let Some(edge) = place(on + side.as_vec3()) else {
        return;
    };
    let radius = edge.distance(at).max(3.0);
    painter.circle_stroke(at, radius, Stroke::new(3.0, p.surface));
    painter.circle_stroke(at, radius, Stroke::new(1.5, p.text));
}

/// The tools of the brush over the model.
pub fn tools(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let painted = asset
        .history
        .now()
        .bake()
        .is_some_and(|b| b.paint != Paint::default());
    let Some(brush) = &mut asset.bake.brush else {
        return;
    };
    for tool in Tool::ALL {
        let name = tr.tr(tool.name_key());
        if controls::icon_button(ui, tool.icon(), &name, brush.tool == tool).clicked() {
            brush.tool = tool;
        }
    }
    let name = tr.tr("brush-size");
    let mut percent = brush.size * 100.0;
    let slider = egui::Slider::new(&mut percent, 2.0..=60.0).show_value(false);
    let slider = ui.add(slider).on_hover_text(&name);
    ui.ctx()
        .accesskit_node_builder(slider.id, |n| n.set_label(name));
    brush.size = percent / 100.0;
    if painted {
        let clear = tr.tr("brush-clear");
        if controls::icon_button(ui, Icon::TRASH, &clear, false).clicked() {
            asset.change_bake(|s| s.paint = Paint::default());
            asset.start_bake(true);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use peltit_mesh::Part;

    fn square() -> Scene {
        let part = Part {
            points: vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y, Vec3::X],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            ..Part::default()
        };
        Scene {
            parts: vec![part],
            ..Scene::default()
        }
    }

    #[test]
    fn the_brush_reaches_points_and_goes_back() {
        let scene = square();
        let mut s = Stroked::new(&scene, None);
        assert_eq!(s.paint(&scene), Paint::default());
        let at = (0, 0, Vec3::X * 0.9);
        s.dab(&scene, Tool::Farther, at, 0.3, 0.5);
        let paint = s.paint(&scene);
        // Both points in the same place, no other.
        assert!(paint.spread[0][1] > 150 && paint.spread[0][1] == paint.spread[0][4]);
        assert_eq!(paint.spread[0][0], 128);
        // Read back it goes on from there.
        let mut s = Stroked::new(&scene, Some(&paint));
        s.dab(&scene, Tool::Erase, (0, 0, Vec3::X), 0.3, 1.0);
        assert_eq!(s.paint(&scene), Paint::default());
    }

    #[test]
    fn a_small_brush_in_a_large_face_takes_the_nearest_point() {
        let scene = square();
        let mut s = Stroked::new(&scene, None);
        s.dab(&scene, Tool::Straight, (0, 0, Vec3::X * 0.7), 0.01, 0.5);
        let paint = s.paint(&scene);
        assert!(paint.spread.is_empty());
        assert_eq!((paint.lean[0][1], paint.lean[0][4]), (128, 128));
    }
}
