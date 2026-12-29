// SPDX-License-Identifier: Apache-2.0

//! The pages of the window.

use eframe::egui::{self, Ui, vec2};
use peltit_i18n::Language;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_ui_kit::{Icon, Palette, SYSTEM_ACCENT, SYSTEM_THEME, accents, builtin_themes};

use crate::{PeltItApp, tour};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Settings read best in a column, not across a wide screen.
const COLUMN: f32 = 760.0;

/// The bar at the top of a page: its name and its actions.
pub(crate) fn header(ui: &mut Ui, title: &str) {
    header_with(ui, title, |_| {});
}

/// A text with headings and lists.
pub fn markdown(ui: &mut Ui, cache: &mut egui_commonmark::CommonMarkCache, text: &str) {
    ui.scope(|ui| {
        // egui has no bold; what matters is told apart by colour.
        ui.visuals_mut().widgets.active.fg_stroke.color = controls::palette(ui).accent;
        // The number of a list item stands on the line of its text.
        ui.spacing_mut().interact_size.y = ui.text_style_height(&egui::TextStyle::Body);
        egui_commonmark::CommonMarkViewer::new().show(ui, cache, text);
    });
}

/// A header with `actions`, placed from the right.
pub(crate) fn header_with(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    let p = controls::palette(ui);
    egui::Panel::top("page-header")
        .exact_size(56.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(p.surface_raised)
                .inner_margin(egui::Margin::symmetric(20, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                controls::heading(ui, title, 17.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
            });
        });
}

/// The scrolling column of a page.
pub(crate) fn column(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let p = controls::palette(ui);
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.surface))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Frame::new().inner_margin(20).show(ui, |ui| {
                        ui.set_width(ui.available_width().min(COLUMN));
                        ui.spacing_mut().item_spacing.y = 14.0;
                        body(ui);
                    });
                });
        });
}

impl PeltItApp {
    pub(crate) fn asset_page(&mut self, ui: &mut Ui) {
        let title = self.tr.tr("page-asset");
        header_with(ui, &title, |ui| {
            self.export_button(ui);
            self.show_button(ui);
            self.bake_buttons(ui);
            self.layout_menu(ui);
            let open = Button::new(self.tr.tr("model-open")).icon(Icon::IMPORT);
            if ui.add(open).clicked() {
                self.asset.ask = Some(crate::asset::Ask::Models(None));
            }
            self.project_buttons(ui);
        });
        self.panels(ui);
    }

    pub(crate) fn settings_page(&mut self, ui: &mut Ui) {
        header(ui, &self.tr.tr("page-settings"));
        column(ui, |ui| {
            if let Some(peltit_settings::LoadNotice::SetAside(file)) = &self.notice {
                let text = self.tr.tr_args(
                    "settings-set-aside",
                    &[("file", &file.display().to_string())],
                );
                controls::card(ui, &self.tr.tr("settings-set-aside-title"), |ui| {
                    controls::hint(ui, &text);
                });
            }
            if self.fell_back {
                controls::card(ui, &self.tr.tr("settings-fell-back-title"), |ui| {
                    controls::hint(ui, &self.tr.tr("settings-fell-back"));
                });
            }
            let look = ui.scope(|ui| {
                controls::card(ui, &self.tr.tr("settings-look"), |ui| self.look(ui));
            });
            tour::mark(&look.response, tour::Target::Themes);
            controls::card(ui, &self.tr.tr("settings-language"), |ui| {
                self.languages(ui)
            });
            controls::card(ui, &self.tr.tr("settings-comfort"), |ui| self.comfort(ui));
            controls::card(ui, &self.tr.tr("update-title"), |ui| {
                self.update_settings(ui)
            });
        });
    }

    fn update_settings(&mut self, ui: &mut Ui) {
        if self.updater.kind.self_updating() {
            controls::toggle(
                ui,
                &mut self.settings.updates.check,
                &self.tr.tr("settings-update-check"),
            );
        } else {
            controls::hint(ui, &self.tr.tr("update-portable"));
        }
        let button = Button::new(self.tr.tr("settings-update-now")).icon(Icon::LOOP);
        if ui.add_enabled(!self.updater.busy(), button).clicked() {
            self.check_updates(&ui.ctx().clone(), true);
        }
    }

