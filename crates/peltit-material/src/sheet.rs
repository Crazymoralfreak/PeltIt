// SPDX-License-Identifier: Apache-2.0

//! Layers over each other: all of a tile at once for files, or only the
//! blocks that the brush has changed.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{Vec2, Vec3, Vec4};
use peltit_graph::{Baked, Channel, Engine, Graph, Maps, Mode, Noise, Op};
use peltit_mesh::Scene;
use peltit_paint::{BLOCK, Body, Easel, Frame, Mark, Marks, Open, Painted, Places, Point};
use peltit_texture::{Image, unit};
use rayon::prelude::*;

use crate::look::{Look, Smart};
use crate::wear::{Layer, Trouble, cover, finished, usual};

/// All channels of a pixel, in the order of [`Channel::ALL`].
const CELL: usize = 13;
type Cell = [f32; CELL];

/// Where a channel begins in a cell, and how many numbers it has.
const SPANS: [(usize, usize); 7] = [(0, 3), (3, 1), (4, 1), (5, 3), (8, 1), (9, 1), (10, 3)];
const NORMAL: usize = 5;
const HEIGHT: usize = 9;

/// The places of the painted colours in a cell: where they are in the planes,
/// how many, and the plane that says how much there is.
const INKS: [(usize, usize, usize, usize); 4] =
    [(0, 0, 3, 3), (4, 4, 1, 5), (3, 6, 1, 7), (HEIGHT, 8, 1, 9)];

/// How steep painted height is: all of it over a 48th of the map leans the
/// normal by half a right angle.
const STEEP: f32 = 48.0;

/// The model, its tiles and the strokes on them, kept between runs.
#[derive(Default)]
pub struct Studio {
    body: Option<Arc<Body>>,
    frames: Vec<Arc<Frame>>,
    easels: Vec<Easel>,
    /// The tangents of the model, by part and corner.
    pub along: Option<Arc<Vec<Vec<Vec4>>>>,
    /// With a number of their own.
    places: Option<(u32, u32, u64, Arc<Places>)>,
}

impl Studio {
    fn frame(&mut self, scene: &Scene, tile: u32, size: u32, padding: u32) -> Arc<Frame> {
        let same = |f: &&Arc<Frame>| f.tile == tile && f.size == size;
        if let Some(frame) = self.frames.iter().find(same) {
            return Arc::clone(frame);
        }
        let body = self.body.get_or_insert_with(|| Arc::new(Body::new(scene)));
        let frame = Arc::new(Frame::new(Arc::clone(body), tile, size, padding));
        // Of the sizes used before, those of a few tiles are enough.
        if self.frames.len() >= 32 {
            self.frames.remove(0);
        }
        self.frames.push(Arc::clone(&frame));
        frame
    }

    fn easel(&mut self, frame: &Arc<Frame>, look: &Look) -> Easel {
        let fits = |e: &Easel| Arc::ptr_eq(&e.frame, frame) && e.inks() == look.ink;
        let all = self.easels.iter().enumerate().filter(|(_, e)| fits(e));
        let best = all.max_by_key(|(_, e)| e.common(&look.marks));
        match best.map(|b| b.0) {
            Some(i) => self.easels.swap_remove(i),
            None => Easel::new(Arc::clone(frame), look.ink),
        }
    }

    /// Takes back the strokes of a stage, so they need not be drawn again.
    pub fn give(&mut self, easels: Vec<Easel>) {
        self.easels.extend(easels);
    }

    fn places(&mut self, frame: &Arc<Frame>) -> (u64, Arc<Places>) {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        if let Some((tile, size, number, places)) = &self.places
            && (*tile, *size) == (frame.tile, frame.size)
        {
            return (*number, Arc::clone(places));
        }
        let along = self.along.as_deref().map_or(&[][..], |a| a);
        let places = Arc::new(frame.places(along));
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        self.places = Some((frame.tile, frame.size, number, Arc::clone(&places)));
        (number, places)
    }
}

