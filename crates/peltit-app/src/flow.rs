// SPDX-License-Identifier: Apache-2.0

//! The canvas: the nodes of the picked material, their joints, and what the
//! chosen node can be set to. Only what is seen is drawn, and the small
//! pictures of the nodes are counted aside.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{
    self, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};
use peltit_graph::{
    Baked, Channel, Engine, Graph, ImageKind, Kind, Mode, Node, Noise, Op, Pattern, Wear,
};
use peltit_i18n::Localizer;
use peltit_texture::Image;
use peltit_texture::photo::Slope;
use peltit_ui_kit::controls::{self, Button};
use peltit_ui_kit::{Icon, Palette, UNTINTED};

use crate::asset::{Ask, Asset, file_name};
use crate::dress::{Prepared, flat, prepared};
use crate::material_card::{channel_name, slider};
use crate::parameters::row;
use crate::tour::{self, Target};
use crate::uv_card::number;

const WIDTH: f32 = 170.0;
const HEAD: f32 = 28.0;
const THUMB: f32 = 64.0;
const SOCKET: f32 = 24.0;
/// The side of the pictures in pixels.
const PIXELS: u32 = 96;
const ZOOM: std::ops::RangeInclusive<f32> = 0.2..=2.0;
const INSPECTOR: f32 = 240.0;
/// The most nodes that the canvas lets be added; files may not hold more.
const MOST: usize = 500;

type Thumbs = Vec<(u32, Image)>;
type Drawn = (Graph, Option<(u64, usize)>);

/// The list of nodes to add, open at a place.
struct AddList {
    at: Pos2,
    /// The output that was pulled onto the empty ground.
    from: Option<u32>,
    search: String,
    fresh: bool,
}

/// Below this zoom the nodes carry no words.
const SMALL: f32 = 0.4;

pub struct Flow {
    pan: Vec2,
    zoom: f32,
    chosen: BTreeSet<u32>,
    /// The output a joint is pulled from.
    pulled: Option<u32>,
    /// The corner from which a frame is drawn around nodes.
    frame: Option<Pos2>,
    list: Option<AddList>,
    /// The material that is on the canvas, to fit another one in.
    of: Option<(usize, String)>,
    thumbs: HashMap<u32, TextureHandle>,
    drawn: Option<Drawn>,
    asked: Option<Drawn>,
    news: (Sender<Thumbs>, Receiver<Thumbs>),
}

impl Flow {
    pub fn has_chosen(&self) -> bool {
        !self.chosen.is_empty()
    }
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            chosen: BTreeSet::new(),
            pulled: None,
            frame: None,
            list: None,
            of: None,
            thumbs: HashMap::new(),
            drawn: None,
            asked: None,
            news: channel(),
        }
    }
}

fn noise_key(noise: Noise) -> &'static str {
    match noise {
        Noise::Perlin => "noise-perlin",
        Noise::Simplex => "noise-simplex",
        Noise::Worley => "noise-worley",
        Noise::Voronoi => "noise-voronoi",
        Noise::Cracks => "noise-cracks",
    }
}

fn pattern_key(pattern: Pattern) -> &'static str {
    match pattern {
        Pattern::Checker => "pattern-checker",
        Pattern::Stripes => "pattern-stripes",
        Pattern::Gradient => "pattern-gradient",
        Pattern::Bricks => "pattern-bricks",
        Pattern::Wood => "pattern-wood",
        Pattern::Metal => "pattern-metal",
    }
}

fn mode_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Mix => "mode-mix",
        Mode::Multiply => "mode-multiply",
        Mode::Screen => "mode-screen",
        Mode::Overlay => "mode-overlay",
        Mode::Add => "mode-add",
        Mode::Subtract => "mode-subtract",
        Mode::Darken => "mode-darken",
        Mode::Lighten => "mode-lighten",
    }
}

fn baked_name(map: Baked, tr: &Localizer) -> String {
    match map {
        Baked::Ao => tr.tr("map-ao"),
        Baked::Curvature => tr.tr("map-curvature"),
        Baked::Thickness => tr.tr("map-thickness"),
        Baked::Cavity => tr.tr("map-cavity"),
        Baked::Normal => tr.tr("map-normal"),
    }
}

fn image_key(kind: ImageKind) -> &'static str {
    match kind {
        ImageKind::Color => "image-color",
        ImageKind::Grey => "image-grey",
        ImageKind::NormalGl => "role-normal-gl",
        ImageKind::NormalDx => "role-normal-dx",
        ImageKind::Red => "image-red",
        ImageKind::Green => "image-green",
        ImageKind::Blue => "image-blue",
        ImageKind::Alpha => "image-alpha",
    }
}

fn wear_key(wear: Wear) -> &'static str {
    match wear {
        Wear::Edges => "wear-edges",
        Wear::Dirt => "wear-dirt",
    }
}

