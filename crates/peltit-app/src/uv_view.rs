// SPDX-License-Identifier: Apache-2.0

//! The panel with the map: islands are looked at, picked, moved and cut.

use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, Key, Mesh, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Ui, vec2,
};
use glam::Vec2;
use peltit_i18n::Localizer;
use peltit_project::Slot;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_ui_kit::{Icon, Palette};
use peltit_uv::{Align, Cut, Edge};

use crate::asset::Asset;
use crate::tour::{self, Target};
use crate::unwrap::{Delta, Place, Unwrapped, on_model};

/// The name of an island: its part and first triangle.
type Key2 = (u32, u32);

/// More lines than this between polygons would be a solid colour.
const INNER_LIMIT: usize = 8_000;
/// With more triangles than this, their colours run into each other.
const FLAT_LIMIT: usize = 20_000;
/// How far the pointer may be from an edge or a handle, in points.
const REACH: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Move,
    Turn,
    Scale,
    /// A frame around what to pick.
    Frame,
}

struct Drag {
    grip: Grip,
    /// Where it began, on the map.
    from: Vec2,
    islands: Vec<usize>,
    pivot: Vec2,
}

/// Islands shown moved until their layout is ready.
pub struct Preview {
    islands: Vec<usize>,
    delta: Delta,
}

pub struct UvView {
    centre: Vec2,
    /// Points in a side of the map.
    zoom: f32,
    pub fit: bool,
    pub heat: bool,
    pub picked: BTreeSet<Key2>,
    hidden: BTreeSet<Key2>,
    drag: Option<Drag>,
    pub preview: Option<Preview>,
    /// The edge the open menu is about.
    menu_edge: Option<(usize, Edge)>,
}

impl Default for UvView {
    fn default() -> Self {
        Self {
            centre: Vec2::splat(0.5),
            zoom: 300.0,
            fit: true,
            heat: false,
            picked: BTreeSet::new(),
            hidden: BTreeSet::new(),
            drag: None,
            preview: None,
            menu_edge: None,
        }
    }
}

/// What a button, a key or the menu asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Pack,
    Straighten,
    Turn,
    Mirror,
    Align(Align),
    Spread,
    Hide,
    ShowAll,
    PickAll,
    PickNone,
    Cut,
    Weld,
    Nudge(Vec2),
}

fn align_key(how: Align) -> &'static str {
    match how {
        Align::Left => "uv-align-left",
        Align::Middle => "uv-align-middle",
        Align::Right => "uv-align-right",
        Align::Top => "uv-align-top",
        Align::Centre => "uv-align-centre",
        Align::Bottom => "uv-align-bottom",
    }
}

impl UvView {
    /// Forgets islands that a new layout does not have.
    pub fn refresh(&mut self, done: &Unwrapped) {
        let keys: BTreeSet<Key2> = done.layout.islands.iter().map(|i| i.key()).collect();
        self.picked.retain(|k| keys.contains(k));
        self.hidden.retain(|k| keys.contains(k));
        self.drag = None;
    }

    pub(crate) fn to_screen(&self, rect: Rect, p: Vec2) -> Pos2 {
        let v = (p - self.centre) * self.zoom;
        rect.center() + vec2(v.x, v.y)
    }

    fn to_map(&self, rect: Rect, p: Pos2) -> Vec2 {
        let v = p - rect.center();
        self.centre + Vec2::new(v.x, v.y) / self.zoom
    }

    /// Shows all tiles.
    fn frame(&mut self, rect: Rect, tiles: u32) {
        let wide = tiles.clamp(1, 10) as f32;
        let tall = tiles.max(1).div_ceil(10) as f32;
        self.centre = Vec2::new(wide / 2.0, 1.0 - tall / 2.0);
        // Room for the tools above and the line below.
        let room = rect.size() - vec2(24.0, 100.0);
        self.zoom = (room.x / wide).min(room.y / tall).max(40.0);
    }

