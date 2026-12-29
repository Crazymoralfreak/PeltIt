// SPDX-License-Identifier: Apache-2.0

//! Strokes as pixels of one tile. The pixels lie in blocks that copies
//! share, so what was there before a stroke costs nothing to keep.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use rayon::prelude::*;

use crate::body::Body;
use crate::dabs::{Dab, Print, dabs};
use crate::mark::{Mark, Marks, What, oct, same, unoct};
use crate::shots::Cast;

/// The side of a block.
pub const BLOCK: usize = 64;
const AREA: usize = BLOCK * BLOCK;
/// States kept to take marks back quickly.
const KEPT: usize = 24;

/// One tile of the map of a model, and what each pixel there stands for.
pub struct Frame {
    pub body: Arc<Body>,
    pub tile: u32,
    pub size: u32,
    /// Blocks along a side.
    pub across: usize,
    /// How far the islands go on beyond their edges.
    padding: u32,
    /// By block: a pixel beyond the islands and the one it repeats.
    gutter: Vec<Vec<(u16, u32)>>,
}

/// What lies under the pixels of a tile.
pub struct Places {
    pub at: Vec<[f32; 3]>,
    normal: Vec<[i16; 2]>,
    /// Zero where there is no surface.
    along: Vec<[i16; 2]>,
    pub(crate) flipped: Vec<bool>,
}

impl Places {
    pub(crate) fn normal(&self, i: usize) -> Vec3 {
        unoct(self.normal[i])
    }

    pub(crate) fn along(&self, i: usize) -> Vec3 {
        unoct(self.along[i])
    }
}

/// A face on the map: how places of the surface and pixels hang together.
struct Flat {
    /// The place under pixel 0, 0, and how it moves with x and y.
    at: Vec3,
    dx: Vec3,
    dy: Vec3,
    /// The same for the two shares of the second and third corner.
    share: [Vec3; 2],
    /// The first corner in pixels and the box around all.
    low: Vec2,
    high: Vec2,
}

impl Frame {
    pub fn new(body: Arc<Body>, tile: u32, size: u32, padding: u32) -> Self {
        let across = (size as usize).div_ceil(BLOCK).max(1);
        let mut frame = Self {
            body,
            tile,
            size,
            across,
            padding,
            gutter: Vec::new(),
        };
        frame.gutter = frame.beyond();
        frame
    }

    fn flat(&self, face: u32) -> Option<Flat> {
        let f = &self.body.faces[face as usize];
        let corner = Vec2::new((self.tile % 10) as f32, -((self.tile / 10) as f32));
        let [a, b, c] = f.uv.map(|v| (v - corner) * self.size as f32 - 0.5);
        let (e1, e2) = (b - a, c - a);
        let area = e1.perp_dot(e2);
        if area == 0.0 || !area.is_finite() {
            return None;
        }
        // Shares of the corners b and c at a pixel p.
        let u = Vec3::new(e2.y, -e2.x, a.y * e2.x - a.x * e2.y) / area;
        let v = Vec3::new(-e1.y, e1.x, a.x * e1.y - a.y * e1.x) / area;
        let [pa, pb, pc] = f.points;
        let (s1, s2) = (pb - pa, pc - pa);
        Some(Flat {
            at: pa + s1 * u.z + s2 * v.z,
            dx: s1 * u.x + s2 * v.x,
            dy: s1 * u.y + s2 * v.y,
            share: [u, v],
            low: a.min(b).min(c),
            high: a.max(b).max(c),
        })
    }

    /// The pixels of the tile inside a box; None if there are none.
    fn inside(&self, low: Vec2, high: Vec2) -> Option<[u32; 4]> {
        let end = Vec2::splat(self.size as f32 - 1.0);
        let (l, h) = (low.ceil().max(Vec2::ZERO), high.floor().min(end));
        (l.x <= h.x && l.y <= h.y).then_some([l.x as u32, l.y as u32, h.x as u32, h.y as u32])
    }

