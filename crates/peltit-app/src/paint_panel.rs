// SPDX-License-Identifier: Apache-2.0

//! The panel of painting: the layers, what the brush paints with, and the
//! settings of the tool.

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use glam::Vec3;
use peltit_graph::{Channel, Mode, Wear};
use peltit_i18n::Localizer;
use peltit_material::{Mask, Smart};
use peltit_paint::{Marks, Spread, Way, What};
use peltit_project::Worn;
use peltit_render::Shading;
use peltit_ui_kit::controls::{self, Button, Kind, Unit, fold};
use peltit_ui_kit::{Icon, RADIUS};

use crate::asset::Asset;
use crate::brushes::Brushes;
use crate::describe_card::Describe;
use crate::dress::{fault_text, tidy};
use crate::material_card::{channel_name, channels, layer_name};
use crate::paint::{INKS, Painting, Splash, Tool};
use crate::shelf::{Shelf, paint_ball};
use crate::tour::{self, Target};

const ROW: f32 = 48.0;
const THUMB: f32 = 34.0;

/// Lengths are shown in centimetres.
fn length<'a>(end: &'a str) -> Unit<'a> {
    Unit {
        times: 100.0,
        end,
        decimals: 2,
        log: true,
    }
}

const DEGREES: Unit<'static> = Unit {
    times: 180.0 / std::f64::consts::PI,
    end: "°",
    decimals: 0,
    log: false,
};

const PLAIN: Unit<'static> = Unit {
    times: 1.0,
    end: "",
    decimals: 2,
    log: false,
};

fn mode_name(mode: Mode, tr: &Localizer) -> String {
    match mode {
        Mode::Mix => tr.tr("mode-mix"),
        Mode::Multiply => tr.tr("mode-multiply"),
        Mode::Screen => tr.tr("mode-screen"),
        Mode::Overlay => tr.tr("mode-overlay"),
        Mode::Add => tr.tr("mode-add"),
        Mode::Subtract => tr.tr("mode-subtract"),
        Mode::Darken => tr.tr("mode-darken"),
        Mode::Lighten => tr.tr("mode-lighten"),
    }
}

/// A layer that is dragged to another place.
struct Moved(usize);

/// What the rows of the layers ask for.
enum Act {
    Pick(usize),
    Hide(usize),
    HideGroup(String),
    Move(usize, usize),
    Remove(usize),
    Double(usize),
}

pub fn show(
    ui: &mut Ui,
    asset: &mut Asset,
    shelf: &mut Shelf,
    (brushes, describe): (&mut Brushes, &mut Describe),
    tr: &Localizer,
) {
    let area = ui.available_rect_before_wrap();
    let panel = ui.interact(area, ui.scope_id().with("paint"), Sense::hover());
    tour::mark(&panel, Target::PaintPanel);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                if !asset.paint.on {
                    controls::hint(ui, &tr.tr("paint-off"));
                    let start = Button::new(tr.tr("paint-start"))
                        .icon(Icon::BRUSH)
                        .kind(Kind::Primary);
                    let start = ui.add(start);
                    if start.clicked() {
                        asset.start_painting();
                    }
                }
                let before = asset.worn().to_vec();
                let mut layers = before.clone();
                controls::card(ui, &tr.tr("paint-layers"), |ui| {
                    list_card(ui, asset, shelf, &mut layers, tr);
                });
                // Buttons may have made a step of their own.
                if asset.worn() == before {
                    if layers != before {
                        layers.iter_mut().for_each(|l| tidy(&mut l.adjust));
                        asset.edit_worn(ui, layers);
                    }
                    if asset.paint.on {
                        describe.show(ui, asset, tr);
                        painting(ui, asset, shelf, brushes, tr);
                    }
                }
            });
        });
}

