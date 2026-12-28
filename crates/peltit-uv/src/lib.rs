// SPDX-License-Identifier: Apache-2.0

//! UV of the models: where to cut, how to lay the islands flat, how to pack
//! them, and what the user moved by hand.
//!
//! The work goes in steps, and [`unwrap`] takes the steps that have not
//! changed from the last layout: moving an island does not cut the model
//! again.

mod cut;
mod flatten;
mod measure;
mod pack;
mod seams;
mod solve;
mod tools;
mod topology;

use std::sync::Arc;

use glam::Vec2;
use peltit_mesh::Scene;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub use flatten::Flatten;
pub use measure::mirrored;
pub use pack::tile_corner;
pub use seams::{Net, loop_of, shape};
pub use tools::{Align, align, spread};
pub use topology::{Edge, Island, edge};

use cut::{Limits, Surface};
use topology::{NONE, pieces, side};

/// Gets the share that is done; `false` cancels.
pub type Progress<'a> = &'a (dyn Fn(f32) -> bool + Sync);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("cancelled")]
    Cancelled,
    #[error("the model has no UV to keep")]
    NoUv,
    #[error("the islands do not fit into the map: the padding is too wide")]
    NoRoom,
    #[error(transparent)]
    Cut(peltit_xatlas::Error),
}

impl From<peltit_xatlas::Error> for Error {
    fn from(e: peltit_xatlas::Error) -> Self {
        match e {
            peltit_xatlas::Error::Cancelled => Error::Cancelled,
            e => Error::Cut(e),
        }
    }
}

/// Where the model is cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Cut {
    /// As in the file.
    Keep {
        /// Pack the islands anew.
        pack: bool,
    },
    /// The program looks for the seams.
    Auto {
        /// Join islands as far as the stretch allows; takes longer.
        few: bool,
        /// Cut along sharp edges, as normal maps want it.
        sharp: bool,
    },
    /// Along these edges, by part.
    Seams { edges: Vec<Vec<Edge>> },
}

impl Default for Cut {
    fn default() -> Self {
        Cut::Auto {
            few: true,
            sharp: true,
        }
    }
}

/// What the user did to an island by hand.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    /// Its part and first triangle.
    pub island: (u32, u32),
    pub mirror: bool,
    /// Fitted into a rectangle.
    pub straight: bool,
    /// About its middle, in radians.
    pub turn: f32,
    pub scale: f32,
    pub shift: Vec2,
}

impl Default for Edit {
    fn default() -> Self {
        Self {
            island: (0, 0),
            mirror: false,
            straight: false,
            turn: 0.0,
            scale: 1.0,
            shift: Vec2::ZERO,
        }
    }
}

impl Edit {
    pub fn of(island: (u32, u32)) -> Self {
        Self {
            island,
            ..Self::default()
        }
    }

    /// Whether it changes nothing.
    pub fn is_idle(&self) -> bool {
        *self == Self::of(self.island)
    }

    fn is_placed(&self) -> bool {
        self.turn != 0.0 || self.scale != 1.0 || self.shift != Vec2::ZERO
    }

    /// Moves points that turn about `middle`.
    pub fn apply(&self, middle: Vec2, p: Vec2) -> Vec2 {
        middle + Vec2::from_angle(self.turn).rotate(p - middle) * self.scale + self.shift
    }
}

/// All that makes a layout from a model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub cut: Cut,
    pub flatten: Flatten,
    /// Side of the map in pixels.
    pub size: u32,
    /// Pixels between islands.
    pub padding: u32,
    /// Islands may be turned to pack tighter.
    pub rotate: bool,
    /// Tiles of UDIM; 1 for a usual map.
    pub tiles: u32,
    /// Pixels in a metre; None fills the map.
    pub density: Option<f32>,
    /// The [`shape`] of the model that seams and edits were made for.
    pub shape: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Edit>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cut: Cut::default(),
            flatten: Flatten::default(),
            size: 4096,
            padding: 16,
            rotate: true,
            tiles: 1,
            density: None,
            shape: 0,
            edits: Vec::new(),
        }
    }
}

/// The most tiles a layout may have.
pub const MAX_TILES: u32 = 100;

