// SPDX-License-Identifier: Apache-2.0

//! Runs a graph for one asset or many. What a node made is kept as long as
//! what it was made from stays the same, so a second run does only what has
//! changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use peltit_ai::{Ai, catalog};
use peltit_bake::{Baker, Input, Paint, Reach, Settings as Bake};
use peltit_mesh::{Format, Frame, Keep, Scene, simplify};
use peltit_project::{Export, Levels, Measure, Node, Op, Project, Slot, Source, Textures, Worn};
use peltit_texture::Image;
use peltit_uv::Layout;

use crate::bake::{self, Set};
use crate::dress::{bare, has_place};
use crate::enlarge::{Clean, enlarge};
use crate::files::{self, Content, asset_name, file_name, is_network, own_file, slot_from_name};
use crate::ship::{Goods, Mark, Marks, Shipment};
use crate::source::{mend, read_all};

/// The side of the textures when nothing says it.
const USUAL: u32 = 2048;
/// What is kept between runs, in bytes.
const KEPT: usize = 1 << 31;
/// The most files that one folder gives.
const FILES: usize = 10_000;

/// One asset: its name, and the models that are its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Task {
    pub name: String,
    pub models: BTreeMap<Slot, PathBuf>,
    /// The node that gave it.
    pub from: Option<u32>,
}

impl Task {
    /// Whether it lies where files are written, seen from the folder that
    /// is read.
    pub fn is_in(&self, written: &[PathBuf], read: &Path) -> bool {
        let inner = written.iter().filter(|w| w.starts_with(read) && *w != read);
        let own = |w: &PathBuf| self.models.values().any(|m| m.starts_with(w));
        inner.into_iter().any(own)
    }