fn list_card(
    ui: &mut Ui,
    asset: &mut Asset,
    shelf: &mut Shelf,
    layers: &mut Vec<Worn>,
    tr: &Localizer,
) {
    if let Some(fault) = asset
        .dress
        .fault()
        .filter(|_| asset.view.shading == Shading::Material)
    {
        let p = controls::palette(ui);
        let text = fault_text(fault, layers, tr);
        ui.add(egui::Label::new(egui::RichText::new(text).color(p.danger)).wrap());
    }
    let picked = asset.dress.picked;
    ui.horizontal(|ui| {
        let new = ui.add(Button::new(tr.tr("paint-new")).icon(Icon::PLUS));
        egui::Popup::menu(&new).show(|ui| {
            ui.set_width(230.0);
            let lines = [
                (Icon::BRUSH, tr.tr("paint-new-ink"), false),
                (Icon::SPHERE, tr.tr("paint-new-material"), true),
            ];
            for (icon, name, material) in lines {
                if controls::menu_action(ui, icon, &name, "").clicked() {
                    asset.paint.material = material;
                    asset.new_layer(material);
                }
            }
        });
        ui.add_enabled_ui(layers.get(picked).is_some_and(|l| !l.look.ink), |ui| {
            let on = layers.get(picked).is_some_and(|l| l.look.mask.is_some());
            if controls::icon_button(ui, Icon::MASK, &tr.tr("paint-add-mask"), on).clicked()
                && let Some(layer) = layers.get_mut(picked)
            {
                // Taking it away would take the strokes too, so it asks
                // for an empty one.
                layer.look.mask = match layer.look.mask {
                    None => Some(Mask {
                        full: true,
                        ..Mask::default()
                    }),
                    Some(_) if layer.look.marks.is_empty() => None,
                    kept => kept,
                };
            }
        });
        ui.add_enabled_ui(picked < layers.len(), |ui| {
            let grouped = layers.get(picked).is_some_and(|l| !l.group.is_empty());
            let label = if grouped {
                tr.tr("paint-ungroup")
            } else {
                tr.tr("paint-group")
            };
            if controls::icon_button(ui, Icon::FOLDER, &label, grouped).clicked() {
                group(layers, picked, tr);
            }
        });
    });
    if layers.is_empty() {
        controls::hint(ui, &tr.tr("paint-no-layers"));
        return;
    }
    let mut act = None;
    let mut group = String::new();
    let mut open = true;
    // The one on top comes first, as it covers the others.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for i in (0..layers.len()).rev() {
            if layers[i].group != group {
                group.clone_from(&layers[i].group);
                open = group.is_empty() || group_row(ui, &group, layers, &mut act, tr);
            }
            if open {
                layer_row(ui, asset, shelf, layers, i, &mut act, tr);
            }
        }
    });
    match act {
        Some(Act::Pick(i)) => {
            asset.dress.picked = i;
            (asset.paint.curve, asset.paint.knot) = (None, None);
        }
        Some(Act::Hide(i)) => layers[i].hidden = !layers[i].hidden,
        Some(Act::HideGroup(name)) => {
            let shown = layers.iter().any(|l| l.group == name && !l.hidden);
            let own = layers.iter_mut().filter(|l| l.group == name);
            own.for_each(|l| l.hidden = shown);
        }
        Some(Act::Move(from, to)) => {
            let mut layer = layers.remove(from);
            let to = to.min(layers.len());
            // It goes into the group of the one it is put on.
            let mate = if from < to {
                to.checked_sub(1)
            } else {
                Some(to)
            };
            layer.group = mate
                .and_then(|m| layers.get(m))
                .map(|l| l.group.clone())
                .unwrap_or_default();
            layers.insert(to, layer);
            asset.dress.picked = to;
        }
        Some(Act::Remove(i)) => {
            layers.remove(i);
            if asset.dress.picked >= i {
                asset.dress.picked = asset.dress.picked.saturating_sub(1);
            }
        }
        Some(Act::Double(i)) if layers.len() < Worn::MOST => {
            layers.insert(i + 1, layers[i].clone());
            asset.dress.picked = i + 1;
        }
        _ => {}
    }
    let picked = asset.dress.picked;
    if let Some(layer) = layers.get_mut(picked) {
        ui.separator();
        ui.push_id(("layer", picked), |ui| over(ui, layer, tr));
    }
}

/// Puts a layer into a group with its neighbours, or takes it out.
fn group(layers: &mut [Worn], picked: usize, tr: &Localizer) {
    if !layers[picked].group.is_empty() {
        // Only at the end of a group, or it would fall in two.
        let name = std::mem::take(&mut layers[picked].group);
        let above = layers[picked + 1..]
            .iter()
            .take_while(|l| l.group == name)
            .count();
        if picked > 0 && layers[picked - 1].group == name {
            layers[picked..=picked + above].rotate_left(1);
        }
        return;
    }
    // A group next to it takes it in; else a new one is made.
    let near = [picked.checked_sub(1), Some(picked + 1)];
    let near = near.into_iter().flatten();
    let mate = near
        .filter_map(|i| layers.get(i))
        .find(|l| !l.group.is_empty());
    let name = match mate {
        Some(mate) => mate.group.clone(),
        None => (1..)
            .map(|n: usize| tr.tr_args("paint-group-name", &[("number", &n.to_string())]))
            .find(|n| layers.iter().all(|l| l.group != *n))
            .unwrap_or_default(),
    };
    layers[picked].group = name;
}

