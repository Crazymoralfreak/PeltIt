// SPDX-License-Identifier: Apache-2.0

//! The models of the asset. Files are read, checked and repaired by threads
//! of their own; the window only takes the results.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use peltit_mesh::{Error, Finding, Format, Frame, Keep, Repair, Repaired, Scene, simplify};
use peltit_project::{History, Slot, Source};
use peltit_render::{Shading, Surface};
pub use peltit_work::files::{file_name, is_network, slot_from_name};
use peltit_work::source::{mend, read_all};

use crate::bake::{Bake, Finished, Picture};
use crate::dress::{Dress, Dressed};
use crate::export::{Export, Shipped};
use crate::journal::{Event, Level};
use crate::unwrap::{Unwrapped, Uv};
use crate::view3d::View3d;
use crate::{Page, PeltItApp};

/// Models kept for undo beside those in use, and their triangles in all.
const CACHED: usize = 8;
const CACHED_TRIANGLES: usize = 10_000_000;

pub fn slot_key(slot: Slot) -> &'static str {
    match slot {
        Slot::High => "slot-high",
        Slot::Low => "slot-low",
        Slot::Cage => "slot-cage",
        Slot::Decals => "slot-decals",
    }
}

/// A model with all that is worked out from it once.
#[derive(Clone)]
pub struct Model {
    pub source: Source,
    pub scene: Arc<Scene>,
    pub surface: Arc<Surface>,
    /// By part.
    pub findings: Arc<Vec<Vec<Finding>>>,
    /// Counts the models of this run, so a view knows a new one.
    pub number: u64,
}

fn next_number() -> u64 {
    static NUMBER: AtomicU64 = AtomicU64::new(1);
    NUMBER.fetch_add(1, Ordering::Relaxed)
}

impl Model {
    pub fn new(source: Source, scene: Scene) -> Self {
        let (surface, findings) = std::thread::scope(|s| {
            let findings = s.spawn(|| scene.parts.iter().map(peltit_mesh::check).collect());
            let surface = Surface::new(&scene);
            (surface, findings.join().unwrap_or_default())
        });
        Self {
            source,
            scene: Arc::new(scene),
            surface: Arc::new(surface),
            findings: Arc::new(findings),
            number: next_number(),
        }
    }

    /// The same model with a UV of its own in `scene`.
    pub fn with_uv(&self, scene: Scene) -> Self {
        let mut findings = Vec::clone(&self.findings);
        for list in &mut findings {
            list.retain(|f| f.fault != peltit_mesh::Fault::NoUv);
        }
        Self {
            source: self.source.clone(),
            surface: Arc::new(Surface::new(&scene)),
            scene: Arc::new(scene),
            findings: Arc::new(findings),
            number: next_number(),
        }
    }

    /// `scene`, a copy of this model, with the tangents of its UV for a
    /// normal map.
    pub fn dressed(&self, scene: Arc<Scene>) -> Self {
        use rayon::prelude::*;
        let parts = scene.parts.par_iter();
        let tangents: Vec<_> = parts.map(peltit_bake::tangents).collect();
        let same = Arc::ptr_eq(&scene, &self.scene);
        Self {
            source: self.source.clone(),
            surface: Arc::new(Surface::with_tangents(&scene, &tangents)),
            findings: if same {
                Arc::clone(&self.findings)
            } else {
                Arc::default()
            },
            scene,
            number: next_number(),
        }
    }

    /// Whether a repair would change something. What was made simpler is
    /// repaired before that, or not at all.
    pub fn repairable(&self) -> bool {
        self.source.repair.is_none()
            && self.source.reduce.is_none()
            && self
                .findings
                .iter()
                .flatten()
                .any(|f| f.fault != peltit_mesh::Fault::NoUv)
    }
}

/// A repaired model that waits for a yes.
pub struct Proposal {
    pub slot: Slot,
    pub model: Model,
    pub done: Repaired,
}

pub struct Job {
    number: u64,
    source: Source,
    /// The place a model of the project is read for; None when the user
    /// opens a new one.
    fills: Option<Slot>,
    pub repair: bool,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// The place it reads a model of the project for.
    pub fn fills(&self) -> Option<Slot> {
        self.fills
    }

    pub fn file(&self) -> String {
        file_name(&self.source.path)
    }
}

pub enum News {
    /// The files picked in the dialog, and what for.
    Picked(Vec<PathBuf>, Ask),
    Unwrapped(u64, Box<Result<Unwrapped, peltit_uv::Error>>),
    Baked(u64, Box<Result<Finished, peltit_bake::Error>>),
    Picture(Arc<Picture>),
    Dressed(u64, Box<Result<Dressed, peltit_work::dress::Fault>>),
    /// The folder of the maps, and how many files are in it now.
    MapsWritten(PathBuf, Result<usize, String>),
    Exported(Box<(Shipped, Result<(), String>)>),
    /// How the UV of the file of a Low-Poly lies.
    Measured(u64, Box<peltit_uv::Layout>),
    /// Where to write the Low-Poly; None when the dialog was closed.
    MeshAs(Option<PathBuf>),
    MeshWritten(PathBuf, Result<(), Error>),
    Read {
        job: u64,
        slot: Option<Slot>,
        result: Box<Result<Model, Error>>,
    },
    Repaired {
        job: u64,
        proposal: Box<Proposal>,
        /// The model it was made from.
        from: u64,
    },
    /// The project file to read, picked in the dialog.
    ProjectPicked(PathBuf),
    ProjectRead(
        PathBuf,
        Box<Result<peltit_project::Loaded, peltit_project::Error>>,
    ),
    /// Where to save; None when the dialog was closed.
    SaveAs(Option<PathBuf>),
}

