// SPDX-License-Identifier: Apache-2.0

//! Packs islands into the square of the map. Each is drawn on a grid with
//! its real outline, so small ones go into the bays of large ones. Islands
//! are turned but never mirrored.

use glam::Vec2;
use rayon::prelude::*;

use crate::topology::Island;
use crate::{Error, Progress};

/// The most cells along the side of the grid.
const FINE: usize = 1024;
/// Finer cells gain no place on a map.
const CELLS_IN_PIXEL: u32 = 4;
const COARSE: usize = 256;

/// Where an island goes: `uv = turn(source) * scale + shift`, in units of
/// one tile, V down, tile 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// In radians.
    pub turn: f32,
    pub shift: Vec2,
    pub tile: u32,
}

pub struct Packed {
    pub scale: f32,
    pub places: Vec<Place>,
}

pub struct Order {
    /// Side of the map in pixels.
    pub size: u32,
    /// Between islands, as a share of the map.
    pub padding: f32,
    pub tiles: u32,
    pub rotate: bool,
    /// A wanted scale; None fills the map.
    pub scale: Option<f32>,
}

/// An island ready to be drawn: turned so that its box is the smallest.
struct Piece {
    turn: f32,
    points: Vec<Vec2>,
    size: Vec2,
}

fn turned(points: &[Vec2], turn: f32) -> (Vec<Vec2>, Vec2) {
    let by = Vec2::from_angle(turn);
    let mut out: Vec<Vec2> = points.iter().map(|p| by.rotate(*p)).collect();
    let low = out.iter().fold(Vec2::MAX, |a, &b| a.min(b));
    let high = out.iter().fold(Vec2::MIN, |a, &b| a.max(b));
    for p in &mut out {
        *p -= low;
    }
    (out, high - low)
}

/// The turn that gives the smallest box; it lies along a side of the hull.
pub fn upright(points: &[Vec2]) -> f32 {
    let mut sorted: Vec<Vec2> = points.to_vec();
    sorted.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut hull: Vec<Vec2> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let walk = |p: Vec2, hull: &mut Vec<Vec2>| {
            while let [.., a, b] = &hull[start..]
                && (*b - *a).perp_dot(p - *a) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        };
        if pass == 0 {
            sorted.iter().for_each(|&p| walk(p, &mut hull));
        } else {
            sorted.iter().rev().for_each(|&p| walk(p, &mut hull));
        }
        hull.pop();
    }
    let mut best = (f32::INFINITY, 0.0);
    for i in 0..hull.len() {
        let along = (hull[(i + 1) % hull.len()] - hull[i]).normalize_or_zero();
        if along == Vec2::ZERO {
            continue;
        }
        let back = Vec2::new(along.x, -along.y);
        let (mut low, mut high) = (Vec2::MAX, Vec2::MIN);
        for p in &hull {
            let p = back.rotate(*p);
            low = low.min(p);
            high = high.max(p);
        }
        let area = (high - low).element_product();
        if area < best.0 * 0.9999 {
            // The least turn that does it, so an upright island stays.
            let quarter = std::f32::consts::FRAC_PI_2;
            let turn = back.to_angle();
            best = (area, turn - (turn / quarter).round() * quarter);
        }
    }
    best.1
}

const WORDS: usize = FINE / 64;
type Row = [u64; WORDS];

/// An island on the grid.
struct Mask {
    /// Runs of cells in each row, from and to.
    solid: Vec<Vec<(u16, u16)>>,
    /// The same with the padding round it; starts `pad` cells before.
    wide: Vec<Vec<(u16, u16)>>,
    pad: usize,
    width: usize,
}