fn group_row(
    ui: &mut Ui,
    name: &str,
    layers: &[Worn],
    act: &mut Option<Act>,
    tr: &Localizer,
) -> bool {
    let id = ui.scope_id().with(("group", name));
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(true);
    let hidden = layers.iter().all(|l| l.group != name || l.hidden);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let (icon, label) = eye(hidden, tr);
        if controls::icon_button(ui, icon, &label, false).clicked() {
            *act = Some(Act::HideGroup(name.to_owned()));
        }
        let icon = if open { Icon::DOWN } else { Icon::RIGHT };
        let count = layers
            .iter()
            .filter(|l| l.group == name)
            .count()
            .to_string();
        let text = tr.tr_args("paint-group-row", &[("name", name), ("count", &count)]);
        if controls::menu_action(ui, icon, &text, "").clicked() {
            open = !open;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, open));
    open
}

fn eye(hidden: bool, tr: &Localizer) -> (Icon, String) {
    if hidden {
        (Icon::EYEOFF, tr.tr("material-unhide"))
    } else {
        (Icon::EYE, tr.tr("material-hide"))
    }
}

fn layer_row(
    ui: &mut Ui,
    asset: &Asset,
    shelf: &mut Shelf,
    layers: &[Worn],
    i: usize,
    act: &mut Option<Act>,
    tr: &Localizer,
) {
    let layer = &layers[i];
    let on = asset.dress.picked == i;
    let p = controls::palette(ui);
    let name = layer_name(layer, tr);
    let kind = if layer.look.ink {
        tr.tr("paint-kind-ink")
    } else if layer.look.mask.is_some_and(|m| m.smart.is_some()) {
        tr.tr("paint-kind-smart")
    } else {
        tr.tr("paint-kind-material")
    };
    let detail = format!("{kind} · {}", mode_name(layer.look.mode, tr));
    let share = format!("{:.0}%", layer.look.strength * 100.0);
    ui.push_id(("row", i), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let (icon, label) = eye(layer.hidden, tr);
            let label = format!("{label}: {name}");
            if controls::icon_button(ui, icon, &label, false).clicked() {
                *act = Some(Act::Hide(i));
            }
            let size = vec2(ui.available_width(), ROW);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let said = format!("{name}: {detail}, {share}");
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, &said));
            let fill = match (on, response.hovered()) {
                (true, _) => Some(p.soft(p.accent)),
                (false, true) => Some(p.control()),
                _ => None,
            };
            let (ink, quiet) = if on {
                (p.ink_on_soft(p.accent), p.ink_on_soft(p.accent))
            } else {
                (p.text, p.text_muted)
            };
            let painter = ui.painter_at(rect.expand(3.0));
            if let Some(fill) = fill {
                painter.rect_filled(rect, CornerRadius::same(RADIUS), fill);
            }
            if response.has_focus() {
                let line = Stroke::new(2.0, p.accent);
                painter.rect_stroke(rect, CornerRadius::same(RADIUS), line, StrokeKind::Inside);
            }
            let mut x = rect.left() + 6.0;
            let mut place = || {
                let at = egui::pos2(x + THUMB / 2.0, rect.center().y);
                x += THUMB + 6.0;
                Rect::from_center_size(at, vec2(THUMB, THUMB))
            };
            if layer.look.ink {
                strokes(&painter, place(), &layer.look.marks, None, &p);
            } else {
                let at = place();
                match shelf.ball_of(ui.ctx(), &layer.graph) {
                    Some(ball) => paint_ball(&painter, &ball, at),
                    None => {
                        painter.circle_filled(at.center(), THUMB * 0.44, p.surface_sunken);
                    }
                }
                if let Some(mask) = &layer.look.mask {
                    strokes(&painter, place(), &layer.look.marks, Some(mask), &p);
                }
            }
            let shown =
                painter.layout_no_wrap(share.clone(), egui::FontId::proportional(12.0), quiet);
            let end = rect.right() - 8.0 - shown.size().x;
            painter.galley(
                egui::pos2(end, rect.center().y - shown.size().y / 2.0),
                shown,
                quiet,
            );
            let line = |text: &str, font, ink| {
                let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width((end - x - 8.0).max(10.0));
                painter.layout_job(job)
            };
            let title = line(&name, controls::strong(ui, 13.0), ink);
            let below = line(&detail, egui::FontId::proportional(12.0), quiet);
            painter.galley(egui::pos2(x + 2.0, rect.top() + 6.0), title, ink);
            painter.galley(egui::pos2(x + 2.0, rect.top() + 25.0), below, quiet);

            if response.clicked() {
                *act = Some(Act::Pick(i));
            }
            response.dnd_set_drag_payload(Moved(i));
            if let Some(from) = response.dnd_hover_payload::<Moved>().filter(|m| m.0 != i) {
                let y = if from.0 < i {
                    rect.top()
                } else {
                    rect.bottom()
                };
                painter.hline(rect.x_range(), y, Stroke::new(2.0, p.accent));
            }
            if let Some(from) = response.dnd_release_payload::<Moved>().filter(|m| m.0 != i) {
                *act = Some(Act::Move(from.0, i));
            }
            response.context_menu(|ui| row_menu(ui, i, layers.len(), act, tr));
        });
    });
}

