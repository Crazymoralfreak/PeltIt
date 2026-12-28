// SPDX-License-Identifier: Apache-2.0

//! The materials on the Low-Poly: their maps are counted aside after every
//! change, small ones while a slider moves, and shown on the model.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use peltit_bake::{Key, Map};
use peltit_graph::{Baked, Channel, Engine, Failure, Graph, Maps};
use peltit_material::{Layer, Trouble, island, wear};
use peltit_mesh::Scene;
use peltit_project::{Area, Textures, Worn};
use peltit_render::{Coat, LAYERS, Shading, Skin};
use peltit_texture::{Image, normals};

use crate::PeltItApp;
use crate::asset::{Asset, Model, News, file_name};
use crate::bake::{Finished, Overwrite, What, own_file};
use crate::journal::Level as Weight;
use crate::unpack::{Unpack, unpacked};

/// The side of the maps on the screen, and of those while a slider moves.
const SHOWN: u32 = 2048;
const QUICK: u32 = 512;
/// How far a material goes on beyond its islands, for maps of 1024.
const PADDING: u32 = 8;

/// What the maps are made of.
#[derive(Clone, PartialEq)]
pub(crate) struct Order {
    pub layers: Vec<Worn>,
    pub low: u64,
    /// The bake and the level whose maps are used.
    pub bake: Option<(u64, usize)>,
    pub size: u32,
}

/// Why there are no maps.
#[derive(Debug)]
pub enum Fault {
    Layer(Trouble),
    /// The program itself failed.
    Internal,
}

pub struct Dressed {
    skin: Arc<Skin>,
    /// The Low-Poly with tangents, for one without baked maps.
    model: Option<Model>,
    low: u64,
}

/// The baked maps of a tile, with a number for each.
pub(crate) type Prepared = HashMap<Baked, (u64, Arc<Image>)>;

/// What is kept between two runs.
#[derive(Default)]
pub(crate) struct Workshop {
    /// By tile.
    engines: Vec<Engine>,
    /// Of which bake the engines have the maps.
    baked: Option<(u64, usize)>,
}

