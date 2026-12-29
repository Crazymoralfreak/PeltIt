// SPDX-License-Identifier: Apache-2.0

//! What every canvas with nodes shares: the view that is moved and scaled,
//! joints, sockets, the small map and words that scale along.

use eframe::egui::{
    self, Color32, FontId, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use peltit_ui_kit::Palette;
use peltit_ui_kit::controls::{self, Button};

use crate::parameters::row;
use crate::uv_card::number;

pub const ZOOM: std::ops::RangeInclusive<f32> = 0.2..=2.0;
/// Below this zoom the nodes carry no words.
pub const SMALL: f32 = 0.4;
/// The height of the tools along the top.
pub const TOOLS: f32 = 48.0;

/// The points from the middle of the canvas to the screen and back.
#[derive(Clone, Copy)]
pub struct Frame {
    pub start: Vec2,
    pub zoom: f32,
}

impl Frame {
    /// The canvas as it is, neither moved nor scaled.
    pub const PLAIN: Frame = Frame {
        start: Vec2::ZERO,
        zoom: 1.0,
    };

    pub fn pos(self, at: [f32; 2]) -> Pos2 {
        (self.start + Vec2::from(at) * self.zoom).to_pos2()
    }

    pub fn back(self, at: Pos2) -> [f32; 2] {
        ((at.to_vec2() - self.start) / self.zoom).into()
    }

    pub fn rect(self, at: [f32; 2], size: Vec2) -> Rect {
        Rect::from_min_size(self.pos(at), size * self.zoom)
    }
}

/// What part of the canvas is seen.
pub struct View {
    pub pan: Vec2,
    pub zoom: f32,
    /// The corner from which a frame is drawn around nodes.
    pub corner: Option<Pos2>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            corner: None,
        }
    }
}

impl View {
    pub fn frame(&self, room: Rect) -> Frame {
        Frame {
            start: room.min.to_vec2() + self.pan,
            zoom: self.zoom,
        }
    }

    /// Shows `all` as a whole.
    pub fn fit(&mut self, all: Option<Rect>, room: Rect) {
        let Some(all) = all else {
            return;
        };
        let size = room.size() - vec2(0.0, TOOLS);
        let zoom = (size / (all.size() + Vec2::splat(40.0))).min_elem();
        self.zoom = zoom.clamp(*ZOOM.start(), 1.0);
        self.pan = size / 2.0 + vec2(0.0, TOOLS) - all.center().to_vec2() * self.zoom;
    }

    /// Moves and scales the canvas. `over`: the wheel belongs to it.
    pub fn steer(&mut self, ui: &Ui, room: Rect, ground: &egui::Response, over: bool) {
        let (zoom, scroll, shift, at, hand) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta(),
                i.modifiers.shift,
                i.pointer.hover_pos(),
                i.pointer.middle_down(),
            )
        });
        if let Some(at) = at.filter(|_| over) {
            // The wheel scales, as in other programs with nodes.
            let zoom = zoom * (scroll.y * 0.002).exp();
            if zoom != 1.0 {
                let new = (self.zoom * zoom).clamp(*ZOOM.start(), *ZOOM.end());
                let middle = at - room.min;
                self.pan = middle - (middle - self.pan) * (new / self.zoom);
                self.zoom = new;
            }
            if hand {
                self.pan += ui.input(|i| i.pointer.delta());
            }
        }
        if ground.drag_started_by(egui::PointerButton::Primary) && shift {
            self.corner = ui.input(|i| i.pointer.press_origin());
        }
        if ground.dragged_by(egui::PointerButton::Primary) && self.corner.is_none() {
            self.pan += ground.drag_delta();
        }
    }

    /// Draws the frame around nodes; it is given back once it is let go.
    pub fn catch(&mut self, ui: &Ui, painter: &Painter, p: &Palette) -> Option<Rect> {
        let to = ui.input(|i| i.pointer.interact_pos())?;
        let area = Rect::from_two_pos(self.corner?, to);
        let fill = p.accent.gamma_multiply(0.12);
        let line = Stroke::new(1.0, p.accent);
        painter.rect(area, 2.0, fill, line, StrokeKind::Inside);
        if ui.input(|i| i.pointer.primary_down()) {
            return None;
        }
        self.corner = None;
        Some(area)
    }

    /// The small map in the corner, while not everything is seen.
    pub fn minimap(
        &mut self,
        ui: &Ui,
        room: Rect,
        all: Option<Rect>,
        nodes: impl Iterator<Item = (Rect, Color32)>,
        p: &Palette,
    ) {
        let Some(all) = all.filter(|_| room.width() > 520.0 && room.height() > 260.0) else {
            return;
        };
        let place = Rect::from_min_size(room.max - vec2(172.0, 122.0), vec2(160.0, 110.0));
        let seen = Rect::from_min_size((-self.pan / self.zoom).to_pos2(), room.size() / self.zoom);
        if seen.contains_rect(all) {
            return;
        }
        let world = all.union(seen).expand(20.0);
        let scale = (place.size() / world.size()).min_elem();
        let to = |r: Rect| {
            let start = place.center() + (r.min - world.center()) * scale;
            Rect::from_min_size(start, r.size() * scale)
        };
        let painter = ui.painter_at(place);
        painter.rect(
            place,
            6.0,
            p.surface_raised.gamma_multiply(0.94),
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        for (rect, ink) in nodes {
            painter.rect_filled(to(rect), 1.0, ink);
        }
        let line = Stroke::new(1.5, p.accent);
        painter.rect_stroke(to(seen), 2.0, line, StrokeKind::Inside);
        let id = ui.scope_id().with("minimap");
        let response = ui.interact(place, id, Sense::click_and_drag());
        if let Some(at) = response.interact_pointer_pos() {
            let middle = world.center() + (at - place.center()) / scale;
            self.pan = room.size() / 2.0 - middle.to_vec2() * self.zoom;
        }
    }
}

