// SPDX-License-Identifier: Apache-2.0

//! Maps that are changed in PixelIt and come back when they are saved.
//!
//! PixelIt gets a copy, never a file of the user or of the library. The
//! project reads that copy from then on.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use peltit_graph::{Channel, Graph, ImageKind, Op};
use peltit_project::{Area, Worn};
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};
use peltit_work::dress::{Workshop, channel_end, count, tiles};
use peltit_work::touch::{self, MAPS, Touch};

use crate::PeltItApp;
use crate::asset::{Ask, Asset, file_name};
use crate::journal::Level;
use crate::material_card::{channel_name, fill, source};
use crate::runs::News;

/// How long nothing may be written before a map counts as saved.
const QUIET: Duration = Duration::from_millis(300);

/// The channels whose whole texture can go out: a layer on top may replace
/// them. A normal or a height would be added to what is below.
pub const WHOLE: [Channel; 4] = [
    Channel::BaseColor,
    Channel::Metallic,
    Channel::Roughness,
    Channel::Emissive,
];

/// What the user wants to change in PixelIt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// The image in a channel of the picked material.
    Image(Channel),
    /// What all materials give together; it comes back as a layer.
    Whole(Channel),
}

pub enum Told {
    /// The copy of an image of a layer.
    Copied(u64, usize, PathBuf, Result<PathBuf, String>),
    Painted(u64, Channel, Result<PathBuf, String>),
    Changed(PathBuf, Result<(), String>),
}

#[derive(Default)]
pub struct TouchUp {
    era: u64,
    watched: Vec<(PathBuf, Touch)>,
    /// PixelIt was not found, and what it was for.
    missing: Option<Wish>,
    busy: bool,
    /// What came during a tour, when the project was put aside.
    late: Vec<Told>,
}

/// The image that fills a channel of a layer.
fn image_of(layer: &Worn, channel: Channel) -> Option<PathBuf> {
    match source(&layer.graph, channel) {
        Some((_, Op::Image { path, .. })) => Some(path.clone()),
        _ => None,
    }
}

impl Asset {
    /// Lets the picked layer read `to` where it has read `from`.
    fn swap_image(&mut self, layer: usize, from: &std::path::Path, to: &std::path::Path) -> bool {
        let mut found = false;
        self.change_worn(|layers| {
            let nodes = layers.get_mut(layer).map(|l| &mut l.graph.nodes);
            for node in nodes.into_iter().flatten() {
                if let Op::Image { path, .. } = &mut node.op
                    && path == from
                {
                    to.clone_into(path);
                    found = true;
                }
            }
        });
        found
    }
}

impl PeltItApp {
    pub(crate) fn tend_touch(&mut self, ctx: &egui::Context) {
        if self.stash.is_some() {
            return;
        }
        if self.touch_up.era != self.asset.era {
            self.touch_up = TouchUp {
                era: self.asset.era,
                ..TouchUp::default()
            };
        }
        for told in std::mem::take(&mut self.touch_up.late) {
            self.touch_told(ctx, told);
        }
        if let Some(wish) = self.asset.touch.take()
            && !self.touch_up.busy
        {
            self.touch(ctx, wish);
        }
    }

    fn pixelit(&self) -> Option<PathBuf> {
        peltit_system::find_pixelit(self.settings.pixelit.as_deref())
    }

    fn touch(&mut self, ctx: &egui::Context, wish: Wish) {
        if self.pixelit().is_none() {
            self.touch_up.missing = Some(wish);
            return;
        }
        let Some(maps) = self.project_files().map(|f| f.join(MAPS)) else {
            return;
        };
        let era = self.asset.era;
        match wish {
            Wish::Image(channel) => {
                let picked = self.asset.dress.picked;
                let layer = self.asset.worn().get(picked);
                let Some(from) = layer.and_then(|l| image_of(l, channel)) else {
                    return;
                };
                if touch::is_copy(&from) {
                    self.touch_open(ctx, from);
                    return;
                }
                self.touch_up.busy = true;
                self.runs.aside(ctx, move || {
                    let work = || touch::copy(&from, &maps);
                    let made = std::panic::catch_unwind(work);
                    let made = made.unwrap_or_else(|_| Err("internal error".to_owned()));
                    News::Touch(Told::Copied(era, picked, from, made))
                });
            }
            Wish::Whole(channel) => {
                let Some((order, low, bake)) = self.asset.whole_order() else {
                    return;
                };
                let name = format!("{}_{}", self.asset.maps_name(), channel_end(channel));
                self.touch_up.busy = true;
                self.runs.aside(ctx, move || {
                    let work = || {
                        let mut image = None;
                        count(
                            &order,
                            &low.scene,
                            bake.as_deref().map(|b| &*b.set),
                            &mut Workshop::default(),
                            &|| true,
                            None,
                            &mut |_, maps| {
                                image = maps.get(&channel).map(Arc::clone);
                                Ok(())
                            },
                        )
                        .map_err(|_| "the material could not be computed".to_owned())?;
                        let image = image.ok_or_else(|| "the channel is empty".to_owned())?;
                        let file = touch::place(&maps, &name)?;
                        image.write_png(&file, true).map_err(|e| e.to_string())?;
                        Ok(file)
                    };
                    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                    let made = made.unwrap_or_else(|_| Err("internal error".to_owned()));
                    News::Touch(Told::Painted(era, channel, made))
                });
            }
        }
    }

