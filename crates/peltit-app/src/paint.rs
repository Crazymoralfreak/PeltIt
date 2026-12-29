// SPDX-License-Identifier: Apache-2.0

//! Painting on the model: the tools, the hand, and what becomes of it in
//! the layers of the project.

use std::sync::Arc;

use eframe::egui::{self, Key, Pos2, Rect, Stroke as Line, Ui, vec2};
use glam::{DVec2, Vec3};
use peltit_graph::{Channel, Graph};
use peltit_i18n::Localizer;
use peltit_paint::{
    Body, Brush, Curve, Ink, Lay, Mark, Marks, Pen, Point, Press, Spot, Spray, Spread, Symmetry,
    Tip, Way, What, drip, spray,
};
use peltit_project::{Slot, Worn};
use peltit_render::{Camera, Shading};
use peltit_ui_kit::controls;
use peltit_ui_kit::{Icon, Palette};

use crate::asset::Asset;

/// More paths than this in one stroke only slow it down.
const MOST_PATHS: usize = 20_000;
/// How near the pointer has to be to a point of a curve, in points.
const NEAR: f32 = 11.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Brush,
    Eraser,
    Fill,
    Stamp,
    Spray,
    Drip,
    Curve,
    Mask,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Brush,
        Tool::Eraser,
        Tool::Fill,
        Tool::Stamp,
        Tool::Spray,
        Tool::Drip,
        Tool::Curve,
        Tool::Mask,
    ];

    pub fn name_key(self) -> &'static str {
        match self {
            Tool::Brush => "paint-brush",
            Tool::Eraser => "paint-eraser",
            Tool::Fill => "paint-fill",
            Tool::Stamp => "paint-stamp",
            Tool::Spray => "paint-spray",
            Tool::Drip => "paint-drip",
            Tool::Curve => "paint-curve",
            Tool::Mask => "paint-mask",
        }
    }

    fn hint_key(self) -> &'static str {
        match self {
            Tool::Brush => "paint-brush-hint",
            Tool::Eraser => "paint-eraser-hint",
            Tool::Fill => "paint-fill-hint",
            Tool::Stamp => "paint-stamp-hint",
            Tool::Spray => "paint-spray-hint",
            Tool::Drip => "paint-drip-hint",
            Tool::Curve => "paint-curve-hint",
            Tool::Mask => "paint-mask-hint",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Tool::Brush => Icon::BRUSH,
            Tool::Eraser => Icon::ERASER,
            Tool::Fill => Icon::FILL,
            Tool::Stamp => Icon::STAMP,
            Tool::Spray => Icon::SPRAY,
            Tool::Drip => Icon::DRIP,
            Tool::Curve => Icon::PATH,
            Tool::Mask => Icon::MASK,
        }
    }

    pub fn key(self) -> Key {
        match self {
            Tool::Brush => Key::B,
            Tool::Eraser => Key::E,
            Tool::Fill => Key::G,
            Tool::Stamp => Key::T,
            Tool::Spray => Key::A,
            Tool::Drip => Key::D,
            Tool::Curve => Key::C,
            Tool::Mask => Key::M,
        }
    }

    /// Whether it draws a way that follows the pointer.
    fn draws(self) -> bool {
        matches!(
            self,
            Tool::Brush | Tool::Eraser | Tool::Mask | Tool::Spray | Tool::Drip
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Splash {
    Drops,
    Dust,
    /// With the shape of the brush.
    Own,
}

/// What the hand has drawn since it touched the model.
struct Stroke {
    mark: Mark,
    /// How much of each path the thread of the brush has.
    sent: Vec<usize>,
    /// The thread that has it.
    with: Option<u64>,
    /// Where the pointer was last.
    at: Pos2,
    /// Where drops flew or ran from last.
    dropped: Option<Vec3>,
    force: f32,
    count: u32,
}

/// What of a curve is under the hand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Grip {
    Knot(usize),
    /// The half of the handle that looks ahead, or the other.
    Handle(usize, bool),
}

pub struct Painting {
    pub on: bool,
    /// The panel is to come to the front.
    pub reveal: bool,
    pub tool: Tool,
    /// With the radius that is used now; 0 until a model is known.
    pub brush: Brush,
    pub brush_name: String,
    pub press: Press,
    /// Holds a line calm: from 0 to 1.
    pub calm: f32,
    pub ink: Ink,
    /// Which of colour, roughness, metal and height the brush leaves.
    pub inks: [bool; 4],
    /// The colours that were used last.
    pub colours: Vec<[f32; 3]>,
    /// The next click takes the colour of the model.
    pub taking: bool,
    /// New layers are of a material rather than of colours.
    pub material: bool,
    /// The material that was chosen last, for the next layer.
    pub carried: Option<(String, Graph)>,
    pub spread: Spread,
    /// The tool for masks hides rather than shows.
    pub hide: bool,
    pub symmetry: [bool; 3],
    pub splash: Splash,
    pub spray: Spray,
    pub again: bool,
    pub drip_long: f32,
    pub drip_wander: f32,
    /// The curve is a band rather than single prints.
    pub band: bool,
    /// Points of curves go to the seams.
    pub to_seams: bool,
    /// The mark that is a curve and can be changed.
    pub curve: Option<usize>,
    pub knot: Option<usize>,
    grip: Option<Grip>,
    stroke: Option<Stroke>,
    pen: Pen,
    /// Where the last stroke ended, for a straight line.
    last: Option<Point>,
    /// Shows how well the pictures of a layer fit together.
    pub doubt: bool,
    /// Shows what a picture from here would take in.
    pub frame: bool,
    /// The place that is shown under the pointer.
    shown: Option<(Pos2, u64)>,
    stamp: Option<(Point, Pos2)>,
    seed: u32,
}

impl Default for Painting {
    fn default() -> Self {
        Self {
            on: false,
            reveal: false,
            tool: Tool::Brush,
            brush: Brush {
                radius: 0.0,
                ..Brush::default()
            },
            brush_name: String::new(),
            press: Press::default(),
            calm: 0.0,
            ink: Ink {
                color: Some([0.91, 0.72, 0.13]),
                rough: Some(0.42),
                metal: Some(0.0),
                height: Some(0.6),
            },
            inks: [true, true, true, false],
            colours: vec![
                [0.91, 0.72, 0.13],
                [0.05, 0.05, 0.06],
                [0.72, 0.13, 0.1],
                [0.9, 0.89, 0.86],
                [0.29, 0.43, 0.22],
                [0.16, 0.36, 0.68],
                [0.5, 0.52, 0.55],
            ],
            taking: false,
            material: true,
            carried: None,
            spread: Spread::Island,
            hide: true,
            symmetry: [false; 3],
            splash: Splash::Drops,
            spray: Spray {
                dust: false,
                count: 40,
                reach: 4.0,
                fall: 0.7,
                trail: 2.0,
                cling: true,
            },
            again: true,
            drip_long: 8.0,
            drip_wander: 0.4,
            band: true,
            to_seams: false,
            curve: None,
            knot: None,
            doubt: false,
            frame: false,
            grip: None,
            stroke: None,
            pen: Pen::default(),
            last: None,
            shown: None,
            stamp: None,
            seed: 1,
        }
    }
}

impl Painting {
    /// The colours of the brush without the channels that are off.
    fn ink(&self) -> Ink {
        let [color, rough, metal, height] = self.inks;
        Ink {
            color: self.ink.color.filter(|_| color),
            rough: self.ink.rough.filter(|_| rough),
            metal: self.ink.metal.filter(|_| metal),
            height: self.ink.height.filter(|_| height),
        }
    }

    /// The brush as `tool` uses it.
    fn tip(&self, tool: Tool) -> Brush {
        let mut brush = self.brush.clone();
        match tool {
            Tool::Spray if self.splash != Splash::Own => {
                (brush.tip, brush.hard, brush.step) = (Tip::Round, 0.8, 0.2);
                (brush.scatter, brush.vary_size, brush.vary_angle) = (0.0, 0.0, 0.0);
            }
            Tool::Drip => {
                (brush.tip, brush.hard, brush.step) = (Tip::Round, 0.75, 0.15);
                (brush.scatter, brush.vary_size, brush.vary_angle) = (0.0, 0.0, 0.0);
            }
            Tool::Curve => {
                brush.step = if self.band { 0.12 } else { brush.step.max(2.2) };
                brush.follow = true;
            }
            Tool::Stamp => (brush.scatter, brush.vary_size, brush.vary_angle) = (0.0, 0.0, 0.0),
            _ => {}
        }
        brush
    }

    fn symmetry(&self, body: &Body) -> Symmetry {
        Symmetry {
            on: self.symmetry,
            middle: body.middle,
        }
    }

    fn forget(&mut self) {
        self.stroke = None;
        self.stamp = None;
        self.grip = None;
        self.shown = None;
        self.pen = Pen::default();
    }

    /// Gives the brush a size that suits the model.
    pub fn fit(&mut self, body: &Body) {
        let radii = Self::radii(body);
        let radius = &mut self.brush.radius;
        if *radius == 0.0 {
            *radius = body.size * 0.03;
        }
        // One of another model may be out of all measure.
        *radius = radius.clamp(*radii.start(), *radii.end());
    }

    /// The most a radius can be on `body`, and the least.
    pub fn radii(body: &Body) -> std::ops::RangeInclusive<f32> {
        body.size * 0.0005..=body.size * 0.5
    }
}

/// How a material lies when it comes to the brush.
pub fn first_lay(size: f32) -> Lay {
    Lay {
        way: Way::Sides,
        size: size * 0.4,
        loose: true,
        ..Lay::default()
    }
}

impl Asset {
    /// Whether the picked layer can be painted as it is.
    fn paintable(&self) -> bool {
        let layer = self.worn().get(self.dress.picked);
        layer.is_some_and(|l| l.look.ink || l.look.mask.is_some())
    }

    /// Whether the brush paints with a material.
    pub fn paints_material(&self) -> bool {
        match self.worn().get(self.dress.picked) {
            Some(l) if l.look.ink => false,
            Some(l) if l.look.mask.is_some() => true,
            _ => self.paint.material,
        }
    }

    pub fn can_paint(&self) -> bool {
        self.model(Slot::Low).is_some() && self.proposal.is_none()
    }

    pub fn start_painting(&mut self) {
        if !self.can_paint() {
            return;
        }
        self.need_uv();
        self.show(Slot::Low);
        self.bake.level = 0;
        self.bake.brush = None;
        self.uv.cutting = false;
        self.paint.on = true;
        self.paint.reveal = true;
        self.paint.forget();
        if self.worn().is_empty() {
            self.paint.material = false;
            self.new_layer(false);
        }
        self.view.shading = Shading::Material;
    }

    pub fn stop_painting(&mut self) {
        self.paint.on = false;
        self.paint.curve = None;
        self.paint.forget();
        // The seams of the strokes show in full only once all is counted.
        if self.worn().is_empty() {
            self.view.shading = Shading::Plain;
        }
    }

    fn model_size(&self) -> f32 {
        self.low()
            .map_or(1.0, |m| m.surface.sphere().1 as f32 * 2.0)
    }

    /// Puts an empty layer for the brush over the picked one.
    pub fn new_layer(&mut self, material: bool) {
        let size = self.model_size();
        let carried = self.paint.carried.clone();
        let carried = carried.unwrap_or_else(|| {
            let rust = peltit_material::Builtin::Rust;
            (String::new(), peltit_material::builtin(rust))
        });
        let mut layer = Worn::painted(String::new(), None);
        if material {
            layer = Worn::painted(carried.0, Some(carried.1));
            layer.look.lay = first_lay(size);
        }
        let picked = self.dress.picked;
        let mut at = picked;
        self.change_worn(|layers| {
            // One that was never used is taken again.
            let empty = |l: &Worn| {
                l.look.marks.is_empty() && (l.look.ink || l.look.mask == Some(Default::default()))
            };
            if layers.get(picked).is_some_and(empty) {
                layer.group = layers[picked].group.clone();
                layers[picked] = layer;
            } else if layers.len() < Worn::MOST {
                at = if layers.is_empty() { 0 } else { picked + 1 };
                layer.group = layers
                    .get(picked)
                    .map(|l| l.group.clone())
                    .unwrap_or_default();
                layers.insert(at.min(layers.len()), layer);
            }
        });
        self.dress.picked = at;
        self.paint.curve = None;
    }

    /// Lets the brush paint with a material, or with colours.
    pub fn paint_with(&mut self, material: bool) {
        self.paint.material = material;
        if self.paintable() && self.paints_material() != material {
            self.new_layer(material);
        }
    }

    /// Gives the brush a material. A layer that is painted keeps its own,
    /// and a new one comes over it.
    pub fn brush_material(&mut self, name: String, graph: Graph) {
        self.paint.material = true;
        self.paint.carried = Some((name, graph));
        self.new_layer(true);
    }

    /// Gives the picked layer another material; the strokes stay.
    pub fn swap_material(&mut self, name: String, graph: Graph) {
        self.paint.carried = Some((name.clone(), graph.clone()));
        let picked = self.dress.picked;
        self.change_worn(|layers| {
            if let Some(layer) = layers.get_mut(picked).filter(|l| !l.look.ink) {
                (layer.name, layer.graph) = (name, graph);
                layer.adjust.clear();
            }
        });
    }

    /// Makes sure that the picked layer takes what `tool` does.
    fn ready_layer(&mut self, tool: Tool) {
        if self.paintable() {
            return;
        }
        if matches!(tool, Tool::Eraser | Tool::Mask) {
            let picked = self.dress.picked;
            self.change_worn(|layers| {
                if let Some(layer) = layers.get_mut(picked) {
                    let full = peltit_material::Mask {
                        full: true,
                        ..Default::default()
                    };
                    layer.look.mask = Some(full);
                }
            });
        } else {
            self.new_layer(self.paint.material);
        }
    }

    fn marks(&self) -> Marks {
        let layer = self.worn().get(self.dress.picked);
        layer.map(|l| l.look.marks.clone()).unwrap_or_default()
    }

    /// Changes the marks of the picked layer as one step.
    pub fn set_marks(&mut self, marks: Marks) {
        let picked = self.dress.picked;
        self.change_worn(|layers| {
            if let Some(layer) = layers.get_mut(picked) {
                layer.look.marks = marks;
            }
        });
    }

    /// The curve that is edited, if it is still there.
    pub fn curve(&self) -> Option<(usize, Curve)> {
        let at = self.paint.curve?;
        let layer = self.worn().get(self.dress.picked)?;
        match &layer.look.marks.0.get(at)?.what {
            What::Stroke { curve: Some(c), .. } => Some((at, c.clone())),
            _ => None,
        }
    }

    pub(crate) fn body(&self) -> Option<Arc<Body>> {
        self.dress.body(self.low()?).cloned()
    }

    fn curve_mark(&self, curve: Curve, up: Vec3, seed: u32, erase: bool) -> Option<Mark> {
        let body = self.body()?;
        let brush = self.paint.tip(Tool::Curve);
        let path = curve.path(&body, brush.radius);
        let paths = self.paint.symmetry(&body).mirrored(&[path]);
        Some(Mark {
            what: What::Stroke {
                brush,
                paths,
                up,
                curve: Some(curve),
            },
            erase,
            ink: self.paint.ink(),
            seed,
        })
    }

    /// Makes the edited curve anew: with other points, or another brush.
    /// While the pointer is down it is no step yet.
    pub fn change_curve(&mut self, curve: Curve, down: bool) {
        let Some(at) = self.paint.curve else { return };
        let marks = self.marks();
        let Some(old) = marks.0.get(at) else { return };
        let What::Stroke { up, .. } = &old.what else {
            return;
        };
        let Some(mark) = self.curve_mark(curve, *up, old.seed, old.erase) else {
            return;
        };
        if mark == **old {
            return;
        }
        let marks = marks.changed(at, Some(mark));
        if down {
            let mut layers = self.worn().to_vec();
            if let Some(layer) = layers.get_mut(self.dress.picked) {
                layer.look.marks = marks;
            }
            self.dress.draft = Some(layers);
        } else {
            self.set_marks(marks);
        }
    }

    /// Lets the curve go; it stays in the layer as an ordinary stroke.
    pub fn fix_curve(&mut self) {
        let Some((at, _)) = self.curve() else { return };
        let marks = self.marks();
        let mut mark = (*marks.0[at]).clone();
        if let What::Stroke { curve, .. } = &mut mark.what {
            *curve = None;
        }
        self.set_marks(marks.changed(at, Some(mark)));
        (self.paint.curve, self.paint.knot) = (None, None);
    }
}

/// The view as the hand needs it.
pub struct Sight<'a> {
    pub camera: &'a Camera,
    pub rect: Rect,
}

