// SPDX-License-Identifier: Apache-2.0

//! The page of the neural networks: what can be downloaded, how large it
//! is, by which licence, and what it is good for.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use eframe::egui::{self, Ui};
use peltit_ai::catalog::{self, Item};
use peltit_ai::{Ai, Fault};
use peltit_i18n::Localizer;
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};

use crate::asset::Ask;
use crate::journal::{Event, Level};
use crate::parameters::row;
use crate::runs::News;
use crate::{PeltItApp, pages};

/// A download that is under way.
struct Download {
    id: &'static str,
    bytes: u64,
    have: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub struct Networks {
    pub ai: Arc<Ai>,
    /// There is a folder to keep them in.
    pub can: bool,
    /// What is there; looked up again after each change only.
    pub there: BTreeSet<&'static str>,
    download: Option<Download>,
    /// Why the last download of an item failed.
    failed: Option<(&'static str, Fault)>,
}

impl Networks {
    pub fn new(ai: Arc<Ai>, can: bool) -> Self {
        let mut own = Self {
            ai,
            can,
            there: BTreeSet::new(),
            download: None,
            failed: None,
        };
        own.look();
        own
    }

    pub fn look(&mut self) {
        let all = catalog::ITEMS.iter().map(|i| i.id);
        self.there = all.filter(|id| self.ai.store.has(id)).collect();
    }

    /// Whether an item and all it needs are there.
    pub fn ready(&self, id: &str) -> bool {
        catalog::find(id).is_some_and(|i| {
            self.there.contains(i.id) && i.needs.is_none_or(|n| self.there.contains(n))
        })
    }
}

/// A name for what is missing, and the next step.
pub fn fault_text(fault: &Fault, tr: &Localizer) -> String {
    match fault {
        Fault::Missing(id) => missing_text(id, tr),
        Fault::Network(reason) => tr.tr_args("ai-fault-network", &[("reason", reason)]),
        Fault::Damaged => tr.tr("ai-fault-damaged"),
        Fault::Disk(reason) => tr.tr_args("write-failed", &[("reason", reason)]),
        Fault::Helper(reason) => tr.tr_args("ai-fault-helper", &[("reason", reason)]),
        Fault::Model(reason) => tr.tr_args("ai-fault-model", &[("reason", reason)]),
        Fault::TooLarge => tr.tr("ai-fault-large"),
        Fault::Cancelled => tr.tr("bake-error-cancelled"),
    }
}

pub fn missing_text(id: &str, tr: &Localizer) -> String {
    let name = catalog::find(id).map_or(id, |i| i.name);
    tr.tr_args("ai-missing", &[("name", name)])
}

pub fn megabytes(bytes: u64, tr: &Localizer) -> String {
    let count = bytes as f64 / 1e6;
    let count = if count < 10.0 {
        format!("{count:.1}")
    } else {
        format!("{count:.0}")
    };
    tr.tr_args("ai-megabytes", &[("count", &count)])
}

fn about_key(item: &Item) -> &'static str {
    match item.id {
        catalog::FAST => "ai-fast-about",
        catalog::FINE => "ai-fine-about",
        catalog::OIDN => "ai-oidn-about",
        _ => "ai-runtime-about",
    }
}

enum Act {
    Install(&'static Item),
    Remove(&'static Item),
    Stop,
}

fn line(ui: &mut Ui, own: &Networks, item: &'static Item, tr: &Localizer) -> Option<Act> {
    let mut act = None;
    let p = controls::palette(ui);
    let there = own.there.contains(item.id);
    let loading = own.download.as_ref().filter(|d| d.id == item.id);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        row(ui, |ui| {
            controls::heading(ui, item.name, 14.0);
            controls::hint(ui, item.version);
            if there {
                controls::badge(ui, &tr.tr("ai-there"), p.success);
            }
        });
        controls::hint(ui, &tr.tr(about_key(item)));
        row(ui, |ui| {
            let license = tr.tr_args("ai-license", &[("name", item.license)]);
            controls::hint(ui, &license);
            let label = tr.tr("ai-source");
            let link = ui.link(label).on_hover_text(item.source);
            let full = format!("{}: {}", tr.tr("ai-source"), item.name);
            ui.ctx()
                .accesskit_node_builder(link.id, |n| n.set_label(full));
            if link.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(item.source));
            }
        });
        if let Some((_, fault)) = own.failed.as_ref().filter(|f| f.0 == item.id) {
            let text = egui::RichText::new(fault_text(fault, tr)).size(13.0);
            ui.add(egui::Label::new(text.color(p.danger)).wrap());
        }
        if let Some(download) = loading {
            let have = download.have.load(Ordering::Relaxed);
            let share = have as f32 / download.bytes.max(1) as f32;
            ui.add(
                egui::ProgressBar::new(share)
                    .desired_height(8.0)
                    .fill(p.accent),
            );
            row(ui, |ui| {
                let (have, all) = (megabytes(have, tr), megabytes(download.bytes, tr));
                let args = [("have", have.as_str()), ("all", all.as_str())];
                controls::hint(ui, &tr.tr_args("ai-loading", &args));
                if ui.add(Button::new(tr.tr("bake-stop"))).clicked() {
                    act = Some(Act::Stop);
                }
            });
            return;
        }
        row(ui, |ui| {
            let named = |ui: &mut Ui, text: String, icon, kind| {
                let free = own.can && own.download.is_none();
                let r = ui.add_enabled(free, Button::new(&*text).icon(icon).kind(kind));
                let full = format!("{text}: {}", item.name);
                ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(full));
                r.on_disabled_hover_text(tr.tr("ai-wait"))
            };
            if !item.is_offered() {
                controls::hint(ui, &tr.tr("ai-not-here"));
            } else if own.ready(item.id) {
                let text = tr.tr("ai-remove");
                if named(ui, text, Icon::TRASH, Kind::Ghost).clicked() {
                    act = Some(Act::Remove(item));
                }
            } else {
                let size = megabytes(own.ai.store.bytes(item), tr);
                let text = tr.tr_args("ai-install", &[("size", &size)]);
                if named(ui, text, Icon::IMPORT, Kind::Plain).clicked() {
                    act = Some(Act::Install(item));
                }
                let needs = item.needs.filter(|n| !own.there.contains(n));
                if let Some(needs) = needs.and_then(catalog::find) {
                    let args = [("name", needs.name), ("license", needs.license)];
                    controls::hint(ui, &tr.tr_args("ai-with", &args));
                }
            }
        });
    });
    act
}

