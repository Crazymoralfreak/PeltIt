// SPDX-License-Identifier: Apache-2.0

//! The page of the pipeline: the graph of the project on a canvas, with
//! what can be added at the left, the settings and the trace of the last run
//! at the right.

use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{
    self, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use peltit_i18n::Localizer;
use peltit_project::{Kind, MOST, Node, Note, Op, Project, Recipe, Slot, Wire};
use peltit_ui_kit::controls::{self, Button, Kind as Look};
use peltit_ui_kit::{Icon, Palette, UNTINTED};
use peltit_work::run::{Fault, Options, State};

use crate::asset::Ask;
use crate::canvas::{self, Frame, Mark, SMALL, View};
use crate::nodes::{self, HEAD, KINDS, Part, ROW, WIDTH};
use crate::runs::{Board, Line, Place, Runs, fact_text, fault_text, seconds};
use crate::tour::{self, Target};
use crate::{Page, PeltItApp, pages};

const LIST: f32 = 200.0;
/// Below this the cards have only a sign and a name.
const FAR: f32 = 0.7;
const SIDE: f32 = 272.0;
/// The bar of a frame by which it is held.
const BAR: f32 = 26.0;

/// The list of nodes to add, open at a place.
struct AddList {
    at: Pos2,
    /// Opened by the button, which is no place for a node.
    button: bool,
    /// The output that was pulled onto the empty ground.
    from: Option<Wire>,
    search: String,
    fresh: bool,
}

/// What the page is asked to do once the graph is settled.
enum Act {
    Run(Options),
    Stop,
    Keep,
    Recipes,
}

#[derive(Default)]
pub struct Pipeline {
    view: View,
    pub chosen: BTreeSet<u32>,
    /// The chosen frame, by its place in the list.
    note: Option<usize>,
    pulled: Option<Wire>,
    /// The nodes that move along with a frame.
    carried: BTreeSet<u32>,
    list: Option<AddList>,
    search: String,
    /// The graph while the pointer or the keys still change it.
    draft: Option<Project>,
    /// The whole graph has been seen; a new one is fitted in.
    fitted: bool,
    pub stops: BTreeSet<u32>,
    quick: bool,
    replace: bool,
    cpu: bool,
    /// The asset whose states are shown; None follows the run.
    shown: Option<usize>,
    #[cfg(test)]
    drawn: Option<(Project, Frame)>,
}

impl Pipeline {
    /// Another graph: what was chosen in the old one means nothing now.
    pub fn renew(&mut self) {
        self.chosen.clear();
        self.stops.clear();
        (self.note, self.draft, self.list, self.shown) = (None, None, None, None);
        self.fitted = false;
    }
}

fn rect_of(frame: Frame, graph: &Project, node: &Node) -> Rect {
    frame.rect(node.at.unwrap_or_default(), nodes::size(graph, node))
}

fn socket_at(frame: Frame, node: &Node, row: usize, right: bool) -> Pos2 {
    let at = node.at.unwrap_or_default();
    let x = if right { WIDTH } else { 0.0 };
    let y = HEAD + 4.0 + (row as f32 + 0.5) * ROW;
    frame.pos([at[0] + x, at[1] + y])
}

/// Where the joint of `wire` begins.
fn start_of(frame: Frame, graph: &Project, wire: Wire) -> Option<Pos2> {
    let node = graph.node(wire.node)?;
    Some(socket_at(frame, node, usize::from(wire.no), true))
}

/// The row of a node where `from` ends.
fn row_of(graph: &Project, node: &Node, from: Wire) -> usize {
    let there = nodes::inputs(graph, node);
    if let Some(row) = there.iter().position(|s| s.wire == Some(from)) {
        return row;
    }
    match node.op {
        Op::Bake { .. } => {
            let slot = graph.slot_of(from.node);
            Slot::ALL.iter().position(|s| *s == slot).unwrap_or(0)
        }
        _ => there.len().saturating_sub(1),
    }
}

fn bounds(graph: &Project) -> Option<Rect> {
    let nodes = graph.nodes().iter();
    let nodes = nodes.map(|n| rect_of(Frame::PLAIN, graph, n));
    let notes = graph.notes.iter();
    let notes = notes.map(|n| Frame::PLAIN.rect(n.at, n.size.into()));
    nodes.chain(notes).reduce(Rect::union)
}

/// The nodes that are still as they were when `board` ran, with all before
/// them: only for those its states hold.
fn fresh(board: &Board, graph: &Project) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for node in graph.nodes() {
        let Some(old) = board.graph.node(node.id) else {
            continue;
        };
        let same = old.op == node.op && old.inputs == node.inputs;
        if same && node.inputs.iter().all(|w| out.contains(&w.node)) {
            out.insert(node.id);
        }
    }
    out
}

/// What is told of the nodes of an asset.
struct Told<'a> {
    line: Option<&'a Line>,
    fresh: BTreeSet<u32>,
    busy: bool,
}

impl Told<'_> {
    fn state(&self, id: u32) -> Option<&State> {
        self.line?
            .states
            .get(&id)
            .filter(|_| self.fresh.contains(&id))
    }

    /// The word in the head of a node, and its colour.
    fn word(&self, id: u32, p: &Palette, tr: &Localizer) -> Option<(String, Color32)> {
        Some(match self.state(id) {
            Some(State::Works(x)) => (format!("{:.0}%", x * 100.0), p.accent),
            Some(State::Done { kept: true, .. }) => (tr.tr("run-kept"), p.success),
            Some(State::Done { seconds: s, .. }) => (seconds(*s, tr), p.success),
            Some(State::Skipped) => (tr.tr("run-skipped"), p.text_muted),
            Some(State::Halted) => (tr.tr("run-halted"), p.warning),
            Some(State::Failed(_)) => (tr.tr("batch-failed"), p.danger),
            None if self.busy && self.fresh.contains(&id) => (tr.tr("run-waits"), p.text_muted),
            None => return None,
        })
    }
}

#[cfg(test)]
impl Pipeline {
    /// Where the first port of a node was drawn.
    pub fn port(&self, id: u32, right: bool) -> Option<Pos2> {
        let (graph, frame) = self.drawn.as_ref()?;
        Some(socket_at(*frame, graph.node(id)?, 0, right))
    }

    pub fn middle(&self, id: u32) -> Option<Pos2> {
        let (graph, frame) = self.drawn.as_ref()?;
        Some(rect_of(*frame, graph, graph.node(id)?).center())
    }
}

impl Pipeline {
    fn options(&self) -> Options {
        Options {
            draft: self.quick,
            replace: self.replace,
            cpu: self.cpu,
            stops: self.stops.clone(),
            ..Options::default()
        }
    }

    fn open_list(&mut self, at: Pos2, from: Option<Wire>) {
        self.list = Some(AddList {
            at,
            button: false,
            from,
            search: String::new(),
            fresh: true,
        });
    }