impl Sight<'_> {
    fn spot(&self, body: &Body, at: Pos2) -> Option<Spot> {
        let at = at - self.rect.center();
        let (from, along) = self.camera.ray(
            DVec2::new(f64::from(at.x), f64::from(at.y)),
            f64::from(self.rect.width()),
            f64::from(self.rect.height()),
        );
        body.hit(from.as_vec3(), along.as_vec3())
    }

    fn place(&self, at: Vec3) -> Option<Pos2> {
        let (w, h) = (f64::from(self.rect.width()), f64::from(self.rect.height()));
        let v = self.camera.projector(w, h)(at.as_dvec3())?;
        Some(self.rect.center() + vec2(v.x as f32, v.y as f32))
    }

    /// The radius of a ball of `radius` at `on`, in points.
    fn radius(&self, on: Vec3, radius: f32) -> f32 {
        let (right, _) = self.camera.right_up();
        let edge = self.place(on + right.as_vec3() * radius);
        let middle = self.place(on);
        edge.zip(middle).map_or(1.0, |(a, b)| a.distance(b))
    }

    fn up(&self) -> Vec3 {
        self.camera.right_up().1.as_vec3()
    }
}

/// The hand on the model. Runs in every frame while painting is on.
pub fn work(ui: &Ui, response: &egui::Response, asset: &mut Asset, sight: &Sight<'_>) {
    let Some(body) = asset.body() else {
        return;
    };
    asset.paint.fit(&body);
    let mods = ui.input(|i| i.modifiers);
    if !ui.ctx().egui_wants_keyboard_input() {
        keys(ui, asset, &body);
    }
    let over = response.contains_pointer() && !mods.alt;
    let at = response.hover_pos().filter(|_| over);
    let (pressed, down, released) = ui.input(|i| {
        let p = &i.pointer;
        (p.primary_pressed(), p.primary_down(), p.primary_released())
    });
    let away = mods.ctrl || mods.command;
    let held = response.is_pointer_button_down_on();
    if asset.paint.taking {
        if let Some(at) = at.filter(|_| pressed) {
            take_colour(asset, &body, sight, at);
        }
        return;
    }
    match asset.paint.tool {
        Tool::Curve => curve_work(ui, asset, &body, sight, at, (pressed, down)),
        Tool::Fill => {
            let spot = at.filter(|_| pressed).and_then(|p| sight.spot(&body, p));
            if let Some(spot) = spot {
                fill(asset, &spot, away);
            }
        }
        Tool::Stamp => stamp_work(asset, &body, sight, at, (pressed, down, released), away),
        tool => {
            // One that comes from beside the model begins at its edge.
            let late = down && asset.paint.stroke.is_none() && held;
            if (pressed || late)
                && let Some(at) = at
            {
                begin(ui, asset, &body, sight, at, tool, away);
            } else if down {
                go(ui, asset, &body, sight);
            }
            tend(asset);
            if released || !down {
                end(asset, false);
            }
        }
    }
    preview(asset, &body, sight, at.filter(|_| !down && !away));
}