    /// Asks `put` for every pixel of a face within `area`: its place on the
    /// surface, its normal's shares and where it is.
    fn each(
        flat: &Flat,
        [x0, y0, x1, y1]: [u32; 4],
        mut put: impl FnMut(u32, u32, Vec3, [f32; 2]),
    ) {
        const EDGE: f32 = -1e-4;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = Vec3::new(x as f32, y as f32, 1.0);
                let (u, v) = (flat.share[0].dot(p), flat.share[1].dot(p));
                if u >= EDGE && v >= EDGE && u + v <= 1.0 - EDGE {
                    put(x, y, flat.at + flat.dx * p.x + flat.dy * p.y, [u, v]);
                }
            }
        }
    }

    /// The nearest pixel of an island for each pixel beyond them.
    fn beyond(&self) -> Vec<Vec<(u16, u32)>> {
        const FREE: u32 = u32::MAX;
        let side = self.size as usize;
        let mut from = vec![FREE; side * side];
        for face in 0..self.body.faces.len() as u32 {
            let Some(flat) = self.flat(face) else {
                continue;
            };
            let Some(area) = self.inside(flat.low, flat.high) else {
                continue;
            };
            Self::each(&flat, area, |x, y, _, _| {
                let i = y as usize * side + x as usize;
                from[i] = i as u32;
            });
        }
        let mut edge: Vec<u32> = Vec::new();
        let near = |i: u32| {
            let (x, y) = (i as usize % side, i as usize / side);
            let i = i as usize;
            [
                (x > 0).then(|| i - 1),
                (x + 1 < side).then_some(i + 1),
                (y > 0).then(|| i - side),
                (y + 1 < side).then_some(i + side),
            ]
        };
        for i in 0..from.len() as u32 {
            if from[i as usize] == i && near(i).into_iter().flatten().any(|n| from[n] == FREE) {
                edge.push(i);
            }
        }
        let mut gutter = vec![Vec::new(); self.across * self.across];
        for _ in 0..self.padding {
            let mut next = Vec::new();
            for i in edge {
                for n in near(i).into_iter().flatten() {
                    if from[n] == FREE {
                        from[n] = from[i as usize];
                        next.push(n as u32);
                        let (block, at) = self.place((n % side) as u32, (n / side) as u32);
                        gutter[block].push((at as u16, from[n]));
                    }
                }
            }
            edge = next;
        }
        gutter
    }

    fn place(&self, x: u32, y: u32) -> (usize, usize) {
        let (x, y) = (x as usize, y as usize);
        let block = y / BLOCK * self.across + x / BLOCK;
        (block, y % BLOCK * BLOCK + x % BLOCK)
    }

    /// Where each pixel lies on the model, for projections. `along`: the
    /// tangents by part and corner.
    pub fn places(&self, along: &[Vec<glam::Vec4>]) -> Places {
        let side = self.size as usize;
        let mut out = Places {
            at: vec![[0.0; 3]; side * side],
            normal: vec![[0, 0]; side * side],
            along: vec![[0, 0]; side * side],
            flipped: vec![false; side * side],
        };
        for (i, f) in self.body.faces.iter().enumerate() {
            let Some(flat) = self.flat(i as u32) else {
                continue;
            };
            let Some(area) = self.inside(flat.low, flat.high) else {
                continue;
            };
            let first = f.index as usize * 3;
            let t = along
                .get(f.part as usize)
                .and_then(|l| l.get(first..first + 3));
            Self::each(&flat, area, |x, y, at, [u, v]| {
                let i = y as usize * side + x as usize;
                let w = 1.0 - u - v;
                let n = f.normals[0] * w + f.normals[1] * u + f.normals[2] * v;
                let t = t.map_or(flat.dx.extend(1.0), |t| t[0] * w + t[1] * u + t[2] * v);
                out.at[i] = at.to_array();
                out.normal[i] = oct(n);
                out.along[i] = oct(t.truncate());
                out.flipped[i] = t.w < 0.0;
            });
        }
        for (block, list) in self.gutter.iter().enumerate() {
            let corner = block / self.across * BLOCK * side + block % self.across * BLOCK;
            for &(at, from) in list {
                let to = corner + at as usize / BLOCK * side + at as usize % BLOCK;
                let from = from as usize;
                out.at[to] = out.at[from];
                out.normal[to] = out.normal[from];
                out.along[to] = out.along[from];
                out.flipped[to] = out.flipped[from];
            }
        }
        out
    }

    /// The numbers of the areas that lie in each block.
    fn sorted(&self, areas: impl Iterator<Item = [u32; 4]>) -> BTreeMap<usize, Vec<u32>> {
        let mut out: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (i, [x0, y0, x1, y1]) in areas.enumerate() {
            for y in y0 as usize / BLOCK..=y1 as usize / BLOCK {
                for x in x0 as usize / BLOCK..=x1 as usize / BLOCK {
                    let list = out.entry(y * self.across + x).or_default();
                    list.push(i as u32);
                }
            }
        }
        out
    }

    /// The part of an area that lies in a block, and its corner.
    fn part(&self, block: usize, [x0, y0, x1, y1]: [u32; 4]) -> ([u32; 4], u32, u32) {
        let left = (block % self.across * BLOCK) as u32;
        let top = (block / self.across * BLOCK) as u32;
        let end = BLOCK as u32 - 1;
        let area = [
            x0.max(left),
            y0.max(top),
            x1.min(left + end),
            y1.min(top + end),
        ];
        (area, left, top)
    }

    /// The colours that pictures leave, by block; None where they say
    /// nothing.
    fn cast(&self, cast: &Cast, doubt: bool) -> Vec<(usize, Vec<Option<[f32; 3]>>)> {
        let one = |face: u32| {
            let flat = self.flat(face)?;
            let area = self.inside(flat.low, flat.high)?;
            Some((face, area, flat))
        };
        let all = 0..self.body.faces.len() as u32;
        let jobs: Vec<_> = all.into_par_iter().filter_map(one).collect();
        let blocks: Vec<_> = self.sorted(jobs.iter().map(|j| j.1)).into_iter().collect();
        let make = |(block, list): (usize, Vec<u32>)| {
            let mut pixels = vec![None; AREA];
            for (face, area, flat) in list.iter().map(|i| &jobs[*i as usize]) {
                let normals = &self.body.faces[*face as usize].normals;
                let (area, left, top) = self.part(block, *area);
                Self::each(flat, area, |x, y, at, [u, v]| {
                    let n = normals[0] * (1.0 - u - v) + normals[1] * u + normals[2] * v;
                    pixels[((y - top) * BLOCK as u32 + x - left) as usize] =
                        cast.paint(at, n.normalize_or_zero(), doubt);
                });
            }
            (block, pixels)
        };
        blocks.into_par_iter().map(make).collect()
    }

    /// Covers pixels with prints, or with whole faces for none.
    fn cover(&self, work: &Work<'_>, cover: &mut Cover) -> Vec<usize> {
        let one = |(dab, face): (u32, u32)| {
            let flat = self.flat(face)?;
            let (mut low, mut high) = (flat.low, flat.high);
            if let Some(d) = work.dabs.get(dab as usize) {
                let reach = d.radius * work.print.map_or(1.0, Print::reach);
                let f = &self.body.faces[face as usize];
                let n = (f.points[1] - f.points[0]).cross(f.points[2] - f.points[0]);
                let n = n.normalize_or_zero();
                let far = (d.at - f.points[0]).dot(n);
                let r = (reach * reach - far * far).max(0.0).sqrt();
                if r == 0.0 {
                    return None;
                }
                // The circle on the plane of the face is an ellipse here.
                let (xx, xy, yy) = (
                    flat.dx.dot(flat.dx),
                    flat.dx.dot(flat.dy),
                    flat.dy.dot(flat.dy),
                );
                let det = xx * yy - xy * xy;
                if det > 0.0 {
                    let w = d.at - n * far - flat.at;
                    let (a, b) = (w.dot(flat.dx), w.dot(flat.dy));
                    let middle = Vec2::new(a * yy - b * xy, b * xx - a * xy) / det;
                    let reach = Vec2::new((yy / det).sqrt(), (xx / det).sqrt()) * r;
                    (low, high) = (low.max(middle - reach), high.min(middle + reach));
                }
            }
            let area = self.inside(low, high)?;
            Some((dab, face, area, flat))
        };
        let jobs: Vec<_> = work.pairs.par_iter().copied().filter_map(one).collect();
        let by_block = self.sorted(jobs.iter().map(|j| j.2));
        let mut blocks: Vec<_> = by_block
            .into_iter()
            .map(|(block, list)| {
                let old = cover.0.remove(&block);
                (block, list, old.unwrap_or_else(|| vec![0.0; AREA]))
            })
            .collect();
        blocks.par_iter_mut().for_each(|(block, list, pixels)| {
            for (dab, face, area, flat) in list.iter().map(|i| &jobs[*i as usize]) {
                let (area, left, top) = self.part(*block, *area);
                let normals = &self.body.faces[*face as usize].normals;
                let dab = work.dabs.get(*dab as usize).zip(work.print);
                Self::each(flat, area, |x, y, at, [u, v]| {
                    let covered = dab.map_or(1.0, |(dab, print)| {
                        let n = normals[0] * (1.0 - u - v) + normals[1] * u + normals[2] * v;
                        print.covers(dab, at, n)
                    });
                    let to = &mut pixels[((y - top) * BLOCK as u32 + x - left) as usize];
                    *to = to.max(covered);
                });
            }
        });
        let touched = blocks.iter().map(|b| b.0).collect();
        cover.0.extend(blocks.into_iter().map(|(b, _, p)| (b, p)));
        touched
    }
}

