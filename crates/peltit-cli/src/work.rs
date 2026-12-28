// SPDX-License-Identifier: Apache-2.0

//! The commands that work with models: each makes a graph and runs it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Instant;

use peltit_bake::Map;
use peltit_engines::Preset;
use peltit_material::Builtin;
use peltit_mesh::Format;
use peltit_project::{Area, Export, Op, Project, RECIPE, Recipe, Slot, Source, Textures, Worn};
use peltit_settings::Paths;
use peltit_work::files::file_name;
use peltit_work::run::{Event, Fact, Fault, Options, Outcome, Runner, State, Task, tasks_of};
use peltit_work::watch::{QUIET, Watch};
use serde_json::{Value, json};

use crate::pictures::{clear, report};
use crate::{
    BakeArgs, Common, ExportArgs, MapName, MeshName, Result, RunArgs, Screen, UnwrapArgs, UvArgs,
    Wrong, wrong,
};

impl MapName {
    fn map(self) -> Map {
        match self {
            MapName::Normal => Map::Normal,
            MapName::Ao => Map::Ao,
            MapName::Curvature => Map::Curvature,
            MapName::Cavity => Map::Cavity,
            MapName::Thickness => Map::Thickness,
            MapName::Id => Map::Id,
            MapName::Position => Map::Position,
            MapName::WorldNormal => Map::WorldNormal,
            MapName::Color => Map::Color,
        }
    }
}

/// Only letters and digits, so `unreal5` finds "Unreal Engine 5".
fn plain(name: &str) -> String {
    let name = name.to_lowercase().replace("engine", "");
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The one that is called so, or the only one that begins so.
fn pick<T>(all: Vec<(String, T)>, wanted: &str, what: &str) -> Result<T> {
    let names: Vec<String> = all.iter().map(|a| a.0.clone()).collect();
    let key = plain(wanted);
    let exact = names.iter().position(|n| plain(n) == key);
    let mut begins = names.iter().enumerate();
    let begins: Vec<usize> = begins
        .by_ref()
        .filter(|(_, n)| !key.is_empty() && plain(n).starts_with(&key))
        .map(|(i, _)| i)
        .collect();
    let at = exact.or((begins.len() == 1).then(|| begins[0]));
    match at.and_then(|at| all.into_iter().nth(at)) {
        Some((_, found)) => Ok(found),
        None => {
            let names = names.join(", ");
            wrong(format!("no {what} is called {wanted}; there are: {names}"))
        }
    }
}

fn preset(paths: &Paths, name: &str) -> Result<Preset> {
    let own = peltit_engines::own(&paths.engines_dir());
    let own = own.into_iter().filter_map(|p| p.1.ok());
    let all = own.chain(Preset::known());
    pick(all.map(|p| (p.name.clone(), p)).collect(), name, "preset")
}

fn material(paths: &Paths, name: &str) -> Result<Worn> {
    let library = peltit_material::Library::new(paths.materials_dir());
    let own = library.list().into_iter().map(|e| e.material);
    let own = own.map(|m| (m.name, m.graph));
    let known = Builtin::ALL
        .into_iter()
        .map(|b| (format!("{b:?}"), peltit_material::builtin(b)));
    let all = own.chain(known);
    let all = all.map(|(n, g)| (n.clone(), Worn::new(n, g, Area::All)));
    pick(all.collect(), name, "material")
}

fn uv(args: &UvArgs) -> Result<peltit_uv::Settings> {
    let how = peltit_uv::Settings {
        size: args.size,
        padding: args.padding,
        tiles: args.tiles,
        density: args.density,
        ..peltit_uv::Settings::default()
    };
    if how.is_sound() {
        Ok(how)
    } else {
        wrong("the padding may be an eighth of the size, and the density must be above 0")
    }
}

fn source(path: &Path) -> Result<Source> {
    let Some(format) = Format::of(path) else {
        return wrong(format!("{} is not a model", path.display()));
    };
    Ok(Source {
        path: path.to_owned(),
        more: Vec::new(),
        frame: format.guess(),
        repair: None,
        reduce: None,
    })
}

/// The folder of a file, also of one that is named alone.
fn beside(file: &Path) -> PathBuf {
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty());
    parent.unwrap_or(Path::new(".")).to_owned()
}