fn row_menu(ui: &mut Ui, i: usize, count: usize, act: &mut Option<Act>, tr: &Localizer) {
    ui.set_width(220.0);
    let mut line = |ui: &mut Ui, on: bool, icon, name: String, what: Act| {
        ui.add_enabled_ui(on, |ui| {
            if controls::menu_action(ui, icon, &name, "").clicked() {
                *act = Some(what);
                ui.close();
            }
        });
    };
    let up = tr.tr("material-raise");
    line(ui, i + 1 < count, Icon::UP, up, Act::Move(i, i + 1));
    let down = tr.tr("paint-lower");
    line(
        ui,
        i > 0,
        Icon::DOWN,
        down,
        Act::Move(i, i.saturating_sub(1)),
    );
    line(
        ui,
        true,
        Icon::LAYERS,
        tr.tr("paint-double"),
        Act::Double(i),
    );
    line(
        ui,
        true,
        Icon::TRASH,
        tr.tr("material-remove"),
        Act::Remove(i),
    );
}

/// A small picture of what is painted: white on black for a mask.
fn strokes(
    painter: &egui::Painter,
    at: Rect,
    marks: &Marks,
    mask: Option<&Mask>,
    p: &peltit_ui_kit::Palette,
) {
    const FEW: usize = 24;
    let (dark, light) = (peltit_ui_kit::INK, peltit_ui_kit::PAPER);
    let full = mask.is_some_and(|m| m.full != m.invert)
        || marks
            .0
            .iter()
            .any(|m| matches!(m.what, What::Fill { .. }) && !m.erase);
    let pictures = marks.0.iter().any(|m| matches!(m.what, What::Shots(_)));
    let ground = match mask {
        Some(_) if full => light,
        Some(_) => dark,
        None => p.surface_sunken,
    };
    painter.rect(
        at,
        CornerRadius::same(4),
        ground,
        Stroke::new(1.0, p.divider()),
        StrokeKind::Outside,
    );
    if pictures {
        Icon::WAND.paint(painter, at.shrink(6.0), p.text_muted);
    }
    if mask.is_some_and(|m| m.smart.is_some()) {
        Icon::CURVE.paint(painter, at.shrink(6.0), if full { dark } else { light });
    }
    let last = &marks.0[marks.len().saturating_sub(FEW)..];
    let paths: Vec<(Vec<Vec3>, f32, Color32)> = last
        .iter()
        .flat_map(|m| {
            let What::Stroke { brush, paths, .. } = &m.what else {
                return Vec::new();
            };
            let ink = match (mask.is_some(), m.erase) {
                // Turned round, what is painted is what is hidden.
                (true, erase) if erase != mask.is_some_and(|m| m.invert) => dark,
                (true, _) => light,
                (false, true) => ground,
                (false, false) => m.ink.color.map_or(p.text_muted, |c| {
                    let [r, g, b] = c.map(|v| (v * 255.0) as u8);
                    peltit_ui_kit::rgb(r, g, b)
                }),
            };
            let one = |path: &Vec<peltit_paint::Point>| {
                let step = path.len().div_ceil(FEW).max(1);
                let points = path.iter().step_by(step).chain(path.last());
                (points.map(|p| p.at()).collect(), brush.radius, ink)
            };
            paths.iter().take(12).map(one).collect()
        })
        .collect();
    let all = || paths.iter().flat_map(|p| p.0.iter().copied());
    let (low, high) = all().fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
    if low.x > high.x {
        return;
    }
    // Seen along the side that is the thinnest.
    let size = high - low;
    let flat = size.min_position();
    let (a, b) = match flat {
        0 => (2, 1),
        1 => (0, 2),
        _ => (0, 1),
    };
    let widest = paths.iter().map(|p| p.1).fold(0.0, f32::max);
    let span = size[a].max(size[b]) + widest * 2.0;
    let k = (at.width() - 4.0) / span.max(1e-9);
    let middle = (low + high) / 2.0;
    let place =
        |v: Vec3| -> Pos2 { at.center() + vec2((v[a] - middle[a]) * k, -(v[b] - middle[b]) * k) };
    let painter = painter.with_clip_rect(at.intersect(painter.clip_rect()));
    for (points, radius, ink) in &paths {
        let wide = (radius * 2.0 * k).clamp(1.5, at.width());
        let points: Vec<Pos2> = points.iter().map(|v| place(*v)).collect();
        for end in points.iter().take(1).chain(points.last()) {
            painter.circle_filled(*end, wide / 2.0, *ink);
        }
        painter.line(points, Stroke::new(wide, *ink));
    }
}

