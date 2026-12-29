// SPDX-License-Identifier: Apache-2.0

//! The materials on the Low-Poly: their maps are counted aside after every
//! change, small ones while a slider moves, and shown on the model.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use peltit_graph::{Baked, Channel, Failure, Graph, Maps};
use peltit_material::{Patch, Stage};
use peltit_paint::{Body, Marks, Shots};
use peltit_project::{Area, Worn};
use peltit_render::{Block, Coat, LAYERS, Shading, Skin};
pub(crate) use peltit_work::dress::{
    Fault, Order, Prepared, Workshop, bare, count, flat, has_place, parts, prepared, texture_files,
    tiles, write_part,
};

use crate::PeltItApp;
use crate::asset::{Asset, Model, News, file_name};
use crate::bake::{Finished, Overwrite, What, own_file};
use crate::journal::Level as Weight;
use crate::painter::Painter;
use crate::unpack::{Unpack, unpacked};

/// The side of the maps on the screen, and of those while a slider moves.
const SHOWN: u32 = 2048;
const QUICK: u32 = 512;
/// The side of the maps under the brush, if they are written as large.
const FINE: u32 = 4096;
/// How long a frame may take what the brush has drawn.
const ENOUGH: std::time::Duration = std::time::Duration::from_millis(3);
/// The most blocks of a frame: they have to reach the video card too.
const BLOCKS: usize = 128;

pub struct Dressed {
    skin: Arc<Skin>,
    /// The Low-Poly with tangents, for one without baked maps.
    model: Option<Model>,
    low: u64,
    /// The layer for the brush, until its thread takes it.
    stage: Option<Stage>,
    /// The brush was given its layer.
    painted: bool,
}

/// What is to be counted, and which layer the brush needs.
#[derive(Clone, PartialEq)]
struct Task {
    order: Order,
    paint: Option<usize>,
}