fn curve(from: Pos2, to: Pos2) -> [Pos2; 4] {
    let bend = ((to.x - from.x).abs() * 0.5).clamp(24.0, 160.0);
    [from, from + vec2(bend, 0.0), to - vec2(bend, 0.0), to]
}

pub fn joint(painter: &Painter, from: Pos2, to: Pos2, stroke: Stroke) {
    let line = egui::epaint::CubicBezierShape::from_points_stroke(
        curve(from, to),
        false,
        Color32::default(),
        stroke,
    );
    painter.add(line);
}

/// A joint that says where the work goes, not what is given.
pub fn dashed(painter: &Painter, points: [Pos2; 4], stroke: Stroke, zoom: f32) {
    let line = egui::epaint::CubicBezierShape::from_points_stroke(
        points,
        false,
        Color32::default(),
        stroke,
    );
    let (dash, gap) = (6.0 * zoom.max(0.5), 5.0 * zoom.max(0.5));
    let points = line.flatten(Some(0.5));
    painter.extend(egui::Shape::dashed_line(&points, stroke, dash, gap));
}

pub fn dashed_joint(painter: &Painter, from: Pos2, to: Pos2, stroke: Stroke, zoom: f32) {
    dashed(painter, curve(from, to), stroke, zoom);
}

/// Shapes tell the kinds apart as well as colours do.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Round,
    Square,
    Diamond,
}

pub fn port(painter: &Painter, at: Pos2, mark: Mark, ink: Color32, fill: Color32, zoom: f32) {
    let r = 5.5 * zoom.max(0.6);
    let line = Stroke::new(1.5, ink);
    match mark {
        Mark::Square => {
            let square = Rect::from_center_size(at, Vec2::splat(r * 1.8));
            painter.rect(square, 1.0, fill, line, StrokeKind::Middle);
        }
        Mark::Diamond => {
            let r = r * 1.25;
            let points = vec![
                at - vec2(0.0, r),
                at + vec2(r, 0.0),
                at + vec2(0.0, r),
                at - vec2(r, 0.0),
            ];
            painter.add(egui::Shape::convex_polygon(points, fill, line));
        }
        Mark::Round => {
            painter.circle(at, r, fill, line);
        }
    }
}

pub fn dots(painter: &Painter, room: Rect, frame: Frame, p: &Palette) {
    let mut step = 24.0 * frame.zoom;
    while step < 16.0 {
        step *= 2.0;
    }
    let first = |start: f32, low: f32| low + (start - low).rem_euclid(step);
    let ink = p.border.gamma_multiply(0.7);
    let mut mesh = egui::Mesh::default();
    let mut y = first(frame.start.y, room.top());
    while y < room.bottom() {
        let mut x = first(frame.start.x, room.left());
        while x < room.right() {
            let dot = Rect::from_center_size(pos2(x, y), Vec2::splat(1.5));
            mesh.add_colored_rect(dot, ink);
            x += step;
        }
        y += step;
    }
    painter.add(mesh);
}

/// One line of words, cut off at `width`. `at` is its left end, or the right
/// one for `right`; gives how wide it is on the screen.
pub fn write(
    painter: &Painter,
    at: Pos2,
    text: &str,
    font: FontId,
    ink: Color32,
    width: f32,
    right: bool,
) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    let galley = painter.layout_job(job);
    let wide = galley.size().x;
    let left = if right { at.x - wide } else { at.x };
    painter.galley(pos2(left, at.y), galley, ink);
    wide
}

/// A button with what is chosen that opens the others.
pub fn pick<T: Copy + PartialEq>(
    ui: &mut Ui,
    label: &str,
    now: &mut T,
    all: &[T],
    name: impl Fn(T) -> String,
) {
    row(ui, |ui| {
        controls::hint(ui, label);
        let button = ui.add(Button::new(name(*now)).icon(peltit_ui_kit::Icon::DOWN));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(200.0);
            for one in all {
                if controls::menu_item(ui, &name(*one), one == now).clicked() {
                    *now = *one;
                }
            }
        });
    });
}

pub fn whole(ui: &mut Ui, label: &str, now: &mut u32, most: u32) {
    row(ui, |ui| {
        let range = 1.0..=f64::from(most);
        if let Some(n) = number(ui, label, f64::from(*now), range, 0) {
            *now = n.round() as u32;
        }
    });
}
