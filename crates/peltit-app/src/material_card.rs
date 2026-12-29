// SPDX-License-Identifier: Apache-2.0

//! The materials on the model in the panel of parameters: which there are,
//! what their channels hold, and how their textures are written.

use std::ops::RangeInclusive;
use std::path::PathBuf;

use eframe::egui::{self, Ui};
use peltit_graph::{Channel, Graph, ImageKind, Kind as Holds, Op};
use peltit_i18n::Localizer;
use peltit_material::{Adjust, Fill, Scheme};
use peltit_mesh::Scene;
use peltit_project::{Area, Slot, Textures, Worn};
use peltit_render::Shading;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind, fold};

use crate::asset::{Ask, Asset, file_name};
use crate::dress::{fault_text, has_place, tidy};
use crate::parameters::{choice, row};
use crate::touch_up::{WHOLE, Wish, one_tile};
use crate::tour::{self, Target};
use crate::uv_card::{chooser, number};

const SIZES: [u32; 6] = [512, 1024, 2048, 4096, 8192, 16384];

pub fn channel_name(channel: Channel, tr: &Localizer) -> String {
    match channel {
        Channel::BaseColor => tr.tr("channel-color"),
        Channel::Metallic => tr.tr("channel-metallic"),
        Channel::Roughness => tr.tr("channel-roughness"),
        Channel::Normal => tr.tr("channel-normal"),
        Channel::Ao => tr.tr("channel-ao"),
        Channel::Height => tr.tr("channel-height"),
        Channel::Emissive => tr.tr("channel-emissive"),
    }
}

fn place_name(on: &Area, tr: &Localizer) -> String {
    match on {
        Area::All => tr.tr("place-all"),
        Area::Island { .. } => tr.tr("place-island"),
        Area::Material { name } => tr.tr_args("place-material", &[("name", name)]),
    }
}

/// A slider with its name before it.
pub fn slider(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>) -> bool {
    // The name stays on the line of its slider.
    let font = egui::TextStyle::Body.resolve(ui.style());
    let ink = controls::palette(ui).text;
    let words = ui.painter().layout_no_wrap(name.to_owned(), font, ink);
    let needed = words.size().x + ui.spacing().slider_width + 80.0;
    if ui.layout().main_wrap() && ui.available_size_before_wrap().x < needed {
        ui.end_row();
    }
    let label = controls::hint(ui, name).id;
    let slider = egui::Slider::new(value, range).max_decimals(2);
    ui.add(slider).labelled_by(label).changed()
}

/// What fills `channel` directly.
pub fn source(graph: &Graph, channel: Channel) -> Option<(u32, &Op)> {
    let from = graph.output(channel)?.inputs.first().copied().flatten()?;
    graph.node(from).map(|n| (n.id, &n.op))
}

/// Fills `channel` by `op`, in place of a plain value or image.
pub fn fill(graph: &mut Graph, channel: Channel, op: Op) {
    let plain = source(graph, channel)
        .filter(|(_, op)| matches!(op, Op::Value { .. } | Op::Color { .. } | Op::Image { .. }))
        .map(|(id, _)| id);
    let uses = |id: u32| {
        graph
            .nodes
            .iter()
            .flat_map(|n| &n.inputs)
            .filter(move |i| **i == Some(id))
    };
    let plain = plain.filter(|id| uses(*id).count() == 1);
    if let Some(node) = plain.and_then(|id| graph.node_mut(id)) {
        node.op = op;
        return;
    }
    let y = Channel::ALL.iter().position(|c| *c == channel).unwrap_or(0) as f32 * 150.0;
    let end = graph.output(channel).map(|n| (n.id, n.at));
    let (end, at) = end.unwrap_or_else(|| {
        let at = [1150.0, y];
        (graph.add(Op::Output { channel }, &[None], at), at)
    });
    let from = graph.add(op, &[], [at[0] - 230.0, at[1]]);
    // Every caller gives what the channel takes.
    let _ = graph.join(Some(from), end, 0);
}