struct Job {
    number: u64,
    task: Task,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Dress {
    workshop: Arc<Mutex<Workshop>>,
    done: Option<(Task, Dressed)>,
    failed: Option<(Task, Fault)>,
    job: Option<Job>,
    pub painter: Option<Painter>,
    /// The number of the brush thread that was last told whether to show
    /// how pictures fit, and what it was told.
    doubted: (u64, bool),
    /// The model under the brush, by the number of the Low-Poly.
    body: Option<(u64, Arc<Body>)>,
    /// What the brush has changed since the card has seen the maps: the
    /// tile, and the corners of a rectangle.
    pub fresh: Vec<(u32, [u32; 4])>,
    /// What the brush has drawn and the maps do not have yet.
    late: BTreeMap<Patch, [Block; LAYERS]>,
    last: Patch,
    next_job: u64,
    /// The materials while a slider moves; no step of the project yet.
    pub draft: Option<Vec<Worn>>,
    /// The material that is edited.
    pub picked: usize,
    /// Where a node for an image goes on the canvas.
    pub image_at: [f32; 2],
    pub writing: bool,
    /// Changes when an image of a layer was written anew.
    pub files: u64,
    /// The look into the packed images, while it is open.
    pub unpack: Option<Unpack>,
    /// One to put into the library.
    pub keep: Option<peltit_material::Draft>,
}

/// The four images that the view takes for a tile.
fn layers_of(maps: &Maps, size: u32) -> [Vec<u8>; LAYERS] {
    use rayon::prelude::*;
    let fill = |channels: [(Channel, usize); 3]| {
        let mut out = vec![255u8; size as usize * size as usize * 4];
        for (to, (channel, from)) in channels.into_iter().enumerate() {
            let Some(image) = maps.get(&channel) else {
                continue;
            };
            let n = usize::from(image.channels).max(1);
            let pairs = out.par_chunks_mut(4).zip(image.data.par_chunks(n));
            pairs.for_each(|(p, v)| {
                p[to] = ((u32::from(v[from.min(n - 1)]) + 128) / 257) as u8;
            });
        }
        out
    };
    let three = |c| fill([(c, 0), (c, 1), (c, 2)]);
    [
        three(Channel::BaseColor),
        fill([
            (Channel::Ao, 0),
            (Channel::Roughness, 0),
            (Channel::Metallic, 0),
        ]),
        three(Channel::Normal),
        three(Channel::Emissive),
    ]
}

/// The rectangles that hold all `blocks` of a tile, given by their corners.
fn joined(mut blocks: Vec<(u32, [u32; 4])>) -> Vec<(u32, [u32; 4])> {
    // First along the rows, then rows of the same width.
    let mut out: Vec<(u32, [u32; 4])> = Vec::new();
    blocks.sort_by_key(|(t, b)| (*t, b[1], b[0]));
    for (tile, b) in blocks {
        match out.last_mut() {
            Some((t, l)) if *t == tile && (l[1], l[3], l[2]) == (b[1], b[3], b[0]) => l[2] = b[2],
            _ => out.push((tile, b)),
        }
    }
    out.sort_by_key(|(t, b)| (*t, b[0], b[2], b[1]));
    let rows = std::mem::take(&mut out);
    for (tile, b) in rows {
        match out.last_mut() {
            Some((t, l)) if *t == tile && (l[0], l[2], l[3]) == (b[0], b[2], b[1]) => l[3] = b[3],
            _ => out.push((tile, b)),
        }
    }
    out
}

/// Whether two orders differ only in the strokes of `layer`.
fn only_strokes(a: &Order, b: &Order, layer: usize) -> bool {
    let rest = |o: &Order| (o.low, o.bake, o.size, o.layers.len());
    rest(a) == rest(b)
        && a.layers
            .iter()
            .zip(&b.layers)
            .enumerate()
            .all(|(i, (a, b))| {
                i == layer && without_strokes(a) == without_strokes(b) || i != layer && a == b
            })
}

/// The layers without what the brush has left on them.
pub fn unpainted(layers: &[Worn]) -> Vec<Worn> {
    layers.iter().map(without_strokes).collect()
}

fn without_strokes(layer: &Worn) -> Worn {
    let mut out = layer.clone();
    out.look.marks = Marks::default();
    out
}

/// The surface and the images of the textures in their full size, or as
/// large as a card is sure to hold.
pub fn whole(
    mut order: Order,
    low: &Model,
    bake: Option<&Finished>,
    go_on: &dyn Fn() -> bool,
) -> Result<(Arc<peltit_render::Surface>, Skin), Fault> {
    let most = match tiles(&low.scene).last() {
        None | Some(0) => 4096,
        Some(1..=3) => 2048,
        _ => 1024,
    };
    order.size = order.size.min(most);
    let shop = &mut Workshop::default();
    let done = make(&order, None, low, bake, None, shop, go_on)?;
    // The maps want the tangents they were baked with.
    let baked = bake.and_then(|b| b.models.first());
    let model = done.model.as_ref().or(baked).unwrap_or(low);
    let surface = Arc::clone(&model.surface);
    let skin = Arc::into_inner(done.skin).ok_or(Fault::Internal)?;
    Ok((surface, skin))
}

fn make(
    order: &Order,
    paint: Option<usize>,
    low: &Model,
    bake: Option<&Finished>,
    old: Option<Model>,
    shop: &mut Workshop,
    go_on: &dyn Fn() -> bool,
) -> Result<Dressed, Fault> {
    let last = tiles(&low.scene).last().copied().unwrap_or(0) as usize;
    let side = order.size as usize;
    let mut images: Vec<Vec<u8>> = Vec::new();
    let mut stage = Stage::default();
    count(
        order,
        &low.scene,
        bake.map(|b| &*b.set),
        shop,
        go_on,
        paint.map(|layer| (layer, &mut stage)),
        &mut |tile, maps| {
            // Between two tiles there may be some that are not used.
            images.resize(tile as usize * LAYERS, vec![0; side * side * 4]);
            images.extend(layers_of(&maps, order.size));
            Ok(())
        },
    )?;
    images.resize((last + 1) * LAYERS, vec![0; side * side * 4]);
    let coat = Coat::Material { flip_y: false };
    let skin = Skin::new(coat, order.size, images).ok_or(Fault::Internal)?;
    let model = bake
        .is_none()
        .then(|| old.unwrap_or_else(|| low.dressed(Arc::clone(&low.scene))));
    Ok(Dressed {
        skin: Arc::new(skin),
        model,
        low: low.number,
        stage: Some(stage).filter(|s| !s.is_empty()),
        painted: false,
    })
}

impl Dress {
    pub fn skin(&self) -> Option<&Arc<Skin>> {
        self.done.as_ref().map(|d| &d.1.skin)
    }

