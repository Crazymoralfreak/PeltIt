// SPDX-License-Identifier: Apache-2.0

//! Runs of a pipeline, aside from the window: for the canvas and for many
//! files. The window only takes what they tell.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use eframe::egui;
use peltit_i18n::Localizer;
use peltit_project::{Project, Recipe, Slot};
use peltit_work::run::{Event as Told, Fact, Fault, Options, Outcome, Runner, State, Task};

use crate::PeltItApp;
use crate::asset::slot_key;
use crate::journal::{Event, Level};
use crate::parameters::grouped;

/// The side of the small pictures of a node.
const PICTURE: u32 = 128;

/// Which page a run belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Canvas,
    Batch,
}

/// An asset of a run.
pub struct Line {
    pub name: String,
    pub states: BTreeMap<u32, State>,
    /// The nodes in the order they were done.
    pub trace: Vec<u32>,
    pub end: Option<Result<Vec<PathBuf>, Fault>>,
}

impl Line {
    fn new(name: String) -> Self {
        Self {
            name,
            states: BTreeMap::new(),
            trace: Vec::new(),
            end: None,
        }
    }

    /// The node that works now, and its share.
    pub fn working(&self) -> Option<(u32, f32)> {
        let last = *self.trace.last()?;
        match self.states.get(&last)? {
            State::Works(share) => Some((last, *share)),
            _ => None,
        }
    }

    /// The share of the nodes that are behind it.
    pub fn share(&self, nodes: usize) -> f32 {
        if self.end.is_some() {
            return 1.0;
        }
        let part = |s: &State| if let State::Works(x) = s { *x } else { 1.0 };
        self.states.values().map(part).sum::<f32>() / nodes.max(1) as f32
    }

    fn take(&mut self, id: u32, state: State) {
        if state != State::Skipped {
            self.trace.retain(|t| *t != id);
            self.trace.push(id);
        }
        self.states.insert(id, state);
    }
}

/// A run with all it has told.
pub struct Board {
    pub number: u64,
    pub graph: Arc<Project>,
    pub options: Options,
    pub lines: Vec<Line>,
    /// The asset that is worked on, or was last.
    pub now: usize,
    pub outcome: Option<Outcome>,
    pub start: Instant,
    pub seconds: f32,
    cancelled: Arc<AtomicBool>,
}

impl Board {
    pub fn busy(&self) -> bool {
        self.outcome.is_none()
    }

    pub fn share(&self) -> f32 {
        let nodes = self.graph.nodes().len();
        let sum: f32 = self.lines.iter().map(|l| l.share(nodes)).sum();
        sum / self.lines.len().max(1) as f32
    }

    /// Where the run waits for the user.
    pub fn halted(&self) -> Option<(usize, u32)> {
        (self.outcome == Some(Outcome::Halted)).then_some(())?;
        let states = &self.lines.get(self.now)?.states;
        let at = states.iter().find(|(_, s)| **s == State::Halted)?;
        Some((self.now, *at.0))
    }

    /// The files that were written.
    pub fn files(&self) -> Vec<PathBuf> {
        let ends = self.lines.iter().filter_map(|l| l.end.as_ref());
        ends.flatten().flatten().cloned().collect()
    }

