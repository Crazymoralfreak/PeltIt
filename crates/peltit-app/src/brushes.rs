// SPDX-License-Identifier: Apache-2.0

//! The sets of brushes, and the dialog that makes new ones.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{
    self, CornerRadius, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2,
};
use glam::Vec2 as Flat;
use peltit_graph::{Channel, Engine, Graph};
use peltit_i18n::Localizer;
use peltit_paint::{Brush, KIT_EXTENSION, Kit, Preset, Press, Tip, stroke_picture};
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind, Unit};
use peltit_ui_kit::{Icon, RADIUS};

use crate::PeltItApp;
use crate::asset::{Ask, Asset, file_name};
use crate::journal::Level;
use crate::paint::Tool;

const WIDE: f32 = 1100.0;
const HIGH: f32 = 540.0;
/// The most brushes that keep their picture.
const PICTURES: usize = 200;
/// A set is text with small pictures.
const MOST_BYTES: u64 = 32 << 20;

const PLAIN: Unit<'static> = Unit {
    times: 1.0,
    end: "",
    decimals: 2,
    log: false,
};

const DEGREES: Unit<'static> = Unit {
    times: 180.0 / std::f64::consts::PI,
    end: "°",
    decimals: 0,
    log: false,
};

fn tip_name(tip: &Tip, tr: &Localizer) -> String {
    match tip {
        Tip::Round => tr.tr("tip-round"),
        Tip::Square => tr.tr("tip-square"),
        Tip::Bristle => tr.tr("tip-bristle"),
        Tip::Splatter => tr.tr("tip-splatter"),
        Tip::Scratches => tr.tr("tip-scratches"),
        Tip::Sponge => tr.tr("tip-sponge"),
        Tip::Picture(_) => tr.tr("tip-picture"),
    }
}

/// The brushes that come with the program.
fn usual(tr: &Localizer) -> Kit {
    let plain = Brush::default();
    let by = |tip: Tip, hard: f32, step: f32| Brush {
        tip,
        hard,
        step,
        ..plain.clone()
    };
    let list = [
        (tr.tr("brush-round"), by(Tip::Round, 0.5, 0.15), true),
        (
            tr.tr("brush-dry"),
            Brush {
                follow: true,
                ..by(Tip::Bristle, 0.6, 0.12)
            },
            true,
        ),
        (
            tr.tr("brush-splatter"),
            Brush {
                scatter: 0.6,
                vary_size: 0.6,
                vary_angle: 1.0,
                ..by(Tip::Splatter, 0.8, 0.9)
            },
            false,
        ),
        (
            tr.tr("brush-scratches"),
            Brush {
                follow: true,
                vary_angle: 0.1,
                ..by(Tip::Scratches, 0.9, 0.5)
            },
            true,
        ),
        (
            tr.tr("brush-sponge"),
            Brush {
                vary_angle: 1.0,
                ..by(Tip::Sponge, 0.5, 0.45)
            },
            false,
        ),
        (tr.tr("brush-marker"), by(Tip::Square, 0.95, 0.08), false),
    ];
    Kit {
        name: tr.tr("brush-set-usual"),
        brushes: list
            .into_iter()
            .map(|(name, brush, size)| Preset {
                name,
                brush,
                press: Press {
                    size,
                    force: !size,
                    ..Press::default()
                },
            })
            .collect(),
    }
}

/// A stroke on the field of the dialog: places in pixels, and the force.
type Trial = Vec<(Flat, f32)>;

/// The field of the dialog where the brush is tried out.
#[derive(Default)]
struct Field {
    size: [usize; 2],
    strokes: Vec<Trial>,
    /// The hand is down.
    drawing: bool,
    /// The brush and the pressure of the picture.
    made: Option<(Brush, Press)>,
    /// All strokes but the last.
    done: Vec<u8>,
    texture: Option<TextureHandle>,
    material: bool,
    /// The colours of the material that was asked for, 256 pixels wide.
    ground: Option<(Graph, Receiver<Vec<[u8; 3]>>)>,
    colours: Vec<[u8; 3]>,
}

#[derive(Default)]
pub struct Brushes {
    own: Vec<Kit>,
    /// 0 is the set of the program, then the own ones.
    kit: usize,
    picked: usize,
    open: bool,
    field: Field,
    pictures: Vec<(Brush, TextureHandle)>,
    /// As last given to the saver.
    saved: String,
    pub ask: Option<Ask>,
}