/// A dialog of the system to open at the end of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Models for a place, or for any.
    Models(Option<Slot>),
    /// More models for the map of the Low-Poly.
    More,
    /// The file to write the Low-Poly to.
    Export,
    /// The folder to write the maps to.
    Maps,
    /// The folder to write the textures of the materials to.
    Textures,
    /// Textures to bring to the new UV.
    Transfers(peltit_bake::From),
    DecalColor,
    DecalNormal,
    /// Files, a folder or a photo for the library of materials.
    Materials,
    MaterialFolder,
    Photo,
    /// Sets of brushes or pictures for new ones, and where to write a set.
    Brushes,
    BrushesAs,
    /// The folder where ComfyUI is.
    ComfyFolder,
    /// Where neural networks are downloaded to.
    ModelsFolder,
    /// Where `sbsrender` of Adobe is.
    SubstanceTool,
    /// Where PixelIt is.
    PixelItTool,
    /// Where to write the add-on for Blender.
    AddonAs,
    /// Where to write the material that is picked in the library.
    MaterialAs,
    /// A normal map for the tool, one to lay on it, and where to write it.
    NormalMap,
    NormalDetail,
    NormalAs,
    /// A texture to be made larger, and where to write it.
    Enlarge,
    EnlargeAs,
    /// Where to write the picture or the film of the asset.
    ShowAs,
    /// An image for a node, or for a new one on the canvas.
    NodeImage(Option<u32>),
    /// An image for a channel of the picked material on the model.
    ChannelImage(peltit_graph::Channel),
    /// Models for the batch, a folder with such, the folder to write to and
    /// the one that is watched.
    BatchFiles,
    BatchAssets,
    BatchFolder,
    BatchWatch,
    /// The file or folder of a node of the pipeline.
    StepModel(u32),
    StepFolder(u32),
    /// Recipes for the library, and where to write one.
    RecipeFiles,
    RecipeAs,
    /// A folder that is opened to the assistant.
    AgentFolder,
    /// Where the asset goes for an engine.
    AssetFolder,
}

pub struct Asset {
    pub history: History,
    /// The page of the batch was asked for.
    pub to_batch: bool,
    /// The page of the neural networks was asked for.
    pub to_ai: bool,
    /// Where the project is on the disk.
    pub file: Option<PathBuf>,
    models: [Option<Model>; 4],
    /// Why a model of the project is not here.
    pub troubles: [Option<(Source, String)>; 4],
    /// Models of undone steps, the oldest first.
    cache: Vec<Model>,
    pub shown: Slot,
    pub jobs: Vec<Job>,
    next_job: u64,
    pub proposal: Option<Proposal>,
    pub view: View3d,
    pub uv: Uv,
    pub bake: Bake,
    pub dress: Dress,
    pub paint: crate::paint::Painting,
    pub export: Export,
    /// An example that is being made, and whether that is still to begin.
    pub example: Option<peltit_examples::Example>,
    pub example_asked: bool,
    pub ask: Option<Ask>,
    /// Another one for each project that is opened.
    pub era: u64,
    pub link: crate::link::State,
    /// Asks for the dialog of the link with Blender.
    pub to_link: bool,
    /// Asks for a map in PixelIt.
    pub touch: Option<crate::touch_up::Wish>,
    pub news: (Sender<News>, Receiver<News>),
}

impl Default for Asset {
    fn default() -> Self {
        Self {
            history: History::default(),
            to_batch: false,
            to_ai: false,
            file: None,
            models: [None, None, None, None],
            troubles: [None, None, None, None],
            cache: Vec::new(),
            shown: Slot::Low,
            jobs: Vec::new(),
            next_job: 0,
            proposal: None,
            view: View3d::default(),
            uv: Uv::default(),
            bake: Bake::default(),
            dress: Dress::default(),
            paint: Default::default(),
            export: Export::default(),
            example: None,
            example_asked: false,
            ask: None,
            era: 0,
            link: Default::default(),
            to_link: false,
            touch: None,
            news: channel(),
        }
    }
}

impl Asset {
    /// An asset with one model that is in no file.
    pub fn with(slot: Slot, model: Model) -> Self {
        let mut project = peltit_project::Project::default();
        project.set_source(slot, Some(model.source.clone()));
        let mut asset = Self {
            history: History::opened(project),
            shown: slot,
            ..Self::default()
        };
        asset.models[slot as usize] = Some(model);
        asset.view.fit = true;
        asset
    }

    /// The same with another model, for the tours.
    pub fn and(mut self, slot: Slot, model: Model) -> Self {
        let mut project = self.history.now().clone();
        project.set_source(slot, Some(model.source.clone()));
        self.history = History::opened(project);
        self.models[slot as usize] = Some(model);
        self
    }

