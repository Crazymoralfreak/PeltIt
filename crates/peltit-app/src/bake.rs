// SPDX-License-Identifier: Apache-2.0

//! Baking in the window. The project says how the maps are made; they are
//! made when the user asks, by a thread, and the last ones stay in sight
//! until the new ones are ready.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use peltit_bake::{Baked, Baker, Error, From, Input, Key, Map, Match, Paint, Reach, Settings};
use peltit_mesh::{Keep, Scene, simplify};
use peltit_project::{Levels, Slot};
use peltit_render::{Coat, Shading, Skin};
use peltit_texture::Image;

use crate::asset::{Ask, Asset, Model, News, file_name};
use crate::brush::Brush;
use crate::journal::{Event, Level as Weight};
use crate::maps_view::MapsView;
use crate::{PeltItApp, batch};

/// What the panel of the maps and the skin of the model show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// How far the rays went, and where they hit nothing.
    Heat,
    Map(Key),
}

/// A small picture of a map.
pub struct Thumb {
    pub shown: Shown,
    pub size: [usize; 2],
    pub pixels: Vec<u8>,
}

/// The Low-Poly or a simpler copy of it.
pub struct Level {
    /// The part of the triangles that was asked for.
    share: f32,
    /// None: it uses the maps of the first level.
    pub baked: Option<Baked>,
    /// With the tangents of its maps.
    pub model: Model,
}

/// The maps of all levels.
pub struct Finished {
    /// Counts the bakes of this run.
    pub stamp: u64,
    pub draft: bool,
    /// The settings of the project it answers.
    wanted: (Settings, Option<Levels>),
    /// The numbers of the models it was made from.
    base: u64,
    low: u64,
    others: [Option<u64>; 3],
    pub levels: Vec<Level>,
    pub thumbs: Vec<Thumb>,
}

impl Finished {
    /// The maps that level `i` uses.
    pub fn baked(&self, i: usize) -> Option<&Baked> {
        let own = self.levels.get(i).and_then(|l| l.baked.as_ref());
        own.or_else(|| self.levels.first()?.baked.as_ref())
    }

    /// The place of the level whose maps level `i` uses.
    pub fn owner(&self, i: usize) -> usize {
        let own = self.levels.get(i).is_some_and(|l| l.baked.is_some());
        if own { i } else { 0 }
    }

    /// The mesh of a level, with a map in its vertex colours if the settings
    /// want that.
    pub(crate) fn scene(&self, i: usize) -> Option<Scene> {
        let level = self.levels.get(i)?;
        let baked = self.baked(i)?;
        Some(match baked.settings.vertex {
            Some(map) => {
                let mut own = baked.clone();
                own.input.low = Arc::clone(&level.model.scene);
                own.painted(map)
            }
            None => (*level.model.scene).clone(),
        })
    }
}

/// All that a bake needs, so it can run anywhere.
pub struct Order {
    /// The Low-Poly with the UV of the maps.
    pub low: Model,
    pub input: Input,
    pub settings: Settings,
    pub levels: Option<Levels>,
    pub draft: bool,
    base: u64,
    others: [Option<u64>; 3],
}

impl Order {
    /// An order for a model of its own, outside of the project.
    pub fn alone(low: Model, input: Input, settings: Settings, levels: Option<Levels>) -> Self {
        Self {
            base: low.number,
            low,
            input,
            settings,
            levels,
            draft: false,
            others: [None; 3],
        }
    }
}