/// A layer of paint over another.
fn over(under: &mut [u8], add: &[u8]) {
    for (to, v) in under.iter_mut().zip(add) {
        let (a, b) = (u32::from(*to), u32::from(*v));
        *to = (a + b - (a * b + 127) / 255) as u8;
    }
}

/// A line that swings once, pressed the most in the middle.
fn swing(size: Vec2) -> Trial {
    let place = |i: usize| {
        let t = i as f32 / 60.0;
        let y = 0.5 - (t * std::f32::consts::TAU).sin() * 0.2;
        let force = (t * std::f32::consts::PI).sin().max(0.05);
        (Flat::new((0.12 + 0.76 * t) * size.x, y * size.y), force)
    };
    (0..=60).map(place).collect()
}

/// The stroke as the brush makes it when it is pressed so.
fn pressed(stroke: &Trial, press: &Press) -> Trial {
    let one = |(at, force): &(Flat, f32)| (*at, press.of(*force).0);
    stroke.iter().map(one).collect()
}

impl Brushes {
    pub fn read(&mut self, text: &str) {
        let kits: Vec<Kit> = serde_json::from_str(text).unwrap_or_default();
        self.own = kits.into_iter().filter(Kit::is_sound).collect();
        self.saved = self.text();
    }

    fn text(&self) -> String {
        serde_json::to_string(&self.own).unwrap_or_default()
    }

    /// What is to be written, if anything has changed.
    pub fn unsaved(&mut self) -> Option<String> {
        let text = self.text();
        (text != self.saved).then(|| {
            self.saved.clone_from(&text);
            text
        })
    }

    fn kit(&self, tr: &Localizer) -> Kit {
        let own = self.kit.checked_sub(1).and_then(|i| self.own.get(i));
        own.cloned().unwrap_or_else(|| usual(tr))
    }

    /// The set that new brushes go to; the one of the program stays as it is.
    fn own_kit(&mut self, tr: &Localizer) -> &mut Kit {
        if self.kit == 0 || self.kit > self.own.len() {
            if self.own.is_empty() {
                self.own.push(Kit {
                    name: tr.tr("brush-set-own"),
                    brushes: Vec::new(),
                });
            }
            self.kit = 1;
        }
        let kit = self.kit - 1;
        &mut self.own[kit]
    }

    fn pick(&mut self, i: usize, preset: &Preset, asset: &mut Asset) {
        self.picked = i;
        // The size belongs to the hand, not to the brush.
        let radius = asset.paint.brush.radius;
        asset.paint.brush = Brush {
            radius,
            ..preset.brush.clone()
        };
        asset.paint.press = preset.press;
        asset.paint.brush_name.clone_from(&preset.name);
        if !matches!(asset.paint.tool, Tool::Eraser | Tool::Mask | Tool::Stamp) {
            asset.paint.tool = Tool::Brush;
        }
    }

    /// The stroke of a brush, white on nothing.
    fn picture(&mut self, ctx: &egui::Context, brush: &Brush) -> TextureHandle {
        // The size on the model does not show here.
        let brush = Brush {
            radius: 1.0,
            ..brush.clone()
        };
        if let Some(found) = self.pictures.iter().find(|p| p.0 == brush) {
            return found.1.clone();
        }
        let size = [180usize, 72];
        let way: Trial = swing(vec2(180.0, 72.0))
            .into_iter()
            .map(|(at, force)| (at, 0.35 + 0.65 * force))
            .collect();
        let cover = stroke_picture(&brush, &way, 13.0, (size[0], size[1]));
        let texture = ctx.load_texture("brush", white(size, &cover), egui::TextureOptions::LINEAR);
        if self.pictures.len() >= PICTURES {
            drop(self.pictures.remove(0));
        }
        self.pictures.push((brush, texture.clone()));
        texture
    }