impl Settings {
    /// Whether the numbers make sense: they may come from any file.
    pub fn is_sound(&self) -> bool {
        let edits = self.edits.iter().all(|e| {
            e.turn.is_finite()
                && e.shift.is_finite()
                && e.shift.abs().max_element() < 1000.0
                && e.scale > 1e-3
                && e.scale < 1e3
        });
        (16..=16384).contains(&self.size)
            && self.padding <= self.size / 8
            && (1..=MAX_TILES).contains(&self.tiles)
            && self.density.is_none_or(|d| d.is_finite() && d > 0.0)
            && edits
    }

    /// The edit of an island, made if there is none.
    pub fn edit(&mut self, island: (u32, u32)) -> &mut Edit {
        let at = self.edits.iter().position(|e| e.island == island);
        let at = at.unwrap_or_else(|| {
            self.edits.push(Edit::of(island));
            self.edits.len() - 1
        });
        &mut self.edits[at]
    }

    /// Forgets where islands were moved to, not what was done to them.
    pub fn forget_places(&mut self) {
        for e in &mut self.edits {
            (e.turn, e.scale, e.shift) = (0.0, 1.0, Vec2::ZERO);
        }
        self.edits.retain(|e| !e.is_idle());
    }

    /// The same without what was done by hand.
    pub fn untouched(&self) -> Self {
        let cut = match &self.cut {
            Cut::Seams { .. } => Cut::default(),
            cut => cut.clone(),
        };
        Self {
            cut,
            edits: Vec::new(),
            ..self.clone()
        }
    }

    fn packs(&self) -> bool {
        !matches!(self.cut, Cut::Keep { pack: false })
    }

    /// The part of the edits that packing has to know.
    fn shapes(&self) -> Vec<((u32, u32), bool, bool)> {
        let changed = self.edits.iter().filter(|e| e.mirror || e.straight);
        let mut out: Vec<_> = changed.map(|e| (e.island, e.mirror, e.straight)).collect();
        out.sort_unstable();
        out
    }
}

/// The islands, laid flat but not placed. Lengths are metres, unless the UV
/// of the file stay where they are.
#[derive(Debug)]
struct Flat {
    islands: Vec<Island>,
    /// How many times an island had to be cut beyond the seams.
    cuts: usize,
}

#[derive(Debug)]
struct Placed {
    islands: Vec<Island>,
    cramped: bool,
    /// Islands that could not be made straight.
    bent: usize,
}

/// A finished layout.
#[derive(Clone, Debug)]
pub struct Layout {
    pub settings: Settings,
    /// Seams and edits were made for another shape of the model and were
    /// left out.
    pub lost: bool,
    flat: Arc<Flat>,
    placed: Arc<Placed>,
    /// The islands where they lie, in UV of the map.
    pub islands: Arc<Vec<Island>>,
    /// Islands that lie on others.
    pub over: Vec<bool>,
    /// The share of the tiles that is covered.
    pub used: f32,
    /// Mean pixels in a metre.
    pub density: f32,
}

impl Layout {
    /// How many times an island had to be cut beyond the seams to lie flat.
    pub fn cuts(&self) -> usize {
        self.flat.cuts
    }

    /// The wanted density did not fit.
    pub fn cramped(&self) -> bool {
        self.placed.cramped
    }

    /// Islands that could not be made straight.
    pub fn bent(&self) -> usize {
        self.placed.bent
    }

    /// Where an island lay before it was moved by hand.
    pub fn base(&self, i: usize) -> Option<&Island> {
        self.placed.islands.get(i)
    }

    /// The scene with this UV.
    pub fn apply(&self, scene: &Scene) -> Scene {
        let mut out = scene.clone();
        for part in &mut out.parts {
            part.uvs = vec![[Vec2::ZERO; 3]; part.triangles.len()];
        }
        for island in self.islands.iter() {
            let Some(part) = out.parts.get_mut(island.part as usize) else {
                continue;
            };
            for (i, &t) in island.triangles.iter().enumerate() {
                if let Some(uv) = part.uvs.get_mut(t as usize) {
                    *uv = island.corner_uv(i);
                }
            }
        }
        out
    }

    /// The stretch of each triangle of an island, 1 for none.
    pub fn stretch(&self, scene: &Scene, i: usize) -> Vec<f32> {
        let island = self.islands.get(i);
        let part = island.and_then(|n| scene.parts.get(n.part as usize));
        let density = self.density / self.settings.size as f32;
        island
            .zip(part)
            .map_or_else(Vec::new, |(n, p)| measure::stretch(n, p, density))
    }
}