fn name(op: &Op, tr: &Localizer) -> String {
    match op {
        Op::Value { .. } => tr.tr("node-value"),
        Op::Color { .. } => tr.tr("node-color"),
        Op::Noise { noise, .. } => tr.tr(noise_key(*noise)),
        Op::Pattern { pattern, .. } => tr.tr(pattern_key(*pattern)),
        Op::Image { .. } => tr.tr("node-image"),
        Op::Baked { map } => {
            let map = baked_name(*map, tr);
            tr.tr_args("node-baked", &[("map", &map)])
        }
        Op::Levels { .. } => tr.tr("node-levels"),
        Op::Ramp { .. } => tr.tr("node-ramp"),
        Op::Blend { .. } => tr.tr("node-blend"),
        Op::Tile { .. } => tr.tr("node-tile"),
        Op::Blur { .. } => tr.tr("node-blur"),
        Op::Warp { .. } => tr.tr("node-warp"),
        Op::Normal { .. } => tr.tr("node-normal"),
        Op::Combine { .. } => tr.tr("node-combine"),
        Op::Wear { wear, .. } => tr.tr(wear_key(*wear)),
        Op::Output { channel } => {
            let channel = channel_name(*channel, tr);
            tr.tr_args("node-output", &[("channel", &channel)])
        }
    }
}

fn socket_name(op: &Op, i: usize, tr: &Localizer) -> String {
    match (op, i) {
        (Op::Blend { .. } | Op::Combine { .. }, 0) => tr.tr("socket-below"),
        (Op::Blend { .. } | Op::Combine { .. }, 1) => tr.tr("socket-above"),
        (Op::Blend { .. }, _) => tr.tr("socket-mask"),
        (Op::Warp { .. }, 1) => tr.tr("socket-shift"),
        (Op::Wear { .. }, 0) => tr.tr("map-curvature"),
        (Op::Wear { .. }, 1) => tr.tr("map-ao"),
        (Op::Wear { .. }, _) => tr.tr("socket-noise"),
        _ => tr.tr("socket-input"),
    }
}

/// Every node that can be added, as it is at first.
fn all(graph: &Graph) -> Vec<Op> {
    let mut out = vec![
        Op::Value { value: 0.5 },
        Op::Color { color: [0.6; 3] },
        Op::Image {
            path: Default::default(),
            kind: ImageKind::Color,
        },
    ];
    let noises = [
        Noise::Perlin,
        Noise::Simplex,
        Noise::Worley,
        Noise::Voronoi,
        Noise::Cracks,
    ];
    out.extend(noises.map(|noise| Op::Noise {
        noise,
        scale: 8,
        octaves: 5,
        rough: 0.5,
        seed: 1,
    }));
    let patterns = [
        Pattern::Checker,
        Pattern::Stripes,
        Pattern::Gradient,
        Pattern::Bricks,
        Pattern::Wood,
        Pattern::Metal,
    ];
    out.extend(patterns.map(|pattern| Op::Pattern {
        pattern,
        scale: 4,
        detail: 0.4,
        seed: 1,
    }));
    let baked = [
        Baked::Ao,
        Baked::Curvature,
        Baked::Thickness,
        Baked::Cavity,
        Baked::Normal,
    ];
    out.extend(baked.map(|map| Op::Baked { map }));
    out.extend([Wear::Edges, Wear::Dirt].map(|wear| Op::Wear {
        wear,
        amount: 0.4,
        contrast: 0.7,
        uneven: 0.5,
    }));
    out.extend([
        Op::Blend {
            mode: Mode::Mix,
            amount: 1.0,
        },
        Op::Levels {
            from: 0.0,
            to: 1.0,
            middle: 1.0,
            invert: false,
        },
        Op::Ramp {
            stops: vec![(0.0, [0.1; 3]), (1.0, [0.9; 3])],
        },
        Op::Tile {
            times: [2, 2],
            offset: [0.0; 2],
        },
        Op::Blur { radius: 4.0 },
        Op::Warp { amount: 0.1 },
        Op::Normal {
            slope: Slope::Sobel,
            strength: 1.0,
        },
        Op::Combine { strength: 1.0 },
    ]);
    let free = Channel::ALL
        .into_iter()
        .filter(|c| graph.output(*c).is_none());
    out.extend(free.map(|channel| Op::Output { channel }));
    out
}

fn icon(op: &Op) -> Icon {
    match op {
        Op::Image { .. } => Icon::IMAGE,
        Op::Output { .. } => Icon::SPHERE,
        Op::Baked { .. } | Op::Wear { .. } => Icon::ASSET,
        Op::Blend { .. } | Op::Combine { .. } => Icon::LAYERS,
        Op::Value { .. } | Op::Color { .. } => Icon::CHANNELS,
        _ => Icon::FLOW,
    }
}

fn height(op: &Op) -> f32 {
    HEAD + (op.sockets().len() as f32 * SOCKET).max(THUMB) + 14.0
}

fn tone(kind: Option<Kind>, p: &Palette) -> egui::Color32 {
    match kind {
        Some(Kind::Color) => p.warning,
        Some(Kind::Normal) => p.accent,
        Some(Kind::Grey) | None => p.text_muted,
    }
}

/// The points from the middle of the canvas to the screen and back.
#[derive(Clone, Copy)]
struct Frame {
    start: Vec2,
    zoom: f32,
}

impl Frame {
    fn pos(self, at: [f32; 2]) -> Pos2 {
        (self.start + Vec2::from(at) * self.zoom).to_pos2()
    }

    fn back(self, at: Pos2) -> [f32; 2] {
        ((at.to_vec2() - self.start) / self.zoom).into()
    }