    /// Where a node goes when no place was shown: behind the chosen one, or
    /// into the middle, and never onto another.
    fn free(&self, graph: &Project, middle: [f32; 2]) -> [f32; 2] {
        let one = self.chosen.first().filter(|_| self.chosen.len() == 1);
        let one = one.and_then(|id| graph.node(*id)?.at);
        let start = one.map_or(middle, |at| [at[0] + WIDTH + 60.0, at[1]]);
        let mut spot = Rect::from_min_size(start.into(), vec2(WIDTH, 110.0));
        let nodes = graph.nodes().iter();
        let taken: Vec<Rect> = nodes.map(|n| rect_of(Frame::PLAIN, graph, n)).collect();
        while let Some(other) = taken.iter().find(|t| t.expand(14.0).intersects(spot)) {
            spot = spot.translate(vec2(0.0, other.bottom() + 30.0 - spot.top()));
        }
        spot.min.into()
    }

    /// Puts `part` on the canvas and chooses it.
    fn put(&mut self, graph: &mut Project, part: &Part, at: [f32; 2], from: Option<Wire>) {
        self.note = None;
        if *part == Part::Frame {
            self.surround(graph, Some(at));
            return;
        }
        let new = graph.paste(&part.nodes(), at);
        // One that is added behind the chosen node goes on from it.
        let one = self.chosen.first().filter(|_| self.chosen.len() == 1);
        let from = from.or(one.map(|id| Wire::from(*id)));
        if let (Some(from), Some(first)) = (from, new.values().next()) {
            graph.join(from, *first);
        }
        self.chosen = new.into_values().collect();
    }

    /// A frame around the chosen nodes, or an empty one at a place.
    fn surround(&mut self, graph: &mut Project, at: Option<[f32; 2]>) {
        if graph.notes.len() >= MOST {
            return;
        }
        let nodes = graph.nodes().iter();
        let chosen = nodes.filter(|n| at.is_none() && self.chosen.contains(&n.id));
        let all = chosen.map(|n| rect_of(Frame::PLAIN, graph, n));
        let rect = all.reduce(Rect::union).map(|r| {
            let mut r = r.expand(18.0);
            r.min.y -= BAR;
            r
        });
        let rect = match (rect, at) {
            (Some(rect), _) => rect,
            (None, Some(at)) => Rect::from_min_size(at.into(), vec2(320.0, 200.0)),
            _ => return,
        };
        graph.notes.push(Note {
            text: String::new(),
            at: rect.min.into(),
            size: rect.size().into(),
        });
        self.note = Some(graph.notes.len() - 1);
        self.chosen.clear();
    }

    fn remove(&mut self, graph: &mut Project) {
        graph.take(&std::mem::take(&mut self.chosen));
        if let Some(i) = self.note.take().filter(|i| *i < graph.notes.len()) {
            graph.notes.remove(i);
        }
    }

    fn twin(&mut self, graph: &mut Project) {
        let part = graph.copy(&self.chosen);
        self.chosen = graph.paste(&part, [30.0, 30.0]).into_values().collect();
    }