/// Bakes the maps of all levels.
pub fn make(
    order: Order,
    baker: &mut Baker,
    last: Option<&Finished>,
    progress: peltit_bake::Progress<'_>,
) -> Result<Finished, Error> {
    static STAMP: AtomicU64 = AtomicU64::new(1);
    let wanted = (order.settings.clone(), order.levels.clone());
    let quick = |s: &Settings| if order.draft { s.draft() } else { s.clone() };
    let settings = quick(&order.settings);
    let shares: Vec<f32> = match &order.levels {
        // The draft is there to look at the cage and the seams.
        Some(l) if !order.draft => l.shares.clone(),
        _ => Vec::new(),
    };
    let own = order.levels.as_ref().is_some_and(|l| l.bake);
    let count = if own { shares.len() + 1 } else { 1 } as f32;
    let first = last.and_then(|l| l.levels.first()?.baked.as_ref());
    let baked = baker.bake(&order.input, &settings, first, &|x| progress(x / count))?;
    let dressed = order.low.dressed(Arc::clone(&order.low.scene));
    let mut levels = vec![Level {
        share: 1.0,
        baked: Some(baked),
        model: dressed,
    }];
    let whole = order.low.scene.triangles() as f32;
    for (i, share) in shares.into_iter().enumerate() {
        // The same mesh again, so its maps can be used again too.
        let old = last
            .filter(|l| l.low == order.low.number)
            .and_then(|l| l.levels.iter().skip(1).find(|l| l.share == share));
        let model = match old {
            Some(old) => old.model.clone(),
            None => {
                let target = (whole * share).round() as usize;
                let scene = simplify(&order.low.scene, target, Keep::Surface);
                order.low.dressed(Arc::new(scene))
            }
        };
        let baked = if own {
            let input = Input {
                low: Arc::clone(&model.scene),
                old: None,
                cage: None,
                ..order.input.clone()
            };
            let mut settings = settings.clone();
            // These know the triangles of the first level only; the UV is
            // the same, so its textures fit.
            settings.transfers.retain(|t| t.from == From::High);
            settings.paint = Paint::default();
            let before = (i + 1) as f32;
            let step = |x| progress((before + x) / count);
            let last = old.and_then(|o| o.baked.as_ref());
            Some(baker.bake(&input, &settings, last, &step)?)
        } else if progress(1.0) {
            None
        } else {
            return Err(Error::Cancelled);
        };
        levels.push(Level {
            share,
            baked,
            model,
        });
    }
    let mut done = Finished {
        stamp: STAMP.fetch_add(1, Ordering::Relaxed),
        draft: order.draft,
        wanted,
        base: order.base,
        low: order.low.number,
        others: order.others,
        levels,
        thumbs: Vec::new(),
    };
    done.thumbs = thumbs(&done);
    Ok(done)
}

fn thumbs(done: &Finished) -> Vec<Thumb> {
    const SIDE: u32 = 128;
    let baked = done.levels.first().and_then(|l| l.baked.as_ref());
    let Some((baked, tile)) = baked.and_then(|b| Some((b, b.tiles.first()?))) else {
        return Vec::new();
    };
    let mut out: Vec<Thumb> = tile
        .maps
        .iter()
        .map(|(key, image)| {
            let (w, h, pixels) = image.preview(SIDE);
            Thumb {
                shown: Shown::Map(key.clone()),
                size: [w as usize, h as usize],
                pixels,
            }
        })
        .collect();
    let (side, pixels) = heat(&tile.heat, baked.settings.size, SIDE);
    out.push(Thumb {
        shown: Shown::Heat,
        size: [side as usize; 2],
        pixels,
    });
    out
}

/// The share of the colour scale a ray may use; the rest is for misses.
const HEAT_TOP: f32 = 0.8;

/// The colour of a way of the rays, from 0 to 1 of the reach.
pub fn way_colour(t: f32) -> egui::Color32 {
    peltit_ui_kit::heat_colour(t * HEAT_TOP)
}

/// Where a ray hit nothing.
pub fn miss_colour() -> egui::Color32 {
    peltit_ui_kit::heat_colour(1.0)
}

/// The heat map as RGBA, no side longer than `most`: each pixel is the worst
/// of those it stands for, so a single miss is still seen.
fn heat(from: &[u8], size: u32, most: u32) -> (u32, Vec<u8>) {
    use rayon::prelude::*;
    let step = size.div_ceil(most.max(1)).max(1);
    let side = size.div_ceil(step);
    let colours: Vec<[u8; 4]> = (0..=255u8)
        .map(|v| match v {
            peltit_bake::EMPTY => [0; 4],
            peltit_bake::MISS => miss_colour().to_array(),
            v => way_colour(f32::from(v - 2) / 253.0).to_array(),
        })
        .collect();
    let mut out = vec![0u8; side as usize * side as usize * 4];
    let rows = out.par_chunks_mut(side as usize * 4).enumerate();
    rows.for_each(|(y, row)| {
        for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut worst = peltit_bake::EMPTY;
            let (x0, y0) = (x as u32 * step, y as u32 * step);
            for y in y0..(y0 + step).min(size) {
                for x in x0..(x0 + step).min(size) {
                    let v = from.get((y * size + x) as usize).copied();
                    worst = match (worst, v.unwrap_or(peltit_bake::EMPTY)) {
                        (peltit_bake::MISS, _) | (_, peltit_bake::MISS) => peltit_bake::MISS,
                        (a, b) => a.max(b),
                    };
                }
            }
            *to = colours[usize::from(worst)];
        }
    });
    (side, out)
}

/// What a picture is of: the bake, the level and the map.
type Subject = (u64, usize, Shown);

/// A map ready for the screen.
pub struct Picture {
    pub of: Subject,
    pub skin: Arc<Skin>,
}