/// How the picked layer lies over the others.
fn over(ui: &mut Ui, layer: &mut Worn, tr: &Localizer) {
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        let hint = layer_name(layer, tr);
        let edit = egui::TextEdit::singleline(&mut layer.name)
            .hint_text(&hint)
            .char_limit(100)
            .desired_width(130.0);
        let edit = ui.add(edit);
        ui.ctx()
            .accesskit_node_builder(edit.id, |n| n.set_label(tr.tr("paint-layer-name")));
        let button = ui.add(Button::new(mode_name(layer.look.mode, tr)).icon(Icon::DOWN));
        let button = button.on_hover_text(tr.tr("paint-mode"));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(200.0);
            for mode in Mode::ALL {
                let on = layer.look.mode == mode;
                if controls::menu_item(ui, &mode_name(mode, tr), on).clicked() {
                    layer.look.mode = mode;
                }
            }
        });
    });
    let name = tr.tr("paint-opacity");
    controls::level(ui, &name, &mut layer.look.strength, 0.0..=1.0, Unit::SHARE);
}

/// What the brush paints with, and the settings of the tool.
fn painting(
    ui: &mut Ui,
    asset: &mut Asset,
    shelf: &mut Shelf,
    brushes: &mut Brushes,
    tr: &Localizer,
) {
    match asset.paint.tool {
        Tool::Fill => controls::card(ui, &tr.tr("paint-fill"), |ui| fill_card(ui, asset, tr)),
        Tool::Spray => controls::card(ui, &tr.tr("paint-spray"), |ui| spray_card(ui, asset, tr)),
        Tool::Drip => controls::card(ui, &tr.tr("paint-drip"), |ui| drip_card(ui, asset, tr)),
        Tool::Curve => controls::card(ui, &tr.tr("paint-curve"), |ui| curve_card(ui, asset, tr)),
        Tool::Mask => controls::card(ui, &tr.tr("paint-mask"), |ui| {
            let names = [tr.tr("paint-mask-hide"), tr.tr("paint-mask-show")];
            if let Some(i) = controls::segments(ui, &names, usize::from(!asset.paint.hide)) {
                asset.paint.hide = i == 0;
            }
        }),
        _ => {}
    }
    controls::card(ui, &tr.tr("paint-with"), |ui| {
        let material = asset.paints_material();
        let names = [tr.tr("paint-color"), tr.tr("paint-material")];
        if let Some(i) = controls::segments(ui, &names, usize::from(material)) {
            asset.paint_with(i == 1);
        }
        if asset.paints_material() {
            material_part(ui, asset, shelf, tr);
        } else {
            colour_part(ui, asset, tr);
        }
    });
    mask_card(ui, asset, tr);
    let title = tr.tr("paint-brush");
    controls::card(ui, &title, |ui| brushes.card(ui, asset, tr));
}

fn colour_part(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let paint = &mut asset.paint;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let mut chosen = None;
        for colour in &paint.colours {
            let [r, g, b] = colour.map(|v| (v * 255.0).round() as u8);
            let on = paint.ink.color == Some(*colour);
            let name = format!("#{r:02x}{g:02x}{b:02x}");
            if controls::swatch(ui, peltit_ui_kit::rgb(r, g, b), &name, on).clicked() {
                chosen = Some(*colour);
            }
        }
        let mut now = chosen.or(paint.ink.color).unwrap_or([0.5; 3]);
        let label = tr.tr("paint-color-own");
        let mut bytes = now.map(|v| (v * 255.0).round() as u8);
        let button = ui.color_edit_button_srgb(&mut bytes);
        if button.changed() {
            now = bytes.map(|v| f32::from(v) / 255.0);
        }
        let button = button.on_hover_text(&label);
        ui.ctx()
            .accesskit_node_builder(button.id, |n| n.set_label(label));
        paint.ink.color = Some(now);
    });
    for (slot, channel) in [
        (&mut paint.ink.rough, Channel::Roughness),
        (&mut paint.ink.metal, Channel::Metallic),
        (&mut paint.ink.height, Channel::Height),
    ] {
        let at = INKS.iter().position(|c| *c == channel).unwrap_or(0);
        ui.add_enabled_ui(paint.inks[at], |ui| {
            let mut now = slot.unwrap_or(0.5);
            if channel == Channel::Height {
                // Level with what lies below is nought.
                let mut from = (now - 0.5) * 2.0;
                if controls::level(ui, &channel_name(channel, tr), &mut from, -1.0..=1.0, PLAIN) {
                    now = from / 2.0 + 0.5;
                }
            } else {
                controls::level(ui, &channel_name(channel, tr), &mut now, 0.0..=1.0, PLAIN);
            }
            *slot = Some(now);
        });
    }
    let take = Button::new(tr.tr("paint-take")).icon(Icon::SEARCH);
    if ui.add(take).clicked() {
        paint.taking = true;
    }
}