    /// The parts that can be added, at the left.
    fn palette(&mut self, ui: &mut Ui, graph: &mut Project, middle: [f32; 2], tr: &Localizer) {
        ui.spacing_mut().item_spacing.y = 4.0;
        let hint = tr.tr("flow-search");
        let edit = egui::TextEdit::singleline(&mut self.search)
            .hint_text(&hint)
            .margin(egui::Margin::symmetric(8, 8))
            .desired_width(f32::INFINITY);
        let edit = ui.add(edit);
        ui.ctx()
            .accesskit_node_builder(edit.id, |n| n.set_label(hint));
        ui.add_space(6.0);
        let search = self.search.trim().to_lowercase();
        let mut add = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut none = true;
                for (group, parts) in nodes::parts() {
                    let fits = |part: &Part| part.name(tr).to_lowercase().contains(&search);
                    let parts: Vec<Part> = parts.into_iter().filter(fits).collect();
                    if parts.is_empty() {
                        continue;
                    }
                    none = false;
                    controls::hint(ui, &tr.tr(group.label_key()));
                    for part in parts {
                        let line = controls::menu_action(ui, part.icon(), &part.name(tr), "");
                        let line = line.interact(Sense::click_and_drag());
                        if line.clicked() {
                            add = Some(part.clone());
                        }
                        line.dnd_set_drag_payload(part);
                    }
                    ui.add_space(8.0);
                }
                if none {
                    controls::hint(ui, &tr.tr("shelf-nothing"));
                }
            });
        if let Some(part) = add {
            let at = self.free(graph, middle);
            self.put(graph, &part, at, None);
        }
    }

    fn canvas(
        &mut self,
        ui: &mut Ui,
        graph: &mut Project,
        told: &Told<'_>,
        tr: &Localizer,
        act: &mut Option<Act>,
    ) {
        let p = controls::palette(ui);
        let room = ui.available_rect_before_wrap();
        if !self.fitted {
            self.fitted = true;
            self.view.fit(bounds(graph), room);
        }
        let id = ui.scope_id().with("canvas");
        let ground = ui.interact(room, id, Sense::click_and_drag());
        ground.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr.tr("page-pipeline"))
        });
        tour::mark(&ground, Target::Canvas);
        let over = ui.rect_contains_pointer(room) && self.list.is_none();
        self.view.steer(ui, room, &ground, over);
        if ground.clicked() {
            self.chosen.clear();
            self.note = None;
        }
        if let Some(at) = ground
            .interact_pointer_pos()
            .filter(|_| ground.secondary_clicked())
        {
            self.open_list(at, None);
        }
        let frame = self.view.frame(room);
        let painter = ui.painter_at(room);
        painter.rect_filled(room, 0.0, p.surface_sunken);
        canvas::dots(&painter, room, frame, &p);
        #[cfg(test)]
        {
            self.drawn = Some((graph.clone(), frame));
        }

        self.notes(ui, room, frame, graph, tr);
        self.joints(&painter, room, frame, graph, &p);
        self.cards(ui, room, frame, graph, told, tr);
        self.pull(ui, room, frame, graph, &p);
        if let Some(area) = self.view.catch(ui, &painter, &p) {
            let nodes = graph.nodes().iter();
            let inside = nodes.filter(|n| area.intersects(rect_of(frame, graph, n)));
            self.chosen = inside.map(|n| n.id).collect();
            self.note = None;
        }
        let small = graph.nodes().iter().map(|n| {
            let on = self.chosen.contains(&n.id);
            let ink = match told.state(n.id) {
                _ if on => p.accent,
                Some(State::Failed(_)) => p.danger,
                Some(State::Done { .. }) => p.success,
                _ => p.text_muted,
            };
            (rect_of(Frame::PLAIN, graph, n), ink)
        });
        self.view.minimap(ui, room, bounds(graph), small, &p);
        legend(ui, room, tr);
        self.tools(ui, room, graph, tr);
        self.keys(ui, room, frame, graph);
        self.add_list(ui, room, frame, graph, tr);
        // A part from the list at the left.
        if let (Some(part), Some(at)) = (
            ground.dnd_release_payload::<Part>(),
            ui.input(|i| i.pointer.interact_pos()),
        ) {
            let at = frame.back(at - vec2(WIDTH / 2.0, HEAD / 2.0) * frame.zoom);
            self.put(graph, &part, at, None);
        }
        if graph.is_empty() {
            let place = Rect::from_center_size(room.center(), vec2(380.0, 126.0));
            let edge = Stroke::new(1.0, p.divider());
            let card = place.expand(20.0);
            painter.rect(card, 12.0, p.surface_raised, edge, StrokeKind::Inside);
            ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                ui.vertical_centered(|ui| {
                    controls::heading(ui, &tr.tr("pipe-empty"), 16.0);
                    controls::hint(ui, &tr.tr("pipe-empty-hint"));
                    ui.add_space(8.0);
                    let button = Button::new(tr.tr("page-recipes"))
                        .icon(Icon::RECIPE)
                        .kind(Look::Primary);
                    if ui.add(button).clicked() {
                        *act = Some(Act::Recipes);
                    }
                });
            });
        }
    }

    fn notes(&mut self, ui: &Ui, room: Rect, frame: Frame, graph: &mut Project, tr: &Localizer) {
        let p = controls::palette(ui);
        let painter = ui.painter_at(room);
        for i in 0..graph.notes.len() {
            let note = graph.notes[i].clone();
            let rect = frame.rect(note.at, note.size.into());
            if !rect.intersects(room) {
                continue;
            }
            let on = self.note == Some(i);
            let line = Stroke::new(1.0, if on { p.accent } else { p.border });
            let fill = p.accent.gamma_multiply(0.06);
            painter.rect(rect, 10.0 * frame.zoom, fill, line, StrokeKind::Inside);
            let bar = rect.with_max_y(rect.top() + BAR * frame.zoom);
            let title = if note.text.is_empty() {
                tr.tr("step-frame")
            } else {
                note.text.clone()
            };
            if frame.zoom >= SMALL {
                let font = FontId::proportional(12.5 * frame.zoom);
                let mut job =
                    egui::text::LayoutJob::simple(title.clone(), font, p.text_muted, f32::INFINITY);
                job.wrap.max_width = rect.width() - 20.0 * frame.zoom;
                job.wrap.max_rows = 12;
                let galley = painter.layout_job(job);
                painter.galley(
                    rect.min + Vec2::splat(9.0) * frame.zoom,
                    galley,
                    p.text_muted,
                );
            }
            let id = ui.scope_id().with(("frame", i));
            let hold = ui.interact(bar.intersect(room), id, Sense::click_and_drag());
            hold.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &title));
            if hold.clicked() || hold.drag_started() {
                self.note = Some(i);
                self.chosen.clear();
            }
            if hold.drag_started() {
                let nodes = graph.nodes().iter();
                let inside = nodes.filter(|n| rect.contains_rect(rect_of(frame, graph, n)));
                self.carried = inside.map(|n| n.id).collect();
            }
            if hold.dragged_by(egui::PointerButton::Primary) {
                let by = hold.drag_delta() / frame.zoom;
                let note = &mut graph.notes[i];
                note.at = [note.at[0] + by.x, note.at[1] + by.y];
                shift(graph, &self.carried, by);
            }
            let corner = Rect::from_min_max(rect.max - Vec2::splat(18.0), rect.max);
            let id = ui.scope_id().with(("frame-size", i));
            let size = ui.interact(corner.intersect(room), id, Sense::drag());
            if size.hovered() || size.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
            }
            for d in [5.0, 9.0] {
                let ends = [rect.max - vec2(d, 3.0), rect.max - vec2(3.0, d)];
                painter.line_segment(ends, Stroke::new(1.0, p.text_muted));
            }
            if size.dragged() {
                let by = size.drag_delta() / frame.zoom;
                let note = &mut graph.notes[i];
                note.size = [
                    (note.size[0] + by.x).max(Note::LEAST[0]),
                    (note.size[1] + by.y).max(Note::LEAST[1]),
                ];
            }
        }
    }

    fn joints(
        &self,
        painter: &egui::Painter,
        room: Rect,
        frame: Frame,
        graph: &Project,
        p: &Palette,
    ) {
        for node in graph.nodes() {
            for wire in &node.inputs {
                let Some(a) = start_of(frame, graph, *wire) else {
                    continue;
                };
                let b = socket_at(frame, node, row_of(graph, node, *wire), false);
                if !Rect::from_two_pos(a, b).expand(160.0).intersects(room) {
                    continue;
                }
                let lit = self.chosen.contains(&wire.node) || self.chosen.contains(&node.id);
                let kind = graph.kind(wire.node).unwrap_or(Kind::Mesh);
                let ink = nodes::kind_look(kind, p).1;
                let line = Stroke::new(if lit { 2.5 } else { 1.5 }, ink);
                let choice = graph.node(wire.node);
                if choice.is_some_and(|n| matches!(n.op, Op::Check { .. })) {
                    canvas::dashed_joint(painter, a, b, line, frame.zoom);
                } else {
                    canvas::joint(painter, a, b, line);
                }
            }
            // The way back to the maps that are made again.
            let bake = node.inputs.first().and_then(|w| graph.node(w.node));
            if let (Op::Retry { .. }, Some(bake)) = (&node.op, bake) {
                let foot = |n: &Node| rect_of(frame, graph, n).center_bottom();
                let (a, b) = (foot(node), foot(bake));
                let down = vec2(0.0, 60.0 * frame.zoom);
                let line = Stroke::new(1.5, p.text_muted);
                canvas::dashed(painter, [a, a + down, b + down, b], line, frame.zoom);
                let r = 4.0 * frame.zoom.max(0.6);
                let arrow = vec![b, b + vec2(-r, r * 1.6), b + vec2(r, r * 1.6)];
                painter.add(egui::Shape::convex_polygon(
                    arrow,
                    p.text_muted,
                    Stroke::NONE,
                ));
            }
        }
    }

    fn cards(
        &mut self,
        ui: &Ui,
        room: Rect,
        frame: Frame,
        graph: &mut Project,
        told: &Told<'_>,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let old = graph.clone();
        // The chosen ones lie above the others.
        let (above, below): (Vec<&Node>, Vec<&Node>) = old
            .nodes()
            .iter()
            .partition(|n| self.chosen.contains(&n.id));
        for node in below.into_iter().chain(above) {
            let rect = rect_of(frame, &old, node);
            if !rect.expand(12.0).intersects(room) {
                continue;
            }
            let title = nodes::name(&node.op, tr);
            let on = self.chosen.contains(&node.id);
            let id = ui.scope_id().with(("node", node.id));
            let body = ui.interact(rect.intersect(room), id, Sense::click_and_drag());
            let word = told.word(node.id, &p, tr);
            body.widget_info(|| {
                let state = word.as_ref().map(|w| format!(", {}", w.0));
                let text = title.clone() + &state.unwrap_or_default();
                egui::WidgetInfo::selected(egui::Role::ListItem, true, on, text)
            });
            let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
            if body.clicked() && more && on {
                self.chosen.remove(&node.id);
            } else if body.clicked() || body.secondary_clicked() || (body.drag_started() && !on) {
                if !more {
                    self.chosen.clear();
                }
                self.chosen.insert(node.id);
                self.note = None;
            }
            if body.dragged_by(egui::PointerButton::Primary) {
                shift(graph, &self.chosen, body.drag_delta() / frame.zoom);
            }
            self.paint(ui, room, frame, &old, node, &title, word, &body, told, tr);
            self.sockets(ui, room, frame, &old, node, graph, tr);
            if let Some(State::Failed(fault)) = told.state(node.id) {
                body.on_hover_text(fault_text(fault, tr));
            } else if frame.zoom < FAR {
                body.on_hover_text(title);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        room: Rect,
        frame: Frame,
        graph: &Project,
        node: &Node,
        title: &str,
        word: Option<(String, Color32)>,
        body: &egui::Response,
        told: &Told<'_>,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let painter = ui.painter_at(room);
        let (rect, zoom) = (rect_of(frame, graph, node), frame.zoom);
        let state = told.state(node.id);
        let on = self.chosen.contains(&node.id);
        let line = match state {
            _ if on || body.has_focus() => Stroke::new(2.0, p.accent),
            Some(State::Failed(_)) => Stroke::new(1.5, p.danger),
            Some(State::Works(_)) => Stroke::new(1.5, p.accent),
            Some(State::Halted) => Stroke::new(1.5, p.warning),
            _ if body.hovered() => Stroke::new(1.0, p.text_muted),
            _ => Stroke::new(1.0, p.border),
        };
        if matches!(state, Some(State::Works(_))) {
            for i in 1..4 {
                let glow = Stroke::new(3.0, p.accent.gamma_multiply(0.10));
                let around = rect.expand(i as f32 * 2.0);
                painter.rect_stroke(around, 10.0 * zoom, glow, StrokeKind::Middle);
            }
        }
        painter.rect(rect, 9.0 * zoom, p.surface_raised, line, StrokeKind::Inside);
        if let Some(State::Works(share)) = state {
            let bar = Rect::from_min_size(
                pos2(rect.left() + 8.0 * zoom, rect.bottom() - 5.0 * zoom),
                vec2((rect.width() - 16.0 * zoom) * share, 3.0 * zoom),
            );
            painter.rect_filled(bar, 2.0, p.accent);
        }
        if self.stops.contains(&node.id) {
            painter.circle_filled(rect.min + Vec2::splat(3.0), 6.0 * zoom.max(0.7), p.danger);
        }
        let ink = if matches!(state, Some(State::Skipped)) {
            p.text_muted
        } else {
            p.text
        };
        // Words that small could not be read: a sign and the name, or, from
        // still farther, the sign alone with the name in a tip.
        if zoom < FAR {
            let named = zoom >= SMALL;
            let up = if named { 8.0 } else { 0.0 };
            let mark = Rect::from_center_size(rect.center() - vec2(0.0, up), Vec2::splat(16.0));
            nodes::icon(&node.op).paint(&painter, mark, ink);
            if named {
                let font = FontId::proportional(11.0);
                let mut job = egui::text::LayoutJob::simple_singleline(title.into(), font, ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 14.0);
                let text = painter.layout_job(job);
                let at = rect.center() + vec2(-text.size().x / 2.0, 2.0);
                painter.galley(at, text, ink);
            }
            if let Some((_, tone)) = word {
                painter.circle_filled(rect.right_top() + vec2(-8.0, 8.0), 3.0, tone);
            }
            return;
        }
        let under = rect.top() + HEAD * zoom;
        painter.hline(rect.x_range(), under, Stroke::new(1.0, p.divider()));
        let mark = rect.min + vec2(11.0, 9.0) * zoom;
        let mark = Rect::from_min_size(mark, Vec2::splat(16.0 * zoom));
        nodes::icon(&node.op).paint(&painter, mark, p.text_muted);
        let small = FontId::proportional(11.0 * zoom);
        let mut left = WIDTH - 46.0;
        if let Some((word, tone)) = word {
            let at = pos2(rect.right() - 10.0 * zoom, rect.top() + 10.0 * zoom);
            let most = 64.0 * zoom;
            let wide = canvas::write(&painter, at, &word, small.clone(), tone, most, true);
            left -= wide / zoom + 6.0;
        }
        let at = rect.min + vec2(34.0, 8.0) * zoom;
        let font = FontId::new(13.0 * zoom, controls::strong(ui, 13.0).family);
        canvas::write(&painter, at, title, font, ink, left * zoom, false);
        let quiet = p.text_muted;
        let half = WIDTH / 2.0;
        let (ins, outs) = (nodes::inputs(graph, node), nodes::outputs(node));
        let alone = if outs.is_empty() { WIDTH - 24.0 } else { half };
        for (i, socket) in ins.iter().enumerate() {
            let at = socket_at(frame, node, i, false) + vec2(12.0, -7.0) * zoom;
            let text = tr.tr(socket.label_key);
            canvas::write(
                &painter,
                at,
                &text,
                small.clone(),
                quiet,
                alone * zoom,
                false,
            );
        }
        for (i, (_, label)) in outs.iter().enumerate() {
            let at = socket_at(frame, node, i, true) + vec2(-12.0, -7.0) * zoom;
            let text = tr.tr(label);
            canvas::write(&painter, at, &text, small.clone(), quiet, half * zoom, true);
        }
        let foot = pos2(rect.left() + 12.0 * zoom, rect.bottom() - 25.0 * zoom);
        let text = nodes::summary(&node.op, tr);
        canvas::write(
            &painter,
            foot,
            &text,
            small,
            ink,
            (WIDTH - 24.0) * zoom,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn sockets(
        &mut self,
        ui: &Ui,
        room: Rect,
        frame: Frame,
        old: &Project,
        node: &Node,
        graph: &mut Project,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let painter = ui.painter_at(room);
        let reach = Vec2::splat(22.0);
        for (i, socket) in nodes::inputs(old, node).iter().enumerate() {
            let at = socket_at(frame, node, i, false);
            let kind = socket.wire.and_then(|w| old.kind(w.node));
            let (mark, ink) = match kind {
                Some(kind) => nodes::kind_look(kind, &p),
                None => (Mark::Round, p.text_muted),
            };
            let fill = if kind.is_some() {
                ink
            } else {
                p.surface_raised
            };
            canvas::port(&painter, at, mark, ink, fill, frame.zoom);
            if !room.contains(at) {
                continue;
            }
            let id = ui.scope_id().with(("input", node.id, i));
            let place = Rect::from_center_size(at, reach);
            let response = ui.interact(place, id, Sense::drag());
            // A joint is taken off by its end and can go elsewhere.
            if let Some(wire) = socket.wire.filter(|_| response.drag_started()) {
                graph.part(wire, node.id);
                self.pulled = Some(wire);
            }
            response.on_hover_text(tr.tr(socket.label_key));
        }
        let (mark, ink) = match old.kind(node.id) {
            Some(kind) => nodes::kind_look(kind, &p),
            None => return,
        };
        for (i, (wire, _)) in nodes::outputs(node).into_iter().enumerate() {
            let at = socket_at(frame, node, i, true);
            canvas::port(&painter, at, mark, ink, ink, frame.zoom);
            if room.contains(at) {
                let id = ui.scope_id().with(("output", node.id, i));
                let place = Rect::from_center_size(at, reach);
                let response = ui.interact(place, id, Sense::drag());
                if response.drag_started() {
                    self.pulled = Some(wire);
                }
                response.on_hover_text(tr.tr("flow-pull"));
            }
        }
    }

    /// The joint that follows the pointer.
    fn pull(&mut self, ui: &Ui, room: Rect, frame: Frame, graph: &mut Project, p: &Palette) {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let (Some(from), Some(at)) = (self.pulled, pointer) else {
            return;
        };
        let Some(start) = start_of(frame, graph, from) else {
            self.pulled = None;
            return;
        };
        let near = |n: &&Node| {
            let area = rect_of(frame, graph, n);
            area.expand2(vec2(14.0, 0.0)).contains(at)
        };
        let under = graph.nodes().iter().rev().find(near);
        let target = under.filter(|n| graph.joins(from, n.id));
        let end = target.map(|n| socket_at(frame, n, row_of(graph, n, from), false));
        let kind = graph.kind(from.node).unwrap_or(Kind::Mesh);
        let ink = nodes::kind_look(kind, p).1;
        let painter = ui.painter_at(room);
        // What cannot be joined is told before the button is let go.
        let wrong = under.is_some_and(|n| n.id != from.node) && target.is_none();
        let line = Stroke::new(2.5, if wrong { p.danger } else { ink });
        canvas::joint(&painter, start, end.unwrap_or(at), line);
        if let Some(end) = end {
            painter.circle_stroke(end, 10.0, Stroke::new(2.0, p.accent));
        }
        if ui.input(|i| i.pointer.primary_down()) {
            return;
        }
        self.pulled = None;
        let (target, empty) = (target.map(|n| n.id), under.is_none());
        match target {
            Some(to) => {
                graph.join(from, to);
            }
            None if empty && room.contains(at) => self.open_list(at, Some(from)),
            None => {}
        }
    }

    fn tools(&mut self, ui: &mut Ui, room: Rect, graph: &mut Project, tr: &Localizer) {
        let bar = Rect::from_min_size(room.min + vec2(10.0, 8.0), vec2(room.width() - 20.0, 38.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let add = ui.add(Button::new(tr.tr("flow-add")).icon(Icon::PLUS));
                tour::mark(&add, Target::AddStep);
                if add.clicked() {
                    self.open_list(add.rect.left_bottom() + vec2(0.0, 6.0), None);
                    if let Some(list) = &mut self.list {
                        list.button = true;
                    }
                }
                let p = controls::palette(ui);
                let back = Rect::from_min_size(ui.cursor().min, vec2(110.0, 34.0));
                ui.painter()
                    .rect_filled(back, 8.0, p.surface_raised.gamma_multiply(0.9));
                let tool = |ui: &mut Ui, icon, label: String, on: bool| {
                    let r = ui.add_enabled_ui(on, |ui| {
                        controls::icon_button(ui, icon, &label, false).clicked()
                    });
                    r.inner
                };
                let full = !graph.is_empty();
                if tool(ui, Icon::MOVE, tr.tr("flow-fit"), full) {
                    self.view.fit(bounds(graph), room);
                }
                if tool(ui, Icon::ALIGN, tr.tr("pipe-arrange"), full) {
                    graph.scatter();
                    nodes::place(graph);
                    self.view.fit(bounds(graph), room);
                }
                let some = !self.chosen.is_empty() || self.note.is_some();
                if tool(ui, Icon::TRASH, tr.tr("flow-remove"), some) {
                    self.remove(graph);
                }
            });
        });
    }

    fn keys(&mut self, ui: &Ui, room: Rect, frame: Frame, graph: &mut Project) {
        let typing = ui.ctx().text_edit_focused();
        if !ui.rect_contains_pointer(room) || typing || self.list.is_some() {
            return;
        }
        let none = egui::Modifiers::NONE;
        let command = egui::Modifiers::COMMAND;
        let pressed = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        if pressed(none, Key::Delete) || pressed(none, Key::Backspace) {
            self.remove(graph);
        }
        if pressed(command, Key::D) {
            self.twin(graph);
        }
        if pressed(command, Key::A) {
            self.chosen = graph.nodes().iter().map(|n| n.id).collect();
        }
        if pressed(command, Key::G) {
            self.surround(graph, None);
        }
        if pressed(none, Key::F) {
            self.view.fit(bounds(graph), room);
        }
        if pressed(none, Key::B) {
            for id in &self.chosen {
                if !self.stops.remove(id) {
                    self.stops.insert(*id);
                }
            }
        }
        // As text, so nodes can go to another window or to a friend.
        let events = ui.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Copy | egui::Event::Cut if !self.chosen.is_empty() => {
                    let part = Recipe {
                        format: peltit_project::FORMAT,
                        project: graph.copy(&self.chosen),
                        ..Recipe::default()
                    };
                    ui.ctx().copy_text(part.to_text());
                    if event == egui::Event::Cut {
                        self.remove(graph);
                    }
                }
                egui::Event::Paste(text) => {
                    let Ok(part) = Recipe::read(text.as_bytes(), None) else {
                        continue;
                    };
                    let mut part = part.project;
                    nodes::place(&mut part);
                    let corner = bounds(&part).map(|r| r.min).unwrap_or_default();
                    let at = ui.input(|i| i.pointer.hover_pos()).unwrap_or(room.center());
                    let at = Pos2::from(frame.back(at)) - corner;
                    self.chosen = graph.paste(&part, at.into()).into_values().collect();
                }
                _ => {}
            }
        }
    }

    fn add_list(&mut self, ui: &Ui, room: Rect, frame: Frame, graph: &mut Project, tr: &Localizer) {
        let Some(list) = &mut self.list else {
            return;
        };
        let mut wanted = None;
        let fresh = std::mem::take(&mut list.fresh);
        let area = egui::Area::new(ui.scope_id().with("add-step"))
            .order(egui::Order::Foreground)
            .fixed_pos(list.at)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(230.0);
                    let hint = tr.tr("flow-search");
                    let edit = egui::TextEdit::singleline(&mut list.search)
                        .hint_text(&hint)
                        .margin(egui::Margin::symmetric(8, 8))
                        .desired_width(f32::INFINITY);
                    let edit = ui.add(edit);
                    ui.ctx()
                        .accesskit_node_builder(edit.id, |n| n.set_label(hint));
                    if fresh {
                        edit.request_focus();
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    let search = list.search.trim().to_lowercase();
                    egui::ScrollArea::vertical()
                        .max_height(340.0)
                        .show(ui, |ui| {
                            let mut first = true;
                            for part in nodes::parts().into_iter().flat_map(|g| g.1) {
                                // After a joint only nodes that take it.
                                let takes = match (list.from, &part) {
                                    (None, _) => true,
                                    (Some(from), Part::Node(op)) => graph.fits(op, from),
                                    _ => false,
                                };
                                let title = part.name(tr);
                                if !takes || !title.to_lowercase().contains(&search) {
                                    continue;
                                }
                                let line = controls::menu_action(ui, part.icon(), &title, "");
                                if line.clicked() || (enter && first) {
                                    wanted = Some(part);
                                }
                                first = false;
                            }
                            if first {
                                controls::hint(ui, &tr.tr("shelf-nothing"));
                            }
                        });
                });
            });
        let (at, from, button) = (room.clamp(list.at), list.from, list.button);
        let left = !fresh && area.response.clicked_elsewhere();
        if wanted.is_some() || left || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.list = None;
        }
        if let Some(part) = wanted {
            let at = frame.back(at);
            // The input of the new node lies where the joint was let go.
            let up = if from.is_some() {
                HEAD + ROW / 2.0
            } else {
                -12.0
            };
            let at = if button {
                self.free(graph, frame.back(room.center() - vec2(WIDTH, 100.0) / 2.0))
            } else {
                [at[0], at[1] - up]
            };
            self.put(graph, &part, at, from);
        }
    }

    /// What is chosen, how to run, and the trace.
    #[allow(clippy::too_many_arguments)]
    fn inspector(
        &mut self,
        ui: &mut Ui,
        asset: &mut crate::asset::Asset,
        runs: &Runs,
        graph: &mut Project,
        told: &Told<'_>,
        tr: &Localizer,
        act: &mut Option<Act>,
    ) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let one = self.chosen.first().copied();
        let one = one.filter(|_| self.chosen.len() == 1);
        let note = self.note.filter(|i| *i < graph.notes.len());
        if let Some(node) = one.and_then(|id| graph.node(id)).cloned() {
            ui.push_id(node.id, |ui| {
                self.of_node(ui, asset, runs, graph, node, told, tr, act);
            });
        } else if let Some(i) = note {
            controls::heading(ui, &tr.tr("step-frame"), 14.0);
            let label = controls::hint(ui, &tr.tr("step-frame-text")).id;
            let mut text = graph.notes[i].text.clone();
            let edit = egui::TextEdit::multiline(&mut text)
                .desired_rows(3)
                .desired_width(f32::INFINITY);
            if ui.add(edit).labelled_by(label).changed() {
                graph.notes[i].text = text.chars().take(2000).collect();
            }
            let gone = Button::new(tr.tr("step-frame-remove")).icon(Icon::TRASH);
            if ui.add(gone).clicked() {
                self.remove(graph);
            }
        } else if self.chosen.len() > 1 {
            let count = self.chosen.len().to_string();
            controls::heading(ui, &tr.tr_args("uv-picked", &[("count", &count)]), 14.0);
            let around = Button::new(tr.tr("step-frame-around")).icon(Icon::PANEL);
            if ui.add(around).clicked() {
                self.surround(graph, None);
            }
            if ui
                .add(Button::new(tr.tr("step-twin")).icon(Icon::PLUS))
                .clicked()
            {
                self.twin(graph);
            }
        } else {
            controls::heading(ui, &tr.tr("run-title"), 14.0);
            controls::toggle(ui, &mut self.quick, &tr.tr("run-draft"));
            controls::toggle(ui, &mut self.replace, &tr.tr("batch-replace"));
            controls::toggle(ui, &mut self.cpu, &tr.tr("bake-cpu"));
        }
        ui.separator();
        self.trace(ui, runs, graph, tr);
    }

    #[allow(clippy::too_many_arguments)]
    fn of_node(
        &mut self,
        ui: &mut Ui,
        asset: &mut crate::asset::Asset,
        runs: &Runs,
        graph: &mut Project,
        node: Node,
        told: &Told<'_>,
        tr: &Localizer,
        act: &mut Option<Act>,
    ) {
        let id = node.id;
        controls::heading(ui, &nodes::name(&node.op, tr), 14.0);
        if let Some(State::Failed(fault)) = told.state(id) {
            let p = controls::palette(ui);
            let text = egui::RichText::new(fault_text(fault, tr)).color(p.danger);
            ui.add(egui::Label::new(text.size(13.0)).wrap());
            if matches!(fault, Fault::Missing(_)) {
                let open = Button::new(tr.tr("ai-open")).icon(Icon::MODEL);
                asset.to_ai |= ui.add(open).clicked();
            }
            if matches!(fault, Fault::Exists(_)) {
                let again = Button::new(tr.tr("run-replace")).icon(Icon::PLAY);
                if ui.add_enabled(!runs.busy(), again).clicked() {
                    self.replace = true;
                    *act = Some(Act::Run(self.options()));
                }
            }
        }
        let pictures = runs.pictures.as_ref().filter(|p| p.1 == id);
        if let Some((_, _, all)) = pictures.filter(|p| !p.2.is_empty() && told.state(id).is_some())
        {
            controls::heading(ui, &tr.tr("run-result"), 13.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                for (name, texture) in all {
                    let side = Vec2::splat(74.0);
                    let (rect, r) = ui.allocate_exact_size(side, Sense::hover());
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(texture.id(), rect, whole, UNTINTED);
                    let edge = Stroke::new(1.0, controls::palette(ui).border);
                    ui.painter()
                        .rect_stroke(rect, 0.0, edge, StrokeKind::Outside);
                    r.on_hover_text(name);
                }
            });
        }
        let mut op = node.op.clone();
        nodes::settings(ui, asset, id, &mut op, tr);
        if op != node.op {
            graph.edit(id, op);
        }
        ui.separator();
        let mut stop = self.stops.contains(&id);
        if controls::toggle(ui, &mut stop, &tr.tr("run-stop-here")).changed() {
            if stop {
                self.stops.insert(id);
            } else {
                self.stops.remove(&id);
            }
        }
        ui.add_enabled_ui(!runs.busy(), |ui| {
            let from = Button::new(tr.tr("run-from-here")).icon(Icon::PLAY);
            if ui
                .add(from)
                .on_hover_text(tr.tr("run-from-here-hint"))
                .clicked()
            {
                *act = Some(Act::Run(Options {
                    again: Some(id),
                    ..self.options()
                }));
            }
            let until = Button::new(tr.tr("run-until")).icon(Icon::RIGHT);
            if ui
                .add(until)
                .on_hover_text(tr.tr("run-until-hint"))
                .clicked()
            {
                *act = Some(Act::Run(Options {
                    until: Some(id),
                    ..self.options()
                }));
            }
        });
    }

    /// What each node did, in the order they worked.
    fn trace(&mut self, ui: &mut Ui, runs: &Runs, graph: &Project, tr: &Localizer) {
        let p = controls::palette(ui);
        controls::heading(ui, &tr.tr("run-trace"), 14.0);
        let Some(board) = runs.canvas.as_ref().filter(|b| !b.lines.is_empty()) else {
            controls::hint(ui, &tr.tr("run-trace-empty"));
            return;
        };
        let at = self.shown.unwrap_or(board.now).min(board.lines.len() - 1);
        if board.lines.len() > 1 {
            let label = |i: usize| {
                let line = &board.lines[i];
                format!("{}/{} {}", i + 1, board.lines.len(), line.name)
            };
            let button = ui.add(Button::new(label(at)).icon(Icon::DOWN));
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(240.0);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        if controls::menu_item(ui, &tr.tr("run-follow"), self.shown.is_none())
                            .clicked()
                        {
                            self.shown = None;
                        }
                        for i in 0..board.lines.len() {
                            if controls::menu_item(ui, &label(i), self.shown == Some(i)).clicked() {
                                self.shown = Some(i);
                            }
                        }
                    });
            });
        }
        let line = &board.lines[at];
        ui.spacing_mut().item_spacing.y = 4.0;
        for id in &line.trace {
            let (Some(state), Some(node)) = (line.states.get(id), board.graph.node(*id)) else {
                continue;
            };
            let (icon, tone, end, more) = match state {
                State::Works(x) => (
                    nodes::icon(&node.op),
                    p.accent,
                    format!("{:.0}%", x * 100.0),
                    None,
                ),
                State::Done {
                    seconds: s,
                    kept,
                    fact,
                } => {
                    let end = if *kept {
                        tr.tr("run-kept")
                    } else {
                        seconds(*s, tr)
                    };
                    let fact = fact.as_ref().map(|f| fact_text(f, tr));
                    (Icon::CHECK, p.success, end, fact)
                }
                State::Halted => (Icon::STOP, p.warning, tr.tr("run-halted"), None),
                State::Failed(fault) => {
                    let text = fault_text(fault, tr);
                    (Icon::WARN, p.danger, tr.tr("batch-failed"), Some(text))
                }
                State::Skipped => continue,
            };
            let name = nodes::name(&node.op, tr);
            if trace_line(ui, icon, tone, &name, &end, more.as_deref()).clicked()
                && graph.node(*id).is_some()
            {
                self.chosen = BTreeSet::from([*id]);
                self.note = None;
            }
        }
        if let Some(Ok(files)) = &line.end
            && let Some(folder) = files.first().and_then(|f| f.parent())
        {
            let show = Button::new(tr.tr("export-show")).icon(Icon::FOLDER);
            if ui.add(show).clicked() {
                peltit_system::open_path(folder);
            }
        }
    }
}

