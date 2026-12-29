// SPDX-License-Identifier: Apache-2.0

//! The thread that paints: it holds the layer under the brush and sends the
//! window the blocks of the maps that have changed.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use eframe::egui;
use peltit_material::{Patch, Stage};
use peltit_paint::{Body, Easel, Mark, Marks, Point, What};
use peltit_render::{Block, LAYERS};
use rayon::prelude::*;

enum Do {
    /// A mark that is only shown, as under the pointer; None takes it away.
    Show(Option<Box<Mark>>),
    Open(Box<Mark>),
    /// More points by path.
    Grow(Vec<Vec<Point>>),
    Close(Arc<Mark>),
    GoTo(Marks),
}

/// A block of a tile in the images that the view takes.
pub type Drawn = (Patch, [Block; LAYERS]);

pub struct Painter {
    queue: Option<Sender<Do>>,
    news: Receiver<Vec<Drawn>>,
    /// Orders that are not carried out yet.
    waiting: Arc<AtomicU64>,
    thread: Option<JoinHandle<Stage>>,
    /// The layer it paints.
    pub layer: usize,
    pub number: u64,
    pub body: Arc<Body>,
}

fn work(stage: &mut Stage, orders: Vec<Do>, showing: &mut bool) -> BTreeSet<Patch> {
    let mut changed = BTreeSet::new();
    for order in orders {
        // What is only shown gives way to all else.
        if std::mem::take(showing) {
            changed.extend(stage.lift());
        }
        changed.extend(match order {
            Do::Show(None) => Vec::new(),
            Do::Show(Some(mut mark)) => {
                *showing = true;
                let What::Stroke { paths, .. } = &mut mark.what else {
                    continue;
                };
                let paths = std::mem::take(paths);
                stage.open(&mark);
                stage.grow(&paths, true)
            }
            Do::Open(mark) => {
                stage.open(&mark);
                continue;
            }
            Do::Grow(more) => stage.grow(&more, false),
            Do::Close(mark) => stage.close(&mark),
            Do::GoTo(marks) => stage.go_to(&marks),
        });
    }
    changed
}

/// Puts what waits together, so a slow step does not make a long queue.
fn joined(orders: Vec<Do>) -> Vec<Do> {
    let mut out: Vec<Do> = Vec::new();
    for order in orders {
        match (out.last_mut(), order) {
            (Some(Do::Grow(all)), Do::Grow(more)) => {
                all.resize(all.len().max(more.len()), Vec::new());
                all.iter_mut().zip(more).for_each(|(a, m)| a.extend(m));
            }
            (Some(last @ Do::Show(_)), order @ Do::Show(_)) => *last = order,
            (Some(last @ Do::GoTo(_)), order @ Do::GoTo(_)) => *last = order,
            (_, order) => out.push(order),
        }
    }
    out
}

impl Painter {
    /// None when the layer is not seen anywhere.
    pub fn new(mut stage: Stage, layer: usize, wake: egui::Context) -> Option<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let body = stage.body()?;
        let (queue, incoming) = channel::<Do>();
        let (tell, news) = channel();
        let waiting = Arc::new(AtomicU64::new(0));
        let left = Arc::clone(&waiting);
        let thread = std::thread::Builder::new().name("brush".into());
        let thread = thread.spawn(move || {
            let mut showing = false;
            while let Ok(first) = incoming.recv() {
                let mut orders = vec![first];
                orders.extend(incoming.try_iter());
                let count = orders.len() as u64;
                let changed = work(&mut stage, joined(orders), &mut showing);
                if changed.is_empty() {
                    left.fetch_sub(count, Ordering::Release);
                    continue;
                }
                let all: Vec<Patch> = changed.into_iter().collect();
                let one = |p: &Patch| {
                    let (side, pixels) = stage.pixels(p)?;
                    let blocks = pixels.map(|pixels| Block::new(side, pixels));
                    let [Some(a), Some(b), Some(c), Some(d)] = blocks else {
                        return None;
                    };
                    Some((*p, [a, b, c, d]))
                };
                let sent = tell.send(all.par_iter().filter_map(one).collect());
                left.fetch_sub(count, Ordering::Release);
                if sent.is_err() {
                    break;
                }
                wake.request_repaint();
            }
            stage
        });
        Some(Self {
            queue: Some(queue),
            news,
            waiting,
            thread: thread.ok(),
            layer,
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            body,
        })
    }

    fn send(&self, order: Do) {
        if let Some(queue) = &self.queue {
            self.waiting.fetch_add(1, Ordering::Release);
            let _ = queue.send(order);
        }
    }

    pub fn show(&self, mark: Option<Mark>) {
        self.send(Do::Show(mark.map(Box::new)));
    }

    pub fn open(&self, mark: Mark) {
        self.send(Do::Open(Box::new(mark)));
    }

    pub fn grow(&self, more: Vec<Vec<Point>>) {
        self.send(Do::Grow(more));
    }

    pub fn close(&self, mark: Arc<Mark>) {
        self.send(Do::Close(mark));
    }

    pub fn go_to(&self, marks: Marks) {
        self.send(Do::GoTo(marks));
    }

    #[cfg(test)]
    pub fn waiting(&self) -> u64 {
        self.waiting.load(Ordering::Acquire)
    }

    pub fn news(&self) -> Vec<Drawn> {
        self.news.try_iter().flatten().collect()
    }

    /// Waits for what is under way, and gives the strokes back.
    pub fn end(mut self) -> Vec<Easel> {
        self.queue = None;
        let stage = self.thread.take().and_then(|t| t.join().ok());
        stage.map(Stage::end).unwrap_or_default()
    }
}