    /// The brushes of the set as tiles; gives the one clicked.
    fn tiles(&mut self, ui: &mut Ui, kit: &Kit, columns: usize) -> Option<usize> {
        let p = controls::palette(ui);
        let gap = 6.0;
        let room = ui.available_width() - gap * (columns as f32 - 1.0);
        let size = vec2(room / columns as f32, 62.0);
        let mut out = None;
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for (row, some) in kit.brushes.chunks(columns).enumerate() {
            ui.horizontal(|ui| {
                for (i, preset) in some.iter().enumerate() {
                    let i = row * columns + i;
                    let on = self.picked == i;
                    let (rect, tile) = ui.allocate_exact_size(size, Sense::click());
                    tile.widget_info(|| {
                        let role = egui::Role::RadioButton;
                        egui::WidgetInfo::selected(role, true, on, &preset.name)
                    });
                    let fill = if on || tile.hovered() {
                        p.control()
                    } else {
                        p.surface_sunken
                    };
                    let line = if on || tile.has_focus() {
                        Stroke::new(2.0, p.accent)
                    } else {
                        Stroke::new(1.0, p.divider())
                    };
                    let round = CornerRadius::same(RADIUS);
                    ui.painter()
                        .rect(rect, round, fill, line, StrokeKind::Inside);
                    let picture = self.picture(ui.ctx(), &preset.brush);
                    let at = Rect::from_min_size(rect.min + vec2(0.0, 2.0), vec2(size.x, 40.0));
                    let wide = at.height() * 2.5;
                    let at = Rect::from_center_size(
                        at.center(),
                        vec2(wide.min(size.x), wide.min(size.x) / 2.5),
                    );
                    let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    ui.painter().image(picture.id(), at, whole, p.text);
                    let font = egui::FontId::proportional(12.0);
                    let mut job =
                        egui::text::LayoutJob::simple_singleline(preset.name.clone(), font, p.text);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 10.0);
                    let name = ui.painter().layout_job(job);
                    let at =
                        egui::pos2(rect.center().x - name.size().x / 2.0, rect.bottom() - 19.0);
                    ui.painter().galley(at, name, p.text);
                    if tile.clicked() {
                        out = Some(i);
                    }
                    tile.on_hover_text(&preset.name);
                }
            });
        }
        out
    }

    /// The menu of the sets.
    fn chooser(&mut self, ui: &mut Ui, tr: &Localizer) {
        let now = self.kit(tr).name;
        let button = ui.add(Button::new(now).icon(Icon::DOWN));
        let button = button.on_hover_text(tr.tr("brush-set"));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(230.0);
            let own = self.own.iter().map(|k| k.name.clone());
            let names: Vec<String> = std::iter::once(tr.tr("brush-set-usual"))
                .chain(own)
                .collect();
            for (i, name) in names.iter().enumerate() {
                if controls::menu_item(ui, name, self.kit == i).clicked() {
                    (self.kit, self.picked) = (i, 0);
                }
            }
            ui.separator();
            let new = tr.tr("brush-set-new");
            if controls::menu_action(ui, Icon::PLUS, &new, "").clicked() {
                let name = tr.tr("brush-set-own");
                let count = self
                    .own
                    .iter()
                    .filter(|k| k.name.starts_with(&name))
                    .count();
                let name = if count == 0 {
                    name
                } else {
                    format!("{name} {}", count + 1)
                };
                self.own.push(Kit {
                    name,
                    brushes: Vec::new(),
                });
                (self.kit, self.picked) = (self.own.len(), 0);
            }
            if self.kit > 0 {
                let drop = tr.tr("brush-set-drop");
                if controls::menu_action(ui, Icon::TRASH, &drop, "").clicked() {
                    self.own.remove(self.kit - 1);
                    (self.kit, self.picked) = (0, 0);
                }
            }
        });
    }

    /// The part of the panel: the brushes and how the hand is felt.
    pub fn card(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        ui.horizontal(|ui| {
            self.chooser(ui, tr);
            let edit = Button::new(tr.tr("brush-edit")).icon(Icon::BRUSH);
            if ui.add(edit).clicked() {
                self.open = true;
                self.field = Field::default();
            }
        });
        let kit = self.kit(tr);
        if asset.paint.brush_name.is_empty()
            && let Some(first) = kit.brushes.first()
        {
            let tool = asset.paint.tool;
            self.pick(0, first, asset);
            asset.paint.tool = tool;
        }
        if kit.brushes.is_empty() {
            controls::hint(ui, &tr.tr("brush-set-empty"));
        }
        if let Some(i) = ui.scope(|ui| self.tiles(ui, &kit, 3)).inner {
            self.pick(i, &kit.brushes[i], asset);
        }
        crate::paint_panel::size(ui, asset, tr);
        let brush = &mut asset.paint.brush;
        controls::level(
            ui,
            &tr.tr("brush-hard"),
            &mut brush.hard,
            0.0..=1.0,
            Unit::SHARE,
        );
        let name = tr.tr("paint-opacity");
        controls::level(ui, &name, &mut brush.strength, 0.01..=1.0, Unit::SHARE);
        let name = tr.tr("brush-calm");
        controls::level(ui, &name, &mut asset.paint.calm, 0.0..=0.95, Unit::SHARE);
    }

    fn shape(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let brush = &mut asset.paint.brush;
        controls::card(ui, &tr.tr("brush-print"), |ui| {
            let button = ui.add(Button::new(tip_name(&brush.tip, tr)).icon(Icon::DOWN));
            let button = button.on_hover_text(tr.tr("brush-shape"));
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(220.0);
                for tip in &Tip::ALL {
                    if controls::menu_item(ui, &tip_name(tip, tr), *tip == brush.tip).clicked() {
                        brush.tip = tip.clone();
                    }
                }
                ui.separator();
                if controls::menu_action(ui, Icon::IMAGE, &tr.tr("tip-from-file"), "").clicked() {
                    self.ask = Some(Ask::Brushes);
                }
            });
            controls::level(
                ui,
                &tr.tr("brush-hard"),
                &mut brush.hard,
                0.0..=1.0,
                Unit::SHARE,
            );
            controls::level(
                ui,
                &tr.tr("brush-step"),
                &mut brush.step,
                0.05..=4.0,
                Unit::SHARE,
            );
            let full = std::f32::consts::TAU;
            controls::level(
                ui,
                &tr.tr("brush-angle"),
                &mut brush.angle,
                0.0..=full,
                DEGREES,
            );
            controls::toggle(ui, &mut brush.follow, &tr.tr("brush-follow"));
        });
        controls::card(ui, &tr.tr("brush-chance"), |ui| {
            for (name, value, most) in [
                (tr.tr("brush-scatter"), &mut brush.scatter, 3.0),
                (tr.tr("brush-vary-size"), &mut brush.vary_size, 1.0),
                (tr.tr("brush-vary-angle"), &mut brush.vary_angle, 1.0),
            ] {
                controls::level(ui, &name, value, 0.0..=most, Unit::SHARE);
            }
        });
        let press = &mut asset.paint.press;
        controls::card(ui, &tr.tr("brush-press"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, on) in [
                    (tr.tr("press-size"), &mut press.size),
                    (tr.tr("press-force"), &mut press.force),
                    (tr.tr("press-turn"), &mut press.turn),
                ] {
                    if controls::chip(ui, &name, *on).clicked() {
                        *on = !*on;
                    }
                }
            });
            let p = controls::palette(ui);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
            let round = CornerRadius::same(RADIUS);
            ui.painter().rect_filled(rect, round, p.surface_sunken);
            let inner = rect.shrink(8.0);
            let place = |i: usize| {
                let t = i as f32 / 40.0;
                let v = press.curve(t);
                egui::pos2(
                    inner.left() + inner.width() * t,
                    inner.bottom() - inner.height() * v,
                )
            };
            let line = (0..=40).map(place).collect();
            ui.painter().line(line, Stroke::new(2.0, p.accent));
            controls::level(
                ui,
                &tr.tr("press-low"),
                &mut press.low,
                0.0..=1.0,
                Unit::SHARE,
            );
            controls::level(ui, &tr.tr("press-bend"), &mut press.bend, 0.2..=5.0, PLAIN);
        });
    }

    fn try_out(&mut self, ui: &mut Ui, asset: &Asset, tr: &Localizer) {
        let field = &mut self.field;
        ui.horizontal(|ui| {
            ui.set_height(34.0);
            if ui.add(Button::new(tr.tr("brush-wipe"))).clicked() {
                field.strokes.clear();
                field.made = None;
            }
            let names = [tr.tr("paint-color"), tr.tr("paint-material")];
            if let Some(i) = controls::segments(ui, &names, usize::from(field.material)) {
                field.material = i == 1;
                field.made = None;
            }
        });
        let size = vec2(ui.available_width(), HIGH - 44.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
        let label = tr.tr("brush-field");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, &label));
        let p = controls::palette(ui);
        let (brush, press) = (&asset.paint.brush, &asset.paint.press);
        let whole = [rect.width() as usize, rect.height() as usize];
        if field.size != whole {
            field.size = whole;
            field.made = None;
            if field.strokes.is_empty() {
                field.strokes.push(swing(rect.size()));
            }
        }
        // The material comes from another thread.
        if field.material {
            let worn = asset.worn().get(asset.dress.picked);
            let graph = worn.filter(|w| !w.look.ink).map(|w| &w.graph);
            let graph = graph.or(asset.paint.carried.as_ref().map(|c| &c.1));
            if let Some(graph) = graph
                && field.ground.as_ref().is_none_or(|g| g.0 != *graph)
            {
                field.colours.clear();
                field.ground = Some((graph.clone(), colours_of(graph.clone(), ui.ctx().clone())));
            }
            if let Some(colours) = field.ground.as_ref().and_then(|g| g.1.try_recv().ok()) {
                field.colours = colours;
                field.made = None;
            }
        }
        let mut fresh = false;
        if let Some(at) = response
            .interact_pointer_pos()
            .filter(|_| response.dragged())
        {
            if !field.drawing {
                field.strokes.push(Vec::new());
                field.drawing = true;
                field.made = None;
            }
            let force = ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::Touch { force, .. } => *force,
                    _ => None,
                })
            });
            let at = at - rect.min;
            let at = Flat::new(at.x, at.y);
            if let Some(last) = field.strokes.last_mut()
                && last.last().is_none_or(|l| l.0.distance(at) > 1.0)
            {
                last.push((at, force.unwrap_or(1.0)));
                fresh = true;
            }
        } else {
            field.drawing = false;
        }
        let radius = 26.0;
        let count = whole[0] * whole[1];
        let same = field
            .made
            .as_ref()
            .is_some_and(|m| m.0 == *brush && m.1 == *press);
        if !same || fresh {
            let draw =
                |s: &Trial| stroke_picture(brush, &pressed(s, press), radius, (whole[0], whole[1]));
            if !same {
                field.done = vec![0; count];
                let earlier = field.strokes.len().saturating_sub(1);
                for stroke in &field.strokes[..earlier] {
                    over(&mut field.done, &draw(stroke));
                }
                field.made = Some((brush.clone(), *press));
            }
            let mut cover = field.done.clone();
            if let Some(last) = field.strokes.last() {
                over(&mut cover, &draw(last));
            }
            let image = if field.material && !field.colours.is_empty() {
                let mut pixels = Vec::with_capacity(count * 4);
                for (i, a) in cover.iter().enumerate() {
                    let (x, y) = (i % whole[0] % 256, i / whole[0] % 256);
                    let [r, g, b] = field.colours[y * 256 + x];
                    pixels.extend([r, g, b, *a]);
                }
                egui::ColorImage::from_rgba_unmultiplied(whole, &pixels)
            } else {
                white(whole, &cover)
            };
            let options = egui::TextureOptions::LINEAR;
            match &mut field.texture {
                Some(t) => t.set(image, options),
                none => *none = Some(ui.ctx().load_texture("brush-field", image, options)),
            }
        }
        let round = CornerRadius::same(RADIUS);
        let line = Stroke::new(1.0, p.divider());
        ui.painter()
            .rect(rect, round, p.surface_sunken, line, StrokeKind::Inside);
        if let Some(texture) = &field.texture {
            let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            let tint = if field.material && !field.colours.is_empty() {
                peltit_ui_kit::UNTINTED
            } else {
                p.text
            };
            ui.painter().image(texture.id(), rect, whole, tint);
        }
        response.on_hover_cursor(egui::CursorIcon::Crosshair);
    }

    /// What was chosen in the dialog of the system: sets, or pictures that
    /// become brushes.
    pub fn picked(
        &mut self,
        files: Vec<PathBuf>,
        asset: &mut Asset,
        tr: &Localizer,
    ) -> Vec<String> {
        let mut wrong = Vec::new();
        for file in files {
            let set = file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(KIT_EXTENSION));
            if set {
                let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MOST_BYTES);
                let text = small.then(|| std::fs::read_to_string(&file).ok()).flatten();
                match text.as_deref().and_then(Kit::read) {
                    Some(kit) => {
                        self.own.push(kit);
                        (self.kit, self.picked) = (self.own.len(), 0);
                    }
                    None => wrong.push(file_name(&file)),
                }
                continue;
            }
            let Ok(image) = peltit_texture::Image::read(&file) else {
                wrong.push(file_name(&file));
                continue;
            };
            let name = file.file_stem().map(|s| s.to_string_lossy().into_owned());
            let preset = Preset {
                name: name.unwrap_or_default().chars().take(100).collect(),
                brush: Brush {
                    tip: Tip::from_image(&image),
                    step: 0.5,
                    ..Brush::default()
                },
                press: Press::default(),
            };
            let kit = self.own_kit(tr);
            kit.brushes.push(preset.clone());
            let at = kit.brushes.len() - 1;
            self.pick(at, &preset, asset);
        }
        wrong
    }

    pub fn file_name(&self, tr: &Localizer) -> String {
        format!("{}.{KIT_EXTENSION}", self.kit(tr).name)
    }

    pub fn write(&self, file: &std::path::Path, tr: &Localizer) -> std::io::Result<()> {
        crate::saver::replace(file, self.kit(tr).to_text().as_bytes())
    }
}