    /// The model in a place, once it is read.
    pub fn model(&self, slot: Slot) -> Option<&Model> {
        self.models[slot as usize].as_ref()
    }

    /// What the view shows: the repaired model while it waits for a yes, the
    /// Low-Poly with its new UV once there is one, dressed in its maps if the
    /// view is to show them.
    pub fn visible(&self) -> Option<&Model> {
        match &self.proposal {
            Some(p) if p.slot == self.shown => Some(&p.model),
            _ if self.shown == Slot::Low => {
                let material = self.view.shading == Shading::Material;
                let dressed = material || self.view.shading == Shading::Skin || self.bake.level > 0;
                let level = self.fitting().filter(|_| dressed);
                let level = level.and_then(|d| d.models.get(self.bake.level));
                let worn = || self.dress.model(self.low()?).filter(|_| material);
                level.or_else(worn).or_else(|| self.low())
            }
            _ => self.model(self.shown),
        }
    }

    fn unmark(&mut self) {
        self.view.marked = None;
        self.view.picked = None;
    }

    pub fn show(&mut self, slot: Slot) {
        if self.shown != slot {
            self.shown = slot;
            self.unmark();
        }
    }

    pub fn remove(&mut self, ctx: &egui::Context, slot: Slot) {
        self.history.change(|p| p.set_source(slot, None));
        self.sync(ctx);
    }

    /// Starts over with another project.
    pub fn replace(&mut self, ctx: &egui::Context, history: History, file: Option<PathBuf>) {
        for job in &self.jobs {
            job.cancel();
        }
        self.jobs.clear();
        self.era += 1;
        self.history = history;
        self.file = file;
        self.troubles = [None, None, None, None];
        self.cache.clear();
        self.models = [None, None, None, None];
        self.shown = Slot::Low;
        self.view.fit = true;
        self.uv.view.fit = true;
        self.sync(ctx);
    }

    fn keep(&mut self, model: Model) {
        self.cache.retain(|m| m.source != model.source);
        self.cache.push(model);
        let mut sum = 0;
        let fit = self
            .cache
            .iter()
            .rev()
            .take(CACHED)
            .take_while(|m| {
                sum += m.scene.triangles();
                sum <= CACHED_TRIANGLES
            })
            .count();
        self.cache.drain(..self.cache.len() - fit);
    }

    /// Brings the models in line with the project: after a step, an undo or
    /// an opened file.
    pub fn sync(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        for slot in Slot::ALL {
            let at = slot as usize;
            let wanted = self.history.now().source(slot);
            let here = self.models[at].as_ref().map(|m| &m.source);
            if here != wanted.as_ref() {
                changed = true;
                if let Some(old) = self.models[at].take() {
                    self.keep(old);
                }
            }
            for job in &self.jobs {
                if job.fills == Some(slot) && Some(&job.source) != wanted.as_ref() {
                    job.cancel();
                }
            }
            if self.troubles[at].as_ref().map(|t| &t.0) != wanted.as_ref() {
                self.troubles[at] = None;
            }
            let Some(source) = wanted.filter(|_| self.models[at].is_none()) else {
                continue;
            };
            if let Some(i) = self.cache.iter().position(|m| m.source == source) {
                self.models[at] = Some(self.cache.remove(i));
                continue;
            }
            let running = |j: &Job| {
                j.fills == Some(slot) && j.source == source && !j.cancelled.load(Ordering::Relaxed)
            };
            if self.troubles[at].is_none() && !self.jobs.iter().any(running) {
                self.read(ctx, source, Some(slot), true, false);
            }
        }
        if changed {
            self.proposal = None;
            self.unmark();
        }
        let project = self.history.now();
        if project.source(self.shown).is_none()
            && let Some(other) = [Slot::Low, Slot::High, Slot::Cage, Slot::Decals]
                .into_iter()
                .find(|s| project.source(*s).is_some())
        {
            self.shown = other;
        }
    }

    /// Makes a step that puts `model` into `slot`; `swap`: what is in Low
    /// turned out to be the High-Poly.
    fn put(&mut self, ctx: &egui::Context, slot: Slot, model: Model, swap: bool) {
        // A changed unit must not lose the model from sight, a second model
        // of a pair must not move the camera.
        let first = self.models.iter().all(Option::is_none);
        let resized = self
            .model(slot)
            .is_some_and(|m| m.source.frame != model.source.frame);
        self.view.fit |= first || resized;
        let source = model.source.clone();
        self.troubles[slot as usize] = None;
        self.history.change(|p| {
            if swap {
                let low = p.source(Slot::Low);
                p.set_source(Slot::High, low);
            }
            p.set_source(slot, Some(source));
        });
        if swap {
            self.models.swap(Slot::High as usize, Slot::Low as usize);
        }
        // One of the same source is stale: the user opened the file again.
        let source = model.source.clone();
        if let Some(old) = self.models[slot as usize].replace(model)
            && old.source != source
        {
            self.keep(old);
        }
        self.proposal = None;
        self.sync(ctx);
        self.shown = slot;
        self.unmark();
    }

