// SPDX-License-Identifier: Apache-2.0

//! Updates in the window: the check runs on another thread, and nothing is
//! downloaded before the user says "Update".

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};
use peltit_update::install::InstallKind;
use peltit_update::{Offer, UpdateError};

use crate::PeltItApp;
use crate::journal::Event;

/// Where the releases are, for copies that do not update themselves.
const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");

/// Seconds since 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub enum Message {
    Checked(Result<Option<Offer>, UpdateError>),
    Installed(Result<(), String>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Offer(Offer),
    Installing,
    Installed,
    Failed {
        message: String,
        next: String,
    },
}

pub struct Updater {
    pub kind: InstallKind,
    exe: Option<PathBuf>,
    pub state: State,
    /// The user asked: every answer is shown, not only a new version.
    manual: bool,
    pub receiver: Option<Receiver<Message>>,
}

impl Updater {
    pub fn new() -> Self {
        let exe = std::env::current_exe().ok();
        Self {
            kind: exe
                .as_deref()
                .map_or(InstallKind::Unmanaged, InstallKind::detect),
            exe,
            state: State::Idle,
            manual: false,
            receiver: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.receiver.is_some()
    }

    /// Runs `work` on its own thread; its message is taken in a later frame.
    fn run(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Message + Send + 'static) {
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(work());
            ctx.request_repaint();
        });
        self.receiver = Some(receive);
    }

    fn install(&mut self, ctx: &egui::Context, offer: Offer) {
        let Some(exe) = self.exe.clone() else { return };
        let kind = self.kind;
        self.state = State::Installing;
        self.run(ctx, move || {
            let fetch = peltit_update::HttpFetch::default();
            let result = peltit_update::download(&fetch, &offer, peltit_update::PUBLIC_KEY)
                .map_err(|e| e.to_string())
                .and_then(|data| {
                    peltit_update::install::apply(kind, &exe, &data).map_err(|e| e.to_string())
                });
            Message::Installed(result)
        });
    }
}

impl PeltItApp {
    /// Looks for a new version once a day, if the user lets it.
    pub(crate) fn check_on_start(&mut self, ctx: &egui::Context) {
        let updates = &self.settings.updates;
        if self.updater.kind.self_updating()
            && peltit_update::check_due(updates.check, updates.last_check, now())
        {
            self.check_updates(ctx, false);
        }
    }

    pub(crate) fn check_updates(&mut self, ctx: &egui::Context, manual: bool) {
        if self.updater.busy() {
            return;
        }
        self.settings.updates.last_check = Some(now());
        self.updater.manual = manual;
        self.updater.state = State::Checking;
        let skipped = self.settings.updates.skipped_version.clone();
        let skipped = if manual { None } else { skipped };
        self.updater.run(ctx, move || {
            Message::Checked(peltit_update::check(
                &peltit_update::HttpFetch::default(),
                peltit_update::MANIFEST_URL,
                env!("CARGO_PKG_VERSION"),
                skipped.as_deref(),
            ))
        });
    }

    fn take_update_news(&mut self) {
        let Some(message) = self
            .updater
            .receiver
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        else {
            return;
        };
        self.updater.receiver = None;
        let manual = self.updater.manual;
        self.updater.state = match message {
            Message::Checked(Ok(Some(offer))) => {
                self.note(Event::UpdateFound {
                    version: offer.version.clone(),
                });
                State::Offer(offer)
            }
            Message::Checked(Ok(None)) => {
                self.note(Event::UpdateChecked);
                if manual { State::UpToDate } else { State::Idle }
            }
            Message::Checked(Err(e)) => {
                let reason = e.to_string();
                let (message, next) = e.message_keys();
                let failed = State::Failed {
                    message: self.tr.tr_args(message, &[("reason", &reason)]),
                    next: self.tr.tr(next),
                };
                self.note(Event::UpdateFailed { reason });
                // A silent check that failed is not worth a dialog.
                if manual { failed } else { State::Idle }
            }
            Message::Installed(Ok(())) => State::Installed,
            Message::Installed(Err(reason)) => {
                let message = self
                    .tr
                    .tr_args("update-error-install", &[("reason", &reason)]);
                self.note(Event::UpdateFailed { reason });
                State::Failed {
                    message,
                    next: self.tr.tr("update-error-install-next"),
                }
            }
        };
    }

    pub(crate) fn update_dialog(&mut self, ctx: &egui::Context) {
        self.take_update_news();
        let state = self.updater.state.clone();
        if state == State::Idle || (state == State::Checking && !self.updater.manual) {
            return;
        }
        if state == State::Installed {
            // On Windows the installer starts the new version itself.
            if self.updater.kind != InstallKind::Nsis
                && let Some(exe) = &self.updater.exe
            {
                let _ = peltit_update::install::restart(exe);
            }
            self.updater.state = State::Idle;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let tr = &self.tr;
        let own = self.updater.kind.self_updating();
        let (mut close, mut update, mut skip) = (false, false, false);
        let title = match &state {
            State::Offer(offer) => tr.tr_args("update-available", &[("version", &offer.version)]),
            _ => tr.tr("update-title"),
        };
        let answer = controls::dialog(
            ctx,
            "update-dialog",
            &title,
            &tr.tr("dialog-close"),
            // Three buttons with long names in Russian.
            540.0,
            |ui| match &state {
                State::Checking => waiting(ui, &tr.tr("update-checking")),
                State::Installing => waiting(ui, &tr.tr("update-downloading")),
                State::UpToDate => {
                    ui.label(tr.tr("update-none"));
                }
                State::Offer(offer) => {
                    if !offer.notes.is_empty() {
                        ui.label(&offer.notes);
                    }
                    if !own {
                        controls::hint(ui, &tr.tr("update-portable"));
                    }
                }
                State::Failed { message, next } => {
                    ui.label(message);
                    controls::hint(ui, next);
                }
                State::Idle | State::Installed => {}
            },
            |ui| {
                if !matches!(state, State::Offer(_)) {
                    let done = Button::new(tr.tr("dialog-close"));
                    close = ui.add_enabled(state != State::Installing, done).clicked();
                    return;
                }
                if own {
                    let button = Button::new(tr.tr("update-now")).kind(Kind::Primary);
                    update = ui.add(button).clicked();
                } else {
                    let button = Button::new(tr.tr("update-open-page")).kind(Kind::Primary);
                    if ui.add(button).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(RELEASES_URL));
                        close = true;
                    }
                }
                close |= ui.add(Button::new(tr.tr("update-later"))).clicked();
                let button = Button::new(tr.tr("update-skip")).kind(Kind::Ghost);
                skip = ui.add(button).clicked();
            },
        );
        if let State::Offer(offer) = &state {
            if skip {
                self.settings.updates.skipped_version = Some(offer.version.clone());
            }
            if update {
                self.updater.install(ctx, offer.clone());
                return;
            }
        }
        let dismissed = answer == DialogAnswer::Dismissed && state != State::Installing;
        if close || skip || dismissed {
            self.updater.manual = false;
            if state != State::Checking {
                self.updater.state = State::Idle;
            }
        }
    }
}

fn waiting(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    });
}