    fn fault(&self) -> Option<&Fault> {
        let mut ends = self.lines.iter().filter_map(|l| l.end.as_ref());
        ends.find_map(|e| e.as_ref().err())
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

type Textures = Vec<(String, egui::TextureHandle)>;
type Pictures = Vec<(String, egui::ColorImage)>;
type Recipes = Vec<(PathBuf, Result<Recipe, String>)>;

pub enum Note {
    Tasks(Vec<Task>),
    Node(usize, u32, State),
    End(usize, Result<Vec<PathBuf>, Fault>),
    Over(Outcome),
}

pub enum News {
    Run(Place, u64, Note),
    /// What the maps of a node look like.
    Pictures(u64, u32, Pictures),
    /// Assets that are new in the watched folder, or have changed.
    Found(u64, Vec<Task>),
    /// Assets of a folder that was picked for the batch.
    Listed(Vec<Task>),
    Recipes(Recipes),
    /// A recipe was written: its name, and whether it is one of the library.
    Kept(Result<(String, bool), String>),
    /// A network was downloaded, or it was not.
    Installed(&'static str, Result<(), peltit_ai::Fault>),
    Removed(Result<(), peltit_ai::Fault>),
    Enlarged(crate::enlarge_tool::Told),
    Show(u64, crate::show_dialog::Told),
    /// The files of an example are there, or they are not.
    Example(peltit_examples::Example, Result<(), String>),
    Described(crate::describe_card::Told),
    Link(crate::link::Told),
    Touch(crate::touch_up::Told),
    /// What an answer of the assistant has to say, by its number.
    Chat(u64, crate::assistant::Told),
    Setup(crate::assistant_setup::SetupNews),
}

pub struct Runs {
    runner: Arc<Mutex<Runner>>,
    pub canvas: Option<Board>,
    pub batch: Option<Board>,
    /// The run whose last asset the runner still holds.
    last: u64,
    next: u64,
    /// Files and folders on other computers that the user has picked.
    pub known: Vec<PathBuf>,
    pub pictures: Option<(u64, u32, Textures)>,
    asked: Option<(u64, u32)>,
    pub news: (Sender<News>, Receiver<News>),
}

impl Runs {
    pub fn new(ai: Arc<peltit_ai::Ai>) -> Self {
        Self {
            runner: Arc::new(Mutex::new(Runner::new(ai))),
            canvas: None,
            batch: None,
            last: 0,
            next: 0,
            known: Vec::new(),
            pictures: None,
            asked: None,
            news: channel(),
        }
    }
}

impl Runs {
    pub fn busy(&self) -> bool {
        self.canvas.iter().chain(&self.batch).any(Board::busy)
    }

    fn board(&mut self, place: Place) -> &mut Option<Board> {
        match place {
            Place::Canvas => &mut self.canvas,
            Place::Batch => &mut self.batch,
        }
    }

    pub fn stop(&mut self, place: Place) {
        if let Some(board) = self.board(place) {
            board.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn start(
        &mut self,
        ctx: &egui::Context,
        place: Place,
        graph: Project,
        given: Vec<Task>,
        options: Options,
    ) {
        self.next += 1;
        let number = self.next;
        self.last = number;
        self.pictures = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        let graph = Arc::new(graph);
        let board = Board {
            number,
            graph: Arc::clone(&graph),
            options: options.clone(),
            lines: Vec::new(),
            now: 0,
            outcome: None,
            start: Instant::now(),
            seconds: 0.0,
            cancelled: Arc::clone(&cancelled),
        };
        *self.board(place) = Some(board);
        let runner = Arc::clone(&self.runner);
        let (send, wake) = (Mutex::new(self.news.0.clone()), ctx.clone());
        std::thread::spawn(move || {
            let say = |note| {
                let send = send.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = send.send(News::Run(place, number, note));
                wake.request_repaint();
            };
            let tell = |told: Told<'_>| {
                say(match told {
                    Told::Tasks(all) => Note::Tasks(all.to_vec()),
                    Told::Node(at, id, state) => Note::Node(at, id, state),
                    Told::Task(at, end) => Note::End(at, end),
                });
            };
            let go_on = || !cancelled.load(Ordering::Relaxed);
            let work = || {
                let mut runner = runner.lock().unwrap_or_else(PoisonError::into_inner);
                runner.run(&graph, &given, &options, &go_on, &tell)
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            say(Note::Over(done.unwrap_or(Outcome::Failed)));
        });
    }

    fn take(&mut self, place: Place, number: u64, note: Note) -> bool {
        let Some(board) = self.board(place).as_mut().filter(|b| b.number == number) else {
            return false;
        };
        match note {
            Note::Tasks(tasks) => {
                board.lines = tasks.into_iter().map(|t| Line::new(t.name)).collect();
            }
            Note::Node(at, id, state) => {
                board.now = at;
                if let Some(line) = board.lines.get_mut(at) {
                    line.take(id, state);
                }
            }
            Note::End(at, end) => {
                if let Some(line) = board.lines.get_mut(at) {
                    line.end = Some(end);
                }
            }
            Note::Over(outcome) => {
                board.outcome = Some(outcome);
                board.seconds = board.start.elapsed().as_secs_f32();
                // What was cut short did not come to an end.
                for line in &mut board.lines {
                    line.states.retain(|_, s| !matches!(s, State::Works(_)));
                    let states = &line.states;
                    line.trace.retain(|id| states.contains_key(id));
                }
                return true;
            }
        }
        false
    }

    /// Small pictures of the maps of a node, once the canvas has run.
    pub fn look(&mut self, ctx: &egui::Context, id: u32) {
        let Some(board) = self.canvas.as_ref().filter(|b| !b.busy()) else {
            return;
        };
        let key = (board.number, id);
        let there = self.pictures.as_ref().map(|p| (p.0, p.1));
        if board.number != self.last || self.asked.is_some() || there == Some(key) || self.busy() {
            return;
        }
        self.asked = Some(key);
        let runner = Arc::clone(&self.runner);
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let look = {
                let runner = runner.lock().unwrap_or_else(PoisonError::into_inner);
                runner.look(id)
            };
            let small = |(name, image): (String, Arc<peltit_texture::Image>)| {
                let (w, h, pixels) = image.preview(PICTURE);
                let size = [w as usize, h as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                (name, image)
            };
            let maps = look.map(|l| l.maps.into_iter().map(small).collect());
            let _ = send.send(News::Pictures(key.0, id, maps.unwrap_or_default()));
            wake.request_repaint();
        });
    }

    /// Does `work` aside, and brings what it found.
    pub fn aside(&self, ctx: &egui::Context, work: impl FnOnce() -> News + Send + 'static) {
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(work());
            wake.request_repaint();
        });
    }
}

pub fn seconds(x: f32, tr: &Localizer) -> String {
    let text = if x < 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.0}")
    };
    tr.tr_args("run-seconds", &[("seconds", &text)])
}