    pub fn new(low: PathBuf) -> Self {
        Self {
            name: asset_name(&low),
            models: [(Slot::Low, low)].into(),
            from: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Options {
    /// Where all files go, whatever the nodes say.
    pub folder: Option<PathBuf>,
    /// Files in the way are replaced.
    pub replace: bool,
    pub draft: bool,
    /// Without the graphics card.
    pub cpu: bool,
    /// This node and all after it are done again.
    pub again: Option<u32>,
    /// Nothing after this node is done.
    pub until: Option<u32>,
    /// The run halts before these nodes.
    pub stops: BTreeSet<u32>,
    /// Stops of an asset, by its place in the list, that are behind it.
    pub passed: BTreeSet<(usize, u32)>,
    /// Files on other computers that the user has opened by hand.
    pub known: Vec<PathBuf>,
}

/// Why a node made nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing is joined to it.
    Open,
    NoModel(Slot),
    NoUv,
    NoFolder,
    /// A file on another computer that only the graph names.
    Network(String),
    Exists(String),
    /// It would write over a file it reads.
    Own(String),
    /// This part must be downloaded first.
    Missing(&'static str),
    Other(String),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Open => write!(f, "nothing is joined to this node"),
            Fault::NoModel(slot) => {
                let slot = match slot {
                    Slot::High => "High-Poly",
                    Slot::Low => "Low-Poly",
                    Slot::Cage => "cage",
                    Slot::Decals => "decals",
                };
                write!(f, "no model is given for the {slot}")
            }
            Fault::NoUv => write!(f, "the model has no UV"),
            Fault::NoFolder => write!(f, "there is no folder for the files"),
            Fault::Network(file) => write!(f, "{file} is on another computer"),
            Fault::Exists(file) => write!(f, "{file} exists already"),
            Fault::Own(file) => write!(f, "{file} is read by the graph itself"),
            Fault::Missing(id) => write!(f, "{}", peltit_ai::Fault::Missing(id)),
            Fault::Other(reason) => write!(f, "{reason}"),
        }
    }
}

/// What can be told of the work of a node in a few words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fact {
    Triangles(usize),
    Islands(usize),
    Levels(usize),
    /// The percent of the pixels that found the High-Poly, and how often the
    /// maps were made.
    Good(f32, u32),
    /// What a check has found, and its answer.
    Answer(f64, bool),
    Files(usize),
    Materials(usize),
    /// The side of the textures.
    Side(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The share that is done.
    Works(f32),
    Done {
        seconds: f32,
        /// It was there from an earlier run.
        kept: bool,
        fact: Option<Fact>,
    },
    /// The way of the asset does not lead here.
    Skipped,
    /// The run halts here.
    Halted,
    Failed(Fault),
}

pub enum Event<'a> {
    /// The assets of the run, before it starts.
    Tasks(&'a [Task]),
    /// A node of an asset, by its place in the list.
    Node(usize, u32, State),
    /// An asset is done, with its files, or it failed.
    Task(usize, Result<Vec<PathBuf>, Fault>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// Some assets failed.
    Failed,
    Halted,
    Cancelled,
}

/// A model on its way.
struct Mesh {
    scene: Arc<Scene>,
    /// As it was before its UV was made anew, if it had one.
    old: Option<Arc<Scene>>,
    layout: Option<Arc<Layout>>,
}

/// The maps with all they were made from, to make them again.
struct Maps {
    set: Arc<Set>,
    input: Input,
    how: Bake,
    /// They are not what a bake would give.
    enlarged: bool,
}

/// What flows between nodes.
#[derive(Clone)]
struct Value {
    /// Tells what it was made from.
    key: u64,
    mesh: Arc<Mesh>,
    levels: Option<Levels>,
    maps: Option<Arc<Maps>>,
    layers: Vec<Worn>,
    textures: Textures,
    /// For a check: which way it goes.
    answer: Option<bool>,
}

struct Keeping {
    value: Value,
    fact: Option<Fact>,
    bytes: usize,
    /// Grows with each use.
    used: u64,
}

/// What a node made, for a look at it.
pub struct Look {
    pub scene: Arc<Scene>,
    pub maps: Vec<(String, Arc<Image>)>,
}

/// Runs graphs, and keeps what they make.
#[derive(Default)]
pub struct Runner {
    baker: Arc<Mutex<Baker>>,
    ai: Option<Arc<Ai>>,
    kept: HashMap<u64, Keeping>,
    clock: u64,
    marks: Marks,
    /// The values of the last asset.
    last: HashMap<u32, Value>,
}

fn has_uv(scene: &Scene) -> bool {
    let whole = |p: &peltit_mesh::Part| p.uvs.len() == p.triangles.len();
    scene.parts.iter().all(whole)
}

/// How many bytes the points and triangles take, roughly.
fn weight(scene: &Scene) -> usize {
    scene.triangles() * 150
}

fn key_of(parts: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn text_of(op: &Op) -> Vec<u8> {
    serde_json::to_vec(op).unwrap_or_default()
}

/// A file as it is now: when it changes, so does this.
fn state_of(file: &Path) -> u64 {
    let data = std::fs::metadata(file).ok();
    let time = data.as_ref().and_then(|d| d.modified().ok());
    key_of((file, data.map(|d| d.len()), time))
}

/// The images that a node reads.
fn images(op: &Op) -> Vec<PathBuf> {
    match op {
        Op::Material { layers, .. } => {
            let nodes = layers.iter().flat_map(|l| &l.graph.nodes);
            let image = |n: &'_ peltit_graph::Node| match n.op {
                peltit_graph::Op::Image { ref path, .. } => Some(path.clone()),
                _ => None,
            };
            nodes.filter_map(image).collect()
        }
        Op::Bake { how } => {
            let transfers = how.transfers.iter().map(|t| &t.path);
            let decal = how.decal.color.iter().chain(&how.decal.normal);
            transfers.chain(decal).cloned().collect()
        }
        _ => Vec::new(),
    }
}

/// The assets in a folder: models that are called alike belong together.
pub fn assets(folder: &Path, deep: bool) -> Vec<Task> {
    let mut left = vec![folder.to_owned()];
    let mut groups: BTreeMap<(PathBuf, String), BTreeMap<Slot, PathBuf>> = BTreeMap::new();
    let mut count = 0;
    while let Some(folder) = left.pop() {
        let Ok(list) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = list.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::path);
        for entry in entries {
            let path = entry.path();
            // A link may lead back up.
            let kind = entry.file_type().ok();
            if kind.is_some_and(|k| k.is_dir()) {
                if deep {
                    left.push(path);
                }
                continue;
            }
            if Format::of(&path).is_none() || count >= FILES {
                continue;
            }
            count += 1;
            let slot = slot_from_name(&path).unwrap_or(Slot::Low);
            let group = (folder.clone(), asset_name(&path).to_lowercase());
            groups.entry(group).or_default().entry(slot).or_insert(path);
        }
    }
    let task = |mut models: BTreeMap<Slot, PathBuf>| {
        if !models.contains_key(&Slot::Low) {
            // Its Low-Poly will be made from it.
            let high = models.get(&Slot::High)?.clone();
            models.insert(Slot::Low, high);
        }
        let name = asset_name(models.get(&Slot::Low)?);
        Some(Task {
            name,
            models,
            from: None,
        })
    };
    groups.into_values().filter_map(task).collect()
}

/// The assets that `paths` name: files, and folders with files.
pub fn tasks_of(paths: &[PathBuf], deep: bool) -> Vec<Task> {
    let mut out: Vec<Task> = Vec::new();
    let mut single: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.is_dir() {
            out.extend(assets(path, deep));
        } else {
            single.push(path.clone());
        }
    }
    let mut groups: Vec<(String, Task)> = Vec::new();
    for path in single {
        let slot = slot_from_name(&path).unwrap_or(Slot::Low);
        let name = asset_name(&path);
        let group = path.with_file_name(name.to_lowercase());
        let group = group.to_string_lossy().into_owned();
        let place = groups
            .iter_mut()
            .find(|g| g.0 == group && !g.1.models.contains_key(&slot));
        match place {
            Some((_, task)) => {
                task.models.insert(slot, path);
            }
            None => groups.push((
                group,
                Task {
                    name,
                    models: [(slot, path)].into(),
                    from: None,
                },
            )),
        }
    }
    for (_, mut task) in groups {
        if !task.models.contains_key(&Slot::Low)
            && let Some(high) = task.models.get(&Slot::High).cloned()
        {
            task.models.insert(Slot::Low, high);
        }
        out.push(task);
    }
    out
}