    /// `low` with the tangents that the maps need.
    pub fn model(&self, low: &Model) -> Option<&Model> {
        let done = self.done.as_ref().filter(|d| d.1.low == low.number);
        done.and_then(|d| d.1.model.as_ref())
    }

    pub fn body(&self, low: &Model) -> Option<&Arc<Body>> {
        let body = self.body.as_ref().filter(|b| b.0 == low.number);
        body.map(|b| &b.1)
    }

    /// Takes what the brush has drawn since the last frame.
    fn take_strokes(&mut self) {
        let (Some(painter), Some((_, done))) = (&self.painter, &mut self.done) else {
            return;
        };
        // A newer picture of a block takes the place of the older one.
        self.late.extend(painter.news());
        if self.late.is_empty() {
            return;
        }
        // No one else holds it, so nothing is copied.
        let skin = Arc::make_mut(&mut done.skin);
        // What a huge brush leaves is shown over several frames, so that the
        // window stays smooth.
        let start = std::time::Instant::now();
        for _ in 0..BLOCKS {
            if start.elapsed() > ENOUGH {
                break;
            }
            // In turn, so that no place waits while others change again.
            let after = (Bound::Excluded(self.last), Bound::Unbounded);
            let next = self.late.range(after).next().map(|(patch, _)| *patch);
            let next = next.and_then(|patch| self.late.remove_entry(&patch));
            let Some((patch, blocks)) = next.or_else(|| self.late.pop_first()) else {
                break;
            };
            self.last = patch;
            for (i, block) in blocks.iter().enumerate() {
                let image = patch.tile as usize * LAYERS + i;
                skin.patch(image, [patch.x, patch.y], block);
            }
            let [wide, high] = blocks[0].size();
            let to = [patch.x, patch.y, patch.x + wide, patch.y + high];
            self.fresh.push((patch.tile, to));
        }
        self.fresh = joined(std::mem::take(&mut self.fresh));
        self.fresh.dedup();
    }

    /// How many frames the maps are behind the hand, about.
    #[cfg(test)]
    pub fn behind(&self) -> u64 {
        let waiting = self.painter.as_ref().map_or(0, Painter::waiting);
        waiting + self.late.len().div_ceil(BLOCKS) as u64
    }

    pub fn working(&self) -> bool {
        self.job.is_some()
    }

    pub fn fault(&self) -> Option<&Fault> {
        self.failed.as_ref().map(|f| &f.1)
    }

    fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl Asset {
    /// The materials as they are shown now.
    pub fn worn(&self) -> &[Worn] {
        match &self.dress.draft {
            Some(draft) => draft,
            None => self.history.now().materials(),
        }
    }

    /// Changes the materials as one step.
    pub fn change_worn(&mut self, change: impl FnOnce(&mut Vec<Worn>)) {
        self.dress.draft = None;
        let mut layers = self.history.now().materials().to_vec();
        change(&mut layers);
        layers.truncate(Worn::MOST);
        self.dress.picked = self.dress.picked.min(layers.len().saturating_sub(1));
        if layers != self.history.now().materials() {
            self.history.change(|p| p.set_materials(layers));
        }
    }

    /// Without a UV nothing can lie on the model.
    pub fn need_uv(&mut self) {
        if self.history.now().uv().is_none() && !self.has_file_uv() {
            self.start_uv(peltit_uv::Cut::default());
        }
    }

    /// Puts a material on the model. One for the same place gives way, and
    /// one for the whole model lies under those of its parts.
    pub fn put_on(&mut self, name: String, graph: Graph, on: Area) {
        if self.model(peltit_project::Slot::Low).is_none() {
            return;
        }
        self.need_uv();
        let mut picked = 0;
        self.change_worn(|layers| {
            let whole = |l: &Worn| l.on == on && !l.look.ink && l.look.mask.is_none();
            let same = layers.iter().position(whole);
            picked = match same {
                Some(i) => {
                    (layers[i].name, layers[i].graph) = (name, graph);
                    // It was tuned for the other one.
                    layers[i].adjust.clear();
                    i
                }
                None if on == Area::All => {
                    layers.insert(0, Worn::new(name, graph, on));
                    0
                }
                None if layers.len() < Worn::MOST => {
                    layers.push(Worn::new(name, graph, on));
                    layers.len() - 1
                }
                None => layers.len() - 1,
            };
        });
        self.dress.picked = picked;
        self.show(peltit_project::Slot::Low);
        self.view.shading = Shading::Material;
    }

    /// Takes materials that a card or the canvas has changed: while the
    /// pointer is down they are only shown.
    pub fn edit_worn(&mut self, ui: &egui::Ui, layers: Vec<Worn>) {
        if ui.input(|i| i.pointer.any_down()) {
            self.dress.draft = Some(layers);
            ui.ctx().request_repaint();
        } else {
            self.change_worn(|l| *l = layers);
        }
    }

    /// Sets the image of a node of the picked material, or adds one.
    pub fn node_image(&mut self, node: Option<u32>, file: PathBuf) {
        let (picked, at) = (self.dress.picked, self.dress.image_at);
        self.change_worn(|layers| {
            let Some(layer) = layers.get_mut(picked) else {
                return;
            };
            match node.and_then(|id| layer.graph.node_mut(id)) {
                Some(node) => {
                    if let peltit_graph::Op::Image { path, .. } = &mut node.op {
                        *path = file;
                    }
                }
                None => {
                    let op = peltit_graph::Op::Image {
                        path: file,
                        kind: peltit_graph::ImageKind::Color,
                    };
                    layer.graph.add(op, &[], at);
                }
            }
        });
    }

    fn wanted(&self) -> Option<Task> {
        let project = self.history.now();
        let layers = self.worn();
        let ready = project.uv().is_none() || self.unwrapped().is_some();
        let low = self.low().filter(|_| ready && !layers.is_empty())?;
        if low.scene.parts.iter().all(|p| p.uvs.is_empty()) {
            return None;
        }
        let bake = self.fitting();
        let bake = bake.map(|b| (b.stamp, b.owner(self.bake.level)));
        let most = match tiles(&low.scene).last() {
            None | Some(0) => SHOWN,
            Some(1..=3) => SHOWN / 2,
            Some(4..=15) => SHOWN / 4,
            _ => SHOWN / 8,
        };
        // Under the brush the maps are as fine as they will be written.
        let how = project.textures();
        let written = how.size.or(project.bake().map(|b| b.size));
        let paint = self.paint.on.then_some(self.dress.picked);
        let most = if paint.is_some() && most == SHOWN && written >= Some(FINE) {
            FINE
        } else {
            most
        };
        let layers = bare(layers);
        // A node that is only moved about changes no map, and strokes are
        // drawn at once.
        let quick = self.dress.draft.is_some()
            && unpainted(&layers) != unpainted(&bare(project.materials()));
        let order = Order {
            layers,
            low: low.number,
            bake,
            size: if quick { most.min(QUICK) } else { most },
            files: self.dress.files,
        };
        Some(Task { order, paint })
    }

    /// Runs in every frame: starts to count once something has changed.
    pub fn tend_dress(&mut self, ctx: &egui::Context) {
        self.dress.take_strokes();
        if !self.dress.late.is_empty() {
            ctx.request_repaint();
        }
        // A slider that was let go makes one step of all its places.
        if self.dress.draft.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            let draft = self.dress.draft.take().unwrap_or_default();
            self.change_worn(|layers| *layers = draft);
        }
        if self.worn().is_empty() {
            self.dress.cancel();
            self.dress.failed = None;
            self.dress.painter = None;
            if self.dress.done.take().is_some() {
                // The images may be large; a job may still hold the shop.
                self.dress.workshop = Arc::default();
                if self.view.shading == Shading::Material {
                    self.view.shading = Shading::Plain;
                }
            }
            return;
        }
        // Nothing sees it, so it can wait.
        if self.view.shading != Shading::Material {
            return;
        }
        let wanted = self.wanted();
        let dress = &mut self.dress;
        // Only strokes have changed: the thread of the brush has the rest.
        if let (Some(task), Some((done, _)), Some(painter), None) =
            (&wanted, &mut dress.done, &dress.painter, &dress.job)
            && *done != *task
            && done.paint == task.paint
            && only_strokes(&done.order, &task.order, painter.layer)
        {
            if let Some(layer) = task.order.layers.get(painter.layer) {
                painter.go_to(shown_marks(&layer.look.marks, self.paint.doubt));
            }
            *done = task.clone();
        }
        // The pictures of a layer, or how well they fit together.
        let looks = (dress.painter.as_ref()).map_or((0, false), |p| (p.number, self.paint.doubt));
        if dress.doubted != looks && dress.job.is_none() {
            // A new thread shows the pictures as they are.
            if (looks.1 || dress.doubted.0 == looks.0)
                && let (Some((done, _)), Some(painter)) = (&dress.done, &dress.painter)
                && let Some(layer) = done.order.layers.get(painter.layer)
            {
                painter.go_to(shown_marks(&layer.look.marks, looks.1));
            }
            dress.doubted = looks;
        }
        let same = |t: &Task| {
            let (done, painter) = (self.dress.done.as_ref(), &self.dress.painter);
            let ready = |d: &Dressed| t.paint.is_none() || painter.is_some() || !d.painted;
            done.is_some_and(|d| d.0 == *t && ready(&d.1))
                || self.dress.failed.as_ref().is_some_and(|f| f.0 == *t)
                || self.dress.job.as_ref().is_some_and(|j| j.task == *t)
        };
        // While a slider moves, each small picture is finished: else none
        // would ever be seen.
        if self.dress.draft.is_some() && self.dress.job.is_some() {
            return;
        }
        let Some(task) = wanted.filter(|t| !same(t)) else {
            return;
        };
        let Some(low) = self.low().cloned() else {
            return;
        };
        self.dress.cancel();
        self.dress.next_job += 1;
        let number = self.dress.next_job;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.dress.job = Some(Job {
            number,
            task: task.clone(),
            cancelled: Arc::clone(&cancelled),
        });
        let bake = self.fitting().cloned();
        let old = self.dress.model(&low).cloned();
        let shop = Arc::clone(&self.dress.workshop);
        let painter = self.dress.painter.take();
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let go_on = || !cancelled.load(Ordering::Relaxed);
            let work = || {
                // What it keeps is whole even after a panic.
                let mut shop = shop.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(painter) = painter {
                    shop.studio.give(painter.end());
                }
                let (order, paint) = (&task.order, task.paint);
                make(order, paint, &low, bake.as_deref(), old, &mut shop, &go_on)
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or(Err(Fault::Internal));
            let _ = send.send(News::Dressed(number, Box::new(result)));
            wake.request_repaint();
        });
    }