fn material_part(ui: &mut Ui, asset: &mut Asset, shelf: &mut Shelf, tr: &Localizer) {
    let picked = asset.dress.picked;
    let Some(mut layer) = asset.worn().get(picked).filter(|l| !l.look.ink).cloned() else {
        controls::hint(ui, &tr.tr("paint-choose"));
        return;
    };
    if layer.look.mask.is_none() {
        // It covers all: the brush gets a layer of its own.
        controls::hint(ui, &tr.tr("paint-whole"));
        let new = Button::new(tr.tr("paint-new-material")).icon(Icon::PLUS);
        if ui.add(new).clicked() {
            asset.new_layer(true);
        }
        return;
    }
    let old = layer.clone();
    let mut swapped = None;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(54.0, 54.0), Sense::hover());
        if let Some(ball) = shelf.ball_of(ui.ctx(), &layer.graph) {
            paint_ball(ui.painter(), &ball, rect);
        }
        ui.vertical(|ui| {
            let name = egui::RichText::new(layer_name(&layer, tr)).font(controls::strong(ui, 13.0));
            ui.add(egui::Label::new(name).truncate());
            let swap = ui.add(Button::new(tr.tr("paint-swap")).icon(Icon::SPHERE));
            egui::Popup::menu(&swap).show(|ui| swapped = shelf.choose(ui, tr));
        });
    });
    if let Some((name, graph)) = swapped {
        asset.swap_material(name, graph);
        return;
    }
    controls::hint(ui, &tr.tr("paint-way"));
    let lay = &mut layer.look.lay;
    let names = [
        tr.tr("paint-way-uv"),
        tr.tr("paint-way-sides"),
        tr.tr("paint-way-camera"),
    ];
    let now = match lay.way {
        Way::Uv => 0,
        Way::Sides => 1,
        Way::Camera { .. } => 2,
    };
    if let Some(i) = controls::segments(ui, &names, now) {
        let (right, up) = asset.view.camera.right_up();
        lay.way = match i {
            0 => Way::Uv,
            1 => Way::Sides,
            _ => Way::Camera {
                right: right.as_vec3(),
                up: up.as_vec3(),
            },
        };
    }
    let end = format!(" {}", tr.tr("unit-cm"));
    let whole = asset
        .low()
        .map_or(1.0, |m| m.surface.sphere().1 as f32 * 2.0);
    if lay.way == Way::Uv {
        let mut times = layer.times[0] as f32;
        let whole = Unit {
            decimals: 0,
            ..PLAIN
        };
        if controls::level(ui, &tr.tr("paint-times"), &mut times, 1.0..=64.0, whole) {
            layer.times = [times.round() as u32; 2];
        }
    } else {
        let range = whole * 0.005..=whole * 4.0;
        controls::level(
            ui,
            &tr.tr("paint-scale"),
            &mut lay.size,
            range,
            length(&end),
        );
    }
    let full = std::f32::consts::TAU;
    controls::level(ui, &tr.tr("paint-turn"), &mut lay.turn, 0.0..=full, DEGREES);
    controls::toggle(ui, &mut lay.loose, &tr.tr("paint-loose"));
    fold(ui, &tr.tr("paint-shift"), |ui| {
        for (i, axis) in ["U", "V"].into_iter().enumerate() {
            let name = tr.tr_args("paint-shift-by", &[("axis", axis)]);
            controls::level(ui, &name, &mut lay.shift[i], -1.0..=1.0, PLAIN);
        }
        ui.add_enabled_ui(lay.way == Way::Sides, |ui| {
            controls::level(
                ui,
                &tr.tr("paint-soft"),
                &mut lay.soft,
                0.0..=1.0,
                Unit::SHARE,
            );
        });
    });
    fold(ui, &tr.tr("paint-parameters"), |ui| {
        channels(ui, asset, &mut layer, tr);
    });
    if layer != old && asset.worn().get(picked) == Some(&old) {
        tidy(&mut layer.adjust);
        let mut layers = asset.worn().to_vec();
        layers[picked] = layer;
        asset.edit_worn(ui, layers);
    }
}