pub(crate) fn bake(args: BakeArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let mut p = Project::default();
    p.set_source(Slot::Low, Some(source(&args.low)?));
    for (slot, file) in [(Slot::High, &args.high), (Slot::Cage, &args.cage)] {
        if let Some(file) = file {
            p.set_source(slot, Some(source(file)?));
        }
    }
    let how = uv(&args.uv)?;
    if args.unwrap {
        p.set_uv(Some(how));
    }
    let mut maps: Vec<Map> = Vec::new();
    for map in args.maps.iter().map(|m| m.map()) {
        if !maps.contains(&map) {
            maps.push(map);
        }
    }
    p.set_bake(Some(peltit_bake::Settings {
        maps,
        size: args.uv.size,
        padding: args.uv.padding,
        flip_y: args.directx,
        ..peltit_bake::Settings::default()
    }));
    match &args.preset {
        Some(name) => {
            let preset = preset(paths, name)?;
            p.set_export(Some(Export {
                preset,
                ..Export::default()
            }));
        }
        None => {
            let nodes = p.nodes().iter();
            let mut bake = nodes.filter(|n| matches!(n.op, Op::Bake { .. }));
            let bake = bake.next().map(|n| n.id);
            let maps = p.add(Op::Maps { folder: None }, [0.0; 2]);
            if let Some((bake, maps)) = bake.zip(maps) {
                p.join(bake.into(), maps);
            }
        }
    }
    let options = Options {
        folder: Some(args.out.unwrap_or_else(|| beside(&args.low))),
        replace: args.common.replace,
        draft: args.draft,
        cpu: args.cpu,
        ..chosen(&[Some(args.low), args.high, args.cage])
    };
    Ok(go(&p, &[], &options, &args.common, to))
}

/// The user has named these files by hand, so they may be anywhere.
fn chosen(files: &[Option<PathBuf>]) -> Options {
    Options {
        known: files.iter().flatten().cloned().collect(),
        ..Options::default()
    }
}

pub(crate) fn unwrap(args: &UnwrapArgs, to: &mut Screen<'_>) -> Result<bool> {
    let mut how = uv(&args.uv)?;
    if args.pack_only {
        how.cut = peltit_uv::Cut::Keep { pack: true };
    }
    let mut done = Vec::new();
    for model in &args.models {
        let source = source(model)?;
        let one = || -> std::result::Result<Vec<PathBuf>, String> {
            let folder = args.out.clone().unwrap_or_else(|| beside(model));
            let end = match args.format {
                MeshName::Glb => "glb",
                MeshName::Obj => "obj",
            };
            let stem = model.file_stem().unwrap_or_default().to_string_lossy();
            let file = folder.join(format!("{stem}_uv.{end}"));
            clear(
                std::slice::from_ref(&file),
                std::slice::from_ref(model),
                args.common.replace,
            )?;
            let text = |e: peltit_mesh::Error| e.to_string();
            let scene = peltit_work::source::read_all(&source, &|| false).map_err(text)?;
            let layout = peltit_uv::unwrap(&scene, &how, None, &|_| true);
            let layout = layout.map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            peltit_mesh::write::save(&file, &layout.apply(&scene)).map_err(|e| e.to_string())?;
            Ok(vec![file])
        };
        done.push((file_name(model), one()));
    }
    Ok(report(done, args.common.json, to))
}

pub(crate) fn export(args: ExportArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let mut p = Project::default();
    for model in &args.models {
        source(model)?;
    }
    p.set_source(Slot::Low, Some(source(&args.models[0])?));
    if args.unwrap {
        p.set_uv(Some(peltit_uv::Settings {
            size: args.size,
            padding: (args.size / 256).max(2),
            ..peltit_uv::Settings::default()
        }));
    }
    if let Some(name) = &args.material {
        p.set_materials(vec![material(paths, name)?]);
        p.set_textures(Textures {
            size: Some(args.size),
            ..Textures::default()
        });
    }
    let preset = preset(paths, &args.preset)?;
    p.set_export(Some(Export {
        preset,
        ..Export::default()
    }));
    let tasks: Vec<Task> = args.models.into_iter().map(Task::new).collect();
    let options = Options {
        folder: Some(args.out),
        replace: args.common.replace,
        ..Options::default()
    };
    Ok(go(&p, &tasks, &options, &args.common, to))
}

/// The recipes of the program and those of the user.
fn all_recipes(paths: &Paths) -> Vec<(Option<PathBuf>, Recipe)> {
    let own = Recipe::list(&paths.recipes_dir());
    let own = own
        .into_iter()
        .filter_map(|(file, r)| Some((Some(file), r.ok()?)));
    let known = peltit_work::recipes::known().into_iter();
    own.chain(known.map(|(_, r)| (None, r))).collect()
}