pub fn fact_text(fact: &Fact, tr: &Localizer) -> String {
    let n = match fact {
        Fact::Triangles(n)
        | Fact::Islands(n)
        | Fact::Levels(n)
        | Fact::Files(n)
        | Fact::Materials(n) => grouped(*n),
        _ => String::new(),
    };
    let count = [("count", n.as_str())];
    match fact {
        Fact::Triangles(_) => tr.tr_args("model-triangles", &count),
        Fact::Islands(_) => tr.tr_args("uv-islands", &count),
        Fact::Levels(_) => tr.tr_args("run-levels", &count),
        Fact::Files(_) => tr.tr_args("run-files", &count),
        Fact::Materials(_) => tr.tr_args("run-materials", &count),
        Fact::Side(side) => format!("{side} × {side}"),
        Fact::Good(share, times) => {
            let text = tr.tr_args("bake-good", &[("share", &format!("{share:.1}"))]);
            if *times > 1 {
                let times = tr.tr_args("run-times", &[("count", &times.to_string())]);
                format!("{text}, {times}")
            } else {
                text
            }
        }
        Fact::Answer(value, yes) => {
            let answer = tr.tr(if *yes { "bake-yes" } else { "bake-no" });
            format!("{value:.4}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
                + " → "
                + &answer
        }
    }
}

pub fn fault_text(fault: &Fault, tr: &Localizer) -> String {
    match fault {
        Fault::Open => tr.tr("run-open"),
        Fault::NoModel(slot) => {
            let slot = tr.tr(slot_key(*slot));
            tr.tr_args("run-no-model", &[("slot", &slot)])
        }
        Fault::NoUv => tr.tr("bake-error-no-uv"),
        Fault::NoFolder => tr.tr("run-no-folder"),
        Fault::Network(file) => tr.tr_args("run-network", &[("file", file)]),
        Fault::Exists(file) => tr.tr_args("run-exists", &[("file", file)]),
        Fault::Missing(id) => crate::ai_page::missing_text(id, tr),
        Fault::Own(file) => tr.tr_args("bake-write-own", &[("file", file)]),
        Fault::Other(reason) => tr.tr_args("bake-error-other", &[("reason", reason)]),
    }
}

impl PeltItApp {
    /// Files on other computers that the user has opened by hand: what is
    /// here as a model was read, and that is only done on a click.
    pub(crate) fn known_files(&self) -> Vec<PathBuf> {
        let mut out = self.runs.known.clone();
        for slot in Slot::ALL {
            if let Some(model) = self.asset.model(slot) {
                out.push(model.source.path.clone());
                out.extend(model.source.more.iter().cloned());
            }
        }
        out
    }

    pub(crate) fn tend_runs(&mut self, ctx: &egui::Context) {
        while let Ok(news) = self.runs.news.1.try_recv() {
            match news {
                News::Run(place, number, note) => {
                    let end = match (&note, place) {
                        (Note::End(at, end), Place::Batch) => Some((*at, end.clone())),
                        _ => None,
                    };
                    if let Some((at, end)) = end {
                        self.batch.ended(number, at, end);
                    }
                    if self.runs.take(place, number, note) {
                        self.run_over(place);
                    }
                }
                News::Pictures(number, id, pictures) => {
                    let load = |(name, image): (String, egui::ColorImage)| {
                        let look = egui::TextureOptions::LINEAR;
                        let texture = ctx.load_texture("node", image, look);
                        (name, texture)
                    };
                    let pictures = pictures.into_iter().map(load).collect();
                    self.runs.pictures = Some((number, id, pictures));
                    self.runs.asked = None;
                }
                News::Found(number, tasks) => self.batch.found(number, tasks),
                News::Listed(tasks) => self.batch.add(tasks),
                News::Recipes(list) => self.recipes.listed(list),
                News::Kept(result) => self.recipe_kept(ctx, result),
                News::Installed(id, done) => self.installed(id, done),
                News::Removed(done) => self.removed(done),
                News::Described(told) => self.describe_told(ctx, told),
                News::Link(told) => self.link_told(ctx, told),
                News::Touch(told) => self.touch_told(ctx, told),
                News::Enlarged(told) => self.enlarge_told(ctx, told),
                News::Example(which, made) => self.example_told(ctx, which, made),
                News::Show(number, told) => self.show_told(ctx, number, told),
                News::Chat(number, told) => self.chat_told(number, told),
                News::Setup(news) => self.take_setup(ctx, news),
            }
        }
        self.tend_batch(ctx);
        self.tend_recipes(ctx);
    }

    fn run_over(&mut self, place: Place) {
        let board = match place {
            Place::Canvas => self.runs.canvas.as_ref(),
            Place::Batch => self.runs.batch.as_ref(),
        };
        let Some(board) = board else { return };
        let count = board.files().len().to_string();
        let time = format!("{:.1}", board.seconds);
        match board.outcome {
            Some(Outcome::Done) => {
                let args = [("count", count.as_str()), ("seconds", time.as_str())];
                let text = self.tr.tr_args("journal-run-done", &args);
                self.note(Event::RunDone {
                    count,
                    seconds: time,
                });
                self.say(Level::Info, text);
            }
            Some(Outcome::Failed) => {
                let bad = |l: &&Line| l.end.as_ref().is_none_or(Result::is_err);
                let failed = board.lines.iter().filter(bad).count().to_string();
                let reason = board.fault().map(ToString::to_string).unwrap_or_default();
                let text = self.tr.tr_args("run-failed", &[("count", &failed)]);
                self.note(Event::RunFailed {
                    count: failed,
                    reason,
                });
                self.say(Level::Error, text);
            }
            _ => {}
        }
    }
}