struct Work<'a> {
    dabs: &'a [Dab],
    print: Option<&'a Print>,
    /// A print and a face it may touch.
    pairs: Vec<(u32, u32)>,
}

impl<'a> Work<'a> {
    fn new(body: &Body, dabs: &'a [Dab], print: &'a Print) -> Self {
        let near = |(i, d): (usize, &Dab)| {
            let r = Vec3::splat(d.radius * print.reach());
            let mut out = Vec::new();
            body.near(d.at - r, d.at + r, |face| out.push((i as u32, face)));
            out
        };
        Self {
            pairs: dabs.par_iter().enumerate().flat_map_iter(near).collect(),
            dabs,
            print: Some(print),
        }
    }
}

/// How much a stroke covers so far, by block.
#[derive(Default)]
struct Cover(BTreeMap<usize, Vec<f32>>);

/// What a mark leaves in the planes of a pixel.
struct Colour {
    /// The first plane, its values, and the plane of how much is covered.
    parts: Vec<(usize, [f32; 3], usize)>,
    strength: f32,
    erase: bool,
}

/// Which plane holds what. Masks have a value and how much it is there;
/// layers of colours have that for each channel.
const MASK: usize = 2;
const INKS: usize = 10;

impl Colour {
    fn new(mark: &Mark, inks: bool) -> Self {
        let strength = match &mark.what {
            What::Stroke { brush, .. } => brush.strength,
            What::Fill { .. } | What::Shots(_) => 1.0,
        };
        let one = |v: f32| [v, 0.0, 0.0];
        let ink = &mark.ink;
        let parts = if !inks {
            vec![(0, one(f32::from(!mark.erase)), 1)]
        } else if mark.erase {
            vec![
                (0, [0.0; 3], 3),
                (4, [0.0; 3], 5),
                (6, [0.0; 3], 7),
                (8, [0.0; 3], 9),
            ]
        } else {
            let single = |at: usize, v: Option<f32>| Some((at, one(v?), at + 1));
            let all = [
                ink.color.map(|c| (0, c, 3)),
                single(4, ink.rough),
                single(6, ink.metal),
                single(8, ink.height),
            ];
            all.into_iter().flatten().collect()
        };
        Self {
            parts,
            strength,
            erase: mark.erase && inks,
        }
    }