struct Job {
    number: u64,
    order: Order,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Dress {
    workshop: Arc<Mutex<Workshop>>,
    done: Option<(Order, Dressed)>,
    failed: Option<(Order, Fault)>,
    job: Option<Job>,
    next_job: u64,
    /// The materials while a slider moves; no step of the project yet.
    pub draft: Option<Vec<Worn>>,
    /// The material that is edited.
    pub picked: usize,
    /// Where a node for an image goes on the canvas.
    pub image_at: [f32; 2],
    pub writing: bool,
    /// The look into the packed images, while it is open.
    pub unpack: Option<Unpack>,
    /// One to put into the library.
    pub keep: Option<peltit_material::Draft>,
}

type Covered = Vec<Vec<bool>>;

/// The triangles that a material covers, by part; None if its island is gone.
fn covered(on: &Area, scene: &Scene) -> Option<Covered> {
    let none = || scene.parts.iter().map(|p| vec![false; p.triangles.len()]);
    match on {
        Area::All => Some(none().map(|p| vec![true; p.len()]).collect()),
        Area::Material { name } => {
            let number = scene.materials.iter().position(|m| m == name)? as u32;
            let part = |p: &peltit_mesh::Part| p.materials.iter().map(|m| *m == number).collect();
            Some(scene.parts.iter().map(part).collect())
        }
        Area::Island {
            part,
            triangle,
            shape,
        } => {
            if *shape != peltit_uv::shape(scene) {
                return None;
            }
            let mut out: Covered = none().collect();
            *out.get_mut(*part as usize)? = island(scene.parts.get(*part as usize)?, *triangle);
            Some(out)
        }
    }
}

/// The materials without what the maps do not depend on.
pub(crate) fn bare(layers: &[Worn]) -> Vec<Worn> {
    let mut layers = layers.to_vec();
    for layer in &mut layers {
        layer.name.clear();
        layer.graph = flat(&layer.graph);
    }
    layers
}

/// A graph without the places of its nodes.
pub fn flat(graph: &Graph) -> Graph {
    let mut graph = graph.clone();
    graph.nodes.iter_mut().for_each(|n| n.at = [0.0; 2]);
    graph
}

/// Whether a material has a place on `scene`.
pub fn has_place(on: &Area, scene: &Scene) -> bool {
    match on {
        Area::All => true,
        Area::Material { name } => scene.materials.contains(name),
        Area::Island { shape, .. } => *shape == peltit_uv::shape(scene),
    }
}

pub(crate) fn prepared(done: &Finished, level: usize, tile: u32) -> Prepared {
    let Some(baked) = done.baked(level) else {
        return Prepared::new();
    };
    let Some(tile) = baked.tiles.iter().find(|t| t.number == tile) else {
        return Prepared::new();
    };
    let kinds = [
        (Baked::Ao, Map::Ao),
        (Baked::Curvature, Map::Curvature),
        (Baked::Thickness, Map::Thickness),
        (Baked::Cavity, Map::Cavity),
        (Baked::Normal, Map::Normal),
    ];
    let number = done.stamp * 64 + level as u64;
    let one = |(kind, map)| {
        let image = Arc::clone(tile.map(&Key::Map(map))?);
        let image = if kind == Baked::Normal && baked.settings.flip_y {
            Arc::new(normals::flipped(&image))
        } else {
            image
        };
        Some((kind, (number, image)))
    };
    kinds.into_iter().filter_map(one).collect()
}

/// Counts the maps of every tile and gives them to `take`.
pub(crate) fn count(
    order: &Order,
    scene: &Scene,
    bake: Option<&Finished>,
    shop: &mut Workshop,
    go_on: &dyn Fn() -> bool,
    take: &mut dyn FnMut(u32, Maps) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let worn: Vec<(usize, &Worn, Option<Covered>)> = order
        .layers
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.hidden)
        .filter_map(|(i, w)| match &w.on {
            Area::All => Some((i, w, None)),
            on => Some((i, w, Some(covered(on, scene)?))),
        })
        .collect();
    type On = Box<dyn Fn(u32, u32) -> bool + Sync>;
    let ons: Vec<Option<On>> = worn
        .iter()
        .map(|(_, _, on)| {
            let on = on.clone()?;
            Some(Box::new(move |p: u32, t: u32| {
                let part = on.get(p as usize);
                part.and_then(|p| p.get(t as usize)) == Some(&true)
            }) as On)
        })
        .collect();
    let layers: Vec<Layer<'_>> = worn
        .iter()
        .zip(&ons)
        .map(|((_, w, _), on)| Layer {
            graph: &w.graph,
            times: w.times,
            offset: w.offset,
            adjust: &w.adjust,
            on: on.as_deref(),
        })
        .collect();
    let tiles = tiles(scene);
    let last = tiles.last().copied().unwrap_or(0) as usize;
    if shop.baked != order.bake || shop.engines.len() <= last {
        shop.engines.resize_with(last + 1, Engine::default);
        for (tile, engine) in shop.engines.iter_mut().enumerate() {
            let maps = bake.zip(order.bake);
            let maps = maps.map(|(b, (_, level))| prepared(b, level, tile as u32));
            engine.set_baked(maps.unwrap_or_default());
        }
        shop.baked = order.bake;
    }
    let level = order.bake.map_or(0, |b| b.1);
    let has = |map| {
        let of = match map {
            Baked::Ao => Map::Ao,
            Baked::Curvature => Map::Curvature,
            Baked::Thickness => Map::Thickness,
            Baked::Cavity => Map::Cavity,
            Baked::Normal => Map::Normal,
        };
        let tile = bake.and_then(|b| b.baked(level)?.tiles.first());
        tile.is_some_and(|t| t.map(&Key::Map(of)).is_some())
    };
    let padding = (order.size * PADDING / 1024).max(2);
    for tile in tiles {
        let Some(engine) = shop.engines.get_mut(tile as usize) else {
            continue;
        };
        let maps = wear(
            engine,
            &layers,
            scene,
            (tile, order.size, padding),
            &has,
            go_on,
        );
        let maps = maps.map_err(|mut t| {
            // Hidden ones were left out.
            t.layer = worn.get(t.layer).map_or(0, |w| w.0);
            Fault::Layer(t)
        })?;
        take(tile, maps)?;
    }
    Ok(())
}

