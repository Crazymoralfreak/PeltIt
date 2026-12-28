// SPDX-License-Identifier: Apache-2.0

//! The look into a packed image before it is written: what an engine sees in
//! each channel, and whether that is the map it came from.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, TextureHandle, Ui};
use peltit_graph::Maps;
use peltit_i18n::Localizer;
use peltit_material::{Fill, Scheme};
use peltit_texture::{Image, pack};
use peltit_ui_kit::controls::{self, Button, DialogAnswer};

use crate::PeltItApp;
use crate::dress::{Fault, fault_text};
use crate::material_card::fill_name;

/// The side that is counted, and that of the pictures.
pub const SIDE: u32 = 512;
const PICTURE: u32 = 220;

/// One channel taken out of the packed image again.
pub struct Held {
    fill: Fill,
    picture: Drawn,
    same: bool,
}

pub struct Unpacked {
    name: String,
    whole: Drawn,
    held: Vec<Held>,
}

pub struct Drawn {
    size: [usize; 2],
    pixels: Vec<u8>,
    texture: Option<TextureHandle>,
}

type Answer = Arc<Mutex<Option<Result<Vec<Unpacked>, Fault>>>>;

/// The dialog, open from the press of the button on.
pub struct Unpack(pub Answer);

impl Drawn {
    fn new(image: &Image) -> Self {
        let (width, height, mut pixels) = image.preview(PICTURE);
        // Alpha is shown as a channel of its own.
        pixels.chunks_mut(4).for_each(|p| p[3] = 255);
        Self {
            size: [width as usize, height as usize],
            pixels,
            texture: None,
        }
    }

    fn show(&mut self, ui: &mut Ui, side: f32) {
        let texture = self.texture.get_or_insert_with(|| {
            let image = egui::ColorImage::from_rgba_unmultiplied(self.size, &self.pixels);
            let options = egui::TextureOptions::LINEAR;
            ui.ctx().load_texture("unpacked", image, options)
        });
        let image = egui::Image::new((texture.id(), egui::Vec2::splat(side)));
        let rect = ui.add(image.corner_radius(peltit_ui_kit::RADIUS)).rect;
        // White stands out from a white window.
        let line = egui::Stroke::new(1.0, controls::palette(ui).border);
        let inside = egui::StrokeKind::Inside;
        ui.painter()
            .rect_stroke(rect, peltit_ui_kit::RADIUS, line, inside);
    }
}

/// Whether a channel holds what its map does, but for the rounding to the
/// 8 bits of the file.
fn same(held: &Image, fill: &Fill, maps: &Maps) -> bool {
    let value = |x: u16| f32::from(x) / 65535.0;
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0 / 255.0;
    match fill {
        Fill::Value { value: wanted } => held.data.iter().all(|x| near(value(*x), *wanted)),
        Fill::Map { channel, invert } => {
            let Some(map) = maps.get(channel) else {
                return held.data.iter().all(|x| *x == 0);
            };
            let n = usize::from(map.channels);
            // Colours are packed by their brightness, which is not compared.
            if n != 1 {
                return true;
            }
            let pairs = held.data.iter().zip(&map.data);
            held.data.len() == map.data.len()
                && pairs.into_iter().all(|(a, b)| {
                    let b = value(*b);
                    near(value(*a), if *invert { 1.0 - b } else { b })
                })
        }
    }
}

/// Packs the maps as they are written, and takes them apart again.
pub fn unpacked(schemes: &[Scheme], maps: &Maps) -> Result<Vec<UnpackedParts>, Fault> {
    let one = |scheme: &Scheme| {
        let mut whole = scheme.pack(maps).map_err(|_| Fault::Internal)?;
        // The file has 8 bits.
        for x in &mut whole.data {
            *x = ((u32::from(*x) + 128) / 257 * 257) as u16;
        }
        let held = scheme.channels.iter().enumerate();
        let held = held.map(|(i, fill)| {
            let image = pack::channel(&whole, i as u8);
            let same = same(&image, fill, maps);
            (*fill, image, same)
        });
        Ok(UnpackedParts {
            name: scheme.name.clone(),
            held: held.collect(),
            whole,
        })
    };
    schemes.iter().map(one).collect()
}