    fn put(&self, pixel: &mut [u16], cover: f32) {
        let by = cover * self.strength;
        if by <= 0.0 {
            return;
        }
        let read = |v: u16| f32::from(v) / 65535.0;
        let unit = |v: f32| (v * 65535.0).round() as u16;
        for (at, values, held) in &self.parts {
            let old = read(pixel[*held]);
            if self.erase {
                pixel[*held] = unit(old * (1.0 - by));
                continue;
            }
            let new = old + by * (1.0 - old);
            let count = if held - at == 3 { 3 } else { 1 };
            for (to, v) in pixel[*at..at + count].iter_mut().zip(values) {
                let mixed = (read(*to) * old * (1.0 - by) + v * by) / new.max(1e-6);
                *to = unit(mixed.min(1.0));
            }
            pixel[*held] = unit(new);
        }
    }
}

type Block = Option<Arc<Vec<u16>>>;

/// What marks have made of a tile.
#[derive(Clone)]
pub struct Painted {
    planes: usize,
    across: usize,
    blocks: Vec<Block>,
}

impl Painted {
    fn new(frame: &Frame, inks: bool) -> Self {
        Self {
            planes: if inks { INKS } else { MASK },
            across: frame.across,
            blocks: vec![None; frame.across * frame.across],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(Option::is_none)
    }

    /// The planes of a pixel; None where nothing was ever painted.
    pub fn at(&self, x: usize, y: usize) -> Option<&[u16]> {
        let block = self.blocks.get(y / BLOCK * self.across + x / BLOCK)?;
        let at = (y % BLOCK * BLOCK + x % BLOCK) * self.planes;
        block.as_ref()?.get(at..at + self.planes)
    }

    /// The blocks that are not those of `other`.
    fn differs(&self, other: &Self) -> Vec<usize> {
        let same = |a: &Block, b: &Block| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let both = self.blocks.iter().zip(&other.blocks).enumerate();
        both.filter(|(_, (a, b))| !same(a, b))
            .map(|b| b.0)
            .collect()
    }

    /// Lays `cover` over what was there `before`, in the blocks `touched`;
    /// gives all blocks that changed.
    fn lay(
        &mut self,
        frame: &Frame,
        before: &Self,
        cover: &Cover,
        colour: &Colour,
        touched: &[usize],
    ) -> Vec<usize> {
        let n = self.planes;
        let make = |b: &usize| {
            let old = before.blocks[*b].as_ref();
            let mut pixels = old.map_or_else(|| vec![0; AREA * n], |o| (**o).clone());
            if let Some(cover) = cover.0.get(b) {
                for (pixel, by) in pixels.chunks_mut(n).zip(cover) {
                    colour.put(pixel, *by);
                }
            }
            (*b, pixels)
        };
        let made: Vec<_> = touched.par_iter().map(make).collect();
        for (b, pixels) in made {
            self.blocks[b] = Some(Arc::new(pixels));
        }
        self.beyond(frame, touched)
    }

    /// Lays the colours of pictures over what is there.
    fn cast(&mut self, frame: &Frame, made: Vec<(usize, Vec<Option<[f32; 3]>>)>) {
        let n = self.planes;
        let touched: Vec<usize> = made.iter().map(|m| m.0).collect();
        let make = |(b, colours): (usize, Vec<Option<[f32; 3]>>)| {
            let old = self.blocks[b].as_ref();
            let mut pixels = old.map_or_else(|| vec![0; AREA * n], |o| (**o).clone());
            for (pixel, colour) in pixels.chunks_mut(n).zip(colours) {
                if let Some(colour) = colour {
                    let colour = colour.map(peltit_texture::unit);
                    pixel[..3].copy_from_slice(&colour);
                    pixel[3] = u16::MAX;
                }
            }
            (b, pixels)
        };
        let made: Vec<_> = made.into_par_iter().map(make).collect();
        for (b, pixels) in made {
            self.blocks[b] = Some(Arc::new(pixels));
        }
        self.beyond(frame, &touched);
    }

    /// Repeats what changed beyond the edges of the islands.
    fn beyond(&mut self, frame: &Frame, touched: &[usize]) -> Vec<usize> {
        let n = self.planes;
        // What islands repeat beyond their edges, in the blocks around too.
        let reach = (frame.padding as usize).div_ceil(BLOCK) as i64;
        let side = frame.across as i64;
        let mut around: Vec<usize> = touched
            .iter()
            .flat_map(|b| {
                let (x, y) = (*b as i64 % side, *b as i64 / side);
                let near =
                    (-reach..=reach).flat_map(move |j| (-reach..=reach).map(move |i| (i, j)));
                near.map(move |(i, j)| (x + i, y + j))
            })
            .filter(|(x, y)| (0..side).contains(x) && (0..side).contains(y))
            .map(|(x, y)| (y * side + x) as usize)
            .filter(|b| !frame.gutter[*b].is_empty())
            .collect();
        around.sort_unstable();
        around.dedup();
        let size = frame.size as usize;
        let read = |b: &usize| {
            let mut own: Option<Vec<u16>> = None;
            for &(at, from) in &frame.gutter[*b] {
                let to = at as usize * n;
                let new = self.at(from as usize % size, from as usize / size);
                let old = match (&own, &self.blocks[*b]) {
                    (Some(own), _) => own.get(to..to + n),
                    (None, Some(block)) => block.get(to..to + n),
                    (None, None) => None,
                };
                let nothing = |p: Option<&[u16]>| p.is_none_or(|p| p.iter().all(|v| *v == 0));
                if new == old || nothing(new) && nothing(old) {
                    continue;
                }
                let own = own.get_or_insert_with(|| {
                    let block = self.blocks[*b].as_ref();
                    block.map_or_else(|| vec![0; AREA * n], |b| (**b).clone())
                });
                match new {
                    Some(new) => own[to..to + n].copy_from_slice(new),
                    None => own[to..to + n].fill(0),
                }
            }
            own.map(|own| (*b, own))
        };
        let beyond: Vec<_> = around.par_iter().filter_map(read).collect();
        let mut changed = touched.to_vec();
        for (b, pixels) in beyond {
            self.blocks[b] = Some(Arc::new(pixels));
            changed.push(b);
        }
        changed.sort_unstable();
        changed.dedup();
        changed
    }
}

/// A stroke that is still being drawn.
pub struct Open {
    mark: Mark,
    print: Print,
    cover: Cover,
    /// The prints that each path has had.
    laid: Vec<usize>,
    before: Painted,
    colour: Colour,
}

/// The marks of a layer on one tile.
pub struct Easel {
    pub frame: Arc<Frame>,
    inks: bool,
    done: Vec<Arc<Mark>>,
    now: Painted,
    /// What was there after so many marks.
    kept: Vec<(usize, Painted)>,
}

impl Easel {
    pub fn new(frame: Arc<Frame>, inks: bool) -> Self {
        let now = Painted::new(&frame, inks);
        Self {
            frame,
            inks,
            done: Vec::new(),
            kept: vec![(0, now.clone())],
            now,
        }
    }