impl Picture {
    fn new(done: &Finished, of: Subject) -> Option<Self> {
        let baked = done.levels.get(of.1)?.baked.as_ref()?;
        let last = baked.tiles.iter().map(|t| t.number).max()?;
        let most = match last {
            0 => 4096,
            1..=3 => 2048,
            4..=15 => 1024,
            _ => 512,
        };
        let one = |number: u32| -> Option<(u32, Vec<u8>)> {
            let tile = baked.tiles.iter().find(|t| t.number == number)?;
            match &of.2 {
                Shown::Heat => Some(heat(&tile.heat, baked.settings.size, most)),
                Shown::Map(key) => {
                    let (side, _, pixels) = tile.map(key)?.preview(most);
                    Some((side, pixels))
                }
            }
        };
        let tiles: Vec<_> = (0..=last).map(one).collect();
        let size = tiles.iter().flatten().next()?.0;
        let blank = || vec![0; size as usize * size as usize * 4];
        let tiles = tiles.into_iter().map(|t| t.map_or_else(blank, |t| t.1));
        let coat = match of.2 {
            Shown::Map(Key::Map(Map::Normal)) => Coat::Normal {
                flip_y: baked.settings.flip_y,
            },
            _ => Coat::Flat,
        };
        let skin = Skin::new(coat, size, tiles.collect())?;
        Some(Self {
            of,
            skin: Arc::new(skin),
        })
    }
}

/// Why there are no maps.
#[derive(Debug)]
pub enum Trouble {
    Bake(Error),
    /// The unwrap that the bake waited for failed.
    Unwrap,
    /// A model of the project could not be read.
    Model(Slot),
}

struct Job {
    number: u64,
    draft: bool,
    cancelled: Arc<AtomicBool>,
    /// The share that is done, by a thousand.
    done: Arc<AtomicU32>,
}

/// Files that wait for a yes, because others are in their place.
pub struct Overwrite {
    pub folder: PathBuf,
    pub count: usize,
    pub what: What,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum What {
    Maps,
    /// The textures of the materials.
    Textures,
    /// All that goes to an engine.
    Asset,
}

pub struct Bake {
    pub done: Option<Arc<Finished>>,
    /// A bake that waits for the models or the UV; true for a draft.
    asked: Option<bool>,
    job: Option<Job>,
    next_job: u64,
    baker: Arc<Mutex<Baker>>,
    pub trouble: Option<Trouble>,
    /// The level that is shown.
    pub level: usize,
    pub shown: Shown,
    pub picture: Option<Arc<Picture>>,
    drawing: Option<Subject>,
    /// A bake that the next ones are compared with, and its picture.
    pub kept: Option<Arc<Finished>>,
    pub kept_picture: Option<Arc<Picture>>,
    kept_drawing: Option<Subject>,
    pub brush: Option<Brush>,
    pub view: MapsView,
    pub overwrite: Option<Overwrite>,
    pub writing: bool,
    pub batch: batch::Batch,
}

impl Default for Bake {
    fn default() -> Self {
        Self {
            done: None,
            asked: None,
            job: None,
            next_job: 0,
            baker: Arc::default(),
            trouble: None,
            level: 0,
            shown: Shown::Map(Key::Map(Map::Normal)),
            picture: None,
            drawing: None,
            kept: None,
            kept_picture: None,
            kept_drawing: None,
            brush: None,
            view: MapsView::default(),
            overwrite: None,
            writing: false,
            batch: batch::Batch::default(),
        }
    }
}

impl Bake {
    /// The bake to compare with, once there is a newer one.
    pub fn compared(&self) -> Option<&Arc<Finished>> {
        let stamp = self.done.as_ref()?.stamp;
        self.kept.as_ref().filter(|k| k.stamp != stamp)
    }

    /// Keeps the maps of now to compare later ones with, or lets them go.
    pub fn keep(&mut self) {
        self.kept_picture = None;
        self.kept_drawing = None;
        self.kept = match self.kept {
            Some(_) => None,
            None => self.done.clone(),
        };
    }

    /// The share that is done, while maps are made or waited for.
    pub fn progress(&self) -> Option<f32> {
        match &self.job {
            Some(job) => Some(job.done.load(Ordering::Relaxed) as f32 / 1000.0),
            None => self.asked.map(|_| 0.0),
        }
    }

    /// Whether what is made now is a draft.
    pub fn drafting(&self) -> bool {
        self.job.as_ref().map(|j| j.draft).or(self.asked) == Some(true)
    }