impl Asset {
    /// Puts the image into a channel of the picked material.
    pub fn channel_image(&mut self, channel: Channel, path: PathBuf) {
        let picked = self.dress.picked;
        let kind = match channel.kind() {
            Holds::Color => ImageKind::Color,
            Holds::Normal => ImageKind::NormalGl,
            Holds::Grey => ImageKind::Grey,
        };
        self.change_worn(|layers| {
            if let Some(layer) = layers.get_mut(picked) {
                fill(&mut layer.graph, channel, Op::Image { path, kind });
            }
        });
    }
}

pub fn show(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let card = ui.scope(|ui| body(ui, asset, tr));
    tour::mark(&card.response, Target::MaterialCard);
}

fn body(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    if asset.worn().is_empty() {
        controls::hint(ui, &tr.tr("material-none"));
        return;
    }
    let before = asset.worn().to_vec();
    let mut layers = before.clone();
    if asset.view.shading != Shading::Material {
        let see = Button::new(tr.tr("material-see")).icon(Icon::EYE);
        if ui.add(see).clicked() {
            asset.show(Slot::Low);
            asset.view.shading = Shading::Material;
        }
    } else if let Some(fault) = asset.dress.fault() {
        let p = controls::palette(ui);
        let text = fault_text(fault, &before, tr);
        ui.add(egui::Label::new(egui::RichText::new(text).color(p.danger)).wrap());
    } else if asset.dress.working() {
        row(ui, |ui| {
            ui.spinner();
            controls::hint(ui, &tr.tr("material-working"));
        });
    }
    let scene = asset.model(Slot::Low).map(|m| m.scene.clone());
    list(ui, asset, &mut layers, scene.as_deref(), tr);
    let picked = asset.dress.picked;
    if let Some(layer) = layers.get_mut(picked) {
        ui.separator();
        ui.push_id(("layer", picked), |ui| {
            layer_settings(ui, asset, layer, scene.as_deref(), tr);
        });
    }
    if layers != before {
        layers.iter_mut().for_each(|l| tidy(&mut l.adjust));
        asset.edit_worn(ui, layers);
    }
    ui.separator();
    textures(ui, asset, tr);
}

/// The name of a layer, also of one that has got none yet.
pub fn layer_name(layer: &Worn, tr: &Localizer) -> String {
    match (layer.name.is_empty(), layer.look.ink) {
        (false, _) => layer.name.clone(),
        (true, true) => tr.tr("paint-layer-ink"),
        (true, false) => tr.tr("sample-rust"),
    }
}

