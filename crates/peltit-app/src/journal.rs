// SPDX-License-Identifier: Apache-2.0

//! The journal: what the program did and what failed. The page shows this
//! run in the language of the interface; the file keeps the lines in
//! English, without private names, and its end goes into a problem report.

use eframe::egui::{self, Ui};
use peltit_i18n::{Language, Localizer};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};

use crate::{PeltItApp, pages};

/// How many entries the page keeps.
const KEPT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}

/// Something that happened, with the values its text needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started {
        version: String,
        system: String,
    },
    Graphics {
        name: String,
    },
    FellBack,
    SettingsReset {
        file: String,
    },
    Crashed,
    UpdateChecked,
    UpdateFound {
        version: String,
    },
    UpdateFailed {
        reason: String,
    },
    ReportSaved {
        file: String,
    },
    WriteFailed {
        reason: String,
    },
    ProjectOpened {
        file: String,
    },
    ProjectSaved {
        file: String,
    },
    ProjectRecovered {
        file: String,
    },
    ModelOpened {
        file: String,
        triangles: String,
    },
    ModelFailed {
        file: String,
        reason: String,
    },
    ModelWritten {
        file: String,
    },
    Baked {
        good: String,
        seconds: String,
        by: String,
    },
    BakeFailed {
        reason: String,
    },
    MapsWritten {
        count: String,
        folder: String,
    },
    /// A pipeline has done all its assets.
    RunDone {
        count: String,
        seconds: String,
    },
    RunFailed {
        count: String,
        reason: String,
    },
    /// A neural network was downloaded.
    Installed {
        name: String,
    },
    NotInstalled {
        name: String,
        reason: String,
    },
    /// Pictures by a description are on the model, or are not.
    Drawn {
        name: String,
    },
    DrawFailed {
        reason: String,
    },
}

impl Event {
    pub fn level(&self) -> Level {
        match self {
            Event::FellBack | Event::SettingsReset { .. } | Event::UpdateFailed { .. } => {
                Level::Warning
            }
            Event::Crashed
            | Event::WriteFailed { .. }
            | Event::BakeFailed { .. }
            | Event::RunFailed { .. }
            | Event::NotInstalled { .. }
            | Event::DrawFailed { .. }
            | Event::ModelFailed { .. } => Level::Error,
            _ => Level::Info,
        }
    }

    fn text_key(&self) -> &'static str {
        match self {
            Event::Started { .. } => "journal-started",
            Event::Graphics { .. } => "journal-graphics",
            Event::FellBack => "journal-fell-back",
            Event::SettingsReset { .. } => "journal-settings-reset",
            Event::Crashed => "journal-crashed",
            Event::UpdateChecked => "journal-update-checked",
            Event::UpdateFound { .. } => "journal-update-found",
            Event::UpdateFailed { .. } => "journal-update-failed",
            Event::ReportSaved { .. } => "journal-report-saved",
            Event::WriteFailed { .. } => "journal-write-failed",
            Event::ProjectOpened { .. } => "journal-project-opened",
            Event::ProjectSaved { .. } => "journal-project-saved",
            Event::ProjectRecovered { .. } => "journal-project-recovered",
            Event::ModelOpened { .. } => "journal-model-opened",
            Event::ModelFailed { .. } => "journal-model-failed",
            Event::ModelWritten { .. } => "journal-model-written",
            Event::Baked { .. } => "journal-baked",
            Event::BakeFailed { .. } => "journal-bake-failed",
            Event::MapsWritten { .. } => "journal-maps-written",
            Event::RunDone { .. } => "journal-run-done",
            Event::RunFailed { .. } => "journal-run-failed",
            Event::Installed { .. } => "journal-installed",
            Event::NotInstalled { .. } => "journal-not-installed",
            Event::Drawn { .. } => "journal-drawn",
            Event::DrawFailed { .. } => "journal-draw-failed",
        }
    }

    pub fn text(&self, tr: &Localizer) -> String {
        let args: Vec<(&str, &str)> = match self {
            Event::Started { version, system } => vec![("version", version), ("system", system)],
            Event::Graphics { name } => vec![("name", name)],
            Event::SettingsReset { file }
            | Event::ReportSaved { file }
            | Event::ProjectOpened { file }
            | Event::ModelWritten { file }
            | Event::ProjectSaved { file }
            | Event::ProjectRecovered { file } => vec![("file", file)],
            Event::ModelOpened { file, triangles } => {
                vec![("file", file), ("count", triangles)]
            }
            Event::ModelFailed { file, reason } => vec![("file", file), ("reason", reason)],
            Event::UpdateFound { version } => vec![("version", version)],
            Event::Baked { good, seconds, by } => {
                vec![("good", good), ("seconds", seconds), ("by", by)]
            }
            Event::MapsWritten { count, folder } => vec![("count", count), ("folder", folder)],
            Event::RunDone { count, seconds } => vec![("count", count), ("seconds", seconds)],
            Event::RunFailed { count, reason } => vec![("count", count), ("reason", reason)],
            Event::Installed { name } | Event::Drawn { name } => vec![("name", name)],
            Event::NotInstalled { name, reason } => vec![("name", name), ("reason", reason)],
            Event::UpdateFailed { reason }
            | Event::BakeFailed { reason }
            | Event::DrawFailed { reason }
            | Event::WriteFailed { reason } => {
                vec![("reason", reason)]
            }
            Event::FellBack | Event::Crashed | Event::UpdateChecked => vec![],
        };
        tr.tr_args(self.text_key(), &args)
    }
}