    fn navigate(&mut self, ui: &Ui, response: &egui::Response, rect: Rect) {
        use egui::PointerButton::{Middle, Secondary};
        if response.dragged_by(Middle) || response.dragged_by(Secondary) {
            let by = response.drag_delta();
            self.centre -= Vec2::new(by.x, by.y) / self.zoom;
        }
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.0025).exp();
            if factor != 1.0 {
                // What is under the pointer stays there.
                let held = self.to_map(rect, at);
                self.zoom = (self.zoom * factor).clamp(20.0, 200_000.0);
                self.centre += held - self.to_map(rect, at);
            }
        }
        let far = Vec2::splat(200.0);
        self.centre = self.centre.clamp(-far, far);
    }

    fn shown(&self, done: &Unwrapped, i: usize) -> bool {
        !self.hidden.contains(&done.layout.islands[i].key())
    }

    fn picked_places(&self, done: &Unwrapped) -> Vec<usize> {
        let list = done.layout.islands.iter().enumerate();
        list.filter(|(_, n)| self.picked.contains(&n.key()))
            .map(|(i, _)| i)
            .collect()
    }

    /// The move an island is shown with.
    fn delta(&self, i: usize) -> Option<Delta> {
        let p = self.preview.as_ref()?;
        p.islands.contains(&i).then_some(p.delta)
    }

    /// The island under `at` and its triangle.
    fn hit(&self, done: &Unwrapped, at: Vec2) -> Option<(usize, usize)> {
        let islands = &done.layout.islands;
        // Picked ones lie on top.
        let order = (0..islands.len()).rev();
        let (top, rest): (Vec<_>, Vec<_>) =
            order.partition(|&i| self.picked.contains(&islands[i].key()));
        top.into_iter().chain(rest).find_map(|i| {
            let s = &done.sketch[i];
            let inside = at.cmpge(s.low).all() && at.cmple(s.high).all();
            if !inside || !self.shown(done, i) {
                return None;
            }
            let t = (0..islands[i].corners.len()).find(|&t| {
                let [a, b, c] = islands[i].corner_uv(t);
                let side = |a: Vec2, b: Vec2| (b - a).perp_dot(at - a);
                let s = [side(a, b), side(b, c), side(c, a)];
                s.iter().all(|x| *x >= 0.0) || s.iter().all(|x| *x <= 0.0)
            })?;
            Some((i, t))
        })
    }

    /// The edge of the model close to `at`.
    fn edge_at(&self, done: &Unwrapped, at: Vec2) -> Option<(usize, Edge)> {
        let (i, t) = self.hit(done, at)?;
        let island = &done.layout.islands[i];
        let number = island.part as usize;
        let part = done.model.scene.parts.get(number)?;
        let (triangle, uv) = (island.triangles[t], island.corner_uv(t));
        let on = on_model(part, triangle, uv, at)?;
        let edge = done.nets.get(number)?.nearest(part, triangle, on)?;
        // Close on the screen, not on the model.
        let names = island.corners[t].map(|c| island.points[c as usize]);
        let ends = edge.map(|p| names.iter().position(|n| *n == p));
        let (a, b) = (uv[ends[0]?], uv[ends[1]?]);
        let along = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-20)).clamp(0.0, 1.0);
        let far = a.lerp(b, along).distance(at) * self.zoom;
        (far < REACH).then_some((number, edge))
    }

    /// The box around the picked islands as they are shown.
    fn frame_of(&self, done: &Unwrapped, islands: &[usize]) -> Option<(Vec2, Vec2)> {
        let mut out: Option<(Vec2, Vec2)> = None;
        for &i in islands {
            let delta = self.delta(i);
            for p in &done.layout.islands[i].uv {
                let p = delta.map_or(*p, |d| d.apply(*p));
                let (l, h) = out.unwrap_or((p, p));
                out = Some((l.min(p), h.max(p)));
            }
        }
        out
    }

    fn paint(&self, ui: &Ui, rect: Rect, done: &Unwrapped, p: &Palette) {
        let painter = ui.painter_at(rect);
        let islands = &done.layout.islands;
        let window = {
            let (a, b) = (self.to_map(rect, rect.min), self.to_map(rect, rect.max));
            move |low: Vec2, high: Vec2| low.cmple(b).all() && high.cmpge(a).all()
        };
        let seen: Vec<usize> = (0..islands.len())
            .filter(|&i| {
                let s = &done.sketch[i];
                self.shown(done, i) && (self.delta(i).is_some() || window(s.low, s.high))
            })
            .collect();
        // Picked ones on top.
        let is_picked = |i: usize| self.picked.contains(&islands[i].key());
        let (top, rest): (Vec<_>, Vec<_>) = seen.into_iter().partition(|&i| is_picked(i));
        let order: Vec<usize> = rest.into_iter().chain(top).collect();
        let place = |i: usize| -> Vec<Pos2> {
            let delta = self.delta(i);
            let uv = islands[i].uv.iter();
            uv.map(|p| self.to_screen(rect, delta.map_or(*p, |d| d.apply(*p))))
                .collect()
        };
        let places: Vec<Vec<Pos2>> = order.iter().map(|&i| place(i)).collect();
        let count: usize = order.iter().map(|&i| islands[i].corners.len()).sum();
        let heat = |s: f32| peltit_ui_kit::heat_colour(s.max(1.0).log2());
        let mut fill = Mesh::default();
        for (&i, points) in order.iter().zip(&places) {
            let first = fill.vertices.len() as u32;
            if self.heat && count <= FLAT_LIMIT {
                for (t, s) in islands[i].corners.iter().zip(&done.sketch[i].stretch) {
                    let tone = heat(*s);
                    let at = fill.vertices.len() as u32;
                    for c in t {
                        fill.colored_vertex(points[*c as usize], tone);
                    }
                    fill.add_triangle(at, at + 1, at + 2);
                }
                continue;
            }
            let tone = match (done.layout.over[i], is_picked(i)) {
                (true, on) => p.danger.gamma_multiply(if on { 0.55 } else { 0.35 }),
                (false, true) => p.accent.gamma_multiply(0.5),
                (false, false) => p.accent.gamma_multiply(0.2),
            };
            for (at, s) in points.iter().zip(&done.sketch[i].soft) {
                fill.colored_vertex(*at, if self.heat { heat(*s) } else { tone });
            }
            for t in &islands[i].corners {
                fill.add_triangle(first + t[0], first + t[1], first + t[2]);
            }
        }
        painter.add(Shape::mesh(Arc::new(fill)));

        let mut lines = Vec::new();
        let inner: usize = order.iter().map(|&i| done.sketch[i].inner.len()).sum();
        if inner <= INNER_LIMIT {
            let thin = Stroke::new(0.5, p.text_muted.gamma_multiply(0.55));
            for (&i, points) in order.iter().zip(&places) {
                for [a, b] in &done.sketch[i].inner {
                    let ends = [points[*a as usize], points[*b as usize]];
                    // Shorter lines only blur.
                    if ends[0].distance_sq(ends[1]) > 9.0 {
                        lines.push(Shape::line_segment(ends, thin));
                    }
                }
            }
        }
        for (&i, points) in order.iter().zip(&places) {
            let tone = if done.layout.over[i] {
                p.danger
            } else {
                p.accent
            };
            let tone = if self.heat { p.text } else { tone };
            let line = Stroke::new(if is_picked(i) { 2.0 } else { 1.2 }, tone);
            for [a, b] in &done.sketch[i].border {
                lines.push(Shape::line_segment(
                    [points[*a as usize], points[*b as usize]],
                    line,
                ));
            }
        }
        painter.extend(lines);
    }

    /// An edge of the model wherever it is on the map.
    fn paint_edge(&self, ui: &Ui, rect: Rect, done: &Unwrapped, at: (usize, Edge), tone: Color32) {
        let painter = ui.painter_at(rect);
        for (i, island) in done.layout.islands.iter().enumerate() {
            if island.part as usize != at.0 || !self.shown(done, i) {
                continue;
            }
            for t in &island.corners {
                let name = |k: usize| island.points[t[k] as usize];
                for k in 0..3 {
                    let l = (k + 1) % 3;
                    if peltit_uv::edge(name(k), name(l)) == at.1 {
                        let end = |k: usize| self.to_screen(rect, island.uv[t[k] as usize]);
                        painter.line_segment([end(k), end(l)], Stroke::new(3.5, tone));
                    }
                }
            }
        }
    }

    fn paint_tiles(&self, ui: &Ui, rect: Rect, tiles: u32, p: &Palette) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, p.surface_sunken);
        for tile in 0..tiles {
            let corner = peltit_uv::tile_corner(tile);
            let square = Rect::from_min_max(
                self.to_screen(rect, corner),
                self.to_screen(rect, corner + 1.0),
            );
            if !square.intersects(rect) {
                continue;
            }
            painter.rect_filled(square, 0.0, p.surface);
            // Finer lines as they come apart.
            let parts = if self.zoom > 1600.0 { 16 } else { 4 };
            for i in 1..parts {
                let t = i as f32 / parts as f32;
                let line = Stroke::new(1.0, p.divider());
                let (x, y) = (
                    egui::lerp(square.x_range(), t),
                    egui::lerp(square.y_range(), t),
                );
                painter.vline(x, square.y_range(), line);
                painter.hline(square.x_range(), y, line);
            }
            let line = Stroke::new(1.0, p.border);
            painter.rect_stroke(square, 0.0, line, egui::StrokeKind::Outside);
            if tiles > 1 {
                painter.text(
                    square.left_bottom() + vec2(6.0, -6.0),
                    egui::Align2::LEFT_BOTTOM,
                    (1001 + tile).to_string(),
                    egui::FontId::proportional(12.0),
                    p.text_muted,
                );
            }
        }
    }
}