    pub fn cancel(&mut self) {
        self.asked = None;
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn baker(&self) -> Arc<Mutex<Baker>> {
        Arc::clone(&self.baker)
    }

    fn clear(&mut self) {
        self.cancel();
        self.trouble = None;
        self.level = 0;
        self.brush = None;
        self.picture = None;
        self.drawing = None;
        if self.done.take().is_some() {
            self.forget();
        }
    }

    /// Frees what is kept of the models, aside: a bake may still hold it.
    fn forget(&self) {
        let baker = self.baker();
        std::thread::spawn(move || lock(&baker).forget());
    }
}

/// A bake that panicked leaves the baker as it was: it only keeps what is
/// whole.
pub fn lock(baker: &Mutex<Baker>) -> std::sync::MutexGuard<'_, Baker> {
    baker.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Asset {
    /// The Low-Poly with the UV it has now.
    pub fn low(&self) -> Option<&Model> {
        match &self.uv.done {
            Some(done) => Some(&done.model),
            None => self.model(Slot::Low),
        }
    }

    /// The maps, as long as they fit the UV of the Low-Poly.
    pub fn fitting(&self) -> Option<&Arc<Finished>> {
        let low = self.low()?.number;
        self.bake.done.as_ref().filter(|d| d.low == low)
    }

    /// Whether something changed since the maps were made.
    pub fn bake_is_stale(&self) -> bool {
        let project = self.history.now();
        self.bake.done.as_ref().is_some_and(|d| {
            self.fitting().is_none()
                || project.bake() != Some(&d.wanted.0)
                || project.levels() != d.wanted.1.as_ref()
                || self.others() != d.others
        })
    }

    fn others(&self) -> [Option<u64>; 3] {
        [Slot::High, Slot::Cage, Slot::Decals].map(|s| self.model(s).map(|m| m.number))
    }

    pub fn can_bake(&self) -> bool {
        self.model(Slot::Low).is_some() && self.proposal.is_none()
    }

    /// Asks for maps. What is missing for them comes by itself: standard
    /// settings, and a UV if the Low-Poly has none.
    pub fn start_bake(&mut self, draft: bool) {
        if !self.can_bake() {
            return;
        }
        self.show(Slot::Low);
        if self.history.now().uv().is_none() && !self.has_file_uv() {
            self.start_uv(peltit_uv::Cut::default());
        }
        if self.history.now().bake().is_none() {
            let size = self.history.now().uv().map(|s| s.size);
            let how = Settings {
                size: size.unwrap_or(Settings::default().size),
                ..Settings::default()
            };
            self.history.change(|p| p.set_bake(Some(how)));
        }
        self.bake.cancel();
        self.bake.trouble = None;
        self.bake.asked = Some(draft);
        if self.uv.trouble().is_some() {
            self.uv.retry();
        }
    }

    pub fn change_bake(&mut self, change: impl FnOnce(&mut Settings)) {
        let Some(mut how) = self.history.now().bake().cloned() else {
            return;
        };
        change(&mut how);
        self.history.change(|p| p.set_bake(Some(how)));
    }

    /// The reach of the rays twice as long, and a draft to see what it does.
    pub fn extend_reach(&mut self) {
        let last = self.bake.done.as_ref().and_then(|d| d.baked(0));
        let Some(reach) = last.map(|b| b.report.reach) else {
            return;
        };
        self.change_bake(|s| {
            s.reach = Some(Reach {
                front: reach.front * 2.0,
                back: reach.back * 2.0,
            });
        });
        self.start_bake(true);
    }

    /// What the baker needs, once all of it is here.
    fn order(&self, draft: bool) -> Option<Order> {
        let low = self.low()?.clone();
        let base = self.model(Slot::Low)?;
        let project = self.history.now();
        let mut settings = project.bake()?.clone();
        if settings.paint != Paint::default()
            && settings.paint.shape != peltit_uv::shape(&low.scene)
        {
            settings.paint = Paint::default();
        }
        let scene = |slot| self.model(slot).map(|m| Arc::clone(&m.scene));
        let tiles = self.uv.done.as_ref();
        let tiles = tiles.map_or(peltit_uv::MAX_TILES, |d| d.layout.settings.tiles);
        Some(Order {
            input: Input {
                low: Arc::clone(&low.scene),
                old: self.has_file_uv().then(|| Arc::clone(&base.scene)),
                high: scene(Slot::High),
                cage: scene(Slot::Cage),
                decals: scene(Slot::Decals),
                tiles,
            },
            base: base.number,
            low,
            settings,
            levels: project.levels().cloned(),
            draft,
            others: self.others(),
        })
    }

    /// Runs in every frame: starts what was asked for once it can start, and
    /// lets go of maps that belong to nothing.
    pub fn tend_bake(&mut self, ctx: &egui::Context) {
        let Some(base) = self.model(Slot::Low).map(|m| m.number) else {
            if self.bake.done.is_some() || self.bake.job.is_some() {
                self.bake.clear();
            }
            self.bake.trouble = None;
            self.bake.kept = None;
            // The Low-Poly may still be read.
            if !self.jobs.iter().any(|j| j.fills() == Some(Slot::Low)) {
                self.bake.asked = None;
            }
            return;
        };
        if self.bake.done.as_ref().is_some_and(|d| d.base != base) {
            self.bake.clear();
        }
        if let Some(draft) = self.bake.asked {
            self.launch(ctx, draft);
        }
        self.draw_map(ctx);
    }

    fn launch(&mut self, ctx: &egui::Context, draft: bool) {
        let project = self.history.now();
        // An undone step took the settings away.
        if project.bake().is_none() {
            self.bake.asked = None;
            return;
        }
        let missing = Slot::ALL
            .into_iter()
            .find(|s| project.source(*s).is_some() && self.model(*s).is_none());
        if let Some(slot) = missing {
            if self.troubles[slot as usize].is_some() {
                self.bake.asked = None;
                self.bake.trouble = Some(Trouble::Model(slot));
            }
            return;
        }
        if project.uv().is_some() && self.unwrapped().is_none() {
            if self.uv.trouble().is_some() {
                self.bake.asked = None;
                self.bake.trouble = Some(Trouble::Unwrap);
            }
            return;
        }
        let Some(order) = self.order(draft) else {
            return;
        };
        self.bake.asked = None;
        self.bake.next_job += 1;
        let number = self.bake.next_job;
        let job = Job {
            number,
            draft,
            cancelled: Arc::default(),
            done: Arc::default(),
        };
        let (cancelled, share) = (Arc::clone(&job.cancelled), Arc::clone(&job.done));
        self.bake.job = Some(job);
        let (baker, last) = (self.bake.baker(), self.bake.done.clone());
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let progress = |x: f32| {
                share.store((x * 1000.0) as u32, Ordering::Relaxed);
                !cancelled.load(Ordering::Relaxed)
            };
            let result = guarded(|| make(order, &mut lock(&baker), last.as_deref(), &progress));
            let _ = send.send(News::Baked(number, Box::new(result)));
            wake.request_repaint();
        });
    }