pub struct UnpackedParts {
    pub name: String,
    pub whole: Image,
    pub held: Vec<(Fill, Image, bool)>,
}

/// Fills the answer of a dialog.
pub fn answer(to: &Answer, parts: Result<Vec<UnpackedParts>, Fault>) {
    let parts = parts.map(|all| {
        let one = |p: UnpackedParts| Unpacked {
            name: p.name,
            whole: Drawn::new(&p.whole),
            held: p
                .held
                .into_iter()
                .map(|(fill, image, same)| Held {
                    fill,
                    picture: Drawn::new(&image),
                    same,
                })
                .collect(),
        };
        all.into_iter().map(one).collect()
    });
    *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(parts);
}

fn body(ui: &mut Ui, all: &mut [Unpacked], tr: &Localizer) {
    let p = controls::palette(ui);
    controls::hint(ui, &tr.tr("unpack-text"));
    for one in all {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.strong(&one.name);
            if one.held.iter().all(|h| h.same) {
                controls::badge(ui, &tr.tr("unpack-same"), p.success);
            } else {
                controls::badge(ui, &tr.tr("unpack-differs"), p.danger);
            }
        });
        ui.horizontal(|ui| {
            let letters = ["R", "G", "B", "A"];
            ui.vertical(|ui| {
                one.whole.show(ui, 112.0);
                controls::hint(ui, &tr.tr("unpack-whole"));
            });
            for (letter, held) in letters.iter().zip(&mut one.held) {
                ui.vertical(|ui| {
                    ui.set_width(112.0);
                    let name = format!("{letter}: {}", fill_name(&held.fill, tr));
                    held.picture.show(ui, 112.0);
                    controls::hint(ui, &name);
                });
            }
        });
    }
}

impl PeltItApp {
    pub(crate) fn unpack_dialog(&mut self, ctx: &egui::Context) {
        let Some(open) = &self.asset.dress.unpack else {
            return;
        };
        let tr = &self.tr;
        let layers = self.asset.worn();
        let mut close = false;
        let mut all = open.0.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = controls::dialog(
            ctx,
            "unpack",
            &tr.tr("unpack-title"),
            &tr.tr("dialog-close"),
            660.0,
            |ui| match &mut *all {
                None => {
                    ui.spinner();
                }
                Some(Ok(all)) => body(ui, all, tr),
                Some(Err(fault)) => {
                    let p = controls::palette(ui);
                    let text = fault_text(fault, layers, tr);
                    ui.colored_label(p.danger, text);
                }
            },
            |ui| close = ui.add(Button::new(tr.tr("dialog-close"))).clicked(),
        );
        drop(all);
        if close || answer != DialogAnswer::Open {
            self.asset.dress.unpack = None;
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used)]
impl Unpack {
    pub fn is_ready(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used)]
mod tests {
    use super::*;
    use peltit_graph::Channel;

    #[test]
    fn what_was_packed_is_taken_out_again() {
        let grey = |from: u32| {
            let mut image = Image::new(16, 16, 1);
            for (i, x) in image.data.iter_mut().enumerate() {
                *x = ((i as u32 * 251 + from) % 65536) as u16;
            }
            Arc::new(image)
        };
        let maps: Maps = [
            (Channel::Ao, grey(0)),
            (Channel::Roughness, grey(9000)),
            (Channel::Metallic, grey(30000)),
        ]
        .into_iter()
        .collect();
        for one in unpacked(&Scheme::known(), &maps).unwrap() {
            assert!(one.held.iter().all(|h| h.2), "{}", one.name);
        }
        // A channel with the wrong map is seen.
        let wrong = Fill::Map {
            channel: Channel::Metallic,
            invert: false,
        };
        assert!(!same(&maps[&Channel::Ao], &wrong, &maps));
    }
}