/// The frame around picked islands with its handles.
struct Handles {
    frame: Rect,
    turn: Pos2,
}

impl Handles {
    fn new(view: &UvView, rect: Rect, (low, high): (Vec2, Vec2)) -> Self {
        let frame = Rect::from_min_max(view.to_screen(rect, low), view.to_screen(rect, high));
        let frame = frame.expand(5.0);
        Self {
            frame,
            turn: frame.center_top() - vec2(0.0, 22.0),
        }
    }

    fn corners(&self) -> [Pos2; 4] {
        let f = &self.frame;
        [
            f.left_top(),
            f.right_top(),
            f.right_bottom(),
            f.left_bottom(),
        ]
    }

    fn grip(&self, at: Pos2) -> Option<Grip> {
        if at.distance(self.turn) < REACH + 3.0 {
            return Some(Grip::Turn);
        }
        let near = |c: &Pos2| at.distance(*c) < REACH;
        self.corners().iter().any(near).then_some(Grip::Scale)
    }

    fn paint(&self, painter: &egui::Painter, p: &Palette) {
        let line = Stroke::new(1.0, p.accent);
        painter.rect_stroke(self.frame, 0.0, line, egui::StrokeKind::Middle);
        painter.line_segment([self.frame.center_top(), self.turn], line);
        painter.circle(self.turn, 5.5, p.surface_raised, Stroke::new(1.5, p.accent));
        for c in self.corners() {
            let square = Rect::from_center_size(c, vec2(8.0, 8.0));
            painter.rect(
                square,
                1.0,
                p.surface_raised,
                Stroke::new(1.5, p.accent),
                egui::StrokeKind::Middle,
            );
        }
    }
}