    /// Bakes at once, on the processor, for a small model.
    pub fn bake_now(&mut self, draft: bool) {
        if let Some(mut order) = self.order(draft) {
            order.settings.cpu = true;
            let wanted = self.history.now().bake().cloned();
            let baker = self.bake.baker();
            if let (Ok(mut done), Some(wanted)) =
                (make(order, &mut lock(&baker), None, &|_| true), wanted)
            {
                done.wanted.0 = wanted;
                self.take_maps(done);
            }
        }
    }

    fn take_maps(&mut self, done: Finished) {
        let first = self.bake.done.is_none();
        let has = |s: &Shown| done.thumbs.iter().any(|t| t.shown == *s);
        if !has(&self.bake.shown)
            && let Some(thumb) = done.thumbs.first()
        {
            self.bake.shown = thumb.shown.clone();
        }
        self.bake.level = self.bake.level.min(done.levels.len() - 1);
        self.bake.done = Some(Arc::new(done));
        if first {
            self.view.shading = Shading::Skin;
            self.bake.view.fit = true;
        }
    }

    /// The answer of a bake; the finished maps are told in the journal.
    pub(crate) fn bake_news(
        &mut self,
        number: u64,
        result: Result<Finished, Error>,
    ) -> Option<Event> {
        // The answer of a stopped job is stale.
        self.bake.job.take_if(|j| j.number == number)?;
        match result {
            Ok(done) => {
                let report = done.baked(0).map(|b| b.report.clone());
                self.take_maps(done);
                let report = report?;
                Some(Event::Baked {
                    good: format!("{:.1}", report.total().good() * 100.0),
                    seconds: format!("{:.1}", report.seconds),
                    by: report.card.unwrap_or_else(|| "CPU".to_owned()),
                })
            }
            Err(Error::Cancelled) => None,
            Err(e) => {
                let reason = e.to_string();
                self.bake.trouble = Some(Trouble::Bake(e));
                Some(Event::BakeFailed { reason })
            }
        }
    }

    /// Makes the picture of the map that is to be shown, aside.
    fn draw_map(&mut self, ctx: &egui::Context) {
        let Some(done) = self.bake.done.clone() else {
            return;
        };
        if let Some(kept) = self.bake.compared().cloned() {
            let owner = kept.owner(self.bake.level);
            let of = (kept.stamp, owner, self.bake.shown.clone());
            let here = self.bake.kept_picture.as_ref().is_some_and(|p| p.of == of);
            if !here && self.bake.kept_drawing.as_ref() != Some(&of) {
                self.bake.kept_drawing = Some(of.clone());
                self.bake.kept_picture = None;
                self.draw(ctx, kept, of);
            }
        }
        let of = (
            done.stamp,
            done.owner(self.bake.level),
            self.bake.shown.clone(),
        );
        let here = self.bake.picture.as_ref().is_some_and(|p| p.of == of);
        if here || self.bake.drawing.as_ref() == Some(&of) {
            return;
        }
        self.bake.drawing = Some(of.clone());
        self.draw(ctx, done, of);
    }

