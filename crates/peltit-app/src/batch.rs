// SPDX-License-Identifier: Apache-2.0

//! The page of the batch: one pipeline for many models, given by hand or
//! taken from a folder as soon as they are saved there.

use std::path::PathBuf;

use eframe::egui::{self, Ui};
use peltit_i18n::Localizer;
use peltit_project::{Op, Project, Slot};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_work::recipes::for_many;
use peltit_work::run::{Fault, Options, Task, assets, outputs, tasks_of};
use peltit_work::watch::{QUIET, Watch};

use crate::asset::{Ask, file_name, slot_key};
use crate::nodes;
use crate::parameters::row;
use crate::recipes::Entry;
use crate::runs::{Board, News, Place, fault_text};
use crate::{Page, PeltItApp, pages, pipeline};

/// The rows that are drawn without a scroll of their own.
const ROW: f32 = 54.0;

/// How it goes for an asset.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waits,
    /// It is part of the run that is under way.
    Queued,
    /// With its files.
    Done(Vec<PathBuf>),
    Failed(Fault),
}

pub struct Item {
    pub task: Task,
    pub state: State,
}

struct Watching {
    number: u64,
    /// Watches as long as it is here.
    _watch: Watch,
}

#[derive(Default)]
pub struct Batch {
    pub items: Vec<Item>,
    /// Where all files go; None: where the pipeline says.
    pub folder: Option<PathBuf>,
    /// What to run; None: the pipeline of the project.
    pub recipe: Option<Entry>,
    pub replace: bool,
    quick: bool,
    /// The run and which row each of its assets is.
    rows: (u64, Vec<usize>),
    pub watched: Option<PathBuf>,
    pub deep: bool,
    watching: Option<Watching>,
    next: u64,
    /// Assets of the watched folder start by themselves.
    due: bool,
}

/// The same asset, whatever else is known of it.
fn same(a: &Task, b: &Task) -> bool {
    a.models.get(&Slot::Low) == b.models.get(&Slot::Low) && a.name == b.name
}

impl Batch {
    pub fn add(&mut self, tasks: Vec<Task>) {
        for task in tasks {
            match self.items.iter_mut().find(|i| same(&i.task, &task)) {
                Some(item) => {
                    item.task = task;
                    if item.state != State::Queued {
                        item.state = State::Waits;
                    }
                }
                None => self.items.push(Item {
                    task,
                    state: State::Waits,
                }),
            }
        }
    }

    /// Assets from the watched folder.
    pub fn found(&mut self, number: u64, tasks: Vec<Task>) {
        if self.watching.as_ref().is_some_and(|w| w.number == number) {
            // One that is in work has changed meanwhile: once more.
            for task in &tasks {
                self.items
                    .retain(|i| !same(&i.task, task) || i.state != State::Queued);
            }
            self.rows.1.retain(|_| false);
            self.add(tasks);
            self.due = true;
        }
    }

    pub fn ended(&mut self, number: u64, at: usize, end: Result<Vec<PathBuf>, Fault>) {
        let row = self.rows.1.get(at).filter(|_| self.rows.0 == number);
        if let Some(item) = row.and_then(|r| self.items.get_mut(*r)) {
            item.state = match end {
                Ok(files) => State::Done(files),
                Err(fault) => State::Failed(fault),
            };
        }
    }

    pub fn is_watching(&self) -> bool {
        self.watching.is_some()
    }

    pub fn stop_watching(&mut self) {
        self.watching = None;
        self.due = false;
    }
}

impl PeltItApp {
    /// What the batch runs.
    fn batch_graph(&self) -> Project {
        match &self.batch.recipe {
            Some(entry) => entry.recipe.project.clone(),
            None => for_many(self.asset.history.now()),
        }
    }

    fn batch_options(&self) -> Options {
        Options {
            folder: self.batch.folder.clone(),
            replace: self.batch.replace,
            draft: self.batch.quick,
            known: self.known_files(),
            ..Options::default()
        }
    }