    pub fn now(&self) -> &Painted {
        &self.now
    }

    pub fn inks(&self) -> bool {
        self.inks
    }

    /// How many marks at the start are those of `marks`.
    pub fn common(&self, marks: &Marks) -> usize {
        let both = self.done.iter().zip(&*marks.0);
        both.take_while(|(a, b)| same(a, b)).count()
    }

    /// Comes to `marks` by the shortest way; gives the blocks that changed,
    /// or None if it was stopped.
    pub fn go_to(&mut self, marks: &Marks, go_on: &dyn Fn() -> bool) -> Option<Vec<usize>> {
        let common = self.common(marks);
        if common == self.done.len() && common == marks.len() {
            return Some(Vec::new());
        }
        let before = self.now.clone();
        if common < self.done.len() {
            self.kept.retain(|k| k.0 <= common);
            let (count, painted) = self.kept.last()?.clone();
            self.now = painted;
            self.done.truncate(count);
        }
        for mark in &marks.0[self.done.len()..] {
            if !go_on() {
                return None;
            }
            self.put(mark);
        }
        Some(self.now.differs(&before))
    }

    fn keep(&mut self, mark: Arc<Mark>) {
        self.done.push(mark);
        self.kept.push((self.done.len(), self.now.clone()));
        if self.kept.len() > KEPT {
            // The start stays, and of the old ones every other.
            let third = KEPT / 3;
            let mut i = 0;
            self.kept.retain(|_| {
                i += 1;
                i == 1 || i > third || i % 2 == 0
            });
        }
    }