fn take_colour(asset: &mut Asset, body: &Body, sight: &Sight<'_>, at: Pos2) {
    asset.paint.taking = false;
    let Some(spot) = sight.spot(body, at) else {
        return;
    };
    let tile = spot.uv.floor().max(glam::Vec2::ZERO);
    let number = tile.x as usize + tile.y as usize * 10;
    let part = spot.uv - tile;
    let skin = asset.dress.skin();
    let pixel = skin.and_then(|s| s.at(number * peltit_render::LAYERS, part.x, part.y));
    let rough = skin.and_then(|s| s.at(number * peltit_render::LAYERS + 1, part.x, part.y));
    let share = |v: u8| f32::from(v) / 255.0;
    if let (Some([r, g, b, _]), Some([_, rough, metal, _])) = (pixel, rough) {
        asset.paint.ink.color = Some([r, g, b].map(share));
        asset.paint.ink.rough = Some(share(rough));
        asset.paint.ink.metal = Some(share(metal));
    }
}

fn keys(ui: &Ui, asset: &mut Asset, body: &Body) {
    let plain = egui::Modifiers::NONE;
    let hit = |k: Key| ui.input_mut(|i| i.consume_key(plain, k));
    let ends = Painting::radii(body);
    let mut factor = 1.0;
    if hit(Key::OpenBracket) {
        factor /= 1.15;
    }
    if hit(Key::CloseBracket) {
        factor *= 1.15;
    }
    if factor != 1.0 {
        let radius = &mut asset.paint.brush.radius;
        *radius = (*radius * factor).clamp(*ends.start(), *ends.end());
    }
    for tool in Tool::ALL {
        if hit(tool.key()) {
            asset.paint.tool = tool;
        }
    }
    let back = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, Key::R));
    if back || hit(Key::R) {
        let step = if back { -15f32 } else { 15.0 }.to_radians();
        let picked = asset.dress.picked;
        asset.change_worn(|layers| {
            if let Some(layer) = layers.get_mut(picked).filter(|l| !l.look.ink) {
                let turn = layer.look.lay.turn + step;
                layer.look.lay.turn = turn.rem_euclid(std::f32::consts::TAU);
            }
        });
    }
}

