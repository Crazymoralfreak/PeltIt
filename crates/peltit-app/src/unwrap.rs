// SPDX-License-Identifier: Apache-2.0

//! The UV of the Low-Poly in the window. The project says how it is made; a
//! thread makes it, and the last layout stays in sight until the new one is
//! ready.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eframe::egui;
use glam::{Vec2, Vec3};
use peltit_mesh::{Part, Scene};
use peltit_project::Slot;
use peltit_uv::{Cut, Edge, Error, Island, Layout, Net, Settings};
use rayon::prelude::*;

use crate::asset::{Asset, Model, News};
use crate::uv_view::UvView;

/// What drawing an island takes, worked out once.
pub struct Sketch {
    /// Sides on the border and between polygons, by vertices of the island.
    pub border: Vec<[u32; 2]>,
    pub inner: Vec<[u32; 2]>,
    /// By triangle, 1 for none.
    pub stretch: Vec<f32>,
    /// The mean of it by vertex, for islands with too many triangles.
    pub soft: Vec<f32>,
    pub low: Vec2,
    pub high: Vec2,
}

impl Sketch {
    fn new(layout: &Layout, scene: &Scene, i: usize, island: &Island) -> Self {
        let polygons = scene.parts.get(island.part as usize).map(|p| &p.polygons);
        let polygon = |t: u32| polygons.and_then(|p| p.get(t as usize)).copied();
        let mut sides: Vec<(Edge, u32)> = island
            .triangles
            .iter()
            .zip(&island.corners)
            .flat_map(|(&t, c)| {
                let name = polygon(t).unwrap_or(t);
                (0..3).map(move |k| (peltit_uv::edge(c[k], c[(k + 1) % 3]), name))
            })
            .collect();
        sides.sort_unstable();
        let (mut border, mut inner) = (Vec::new(), Vec::new());
        for group in sides.chunk_by(|a, b| a.0 == b.0) {
            match group {
                [one] => border.push(one.0),
                [a, b] if a.1 == b.1 => {}
                _ => inner.push(group[0].0),
            }
        }
        let (low, high) = island.bounds();
        let stretch = layout.stretch(scene, i);
        let mut sums = vec![(0.0, 0.0); island.uv.len()];
        for (t, s) in island.corners.iter().zip(&stretch) {
            for c in t {
                let sum = &mut sums[*c as usize];
                *sum = (sum.0 + s, sum.1 + 1.0);
            }
        }
        Self {
            border,
            inner,
            soft: sums.iter().map(|(s, n)| s / f32::max(*n, 1.0)).collect(),
            stretch,
            low,
            high,
        }
    }
}

/// A finished layout with all that the window shows of it.
pub struct Unwrapped {
    /// The model it was made from.
    base: u64,
    /// The settings of the project it answers.
    pub wanted: Settings,
    pub shape: u64,
    pub layout: Layout,
    /// The model with the new UV.
    pub model: Model,
    pub sketch: Vec<Sketch>,
    pub seams: Vec<Vec<Edge>>,
    pub nets: Arc<Vec<Net>>,
}

fn make(
    base: &Model,
    wanted: Settings,
    last: Option<&Unwrapped>,
    progress: peltit_uv::Progress<'_>,
) -> Result<Unwrapped, Error> {
    let scene = &*base.scene;
    let layout = peltit_uv::unwrap(scene, &wanted, last.map(|l| &l.layout), progress)?;
    let ((model, seams), (sketch, nets)) = rayon::join(
        || rayon::join(|| base.with_uv(layout.apply(scene)), || layout.seams(scene)),
        || {
            rayon::join(
                || {
                    let islands = layout.islands.par_iter().enumerate();
                    let sketch = |(i, island)| Sketch::new(&layout, scene, i, island);
                    islands.map(sketch).collect()
                },
                || match last {
                    Some(l) => Arc::clone(&l.nets),
                    None => Arc::new(scene.parts.par_iter().map(Net::new).collect()),
                },
            )
        },
    );
    Ok(Unwrapped {
        base: base.number,
        wanted,
        shape: last.map_or_else(|| peltit_uv::shape(scene), |l| l.shape),
        layout,
        model,
        sketch,
        seams,
        nets,
    })
}