    fn put(&mut self, mark: &Arc<Mark>) {
        if let What::Shots(shots) = &mark.what {
            if self.inks {
                let cast = Cast::new(&self.frame.body, &shots.list, shots.fill);
                if !cast.is_empty() {
                    let made = self.frame.cast(&cast, shots.doubt);
                    self.now.cast(&self.frame, made);
                }
            }
            self.keep(Arc::clone(mark));
            return;
        }
        let mut cover = Cover::default();
        let touched = match &mark.what {
            What::Stroke {
                brush, paths, up, ..
            } => {
                let print = Print::new(brush);
                let of =
                    |(i, p): (usize, &Vec<_>)| dabs(brush, p, *up, (mark.seed, i as u32), 0, true);
                let all: Vec<Dab> = paths.iter().enumerate().flat_map(of).collect();
                // In parts: the list of what touches what may be long.
                let mut touched = Vec::new();
                for part in all.chunks(4096) {
                    let work = Work::new(&self.frame.body, part, &print);
                    touched.extend(self.frame.cover(&work, &mut cover));
                }
                touched
            }
            What::Fill { spread, at, normal } => {
                let from = self.frame.body.home(*at, *normal);
                let faces = from.map(|f| self.frame.body.filled(*spread, &f));
                let faces = faces.unwrap_or_default().into_iter();
                let work = Work {
                    dabs: &[],
                    print: None,
                    pairs: faces.map(|f| (0, f)).collect(),
                };
                self.frame.cover(&work, &mut cover)
            }
            What::Shots(_) => Vec::new(),
        };
        let mut touched = touched;
        touched.sort_unstable();
        touched.dedup();
        let before = self.now.clone();
        let colour = Colour::new(mark, self.inks);
        self.now
            .lay(&self.frame, &before, &cover, &colour, &touched);
        self.keep(Arc::clone(mark));
    }