    /// The place for a model that was not told one, and whether the model in
    /// Low goes to High for it: a pair is told apart by the number of
    /// triangles.
    fn place(&self, model: &Model) -> (Slot, bool) {
        if let Some(slot) = slot_from_name(&model.source.path) {
            return (slot, false);
        }
        let project = self.history.now();
        match (project.source(Slot::Low), project.source(Slot::High)) {
            (None, _) => (Slot::Low, false),
            (Some(low), None) => {
                let count = |m: &Model| m.scene.triangles();
                let fewer = self
                    .model(Slot::Low)
                    .is_some_and(|m| count(model) < count(m));
                if fewer && slot_from_name(&low.path).is_none() {
                    (Slot::Low, true)
                } else {
                    (Slot::High, false)
                }
            }
            (Some(_), Some(_)) => (self.shown, false),
        }
    }

    pub fn accept(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.proposal.take() {
            self.put(ctx, p.slot, p.model, false);
        }
    }

    pub fn undo(&mut self, ctx: &egui::Context) {
        // A proposal is the last thing done, though not a step yet.
        if self.proposal.take().is_some() {
            self.unmark();
        } else if self.history.undo() {
            self.sync(ctx);
        }
    }

    pub fn redo(&mut self, ctx: &egui::Context) {
        if self.history.redo() {
            self.sync(ctx);
        }
    }

    fn job(&mut self, source: Source, fills: Option<Slot>, repair: bool) -> (u64, Arc<AtomicBool>) {
        self.next_job += 1;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.jobs.push(Job {
            number: self.next_job,
            source,
            fills,
            repair,
            cancelled: Arc::clone(&cancelled),
        });
        (self.next_job, cancelled)
    }

    /// Opens a file for the user. `slot` None finds the place by itself.
    pub fn open(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        slot: Option<Slot>,
        frame: Option<Frame>,
    ) {
        let source = Source {
            frame: frame.or_else(|| Format::of(&path).and_then(Format::guess)),
            path,
            more: Vec::new(),
            repair: None,
            reduce: None,
        };
        self.read(ctx, source, slot, false, false);
    }

    /// Opens a model of another program; the number of its job.
    pub fn read_new(&mut self, ctx: &egui::Context, source: Source, slot: Slot) -> u64 {
        self.forget(&source.path);
        self.read(ctx, source, Some(slot), false, true)
    }

    fn forget(&mut self, path: &Path) {
        self.cache
            .retain(|m| m.source.path != path && !m.source.more.iter().any(|f| f == path));
    }

    /// Another program has written `path` anew. What was made from it is
    /// read again in its place, with all its settings; the number of the job
    /// for `slot`.
    pub fn reread(&mut self, ctx: &egui::Context, path: &Path, slot: Slot) -> Option<u64> {
        self.forget(path);
        let mut out = None;
        for other in Slot::ALL {
            let source = self.history.now().source(other);
            let of = |s: &Source| s.path == path || s.more.iter().any(|f| f == path);
            if let Some(source) = source.filter(of) {
                let job = self.read(ctx, source, Some(other), true, true);
                if other == slot {
                    out = Some(job);
                }
            }
        }
        out
    }

    /// Reads the Low-Poly again with other files on its map.
    pub fn share(&mut self, ctx: &egui::Context, more: Vec<PathBuf>) {
        if let Some(source) = self.history.now().source(Slot::Low) {
            self.read(
                ctx,
                Source { more, ..source },
                Some(Slot::Low),
                false,
                false,
            );
        }
    }

    /// Reads the shown model again in another unit or with another axis up.
    pub fn reframe(&mut self, ctx: &egui::Context, frame: Frame) {
        if let Some(source) = self.history.now().source(self.shown) {
            let source = Source {
                frame: Some(frame),
                repair: None,
                ..source
            };
            self.read(ctx, source, Some(self.shown), false, false);
        }
    }