    pub(crate) fn dress_news(
        &mut self,
        ctx: &egui::Context,
        number: u64,
        result: Result<Dressed, Fault>,
    ) {
        let Some(job) = self.dress.job.take_if(|j| j.number == number) else {
            return;
        };
        match result {
            Ok(mut done) => {
                self.dress.failed = None;
                self.dress.fresh.clear();
                self.dress.late.clear();
                if let (Some(stage), Some(layer)) = (done.stage.take(), job.task.paint) {
                    self.dress.painter = Painter::new(stage, layer, ctx.clone());
                    let body = self.dress.painter.as_ref().map(|p| Arc::clone(&p.body));
                    self.dress.body = body.map(|b| (done.low, b));
                    done.painted = true;
                }
                self.dress.done = Some((job.task, done));
            }
            Err(fault) => self.dress.failed = Some((job.task, fault)),
        }
    }
}

/// The marks as the view shows them.
fn shown_marks(marks: &Marks, doubt: bool) -> Marks {
    let mut out = marks.clone();
    if !doubt {
        return out;
    }
    for (i, mark) in marks.0.iter().enumerate() {
        if let peltit_paint::What::Shots(shots) = &mark.what {
            let mut mark = (**mark).clone();
            mark.what = peltit_paint::What::Shots(Shots {
                doubt: true,
                ..shots.clone()
            });
            out = out.changed(i, Some(mark));
        }
    }
    out
}

impl Asset {
    /// Packs small maps of the first tile, and shows what is in them.
    pub fn look_into(&mut self, ctx: &egui::Context) {
        let (Some(task), Some(low)) = (self.wanted(), self.low().cloned()) else {
            return;
        };
        let mut order = task.order;
        order.size = crate::unpack::SIDE;
        let bake = self.fitting().cloned();
        let schemes = self.history.now().textures().packed;
        let to = Arc::default();
        self.dress.unpack = Some(Unpack(Arc::clone(&to)));
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let work = || {
                let mut shop = Workshop::default();
                let mut out = None;
                let bake = bake.as_deref().map(|b| &*b.set);
                let go_on = || true;
                let mut take = |_, maps: Maps| {
                    if out.is_none() {
                        out = Some(unpacked(&schemes, &maps)?);
                    }
                    Ok(())
                };
                count(&order, &low.scene, bake, &mut shop, &go_on, None, &mut take)?;
                out.ok_or(Fault::Internal)
            };
            let parts = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            crate::unpack::answer(&to, parts.unwrap_or(Err(Fault::Internal)));
            wake.request_repaint();
        });
    }
}