    fn draw(&self, ctx: &egui::Context, done: Arc<Finished>, of: Subject) {
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(picture) = Picture::new(&done, of) {
                let _ = send.send(News::Picture(Arc::new(picture)));
                wake.request_repaint();
            }
        });
    }

    pub(crate) fn picture_news(&mut self, picture: Arc<Picture>) {
        // Another map may be wanted by now.
        if self.bake.drawing.as_ref() == Some(&picture.of) {
            self.bake.drawing = None;
            self.bake.picture = Some(picture);
        } else if self.bake.kept_drawing.as_ref() == Some(&picture.of) {
            self.bake.kept_drawing = None;
            self.bake.kept_picture = Some(picture);
        }
    }

    /// The name of the files of the maps: that of the Low-Poly without what
    /// tells its place.
    pub(crate) fn maps_name(&self) -> String {
        let source = self.history.now().source(Slot::Low);
        source.map_or_else(String::new, |s| asset_name(&s.path))
    }

    /// The files the project reads: nothing may be written over them.
    pub fn read_files(&self) -> Vec<PathBuf> {
        let project = self.history.now();
        let mut out: Vec<PathBuf> = Slot::ALL
            .into_iter()
            .filter_map(|s| project.source(s))
            .flat_map(|s| std::iter::once(s.path).chain(s.more))
            .collect();
        if let Some(how) = project.bake() {
            out.extend(how.transfers.iter().map(|t| t.path.clone()));
            out.extend(how.decal.color.clone());
            out.extend(how.decal.normal.clone());
        }
        let nodes = project.materials().iter().flat_map(|l| &l.graph.nodes);
        out.extend(nodes.filter_map(|n| match &n.op {
            peltit_graph::Op::Image { path, .. } => Some(path.clone()),
            _ => None,
        }));
        out
    }
}

/// `sword` of `sword_low.fbx`.
pub fn asset_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = stem.rfind(|c: char| !c.is_alphanumeric());
    match end {
        Some(at)
            if at > 0 && crate::asset::slot_from_name(Path::new(&stem[at + 1..])).is_some() =>
        {
            stem[..at].to_owned()
        }
        _ => stem.into_owned(),
    }
}

/// A fault must end the job, not leave it running forever.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(Error::Gpu("internal error".to_owned())))
}

/// What goes into a file.
pub enum Content {
    /// The image, and whether it is written with 16 bits.
    Image(Arc<Image>, bool),
    /// The mesh of a level.
    Mesh(usize),
}

/// The files of a bake in `folder`.
pub fn files(done: &Finished, folder: &Path, name: &str) -> Vec<(PathBuf, Content)> {
    let mut out = Vec::new();
    let many = done.levels.len() > 1;
    for (i, level) in done.levels.iter().enumerate() {
        let level_name = if i == 0 {
            name.to_owned()
        } else {
            format!("{name}_LOD{i}")
        };
        if let Some(baked) = &level.baked {
            let mut used: Vec<String> = Vec::new();
            let keys = baked.tiles.first().map(|t| t.maps.iter().map(|m| &m.0));
            for key in keys.into_iter().flatten() {
                // Two images may have the same name in other folders.
                let plain = key.name();
                let mut own = plain.clone();
                let mut n = 2;
                while used.iter().any(|u| u.eq_ignore_ascii_case(&own)) {
                    own = format!("{plain}_{n}");
                    n += 1;
                }
                used.push(own.clone());
                for tile in &baked.tiles {
                    let Some(image) = tile.map(key) else { continue };
                    let end = if baked.tiles.len() > 1 || tile.number > 0 {
                        format!(".{}", 1001 + tile.number)
                    } else {
                        String::new()
                    };
                    let file = folder.join(format!("{level_name}_{own}{end}.png"));
                    out.push((file, Content::Image(Arc::clone(image), key.is_deep())));
                }
            }
        }
        let colours = level
            .baked
            .as_ref()
            .is_some_and(|b| b.settings.vertex.is_some());
        if many || colours {
            let end = if many {
                format!("_LOD{i}")
            } else {
                String::new()
            };
            out.push((folder.join(format!("{name}{end}.glb")), Content::Mesh(i)));
        }
    }
    out
}

/// Writes the files of a bake; each is whole or not there.
pub fn write(done: &Finished, files: &[(PathBuf, Content)]) -> Result<(), String> {
    let fault = |file: &Path, reason: String| format!("{}: {reason}", file_name(file));
    for (file, content) in files {
        match content {
            Content::Image(image, deep) => image
                .write_png(file, *deep)
                .map_err(|e| fault(file, e.to_string()))?,
            Content::Mesh(level) => {
                if let Some(scene) = done.scene(*level) {
                    peltit_mesh::write::save(file, &scene)
                        .map_err(|e| fault(file, e.to_string()))?;
                }
            }
        }
    }
    Ok(())
}