    fn node(self, node: &Node) -> Rect {
        let size = vec2(WIDTH, height(&node.op)) * self.zoom;
        Rect::from_min_size(self.pos(node.at), size)
    }

    fn input(self, node: &Node, i: usize) -> Pos2 {
        let y = HEAD + 12.0 + (i as f32 + 0.5) * SOCKET;
        self.pos([node.at[0], node.at[1] + y])
    }

    fn output(self, node: &Node) -> Pos2 {
        let y = HEAD + 6.0 + THUMB / 2.0;
        self.pos([node.at[0] + WIDTH, node.at[1] + y])
    }
}

fn bounds(graph: &Graph) -> Option<Rect> {
    let one = Frame {
        start: Vec2::ZERO,
        zoom: 1.0,
    };
    graph.nodes.iter().map(|n| one.node(n)).reduce(Rect::union)
}

fn joint(painter: &egui::Painter, from: Pos2, to: Pos2, stroke: Stroke) {
    let bend = ((to.x - from.x).abs() * 0.5).clamp(24.0, 160.0);
    let points = [from, from + vec2(bend, 0.0), to - vec2(bend, 0.0), to];
    let line = egui::epaint::CubicBezierShape::from_points_stroke(
        points,
        false,
        stroke.color.gamma_multiply(0.0),
        stroke,
    );
    painter.add(line);
}

/// Shapes tell the kinds apart as well as colours do.
fn port(painter: &egui::Painter, at: Pos2, kind: Option<Kind>, full: bool, zoom: f32, p: &Palette) {
    let r = 5.5 * zoom.max(0.6);
    let ink = tone(kind, p);
    let fill = if full { ink } else { p.surface_raised };
    let line = Stroke::new(1.5, ink);
    match kind {
        Some(Kind::Color) => {
            let square = Rect::from_center_size(at, Vec2::splat(r * 1.8));
            painter.rect(square, 1.0, fill, line, StrokeKind::Middle);
        }
        Some(Kind::Normal) => {
            let r = r * 1.25;
            let points = vec![
                at - vec2(0.0, r),
                at + vec2(r, 0.0),
                at + vec2(0.0, r),
                at - vec2(r, 0.0),
            ];
            painter.add(egui::Shape::convex_polygon(points, fill, line));
        }
        _ => {
            painter.circle(at, r, fill, line);
        }
    }
}

impl Flow {
    fn fit(&mut self, graph: &Graph, room: Rect) {
        let Some(all) = bounds(graph) else {
            return;
        };
        // The tools lie along the top.
        let size = room.size() - vec2(0.0, 48.0);
        let zoom = (size / (all.size() + Vec2::splat(40.0))).min_elem();
        self.zoom = zoom.clamp(*ZOOM.start(), 1.0);
        self.pan = size / 2.0 + vec2(0.0, 48.0) - all.center().to_vec2() * self.zoom;
    }