/// A layer whose maps are counted.
struct Sheet {
    /// One pixel stands for a map that is the same everywhere.
    maps: [Option<Arc<Image>>; 7],
    look: Look,
    on: Option<(Arc<Vec<u32>>, usize)>,
    smart: Option<Arc<Image>>,
    paint: Option<Painted>,
    /// The mask, if it is blurred.
    veil: Vec<f32>,
    size: usize,
}

fn small(image: Arc<Image>) -> Arc<Image> {
    let n = usize::from(image.channels).max(1);
    let Some(first) = image.data.get(..n) else {
        return image;
    };
    if image.data.par_chunks(n).all(|p| p == first) {
        let data = first.to_vec();
        return Arc::new(Image {
            width: 1,
            height: 1,
            channels: image.channels,
            data,
        });
    }
    image
}

/// The other way of [`small`].
fn full(image: Arc<Image>, size: u32) -> Arc<Image> {
    if image.width == size {
        return image;
    }
    let mut out = Image::new(size, size, image.channels);
    let pixels = out.data.par_chunks_mut(image.data.len().max(1));
    pixels.for_each(|p| p.copy_from_slice(&image.data));
    Arc::new(out)
}

fn read(v: u16) -> f32 {
    f32::from(v) / 65535.0
}

fn plain(channel: Channel, size: u32) -> Image {
    let colour: Vec<u16> = usual(channel).iter().map(|v| unit(*v)).collect();
    let mut out = Image::new(size, size, colour.len() as u8);
    let pixels = out.data.par_chunks_mut(colour.len());
    pixels.for_each(|p| p.copy_from_slice(&colour));
    out
}

impl Sheet {
    /// How much of the mask is there, before it is blurred.
    fn bare(&self, x: usize, y: usize) -> f32 {
        let Some(mask) = &self.look.mask else {
            return 1.0;
        };
        let mut v = match &self.smart {
            Some(smart) => read(smart.data[y * self.size + x]),
            None => f32::from(mask.full),
        };
        if let Some([value, held]) = self.paint.as_ref().and_then(|p| p.at(x, y)) {
            v += (read(*value) - v) * read(*held);
        }
        if mask.invert { 1.0 - v } else { v }
    }

    fn radius(&self) -> usize {
        let blur = self.look.mask.map_or(0.0, |m| m.blur);
        ((blur / 1000.0 * self.size as f32).round() as usize).min(256)
    }

    /// Blurs the mask within a rectangle, its ends left out.
    fn blur(&mut self, [x0, y0, x1, y1]: [usize; 4]) {
        let r = self.radius();
        if r == 0 {
            return;
        }
        let side = self.size;
        if self.veil.is_empty() {
            self.veil = vec![0.0; side * side];
        }
        let wide = x1 - x0;
        let (top, end) = (y0.saturating_sub(r), (y1 + r).min(side));
        let shares: Vec<f32> = (0..=2 * r)
            .map(|i| {
                let t = (i as f32 - r as f32) / (r as f32 + 1.0);
                (1.0 - t * t).powi(2)
            })
            .collect();
        let whole: f32 = shares.iter().sum();
        // At the edge of the map its last pixels go on.
        let near = |i: usize, k: usize| (i + k).saturating_sub(r).min(side - 1);
        let mut rows = vec![0f32; wide * (end - top)];
        let this = &*self;
        rows.par_chunks_mut(wide).enumerate().for_each(|(j, row)| {
            let (left, right) = (x0.saturating_sub(r), (x1 + r).min(side));
            let line: Vec<f32> = (left..right).map(|x| this.bare(x, top + j)).collect();
            for (i, to) in row.iter_mut().enumerate() {
                let one = |(k, s): (usize, &f32)| line[near(x0 + i, k) - left] * s;
                *to = shares.iter().enumerate().map(one).sum::<f32>() / whole;
            }
        });
        let veil = self.veil.par_chunks_mut(side).enumerate();
        veil.skip(y0).take(y1 - y0).for_each(|(y, row)| {
            for (i, to) in row[x0..x1].iter_mut().enumerate() {
                let one = |(k, s): (usize, &f32)| rows[(near(y, k) - top) * wide + i] * s;
                *to = shares.iter().enumerate().map(one).sum::<f32>() / whole;
            }
        });
    }