fn new_mark(paint: &mut Painting, tool: Tool, up: Vec3, erase: bool) -> Mark {
    if paint.again || paint.seed == 0 {
        paint.seed = paint.seed.wrapping_add(1).max(1);
    }
    Mark {
        what: What::Stroke {
            brush: paint.tip(tool),
            paths: Vec::new(),
            up,
            curve: None,
        },
        erase,
        ink: paint.ink(),
        seed: paint.seed,
    }
}

fn erases(paint: &Painting, tool: Tool, away: bool) -> bool {
    let usual = match tool {
        Tool::Eraser => true,
        Tool::Mask => paint.hide,
        _ => false,
    };
    usual != away
}

fn begin(
    ui: &Ui,
    asset: &mut Asset,
    body: &Body,
    sight: &Sight<'_>,
    at: Pos2,
    tool: Tool,
    away: bool,
) {
    // One that is still there was never ended: the window lost the pointer.
    end(asset, false);
    let Some(spot) = sight.spot(body, at) else {
        return;
    };
    asset.ready_layer(tool);
    remember_colour(&mut asset.paint);
    let paint = &mut asset.paint;
    let erase = erases(paint, tool, away);
    paint.pen = Pen::default();
    let mark = new_mark(paint, tool, sight.up(), erase);
    paint.stroke = Some(Stroke {
        mark,
        sent: Vec::new(),
        with: None,
        at,
        dropped: None,
        force: 1.0,
        count: 0,
    });
    if tool.draws()
        && ui.input(|i| i.modifiers.shift)
        && let Some(last) = paint.last
    {
        // A straight way from where the last stroke ended.
        let way = spot.at - last.at();
        let steps = (way.length() / (paint.brush.radius * 0.3).max(1e-9)).ceil();
        let steps = steps.clamp(1.0, 2000.0) as usize;
        for i in 0..steps {
            let place = last.at() + way * (i as f32 / steps as f32);
            if let Some(spot) = body.nearest(place, way.length().max(paint.brush.radius)) {
                touch(paint, body, &spot);
            }
        }
    }
    press_of(ui, paint);
    touch(&mut asset.paint, body, &spot);
}