    /// Why the batch cannot start, as the key of a text.
    fn batch_lacks(&self, graph: &Project) -> Option<&'static str> {
        let writes = |op: &Op| !op.gives();
        if !graph.nodes().iter().any(|n| writes(&n.op)) {
            return Some("batch-no-steps");
        }
        let open = |op: &Op| match op {
            Op::Export { how } => how.folder.is_none(),
            Op::Maps { folder } => folder.is_none(),
            _ => false,
        };
        let somewhere = self.batch.folder.is_some();
        if !somewhere && graph.nodes().iter().any(|n| open(&n.op)) {
            return Some("batch-no-folder");
        }
        None
    }

    pub(crate) fn start_batch(&mut self, ctx: &egui::Context) {
        let graph = self.batch_graph();
        if self.runs.busy() || self.batch_lacks(&graph).is_some() {
            return;
        }
        let options = self.batch_options();
        let batch = &mut self.batch;
        let mut rows = Vec::new();
        let mut given = Vec::new();
        for (i, item) in batch.items.iter_mut().enumerate() {
            if !matches!(item.state, State::Done(_)) {
                item.state = State::Queued;
                rows.push(i);
                given.push(item.task.clone());
            }
        }
        if given.is_empty() {
            return;
        }
        self.runs.start(ctx, Place::Batch, graph, given, options);
        let number = self.runs.batch.as_ref().map_or(0, |b| b.number);
        self.batch.rows = (number, rows);
    }

    pub(crate) fn tend_batch(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.asset.to_batch) {
            self.page = Page::Batch;
        }
        let over = self.runs.batch.as_ref().is_none_or(|b| !b.busy());
        if over {
            for item in &mut self.batch.items {
                if item.state == State::Queued {
                    item.state = State::Waits;
                }
            }
        }
        if self.batch.due && !self.runs.busy() {
            self.batch.due = false;
            self.start_batch(ctx);
        }
    }

    fn watch(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.batch.watched.clone() else {
            return;
        };
        let written = outputs(&self.batch_graph(), &self.batch_options());
        self.batch.next += 1;
        let number = self.batch.next;
        let (send, wake) = (self.runs.news.0.clone(), ctx.clone());
        let found = move |tasks| {
            let _ = send.send(News::Found(number, tasks));
            wake.request_repaint();
        };
        match Watch::start(&folder, self.batch.deep, written, QUIET, found) {
            Ok(watch) => {
                self.batch.watching = Some(Watching {
                    number,
                    _watch: watch,
                });
                // What is changed again and again is written again.
                self.batch.replace = true;
            }
            Err(reason) => {
                let text = self.tr.tr_args("watch-failed", &[("reason", &reason)]);
                self.say(crate::journal::Level::Error, text);
            }
        }
    }

    pub(crate) fn batch_picked(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, ask: Ask) {
        self.runs.known.extend(files.iter().cloned());
        match ask {
            Ask::BatchFiles => {
                self.runs
                    .aside(ctx, move || News::Listed(tasks_of(&files, false)));
            }
            Ask::BatchAssets => self.runs.aside(ctx, move || {
                let all = files.iter().flat_map(|f| assets(f, true));
                News::Listed(all.collect())
            }),
            Ask::BatchFolder => self.batch.folder = files.into_iter().next(),
            Ask::BatchWatch => {
                self.batch.watched = files.into_iter().next();
                self.batch.stop_watching();
                self.watch(ctx);
            }
            _ => {}
        }
    }

    pub(crate) fn batch_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let graph = self.batch_graph();
        let lacks = self.batch_lacks(&graph);
        let busy = self.runs.batch.as_ref().is_some_and(Board::busy);
        let open = |i: &Item| !matches!(i.state, State::Done(_));
        let ready = lacks.is_none() && self.batch.items.iter().any(open);
        let (mut start, mut stop) = (false, false);
        pages::header_with(ui, &self.tr.tr("page-batch"), |ui| {
            if busy {
                let button = Button::new(self.tr.tr("bake-stop")).icon(Icon::STOP);
                stop = ui.add(button.kind(Kind::Primary)).clicked();
            } else {
                let button = Button::new(self.tr.tr("run-start")).icon(Icon::PLAY);
                let button = button.kind(Kind::Primary);
                let on = ready && !self.runs.busy();
                start = ui.add_enabled(on, button).clicked();
            }
        });
        if let Some(board) = &self.runs.batch {
            pipeline::status(ui, board, &self.tr);
        }
        let p = controls::palette(ui);
        let side = egui::Frame::new().fill(p.surface_raised).inner_margin(16);
        egui::Panel::left("batch-how")
            .resizable(false)
            .exact_size(330.0)
            .frame(side)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width() - 6.0);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        ui.add_enabled_ui(!busy, |ui| self.batch_how(ui, &graph, lacks));
                        ui.separator();
                        self.batch_watch(ui);
                    });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface).inner_margin(16))
            .show(ui, |ui| self.batch_items(ui, busy));
        if start {
            self.start_batch(&ctx);
        }
        if stop {
            self.runs.stop(Place::Batch);
        }
    }

    /// What is run, and where the files go.
    fn batch_how(&mut self, ui: &mut Ui, graph: &Project, lacks: Option<&str>) {
        let tr = &self.tr;
        controls::heading(ui, &tr.tr("batch-what"), 14.0);
        let own = tr.tr("batch-this-project");
        let name = match &self.batch.recipe {
            Some(entry) => entry.name(tr),
            None => own.clone(),
        };
        let button = ui.add(Button::new(name).icon(Icon::DOWN));
        let mut chosen = None;
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(270.0);
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    if controls::menu_item(ui, &own, self.batch.recipe.is_none()).clicked() {
                        chosen = Some(None);
                    }
                    ui.separator();
                    for entry in &self.recipes.entries {
                        let on = self
                            .batch
                            .recipe
                            .as_ref()
                            .is_some_and(|r| r.key == entry.key);
                        if controls::menu_item(ui, &entry.name(tr), on).clicked() {
                            chosen = Some(Some(entry.clone()));
                        }
                    }
                });
        });
        if let Some(chosen) = chosen {
            self.batch.recipe = chosen;
            for item in &mut self.batch.items {
                item.state = State::Waits;
            }
        }
        // The steps in the order they work in.
        let steps = graph.nodes().iter();
        let steps = steps.filter(|n| !matches!(n.op, Op::Model { .. } | Op::Join));
        let steps: Vec<String> = steps.map(|n| nodes::name(&n.op, tr)).collect();
        if !steps.is_empty() {
            controls::hint(ui, &steps.join(" → "));
        }
        let fixed = |slot| graph.source(slot).map(|s| file_name(&s.path));
        for slot in [Slot::High, Slot::Decals] {
            if let Some(file) = fixed(slot) {
                let slot = tr.tr(slot_key(slot));
                let args = [("slot", slot.as_str()), ("file", file.as_str())];
                controls::hint(ui, &tr.tr_args("batch-shared", &args));
            }
        }
        ui.separator();
        controls::heading(ui, &tr.tr("batch-where"), 14.0);
        row(ui, |ui| {
            let folder = self.batch.folder.as_ref();
            let text = folder.map_or_else(|| tr.tr("batch-choose-folder"), |f| file_name(f));
            let button = ui.add(Button::new(text).icon(Icon::FOLDER));
            let tip = folder.map(|f| f.display().to_string()).unwrap_or_default();
            if button.on_hover_text(tip).clicked() {
                self.asset.ask = Some(Ask::BatchFolder);
            }
            if self.batch.folder.is_some() {
                let text = tr.tr("batch-own-folder");
                if controls::icon_button(ui, Icon::CLOSE, &text, false).clicked() {
                    self.batch.folder = None;
                }
            }
        });
        controls::toggle(ui, &mut self.batch.replace, &tr.tr("batch-replace"));
        controls::toggle(ui, &mut self.batch.quick, &tr.tr("run-draft"));
        if let Some(key) = lacks {
            let text = egui::RichText::new(match key {
                "batch-no-steps" => tr.tr("batch-no-steps"),
                _ => tr.tr("batch-no-folder"),
            });
            let tone = controls::palette(ui).warning;
            ui.add(egui::Label::new(text.size(13.0).color(tone)).wrap());
        }
    }

    /// The folder that is watched.
    fn batch_watch(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let tr = &self.tr;
        controls::heading(ui, &tr.tr("watch-title"), 14.0);
        controls::hint(ui, &tr.tr("watch-hint"));
        let mut on = self.batch.is_watching();
        let mut change = false;
        let text = match &self.batch.watched {
            Some(folder) => file_name(folder),
            None => tr.tr("watch-choose"),
        };
        if ui.add(Button::new(text).icon(Icon::FOLDER)).clicked() {
            self.asset.ask = Some(Ask::BatchWatch);
        }
        if self.batch.watched.is_some() {
            change |= controls::toggle(ui, &mut on, &tr.tr("watch-on")).changed();
            let deep = controls::toggle(ui, &mut self.batch.deep, &tr.tr("step-files-deep"));
            // Begins anew with the folders in it.
            change |= deep.changed() && on;
        }
        if self.batch.is_watching() {
            let p = controls::palette(ui);
            controls::badge(ui, &tr.tr("watch-works"), p.success);
        }
        if change {
            self.batch.stop_watching();
            if on {
                self.watch(&ctx);
            }
        }
    }

    fn batch_items(&mut self, ui: &mut Ui, busy: bool) {
        let tr = &self.tr;
        ui.horizontal(|ui| {
            let count = self.batch.items.len().to_string();
            controls::heading(ui, &tr.tr_args("batch-count", &[("count", &count)]), 14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let some = !busy && !self.batch.items.is_empty();
                let clear = Button::new(tr.tr("batch-clear")).icon(Icon::TRASH);
                if ui.add_enabled(some, clear).clicked() {
                    self.batch.items.clear();
                }
                let folder = Button::new(tr.tr("batch-add-folder")).icon(Icon::FOLDER);
                if ui.add_enabled(!busy, folder).clicked() {
                    self.asset.ask = Some(Ask::BatchAssets);
                }
                let add = Button::new(tr.tr("batch-add")).icon(Icon::PLUS);
                if ui.add_enabled(!busy, add).clicked() {
                    self.asset.ask = Some(Ask::BatchFiles);
                }
            });
        });
        ui.add_space(8.0);
        if self.batch.items.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                controls::heading(ui, &tr.tr("batch-empty"), 16.0);
                controls::hint(ui, &tr.tr("batch-hint"));
            });
            return;
        }
        let board = self.runs.batch.as_ref().filter(|b| b.busy());
        let rows = &self.batch.rows;
        let nodes = board.map_or(0, |b| b.graph.nodes().len());
        let share = |i: usize| {
            let at = rows.1.iter().position(|r| *r == i)?;
            let line = board?.lines.get(at)?;
            (!line.states.is_empty()).then(|| line.share(nodes))
        };
        let count = self.batch.items.len();
        let (mut gone, mut again) = (None, None);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, ROW, count, |ui, seen| {
                for i in seen {
                    let item = &self.batch.items[i];
                    match line(ui, item, share(i), busy, tr) {
                        Some(Wish::Gone) => gone = Some(i),
                        Some(Wish::Again) => again = Some(i),
                        None => {}
                    }
                }
            });
        if let Some(i) = gone {
            self.batch.items.remove(i);
        }
        if let Some(i) = again {
            self.batch.items[i].state = State::Waits;
        }
    }
}