    /// Lays the pixel over what is below it.
    fn put(&self, x: usize, y: usize, cell: &mut Cell) {
        let i = y * self.size + x;
        if self
            .on
            .as_ref()
            .is_some_and(|(bits, bit)| bits[i] >> bit & 1 == 0)
        {
            return;
        }
        if self.look.ink {
            self.put_ink(x, y, cell);
            return;
        }
        let share = if self.veil.is_empty() {
            self.bare(x, y)
        } else {
            self.veil[i]
        };
        let share = share * self.look.strength;
        if share <= 0.0 {
            return;
        }
        for (k, (map, (at, n))) in self.maps.iter().zip(SPANS).enumerate() {
            let Some(map) = map else { continue };
            let from = if map.width == 1 { 0 } else { i * n };
            let own = &map.data[from..from + n];
            let colour = matches!(Channel::ALL[k], Channel::BaseColor | Channel::Emissive);
            let mode = if colour { self.look.mode } else { Mode::Mix };
            for (to, v) in cell[at..at + n].iter_mut().zip(own) {
                *to += (mode.of(*to, read(*v)) - *to) * share;
            }
            if at == NORMAL && share < 1.0 {
                whole(cell);
            }
        }
    }

    /// The painted height against what is below, from -0.5 to 0.5.
    fn relief(&self, x: usize, y: usize) -> f32 {
        let end = self.size - 1;
        let pixel = self
            .paint
            .as_ref()
            .and_then(|p| p.at(x.min(end), y.min(end)));
        pixel.map_or(0.0, |p| (read(p[8]) - 0.5) * read(p[9]))
    }

    fn put_ink(&self, x: usize, y: usize, cell: &mut Cell) {
        let strength = self.look.strength;
        let off = |c| self.look.off.contains(&c);
        if !off(Channel::Normal) {
            let (left, up) = (x.saturating_sub(1), y.saturating_sub(1));
            let across = self.relief(x + 1, y) - self.relief(left, y);
            let down = self.relief(x, y + 1) - self.relief(x, up);
            if across != 0.0 || down != 0.0 {
                let k = strength * self.size as f32 / STEEP / 2.0;
                // Added to the slope that is there: n / n.z.
                let v = Vec3::from_slice(&cell[NORMAL..NORMAL + 3]) * 2.0 - 1.0;
                let slope = v.truncate() / v.z.max(0.05) + Vec2::new(-across, down) * k;
                let v = slope.extend(1.0).normalize() * 0.5 + 0.5;
                cell[NORMAL..NORMAL + 3].copy_from_slice(&v.to_array());
            }
        }
        let Some(pixel) = self.paint.as_ref().and_then(|p| p.at(x, y)) else {
            return;
        };
        for (at, from, n, held) in INKS {
            let share = read(pixel[held]) * strength;
            let channel = SPANS.iter().position(|s| s.0 == at);
            if share <= 0.0 || channel.is_some_and(|c| off(Channel::ALL[c])) {
                continue;
            }
            for (to, v) in cell[at..at + n].iter_mut().zip(&pixel[from..]) {
                let mode = if at == 0 { self.look.mode } else { Mode::Mix };
                let new = if at == HEIGHT {
                    (*to + read(*v) - 0.5).clamp(0.0, 1.0)
                } else {
                    mode.of(*to, read(*v))
                };
                *to += (new - *to) * share;
            }
        }
    }