/// How hard the pen is pressed; a mouse always is.
fn press_of(ui: &Ui, paint: &mut Painting) {
    let force = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch { force, .. } => *force,
            _ => None,
        })
    });
    if let (Some(force), Some(stroke)) = (force, &mut paint.stroke) {
        stroke.force = force;
    }
}

/// The pointer has moved: all the places it was at since the last frame.
fn go(ui: &Ui, asset: &mut Asset, body: &Body, sight: &Sight<'_>) {
    let paint = &mut asset.paint;
    press_of(ui, paint);
    let Some(mut last) = paint.stroke.as_ref().map(|s| s.at) else {
        return;
    };
    let places: Vec<Pos2> = ui.input(|i| {
        let moved = i.events.iter().filter_map(|e| match e {
            egui::Event::PointerMoved(p) => Some(*p),
            _ => None,
        });
        moved.collect()
    });
    for to in places {
        let way = to - last;
        if way.length() < 0.5 {
            continue;
        }
        let near = sight
            .spot(body, to)
            .map(|s| sight.radius(s.at, paint.brush.radius));
        let pace = (near.unwrap_or(12.0) * 0.4).max(2.0);
        let steps = (way.length() / pace).ceil().clamp(1.0, 64.0) as usize;
        for i in 1..=steps {
            match sight.spot(body, last + way * (i as f32 / steps as f32)) {
                Some(spot) => touch(paint, body, &spot),
                None => paint.pen.lift(),
            }
        }
        last = to;
    }
    if let Some(stroke) = &mut paint.stroke {
        stroke.at = last;
    }
}

/// Adds a place to the stroke, with its mirror images.
fn touch(paint: &mut Painting, body: &Body, spot: &Spot) {
    let symmetry = paint.symmetry(body);
    let radius = paint.brush.radius;
    let tool = paint.tool;
    let Some(stroke) = &mut paint.stroke else {
        return;
    };
    let (size, force, turn) = paint.press.of(stroke.force);
    let What::Stroke { paths, .. } = &mut stroke.mark.what else {
        return;
    };
    if matches!(tool, Tool::Spray | Tool::Drip) {
        let point = Point::new(spot.at, spot.normal).with(size, force, turn);
        let gap = if tool == Tool::Drip { 2.5 } else { 1.0 } * radius;
        let near = |p: Vec3| p.distance(spot.at) < gap;
        if stroke.dropped.is_some_and(near) || paths.len() >= MOST_PATHS {
            return;
        }
        stroke.dropped = Some(spot.at);
        stroke.count += 1;
        let seed = stroke
            .mark
            .seed
            .wrapping_mul(7919)
            .wrapping_add(stroke.count);
        let new = if tool == Tool::Drip {
            let long = paint.drip_long * radius;
            vec![drip(body, &point, radius, long, paint.drip_wander, seed)]
        } else {
            let how = Spray {
                dust: paint.splash != Splash::Drops,
                reach: paint.spray.reach * radius,
                trail: paint.spray.trail * radius,
                ..paint.spray
            };
            spray(body, &point, radius, &how, seed)
        };
        paths.extend(symmetry.mirrored(&new));
        return;
    }
    let mut spot = *spot;
    if paint.calm > 0.0 {
        let at = paint.pen.calmed(spot.at, paint.calm);
        match body.nearest(at, body.size) {
            Some(near) => spot = near,
            None => return,
        }
    }
    let point = Point::new(spot.at, spot.normal).with(size, force, turn);
    let Some((path, point)) = paint.pen.go(body, point, radius) else {
        return;
    };
    let copies = symmetry.mirrored(&[vec![point]]);
    let first = path * copies.len();
    paths.resize(paths.len().max(first + copies.len()), Vec::new());
    for (i, copy) in copies.into_iter().enumerate() {
        paths[first + i].extend(copy);
    }
    paint.last = Some(point);
}