/// What the numbers of a check are taken from.
fn measure(what: Measure, value: &Value) -> f64 {
    let scene = &value.mesh.scene;
    match what {
        Measure::Missed => value.maps.as_ref().map_or(0.0, |m| missed(&m.set)),
        Measure::Triangles => scene.triangles() as f64,
        Measure::Faults => {
            let all = scene.parts.iter().flat_map(peltit_mesh::check);
            let serious = all.filter(|f| f.fault.serious());
            serious.map(|f| f.triangles.len().max(1)).sum::<usize>() as f64
        }
        Measure::NoUv => {
            let bare = |p: &&peltit_mesh::Part| p.uvs.len() != p.triangles.len();
            scene.parts.iter().filter(bare).count() as f64
        }
    }
}

/// The percent of the pixels whose rays hit nothing.
fn missed(set: &Set) -> f64 {
    set.baked(0).map_or(0.0, |b| {
        let total = b.report.total();
        total.missed as f64 / total.pixels.max(1) as f64 * 100.0
    })
}

fn good(set: &Set) -> f32 {
    let first = set.baked(0);
    first.map_or(0.0, |b| b.report.total().good() * 100.0)
}

/// All that stays the same while a graph runs.
struct Run<'a> {
    graph: &'a Project,
    options: &'a Options,
    tasks: &'a [Task],
    go_on: &'a (dyn Fn() -> bool + Sync),
    /// Files that nothing may be written over.
    read: Vec<PathBuf>,
}

/// The files of a run, and what tells texts apart.
type Written = BTreeMap<PathBuf, Option<u64>>;

impl Run<'_> {
    /// Whether the asset brings the model of this node itself.
    fn gives(&self, at: usize, node: &Node) -> bool {
        matches!(&node.op, Op::Model { slot, .. } if self.tasks[at].models.contains_key(slot))
    }
}

type Made = Result<(Value, Option<Fact>), Fault>;

fn other(e: impl std::fmt::Display) -> Fault {
    Fault::Other(e.to_string())
}

impl Runner {
    pub fn new(ai: Arc<Ai>) -> Self {
        let baker = Baker::new(Arc::new(Clean(Arc::clone(&ai))));
        Self {
            baker: Arc::new(Mutex::new(baker)),
            ai: Some(ai),
            ..Self::default()
        }
    }

    /// Lets go of all that was kept.
    pub fn forget(&mut self) {
        self.kept.clear();
        self.last.clear();
    }

    /// What the bake of a node has found for the last asset.
    pub fn report(&self, id: u32) -> Option<&peltit_bake::Report> {
        let maps = self.last.get(&id)?.maps.as_ref()?;
        maps.set.baked(0).map(|b| &b.report)
    }

    /// What a node made for the last asset.
    pub fn look(&self, id: u32) -> Option<Look> {
        let value = self.last.get(&id)?;
        let baked = value.maps.as_ref().and_then(|m| m.set.baked(0));
        let tile = baked.and_then(|b| b.tiles.first());
        let maps = tile.iter().flat_map(|t| &t.maps);
        Some(Look {
            scene: Arc::clone(&value.mesh.scene),
            maps: maps.map(|(k, i)| (k.name(), Arc::clone(i))).collect(),
        })
    }

    /// The assets of a graph: those given, those of its folders, or the one
    /// that its models name.
    pub fn tasks(graph: &Project, given: &[Task], options: &Options) -> Vec<Task> {
        if !given.is_empty() {
            return given.to_vec();
        }
        let mut out = Vec::new();
        let mut folders = false;
        let written = outputs(graph, options);
        for node in graph.nodes() {
            let Op::Files { folder, deep } = &node.op else {
                continue;
            };
            folders = true;
            let from = Some(node.id);
            if far(options, node).is_some() || std::fs::read_dir(folder).is_err() {
                // The node will tell what is wrong.
                out.push(Task {
                    name: file_name(folder),
                    from,
                    ..Task::default()
                });
                continue;
            }
            let all = assets(folder, *deep).into_iter();
            let own = all.filter(|t| !t.is_in(&written, folder));
            out.extend(own.map(|t| Task { from, ..t }));
        }
        if !folders {
            let low = graph.source(Slot::Low);
            out.push(Task {
                name: low.map(|s| asset_name(&s.path)).unwrap_or_default(),
                ..Task::default()
            });
        }
        out
    }