    /// Reads a model aside. `fill`: the project has it already. `fresh`: the
    /// file has changed since it was read.
    fn read(
        &mut self,
        ctx: &egui::Context,
        source: Source,
        slot: Option<Slot>,
        fill: bool,
        fresh: bool,
    ) -> u64 {
        // The same model with all its triangles saves the reading.
        let whole = Source {
            reduce: None,
            ..source.clone()
        };
        let here = self.models.iter().flatten().chain(&self.cache);
        let here = here
            .filter(|_| source.reduce.is_some() && !fresh)
            .find(|m| m.source == whole)
            .map(|m| Arc::clone(&m.scene));
        let (job, cancelled) = self.job(source.clone(), slot.filter(|_| fill), false);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = guarded(|| {
                // A project of someone else must not reach for the network,
                // which would tell the name of the user.
                let mut files = std::iter::once(&source.path).chain(&source.more);
                if let Some(file) = files.find(|f| fill && is_network(f)) {
                    return Err(Error::Io {
                        file: file.clone(),
                        reason: "network".to_owned(),
                    });
                }
                let stop = || cancelled.load(Ordering::Relaxed);
                let mut scene = match here {
                    Some(scene) => scene,
                    None => Arc::new(read_all(&source, &stop)?),
                };
                if let Some(target) = source.reduce {
                    scene = Arc::new(simplify(&scene, target as usize, Keep::Shape));
                }
                let scene = Arc::unwrap_or_clone(scene);
                let model = Model::new(source, scene);
                if stop() {
                    return Err(Error::Cancelled);
                }
                Ok(model)
            });
            let _ = send.send(News::Read {
                job,
                slot,
                result: Box::new(result),
            });
            wake.request_repaint();
        });
        job
    }

    /// Makes a Low-Poly of about `triangles` from the High-Poly, or changes
    /// how many the one made so has.
    pub fn make_low(&mut self, ctx: &egui::Context, triangles: u32) {
        let project = self.history.now();
        let made = project.source(Slot::Low).filter(|s| s.reduce.is_some());
        let Some(from) = made.or_else(|| project.source(Slot::High)) else {
            return;
        };
        let source = Source {
            reduce: Some(triangles.max(4)),
            ..from
        };
        self.read(ctx, source, Some(Slot::Low), false, false);
    }

    /// Works out a repair of the shown model and proposes it.
    pub fn repair(&mut self, ctx: &egui::Context, what: Repair) {
        let slot = self.shown;
        let Some(model) = self.model(slot).cloned() else {
            return;
        };
        let (job, cancelled) = self.job(model.source.clone(), None, true);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut done = Repaired::default();
            let result = guarded(|| {
                let mut scene = Scene::clone(&model.scene);
                done = mend(&mut scene, what, &|| cancelled.load(Ordering::Relaxed))?;
                let source = Source {
                    repair: Some(what),
                    ..model.source.clone()
                };
                Ok(Model::new(source, scene))
            });
            let news = match result {
                Ok(mended) => News::Repaired {
                    job,
                    from: model.number,
                    proposal: Box::new(Proposal {
                        slot,
                        model: mended,
                        done,
                    }),
                },
                Err(e) => News::Read {
                    job,
                    slot: Some(slot),
                    result: Box::new(Err(e)),
                },
            };
            let _ = send.send(news);
            wake.request_repaint();
        });
    }

    /// Proposes a repair at once, for a small model.
    pub fn repair_now(&mut self, what: Repair) {
        let slot = self.shown;
        let Some(model) = self.model(slot) else {
            return;
        };
        let mut scene = Scene::clone(&model.scene);
        if let Ok(done) = mend(&mut scene, what, &|| false) {
            let source = Source {
                repair: Some(what),
                ..model.source.clone()
            };
            let model = Model::new(source, scene);
            self.proposal = Some(Proposal { slot, model, done });
        }
    }

    fn finish(&mut self, job: u64) -> Option<Job> {
        let at = self.jobs.iter().position(|j| j.number == job)?;
        Some(self.jobs.remove(at))
    }
}

/// A fault of a reader must end its job, not leave it running forever.
fn guarded(work: impl FnOnce() -> Result<Model, Error>) -> Result<Model, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(Error::Damaged("internal error".to_owned())))
}