impl Mask {
    /// `points` in cells.
    fn new(points: &[Vec2], corners: &[[u32; 3]], pad: usize) -> Self {
        let high = points.iter().fold(Vec2::ZERO, |a, &b| a.max(b));
        let (width, height) = (high.x as usize + 1, high.y as usize + 1);
        let mut rows: Vec<Vec<(u16, u16)>> = vec![Vec::new(); height];
        for t in corners {
            let p = t.map(|v| points[v as usize]);
            let low = p[0].min(p[1]).min(p[2]);
            let top = p[0].max(p[1]).max(p[2]);
            for (y, row) in rows
                .iter_mut()
                .enumerate()
                .take(top.y as usize + 1)
                .skip(low.y as usize)
            {
                // The part of the triangle between y and y + 1.
                let (from, to) = (y as f32, y as f32 + 1.0);
                let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
                for k in 0..3 {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    if a.y >= from && a.y <= to {
                        left = left.min(a.x);
                        right = right.max(a.x);
                    }
                    for line in [from, to] {
                        if (a.y - line) * (b.y - line) < 0.0 {
                            let x = a.x + (b.x - a.x) * (line - a.y) / (b.y - a.y);
                            left = left.min(x);
                            right = right.max(x);
                        }
                    }
                }
                if left <= right {
                    row.push((left.max(0.0) as u16, right as u16 + 1));
                }
            }
        }
        for row in &mut rows {
            merge(row);
        }
        let mut wide: Vec<Vec<(u16, u16)>> = vec![Vec::new(); height + 2 * pad];
        for (y, row) in rows.iter().enumerate() {
            for dy in 0..=2 * pad {
                let off = dy as f32 - pad as f32;
                let reach = ((pad * pad) as f32 - off * off).max(0.0).sqrt().ceil() as u16;
                let grown = row
                    .iter()
                    .map(|&(a, b)| (a + pad as u16 - reach, b + pad as u16 + reach));
                wide[y + dy].extend(grown);
            }
        }
        for row in &mut wide {
            merge(row);
        }
        Self {
            solid: rows,
            wide,
            pad,
            width,
        }
    }
}

fn merge(runs: &mut Vec<(u16, u16)>) {
    runs.sort_unstable();
    runs.dedup_by(|next, last| {
        let touch = next.0 <= last.1;
        if touch {
            last.1 = last.1.max(next.1);
        }
        touch
    });
}

/// Moves a row `by` cells to the left; what comes in is free.
fn left(row: &Row, by: usize) -> Row {
    let (words, bits) = (by / 64, by % 64);
    let mut out = [0; WORDS];
    for (i, o) in out.iter_mut().enumerate() {
        let at = |j: usize| row.get(i + words + j).copied().unwrap_or(0);
        *o = if bits == 0 {
            at(0)
        } else {
            at(0) >> bits | at(1) << (64 - bits)
        };
    }
    out
}

/// A tile being filled.
struct Tile {
    side: usize,
    rows: Vec<Row>,
    /// The longest free run of each row.
    free: Vec<u16>,
    /// Boxes that found no place; larger ones need not look.
    refused: Vec<Vec2>,
}

fn longest_free(row: &Row, side: usize) -> u16 {
    let (mut best, mut run) = (0, 0);
    let mut x = 0;
    while x < side {
        let word = row[x / 64] >> (x % 64);
        let rest = (64 - x % 64).min(side - x);
        if word & 1 == 0 {
            let free = (word.trailing_zeros() as usize).min(rest);
            run += free;
            x += free;
        } else {
            best = best.max(run);
            run = 0;
            x += (word.trailing_ones() as usize).min(rest);
        }
    }
    best.max(run) as u16
}

impl Tile {
    fn new(side: usize) -> Self {
        Self {
            side,
            rows: vec![[0; WORDS]; side],
            free: vec![side as u16; side],
            refused: Vec::new(),
        }
    }