/// Sends the thread of the brush what it has not got yet.
fn tend(asset: &mut Asset) {
    let (Some(stroke), Some(painter)) = (&mut asset.paint.stroke, &asset.dress.painter) else {
        return;
    };
    if painter.layer != asset.dress.picked || asset.dress.working() {
        return;
    }
    let What::Stroke { paths, .. } = &mut stroke.mark.what else {
        return;
    };
    if stroke.with != Some(painter.number) {
        stroke.with = Some(painter.number);
        stroke.sent.clear();
        let all = std::mem::take(paths);
        painter.open(stroke.mark.clone());
        if let What::Stroke { paths, .. } = &mut stroke.mark.what {
            *paths = all;
        }
    }
    let What::Stroke { paths, .. } = &stroke.mark.what else {
        return;
    };
    stroke.sent.resize(paths.len(), 0);
    if paths.iter().zip(&stroke.sent).all(|(p, n)| p.len() == *n) {
        return;
    }
    let more = paths.iter().zip(&mut stroke.sent).map(|(p, n)| {
        let new = p[*n..].to_vec();
        *n = p.len();
        new
    });
    painter.grow(more.collect());
}

/// The hand is off the model: the stroke becomes a step of the project.
fn end(asset: &mut Asset, drop: bool) {
    let Some(stroke) = asset.paint.stroke.take() else {
        return;
    };
    let empty = |p: &Vec<Vec<Point>>| p.iter().all(Vec::is_empty);
    if drop || matches!(&stroke.mark.what, What::Stroke { paths, .. } if empty(paths)) {
        let marks = asset.marks();
        if let Some(painter) = &asset.dress.painter {
            painter.go_to(marks);
        }
        return;
    }
    let mark = Arc::new(stroke.mark);
    let painter = asset.dress.painter.as_ref();
    if let Some(painter) = painter.filter(|p| stroke.with == Some(p.number)) {
        painter.close(Arc::clone(&mark));
    }
    asset.set_marks(asset.marks().with(mark));
}

fn remember_colour(paint: &mut Painting) {
    if let Some(now) = paint.ink.color.filter(|_| paint.inks[0] && !paint.material) {
        let same = |c: &[f32; 3]| c.iter().zip(now).all(|(a, b)| (a - b).abs() < 0.004);
        if !paint.colours.iter().any(same) {
            paint.colours.insert(0, now);
            paint.colours.truncate(14);
        }
    }
}

fn fill(asset: &mut Asset, spot: &Spot, away: bool) {
    asset.ready_layer(Tool::Fill);
    remember_colour(&mut asset.paint);
    let mark = Mark {
        what: What::Fill {
            spread: asset.paint.spread,
            at: spot.at,
            normal: spot.normal,
        },
        erase: away,
        ink: asset.paint.ink(),
        seed: 0,
    };
    asset.set_marks(asset.marks().with(mark));
}

/// A stamp is put down, and grows and turns while it is pulled.
fn stamp_work(
    asset: &mut Asset,
    body: &Body,
    sight: &Sight<'_>,
    at: Option<Pos2>,
    (pressed, down, released): (bool, bool, bool),
    away: bool,
) {
    if let Some(at) = at.filter(|_| pressed)
        && let Some(spot) = sight.spot(body, at)
    {
        asset.ready_layer(Tool::Stamp);
        asset.paint.stamp = Some((Point::new(spot.at, spot.normal), at));
    }
    let Some((point, from)) = asset.paint.stamp else {
        return;
    };
    let mut point = point;
    if let Some(to) = at {
        let way = to - from;
        let radius = sight.radius(point.at(), asset.paint.brush.radius).max(1.0);
        if way.length() > 6.0 {
            let turn = -way.angle() + std::f32::consts::FRAC_PI_2;
            point = point.with((way.length() / radius).clamp(0.05, 15.0), 1.0, turn);
            asset.paint.stamp = Some((point, from));
        }
    }
    let done = released || !down;
    let mut mark = new_mark(&mut asset.paint, Tool::Stamp, sight.up(), away);
    if let What::Stroke { paths, .. } = &mut mark.what {
        *paths = asset.paint.symmetry(body).mirrored(&[vec![point]]);
    }
    if done {
        asset.paint.stamp = None;
        remember_colour(&mut asset.paint);
        asset.set_marks(asset.marks().with(mark));
    } else if let Some(painter) = &asset.dress.painter {
        painter.show(Some(mark));
    }
}

/// Shows on the model what a touch would do.
fn preview(asset: &mut Asset, body: &Body, sight: &Sight<'_>, at: Option<Pos2>) {
    let busy = asset.paint.stroke.is_some() || asset.paint.stamp.is_some();
    let shows = matches!(asset.paint.tool, Tool::Brush | Tool::Stamp) && !busy;
    let Some(number) = asset.dress.painter.as_ref().map(|p| p.number) else {
        asset.paint.shown = None;
        return;
    };
    let ready = asset.paintable() && !asset.dress.working();
    let spot = at.filter(|_| shows && ready);
    let spot = spot.and_then(|at| Some((at, sight.spot(body, at)?)));
    let Some((at, spot)) = spot else {
        if asset.paint.shown.take().is_some()
            && !busy
            && let Some(painter) = &asset.dress.painter
        {
            painter.show(None);
        }
        return;
    };
    let mut mark = Mark {
        what: What::Stroke {
            brush: asset.paint.tip(asset.paint.tool),
            paths: Vec::new(),
            up: sight.up(),
            curve: None,
        },
        erase: false,
        ink: asset.paint.ink(),
        seed: asset.paint.seed,
    };
    // Anything that changes how it looks makes it anew.
    let mut hash = std::hash::DefaultHasher::new();
    use std::hash::{Hash as _, Hasher as _};
    let brush = &asset.paint.brush;
    let numbers = [
        brush.radius,
        brush.hard,
        brush.angle,
        brush.strength,
        brush.step,
    ];
    numbers.map(f32::to_bits).hash(&mut hash);
    format!("{:?}{:?}", mark.ink, asset.paint.symmetry).hash(&mut hash);
    (number, &asset.paint.brush_name, asset.marks().len()).hash(&mut hash);
    let shown = Some((at, hash.finish()));
    if asset.paint.shown == shown {
        return;
    }
    asset.paint.shown = shown;
    if let What::Stroke { paths, .. } = &mut mark.what {
        let point = Point::new(spot.at, spot.normal);
        *paths = asset.paint.symmetry(body).mirrored(&[vec![point]]);
    }
    if let Some(painter) = &asset.dress.painter {
        painter.show(Some(mark));
    }
}