impl PeltItApp {
    /// Takes files dropped on the window and the news of the threads.
    pub(crate) fn tend_asset(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_owned())
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty() && self.tour.is_none() {
            self.take_dropped(ctx, dropped);
        }
        while let Ok(news) = self.asset.news.1.try_recv() {
            match news {
                News::Picked(files, Ask::More) => {
                    if let Some(source) = self.asset.history.now().source(Slot::Low) {
                        let mut more = source.more;
                        more.extend(files);
                        self.asset.share(ctx, more);
                    }
                }
                News::Picked(
                    files,
                    ask @ (Ask::Materials | Ask::MaterialFolder | Ask::Photo | Ask::MaterialAs),
                ) => self.shelf.picked(ctx, files, ask),
                News::Picked(files, ask @ (Ask::NormalMap | Ask::NormalDetail | Ask::NormalAs)) => {
                    if let Some(file) = files.into_iter().next() {
                        self.normal_picked(ctx, file, ask);
                    }
                }
                News::Picked(files, ask @ (Ask::Enlarge | Ask::EnlargeAs)) => {
                    match files.into_iter().next() {
                        Some(file) if ask == Ask::Enlarge => self.enlarge_picked(ctx, file),
                        Some(file) => self.enlarge_save(ctx, file),
                        None => {}
                    }
                }
                News::Picked(files, Ask::ShowAs) => {
                    files
                        .into_iter()
                        .next()
                        .into_iter()
                        .for_each(|f| self.show_save(f));
                }
                News::Picked(files, Ask::Brushes) => self.brushes_picked(files),
                News::Picked(files, Ask::BrushesAs) => {
                    files.iter().take(1).for_each(|f| self.brushes_save(f));
                }
                News::Picked(files, Ask::ModelsFolder) => {
                    self.models_folder(files.into_iter().next());
                }
                News::Picked(files, Ask::ComfyFolder) => {
                    self.settings.comfy.home = files.into_iter().next();
                    self.describe.forget();
                }
                News::Picked(files, Ask::PixelItTool) => {
                    self.pixelit_picked(files.into_iter().next());
                }
                News::Picked(files, Ask::AddonAs) => {
                    files.into_iter().take(1).for_each(|f| self.save_addon(f));
                }
                News::Picked(files, Ask::SubstanceTool) => {
                    self.settings.substance = files.into_iter().next();
                }
                News::Picked(files, Ask::Models(slot)) => self.open_models(ctx, files, slot),
                News::Picked(files, ask @ (Ask::StepModel(_) | Ask::StepFolder(_))) => {
                    self.step_picked(ctx, files, ask);
                }
                News::Picked(
                    files,
                    ask @ (Ask::BatchFiles | Ask::BatchAssets | Ask::BatchFolder | Ask::BatchWatch),
                ) => self.batch_picked(ctx, files, ask),
                News::Picked(files, ask @ (Ask::RecipeFiles | Ask::RecipeAs)) => {
                    self.recipe_picked(ctx, files, ask);
                }
                News::Picked(files, Ask::AgentFolder) => {
                    files.into_iter().for_each(|f| self.agent_folder(f));
                }
                News::Picked(files, ask) => self.maps_picked(ctx, files, ask),
                News::Unwrapped(job, result) => self.asset.uv_news(job, *result),
                News::Baked(job, result) => {
                    if let Some(event) = self.asset.bake_news(job, *result) {
                        self.note(event);
                    }
                }
                News::Dressed(job, result) => self.asset.dress_news(ctx, job, *result),
                News::Picture(picture) => self.asset.picture_news(picture),
                News::MapsWritten(folder, result) => self.maps_written(&folder, result),
                News::Exported(done) => self.asset_written(done.0, done.1),
                News::Measured(number, layout) => self.asset.measured(number, *layout),
                News::MeshAs(file) => self.write_mesh(ctx, file),
                News::MeshWritten(file, result) => self.mesh_written(&file, result),
                News::ProjectPicked(file) => self.read_project(ctx, file),
                News::ProjectRead(file, result) => self.project_read(ctx, file, *result),
                News::SaveAs(file) => self.save_as(file),
                News::Read { job, slot, result } => {
                    // A job of a project that was closed is not on the list.
                    if let Some(job) = self.asset.finish(job) {
                        let good = result.is_ok();
                        self.model_read(ctx, &job, slot, *result);
                        self.link_read(job.number, good);
                    }
                }
                News::Repaired {
                    job,
                    proposal,
                    from,
                } => {
                    let current = self.asset.model(proposal.slot).map(|m| m.number);
                    if self.asset.finish(job).is_some() && current == Some(from) {
                        self.asset.show(proposal.slot);
                        self.asset.unmark();
                        self.asset.proposal = Some(*proposal);
                    }
                }
            }
        }
        self.asset.tend_uv(ctx);
        self.asset.tend_bake(ctx);
        self.asset.tend_dress(ctx);
        self.tend_export(ctx);
    }

    fn model_read(
        &mut self,
        ctx: &egui::Context,
        job: &Job,
        slot: Option<Slot>,
        result: Result<Model, Error>,
    ) {
        match result {
            Ok(model) => {
                if let Some(slot) = job.fills {
                    self.asset.view.fit |= self.asset.models.iter().all(Option::is_none);
                    if self.asset.history.now().source(slot).as_ref() == Some(&model.source) {
                        self.asset.troubles[slot as usize] = None;
                        let old = self.asset.models[slot as usize].replace(model);
                        if old.is_some() {
                            // It was of the model as it was before.
                            self.asset.proposal.take_if(|p| p.slot == slot);
                            if self.asset.shown == slot {
                                self.asset.unmark();
                            }
                        }
                    } else {
                        self.asset.keep(model);
                    }
                    return;
                }
                self.note(Event::ModelOpened {
                    file: job.file(),
                    triangles: model.scene.triangles().to_string(),
                });
                let (slot, swap) = match slot {
                    Some(slot) => (slot, false),
                    None => self.asset.place(&model),
                };
                self.asset.put(ctx, slot, model, swap);
            }
            // Cancelled by the user: the project still names it.
            Err(Error::Cancelled) => {
                if let Some(slot) = job.fills
                    && self.asset.history.now().source(slot).as_ref() == Some(&job.source)
                {
                    let text = self.tr.tr("model-not-read");
                    self.asset.troubles[slot as usize] = Some((job.source.clone(), text));
                }
            }
            Err(e) => {
                let file = job.file();
                let reason = if matches!(&e, Error::Io { reason, .. } if reason == "network") {
                    self.tr.tr("model-error-network")
                } else {
                    self.reason(&e)
                };
                let text = self
                    .tr
                    .tr_args("model-failed", &[("file", &file), ("reason", &reason)]);
                if let Some(slot) = job.fills {
                    self.asset.troubles[slot as usize] = Some((job.source.clone(), text.clone()));
                }
                self.note(Event::ModelFailed { file, reason });
                self.say(Level::Error, text);
            }
        }
    }

    /// Opens what was dropped or named at the start: models and a project.
    pub(crate) fn open_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let (materials, files): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|f| crate::shelf::is_material(f));
        if !materials.is_empty() {
            self.layouts.open(crate::layout::Panel::Materials);
            self.shelf.take(ctx, materials);
        }
        let is_project = |p: &PathBuf| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(peltit_project::EXTENSION))
        };
        let (projects, models): (Vec<_>, Vec<_>) = files.into_iter().partition(is_project);
        if let Some(project) = projects.into_iter().next() {
            self.leave_for(ctx, crate::project::Next::Open(project));
        } else {
            self.open_models(ctx, models, None);
        }
    }

    pub(crate) fn open_models(
        &mut self,
        ctx: &egui::Context,
        files: Vec<PathBuf>,
        slot: Option<Slot>,
    ) {
        for path in files {
            self.asset.open(ctx, path, slot, None);
        }
    }

    fn mesh_dialog(&self, ctx: &egui::Context, frame: &eframe::Frame) {
        let name = self.asset.history.now().source(Slot::Low);
        let name = name.and_then(|s| Some(s.path.file_stem()?.to_string_lossy().into_owned()));
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title(self.tr.tr("mesh-export"))
            .set_file_name(format!("{}_uv.glb", name.unwrap_or_default()))
            .set_parent(frame);
        for kind in peltit_mesh::write::WRITTEN {
            dialog = dialog.add_filter(kind.to_uppercase(), &[kind]);
        }
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        let file = dialog.save_file();
        std::thread::spawn(move || {
            let file = pollster::block_on(file).map(|f| f.path().to_owned());
            let _ = send.send(News::MeshAs(file));
            wake.request_repaint();
        });
    }

    /// Writes the Low-Poly with its UV; the triangles stay as they are.
    pub(crate) fn write_mesh(&mut self, ctx: &egui::Context, file: Option<PathBuf>) {
        let (Some(mut file), Some(done)) = (file, self.asset.unwrapped()) else {
            return;
        };
        if !peltit_mesh::write::WRITTEN
            .iter()
            .any(|w| file.extension().is_some_and(|e| e.eq_ignore_ascii_case(w)))
        {
            let mut name = file.into_os_string();
            name.push(".glb");
            file = name.into();
        }
        // The project reads this file: with the UV baked in, the same work
        // would be done twice, and an undo could not bring the old one back.
        let sources = Slot::ALL.map(|s| self.asset.history.now().source(s));
        let mut read = sources.iter().flatten().flat_map(|s| {
            let files = std::iter::once(&s.path).chain(&s.more);
            files.map(|f| f.canonicalize().unwrap_or_else(|_| f.clone()))
        });
        let real = file.canonicalize().unwrap_or_else(|_| file.clone());
        if read.any(|f| f == real) {
            let text = self
                .tr
                .tr_args("mesh-export-own", &[("file", &file_name(&file))]);
            self.say(Level::Error, text);
            return;
        }
        let scene = Arc::clone(&done.model.scene);
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || peltit_mesh::write::save(&file, &scene);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(Error::Damaged("internal error".to_owned())));
            let _ = send.send(News::MeshWritten(file, result));
            wake.request_repaint();
        });
    }

    fn mesh_written(&mut self, file: &Path, result: Result<(), Error>) {
        let file = file_name(file);
        match result {
            Ok(()) => {
                let text = self.tr.tr_args("mesh-exported", &[("file", &file)]);
                self.note(Event::ModelWritten { file });
                self.say(Level::Info, text);
            }
            Err(e) => {
                let reason = self.reason(&e);
                let args = [("file", file.as_str()), ("reason", &reason)];
                let text = self.tr.tr_args("mesh-export-failed", &args);
                self.note(Event::WriteFailed { reason });
                self.say(Level::Error, text);
            }
        }
    }

    fn reason(&self, e: &Error) -> String {
        let tr = &self.tr;
        match e {
            Error::Format => tr.tr("model-error-format"),
            Error::Io { reason, .. } => tr.tr_args("model-error-io", &[("reason", reason)]),
            Error::TooLarge(mb) => tr.tr_args("model-error-large", &[("size", &mb.to_string())]),
            Error::Damaged(reason) => tr.tr_args("model-error-damaged", &[("reason", reason)]),
            Error::Extension(name) => tr.tr_args("model-error-extension", &[("name", name)]),
            Error::Empty => tr.tr("model-error-empty"),
            Error::Cancelled => String::new(),
        }
    }

    /// Files go where the open page needs them; recipes know their place.
    fn take_dropped(&mut self, ctx: &egui::Context, dropped: Vec<PathBuf>) {
        let (recipes, files): (Vec<_>, Vec<_>) = dropped
            .into_iter()
            .partition(|f| crate::recipes::is_recipe(f));
        if !recipes.is_empty() {
            self.take_recipes(ctx, recipes);
        }
        if files.is_empty() {
            return;
        }
        if self.page == Page::Batch {
            self.batch_picked(ctx, files, Ask::BatchFiles);
            return;
        }
        if self.page != Page::Pipeline {
            self.page = Page::Asset;
        }
        self.open_files(ctx, files);
    }

    /// Opens the file dialog of the system when a button asked for it. The
    /// dialog is made here, as macOS wants, and waited for aside.
    pub(crate) fn file_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(ask) = self.asset.ask.take() else {
            return;
        };
        if ask == Ask::Export {
            self.mesh_dialog(ctx, frame);
            return;
        }
        let dialog = rfd::AsyncFileDialog::new().set_parent(frame);
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        if matches!(
            ask,
            Ask::Maps
                | Ask::Textures
                | Ask::BatchAssets
                | Ask::BatchFolder
                | Ask::BatchWatch
                | Ask::StepFolder(_)
                | Ask::MaterialFolder
                | Ask::AssetFolder
                | Ask::AgentFolder
                | Ask::ComfyFolder
                | Ask::ModelsFolder
        ) {
            let title = match ask {
                Ask::MaterialFolder => self.tr.tr("shelf-import-folder"),
                Ask::BatchAssets | Ask::BatchWatch => self.tr.tr("batch-models-folder"),
                Ask::StepFolder(_) => self.tr.tr("batch-choose-folder"),
                Ask::AgentFolder => self.tr.tr("access-add"),
                Ask::ComfyFolder => self.tr.tr("comfy-folder"),
                Ask::ModelsFolder => self.tr.tr("ai-folder"),
                _ => self.tr.tr("bake-folder"),
            };
            let folder = dialog.set_title(title).pick_folder();
            std::thread::spawn(move || {
                if let Some(folder) = pollster::block_on(folder) {
                    let _ = send.send(News::Picked(vec![folder.path().to_owned()], ask));
                    wake.request_repaint();
                }
            });
            return;
        }
        if matches!(
            ask,
            Ask::MaterialAs
                | Ask::NormalAs
                | Ask::EnlargeAs
                | Ask::ShowAs
                | Ask::RecipeAs
                | Ask::BrushesAs
                | Ask::AddonAs
        ) {
            let dialog = if ask == Ask::AddonAs {
                dialog
                    .set_title(self.tr.tr("link-addon-save"))
                    .set_file_name(crate::link::ADDON_FILE)
                    .add_filter("Blender", &["zip"])
            } else if ask == Ask::ShowAs {
                let (name, end) = self.show_name();
                dialog
                    .set_title(self.tr.tr("show-title"))
                    .set_file_name(name)
                    .add_filter(end.to_uppercase(), &[end])
            } else if ask == Ask::BrushesAs {
                dialog
                    .set_title(self.tr.tr("shelf-export"))
                    .set_file_name(self.brushes.file_name(&self.tr))
                    .add_filter("PeltIt", &[peltit_paint::KIT_EXTENSION])
            } else if ask == Ask::RecipeAs {
                dialog
                    .set_title(self.tr.tr("shelf-export"))
                    .set_file_name(self.recipe_name())
                    .add_filter("PeltIt", &[peltit_project::RECIPE])
            } else if matches!(ask, Ask::NormalAs | Ask::EnlargeAs) {
                let name = if ask == Ask::NormalAs {
                    self.normal_name()
                } else {
                    self.enlarge_name()
                };
                dialog
                    .set_title(self.tr.tr("normals-save"))
                    .set_file_name(name)
                    .add_filter("PNG", &["png"])
            } else {
                let name = self.shelf.picked_name(&self.tr).unwrap_or_default();
                dialog
                    .set_title(self.tr.tr("shelf-export"))
                    .set_file_name(format!("{name}.peltmat"))
                    .add_filter("PeltIt", &["peltmat"])
            };
            let file = dialog.save_file();
            std::thread::spawn(move || {
                if let Some(file) = pollster::block_on(file) {
                    let _ = send.send(News::Picked(vec![file.path().to_owned()], ask));
                    wake.request_repaint();
                }
            });
            return;
        }
        let images = matches!(
            ask,
            Ask::Transfers(_)
                | Ask::DecalColor
                | Ask::DecalNormal
                | Ask::Photo
                | Ask::NormalMap
                | Ask::Enlarge
                | Ask::NormalDetail
                | Ask::ChannelImage(_)
                | Ask::NodeImage(_)
        );
        let dialog = if ask == Ask::PixelItTool {
            dialog.set_title(self.tr.tr("touch-show"))
        } else if ask == Ask::SubstanceTool {
            dialog.set_title(self.tr.tr("substance-show"))
        } else if ask == Ask::Brushes {
            let mut all = vec![peltit_paint::KIT_EXTENSION];
            all.extend(peltit_texture::EXTENSIONS);
            dialog
                .set_title(self.tr.tr("brush-import"))
                .add_filter(self.tr.tr("brush-files"), &all)
        } else if ask == Ask::Materials {
            dialog
                .set_title(self.tr.tr("shelf-import-files"))
                .add_filter(self.tr.tr("shelf-files"), &crate::shelf::FILES)
        } else if ask == Ask::RecipeFiles {
            dialog
                .set_title(self.tr.tr("shelf-import"))
                .add_filter("PeltIt", &[peltit_project::RECIPE])
        } else if images {
            dialog
                .set_title(self.tr.tr("image-open"))
                .add_filter(self.tr.tr("image-files"), &peltit_texture::EXTENSIONS)
        } else {
            dialog
                .set_title(self.tr.tr("model-open"))
                .add_filter(self.tr.tr("model-files"), &peltit_mesh::EXTENSIONS)
        };
        let files = dialog.pick_files();
        std::thread::spawn(move || {
            if let Some(files) = pollster::block_on(files) {
                let files = files.iter().map(|f| f.path().to_owned()).collect();
                let _ = send.send(News::Picked(files, ask));
                wake.request_repaint();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_file_tells_its_place() {
        for (name, slot) in [
            ("sword_high.fbx", Some(Slot::High)),
            ("Sword-LP.obj", Some(Slot::Low)),
            ("sword_low_cage.obj", Some(Slot::Cage)),
            ("sword_decals.fbx", Some(Slot::Decals)),
            ("меч_low_v2.glb", Some(Slot::Low)),
            ("highway.obj", None),
            ("slow.stl", None),
        ] {
            assert_eq!(slot_from_name(Path::new(name)), slot, "{name}");
        }
    }
}