fn mask_card(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let picked = asset.dress.picked;
    let Some(old) = asset.worn().get(picked).cloned() else {
        return;
    };
    let Some(mut mask) = old.look.mask else {
        return;
    };
    let mut layer = old.clone();
    controls::card(ui, &tr.tr("paint-mask"), |ui| {
        let kinds = [
            (tr.tr("smart-none"), None),
            (tr.tr("smart-edges"), Some(Wear::Edges)),
            (tr.tr("smart-dirt"), Some(Wear::Dirt)),
        ];
        let now = kinds.iter().position(|k| k.1 == mask.smart.map(|s| s.wear));
        let names = kinds.each_ref().map(|k| k.0.clone());
        if let Some(i) = controls::segments(ui, &names, now.unwrap_or(0)) {
            mask.smart = kinds[i].1.map(|wear| Smart {
                wear,
                ..mask.smart.unwrap_or_default()
            });
        }
        if let Some(smart) = &mut mask.smart {
            for (name, value) in [
                (tr.tr("smart-amount"), &mut smart.amount),
                (tr.tr("smart-contrast"), &mut smart.contrast),
                (tr.tr("smart-uneven"), &mut smart.uneven),
            ] {
                controls::level(ui, &name, value, 0.0..=1.0, Unit::SHARE);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add(Button::new(tr.tr("paint-mask-turn"))).clicked() {
                mask.invert = !mask.invert;
            }
            let any = !layer.look.marks.is_empty();
            let clear = Button::new(tr.tr("paint-mask-clear"));
            if ui.add_enabled(any, clear).clicked() {
                layer.look.marks = Marks::default();
            }
        });
        let unit = Unit {
            decimals: 1,
            end: "‰",
            ..PLAIN
        };
        let name = tr.tr("paint-mask-blur");
        controls::level(ui, &name, &mut mask.blur, 0.0..=30.0, unit)
    });
    layer.look.mask = Some(mask);
    if layer != old && asset.worn().get(picked) == Some(&old) {
        let mut layers = asset.worn().to_vec();
        layers[picked] = layer;
        asset.edit_worn(ui, layers);
    }
}

fn fill_card(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    for (spread, name) in [
        (Spread::All, tr.tr("spread-all")),
        (Spread::Part, tr.tr("spread-part")),
        (Spread::Material, tr.tr("spread-material")),
        (Spread::Island, tr.tr("spread-island")),
        (Spread::Triangle, tr.tr("spread-triangle")),
    ] {
        if controls::menu_item(ui, &name, asset.paint.spread == spread).clicked() {
            asset.paint.spread = spread;
        }
    }
}

fn spray_card(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let paint = &mut asset.paint;
    let kinds = [Splash::Drops, Splash::Dust, Splash::Own];
    let names = [
        tr.tr("splash-drops"),
        tr.tr("splash-dust"),
        tr.tr("splash-own"),
    ];
    let now = kinds.iter().position(|k| *k == paint.splash).unwrap_or(0);
    if let Some(i) = controls::segments(ui, &names, now) {
        paint.splash = kinds[i];
    }
    let mut count = paint.spray.count as f32;
    let whole = Unit {
        decimals: 0,
        ..PLAIN
    };
    if controls::level(ui, &tr.tr("splash-count"), &mut count, 1.0..=200.0, whole) {
        paint.spray.count = count.round() as u32;
    }
    around(
        ui,
        &tr.tr("splash-reach"),
        &mut paint.spray.reach,
        paint.brush.radius,
        0.5..=20.0,
        tr,
    );
    if paint.splash == Splash::Drops {
        let name = tr.tr("splash-fall");
        controls::level(ui, &name, &mut paint.spray.fall, 0.0..=1.0, PLAIN);
        around(
            ui,
            &tr.tr("splash-trail"),
            &mut paint.spray.trail,
            paint.brush.radius,
            0.0..=20.0,
            tr,
        );
    }
    controls::toggle(ui, &mut paint.spray.cling, &tr.tr("splash-cling"));
    controls::toggle(ui, &mut paint.again, &tr.tr("splash-again"));
}

/// A length that is kept against the radius of the brush.
fn around(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    radius: f32,
    range: std::ops::RangeInclusive<f32>,
    tr: &Localizer,
) {
    let end = format!(" {}", tr.tr("unit-cm"));
    let unit = Unit {
        times: 100.0 * f64::from(radius.max(1e-9)),
        log: false,
        ..length(&end)
    };
    controls::level(ui, name, value, range, unit);
}