    pub(crate) fn touch_told(&mut self, ctx: &egui::Context, told: Told) {
        if self.stash.is_some() {
            self.touch_up.late.push(told);
            return;
        }
        match told {
            Told::Copied(era, layer, from, made) => {
                if era != self.asset.era {
                    return;
                }
                self.touch_up.busy = false;
                match made {
                    Ok(to) => {
                        // The layer may have got another image meanwhile.
                        if self.asset.swap_image(layer, &from, &to) {
                            self.touch_open(ctx, to);
                        }
                    }
                    Err(reason) => self.touch_failed(&reason),
                }
            }
            Told::Painted(era, channel, made) => {
                if era != self.asset.era {
                    return;
                }
                self.touch_up.busy = false;
                match made {
                    Ok(file) => {
                        let kind = if matches!(channel, Channel::BaseColor | Channel::Emissive) {
                            ImageKind::Color
                        } else {
                            ImageKind::Grey
                        };
                        let mut graph = Graph::default();
                        let path = file.clone();
                        fill(&mut graph, channel, Op::Image { path, kind });
                        let name = channel_name(channel, &self.tr);
                        let name = self.tr.tr_args("touch-layer", &[("channel", &name)]);
                        let mut at = self.asset.worn().len();
                        self.asset.change_worn(|layers| {
                            layers.push(Worn::new(name, graph, Area::All));
                            at = layers.len() - 1;
                        });
                        self.asset.dress.picked = at;
                        self.touch_open(ctx, file);
                    }
                    Err(reason) => self.touch_failed(&reason),
                }
            }
            Told::Changed(file, result) => {
                if !self.touch_up.watched.iter().any(|w| w.0 == file) {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.asset.dress.files += 1;
                        let args = [("file", file_name(&file))];
                        let args = args.each_ref().map(|(k, v)| (*k, v.as_str()));
                        let text = self.tr.tr_args("touch-changed", &args);
                        self.say(Level::Info, text);
                    }
                    Err(reason) => self.touch_failed(&reason),
                }
            }
        }
    }

    fn touch_failed(&mut self, reason: &str) {
        let text = self.tr.tr_args("touch-failed", &[("reason", reason)]);
        self.say(Level::Error, text);
    }

    /// Watches the copy and shows it in PixelIt.
    fn touch_open(&mut self, ctx: &egui::Context, file: PathBuf) {
        if !self.touch_up.watched.iter().any(|w| w.0 == file) {
            let (send, wake, of) = (self.runs.news.0.clone(), ctx.clone(), file.clone());
            let changed = move |result| {
                let _ = send.send(News::Touch(Told::Changed(of.clone(), result)));
                wake.request_repaint();
            };
            match Touch::start(&file, QUIET, changed) {
                Ok(watch) => self.touch_up.watched.push((file.clone(), watch)),
                Err(reason) => {
                    self.touch_failed(&reason);
                    return;
                }
            }
        }
        // It may have been taken away since it was looked for.
        let opened = self
            .pixelit()
            .map(|p| peltit_system::open_with(&p, &file).map_err(|e| e.to_string()));
        if let Some(Err(reason)) = opened {
            self.touch_failed(&reason);
        }
    }

    /// The user has shown where PixelIt is.
    pub(crate) fn pixelit_picked(&mut self, file: Option<PathBuf>) {
        self.settings.pixelit = file;
        if self.pixelit().is_some() {
            self.asset.touch = self.touch_up.missing.take();
        }
    }

    pub(crate) fn touch_dialog(&mut self, ctx: &egui::Context) {
        if self.touch_up.missing.is_none() {
            return;
        }
        let tr = &self.tr;
        let (mut show, mut close) = (false, false);
        let answer = controls::dialog(
            ctx,
            "pixelit",
            &tr.tr("touch-missing-title"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.add(egui::Label::new(tr.tr("touch-missing")).wrap());
            },
            |ui| {
                let button = Button::new(tr.tr("touch-show")).kind(Kind::Primary);
                show = ui.add(button).clicked();
                close = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if show {
            self.asset.ask = Some(Ask::PixelItTool);
        }
        if close || answer == DialogAnswer::Dismissed {
            self.touch_up.missing = None;
        }
    }
}

/// Whether the model has one tile only: a layer has one image for all.
pub fn one_tile(asset: &Asset) -> bool {
    asset
        .low()
        .is_some_and(|low| matches!(tiles(&low.scene)[..], [0]))
}