fn real(file: &Path) -> PathBuf {
    file.canonicalize().unwrap_or_else(|_| file.to_owned())
}

/// The first of `files` that is one of `read`.
pub fn own_file<'a>(
    mut files: impl Iterator<Item = &'a PathBuf>,
    read: &[PathBuf],
) -> Option<&'a PathBuf> {
    let read: Vec<PathBuf> = read.iter().map(|f| real(f)).collect();
    files.find(|f| read.contains(&real(f)))
}

impl PeltItApp {
    /// Writes the maps into `folder`; asks first if that replaces files.
    pub(crate) fn write_maps(&mut self, ctx: &egui::Context, folder: PathBuf, sure: bool) {
        let Some(done) = self.asset.bake.done.clone() else {
            return;
        };
        let files = files(&done, &folder, &self.asset.maps_name());
        if let Some(own) = own_file(files.iter().map(|f| &f.0), &self.asset.read_files()) {
            let file = file_name(own);
            let text = self.tr.tr_args("bake-write-own", &[("file", &file)]);
            self.say(Weight::Error, text);
            return;
        }
        let count = files.iter().filter(|f| f.0.exists()).count();
        if count > 0 && !sure {
            self.asset.bake.overwrite = Some(Overwrite {
                folder,
                count,
                what: What::Maps,
            });
            return;
        }
        self.asset.bake.writing = true;
        let (send, wake) = (self.asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || write(&done, &files);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or_else(|_| Err("internal error".to_owned()));
            let _ = send.send(News::MapsWritten(folder, result.map(|()| files.len())));
            wake.request_repaint();
        });
    }

    pub(crate) fn maps_written(&mut self, folder: &Path, result: Result<usize, String>) {
        self.asset.bake.writing = false;
        self.asset.dress.writing = false;
        match result {
            Ok(count) => {
                let (count, name) = (count.to_string(), file_name(folder));
                let args = [("count", count.as_str()), ("folder", name.as_str())];
                let text = self.tr.tr_args("bake-written", &args);
                self.note(Event::MapsWritten {
                    count: count.clone(),
                    folder: folder.display().to_string(),
                });
                self.say(Weight::Info, text);
            }
            Err(reason) => {
                let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                self.note(Event::WriteFailed { reason });
                self.say(Weight::Error, text);
            }
        }
    }

    /// The question whether files may be replaced.
    pub(crate) fn overwrite_dialog(&mut self, ctx: &egui::Context) {
        use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};
        let Some(ask) = &self.asset.bake.overwrite else {
            return;
        };
        let tr = &self.tr;
        let (folder, what) = (ask.folder.clone(), ask.what);
        let text = tr.tr_args(
            "bake-overwrite-text",
            &[
                ("count", &ask.count.to_string()),
                ("folder", &folder.display().to_string()),
            ],
        );
        let (mut yes, mut no) = (false, false);
        let answer = controls::dialog(
            ctx,
            "bake-overwrite",
            &tr.tr("bake-overwrite"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.add(egui::Label::new(text).wrap());
            },
            |ui| {
                let replace = Button::new(tr.tr("bake-replace")).kind(Kind::Primary);
                yes = ui.add(replace).clicked();
                no = ui.add(Button::new(tr.tr("dialog-cancel"))).clicked();
            },
        );
        if yes || no || answer == DialogAnswer::Dismissed {
            self.asset.bake.overwrite = None;
        }
        match what {
            What::Maps if yes => self.write_maps(ctx, folder, true),
            What::Textures if yes => self.write_textures(ctx, folder, true),
            What::Asset if yes => self.write_asset(ctx, true),
            // Or it would ask again after every change.
            What::Asset if self.asset.bake.overwrite.is_none() => self.asset.export.follow = false,
            _ => {}
        }
    }

    /// The buttons of the header: a draft and the maps, or the way to stop.
    pub(crate) fn bake_buttons(&mut self, ui: &mut egui::Ui) {
        use peltit_ui_kit::Icon;
        use peltit_ui_kit::controls::{Button, Kind};
        let asset = &mut self.asset;
        if let Some(share) = asset.bake.progress() {
            let text = format!("{:.0}%", share * 100.0);
            let stop = Button::new(text).icon(Icon::STOP);
            let hint = self.tr.tr("bake-stop");
            let stop = ui.add(stop).on_hover_text(&hint);
            ui.ctx()
                .accesskit_node_builder(stop.id, |n| n.set_label(hint));
            if stop.clicked() {
                asset.bake.cancel();
            }
            ui.spinner();
            return;
        }
        let ready = asset.can_bake();
        let bake = Button::new(self.tr.tr("bake-start"))
            .icon(Icon::BAKE)
            .kind(Kind::Primary);
        let bake = ui.add_enabled(ready, bake);
        crate::tour::mark(&bake, crate::tour::Target::Bake);
        if bake.clicked() {
            asset.start_bake(false);
        }
        let draft = Button::new(self.tr.tr("bake-draft")).icon(Icon::DRAFT);
        let draft = ui.add_enabled(ready, draft);
        crate::tour::mark(&draft, crate::tour::Target::Draft);
        if draft.on_hover_text(self.tr.tr("bake-draft-hint")).clicked() {
            asset.start_bake(true);
        }
    }

    pub(crate) fn maps_picked(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, ask: Ask) {
        let Some(first) = files.first().cloned() else {
            return;
        };
        match ask {
            Ask::Maps => self.write_maps(ctx, first, false),
            Ask::Textures => self.write_textures(ctx, first, false),
            Ask::Transfers(from) => self.asset.change_bake(|s| {
                let new = files.into_iter().map(|path| transfer(path, from));
                s.transfers.extend(new);
                s.transfers.truncate(32);
            }),
            Ask::DecalColor => self.asset.change_bake(|s| s.decal.color = Some(first)),
            Ask::DecalNormal => self.asset.change_bake(|s| s.decal.normal = Some(first)),
            Ask::BatchFiles => self.asset.bake.batch.add(files),
            Ask::AssetFolder => {
                let mut how = self.asset.export_how();
                how.folder = Some(first);
                self.asset.export.edit = None;
                self.asset.history.change(|p| p.set_export(Some(how)));
            }
            Ask::BatchFolder => self.asset.bake.batch.folder = Some(first),
            Ask::NodeImage(node) => self.asset.node_image(node, first),
            Ask::ChannelImage(channel) => self.asset.channel_image(channel, first),
            Ask::Models(_)
            | Ask::More
            | Ask::Export
            | Ask::Materials
            | Ask::MaterialFolder
            | Ask::Photo
            | Ask::SubstanceTool
            | Ask::NormalMap
            | Ask::NormalDetail
            | Ask::NormalAs
            | Ask::MaterialAs => {}
        }
    }
}