fn drip_card(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let paint = &mut asset.paint;
    around(
        ui,
        &tr.tr("drip-long"),
        &mut paint.drip_long,
        paint.brush.radius,
        1.0..=60.0,
        tr,
    );
    controls::level(
        ui,
        &tr.tr("drip-wander"),
        &mut paint.drip_wander,
        0.0..=1.0,
        PLAIN,
    );
    controls::toggle(ui, &mut paint.again, &tr.tr("splash-again"));
}

fn curve_card(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let paint = &mut asset.paint;
    let names = [tr.tr("curve-band"), tr.tr("curve-prints")];
    if let Some(i) = controls::segments(ui, &names, usize::from(!paint.band)) {
        paint.band = i == 0;
    }
    controls::toggle(ui, &mut paint.to_seams, &tr.tr("curve-seams"));
    size(ui, asset, tr);
    let Some((_, mut curve)) = asset.curve() else {
        controls::hint(ui, &tr.tr("paint-curve-hint"));
        return;
    };
    if let Some(knot) = asset.paint.knot.and_then(|k| curve.knots.get_mut(k)) {
        controls::level(
            ui,
            &tr.tr("curve-size"),
            &mut knot.size,
            0.05..=5.0,
            Unit::SHARE,
        );
    }
    if curve.knots.len() > 2
        && controls::toggle(ui, &mut curve.closed, &tr.tr("curve-closed")).changed()
    {
        let last = curve.knots.len() - 1;
        curve.smooth(0);
        curve.smooth(last);
    }
    // Also when only the brush has changed.
    asset.change_curve(curve, ui.input(|i| i.pointer.any_down()));
    let fix = Button::new(tr.tr("curve-fix")).icon(Icon::CHECK);
    if ui.add(fix).clicked() {
        asset.fix_curve();
    }
}

/// The size of the brush, in the unit that lengths are shown in.
pub fn size(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(body) = asset.low().and_then(|l| asset.dress.body(l)) else {
        return;
    };
    asset.paint.fit(body);
    let range = Painting::radii(body);
    let end = format!(" {}", tr.tr("unit-cm"));
    let radius = &mut asset.paint.brush.radius;
    controls::level(ui, &tr.tr("brush-size"), radius, range, length(&end));
}

/// The strip over the view: the brush and the channels it changes.
pub fn strip(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let Some(body) = asset.low().and_then(|l| asset.dress.body(l)) else {
        ui.spinner();
        controls::hint(ui, &tr.tr("paint-preparing"));
        return;
    };
    asset.paint.fit(body);
    let radii = Painting::radii(body);
    let end = format!(" {}", tr.tr("unit-cm"));
    let brush = &mut asset.paint.brush;
    let drag = |ui: &mut Ui,
                name: &str,
                value: &mut f32,
                ends: std::ops::RangeInclusive<f32>,
                unit: Unit<'_>| {
        let label = controls::hint(ui, name).id;
        let mut shown = f64::from(*value) * unit.times;
        let range = f64::from(*ends.start()) * unit.times..=f64::from(*ends.end()) * unit.times;
        let speed = if unit.log { shown * 0.01 } else { 0.5 };
        let number = egui::DragValue::new(&mut shown)
            .range(range)
            .speed(speed)
            .max_decimals(unit.decimals)
            .suffix(unit.end);
        if ui.add(number).labelled_by(label).changed() {
            *value = ((shown / unit.times) as f32).clamp(*ends.start(), *ends.end());
        }
    };
    drag(
        ui,
        &tr.tr("brush-size"),
        &mut brush.radius,
        radii,
        length(&end),
    );
    drag(
        ui,
        &tr.tr("brush-hard"),
        &mut brush.hard,
        0.0..=1.0,
        Unit::SHARE,
    );
    drag(
        ui,
        &tr.tr("paint-opacity"),
        &mut brush.strength,
        0.0..=1.0,
        Unit::SHARE,
    );
    ui.separator();
    let picked = asset.dress.picked;
    if asset.paints_material() {
        let Some(layer) = asset.worn().get(picked) else {
            return;
        };
        let off = layer.look.off.clone();
        let mut change = None;
        for channel in Channel::ALL {
            let on = !off.contains(&channel);
            if controls::chip(ui, &channel_name(channel, tr), on).clicked() {
                change = Some((channel, on));
            }
        }
        if let Some((channel, on)) = change {
            asset.change_worn(|layers| {
                let off = &mut layers[picked].look.off;
                off.retain(|c| *c != channel);
                if on {
                    off.push(channel);
                }
            });
        }
    } else {
        for (i, channel) in INKS.into_iter().enumerate() {
            let on = asset.paint.inks[i];
            if controls::chip(ui, &channel_name(channel, tr), on).clicked() {
                asset.paint.inks[i] = !on;
            }
        }
    }
}
