// SPDX-License-Identifier: Apache-2.0

//! "Report a problem" and the notes a crash leaves. Nothing is ever sent:
//! the user sees every file of the archive, with folder and user names,
//! keys and e-mail addresses taken out, and saves it (PRIVACY.md).

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;
use peltit_redact::Redactor;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::{PeltItApp, language_of, updates};

/// Where new issues are filed; no data goes into the address.
const ISSUES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

/// How much of the journal file a report takes, in lines.
const JOURNAL_LINES: usize = 200;

/// Makes a panic leave a note in `dir` before the program ends. The note is
/// clean of private names when written, as the user may share the file.
pub fn install_crash_hook(dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let text = format!(
            "PeltIt {} ({} {})\n{info}\n\n{backtrace}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        let text = Redactor::for_current_user().redact(&text);
        if fs::create_dir_all(&dir).is_ok() {
            let _ = fs::write(dir.join(format!("crash-{}.txt", updates::now())), text);
        }
        previous(info);
    }));
}

/// The newest crash note, with its time.
pub fn latest_crash(dir: &Path) -> Option<(u64, String)> {
    let (time, path) = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let time = name.strip_prefix("crash-")?.strip_suffix(".txt")?;
            Some((time.parse().ok()?, e.path()))
        })
        .max_by_key(|(time, _)| *time)?;
    Some((time, fs::read_to_string(path).ok()?))
}

/// The dialog: what the user writes and the files that go with it.
pub struct Report {
    story: String,
    files: Vec<(String, String)>,
    /// The file shown.
    shown: usize,
    copied: bool,
}

impl Report {
    /// The files of the archive, the user's words first.
    pub fn archive(&self, redactor: &Redactor) -> Vec<(String, String)> {
        let mut files = self.files.clone();
        if let Some((_, text)) = files.first_mut() {
            *text = format!("## What happened\n\n{}\n\n{text}", self.story.trim());
        }
        for (_, text) in &mut files {
            *text = redactor.redact(text);
        }
        files
    }
}

impl PeltItApp {
    pub(crate) fn open_report(&mut self) {
        let facts = format!(
            "## PeltIt\n\n- Version: {}\n- System: {} {}\n- Installed as: {:?}\n- Graphics: {}\n\
             - Software rendering: {}\n- Interface: {:?}, theme {}, {}%\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.updater.kind,
            self.graphics.as_deref().unwrap_or("unknown"),
            self.settings.software_render || self.fell_back,
            language_of(&self.settings),
            self.settings.theme,
            self.settings.ui_scale,
        );
        let mut files = vec![("report.md".to_owned(), facts)];
        if let Some(paths) = &self.paths {
            if let Ok(text) = fs::read_to_string(paths.journal_file()) {
                let skip = text.lines().count().saturating_sub(JOURNAL_LINES);
                let tail: Vec<&str> = text.lines().skip(skip).collect();
                files.push(("journal.log".to_owned(), tail.join("\n")));
            }
            if let Some((_, crash)) = latest_crash(&paths.crash_dir()) {
                files.push(("crash.txt".to_owned(), crash));
            }
        }
        for (_, text) in &mut files {
            *text = self.redactor.redact(text);
        }
        self.report = Some(Report {
            story: String::new(),
            files,
            shown: 0,
            copied: false,
        });
    }

    pub(crate) fn report_dialog(&mut self, ctx: &egui::Context) {
        let Some(report) = &mut self.report else {
            return;
        };
        let tr = &self.tr;
        let (mut save, mut copy) = (false, false);
        let state = std::cell::RefCell::new(report);
        let answer = controls::dialog(
            ctx,
            "report-dialog",
            &tr.tr("report-title"),
            &tr.tr("dialog-close"),
            640.0,
            |ui| {
                let mut report = state.borrow_mut();
                controls::hint(ui, &tr.tr("report-intro"));
                let label = ui.label(tr.tr("report-story")).id;
                ui.add(
                    egui::TextEdit::multiline(&mut report.story)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label);
                ui.label(tr.tr("report-contents"));
                ui.horizontal(|ui| {
                    for i in 0..report.files.len() {
                        let kind = if report.shown == i {
                            Kind::Primary
                        } else {
                            Kind::Plain
                        };
                        let name = report.files[i].0.clone();
                        if ui.add(Button::new(name).kind(kind)).clicked() {
                            report.shown = i;
                        }
                    }
                });
                let p = controls::palette(ui);
                egui::Frame::new()
                    .fill(p.surface_sunken)
                    .corner_radius(peltit_ui_kit::RADIUS)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        egui::ScrollArea::both()
                            .id_salt("report-file")
                            .max_height(180.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if let Some((_, text)) = report.files.get(report.shown) {
                                    let text = egui::RichText::new(text).monospace().size(12.0);
                                    ui.add(egui::Label::new(text).extend());
                                }
                            });
                    });
                if report.copied {
                    controls::hint(ui, &tr.tr("report-copied"));
                }
            },
            |ui| {
                let button = Button::new(tr.tr("report-save"))
                    .icon(Icon::DOWNLOAD)
                    .kind(Kind::Primary);
                save = ui.add(button).clicked();
                copy = ui.add(Button::new(tr.tr("report-copy"))).clicked();
                let issues = Button::new(tr.tr("report-open-issues")).kind(Kind::Link);
                if ui.add(issues).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(ISSUES_URL));
                }
            },
        );
        let report = state.into_inner();
        if copy {
            let files = report.archive(&self.redactor);
            let text: Vec<String> = files
                .iter()
                .map(|(name, text)| format!("### {name}\n\n{text}\n"))
                .collect();
            ctx.copy_text(text.join("\n"));
            report.copied = true;
        }
        if save && let (Some(saver), Some(paths)) = (&self.saver, &self.paths) {
            let name = format!("PeltIt-report-{}.zip", updates::now());
            saver.report(
                paths.reports_dir().join(name),
                report.archive(&self.redactor),
            );
        }
        if save || answer == DialogAnswer::Dismissed {
            self.report = None;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_holds_no_private_names() {
        let redactor = Redactor::new(Some(r"C:\Users\Ann".into()), Some("Ann".into()));
        let report = Report {
            story: r"I opened C:\Users\Ann\gun.fbx".into(),
            files: vec![
                ("report.md".into(), "facts".into()),
                (
                    "journal.log".into(),
                    r"C:\Users\Ann\a key=sk-ant-0123456789abcdefghij".into(),
                ),
            ],
            shown: 0,
            copied: false,
        };
        let files = report.archive(&redactor);
        assert!(files[0].1.contains(r"~\gun.fbx"), "{}", files[0].1);
        for (name, text) in files {
            assert!(!text.contains("Ann") && !text.contains("sk-ant"), "{name}");
        }
    }

    #[test]
    fn the_newest_crash_is_found() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("crash-10.txt"), "old").unwrap();
        fs::write(dir.path().join("crash-20.txt"), "new").unwrap();
        fs::write(dir.path().join("notes.txt"), "other").unwrap();
        assert_eq!(latest_crash(dir.path()), Some((20, "new".into())));
        assert_eq!(latest_crash(&dir.path().join("none")), None);
    }
}