/// The tiles of UDIM that the model uses, from 0.
pub(crate) fn tiles(scene: &Scene) -> Vec<u32> {
    let uvs = scene.parts.iter().flat_map(|p| &p.uvs);
    let mut out: Vec<u32> = uvs
        .filter_map(|[a, b, c]| {
            let middle = (*a + *b + *c) / 3.0;
            let (x, y) = (middle.x.floor(), -middle.y.floor());
            let known = (0.0..10.0).contains(&x) && (0.0..10.0).contains(&y);
            known.then_some((x + y * 10.0) as u32)
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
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

fn make(
    order: &Order,
    low: &Model,
    bake: Option<&Finished>,
    old: Option<Model>,
    shop: &mut Workshop,
    go_on: &dyn Fn() -> bool,
) -> Result<Dressed, Fault> {
    let last = tiles(&low.scene).last().copied().unwrap_or(0) as usize;
    let side = order.size as usize;
    let mut images: Vec<Vec<u8>> = Vec::new();
    count(order, &low.scene, bake, shop, go_on, &mut |tile, maps| {
        // Between two tiles there may be some that are not used.
        images.resize(tile as usize * LAYERS, vec![0; side * side * 4]);
        images.extend(layers_of(&maps, order.size));
        Ok(())
    })?;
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

    /// Puts a material on the model. One for the same place gives way, and
    /// one for the whole model lies under those of its parts.
    pub fn put_on(&mut self, name: String, graph: Graph, on: Area) {
        if self.model(peltit_project::Slot::Low).is_none() {
            return;
        }
        if self.history.now().uv().is_none() && !self.has_file_uv() {
            self.start_uv(peltit_uv::Cut::default());
        }
        let mut picked = 0;
        self.change_worn(|layers| {
            let same = layers.iter().position(|l| l.on == on);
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

    fn wanted(&self) -> Option<Order> {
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
        let layers = bare(layers);
        // A node that is only moved about changes no map.
        let quick = self.dress.draft.is_some() && layers != bare(project.materials());
        Some(Order {
            layers,
            low: low.number,
            bake,
            size: if quick { most.min(QUICK) } else { most },
        })
    }

    /// Runs in every frame: starts to count once something has changed.
    pub fn tend_dress(&mut self, ctx: &egui::Context) {
        // A slider that was let go makes one step of all its places.
        if self.dress.draft.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            let draft = self.dress.draft.take().unwrap_or_default();
            self.change_worn(|layers| *layers = draft);
        }
        if self.worn().is_empty() {
            self.dress.cancel();
            self.dress.failed = None;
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
        let same = |o: &Order| {
            self.dress.done.as_ref().is_some_and(|d| d.0 == *o)
                || self.dress.failed.as_ref().is_some_and(|f| f.0 == *o)
                || self.dress.job.as_ref().is_some_and(|j| j.order == *o)
        };
        // While a slider moves, each small picture is finished: else none
        // would ever be seen.
        if self.dress.draft.is_some() && self.dress.job.is_some() {
            return;
        }
        let Some(order) = self.wanted().filter(|o| !same(o)) else {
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
            order: order.clone(),
            cancelled: Arc::clone(&cancelled),
        });
        let bake = self.fitting().cloned();
        let old = self.dress.model(&low).cloned();
        let shop = Arc::clone(&self.dress.workshop);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let go_on = || !cancelled.load(Ordering::Relaxed);
            let work = || {
                // What it keeps is whole even after a panic.
                let mut shop = shop.lock().unwrap_or_else(PoisonError::into_inner);
                make(&order, &low, bake.as_deref(), old, &mut shop, &go_on)
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or(Err(Fault::Internal));
            let _ = send.send(News::Dressed(number, Box::new(result)));
            wake.request_repaint();
        });
    }

    pub(crate) fn dress_news(&mut self, number: u64, result: Result<Dressed, Fault>) {
        let Some(job) = self.dress.job.take_if(|j| j.number == number) else {
            return;
        };
        match result {
            Ok(done) => {
                self.dress.failed = None;
                self.dress.done = Some((job.order, done));
            }
            Err(fault) => self.dress.failed = Some((job.order, fault)),
        }
    }
}

/// The files of the textures: the end of the name, what is in it, and
/// whether it has 16 bits.
enum Part {
    Channel(Channel),
    Packed(usize),
}

fn channel_end(channel: Channel) -> &'static str {
    match channel {
        Channel::BaseColor => "BaseColor",
        Channel::Metallic => "Metallic",
        Channel::Roughness => "Roughness",
        Channel::Normal => "Normal",
        Channel::Ao => "AO",
        Channel::Height => "Height",
        Channel::Emissive => "Emissive",
    }
}

/// Which files there are for one tile. What a packed image holds does not
/// come a second time.
fn parts(layers: &[Worn], how: &Textures) -> Vec<(String, Part)> {
    let used = |c| layers.iter().any(|l| l.graph.output(c).is_some());
    let packed = |c| {
        let fills = how.packed.iter().flat_map(|s| &s.channels);
        let mut held = fills.filter_map(|f| match f {
            peltit_material::Fill::Map { channel, .. } => Some(*channel),
            peltit_material::Fill::Value { .. } => None,
        });
        held.any(|h| h == c)
    };
    let mut out: Vec<(String, Part)> = Channel::ALL
        .into_iter()
        .filter(|c| match c {
            Channel::BaseColor | Channel::Normal => true,
            Channel::Emissive => used(*c),
            Channel::Height => used(*c) && !packed(*c),
            c => !packed(*c),
        })
        .map(|c| (channel_end(c).to_owned(), Part::Channel(c)))
        .collect();
    let all = how.packed.iter().enumerate();
    out.extend(all.map(|(i, s)| (s.name.clone(), Part::Packed(i))));
    out
}

fn texture_files(
    scene: &Scene,
    folder: &Path,
    name: &str,
    parts: &[(String, Part)],
) -> Vec<PathBuf> {
    let tiles = tiles(scene);
    let many = tiles.last().is_some_and(|t| *t > 0);
    let one = |tile: u32, end: &str| {
        let tile = if many {
            format!(".{}", 1001 + tile)
        } else {
            String::new()
        };
        folder.join(format!("{name}_{end}{tile}.png"))
    };
    let all = tiles.iter();
    all.flat_map(|t| parts.iter().map(move |p| one(*t, &p.0)))
        .collect()
}

impl Asset {
    /// Packs small maps of the first tile, and shows what is in them.
    pub fn look_into(&mut self, ctx: &egui::Context) {
        let (Some(mut order), Some(low)) = (self.wanted(), self.low().cloned()) else {
            return;
        };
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
                let bake = bake.as_deref();
                let go_on = || true;
                let mut take = |_, maps: Maps| {
                    if out.is_none() {
                        out = Some(unpacked(&schemes, &maps)?);
                    }
                    Ok(())
                };
                count(&order, &low.scene, bake, &mut shop, &go_on, &mut take)?;
                out.ok_or(Fault::Internal)
            };
            let parts = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            crate::unpack::answer(&to, parts.unwrap_or(Err(Fault::Internal)));
            wake.request_repaint();
        });
    }
}