/// Coverage as a white picture with holes, to be tinted when it is drawn.
fn white(size: [usize; 2], cover: &[u8]) -> egui::ColorImage {
    let pixels: Vec<u8> = cover.iter().flat_map(|a| [255, 255, 255, *a]).collect();
    egui::ColorImage::from_rgba_unmultiplied(size, &pixels)
}

fn colours_of(graph: Graph, wake: egui::Context) -> Receiver<Vec<[u8; 3]>> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut engine = Engine::default();
        // The ball makes up what is baked, so worn edges have a colour too.
        let _ = peltit_material::picture(&mut engine, &graph, 16, &|| true);
        let maps = engine.maps(&graph, 256, &|| true).ok();
        if let Some(image) = maps.and_then(|mut m| m.remove(&Channel::BaseColor)) {
            let n = usize::from(image.channels).max(1);
            let one = |i: usize| {
                let (x, y) = ((i % 256) as u32, (i / 256) as u32);
                let at = image.pixel(x * image.width / 256, y * image.height / 256);
                std::array::from_fn(|c| (at[c.min(n - 1)] >> 8) as u8)
            };
            let _ = send.send((0..256 * 256).map(one).collect());
            wake.request_repaint();
        }
    });
    receive
}

impl PeltItApp {
    pub(crate) fn brush_dialog(&mut self, ctx: &egui::Context) {
        if let Some(ask) = self.brushes.ask.take() {
            self.asset.ask = Some(ask);
        }
        if let Some(text) = self.brushes.unsaved()
            && let Some(saver) = &self.saver
        {
            saver.brushes(text);
        }
        if !self.brushes.open {
            return;
        }
        let tr = &self.tr;
        let (brushes, asset) = (&mut self.brushes, &mut self.asset);
        let mut close = false;
        // Both parts need the brushes, and only one runs at a time.
        let cell = std::cell::RefCell::new((brushes, asset));
        let answer = controls::dialog(
            ctx,
            "brushes",
            &tr.tr("brush-editor"),
            &tr.tr("dialog-close"),
            WIDE,
            |ui| {
                let (brushes, asset) = &mut *cell.borrow_mut();
                body(ui, brushes, asset, tr);
            },
            |ui| {
                let (brushes, asset) = &mut *cell.borrow_mut();
                let done = Button::new(tr.tr("brush-ready")).kind(Kind::Primary);
                close = ui.add(done).clicked();
                if ui
                    .add(Button::new(tr.tr("brush-keep")).icon(Icon::PLUS))
                    .clicked()
                {
                    let preset = Preset {
                        name: asset.paint.brush_name.clone(),
                        brush: Brush {
                            radius: Brush::default().radius,
                            ..asset.paint.brush.clone()
                        },
                        press: asset.paint.press,
                    };
                    let kit = brushes.own_kit(tr);
                    kit.brushes.push(preset);
                    brushes.picked = brushes.own_kit(tr).brushes.len() - 1;
                }
                let own = brushes.kit > 0 && !brushes.kit(tr).brushes.is_empty();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let drop = Button::new(tr.tr("brush-drop"))
                        .icon(Icon::TRASH)
                        .kind(Kind::Danger);
                    if ui.add_enabled(own, drop).clicked() {
                        let at = brushes.picked;
                        let kit = brushes.own_kit(tr);
                        if at < kit.brushes.len() {
                            kit.brushes.remove(at);
                        }
                        let left = kit.clone();
                        let at = at.min(left.brushes.len().saturating_sub(1));
                        if let Some(preset) = left.brushes.get(at) {
                            brushes.pick(at, preset, asset);
                        }
                    }
                });
            },
        );
        if close || matches!(answer, DialogAnswer::Dismissed) {
            self.brushes.open = false;
        }
    }

    pub(crate) fn brushes_picked(&mut self, files: Vec<PathBuf>) {
        let wrong = self.brushes.picked(files, &mut self.asset, &self.tr);
        for name in wrong {
            let text = self.tr.tr_args("brush-wrong", &[("name", &name)]);
            self.say(Level::Error, text);
        }
    }

    pub(crate) fn brushes_save(&mut self, file: &std::path::Path) {
        if let Err(e) = self.brushes.write(file, &self.tr) {
            let text = self
                .tr
                .tr_args("brush-not-written", &[("reason", &e.to_string())]);
            self.say(Level::Error, text);
        }
    }
}