/// How far a drag has gone, with the keys that hold it straight.
fn pull(drag: &Drag, now: Vec2, modifiers: Modifiers) -> Delta {
    let mut by = now - drag.from;
    match drag.grip {
        Grip::Turn => {
            let mut turn = (drag.from - drag.pivot).angle_to(now - drag.pivot);
            if modifiers.command {
                let step = std::f32::consts::PI / 12.0;
                turn = (turn / step).round() * step;
            }
            Delta {
                pivot: drag.pivot,
                turn: if turn.is_finite() { turn } else { 0.0 },
                ..Delta::shift(Vec2::ZERO)
            }
        }
        Grip::Scale => {
            let before = drag.from.distance(drag.pivot).max(1e-6);
            Delta {
                pivot: drag.pivot,
                scale: (now.distance(drag.pivot) / before).clamp(0.05, 20.0),
                ..Delta::shift(Vec2::ZERO)
            }
        }
        _ => {
            if modifiers.shift {
                if by.x.abs() > by.y.abs() {
                    by.y = 0.0;
                } else {
                    by.x = 0.0;
                }
            }
            if modifiers.command {
                by = (by * 16.0).round() / 16.0;
            }
            Delta::shift(by)
        }
    }
}

/// The panel while there is no layout: what to do, how far it is, or what
/// went wrong.
fn waiting(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let room = ui.available_rect_before_wrap();
    let progress = asset.uv.progress();
    let body = ui.vertical_centered(|ui| {
        ui.add_space(((room.height() - 190.0) / 2.0).max(56.0));
        ui.set_max_width(360.0_f32.min(room.width() - 16.0));
        if let Some(share) = progress {
            controls::heading(ui, &tr.tr("uv-working"), 16.0);
            ui.add_space(6.0);
            work(ui, asset, tr, share);
        } else if asset.uv.trouble().is_some() {
            trouble(ui, asset, tr);
        } else {
            controls::heading(ui, &tr.tr("panel-uv-empty"), 16.0);
            controls::hint(ui, &tr.tr("uv-start-hint"));
            ui.add_space(8.0);
            start(ui, asset, tr, true);
        }
    });
    // The step of the tour goes on while the layout is made.
    if progress.is_some() {
        tour::mark(&body.response, Target::Unwrap);
    }
}

/// The buttons that make the first layout.
pub fn start(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, main: bool) {
    let button = Button::new(tr.tr("uv-start"))
        .icon(Icon::ISLAND)
        .kind(Kind::Primary);
    let button = ui.add(button);
    if main {
        tour::mark(&button, Target::Unwrap);
    }
    if button.clicked() {
        asset.start_uv(Cut::default());
    }
    if asset.has_file_uv() && ui.add(Button::new(tr.tr("uv-from-file"))).clicked() {
        asset.start_uv(Cut::Keep { pack: false });
    }
}

/// The bar of a layout being made, with its way out.
pub fn work(ui: &mut Ui, asset: &mut Asset, tr: &Localizer, share: f32) {
    let bar = egui::ProgressBar::new(share).desired_width(ui.available_width().min(260.0));
    ui.add(bar.show_percentage());
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(60));
    if ui.add(Button::new(tr.tr("dialog-cancel"))).clicked() {
        asset.cancel_uv();
    }
}

pub fn trouble(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    use peltit_uv::Error;
    let text = match asset.uv.trouble() {
        Some(Error::Cancelled) => tr.tr("uv-error-cancelled"),
        Some(Error::NoUv) => tr.tr("uv-error-no-uv"),
        Some(Error::NoRoom) => tr.tr("uv-error-no-room"),
        Some(Error::Cut(e)) => tr.tr_args("uv-error-cut", &[("reason", &e.to_string())]),
        None => return,
    };
    let tone = controls::palette(ui).danger;
    ui.add(egui::Label::new(egui::RichText::new(text).color(tone)).wrap());
    if ui
        .add(Button::new(tr.tr("uv-retry")).icon(Icon::LOOP))
        .clicked()
    {
        asset.uv.retry();
    }
}