    /// How far a change of the paint is seen around it, in pixels.
    fn reach(&self) -> usize {
        if self.look.ink { 1 } else { self.radius() }
    }
}

/// Makes the normal of a cell as long as it has to be.
fn whole(cell: &mut Cell) {
    let v = Vec3::from_slice(&cell[NORMAL..NORMAL + 3]) * 2.0 - 1.0;
    let v = v.normalize_or(Vec3::Z) * 0.5 + 0.5;
    cell[NORMAL..NORMAL + 3].copy_from_slice(&v.to_array());
}

type Below = [Arc<Image>; 7];

fn cell(maps: &Below, i: usize) -> Cell {
    let mut out = [0.0; CELL];
    for (map, (at, n)) in maps.iter().zip(SPANS) {
        let from = if map.width == 1 { 0 } else { i * n };
        for (to, v) in out[at..at + n].iter_mut().zip(&map.data[from..from + n]) {
            *to = read(*v);
        }
    }
    out
}

/// Lays a whole sheet over `below`.
fn lay(below: Below, sheet: &Sheet) -> Below {
    if sheet.on.is_none() && sheet.look.hides() {
        let mut maps = sheet.maps.clone().into_iter();
        return below.map(|old| maps.next().flatten().unwrap_or(old));
    }
    let side = sheet.size;
    let mut maps = below.map(|m| Arc::unwrap_or_clone(full(m, side as u32)));
    {
        let [a, b, c, d, e, f, g] = &mut maps;
        (
            a.data.par_chunks_mut(side * 3),
            b.data.par_chunks_mut(side),
            c.data.par_chunks_mut(side),
            d.data.par_chunks_mut(side * 3),
            e.data.par_chunks_mut(side),
            f.data.par_chunks_mut(side),
            g.data.par_chunks_mut(side * 3),
        )
            .into_par_iter()
            .enumerate()
            .for_each(|(y, (a, b, c, d, e, f, g))| {
                let mut rows = [a, b, c, d, e, f, g];
                for x in 0..side {
                    let mut cell = [0.0; CELL];
                    for (row, (at, n)) in rows.iter().zip(SPANS) {
                        for (to, v) in cell[at..at + n].iter_mut().zip(&row[x * n..]) {
                            *to = read(*v);
                        }
                    }
                    let old = cell;
                    sheet.put(x, y, &mut cell);
                    if cell == old {
                        continue;
                    }
                    for (row, (at, n)) in rows.iter_mut().zip(SPANS) {
                        for (to, v) in row[x * n..].iter_mut().zip(&cell[at..at + n]) {
                            *to = unit(*v);
                        }
                    }
                }
            });
    }
    maps.map(Arc::new)
}

/// The graph of a mask that follows the shape.
fn smart_graph(smart: &Smart, has: &dyn Fn(Baked) -> bool) -> (Graph, u32) {
    let mut graph = Graph::default();
    let at = [0.0; 2];
    let curvature = graph.add(
        Op::Baked {
            map: Baked::Curvature,
        },
        &[],
        at,
    );
    let ao = has(Baked::Ao).then(|| graph.add(Op::Baked { map: Baked::Ao }, &[], at));
    let noise = Op::Noise {
        noise: Noise::Perlin,
        scale: 24,
        octaves: 5,
        rough: 0.6,
        seed: 11,
    };
    let noise = graph.add(noise, &[], at);
    let wear = Op::Wear {
        wear: smart.wear,
        amount: smart.amount,
        contrast: smart.contrast,
        uneven: smart.uneven,
    };
    let end = graph.add(wear, &[Some(curvature), ao, Some(noise)], at);
    (graph, end)
}

/// The tile, the side of its maps, and how far islands go on.
pub type Square = (u32, u32, u32);

struct Bench<'a> {
    engine: &'a mut Engine,
    studio: &'a mut Studio,
    scene: &'a Scene,
    square: Square,
    has: &'a dyn Fn(Baked) -> bool,
    go_on: &'a dyn Fn() -> bool,
}

