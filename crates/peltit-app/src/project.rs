// SPDX-License-Identifier: Apache-2.0

//! The project in the window: opening, saving, the steps back and forth,
//! and the copy that survives a crash.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, Ui};
use peltit_project::{EXTENSION, Error, History, Loaded};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::asset::{News, file_name};
use crate::journal::{Event, Level};
use crate::{Page, PeltItApp};

const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_TOO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);

/// What the project is left for.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    New,
    /// The dialog, to choose a project.
    Choose,
    Open(PathBuf),
    Close,
}

/// A dialog of the system to open at the end of the frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Open,
    SaveAs,
}

#[derive(Default)]
pub struct Keeper {
    /// Waits for an answer about unsaved changes.
    pub question: Option<Next>,
    /// Goes on once the project is saved.
    after_save: Option<Next>,
    pub ask: Option<Ask>,
    /// The window may close with unsaved changes.
    let_go: bool,
    /// The title of the window as last set.
    title: String,
    pub copy: Option<Copy>,
    /// The project that is in the copy; None when there is no copy.
    copied: Option<peltit_project::Project>,
    pub found: Option<Found>,
}

/// The place of the copy of this run. The lock tells other runs that it is
/// in use; the system frees it even after a crash.
pub struct Copy {
    pub file: PathBuf,
    lock: PathBuf,
    held: Option<fs::File>,
}

impl Copy {
    fn new(folder: &Path) -> Option<Self> {
        fs::create_dir_all(folder).ok()?;
        let time = jiff::Timestamp::now().as_millisecond();
        let lock = folder.join(format!("{time}-{}.lock", std::process::id()));
        let held = fs::File::create(&lock).ok()?;
        held.try_lock().ok()?;
        Some(Self {
            file: lock.with_extension(EXTENSION),
            lock,
            held: Some(held),
        })
    }
}

impl Drop for Copy {
    /// Runs on an orderly end only; the saver has written by then.
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        self.held = None;
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_file(&self.lock);
    }
}

/// A copy left by a run that crashed.
pub struct Found {
    file: PathBuf,
    loaded: Loaded,
}

/// The newest copy whose run is over. Its lock file is taken away with it,
/// and so are locks without a copy.
fn find_copy(folder: &Path) -> Option<Found> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "lock"))
        .collect();
    files.sort();
    let mut found = None;
    for lock in files.into_iter().rev() {
        let free = fs::File::open(&lock).is_ok_and(|f| f.try_lock().is_ok());
        if !free {
            continue;
        }
        let file = lock.with_extension(EXTENSION);
        if !file.exists() {
            let _ = fs::remove_file(&lock);
        } else if found.is_none()
            && let Ok(loaded) = peltit_project::load(&file)
        {
            found = Some(Found { file, loaded });
        }
    }
    found
}

impl PeltItApp {
    /// Looks for the copy of a crashed run and makes place for a new one.
    pub(crate) fn begin_project(&mut self) {
        if let Some(paths) = &self.paths {
            let folder = paths.autosave_dir();
            if self.measuring.is_none() {
                self.keeper.found = find_copy(&folder);
            }
            self.keeper.copy = Copy::new(&folder);
        }
    }

    pub(crate) fn project_name(&self) -> Option<String> {
        let file = self.asset.file.as_ref()?;
        Some(file.file_stem()?.to_string_lossy().into_owned())
    }