/// The whole panel; only drawn while there is a Low-Poly.
pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(done) = asset.uv.done.clone() else {
        waiting(ui, asset, tr);
        return;
    };
    // Taken out for the frame, so the project can be changed beside it.
    let mut view = std::mem::take(&mut asset.uv.view);
    let p = controls::palette(ui);
    let rect = ui.available_rect_before_wrap();
    let id = ui.scope_id().with("map");
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr.tr("uv-map")));
    tour::mark(&response, Target::UvMap);
    let tiles = done.layout.settings.tiles;
    if std::mem::take(&mut view.fit) {
        view.frame(rect, tiles);
    }
    view.navigate(ui, &response, rect);

    let mut act = None;
    let current = asset.unwrapped().is_some();
    let picked = view.picked_places(&done);
    let handles = view
        .frame_of(&done, &picked)
        .map(|f| Handles::new(&view, rect, f));
    let modifiers = ui.input(|i| i.modifiers);
    let pointer = response.hover_pos().filter(|_| response.hovered());
    let edge = pointer
        .filter(|_| view.drag.is_none())
        .and_then(|at| view.edge_at(&done, view.to_map(rect, at)));
    asset.uv.point_at(Place::Map, edge);

    drag(
        ui,
        &response,
        rect,
        &mut view,
        asset,
        &done,
        handles.as_ref(),
    );
    if (response.clicked() || response.secondary_clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        let hit = view.hit(&done, view.to_map(rect, at));
        let key = hit.map(|(i, _)| done.layout.islands[i].key());
        let menu = response.secondary_clicked();
        if menu {
            view.menu_edge = edge;
        }
        match key {
            Some(key) if menu && view.picked.contains(&key) => {}
            Some(key) if modifiers.shift && !menu => {
                if !view.picked.remove(&key) {
                    view.picked.insert(key);
                }
            }
            Some(key) => view.picked = BTreeSet::from([key]),
            None if !modifiers.shift && !menu => view.picked.clear(),
            None => {}
        }
    }
    if let Some(at) = pointer {
        let icon = match handles.as_ref().and_then(|h| h.grip(at)) {
            Some(Grip::Turn) => Some(egui::CursorIcon::Grab),
            Some(Grip::Scale) => Some(egui::CursorIcon::ResizeNwSe),
            _ => None,
        };
        if let Some(icon) = icon.filter(|_| view.drag.is_none()) {
            ui.ctx().set_cursor_icon(icon);
        }
    }
    if response.hovered() && !ui.ctx().egui_wants_keyboard_input() {
        act = keys(ui, &mut view, &done);
        if matches!(act, Some(Act::Cut | Act::Weld)) {
            view.menu_edge = edge;
        }
    }

    view.paint_tiles(ui, rect, tiles, &p);
    view.paint(ui, rect, &done, &p);
    if let Some((_, part, edge)) = asset.uv.hover {
        view.paint_edge(ui, rect, &done, (part, edge), p.warning);
    }
    let framing = view.drag.as_ref().filter(|d| d.grip == Grip::Frame);
    if let (Some(drag), Some(at)) = (framing, ui.input(|i| i.pointer.latest_pos())) {
        let frame = Rect::from_two_pos(view.to_screen(rect, drag.from), at);
        let painter = ui.painter_at(rect);
        painter.rect(
            frame,
            0.0,
            p.accent.gamma_multiply(0.12),
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Middle,
        );
    }
    // Moved islands take their frame along.
    if let Some(frame) = view.frame_of(&done, &view.picked_places(&done)) {
        Handles::new(&view, rect, frame).paint(&ui.painter_at(rect), &p);
    }

    response.context_menu(|ui| {
        if let Some(asked) = menu(ui, &view, tr) {
            act = Some(asked);
            ui.close();
        }
    });
    let bar = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, 32.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            if let Some(asked) = toolbar(ui, &mut view, tr) {
                act = Some(asked);
            }
        });
    });
    let foot = Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, rect.bottom() - 34.0),
        rect.max - vec2(8.0, 8.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
        ui.horizontal(|ui| {
            if let Some(share) = asset.uv.progress() {
                ui.spinner();
                let share = format!("{:.0}%", share * 100.0);
                controls::badge(ui, &share, p.text_muted);
                if controls::icon_button(ui, Icon::CLOSE, &tr.tr("dialog-cancel"), false).clicked()
                {
                    asset.cancel_uv();
                }
            } else if view.heat {
                legend(ui, tr, &p);
            } else {
                let over = done.layout.over.iter().filter(|o| **o).count();
                if over > 0 {
                    let text = tr.tr_args("uv-over", &[("count", &over.to_string())]);
                    controls::badge(ui, &text, p.danger);
                }
                let text = if view.picked.is_empty() {
                    tr.tr("uv-hint")
                } else {
                    tr.tr_args("uv-picked", &[("count", &view.picked.len().to_string())])
                };
                controls::badge(ui, &text, p.text_muted);
            }
        });
    });
    asset.uv.view = view;
    // A stale layout must not be changed: its islands may be gone.
    if let Some(act) = act {
        perform(asset, &done, act, current);
    }
}

