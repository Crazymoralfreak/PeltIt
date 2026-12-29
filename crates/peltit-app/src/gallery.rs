// SPDX-License-Identifier: Apache-2.0

//! Every control in every state on one page, for developers. The pictures
//! the interface is compared with are taken from it.

use eframe::egui::{self, Ui, vec2};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::{PeltItApp, pages};

#[derive(Default)]
pub struct Gallery {
    pub dialog: bool,
    toggled: bool,
    picked: usize,
}

impl PeltItApp {
    pub(crate) fn gallery_page(&mut self, ui: &mut Ui) {
        pages::header(ui, &self.tr.tr("page-gallery"));
        let tr = &self.tr;
        let state = &mut self.gallery;
        pages::column(ui, |ui| {
            controls::card(ui, &tr.tr("gallery-buttons"), |ui| {
                for enabled in [true, false] {
                    ui.add_enabled_ui(enabled, |ui| {
                        ui.horizontal(|ui| {
                            for (kind, icon, key) in [
                                (Kind::Primary, Icon::CHECK, tr.tr("gallery-primary")),
                                (Kind::Plain, Icon::FOLDER, tr.tr("gallery-plain")),
                                (Kind::Danger, Icon::TRASH, tr.tr("gallery-danger")),
                                (Kind::Ghost, Icon::COMPARE, tr.tr("gallery-ghost")),
                                (Kind::Link, Icon::EXPORT, tr.tr("gallery-link")),
                            ] {
                                let button = Button::new(key).icon(icon).kind(kind);
                                state.dialog |= ui.add(button).clicked();
                            }
                        });
                    });
                }
                controls::toggle(ui, &mut state.toggled, &tr.tr("gallery-switch"));
                let p = controls::palette(ui);
                ui.horizontal(|ui| {
                    for (tone, text) in [
                        (p.accent, tr.tr("gallery-tone-accent")),
                        (p.success, tr.tr("gallery-tone-success")),
                        (p.warning, tr.tr("gallery-tone-warning")),
                        (p.danger, tr.tr("gallery-tone-danger")),
                    ] {
                        controls::badge(ui, &text, tone);
                    }
                });
            });
            controls::card(ui, &tr.tr("gallery-icons"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, icon) in Icon::ALL.iter().enumerate() {
                        if controls::icon_button(ui, *icon, icon.name, state.picked == i).clicked()
                        {
                            state.picked = i;
                        }
                    }
                });
            });
        });
        if state.dialog {
            let mut close = false;
            let answer = controls::dialog(
                ui.ctx(),
                "gallery-dialog",
                &tr.tr("gallery-dialog-title"),
                &tr.tr("dialog-close"),
                controls::DIALOG,
                |ui: &mut egui::Ui| {
                    ui.label(tr.tr("gallery-dialog-text"));
                },
                |ui| {
                    let danger = Button::new(tr.tr("gallery-danger")).kind(Kind::Danger);
                    close |= ui.add(danger).clicked();
                    close |= ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
                },
            );
            state.dialog = !close && answer == DialogAnswer::Open;
        }
    }
}
