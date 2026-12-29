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
            let button = Button::new(self.tr.tr("tour-start-first"))
                .icon(Icon::PLAY)
                .kind(Kind::Primary);
            if ui.add(button).clicked() {
                tour = Some(Course::First);
            }
            let button = Button::new(self.tr.tr("tours")).icon(Icon::DOWN);
            let button = ui.add(button);
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(300.0);
                for (course, name) in [
                    (Course::First, self.tr.tr("tour-start-first")),
                    (Course::Window, self.tr.tr("tour-start")),
                    (Course::Import, self.tr.tr("tour-start-import")),
                    (Course::Uv, self.tr.tr("tour-start-uv")),
                    (Course::Bake, self.tr.tr("tour-start-bake")),
                    (Course::Material, self.tr.tr("tour-start-material")),
                    (Course::Paint, self.tr.tr("tour-start-paint")),
                    (Course::Export, self.tr.tr("tour-start-export")),
                    (Course::Pipeline, self.tr.tr("tour-start-pipeline")),
                    (Course::Assistant, self.tr.tr("tour-start-assistant")),
                ] {
                    // Some run what only one can run at a time.
                    let free = match course {
                        Course::Pipeline => !self.runs.busy(),
                        Course::Assistant => !self.assistant.busy(),
                        _ => true,
                    };
                    let passed = self.settings.tours.get(course.id());
                    let passed = passed.is_some_and(|t| t.passed);
                    ui.add_enabled_ui(free, |ui| {
                        if controls::menu_item(ui, &name, passed).clicked() {
                            tour = Some(course);
                        }
                    });
                }
            });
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
