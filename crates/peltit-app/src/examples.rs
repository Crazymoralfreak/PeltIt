// SPDX-License-Identifier: Apache-2.0

//! Ready assets to look at and to learn on. They are made on this computer
//! the first time they are opened.

use eframe::egui::{self, Sense, Ui, Vec2, vec2};
use peltit_examples::Example;
use peltit_i18n::Localizer;
use peltit_project::{History, Project};
use peltit_ui_kit::controls;

use crate::PeltItApp;
use crate::asset::Asset;
use crate::journal::Level;
use crate::runs::News;
use crate::tour::{self, Course, Target};

const PICTURE: f32 = 112.0;

fn name_key(example: Example) -> &'static str {
    match example {
        Example::Crate => "example-crate",
        Example::Shield => "example-shield",
        Example::Lantern => "example-lantern",
    }
}

fn picture(ctx: &egui::Context, example: Example) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("example", example.id()));
    if let Some(known) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(known);
    }
    let bytes: &[u8] = match example {
        Example::Crate => include_bytes!("../assets/example_crate.png"),
        Example::Shield => include_bytes!("../assets/example_shield.png"),
        Example::Lantern => include_bytes!("../assets/example_lantern.png"),
    };
    let icon = eframe::icon_data::from_png_bytes(bytes).ok()?;
    let size = [icon.width as usize, icon.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    let look = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    let texture = ctx.load_texture(example.id(), image, look);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

/// The examples as pictures in a row; a click opens one.
pub fn cards(ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
    let gap = 12.0;
    let whole = 3.0 * (PICTURE + 12.0) + 2.0 * gap;
    if ui.available_width() < whole + 8.0 {
        return;
    }
    ui.vertical_centered(|ui| controls::hint(ui, &tr.tr("examples-title")));
    ui.horizontal(|ui| {
        ui.add_space((ui.available_width() - whole) / 2.0);
        ui.spacing_mut().item_spacing.x = gap;
        for example in Example::ALL {
            let name = tr.tr(name_key(example));
            let busy = asset.example.is_some();
            let size = vec2(PICTURE + 12.0, PICTURE + 36.0);
            let (rect, card) = ui.allocate_exact_size(size, Sense::click());
            card.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::Button, !busy, &name)
            });
            if example == Example::Shield {
                tour::mark(&card, Target::Example);
            }
            let p = controls::palette(ui);
            let line = if card.has_focus() || card.hovered() {
                p.accent
            } else {
                p.divider()
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                peltit_ui_kit::CARD_RADIUS,
                if card.hovered() {
                    p.control_over()
                } else {
                    p.surface_raised
                },
                egui::Stroke::new(1.0, line),
                egui::StrokeKind::Inside,
            );
            let at = egui::Rect::from_min_size(rect.min + Vec2::splat(6.0), Vec2::splat(PICTURE));
            if let Some(picture) = picture(ui.ctx(), example) {
                let round = peltit_ui_kit::RADIUS;
                egui::Image::new(&picture)
                    .corner_radius(round)
                    .paint_at(ui, at);
            }
            if asset.example == Some(example) {
                let middle = egui::Rect::from_center_size(at.center(), Vec2::splat(28.0));
                egui::Spinner::new().paint_at(ui, middle);
            }
            ui.painter().text(
                egui::pos2(rect.center().x, rect.bottom() - 15.0),
                egui::Align2::CENTER_CENTER,
                &name,
                egui::FontId::proportional(13.0),
                p.text,
            );
            let card = card.on_hover_cursor(egui::CursorIcon::PointingHand);
            if card.on_hover_text(tr.tr("examples-hint")).clicked() && !busy {
                asset.example = Some(example);
                asset.example_asked = true;
            }
        }
    });
}

impl PeltItApp {
    /// Runs in every frame: makes the files of an example once it was asked
    /// for.
    pub(crate) fn tend_examples(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.asset.example_asked) {
            return;
        }
        let Some(example) = self.asset.example else {
            return;
        };
        let Some(folder) = self.paths.as_ref().map(|p| p.examples_dir()) else {
            self.asset.example = None;
            return;
        };
        self.runs.aside(ctx, move || {
            let make = || example.make(&folder).map_err(|e| e.to_string());
            let made = std::panic::catch_unwind(make);
            News::Example(
                example,
                made.unwrap_or_else(|_| Err("internal error".to_owned())),
            )
        });
    }

    pub(crate) fn example_told(
        &mut self,
        ctx: &egui::Context,
        example: Example,
        made: Result<(), String>,
    ) {
        // Another project may have come in the meantime.
        if self.asset.example != Some(example) {
            return;
        }
        self.asset.example = None;
        if !self.asset.history.now().is_empty() {
            return;
        }
        if let Err(reason) = made {
            let text = self.tr.tr_args("example-failed", &[("reason", &reason)]);
            self.say(Level::Error, text);
            return;
        }
        let Some(folder) = self.paths.as_ref().map(|p| p.examples_dir()) else {
            return;
        };
        let project = if self
            .tour
            .as_ref()
            .is_some_and(|t| t.course == Course::First)
        {
            // The user makes the rest; not in the finest size.
            let mut project = example.models(&folder);
            project.set_bake(Some(peltit_bake::Settings {
                size: 1024,
                padding: 8,
                ..example.bake()
            }));
            project
        } else {
            self.whole_example(example, &folder)
        };
        self.asset.replace(ctx, History::opened(project), None);
    }

    fn whole_example(&self, example: Example, folder: &std::path::Path) -> Project {
        let name = |which| self.tr.tr(crate::shelf::builtin_key(which));
        example.project(folder, &name)
    }
}