    /// Asks for the small pictures once something has changed.
    fn tend(&mut self, ctx: &egui::Context, asset: &Asset, graph: &Graph) {
        while let Ok(images) = self.news.1.try_recv() {
            self.drawn = self.asked.take();
            self.thumbs.clear();
            for (id, image) in images {
                let (w, h, pixels) = image.preview(PIXELS);
                let size = [w as usize, h as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                let texture = ctx.load_texture("node", image, egui::TextureOptions::LINEAR);
                self.thumbs.insert(id, texture);
            }
        }
        if self.asked.is_some() {
            return;
        }
        let bake = asset.fitting().cloned();
        let level = asset.bake.level;
        let stamp = bake.as_ref().map(|b| (b.stamp, b.owner(level)));
        let wanted = (flat(graph), stamp);
        if self.drawn.as_ref() == Some(&wanted) {
            return;
        }
        self.asked = Some(wanted.clone());
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || {
                let mut engine = Engine::default();
                let baked = bake.as_ref().zip(wanted.1);
                let baked: Option<Prepared> = baked.map(|(b, (_, level))| prepared(b, level, 0));
                engine.set_baked(baked.unwrap_or_default());
                let mut out = Vec::new();
                for node in &wanted.0.nodes {
                    // One that lacks something only has no picture.
                    let made = engine.run(&wanted.0, &[node.id], PIXELS, &|| true);
                    if let Some(image) = made.ok().and_then(|mut m| m.remove(&node.id)) {
                        out.push((node.id, (*image).clone()));
                    }
                }
                out
            };
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let _ = send.send(out.unwrap_or_default());
            wake.request_repaint();
        });
    }

    pub fn show(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let picked = asset.dress.picked;
        let mut layers = asset.worn().to_vec();
        let Some(layer) = layers.get_mut(picked) else {
            return;
        };
        let before = layer.graph.clone();
        self.chosen.retain(|id| before.node(*id).is_some());
        self.tend(&ui.ctx().clone(), asset, &before);
        let whole = ui.available_rect_before_wrap();
        let side = self.chosen.len() == 1 && whole.width() > INSPECTOR * 2.0;
        let mut room = whole;
        if side {
            room.max.x -= INSPECTOR;
        }
        let of = Some((picked, layer.name.clone()));
        if self.of != of {
            self.of = of;
            self.chosen.clear();
            self.fit(&layer.graph, room);
        }
        self.canvas(ui, room, asset, &mut layer.graph, tr);
        if side {
            let place = Rect::from_min_max(pos2(room.right(), whole.top()), whole.max);
            self.inspector(ui, place, asset, &mut layer.graph, tr);
        }
        if layer.graph != before {
            asset.edit_worn(ui, layers);
        }
    }

    fn canvas(
        &mut self,
        ui: &mut Ui,
        room: Rect,
        asset: &mut Asset,
        graph: &mut Graph,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let id = ui.scope_id().with("canvas");
        let ground = ui.interact(room, id, Sense::click_and_drag());
        ground.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr.tr("panel-graph"))
        });
        tour::mark(&ground, Target::Flow);
        self.steer(ui, room, &ground);
        let frame = Frame {
            start: room.min.to_vec2() + self.pan,
            zoom: self.zoom,
        };
        let painter = ui.painter_at(room);
        painter.rect_filled(room, 0.0, p.surface_sunken);
        dots(&painter, room, frame, &p);

        let kinds = graph.kinds().unwrap_or_default();
        self.nodes(ui, room, frame, graph, &kinds, tr);
        self.minimap(ui, room, graph, &p);
        self.tools(ui, room, frame, asset, graph, tr);
        self.keys(ui, room, graph);
        self.add_list(ui, room, frame, asset, graph, tr);
    }

    /// Moves and scales the canvas, and draws a frame around nodes.
    fn steer(&mut self, ui: &Ui, room: Rect, ground: &egui::Response) {
        let (zoom, scroll, shift, at, hand) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta(),
                i.modifiers.shift,
                i.pointer.hover_pos(),
                i.pointer.middle_down(),
            )
        });
        let over = ui.rect_contains_pointer(room) && self.list.is_none();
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
            self.frame = ui.input(|i| i.pointer.press_origin());
        }
        if ground.dragged_by(egui::PointerButton::Primary) && self.frame.is_none() {
            self.pan += ground.drag_delta();
        }
        if ground.clicked() {
            self.chosen.clear();
        }
        if let Some(at) = ground
            .interact_pointer_pos()
            .filter(|_| ground.secondary_clicked())
        {
            self.open_list(at, None);
        }
    }

    fn open_list(&mut self, at: Pos2, from: Option<u32>) {
        self.list = Some(AddList {
            at,
            from,
            search: String::new(),
            fresh: true,
        });
    }

    fn nodes(
        &mut self,
        ui: &mut Ui,
        room: Rect,
        frame: Frame,
        graph: &mut Graph,
        kinds: &BTreeMap<u32, Kind>,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let painter = ui.painter_at(room);
        for node in &graph.nodes {
            for (i, from) in node.inputs.iter().enumerate() {
                let Some(from) = from.and_then(|f| graph.node(f)) else {
                    continue;
                };
                let (a, b) = (frame.output(from), frame.input(node, i));
                if !Rect::from_two_pos(a, b).expand(160.0).intersects(room) {
                    continue;
                }
                let lit = self.chosen.contains(&from.id) || self.chosen.contains(&node.id);
                let ink = tone(kinds.get(&from.id).copied(), &p);
                let width = if lit { 2.5 } else { 1.5 };
                joint(&painter, a, b, Stroke::new(width, ink));
            }
        }
        let old = graph.clone();
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let mut raised = None;
        for node in &old.nodes {
            let rect = frame.node(node);
            if !rect.expand(12.0).intersects(room) {
                continue;
            }
            let title = name(&node.op, tr);
            let id = ui.scope_id().with(("node", node.id));
            let on = self.chosen.contains(&node.id);
            let body = ui.interact(rect.intersect(room), id, Sense::click_and_drag());
            body.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &title));
            let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
            if body.clicked() && more && on {
                self.chosen.remove(&node.id);
            } else if body.clicked() || (body.drag_started() && !on) {
                if !more {
                    self.chosen.clear();
                }
                self.chosen.insert(node.id);
                raised = Some(node.id);
            }
            if body.dragged_by(egui::PointerButton::Primary) {
                let by = body.drag_delta() / self.zoom;
                for moved in &mut graph.nodes {
                    if self.chosen.contains(&moved.id) {
                        moved.at[0] += by.x;
                        moved.at[1] += by.y;
                    }
                }
            }
            self.paint_node(&painter, frame, node, &title, on, &body, &p, tr);
            self.ports(ui, room, frame, node, graph, kinds, tr);
            if self.zoom < SMALL {
                body.on_hover_text(title);
            }
        }
        // The one that was touched last lies above the others.
        if let Some(at) = raised.and_then(|id| graph.nodes.iter().position(|n| n.id == id)) {
            let node = graph.nodes.remove(at);
            graph.nodes.push(node);
        }
        self.pull(ui, room, frame, graph, kinds, pointer, &p);
        if let (Some(from), Some(to)) = (self.frame, pointer) {
            let area = Rect::from_two_pos(from, to);
            painter.rect(
                area,
                2.0,
                p.accent.gamma_multiply(0.12),
                Stroke::new(1.0, p.accent),
                StrokeKind::Inside,
            );
            if !ui.input(|i| i.pointer.primary_down()) {
                let inside = graph
                    .nodes
                    .iter()
                    .filter(|n| area.intersects(frame.node(n)));
                self.chosen = inside.map(|n| n.id).collect();
                self.frame = None;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_node(
        &self,
        painter: &egui::Painter,
        frame: Frame,
        node: &Node,
        title: &str,
        on: bool,
        body: &egui::Response,
        p: &Palette,
        tr: &Localizer,
    ) {
        let (rect, zoom) = (frame.node(node), frame.zoom);
        let line = if on || body.has_focus() {
            Stroke::new(2.0, p.accent)
        } else if body.hovered() {
            Stroke::new(1.0, p.text_muted)
        } else {
            Stroke::new(1.0, p.border)
        };
        painter.rect(rect, 8.0 * zoom, p.surface_raised, line, StrokeKind::Inside);
        let thumb = Rect::from_min_size(
            rect.min + vec2(WIDTH - THUMB - 14.0, HEAD + 6.0) * zoom,
            Vec2::splat(THUMB * zoom),
        );
        match self.thumbs.get(&node.id) {
            Some(texture) => {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), thumb, whole, UNTINTED);
            }
            None => {
                painter.rect_filled(thumb, 2.0, p.surface_sunken);
            }
        }
        // Words that small could not be read: a sign, and the name in a tip.
        if zoom < SMALL {
            let mark = pos2((rect.left() + thumb.left()) / 2.0, rect.center().y);
            let mark = Rect::from_center_size(mark, Vec2::splat(16.0));
            icon(&node.op).paint(painter, mark, p.text_muted);
            return;
        }
        let mark = Rect::from_min_size(rect.min + vec2(9.0, 7.0) * zoom, Vec2::splat(15.0 * zoom));
        icon(&node.op).paint(painter, mark, p.text_muted);
        let write = |at: Pos2, text: &str, size: f32, ink, width: f32| {
            let font = FontId::proportional(size * zoom);
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width * zoom);
            painter.galley(at, painter.layout_job(job), ink);
        };
        let at = rect.min + vec2(30.0, 7.0) * zoom;
        write(at, title, 12.5, p.text, WIDTH - 40.0);
        for i in 0..node.inputs.len() {
            let at = frame.input(node, i) + vec2(12.0, -7.0) * zoom;
            let room = WIDTH - THUMB - 32.0;
            write(at, &socket_name(&node.op, i, tr), 11.0, p.text_muted, room);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ports(
        &mut self,
        ui: &mut Ui,
        room: Rect,
        frame: Frame,
        node: &Node,
        graph: &mut Graph,
        kinds: &BTreeMap<u32, Kind>,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        let painter = ui.painter_at(room);
        let reach = Vec2::splat(22.0);
        for (i, socket) in node.op.sockets().iter().enumerate() {
            let at = frame.input(node, i);
            let from = node.inputs.get(i).copied().flatten();
            port(&painter, at, socket.kind, from.is_some(), frame.zoom, &p);
            if !room.contains(at) {
                continue;
            }
            let id = ui.scope_id().with(("input", node.id, i));
            let place = Rect::from_center_size(at, reach);
            let response = ui.interact(place, id, Sense::drag());
            // A joint is taken off by its end and can go elsewhere.
            if response.drag_started()
                && let Some(from) = from
            {
                let _ = graph.join(None, node.id, i);
                self.pulled = Some(from);
            }
            response.on_hover_text(socket_name(&node.op, i, tr));
        }
        if matches!(node.op, Op::Output { .. }) {
            return;
        }
        let at = frame.output(node);
        port(
            &painter,
            at,
            kinds.get(&node.id).copied(),
            true,
            frame.zoom,
            &p,
        );
        if room.contains(at) {
            let id = ui.scope_id().with(("output", node.id));
            let place = Rect::from_center_size(at, reach);
            let response = ui.interact(place, id, Sense::drag());
            if response.drag_started() {
                self.pulled = Some(node.id);
            }
            response.on_hover_text(tr.tr("flow-pull"));
        }
    }

    /// The joint that follows the pointer.
    #[allow(clippy::too_many_arguments)]
    fn pull(
        &mut self,
        ui: &Ui,
        room: Rect,
        frame: Frame,
        graph: &mut Graph,
        kinds: &BTreeMap<u32, Kind>,
        pointer: Option<Pos2>,
        p: &Palette,
    ) {
        let (Some(from), Some(at)) = (self.pulled, pointer) else {
            return;
        };
        let Some(start) = graph.node(from).map(|n| frame.output(n)) else {
            self.pulled = None;
            return;
        };
        let target = target(graph, frame, from, at);
        let end = target.and_then(|(id, i)| graph.node(id).map(|n| frame.input(n, i)));
        let ink = tone(kinds.get(&from).copied(), p);
        let painter = ui.painter_at(room);
        joint(&painter, start, end.unwrap_or(at), Stroke::new(2.5, ink));
        if let Some(end) = end {
            painter.circle_stroke(end, 10.0, Stroke::new(2.0, p.accent));
        }
        if ui.input(|i| i.pointer.primary_down()) {
            return;
        }
        self.pulled = None;
        let over = graph.nodes.iter().any(|n| frame.node(n).contains(at));
        match target {
            Some((to, i)) => {
                let _ = graph.join(Some(from), to, i);
            }
            None if !over && room.contains(at) => self.open_list(at, Some(from)),
            None => {}
        }
    }

    fn minimap(&mut self, ui: &mut Ui, room: Rect, graph: &Graph, p: &Palette) {
        let Some(all) = bounds(graph).filter(|_| room.width() > 520.0 && room.height() > 260.0)
        else {
            return;
        };
        let place = Rect::from_min_size(room.max - vec2(172.0, 122.0), vec2(160.0, 110.0));
        let seen = Rect::from_min_size((-self.pan / self.zoom).to_pos2(), room.size() / self.zoom);
        // It is of no use while everything is seen.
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
        let one = Frame {
            start: Vec2::ZERO,
            zoom: 1.0,
        };
        for node in &graph.nodes {
            let on = self.chosen.contains(&node.id);
            let ink = if on { p.accent } else { p.text_muted };
            painter.rect_filled(to(one.node(node)), 1.0, ink);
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

    fn tools(
        &mut self,
        ui: &mut Ui,
        room: Rect,
        frame: Frame,
        asset: &Asset,
        graph: &mut Graph,
        tr: &Localizer,
    ) {
        let bar = Rect::from_min_size(room.min + vec2(8.0, 8.0), vec2(room.width() - 16.0, 36.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let add = ui.add(Button::new(tr.tr("flow-add")).icon(Icon::PLUS));
                if add.clicked() {
                    self.open_list(add.rect.left_bottom() + vec2(0.0, 6.0), None);
                }
                let back = Rect::from_min_size(ui.cursor().min, vec2(72.0, 34.0));
                let p = controls::palette(ui);
                ui.painter()
                    .rect_filled(back, 8.0, p.surface_raised.gamma_multiply(0.9));
                if controls::icon_button(ui, Icon::MOVE, &tr.tr("flow-fit"), false).clicked() {
                    self.fit(graph, room);
                }
                ui.add_enabled_ui(!self.chosen.is_empty(), |ui| {
                    let label = tr.tr("flow-remove");
                    if controls::icon_button(ui, Icon::TRASH, &label, false).clicked() {
                        self.remove(graph);
                    }
                });
                if self.asked.is_some() || asset.dress.working() {
                    ui.spinner();
                }
                if graph.nodes.len() < 2 && bar.width() > 500.0 {
                    controls::hint(ui, &tr.tr("flow-hint"));
                }
            });
        });
        let _ = frame;
    }

    fn remove(&mut self, graph: &mut Graph) {
        for id in std::mem::take(&mut self.chosen) {
            graph.remove(id);
        }
    }

    /// The chosen nodes once more, with the joints among them.
    fn duplicate(&mut self, graph: &mut Graph) {
        let mut twins = BTreeMap::new();
        let old: Vec<Node> = graph.nodes.clone();
        for node in old.iter().filter(|n| self.chosen.contains(&n.id)) {
            // A channel has only one end.
            if matches!(node.op, Op::Output { .. }) || graph.nodes.len() >= MOST {
                continue;
            }
            let at = [node.at[0] + 30.0, node.at[1] + 30.0];
            twins.insert(node.id, graph.add(node.op.clone(), &[], at));
        }
        for (from, to) in &twins {
            let inputs = old.iter().find(|n| n.id == *from).map(|n| n.inputs.clone());
            for (i, input) in inputs.into_iter().flatten().enumerate() {
                let input = input.map(|id| twins.get(&id).copied().unwrap_or(id));
                let _ = graph.join(input, *to, i);
            }
        }
        if !twins.is_empty() {
            self.chosen = twins.into_values().collect();
        }
    }

    fn keys(&mut self, ui: &Ui, room: Rect, graph: &mut Graph) {
        let typing = ui.ctx().text_edit_focused();
        if !ui.rect_contains_pointer(room) || typing || self.list.is_some() {
            return;
        }
        let none = egui::Modifiers::NONE;
        let command = egui::Modifiers::COMMAND;
        let (gone, twice, all, fit) = ui.input_mut(|i| {
            (
                i.consume_key(none, Key::Delete) || i.consume_key(none, Key::Backspace),
                i.consume_key(command, Key::D),
                i.consume_key(command, Key::A),
                i.consume_key(none, Key::F),
            )
        });
        if gone {
            self.remove(graph);
        }
        if twice {
            self.duplicate(graph);
        }
        if all {
            self.chosen = graph.nodes.iter().map(|n| n.id).collect();
        }
        if fit {
            self.fit(graph, room);
        }
    }

    fn add_list(
        &mut self,
        ui: &Ui,
        room: Rect,
        frame: Frame,
        asset: &mut Asset,
        graph: &mut Graph,
        tr: &Localizer,
    ) {
        let Some(list) = &mut self.list else {
            return;
        };
        let mut wanted = None;
        let fresh = std::mem::take(&mut list.fresh);
        let area = egui::Area::new(ui.scope_id().with("add-node"))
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
                        .max_height(300.0)
                        .show(ui, |ui| {
                            let mut first = true;
                            for op in all(graph) {
                                let title = name(&op, tr);
                                // After a joint only nodes that take one.
                                let takes = list.from.is_none() || !op.sockets().is_empty();
                                if !takes || !title.to_lowercase().contains(&search) {
                                    continue;
                                }
                                let line = controls::menu_action(ui, icon(&op), &title, "");
                                if line.clicked() || (enter && first) {
                                    wanted = Some(op);
                                }
                                first = false;
                            }
                            if first {
                                controls::hint(ui, &tr.tr("shelf-nothing"));
                            }
                        });
                });
            });
        let at = room.clamp(list.at);
        let from = list.from;
        let left = !fresh && area.response.clicked_elsewhere();
        if wanted.is_some() || left || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.list = None;
        }
        let Some(op) = wanted.filter(|_| graph.nodes.len() < MOST) else {
            return;
        };
        let mut at = frame.back(at);
        // From the button at the top it would lie under the tools.
        at[1] += 12.0;
        if matches!(op, Op::Image { .. }) {
            asset.dress.image_at = at;
            asset.ask = Some(Ask::NodeImage(None));
            return;
        }
        let id = graph.add(op, &[], at);
        if let Some(from) = from {
            let count = graph.node(id).map_or(0, |n| n.inputs.len());
            let _ = (0..count).find(|i| graph.join(Some(from), id, *i).is_ok());
        }
        self.chosen = BTreeSet::from([id]);
    }

    fn inspector(
        &mut self,
        ui: &mut Ui,
        place: Rect,
        asset: &mut Asset,
        graph: &mut Graph,
        tr: &Localizer,
    ) {
        let p = controls::palette(ui);
        ui.painter().rect_filled(place, 0.0, p.surface_raised);
        ui.painter()
            .vline(place.left(), place.y_range(), Stroke::new(1.0, p.divider()));
        let Some(node) = self.chosen.first().and_then(|id| graph.node_mut(*id)) else {
            return;
        };
        let inner = egui::UiBuilder::new().max_rect(place.shrink(12.0));
        ui.scope_builder(inner, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.push_id(node.id, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        controls::heading(ui, &name(&node.op, tr), 14.0);
                        let id = node.id;
                        settings(ui, asset, id, &mut node.op, tr);
                    });
                });
        });
    }
}