enum Wish {
    Gone,
    Again,
}

/// An asset with its models and how it went.
fn line(ui: &mut Ui, item: &Item, share: Option<f32>, busy: bool, tr: &Localizer) -> Option<Wish> {
    let p = controls::palette(ui);
    let mut wish = None;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW - ui.spacing().item_spacing.y),
        egui::Sense::hover(),
    );
    let edge = egui::Stroke::new(1.0, p.divider());
    let inside = egui::StrokeKind::Inside;
    ui.painter().rect(rect, 8.0, p.surface_raised, edge, inside);
    if let (State::Queued, Some(share)) = (&item.state, share) {
        let bar = egui::Rect::from_min_size(
            rect.left_bottom() + egui::vec2(8.0, -4.0),
            egui::vec2((rect.width() - 16.0) * share, 2.0),
        );
        ui.painter().rect_filled(bar, 1.0, p.accent);
    }
    let inner = rect.shrink2(egui::vec2(12.0, 4.0));
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let builder = egui::UiBuilder::new().max_rect(inner).layout(layout);
    ui.scope_builder(builder, |ui| {
        let name = &item.task.name;
        ui.add_enabled_ui(!busy, |ui| {
            let remove = tr.tr_args("model-remove", &[("slot", name)]);
            if controls::icon_button(ui, Icon::TRASH, &remove, false).clicked() {
                wish = Some(Wish::Gone);
            }
            if matches!(item.state, State::Done(_)) {
                let again = tr.tr_args("batch-again", &[("name", name)]);
                if controls::icon_button(ui, Icon::LOOP, &again, false).clicked() {
                    wish = Some(Wish::Again);
                }
            }
        });
        match &item.state {
            State::Waits => {
                controls::badge(ui, &tr.tr("run-waits"), p.text_muted);
            }
            State::Queued => {
                let text = match share {
                    Some(share) => format!("{:.0}%", share * 100.0),
                    None => tr.tr("batch-waits"),
                };
                controls::badge(ui, &text, p.accent);
            }
            State::Done(files) => {
                let count = files.len().to_string();
                let text = tr.tr_args("run-files", &[("count", &count)]);
                controls::badge(ui, &text, p.success);
                if let Some(folder) = files.first().and_then(|f| f.parent())
                    && controls::icon_button(ui, Icon::FOLDER, &tr.tr("export-show"), false)
                        .clicked()
                {
                    peltit_system::open_path(folder);
                }
            }
            State::Failed(_) => {
                controls::badge(ui, &tr.tr("batch-failed"), p.danger);
            }
        }
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add_space(3.0);
            ui.add(egui::Label::new(name).truncate());
            let (text, tone) = match &item.state {
                State::Failed(fault) => (fault_text(fault, tr), p.danger),
                _ => {
                    let models = item.task.models.iter();
                    let models = models.map(|(slot, file)| {
                        format!("{}: {}", tr.tr(slot_key(*slot)), file_name(file))
                    });
                    (models.collect::<Vec<_>>().join(" · "), p.text_muted)
                }
            };
            let words = egui::RichText::new(&text).size(12.0).color(tone);
            ui.add(egui::Label::new(words).truncate())
                .on_hover_text(text);
        });
    });
    wish
}