/// The nearest place on a seam, as far as `within`.
fn on_seam(asset: &Asset, body: &Body, spot: Spot, within: f32) -> Spot {
    let Some(low) = asset.low() else { return spot };
    let mut best = (within, None);
    for (part, edges) in low.scene.parts.iter().zip(&asset.uv.edges) {
        for edge in edges {
            let [Some(a), Some(b)] = edge.map(|i| part.points.get(i as usize)) else {
                continue;
            };
            let way = *b - *a;
            let t = (spot.at - *a).dot(way) / way.length_squared().max(1e-20);
            let at = *a + way * t.clamp(0.0, 1.0);
            let far = at.distance(spot.at);
            if far < best.0 {
                best = (far, Some(at));
            }
        }
    }
    let near = best.1.and_then(|at| body.nearest(at, within));
    near.unwrap_or(spot)
}

fn curve_work(
    ui: &Ui,
    asset: &mut Asset,
    body: &Body,
    sight: &Sight<'_>,
    at: Option<Pos2>,
    (pressed, down): (bool, bool),
) {
    let found = asset.curve();
    if found.is_none() {
        (asset.paint.curve, asset.paint.knot) = (None, None);
    }
    if !ui.ctx().egui_wants_keyboard_input() {
        let hit = |k: Key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        if hit(Key::Escape) || hit(Key::Enter) {
            (asset.paint.curve, asset.paint.knot) = (None, None);
            return;
        }
        if (hit(Key::Delete) || hit(Key::Backspace))
            && let Some((at, mut curve)) = found.clone()
        {
            let knot = asset.paint.knot.take();
            match knot.filter(|_| curve.knots.len() > 1) {
                Some(k) if k < curve.knots.len() => {
                    curve.knots.remove(k);
                    asset.change_curve(curve, false);
                }
                _ => {
                    asset.set_marks(asset.marks().changed(at, None));
                    asset.paint.curve = None;
                }
            }
            return;
        }
    }
    let snap = |asset: &Asset, spot: Spot| {
        if asset.paint.to_seams {
            on_seam(asset, body, spot, asset.paint.brush.radius * 3.0)
        } else {
            spot
        }
    };
    let near = |place: Vec3, at: Pos2| sight.place(place).is_some_and(|p| p.distance(at) < NEAR);
    if let Some(at) = at.filter(|_| pressed) {
        if let Some((_, curve)) = &found {
            let knots = curve.knots.iter().enumerate();
            let handles = knots.clone().filter(|(i, _)| asset.paint.knot == Some(*i));
            let mut grips = handles.flat_map(|(i, k)| {
                [true, false].map(|on| {
                    (
                        Grip::Handle(i, on),
                        k.at + k.handle * if on { 1.0 } else { -1.0 },
                    )
                })
            });
            let knot = knots
                .map(|(i, k)| (Grip::Knot(i), k.at))
                .find(|g| near(g.1, at));
            let grip = knot.or_else(|| grips.find(|g| near(g.1, at)));
            if let Some((grip, _)) = grip {
                if let Grip::Knot(i) = grip {
                    asset.paint.knot = Some(i);
                }
                asset.paint.grip = Some(grip);
                return;
            }
        }
        // Another curve of the layer.
        let marks = asset.marks();
        let other = marks
            .0
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, m)| match &m.what {
                What::Stroke {
                    curve: Some(c),
                    brush,
                    ..
                } => {
                    let k = c.knots.iter().position(|k| near(k.at, at))?;
                    Some((i, k, brush.clone()))
                }
                _ => None,
            });
        if let Some((i, knot, brush)) = other {
            (asset.paint.curve, asset.paint.knot) = (Some(i), Some(knot));
            asset.paint.band = brush.step < 1.0;
            asset.paint.brush = brush;
            return;
        }
        let Some(spot) = sight.spot(body, at) else {
            return;
        };
        let spot = snap(asset, spot);
        if let Some((_, mut curve)) = found {
            curve.add(&spot);
            asset.paint.knot = Some(curve.knots.len() - 1);
            asset.change_curve(curve, false);
        } else {
            asset.ready_layer(Tool::Curve);
            remember_colour(&mut asset.paint);
            let mut curve = Curve::default();
            curve.add(&spot);
            asset.paint.seed = asset.paint.seed.wrapping_add(1).max(1);
            let seed = asset.paint.seed;
            if let Some(mark) = asset.curve_mark(curve, sight.up(), seed, false) {
                let marks = asset.marks().with(mark);
                let at = marks.len() - 1;
                asset.set_marks(marks);
                (asset.paint.curve, asset.paint.knot) = (Some(at), Some(0));
            }
        }
        return;
    }
    let Some(grip) = asset.paint.grip.filter(|_| down) else {
        asset.paint.grip = None;
        return;
    };
    let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
    let (Some(at), Some((_, mut curve))) = (at.filter(|_| moved), found) else {
        return;
    };
    match grip {
        Grip::Knot(i) => {
            let (Some(spot), Some(knot)) = (sight.spot(body, at), curve.knots.get_mut(i)) else {
                return;
            };
            let spot = snap(asset, spot);
            (knot.at, knot.normal) = (spot.at, spot.normal);
        }
        Grip::Handle(i, ahead) => {
            let Some(knot) = curve.knots.get_mut(i) else {
                return;
            };
            // In the plane of the surface at the point.
            let to = at - sight.rect.center();
            let (from, along) = sight.camera.ray(
                DVec2::new(f64::from(to.x), f64::from(to.y)),
                f64::from(sight.rect.width()),
                f64::from(sight.rect.height()),
            );
            let slope = along.as_vec3().dot(knot.normal);
            if slope.abs() < 0.05 {
                return;
            }
            let t = (knot.at - from.as_vec3()).dot(knot.normal) / slope;
            let way = from.as_vec3() + along.as_vec3() * t - knot.at;
            knot.handle = if ahead { way } else { -way };
        }
    }
    asset.change_curve(curve, true);
}