impl PeltItApp {
    fn install(&mut self, ctx: &egui::Context, item: &'static Item) {
        self.networks.failed = None;
        let download = Download {
            id: item.id,
            bytes: self.networks.ai.store.bytes(item),
            have: Arc::default(),
            cancelled: Arc::default(),
        };
        let (have, cancelled) = (Arc::clone(&download.have), Arc::clone(&download.cancelled));
        self.networks.download = Some(download);
        let (ai, wake) = (Arc::clone(&self.networks.ai), ctx.clone());
        self.runs.aside(ctx, move || {
            ai.rest();
            let mut last = 0;
            let done = ai.store.install(item, &mut |now| {
                have.store(now, Ordering::Relaxed);
                // Not more pictures than an eye can tell apart.
                if now.abs_diff(last) > 1 << 19 {
                    last = now;
                    wake.request_repaint();
                }
                !cancelled.load(Ordering::Relaxed)
            });
            News::Installed(item.id, done)
        });
    }

    pub(crate) fn installed(&mut self, id: &'static str, done: Result<(), Fault>) {
        self.networks.download.take_if(|d| d.id == id);
        self.networks.look();
        self.asset.bake.can_clean = self.networks.ready(catalog::OIDN);
        let name = catalog::find(id).map_or(id, |i| i.name).to_owned();
        match done {
            Ok(()) => {
                let text = self.tr.tr_args("journal-installed", &[("name", &name)]);
                self.note(Event::Installed { name });
                self.say(Level::Info, text);
            }
            Err(Fault::Cancelled) => {}
            Err(e) => {
                let reason = e.to_string();
                self.note(Event::NotInstalled { name, reason });
                self.networks.failed = Some((id, e));
            }
        }
    }

    pub(crate) fn ai_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        pages::header(ui, &self.tr.tr("page-ai"));
        let (mut act, mut tool) = (None, false);
        pages::column(ui, |ui| {
            let tr = &self.tr;
            controls::hint(ui, &tr.tr("ai-hint"));
            for (title, kinds) in [
                (
                    tr.tr("ai-larger"),
                    &[catalog::Kind::Enlarge, catalog::Kind::Runtime][..],
                ),
                (tr.tr("ai-clean"), &[catalog::Kind::Denoise]),
            ] {
                controls::card(ui, &title, |ui| {
                    ui.spacing_mut().item_spacing.y = 12.0;
                    let items = catalog::ITEMS.iter().filter(|i| kinds.contains(&i.kind));
                    for (i, item) in items.enumerate() {
                        if i > 0 {
                            ui.separator();
                        }
                        act = line(ui, &self.networks, item, tr).or(act.take());
                    }
                    if kinds.contains(&catalog::Kind::Enlarge) {
                        ui.separator();
                        let models = [catalog::FAST, catalog::FINE];
                        let ready = models.iter().any(|m| self.networks.ready(m));
                        let open = Button::new(tr.tr("enlarge-open"))
                            .icon(Icon::IMAGE)
                            .kind(Kind::Primary);
                        let open = ui.add_enabled(ready, open);
                        tool = open
                            .on_disabled_hover_text(tr.tr("enlarge-needs"))
                            .clicked();
                    }
                });
            }
        });
        if tool {
            self.asset.ask = Some(Ask::Enlarge);
        }
        match act {
            None => {}
            // It is over when its thread says so; then another may start.
            Some(Act::Stop) => {
                if let Some(download) = &self.networks.download {
                    download.cancelled.store(true, Ordering::Relaxed);
                }
            }
            Some(Act::Install(item)) => self.install(&ctx, item),
            Some(Act::Remove(item)) => {
                let ai = Arc::clone(&self.networks.ai);
                // Until it is gone nothing else may be done with it.
                self.networks.there.remove(item.id);
                self.runs.aside(&ctx, move || {
                    ai.rest();
                    News::Removed(ai.store.remove(item))
                });
            }
        }
    }

    pub(crate) fn removed(&mut self, done: Result<(), Fault>) {
        self.networks.look();
        self.asset.bake.can_clean = self.networks.ready(catalog::OIDN);
        if let Err(e) = done {
            let text = fault_text(&e, &self.tr);
            self.say(Level::Error, text);
        }
    }
}