/// One line of the journal.
pub struct Entry {
    pub time: jiff::ZonedDateTime,
    pub event: Event,
}

impl Entry {
    /// The line for the file, before private names are taken out.
    pub fn line(&self, english: &Localizer) -> String {
        let level = match self.event.level() {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        };
        let time = self.time.strftime("%Y-%m-%dT%H:%M:%S%:z");
        let text = self.event.text(english).replace('\n', " ");
        format!("{time} {level} {text}\n")
    }
}

impl PeltItApp {
    /// Writes `event` down.
    pub(crate) fn note(&mut self, event: Event) {
        let entry = Entry {
            time: jiff::ZonedDateTime::now(),
            event,
        };
        if let Some(saver) = &self.saver {
            let line = entry.line(&Localizer::new(Language::English));
            saver.journal(self.redactor.redact(&line));
        }
        if self.journal.len() == KEPT {
            self.journal.remove(0);
        }
        self.journal.push(entry);
    }

    pub(crate) fn journal_page(&mut self, ui: &mut Ui) {
        let mut report = false;
        pages::header_with(ui, &self.tr.tr("page-journal"), |ui| {
            let button = Button::new(self.tr.tr("report-title")).icon(Icon::WARN);
            report = ui.add(button).clicked();
            if let Some(paths) = &self.paths
                && ui
                    .add(
                        Button::new(self.tr.tr("journal-folder"))
                            .icon(Icon::FOLDER)
                            .kind(Kind::Ghost),
                    )
                    .clicked()
                && let Some(folder) = paths.journal_file().parent()
            {
                let _ = std::fs::create_dir_all(folder);
                peltit_system::open_path(folder);
            }
        });
        pages::column(ui, |ui| {
            controls::card(ui, &self.tr.tr("journal-this-run"), |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                for entry in self.journal.iter().rev() {
                    self.journal_line(ui, entry);
                }
            });
        });
        if report {
            self.open_report();
        }
    }

    fn journal_line(&self, ui: &mut Ui, entry: &Entry) {
        let p = controls::palette(ui);
        let (icon, tone) = match entry.event.level() {
            Level::Info => (Icon::INFO, p.text_muted),
            Level::Warning => (Icon::WARN, p.warning),
            Level::Error => (Icon::WARN, p.danger),
        };
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
            icon.paint(ui.painter(), rect, tone);
            let time = entry.time.strftime("%H:%M:%S").to_string();
            ui.label(egui::RichText::new(time).monospace().color(p.text_muted));
            ui.add(egui::Label::new(entry.event.text(&self.tr)).wrap());
        });
    }
}