fn drag(
    ui: &Ui,
    response: &egui::Response,
    rect: Rect,
    view: &mut UvView,
    asset: &mut Asset,
    done: &Unwrapped,
    handles: Option<&Handles>,
) {
    use egui::PointerButton::Primary;
    let now = ui.input(|i| i.pointer.latest_pos());
    if response.drag_started_by(Primary)
        && asset.unwrapped().is_some()
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        let at = view.to_map(rect, from);
        let held = handles.and_then(|h| h.grip(from));
        let grip = held.unwrap_or_else(|| match view.hit(done, at) {
            Some((i, _)) => {
                let key = done.layout.islands[i].key();
                if !view.picked.contains(&key) {
                    view.picked = BTreeSet::from([key]);
                }
                Grip::Move
            }
            None => Grip::Frame,
        });
        let islands = view.picked_places(done);
        let frame = view.frame_of(done, &islands).unwrap_or_default();
        view.drag = Some(Drag {
            grip,
            from: at,
            islands,
            pivot: (frame.0 + frame.1) / 2.0,
        });
    }
    let (Some(drag), Some(now)) = (&view.drag, now) else {
        return;
    };
    let at = view.to_map(rect, now);
    let ended = !response.dragged_by(Primary);
    if drag.grip == Grip::Frame {
        if ended {
            let (low, high) = (drag.from.min(at), drag.from.max(at));
            let add = ui.input(|i| i.modifiers.shift);
            let inside = |i: &usize| {
                let s = &done.sketch[*i];
                view.shown(done, *i) && s.low.cmple(high).all() && s.high.cmpge(low).all()
            };
            let found: Vec<Key2> = (0..done.sketch.len())
                .filter(inside)
                .map(|i| done.layout.islands[i].key())
                .collect();
            if !add {
                view.picked.clear();
            }
            view.picked.extend(found);
            view.drag = None;
        }
        return;
    }
    let delta = pull(drag, at, ui.input(|i| i.modifiers));
    let islands = drag.islands.clone();
    if ended {
        view.drag = None;
        asset.move_islands(&islands, delta);
        // Shown moved until the new layout is here.
        view.preview = (asset.unwrapped().is_none()).then_some(Preview { islands, delta });
        ui.ctx().request_repaint();
    } else {
        view.preview = Some(Preview { islands, delta });
    }
}

fn keys(ui: &Ui, view: &mut UvView, done: &Unwrapped) -> Option<Act> {
    let command = Modifiers::COMMAND;
    let none = Modifiers::NONE;
    let pixel = 1.0 / done.layout.settings.size as f32;
    ui.input_mut(|i| {
        let mut pressed = |m, k| i.consume_key(m, k);
        // Those with more modifiers first: a key also takes more of them.
        if pressed(command, Key::E) {
            return Some(Act::Cut);
        }
        if pressed(command, Key::W) {
            return Some(Act::Weld);
        }
        if pressed(command, Key::A) {
            return Some(Act::PickAll);
        }
        if pressed(Modifiers::SHIFT, Key::H) {
            return Some(Act::ShowAll);
        }
        for (key, act) in [
            (Key::R, Act::Straighten),
            (Key::T, Act::Turn),
            (Key::M, Act::Mirror),
            (Key::P, Act::Pack),
            (Key::H, Act::Hide),
        ] {
            if pressed(none, key) {
                return Some(act);
            }
        }
        for (key, way) in [
            (Key::ArrowLeft, Vec2::NEG_X),
            (Key::ArrowRight, Vec2::X),
            (Key::ArrowUp, Vec2::NEG_Y),
            (Key::ArrowDown, Vec2::Y),
        ] {
            if pressed(Modifiers::SHIFT, key) {
                return Some(Act::Nudge(way * pixel * 10.0));
            }
            if pressed(none, key) {
                return Some(Act::Nudge(way * pixel));
            }
        }
        if pressed(none, Key::F) {
            view.fit = true;
        }
        if pressed(none, Key::Escape) {
            return Some(Act::PickNone);
        }
        None
    })
}