    /// Runs in every frame: keys, the title, the copy, closing.
    pub(crate) fn tend_project(&mut self, ctx: &egui::Context) {
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing {
            self.end_tour();
        }
        // The model of a tour is not the project of the user.
        if self.stash.is_some() {
            return;
        }
        if matches!(self.page, Page::Asset | Page::Pipeline)
            && self.keeper.question.is_none()
            && self.tour.is_none()
            && !ctx.egui_wants_keyboard_input()
        {
            // The longer ones first: a shortcut also takes more modifiers.
            let pressed = |k: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(k));
            if pressed(&SAVE_AS) {
                self.keeper.ask = Some(Ask::SaveAs);
            } else if pressed(&SAVE) {
                self.save_project();
            } else if pressed(&REDO) || pressed(&REDO_TOO) {
                self.asset.redo(ctx);
            } else if pressed(&UNDO) {
                self.asset.undo(ctx);
            } else if pressed(&NEW) {
                self.leave_for(ctx, Next::New);
            } else if pressed(&OPEN) {
                self.leave_for(ctx, Next::Choose);
            }
        }
        let mark = if self.asset.history.is_saved() {
            ""
        } else {
            "*"
        };
        let title = match self.project_name() {
            Some(name) => format!("{name}{mark} – PeltIt"),
            None => format!("PeltIt{mark}"),
        };
        if self.keeper.title != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.keeper.title = title;
        }
        self.copy_project();
        if closing
            && !self.keeper.let_go
            // Nobody is there to answer.
            && self.measuring.is_none() && !self.asset.history.is_saved()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.keeper.question = Some(Next::Close);
        }
    }

    /// Keeps the copy for a crash like the project. It is some kilobytes,
    /// written aside, so every step is copied at once.
    fn copy_project(&mut self) {
        let history = &self.asset.history;
        let wanted = (!history.is_saved()).then(|| history.now());
        if self.keeper.copied.as_ref() == wanted {
            return;
        }
        if let (Some(saver), Some(copy)) = (&self.saver, &self.keeper.copy) {
            // Whole paths are kept whatever the home is.
            let home = self.asset.file.clone().unwrap_or_default();
            saver.copy(copy.file.clone(), wanted.cloned().map(|p| (p, home)));
        }
        self.keeper.copied = wanted.cloned();
    }

    /// Goes to `next`, after a question if there are unsaved changes.
    pub(crate) fn leave_for(&mut self, ctx: &egui::Context, next: Next) {
        if self.asset.history.is_saved() {
            self.go(ctx, next);
        } else {
            self.keeper.question = Some(next);
        }
    }

    fn go(&mut self, ctx: &egui::Context, next: Next) {
        match next {
            Next::New => {
                self.pipeline.renew();
                self.asset.replace(ctx, History::default(), None);
            }
            Next::Choose => self.keeper.ask = Some(Ask::Open),
            Next::Open(file) => self.read_project(ctx, file),
            Next::Close => {
                self.keeper.let_go = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub(crate) fn read_project(&mut self, ctx: &egui::Context, file: PathBuf) {
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| peltit_project::load(&file))
                .unwrap_or_else(|_| Err(Error::Damaged("internal error".to_owned())));
            let _ = send.send(News::ProjectRead(file, Box::new(result)));
            wake.request_repaint();
        });
    }

    pub(crate) fn project_read(
        &mut self,
        ctx: &egui::Context,
        file: PathBuf,
        result: Result<Loaded, Error>,
    ) {
        let name = file_name(&file);
        match result {
            Ok(loaded) => {
                self.page = Page::Asset;
                self.settings.remember(&file);
                let history = History::opened(loaded.project);
                self.pipeline.renew();
                self.asset.replace(ctx, history, Some(file));
                self.note(Event::ProjectOpened { file: name });
            }
            Err(e) => {
                let gone = file.display().to_string();
                self.settings.recent.retain(|p| *p != gone);
                let reason = match e {
                    Error::Io(e) => self
                        .tr
                        .tr_args("model-error-io", &[("reason", &e.to_string())]),
                    Error::Damaged(reason) => self
                        .tr
                        .tr_args("model-error-damaged", &[("reason", &reason)]),
                    Error::Newer => self.tr.tr("project-newer"),
                };
                let args = [("file", name.as_str()), ("reason", reason.as_str())];
                let text = self.tr.tr_args("model-failed", &args);
                self.note(Event::ModelFailed { file: name, reason });
                self.say(Level::Error, text);
            }
        }
    }

    pub(crate) fn save_project(&mut self) {
        match self.asset.file.clone() {
            Some(file) => self.write_project(file),
            None => self.keeper.ask = Some(Ask::SaveAs),
        }
    }

    fn write_project(&mut self, file: PathBuf) {
        if let Some(saver) = &self.saver {
            saver.project(file, self.asset.history.now().clone());
        }
    }

    /// The answer of the dialog.
    pub(crate) fn save_as(&mut self, file: Option<PathBuf>) {
        let Some(mut file) = file else {
            self.keeper.after_save = None;
            return;
        };
        if file.extension().is_none_or(|e| e != EXTENSION) {
            let mut name = file.into_os_string();
            name.push(".");
            name.push(EXTENSION);
            file = name.into();
        }
        self.write_project(file);
    }

    /// The writer has saved `project`.
    pub(crate) fn project_saved(
        &mut self,
        ctx: &egui::Context,
        file: PathBuf,
        project: peltit_project::Project,
    ) {
        self.settings.remember(&file);
        self.note(Event::ProjectSaved {
            file: file_name(&file),
        });
        let text = self
            .tr
            .tr_args("project-saved", &[("file", &file_name(&file))]);
        self.say(Level::Info, text);
        let asset = self
            .stash
            .as_mut()
            .map_or(&mut self.asset, |s| &mut s.asset);
        asset.file = Some(file);
        asset.history.saved(project);
        if let Some(next) = self.keeper.after_save.take() {
            self.leave_for(ctx, next);
        }
    }

    pub(crate) fn save_failed(&mut self) {
        self.keeper.after_save = None;
    }

    /// The buttons of the project in the header, drawn from the right.
    pub(crate) fn project_buttons(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let keys = |k: &KeyboardShortcut| ctx.format_shortcut(k);
        let redo = format!("{} ({})", self.tr.tr("edit-redo"), keys(&REDO));
        let undo = format!("{} ({})", self.tr.tr("edit-undo"), keys(&UNDO));
        let history = &self.asset.history;
        let (can_undo, can_redo) = (
            history.can_undo() || self.asset.proposal.is_some(),
            history.can_redo(),
        );
        ui.add_enabled_ui(can_redo, |ui| {
            if controls::icon_button(ui, Icon::REDO, &redo, false).clicked() {
                self.asset.redo(&ctx);
            }
        });
        ui.add_enabled_ui(can_undo, |ui| {
            let button = controls::icon_button(ui, Icon::UNDO, &undo, false);
            crate::tour::mark(&button, crate::tour::Target::Undo);
            if button.clicked() {
                self.asset.undo(&ctx);
            }
        });
        let button = ui.add(Button::new(self.tr.tr("project-title")).icon(Icon::FOLDER));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let line = |ui: &mut Ui, key: String, k: &KeyboardShortcut| {
                controls::menu_item(ui, &format!("{key}   {}", keys(k)), false).clicked()
            };
            if line(ui, self.tr.tr("project-new"), &NEW) {
                self.leave_for(&ctx, Next::New);
            }
            if line(ui, self.tr.tr("project-open"), &OPEN) {
                self.leave_for(&ctx, Next::Choose);
            }
            if line(ui, self.tr.tr("project-save"), &SAVE) {
                self.save_project();
            }
            if line(ui, self.tr.tr("project-save-as"), &SAVE_AS) {
                self.keeper.ask = Some(Ask::SaveAs);
            }
            if !self.settings.recent.is_empty() {
                ui.separator();
                controls::hint(ui, &self.tr.tr("project-recent"));
                let mut open = None;
                for path in &self.settings.recent {
                    let name = file_name(Path::new(path));
                    if controls::menu_item(ui, &name, false)
                        .on_hover_text(path)
                        .clicked()
                    {
                        open = Some(PathBuf::from(path));
                    }
                }
                if let Some(file) = open {
                    self.leave_for(&ctx, Next::Open(file));
                }
            }
        });
    }

    pub(crate) fn project_dialogs(&mut self, ctx: &egui::Context) {
        if self.keeper.question.is_some() {
            self.unsaved_dialog(ctx);
        } else if self.keeper.found.is_some() {
            self.found_dialog(ctx);
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let tr = &self.tr;
        let name = self
            .project_name()
            .unwrap_or_else(|| tr.tr("project-unnamed"));
        let (mut save, mut drop, mut stay) = (false, false, false);
        let answer = controls::dialog(
            ctx,
            "project-unsaved",
            &tr.tr("project-unsaved"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.label(tr.tr_args("project-unsaved-text", &[("name", &name)]));
            },
            |ui| {
                let yes = Button::new(tr.tr("project-save")).kind(Kind::Primary);
                save = ui.add(yes).clicked();
                drop = ui.add(Button::new(tr.tr("project-discard"))).clicked();
                let no = Button::new(tr.tr("dialog-cancel")).kind(Kind::Ghost);
                stay = ui.add(no).clicked();
            },
        );
        if !(save || drop || stay || answer == DialogAnswer::Dismissed) {
            return;
        }
        let next = self.keeper.question.take();
        if save {
            self.keeper.after_save = next;
            self.save_project();
        } else if drop && let Some(next) = next {
            self.go(ctx, next);
        }
    }

    fn found_dialog(&mut self, ctx: &egui::Context) {
        let tr = &self.tr;
        let home = self
            .keeper
            .found
            .as_ref()
            .and_then(|f| f.loaded.home.as_deref())
            .filter(|h| !h.as_os_str().is_empty());
        let name = home.map_or_else(|| tr.tr("project-unnamed"), file_name);
        let (mut restore, mut delete) = (false, false);
        // The cross and Escape keep the copy for the next start.
        let answer = controls::dialog(
            ctx,
            "project-found",
            &tr.tr("project-found"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.label(tr.tr_args("project-found-text", &[("name", &name)]));
            },
            |ui| {
                let yes = Button::new(tr.tr("project-restore")).kind(Kind::Primary);
                restore = ui.add(yes).clicked();
                delete = ui.add(Button::new(tr.tr("project-forget"))).clicked();
            },
        );
        if !(restore || delete || answer == DialogAnswer::Dismissed) {
            return;
        }
        let Some(found) = self.keeper.found.take() else {
            return;
        };
        if restore {
            let home = found.loaded.home.filter(|h| !h.as_os_str().is_empty());
            let on_disk = home
                .as_deref()
                .and_then(|h| peltit_project::load(h).ok())
                .map(|l| l.project)
                .unwrap_or_default();
            let history = History::recovered(found.loaded.project, on_disk);
            self.pipeline.renew();
            self.asset.replace(ctx, history, home);
            self.note(Event::ProjectRecovered { file: name });
            // The copy of this run is written before the old one goes.
            self.copy_project();
        }
        if (restore || delete)
            && let Some(saver) = &self.saver
        {
            saver.copy(found.file.clone(), None);
            saver.copy(found.file.with_extension("lock"), None);
        }
    }

    /// Opens the dialogs of the system for a project.
    pub(crate) fn project_file_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(ask) = self.keeper.ask.take() else {
            return;
        };
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter(self.tr.tr("project-files"), &[EXTENSION])
            .set_parent(frame);
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        match ask {
            Ask::Open => {
                let file = dialog.set_title(self.tr.tr("project-open")).pick_file();
                std::thread::spawn(move || {
                    if let Some(file) = pollster::block_on(file) {
                        let _ = send.send(News::ProjectPicked(file.path().to_owned()));
                        wake.request_repaint();
                    }
                });
            }
            Ask::SaveAs => {
                let name = self
                    .project_name()
                    .unwrap_or_else(|| self.tr.tr("project-unnamed"));
                let file = dialog
                    .set_title(self.tr.tr("project-save-as"))
                    .set_file_name(format!("{name}.{EXTENSION}"))
                    .save_file();
                std::thread::spawn(move || {
                    let file = pollster::block_on(file).map(|f| f.path().to_owned());
                    let _ = send.send(News::SaveAs(file));
                    wake.request_repaint();
                });
            }
        }
    }
}