impl Bench<'_> {
    fn sheet(
        &mut self,
        layer: &Layer<'_>,
    ) -> Result<(Sheet, Option<Easel>), peltit_graph::Failure> {
        let (tile, size, padding) = self.square;
        let look = layer.look;
        let mut maps: [Option<Arc<Image>>; 7] = Default::default();
        let painted = look.ink || look.mask.is_some() && !look.marks.is_empty();
        let needs = painted || look.lay.needs_places();
        let frame = needs.then(|| self.studio.frame(self.scene, tile, size, padding));
        if !look.ink {
            let lay = look.lay;
            if !lay.is_plain() {
                let places = frame.as_ref().filter(|_| lay.needs_places());
                let places = places.map(|f| self.studio.places(f));
                let mut hash = DefaultHasher::new();
                format!("{lay:?}").hash(&mut hash);
                // The same way on another model is another way.
                places.as_ref().map(|p| p.0).hash(&mut hash);
                let places = places.map(|p| p.1);
                let wrap =
                    move |image: &Image, normal: bool| lay.wrap(image, normal, places.as_deref());
                self.engine.wrap = Some((hash.finish(), Arc::new(wrap)));
            }
            let made = self
                .engine
                .maps(&finished(layer, self.has), size, self.go_on);
            self.engine.wrap = None;
            let mut made = made?;
            for (to, channel) in maps.iter_mut().zip(Channel::ALL) {
                let own = made.remove(&channel);
                let own = own.unwrap_or_else(|| Arc::new(plain(channel, 1)));
                *to = (!look.off.contains(&channel)).then(|| small(own));
            }
        }
        let smart = match look.mask.and_then(|m| m.smart) {
            Some(smart) => {
                let (graph, end) = smart_graph(&smart, self.has);
                self.engine
                    .run(&graph, &[end], size, self.go_on)?
                    .remove(&end)
            }
            None => None,
        };
        let easel = match frame.filter(|_| painted) {
            Some(frame) => {
                let mut easel = self.studio.easel(&frame, look);
                let done = easel.go_to(&look.marks, self.go_on);
                if done.is_none() {
                    self.studio.easels.push(easel);
                    return Err(peltit_graph::Failure::Cancelled);
                }
                Some(easel)
            }
            None => None,
        };
        let mut sheet = Sheet {
            maps,
            look: look.clone(),
            on: None,
            smart,
            paint: easel.as_ref().map(|e| e.now().clone()),
            veil: Vec::new(),
            size: size as usize,
        };
        sheet.blur([0, 0, size as usize, size as usize]);
        Ok((sheet, easel))
    }
}

/// One tile while the brush is at work: what is below the layer, the layer
/// itself, and those above it.
struct StageTile {
    tile: u32,
    below: Below,
    sheets: Vec<Sheet>,
    easel: Easel,
    open: Option<Open>,
}

/// The layer that is painted, ready to change block by block.
#[derive(Default)]
pub struct Stage {
    tiles: Vec<StageTile>,
}

/// A block of a tile that changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Patch {
    pub tile: u32,
    pub x: u32,
    pub y: u32,
}

/// The pixels of a block as the view takes them, see [`Stage::pixels`].
pub type Shown = [Vec<u8>; 4];

