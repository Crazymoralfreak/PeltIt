// SPDX-License-Identifier: Apache-2.0

//! One High-Poly, many Low-Polys: each file gets maps of its own with the
//! settings of the project.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;
use peltit_bake::{Error, From, Input, Paint, Settings};
use peltit_i18n::Localizer;
use peltit_mesh::{Format, Frame, Scene};
use peltit_project::{Levels, Slot, Source};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::PeltItApp;
use crate::asset::{Ask, Model, News, file_name};
use crate::bake::{asset_name, files, guarded, lock, own_file, write};
use peltit_work::bake::make;

/// How it goes for a file.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waits,
    /// The share that is done.
    Works(f32),
    /// The share of the pixels that found the High-Poly.
    Done(f32),
    Failed(Fault),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The file could not be read or written, or the maps not made.
    Other(String),
    Bake(String),
    Unwrap,
    /// There is such a file already.
    Exists(String),
}

pub struct Item {
    pub path: PathBuf,
    pub state: State,
}

#[derive(Default)]
pub struct Batch {
    pub open: bool,
    pub items: Vec<Item>,
    pub folder: Option<PathBuf>,
    replace: bool,
    /// Stops the work; None while nothing is done.
    job: Option<(u64, Arc<AtomicBool>)>,
    next_job: u64,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Batch {
    pub fn add(&mut self, files: Vec<PathBuf>) {
        for path in files {
            if !self.items.iter().any(|i| i.path == path) {
                self.items.push(Item {
                    path,
                    state: State::Waits,
                });
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn stop(&self) {
        if let Some((_, cancelled)) = &self.job {
            cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn news(&mut self, job: u64, item: Option<(usize, State)>) {
        if self.job.as_ref().map(|j| j.0) != Some(job) {
            return;
        }
        match item {
            Some((at, state)) => {
                if let Some(item) = self.items.get_mut(at) {
                    item.state = state;
                }
            }
            None => {
                self.job = None;
                for item in &mut self.items {
                    if matches!(item.state, State::Works(_)) {
                        item.state = State::Waits;
                    }
                }
            }
        }
    }
}

/// What all files of a batch share.
struct Common {
    high: Arc<Scene>,
    decals: Option<Arc<Scene>>,
    settings: Settings,
    uv: peltit_uv::Settings,
    levels: Option<Levels>,
    frame: Option<Frame>,
    folder: PathBuf,
    replace: bool,
    /// Files that must not be written over.
    read: Vec<PathBuf>,
}

fn one(
    common: &Common,
    path: &Path,
    baker: &std::sync::Mutex<peltit_bake::Baker>,
    progress: &(dyn Fn(f32) -> bool + Sync),
) -> Result<f32, Fault> {
    let other = |e: String| Fault::Other(e);
    let guess = Format::of(path).and_then(Format::guess);
    let source = Source {
        path: path.to_owned(),
        more: Vec::new(),
        frame: guess.map(|g| common.frame.unwrap_or(g)),
        repair: None,
        reduce: None,
    };
    let stop = || !progress(0.0);
    let scene = peltit_mesh::load(path, source.frame, &stop).map_err(|e| other(e.to_string()))?;
    let raw = Model::new(source, scene);
    let whole = |p: &peltit_mesh::Part| p.uvs.len() == p.triangles.len();
    let has_uv = raw.scene.parts.iter().all(whole);
    let (low, tiles) = if has_uv {
        (raw.clone(), peltit_uv::MAX_TILES)
    } else {
        let step = |x: f32| progress(x * 0.2);
        let layout = peltit_uv::unwrap(&raw.scene, &common.uv, None, &step);
        let layout = layout.map_err(|_| Fault::Unwrap)?;
        let model = raw.with_uv(layout.apply(&raw.scene));
        (model, layout.settings.tiles)
    };
    let input = Input {
        low: Arc::clone(&low.scene),
        old: has_uv.then(|| Arc::clone(&raw.scene)),
        high: Some(Arc::clone(&common.high)),
        cage: None,
        decals: common.decals.clone(),
        tiles,
    };
    let step = |x: f32| progress(0.2 + x * 0.7);
    let done = guarded(|| {
        let levels = common.levels.as_ref();
        make(
            &input,
            &common.settings,
            levels,
            None,
            &mut lock(baker),
            &step,
        )
    });
    let done = done.map_err(|e| match e {
        Error::Cancelled => other(String::new()),
        e => Fault::Bake(e.to_string()),
    })?;
    let files = files(&done, &common.folder, &asset_name(path));
    let mut read = common.read.clone();
    read.push(path.to_owned());
    let there = files.iter().map(|f| &f.0).find(|f| f.exists());
    let taken = own_file(files.iter().map(|f| &f.0), &read).or(there.filter(|_| !common.replace));
    if let Some(file) = taken {
        return Err(Fault::Exists(file_name(file)));
    }
    if !progress(0.9) {
        return Err(other(String::new()));
    }
    write(&done, &files).map_err(other)?;
    Ok(done.baked(0).map_or(0.0, |b| b.report.total().good()))
}

impl PeltItApp {
    pub(crate) fn start_batch(&mut self, ctx: &egui::Context) {
        let asset = &mut self.asset;
        let project = asset.history.now();
        let high = asset.model(Slot::High).map(|m| Arc::clone(&m.scene));
        let (Some(high), Some(folder)) = (high, asset.bake.batch.folder.clone()) else {
            return;
        };
        // Never with other settings than the user sees.
        let Some(mut settings) = project.bake().cloned() else {
            return;
        };
        settings.paint = Paint::default();
        // The old textures belong to the Low-Poly of the project.
        settings.transfers.retain(|t| t.from == From::High);
        let uv = project.uv().map(|s| s.untouched()).unwrap_or_default();
        // Its seams are those of another model.
        let uv = match uv.cut {
            peltit_uv::Cut::Auto { .. } => uv,
            _ => peltit_uv::Settings {
                cut: peltit_uv::Cut::default(),
                ..uv
            },
        };
        let common = Common {
            high,
            decals: asset.model(Slot::Decals).map(|m| Arc::clone(&m.scene)),
            settings,
            uv,
            levels: project.levels().cloned(),
            frame: project.source(Slot::Low).and_then(|s| s.frame),
            folder,
            replace: asset.bake.batch.replace,
            read: asset.read_files(),
        };
        let batch = &mut asset.bake.batch;
        batch.stop();
        batch.next_job += 1;
        let job = batch.next_job;
        let cancelled = Arc::new(AtomicBool::new(false));
        batch.job = Some((job, Arc::clone(&cancelled)));
        let mut work = Vec::new();
        for (i, item) in batch.items.iter_mut().enumerate() {
            if !matches!(item.state, State::Done(_)) {
                item.state = State::Waits;
                work.push((i, item.path.clone()));
            }
        }
        let baker = asset.bake.baker();
        let (send, wake) = (asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let tell = |item| {
                let _ = send.send(News::Batch(job, item));
                wake.request_repaint();
            };
            for (i, path) in work {
                let last = std::sync::atomic::AtomicU32::new(u32::MAX);
                let progress = |x: f32| {
                    // Not more news than there are percents.
                    let percent = (x * 100.0) as u32;
                    if last.swap(percent, Ordering::Relaxed) != percent {
                        tell(Some((i, State::Works(x))));
                    }
                    !cancelled.load(Ordering::Relaxed)
                };
                let work = || one(&common, &path, &baker, &progress);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                let result =
                    result.unwrap_or_else(|_| Err(Fault::Other("internal error".to_owned())));
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                tell(Some((
                    i,
                    match result {
                        Ok(good) => State::Done(good),
                        Err(e) => State::Failed(e),
                    },
                )));
            }
            tell(None);
        });
    }

    pub(crate) fn batch_dialog(&mut self, ctx: &egui::Context) {
        // A dialog of the system or a question may stand over this one.
        if !self.asset.bake.batch.open {
            return;
        }
        let has_high = self.asset.model(Slot::High).is_some();
        let set = self.asset.history.now().bake().is_some();
        let (tr, asset) = (&self.tr, &mut self.asset);
        let (batch, ask) = (&mut asset.bake.batch, &mut asset.ask);
        let busy = batch.busy();
        let mut start = false;
        let ready = has_high && set && batch.folder.is_some() && !batch.items.is_empty();
        let mut stop = false;
        let answer = controls::dialog(
            ctx,
            "batch",
            &tr.tr("batch-title"),
            &tr.tr("dialog-close"),
            560.0,
            |ui| {
                controls::hint(ui, &tr.tr("batch-hint"));
                if !has_high {
                    let p = controls::palette(ui);
                    let text = egui::RichText::new(tr.tr("batch-no-high")).color(p.warning);
                    ui.add(egui::Label::new(text).wrap());
                }
                let mut gone = None;
                for (i, item) in batch.items.iter().enumerate() {
                    if line(ui, item, busy, tr) {
                        gone = Some(i);
                    }
                }
                if let Some(i) = gone {
                    batch.items.remove(i);
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let add = Button::new(tr.tr("batch-add")).icon(Icon::PLUS);
                        if ui.add(add).clicked() {
                            *ask = Some(Ask::BatchFiles);
                        }
                        let text = match &batch.folder {
                            Some(folder) => {
                                let folder = folder.display().to_string();
                                tr.tr_args("batch-folder", &[("folder", &folder)])
                            }
                            None => tr.tr("batch-choose-folder"),
                        };
                        if ui.add(Button::new(text).icon(Icon::FOLDER)).clicked() {
                            *ask = Some(Ask::BatchFolder);
                        }
                    });
                    controls::toggle(ui, &mut batch.replace, &tr.tr("batch-replace"));
                });
            },
            |ui| {
                if busy {
                    stop = ui
                        .add(Button::new(tr.tr("bake-stop")).icon(Icon::STOP))
                        .clicked();
                } else {
                    let button = Button::new(tr.tr("batch-start"))
                        .icon(Icon::BAKE)
                        .kind(Kind::Primary);
                    start = ui.add_enabled(ready, button).clicked();
                }
            },
        );
        if stop {
            batch.stop();
        }
        // The work goes on behind a closed dialog.
        if answer == DialogAnswer::Dismissed {
            batch.open = false;
        }
        if start {
            self.start_batch(ctx);
        }
    }
}

/// A file with its state; true when it is taken off the list.
fn line(ui: &mut egui::Ui, item: &Item, busy: bool, tr: &Localizer) -> bool {
    let p = controls::palette(ui);
    let mut gone = false;
    ui.horizontal(|ui| {
        let name = file_name(&item.path);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                let remove = tr.tr_args("model-remove", &[("slot", &name)]);
                gone = controls::icon_button(ui, Icon::TRASH, &remove, false).clicked();
            });
            match &item.state {
                State::Waits => controls::badge(ui, &tr.tr("batch-waits"), p.text_muted),
                State::Works(x) => {
                    let share = format!("{:.0}%", x * 100.0);
                    controls::badge(ui, &share, p.accent)
                }
                State::Done(good) => {
                    let share = format!("{:.1}", good * 100.0);
                    let tone = if *good > 0.999 { p.success } else { p.warning };
                    controls::badge(ui, &tr.tr_args("bake-good", &[("share", &share)]), tone)
                }
                State::Failed(_) => controls::badge(ui, &tr.tr("batch-failed"), p.danger),
            };
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = egui::Label::new(egui::RichText::new(&name).size(13.0)).truncate();
                ui.add(label).on_hover_text(item.path.display().to_string());
            });
        });
    });
    if let State::Failed(fault) = &item.state {
        let text = match fault {
            Fault::Other(e) | Fault::Bake(e) => tr.tr_args("bake-error-other", &[("reason", e)]),
            Fault::Unwrap => tr.tr("bake-error-unwrap"),
            Fault::Exists(file) => tr.tr_args("batch-exists", &[("file", file)]),
        };
        let text = egui::RichText::new(text).size(13.0).color(p.danger);
        ui.add(egui::Label::new(text).wrap());
    }
    gone
}