struct Job {
    number: u64,
    base: u64,
    wanted: Settings,
    cancelled: Arc<AtomicBool>,
    /// The share that is done, by a thousand.
    done: Arc<AtomicU32>,
}

/// Which view the edge under the pointer was found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Model,
    Map,
}

#[derive(Default)]
pub struct Uv {
    pub done: Option<Arc<Unwrapped>>,
    job: Option<Job>,
    next_job: u64,
    /// Why there is no layout for these settings of this model.
    trouble: Option<(u64, Settings, Error)>,
    /// The seams to show: those of the project, before their layout is
    /// ready, else those of the layout.
    pub edges: Vec<Vec<Edge>>,
    /// Grows whenever `edges` change.
    pub stamp: u64,
    edges_of: Option<(Cut, u64)>,
    /// Seams are edited in the 3D view.
    pub cutting: bool,
    pub hover: Option<(Place, usize, Edge)>,
    /// The last edge clicked, and whether it became a seam.
    pub last_cut: Option<(usize, Edge, bool)>,
    pub view: UvView,
}

impl Uv {
    fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// The share that is done while a layout is made.
    pub fn progress(&self) -> Option<f32> {
        let job = self.job.as_ref()?;
        Some(job.done.load(Ordering::Relaxed) as f32 / 1000.0)
    }

    pub fn trouble(&self) -> Option<&Error> {
        self.trouble.as_ref().map(|t| &t.2)
    }

    pub fn retry(&mut self) {
        self.trouble = None;
    }

    /// Sets the edge under the pointer as `place` sees it.
    pub fn point_at(&mut self, place: Place, edge: Option<(usize, Edge)>) {
        match edge {
            Some((part, edge)) => self.hover = Some((place, part, edge)),
            None if self.hover.is_some_and(|h| h.0 == place) => self.hover = None,
            None => {}
        }
    }
}

/// A move of islands: about `pivot`, then by `shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Delta {
    pub pivot: Vec2,
    pub turn: f32,
    pub scale: f32,
    pub shift: Vec2,
}

impl Delta {
    pub fn shift(shift: Vec2) -> Self {
        Self {
            pivot: Vec2::ZERO,
            turn: 0.0,
            scale: 1.0,
            shift,
        }
    }

    pub fn apply(&self, p: Vec2) -> Vec2 {
        let by = Vec2::from_angle(self.turn);
        self.pivot + by.rotate(p - self.pivot) * self.scale + self.shift
    }
}

/// The point of the model under `at` on a triangle of the map.
pub fn on_model(part: &Part, triangle: u32, uv: [Vec2; 3], at: Vec2) -> Option<Vec3> {
    let [a, b, c] = part.corners(triangle as usize)?;
    let (ab, ac) = (uv[1] - uv[0], uv[2] - uv[0]);
    let area = ab.perp_dot(ac);
    let (s, t) = (
        (at - uv[0]).perp_dot(ac) / area,
        ab.perp_dot(at - uv[0]) / area,
    );
    (s.is_finite() && t.is_finite()).then(|| a + (b - a) * s + (c - a) * t)
}

impl Asset {
    /// The layout that answers the project as it is now.
    pub fn unwrapped(&self) -> Option<&Arc<Unwrapped>> {
        let wanted = self.history.now().uv()?;
        self.uv.done.as_ref().filter(|d| d.wanted == *wanted)
    }