    /// The lowest place for `mask` in rows below `limit`: its first solid
    /// cell.
    fn find(&self, mask: &Mask, margin: usize, limit: usize) -> Option<(usize, usize)> {
        let height = mask.solid.len();
        let last_x = self.side.checked_sub(margin + mask.width)?;
        let last_y = self.side.checked_sub(margin + height)?;
        if last_x < margin {
            return None;
        }
        // The widest rows say no the soonest.
        let mut order: Vec<usize> = (0..mask.wide.len()).collect();
        let cells = |r: &usize| {
            let runs = mask.wide[*r].iter();
            std::cmp::Reverse(runs.map(|(a, b)| u32::from(b - a)).sum::<u32>())
        };
        order.sort_by_key(cells);
        // Solid runs need free ones as long.
        let need: Vec<u16> = mask
            .solid
            .iter()
            .map(|runs| runs.iter().map(|(a, b)| b - a).max().unwrap_or(0))
            .collect();
        let mut y = margin;
        while y <= last_y.min(limit) {
            if (0..height).any(|r| self.free[y + r] < need[r]) {
                y += 1;
                continue;
            }
            let mut taken: Row = [0; WORDS];
            // Only x from `margin` to `last_x` count.
            for (i, w) in taken.iter_mut().enumerate() {
                for bit in [margin, last_x + 1] {
                    let whole = if bit >= (i + 1) * 64 {
                        u64::MAX
                    } else if bit > i * 64 {
                        (1 << (bit - i * 64)) - 1
                    } else {
                        0
                    };
                    *w = if bit == margin { whole } else { *w | !whole };
                }
            }
            let mut full = false;
            for &r in &order {
                // Row `r` of the mask lies on this one of the tile.
                let Some(row) = (y + r).checked_sub(mask.pad).and_then(|i| self.rows.get(i)) else {
                    continue;
                };
                if row.iter().all(|w| *w == 0) {
                    continue;
                }
                for &(a, b) in &mask.wide[r] {
                    // x is taken if any cell from x + a - pad to x + b - pad
                    // is: smear the row over that many cells.
                    let length = usize::from(b - a);
                    let mut smear = *row;
                    let mut done = 1;
                    while done < length {
                        let step = done.min(length - done);
                        let moved = left(&smear, step);
                        for (s, m) in smear.iter_mut().zip(moved) {
                            *s |= m;
                        }
                        done += step;
                    }
                    let a = usize::from(a);
                    let moved = if a >= mask.pad {
                        left(&smear, a - mask.pad)
                    } else {
                        right(&smear, mask.pad - a, row, length)
                    };
                    for (t, m) in taken.iter_mut().zip(moved) {
                        *t |= m;
                    }
                }
                if taken.iter().all(|w| *w == u64::MAX) {
                    full = true;
                    break;
                }
            }
            if !full && let Some(i) = taken.iter().position(|w| *w != u64::MAX) {
                let x = i * 64 + taken[i].trailing_ones() as usize;
                return Some((x, y));
            }
            y += 1;
        }
        None
    }

    fn put(&mut self, mask: &Mask, x: usize, y: usize) {
        for (r, runs) in mask.solid.iter().enumerate() {
            for &(a, b) in runs {
                for cell in x + usize::from(a)..x + usize::from(b) {
                    self.rows[y + r][cell / 64] |= 1 << (cell % 64);
                }
            }
            self.free[y + r] = longest_free(&self.rows[y + r], self.side);
        }
    }
}

/// Moves a smeared row `by` cells to the right. The cells before the first
/// see only a part of the run.
fn right(smear: &Row, by: usize, row: &Row, length: usize) -> Row {
    let (words, bits) = (by / 64, by % 64);
    let mut out = [0; WORDS];
    for (i, word) in out.iter_mut().enumerate() {
        let at = |j: usize| i.checked_sub(words + j).map_or(0, |i| smear[i]);
        *word = if bits == 0 {
            at(0)
        } else {
            at(0) << bits | at(1) >> (64 - bits)
        };
    }
    for x in 0..by {
        // Cells x - by to x - by + length, of which those below 0 are free.
        let to = (x + length).saturating_sub(by);
        if (0..to.min(FINE)).any(|c| row[c / 64] >> (c % 64) & 1 == 1) {
            out[x / 64] |= 1 << (x % 64);
        }
    }
    out
}