fn menu(ui: &mut Ui, view: &UvView, tr: &Localizer) -> Option<Act> {
    ui.set_width(270.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut out = None;
    let mut line = |ui: &mut Ui, on: bool, icon, text: String, keys: &str, act| {
        ui.add_enabled_ui(on, |ui| {
            if controls::menu_action(ui, icon, &text, keys).clicked() {
                out = Some(act);
            }
        });
    };
    let (edge, any) = (view.menu_edge.is_some(), !view.picked.is_empty());
    let command = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    let keys = |k: &str| format!("{command}{k}");
    line(ui, edge, Icon::SEAM, tr.tr("uv-cut"), &keys("E"), Act::Cut);
    line(
        ui,
        edge,
        Icon::WELD,
        tr.tr("uv-weld"),
        &keys("W"),
        Act::Weld,
    );
    ui.separator();
    let straight = tr.tr("uv-straighten");
    line(ui, any, Icon::STRAIGHT, straight, "R", Act::Straighten);
    line(ui, any, Icon::TURN, tr.tr("uv-turn"), "T", Act::Turn);
    line(ui, any, Icon::SYMM, tr.tr("uv-mirror"), "M", Act::Mirror);
    line(ui, true, Icon::PACK, tr.tr("uv-pack"), "P", Act::Pack);
    ui.separator();
    line(ui, any, Icon::EYEOFF, tr.tr("uv-hide"), "H", Act::Hide);
    let hidden = !view.hidden.is_empty();
    line(
        ui,
        hidden,
        Icon::EYE,
        tr.tr("uv-show-all"),
        "Shift+H",
        Act::ShowAll,
    );
    out
}

fn toolbar(ui: &mut Ui, view: &mut UvView, tr: &Localizer) -> Option<Act> {
    let mut out = None;
    if controls::icon_button(ui, Icon::MOVE, &tr.tr("view-fit"), false).clicked() {
        view.fit = true;
    }
    let heat = controls::icon_button(ui, Icon::HEAT, &tr.tr("uv-heat"), view.heat);
    tour::mark(&heat, Target::Stretch);
    if heat.clicked() {
        view.heat = !view.heat;
    }
    if controls::icon_button(ui, Icon::PACK, &tr.tr("uv-pack"), false).clicked() {
        out = Some(Act::Pack);
    }
    let any = !view.picked.is_empty();
    ui.add_enabled_ui(any, |ui| {
        for (icon, text, act) in [
            (Icon::STRAIGHT, tr.tr("uv-straighten"), Act::Straighten),
            (Icon::TURN, tr.tr("uv-turn"), Act::Turn),
            (Icon::SYMM, tr.tr("uv-mirror"), Act::Mirror),
        ] {
            let button = controls::icon_button(ui, icon, &text, false);
            if act == Act::Turn {
                tour::mark(&button, Target::Turn);
            }
            if button.clicked() {
                out = Some(act);
            }
        }
    });
    ui.add_enabled_ui(view.picked.len() > 1, |ui| {
        let button = controls::icon_button(ui, Icon::ALIGN, &tr.tr("uv-align"), false);
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(220.0);
            for how in Align::ALL {
                if controls::menu_item(ui, &tr.tr(align_key(how)), false).clicked() {
                    out = Some(Act::Align(how));
                }
            }
            ui.separator();
            if controls::menu_item(ui, &tr.tr("uv-spread"), false).clicked() {
                out = Some(Act::Spread);
            }
        });
    });
    if !view.hidden.is_empty()
        && controls::icon_button(ui, Icon::EYE, &tr.tr("uv-show-all"), false).clicked()
    {
        out = Some(Act::ShowAll);
    }
    out
}