fn trace_line(
    ui: &mut Ui,
    icon: Icon,
    tone: Color32,
    name: &str,
    end: &str,
    more: Option<&str>,
) -> egui::Response {
    let p = controls::palette(ui);
    let wide = ui.available_width();
    let small = FontId::proportional(12.0);
    let more = more.map(|m| {
        ui.painter()
            .layout(m.to_owned(), small.clone(), p.text_muted, wide - 26.0)
    });
    let high = 24.0 + more.as_ref().map_or(0.0, |m| m.size().y + 2.0);
    let (rect, r) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
    r.widget_info(|| {
        let text = format!("{name}, {end}");
        egui::WidgetInfo::labeled(egui::Role::Button, true, text)
    });
    if r.hovered() || r.has_focus() {
        ui.painter()
            .rect_filled(rect, 6.0, p.surface_sunken.gamma_multiply(0.8));
    }
    let painter = ui.painter_at(rect);
    let mark = Rect::from_min_size(rect.min + vec2(2.0, 4.0), Vec2::splat(16.0));
    icon.paint(&painter, mark, tone);
    let at = pos2(rect.right() - 4.0, rect.top() + 4.0);
    let used = canvas::write(&painter, at, end, small, p.text_muted, 90.0, true);
    let font = FontId::proportional(13.0);
    let at = rect.min + vec2(26.0, 3.0);
    canvas::write(&painter, at, name, font, p.text, wide - used - 40.0, false);
    if let Some(more) = more {
        painter.galley(rect.min + vec2(26.0, 23.0), more, p.text_muted);
    }
    r
}