/// Makes a layout of `scene`. `last`: a layout of the same scene, whose
/// steps are taken where they still hold.
pub fn unwrap(
    scene: &Scene,
    settings: &Settings,
    last: Option<&Layout>,
    progress: Progress<'_>,
) -> Result<Layout, Error> {
    let by_hand = matches!(settings.cut, Cut::Seams { .. }) || !settings.edits.is_empty();
    let lost = by_hand && settings.shape != shape(scene);
    let untouched;
    let settings = if lost {
        untouched = settings.untouched();
        &untouched
    } else {
        settings
    };
    let same_cut =
        |l: &&Layout| l.settings.cut == settings.cut && l.settings.flatten == settings.flatten;
    let last = last.filter(same_cut);
    let flat = match last {
        Some(l) => Arc::clone(&l.flat),
        None => Arc::new(flat(scene, settings, &|x| progress(x * 0.75))?),
    };
    let same_place = |l: &&Layout| {
        let of = |s: &Settings| {
            let map = (s.size, s.padding, s.rotate, s.tiles, s.density);
            (settings.packs().then_some(map), s.shapes())
        };
        of(&l.settings) == of(settings)
    };
    let placed = match last.filter(same_place) {
        Some(l) => Arc::clone(&l.placed),
        None => Arc::new(place(scene, &flat, settings, &|x| {
            progress(0.75 + x * 0.2)
        })?),
    };
    let mut islands = placed.islands.clone();
    for edit in settings.edits.iter().filter(|e| e.is_placed()) {
        if let Some(island) = islands.iter_mut().find(|i| i.key() == edit.island) {
            let (low, high) = island.bounds();
            let middle = (low + high) / 2.0;
            for p in &mut island.uv {
                *p = edit.apply(middle, *p);
            }
        }
    }
    if !progress(0.95) {
        return Err(Error::Cancelled);
    }
    let (used, over) = measure::cover(&islands, settings.tiles);
    let sum = |of: &(dyn Fn(&Island) -> f32 + Sync)| {
        let list = islands.par_iter().map(|i| f64::from(of(i)));
        list.sum::<f64>()
    };
    let area = |i: &Island| scene.parts.get(i.part as usize).map_or(0.0, |p| i.area(p));
    let world = sum(&area);
    let density = if world > 0.0 {
        (sum(&Island::uv_area) / world).sqrt() * f64::from(settings.size)
    } else {
        0.0
    };
    Ok(Layout {
        settings: settings.clone(),
        lost,
        flat,
        placed,
        islands: Arc::new(islands),
        over,
        used,
        density: density as f32,
    })
}

fn flat(scene: &Scene, settings: &Settings, progress: Progress<'_>) -> Result<Flat, Error> {
    let whole = scene.triangles().max(1) as f32;
    let mut out = Flat {
        islands: Vec::new(),
        cuts: 0,
    };
    let mut before = 0.0;
    for (number, part) in scene.parts.iter().enumerate() {
        let share = part.triangles.len() as f32 / whole;
        let step = |x: f32| progress(before + share * x);
        let surface = Surface::new(part, number as u32);
        let (list, cuts) = match &settings.cut {
            Cut::Keep { .. } => (kept(&surface, settings.packs())?, 0),
            Cut::Auto { few, sharp } => {
                let pieces = cut::automatic(&surface, *few, *sharp, &step)?;
                let open = |at: u32| pieces.glued[at as usize];
                let (list, _) = lay(&surface, pieces.triangles, settings.flatten, &open, &|x| {
                    step(0.9 + 0.1 * x)
                })?;
                (list, 0)
            }
            Cut::Seams { edges } => {
                let empty = Vec::new();
                let mut edges = edges.get(number).unwrap_or(&empty).clone();
                edges.sort_unstable();
                let open = |at: u32| {
                    let t = part.triangles[at as usize / 3];
                    let (a, b) = side(t, at as usize % 3);
                    edges.binary_search(&edge(a, b)).is_err()
                };
                let pieces = pieces(&surface.twins, &open);
                lay(&surface, pieces, settings.flatten, &open, &step)?
            }
        };
        out.islands.extend(list);
        out.cuts += cuts;
        before += share;
    }
    out.islands.sort_by_key(Island::key);
    Ok(out)
}