/// The input under the pointer that takes `from`: a socket near it, or the
/// first free one of the node under it.
fn target(graph: &Graph, frame: Frame, from: u32, at: Pos2) -> Option<(u32, usize)> {
    let fits = |id: u32, i: usize| {
        let mut trial = graph.clone();
        id != from && trial.join(Some(from), id, i).is_ok()
    };
    for node in graph.nodes.iter().rev() {
        let mut sockets = 0..node.inputs.len();
        if let Some(i) = sockets.find(|i| frame.input(node, *i).distance(at) < 14.0) {
            return fits(node.id, i).then_some((node.id, i));
        }
        if frame.node(node).contains(at) {
            let free = (0..node.inputs.len()).filter(|i| node.inputs[*i].is_none());
            return free.map(|i| (node.id, i)).find(|(id, i)| fits(*id, *i));
        }
    }
    None
}

fn dots(painter: &egui::Painter, room: Rect, frame: Frame, p: &Palette) {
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

/// A button with what is chosen that opens the others.
fn pick<T: Copy + PartialEq>(
    ui: &mut Ui,
    label: &str,
    now: &mut T,
    all: &[T],
    name: impl Fn(T) -> String,
) {
    row(ui, |ui| {
        controls::hint(ui, label);
        let button = ui.add(Button::new(name(*now)).icon(Icon::DOWN));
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

fn whole(ui: &mut Ui, label: &str, now: &mut u32, most: u32) {
    row(ui, |ui| {
        let range = 1.0..=f64::from(most);
        if let Some(n) = number(ui, label, f64::from(*now), range, 0) {
            *now = n.round() as u32;
        }
    });
}

fn share(ui: &mut Ui, label: &str, now: &mut f32) {
    slider(ui, label, now, 0.0..=1.0);
}

fn settings(ui: &mut Ui, asset: &mut Asset, id: u32, op: &mut Op, tr: &Localizer) {
    match op {
        Op::Value { value } => share(ui, &tr.tr("channel-value"), value),
        Op::Color { color } => {
            let label = controls::hint(ui, &tr.tr("channel-value")).id;
            ui.color_edit_button_rgb(color).labelled_by(label);
        }
        Op::Noise {
            noise,
            scale,
            octaves,
            rough,
            seed,
        } => {
            let all = [
                Noise::Perlin,
                Noise::Simplex,
                Noise::Worley,
                Noise::Voronoi,
                Noise::Cracks,
            ];
            pick(ui, &tr.tr("node-kind"), noise, &all, |n| {
                tr.tr(noise_key(n))
            });
            whole(ui, &tr.tr("node-scale"), scale, 512);
            whole(ui, &tr.tr("node-octaves"), octaves, 10);
            share(ui, &tr.tr("node-rough"), rough);
            whole(ui, &tr.tr("node-seed"), seed, 9999);
        }
        Op::Pattern {
            pattern,
            scale,
            detail,
            seed,
        } => {
            let all = [
                Pattern::Checker,
                Pattern::Stripes,
                Pattern::Gradient,
                Pattern::Bricks,
                Pattern::Wood,
                Pattern::Metal,
            ];
            pick(ui, &tr.tr("node-kind"), pattern, &all, |n| {
                tr.tr(pattern_key(n))
            });
            whole(ui, &tr.tr("node-scale"), scale, 512);
            share(ui, &tr.tr("node-detail"), detail);
            whole(ui, &tr.tr("node-seed"), seed, 9999);
        }
        Op::Image { path, kind } => {
            let text = file_name(path);
            controls::hint(ui, &text).on_hover_text(path.display().to_string());
            let other = Button::new(tr.tr("node-other-image")).icon(Icon::IMAGE);
            if ui.add(other).clicked() {
                asset.ask = Some(Ask::NodeImage(Some(id)));
            }
            let all = [
                ImageKind::Color,
                ImageKind::Grey,
                ImageKind::NormalGl,
                ImageKind::NormalDx,
                ImageKind::Red,
                ImageKind::Green,
                ImageKind::Blue,
                ImageKind::Alpha,
            ];
            pick(ui, &tr.tr("node-read-as"), kind, &all, |k| {
                tr.tr(image_key(k))
            });
        }
        Op::Baked { map } => {
            let all = [
                Baked::Ao,
                Baked::Curvature,
                Baked::Thickness,
                Baked::Cavity,
                Baked::Normal,
            ];
            pick(ui, &tr.tr("node-kind"), map, &all, |m| baked_name(m, tr));
        }
        Op::Levels {
            from,
            to,
            middle,
            invert,
        } => {
            share(ui, &tr.tr("node-from"), from);
            share(ui, &tr.tr("node-to"), to);
            slider(ui, &tr.tr("node-middle"), middle, 0.1..=10.0);
            controls::toggle(ui, invert, &tr.tr("channel-invert"));
        }
        Op::Ramp { stops } => ramp(ui, stops, tr),
        Op::Blend { mode, amount } => {
            let all = [
                Mode::Mix,
                Mode::Multiply,
                Mode::Screen,
                Mode::Overlay,
                Mode::Add,
                Mode::Subtract,
                Mode::Darken,
                Mode::Lighten,
            ];
            pick(ui, &tr.tr("node-mode"), mode, &all, |m| tr.tr(mode_key(m)));
            share(ui, &tr.tr("node-amount"), amount);
        }
        Op::Tile { times, offset } => {
            whole(ui, &tr.tr("material-times-u"), &mut times[0], 512);
            whole(ui, &tr.tr("material-times-v"), &mut times[1], 512);
            share(ui, &tr.tr("material-offset-u"), &mut offset[0]);
            share(ui, &tr.tr("material-offset-v"), &mut offset[1]);
        }
        Op::Blur { radius } => {
            slider(ui, &tr.tr("node-radius"), radius, 0.0..=200.0);
        }
        Op::Warp { amount } => share(ui, &tr.tr("node-amount"), amount),
        Op::Normal { slope, strength } => {
            pick(ui, &tr.tr("node-slope"), slope, &Slope::ALL, |s| {
                format!("{s:?}")
            });
            slider(ui, &tr.tr("channel-strength"), strength, 0.0..=20.0);
        }
        Op::Combine { strength } => {
            slider(ui, &tr.tr("channel-strength"), strength, 0.0..=4.0);
        }
        Op::Wear {
            wear,
            amount,
            contrast,
            uneven,
        } => {
            pick(
                ui,
                &tr.tr("node-kind"),
                wear,
                &[Wear::Edges, Wear::Dirt],
                |w| tr.tr(wear_key(w)),
            );
            share(ui, &tr.tr("node-amount"), amount);
            share(ui, &tr.tr("node-contrast"), contrast);
            share(ui, &tr.tr("node-uneven"), uneven);
        }
        Op::Output { .. } => {
            controls::hint(ui, &tr.tr("node-output-hint"));
        }
    }
}

fn ramp(ui: &mut Ui, stops: &mut Vec<(f32, [f32; 3])>, tr: &Localizer) {
    let mut remove = None;
    let many = stops.len() > 1;
    for (i, (at, color)) in stops.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = 84.0;
                let button = ui.color_edit_button_rgb(color);
                let label = tr.tr("node-color");
                ui.ctx()
                    .accesskit_node_builder(button.id, |n| n.set_label(label));
                let slider = ui.add(egui::Slider::new(at, 0.0..=1.0).max_decimals(2));
                let label = tr.tr("node-place");
                ui.ctx()
                    .accesskit_node_builder(slider.id, |n| n.set_label(label));
                ui.add_enabled_ui(many, |ui| {
                    let label = tr.tr("node-stop-remove");
                    if controls::icon_button(ui, Icon::CLOSE, &label, false).clicked() {
                        remove = Some(i);
                    }
                });
            });
        });
    }
    if let Some(i) = remove {
        stops.remove(i);
    }
    let add = Button::new(tr.tr("node-stop-add")).icon(Icon::PLUS);
    if ui.add_enabled(stops.len() < 16, add).clicked() {
        stops.push((0.5, [0.5; 3]));
    }
}

#[cfg(test)]
impl Flow {
    pub fn is_busy(&self) -> bool {
        self.asked.is_some()
    }

    pub fn choose_first(&mut self) {
        self.chosen = BTreeSet::from([1]);
    }
}