impl Asset {
    /// What the textures in their full size are made of.
    pub fn whole_order(&self) -> Option<(Order, Model, Option<Arc<Finished>>)> {
        let mut order = self.wanted()?.order;
        let (low, how) = (self.low().cloned()?, self.history.now().textures());
        let bake = self.fitting().cloned();
        let baked = bake.as_ref().and_then(|b| b.baked(0));
        order.size = how.size.or(baked.map(|b| b.settings.size)).unwrap_or(SHOWN);
        order.bake = bake.as_ref().map(|b| (b.stamp, 0));
        Some((order, low, bake))
    }
}

impl PeltItApp {
    /// Counts the textures in their full size and writes them to `folder`.
    pub(crate) fn write_textures(&mut self, ctx: &egui::Context, folder: PathBuf, sure: bool) {
        let asset = &mut self.asset;
        let Some((order, low, bake)) = asset.whole_order() else {
            return;
        };
        let how = asset.history.now().textures();
        let parts = parts(&order.layers, &how);
        let files = texture_files(&low.scene, &folder, &asset.maps_name(), &parts);
        if let Some(own) = own_file(files.iter(), &asset.read_files()) {
            let file = file_name(own);
            let text = self.tr.tr_args("bake-write-own", &[("file", &file)]);
            self.say(Weight::Error, text);
            return;
        }
        let count_old = files.iter().filter(|f| f.exists()).count();
        if count_old > 0 && !sure {
            asset.bake.overwrite = Some(Overwrite {
                folder,
                count: count_old,
                what: What::Textures,
            });
            return;
        }
        asset.dress.writing = true;
        let (send, wake) = (asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || {
                // One of its own: the one of the view keeps its small maps.
                let mut shop = Workshop::default();
                let mut left = files.iter();
                let mut reason = None;
                let done = count(
                    &order,
                    &low.scene,
                    bake.as_deref().map(|b| &*b.set),
                    &mut shop,
                    &|| true,
                    None,
                    &mut |_, maps| {
                        for (_, part) in &parts {
                            let Some(file) = left.next() else { break };
                            if let Err(e) = write_part(file, part, &maps, &how) {
                                reason = Some(format!("{}: {e}", file_name(file)));
                                return Err(Fault::Internal);
                            }
                        }
                        Ok(())
                    },
                );
                match (done, reason) {
                    (_, Some(reason)) => Err(reason),
                    (Err(Fault::Layer(t)), _) => Err(t.failure.to_string()),
                    (Err(Fault::Internal), _) => Err("internal error".to_owned()),
                    (Ok(()), None) => Ok(files.len()),
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or_else(|_| Err("internal error".to_owned()));
            let _ = send.send(News::MapsWritten(folder, result));
            wake.request_repaint();
        });
    }
}

/// What the maps of a material lack, in the words of the window.
pub fn fault_text(fault: &Fault, layers: &[Worn], tr: &peltit_i18n::Localizer) -> String {
    let Fault::Layer(trouble) = fault else {
        return tr.tr("material-error-internal");
    };
    let name = layers.get(trouble.layer).map_or("", |l| l.name.as_str());
    match &trouble.failure {
        Failure::NotBaked { map, .. } => {
            let map = match map {
                Baked::Ao => "AO",
                Baked::Curvature => "Curvature",
                Baked::Thickness => "Thickness",
                Baked::Cavity => "Cavity",
                Baked::Normal => "Normal",
            };
            tr.tr_args("material-error-baked", &[("name", name), ("map", map)])
        }
        Failure::Input(_) => tr.tr_args("material-error-input", &[("name", name)]),
        Failure::Image(e) => {
            let reason = e.to_string();
            tr.tr_args(
                "material-error-image",
                &[("name", name), ("reason", &reason)],
            )
        }
        Failure::Cancelled | Failure::Graph(_) => tr.tr("material-error-internal"),
    }
}

/// The changes of a channel that change nothing are not kept.
pub fn tidy(adjust: &mut BTreeMap<Channel, peltit_material::Adjust>) {
    adjust.retain(|_, a| *a != peltit_material::Adjust::default());
}