/// The ring of the brush, and the curve that is edited.
pub fn draw(ui: &Ui, response: &egui::Response, asset: &Asset, sight: &Sight<'_>, p: &Palette) {
    let painter = ui.painter_at(sight.rect);
    if asset.paint.frame {
        let side = egui::Vec2::splat(sight.rect.height());
        let square = Rect::from_center_size(sight.rect.center(), side).shrink(2.0);
        let line = Line::new(2.0, p.accent);
        painter.rect_stroke(square, 4.0, line, egui::StrokeKind::Inside);
    }
    if asset.paint.tool == Tool::Curve
        && let Some((_, curve)) = asset.curve()
    {
        draw_curve(&painter, asset, &curve, sight, p);
    }
    let at = response.hover_pos().filter(|_| response.contains_pointer());
    let (Some(at), Some(body)) = (at, asset.body()) else {
        return;
    };
    if asset.paint.taking {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        return;
    }
    if asset.paint.tool == Tool::Fill || asset.paint.stamp.is_some() {
        return;
    }
    let Some(spot) = sight.spot(&body, at) else {
        return;
    };
    let radius = sight.radius(spot.at, asset.paint.brush.radius).max(2.0);
    painter.circle_stroke(at, radius, Line::new(3.0, p.surface));
    painter.circle_stroke(at, radius, Line::new(1.5, p.text));
}

fn draw_curve(
    painter: &egui::Painter,
    asset: &Asset,
    curve: &Curve,
    sight: &Sight<'_>,
    p: &Palette,
) {
    let n = curve.knots.len();
    let spans = if curve.closed && n > 2 {
        n
    } else {
        n.saturating_sub(1)
    };
    for i in 0..spans {
        let (a, b) = (&curve.knots[i], &curve.knots[(i + 1) % n]);
        let (c, d) = (a.at + a.handle, b.at - b.handle);
        let place = |k: usize| {
            let t = k as f32 / 24.0;
            let s = 1.0 - t;
            sight.place(
                a.at * (s * s * s)
                    + c * (3.0 * s * s * t)
                    + d * (3.0 * s * t * t)
                    + b.at * (t * t * t),
            )
        };
        let points: Vec<Pos2> = (0..=24).filter_map(place).collect();
        painter.line(points.clone(), Line::new(3.0, p.surface));
        painter.line(points, Line::new(1.5, p.accent));
    }
    for (i, knot) in curve.knots.iter().enumerate() {
        let Some(at) = sight.place(knot.at) else {
            continue;
        };
        let on = asset.paint.knot == Some(i);
        if on && n > 1 {
            for side in [1.0, -1.0] {
                if let Some(end) = sight.place(knot.at + knot.handle * side) {
                    painter.line_segment([at, end], Line::new(1.5, p.accent));
                    painter.circle(end, 4.0, p.surface, Line::new(1.5, p.accent));
                }
            }
        }
        let fill = if on { p.accent } else { p.surface };
        painter.circle(at, 6.0, fill, Line::new(2.0, p.accent));
    }
}

/// The column of tools at the left of the view.
pub fn tools(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    ui.spacing_mut().item_spacing.y = 4.0;
    for tool in Tool::ALL {
        let name = tr.tr(tool.name_key());
        let name = format!("{name} ({})", tool.key().name());
        let button = controls::icon_button(ui, tool.icon(), &name, asset.paint.tool == tool);
        if button.clicked() {
            asset.paint.tool = tool;
        }
    }
    let on = asset.paint.symmetry.contains(&true);
    let button = controls::icon_button(ui, Icon::SYMM, &tr.tr("paint-symmetry"), on);
    egui::Popup::menu(&button)
        .align(egui::RectAlign::RIGHT_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(200.0);
            controls::hint(ui, &tr.tr("paint-symmetry"));
            for (on, axis) in asset.paint.symmetry.iter_mut().zip(["X", "Y", "Z"]) {
                controls::toggle(ui, on, axis);
            }
        });
}

/// What the tool does, for the foot of the view.
pub fn hint(asset: &Asset, tr: &Localizer) -> String {
    let layer = asset.worn().get(asset.dress.picked);
    if layer.is_some_and(|l| l.hidden) {
        return tr.tr("paint-hidden");
    }
    if asset.paint.taking {
        return tr.tr("paint-take-hint");
    }
    // A layer below that cannot be counted stops the brush too.
    if let Some(fault) = asset.dress.fault() {
        return crate::dress::fault_text(fault, asset.worn(), tr);
    }
    if asset.dress.painter.is_none() || asset.dress.working() {
        return tr.tr("paint-preparing");
    }
    tr.tr(asset.paint.tool.hint_key())
}

/// The channels that a layer of colours can hold.
pub const INKS: [Channel; 4] = [
    Channel::BaseColor,
    Channel::Roughness,
    Channel::Metallic,
    Channel::Height,
];