fn legend(ui: &mut Ui, tr: &Localizer, p: &Palette) {
    controls::badge(ui, &tr.tr("uv-heat-none"), p.text_muted);
    let (bar, _) = ui.allocate_exact_size(vec2(90.0, 10.0), Sense::hover());
    let mut mesh = Mesh::default();
    for i in 0..=16u32 {
        let t = i as f32 / 16.0;
        let x = egui::lerp(bar.x_range(), t);
        mesh.colored_vertex(egui::pos2(x, bar.top()), peltit_ui_kit::heat_colour(t));
        mesh.colored_vertex(egui::pos2(x, bar.bottom()), peltit_ui_kit::heat_colour(t));
        if i > 0 {
            let k = i * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    controls::badge(ui, &tr.tr("uv-heat-much"), p.text_muted);
}

fn perform(asset: &mut Asset, done: &Unwrapped, act: Act, current: bool) {
    let view = &mut asset.uv.view;
    match act {
        Act::Hide => {
            let picked = std::mem::take(&mut view.picked);
            view.hidden.extend(picked);
            return;
        }
        Act::ShowAll => return view.hidden.clear(),
        Act::PickNone => return view.picked.clear(),
        Act::PickAll => {
            let all = done.layout.islands.iter().map(|i| i.key());
            view.picked = all.filter(|k| !view.hidden.contains(k)).collect();
            return;
        }
        _ if !current => return,
        _ => {}
    }
    let picked = view.picked_places(done);
    let keys: Vec<Key2> = view.picked.iter().copied().collect();
    let edge = view.menu_edge.take();
    let boxes: Vec<(Vec2, Vec2)> = picked
        .iter()
        .map(|&i| (done.sketch[i].low, done.sketch[i].high))
        .collect();
    let mut each = |shifts: Vec<Vec2>| {
        let done_moves: Vec<(usize, Vec2)> = picked.iter().copied().zip(shifts).collect();
        asset.shift_islands(&done_moves);
    };
    match act {
        Act::Pack => asset.pack_again(),
        Act::Straighten => {
            // The button takes back what it did.
            let on = |k: &Key2| {
                let edits = &done.layout.settings.edits;
                edits.iter().any(|e| e.island == *k && e.straight)
            };
            let all = keys.iter().all(on);
            asset.shape_islands(&keys, |e| e.straight = !all);
        }
        Act::Mirror => asset.shape_islands(&keys, |e| e.mirror = !e.mirror),
        Act::Align(how) => each(peltit_uv::align(&boxes, how)),
        Act::Spread => {
            let gap = done.layout.settings.padding as f32 / done.layout.settings.size as f32;
            each(peltit_uv::spread(&boxes, gap));
        }
        Act::Nudge(by) if !picked.is_empty() => asset.move_islands(&picked, Delta::shift(by)),
        Act::Turn if !picked.is_empty() => {
            let (low, high) = boxes
                .iter()
                .fold((Vec2::MAX, Vec2::MIN), |(l, h), b| (l.min(b.0), h.max(b.1)));
            let turn = Delta {
                pivot: (low + high) / 2.0,
                turn: std::f32::consts::FRAC_PI_2,
                scale: 1.0,
                shift: Vec2::ZERO,
            };
            asset.move_islands(&picked, turn);
        }
        Act::Cut => {
            if let Some((number, edge)) = edge
                && let Some(part) = done.model.scene.parts.get(number)
                && let Some(net) = done.nets.get(number)
            {
                asset.cut(number, &peltit_uv::loop_of(part, net, edge), true);
            }
        }
        Act::Weld => {
            if let Some((number, edge)) = edge {
                asset.cut(number, &done.border_with(number, edge), false);
            }
        }
        _ => {}
    }
}

impl Unwrapped {
    /// The seam that `edge` is a part of: all edges between the same two
    /// islands.
    fn border_with(&self, part: usize, edge: Edge) -> Vec<Edge> {
        let mut owners: std::collections::HashMap<Edge, Vec<u32>> = Default::default();
        let islands = self.layout.islands.iter().enumerate();
        for (i, island) in islands.filter(|(_, n)| n.part as usize == part) {
            for [a, b] in &self.sketch[i].border {
                let name = |v: u32| island.points[v as usize];
                let edge = peltit_uv::edge(name(*a), name(*b));
                owners.entry(edge).or_default().push(i as u32);
            }
        }
        for list in owners.values_mut() {
            list.sort_unstable();
        }
        match owners.get(&edge) {
            Some(pair) => {
                let same = owners.iter().filter(|(_, o)| *o == pair);
                same.map(|(e, _)| *e).collect()
            }
            None => vec![edge],
        }
    }
}

/// Whether the panel has something to show.
pub fn ready(asset: &Asset) -> bool {
    asset.model(Slot::Low).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_and_the_screen_answer_each_other() {
        let mut view = UvView::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 500.0));
        view.frame(rect, 12);
        for tile in [0, 9, 11] {
            let corner = peltit_uv::tile_corner(tile);
            for p in [corner, corner + 1.0] {
                let at = view.to_screen(rect, p);
                assert!(rect.contains(at), "{tile} {at}");
                assert!(view.to_map(rect, at).abs_diff_eq(p, 1e-4));
            }
        }
    }

    #[test]
    fn keys_hold_a_drag_straight() {
        let drag = |grip| Drag {
            grip,
            from: Vec2::new(1.0, 0.0),
            islands: vec![],
            pivot: Vec2::ZERO,
        };
        let to = Vec2::new(1.3, 0.1);
        let by = pull(&drag(Grip::Move), to, Modifiers::SHIFT);
        assert!(by.shift.abs_diff_eq(Vec2::new(0.3, 0.0), 1e-6));
        let by = pull(&drag(Grip::Move), to, Modifiers::COMMAND);
        assert_eq!(by.shift, Vec2::new(5.0 / 16.0, 2.0 / 16.0));
        let by = pull(&drag(Grip::Turn), Vec2::new(0.1, 1.0), Modifiers::COMMAND);
        assert!((by.turn - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let by = pull(&drag(Grip::Scale), Vec2::new(0.0, 2.0), Modifiers::NONE);
        assert!((by.scale - 2.0).abs() < 1e-6);
        // The pointer may come to rest on the pivot itself.
        let by = pull(&drag(Grip::Turn), Vec2::ZERO, Modifiers::NONE);
        assert!(by.turn.is_finite());
    }
}