/// A texture to bring along, with a guess by its name at what it holds.
fn transfer(path: PathBuf, from: From) -> peltit_bake::Transfer {
    use peltit_bake::Kind;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let kind = if has(&["normal", "nrm", "_n."]) || name.ends_with("_n") {
        Kind::Normal
    } else if has(&["rough", "metal", "occlusion", "height", "mask", "gloss"])
        || ["_ao", "_orm", "_r", "_m"]
            .iter()
            .any(|e| name.ends_with(e))
    {
        Kind::Data
    } else {
        Kind::Color
    };
    let flip_y = kind == Kind::Normal && has(&["directx", "_dx"]);
    peltit_bake::Transfer {
        path,
        kind,
        from,
        flip_y,
    }
}

/// How the matching is called.
pub fn match_key(how: Match) -> &'static str {
    match how {
        Match::All => "bake-match-all",
        Match::Name => "bake-match-name",
        Match::Material => "bake-match-material",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_miss_is_seen_in_a_small_picture() {
        let mut from = vec![40u8; 64 * 64];
        from[64 * 9 + 9] = peltit_bake::MISS;
        from[0] = peltit_bake::EMPTY;
        let (side, pixels) = heat(&from, 64, 16);
        assert_eq!((side, pixels.len()), (16, 16 * 16 * 4));
        let at = (2 * 16 + 2) * 4;
        assert_eq!(pixels[at..at + 4], miss_colour().to_array());
        let near = way_colour(38.0 / 253.0).to_array();
        assert_eq!(pixels[..4], near);
    }

    #[test]
    fn names_of_files_tell_the_asset_and_the_kind() {
        for (file, name) in [
            ("a/sword_low.fbx", "sword"),
            ("Sword-LP.obj", "Sword"),
            ("low.obj", "low"),
            ("box.glb", "box"),
        ] {
            assert_eq!(asset_name(Path::new(file)), name);
        }
        use peltit_bake::Kind;
        for (file, kind, flip) in [
            ("old_BaseColor.png", Kind::Color, false),
            ("old_Roughness.png", Kind::Data, false),
            ("old_Normal_DirectX.tga", Kind::Normal, true),
            ("old_N.png", Kind::Normal, false),
        ] {
            let t = transfer(PathBuf::from(file), From::Old);
            assert_eq!((t.kind, t.flip_y), (kind, flip), "{file}");
        }
    }
}