    /// Begins a stroke that grows by [`Easel::grow`].
    pub fn open(&self, mark: Mark) -> Option<Open> {
        let What::Stroke { brush, .. } = &mark.what else {
            return None;
        };
        Some(Open {
            print: Print::new(brush),
            colour: Colour::new(&mark, self.inks),
            cover: Cover::default(),
            laid: Vec::new(),
            before: self.now.clone(),
            mark,
        })
    }

    /// Adds points to the paths of a stroke, `more` by path. The blocks that
    /// changed are given.
    pub fn grow(&mut self, open: &mut Open, more: &[Vec<crate::Point>], ended: bool) -> Vec<usize> {
        let What::Stroke {
            brush, paths, up, ..
        } = &mut open.mark.what
        else {
            return Vec::new();
        };
        paths.resize(paths.len().max(more.len()), Vec::new());
        open.laid.resize(paths.len(), 0);
        let mut all = Vec::new();
        for (i, path) in paths.iter_mut().enumerate() {
            if let Some(more) = more.get(i) {
                path.extend(more);
            }
            let new = dabs(
                brush,
                path,
                *up,
                (open.mark.seed, i as u32),
                open.laid[i],
                ended,
            );
            open.laid[i] += new.len();
            all.extend(new);
        }
        if all.is_empty() {
            return Vec::new();
        }
        let work = Work::new(&self.frame.body, &all, &open.print);
        let touched = self.frame.cover(&work, &mut open.cover);
        self.now.lay(
            &self.frame,
            &open.before,
            &open.cover,
            &open.colour,
            &touched,
        )
    }

    /// Ends a stroke; `mark` is the whole of it as it goes into the project.
    pub fn close(&mut self, mark: Arc<Mark>) {
        self.keep(mark);
    }

    /// Takes back a stroke that is not to stay.
    pub fn drop_open(&mut self, open: Open) -> Vec<usize> {
        let changed = self.now.differs(&open.before);
        self.now = open.before;
        changed
    }
}