fn list(
    ui: &mut Ui,
    asset: &mut Asset,
    layers: &mut Vec<Worn>,
    scene: Option<&Scene>,
    tr: &Localizer,
) {
    let mut remove = None;
    let mut raise = None;
    // The one on top comes first, as it covers the others.
    for i in (0..layers.len()).rev() {
        let on = asset.dress.picked == i;
        let lost = scene.is_some_and(|s| !has_place(&layers[i].on, s));
        let detail = if lost {
            tr.tr("place-lost")
        } else {
            place_name(&layers[i].on, tr)
        };
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let name = layer_name(&layers[i], tr);
                let width = (ui.available_width() - 112.0).max(80.0);
                if controls::entry(ui, &name, &detail, on, width).clicked() {
                    asset.dress.picked = i;
                }
                let hidden = layers[i].hidden;
                let (icon, label) = if hidden {
                    (Icon::EYEOFF, tr.tr("material-unhide"))
                } else {
                    (Icon::EYE, tr.tr("material-hide"))
                };
                if controls::icon_button(ui, icon, &label, false).clicked() {
                    layers[i].hidden = !hidden;
                }
                ui.add_enabled_ui(i + 1 < layers.len(), |ui| {
                    let label = tr.tr("material-raise");
                    if controls::icon_button(ui, Icon::UP, &label, false).clicked() {
                        raise = Some(i);
                    }
                });
                let label = tr.tr("material-remove");
                if controls::icon_button(ui, Icon::TRASH, &label, false).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = raise {
        layers.swap(i, i + 1);
        asset.dress.picked = i + 1;
    }
    if let Some(i) = remove {
        layers.remove(i);
        if asset.dress.picked >= i {
            asset.dress.picked = asset.dress.picked.saturating_sub(1);
        }
    }
}

fn layer_settings(
    ui: &mut Ui,
    asset: &mut Asset,
    layer: &mut Worn,
    scene: Option<&Scene>,
    tr: &Localizer,
) {
    row(ui, |ui| {
        controls::hint(ui, &tr.tr("place-title"));
        let button = ui.add(Button::new(place_name(&layer.on, tr)).icon(Icon::DOWN));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(250.0);
            let named = scene.into_iter().flat_map(|s| &s.materials);
            let named = named.map(|name| Area::Material { name: name.clone() });
            for area in std::iter::once(Area::All).chain(named) {
                let on = area == layer.on;
                if controls::menu_item(ui, &place_name(&area, tr), on).clicked() {
                    layer.on = area;
                }
            }
            controls::hint(ui, &tr.tr("place-island-hint"));
        });
    });
    row(ui, |ui| {
        for (i, name) in [tr.tr("material-times-u"), tr.tr("material-times-v")]
            .iter()
            .enumerate()
        {
            if let Some(n) = number(ui, name, f64::from(layer.times[i]), 1.0..=64.0, 0) {
                layer.times[i] = n.round() as u32;
            }
        }
    });
    row(ui, |ui| {
        for (i, name) in [tr.tr("material-offset-u"), tr.tr("material-offset-v")]
            .iter()
            .enumerate()
        {
            slider(ui, name, &mut layer.offset[i], 0.0..=1.0);
        }
    });
    channels(ui, asset, layer, tr);
    let keep = Button::new(tr.tr("material-keep")).icon(Icon::SPHERE);
    if ui.add(keep).clicked() {
        let draft = peltit_material::Draft::from_graph(&layer.name, &layer.graph);
        asset.dress.keep = Some(draft);
    }
}

/// What each channel of the material holds.
pub fn channels(ui: &mut Ui, asset: &mut Asset, layer: &mut Worn, tr: &Localizer) {
    for channel in Channel::ALL {
        fold(ui, &channel_name(channel, tr), |ui| {
            channel_settings(ui, asset, layer, channel, tr);
        });
    }
}

fn channel_settings(
    ui: &mut Ui,
    asset: &mut Asset,
    layer: &mut Worn,
    channel: Channel,
    tr: &Localizer,
) {
    let now = source(&layer.graph, channel).map(|(_, op)| op.clone());
    let kind = channel.kind();
    row(ui, |ui| {
        let plain = matches!(now, Some(Op::Value { .. } | Op::Color { .. }));
        // A normal has no plain value: without a map the surface is even.
        if kind != Holds::Normal {
            let name = if kind == Holds::Color {
                tr.tr("channel-from-color")
            } else {
                tr.tr("channel-from-value")
            };
            if choice(ui, &name, plain) && !plain {
                let op = if kind == Holds::Color {
                    Op::Color { color: [0.5; 3] }
                } else {
                    Op::Value { value: 0.5 }
                };
                fill(&mut layer.graph, channel, op);
            }
        }
        let image = matches!(now, Some(Op::Image { .. }));
        if choice(ui, &tr.tr("channel-from-image"), image) {
            asset.ask = Some(Ask::ChannelImage(channel));
        }
        if now.is_some() {
            let label = tr.tr("channel-clear");
            if controls::icon_button(ui, Icon::CLOSE, &label, false).clicked()
                && let Some(end) = layer.graph.output(channel).map(|n| n.id)
            {
                layer.graph.remove(end);
            }
        }
    });
    match now {
        None => {
            controls::hint(ui, &tr.tr("channel-empty"));
            return;
        }
        Some(Op::Value { mut value }) => {
            row(ui, |ui| {
                if slider(ui, &tr.tr("channel-value"), &mut value, 0.0..=1.0) {
                    fill(&mut layer.graph, channel, Op::Value { value });
                }
            });
        }
        Some(Op::Color { mut color }) => {
            row(ui, |ui| {
                let label = controls::hint(ui, &tr.tr("channel-value")).id;
                let button = ui.color_edit_button_rgb(&mut color).labelled_by(label);
                if button.changed() {
                    fill(&mut layer.graph, channel, Op::Color { color });
                }
            });
        }
        Some(Op::Image { path, kind }) => {
            controls::hint(ui, &file_name(&path)).on_hover_text(path.display().to_string());
            let button = Button::new(tr.tr("touch-open")).icon(Icon::BRUSH);
            let button = ui.add(button).on_hover_text(tr.tr("touch-open-hint"));
            if button.clicked() {
                asset.touch = Some(Wish::Image(channel));
            }
            if channel == Channel::Normal {
                let mut down = kind == ImageKind::NormalDx;
                if controls::toggle(ui, &mut down, &tr.tr("channel-green-down")).changed() {
                    let kind = if down {
                        ImageKind::NormalDx
                    } else {
                        ImageKind::NormalGl
                    };
                    fill(&mut layer.graph, channel, Op::Image { path, kind });
                }
            }
        }
        Some(_) => {
            controls::hint(ui, &tr.tr("channel-graph"));
        }
    }
    let mut adjust = layer.adjust.get(&channel).copied().unwrap_or_default();
    let old: Adjust = adjust;
    row(ui, |ui| {
        slider(
            ui,
            &tr.tr("channel-strength"),
            &mut adjust.strength,
            0.0..=2.0,
        );
    });
    if kind != Holds::Normal {
        controls::toggle(ui, &mut adjust.invert, &tr.tr("channel-invert"));
    }
    if adjust != old {
        layer.adjust.insert(channel, adjust);
    }
}