fn shift(graph: &mut Project, ids: &BTreeSet<u32>, by: Vec2) {
    for id in ids {
        if let Some(at) = graph.node(*id).and_then(|n| n.at) {
            graph.move_to(*id, [at[0] + by.x, at[1] + by.y]);
        }
    }
}

/// What the shapes and colours of the sockets mean.
fn legend(ui: &Ui, room: Rect, tr: &Localizer) {
    if room.width() < 560.0 || room.height() < 260.0 {
        return;
    }
    let p = controls::palette(ui);
    let painter = ui.painter_at(room);
    let font = FontId::proportional(12.0);
    let words: Vec<_> = KINDS
        .iter()
        .map(|kind| {
            let text =
                painter.layout_no_wrap(tr.tr(nodes::kind_key(*kind)), font.clone(), p.text_muted);
            (nodes::kind_look(*kind, &p), text)
        })
        .collect();
    let wide: f32 = words.iter().map(|w| w.1.size().x + 34.0).sum();
    let place = Rect::from_min_size(
        room.left_bottom() + vec2(12.0, -42.0),
        vec2(wide + 8.0, 30.0),
    );
    painter.rect(
        place,
        8.0,
        p.surface_raised.gamma_multiply(0.94),
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let mut x = place.left() + 16.0;
    for ((mark, ink), text) in words {
        canvas::port(&painter, pos2(x, place.center().y), mark, ink, ink, 0.8);
        let at = pos2(x + 11.0, place.center().y - text.size().y / 2.0);
        x += text.size().x + 34.0;
        painter.galley(at, text, p.text_muted);
    }
}

impl PeltItApp {
    /// The graph as the canvas shows it: every node has its place.
    fn placed(&self) -> Project {
        let mut graph = self.asset.history.now().clone();
        nodes::place(&mut graph);
        graph
    }

    pub(crate) fn pipeline_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut act = None;
        self.pipeline_header(ui, &mut act);
        if self.runs.canvas.is_some() {
            let board = &self.runs.canvas;
            board.iter().for_each(|b| status(ui, b, &self.tr));
        }
        let base = self.placed();
        let mut graph = self.pipeline.draft.take().unwrap_or_else(|| base.clone());
        let page = &mut self.pipeline;
        page.chosen.retain(|id| graph.node(*id).is_some());
        page.stops.retain(|id| graph.node(*id).is_some());
        if page.note.is_some_and(|i| i >= graph.notes.len()) {
            page.note = None;
        }
        if let (1, Some(id)) = (page.chosen.len(), page.chosen.first()) {
            self.runs.look(&ctx, *id);
        }
        let board = self.runs.canvas.as_ref();
        let line = |b: &'_ Board| {
            let at = page.shown.unwrap_or(b.now);
            (at < b.lines.len()).then_some(at)
        };
        let told = Told {
            line: board.and_then(|b| Some(&b.lines[line(b)?])),
            fresh: board.map(|b| fresh(b, &graph)).unwrap_or_default(),
            busy: board.is_some_and(Board::busy),
        };
        let p = controls::palette(ui);
        let side = egui::Frame::new().fill(p.surface_raised).inner_margin(12);
        let whole = ui.available_rect_before_wrap();
        if whole.width() > 900.0 {
            let middle = Rect::from_min_max(
                whole.min + vec2(LIST, 0.0),
                whole.max - vec2(SIDE + WIDTH, 100.0),
            );
            let middle = page.view.frame(middle).back(middle.center());
            egui::Panel::left("steps")
                .resizable(false)
                .exact_size(LIST)
                .frame(side)
                .show(ui, |ui| page.palette(ui, &mut graph, middle, &self.tr));
        }
        egui::Panel::right("step")
            .resizable(false)
            .exact_size(SIDE)
            .frame(side)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width() - 6.0);
                        let (asset, runs) = (&mut self.asset, &self.runs);
                        page.inspector(ui, asset, runs, &mut graph, &told, &self.tr, &mut act);
                    });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                page.canvas(ui, &mut graph, &told, &self.tr, &mut act);
            });
        if graph != base {
            // One step for a whole stroke of the pointer or a typed name.
            let wait = ui.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
            if wait && act.is_none() {
                self.pipeline.draft = Some(graph);
                ctx.request_repaint();
            } else {
                self.change_graph(&ctx, graph);
            }
        }
        match act {
            None => {}
            Some(Act::Run(options)) => self.run_pipeline(&ctx, options),
            Some(Act::Stop) => self.runs.stop(Place::Canvas),
            Some(Act::Keep) => self.recipes.keep(self.asset.history.now()),
            Some(Act::Recipes) => self.page = Page::Recipes,
        }
    }

    pub(crate) fn change_graph(&mut self, ctx: &egui::Context, graph: Project) {
        self.asset.history.change(|p| *p = graph);
        self.asset.sync(ctx);
    }

    /// What was typed is not lost when another page is opened.
    pub(crate) fn settle_pipeline(&mut self, ctx: &egui::Context) {
        if self.page != Page::Pipeline
            && let Some(graph) = self.pipeline.draft.take()
        {
            self.change_graph(ctx, graph);
        }
    }

    fn pipeline_header(&mut self, ui: &mut Ui, act: &mut Option<Act>) {
        let title = match self.project_name() {
            Some(name) => format!("{} · {name}", self.tr.tr("page-pipeline")),
            None => self.tr.tr("page-pipeline"),
        };
        pages::header_with(ui, &title, |ui| {
            let tr = &self.tr;
            let empty = self.asset.history.now().nodes().is_empty();
            let board = self.runs.canvas.as_ref();
            if board.is_some_and(Board::busy) {
                let stop = Button::new(tr.tr("bake-stop")).icon(Icon::STOP);
                if ui.add(stop.kind(Look::Primary)).clicked() {
                    *act = Some(Act::Stop);
                }
            } else {
                let halted = board.and_then(|b| Some((b, b.halted()?)));
                if let Some((board, at)) = halted {
                    let on = Button::new(tr.tr("run-go-on")).icon(Icon::PLAY);
                    if ui.add(on.kind(Look::Primary)).clicked() {
                        let mut options = board.options.clone();
                        options.passed.insert(at);
                        options.stops = self.pipeline.stops.clone();
                        // What was to be done again is done.
                        options.again = None;
                        *act = Some(Act::Run(options));
                    }
                }
                let look = if halted.is_some() {
                    Look::Plain
                } else {
                    Look::Primary
                };
                let run = Button::new(tr.tr("run-start")).icon(Icon::PLAY).kind(look);
                let run = ui.add_enabled(!empty && !self.runs.busy(), run);
                tour::mark(&run, Target::RunSteps);
                if run.clicked() {
                    *act = Some(Act::Run(self.pipeline.options()));
                }
            }
            let keep = Button::new(tr.tr("recipe-keep")).icon(Icon::RECIPE);
            if ui.add_enabled(!empty, keep).clicked() {
                *act = Some(Act::Keep);
            }
            self.project_buttons(ui);
        });
    }

    fn run_pipeline(&mut self, ctx: &egui::Context, options: Options) {
        if self.runs.busy() {
            return;
        }
        self.pipeline.shown = None;
        let options = Options {
            known: self.known_files(),
            ..options
        };
        let graph = self.asset.history.now().clone();
        self.runs
            .start(ctx, Place::Canvas, graph, Vec::new(), options);
    }

    /// Files and folders that were picked for a node.
    pub(crate) fn step_picked(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, ask: Ask) {
        let (Ask::StepModel(id) | Ask::StepFolder(id)) = ask else {
            return;
        };
        let mut files = files.into_iter();
        let Some(first) = files.next() else { return };
        self.runs.known.push(first.clone());
        let mut graph = self.placed();
        let Some(mut op) = graph.node(id).map(|n| n.op.clone()) else {
            return;
        };
        match &mut op {
            Op::Model {
                path, more, frame, ..
            } => {
                *frame = peltit_mesh::Format::of(&first).and_then(peltit_mesh::Format::guess);
                *more = files.collect();
                self.runs.known.extend(more.iter().cloned());
                *path = first;
            }
            Op::Files { folder, .. } => *folder = first,
            Op::Maps { folder } => *folder = Some(first),
            Op::Export { how } => how.folder = Some(first),
            _ => return,
        }
        graph.edit(id, op);
        self.change_graph(ctx, graph);
    }
}