    /// Runs `graph` for each asset. `tell` hears of all that happens;
    /// `go_on` false stops the work.
    pub fn run(
        &mut self,
        graph: &Project,
        given: &[Task],
        options: &Options,
        go_on: &(dyn Fn() -> bool + Sync),
        tell: &(dyn Fn(Event<'_>) + Sync),
    ) -> Outcome {
        let tasks = Self::tasks(graph, given, options);
        tell(Event::Tasks(&tasks));
        let mut read: Vec<PathBuf> = tasks
            .iter()
            .flat_map(|t| t.models.values().cloned())
            .collect();
        for node in graph.nodes() {
            if far(options, node).is_some() {
                continue;
            }
            if let Op::Model { path, more, .. } = &node.op {
                read.extend(std::iter::once(path).chain(more).cloned());
            }
            read.extend(images(&node.op));
        }
        let run = Run {
            graph,
            options,
            tasks: &tasks,
            go_on,
            read,
        };
        let mut written = Written::new();
        let mut outcome = Outcome::Done;
        for at in 0..tasks.len() {
            match self.asset(&run, at, &mut written, tell) {
                Outcome::Done => {}
                Outcome::Failed => outcome = Outcome::Failed,
                end => return end,
            }
            self.trim();
        }
        outcome
    }

    /// Lets go of what was not used for the longest time.
    fn trim(&mut self) {
        let mut sum: usize = self.kept.values().map(|k| k.bytes).sum();
        let mut all: Vec<(u64, u64, usize)> = self
            .kept
            .iter()
            .map(|(key, k)| (k.used, *key, k.bytes))
            .collect();
        all.sort_unstable();
        for (_, key, bytes) in all {
            if sum <= KEPT {
                break;
            }
            self.kept.remove(&key);
            sum -= bytes;
        }
    }

    fn asset(
        &mut self,
        run: &Run<'_>,
        at: usize,
        written: &mut Written,
        tell: &(dyn Fn(Event<'_>) + Sync),
    ) -> Outcome {
        let graph = run.graph;
        let say = |id, state| tell(Event::Node(at, id, state));
        let wanted = run.options.until.map(|id| before(graph, id));
        let again = run.options.again.map(|id| behind(graph, id));
        self.last.clear();
        let mut fault = None;
        let mut files = Vec::new();
        for node in graph.nodes() {
            let id = node.id;
            if !(run.go_on)() {
                return Outcome::Cancelled;
            }
            if wanted.as_ref().is_some_and(|w| !w.contains(&id)) {
                continue;
            }
            let from = self.input(run, at, node);
            let from = match from {
                Ok(from) => from,
                Err(None) => {
                    say(id, State::Skipped);
                    continue;
                }
                Err(Some(e)) => {
                    say(id, State::Failed(e.clone()));
                    fault.get_or_insert(e);
                    continue;
                }
            };
            if run.options.stops.contains(&id) && !run.options.passed.contains(&(at, id)) {
                say(id, State::Halted);
                return Outcome::Halted;
            }
            let anew = again.as_ref().is_some_and(|a| a.contains(&id));
            let start = Instant::now();
            // Not more news than there are percents.
            let last = AtomicU32::new(u32::MAX);
            let progress = |x: f32| {
                let percent = (x.clamp(0.0, 1.0) * 100.0) as u32;
                if last.swap(percent, Ordering::Relaxed) != percent {
                    say(id, State::Works(x));
                }
                (run.go_on)()
            };
            let writes = matches!(node.op, Op::Export { .. } | Op::Maps { .. });
            let work = || {
                if let Some(file) = far(run.options, node)
                    && !run.gives(at, node)
                {
                    return Err(Fault::Network(file.display().to_string()));
                }
                if let (true, Some(from)) = (writes, &from) {
                    let own = self.write(run, at, node, from, written, &progress)?;
                    let count = own.len();
                    files.extend(own);
                    return Ok((None, Some(Fact::Files(count)), false));
                }
                self.made(run, at, node, from.as_ref(), anew, &progress)
                    .map(|(v, f, kept)| (Some(v), f, kept))
            };
            // A broken file must end its asset, not the program.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let done = done.unwrap_or_else(|_| Err(other("internal error")));
            if !(run.go_on)() {
                return Outcome::Cancelled;
            }
            match done {
                Ok((value, fact, kept)) => {
                    if let Some(value) = value {
                        self.last.insert(id, value);
                    }
                    let seconds = start.elapsed().as_secs_f32();
                    say(
                        id,
                        State::Done {
                            seconds,
                            kept,
                            fact,
                        },
                    );
                }
                Err(e) => {
                    say(id, State::Failed(e.clone()));
                    fault.get_or_insert(e);
                }
            }
        }
        match fault {
            None => {
                tell(Event::Task(at, Ok(files)));
                Outcome::Done
            }
            Some(e) => {
                tell(Event::Task(at, Err(e)));
                Outcome::Failed
            }
        }
    }

    /// What flows into a node; an error of None means that the asset does
    /// not come this way.
    fn input(&self, run: &Run<'_>, at: usize, node: &Node) -> Result<Option<Value>, Option<Fault>> {
        let task = &run.tasks[at];
        match &node.op {
            Op::Files { .. } => {
                let own = task.from.is_none_or(|from| from == node.id);
                return if own { Ok(None) } else { Err(None) };
            }
            Op::Model { slot, path, .. } => {
                let given = task.models.contains_key(slot) || !path.as_os_str().is_empty();
                // An asset without a High-Poly of its own does without.
                return if given || *slot == Slot::Low {
                    Ok(None)
                } else {
                    Err(None)
                };
            }
            _ => {}
        }
        if node.inputs.is_empty() {
            // A part that lies aside and leads nowhere is in nobody's way;
            // where files are wanted, a missing joint must be told.
            let mut led = behind(run.graph, node.id).into_iter();
            let writes = led.any(|id| run.graph.node(id).is_some_and(|n| !n.op.gives()));
            let asked = run.options.until == Some(node.id);
            return Err((writes || asked).then_some(Fault::Open));
        }
        let flows = |w: &peltit_project::Wire| {
            let value = self.last.get(&w.node)?;
            // A check gives to one side only.
            value.answer.is_none_or(|yes| yes != w.no).then(|| Value {
                answer: None,
                ..value.clone()
            })
        };
        let found = if node.op == Op::Join {
            node.inputs.iter().find_map(flows)
        } else {
            let wire = run.graph.main(node).ok_or(Some(Fault::Open))?;
            flows(&wire)
        };
        found.map(Some).ok_or(None)
    }

    /// The value of a node, from an earlier run if nothing has changed.
    fn made(
        &mut self,
        run: &Run<'_>,
        at: usize,
        node: &Node,
        from: Option<&Value>,
        anew: bool,
        progress: &(dyn Fn(f32) -> bool + Sync),
    ) -> Result<(Value, Option<Fact>, bool), Fault> {
        let task = &run.tasks[at];
        let sources = match &node.op {
            Op::Model {
                slot, path, more, ..
            } => match task.models.get(slot) {
                Some(own) => vec![own.clone()],
                None => std::iter::once(path).chain(more).cloned().collect(),
            },
            Op::Files { .. } => task.models.get(&Slot::Low).cloned().into_iter().collect(),
            op => images(op),
        };
        let states: Vec<u64> = sources.iter().map(|f| state_of(f)).collect();
        let sides: Vec<Option<u64>> = match &node.op {
            Op::Bake { .. } => [Slot::High, Slot::Cage, Slot::Decals]
                .map(|s| self.side(run, node, s).map(|v| v.key))
                .to_vec(),
            _ => Vec::new(),
        };
        // The files of a folder bring their High-Poly along.
        let own = matches!(node.op, Op::Bake { .. }).then(|| {
            let own = task.models.iter().filter(|m| *m.0 != Slot::Low);
            own.map(|(s, f)| (*s, state_of(f))).collect::<Vec<_>>()
        });
        let key = key_of((
            text_of(&node.op),
            from.map(|v| v.key),
            states,
            sides,
            own,
            (run.options.draft, run.options.cpu),
        ));
        self.clock += 1;
        if anew {
            self.kept.remove(&key);
        }
        if let Some(kept) = self.kept.get_mut(&key) {
            kept.used = self.clock;
            return Ok((kept.value.clone(), kept.fact, true));
        }
        progress(0.0);
        let (mut value, fact) = self.make(run, at, node, from, &sources, progress)?;
        if !(run.go_on)() {
            return Err(other("cancelled"));
        }
        value.key = key;
        let bytes = match &node.op {
            Op::Bake { .. } | Op::Retry { .. } | Op::Enlarge { .. } => {
                value.maps.as_ref().map_or(0, |m| {
                    let levels = m.set.levels.iter().filter_map(|l| l.baked.as_ref());
                    let images = levels.flat_map(|b| &b.tiles).flat_map(|t| &t.maps);
                    images.map(|(_, i)| i.data.len() * 2).sum()
                })
            }
            Op::Material { .. } | Op::Levels { .. } | Op::Check { .. } | Op::Join => 0,
            _ => weight(&value.mesh.scene),
        };
        let used = self.clock;
        self.kept.insert(
            key,
            Keeping {
                value: value.clone(),
                fact,
                bytes,
                used,
            },
        );
        Ok((value, fact, false))
    }

    /// The model that a bake takes beside the Low-Poly.
    fn side(&self, run: &Run<'_>, node: &Node, slot: Slot) -> Option<&Value> {
        let wire = run.graph.model_of(node, slot)?;
        self.last.get(&wire.node)
    }

    fn read(run: &Run<'_>, files: &[PathBuf], frame: Option<Frame>) -> Result<Arc<Mesh>, Fault> {
        let Some((path, more)) = files.split_first() else {
            return Err(Fault::NoModel(Slot::Low));
        };
        let guess = Format::of(path).and_then(Format::guess);
        let source = Source {
            path: path.clone(),
            more: more.to_vec(),
            frame: guess.map(|g| frame.unwrap_or(g)),
            repair: None,
            reduce: None,
        };
        let scene = read_all(&source, &|| !(run.go_on)())
            .map_err(|e| Fault::Other(format!("{}: {e}", file_name(path))))?;
        Ok(Arc::new(Mesh {
            scene: Arc::new(scene),
            old: None,
            layout: None,
        }))
    }

    fn make(
        &mut self,
        run: &Run<'_>,
        at: usize,
        node: &Node,
        from: Option<&Value>,
        sources: &[PathBuf],
        progress: &(dyn Fn(f32) -> bool + Sync),
    ) -> Made {
        let task = &run.tasks[at];
        let plain = |mesh: Arc<Mesh>| {
            let count = mesh.scene.triangles();
            let value = Value {
                key: 0,
                mesh,
                levels: None,
                maps: None,
                layers: Vec::new(),
                textures: Textures::default(),
                answer: None,
            };
            (value, Some(Fact::Triangles(count)))
        };
        let from = match &node.op {
            Op::Model {
                slot, path, frame, ..
            } => {
                let given = task.models.contains_key(slot);
                if !given && path.as_os_str().is_empty() {
                    return Err(Fault::NoModel(*slot));
                }
                return Self::read(run, sources, *frame).map(plain);
            }
            Op::Files { .. } => return Self::read(run, sources, None).map(plain),
            _ => from.ok_or(Fault::Open)?,
        };
        let scene = &from.mesh.scene;
        let changed = |scene: Scene| Mesh {
            scene: Arc::new(scene),
            old: None,
            layout: None,
        };
        match &node.op {
            Op::Repair { what } => {
                let mut scene = Scene::clone(scene);
                mend(&mut scene, *what, &|| !(run.go_on)()).map_err(other)?;
                Ok(plain(Arc::new(changed(scene))))
            }
            Op::Reduce { triangles } => {
                let scene = simplify(scene, *triangles as usize, Keep::Shape);
                Ok(plain(Arc::new(changed(scene))))
            }
            Op::Unwrap { how } => {
                // Its seams are those of another model.
                let how = if how.shape != 0 && how.shape != peltit_uv::shape(scene) {
                    how.untouched()
                } else {
                    how.clone()
                };
                let layout = peltit_uv::unwrap(scene, &how, None, progress).map_err(other)?;
                let islands = layout.islands.len();
                let mesh = Mesh {
                    scene: Arc::new(layout.apply(scene)),
                    old: has_uv(scene).then(|| Arc::clone(scene)),
                    layout: Some(Arc::new(layout)),
                };
                let (mut value, _) = plain(Arc::new(mesh));
                value.levels.clone_from(&from.levels);
                Ok((value, Some(Fact::Islands(islands))))
            }
            Op::Levels { what } => {
                let mut value = from.clone();
                value.levels = Some(what.clone());
                Ok((value, Some(Fact::Levels(what.shares.len() + 1))))
            }
            Op::Bake { how } => self.bake(run, at, node, from, how, progress),
            Op::Retry { when, times, wider } => {
                let mut value = from.clone();
                let mut tries = 1;
                while tries <= *times && when.holds(measure(when.what, &value)) {
                    let Some(old) = value.maps.clone() else { break };
                    let mut how = old.how.clone();
                    let reach = old.set.baked(0).map(|b| b.report.reach);
                    how.reach = reach.map(|r| Reach {
                        front: r.front * wider,
                        back: r.back * wider,
                    });
                    let share = |x: f32| progress(((tries - 1) as f32 + x) / *times as f32);
                    let levels = from.levels.as_ref();
                    let set = self.maps(&old.input, &how, levels, Some(&old.set), &share)?;
                    value.maps = Some(Arc::new(Maps {
                        set,
                        input: old.input.clone(),
                        how,
                        enlarged: false,
                    }));
                    tries += 1;
                }
                let fact = value.maps.as_ref().map(|m| Fact::Good(good(&m.set), tries));
                Ok((value, fact))
            }
            Op::Enlarge { times, fine } => {
                let old = from.maps.as_ref().ok_or(Fault::Open)?;
                let quality = if *fine { catalog::FINE } else { catalog::FAST };
                let ai = self.ai.as_ref().ok_or(Fault::Missing(quality))?;
                let set = enlarge(ai, &old.set, *times, *fine, run.options.cpu, progress);
                let set = set.map_err(|e| match e {
                    peltit_ai::Fault::Missing(id) => Fault::Missing(id),
                    e => other(e),
                })?;
                let side = set.baked(0).map_or(0, |b| b.settings.size);
                let mut value = from.clone();
                value.maps = Some(Arc::new(Maps {
                    set: Arc::new(set),
                    input: old.input.clone(),
                    how: old.how.clone(),
                    enlarged: true,
                }));
                Ok((value, Some(Fact::Side(side))))
            }
            Op::Material { layers, textures } => {
                let mut value = from.clone();
                value.layers = layers
                    .iter()
                    .filter(|l| has_place(&l.on, scene))
                    .cloned()
                    .collect();
                value.textures = textures.clone();
                let count = value.layers.iter().filter(|l| !l.hidden).count();
                if count > 0 && !has_uv(scene) {
                    return Err(Fault::NoUv);
                }
                Ok((value, Some(Fact::Materials(count))))
            }
            Op::Check { when } => {
                let found = measure(when.what, from);
                let yes = when.holds(found);
                let mut value = from.clone();
                value.answer = Some(yes);
                Ok((value, Some(Fact::Answer(found, yes))))
            }
            Op::Join => Ok((from.clone(), None)),
            Op::Model { .. } | Op::Files { .. } | Op::Export { .. } | Op::Maps { .. } => {
                Err(Fault::Open)
            }
        }
    }

    fn maps(
        &self,
        input: &Input,
        how: &Bake,
        levels: Option<&Levels>,
        last: Option<&Set>,
        progress: &(dyn Fn(f32) -> bool + Sync),
    ) -> Result<Arc<Set>, Fault> {
        // It keeps only what is whole, even after a panic.
        let mut baker = self.baker.lock().unwrap_or_else(PoisonError::into_inner);
        let set = bake::make(input, how, levels, last, &mut baker, progress);
        let set = set.map_err(|e| match e {
            peltit_bake::Error::NoCleaner => Fault::Missing(catalog::OIDN),
            e => other(e),
        })?;
        // Nobody may be there to see that the noise has stayed.
        let mut all = set.levels.iter().filter_map(|l| l.baked.as_ref());
        match all.find_map(|b| b.report.noisy.clone()) {
            Some(reason) => Err(Fault::Other(reason)),
            None => Ok(Arc::new(set)),
        }
    }

    fn bake(
        &self,
        run: &Run<'_>,
        at: usize,
        node: &Node,
        from: &Value,
        how: &Bake,
        progress: &(dyn Fn(f32) -> bool + Sync),
    ) -> Made {
        let low = &from.mesh.scene;
        if !has_uv(low) {
            return Err(Fault::NoUv);
        }
        let side = |slot: Slot| -> Result<Option<Arc<Scene>>, Fault> {
            if let Some(value) = self.side(run, node, slot) {
                return Ok(Some(Arc::clone(&value.mesh.scene)));
            }
            // The files of a folder bring their High-Poly along.
            let task = &run.tasks[at];
            let folder = task.from.is_some() || run.graph.model_of(node, slot).is_none();
            match task.models.get(&slot).filter(|_| folder) {
                Some(file) => {
                    let files = std::slice::from_ref(file);
                    let mesh = Self::read(run, files, None)?;
                    Ok(Some(Arc::clone(&mesh.scene)))
                }
                None => Ok(None),
            }
        };
        let mut how = if run.options.draft {
            how.draft()
        } else {
            how.clone()
        };
        how.cpu |= run.options.cpu;
        if how.paint != Paint::default() && how.paint.shape != peltit_uv::shape(low) {
            how.paint = Paint::default();
        }
        if from.mesh.old.is_none() {
            how.transfers.retain(|t| t.from == peltit_bake::From::High);
        }
        let layout = from.mesh.layout.as_ref();
        let input = Input {
            low: Arc::clone(low),
            old: from.mesh.old.clone(),
            high: side(Slot::High)?,
            cage: side(Slot::Cage)?,
            decals: side(Slot::Decals)?,
            tiles: layout.map_or(peltit_uv::MAX_TILES, |l| l.settings.tiles),
        };
        let levels = from.levels.as_ref().filter(|_| !run.options.draft);
        // Maps of the same models by other settings may still be good.
        let last = self.kept.values().filter_map(|k| k.value.maps.as_ref());
        let last = last
            .filter(|m| !m.enlarged && m.input.same(&input))
            .max_by_key(|m| m.set.stamp);
        let last = last.map(|m| Arc::clone(&m.set));
        let set = self.maps(&input, &how, levels, last.as_deref(), progress)?;
        let fact = Fact::Good(good(&set), 1);
        let mut value = from.clone();
        value.maps = Some(Arc::new(Maps {
            set,
            input,
            how,
            enlarged: false,
        }));
        Ok((value, Some(fact)))
    }

    /// Writes the files of a node, and tells how many there are.
    fn write(
        &mut self,
        run: &Run<'_>,
        at: usize,
        node: &Node,
        from: &Value,
        written: &mut Written,
        progress: &(dyn Fn(f32) -> bool + Sync),
    ) -> Result<Vec<PathBuf>, Fault> {
        progress(0.0);
        let task = &run.tasks[at];
        let many = run.tasks.len() > 1;
        let folder = |own: &Option<PathBuf>| {
            let folder = run.options.folder.as_ref().or(own.as_ref());
            folder.cloned().ok_or(Fault::NoFolder)
        };
        let set = from.maps.as_ref().map(|m| Arc::clone(&m.set));
        // Two assets may be called alike, and other files may be in the way.
        let clear = |files: &[(PathBuf, Option<u64>)], foreign: Vec<PathBuf>| {
            if let Some(own) = own_file(files.iter().map(|f| &f.0), &run.read) {
                return Err(Fault::Own(file_name(own)));
            }
            let twice = files.iter().find(|(f, text)| {
                let other = written.get(f);
                other.is_some_and(|o| o.is_none() || o != text)
            });
            let twice = twice.map(|f| &f.0);
            let foreign = foreign.first().filter(|_| !run.options.replace);
            match twice.or(foreign) {
                Some(file) => Err(Fault::Exists(file_name(file))),
                None => Ok(()),
            }
        };
        match &node.op {
            Op::Maps { folder: own } => {
                let set = set.ok_or(Fault::Open)?;
                let folder = folder(own)?;
                let name = peltit_engines::safe_name(&task.name, peltit_engines::Engine::None);
                let mut list = files::files(&set, &folder, &name);
                let has_mesh = list.iter().any(|f| matches!(f.1, Content::Mesh(_)));
                if from.mesh.layout.is_some() && !has_mesh {
                    // The maps are of no use without the new UV.
                    list.push((folder.join(format!("{name}.glb")), Content::Mesh(0)));
                }
                let paths: Vec<PathBuf> = list.iter().map(|f| f.0.clone()).collect();
                let foreign =
                    |f: &&PathBuf| f.exists() && !self.marks.get(*f).is_some_and(|m| m.holds(f));
                let there = paths.iter().filter(foreign).cloned().collect();
                let texts: Vec<_> = paths.iter().map(|f| (f.clone(), None)).collect();
                clear(&texts, there)?;
                std::fs::create_dir_all(&folder).map_err(other)?;
                files::write(&set, &list).map_err(Fault::Other)?;
                for file in &paths {
                    self.marks.insert(file.clone(), Mark::now(file));
                }
                written.extend(texts);
                Ok(paths)
            }
            Op::Export { how } => {
                let folder = folder(&how.folder)?;
                let name = how.name.as_ref().filter(|_| !many).unwrap_or(&task.name);
                let engine = how.preset.engine;
                let mesh = &from.mesh.scene;
                let baked = set.as_ref().and_then(|s| s.baked(0));
                let shares = from.levels.as_ref().filter(|_| set.is_none());
                let shares: &[f32] = shares.map_or(&[], |l| &l.shares);
                let goods = Goods {
                    low: Arc::clone(mesh),
                    number: from.key,
                    size: from
                        .textures
                        .size
                        .or(baked.map(|b| b.settings.size))
                        .unwrap_or(USUAL),
                    bake: set,
                    simpler: bake::simpler(mesh, shares, None)
                        .into_iter()
                        .map(|l| l.scene)
                        .collect(),
                    layers: bare(&from.layers),
                    name: peltit_engines::safe_name(name, engine),
                    how: Export {
                        folder: Some(folder),
                        ..Export::clone(how)
                    },
                };
                let shipment = Shipment::new(goods);
                let files = shipment.texts();
                clear(&files, shipment.foreign(&self.marks))?;
                let (_, result) = shipment.write(&mut self.marks, &|| (run.go_on)());
                result.map_err(Fault::Other)?;
                let paths = files.iter().map(|f| f.0.clone()).collect();
                written.extend(files);
                Ok(paths)
            }
            _ => Err(Fault::Open),
        }
    }
}

/// The folders that a graph writes to.
pub fn outputs(graph: &Project, options: &Options) -> Vec<PathBuf> {
    if let Some(folder) = &options.folder {
        return vec![folder.clone()];
    }
    let all = graph.nodes().iter();
    all.filter_map(|n| own_folder(&n.op)).collect()
}

fn own_folder(op: &Op) -> Option<PathBuf> {
    match op {
        Op::Export { how } => how.folder.clone(),
        Op::Maps { folder } => folder.clone(),
        _ => None,
    }
}

/// A file on another computer that a node names. Opening it would tell that
/// computer who the user is, so nothing touches it unless the user chose it.
fn far(options: &Options, node: &Node) -> Option<PathBuf> {
    let mut all = images(&node.op);
    match &node.op {
        Op::Model { path, more, .. } => {
            all.push(path.clone());
            all.extend(more.iter().cloned());
        }
        Op::Files { folder, .. } => all.push(folder.clone()),
        Op::Export { .. } | Op::Maps { .. } if options.folder.is_none() => {
            all.extend(own_folder(&node.op));
        }
        _ => {}
    }
    all.into_iter()
        .find(|f| is_network(f) && !options.known.contains(f))
}

/// A node and all it is made from.
pub fn before(graph: &Project, id: u32) -> BTreeSet<u32> {
    let mut out = BTreeSet::from([id]);
    for node in graph.nodes().iter().rev() {
        if out.contains(&node.id) {
            out.extend(node.inputs.iter().map(|w| w.node));
        }
    }
    out
}

/// A node and all that is made from it.
pub fn behind(graph: &Project, id: u32) -> BTreeSet<u32> {
    let mut out = BTreeSet::from([id]);
    for node in graph.nodes() {
        if node.inputs.iter().any(|w| out.contains(&w.node)) {
            out.insert(node.id);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