fn body(ui: &mut Ui, brushes: &mut Brushes, asset: &mut Asset, tr: &Localizer) {
    let column = |ui: &mut Ui, wide: f32, add: &mut dyn FnMut(&mut Ui)| {
        ui.allocate_ui_with_layout(
            vec2(wide, HIGH),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(wide);
                ui.set_min_height(HIGH);
                add(ui);
            },
        );
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        column(ui, 230.0, &mut |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            brushes.chooser(ui, tr);
            if let Some(kit) = brushes
                .kit
                .checked_sub(1)
                .and_then(|i| brushes.own.get_mut(i))
            {
                let before = kit.name.clone();
                let edit = egui::TextEdit::singleline(&mut kit.name).char_limit(60);
                let edit = ui.add(edit.desired_width(f32::INFINITY));
                ui.ctx()
                    .accesskit_node_builder(edit.id, |n| n.set_label(tr.tr("brush-set-name")));
                if kit.name.trim().is_empty() {
                    kit.name = before;
                }
            }
            let kit = brushes.kit(tr);
            egui::ScrollArea::vertical()
                .id_salt("brushes")
                .max_height(HIGH - 130.0)
                .show(ui, |ui| {
                    if kit.brushes.is_empty() {
                        controls::hint(ui, &tr.tr("brush-set-empty"));
                    }
                    if let Some(i) = brushes.tiles(ui, &kit, 2) {
                        brushes.pick(i, &kit.brushes[i], asset);
                    }
                });
            ui.horizontal(|ui| {
                if ui
                    .add(Button::new(tr.tr("shelf-import")).icon(Icon::IMPORT))
                    .clicked()
                {
                    brushes.ask = Some(Ask::Brushes);
                }
                let any = !kit.brushes.is_empty();
                let export = Button::new(tr.tr("shelf-export")).icon(Icon::EXPORT);
                if ui.add_enabled(any, export).clicked() {
                    brushes.ask = Some(Ask::BrushesAs);
                }
            });
        });
        let middle = (ui.available_width() - 330.0).max(200.0);
        column(ui, middle, &mut |ui| brushes.try_out(ui, asset, tr));
        column(ui, 310.0, &mut |ui| {
            egui::ScrollArea::vertical()
                .id_salt("shape")
                .max_height(HIGH)
                .show(ui, |ui| {
                    ui.set_width(296.0);
                    let edit = egui::TextEdit::singleline(&mut asset.paint.brush_name);
                    let edit = edit.char_limit(100).desired_width(f32::INFINITY);
                    let edit = ui.add(edit);
                    ui.ctx()
                        .accesskit_node_builder(edit.id, |n| n.set_label(tr.tr("brush-name")));
                    brushes.shape(ui, asset, tr);
                });
        });
    });
    // A brush of an own set is changed for good.
    let at = brushes.picked;
    let own = brushes
        .kit
        .checked_sub(1)
        .and_then(|i| brushes.own.get_mut(i));
    if let Some(preset) = own.and_then(|k| k.brushes.get_mut(at)) {
        let radius = preset.brush.radius;
        preset.brush = Brush {
            radius,
            ..asset.paint.brush.clone()
        };
        preset.press = asset.paint.press;
        if !asset.paint.brush_name.trim().is_empty() {
            preset.name.clone_from(&asset.paint.brush_name);
        }
    }
}