/// Lays the pieces flat side by side.
fn lay(
    surface: &Surface<'_>,
    pieces: Vec<Vec<u32>>,
    how: Flatten,
    open: &(dyn Fn(u32) -> bool + Sync),
    progress: Progress<'_>,
) -> Result<(Vec<Island>, usize), Error> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let whole = pieces.iter().map(Vec::len).sum::<usize>().max(1) as f32;
    let done = AtomicUsize::new(0);
    let list: Result<Vec<_>, Error> = pieces
        .into_par_iter()
        .map(|piece| {
            let count = piece.len();
            if !progress(done.load(Ordering::Relaxed) as f32 / whole) {
                return Err(Error::Cancelled);
            }
            let out = surface.lay_all(piece, how, open, Limits::NONE);
            done.fetch_add(count, Ordering::Relaxed);
            Ok(out)
        })
        .collect();
    let mut islands = Vec::new();
    let mut cuts = 0;
    for (list, n) in list? {
        islands.extend(list);
        cuts += n;
    }
    Ok((islands, cuts))
}

/// The islands of the UV in the file; `metres`: scaled to the model.
fn kept(surface: &Surface<'_>, metres: bool) -> Result<Vec<Island>, Error> {
    let part = surface.part;
    if part.uvs.len() != part.triangles.len() {
        return Err(Error::NoUv);
    }
    let uvs = &part.uvs;
    let open = |at: u32| {
        let twin = surface.twins[at as usize / 3][at as usize % 3];
        if twin == NONE {
            return false;
        }
        let (a, b) = (uvs[at as usize / 3], uvs[twin as usize / 3]);
        let (k, l) = (at as usize % 3, twin as usize % 3);
        let same = |a: Vec2, b: Vec2| a.distance_squared(b) < 1e-12;
        same(a[k], b[(l + 1) % 3]) && same(a[(k + 1) % 3], b[l])
    };
    let make = |piece: Vec<u32>| {
        let mut island = Island::new(part, surface.number, &surface.twins, piece, &open);
        island.uv = vec![Vec2::ZERO; island.points.len()];
        for (t, corners) in island.triangles.iter().zip(&island.corners) {
            for k in 0..3 {
                let uv = uvs[*t as usize][k];
                island.uv[corners[k] as usize] = if uv.is_finite() { uv } else { Vec2::ZERO };
            }
        }
        if metres {
            let scale = (island.area(part) / island.uv_area()).sqrt();
            if scale.is_finite() {
                island.uv.iter_mut().for_each(|p| *p *= scale);
            }
        }
        island
    };
    let pieces = pieces(&surface.twins, &open);
    Ok(pieces.into_par_iter().map(make).collect())
}

fn place(
    scene: &Scene,
    flat: &Flat,
    settings: &Settings,
    progress: Progress<'_>,
) -> Result<Placed, Error> {
    let mut islands = flat.islands.clone();
    let mut bent = 0;
    for (key, mirror, straight) in settings.shapes() {
        let Some(island) = islands.iter_mut().find(|i| i.key() == key) else {
            continue;
        };
        if straight {
            let part = scene.parts.get(island.part as usize);
            bent += usize::from(!part.is_some_and(|p| tools::straighten(island, p)));
        }
        if mirror {
            let (low, high) = island.bounds();
            for p in &mut island.uv {
                p.x = low.x + high.x - p.x;
            }
        }
    }
    let mut cramped = false;
    if settings.packs() {
        let size = settings.size as f32;
        let mut order = pack::Order {
            size: settings.size,
            padding: settings.padding as f32 / size,
            tiles: settings.tiles,
            rotate: settings.rotate,
            scale: settings.density.map(|d| d / size),
        };
        let mut packed = pack::pack(&islands, &order, progress)?;
        if packed.is_none() && order.scale.take().is_some() {
            cramped = true;
            packed = pack::pack(&islands, &order, progress)?;
        }
        let packed = packed.ok_or(Error::NoRoom)?;
        for (island, place) in islands.iter_mut().zip(&packed.places) {
            let by = Vec2::from_angle(place.turn);
            let shift = place.shift + tile_corner(place.tile);
            for p in &mut island.uv {
                *p = by.rotate(*p) * packed.scale + shift;
            }
        }
    }
    Ok(Placed {
        islands,
        cramped,
        bent,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