impl Stage {
    fn changed(&mut self, work: impl Fn(&mut StageTile) -> Vec<usize>) -> Vec<Patch> {
        let mut out = Vec::new();
        for tile in &mut self.tiles {
            let blocks = work(tile);
            if blocks.is_empty() {
                continue;
            }
            let across = tile.easel.frame.across;
            let side = tile.easel.frame.size as usize;
            let sheet = &mut tile.sheets[0];
            sheet.paint = Some(tile.easel.now().clone());
            let far = sheet.reach().div_ceil(BLOCK);
            let mut all: Vec<(usize, usize)> = Vec::new();
            for b in blocks {
                let (x, y) = (b % across, b / across);
                for y in y.saturating_sub(far)..=(y + far).min(across - 1) {
                    all.extend((x.saturating_sub(far)..=(x + far).min(across - 1)).map(|x| (x, y)));
                }
            }
            all.sort_unstable();
            all.dedup();
            if sheet.radius() > 0 {
                let ends = |of: fn(&(usize, usize)) -> usize| {
                    let low = all.iter().map(of).min().unwrap_or(0) * BLOCK;
                    let high = all.iter().map(of).max().unwrap_or(0) * BLOCK + BLOCK;
                    (low, high.min(side))
                };
                let ((x0, x1), (y0, y1)) = (ends(|b| b.0), ends(|b| b.1));
                sheet.blur([x0, y0, x1, y1]);
            }
            out.extend(all.into_iter().map(|(x, y)| Patch {
                tile: tile.tile,
                x: (x * BLOCK) as u32,
                y: (y * BLOCK) as u32,
            }));
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Comes to other strokes: some taken back, some done again.
    pub fn go_to(&mut self, marks: &Marks) -> Vec<Patch> {
        self.changed(|t| {
            let open = t.open.take();
            let mut out = open.map(|o| t.easel.drop_open(o)).unwrap_or_default();
            out.extend(t.easel.go_to(marks, &|| true).unwrap_or_default());
            out
        })
    }

    /// The model that is painted.
    pub fn body(&self) -> Option<Arc<Body>> {
        self.tiles.first().map(|t| Arc::clone(&t.easel.frame.body))
    }

    /// Takes back the stroke that is under way.
    pub fn lift(&mut self) -> Vec<Patch> {
        self.changed(|t| {
            let open = t.open.take();
            open.map(|o| t.easel.drop_open(o)).unwrap_or_default()
        })
    }

    /// Begins a stroke; [`Stage::grow`] gives it points.
    pub fn open(&mut self, mark: &Mark) {
        for tile in &mut self.tiles {
            tile.open = tile.easel.open(mark.clone());
        }
    }

    pub fn grow(&mut self, more: &[Vec<Point>], ended: bool) -> Vec<Patch> {
        self.changed(|t| match &mut t.open {
            Some(open) => t.easel.grow(open, more, ended),
            None => Vec::new(),
        })
    }

    /// Ends the stroke. `mark` is the whole of it.
    pub fn close(&mut self, mark: &Arc<Mark>) -> Vec<Patch> {
        let out = self.grow(&[], true);
        for tile in &mut self.tiles {
            if tile.open.take().is_some() {
                tile.easel.close(Arc::clone(mark));
            }
        }
        out
    }

    /// The pixels of a block: colour; AO, roughness and metal; normals; what
    /// shines. The side of the block is given too.
    pub fn pixels(&self, patch: &Patch) -> Option<(u32, Shown)> {
        let tile = self.tiles.iter().find(|t| t.tile == patch.tile)?;
        let side = tile.easel.frame.size as usize;
        let (left, top) = (patch.x as usize, patch.y as usize);
        let wide = BLOCK.min(side - left.min(side));
        let high = BLOCK.min(side - top.min(side));
        let mut out: Shown = std::array::from_fn(|_| Vec::with_capacity(wide * high * 4));
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        for y in top..top + high {
            for x in left..left + wide {
                let mut c = cell(&tile.below, y * side + x);
                for sheet in &tile.sheets {
                    sheet.put(x, y, &mut c);
                }
                let c = c.map(byte);
                out[0].extend([c[0], c[1], c[2], 255]);
                out[1].extend([c[8], c[4], c[3], 255]);
                out[2].extend([c[5], c[6], c[7], 255]);
                out[3].extend([c[10], c[11], c[12], 255]);
            }
        }
        Some((wide as u32, out))
    }

    /// Gives back the strokes as they are drawn.
    pub fn end(self) -> Vec<Easel> {
        let one = |mut t: StageTile| {
            if let Some(open) = t.open.take() {
                t.easel.drop_open(open);
            }
            t.easel
        };
        self.tiles.into_iter().map(one).collect()
    }
}

/// What [`wear`] is made with.
pub struct Tools<'a> {
    /// It has the baked maps of the tile; `has` tells which.
    pub engine: &'a mut Engine,
    pub studio: &'a mut Studio,
    pub has: &'a dyn Fn(Baked) -> bool,
    pub go_on: &'a dyn Fn() -> bool,
    /// The layer that is going to be painted, and where to put it.
    pub stage: Option<(usize, &'a mut Stage)>,
}

/// All channels of a tile, with green up in the normals.
pub fn wear(
    tools: Tools<'_>,
    layers: &[Layer<'_>],
    scene: &Scene,
    square: Square,
) -> Result<Maps, Trouble> {
    let (tile, size, padding) = square;
    let mut stage = tools.stage;
    let active = stage.as_ref().map(|s| s.0);
    // What lies under a material that covers all is not seen, but the brush
    // may open it again.
    let first = layers
        .iter()
        .rposition(|l| l.on.is_none() && l.look.hides());
    let first = first.unwrap_or(0).min(active.unwrap_or(usize::MAX));
    let seen = &layers[first.min(layers.len())..];
    let mask = seen.iter().any(|l| l.on.is_some());
    let mask = mask.then(|| Arc::new(cover(scene, tile, size, padding, seen)));
    let mut bench = Bench {
        engine: tools.engine,
        studio: tools.studio,
        scene,
        square,
        has: tools.has,
        go_on: tools.go_on,
    };
    let bare = Look::default();
    let ground = Layer {
        graph: &Graph::default(),
        times: [1, 1],
        offset: [0.0; 2],
        adjust: &BTreeMap::new(),
        on: None,
        look: &bare,
    };
    let trouble = |layer| move |failure| Trouble { layer, failure };
    let mut out: Below = Channel::ALL.map(|c| Arc::new(plain(c, 1)));
    let hidden = seen
        .first()
        .is_some_and(|l| l.on.is_none() && l.look.hides());
    if !hidden || active == Some(first) {
        let (sheet, _) = bench.sheet(&ground).map_err(trouble(first))?;
        out = lay(out, &sheet);
    }
    let mut kept: Option<(Below, Vec<Sheet>, Easel)> = None;
    for (i, layer) in seen.iter().enumerate() {
        let (mut sheet, easel) = bench.sheet(layer).map_err(trouble(first + i))?;
        if layer.on.is_some() {
            sheet.on = mask.clone().map(|m| (m, i));
        }
        let below = out.clone();
        if active == Some(first + i) {
            let easel = match easel {
                Some(easel) => easel,
                None => {
                    let frame = bench.studio.frame(scene, tile, size, padding);
                    bench.studio.easel(&frame, layer.look)
                }
            };
            kept = Some((below, Vec::new(), easel));
        } else if let Some(easel) = easel {
            bench.studio.easels.push(easel);
        }
        out = lay(out, &sheet);
        if let Some((_, sheets, _)) = &mut kept {
            sheets.push(sheet);
        }
    }
    // More strokes than there are layers belong to those that are gone.
    let most = layers.len() * bench.studio.frames.len().max(1);
    let spare = bench.studio.easels.len().saturating_sub(most);
    bench.studio.easels.drain(..spare);
    if let (Some((below, sheets, easel)), Some((_, stage))) = (kept, &mut stage) {
        stage.tiles.push(StageTile {
            tile,
            below: below.map(small),
            sheets,
            easel,
            open: None,
        });
    }
    let all = Channel::ALL.into_iter().zip(out);
    Ok(all.map(|(c, m)| (c, full(m, size))).collect())
}
