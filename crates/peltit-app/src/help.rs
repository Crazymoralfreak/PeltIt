// SPDX-License-Identifier: Apache-2.0

//! The help page: articles with a search, and the way into the tours.

use eframe::egui::{self, Ui};
use peltit_help::Lang;
use peltit_i18n::Language;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};

use crate::tour::Course;
use crate::{Page, PeltItApp, pages};

/// The article for `page`, for F1.
pub fn article_for(page: Page) -> &'static str {
    match page {
        Page::Asset => "models",
        Page::Pipeline | Page::Batch | Page::Recipes => "pipeline",
        Page::Ai => "networks",
        Page::Assistant => "assistant",
        Page::Journal => "problems",
        Page::Settings => "settings",
        Page::About => "updates",
        _ => peltit_help::DEFAULT,
    }
}

impl PeltItApp {
    pub(crate) fn help_page(&mut self, ui: &mut Ui) {
        let mut tour = None;
        pages::header_with(ui, &self.tr.tr("page-help"), |ui| {
            let button = Button::new(self.tr.tr("tour-start"))
                .icon(Icon::PLAY)
                .kind(Kind::Primary);
            if ui.add(button).clicked() {
                tour = Some(Course::Window);
            }
            let button = Button::new(self.tr.tr("tour-start-import")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Import);
            }
            let button = Button::new(self.tr.tr("tour-start-uv")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Uv);
            }
            let button = Button::new(self.tr.tr("tour-start-bake")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Bake);
            }
            let button = Button::new(self.tr.tr("tour-start-material")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Material);
            }
            let button = Button::new(self.tr.tr("tour-start-paint")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Paint);
            }
            let button = Button::new(self.tr.tr("tour-start-export")).icon(Icon::PLAY);
            if ui.add(button).clicked() {
                tour = Some(Course::Export);
            }
            let button = Button::new(self.tr.tr("tour-start-pipeline")).icon(Icon::PLAY);
            // It runs a pipeline of its own.
            if ui.add_enabled(!self.runs.busy(), button).clicked() {
                tour = Some(Course::Pipeline);
            }
            let button = Button::new(self.tr.tr("tour-start-assistant")).icon(Icon::PLAY);
            if ui.add_enabled(!self.assistant.busy(), button).clicked() {
                tour = Some(Course::Assistant);
            }
        });
        let lang = match self.tr.language() {
            Language::Russian => Lang::Ru,
            Language::English => Lang::En,
        };
        let p = controls::palette(ui);
        egui::Panel::left("help-articles")
            .resizable(false)
            .exact_size(240.0)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(16))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let label = ui.label(self.tr.tr("help-search")).id;
                ui.add(
                    egui::TextEdit::singleline(&mut self.help_query).desired_width(f32::INFINITY),
                )
                .labelled_by(label);
                ui.add_space(8.0);
                let found = peltit_help::search(&self.help_query, lang);
                if found.is_empty() {
                    controls::hint(ui, &self.tr.tr("help-nothing-found"));
                }
                for article in found {
                    let on = self.help_article == article.id;
                    if controls::nav_item(ui, Icon::RECIPE, article.title(lang), on).clicked() {
                        self.help_article = article.id;
                    }
                }
            });
        pages::column(ui, |ui| {
            let text = peltit_help::find(self.help_article).map_or("", |a| a.text(lang));
            pages::markdown(ui, &mut self.help_cache, text);
        });
        if let Some(course) = tour {
            self.start_tour(course);
        }
    }
}