/// The line at the foot: what is done now, how far it is, how long it took.
pub fn status(ui: &mut Ui, board: &Board, tr: &Localizer) {
    let p = controls::palette(ui);
    let frame = egui::Frame::new()
        .fill(p.surface_raised)
        .inner_margin(egui::Margin::symmetric(14, 0));
    egui::Panel::bottom("run-status")
        .exact_size(30.0)
        .resizable(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let line = board.lines.get(board.now);
                let mut text = match (board.outcome, line.and_then(Line::working)) {
                    (None, Some((id, share))) => {
                        let node = board.graph.node(id);
                        let name = node.map(|n| nodes::name(&n.op, tr)).unwrap_or_default();
                        format!("{name}: {:.0}%", share * 100.0)
                    }
                    (None, None) => tr.tr("run-works"),
                    (Some(end), _) => outcome(end, tr),
                };
                if let Some(line) = line.filter(|_| board.lines.len() > 1) {
                    let (now, all) = (board.now + 1, board.lines.len());
                    text = format!("{} ({now}/{all}) · {text}", line.name);
                }
                controls::hint(ui, &text);
                if board.busy() {
                    let (rect, _) = ui.allocate_exact_size(vec2(160.0, 5.0), Sense::hover());
                    ui.painter().rect_filled(rect, 3.0, p.surface_sunken);
                    let done = rect.with_max_x(rect.left() + rect.width() * board.share());
                    ui.painter().rect_filled(done, 3.0, p.accent);
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs(1));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let time = if board.busy() {
                        board.start.elapsed().as_secs() as f32
                    } else {
                        board.seconds
                    };
                    controls::hint(ui, &seconds(time, tr));
                });
            });
        });
}

fn outcome(end: peltit_work::run::Outcome, tr: &Localizer) -> String {
    use peltit_work::run::Outcome;
    match end {
        Outcome::Done => tr.tr("run-done"),
        Outcome::Failed => tr.tr("run-ended-badly"),
        Outcome::Halted => tr.tr("run-paused"),
        Outcome::Cancelled => tr.tr("run-cancelled"),
    }
}