impl PeltItApp {
    /// Counts the textures in their full size and writes them to `folder`.
    pub(crate) fn write_textures(&mut self, ctx: &egui::Context, folder: PathBuf, sure: bool) {
        let asset = &mut self.asset;
        let Some(mut order) = asset.wanted() else {
            return;
        };
        let (Some(low), how) = (asset.low().cloned(), asset.history.now().textures()) else {
            return;
        };
        let bake = asset.fitting().cloned();
        let baked = bake.as_ref().and_then(|b| b.baked(0));
        let size = how.size.or(baked.map(|b| b.settings.size));
        order.size = size.unwrap_or(SHOWN);
        order.bake = bake.as_ref().map(|b| (b.stamp, 0));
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
                    bake.as_deref(),
                    &mut shop,
                    &|| true,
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

fn write_part(
    file: &Path,
    part: &Part,
    maps: &Maps,
    how: &Textures,
) -> Result<(), peltit_texture::Error> {
    match part {
        Part::Channel(channel) => {
            let Some(image) = maps.get(channel) else {
                return Ok(());
            };
            let deep = matches!(channel, Channel::Normal | Channel::Height);
            if *channel == Channel::Normal && how.flip_y {
                return normals::flipped(image).write_png(file, deep);
            }
            image.write_png(file, deep)
        }
        Part::Packed(i) => match how.packed.get(*i) {
            Some(scheme) => scheme.pack(maps)?.write_png(file, false),
            None => Ok(()),
        },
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