pub(crate) fn recipes(paths: &Paths, json: bool, to: &mut Screen<'_>) {
    let all = all_recipes(paths);
    if json {
        let one = |(file, r): &(Option<PathBuf>, Recipe)| {
            json!({
                "name": r.name,
                "about": r.about,
                "file": file,
                "steps": r.project.nodes().len(),
            })
        };
        let all: Vec<Value> = all.iter().map(one).collect();
        to.say(json!({ "recipes": all }));
        return;
    }
    for (_, recipe) in all {
        to.say(recipe.name);
    }
}

pub(crate) fn run(args: RunArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let file = PathBuf::from(&args.recipe);
    let end = file.extension().unwrap_or_default().to_string_lossy();
    let end = end.to_lowercase();
    let text = |e: peltit_project::Error| Wrong(format!("{}: {e}", file.display()));
    let graph = if end == RECIPE {
        Recipe::load(&file).map_err(text)?.project
    } else if end == "peltit" {
        peltit_project::load(&file).map_err(text)?.project
    } else {
        let all = all_recipes(paths).into_iter();
        let all = all.map(|(_, r)| (r.name.clone(), r)).collect();
        pick(all, &args.recipe, "recipe")?.project
    };
    if let Some(gone) = args.models.iter().find(|m| !m.exists()) {
        return wrong(format!("{} is not there", gone.display()));
    }
    let mut ops = graph.nodes().iter().map(|n| &n.op);
    let reads = ops.any(|o| match o {
        Op::Files { .. } => true,
        Op::Model { slot, path, .. } => *slot == Slot::Low && !path.as_os_str().is_empty(),
        _ => false,
    });
    if !reads && args.models.is_empty() {
        return wrong("this recipe needs models or a folder with models");
    }
    let given = tasks_of(&args.models, args.deep);
    let options = Options {
        folder: args.out,
        replace: args.common.replace,
        draft: args.draft,
        cpu: args.cpu,
        ..Options::default()
    };
    let written = peltit_work::run::outputs(&graph, &options);
    let folders: Vec<PathBuf> = args.models.iter().filter(|m| m.is_dir()).cloned().collect();
    let left = |t: &Task| !folders.iter().any(|f| t.is_in(&written, f));
    let given: Vec<Task> = given.into_iter().filter(left).collect();
    if !args.watch {
        if !args.models.is_empty() && given.is_empty() {
            return wrong("there are no models in the folder");
        }
        return Ok(go(&graph, &given, &options, &args.common, to));
    }
    // What to watch, the folders in it too, and the node it stands for.
    let mut places: Vec<(PathBuf, bool, Option<u32>)> = Vec::new();
    places.extend(folders.into_iter().map(|f| (f, args.deep, None)));
    if args.models.is_empty() {
        for node in graph.nodes() {
            if let Op::Files { folder, deep } = &node.op {
                places.push((folder.clone(), *deep, Some(node.id)));
            }
        }
    }
    if places.is_empty() {
        return wrong("--watch needs a folder");
    }
    if places
        .iter()
        .any(|p| peltit_work::files::is_network(&p.0) && p.2.is_some())
    {
        return wrong("name the folder on the other computer in the command to watch it");
    }
    if let Some(folder) = written
        .iter()
        .find(|w| places.iter().any(|p| p.0.starts_with(w)))
    {
        let folder = folder.display();
        return wrong(format!(
            "{folder} is watched, so nothing can be written there"
        ));
    }
    let (tell, heard) = mpsc::channel::<Vec<Task>>();
    let mut watches = Vec::new();
    for (folder, deep, from) in places {
        let tell = tell.clone();
        let found = move |tasks: Vec<Task>| {
            let own = tasks.into_iter().map(|t| Task { from, ..t }).collect();
            let _ = tell.send(own);
        };
        let watch = Watch::start(&folder, deep, written.clone(), QUIET, found);
        watches.push(watch.map_err(|e| Wrong(format!("{}: {e}", folder.display())))?);
    }
    let mut runner = Runner::default();
    if !given.is_empty() || args.models.is_empty() {
        one(&mut runner, &graph, &given, &options, &args.common, to);
    }
    to.fault("watching; Ctrl+C ends it");
    while let Ok(tasks) = heard.recv() {
        one(&mut runner, &graph, &tasks, &options, &args.common, to);
    }
    Ok(true)
}

fn go(
    graph: &Project,
    given: &[Task],
    options: &Options,
    common: &Common,
    to: &mut Screen<'_>,
) -> bool {
    one(&mut Runner::default(), graph, given, options, common, to)
}