    /// Brings the layout in line with the project. Runs in every frame.
    pub fn tend_uv(&mut self, ctx: &egui::Context) {
        let base = self.model(Slot::Low).cloned();
        let wanted = self.history.now().uv();
        let (Some(base), Some(wanted)) = (base, wanted) else {
            self.uv.stop();
            self.uv.done = None;
            self.uv.trouble = None;
            self.uv.edges.clear();
            self.uv.edges_of = None;
            self.uv.hover = None;
            self.uv.last_cut = None;
            return;
        };
        let uv = &mut self.uv;
        if uv.done.as_ref().is_some_and(|d| d.base != base.number) {
            uv.done = None;
            uv.last_cut = None;
        }
        if let Some(done) = &uv.done {
            let of = Some((&wanted.cut, done.model.number));
            if uv.edges_of.as_ref().map(|(c, n)| (c, *n)) != of {
                uv.edges = match &wanted.cut {
                    Cut::Seams { edges } if wanted.shape == done.shape => edges.clone(),
                    _ => done.seams.clone(),
                };
                uv.edges_of = Some((wanted.cut.clone(), done.model.number));
                uv.stamp += 1;
            }
        } else if uv.edges_of.take().is_some() {
            uv.edges.clear();
            uv.stamp += 1;
        }
        let same = |b: u64, s: &Settings| b == base.number && s == wanted;
        if uv.done.as_ref().is_some_and(|d| same(d.base, &d.wanted)) {
            uv.stop();
            return;
        }
        if uv.trouble.as_ref().is_some_and(|t| same(t.0, &t.1))
            || uv.job.as_ref().is_some_and(|j| same(j.base, &j.wanted))
        {
            return;
        }
        uv.stop();
        uv.trouble = None;
        uv.next_job += 1;
        let job = Job {
            number: uv.next_job,
            base: base.number,
            wanted: wanted.clone(),
            cancelled: Arc::default(),
            done: Arc::default(),
        };
        let (number, wanted) = (job.number, job.wanted.clone());
        let (cancelled, share) = (Arc::clone(&job.cancelled), Arc::clone(&job.done));
        let last = uv.done.clone();
        uv.job = Some(job);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let progress = |x: f32| {
                share.store((x * 1000.0) as u32, Ordering::Relaxed);
                !cancelled.load(Ordering::Relaxed)
            };
            let work = || make(&base, wanted, last.as_deref(), &progress);
            // A fault must end the job, not leave it running forever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or(Err(Error::Cancelled));
            let _ = send.send(News::Unwrapped(number, Box::new(result)));
            wake.request_repaint();
        });
    }

    pub(crate) fn uv_news(&mut self, number: u64, result: Result<Unwrapped, Error>) {
        // The answer of a stopped job is stale.
        let Some(job) = self.uv.job.take_if(|j| j.number == number) else {
            return;
        };
        self.uv.view.preview = None;
        match result {
            Ok(done) => {
                let tiles = |l: &Layout| l.settings.tiles;
                let old = self.uv.done.as_ref().map(|d| tiles(&d.layout));
                // Other tiles: all of them come into sight.
                self.uv.view.fit |= old.is_some_and(|old| old != tiles(&done.layout));
                self.uv.view.refresh(&done);
                self.uv.done = Some(Arc::new(done));
            }
            Err(e) => self.uv.trouble = Some((job.base, job.wanted, e)),
        }
    }

    pub fn cancel_uv(&mut self) {
        if let Some(job) = self.uv.job.take() {
            job.cancelled.store(true, Ordering::Relaxed);
            self.uv.trouble = Some((job.base, job.wanted, Error::Cancelled));
            self.uv.view.preview = None;
        }
    }

    /// Makes the layout at once, for a small model.
    pub fn unwrap_now(&mut self) {
        if let (Some(base), Some(wanted)) = (self.model(Slot::Low), self.history.now().uv())
            && let Ok(done) = make(base, wanted.clone(), None, &|_| true)
        {
            self.uv.done = Some(Arc::new(done));
        }
    }

    /// Whether every object of the Low-Poly has a UV in its file.
    pub fn has_file_uv(&self) -> bool {
        self.model(Slot::Low).is_some_and(|m| {
            let mut parts = m.scene.parts.iter();
            parts.all(|p| p.uvs.len() == p.triangles.len())
        })
    }

    pub fn start_uv(&mut self, cut: Cut) {
        self.show(Slot::Low);
        self.uv.view.fit = true;
        let how = Settings {
            cut,
            ..Settings::default()
        };
        self.history.change(|p| p.set_uv(Some(how)));
    }

    /// A step that changes the settings of the layout.
    pub fn change_uv(&mut self, change: impl FnOnce(&mut Settings)) {
        let Some(wanted) = self.history.now().uv() else {
            return;
        };
        let mut new = match &self.uv.done {
            // What was made by hand for another model must not come to life.
            Some(done) if wanted.shape != done.shape => Settings {
                shape: done.shape,
                ..wanted.untouched()
            },
            _ => wanted.clone(),
        };
        let old = new.clone();
        change(&mut new);
        let map = |s: &Settings| (s.size, s.padding, s.rotate, s.tiles, s.density);
        let same_cut = matches!((&new.cut, &old.cut), (Cut::Seams { .. }, _))
            || (&new.cut, new.flatten) == (&old.cut, old.flatten);
        if !same_cut {
            // Other islands: nothing done to the old ones holds.
            new.edits.clear();
        } else if (&new.cut, new.flatten, map(&new)) != (&old.cut, old.flatten, map(&old)) {
            new.forget_places();
        }
        if new != old {
            self.history.change(|p| p.set_uv(Some(new)));
        }
    }

    /// Makes `edges` of a part seams, or takes their seams away.
    pub fn cut(&mut self, part: usize, edges: &[Edge], on: bool) {
        let Some(done) = self.uv.done.clone() else {
            return;
        };
        let current = self.unwrapped().is_some();
        let base = self.model(Slot::Low).map(|m| Arc::clone(&m.scene));
        self.change_uv(|s| match &mut s.cut {
            Cut::Seams { edges: all } => {
                if all.len() <= part {
                    all.resize(part + 1, Vec::new());
                }
                all[part].retain(|e| !edges.contains(e));
                if on {
                    all[part].extend_from_slice(edges);
                    all[part].sort_unstable();
                }
            }
            // The seams the program found become those of the user.
            cut => {
                if let Some(scene) = base.filter(|_| current) {
                    *cut = done.layout.with_seams(&scene, part, edges, on);
                }
            }
        });
    }

    /// Moves islands, given by their places in the layout.
    pub fn move_islands(&mut self, islands: &[usize], delta: Delta) {
        let Some(done) = self.unwrapped().cloned() else {
            return;
        };
        self.change_uv(|s| {
            for &i in islands {
                let Some(base) = done.layout.base(i) else {
                    continue;
                };
                let (low, high) = base.bounds();
                let middle = (low + high) / 2.0;
                let e = s.edit(base.key());
                let at = delta.apply(middle + e.shift);
                e.turn = Vec2::from_angle(e.turn + delta.turn).to_angle();
                e.scale = (e.scale * delta.scale).clamp(0.01, 100.0);
                e.shift = (at - middle).clamp(Vec2::splat(-500.0), Vec2::splat(500.0));
            }
            s.edits.retain(|e| !e.is_idle());
        });
    }

    /// Moves each island by a shift of its own.
    pub fn shift_islands(&mut self, moves: &[(usize, Vec2)]) {
        let Some(done) = self.unwrapped().cloned() else {
            return;
        };
        self.change_uv(|s| {
            for &(i, by) in moves {
                if let Some(island) = done.layout.base(i) {
                    s.edit(island.key()).shift += by;
                }
            }
            s.edits.retain(|e| !e.is_idle());
        });
    }

    /// Changes what is done to islands before they are packed.
    pub fn shape_islands(&mut self, islands: &[(u32, u32)], change: impl Fn(&mut peltit_uv::Edit)) {
        self.change_uv(|s| {
            for &key in islands {
                change(s.edit(key));
            }
            // With other shapes the islands are packed anew.
            if !matches!(s.cut, Cut::Keep { pack: false }) {
                s.forget_places();
            }
            s.edits.retain(|e| !e.is_idle());
        });
    }

    /// Packs the islands anew, those moved by hand as well.
    pub fn pack_again(&mut self) {
        self.change_uv(|s| {
            if let Cut::Keep { pack } = &mut s.cut {
                *pack = true;
            }
            s.forget_places();
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_point_of_the_map_is_found_on_the_model() {
        let part = Part {
            points: vec![Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 4.0],
            triangles: vec![[0, 1, 2]],
            ..Part::default()
        };
        let uv = [Vec2::ZERO, Vec2::X, Vec2::Y];
        let at = on_model(&part, 0, uv, Vec2::new(0.25, 0.5)).unwrap();
        assert!(at.abs_diff_eq(Vec3::new(0.5, 2.0, 0.0), 1e-6));
        assert!(on_model(&part, 0, [Vec2::ZERO; 3], Vec2::X).is_none());
    }

    #[test]
    fn a_turn_about_a_pivot_moves_what_is_beside_it() {
        let turn = Delta {
            pivot: Vec2::ONE,
            turn: std::f32::consts::FRAC_PI_2,
            scale: 2.0,
            shift: Vec2::X,
        };
        assert!(
            turn.apply(Vec2::new(2.0, 1.0))
                .abs_diff_eq(Vec2::new(2.0, 3.0), 1e-6)
        );
    }
}