/// Tries to place all pieces at `scale`.
fn attempt(
    pieces: &[(usize, &Island, Piece)],
    order: &Order,
    side: usize,
    scale: f32,
    stop: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<Place>> {
    let cells = scale * side as f32;
    let pad = (order.padding * side as f32).ceil() as usize;
    let margin = (order.padding * side as f32 / 2.0).ceil() as usize;
    let mut tiles: Vec<Tile> = (0..order.tiles.max(1)).map(|_| Tile::new(side)).collect();
    let mut places = vec![Place::default(); pieces.len()];
    let turns: &[u32] = if order.rotate { &[0, 1, 2, 3] } else { &[0] };
    for (index, island, piece) in pieces {
        if stop() {
            return None;
        }
        if piece.size.max_element() * cells > side as f32 {
            return None;
        }
        let masks: Vec<(u32, Mask)> = turns
            .iter()
            .map(|&q| {
                let points: Vec<Vec2> = piece
                    .points
                    .iter()
                    .map(|&p| quarter(p, piece.size, q) * cells)
                    .collect();
                (q, Mask::new(&points, &island.corners, pad))
            })
            .collect();
        let mut found = None;
        for (number, tile) in tiles.iter_mut().enumerate() {
            let mut size = piece.size * cells;
            if order.rotate {
                size = Vec2::new(size.max_element(), size.min_element());
            }
            if tile.refused.iter().any(|r| size.cmpge(*r).all()) {
                continue;
            }
            let mut best: Option<(usize, usize, usize, usize)> = None;
            for (i, (_, mask)) in masks.iter().enumerate() {
                let height = mask.solid.len();
                let limit = best.map_or(side, |b| b.0.saturating_sub(height));
                if let Some((x, y)) = tile.find(mask, margin, limit)
                    && best.is_none_or(|b| (y + height, x) < (b.0, b.1))
                {
                    best = Some((y + height, x, y, i));
                }
            }
            if let Some((_, x, y, i)) = best {
                tile.put(&masks[i].1, x, y);
                found = Some((number as u32, x, y, masks[i].0));
                break;
            }
            tile.refused.push(size);
        }
        let (tile, x, y, q) = found?;
        places[*index] = Place {
            turn: piece.turn + q as f32 * std::f32::consts::FRAC_PI_2,
            shift: Vec2::new(x as f32, y as f32) / side as f32,
            tile,
        };
    }
    Some(places)
}

/// Turns a point of a box of `size` by `q` quarters, keeping the corner of
/// the box at zero.
fn quarter(p: Vec2, size: Vec2, q: u32) -> Vec2 {
    match q {
        0 => p,
        1 => Vec2::new(size.y - p.y, p.x),
        2 => size - p,
        _ => Vec2::new(p.y, size.x - p.x),
    }
}

/// Places the islands; their UV are in metres. None: they do not fit at the
/// wanted scale.
pub fn pack(
    islands: &[Island],
    order: &Order,
    progress: Progress<'_>,
) -> Result<Option<Packed>, Error> {
    let mut pieces: Vec<(usize, &Island, Piece)> = islands
        .par_iter()
        .enumerate()
        .map(|(i, island)| {
            let turn = if order.rotate {
                upright(&island.uv)
            } else {
                0.0
            };
            let (points, size) = turned(&island.uv, turn);
            (i, island, Piece { turn, points, size })
        })
        .collect();
    // Large ones first.
    let bulk = |p: &Piece| p.size.element_product() + p.size.max_element().powi(2) * 0.25;
    pieces.sort_by(|a, b| bulk(&b.2).total_cmp(&bulk(&a.2)).then(a.0.cmp(&b.0)));
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let ask = |share: f32| {
        let go = progress(share);
        if !go {
            stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        go
    };
    let stop = || stopped.load(std::sync::atomic::Ordering::Relaxed) || !ask(0.5);
    let finish = |scale: f32, mut places: Vec<Place>| {
        // The corner of the box goes to its cell.
        for (place, island) in places.iter_mut().zip(islands) {
            let by = Vec2::from_angle(place.turn);
            let low = island
                .uv
                .iter()
                .fold(Vec2::MAX, |a, &p| a.min(by.rotate(p)));
            place.shift -= if low.is_finite() {
                low * scale
            } else {
                Vec2::ZERO
            };
        }
        Packed { scale, places }
    };
    let answer = |out: Option<Packed>| {
        if stopped.load(std::sync::atomic::Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(out)
        }
    };
    let fine = (order.size.saturating_mul(CELLS_IN_PIXEL) as usize).clamp(COARSE, FINE);
    if let Some(scale) = order.scale {
        let places = attempt(&pieces, order, fine, scale, &stop);
        return answer(places.map(|p| finish(scale, p)));
    }
    let area: f64 = islands.iter().map(|i| f64::from(i.uv_area())).sum();
    let longest = pieces
        .iter()
        .map(|p| p.2.size.max_element())
        .fold(0.0, f32::max);
    if !(area > 0.0 && longest > 0.0) {
        // Nothing with an area: all lie in a corner.
        return answer(Some(finish(1.0, vec![Place::default(); islands.len()])));
    }
    // The largest scale there can be; several guesses at once close in.
    let ceiling = (f64::from(order.tiles.max(1)) / area).sqrt() as f32;
    let mut best: Option<(f32, Vec<Place>)> = None;
    let (mut low, mut high) = (0.0f32, ceiling.min(1.0 / longest * 1.42));
    for (round, side) in [COARSE, COARSE, fine, fine].into_iter().enumerate() {
        if round == 2 {
            // The fine grid wastes less than the coarse one.
            best = None;
            (low, high) = (low * 0.97, (low * 1.2).min(ceiling));
        }
        let mut guesses: Vec<f32> = match round {
            0 => (1..=12).map(|i| high * i as f32 / 12.0).collect(),
            _ => (1..=8)
                .map(|i| low + (high - low) * i as f32 / 9.0)
                .collect(),
        };
        if round == 2 {
            guesses.push(low);
        }
        let tried: Vec<(f32, Option<Vec<Place>>)> = guesses
            .into_par_iter()
            .map(|scale| (scale, attempt(&pieces, order, side, scale, &stop)))
            .collect();
        let step = |s: f32, o: f32| (s - o).abs();
        let mut miss = high;
        for (scale, places) in tried {
            match places {
                Some(p) if best.as_ref().is_none_or(|b| b.0 < scale) => best = Some((scale, p)),
                Some(_) => {}
                None => {
                    let known = best.as_ref().map_or(0.0, |b| b.0);
                    if scale > known && step(scale, known) < step(miss, known) {
                        miss = scale;
                    }
                }
            }
        }
        if stopped.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match &best {
            Some((scale, _)) => (low, high) = (*scale, miss.max(*scale * 1.001)),
            // Even the lowest guess was too large.
            None if round == 0 => (low, high) = (0.0, high / 12.0),
            None => high = low.max(high / 9.0),
        }
        if !ask(0.2 + 0.2 * round as f32) {
            return Err(Error::Cancelled);
        }
    }
    // Many islands with wide padding: go down until they fit.
    let mut scale = low.max(ceiling / 200.0);
    while best.is_none() && scale > ceiling * 1e-5 {
        scale *= 0.7;
        best = attempt(&pieces, order, fine, scale, &stop).map(|p| (scale, p));
        if stopped.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
    }
    answer(best.map(|(scale, places)| finish(scale, places)))
}

/// The corner of a tile: 1001 is 0, 1002 to its right, 1011 above it.
pub fn tile_corner(tile: u32) -> Vec2 {
    Vec2::new((tile % 10) as f32, -((tile / 10) as f32))
}