/// The textures that are written: their size, and which are packed.
fn textures(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let before = asset.history.now().textures();
    let mut how = before.clone();
    fold(ui, &tr.tr("textures-title"), |ui| {
        row(ui, |ui| {
            let baked = asset.history.now().bake().map(|b| b.size);
            let now = how.size.or(baked).unwrap_or(2048);
            if let Some(size) = chooser(ui, &tr.tr("textures-size"), now, &SIZES) {
                how.size = Some(size);
            }
        });
        controls::toggle(ui, &mut how.flip_y, &tr.tr("textures-directx"));
        controls::hint(ui, &tr.tr("textures-packed"));
        packed(ui, &mut how, tr);
        let button = Button::new(tr.tr("unpack-open")).icon(Icon::SEARCH);
        let any = !how.packed.is_empty() && how == before;
        if ui.add_enabled(any, button).clicked() {
            asset.look_into(ui.ctx());
        }
        let button = Button::new(tr.tr("touch-whole")).icon(Icon::BRUSH);
        let ready = one_tile(asset) && asset.worn().len() < Worn::MOST;
        let button = ui.add_enabled(ready, button);
        let button = button
            .on_hover_text(tr.tr("touch-whole-hint"))
            .on_disabled_hover_text(tr.tr("touch-whole-tiles"));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(220.0);
            for channel in WHOLE {
                if controls::menu_item(ui, &channel_name(channel, tr), false).clicked() {
                    asset.touch = Some(Wish::Whole(channel));
                }
            }
        });
    });
    if how != before {
        asset.history.change(|p| p.set_textures(how));
    }
    let ready = !asset.dress.writing && asset.dress.fault().is_none();
    let write = Button::new(tr.tr("textures-write"))
        .icon(Icon::EXPORT)
        .kind(Kind::Primary);
    let write = ui.add_enabled(ready, write);
    tour::mark(&write, Target::WriteTextures);
    if write.clicked() {
        asset.ask = Some(Ask::Textures);
    }
}