fn op_name(op: &Op) -> String {
    let value = serde_json::to_value(op).unwrap_or_default();
    value["op"].as_str().unwrap_or_default().to_owned()
}

fn fact(fact: &Fact) -> Value {
    match fact {
        Fact::Triangles(n) => json!({ "triangles": n }),
        Fact::Islands(n) => json!({ "islands": n }),
        Fact::Levels(n) => json!({ "levels": n }),
        Fact::Good(good, tries) => json!({ "good": good, "tries": tries }),
        Fact::Answer(value, yes) => json!({ "value": value, "yes": yes }),
        Fact::Files(n) => json!({ "files": n }),
        Fact::Materials(n) => json!({ "materials": n }),
    }
}

fn told(fault: &Fault) -> String {
    match fault {
        Fault::Exists(_) => format!("{fault}; use --replace to write over it"),
        Fault::NoUv => format!("{fault}; use --unwrap or a recipe that makes one"),
        Fault::NoFolder => format!("{fault}; name one with --out"),
        _ => fault.to_string(),
    }
}

/// Runs the graph once and tells of it.
fn one(
    runner: &mut Runner,
    graph: &Project,
    given: &[Task],
    options: &Options,
    common: &Common,
    to: &mut Screen<'_>,
) -> bool {
    struct Told {
        names: Vec<String>,
        steps: Vec<Value>,
        results: Vec<Value>,
        lines: Vec<(bool, String)>,
        since: Instant,
    }
    let told_of = Mutex::new(Told {
        names: Vec::new(),
        steps: Vec::new(),
        results: Vec::new(),
        lines: Vec::new(),
        since: Instant::now(),
    });
    let err = Mutex::new(&mut *to.err);
    let outcome = runner.run(graph, given, options, &|| true, &|event| {
        let mut t = told_of.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::Tasks(tasks) => t.names = tasks.iter().map(|t| t.name.clone()).collect(),
            Event::Node(_, id, state) => {
                let op = graph.node(id).map(|n| op_name(&n.op));
                let mut step = match state {
                    State::Works(_) | State::Halted => return,
                    State::Done {
                        seconds,
                        kept,
                        fact: what,
                    } => {
                        let mut step = what.as_ref().map_or(json!({}), fact);
                        step["seconds"] = json!((f64::from(seconds) * 1e3).round() / 1e3);
                        step["kept"] = json!(kept);
                        step
                    }
                    State::Skipped => json!({ "skipped": true }),
                    State::Failed(e) => json!({ "error": told(&e) }),
                };
                step["node"] = json!(id);
                step["op"] = json!(op);
                t.steps.push(step);
            }
            Event::Task(at, result) => {
                let name = t.names.get(at).cloned().unwrap_or_default();
                let seconds = t.since.elapsed().as_secs_f64();
                t.since = Instant::now();
                let steps = std::mem::take(&mut t.steps);
                let mut about = json!({
                    "name": name,
                    "ok": result.is_ok(),
                    "seconds": (seconds * 1e3).round() / 1e3,
                    "steps": steps,
                });
                let line = match result {
                    Ok(files) => {
                        about["files"] = json!(files);
                        let names = files.iter().map(|f| format!("  {}", f.display()));
                        let names: Vec<String> = names.collect();
                        let head = format!("{name}: {} files, {seconds:.1} s", files.len());
                        (
                            true,
                            format!("{head}\n{}", names.join("\n"))
                                .trim_end()
                                .to_owned(),
                        )
                    }
                    Err(e) => {
                        about["error"] = json!(told(&e));
                        (false, format!("{name}: {}", told(&e)))
                    }
                };
                t.results.push(about);
                if !common.json {
                    // Told at once: a folder may take an hour.
                    let mut err = err.lock().unwrap_or_else(PoisonError::into_inner);
                    let count =
                        (t.names.len() > 1).then(|| format!("[{}/{}] ", at + 1, t.names.len()));
                    if let Some(count) = count {
                        let state = if line.0 { "done" } else { "failed" };
                        let _ = writeln!(err, "{count}{name}: {state}");
                    }
                    t.lines.push(line);
                }
            }
        }
    });
    let t = told_of.into_inner().unwrap_or_else(PoisonError::into_inner);
    let well = outcome == Outcome::Done;
    if common.json {
        to.say(json!({ "ok": well, "results": t.results }));
    }
    for (good, line) in t.lines {
        if good {
            to.say(line);
        } else {
            to.fault(line);
        }
    }
    well
}