    fn look(&mut self, ui: &mut Ui) {
        let russian = self.tr.language() == Language::Russian;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 12.0);
            // The theme of the system, not the one picked here.
            let dark = ui.input(|i| i.raw.system_theme) != Some(egui::Theme::Light);
            let system = if dark { "dark" } else { "light" };
            let shown = builtin_themes().iter().find(|t| t.id == system);
            let cards = shown
                .map(|t| (SYSTEM_THEME, self.tr.tr("settings-theme-system"), t))
                .into_iter()
                .chain(builtin_themes().iter().map(|t| {
                    let name = if russian { &t.name_ru } else { &t.name_en };
                    (t.id.as_str(), name.clone(), t)
                }));
            for (id, name, theme) in cards {
                if let Some(look) =
                    Palette::resolve_with(theme, &self.settings.accent, self.system.accent)
                    && controls::theme_card(ui, &look, &name, self.settings.theme == id).clicked()
                {
                    self.settings.theme = id.to_owned();
                }
            }
        });
        ui.add_space(4.0);
        controls::hint(ui, &self.tr.tr("settings-accent"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let dark = controls::palette(ui).dark;
            for accent in accents() {
                let name = if russian {
                    &accent.name_ru
                } else {
                    &accent.name_en
                };
                let colour = if dark { &accent.dark } else { &accent.light };
                if let Some(colour) = peltit_ui_kit::parse_hex(colour)
                    && controls::swatch(ui, colour, name, self.settings.accent == accent.id)
                        .clicked()
                {
                    self.settings.accent.clone_from(&accent.id);
                }
            }
            if let Some(colour) = self.system.accent
                && controls::swatch(
                    ui,
                    colour,
                    &self.tr.tr("settings-accent-system"),
                    self.settings.accent == SYSTEM_ACCENT,
                )
                .clicked()
            {
                self.settings.accent = SYSTEM_ACCENT.to_owned();
            }
        });
    }

    fn languages(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let system = self.tr.tr("settings-language-system");
            for (id, name) in [
                ("", system.as_str()),
                ("ru", Language::Russian.native_name()),
                ("en", Language::English.native_name()),
            ] {
                let kind = if self.settings.language == id {
                    Kind::Primary
                } else {
                    Kind::Plain
                };
                if ui.add(Button::new(name).kind(kind)).clicked() {
                    self.settings.language = id.to_owned();
                }
            }
        });
    }

    fn comfort(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            controls::hint(ui, &self.tr.tr("settings-scale"));
            for scale in [75, 100, 125, 150, 175, 200] {
                let kind = if self.settings.ui_scale == scale {
                    Kind::Primary
                } else {
                    Kind::Plain
                };
                if ui
                    .add(Button::new(format!("{scale}%")).kind(kind))
                    .clicked()
                {
                    self.settings.ui_scale = scale;
                }
            }
        });
        controls::toggle(
            ui,
            &mut self.settings.animations,
            &self.tr.tr("settings-animations"),
        );
        controls::toggle(
            ui,
            &mut self.settings.software_render,
            &self.tr.tr("settings-software-render"),
        );
        controls::hint(ui, &self.tr.tr("settings-software-render-hint"));
    }

    pub(crate) fn about_page(&mut self, ui: &mut Ui) {
        header(ui, &self.tr.tr("page-about"));
        column(ui, |ui| {
            controls::card(ui, &self.tr.tr("app-title"), |ui| {
                ui.label(self.tr.tr("about-what"));
                controls::hint(
                    ui,
                    &self
                        .tr
                        .tr_args("about-version", &[("version", env!("CARGO_PKG_VERSION"))]),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(Button::new(self.tr.tr("about-source")).icon(Icon::RECIPE))
                        .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(REPOSITORY));
                    }
                    if let Some(paths) = &self.paths
                        && ui
                            .add(Button::new(self.tr.tr("about-folder")).icon(Icon::FOLDER))
                            .clicked()
                    {
                        // The folder appears with the first saved setting.
                        let _ = std::fs::create_dir_all(&paths.config);
                        peltit_system::open_path(&paths.config);
                    }
                });
            });
            controls::card(ui, &self.tr.tr("about-privacy-title"), |ui| {
                controls::hint(ui, &self.tr.tr("about-privacy"));
            });
        });
    }
}