pub fn scheme_hint(scheme: &Scheme, tr: &Localizer) -> String {
    let part = |(letter, fill): (&str, &Fill)| {
        let held = match fill {
            Fill::Map { channel, invert } => {
                let name = channel_name(*channel, tr);
                if *invert {
                    tr.tr_args("textures-inverted", &[("name", &name)])
                } else {
                    name
                }
            }
            Fill::Value { value } => format!("{value:.2}"),
        };
        format!("{letter}: {held}")
    };
    let letters = ["R", "G", "B", "A"].into_iter();
    let parts: Vec<String> = letters.zip(&scheme.channels).map(part).collect();
    parts.join(" · ")
}

fn packed(ui: &mut Ui, how: &mut Textures, tr: &Localizer) {
    let known = Scheme::known();
    for scheme in &known {
        let mut on = how.packed.contains(scheme);
        let toggle = controls::toggle(ui, &mut on, &scheme.name);
        if toggle.on_hover_text(scheme_hint(scheme, tr)).changed() {
            if on {
                how.packed.retain(|s| s.name != scheme.name);
                how.packed.push(scheme.clone());
            } else {
                how.packed.retain(|s| s != scheme);
            }
        }
    }
    let mut remove = None;
    for (i, scheme) in how.packed.iter_mut().enumerate() {
        if known.contains(scheme) {
            continue;
        }
        ui.push_id(("own", i), |ui| {
            row(ui, |ui| {
                ui.label(&scheme.name);
                let label = tr.tr("textures-forget");
                if controls::icon_button(ui, Icon::TRASH, &label, false).clicked() {
                    remove = Some(i);
                }
            });
            row(ui, |ui| {
                for (letter, fill) in ["R", "G", "B", "A"].iter().zip(&mut scheme.channels) {
                    own_fill(ui, letter, fill, tr);
                }
            });
        });
    }
    if let Some(i) = remove {
        how.packed.remove(i);
    }
    let id = ui.scope_id().with("own-name");
    let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    row(ui, |ui| {
        let hint = tr.tr("textures-own-name");
        let edit = egui::TextEdit::singleline(&mut name)
            .hint_text(&hint)
            .desired_width(140.0);
        let edit = ui.add(edit);
        ui.ctx()
            .accesskit_node_builder(edit.id, |n| n.set_label(hint));
        let map = |channel| Fill::Map {
            channel,
            invert: false,
        };
        let own = Scheme {
            name: name.trim().to_owned(),
            channels: vec![
                map(Channel::Ao),
                map(Channel::Roughness),
                map(Channel::Metallic),
                map(Channel::Height),
            ],
        };
        let free = how.packed.iter().chain(&known).all(|s| s.name != own.name);
        let ready = free && own.is_sound() && how.packed.len() < 32;
        let add = Button::new(tr.tr("textures-own-add")).icon(Icon::PLUS);
        if ui.add_enabled(ready, add).clicked() {
            how.packed.push(own);
            name.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(id, name));
}

pub fn fill_name(fill: &Fill, tr: &Localizer) -> String {
    match fill {
        Fill::Map { channel, invert } => {
            let name = channel_name(*channel, tr);
            if *invert {
                tr.tr_args("textures-inverted", &[("name", &name)])
            } else {
                name
            }
        }
        Fill::Value { value } if *value > 0.5 => tr.tr("textures-white"),
        Fill::Value { .. } => tr.tr("textures-black"),
    }
}

/// What one channel of a packing of one's own holds.
fn own_fill(ui: &mut Ui, letter: &str, fill: &mut Fill, tr: &Localizer) {
    let name = |f: &Fill| fill_name(f, tr);
    let button = Button::new(format!("{letter}: {}", name(fill))).icon(Icon::DOWN);
    let button = ui.add(button);
    egui::Popup::menu(&button).show(|ui| {
        ui.set_width(220.0);
        let grey = [
            Channel::Ao,
            Channel::Roughness,
            Channel::Metallic,
            Channel::Height,
        ];
        let maps = grey
            .into_iter()
            .flat_map(|channel| [false, true].map(|invert| Fill::Map { channel, invert }));
        let values = [0.0, 1.0].map(|value| Fill::Value { value });
        for wanted in maps.chain(values) {
            if controls::menu_item(ui, &name(&wanted), wanted == *fill).clicked() {
                *fill = wanted;
            }
        }
    });
}
